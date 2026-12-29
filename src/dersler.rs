//! Ders kataloğu, ders bazında üyelik ve indeks yaşam döngüsü.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::hesap::Kimlik;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rol {
    Ogrenci,
    Ogretmen,
}

#[derive(Clone, Serialize, Deserialize)]
struct Ders {
    ad: String,
    uyeler: BTreeMap<String, Rol>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IndeksDurumu {
    #[default]
    Bos,
    Sirada,
    Isleniyor,
    Hazir,
    Hata,
}

#[derive(Serialize)]
pub struct DersBilgi {
    kod: String,
    ad: String,
    rol: &'static str,
    yukleyebilir: bool,
    durum: IndeksDurumu,
}

pub struct Dersler {
    kok: PathBuf,
    katalog: Mutex<BTreeMap<String, Ders>>,
    indeksler: Mutex<BTreeMap<String, IndeksDurumu>>,
}

impl Dersler {
    pub fn ac(kok: &Path) -> Result<Self> {
        let yol = kok.join("dersler.json");
        let katalog: BTreeMap<String, Ders> = match std::fs::read(&yol) {
            Ok(veri) => serde_json::from_slice(&veri).context("ders kataloğu okunamadı")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e.into()),
        };
        for kod in katalog.keys() {
            ensure!(ders_kodu(kod)? == *kod, "ders kataloğunda geçersiz kod");
        }
        let indeksler = katalog.keys().filter(|kod| ders_yolu(kok, kod).join("notlar").is_dir())
            .map(|kod| (kod.clone(), IndeksDurumu::Sirada)).collect();
        Ok(Self { kok: kok.into(), katalog: Mutex::new(katalog), indeksler: Mutex::new(indeksler) })
    }

    fn katalog(&self) -> Result<MutexGuard<'_, BTreeMap<String, Ders>>> {
        self.katalog.lock().map_err(|_| anyhow::anyhow!("ders kataloğu kullanılamıyor"))
    }

    fn guncelle(&self, degistir: impl FnOnce(&mut BTreeMap<String, Ders>) -> Result<()>) -> Result<()> {
        let mut katalog = self.katalog()?;
        let mut yeni = katalog.clone();
        degistir(&mut yeni)?;
        crate::dosya::atomik_yayinla(&self.kok.join("dersler.json"), |w| {
            serde_json::to_writer_pretty(w, &yeni)?;
            Ok(())
        })?;
        *katalog = yeni;
        Ok(())
    }

    pub fn olustur(&self, kod: &str, ad: &str) -> Result<String> {
        let kod = ders_kodu(kod)?;
        let ad = ad.trim();
        ensure!(!ad.is_empty() && ad.chars().count() <= 80 && !ad.chars().any(char::is_control),
            "ders adı 1–80 karakter olmalı");
        self.guncelle(|dersler| {
            ensure!(!dersler.contains_key(&kod), "bu ders kodu zaten kullanılıyor");
            dersler.insert(kod.clone(), Ders { ad: ad.to_owned(), uyeler: BTreeMap::new() });
            Ok(())
        })?;
        Ok(kod)
    }

    pub fn uye_degistir(&self, kod: &str, kimlik: &str, rol: Option<Rol>) -> Result<()> {
        self.guncelle(|dersler| {
            let ders = dersler.get_mut(kod).context("ders bulunamadı")?;
            if let Some(rol) = rol {
                ders.uyeler.insert(kimlik.to_owned(), rol);
            } else {
                ders.uyeler.remove(kimlik);
            }
            Ok(())
        })
    }

    pub fn uyeler(&self, kod: &str) -> Result<BTreeMap<String, Rol>> {
        Ok(self.katalog()?.get(kod).context("ders bulunamadı")?.uyeler.clone())
    }

    pub fn erisim(&self, kod: &str, kimlik: &Kimlik, yazma: bool) -> Result<bool> {
        let katalog = self.katalog()?;
        Ok(katalog.get(kod).is_some_and(|ders| {
            kimlik.yonetici || ders.uyeler.get(&kimlik.id)
                .is_some_and(|rol| !yazma || *rol == Rol::Ogretmen)
        }))
    }

    pub fn liste(&self, kimlik: &Kimlik) -> Result<Vec<DersBilgi>> {
        let katalog = self.katalog()?;
        Ok(katalog.iter().filter_map(|(kod, ders)| {
            let rol = if kimlik.yonetici { "yonetici" } else {
                match ders.uyeler.get(&kimlik.id)? {
                    Rol::Ogrenci => "ogrenci",
                    Rol::Ogretmen => "ogretmen",
                }
            };
            Some(DersBilgi { kod: kod.clone(), ad: ders.ad.clone(), rol,
                yukleyebilir: rol != "ogrenci", durum: self.durum(kod) })
        }).collect())
    }

    pub fn notlar(&self, kod: &str) -> PathBuf {
        ders_yolu(&self.kok, kod).join("notlar")
    }

    pub fn indeks(&self, kod: &str) -> PathBuf {
        ders_yolu(&self.kok, kod).join("indeks")
    }

    pub fn klasor_hazirla(&self, kod: &str) -> Result<()> {
        for yol in [self.kok.join("dersler"), ders_yolu(&self.kok, kod), self.notlar(kod)] {
            match std::fs::create_dir(&yol) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            let meta = std::fs::symlink_metadata(&yol)?;
            ensure!(meta.is_dir() && !crate::belge::baglanti_mi(&meta), "geçersiz ders klasörü");
        }
        Ok(())
    }

    pub fn belge_yaz(&self, kod: &str, ad: &str, baytlar: &[u8], degistir: bool) -> Result<()> {
        self.klasor_hazirla(kod)?;
        let mut indeksler = self.indeksler.lock().unwrap_or_else(|e| e.into_inner());
        let yol = self.notlar(kod).join(ad);
        match std::fs::symlink_metadata(&yol) {
            Ok(m) => {
                ensure!(m.is_file() && !crate::belge::baglanti_mi(&m), "geçersiz ders belgesi");
                ensure!(degistir, "bu belge zaten var; güncellemek için değiştirmeyi seçin");
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        crate::dosya::atomik_yayinla(&yol, |w| {
            w.write_all(baytlar)?;
            Ok(())
        })?;
        indeksler.insert(kod.to_owned(), IndeksDurumu::Sirada);
        Ok(())
    }

    pub fn durum(&self, kod: &str) -> IndeksDurumu {
        self.indeksler.lock().unwrap_or_else(|e| e.into_inner()).get(kod).copied().unwrap_or_default()
    }

    pub fn siradaki(&self) -> Option<String> {
        let mut d = self.indeksler.lock().unwrap_or_else(|e| e.into_inner());
        let (kod, durum) = d.iter_mut().find(|(_, durum)| **durum == IndeksDurumu::Sirada)?;
        *durum = IndeksDurumu::Isleniyor;
        Some(kod.clone())
    }

    pub fn tamamla(&self, kod: &str, sonuc: IndeksDurumu) {
        let mut indeksler = self.indeksler.lock().unwrap_or_else(|e| e.into_inner());
        // İndeksleme sırasında yeni yükleme geldiyse sonraki tur çalışmaya devam eder.
        if indeksler.get(kod) == Some(&IndeksDurumu::Isleniyor) {
            indeksler.insert(kod.to_owned(), sonuc);
        }
    }

    pub fn depoyu_ac(&self, kod: &str) -> Result<Option<crate::depo::Depo>> {
        match self.durum(kod) {
            IndeksDurumu::Bos => Ok(None),
            IndeksDurumu::Hazir => Ok(Some(crate::depo::Depo::ac(&self.indeks(kod))?)),
            IndeksDurumu::Sirada | IndeksDurumu::Isleniyor => anyhow::bail!("Ders notları hazırlanıyor. Hazır olduğunda tekrar sor."),
            IndeksDurumu::Hata => anyhow::bail!("Ders notları indekslenemedi. Belgeyi yeniden yükleyin."),
        }
    }
}

fn ders_yolu(kok: &Path, kod: &str) -> PathBuf {
    kok.join("dersler").join(format!("ders-{kod}"))
}

pub fn ders_kodu(kod: &str) -> Result<String> {
    let kod = kod.trim().to_ascii_lowercase();
    let k = kod.as_bytes();
    ensure!((2..=40).contains(&k.len()) && k[0].is_ascii_alphanumeric()
        && k[k.len() - 1].is_ascii_alphanumeric()
        && k.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-'),
        "ders kodunda yalnızca harf, rakam ve kısa çizgi kullanın (ör. yaz-305)");
    Ok(kod)
}

