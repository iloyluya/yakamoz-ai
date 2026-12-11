//! Vektör deposu: kendi yazdığımız basit, hızlı, dosya tabanlı indeks.
//!
//! Disk düzeni (indeks/ klasörü):
//!   vektorler.bin  -> [başlık 16 bayt][N x BOYUT adet f32, little-endian]
//!   parcalar.json  -> her vektörün metni ve kaynağı (aynı sırada)
//!
//! Başlık: "DAVX" sihirli sayısı | sürüm (u32) | boyut (u32) | adet (u32)
//!
//! Arama sırasında vektorler.bin `mmap` ile belleğe EŞLENİR, kopyalanmaz:
//! işletim sistemi dosyanın sayfalarını ihtiyaç oldukça RAM'e getirir (demand paging).
//! Böylece büyük indeksler bile anında açılır.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use memmap2::Mmap;

use crate::belge::Parca;

const SIHIR: &[u8; 4] = b"DAVX";
const SURUM: u32 = 1;
const BASLIK: usize = 16;

/// İndeksi diske yazar.
pub fn kaydet(klasor: &Path, boyut: usize, vektorler: &[Vec<f32>], parcalar: &[Parca]) -> Result<()> {
    ensure!(vektorler.len() == parcalar.len(), "vektör/parça sayısı uyuşmuyor");
    std::fs::create_dir_all(klasor)?;

    // Önce geçici dosyaya yaz, sonra yeniden adlandır: yazma yarıda kesilirse
    // (elektrik kesintisi, Ctrl+C) eski indeks bozulmaz. Bu "atomik değiştirme" tekniğidir.
    let gecici = klasor.join("vektorler.bin.tmp");
    {
        let mut w = BufWriter::new(File::create(&gecici)?);
        w.write_all(SIHIR)?;
        w.write_all(&SURUM.to_le_bytes())?;
        w.write_all(&(boyut as u32).to_le_bytes())?;
        w.write_all(&(vektorler.len() as u32).to_le_bytes())?;
        for v in vektorler {
            ensure!(v.len() == boyut, "vektör boyutu hatalı");
            for x in v {
                w.write_all(&x.to_le_bytes())?;
            }
        }
        w.flush()?;
        w.get_ref().sync_all()?; // verinin gerçekten diske yazılmasını bekle (fsync)
    }
    std::fs::write(klasor.join("parcalar.json"), serde_json::to_vec(parcalar)?)?;
    std::fs::rename(&gecici, klasor.join("vektorler.bin"))?;
    Ok(())
}

/// Belleğe eşlenmiş, aramaya hazır indeks.
pub struct Depo {
    mmap: Mmap,
    pub boyut: usize,
    pub adet: usize,
    pub parcalar: Vec<Parca>,
}

pub struct Sonuc<'a> {
    pub skor: f32,
    pub parca: &'a Parca,
}

impl Depo {
    pub fn ac(klasor: &Path) -> Result<Self> {
        let yol = klasor.join("vektorler.bin");
        let dosya = File::open(&yol)
            .with_context(|| format!("indeks yok: {} (önce `indeksle` çalıştırın)", yol.display()))?;
        // SAFETY: Dosya biz okurken başka bir süreç tarafından değiştirilmemeli.
        // İndeksleme yeni dosyaya yazıp rename ettiği için açık mmap etkilenmez.
        let mmap = unsafe { Mmap::map(&dosya)? };

        if mmap.len() < BASLIK || &mmap[0..4] != SIHIR {
            bail!("geçersiz indeks dosyası: {}", yol.display());
        }
        let u32_oku = |i: usize| u32::from_le_bytes(mmap[i..i + 4].try_into().unwrap()) as usize;
        let (surum, boyut, adet) = (u32_oku(4), u32_oku(8), u32_oku(12));
        ensure!(surum == SURUM as usize, "desteklenmeyen indeks sürümü: {surum}");
        ensure!(mmap.len() == BASLIK + adet * boyut * 4, "indeks dosyası eksik/bozuk");

        let parcalar: Vec<Parca> =
            serde_json::from_slice(&std::fs::read(klasor.join("parcalar.json"))?)?;
        ensure!(parcalar.len() == adet, "parcalar.json ile vektorler.bin uyuşmuyor");

        Ok(Self { mmap, boyut, adet, parcalar })
    }

    /// i. vektörü mmap'ten doğrudan okur (kopyalamadan iterator olarak).
    fn vektor(&self, i: usize) -> impl Iterator<Item = f32> + '_ {
        let bas = BASLIK + i * self.boyut * 4;
        self.mmap[bas..bas + self.boyut * 4]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
    }

    /// i. vektörün bir kopyasını döndürür (artımlı indekslemede yeniden kullanmak için).
    pub fn vektor_kopyala(&self, i: usize) -> Vec<f32> {
        self.vektor(i).collect()
    }

    /// Sorgu vektörüne en benzer `k` parçayı döndürür (kaba kuvvet / brute-force arama).
    /// Birkaç bin parça için milisaniyeler sürer; ayrı bir indeks yapısı gerekmez.
    pub fn ara(&self, sorgu: &[f32], k: usize) -> Vec<Sonuc<'_>> {
        assert_eq!(sorgu.len(), self.boyut);
        let mut skorlar: Vec<(f32, usize)> = (0..self.adet)
            .map(|i| (self.vektor(i).zip(sorgu).map(|(a, b)| a * b).sum(), i))
            .collect();
        skorlar.sort_by(|a, b| b.0.total_cmp(&a.0));
        skorlar
            .into_iter()
            .take(k)
            .map(|(skor, i)| Sonuc { skor, parca: &self.parcalar[i] })
            .collect()
    }
}

#[cfg(test)]
mod testler {
    use super::*;

    fn parca(m: &str) -> Parca {
        Parca { kaynak: "t".into(), sayfa_bas: 1, sayfa_son: 1, metin: m.into() }
    }

    #[test]
    fn kaydet_ac_ara() {
        let klasor = std::env::temp_dir().join(format!("depo_test_{}", std::process::id()));
        let v = vec![vec![1.0, 0.0], vec![0.0, 1.0], vec![0.7071, 0.7071]];
        let p = vec![parca("x"), parca("y"), parca("xy")];
        kaydet(&klasor, 2, &v, &p).unwrap();

        let d = Depo::ac(&klasor).unwrap();
        assert_eq!(d.adet, 3);
        let s = d.ara(&[0.0, 1.0], 2);
        assert_eq!(s[0].parca.metin, "y");
        assert_eq!(s[1].parca.metin, "xy");
        drop(d);
        std::fs::remove_dir_all(klasor).unwrap();
    }
}
