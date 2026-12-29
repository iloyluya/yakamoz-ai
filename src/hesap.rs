//! Kullanıcı hesapları, oturumlar ve kullanıcıya özel sohbet kayıtları.
//!
//! Güvenlik kararları:
//! - Parolalar ASLA düz metin saklanmaz. Argon2id ile, her kullanıcıya özel rastgele bir
//!   "tuz" (salt) eklenerek özetlenir (hash). Argon2id bilerek yavaş ve bellek yoğun bir
//!   algoritmadır: parola dosyası çalınsa bile kaba kuvvetle (brute force) parola denemek
//!   çok pahalıdır. Tuz sayesinde aynı parolayı kullanan iki kişinin özeti de farklı olur.
//! - Oturum anahtarı (token) işletim sisteminin kriptografik rastgele sayı üretecinden
//!   (Windows: BCryptGenRandom, Linux: getrandom sistem çağrısı) alınan 32 bayttır.
//!   Tarayıcıya HttpOnly çerez olarak verilir (JavaScript okuyamaz). Diskte anahtarın
//!   kendisi değil SHA-256 özeti tutulur: oturum dosyası okunsa bile oturum çalınamaz.
//! - Dosyalar "geçici dosyaya yaz + yeniden adlandır" ile yazılır (atomik yazma): yazma
//!   sırasında elektrik kesilse bile dosya ya eski ya yeni hâliyle kalır, yarım kalmaz.
//!
//! Eşzamanlılık: her bağlantı ayrı bir thread'de çalıştığı için hesap durumu bir Mutex
//! arkasında tutulur. Kilit sadece kısa bellek işlemleri ve küçük dosya yazımları boyunca
//! tutulur; yavaş Argon2 hesabı kilit DIŞINDA yapılır.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Oturum ömrü: 30 gün
const OTURUM_OMRU_SN: u64 = 30 * 24 * 3600;
/// Bu kadar eski bir oturum anahtarı bir sonraki `/api/ben` isteğinde yenisiyle değiştirilir
/// (rotasyon): çalınmış eski bir anahtar en fazla bu süre işe yarar.
const OTURUM_YENILEME_SN: u64 = 24 * 3600;
/// Rotasyondan sonra eski anahtarın geçerli kaldığı süre (açık diğer sekmeler için).
const ESKI_ANAHTAR_PAYI_SN: u64 = 60;
/// Art arda bu kadar hatalı girişten sonra kullanıcı adı geçici olarak kilitlenir.
const HATALI_GIRIS_SINIRI: u32 = 5;
/// İlk kilit süresi; sonraki her hatalı denemede ikiye katlanır, en fazla 15 dakika.
const ILK_KILIT_SN: u64 = 30;
const EN_UZUN_KILIT_SN: u64 = 15 * 60;
/// Bir kullanıcının sohbet dosyası en fazla bu kadar büyük olabilir
pub const MAX_SOHBET_BAYT: usize = 20 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Kullanici {
    id: String,
    /// Giriş adı (küçük harf, benzersiz)
    kullanici_adi: String,
    /// Arayüzde ve Yakamoz'un hitabında kullanılan ad
    gorunen_ad: String,
    /// Argon2id PHC dizgesi: "$argon2id$v=19$m=...,t=...,p=...$tuz$özet"
    parola_ozeti: String,
    olusturma: u64,
    /// Seçilen Yakamoz kişiliği (boş = dengeli). Eski hesaplarda alan yok -> default.
    #[serde(default)]
    kisilik: String,
    /// Yönetici sistem panelini görebilir. İlk açılan hesap yönetici olur.
    #[serde(default)]
    yonetici: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Oturum {
    kullanici_id: String,
    bitis: u64,
    /// Anahtarın verildiği an. Eski kayıtlarda yok (0): ilk istekte yenilenir.
    #[serde(default)]
    verilis: u64,
}

/// Bir kullanıcı adı için art arda hatalı giriş sayısı ve kilidin bittiği an.
#[derive(Clone, Copy, Default)]
struct Deneme {
    hata: u32,
    kilit_bitis: u64,
}

/// Giriş yapmış kullanıcının dışarıya verilen bilgisi.
#[derive(Clone, Serialize)]
pub struct Kimlik {
    pub id: String,
    pub kullanici_adi: String,
    pub gorunen_ad: String,
    pub kisilik: String,
    pub yonetici: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Durum {
    kullanicilar: Vec<Kullanici>,
    /// anahtar: oturum anahtarının SHA-256 özeti (hex)
    oturumlar: HashMap<String, Oturum>,
}

pub struct Hesaplar {
    klasor: PathBuf,
    durum: Mutex<Durum>,
    /// Hatalı giriş sayaçları (bellekte; servis yeniden başlayınca sıfırlanır).
    denemeler: Mutex<HashMap<String, Deneme>>,
}

fn simdi() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn hex(bayt: &[u8]) -> String {
    bayt.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn rastgele(n: usize) -> Result<Vec<u8>> {
    let mut v = vec![0u8; n];
    getrandom::getrandom(&mut v).map_err(|e| anyhow::anyhow!("rastgele sayı üretilemedi: {e}"))?;
    Ok(v)
}

fn anahtar_ozeti(anahtar: &str) -> String {
    hex(&Sha256::digest(anahtar.as_bytes()))
}

fn atomik_yaz(yol: &Path, veri: &[u8]) -> Result<()> {
    use std::io::Write;
    crate::dosya::atomik_yayinla(yol, |w| {
        w.write_all(veri)?;
        Ok(())
    })
}

/// Kullanıcı adını denetler ve küçük harfe çevirir (Türkçe karakterler serbest).
fn kullanici_adi_denetle(ad: &str) -> Result<String> {
    let ad = ad.trim().to_lowercase();
    let uzunluk = ad.chars().count();
    if !(3..=32).contains(&uzunluk) {
        bail!("kullanıcı adı 3-32 karakter olmalı");
    }
    if !ad
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
    {
        bail!("kullanıcı adında sadece harf, rakam, nokta ve alt çizgi olabilir");
    }
    Ok(ad)
}

impl Hesaplar {
    /// `klasor` altında hesaplar.json ve sohbetler/ tutulur.
    pub fn ac(klasor: &Path) -> Result<Self> {
        std::fs::create_dir_all(klasor.join("sohbetler"))?;
        let yol = klasor.join("hesaplar.json");
        let mut durum: Durum = match std::fs::read(&yol) {
            Ok(b) => serde_json::from_slice(&b).context("hesaplar.json bozuk")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Durum::default(),
            Err(e) => return Err(e.into()),
        };
        anyhow::ensure!(
            durum
                .kullanicilar
                .iter()
                .all(|k| k.id.len() == 16 && k.id.bytes().all(|b| b.is_ascii_hexdigit())),
            "hesap dosyasında geçersiz kullanıcı kimliği"
        );
        let t = simdi();
        durum.oturumlar.retain(|_, o| o.bitis > t); // süresi dolanları at
        // Yönetici rolü sonradan eklendi: eski verilerde kimse yönetici değil -> en eski hesap olur
        let degisti = yoneticiyi_garantile(&mut durum);
        let h = Self {
            klasor: klasor.to_path_buf(),
            durum: Mutex::new(durum),
            denemeler: Mutex::new(HashMap::new()),
        };
        if degisti {
            let d = h.kilit()?;
            h.kaydet(&d)?;
        }
        Ok(h)
    }

    fn kaydet(&self, durum: &Durum) -> Result<()> {
        atomik_yaz(
            &self.klasor.join("hesaplar.json"),
            &serde_json::to_vec_pretty(durum)?,
        )
    }

    fn guncelle<T>(&self, degisiklik: impl FnOnce(&mut Durum) -> Result<T>) -> Result<T> {
        let mut d = self.kilit()?;
        let mut yeni = d.clone();
        let sonuc = degisiklik(&mut yeni)?;
        self.kaydet(&yeni)?;
        *d = yeni;
        Ok(sonuc)
    }

    fn kilit(&self) -> Result<std::sync::MutexGuard<'_, Durum>> {
        self.durum
            .lock()
            .map_err(|_| anyhow::anyhow!("hesap kilidi bozuk"))
    }

    /// Yeni hesap açar ve oturum başlatır. Dönen değer: (oturum anahtarı, kimlik)
    pub fn kayit(
        &self,
        kullanici_adi: &str,
        gorunen_ad: &str,
        parola: &str,
    ) -> Result<(String, Kimlik)> {
        let kullanici_adi = kullanici_adi_denetle(kullanici_adi)?;
        let gorunen_ad = gorunen_ad.trim();
        let gorunen_ad = if gorunen_ad.is_empty() {
            kullanici_adi.clone()
        } else {
            gorunen_ad.chars().take(40).collect()
        };
        if parola.chars().count() < 6 {
            bail!("parola en az 6 karakter olmalı");
        }
        if self
            .kilit()?
            .kullanicilar
            .iter()
            .any(|k| k.kullanici_adi == kullanici_adi)
        {
            bail!("bu kullanıcı adı alınmış");
        }

        // Yavaş Argon2 hesabı kilit dışında
        let tuz = SaltString::encode_b64(&rastgele(16)?).map_err(|e| anyhow::anyhow!("{e}"))?;
        let ozet = Argon2::default()
            .hash_password(parola.as_bytes(), &tuz)
            .map_err(|e| anyhow::anyhow!("parola özetlenemedi: {e}"))?
            .to_string();
        let kullanici = Kullanici {
            id: hex(&rastgele(8)?),
            kullanici_adi,
            gorunen_ad,
            parola_ozeti: ozet,
            olusturma: simdi(),
            kisilik: String::new(),
            yonetici: false, // ilk hesapsa aşağıda yoneticiyi_garantile yönetici yapar
        };

        self.guncelle(|d| {
            // Kilit bırakılmışken aynı ad alınmış olabilir (yarış durumu / race condition): tekrar bak
            if d.kullanicilar
                .iter()
                .any(|k| k.kullanici_adi == kullanici.kullanici_adi)
            {
                bail!("bu kullanıcı adı alınmış");
            }
            d.kullanicilar.push(kullanici);
            yoneticiyi_garantile(d); // ilk hesap yönetici olur
            let kimlik = kimlik(d.kullanicilar.last().expect("az önce eklendi"));
            let anahtar = Self::oturum_ekle(d, &kimlik.id)?;
            Ok((anahtar, kimlik))
        })
    }

    /// Kullanıcı adı + parola doğruysa oturum başlatır.
    /// Kullanıcı adı kilitliyse kalan saniye.
    fn kilit_kalan(&self, ad: &str) -> Option<u64> {
        let d = self.denemeler.lock().unwrap_or_else(|e| e.into_inner());
        let bitis = d.get(ad)?.kilit_bitis;
        let t = simdi();
        (bitis > t).then(|| bitis - t)
    }

    /// Hatalı girişi sayar; sınır aşıldıysa kilidi başlatır/uzatır.
    fn hatali_giris(&self, ad: &str) {
        let mut d = self.denemeler.lock().unwrap_or_else(|e| e.into_inner());
        if d.len() >= 4096 && !d.contains_key(ad) {
            // Sınırsız büyümesin: kilidi bitmiş kayıtları at
            let t = simdi();
            d.retain(|_, x| x.kilit_bitis > t);
        }
        let x = d.entry(ad.to_string()).or_default();
        x.hata += 1;
        if x.hata >= HATALI_GIRIS_SINIRI {
            let kat = (x.hata - HATALI_GIRIS_SINIRI).min(5);
            let sure = (ILK_KILIT_SN << kat).min(EN_UZUN_KILIT_SN);
            x.kilit_bitis = simdi() + sure;
        }
    }

    pub fn giris(&self, kullanici_adi: &str, parola: &str) -> Result<(String, Kimlik)> {
        let ad = kullanici_adi.trim().to_lowercase();
        // Kilitliyken parola hiç denenmez: kaba kuvvet denemesi de Argon2 maliyeti de durur.
        if let Some(kalan) = self.kilit_kalan(&ad) {
            bail!("çok fazla hatalı deneme; {kalan} sn sonra tekrar dene");
        }
        let sonuc = self.giris_dene(&ad, parola);
        match &sonuc {
            Ok(_) => {
                self.denemeler
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&ad);
            }
            Err(_) => self.hatali_giris(&ad),
        }
        sonuc
    }

    fn giris_dene(&self, ad: &str, parola: &str) -> Result<(String, Kimlik)> {
        let kullanici = self
            .kilit()?
            .kullanicilar
            .iter()
            .find(|k| k.kullanici_adi == ad)
            .cloned();
        // Kullanıcı yoksa da aynı hatayı ver: hangi adların kayıtlı olduğu dışarı sızmasın
        let Some(kullanici) = kullanici else {
            bail!("kullanıcı adı veya parola hatalı")
        };

        let ozet = PasswordHash::new(&kullanici.parola_ozeti)
            .map_err(|e| anyhow::anyhow!("kayıtlı özet bozuk: {e}"))?;
        if Argon2::default()
            .verify_password(parola.as_bytes(), &ozet)
            .is_err()
        {
            bail!("kullanıcı adı veya parola hatalı");
        }
        self.guncelle(|d| {
            let guncel = d
                .kullanicilar
                .iter()
                .find(|k| k.id == kullanici.id && k.parola_ozeti == kullanici.parola_ozeti)
                .context("hesap değişti, yeniden giriş yapın")?;
            let kimlik = kimlik(guncel);
            let anahtar = Self::oturum_ekle(d, &kimlik.id)?;
            Ok((anahtar, kimlik))
        })
    }

    fn oturum_ekle(d: &mut Durum, kullanici_id: &str) -> Result<String> {
        d.oturumlar.retain(|_, o| o.bitis > simdi());
        let anahtar = hex(&rastgele(32)?); // 256 bit
        d.oturumlar.insert(
            anahtar_ozeti(&anahtar),
            Oturum {
                kullanici_id: kullanici_id.to_string(),
                bitis: simdi() + OTURUM_OMRU_SN,
                verilis: simdi(),
            },
        );
        Ok(anahtar)
    }

    /// Oturum anahtarı `OTURUM_YENILEME_SN`'den eskiyse yenisini verir (rotasyon).
    /// Eski anahtar kısa bir süre daha geçerli kalır; yeni anahtar çerezle tarayıcıya gider.
    pub fn oturumu_yenile(&self, anahtar: &str) -> Result<Option<String>> {
        let ozet = anahtar_ozeti(anahtar);
        let t = simdi();
        let eski = {
            let d = self.kilit()?;
            matches!(d.oturumlar.get(&ozet),
                Some(o) if o.bitis > t && o.verilis + OTURUM_YENILEME_SN <= t)
        };
        if !eski {
            return Ok(None);
        }
        self.guncelle(|d| {
            let Some(o) = d.oturumlar.get_mut(&ozet) else {
                return Ok(None);
            };
            // Başka bir istek aynı anda yenilediyse ikinci kez yenileme
            if o.verilis + OTURUM_YENILEME_SN > t || o.bitis <= t {
                return Ok(None);
            }
            o.bitis = o.bitis.min(t + ESKI_ANAHTAR_PAYI_SN);
            o.verilis = t;
            let kullanici = o.kullanici_id.clone();
            Self::oturum_ekle(d, &kullanici).map(Some)
        })
    }

    /// Oturum anahtarından kullanıcıyı bulur (geçersiz / süresi dolmuşsa None).
    pub fn dogrula(&self, anahtar: &str) -> Option<Kimlik> {
        let d = self.kilit().ok()?;
        let o = d.oturumlar.get(&anahtar_ozeti(anahtar))?;
        if o.bitis <= simdi() {
            return None;
        }
        d.kullanicilar
            .iter()
            .find(|k| k.id == o.kullanici_id)
            .map(kimlik)
    }

    pub fn cikis(&self, anahtar: &str) -> Result<()> {
        if !self
            .kilit()?
            .oturumlar
            .contains_key(&anahtar_ozeti(anahtar))
        {
            return Ok(());
        }
        self.guncelle(|d| {
            d.oturumlar.remove(&anahtar_ozeti(anahtar));
            Ok(())
        })
    }

    /// Parolayı doğrular (yavaş Argon2 işlemi kilit dışında yapılır).
    fn dogrulanan_parola_ozeti(&self, kullanici_id: &str, parola: &str) -> Result<Option<String>> {
        let ozet = self
            .kilit()?
            .kullanicilar
            .iter()
            .find(|k| k.id == kullanici_id)
            .map(|k| k.parola_ozeti.clone())
            .context("kullanıcı bulunamadı")?;
        let phc =
            PasswordHash::new(&ozet).map_err(|e| anyhow::anyhow!("kayıtlı özet bozuk: {e}"))?;
        Ok(Argon2::default()
            .verify_password(parola.as_bytes(), &phc)
            .is_ok()
            .then_some(ozet))
    }

    /// Görünen adı değiştirir.
    pub fn ad_degistir(&self, k: &Kimlik, yeni: &str) -> Result<Kimlik> {
        let yeni: String = yeni.trim().chars().take(40).collect();
        if yeni.is_empty() {
            bail!("ad boş olamaz");
        }
        self.guncelle(|d| {
            let kullanici = d
                .kullanicilar
                .iter_mut()
                .find(|x| x.id == k.id)
                .context("kullanıcı bulunamadı")?;
            kullanici.gorunen_ad = yeni;
            let sonuc = kimlik(kullanici);
            Ok(sonuc)
        })
    }

    /// Yakamoz'un kişiliğini değiştirir (sadece rag::TARZLAR'daki değerler kabul edilir).
    pub fn kisilik_degistir(&self, k: &Kimlik, yeni: &str) -> Result<Kimlik> {
        if !crate::rag::TARZLAR.iter().any(|t| t.id == yeni) {
            bail!("bilinmeyen kişilik");
        }
        self.guncelle(|d| {
            let kullanici = d
                .kullanicilar
                .iter_mut()
                .find(|x| x.id == k.id)
                .context("kullanıcı bulunamadı")?;
            kullanici.kisilik = yeni.to_string();
            let sonuc = kimlik(kullanici);
            Ok(sonuc)
        })
    }

    /// Parolayı değiştirir. Güvenlik için bu oturum dışındaki TÜM oturumlar kapatılır
    /// (parola çalındıysa, onu kullanan başka bir cihaz da atılmış olur).
    pub fn parola_degistir(
        &self,
        k: &Kimlik,
        mevcut_anahtar: &str,
        eski: &str,
        yeni: &str,
    ) -> Result<()> {
        if yeni.chars().count() < 6 {
            bail!("yeni parola en az 6 karakter olmalı");
        }
        let Some(eski_ozet) = self.dogrulanan_parola_ozeti(&k.id, eski)? else {
            std::thread::sleep(std::time::Duration::from_millis(400));
            bail!("mevcut parola hatalı");
        };
        let tuz = SaltString::encode_b64(&rastgele(16)?).map_err(|e| anyhow::anyhow!("{e}"))?;
        let ozet = Argon2::default()
            .hash_password(yeni.as_bytes(), &tuz)
            .map_err(|e| anyhow::anyhow!("parola özetlenemedi: {e}"))?
            .to_string();
        self.guncelle(|d| {
            let kullanici = d
                .kullanicilar
                .iter_mut()
                .find(|x| x.id == k.id && x.parola_ozeti == eski_ozet)
                .context("hesap değişti, yeniden deneyin")?;
            kullanici.parola_ozeti = ozet;
            let bu = anahtar_ozeti(mevcut_anahtar);
            d.oturumlar
                .retain(|ozet, o| o.kullanici_id != k.id || *ozet == bu);
            Ok(())
        })
    }

    /// Bu oturum dışındaki oturumları kapatır. Kapatılan oturum sayısını döndürür.
    pub fn diger_oturumlari_kapat(&self, k: &Kimlik, mevcut_anahtar: &str) -> Result<usize> {
        self.guncelle(|d| {
            let bu = anahtar_ozeti(mevcut_anahtar);
            let once = d.oturumlar.len();
            d.oturumlar
                .retain(|ozet, o| o.kullanici_id != k.id || *ozet == bu);
            let kapanan = once - d.oturumlar.len();
            Ok(kapanan)
        })
    }

    /// Hesabı tamamen siler: kullanıcı kaydı, tüm oturumları ve sohbet dosyası.
    /// Yanlışlıkla silmeye karşı parola tekrar istenir.
    pub fn hesabi_sil(&self, k: &Kimlik, parola: &str) -> Result<()> {
        let Some(ozet) = self.dogrulanan_parola_ozeti(&k.id, parola)? else {
            std::thread::sleep(std::time::Duration::from_millis(400));
            bail!("parola hatalı");
        };
        self.guncelle(|d| {
            anyhow::ensure!(
                d.kullanicilar
                    .iter()
                    .any(|x| x.id == k.id && x.parola_ozeti == ozet),
                "hesap değişti, yeniden deneyin"
            );
            d.kullanicilar.retain(|x| x.id != k.id);
            d.oturumlar.retain(|_, o| o.kullanici_id != k.id);
            yoneticiyi_garantile(d);
            Ok(())
        })?;
        match std::fs::remove_dir_all(
            self.klasor
                .join("sohbetler")
                .join(format!("{}-dersler", k.id)),
        ) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        match std::fs::remove_file(self.sohbet_yolu(&k.id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Silinen bir dersin bütün kullanıcılardaki sohbet kayıtlarını kaldırır.
    /// Sohbet yazımlarıyla çakışmasın diye hesap kilidi altında çalışır.
    pub fn ders_sohbetlerini_sil(&self, ders: &str) -> Result<usize> {
        let _kilit = self.kilit()?;
        let okuyucu = match std::fs::read_dir(self.klasor.join("sohbetler")) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.into()),
        };
        let mut silinen = 0;
        for giris in okuyucu {
            let giris = giris?;
            // Bağlantılar (symlink) is_dir sayılmaz, atlanır
            if !giris.file_type()?.is_dir()
                || !giris.file_name().to_string_lossy().ends_with("-dersler")
            {
                continue;
            }
            match std::fs::remove_file(giris.path().join(format!("ders-{ders}.json"))) {
                Ok(()) => silinen += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(silinen)
    }

    fn sohbet_yolu(&self, kullanici_id: &str) -> PathBuf {
        // id sadece hex karakterlerden oluşur (biz ürettik), yol dışına çıkamaz
        self.klasor
            .join("sohbetler")
            .join(format!("{kullanici_id}.json"))
    }

    pub fn kullanici_listesi(&self) -> Result<Vec<Kimlik>> {
        Ok(self.kilit()?.kullanicilar.iter().map(kimlik).collect())
    }

    fn sohbet_dosya_yolu(&self, kullanici_id: &str, ders: Option<&str>) -> PathBuf {
        if let Some(ders) = ders {
            self.klasor
                .join("sohbetler")
                .join(format!("{kullanici_id}-dersler"))
                .join(format!("ders-{ders}.json"))
        } else {
            self.sohbet_yolu(kullanici_id)
        }
    }

    /// Kullanıcının sohbetlerini ham JSON olarak döndürür (yoksa "[]").
    pub fn sohbetleri_oku(&self, k: &Kimlik, ders: Option<&str>) -> Result<Vec<u8>> {
        let d = self.kilit()?;
        anyhow::ensure!(
            d.kullanicilar.iter().any(|x| x.id == k.id),
            "kullanıcı bulunamadı"
        );
        match std::fs::read(self.sohbet_dosya_yolu(&k.id, ders)) {
            Ok(b) => Ok(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(b"[]".to_vec()),
            Err(e) => Err(e.into()),
        }
    }

    /// Kullanıcının sohbetlerini kaydeder. İçerik istemcinin biçimindedir; sunucu sadece
    /// geçerli bir JSON dizisi olduğunu ve boyut sınırını denetler.
    pub fn sohbetleri_yaz(&self, k: &Kimlik, ders: Option<&str>, govde: &[u8]) -> Result<()> {
        if govde.len() > MAX_SOHBET_BAYT {
            bail!("sohbet kaydı çok büyük");
        }
        let deger: serde_json::Value = serde_json::from_slice(govde).context("geçersiz JSON")?;
        if !deger.is_array() {
            bail!("sohbetler bir dizi olmalı");
        }
        let d = self.kilit()?;
        anyhow::ensure!(
            d.kullanicilar.iter().any(|x| x.id == k.id),
            "kullanıcı bulunamadı"
        );
        let yol = self.sohbet_dosya_yolu(&k.id, ders);
        if let Some(klasor) = yol.parent() {
            std::fs::create_dir_all(klasor)?;
        }
        atomik_yaz(&yol, govde)
    }
}

fn kimlik(k: &Kullanici) -> Kimlik {
    Kimlik {
        id: k.id.clone(),
        kullanici_adi: k.kullanici_adi.clone(),
        gorunen_ad: k.gorunen_ad.clone(),
        kisilik: if k.kisilik.is_empty() {
            "dengeli".into()
        } else {
            k.kisilik.clone()
        },
        yonetici: k.yonetici,
    }
}

/// Her zaman tam olarak bir yönetici olsun: hiç yoksa (ilk kurulum, eski veri ya da yönetici
/// hesabını sildi) en eski hesap yönetici yapılır. Değişiklik olduysa true döner.
fn yoneticiyi_garantile(d: &mut Durum) -> bool {
    if d.kullanicilar.is_empty() || d.kullanicilar.iter().any(|k| k.yonetici) {
        return false;
    }
    if let Some(en_eski) = d.kullanicilar.iter_mut().min_by_key(|k| k.olusturma) {
        en_eski.yonetici = true;
    }
    true
}

#[cfg(test)]
mod testler {
    use super::*;

    fn gecici_klasor(ad: &str) -> PathBuf {
        let k =
            std::env::temp_dir().join(format!("yakamoz-test-{ad}-{}", hex(&rastgele(4).unwrap())));
        std::fs::create_dir_all(&k).unwrap();
        k
    }

    #[test]
    fn kayit_giris_cikis() {
        let klasor = gecici_klasor("hesap");
        let h = Hesaplar::ac(&klasor).unwrap();
        let (anahtar, kimlik) = h.kayit("Ilayda", "İlayda", "gizli123").unwrap();
        assert_eq!(kimlik.kullanici_adi, "ilayda");
        assert_eq!(h.dogrula(&anahtar).unwrap().gorunen_ad, "İlayda");

        assert!(
            h.kayit("ilayda", "", "baskaparola").is_err(),
            "aynı ad ikinci kez alınamaz"
        );
        assert!(h.giris("ilayda", "yanlis!!").is_err());
        assert!(h.giris("yok_boyle_biri", "gizli123").is_err());
        let (anahtar2, _) = h.giris("ILAYDA", "gizli123").unwrap();

        h.cikis(&anahtar).unwrap();
        assert!(
            h.dogrula(&anahtar).is_none(),
            "çıkıştan sonra oturum geçersiz"
        );
        assert!(h.dogrula(&anahtar2).is_some(), "diğer oturum etkilenmez");

        // Diskten yeniden açınca kullanıcı ve oturum korunur; parola düz metin saklanmaz
        let h2 = Hesaplar::ac(&klasor).unwrap();
        assert!(h2.dogrula(&anahtar2).is_some());
        let dosya = std::fs::read_to_string(klasor.join("hesaplar.json")).unwrap();
        assert!(!dosya.contains("gizli123"));
        assert!(
            !dosya.contains(&anahtar2),
            "oturum anahtarı diskte açık saklanmaz"
        );
        let _ = std::fs::remove_dir_all(klasor);
    }

    #[test]
    fn hatali_girislerde_kilit_ve_oturum_rotasyonu() {
        let klasor = gecici_klasor("kilit");
        let h = Hesaplar::ac(&klasor).unwrap();
        let (anahtar, _) = h.kayit("ayse", "Ayşe", "dogru123").unwrap();
        for _ in 0..HATALI_GIRIS_SINIRI {
            assert!(h.giris("ayse", "yanlis").is_err());
        }
        // Kilitliyken doğru parola da reddedilir
        let e = h.giris("ayse", "dogru123").err().unwrap().to_string();
        assert!(e.contains("çok fazla hatalı deneme"), "{e}");
        // Kilit bitince doğru parola girer ve sayaç sıfırlanır
        h.denemeler
            .lock()
            .unwrap()
            .get_mut("ayse")
            .unwrap()
            .kilit_bitis = 0;
        h.giris("ayse", "dogru123").unwrap();
        assert!(!h.denemeler.lock().unwrap().contains_key("ayse"));

        // Yeni anahtar yenilenmez; 24 saatten eskisi yenilenir, eskisi kısa süre geçerli kalır
        assert!(h.oturumu_yenile(&anahtar).unwrap().is_none());
        {
            let mut d = h.durum.lock().unwrap();
            d.oturumlar
                .get_mut(&anahtar_ozeti(&anahtar))
                .unwrap()
                .verilis = 0;
        }
        let yeni = h.oturumu_yenile(&anahtar).unwrap().expect("yenilenmeli");
        assert_ne!(yeni, anahtar);
        assert!(h.dogrula(&yeni).is_some());
        let eski_bitis = h.durum.lock().unwrap().oturumlar[&anahtar_ozeti(&anahtar)].bitis;
        assert!(eski_bitis <= simdi() + ESKI_ANAHTAR_PAYI_SN);
        assert!(
            h.oturumu_yenile(&anahtar).unwrap().is_none(),
            "aynı anahtar iki kez yenilenmez"
        );
        let _ = std::fs::remove_dir_all(klasor);
    }

    #[test]
    fn ayarlar_islemleri() {
        let klasor = gecici_klasor("ayar");
        let h = Hesaplar::ac(&klasor).unwrap();
        let (a1, k) = h.kayit("ilayda", "ilayda", "eski123").unwrap();
        let (a2, _) = h.giris("ilayda", "eski123").unwrap(); // ikinci cihaz

        assert_eq!(h.ad_degistir(&k, "  İlayda ").unwrap().gorunen_ad, "İlayda");
        assert!(h.ad_degistir(&k, "   ").is_err());

        assert!(k.yonetici, "ilk hesap yönetici");
        let (_, ikinci) = h.kayit("ayse", "Ayşe", "parola2").unwrap();
        assert!(!ikinci.yonetici, "sonraki hesaplar yönetici değil");
        assert_eq!(k.kisilik, "dengeli", "varsayılan kişilik");
        assert_eq!(
            h.kisilik_degistir(&k, "akademik").unwrap().kisilik,
            "akademik"
        );
        assert!(
            h.kisilik_degistir(&k, "kotu_niyetli").is_err(),
            "listede olmayan kabul edilmez"
        );
        assert_eq!(h.dogrula(&a1).unwrap().kisilik, "akademik");

        // Parola değişince diğer cihaz atılır, bu cihaz kalır
        assert!(h.parola_degistir(&k, &a1, "yanlis", "yeni456").is_err());
        h.parola_degistir(&k, &a1, "eski123", "yeni456").unwrap();
        assert!(h.dogrula(&a1).is_some());
        assert!(h.dogrula(&a2).is_none());
        assert!(h.giris("ilayda", "eski123").is_err());
        let (a3, _) = h.giris("ilayda", "yeni456").unwrap();
        assert_eq!(h.diger_oturumlari_kapat(&k, &a1).unwrap(), 1);
        assert!(h.dogrula(&a3).is_none());

        // Hesap silme: parola ister, sonra her şey gider
        h.sohbetleri_yaz(&k, None, b"[1]").unwrap();
        assert!(h.hesabi_sil(&k, "yanlis").is_err());
        h.hesabi_sil(&k, "yeni456").unwrap();
        assert!(h.dogrula(&a1).is_none());
        assert!(h.giris("ilayda", "yeni456").is_err());
        assert!(!h.sohbet_yolu(&k.id).exists());
        let (_, ayse) = h.giris("ayse", "parola2").unwrap();
        assert!(ayse.yonetici, "yönetici silinince rol en eski hesaba geçer");
        let _ = std::fs::remove_dir_all(klasor);
    }

    #[test]
    fn denetimler() {
        assert!(kullanici_adi_denetle("ab").is_err());
        assert!(kullanici_adi_denetle("../etc").is_err());
        assert!(kullanici_adi_denetle("ayşe nur").is_err());
        assert_eq!(kullanici_adi_denetle(" Ayşe.Nur_1 ").unwrap(), "ayşe.nur_1");
    }

    #[test]
    fn sohbet_kaydi() {
        let klasor = gecici_klasor("sohbet");
        let h = Hesaplar::ac(&klasor).unwrap();
        let (_, k) = h.kayit("ayse", "", "parola1").unwrap();
        assert_eq!(h.sohbetleri_oku(&k, None).unwrap(), b"[]");
        h.sohbetleri_yaz(&k, None, br#"[{"id":"x","mesajlar":[]}]"#)
            .unwrap();
        assert!(
            String::from_utf8(h.sohbetleri_oku(&k, None).unwrap())
                .unwrap()
                .contains("\"x\"")
        );
        h.sohbetleri_yaz(&k, Some("yaz-305"), b"[1]").unwrap();
        assert_eq!(h.sohbetleri_oku(&k, Some("yaz-305")).unwrap(), b"[1]");
        assert_eq!(h.sohbetleri_oku(&k, Some("yaz-315")).unwrap(), b"[]");
        assert!(
            h.sohbetleri_yaz(&k, None, b"{}").is_err(),
            "dizi olmayan reddedilir"
        );
        assert!(h.sohbetleri_yaz(&k, None, b"bozuk").is_err());
        let _ = std::fs::remove_dir_all(klasor);
    }

    #[test]
    fn disk_hatasinda_hesap_durumu_degismez() {
        let klasor =
            std::env::temp_dir().join(format!("yakamoz_hesap_yazma_hatasi_{}", std::process::id()));
        let h = Hesaplar::ac(&klasor).unwrap();
        let (anahtar, k) = h.kayit("deneme", "Eski", "sifre123").unwrap();
        let hedef = klasor.join("hesaplar.json");
        let yedek = klasor.join("hesaplar.yedek");
        std::fs::rename(&hedef, &yedek).unwrap();
        std::fs::create_dir(&hedef).unwrap();
        assert!(h.ad_degistir(&k, "Yeni").is_err());
        assert_eq!(h.dogrula(&anahtar).unwrap().gorunen_ad, "Eski");
        std::fs::remove_dir_all(klasor).unwrap();
    }
}
