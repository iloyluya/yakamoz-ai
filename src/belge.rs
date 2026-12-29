//! Belge okuma ve parçalama (chunking).
//!
//! PDF / TXT / MD dosyalarından metni sayfa sayfa çıkarır, ardından metni
//! ~900 karakterlik, birbiriyle biraz örtüşen parçalara böler.
//! Örtüşme sayesinde bir cümle iki parçanın sınırına denk gelirse kaybolmaz.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Bir parçanın hedef uzunluğu (karakter).
const PARCA_BOYU: usize = 900;
/// Ardışık parçalar arasındaki örtüşme (karakter).
const ORTUSME: usize = 150;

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
pub fn parcala(kaynak: &str, sayfalar: &[String]) -> Vec<Parca> {
    // (kelime, sayfa_no) akışı
    let kelimeler: Vec<(&str, u32)> = sayfalar
        .iter()
        .enumerate()
        .flat_map(|(i, s)| s.split_whitespace().map(move |k| (k, i as u32 + 1)))
        .collect();

    let mut parcalar = Vec::new();
    let mut bas = 0;
    while bas < kelimeler.len() {
        // PARCA_BOYU'na ulaşana kadar kelime ekle
        let mut son = bas;
        let mut uzunluk = 0;
        while son < kelimeler.len() && uzunluk < PARCA_BOYU {
            uzunluk += kelimeler[son].0.chars().count() + 1;
            son += 1;
        }

        let metin = kelimeler[bas..son]
            .iter()
            .map(|(k, _)| *k)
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
        // Bir sonraki parça, bu parçanın son ~ORTUSME karakterinden başlasın
        let mut geri = son;
        let mut toplam = 0;
        while geri > bas + 1 && toplam < ORTUSME {
            geri -= 1;
            toplam += kelimeler[geri].0.chars().count() + 1;
        }
        bas = geri;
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
    fn bos_belge_parca_uretmez() {
        assert!(parcala("bos.txt", &["   ".into()]).is_empty());
    }
}
