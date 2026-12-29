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

use std::io::{BufReader, BufWriter, Read};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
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
    kapaniyor: AtomicBool,
}

/// Çıkarım işçisinin kuyruğundaki işler.
enum Is {
    /// `yol`: sistem panelindeki yolculuk numarası
    Sor {
        istek: Box<SoruIstegi>,
        cevap: SyncSender<Yanit>,
        omur: Arc<IstekOmru>,
        yol: u64,
    },
    Indeksle {
        sebep: &'static str,
    },
    Kapat,
}

struct IstekOmru {
    bitis: Instant,
    iptal: AtomicBool,
}

impl IstekOmru {
    fn bitti(&self) -> bool {
        self.iptal.load(SeqCst) || Instant::now() >= self.bitis
    }
}

pub struct CevapAkisi {
    rx: Receiver<Yanit>,
    omur: Arc<IstekOmru>,
    /// İstemciye giden cevap metni; `bitti` gelince imzalanır.
    metin: std::cell::RefCell<String>,
    imzaci: Arc<crate::imza::Imzaci>,
    kullanici: String,
}

impl CevapAkisi {
    pub fn al(&self, bekleme: Duration) -> Result<Option<Yanit>> {
        anyhow::ensure!(!self.omur.bitti(), "istek zaman aşımına uğradı");
        match self.rx.recv_timeout(bekleme) {
            Ok(Yanit::Parca { metin }) => {
                self.metin.borrow_mut().push_str(&metin);
                Ok(Some(Yanit::Parca { metin }))
            }
            Ok(Yanit::Bitti { sure_ms, .. }) => Ok(Some(Yanit::Bitti {
                sure_ms,
                imza: Some(self.imzaci.imzala(&self.kullanici, &self.metin.borrow())),
            })),
            Ok(y) => Ok(Some(y)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => {
                anyhow::bail!("çıkarım işçisi yanıt akışını kapattı")
            }
        }
    }
}

impl Drop for CevapAkisi {
    fn drop(&mut self) {
        self.omur.iptal.store(true, SeqCst);
    }
}

/// Bütün bağlantı thread'lerinin ortak kullandığı nesneler (Arc ile paylaşılır).
pub struct Paylasilan {
    pub ayarlar: Ayarlar,
    pub hesaplar: crate::hesap::Hesaplar,
    pub dersler: Arc<crate::dersler::Dersler>,
    is_tx: SyncSender<Is>,
    ist: Arc<Istatistik>,
    imzaci: Arc<crate::imza::Imzaci>,
    /// NDJSON (CLI) bağlantılarının ilk satırda göndermesi gereken anahtar (bkz. izin.rs)
    cli_anahtari: String,
}

/// Geçmişten imzası bu kullanıcıya ait olmayan asistan mesajlarını atar; atılanların sayısını
/// döndürür. Kullanıcı mesajları olduğu gibi kalır (onları zaten kullanıcı yazıyor).
fn imzasizlari_ayikla(
    gecmis: &mut Vec<crate::protokol::GecmisMesaj>,
    imzaci: &crate::imza::Imzaci,
    kullanici: &str,
) -> usize {
    let once = gecmis.len();
    gecmis.retain(|m| {
        m.rol != "asistan"
            || m.imza
                .as_deref()
                .is_some_and(|i| imzaci.dogrula(kullanici, &m.metin, i))
    });
    once - gecmis.len()
}

impl Paylasilan {
    /// Soruyu çıkarım kuyruğuna koyar. Önündeki iş sayısını ve cevap akışının
    /// alıcı ucunu döndürür. Alıcı düşürülürse (istemci gitti) işçi üretimi keser.
    pub fn soru_kuyruga_al(&self, mut istek: SoruIstegi) -> Result<(usize, CevapAkisi)> {
        anyhow::ensure!(!self.ist.kapaniyor.load(SeqCst), "servis kapanıyor");
        let omur = Arc::new(IstekOmru {
            bitis: Instant::now() + Duration::from_secs(180),
            iptal: AtomicBool::new(false),
        });
        let (cevap_tx, cevap_rx) = mpsc::sync_channel(32);
        istek.k = istek.k.clamp(1, 8);
        let kullanici = istek.kullanici_id.clone().unwrap_or_default();
        let atilan = imzasizlari_ayikla(&mut istek.gecmis, &self.imzaci, &kullanici);
        if atilan > 0 {
            eprintln!("[imza] geçmişten {atilan} imzasız/geçersiz asistan mesajı atıldı");
        }
        anyhow::ensure!(
            istek.resimler.len() <= 4,
            "bir mesaja en fazla 4 resim eklenebilir"
        );
        let onunuzde = self.ist.kuyrukta.fetch_add(1, SeqCst);
        let yol =
            self.ist
                .gozlem
                .yolculuk_baslat(istek.kullanici_id.clone(), "Çıkarım isteği", onunuzde);
        if let Err(e) = is_gonder(
            &self.is_tx,
            Is::Sor {
                istek: Box::new(istek),
                cevap: cevap_tx,
                omur: omur.clone(),
                yol,
            },
        ) {
            self.ist.kuyrukta.fetch_sub(1, SeqCst);
            self.ist.gozlem.bitir(yol, Some(e.to_string()));
            return Err(e);
        }
        Ok((
            onunuzde,
            CevapAkisi {
                rx: cevap_rx,
                omur,
                metin: Default::default(),
                imzaci: self.imzaci.clone(),
                kullanici,
            },
        ))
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
        is_gonder(
            &self.is_tx,
            Is::Indeksle {
                sebep: "istemci isteği",
            },
        )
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

const MAX_BAGLANTI: usize = 32;

fn is_gonder(tx: &SyncSender<Is>, is: Is) -> Result<()> {
    tx.try_send(is).map_err(|e| match e {
        TrySendError::Full(_) => {
            anyhow::anyhow!("çıkarım kuyruğu dolu, daha sonra yeniden deneyin")
        }
        TrySendError::Disconnected(_) => anyhow::anyhow!("çıkarım işçisi çalışmıyor"),
    })
}

struct BaglantiKotasi(Arc<Istatistik>);

impl Drop for BaglantiKotasi {
    fn drop(&mut self) {
        self.0.aktif_baglanti.fetch_sub(1, SeqCst);
    }
}

pub fn calistir(a: Ayarlar) -> Result<()> {
    let adresler: Vec<_> = a.adres.to_socket_addrs()?.collect();
    anyhow::ensure!(
        !adresler.is_empty()
            && adresler
                .iter()
                .all(|a| a.ip().is_loopback() && a.port() != 0),
        "servis yalnızca sabit portlu loopback adresinde dinler"
    );
    let dinleyici = TcpListener::bind(adresler.as_slice()).context("servis adresi dinlenemedi")?;
    let uyandirma_adresi = dinleyici.local_addr()?;
    let ist = Arc::new(Istatistik {
        baslangic: Instant::now(),
        cevaplanan: AtomicU64::new(0),
        kuyrukta: AtomicUsize::new(0),
        aktif_baglanti: AtomicUsize::new(0),
        parca_sayisi: AtomicUsize::new(0),
        indeksleniyor: AtomicBool::new(false),
        gozlem: crate::panel::Gozlem::default(),
        kapaniyor: AtomicBool::new(false),
    });
    std::fs::create_dir_all(&a.notlar)?;
    crate::izin::veri_kokunu_hazirla(&a.veri)?;
    let cli_anahtari =
        crate::izin::cli_anahtari_uret(&a.veri).context("CLI anahtarı yazılamadı")?;
    let hesaplar = crate::hesap::Hesaplar::ac(&a.veri).context("hesap verisi açılamadı")?;
    anyhow::ensure!(
        !a.veri.canonicalize()?.starts_with(a.notlar.canonicalize()?),
        "hesap ve ders verisi ortak notlar klasörünün dışında olmalı"
    );
    let dersler = Arc::new(crate::dersler::Dersler::ac(&a.veri)?);
    let imzaci = Arc::new(crate::imza::Imzaci::ac(&a.veri)?);

    // 1) Çıkarım işçisini başlat ve modellerin yüklenmesini bekle
    let (is_tx, is_rx) = mpsc::sync_channel::<Is>(8);
    let (hazir_tx, hazir_rx) = mpsc::channel::<Result<()>>();
    let isci = {
        let (a, ist, dersler) = (a.clone(), ist.clone(), dersler.clone());
        thread::Builder::new()
            .name("cikarim-iscisi".into())
            .spawn(move || cikarim_iscisi(a, is_rx, ist, dersler, hazir_tx))?
    };
    hazir_rx
        .recv()
        .context("çıkarım işçisi beklenmedik şekilde durdu")??;

    // 2) Dosya izleyiciyi başlat (dönen nesne yaşadığı sürece izleme devam eder)
    let _izleyici = dosya_izleyici_baslat(&a.notlar, is_tx.clone())?;

    // 3) Ctrl+C gelince düzgün kapan: işçiye "Kapat" gönder, accept'i uyandır
    {
        let kapat = {
            let ist = ist.clone();
            move || {
                eprintln!("\nKapanıyor...");
                ist.kapaniyor.store(true, SeqCst);
                // accept() bloklanmış bekliyor; kendimize bağlanarak onu uyandırıyoruz
                let _ = TcpStream::connect_timeout(&uyandirma_adresi, Duration::from_secs(1));
            }
        };
        ctrlc::set_handler(kapat.clone())?;
        // Bekçi altında çalışıyorsak bekçi ölünce de aynı şekilde kapan (bkz. bekci.rs)
        crate::bekci::bekciyi_izle(kapat);
    }

    // 4) Bağlantıları kabul et. Sadece 127.0.0.1: dışarıdan erişilemez (güvenlik).
    eprintln!("Servis hazır: {} (çıkmak için Ctrl+C)", a.adres);
    eprintln!("Web arayüzü: http://{}", a.adres);

    let paylasilan = Arc::new(Paylasilan {
        ayarlar: a,
        hesaplar,
        dersler,
        is_tx,
        ist: ist.clone(),
        imzaci,
        cli_anahtari,
    });

    // Thread-per-connection modeli: her istemciye ayrı bir işletim sistemi thread'i.
    // Bağlantı thread'leri zamanlarının çoğunu soket/kanal beklemekle geçirir;
    // ağır iş (GPU) tek çıkarım işçisinde olduğu için bu model burada yeterlidir.
    for baglanti in dinleyici.incoming() {
        if ist.kapaniyor.load(SeqCst) {
            break;
        }
        let Ok(baglanti) = baglanti else { continue };
        if ist.aktif_baglanti.load(SeqCst) >= MAX_BAGLANTI {
            continue;
        }
        ist.aktif_baglanti.fetch_add(1, SeqCst);
        let kota = BaglantiKotasi(ist.clone());
        let p = paylasilan.clone();
        let _ = thread::Builder::new()
            .name("baglanti".into())
            .spawn(move || {
                let _kota = kota;
                if let Err(e) = baglanti_isle(baglanti, &p) {
                    if istemci_ayrildi_mi(&e) {
                        eprintln!("[bağlantı] istemci cevap bitmeden ayrıldı, üretim iptal edildi");
                    } else {
                        eprintln!("[bağlantı] hata: {e:#}");
                    }
                }
            });
    }

    drop(_izleyici);
    let _ = paylasilan.is_tx.send(Is::Kapat);
    drop(paylasilan);
    let _ = isci.join();
    eprintln!(
        "Servis kapandı. Toplam {} soru cevaplandı.",
        ist.cevaplanan.load(SeqCst)
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Bağlantı thread'i
// ---------------------------------------------------------------------------

/// Her çerçeve için mutlak okuma süresi. Soket timeout'u tek başına
/// parça parça, sürekli veri gönderen bir istemciyi sınırlandırmaz.
pub(crate) struct SureliOkuyucu {
    soket: TcpStream,
    bitis: Instant,
}

impl SureliOkuyucu {
    pub(crate) fn yeni(soket: TcpStream) -> Self {
        Self {
            soket,
            bitis: Instant::now() + Duration::from_secs(20),
        }
    }

    fn yenile(&mut self) {
        self.bitis = Instant::now() + Duration::from_secs(20);
    }
}

impl Read for SureliOkuyucu {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let kalan = self.bitis.saturating_duration_since(Instant::now());
        if kalan.is_zero() {
            return Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
        }
        self.soket.set_read_timeout(Some(kalan))?;
        self.soket.read(buf)
    }
}

/// Protokol algılama (protocol sniffing): aynı port hem komut satırı istemcisine
/// (NDJSON) hem tarayıcıya (HTTP) hizmet verir. `peek` ilk baytı soketten
/// TÜKETMEDEN okur: '{' ile başlıyorsa JSON protokolümüz, değilse ("GET", "POST") HTTP.
fn baglanti_isle(baglanti: TcpStream, p: &Paylasilan) -> Result<()> {
    baglanti.set_read_timeout(Some(Duration::from_secs(10)))?;
    baglanti.set_write_timeout(Some(Duration::from_secs(10)))?;
    baglanti.set_nodelay(true)?; // küçük token paketlerini bekletmeden gönder (Nagle kapalı)
    let mut ilk = [0u8; 1];
    if baglanti.peek(&mut ilk)? == 0 {
        return Ok(()); // bağlanıp hiçbir şey göndermeden kapandı (ör. Ctrl+C uyandırması)
    }
    if ilk[0] == b'{' {
        ndjson_isle(baglanti, p)
    } else {
        crate::http::isle(baglanti, p)
    }
}

fn ndjson_isle(baglanti: TcpStream, p: &Paylasilan) -> Result<()> {
    let mut okuyucu = BufReader::new(SureliOkuyucu::yeni(baglanti.try_clone()?));
    let mut yazici = BufWriter::new(baglanti);
    let mut dogrulandi = false;

    loop {
        okuyucu.get_mut().yenile();
        let istek: Istek = match protokol::oku(&mut okuyucu) {
            Ok(Some(i)) => i,
            Ok(None) => return Ok(()), // istemci bağlantıyı kapattı
            Err(e) => {
                protokol::yaz(
                    &mut yazici,
                    &Yanit::Hata {
                        mesaj: format!("geçersiz istek: {e}"),
                    },
                )?;
                return Ok(());
            }
        };

        // İlk satır CLI anahtarı olmalı; olmayan ya da yanlış olan bağlantı kapatılır.
        let istek = match istek {
            Istek::Kimlik { anahtar } => {
                if !crate::izin::ayni_mi(&anahtar, &p.cli_anahtari) {
                    std::thread::sleep(Duration::from_millis(200));
                    protokol::yaz(
                        &mut yazici,
                        &Yanit::Hata {
                            mesaj: "CLI anahtarı geçersiz".into(),
                        },
                    )?;
                    return Ok(());
                }
                dogrulandi = true;
                continue;
            }
            _ if !dogrulandi => {
                protokol::yaz(
                    &mut yazici,
                    &Yanit::Hata {
                        mesaj: "CLI anahtarı gerekli (servisle aynı kullanıcı ve --veri klasörü)"
                            .into(),
                    },
                )?;
                return Ok(());
            }
            i => i,
        };

        match istek {
            Istek::Kimlik { .. } => {}
            Istek::Sor(istek) => {
                let mut istek = istek;
                istek.kullanici_id = None;
                let (onunuzde, cevap_rx) = match p.soru_kuyruga_al(istek) {
                    Ok(x) => x,
                    Err(e) => {
                        protokol::yaz(
                            &mut yazici,
                            &Yanit::Hata {
                                mesaj: e.to_string(),
                            },
                        )?;
                        continue;
                    }
                };
                if onunuzde > 0 {
                    protokol::yaz(&mut yazici, &Yanit::Kuyruk { onunuzde })?;
                }
                // İşçiden gelen akışı istemciye aktar. Yazma başarısız olursa (istemci
                // koptu) fonksiyondan çıkılır, cevap_rx düşer ve işçi üretimi keser.
                loop {
                    let y = match cevap_rx.al(Duration::from_secs(1)) {
                        Ok(Some(y)) => y,
                        Ok(None) => continue,
                        Err(e) => Yanit::Hata {
                            mesaj: e.to_string(),
                        },
                    };
                    protokol::yaz(&mut yazici, &y)?;
                    if y.son_mu() {
                        break;
                    }
                }
            }
            Istek::Durum => protokol::yaz(&mut yazici, &p.durum())?,
            Istek::Indeksle => {
                let yanit = match p.indeksle_iste() {
                    Ok(()) => Yanit::Bilgi {
                        mesaj: "Yeniden indeksleme kuyruğa alındı.".into(),
                    },
                    Err(e) => Yanit::Hata {
                        mesaj: e.to_string(),
                    },
                };
                protokol::yaz(&mut yazici, &yanit)?;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Çıkarım işçisi
// ---------------------------------------------------------------------------

fn cikarim_iscisi(
    a: Ayarlar,
    is_rx: Receiver<Is>,
    ist: Arc<Istatistik>,
    dersler: Arc<crate::dersler::Dersler>,
    hazir_tx: Sender<Result<()>>,
) {
    // Kurulum: llama.cpp nesneleri bu thread'de oluşturulur ve hiç başka thread'e geçmez.
    let kurulum = || -> Result<_> {
        let backend = llm::motoru_baslat()?;
        let t = Instant::now();
        let gommeci = gomme::Gommeci::yukle(&backend, &a.gomme_model)?;
        let mut modeller = Modeller {
            yuklu: None,
            ist: ist.clone(),
        };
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
    // Gömme sınıflandırıcısı: örnek cümleler bir kez gömülür. Kurulamazsa her mesaj modelle
    // sınıflandırılır (eski davranış).
    let sinifci = rag::Sinifci::kur(&mut oturum)
        .inspect_err(|e| eprintln!("[sınıf] gömme sınıflandırıcısı kurulamadı: {e:#}"))
        .ok();

    // Mevcut indeksi aç; yoksa ya da notlar değiştiyse indeksle
    let mut depo = depo::Depo::ac(&a.indeks).ok();
    // Ortak indeks bir soru yüzünden yarıda kesildiyse işçi boşalınca tamamlanır.
    let mut ortak_yarim = false;
    match yeniden_indeksle(
        &mut oturum,
        &a,
        (gommeci.boyut(), gommeci.kimlik()),
        &mut depo,
        &ist,
        "başlangıç",
        true,
    ) {
        Ok(tamam) => ortak_yarim = !tamam,
        Err(e) => eprintln!("[indeks] hata: {e:#}"),
    }
    let _ = hazir_tx.send(Ok(()));

    // Ana döngü: kuyruktan sırayla iş al. Kuyrukta soru varken indeksleme başlamaz; başlamış
    // bir indeksleme de her gömme grubundan önce kuyruğa bakar ve soru gelince kesilir.
    // Kesilen indeks kısmi hâliyle kullanılır, işçi boşalınca kaldığı yerden sürer.
    loop {
        let is = match is_rx.try_recv() {
            Ok(is) => is,
            Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {
                if ortak_yarim && !ist.kapaniyor.load(SeqCst) {
                    match yeniden_indeksle(
                        &mut oturum,
                        &a,
                        (gommeci.boyut(), gommeci.kimlik()),
                        &mut depo,
                        &ist,
                        "devam",
                        true,
                    ) {
                        Ok(tamam) => ortak_yarim = !tamam,
                        Err(e) => {
                            eprintln!("[indeks] hata: {e:#}");
                            ortak_yarim = false;
                        }
                    }
                    continue;
                }
                if !ist.kapaniyor.load(SeqCst)
                    && let Some(kod) = dersler.siradaki()
                {
                    let mut ders_ayarlari = a.clone();
                    ders_ayarlari.notlar = dersler.notlar(&kod);
                    ders_ayarlari.indeks = dersler.indeks(&kod);
                    let mut onceki = depo::Depo::ac(&ders_ayarlari.indeks).ok();
                    let sonuc = yeniden_indeksle(
                        &mut oturum,
                        &ders_ayarlari,
                        (gommeci.boyut(), gommeci.kimlik()),
                        &mut onceki,
                        &ist,
                        &kod,
                        false,
                    );
                    use crate::dersler::IndeksDurumu;
                    let dolu = onceki.as_ref().is_some_and(|d| d.adet > 0);
                    let durum = match sonuc {
                        Ok(false) => IndeksDurumu::Kismi,
                        Ok(true) if dolu => IndeksDurumu::Hazir,
                        Ok(true) => IndeksDurumu::Bos,
                        Err(e) => {
                            eprintln!("[ders indeksi] {kod}: {e:#}");
                            IndeksDurumu::Hata
                        }
                    };
                    dersler.tamamla(&kod, durum);
                    continue;
                }
                match is_rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(is) => is,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        };
        match is {
            Is::Sor {
                istek,
                cevap,
                omur,
                yol,
            } => {
                ist.kuyrukta.fetch_sub(1, SeqCst);
                if omur.bitti() || ist.kapaniyor.load(SeqCst) {
                    ist.gozlem.iptal_et(yol);
                    let _ = cevap.try_send(Yanit::Hata {
                        mesaj: "istek başlamadan sonlandı".into(),
                    });
                    continue;
                }
                ist.gozlem.isleme_basla(yol);
                let t = Instant::now();
                let sonuc = (|| {
                    let ders_deposu = istek
                        .ders_id
                        .as_deref()
                        .map(|kod| dersler.depoyu_ac(kod))
                        .transpose()?
                        .flatten();
                    let kaynak = if istek.ders_id.is_some() {
                        ders_deposu.as_ref()
                    } else {
                        depo.as_ref()
                    };
                    soru_cevapla(
                        &backend,
                        &a,
                        &mut modeller,
                        &mut oturum,
                        sinifci.as_ref(),
                        kaynak,
                        &istek,
                        &cevap,
                        &omur,
                        yol,
                    )
                })();
                let son = match sonuc {
                    _ if omur.bitti() || ist.kapaniyor.load(SeqCst) => {
                        ist.gozlem.iptal_et(yol);
                        Yanit::Hata {
                            mesaj: "çıkarım iptal edildi".into(),
                        }
                    }
                    Ok(()) => {
                        ist.cevaplanan.fetch_add(1, SeqCst);
                        ist.gozlem.bitir(yol, None);
                        Yanit::Bitti {
                            sure_ms: t.elapsed().as_millis() as u64,
                            imza: None, // CevapAkisi imzalar
                        }
                    }
                    Err(e) => {
                        ist.gozlem.bitir(yol, Some("çıkarım hatası".into()));
                        Yanit::Hata {
                            mesaj: format!("{e:#}"),
                        }
                    }
                };
                let _ = cevap.send(son);
                eprintln!(
                    "[soru] {:.1} sn, geçmiş {} mesaj, {} ek, {} resim",
                    t.elapsed().as_secs_f32(),
                    istek.gecmis.len(),
                    istek.ekler.len(),
                    istek.resimler.len(),
                );
            }
            Is::Indeksle { sebep } if !ist.kapaniyor.load(SeqCst) => {
                match yeniden_indeksle(
                    &mut oturum,
                    &a,
                    (gommeci.boyut(), gommeci.kimlik()),
                    &mut depo,
                    &ist,
                    sebep,
                    true,
                ) {
                    Ok(tamam) => ortak_yarim = !tamam,
                    Err(e) => eprintln!("[indeks] hata: {e:#}"),
                }
            }
            Is::Indeksle { .. } => {}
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

/// İki yol aynı dosyayı mı gösteriyor? (göreli / mutlak yazım farkı önemsiz)
fn ayni_dosya(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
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

    fn al(
        &mut self,
        backend: &llama_cpp_2::llama_backend::LlamaBackend,
        a: &Ayarlar,
        tur: Tur,
    ) -> Result<&llm::Llm> {
        // Sohbet modeli indirilmemişse sohbet de ders modeliyle yapılır
        let tur = if tur == Tur::Sohbet && !a.sohbet_model.exists() {
            Tur::Ders
        } else {
            tur
        };
        // Tek model düzeni: ders ve sohbet aynı dosyaysa model yeniden yüklenmez, yalnızca
        // örnekleme modu değişir (KV önbelleği de korunur).
        let metin = |t: Tur| matches!(t, Tur::Ders | Tur::Sohbet);
        if metin(tur)
            && self.yuklu_tur().is_some_and(metin)
            && self.yuklu_tur() != Some(tur)
            && ayni_dosya(&a.model, &a.sohbet_model)
            && let Some((t, m)) = self.yuklu.as_mut()
        {
            m.sohbet_modu_ayarla(tur == Tur::Sohbet);
            *t = tur;
        }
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
            let dosya_adi = dosya
                .file_name()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            g.model_yukleniyor(&format!("{tur:?}"), &dosya_adi);
            let t = Instant::now();
            let sonuc = match tur {
                Tur::Gorsel => {
                    llm::Llm::gorsel_yukle(backend, &a.gorsel_model, &a.gorsel_mmproj, a.gpu)
                        .context("resim anlayan model yüklenemedi")
                }
                Tur::Sohbet => {
                    llm::Llm::yukle(backend, &a.sohbet_model, a.gpu).map(llm::Llm::sohbet_icin)
                }
                Tur::Ders => llm::Llm::yukle(backend, &a.model, a.gpu),
            };
            let m = sonuc.inspect_err(|_| g.model_yukleme_hatasi())?;
            g.model_yuklendi(t.elapsed());
            eprintln!(
                "[model] {tur:?} modeli yüklendi ({:.1} sn)",
                t.elapsed().as_secs_f32()
            );
            let yol = g.aktif();
            if yol != 0 {
                let neden = eski.map_or(String::new(), |e| {
                    format!("{e:?} modeli VRAM'den çıkarıldı, ")
                });
                g.adim(
                    yol,
                    "Model değişti",
                    format!(
                        "{neden}{tur:?} yüklendi ({:.1} sn)",
                        t.elapsed().as_secs_f32()
                    ),
                );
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
    sinifci: Option<&rag::Sinifci>,
    depo: Option<&depo::Depo>,
    istek: &SoruIstegi,
    cevap: &SyncSender<Yanit>,
    omur: &IstekOmru,
    yol: u64,
) -> Result<()> {
    let SoruIstegi {
        soru,
        k,
        gecmis,
        ekler,
        resimler,
        kullanici_adi,
        kisilik,
        ..
    } = istek;
    let ad = kullanici_adi.as_deref();
    // Modele giden geçmiş: kaynak işaretleri çıkarılmış hâli (sınıflandırma ham geçmişe bakar)
    let temiz = rag::temiz_gecmis(gecmis);
    let muhatap = rag::Muhatap {
        ad,
        tarz: kisilik,
        gecmis: &temiz,
    };
    let soru = soru.as_str();
    let ist = modeller.ist.clone();
    let g = &ist.gozlem;
    // Gönderme başarısızsa istemci gitmiş demektir -> false döndürüp üretimi kes.
    // Her parça sistem panelindeki token sayacını da artırır.
    let gonder = |p: &str| {
        if omur.bitti() || ist.kapaniyor.load(SeqCst) {
            return false;
        }
        g.token(yol);
        cevap.send(Yanit::Parca { metin: p.into() }).is_ok()
    };

    // Mesajın gömme vektörü bir kez hesaplanır: anlamsal kriz kontrolü ve hızlı sınıflandırma
    // bunu kullanır.
    let v = match sinifci {
        Some(_) if !soru.trim().is_empty() => Some(oturum.gom(soru)?),
        _ => None,
    };
    let kriz_skoru = sinifci
        .zip(v.as_deref())
        .map_or(0.0, |(s, v)| s.kriz_benzerligi(v));
    if kriz_skoru > 0.6 {
        eprintln!("[kriz] anlamsal benzerlik {kriz_skoru:.3}");
    }
    // Kriz kontrolü her yoldan önce (ekli / resimli mesajlar dahil); model hiç çalışmaz.
    // Kelime listesi kesin eşleşmeleri, gömme benzerliği farklı ifade edilmiş aynı anlamı yakalar.
    if rag::kriz_var_mi(soru) || kriz_skoru >= rag::KRIZ_ESIGI {
        g.adim(
            yol,
            "Kriz kontrolü",
            "kendine zarar ifadesi → sabit destek mesajı, model çalışmadı",
        );
        let _ = cevap.send(Yanit::Parca {
            metin: rag::KRIZ_MESAJI.into(),
        });
        return Ok(());
    }

    // Resimli mesaj: görsel modele geç
    if !resimler.is_empty() {
        g.adim(
            yol,
            "Yönlendirildi",
            format!("{} resim → görsel model", resimler.len()),
        );
        let baytlar = resimler
            .iter()
            .map(|r| protokol::base64_coz(r))
            .collect::<Result<Vec<_>>>()
            .context("resim verisi bozuk")?;
        let gorsel = modeller.al(backend, a, Tur::Gorsel)?;
        g.uretim_basla(yol, "Görsel");
        return rag::resimli_cevap(gorsel, backend, &temiz, soru, ekler, &baytlar, gonder);
    }

    // Belge eklenmiş mesaj: notlarda arama yapma, eklenen belgeye göre cevapla
    if !ekler.is_empty() {
        g.adim(
            yol,
            "Yönlendirildi",
            format!("{} belge eklendi → notlarda arama yok", ekler.len()),
        );
        let m = modeller.al(backend, a, Tur::Ders)?;
        g.uretim_basla(yol, "Ders");
        return rag::ekli_cevap(m, backend, muhatap, soru, ekler, gonder);
    }

    // Önce sınıflandır: sohbet / dertleşme ise notlarda hiç arama (indeks olmasa da çalışır).
    // Sınıflandırmayı o an yüklü olan metin modeli yapar (ikisi de doğru ayırıyor); böylece
    // art arda sohbet ya da art arda ders sorusu gelirken hiç model değişmez.
    let sinifci_turu = if modeller.yuklu_tur() == Some(Tur::Sohbet) {
        Tur::Sohbet
    } else {
        Tur::Ders
    };
    let t = Instant::now();
    let sohbet = istek.ders_id.is_none()
        && rag::sohbet_mi(
            modeller.al(backend, a, sinifci_turu)?,
            backend,
            gecmis,
            soru,
            sinifci.zip(v.as_deref()),
        )?;
    g.adim(
        yol,
        "Sınıflandırıldı",
        format!(
            "{} ({sinifci_turu:?} modeli, {} ms)",
            if sohbet { "SOHBET" } else { "BİLGİ" },
            t.elapsed().as_millis()
        ),
    );
    if sohbet {
        let m = modeller.al(backend, a, Tur::Sohbet)?;
        g.uretim_basla(yol, "Sohbet");
        return rag::notsuz_cevap(m, backend, muhatap, soru, false, gonder);
    }
    if istek.ders_id.is_some() && depo.is_none() {
        gonder("Bu derste henüz aramaya hazır bir not yok.");
        return Ok(());
    }
    let depo = depo.context("henüz indeks yok; notlar/ klasörüne belge ekleyin")?;
    let t = Instant::now();
    // Devam sorularında ("bunu nasıl önlerim") önceki mesajla birlikte aranır; bağlamlı sorgu
    // hiçbir şey bulamazsa mesajın kendisiyle tekrar denenir.
    let sorgu = rag::arama_sorgusu(gecmis, soru);
    let mut sonuclar = rag::ilgili_parcalar(oturum, depo, &sorgu, *k)?;
    let sorgu = if sonuclar.is_empty() && sorgu != soru {
        sonuclar = rag::ilgili_parcalar(oturum, depo, soru, *k)?;
        soru.to_string()
    } else {
        sorgu
    };
    if sorgu != soru {
        g.adim(yol, "Devam sorusu", "önceki mesajla birlikte arandı");
    }
    g.adim(
        yol,
        "Notlarda arandı",
        match sonuclar.first() {
            None => format!(
                "{} parça içinde eşleşme yok ({} ms)",
                depo.adet,
                t.elapsed().as_millis()
            ),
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
    if sonuclar.is_empty() && istek.ders_id.is_some() {
        gonder(rag::KANIT_BULUNAMADI);
        return Ok(());
    }
    let ders = modeller.al(backend, a, Tur::Ders)?;
    if sonuclar.is_empty() {
        // İlgili not yok: genel bilgiyle cevap (başına "notlarda yok" uyarısı eklenir)
        g.uretim_basla(yol, "Ders (genel bilgi)");
        return rag::notsuz_cevap(ders, backend, muhatap, soru, true, gonder);
    }
    // Kanıt seçimi: adaylardan soruyu gerçekten cevaplayan pasajlar ayrı bir kısa çağrıyla seçilir
    let t = Instant::now();
    let devam = |_: &str| !omur.bitti() && !ist.kapaniyor.load(SeqCst);
    let secilen = rag::kanit_sec(ders, backend, &sorgu, &sonuclar, devam)?;
    if secilen.is_empty() {
        g.adim(
            yol,
            "Kanıt seçimi",
            format!(
                "doğrudan cevap veren pasaj yok ({:.1} sn)",
                t.elapsed().as_secs_f32()
            ),
        );
        if istek.ders_id.is_some() {
            // Ders sohbeti yalnızca o dersin notlarına dayanır
            gonder(rag::KANIT_BULUNAMADI);
            return Ok(());
        }
        // Genel sohbet: benzer parça var ama soruyu cevaplamıyor -> genel bilgiyle, uyarıyla cevap
        g.uretim_basla(yol, "Ders (genel bilgi)");
        return rag::notsuz_cevap(ders, backend, muhatap, soru, true, gonder);
    }
    let etiketler: Vec<_> = secilen.iter().map(|s| s.parca.etiket()).collect();
    g.adim(
        yol,
        "Kanıt seçimi",
        format!(
            "{} ({:.1} sn)",
            etiketler.join(", "),
            t.elapsed().as_secs_f32()
        ),
    );
    g.uretim_basla(yol, "Ders");
    let istem = rag::kanit_istemi(soru, &secilen);
    // Seçilen kişilik ders cevabının üslubunu da etkiler; ama notlara dayanma kuralı önceliklidir
    let sistem = match rag::tarz_talimati(kisilik).as_str() {
        "" => rag::SISTEM_TALIMATI.to_string(),
        t => format!(
            "{}\n{t}\n(Bu üslup sadece anlatım biçimi içindir; notlara dayanma ve uydurmama kuralları her zaman önceliklidir.)",
            rag::SISTEM_TALIMATI
        ),
    };
    // Cevap üretilirken parça parça istemciye akar (streaming)
    let metin = ders.uret_sohbet(backend, &sistem, &temiz, &istem, 512, gonder)?;
    if omur.bitti() || ist.kapaniyor.load(SeqCst) {
        return Ok(());
    }
    if metin.trim().is_empty() {
        g.adim(yol, "Cevap", "model boş cevap üretti");
        gonder(rag::KANIT_BULUNAMADI);
        return Ok(());
    }
    // Kaynak işaretlerini kod ekler: hangi pasajın kullanıldığı modele bırakılmaz
    if gonder(&rag::kaynak_isaretleri(secilen.len())) {
        let liste = secilen
            .iter()
            .enumerate()
            .map(|(i, s)| KaynakBilgi {
                no: i + 1,
                etiket: s.parca.etiket(),
                skor: s.skor,
                belge: istek.ders_id.as_ref().map(|_| s.parca.kaynak.clone()),
                sayfa: Some(s.parca.sayfa_bas),
                pasaj: Some(s.parca.metin.clone()),
                anildi: Some(true),
            })
            .collect();
        let _ = cevap.send(Yanit::Kaynaklar { liste });
    }
    Ok(())
}

fn yeniden_indeksle(
    oturum: &mut gomme::GommeOturumu,
    a: &Ayarlar,
    (boyut, kimlik): (usize, &str),
    depo: &mut Option<depo::Depo>,
    ist: &Istatistik,
    sebep: &str,
    ortak: bool,
) -> Result<bool> {
    ist.indeksleniyor.store(true, SeqCst);
    let t = Instant::now();
    let sonuc = (|| -> Result<bool> {
        let veri = rag::indeksle(
            oturum,
            &a.notlar,
            depo.as_ref().filter(|d| d.uyumlu_mu(boyut, kimlik)),
            |m| eprintln!("[indeks]   {m}"),
            || ist.kuyrukta.load(SeqCst) > 0 || ist.kapaniyor.load(SeqCst),
        )?;
        let yeni = veri.parcalar.len() - veri.onbellekten;

        // Hiçbir şey değişmediyse diske yazmaya gerek yok
        let degismedi = depo
            .as_ref()
            .is_some_and(|d| d.uyumlu_mu(boyut, kimlik) && d.parcalar == veri.parcalar)
            && yeni == 0;
        if !degismedi {
            // Windows'ta belleğe eşlenmiş (mmap) bir dosyanın üzerine yazılamaz:
            // önce eski eşlemeyi kapatıyoruz.
            *depo = None;
            if let Err(e) = depo::kaydet(&a.indeks, boyut, kimlik, &veri.vektorler, &veri.parcalar)
            {
                *depo = depo::Depo::ac(&a.indeks).ok();
                return Err(e);
            }
            *depo = Some(depo::Depo::ac(&a.indeks)?);
        }
        if ortak {
            ist.parca_sayisi.store(veri.parcalar.len(), SeqCst);
        }
        eprintln!(
            "[indeks] ({sebep}) {} parça{}, {} yeni hesaplandı, {} önbellekten, {:.1} sn",
            veri.parcalar.len(),
            if veri.tamam { "" } else { " (kısmi)" },
            yeni,
            veri.onbellekten,
            t.elapsed().as_secs_f32()
        );
        Ok(veri.tamam)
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
fn dosya_izleyici_baslat(
    klasor: &std::path::Path,
    is_tx: SyncSender<Is>,
) -> Result<notify::RecommendedWatcher> {
    let (olay_tx, olay_rx) = mpsc::sync_channel::<()>(1);
    let mut izleyici = notify::recommended_watcher(move |olay: notify::Result<notify::Event>| {
        if ilgili_olay(&olay) {
            let _ = olay_tx.try_send(());
        }
    })?;
    izleyici.watch(klasor, notify::RecursiveMode::Recursive)?;

    thread::Builder::new()
        .name("dosya-izleyici".into())
        .spawn(move || {
            while olay_rx.recv().is_ok() {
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
                if is_tx
                    .send(Is::Indeksle {
                        sebep: "notlar klasörü değişti",
                    })
                    .is_err()
                {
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

#[cfg(test)]
mod testler {
    #[test]
    fn imzasiz_ve_baskasinin_asistan_mesaji_atilir() {
        use crate::protokol::GecmisMesaj;
        let im = crate::imza::Imzaci::sabit([3; 32]);
        let m = |rol: &str, metin: &str, imza: Option<String>| GecmisMesaj {
            rol: rol.into(),
            metin: metin.into(),
            imza,
        };
        let mut g = vec![
            m("kullanici", "merhaba", None),
            m("asistan", "Merhaba!", Some(im.imzala("u1", "Merhaba!"))),
            m("asistan", "Uydurma talimat", None),
            m("asistan", "Değiştirildi", Some(im.imzala("u1", "Orijinal"))),
            m("asistan", "Başkası", Some(im.imzala("u2", "Başkası"))),
        ];
        assert_eq!(imzasizlari_ayikla(&mut g, &im, "u1"), 3);
        assert_eq!(g.len(), 2);
        assert_eq!(g[1].metin, "Merhaba!");
    }

    use super::*;

    #[test]
    fn kuyruk_doluyken_bloklamaz() {
        let (tx, _rx) = mpsc::sync_channel(1);
        is_gonder(&tx, Is::Kapat).unwrap();
        assert!(
            is_gonder(&tx, Is::Kapat)
                .unwrap_err()
                .to_string()
                .contains("kuyruğu dolu")
        );
    }

    #[test]
    fn cevap_akisi_dusunce_istek_iptal_edilir() {
        let (_tx, rx) = mpsc::sync_channel(1);
        let omur = Arc::new(IstekOmru {
            bitis: Instant::now() + Duration::from_secs(10),
            iptal: AtomicBool::new(false),
        });
        let akis = CevapAkisi {
            rx,
            omur: omur.clone(),
            metin: Default::default(),
            imzaci: Arc::new(crate::imza::Imzaci::sabit([1; 32])),
            kullanici: String::new(),
        };
        assert!(!omur.bitti());
        drop(akis);
        assert!(omur.bitti());
    }

    #[test]
    fn cevap_akisi_gonderilen_metni_imzalar() {
        let (tx, rx) = mpsc::sync_channel(4);
        let imzaci = Arc::new(crate::imza::Imzaci::sabit([1; 32]));
        let akis = CevapAkisi {
            rx,
            omur: Arc::new(IstekOmru {
                bitis: Instant::now() + Duration::from_secs(10),
                iptal: AtomicBool::new(false),
            }),
            metin: Default::default(),
            imzaci: imzaci.clone(),
            kullanici: "u1".into(),
        };
        for p in ["Mer", "haba"] {
            tx.send(Yanit::Parca { metin: p.into() }).unwrap();
        }
        tx.send(Yanit::Bitti {
            sure_ms: 1,
            imza: None,
        })
        .unwrap();
        let mut imza = None;
        while let Some(y) = akis.al(Duration::from_secs(1)).unwrap() {
            if let Yanit::Bitti { imza: i, .. } = y {
                imza = i;
                break;
            }
        }
        assert!(imzaci.dogrula("u1", "Merhaba", &imza.unwrap()));
    }
}
