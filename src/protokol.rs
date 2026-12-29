//! İstemci ile servis arasındaki iletişim protokolü.
//!
//! Çerçeveleme (framing): "satır başına bir JSON" (newline-delimited JSON, NDJSON).
//! TCP bir bayt AKIŞIDIR; mesaj sınırlarını korumaz. Bu yüzden her mesajın nerede
//! bittiğini belirtmemiz gerekir. JSON metinleri içindeki satır sonları `\n` olarak
//! kaçışlandığından (escape), gerçek bir '\n' baytı her zaman mesaj sonunu gösterir.
//!
//! Örnek oturum:
//!   istemci -> {"tip":"sor","soru":"Big-O nedir?","k":4}
//!   servis  -> {"tip":"kuyruk","onunuzde":1}
//!   servis  -> {"tip":"parca","metin":"Big-O "}
//!   servis  -> {"tip":"parca","metin":"gösterimi..."}
//!   servis  -> {"tip":"kaynaklar","liste":[...]}
//!   servis  -> {"tip":"bitti","sure_ms":6120}

use std::io::{BufRead, Write};

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "tip", rename_all = "snake_case")]
pub enum Istek {
    /// Soru sor / mesaj gönder
    Sor(SoruIstegi),
    /// Servisin anlık durumunu iste
    Durum,
    /// Notlar klasörünü yeniden indekslemesini iste
    Indeksle,
    /// Bağlantının ilk satırı: servisin `veri/cli.anahtar` dosyasına yazdığı anahtar.
    /// Dosyayı yalnızca servisin sahibi okuyabildiği için bu, istemcinin aynı Windows
    /// kullanıcısı olduğunu kanıtlar. Başarılıysa cevap verilmez.
    Kimlik { anahtar: String },
}

/// Bir soru isteğinin tüm alanları. Yeni alanlar `default` ile eklenir; böylece eski
/// istemciler (alanı hiç göndermeyenler) bozulmadan çalışmaya devam eder.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SoruIstegi {
    pub soru: String,
    #[serde(default = "varsayilan_k")]
    pub k: usize,
    /// Önceki mesajlar (eskiden yeniye). Servis durumsuzdur (stateless): sohbet geçmişini
    /// istemci tutar ve her soruyla birlikte gönderir.
    #[serde(default)]
    pub gecmis: Vec<GecmisMesaj>,
    /// Mesaja eklenen belgelerin metni (PDF/TXT/MD; metin /api/metin ile çıkarılır)
    #[serde(default)]
    pub ekler: Vec<Ek>,
    /// Mesaja eklenen resimler: base64 kodlu PNG/JPEG baytları
    #[serde(default)]
    pub resimler: Vec<String>,
    /// Giriş yapmış kullanıcının görünen adı. İstemciden OKUNMAZ (skip): sunucu oturumdan doldurur.
    #[serde(skip)]
    pub kullanici_adi: Option<String>,
    /// Kullanıcının seçtiği kişilik ("iyimser", "akademik"...). Bu da hesaptan gelir (skip).
    #[serde(skip)]
    pub kisilik: String,
    /// Gönderen hesabın kimliği (sistem panelinde mesaj metnini sadece sahibine göstermek için)
    #[serde(skip)]
    pub kullanici_id: Option<String>,
    /// Yalnızca yetkili HTTP yönlendirmesi tarafından atanır.
    #[serde(skip)]
    pub ders_id: Option<String>,
}

/// Mesaja eklenmiş bir belge.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ek {
    pub ad: String,
    pub metin: String,
}

/// Base64 metnini baytlara çevirir (resimler JSON içinde böyle taşınır).
///
/// Her 4 karakter 6'şar bitten 24 bit = 3 bayt taşır. Ek kütüphane yerine elle yazıldı;
/// `data:image/png;base64,` öneki varsa atlanır, boşluklar yok sayılır.
pub fn base64_coz(metin: &str) -> anyhow::Result<Vec<u8>> {
    let metin = metin.split_once(";base64,").map_or(metin, |(_, v)| v);
    let deger = |c: u8| -> anyhow::Result<u32> {
        Ok(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => anyhow::bail!("geçersiz base64 karakteri: {:?}", c as char),
        } as u32)
    };
    let mut cikti = Vec::with_capacity(metin.len() * 3 / 4);
    let (mut tampon, mut bit) = (0u32, 0u32);
    for c in metin
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
    {
        tampon = (tampon << 6) | deger(c)?;
        bit += 6;
        if bit >= 8 {
            bit -= 8;
            cikti.push((tampon >> bit) as u8);
            tampon &= (1 << bit) - 1;
        }
    }
    Ok(cikti)
}

/// Sohbet geçmişindeki tek bir mesaj.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GecmisMesaj {
    /// "kullanici" veya "asistan"
    pub rol: String,
    pub metin: String,
    /// Asistan mesajlarında servisin verdiği imza (`bitti.imza`). İmzasız ya da imzası
    /// tutmayan asistan mesajları modele verilmez (bkz. `imza` modülü).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imza: Option<String>,
}

fn varsayilan_k() -> usize {
    4
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KaynakBilgi {
    pub no: usize,
    pub etiket: String,
    pub skor: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub belge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sayfa: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pasaj: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anildi: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "tip", rename_all = "snake_case")]
pub enum Yanit {
    /// İstek kuyruğa alındı; önünde bu kadar istek var
    Kuyruk { onunuzde: usize },
    /// Cevabın bir parçası (token akışı)
    Parca { metin: String },
    /// Cevapta kullanılan kaynaklar
    Kaynaklar { liste: Vec<KaynakBilgi> },
    /// Cevap tamamlandı. `imza`: gönderilen cevap metninin imzası; istemci bunu geçmişte
    /// mesajla birlikte geri gönderir.
    Bitti {
        sure_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        imza: Option<String>,
    },
    /// Servis durumu
    Durum {
        calisma_suresi_sn: u64,
        cevaplanan: u64,
        kuyrukta: usize,
        aktif_baglanti: usize,
        parca_sayisi: usize,
        indeksleniyor: bool,
    },
    /// Bilgi mesajı
    Bilgi { mesaj: String },
    /// Hata
    Hata { mesaj: String },
}

impl Yanit {
    /// Bu yanıt bir isteğin son mesajı mı?
    pub fn son_mu(&self) -> bool {
        matches!(self, Yanit::Bitti { .. } | Yanit::Hata { .. })
    }
}

/// Bir mesajı tek satır JSON olarak yazar ve hemen gönderir (flush).
pub fn yaz<T: Serialize>(w: &mut impl Write, mesaj: &T) -> Result<()> {
    serde_json::to_writer(&mut *w, mesaj)?;
    w.write_all(b"\n")?;
    w.flush()?;
    Ok(())
}

/// Bir satır okuyup mesaja çevirir. Bağlantı kapandıysa `None` döner.
pub fn oku<T: for<'de> Deserialize<'de>>(r: &mut impl BufRead) -> Result<Option<T>> {
    let mut satir = String::new();
    const MAX_SATIR: u64 = 8 * 1024 * 1024;
    if std::io::Read::take(r, MAX_SATIR).read_line(&mut satir)? == 0 {
        return Ok(None);
    }
    anyhow::ensure!(satir.ends_with('\n'), "NDJSON satırı eksik ya da çok büyük");
    Ok(Some(serde_json::from_str(satir.trim_end())?))
}

#[cfg(test)]
mod testler {
    use super::*;

    #[test]
    fn gidis_donus() {
        let mut tampon = Vec::new();
        let soru = SoruIstegi {
            soru: "satır1\nsatır2".into(),
            k: 3,
            ..Default::default()
        };
        yaz(&mut tampon, &Istek::Sor(soru)).unwrap();
        yaz(&mut tampon, &Istek::Durum).unwrap();
        // Metin içindeki satır sonu kaçışlandı: toplam tam 2 gerçek satır var
        assert_eq!(tampon.iter().filter(|&&b| b == b'\n').count(), 2);

        let mut r = std::io::Cursor::new(tampon);
        match oku::<Istek>(&mut r).unwrap().unwrap() {
            Istek::Sor(s) => assert_eq!((s.soru.as_str(), s.k), ("satır1\nsatır2", 3)),
            _ => panic!(),
        }
        assert!(matches!(
            oku::<Istek>(&mut r).unwrap().unwrap(),
            Istek::Durum
        ));
        assert!(oku::<Istek>(&mut r).unwrap().is_none());
    }

    #[test]
    fn k_varsayilan() {
        let i: Istek = serde_json::from_str(r#"{"tip":"sor","soru":"x"}"#).unwrap();
        assert!(matches!(i, Istek::Sor(SoruIstegi { k: 4, .. })));
    }

    #[test]
    fn base64() {
        assert_eq!(base64_coz("TWVyaGFiYQ==").unwrap(), b"Merhaba");
        assert_eq!(base64_coz("data:image/png;base64,TWE=").unwrap(), b"Ma");
        assert_eq!(base64_coz("TW\nE=").unwrap(), b"Ma"); // boşluk yok sayılır
        assert!(base64_coz("T*E=").is_err());
    }

    #[test]
    fn parcali_ve_birlesik_cerceveler() {
        let ham = b"{\"tip\":\"durum\"}\n{\"tip\":\"indeksle\"}\n";
        let mut r = std::io::BufReader::with_capacity(2, &ham[..]);
        assert!(matches!(oku(&mut r).unwrap(), Some(Istek::Durum)));
        assert!(matches!(oku(&mut r).unwrap(), Some(Istek::Indeksle)));
        assert!(oku::<Istek>(&mut r).unwrap().is_none());
        assert!(oku::<Istek>(&mut &b"{\"tip\":\"durum\"}"[..]).is_err());
    }
}
