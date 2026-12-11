//! Arka plan servisi (daemon).
//!
//! Thread yapısı:
//!
//!   ana thread ............ TCP bağlantılarını kabul eder (accept döngüsü)
//!   bağlantı thread'leri .. her istemci için bir thread; istekleri okur, kuyruğa koyar,
//!                           cevap akışını istemciye yazar
//!   çıkarım işçisi ........ TEK thread. GPU, modeller ve indeks yalnızca ona aittir.
//!                           İşleri kuyruktan sırayla alır (üretici-tüketici modeli).
//!   dosya izleyici ........ notlar/ klasörünü işletim sistemi olaylarıyla izler,
//!                           değişiklik olunca kuyruğa "yeniden indeksle" işi koyar
//!
//! Neden tek çıkarım işçisi? Tek bir GPU var; iki cevabı aynı anda üretmeye çalışmak
//! ikisini de yavaşlatır ve GPU belleğini (VRAM) aşabilir. Modelleri tek bir thread'e
//! vermek kilit (mutex) ihtiyacını da ortadan kaldırır: paylaşılan durum yok, sadece
//! mesajlaşma var.

use std::io::{BufReader, BufWriter};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::Watcher;

use crate::protokol::{self, Istek, KaynakBilgi, SoruIstegi, Yanit};
use crate::{belge, depo, gomme, llm, rag};

#[derive(Clone)]
pub struct Ayarlar {
    /// Ders notlarına dayalı cevaplar ve belge ekleri için model
    pub model: PathBuf,
    /// Gündelik sohbet / dertleşme için Türkçe model (yoksa `model` kullanılır)
    pub sohbet_model: PathBuf,
    pub gomme_model: PathBuf,
    /// Resim anlayan model ve görsel projektörü (sadece resimli mesajlarda yüklenir)
    pub gorsel_model: PathBuf,
    pub gorsel_mmproj: PathBuf,
    pub indeks: PathBuf,
    pub notlar: PathBuf,
    /// Hesaplar ve kullanıcı sohbetleri
    pub veri: PathBuf,
    pub gpu: u32,
    pub adres: String,
}

/// Thread'ler arasında paylaşılan sayaçlar. Atomik tipler kilitsiz (lock-free) güncellenir.
struct Istatistik {
    baslangic: Instant,
    cevaplanan: AtomicU64,
    kuyrukta: AtomicUsize,
    aktif_baglanti: AtomicUsize,
    parca_sayisi: AtomicUsize,
    indeksleniyor: AtomicBool,
    /// Sistem paneli için ayrıntılı gözlem (mesaj yolculukları, model, GPU)
    gozlem: crate::panel::Gozlem,
}

/// Çıkarım işçisinin kuyruğundaki işler.
enum Is {
    /// `yol`: sistem panelindeki yolculuk numarası
    Sor { istek: SoruIstegi, cevap: Sender<Yanit>, yol: u64 },
    Indeksle { sebep: &'static str },
    Kapat,
}

/// Bütün bağlantı thread'lerinin ortak kullandığı nesneler (Arc ile paylaşılır).
pub struct Paylasilan {
    pub ayarlar: Ayarlar,
    pub hesaplar: crate::hesap::Hesaplar,
    is_tx: Sender<Is>,
    ist: Arc<Istatistik>,
}

impl Paylasilan {
    /// Soruyu çıkarım kuyruğuna koyar. Önündeki iş sayısını ve cevap akışının
    /// alıcı ucunu döndürür. Alıcı düşürülürse (istemci gitti) işçi üretimi keser.
    pub fn soru_kuyruga_al(&self, mut istek: SoruIstegi) -> Result<(usize, Receiver<Yanit>)> {
        let (cevap_tx, cevap_rx) = mpsc::channel();
        istek.k = istek.k.clamp(1, 8);
        anyhow::ensure!(istek.resimler.len() <= 4, "bir mesaja en fazla 4 resim eklenebilir");
        let onunuzde = self.ist.kuyrukta.fetch_add(1, SeqCst);
        let ozet = if istek.soru.trim().is_empty() {
            format!("[{} ek, {} resim]", istek.ekler.len(), istek.resimler.len())
        } else {
            istek.soru.clone()
        };
        let yol = self.ist.gozlem.yolculuk_baslat(istek.kullanici_id.clone(), &ozet, onunuzde);
        self.is_tx
            .send(Is::Sor { istek, cevap: cevap_tx, yol })
            .map_err(|_| anyhow::anyhow!("çıkarım işçisi çalışmıyor"))?;
        Ok((onunuzde, cevap_rx))
    }

    /// Sistem paneli için anlık görüntü (sadece yöneticiye gösterilir).
    pub fn panel_goruntu(&self, izleyen: &str) -> serde_json::Value {
        let ist = &self.ist;
        let genel = serde_json::json!({
            "calisma_suresi_sn": ist.baslangic.elapsed().as_secs(),
            "cevaplanan": ist.cevaplanan.load(SeqCst),
            "kuyrukta": ist.kuyrukta.load(SeqCst),
            "aktif_baglanti": ist.aktif_baglanti.load(SeqCst),
            "parca_sayisi": ist.parca_sayisi.load(SeqCst),
            "indeksleniyor": ist.indeksleniyor.load(SeqCst),
        });
        ist.gozlem.goruntu(izleyen, genel)
    }

    pub fn indeksle_iste(&self) -> Result<()> {
        self.is_tx
            .send(Is::Indeksle { sebep: "istemci isteği" })
            .map_err(|_| anyhow::anyhow!("çıkarım işçisi çalışmıyor"))
    }

    pub fn durum(&self) -> Yanit {
        let ist = &self.ist;
        Yanit::Durum {
            calisma_suresi_sn: ist.baslangic.elapsed().as_secs(),
            cevaplanan: ist.cevaplanan.load(SeqCst),
            kuyrukta: ist.kuyrukta.load(SeqCst),
            aktif_baglanti: ist.aktif_baglanti.load(SeqCst),
            parca_sayisi: ist.parca_sayisi.load(SeqCst),
            indeksleniyor: ist.indeksleniyor.load(SeqCst),
        }
    }
}

pub fn calistir(a: Ayarlar) -> Result<()> {
    let ist = Arc::new(Istatistik {
        baslangic: Instant::now(),
        cevaplanan: AtomicU64::new(0),
        kuyrukta: AtomicUsize::new(0),
        aktif_baglanti: AtomicUsize::new(0),
        parca_sayisi: AtomicUsize::new(0),
        indeksleniyor: AtomicBool::new(false),
        gozlem: crate::panel::Gozlem::default(),
    });
    std::fs::create_dir_all(&a.notlar)?;

    // 1) Çıkarım işçisini başlat ve modellerin yüklenmesini bekle
    let (is_tx, is_rx) = mpsc::channel::<Is>();
    let (hazir_tx, hazir_rx) = mpsc::channel::<Result<()>>();
    let isci = {
        let (a, ist) = (a.clone(), ist.clone());
        thread::Builder::new()
            .name("cikarim-iscisi".into())
            .spawn(move || cikarim_iscisi(a, is_rx, ist, hazir_tx))?
    };
    hazir_rx.recv().context("çıkarım işçisi beklenmedik şekilde durdu")??;

    // 2) Dosya izleyiciyi başlat (dönen nesne yaşadığı sürece izleme devam eder)
    let _izleyici = dosya_izleyici_baslat(&a.notlar, is_tx.clone())?;

    // 3) Ctrl+C gelince düzgün kapan: işçiye "Kapat" gönder, accept'i uyandır
    let kapaniyor = Arc::new(AtomicBool::new(false));
    {
        let (kapaniyor, is_tx, adres) = (kapaniyor.clone(), is_tx.clone(), a.adres.clone());
        ctrlc::set_handler(move || {
            eprintln!("\nKapanıyor...");
            kapaniyor.store(true, SeqCst);
            let _ = is_tx.send(Is::Kapat);
            // accept() bloklanmış bekliyor; kendimize bağlanarak onu uyandırıyoruz
            let _ = TcpStream::connect(&adres);
        })?;
    }

    // 4) Bağlantıları kabul et. Sadece 127.0.0.1: dışarıdan erişilemez (güvenlik).
    let dinleyici = TcpListener::bind(&a.adres)
        .with_context(|| format!("{} adresi dinlenemedi (servis zaten çalışıyor olabilir)", a.adres))?;
    eprintln!("Servis hazır: {} (çıkmak için Ctrl+C)", a.adres);
    eprintln!("Web arayüzü: http://{}", a.adres);

    let hesaplar = crate::hesap::Hesaplar::ac(&a.veri).context("hesap verisi açılamadı")?;
    let paylasilan = Arc::new(Paylasilan { ayarlar: a, hesaplar, is_tx, ist: ist.clone() });

    // Thread-per-connection modeli: her istemciye ayrı bir işletim sistemi thread'i.
    // Bağlantı thread'leri zamanlarının çoğunu soket/kanal beklemekle geçirir;
    // ağır iş (GPU) tek çıkarım işçisinde olduğu için bu model burada yeterlidir.
    for baglanti in dinleyici.incoming() {
        if kapaniyor.load(SeqCst) {
            break;
        }
        let Ok(baglanti) = baglanti else { continue };
        let p = paylasilan.clone();
        let _ = thread::Builder::new().name("baglanti".into()).spawn(move || {
            p.ist.aktif_baglanti.fetch_add(1, SeqCst);
            if let Err(e) = baglanti_isle(baglanti, &p) {
                if istemci_ayrildi_mi(&e) {
                    eprintln!("[bağlantı] istemci cevap bitmeden ayrıldı, üretim iptal edildi");
                } else {
                    eprintln!("[bağlantı] hata: {e:#}");
                }
            }
            p.ist.aktif_baglanti.fetch_sub(1, SeqCst);
        });
    }

    drop(paylasilan); // is_tx burada düşer
    let _ = isci.join();
    eprintln!("Servis kapandı. Toplam {} soru cevaplandı.", ist.cevaplanan.load(SeqCst));
    Ok(())
}

// ---------------------------------------------------------------------------
// Bağlantı thread'i
// ---------------------------------------------------------------------------

/// Protokol algılama (protocol sniffing): aynı port hem komut satırı istemcisine
/// (NDJSON) hem tarayıcıya (HTTP) hizmet verir. `peek` ilk baytı soketten
/// TÜKETMEDEN okur: '{' ile başlıyorsa JSON protokolümüz, değilse ("GET", "POST") HTTP.
fn baglanti_isle(baglanti: TcpStream, p: &Paylasilan) -> Result<()> {
    baglanti.set_nodelay(true)?; // küçük token paketlerini bekletmeden gönder (Nagle kapalı)
    let mut ilk = [0u8; 1];
    if baglanti.peek(&mut ilk)? == 0 {
        return Ok(()); // bağlanıp hiçbir şey göndermeden kapandı (ör. Ctrl+C uyandırması)
    }
    if ilk[0] == b'{' { ndjson_isle(baglanti, p) } else { crate::http::isle(baglanti, p) }
}

fn ndjson_isle(baglanti: TcpStream, p: &Paylasilan) -> Result<()> {
    let mut okuyucu = BufReader::new(baglanti.try_clone()?);
    let mut yazici = BufWriter::new(baglanti);

    loop {
        let istek: Istek = match protokol::oku(&mut okuyucu) {
            Ok(Some(i)) => i,
            Ok(None) => return Ok(()), // istemci bağlantıyı kapattı
            Err(e) => {
                protokol::yaz(&mut yazici, &Yanit::Hata { mesaj: format!("geçersiz istek: {e}") })?;
                continue;
            }
        };

        match istek {
            Istek::Sor(istek) => {
                let (onunuzde, cevap_rx) = p.soru_kuyruga_al(istek)?;
                if onunuzde > 0 {
                    protokol::yaz(&mut yazici, &Yanit::Kuyruk { onunuzde })?;
                }
                // İşçiden gelen akışı istemciye aktar. Yazma başarısız olursa (istemci
                // koptu) fonksiyondan çıkılır, cevap_rx düşer ve işçi üretimi keser.
                for y in cevap_rx {
                    let son = y.son_mu();
                    protokol::yaz(&mut yazici, &y)?;
                    if son {
                        break;
                    }
                }
            }
            Istek::Durum => protokol::yaz(&mut yazici, &p.durum())?,
            Istek::Indeksle => {
                p.indeksle_iste()?;
                protokol::yaz(&mut yazici, &Yanit::Bilgi { mesaj: "Yeniden indeksleme kuyruğa alındı.".into() })?;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Çıkarım işçisi
// ---------------------------------------------------------------------------

fn cikarim_iscisi(a: Ayarlar, is_rx: Receiver<Is>, ist: Arc<Istatistik>, hazir_tx: Sender<Result<()>>) {
    // Kurulum: llama.cpp nesneleri bu thread'de oluşturulur ve hiç başka thread'e geçmez.
    let kurulum = || -> Result<_> {
        let backend = llm::motoru_baslat()?;
        let t = Instant::now();
        let gommeci = gomme::Gommeci::yukle(&backend, &a.gomme_model)?;
        let mut modeller = Modeller { yuklu: None, ist: ist.clone() };
        modeller.al(&backend, &a, Tur::Sohbet)?; // ilk mesaj genellikle selamlaşma
        eprintln!("Modeller yüklendi ({:.1} sn)", t.elapsed().as_secs_f32());
        Ok((backend, gommeci, modeller))
    };
    let (backend, gommeci, mut modeller) = match kurulum() {
        Ok(x) => x,
        Err(e) => {
            let _ = hazir_tx.send(Err(e));
            return;
        }
    };
    let mut oturum = match gommeci.oturum(&backend) {
        Ok(o) => o,
        Err(e) => {
            let _ = hazir_tx.send(Err(e));
            return;
        }
    };

    // Mevcut indeksi aç; yoksa ya da notlar değiştiyse indeksle
    let mut depo = depo::Depo::ac(&a.indeks).ok();
    if let Err(e) = yeniden_indeksle(&mut oturum, &a, gommeci.boyut(), &mut depo, &ist, "başlangıç") {
        eprintln!("[indeks] hata: {e:#}");
    }
    let _ = hazir_tx.send(Ok(()));

    // Ana döngü: kuyruktan sırayla iş al
    for is in is_rx {
        match is {
            Is::Sor { istek, cevap, yol } => {
                ist.kuyrukta.fetch_sub(1, SeqCst);
                ist.gozlem.isleme_basla(yol);
                let t = Instant::now();
                let sonuc =
                    soru_cevapla(&backend, &a, &mut modeller, &mut oturum, depo.as_ref(), &istek, &cevap, yol);
                let son = match sonuc {
                    Ok(()) => {
                        ist.gozlem.bitir(yol, None);
                        Yanit::Bitti { sure_ms: t.elapsed().as_millis() as u64 }
                    }
                    Err(e) => {
                        ist.gozlem.bitir(yol, Some(format!("{e:#}")));
                        Yanit::Hata { mesaj: format!("{e:#}") }
                    }
                };
                let _ = cevap.send(son);
                ist.cevaplanan.fetch_add(1, SeqCst);
                eprintln!(
                    "[soru] {:.1} sn, geçmiş {} mesaj, {} ek, {} resim: {}",
                    t.elapsed().as_secs_f32(),
                    istek.gecmis.len(),
                    istek.ekler.len(),
                    istek.resimler.len(),
                    kisalt(&istek.soru, 60)
                );
            }
            Is::Indeksle { sebep } => {
                if let Err(e) = yeniden_indeksle(&mut oturum, &a, gommeci.boyut(), &mut depo, &ist, sebep) {
                    eprintln!("[indeks] hata: {e:#}");
                }
            }
            Is::Kapat => break,
        }
    }
}

/// Hangi iş için hangi model:
/// - Ders: Qwen 2.5 7B. Notlara dayalı cevaplarda en isabetlisi (ör. Hanoi için 2^n - 1'i
///   doğru veren tek model), ama gündelik Türkçesi kuralsız ("sınavı zor buldunuz").
/// - Sohbet: Turkish-Llama 8B (YTÜ Cosmos). Türkçe veriyle eğitilmiş; sohbette çok daha
///   doğal, fakat notlardan cevap çıkarırken ayrıntı atlıyor.
/// - Gorsel: Gemma 3 4B + görsel projektör; sadece resimli mesajlarda.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tur {
    Ders,
    Sohbet,
    Gorsel,
}

/// VRAM'de aynı anda TEK bir model tutar; ikisi birlikte 6 GB'a sığmaz.
///
/// Başka türde bir model gerekince yüklü olan bellekten atılır (Drop -> VRAM serbest kalır)
/// ve yenisi yüklenir. Model dosyaları mmap ile açıldığı için ikinci yüklemede işletim
/// sisteminin sayfa önbelleğinden birkaç saniyede gelir.
struct Modeller {
    yuklu: Option<(Tur, llm::Llm)>,
    /// Model değişimleri sistem paneline bildirilir
    ist: Arc<Istatistik>,
}

impl Modeller {
    fn yuklu_tur(&self) -> Option<Tur> {
        self.yuklu.as_ref().map(|(t, _)| *t)
    }

    fn al(&mut self, backend: &llama_cpp_2::llama_backend::LlamaBackend, a: &Ayarlar, tur: Tur) -> Result<&llm::Llm> {
        // Sohbet modeli indirilmemişse sohbet de ders modeliyle yapılır
        let tur = if tur == Tur::Sohbet && !a.sohbet_model.exists() { Tur::Ders } else { tur };
        if self.yuklu_tur() != Some(tur) {
            // Önce eskisini düşür: yenisi yüklenirken ikisi birden VRAM'de olmasın
            let g = &self.ist.gozlem;
            let eski = self.yuklu.take().map(|(eski, _)| eski);
            if let Some(eski) = eski {
                eprintln!("[model] {eski:?} modeli bellekten çıkarıldı");
            }
            let dosya = match tur {
                Tur::Gorsel => &a.gorsel_model,
                Tur::Sohbet => &a.sohbet_model,
                Tur::Ders => &a.model,
            };
            let dosya_adi = dosya.file_name().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            g.model_yukleniyor(&format!("{tur:?}"), &dosya_adi);
            let t = Instant::now();
            let m = match tur {
                Tur::Gorsel => llm::Llm::gorsel_yukle(backend, &a.gorsel_model, &a.gorsel_mmproj, a.gpu)
                    .context("resim anlayan model yüklenemedi")?,
                Tur::Sohbet => llm::Llm::yukle(backend, &a.sohbet_model, a.gpu)?.sohbet_icin(),
                Tur::Ders => llm::Llm::yukle(backend, &a.model, a.gpu)?,
            };
            g.model_yuklendi(t.elapsed());
            eprintln!("[model] {tur:?} modeli yüklendi ({:.1} sn)", t.elapsed().as_secs_f32());
            let yol = g.aktif();
            if yol != 0 {
                let neden = eski.map_or(String::new(), |e| format!("{e:?} modeli VRAM'den çıkarıldı, "));
                g.adim(yol, "Model değişti", format!("{neden}{tur:?} yüklendi ({:.1} sn)", t.elapsed().as_secs_f32()));
            }
            self.yuklu = Some((tur, m));
        }
        Ok(&self.yuklu.as_ref().expect("az önce yüklendi").1)
    }
}

#[allow(clippy::too_many_arguments)]
fn soru_cevapla(
    backend: &llama_cpp_2::llama_backend::LlamaBackend,
    a: &Ayarlar,
    modeller: &mut Modeller,
    oturum: &mut gomme::GommeOturumu,
    depo: Option<&depo::Depo>,
    istek: &SoruIstegi,
    cevap: &Sender<Yanit>,
    yol: u64,
) -> Result<()> {
    let SoruIstegi { soru, k, gecmis, ekler, resimler, kullanici_adi, kisilik, .. } = istek;
    let ad = kullanici_adi.as_deref();
    let soru = soru.as_str();
    let ist = modeller.ist.clone();
    let g = &ist.gozlem;
    // Gönderme başarısızsa istemci gitmiş demektir -> false döndürüp üretimi kes.
    // Her parça sistem panelindeki token sayacını da artırır.
    let gonder = |p: &str| {
        g.token(yol);
        cevap.send(Yanit::Parca { metin: p.into() }).is_ok()
    };

    // Kriz kontrolü her yoldan önce (ekli / resimli mesajlar dahil); model hiç çalışmaz
    if rag::kriz_var_mi(soru) {
        g.adim(yol, "Kriz kontrolü", "kendine zarar ifadesi → sabit destek mesajı, model çalışmadı");
        gonder(rag::KRIZ_MESAJI);
        return Ok(());
    }

    // Resimli mesaj: görsel modele geç
    if !resimler.is_empty() {
        g.adim(yol, "Yönlendirildi", format!("{} resim → görsel model", resimler.len()));
        let baytlar = resimler
            .iter()
            .map(|r| protokol::base64_coz(r))
            .collect::<Result<Vec<_>>>()
            .context("resim verisi bozuk")?;
        let gorsel = modeller.al(backend, a, Tur::Gorsel)?;
        g.uretim_basla(yol, "Görsel");
        return rag::resimli_cevap(gorsel, backend, gecmis, soru, ekler, &baytlar, gonder);
    }

    // Belge eklenmiş mesaj: notlarda arama yapma, eklenen belgeye göre cevapla
    if !ekler.is_empty() {
        g.adim(yol, "Yönlendirildi", format!("{} belge eklendi → notlarda arama yok", ekler.len()));
        let m = modeller.al(backend, a, Tur::Ders)?;
        g.uretim_basla(yol, "Ders");
        return rag::ekli_cevap(m, backend, ad, kisilik, gecmis, soru, ekler, gonder);
    }

    // Önce sınıflandır: sohbet / dertleşme ise notlarda hiç arama (indeks olmasa da çalışır).
    // Sınıflandırmayı o an yüklü olan metin modeli yapar (ikisi de doğru ayırıyor); böylece
    // art arda sohbet ya da art arda ders sorusu gelirken hiç model değişmez.
    let sinifci = if modeller.yuklu_tur() == Some(Tur::Sohbet) { Tur::Sohbet } else { Tur::Ders };
    let t = Instant::now();
    let sohbet = rag::sohbet_mi(modeller.al(backend, a, sinifci)?, backend, gecmis, soru)?;
    g.adim(
        yol,
        "Sınıflandırıldı",
        format!("{} ({sinifci:?} modeli, {} ms)", if sohbet { "SOHBET" } else { "BİLGİ" }, t.elapsed().as_millis()),
    );
    if sohbet {
        let m = modeller.al(backend, a, Tur::Sohbet)?;
        g.uretim_basla(yol, "Sohbet");
        return rag::notsuz_cevap(m, backend, ad, kisilik, gecmis, soru, false, gonder);
    }
    let depo = depo.context("henüz indeks yok; notlar/ klasörüne belge ekleyin")?;
    let t = Instant::now();
    let sonuclar = rag::ilgili_parcalar(oturum, depo, soru, *k)?;
    g.adim(
        yol,
        "Notlarda arandı",
        match sonuclar.first() {
            None => format!("{} parça içinde eşleşme yok ({} ms)", depo.adet, t.elapsed().as_millis()),
            Some(en_iyi) => format!(
                "{} parça içinden {} bulundu, en iyisi {} ({:.2}) — {} ms",
                depo.adet,
                sonuclar.len(),
                en_iyi.parca.etiket(),
                en_iyi.skor,
                t.elapsed().as_millis()
            ),
        },
    );
    let ders = modeller.al(backend, a, Tur::Ders)?;
    if sonuclar.is_empty() {
        // İlgili not yok: genel bilgiyle cevap (başına "notlarda yok" uyarısı eklenir)
        g.uretim_basla(yol, "Ders (genel bilgi)");
        return rag::notsuz_cevap(ders, backend, ad, kisilik, gecmis, soru, true, gonder);
    }
    g.uretim_basla(yol, "Ders");
    let istem = rag::istem_olustur(soru, &sonuclar);
    // Seçilen kişilik ders cevabının üslubunu da etkiler; ama notlara dayanma kuralı önceliklidir
    let sistem = match rag::tarz_talimati(kisilik).as_str() {
        "" => rag::SISTEM_TALIMATI.to_string(),
        t => format!("{}\n{t}\n(Bu üslup sadece anlatım biçimi içindir; notlara dayanma ve uydurmama kuralları her zaman önceliklidir.)", rag::SISTEM_TALIMATI),
    };
    ders.uret_sohbet(backend, &sistem, gecmis, &istem, 512, gonder)?;
    let liste = sonuclar
        .iter()
        .enumerate()
        .map(|(i, s)| KaynakBilgi { no: i + 1, etiket: s.parca.etiket(), skor: s.skor })
        .collect();
    let _ = cevap.send(Yanit::Kaynaklar { liste });
    Ok(())
}

fn yeniden_indeksle(
    oturum: &mut gomme::GommeOturumu,
    a: &Ayarlar,
    boyut: usize,
    depo: &mut Option<depo::Depo>,
    ist: &Istatistik,
    sebep: &str,
) -> Result<()> {
    ist.indeksleniyor.store(true, SeqCst);
    let t = Instant::now();
    let sonuc = (|| -> Result<()> {
        let veri = rag::indeksle(oturum, &a.notlar, depo.as_ref(), |m| eprintln!("[indeks]   {m}"))?;
        let yeni = veri.parcalar.len() - veri.onbellekten;

        // Hiçbir şey değişmediyse diske yazmaya gerek yok
        let degismedi = depo.as_ref().is_some_and(|d| d.adet == veri.parcalar.len()) && yeni == 0;
        if !degismedi {
            // Windows'ta belleğe eşlenmiş (mmap) bir dosyanın üzerine yazılamaz:
            // önce eski eşlemeyi kapatıyoruz.
            *depo = None;
            depo::kaydet(&a.indeks, boyut, &veri.vektorler, &veri.parcalar)?;
            *depo = Some(depo::Depo::ac(&a.indeks)?);
        }
        ist.parca_sayisi.store(veri.parcalar.len(), SeqCst);
        eprintln!(
            "[indeks] ({sebep}) {} parça, {} yeni hesaplandı, {} önbellekten, {:.1} sn",
            veri.parcalar.len(),
            yeni,
            veri.onbellekten,
            t.elapsed().as_secs_f32()
        );
        Ok(())
    })();
    ist.indeksleniyor.store(false, SeqCst);
    sonuc
}

// ---------------------------------------------------------------------------
// Dosya izleyici
// ---------------------------------------------------------------------------

/// notlar/ klasörünü izler. Windows'ta altta `ReadDirectoryChangesW`, Linux'ta `inotify`
/// sistem çağrıları kullanılır: klasörü sürekli taramak (polling) yerine işletim sistemi
/// değişiklik olduğunda bizi haberdar eder.
fn dosya_izleyici_baslat(klasor: &std::path::Path, is_tx: Sender<Is>) -> Result<notify::RecommendedWatcher> {
    let (olay_tx, olay_rx) = mpsc::channel::<notify::Result<notify::Event>>();
    let mut izleyici = notify::recommended_watcher(olay_tx)?;
    izleyici.watch(klasor, notify::RecursiveMode::Recursive)?;

    thread::Builder::new().name("dosya-izleyici".into()).spawn(move || {
        while let Ok(olay) = olay_rx.recv() {
            if !ilgili_olay(&olay) {
                continue;
            }
            // Debounce: büyük bir PDF kopyalanırken onlarca "değişti" olayı gelir.
            // 2 saniye sessizlik olana kadar bekleyip TEK bir indeksleme başlatıyoruz.
            loop {
                match olay_rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(_) => continue,
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            eprintln!("[izleyici] notlar klasörü değişti, yeniden indeksleniyor");
            if is_tx.send(Is::Indeksle { sebep: "notlar klasörü değişti" }).is_err() {
                return;
            }
        }
    })?;
    Ok(izleyici)
}

fn ilgili_olay(olay: &notify::Result<notify::Event>) -> bool {
    match olay {
        Ok(e) => !e.kind.is_access() && e.paths.iter().any(|p| belge::desteklenir_mi(p)),
        Err(_) => false,
    }
}

/// Hata, karşı tarafın bağlantıyı kapatmasından mı kaynaklanıyor?
/// (Windows: WSAECONNRESET 10054 / WSAECONNABORTED 10053, Linux: EPIPE / ECONNRESET)
fn istemci_ayrildi_mi(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind::*;
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|io| matches!(io.kind(), ConnectionReset | ConnectionAborted | BrokenPipe))
}

fn kisalt(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.into() } else { format!("{}...", s.chars().take(n).collect::<String>()) }
}
