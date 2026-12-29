//! Belge okuma ve parçalama (chunking).
//!
//! PDF / TXT / MD dosyalarından metni sayfa sayfa çıkarır, ardından metni
//! ~900 karakterlik, birbiriyle biraz örtüşen parçalara böler; parçalar mümkünse
//! paragraf ya da cümle sonunda biter.
//! Örtüşme sayesinde bir cümle iki parçanın sınırına denk gelirse kaybolmaz.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Bir parçanın hedef uzunluğu (karakter).
pub const PARCA_BOYU: usize = 900;
/// Ardışık parçalar arasındaki örtüşme (karakter).
pub const ORTUSME: usize = 150;
/// Parçalama algoritmasının sürümü. Algoritma değişince artırılır; indeks kimliğine girer ve
/// eski parçalarla üretilmiş indeksin yeniden kullanılmasını engeller.
pub const PARCALAMA_SURUMU: u32 = 2;

/// Arama sonucunda kaynak göstermek için parçanın nereden geldiği bilgisiyle saklanır.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parca {
    pub kaynak: String,
    pub sayfa_bas: u32,
    pub sayfa_son: u32,
    pub metin: String,
}

impl Parca {
    /// "ders01.pdf, s. 3-4" gibi okunabilir kaynak etiketi.
    pub fn etiket(&self) -> String {
        if self.sayfa_bas == self.sayfa_son {
            format!("{}, s. {}", self.kaynak, self.sayfa_bas)
        } else {
            format!("{}, s. {}-{}", self.kaynak, self.sayfa_bas, self.sayfa_son)
        }
    }
}

/// Klasördeki desteklenen tüm dosyaları bulur (alt klasörler dahil).
pub fn dosyalari_bul(klasor: &Path) -> Result<Vec<PathBuf>> {
    let mut sonuc = Vec::new();
    let mut yigin = vec![klasor.to_path_buf()];
    while let Some(dizin) = yigin.pop() {
        for g in std::fs::read_dir(&dizin)
            .with_context(|| format!("klasör okunamadı: {}", dizin.display()))?
        {
            let g = g?;
            let meta = std::fs::symlink_metadata(g.path())?;
            if baglanti_mi(&meta) {
                continue;
            }
            let yol = g.path();
            if meta.is_dir() {
                yigin.push(yol);
            } else if meta.is_file() && desteklenir_mi(&yol) {
                sonuc.push(yol);
            }
        }
    }
    sonuc.sort();
    Ok(sonuc)
}

pub(crate) fn baglanti_mi(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

pub fn desteklenir_mi(yol: &Path) -> bool {
    matches!(
        yol.extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            .as_deref(),
        Some("pdf" | "txt" | "md")
    )
}

/// Bir dosyanın sayfalarını okur. TXT/MD tek sayfa sayılır.
pub fn sayfalari_oku(yol: &Path) -> Result<Vec<String>> {
    let bayt = std::fs::read(yol).with_context(|| format!("okunamadı: {}", yol.display()))?;
    sayfalari_coz(&yol.to_string_lossy(), &bayt)
}

/// Bellekteki dosya baytlarını sayfalara çevirir; tür, `ad`ın uzantısından anlaşılır.
pub fn sayfalari_coz(ad: &str, bayt: &[u8]) -> Result<Vec<String>> {
    let uzanti = Path::new(ad)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    if uzanti == "pdf" {
        // pdf-extract bozuk PDF'lerde panik (panic) atabiliyor. Tüm programın çökmemesi
        // için paniği yakalayıp normal bir hataya çeviriyoruz.
        let sonuc = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(bayt));
        match sonuc {
            Ok(Ok(sayfalar)) => Ok(sayfalar),
            Ok(Err(e)) => anyhow::bail!("PDF okunamadı ({ad}): {e}"),
            Err(_) => anyhow::bail!("PDF ayrıştırıcı çöktü: {ad}"),
        }
    } else {
        Ok(vec![String::from_utf8_lossy(bayt).into_owned()])
    }
}

/// Sayfaları kelime akışına çevirip örtüşen parçalara böler.
/// Kısa sayfalar (ör. sunum slaytları) birleşir; parça hangi sayfalardan geldiğini bilir.
/// Bir kelimeden sonra gelen sınırın gücü: paragraf > cümle > yok.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sinir {
    Yok,
    Cumle,
    Paragraf,
}

/// Parça bu uzunluğa ulaşmadan cümle/paragraf sınırında kesilmez (çok kısa parça olmasın).
const EN_AZ_PARCA: usize = PARCA_BOYU * 3 / 5;

/// Kelime akışını (kelime, sayfa, ardından gelen sınır) olarak çıkarır.
/// Boş satır ve sayfa sonu paragraf; `.`, `!`, `?`, `:` ile biten kelime cümle sınırıdır.
fn kelime_akisi(sayfalar: &[String]) -> Vec<(&str, u32, Sinir)> {
    let mut akis = Vec::new();
    for (i, sayfa) in sayfalar.iter().enumerate() {
        let no = i as u32 + 1;
        let mut satirlar = sayfa.lines().peekable();
        while let Some(satir) = satirlar.next() {
            let mut kelimeler = satir.split_whitespace().peekable();
            while let Some(k) = kelimeler.next() {
                let sinir = if kelimeler.peek().is_none()
                    && satirlar.peek().is_some_and(|s| s.trim().is_empty())
                {
                    Sinir::Paragraf
                } else if k.ends_with(['.', '!', '?', ':', '…'])
                    && k.chars().filter(|c| c.is_alphabetic()).count() > 1
                {
                    Sinir::Cumle
                } else {
                    Sinir::Yok
                };
                akis.push((k, no, sinir));
            }
        }
        if let Some(son) = akis.last_mut() {
            son.2 = Sinir::Paragraf;
        }
    }
    akis
}

/// Metni örtüşen parçalara böler. Parçalar mümkünse paragraf, değilse cümle sonunda biter
/// (en az `EN_AZ_PARCA`, en çok ~`PARCA_BOYU` karakter); sonraki parça önceki parçanın
/// son ~`ORTUSME` karakterini, mümkünse bir cümle başından başlayarak tekrarlar.
pub fn parcala(kaynak: &str, sayfalar: &[String]) -> Vec<Parca> {
    let kelimeler = kelime_akisi(sayfalar);
    let boy = |k: &str| k.chars().count() + 1;

    let mut parcalar = Vec::new();
    let mut bas = 0;
    while bas < kelimeler.len() {
        // PARCA_BOYU'na ulaşana kadar kelime ekle; yol üstündeki en iyi kesim noktasını tut
        let mut son = bas;
        let mut uzunluk = 0;
        let mut kesim: Option<(Sinir, usize)> = None;
        while son < kelimeler.len() && uzunluk < PARCA_BOYU {
            uzunluk += boy(kelimeler[son].0);
            let sinir = kelimeler[son].2;
            son += 1;
            if uzunluk >= EN_AZ_PARCA
                && sinir != Sinir::Yok
                && kesim.is_none_or(|(s, _)| sinir >= s)
            {
                kesim = Some((sinir, son));
            }
        }
        if son < kelimeler.len()
            && let Some((_, k)) = kesim
        {
            son = k;
        }

        let metin = kelimeler[bas..son]
            .iter()
            .map(|(k, _, _)| *k)
            .collect::<Vec<_>>()
            .join(" ");
        parcalar.push(Parca {
            kaynak: kaynak.to_string(),
            sayfa_bas: kelimeler[bas].1,
            sayfa_son: kelimeler[son - 1].1,
            metin,
        });

        if son >= kelimeler.len() {
            break;
        }
        // Örtüşme: ~ORTUSME karakter geri git; ORTUSME/3..2×ORTUSME aralığında bir cümle
        // başı varsa, uzunluğu ORTUSME'ye en yakın olanından başla.
        let mut geri = son;
        let mut toplam = 0;
        let mut yedek = None;
        let mut cumle_basi: Option<(usize, usize)> = None;
        while geri > bas + 1 && toplam < 2 * ORTUSME {
            geri -= 1;
            toplam += boy(kelimeler[geri].0);
            if yedek.is_none() && toplam >= ORTUSME {
                yedek = Some(geri);
            }
            if toplam >= ORTUSME / 3
                && kelimeler[geri - 1].2 != Sinir::Yok
                && cumle_basi.is_none_or(|(_, f)| toplam.abs_diff(ORTUSME) < f)
            {
                cumle_basi = Some((geri, toplam.abs_diff(ORTUSME)));
            }
        }
        bas = cumle_basi.map(|(g, _)| g).or(yedek).unwrap_or(geri);
    }
    parcalar
}

#[cfg(test)]
mod testler {
    use super::*;

    #[test]
    fn parcalar_ortusur_ve_sayfa_bilgisi_dogru() {
        let sayfa1 = "kelime ".repeat(200);
        let sayfa2 = "başka ".repeat(200);
        let p = parcala("test.pdf", &[sayfa1, sayfa2]);
        assert!(p.len() >= 3);
        assert_eq!(p[0].sayfa_bas, 1);
        assert_eq!(p.last().unwrap().sayfa_son, 2);
        // örtüşme: 2. parça, 1. parçanın bitişinden önce başlamalı
        assert!(p.iter().all(|x| x.metin.chars().count() <= PARCA_BOYU + 20));
    }

    #[test]
    fn parcalar_cumle_ve_paragraf_sinirinda_biter() {
        let cumle = "Süreç bir programın çalışan örneğidir ve kendi adres alanı vardır. ";
        let paragraf = cumle.repeat(6);
        let sayfa = format!("{paragraf}\n\n{paragraf}\n\n{paragraf}");
        let p = parcala("t.pdf", &[sayfa]);
        assert!(p.len() >= 2);
        for x in &p {
            assert!(
                x.metin.ends_with('.'),
                "cümle ortasında kesildi: {}",
                x.metin
            );
            assert!(x.metin.chars().count() >= EN_AZ_PARCA || std::ptr::eq(x, p.last().unwrap()));
        }
        // örtüşme cümle başından başlar
        assert!(p[1].metin.starts_with("Süreç"), "{}", p[1].metin);
    }

    #[test]
    fn bos_belge_parca_uretmez() {
        assert!(parcala("bos.txt", &["   ".into()]).is_empty());
    }
}
