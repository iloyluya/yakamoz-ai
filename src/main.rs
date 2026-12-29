//! Yakamoz: internetsiz, ders notlarına dayalı soru-cevap ve sohbet asistanı (RAG).
//!
//! RAG = Retrieval-Augmented Generation (Erişimle Güçlendirilmiş Üretim):
//!   1. indeksle : notlar -> parçalar -> vektörler -> diske
//!   2. sor      : soru -> vektör -> en benzer parçalar -> modele bağlam olarak ver -> cevap
//!
//! İki çalışma şekli var:
//!   - Servis modu : `servis` modelleri bir kez yükler, istemciler TCP ile bağlanır (hızlı)
//!   - Yerel mod   : servis çalışmıyorsa `sor` her şeyi kendi sürecinde yükler (yavaş)

mod bekci;
mod belge;
mod depo;
mod dersler;
mod dosya;
mod gomme;
mod hesap;
mod hitap;
mod http;
mod imza;
mod istemci;
mod izin;
mod llm;
mod panel;
mod profil;
mod protokol;
mod rag;
mod servis;

use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "ders-asistani",
    about = "Yakamoz AI: internetsiz yapay zeka asistanı"
)]
struct Cli {
    /// Donanım profili: `otomatik` (GPU belleğine bakar), `guclu` (7B + 8B, ≥6 GB GPU),
    /// `hafif` (tek 3B model; zayıf GPU ya da sadece CPU). --model / --sohbet-model verilirse
    /// profil onları değiştirmez.
    #[arg(long, value_enum, default_value_t = profil::Profil::Otomatik)]
    profil: profil::Profil,

    /// Ders modeli: notlara dayalı cevaplar ve belge ekleri (GGUF).
    /// Varsayılan profile göre: guclu -> qwen2.5-7b, hafif -> qwen2.5-3b
    #[arg(long)]
    model: Option<PathBuf>,

    /// Türkçe sohbet modeli: gündelik konuşma ve dertleşme (dosya yoksa ders modeli kullanılır).
    /// Varsayılan profile göre: guclu -> turkish-llama-8b, hafif -> ders modeliyle aynı
    #[arg(long)]
    sohbet_model: Option<PathBuf>,

    /// Gömme (embedding) modeli (GGUF)
    #[arg(long, default_value = "../models/bge-m3-Q8_0.gguf")]
    gomme_model: PathBuf,

    /// Resim anlayan model (sadece resimli mesajlarda yüklenir)
    #[arg(long, default_value = "../models/gemma-3-4b-it-Q4_K_M.gguf")]
    gorsel_model: PathBuf,

    /// Görsel modelin projektör (mmproj) dosyası
    #[arg(long, default_value = "../models/gemma-3-4b-mmproj-f16.gguf")]
    gorsel_mmproj: PathBuf,

    /// İndeks klasörü
    #[arg(long, default_value = "../indeks")]
    indeks: PathBuf,

    /// Ders notları klasörü
    #[arg(long, default_value = "../notlar")]
    notlar: PathBuf,

    /// Kullanıcı hesapları ve sohbet kayıtlarının tutulduğu klasör
    #[arg(long, default_value = "../veri")]
    veri: PathBuf,

    /// GPU'ya taşınacak katman sayısı (0 = sadece CPU, 99 = tüm katmanlar).
    /// `gpu` özelliğiyle derlendiyse varsayılan olarak tüm model GPU'ya taşınır.
    #[arg(long, default_value_t = if cfg!(feature = "gpu") { 99 } else { 0 })]
    gpu: u32,

    /// Servis adresi
    #[arg(long, default_value = "127.0.0.1:7878")]
    adres: String,

    #[command(subcommand)]
    komut: Komut,
}

#[derive(Subcommand)]
enum Komut {
    /// Arka plan servisini başlat (modelleri bir kez yükler, notlar klasörünü izler)
    Servis,
    /// Servisi bekçi altında başlat: native bir çökmede (llama.cpp/CUDA) servis yeniden başlar
    Bekci,
    /// Ders notlarına dayanarak soru sor (servis varsa ona bağlanır)
    Sor {
        soru: String,
        /// Modele verilecek parça sayısı
        #[arg(short, default_value_t = 4)]
        k: usize,
        /// Servis çalışıyor olsa bile yerel modda çalış
        #[arg(long)]
        yerel: bool,
    },
    /// Servisin durumunu göster
    Durum,
    /// Notları indeksle (servis varsa ona yaptırır, yoksa yerel olarak yapar)
    Indeksle,
    /// (iç kullanım) stdin'deki PDF'i çözüp sayfaları JSON olarak stdout'a yazar.
    /// Servis bozuk PDF'lerden etkilenmesin diye PDF'leri bu alt süreçte okur.
    #[command(hide = true)]
    PdfCoz,
    /// Notlarda anlamsal arama yap (cevap üretmeden, sadece bulunan parçalar)
    Ara {
        sorgu: String,
        #[arg(short, default_value_t = 5)]
        k: usize,
        /// BM25 ve vektör sıralamasını RRF ile birleştirir (deneysel)
        #[arg(long)]
        hibrit: bool,
        /// İsteğe bağlı asgari cosine similarity
        #[arg(long, allow_hyphen_values = true)]
        esik: Option<f32>,
        /// Sonuçları JSON olarak stdout'a yazar
        #[arg(long)]
        json: bool,
    },
}

fn main() -> Result<()> {
    let mut cli = Cli::parse();
    if let Komut::Bekci = cli.komut {
        return bekci::calistir();
    }
    if let Komut::PdfCoz = cli.komut {
        use std::io::{Read, Write};
        let mut bayt = Vec::new();
        std::io::stdin().read_to_end(&mut bayt)?;
        let sayfalar = belge::pdf_coz("girdi.pdf", &bayt)?;
        let mut cikis = std::io::stdout().lock();
        serde_json::to_writer(&mut cikis, &sayfalar)?;
        cikis.flush()?;
        return Ok(());
    }
    let secim = profil::sec(cli.profil, cli.gpu);
    if cli.model.is_none() || cli.sohbet_model.is_none() {
        eprintln!("[profil] {}", secim.aciklama);
    }
    let model = cli.model.take().unwrap_or(secim.model);
    let sohbet_model = cli.sohbet_model.take().unwrap_or(secim.sohbet_model);

    match cli.komut {
        Komut::Servis => servis::calistir(servis::Ayarlar {
            model,
            sohbet_model,
            gomme_model: cli.gomme_model,
            gorsel_model: cli.gorsel_model,
            gorsel_mmproj: cli.gorsel_mmproj,
            indeks: cli.indeks,
            notlar: cli.notlar,
            veri: cli.veri,
            gpu: cli.gpu,
            adres: cli.adres,
        }),

        Komut::PdfCoz | Komut::Bekci => Ok(()), // yukarıda işlendi
        Komut::Durum => istemci::durum(&cli.adres, &cli.veri),

        Komut::Sor { soru, k, yerel } => {
            if !yerel && let Some(b) = istemci::baglan(&cli.adres) {
                return istemci::sor(b, &cli.veri, &soru, k);
            }
            eprintln!("(servis çalışmıyor, yerel modda yükleniyor...)");
            yerel_sor(&model, &cli.gomme_model, &cli.indeks, cli.gpu, &soru, k)
        }

        Komut::Indeksle => {
            if istemci::baglan(&cli.adres).is_some() {
                return istemci::indeksle(&cli.adres, &cli.veri);
            }
            let t0 = Instant::now();
            let backend = llm::motoru_baslat()?;
            let gommeci = gomme::Gommeci::yukle(&backend, &cli.gomme_model)?;
            let mut oturum = gommeci.oturum(&backend)?;
            let onceki = depo::Depo::ac(&cli.indeks).ok();
            let veri = rag::indeksle(
                &mut oturum,
                &cli.notlar,
                onceki
                    .as_ref()
                    .filter(|d| d.uyumlu_mu(gommeci.boyut(), gommeci.kimlik())),
                |m| eprintln!("  {m}"),
                || false,
            )?;
            drop(onceki); // mmap'i kapat ki dosyanın üzerine yazabilelim
            depo::kaydet(
                &cli.indeks,
                gommeci.boyut(),
                gommeci.kimlik(),
                &veri.vektorler,
                &veri.parcalar,
            )?;
            eprintln!(
                "İndeks hazır: {} parça ({} önbellekten), {:.1} sn",
                veri.parcalar.len(),
                veri.onbellekten,
                t0.elapsed().as_secs_f32()
            );
            Ok(())
        }

        Komut::Ara {
            sorgu,
            k,
            hibrit,
            esik,
            json,
        } => {
            let backend = llm::motoru_baslat()?;
            let gommeci = gomme::Gommeci::yukle(&backend, &cli.gomme_model)?;
            let depo = depo::Depo::ac(&cli.indeks)?;
            let t = Instant::now();
            let v = gommeci.oturum(&backend)?.gom(&sorgu)?;
            anyhow::ensure!(v.len() == depo.boyut, "embedding boyutu indeksle uyuşmuyor");
            anyhow::ensure!(
                esik.is_none_or(|e| (-1.0..=1.0).contains(&e)),
                "eşik -1 ile 1 arasında olmalı"
            );
            let sonuclar = if hibrit {
                rag::hibrit_ara(&depo, &v, &sorgu, k, esik)
            } else {
                depo.ara(&v, k)
                    .into_iter()
                    .filter(|s| esik.is_none_or(|e| s.skor >= e))
                    .collect()
            };
            if json {
                let liste: Vec<_> = sonuclar
                    .iter()
                    .map(|s| {
                        serde_json::json!({
                            "kaynak": s.parca.kaynak, "sayfa_bas": s.parca.sayfa_bas,
                            "sayfa_son": s.parca.sayfa_son, "cosine": s.skor,
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string(&liste)?);
                return Ok(());
            }
            eprintln!(
                "({} parça içinde {:.0} ms)\n",
                depo.adet,
                t.elapsed().as_secs_f64() * 1000.0
            );
            for s in sonuclar {
                let onizleme: String = s.parca.metin.chars().take(200).collect();
                println!("[{:.3}] {}\n    {onizleme}...\n", s.skor, s.parca.etiket());
            }
            Ok(())
        }
    }
}

/// Servis olmadan, her şeyi bu süreçte yükleyerek cevap verir.
fn yerel_sor(
    model: &std::path::Path,
    gomme_model: &std::path::Path,
    indeks: &std::path::Path,
    gpu: u32,
    soru: &str,
    k: usize,
) -> Result<()> {
    let t0 = Instant::now();
    let backend = llm::motoru_baslat()?;
    let gommeci = gomme::Gommeci::yukle(&backend, gomme_model)?;
    let depo = depo::Depo::ac(indeks)?;
    let sohbet = llm::Llm::yukle(&backend, model, gpu)?;
    eprintln!("Modeller hazır ({:.1} sn)", t0.elapsed().as_secs_f32());

    if rag::sohbet_mi(&sohbet, &backend, &[], soru, None)? {
        rag::notsuz_cevap(
            &sohbet,
            &backend,
            rag::Muhatap::default(),
            soru,
            false,
            llm::terminale_yaz,
        )?;
        println!();
        return Ok(());
    }
    let sonuclar = rag::ilgili_parcalar(&mut gommeci.oturum(&backend)?, &depo, soru, k)?;
    if sonuclar.is_empty() {
        rag::notsuz_cevap(
            &sohbet,
            &backend,
            rag::Muhatap::default(),
            soru,
            true,
            llm::terminale_yaz,
        )?;
        println!();
        return Ok(());
    }
    let secilen = rag::kanit_sec(&sohbet, &backend, soru, &sonuclar, |_| true)?;
    if secilen.is_empty() {
        // Benzer parça var ama soruyu doğrudan cevaplamıyor: genel bilgiyle, uyarıyla cevap
        rag::notsuz_cevap(
            &sohbet,
            &backend,
            rag::Muhatap::default(),
            soru,
            true,
            llm::terminale_yaz,
        )?;
        println!();
        return Ok(());
    }
    let istem = rag::kanit_istemi(soru, &secilen);

    let t1 = Instant::now();
    eprintln!();
    // Sunucudaki ders cevabıyla aynı yol: "sen" dili filtresi de uygulanır
    let metin = sohbet.uret_sohbet(
        &backend,
        rag::SISTEM_TALIMATI,
        &[],
        &istem,
        512,
        llm::terminale_yaz,
    )?;
    if metin.trim().is_empty() {
        println!("{}", rag::KANIT_BULUNAMADI);
    } else {
        println!("{}\n\nKaynaklar:", rag::kaynak_isaretleri(secilen.len()));
        for (i, s) in secilen.iter().enumerate() {
            println!(
                "  [{}] {} (benzerlik {:.2})",
                i + 1,
                s.parca.etiket(),
                s.skor
            );
        }
    }
    eprintln!("\n[cevap {:.1} sn]", t1.elapsed().as_secs_f32());
    Ok(())
}
