//! Elle yazılmış, minimal bir HTTP/1.1 sunucusu (web arayüzü için).
//!
//! Hazır bir web framework'ü kullanmak yerine HTTP'yi doğrudan TCP soketi üzerinde
//! uyguluyoruz. HTTP aslında metin tabanlı basit bir protokoldür:
//!
//!   POST /api/sor HTTP/1.1\r\n          <- istek satırı: yöntem, yol, sürüm
//!   Content-Length: 27\r\n              <- başlıklar (header)
//!   \r\n                                <- boş satır = başlıklar bitti
//!   {"soru":"Algoritma nedir?"}         <- gövde (body), tam Content-Length bayt
//!
//! Cevap akışı için "Server-Sent Events" (SSE) kullanılır: bağlantı açık kalır ve
//! sunucu her token geldikçe `data: {...}\n\n` satırı gönderir.
//!
//! Uç noktalar (endpoint):
//!   GET  /                -> web arayüzü (index.html, programın içine gömülü)
//!   GET  /api/durum       -> servis durumu (JSON)
//!   GET  /api/belgeler    -> notlar klasöründeki belgeler (JSON)
//!   POST /api/sor         -> soru sor, cevap SSE akışı olarak döner
//!   POST /api/yukle?ad=X  -> belge yükle (gövde = dosyanın ham baytları)
//!   POST /api/kayit, /api/giris, /api/cikis, GET /api/ben -> hesap işlemleri
//!   GET/PUT /api/sohbetler -> giriş yapmış kullanıcının sohbet kayıtları
//!   GET  /api/panel       -> sistem paneli canlı akışı (SSE, sadece yönetici)
//!
//! Kimlik doğrulama: girişte sunucu rastgele bir oturum anahtarı üretir ve
//! `Set-Cookie: yakamoz_oturum=...; HttpOnly; SameSite=Strict` ile tarayıcıya verir.
//! Tarayıcı sonraki her istekte bunu `Cookie:` başlığında geri yollar.
//! - HttpOnly: sayfadaki JavaScript çerezi okuyamaz (XSS ile çalınamaz)
//! - SameSite=Strict: başka bir siteden tetiklenen isteklere çerez eklenmez (CSRF koruması)

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::belge;
use crate::protokol::{SoruIstegi, Yanit};
use crate::servis::Paylasilan;

/// Arayüz HTML'i derleme sırasında programın içine gömülür (include_str!).
/// Böylece tek bir .exe dosyası yeterli olur, ayrı dosya dağıtmaya gerek kalmaz.
const ARAYUZ: &str = include_str!("../web/index.html");

/// Yüklenebilecek en büyük dosya (bellek tüketimine karşı koruma).
const MAX_YUKLEME: usize = 50 * 1024 * 1024;
/// Başlıkların toplam boyut sınırı (kötü niyetli dev başlıklara karşı koruma).
const MAX_BASLIK: usize = 16 * 1024;

/// Oturum çerezinin adı
const CEREZ: &str = "yakamoz_oturum";

struct Istek {
    yontem: String,
    yol: String,
    sorgu: String,
    /// Cookie başlığındaki oturum anahtarı (varsa)
    oturum: Option<String>,
    govde: Vec<u8>,
}

#[derive(serde::Deserialize)]
struct HesapGovdesi {
    kullanici_adi: String,
    parola: String,
    #[serde(default)]
    gorunen_ad: String,
}

pub fn isle(baglanti: TcpStream, p: &Paylasilan) -> Result<()> {
    let mut okuyucu = BufReader::new(baglanti.try_clone()?);
    let mut yazici = baglanti;

    let istek = match istek_oku(&mut okuyucu) {
        Ok(i) => i,
        Err(e) => return cevap(&mut yazici, 400, "text/plain; charset=utf-8", format!("Hatalı istek: {e}").as_bytes()),
    };

    // Herkese açık uç noktalar
    match (istek.yontem.as_str(), istek.yol.as_str()) {
        ("GET", "/") => return cevap(&mut yazici, 200, "text/html; charset=utf-8", ARAYUZ.as_bytes()),
        ("GET", "/api/durum") => return json_cevap(&mut yazici, 200, &p.durum()),
        ("POST", "/api/kayit" | "/api/giris") => return hesap_islemi(&mut yazici, p, &istek),
        ("POST", "/api/cikis") => {
            if let Some(o) = &istek.oturum {
                p.hesaplar.cikis(o)?;
            }
            // Max-Age=0: tarayıcı çerezi siler
            let silme = format!("Set-Cookie: {CEREZ}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0\r\n");
            return cevap_basliklarla(&mut yazici, 200, "application/json; charset=utf-8", &silme, b"{\"tamam\":true}");
        }
        _ => {}
    }

    // Buradan sonrası giriş gerektirir
    let Some(kimlik) = istek.oturum.as_deref().and_then(|o| p.hesaplar.dogrula(o)) else {
        return json_cevap(&mut yazici, 401, &serde_json::json!({ "hata": "giriş yapmalısın" }));
    };

    match (istek.yontem.as_str(), istek.yol.as_str()) {
        ("GET", "/api/ben") => json_cevap(&mut yazici, 200, &kimlik),
        ("GET", "/api/sohbetler") => {
            cevap(&mut yazici, 200, "application/json; charset=utf-8", &p.hesaplar.sohbetleri_oku(&kimlik)?)
        }
        ("PUT", "/api/sohbetler") => match p.hesaplar.sohbetleri_yaz(&kimlik, &istek.govde) {
            Ok(()) => json_cevap(&mut yazici, 200, &serde_json::json!({ "tamam": true })),
            Err(e) => json_cevap(&mut yazici, 400, &serde_json::json!({ "tamam": false, "hata": format!("{e:#}") })),
        },
        ("POST", "/api/hesap/ad" | "/api/hesap/kisilik" | "/api/hesap/parola" | "/api/hesap/oturumlar" | "/api/hesap/sil") => {
            ayar_islemi(&mut yazici, p, &istek, &kimlik)
        }
        ("GET", "/api/belgeler") => json_cevap(&mut yazici, 200, &belgeleri_listele(&p.ayarlar.notlar)?),
        ("POST", "/api/sor") => soru_akisi(&mut yazici, p, &istek.govde, &kimlik),
        // Sistem paneli: sadece yönetici. Yetki sunucuda denetlenir; arayüzde bağlantının
        // gizlenmesi tek başına güvenlik sağlamaz (adres elle yazılabilir).
        ("GET", "/api/panel") if !kimlik.yonetici => {
            json_cevap(&mut yazici, 403, &serde_json::json!({ "hata": "bu sayfayı sadece yönetici görebilir" }))
        }
        ("GET", "/api/panel") => panel_akisi(&mut yazici, p, istek.oturum.as_deref().unwrap_or(""), &kimlik),
        // Mesaja eklenen belgenin metnini çıkarır. Dosya diske ya da notlara KAYDEDİLMEZ,
        // sadece bellekte okunur; metin istemciye döner, istemci onu soruyla birlikte yollar.
        ("POST", "/api/metin") => match ek_metni(&istek.sorgu, &istek.govde) {
            Ok((ad, metin)) => json_cevap(&mut yazici, 200, &serde_json::json!({ "tamam": true, "ad": ad, "metin": metin })),
            Err(e) => json_cevap(&mut yazici, 400, &serde_json::json!({ "tamam": false, "hata": format!("{e:#}") })),
        },
        ("POST", "/api/yukle") => match belge_kaydet(&p.ayarlar.notlar, &istek.sorgu, &istek.govde) {
            Ok(ad) => json_cevap(&mut yazici, 200, &serde_json::json!({ "tamam": true, "ad": ad })),
            Err(e) => json_cevap(&mut yazici, 400, &serde_json::json!({ "tamam": false, "hata": format!("{e:#}") })),
        },
        _ => cevap(&mut yazici, 404, "text/plain; charset=utf-8", "Bulunamadı".as_bytes()),
    }
}

/// İstek satırını, başlıkları ve gövdeyi okur.
fn istek_oku(r: &mut impl BufRead) -> Result<Istek> {
    let mut satir = String::new();
    r.read_line(&mut satir)?;
    let mut parcalar = satir.split_whitespace();
    let yontem = parcalar.next().context("yöntem yok")?.to_string();
    let hedef = parcalar.next().context("yol yok")?;
    let (yol, sorgu) = hedef.split_once('?').unwrap_or((hedef, ""));
    let (yol, sorgu) = (yol.to_string(), sorgu.to_string());

    let mut uzunluk = 0usize;
    let mut toplam = 0usize;
    let mut oturum = None;
    loop {
        let mut baslik = String::new();
        let n = r.read_line(&mut baslik)?;
        toplam += n;
        if n == 0 || toplam > MAX_BASLIK {
            bail!("başlıklar eksik ya da çok büyük");
        }
        let baslik = baslik.trim_end();
        if baslik.is_empty() {
            break; // boş satır: başlıklar bitti
        }
        let Some((ad, deger)) = baslik.split_once(':') else { continue };
        let ad = ad.trim();
        if ad.eq_ignore_ascii_case("content-length") {
            uzunluk = deger.trim().parse().context("geçersiz Content-Length")?;
        } else if ad.eq_ignore_ascii_case("cookie") {
            // "Cookie: a=1; yakamoz_oturum=abc; b=2" -> "abc"
            oturum = deger
                .split(';')
                .filter_map(|c| c.trim().split_once('='))
                .find(|(ad, _)| *ad == CEREZ)
                .map(|(_, v)| v.to_string())
                .filter(|v| !v.is_empty());
        }
    }
    if uzunluk > MAX_YUKLEME {
        bail!("gövde çok büyük ({} MB sınırı)", MAX_YUKLEME / 1024 / 1024);
    }
    let mut govde = vec![0u8; uzunluk];
    r.read_exact(&mut govde)?;
    Ok(Istek { yontem, yol, sorgu, oturum, govde })
}

fn durum_metni(kod: u16) -> &'static str {
    match kod {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    }
}

fn cevap(w: &mut impl Write, kod: u16, tur: &str, govde: &[u8]) -> Result<()> {
    cevap_basliklarla(w, kod, tur, "", govde)
}

/// `ek_basliklar`: her biri "\r\n" ile biten ek başlık satırları (ör. Set-Cookie)
fn cevap_basliklarla(w: &mut impl Write, kod: u16, tur: &str, ek_basliklar: &str, govde: &[u8]) -> Result<()> {
    write!(
        w,
        "HTTP/1.1 {kod} {}\r\nContent-Type: {tur}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{ek_basliklar}Connection: close\r\n\r\n",
        durum_metni(kod),
        govde.len()
    )?;
    w.write_all(govde)?;
    w.flush()?;
    Ok(())
}

fn json_cevap(w: &mut impl Write, kod: u16, deger: &impl Serialize) -> Result<()> {
    cevap(w, kod, "application/json; charset=utf-8", &serde_json::to_vec(deger)?)
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct AyarGovdesi {
    gorunen_ad: String,
    kisilik: String,
    eski: String,
    yeni: String,
    parola: String,
}

/// Ayarlar penceresindeki hesap işlemleri (giriş yapmış kullanıcı için).
fn ayar_islemi(w: &mut TcpStream, p: &Paylasilan, istek: &Istek, kimlik: &crate::hesap::Kimlik) -> Result<()> {
    let g: AyarGovdesi = serde_json::from_slice(&istek.govde).unwrap_or_default();
    let anahtar = istek.oturum.as_deref().unwrap_or("");
    let h = &p.hesaplar;
    let sonuc: Result<serde_json::Value> = match istek.yol.as_str() {
        "/api/hesap/ad" => h.ad_degistir(kimlik, &g.gorunen_ad).map(|k| serde_json::json!(k)),
        "/api/hesap/kisilik" => h.kisilik_degistir(kimlik, &g.kisilik).map(|k| serde_json::json!(k)),
        "/api/hesap/parola" => h.parola_degistir(kimlik, anahtar, &g.eski, &g.yeni).map(|_| serde_json::json!({})),
        "/api/hesap/oturumlar" => h.diger_oturumlari_kapat(kimlik, anahtar).map(|n| serde_json::json!({ "kapanan": n })),
        "/api/hesap/sil" => {
            return match h.hesabi_sil(kimlik, &g.parola) {
                Ok(()) => {
                    let silme = format!("Set-Cookie: {CEREZ}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0\r\n");
                    cevap_basliklarla(w, 200, "application/json; charset=utf-8", &silme, b"{\"tamam\":true}")
                }
                Err(e) => json_cevap(w, 400, &serde_json::json!({ "hata": format!("{e:#}") })),
            };
        }
        _ => unreachable!("yönlendirmede sadece yukarıdaki yollar var"),
    };
    match sonuc {
        Ok(v) => json_cevap(w, 200, &v),
        Err(e) => json_cevap(w, 400, &serde_json::json!({ "hata": format!("{e:#}") })),
    }
}

/// Kayıt ya da giriş: başarılıysa oturum çerezini ayarlar.
fn hesap_islemi(w: &mut TcpStream, p: &Paylasilan, istek: &Istek) -> Result<()> {
    let g: HesapGovdesi = match serde_json::from_slice(&istek.govde) {
        Ok(g) => g,
        Err(_) => return json_cevap(w, 400, &serde_json::json!({ "hata": "eksik bilgi" })),
    };
    let sonuc = if istek.yol == "/api/kayit" {
        p.hesaplar.kayit(&g.kullanici_adi, &g.gorunen_ad, &g.parola)
    } else {
        p.hesaplar.giris(&g.kullanici_adi, &g.parola)
    };
    match sonuc {
        Ok((anahtar, kimlik)) => {
            let cerez = format!(
                "Set-Cookie: {CEREZ}={anahtar}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}\r\n",
                30 * 24 * 3600
            );
            let govde = serde_json::to_vec(&kimlik)?;
            cevap_basliklarla(w, 200, "application/json; charset=utf-8", &cerez, &govde)
        }
        Err(e) => {
            // Hatalı girişte kısa bekleme: parola tahminini (brute force) yavaşlatır
            if istek.yol == "/api/giris" {
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            json_cevap(w, 400, &serde_json::json!({ "hata": format!("{e:#}") }))
        }
    }
}

/// Sistem paneli akışı: yarım saniyede bir sistemin anlık görüntüsünü SSE ile gönderir.
/// Tarayıcı paneli kapatınca yazma hata verir ve döngü biter (thread serbest kalır).
/// Her 5 sn'de oturum yeniden denetlenir: yönetici çıkış yaparsa akış kendiliğinden kesilir.
fn panel_akisi(w: &mut TcpStream, p: &Paylasilan, oturum: &str, kimlik: &crate::hesap::Kimlik) -> Result<()> {
    w.set_nodelay(true)?;
    write!(w, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n")?;
    for tur in 0u64.. {
        if tur % 10 == 9 && !p.hesaplar.dogrula(oturum).is_some_and(|k| k.yonetici) {
            break;
        }
        let veri = serde_json::to_string(&p.panel_goruntu(&kimlik.id))?;
        if write!(w, "data: {veri}\n\n").and_then(|_| w.flush()).is_err() {
            break; // panel kapatıldı
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Ok(())
}

/// Soruyu kuyruğa alır ve cevabı Server-Sent Events olarak akıtır.
/// Gövde: {"soru": "...", "gecmis": [...], "ekler": [{ad, metin}], "resimler": ["base64"...]}
fn soru_akisi(w: &mut TcpStream, p: &Paylasilan, govde: &[u8], kimlik: &crate::hesap::Kimlik) -> Result<()> {
    let mut istek: SoruIstegi = match serde_json::from_slice(govde) {
        Ok(g) => g,
        Err(e) => return json_cevap(w, 400, &serde_json::json!({ "hata": e.to_string() })),
    };
    // Ad oturumdan gelir; istemci kendini başkası olarak tanıtamaz
    istek.kullanici_adi = Some(kimlik.gorunen_ad.clone());
    istek.kisilik = kimlik.kisilik.clone();
    istek.kullanici_id = Some(kimlik.id.clone());
    if istek.soru.trim().is_empty() && istek.ekler.is_empty() && istek.resimler.is_empty() {
        return json_cevap(w, 400, &serde_json::json!({ "hata": "mesaj boş" }));
    }
    w.set_nodelay(true)?;
    write!(w, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n")?;

    let (onunuzde, cevaplar) = match p.soru_kuyruga_al(istek) {
        Ok(x) => x,
        Err(e) => return sse_yaz(w, &Yanit::Hata { mesaj: format!("{e:#}") }),
    };
    if onunuzde > 0 {
        sse_yaz(w, &Yanit::Kuyruk { onunuzde })?;
    }
    for y in cevaplar {
        let son = y.son_mu();
        sse_yaz(w, &y)?; // tarayıcı sekmesi kapandıysa burada hata alınır -> üretim iptal
        if son {
            break;
        }
    }
    // Düzgün kapanış: önce yazma yönünü kapat (karşıya FIN gider, "veri bitti"). Soket
    // doğrudan kapatılınca Windows bazen bağlantıyı sıfırlıyor (RST) ve tarayıcı tüm cevabı
    // aldığı halde "network error" görüyordu.
    let _ = w.shutdown(std::net::Shutdown::Write);
    Ok(())
}

fn sse_yaz(w: &mut impl Write, y: &Yanit) -> Result<()> {
    w.write_all(b"data: ")?;
    serde_json::to_writer(&mut *w, y)?;
    w.write_all(b"\n\n")?;
    w.flush()?;
    Ok(())
}

#[derive(Serialize)]
struct BelgeBilgi {
    ad: String,
    boyut_kb: u64,
}

fn belgeleri_listele(klasor: &Path) -> Result<Vec<BelgeBilgi>> {
    let mut liste: Vec<BelgeBilgi> = belge::dosyalari_bul(klasor)?
        .into_iter()
        .map(|yol| BelgeBilgi {
            boyut_kb: std::fs::metadata(&yol).map(|m| m.len() / 1024).unwrap_or(0),
            ad: yol.strip_prefix(klasor).unwrap_or(&yol).to_string_lossy().replace('\\', "/"),
        })
        .collect();
    liste.sort_by(|a, b| a.ad.cmp(&b.ad));
    Ok(liste)
}

/// Yüklenen dosyayı notlar/yuklenenler/ altına kaydeder.
/// Kaydetmek yeterli: dosya izleyici değişikliği görüp otomatik indeksler.
fn belge_kaydet(notlar: &Path, sorgu: &str, govde: &[u8]) -> Result<String> {
    let ad = sorgu
        .split('&')
        .find_map(|p| p.strip_prefix("ad="))
        .context("dosya adı (ad=) eksik")?;
    let ad = yuzde_coz(ad)?;
    let ad = guvenli_ad(&ad)?;
    if govde.is_empty() {
        bail!("dosya boş");
    }
    let klasor = notlar.join("yuklenenler");
    std::fs::create_dir_all(&klasor)?;
    // Geçici adla yaz, sonra yeniden adlandır: izleyici yarım dosyayı indekslemesin
    let gecici = klasor.join(format!(".{ad}.yukleniyor"));
    std::fs::write(&gecici, govde)?;
    std::fs::rename(&gecici, klasor.join(&ad))?;
    Ok(ad)
}

/// Mesaja eklenen belgeden metni çıkarır (bellekte, diske yazmadan).
fn ek_metni(sorgu: &str, govde: &[u8]) -> Result<(String, String)> {
    let ad = sorgu
        .split('&')
        .find_map(|p| p.strip_prefix("ad="))
        .context("dosya adı (ad=) eksik")?;
    let ad = guvenli_ad(&yuzde_coz(ad)?)?;
    if govde.is_empty() {
        bail!("dosya boş");
    }
    let metin = belge::sayfalari_coz(&ad, govde)?.join("\n\n");
    if metin.trim().is_empty() {
        bail!("dosyadan metin çıkarılamadı (taranmış/resim PDF olabilir)");
    }
    Ok((ad, metin))
}

/// Dosya adını güvenli hale getirir: yol ayırıcılarını ve ".." gibi dizin atlamalarını
/// (path traversal saldırısı, ör. "../../Windows/x.pdf") engeller, uzantıyı denetler.
fn guvenli_ad(ad: &str) -> Result<String> {
    let ad = ad.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if ad.is_empty() || ad.starts_with('.') || ad.contains(':') {
        bail!("geçersiz dosya adı");
    }
    if !belge::desteklenir_mi(Path::new(ad)) {
        bail!("sadece .pdf, .txt ve .md dosyaları yüklenebilir");
    }
    Ok(ad.to_string())
}

/// URL yüzde kodlamasını çözer ("ders%C3%A7" -> "dersç").
fn yuzde_coz(s: &str) -> Result<String> {
    let b = s.as_bytes();
    let mut cikti = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3])?;
                cikti.push(u8::from_str_radix(hex, 16).context("geçersiz % kodu")?);
                i += 3;
            }
            b'+' => {
                cikti.push(b' ');
                i += 1;
            }
            c => {
                cikti.push(c);
                i += 1;
            }
        }
    }
    Ok(String::from_utf8(cikti)?)
}

#[cfg(test)]
mod testler {
    use super::*;

    #[test]
    fn istek_ayristirma() {
        let ham = b"POST /api/yukle?ad=not.txt HTTP/1.1\r\nHost: x\r\ncontent-length: 5\r\n\r\nmerhaba";
        let i = istek_oku(&mut &ham[..]).unwrap();
        assert_eq!((i.yontem.as_str(), i.yol.as_str(), i.sorgu.as_str()), ("POST", "/api/yukle", "ad=not.txt"));
        assert_eq!(i.govde, b"merha"); // tam Content-Length kadar okunur
        assert!(i.oturum.is_none());
    }

    #[test]
    fn cerez_okuma() {
        let ham = b"GET /api/ben HTTP/1.1\r\nCookie: tema=koyu; yakamoz_oturum=abc123; x=1\r\n\r\n";
        assert_eq!(istek_oku(&mut &ham[..]).unwrap().oturum.as_deref(), Some("abc123"));
        // Benzer adlı başka bir çerez karışmamalı, boş değer yok sayılmalı
        let ham = b"GET / HTTP/1.1\r\ncookie: eski_yakamoz_oturum=zzz; yakamoz_oturum=\r\n\r\n";
        assert!(istek_oku(&mut &ham[..]).unwrap().oturum.is_none());
    }

    #[test]
    fn dizin_atlama_engellenir() {
        assert_eq!(guvenli_ad("../../Windows/ders.pdf").unwrap(), "ders.pdf");
        assert_eq!(guvenli_ad("C:\\x\\notlar.txt").unwrap(), "notlar.txt");
        assert!(guvenli_ad("..").is_err());
        assert!(guvenli_ad("virus.exe").is_err());
        assert!(guvenli_ad(".gizli.pdf").is_err());
    }

    #[test]
    fn yuzde_kodlama() {
        assert_eq!(yuzde_coz("ders%C3%A7+notu.pdf").unwrap(), "dersç notu.pdf");
    }
}
