//! Vektör deposu: kendi yazdığımız basit, hızlı, dosya tabanlı indeks.
//!
//! snapshot.davx: başlık, little-endian vektörler, JSON meta, SHA-256.
//! v3 meta: {"kimlik": gömme modeli + parçalama ayarları, "parcalar": [...]}.
//! v2 (meta yalnızca parça listesi) ve v1 (vektorler.bin + parcalar.json) salt okunur
//! desteklenir; kimlikleri olmadığı için bir sonraki indekslemede tamamen yenilenirler.
//!
//! Başlık: "DAVX" sihirli sayısı | sürüm (u32) | boyut (u32) | adet (u32)
//!
//! Arama sırasında vektorler.bin `mmap` ile belleğe EŞLENİR, kopyalanmaz:
//! işletim sistemi dosyanın sayfalarını ihtiyaç oldukça RAM'e getirir (demand paging).
//! Böylece büyük indeksler bile anında açılır.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use memmap2::Mmap;
use sha2::{Digest, Sha256};

use crate::belge::Parca;

const SIHIR: &[u8; 4] = b"DAVX";
const SURUM: u32 = 3;
const SNAPSHOT: &str = "snapshot.davx";
const OZET_BOYU: usize = 32;
const BASLIK: usize = 16;

/// İndeksi diske yazar.
pub fn kaydet(
    klasor: &Path,
    boyut: usize,
    kimlik: &str,
    vektorler: &[Vec<f32>],
    parcalar: &[Parca],
) -> Result<()> {
    ensure!(
        vektorler.len() == parcalar.len(),
        "vektör/parça sayısı uyuşmuyor"
    );
    std::fs::create_dir_all(klasor)?;

    let boyut = u32::try_from(boyut)?;
    let adet = u32::try_from(vektorler.len())?;
    ensure!(boyut > 0, "vektör boyutu sıfır");
    let meta = serde_json::to_vec(&serde_json::json!({ "kimlik": kimlik, "parcalar": parcalar }))?;
    crate::dosya::atomik_yayinla(&klasor.join(SNAPSHOT), |w| {
        let mut ozet = Sha256::new();
        {
            let mut yaz = |b: &[u8]| -> Result<()> {
                w.write_all(b)?;
                ozet.update(b);
                Ok(())
            };
            yaz(SIHIR)?;
            yaz(&SURUM.to_le_bytes())?;
            yaz(&boyut.to_le_bytes())?;
            yaz(&adet.to_le_bytes())?;
            let mut satir = Vec::new();
            for v in vektorler {
                ensure!(v.len() == boyut as usize, "vektör boyutu hatalı");
                satir.clear();
                for x in v {
                    ensure!(x.is_finite(), "geçersiz vektör bileşeni");
                    satir.extend_from_slice(&x.to_le_bytes());
                }
                yaz(&satir)?;
            }
            yaz(&meta)?;
        }
        w.write_all(&ozet.finalize())?;
        Ok(())
    })
}

/// Belleğe eşlenmiş, aramaya hazır indeks.
pub struct Depo {
    mmap: Mmap,
    pub boyut: usize,
    pub adet: usize,
    pub parcalar: Vec<Parca>,
    /// Vektörleri üreten gömme modelinin ve parçalama ayarlarının kimliği (v3+).
    pub kimlik: Option<String>,
    /// Snapshot'ın SHA-256 özeti (v2+). İçerik adresli önbellek anahtarı olarak kullanılır.
    pub ozet: Option<[u8; 32]>,
    /// Kelime araması için ters indeks; ilk aramada kurulur.
    kelime: std::sync::OnceLock<std::sync::Arc<KelimeIndeksi>>,
}

/// Kelime (BM25) araması için ters indeks: her terimin geçtiği parçalar ve sıklığı.
/// Eskiden her sorguda tüm parçalar yeniden kelimelere bölünüyordu; artık bir kez kurulur.
pub struct KelimeIndeksi {
    pub sozluk: std::collections::HashMap<String, u32>,
    /// terim kimliği -> (parça, terim sıklığı)
    pub ilanlar: Vec<Vec<(u32, u32)>>,
    /// parça -> terim kimlikleri sırası (tam ifade eşleşmesi için)
    pub diziler: Vec<Vec<u32>>,
    pub ortalama_uzunluk: f64,
}

/// Metni arama terimlerine böler (küçük harf, harf/rakam/_ dışındaki her şey ayraç).
pub fn terimler(metin: &str) -> impl Iterator<Item = String> + '_ {
    metin
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}

impl KelimeIndeksi {
    pub fn kur(parcalar: &[Parca]) -> Self {
        let mut sozluk = std::collections::HashMap::new();
        let mut ilanlar: Vec<Vec<(u32, u32)>> = Vec::new();
        let mut diziler = Vec::with_capacity(parcalar.len());
        for (d, p) in parcalar.iter().enumerate() {
            let dizi: Vec<u32> = terimler(&p.metin)
                .map(|t| {
                    let yeni = sozluk.len() as u32;
                    *sozluk.entry(t).or_insert(yeni)
                })
                .collect();
            ilanlar.resize_with(sozluk.len(), Vec::new);
            let mut sayac = std::collections::BTreeMap::new();
            for &t in &dizi {
                *sayac.entry(t).or_insert(0u32) += 1;
            }
            for (t, f) in sayac {
                ilanlar[t as usize].push((d as u32, f));
            }
            diziler.push(dizi);
        }
        let toplam: usize = diziler.iter().map(Vec::len).sum();
        let ortalama_uzunluk = (toplam as f64 / parcalar.len().max(1) as f64).max(1.0);
        Self {
            sozluk,
            ilanlar,
            diziler,
            ortalama_uzunluk,
        }
    }
}

/// Snapshot özetine göre ters indeks önbelleği (ders indeksleri her soruda yeniden açılır;
/// mmap'i açık tutmak Windows'ta ders silmeyi engellerdi). Özet içeriğe bağlı olduğundan
/// kayıt hiç eskimez; yalnızca boyut sınırı vardır.
static KELIME_ONBELLEK: std::sync::Mutex<Vec<([u8; 32], std::sync::Arc<KelimeIndeksi>)>> =
    std::sync::Mutex::new(Vec::new());
const KELIME_ONBELLEK_SINIRI: usize = 16;

pub struct Sonuc<'a> {
    pub skor: f32,
    pub parca: &'a Parca,
}

impl Depo {
    pub fn ac(klasor: &Path) -> Result<Self> {
        let snapshot = klasor.join(SNAPSHOT);
        let (dosya, surum) = match File::open(&snapshot) {
            Ok(dosya) => (dosya, 0), // sürüm başlıktan okunur (2 ya da 3)
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                File::open(klasor.join("vektorler.bin"))
                    .context("indeks yok (önce indeksle çalıştırın)")?,
                1,
            ),
            Err(e) => return Err(e).context("snapshot açılamadı"),
        };
        // SAFETY: Uygulama yayımlanmış dosyaları yerinde değiştirmez.
        // İndeks dizini güvenilen yerel süreçlerin denetiminde olmalıdır.
        let mmap = unsafe { Mmap::map(&dosya)? };
        ensure!(
            mmap.len() >= BASLIK && &mmap[..4] == SIHIR,
            "geçersiz indeks başlığı"
        );

        let u32_oku = |i: usize| u32::from_le_bytes(mmap[i..i + 4].try_into().unwrap()) as usize;
        let (okunan_surum, boyut, adet) = (u32_oku(4), u32_oku(8), u32_oku(12));
        let surum = if surum == 0 {
            okunan_surum as u32
        } else {
            surum
        };
        ensure!(
            okunan_surum == surum as usize && (1..=SURUM).contains(&surum),
            "desteklenmeyen indeks sürümü: {okunan_surum}"
        );
        ensure!(boyut > 0, "geçersiz indeks boyutu");
        let vektor_sonu = adet
            .checked_mul(boyut)
            .and_then(|n| n.checked_mul(4))
            .and_then(|n| n.checked_add(BASLIK))
            .context("indeks boyutu taşması")?;
        #[derive(serde::Deserialize)]
        struct Meta {
            kimlik: String,
            parcalar: Vec<Parca>,
        }
        let mut ozet = None;
        let (parcalar, kimlik): (Vec<Parca>, Option<String>) = if surum >= 2 {
            let meta_sonu = mmap
                .len()
                .checked_sub(OZET_BOYU)
                .context("snapshot özeti eksik")?;
            ensure!(vektor_sonu <= meta_sonu, "snapshot eksik");
            ensure!(
                Sha256::digest(&mmap[..meta_sonu])[..] == mmap[meta_sonu..],
                "snapshot özeti uyuşmuyor"
            );
            ozet = Some(mmap[meta_sonu..].try_into().expect("32 bayt"));
            let meta = &mmap[vektor_sonu..meta_sonu];
            if surum == 3 {
                let m: Meta = serde_json::from_slice(meta)?;
                (m.parcalar, Some(m.kimlik))
            } else {
                (serde_json::from_slice(meta)?, None)
            }
        } else {
            ensure!(mmap.len() == vektor_sonu, "indeks dosyası eksik/bozuk");
            (
                serde_json::from_slice(&std::fs::read(klasor.join("parcalar.json"))?)?,
                None,
            )
        };
        ensure!(
            parcalar.len() == adet,
            "parcalar.json ile vektorler.bin uyuşmuyor"
        );

        Ok(Self {
            mmap,
            boyut,
            adet,
            parcalar,
            kimlik,
            ozet,
            kelime: std::sync::OnceLock::new(),
        })
    }

    /// Kelime araması için ters indeks (önce bu Depo'da, sonra özet önbelleğinde aranır).
    pub fn kelime_indeksi(&self) -> std::sync::Arc<KelimeIndeksi> {
        self.kelime
            .get_or_init(|| {
                let Some(ozet) = self.ozet else {
                    return std::sync::Arc::new(KelimeIndeksi::kur(&self.parcalar));
                };
                let mut onbellek = KELIME_ONBELLEK.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((_, k)) = onbellek.iter().find(|(o, _)| *o == ozet) {
                    return k.clone();
                }
                let k = std::sync::Arc::new(KelimeIndeksi::kur(&self.parcalar));
                if onbellek.len() >= KELIME_ONBELLEK_SINIRI {
                    onbellek.remove(0);
                }
                onbellek.push((ozet, k.clone()));
                k
            })
            .clone()
    }

    /// Bu indeksin vektörleri verilen gömme modeli ve parçalama ayarlarıyla mı üretildi?
    /// Değilse eski vektörler yeniden kullanılmamalı (farklı uzaylardaki vektörler
    /// karşılaştırılamaz; boyutun aynı olması yetmez).
    pub fn uyumlu_mu(&self, boyut: usize, kimlik: &str) -> bool {
        self.boyut == boyut && self.kimlik.as_deref() == Some(kimlik)
    }

    /// i. vektörü mmap'ten doğrudan okur (kopyalamadan iterator olarak).
    fn vektor(&self, i: usize) -> impl Iterator<Item = f32> + '_ {
        let bas = BASLIK + i * self.boyut * 4;
        self.mmap[bas..bas + self.boyut * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
    }

    /// i. vektörün bir kopyasını döndürür (artımlı indekslemede yeniden kullanmak için).
    pub fn vektor_kopyala(&self, i: usize) -> Vec<f32> {
        self.vektor(i).collect()
    }

    /// Sorgu vektörüne en benzer `k` parçayı döndürür (kaba kuvvet / brute-force arama).
    /// Birkaç bin parça için milisaniyeler sürer; ayrı bir indeks yapısı gerekmez.
    pub fn ara(&self, sorgu: &[f32], k: usize) -> Vec<Sonuc<'_>> {
        if k == 0 {
            return Vec::new();
        }
        self.skorlari_sirala(sorgu)
            .into_iter()
            .take(k)
            .map(|(skor, i)| Sonuc {
                skor,
                parca: &self.parcalar[i],
            })
            .collect()
    }

    pub(crate) fn skorlari_sirala(&self, sorgu: &[f32]) -> Vec<(f32, usize)> {
        if sorgu.len() != self.boyut {
            return Vec::new();
        }
        let mut skorlar: Vec<(f32, usize)> = (0..self.adet)
            .map(|i| (self.vektor(i).zip(sorgu).map(|(a, b)| a * b).sum(), i))
            .filter(|(skor, _): &(f32, usize)| skor.is_finite())
            .collect();
        skorlar.sort_by(|a, b| b.0.total_cmp(&a.0));
        skorlar
    }
}

#[cfg(test)]
mod testler {
    use super::*;

    fn parca(m: &str) -> Parca {
        Parca {
            kaynak: "t".into(),
            sayfa_bas: 1,
            sayfa_son: 1,
            metin: m.into(),
        }
    }

    #[test]
    fn kaydet_ac_ara() {
        let klasor = std::env::temp_dir().join(format!("depo_test_{}", std::process::id()));
        let v = vec![
            vec![1.0, 0.0],
            vec![0.0, 1.0],
            vec![std::f32::consts::FRAC_1_SQRT_2; 2],
        ];
        let p = vec![parca("x"), parca("y"), parca("xy")];
        kaydet(&klasor, 2, "test", &v, &p).unwrap();

        let d = Depo::ac(&klasor).unwrap();
        assert_eq!(d.adet, 3);
        let s = d.ara(&[0.0, 1.0], 2);
        assert_eq!(s[0].parca.metin, "y");
        assert_eq!(s[1].parca.metin, "xy");
        drop(d);
        std::fs::remove_dir_all(klasor).unwrap();
    }

    #[test]
    fn gomme_kimligi_uyusmazsa_yeniden_kullanilmaz() {
        let klasor = std::env::temp_dir().join(format!("yakamoz_kimlik_{}", std::process::id()));
        kaydet(
            &klasor,
            2,
            "bge-m3|1|aa|parca=900/150/v1",
            &[vec![1.0, 0.0]],
            &[parca("x")],
        )
        .unwrap();
        let d = Depo::ac(&klasor).unwrap();
        assert_eq!(d.kimlik.as_deref(), Some("bge-m3|1|aa|parca=900/150/v1"));
        assert!(d.uyumlu_mu(2, "bge-m3|1|aa|parca=900/150/v1"));
        // Aynı boyut, başka model: eski vektörler kullanılmamalı
        assert!(!d.uyumlu_mu(2, "baska-model|1|bb|parca=900/150/v1"));
        // Aynı model, başka parçalama ayarı
        assert!(!d.uyumlu_mu(2, "bge-m3|1|aa|parca=900/150/v2"));
        assert!(!d.uyumlu_mu(3, "bge-m3|1|aa|parca=900/150/v1"));
        drop(d);
        std::fs::remove_dir_all(klasor).unwrap();
    }

    #[test]
    fn v2_snapshot_okunur_ama_kimliksizdir() {
        let klasor = std::env::temp_dir().join(format!("yakamoz_v2_{}", std::process::id()));
        std::fs::create_dir_all(&klasor).unwrap();
        let mut b = b"DAVX".to_vec();
        for n in [2u32, 2, 1] {
            b.extend(n.to_le_bytes());
        }
        for x in [1.0f32, 0.0] {
            b.extend(x.to_le_bytes());
        }
        b.extend(serde_json::to_vec(&[parca("v2")]).unwrap());
        let ozet = Sha256::digest(&b);
        b.extend(ozet);
        std::fs::write(klasor.join(SNAPSHOT), b).unwrap();
        let d = Depo::ac(&klasor).unwrap();
        assert_eq!(d.parcalar[0].metin, "v2");
        assert_eq!(d.kimlik, None);
        assert!(!d.uyumlu_mu(2, "herhangi"));
        drop(d);
        std::fs::remove_dir_all(klasor).unwrap();
    }

    #[test]
    fn snapshot_migrasyon_hata_ve_bozulma() {
        let klasor = std::env::temp_dir().join(format!("yakamoz_migrasyon_{}", std::process::id()));
        std::fs::create_dir(&klasor).unwrap();
        let mut v1 = b"DAVX".to_vec();
        for n in [1u32, 2, 1] {
            v1.extend(n.to_le_bytes());
        }
        for x in [1.0f32, 0.0] {
            v1.extend(x.to_le_bytes());
        }
        std::fs::write(klasor.join("vektorler.bin"), &v1).unwrap();
        std::fs::write(
            klasor.join("parcalar.json"),
            serde_json::to_vec(&[parca("eski")]).unwrap(),
        )
        .unwrap();
        assert_eq!(Depo::ac(&klasor).unwrap().parcalar[0].metin, "eski");
        kaydet(&klasor, 2, "test", &[vec![0.0, 1.0]], &[parca("yeni")]).unwrap();
        assert!(
            kaydet(
                &klasor,
                2,
                "test",
                &[vec![f32::NAN, 1.0]],
                &[parca("bozuk")]
            )
            .is_err()
        );
        let d = Depo::ac(&klasor).unwrap();
        assert_eq!(d.parcalar[0].metin, "yeni");
        assert!(d.ara(&[1.0], 1).is_empty());
        drop(d);
        assert_eq!(std::fs::read(klasor.join("vektorler.bin")).unwrap(), v1);
        let yol = klasor.join(SNAPSHOT);
        let mut baytlar = std::fs::read(&yol).unwrap();
        baytlar[BASLIK] ^= 1;
        std::fs::write(yol, baytlar).unwrap();
        assert!(Depo::ac(&klasor).is_err());
        std::fs::remove_dir_all(klasor).unwrap();
    }

    #[test]
    #[ignore = "sentetik benchmark; büyük veri seti isteğe bağlıdır"]
    fn sentetik_vektor_benchmark() {
        use std::hint::black_box;
        use std::time::Instant;
        let klasor = std::env::temp_dir().join(format!("yakamoz_benchmark_{}", std::process::id()));
        std::fs::create_dir(&klasor).unwrap();
        let boyut = 1024;
        let k = 4;
        let sorgu = vec![1.0 / 32.0; boyut];
        let mut adetler = vec![60, 100, 1_000, 10_000];
        if std::env::var_os("YAKAMOZ_BENCH_100K").is_some() {
            adetler.push(100_000);
        }
        println!("adet,kurulum_ms,acilis_ms,tam_siralama_p50_us,ilk_k_p50_us");
        for adet in adetler {
            let v: Vec<_> = (0..adet)
                .map(|i| {
                    (0..boyut)
                        .map(|j| {
                            if (i * 7919 + j * 43) % 101 < 50 {
                                -1.0 / 32.0
                            } else {
                                1.0 / 32.0
                            }
                        })
                        .collect()
                })
                .collect();
            let p = vec![parca("sentetik"); adet];
            let t = Instant::now();
            kaydet(&klasor, boyut, "test", &v, &p).unwrap();
            let kurulum = t.elapsed().as_millis();
            drop(v);
            let t = Instant::now();
            let d = Depo::ac(&klasor).unwrap();
            let acilis = t.elapsed().as_millis();
            let mut once = Vec::new();
            let mut sonra = Vec::new();
            for tur in 0..12 {
                let tam_sirala = || {
                    let mut skorlar: Vec<(f32, usize)> = (0..d.adet)
                        .map(|i| {
                            (
                                d.vektor(i).zip(black_box(&sorgu)).map(|(a, b)| a * b).sum(),
                                i,
                            )
                        })
                        .collect();
                    skorlar.sort_by(|a, b| b.0.total_cmp(&a.0));
                    skorlar
                };
                let yeni_olc = || {
                    let t = Instant::now();
                    let mut skorlar: Vec<(f32, usize)> = (0..d.adet)
                        .map(|i| {
                            (
                                d.vektor(i).zip(black_box(&sorgu)).map(|(a, b)| a * b).sum(),
                                i,
                            )
                        })
                        .collect();
                    let sirala = |a: &(f32, usize), b: &(f32, usize)| {
                        b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1))
                    };
                    skorlar.select_nth_unstable_by(k, sirala);
                    skorlar.truncate(k);
                    skorlar.sort_unstable_by(sirala);
                    (skorlar, t.elapsed().as_micros())
                };
                let eski_olc = || {
                    let t = Instant::now();
                    let sonuc = tam_sirala();
                    (sonuc, t.elapsed().as_micros())
                };
                let ((yeni, yeni_us), (eski, eski_us)) = if tur % 2 == 0 {
                    let eski = eski_olc();
                    (yeni_olc(), eski)
                } else {
                    (yeni_olc(), eski_olc())
                };
                assert_eq!(yeni, eski[..k]);
                let uretim = d.ara(&sorgu, k);
                assert!(
                    uretim
                        .iter()
                        .zip(&yeni)
                        .all(|(a, (_, i))| std::ptr::eq(a.parca, &d.parcalar[*i]))
                );
                if tur >= 2 {
                    once.push(eski_us);
                    sonra.push(yeni_us);
                }
            }
            once.sort_unstable();
            sonra.sort_unstable();
            println!("{adet},{kurulum},{acilis},{},{}", once[4], sonra[4]);
        }
        std::fs::remove_dir_all(klasor).unwrap();
    }
}
