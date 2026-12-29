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
    /// İndeksleme bekleyen bir soru için yarıda kesildi: o ana kadarki parçalarla aranabilir,
    /// işçi boşalınca kaldığı yerden devam eder.
    Kismi,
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
        let indeksler = katalog
            .keys()
            .filter(|kod| ders_yolu(kok, kod).join("notlar").is_dir())
            .map(|kod| (kod.clone(), IndeksDurumu::Sirada))
            .collect();
        Ok(Self {
            kok: kok.into(),
            katalog: Mutex::new(katalog),
            indeksler: Mutex::new(indeksler),
        })
    }

    fn katalog(&self) -> Result<MutexGuard<'_, BTreeMap<String, Ders>>> {
        self.katalog
            .lock()
            .map_err(|_| anyhow::anyhow!("ders kataloğu kullanılamıyor"))
    }

    fn guncelle(
        &self,
        degistir: impl FnOnce(&mut BTreeMap<String, Ders>) -> Result<()>,
    ) -> Result<()> {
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
        ensure!(
            !ad.is_empty() && ad.chars().count() <= 80 && !ad.chars().any(char::is_control),
            "ders adı 1–80 karakter olmalı"
        );
        self.guncelle(|dersler| {
            ensure!(
                !dersler.contains_key(&kod),
                "bu ders kodu zaten kullanılıyor"
            );
            // Aynı kodlu eski bir dersin silinememiş klasörü kaldıysa yeni derse notları geçmesin
            klasoru_kaldir(&ders_yolu(&self.kok, &kod))
                .context("eski ders klasörü temizlenemedi")?;
            dersler.insert(
                kod.clone(),
                Ders {
                    ad: ad.to_owned(),
                    uyeler: BTreeMap::new(),
                },
            );
            Ok(())
        })?;
        Ok(kod)
    }

    /// Dersi katalogdan, notlarını ve indeksini diskten kaldırır.
    /// İndeksleme sürerken silinmez: çıkarım işçisi o klasördeki dosyaları kullanıyor olabilir.
    pub fn sil(&self, kod: &str) -> Result<()> {
        ensure!(
            self.durum(kod) != IndeksDurumu::Isleniyor,
            "ders notları şu an indeksleniyor; biraz sonra tekrar dene"
        );
        // Kilit sırası liste() ile aynı kalsın diye (önce katalog, sonra indeksler) ayrı adımlar
        self.guncelle(|dersler| {
            ensure!(dersler.remove(kod).is_some(), "ders bulunamadı");
            Ok(())
        })?;
        self.indeksler
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(kod);
        klasoru_kaldir(&ders_yolu(&self.kok, kod)).context(
            "ders silindi ama klasörü kaldırılamadı; aynı kodla ders açılırken yeniden denenecek",
        )
    }

    /// Silinen bir hesabın bütün ders üyeliklerini kaldırır.
    pub fn kullaniciyi_cikar(&self, kimlik: &str) -> Result<()> {
        if !self
            .katalog()?
            .values()
            .any(|ders| ders.uyeler.contains_key(kimlik))
        {
            return Ok(());
        }
        self.guncelle(|dersler| {
            for ders in dersler.values_mut() {
                ders.uyeler.remove(kimlik);
            }
            Ok(())
        })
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
        Ok(self
            .katalog()?
            .get(kod)
            .context("ders bulunamadı")?
            .uyeler
            .clone())
    }

    pub fn erisim(&self, kod: &str, kimlik: &Kimlik, yazma: bool) -> Result<bool> {
        let katalog = self.katalog()?;
        Ok(katalog.get(kod).is_some_and(|ders| {
            kimlik.yonetici
                || ders
                    .uyeler
                    .get(&kimlik.id)
                    .is_some_and(|rol| !yazma || *rol == Rol::Ogretmen)
        }))
    }

    pub fn liste(&self, kimlik: &Kimlik) -> Result<Vec<DersBilgi>> {
        let katalog = self.katalog()?;
        Ok(katalog
            .iter()
            .filter_map(|(kod, ders)| {
                let rol = if kimlik.yonetici {
                    "yonetici"
                } else {
                    match ders.uyeler.get(&kimlik.id)? {
                        Rol::Ogrenci => "ogrenci",
                        Rol::Ogretmen => "ogretmen",
                    }
                };
                Some(DersBilgi {
                    kod: kod.clone(),
                    ad: ders.ad.clone(),
                    rol,
                    yukleyebilir: rol != "ogrenci",
                    durum: self.durum(kod),
                })
            })
            .collect())
    }

    pub fn notlar(&self, kod: &str) -> PathBuf {
        ders_yolu(&self.kok, kod).join("notlar")
    }

    pub fn indeks(&self, kod: &str) -> PathBuf {
        ders_yolu(&self.kok, kod).join("indeks")
    }

    pub fn klasor_hazirla(&self, kod: &str) -> Result<()> {
        for yol in [
            self.kok.join("dersler"),
            ders_yolu(&self.kok, kod),
            self.notlar(kod),
        ] {
            match std::fs::create_dir(&yol) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            let meta = std::fs::symlink_metadata(&yol)?;
            ensure!(
                meta.is_dir() && !crate::belge::baglanti_mi(&meta),
                "geçersiz ders klasörü"
            );
        }
        Ok(())
    }

    pub fn belge_yaz(&self, kod: &str, ad: &str, baytlar: &[u8], degistir: bool) -> Result<()> {
        self.klasor_hazirla(kod)?;
        let mut indeksler = self.indeksler.lock().unwrap_or_else(|e| e.into_inner());
        let yol = self.notlar(kod).join(ad);
        match std::fs::symlink_metadata(&yol) {
            Ok(m) => {
                ensure!(
                    m.is_file() && !crate::belge::baglanti_mi(&m),
                    "geçersiz ders belgesi"
                );
                ensure!(
                    degistir,
                    "bu belge zaten var; güncellemek için değiştirmeyi seçin"
                );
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

    /// Dersten bir belgeyi siler ve dersi yeniden indekslenmek üzere sıraya alır.
    pub fn belge_sil(&self, kod: &str, ad: &str) -> Result<()> {
        let mut indeksler = self.indeksler.lock().unwrap_or_else(|e| e.into_inner());
        let yol = self.notlar(kod).join(ad);
        let meta = match std::fs::symlink_metadata(&yol) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => anyhow::bail!("belge bulunamadı"),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            meta.is_file() && !crate::belge::baglanti_mi(&meta),
            "geçersiz ders belgesi"
        );
        std::fs::remove_file(&yol).context("belge silinemedi")?;
        indeksler.insert(kod.to_owned(), IndeksDurumu::Sirada);
        Ok(())
    }

    pub fn durum(&self, kod: &str) -> IndeksDurumu {
        self.indeksler
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(kod)
            .copied()
            .unwrap_or_default()
    }

    pub fn siradaki(&self) -> Option<String> {
        let mut d = self.indeksler.lock().unwrap_or_else(|e| e.into_inner());
        let (kod, durum) = d
            .iter_mut()
            .find(|(_, durum)| matches!(**durum, IndeksDurumu::Sirada | IndeksDurumu::Kismi))?;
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
            IndeksDurumu::Hazir | IndeksDurumu::Kismi => {
                Ok(Some(crate::depo::Depo::ac(&self.indeks(kod))?))
            }
            IndeksDurumu::Sirada | IndeksDurumu::Isleniyor => {
                anyhow::bail!("Ders notları hazırlanıyor. Hazır olduğunda tekrar sor.")
            }
            IndeksDurumu::Hata => {
                anyhow::bail!("Ders notları indekslenemedi. Belgeyi yeniden yükleyin.")
            }
        }
    }
}

fn ders_yolu(kok: &Path, kod: &str) -> PathBuf {
    kok.join("dersler").join(format!("ders-{kod}"))
}

/// Ders klasörünü siler. Yoksa sorun değil; bağlantı (symlink/junction) ise dokunulmaz,
/// aksi hâlde remove_dir_all bağlantının gösterdiği yeri silebilirdi.
fn klasoru_kaldir(yol: &Path) -> Result<()> {
    match std::fs::symlink_metadata(yol) {
        Ok(m) => {
            ensure!(
                m.is_dir() && !crate::belge::baglanti_mi(&m),
                "geçersiz ders klasörü"
            );
            std::fs::remove_dir_all(yol)?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn ders_kodu(kod: &str) -> Result<String> {
    let kod = kod.trim().to_ascii_lowercase();
    let k = kod.as_bytes();
    ensure!(
        (2..=40).contains(&k.len())
            && k[0].is_ascii_alphanumeric()
            && k[k.len() - 1].is_ascii_alphanumeric()
            && k.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-'),
        "ders kodunda yalnızca harf, rakam ve kısa çizgi kullanın (ör. yaz-305)"
    );
    Ok(kod)
}

#[cfg(test)]
mod testler {
    use super::*;

    fn gecici_kok(ad: &str) -> PathBuf {
        let zaman = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let kok = std::env::temp_dir().join(format!(
            "yakamoz-ders-test-{ad}-{}-{zaman}",
            std::process::id()
        ));
        std::fs::create_dir_all(&kok).unwrap();
        kok
    }

    fn kimlik(id: &str, yonetici: bool) -> Kimlik {
        Kimlik {
            id: id.into(),
            kullanici_adi: id.into(),
            gorunen_ad: id.into(),
            kisilik: String::new(),
            yonetici,
        }
    }

    #[test]
    fn ders_kodu_denetlenir() {
        assert_eq!(ders_kodu(" YAZ-305 ").unwrap(), "yaz-305");
        for kotu in [
            "a",
            "-yaz",
            "yaz-",
            "../yaz",
            "yaz 305",
            "yaz_305",
            "çağ",
            &"a".repeat(41),
        ] {
            assert!(ders_kodu(kotu).is_err(), "{kotu}");
        }
    }

    #[test]
    fn olusturma_ve_kalicilik() {
        let kok = gecici_kok("olustur");
        let d = Dersler::ac(&kok).unwrap();
        assert_eq!(
            d.olustur("YAZ-305", "Sistem Programlama").unwrap(),
            "yaz-305"
        );
        assert!(d.olustur("yaz-305", "Aynı kod").is_err());
        assert!(d.olustur("yaz-306", "  ").is_err());
        assert!(d.olustur("yaz-306", &"x".repeat(81)).is_err());
        d.uye_degistir("yaz-305", "ogr1", Some(Rol::Ogrenci))
            .unwrap();
        drop(d);
        // Katalog diskten yeniden okunur
        let d = Dersler::ac(&kok).unwrap();
        assert_eq!(
            d.uyeler("yaz-305").unwrap().get("ogr1"),
            Some(&Rol::Ogrenci)
        );
        std::fs::remove_dir_all(kok).unwrap();
    }

    #[test]
    fn erisim_rollere_gore() {
        let kok = gecici_kok("erisim");
        let d = Dersler::ac(&kok).unwrap();
        d.olustur("yaz-305", "Sistem Programlama").unwrap();
        d.uye_degistir("yaz-305", "ogr", Some(Rol::Ogrenci))
            .unwrap();
        d.uye_degistir("yaz-305", "hoca", Some(Rol::Ogretmen))
            .unwrap();
        let (ogr, hoca, yabanci, yon) = (
            kimlik("ogr", false),
            kimlik("hoca", false),
            kimlik("yabanci", false),
            kimlik("yon", true),
        );

        assert!(d.erisim("yaz-305", &ogr, false).unwrap());
        assert!(
            !d.erisim("yaz-305", &ogr, true).unwrap(),
            "öğrenci belge yükleyemez"
        );
        assert!(d.erisim("yaz-305", &hoca, true).unwrap());
        assert!(
            !d.erisim("yaz-305", &yabanci, false).unwrap(),
            "üye olmayan göremez"
        );
        assert!(d.erisim("yaz-305", &yon, true).unwrap());
        assert!(
            !d.erisim("yok-1", &yon, false).unwrap(),
            "olmayan derse kimse erişemez"
        );

        // Liste sadece üye olunan dersleri ve doğru rolü gösterir
        assert!(d.liste(&yabanci).unwrap().is_empty());
        let l = d.liste(&ogr).unwrap();
        assert_eq!(
            (l.len(), l[0].rol, l[0].yukleyebilir),
            (1, "ogrenci", false)
        );
        let l = d.liste(&hoca).unwrap();
        assert_eq!((l[0].rol, l[0].yukleyebilir), ("ogretmen", true));

        // Üyelik kaldırılınca erişim biter
        d.uye_degistir("yaz-305", "ogr", None).unwrap();
        assert!(!d.erisim("yaz-305", &ogr, false).unwrap());
        std::fs::remove_dir_all(kok).unwrap();
    }

    #[test]
    fn belge_ve_indeks_durumu() {
        let kok = gecici_kok("belge");
        let d = Dersler::ac(&kok).unwrap();
        d.olustur("yaz-305", "Sistem Programlama").unwrap();
        assert_eq!(d.durum("yaz-305"), IndeksDurumu::Bos);

        d.belge_yaz("yaz-305", "not.txt", b"ilk", false).unwrap();
        assert!(
            d.belge_yaz("yaz-305", "not.txt", b"ikinci", false).is_err(),
            "onaysız üzerine yazılmaz"
        );
        d.belge_yaz("yaz-305", "not.txt", b"ikinci", true).unwrap();
        assert_eq!(
            std::fs::read(d.notlar("yaz-305").join("not.txt")).unwrap(),
            b"ikinci"
        );

        assert_eq!(d.siradaki().as_deref(), Some("yaz-305"));
        assert_eq!(d.durum("yaz-305"), IndeksDurumu::Isleniyor);
        assert_eq!(d.siradaki(), None);
        // İndeksleme sürerken yeni belge gelirse sonuç yazılmaz, ders yeniden sıraya girer
        d.belge_yaz("yaz-305", "iki.txt", b"x", false).unwrap();
        d.tamamla("yaz-305", IndeksDurumu::Hazir);
        assert_eq!(d.durum("yaz-305"), IndeksDurumu::Sirada);
        // Soru için yarıda kesilen indeks sırada kalır ama aranabilir sayılır
        d.siradaki();
        d.tamamla("yaz-305", IndeksDurumu::Kismi);
        assert_eq!(d.durum("yaz-305"), IndeksDurumu::Kismi);
        assert_eq!(
            d.siradaki().as_deref(),
            Some("yaz-305"),
            "kaldığı yerden sürer"
        );
        d.tamamla("yaz-305", IndeksDurumu::Hazir);
        assert_eq!(d.durum("yaz-305"), IndeksDurumu::Hazir);

        d.belge_sil("yaz-305", "iki.txt").unwrap();
        assert!(!d.notlar("yaz-305").join("iki.txt").exists());
        assert_eq!(
            d.durum("yaz-305"),
            IndeksDurumu::Sirada,
            "silmeden sonra yeniden indekslenir"
        );
        assert!(d.belge_sil("yaz-305", "iki.txt").is_err());
        std::fs::remove_dir_all(kok).unwrap();
    }

    #[test]
    fn ders_silme_ve_ayni_kodla_yeniden_olusturma() {
        let kok = gecici_kok("sil");
        let d = Dersler::ac(&kok).unwrap();
        d.olustur("yaz-305", "Eski").unwrap();
        d.belge_yaz("yaz-305", "eski.txt", b"eski not", false)
            .unwrap();

        d.siradaki();
        assert!(d.sil("yaz-305").is_err(), "indekslenirken silinmez");
        d.tamamla("yaz-305", IndeksDurumu::Hazir);

        d.sil("yaz-305").unwrap();
        assert!(!d.notlar("yaz-305").exists());
        assert!(d.liste(&kimlik("yon", true)).unwrap().is_empty());
        assert!(d.sil("yaz-305").is_err());

        // Aynı kodla açılan yeni derse eski notlar geçmez
        d.olustur("yaz-305", "Yeni").unwrap();
        assert!(!d.notlar("yaz-305").join("eski.txt").exists());
        assert_eq!(d.durum("yaz-305"), IndeksDurumu::Bos);
        std::fs::remove_dir_all(kok).unwrap();
    }

    #[test]
    fn silinen_hesabin_uyelikleri_kalkar() {
        let kok = gecici_kok("hesap");
        let d = Dersler::ac(&kok).unwrap();
        d.olustur("yaz-305", "A").unwrap();
        d.olustur("yaz-306", "B").unwrap();
        d.uye_degistir("yaz-305", "ogr", Some(Rol::Ogrenci))
            .unwrap();
        d.uye_degistir("yaz-306", "ogr", Some(Rol::Ogretmen))
            .unwrap();
        d.uye_degistir("yaz-306", "diger", Some(Rol::Ogrenci))
            .unwrap();
        d.kullaniciyi_cikar("ogr").unwrap();
        assert!(d.liste(&kimlik("ogr", false)).unwrap().is_empty());
        assert!(d.uyeler("yaz-306").unwrap().contains_key("diger"));
        drop(d);
        assert!(
            Dersler::ac(&kok)
                .unwrap()
                .liste(&kimlik("ogr", false))
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(kok).unwrap();
    }
}
