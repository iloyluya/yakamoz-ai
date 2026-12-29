//! Servise TCP ile bağlanan komut satırı istemcisi.

use std::io::{BufReader, BufWriter, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::protokol::{self, Istek, Yanit};

/// Servis çalışıyorsa bağlantı döndürür, çalışmıyorsa `None`.
pub fn baglan(adres: &str) -> Option<TcpStream> {
    let hedef = adres.to_socket_addrs().ok()?.next()?;
    TcpStream::connect_timeout(&hedef, Duration::from_millis(300)).ok()
}

fn zorunlu_baglan(adres: &str) -> Result<TcpStream> {
    baglan(adres).with_context(|| {
        format!("servise bağlanılamadı ({adres}). Önce `ders_asistani servis` çalıştırın.")
    })
}

/// Bağlantının ilk satırı: servisin bu kullanıcıya yazdığı CLI anahtarı.
fn kimlik_gonder(yazici: &mut impl Write, veri: &Path) -> Result<()> {
    let anahtar = crate::izin::cli_anahtari_oku(veri)?;
    protokol::yaz(yazici, &Istek::Kimlik { anahtar })
}

/// Soruyu servise gönderir, cevabı geldikçe ekrana yazar.
pub fn sor(baglanti: TcpStream, veri: &Path, soru: &str, k: usize) -> Result<()> {
    let mut okuyucu = BufReader::new(baglanti.try_clone()?);
    let mut yazici = BufWriter::new(baglanti);
    kimlik_gonder(&mut yazici, veri)?;
    let istek = protokol::SoruIstegi {
        soru: soru.into(),
        k,
        ..Default::default()
    };
    protokol::yaz(&mut yazici, &Istek::Sor(istek))?;

    let mut kaynaklar = Vec::new();
    while let Some(y) = protokol::oku::<Yanit>(&mut okuyucu)? {
        match y {
            Yanit::Kuyruk { onunuzde } => eprintln!("(sırada {onunuzde} soru var, bekleniyor...)"),
            Yanit::Parca { metin } => {
                print!("{metin}");
                std::io::stdout().flush()?;
            }
            Yanit::Kaynaklar { liste } => kaynaklar = liste,
            Yanit::Bitti { sure_ms, .. } => {
                if !kaynaklar.is_empty() {
                    println!("\n\nKaynaklar:");
                    for k in &kaynaklar {
                        println!("  [{}] {} (benzerlik {:.2})", k.no, k.etiket, k.skor);
                    }
                }
                eprintln!("\n[cevap {:.1} sn]", sure_ms as f64 / 1000.0);
                return Ok(());
            }
            Yanit::Hata { mesaj } => bail!("servis hatası: {mesaj}"),
            Yanit::Bilgi { mesaj } => eprintln!("{mesaj}"),
            Yanit::Durum { .. } => {}
        }
    }
    bail!("servis bağlantıyı beklenmedik şekilde kapattı")
}

pub fn durum(adres: &str, veri: &Path) -> Result<()> {
    let baglanti = zorunlu_baglan(adres)?;
    let mut okuyucu = BufReader::new(baglanti.try_clone()?);
    let mut yazici = BufWriter::new(baglanti);
    kimlik_gonder(&mut yazici, veri)?;
    protokol::yaz(&mut yazici, &Istek::Durum)?;
    match protokol::oku::<Yanit>(&mut okuyucu)? {
        Some(Yanit::Durum {
            calisma_suresi_sn,
            cevaplanan,
            kuyrukta,
            aktif_baglanti,
            parca_sayisi,
            indeksleniyor,
        }) => {
            println!("Servis çalışıyor ({adres})");
            println!(
                "  Çalışma süresi : {} dk {} sn",
                calisma_suresi_sn / 60,
                calisma_suresi_sn % 60
            );
            println!("  Cevaplanan soru: {cevaplanan}");
            println!("  Kuyrukta       : {kuyrukta}");
            println!("  Aktif bağlantı : {aktif_baglanti} (bu istemci dahil)");
            println!("  İndeksteki parça: {parca_sayisi}");
            println!(
                "  İndeksleniyor  : {}",
                if indeksleniyor { "evet" } else { "hayır" }
            );
            Ok(())
        }
        Some(Yanit::Hata { mesaj }) => bail!("servis hatası: {mesaj}"),
        diger => bail!("beklenmeyen yanıt: {diger:?}"),
    }
}

pub fn indeksle(adres: &str, veri: &Path) -> Result<()> {
    let baglanti = zorunlu_baglan(adres)?;
    let mut okuyucu = BufReader::new(baglanti.try_clone()?);
    let mut yazici = BufWriter::new(baglanti);
    kimlik_gonder(&mut yazici, veri)?;
    protokol::yaz(&mut yazici, &Istek::Indeksle)?;
    match protokol::oku::<Yanit>(&mut okuyucu)? {
        Some(Yanit::Bilgi { mesaj }) => println!("{mesaj}"),
        Some(Yanit::Hata { mesaj }) => bail!("servis hatası: {mesaj}"),
        _ => {}
    }
    Ok(())
}
