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

use std::io::{BufRead, BufReader, Read, Write};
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
const DERS_ARAYUZU: &str = include_str!("../web/ders.js");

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
    let mut okuyucu = BufReader::new(crate::servis::SureliOkuyucu::yeni(baglanti.try_clone()?));
    let mut yazici = baglanti;

    let istek = match istek_oku(&mut okuyucu, yazici.local_addr()?.port()) {
        Ok(i) => i,
        Err(e) => {
            return cevap(
                &mut yazici,
                400,
                "text/plain; charset=utf-8",
                format!("Hatalı istek: {e}").as_bytes(),
            );
        }
    };

    // Herkese açık uç noktalar
    match (istek.yontem.as_str(), istek.yol.as_str()) {
        ("GET", "/") => {
            return cevap(
                &mut yazici,
                200,
                "text/html; charset=utf-8",
                ARAYUZ.as_bytes(),
            );
        }
        ("GET", "/ders.js") => {
            return cevap(
                &mut yazici,
                200,
                "application/javascript; charset=utf-8",
                DERS_ARAYUZU.as_bytes(),
            );
        }
        ("GET", "/api/durum") => return json_cevap(&mut yazici, 200, &p.durum()),
        ("POST", "/api/kayit" | "/api/giris") => return hesap_islemi(&mut yazici, p, &istek),
        ("POST", "/api/cikis") => {
            if let Some(o) = &istek.oturum {
                p.hesaplar.cikis(o)?;
            }
            // Max-Age=0: tarayıcı çerezi siler
            let silme =
                format!("Set-Cookie: {CEREZ}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0\r\n");
            return cevap_basliklarla(
                &mut yazici,
                200,
                "application/json; charset=utf-8",
                &silme,
                b"{\"tamam\":true}",
            );
        }
        _ => {}
    }

    // Buradan sonrası giriş gerektirir
    let Some(kimlik) = istek.oturum.as_deref().and_then(|o| p.hesaplar.dogrula(o)) else {
        return json_cevap(
            &mut yazici,
            401,
            &serde_json::json!({ "hata": "giriş yapmalısın" }),
        );
    };
    let ders = if matches!(
        istek.yol.as_str(),
        "/api/sohbetler"
            | "/api/sor"
            | "/api/belgeler"
            | "/api/yukle"
            | "/api/belge"
            | "/api/ders/uyeler"
            | "/api/ders/sil"
            | "/api/belge/sil"
    ) {
        match sorgu_degeri(&istek.sorgu, "ders")
            .map(|d| yuzde_coz(d).and_then(|d| crate::dersler::ders_kodu(&d)))
            .transpose()
        {
            Ok(Some(kod)) if p.dersler.erisim(&kod, &kimlik, false)? => Some(kod),
            Ok(Some(_)) => return json_hata(&mut yazici, 403, "bu derse erişimin yok"),
            Ok(None) => None,
            Err(e) => return json_hata(&mut yazici, 400, e.to_string()),
        }
    } else {
        None
    };
    let ders = ders.as_deref();

    match (istek.yontem.as_str(), istek.yol.as_str()) {
        ("GET", "/api/ben") => {
            // Sayfa her açıldığında çağrılır: eski oturum anahtarı burada yenisiyle değişir.
            let yeni = istek
                .oturum
                .as_deref()
                .map(|o| p.hesaplar.oturumu_yenile(o))
                .transpose()?
                .flatten();
            let cerez = yeni
                .map(|a| {
                    format!(
                        "Set-Cookie: {CEREZ}={a}; HttpOnly; SameSite=Strict; Path=/; Max-Age={}\r\n",
                        30 * 24 * 3600
                    )
                })
                .unwrap_or_default();
            let govde = serde_json::to_vec(&kimlik)?;
            cevap_basliklarla(
                &mut yazici,
                200,
                "application/json; charset=utf-8",
                &cerez,
                &govde,
            )
        }
        ("GET", "/api/dersler") => json_cevap(&mut yazici, 200, &p.dersler.liste(&kimlik)?),
        ("POST", "/api/dersler") if kimlik.yonetici => {
            #[derive(serde::Deserialize)]
            struct Govde {
                kod: String,
                ad: String,
            }
            let sonuc = serde_json::from_slice::<Govde>(&istek.govde)
                .context("ders bilgisi geçersiz")
                .and_then(|g| p.dersler.olustur(&g.kod, &g.ad));
            match sonuc {
                Ok(kod) => json_cevap(&mut yazici, 200, &serde_json::json!({ "kod": kod })),
                Err(e) => json_hata(&mut yazici, 400, format!("{e:#}")),
            }
        }
        ("GET" | "PUT", "/api/ders/uyeler") if kimlik.yonetici => {
            let Some(kod) = ders else {
                return json_hata(&mut yazici, 400, "ders kodu gerekli");
            };
            ders_uyeleri(&mut yazici, p, kod, &istek)
        }
        ("POST", "/api/ders/sil") if kimlik.yonetici => {
            let Some(kod) = ders else {
                return json_hata(&mut yazici, 400, "ders kodu gerekli");
            };
            if let Err(e) = p.dersler.sil(kod) {
                return json_hata(&mut yazici, 400, format!("{e:#}"));
            }
            // Katalogdan çıktıktan sonra sohbetler temizlenir; hata dersi geri getirmez
            if let Err(e) = p.hesaplar.ders_sohbetlerini_sil(kod) {
                eprintln!("[ders] {kod} sohbetleri silinemedi: {e:#}");
            }
            json_cevap(&mut yazici, 200, &serde_json::json!({ "tamam": true }))
        }
        ("POST", "/api/belge/sil") => {
            let Some(kod) = ders else {
                return json_hata(&mut yazici, 400, "ders kodu gerekli");
            };
            if !p.dersler.erisim(kod, &kimlik, true)? {
                return json_hata(
                    &mut yazici,
                    403,
                    "bu dersten yalnızca öğretmeni ve yönetici belge silebilir",
                );
            }
            match ders_belge_adi(&istek.sorgu).and_then(|ad| p.dersler.belge_sil(kod, &ad)) {
                Ok(()) => json_cevap(&mut yazici, 200, &serde_json::json!({ "tamam": true })),
                Err(e) => json_hata(&mut yazici, 400, format!("{e:#}")),
            }
        }
        ("POST", "/api/dersler" | "/api/ders/sil") | ("GET" | "PUT", "/api/ders/uyeler") => {
            json_hata(
                &mut yazici,
                403,
                "ders ve üyeleri yalnızca yönetici düzenleyebilir",
            )
        }
        ("GET", "/api/sohbetler") => cevap(
            &mut yazici,
            200,
            "application/json; charset=utf-8",
            &p.hesaplar.sohbetleri_oku(&kimlik, ders)?,
        ),
        ("PUT", "/api/sohbetler") => match p.hesaplar.sohbetleri_yaz(&kimlik, ders, &istek.govde) {
            Ok(()) => json_cevap(&mut yazici, 200, &serde_json::json!({ "tamam": true })),
            Err(e) => json_cevap(
                &mut yazici,
                400,
                &serde_json::json!({ "tamam": false, "hata": format!("{e:#}") }),
            ),
        },
        (
            "POST",
            "/api/hesap/ad"
            | "/api/hesap/kisilik"
            | "/api/hesap/parola"
            | "/api/hesap/oturumlar"
            | "/api/hesap/sil",
        ) => ayar_islemi(&mut yazici, p, &istek, &kimlik),
        ("GET", "/api/belgeler") => {
            let klasor = ders.map_or_else(|| p.ayarlar.notlar.clone(), |kod| p.dersler.notlar(kod));
            json_cevap(&mut yazici, 200, &belgeleri_listele(&klasor)?)
        }
        ("GET", "/api/belge") => {
            let Some(kod) = ders else {
                return json_hata(&mut yazici, 400, "ders kodu gerekli");
            };
            ders_belgesi(&mut yazici, &p.dersler.notlar(kod), &istek.sorgu)
        }
        ("POST", "/api/sor") => soru_akisi(&mut yazici, p, &istek.govde, &kimlik, ders),
        // Sistem paneli: sadece yönetici. Yetki sunucuda denetlenir; arayüzde bağlantının
        // gizlenmesi tek başına güvenlik sağlamaz (adres elle yazılabilir).
        ("GET", "/api/panel") if !kimlik.yonetici => json_cevap(
            &mut yazici,
            403,
            &serde_json::json!({ "hata": "bu sayfayı sadece yönetici görebilir" }),
        ),
        ("GET", "/api/panel") => panel_akisi(
            &mut yazici,
            p,
            istek.oturum.as_deref().unwrap_or(""),
            &kimlik,
        ),
        // Mesaja eklenen belgenin metnini çıkarır. Dosya diske ya da notlara KAYDEDİLMEZ,
        // sadece bellekte okunur; metin istemciye döner, istemci onu soruyla birlikte yollar.
        ("POST", "/api/metin") => match ek_metni(&istek.sorgu, &istek.govde) {
            Ok((ad, metin)) => json_cevap(
                &mut yazici,
                200,
                &serde_json::json!({ "tamam": true, "ad": ad, "metin": metin }),
            ),
            Err(e) => json_cevap(
                &mut yazici,
                400,
                &serde_json::json!({ "tamam": false, "hata": format!("{e:#}") }),
            ),
        },
        ("POST", "/api/yukle") if ders.is_some() => {
            let kod = ders.unwrap();
            if !p.dersler.erisim(kod, &kimlik, true)? {
                return json_hata(
                    &mut yazici,
                    403,
                    "bu derse yalnızca öğretmeni ve yönetici belge yükleyebilir",
                );
            }
            let sonuc = ders_yukle(p, kod, &kimlik, &istek);
            match sonuc {
                Ok(ad) => json_cevap(
                    &mut yazici,
                    200,
                    &serde_json::json!({ "tamam": true, "ad": ad }),
                ),
                Err(e) => json_hata(&mut yazici, 400, format!("{e:#}")),
            }
        }
        ("POST", "/api/yukle") if !kimlik.yonetici => json_cevap(
            &mut yazici,
            403,
            &serde_json::json!({ "hata": "ortak notlara yalnızca yönetici yazabilir" }),
        ),
        ("POST", "/api/yukle") => match belge_kaydet(&p.ayarlar.notlar, &istek.sorgu, &istek.govde)
        {
            Ok(ad) => json_cevap(
                &mut yazici,
                200,
                &serde_json::json!({ "tamam": true, "ad": ad }),
            ),
            Err(e) => json_cevap(
                &mut yazici,
                400,
                &serde_json::json!({ "tamam": false, "hata": format!("{e:#}") }),
            ),
        },
        _ => cevap(
            &mut yazici,
            404,
            "text/plain; charset=utf-8",
            "Bulunamadı".as_bytes(),
        ),
    }
}

/// İstek satırını, başlıkları ve gövdeyi okur.
fn istek_oku(r: &mut impl BufRead, port: u16) -> Result<Istek> {
    let mut r = std::io::Read::take(r, MAX_BASLIK as u64);
    let mut satir = String::new();
    r.read_line(&mut satir)?;
    let mut parcalar = satir
        .strip_suffix("\r\n")
        .context("istek satırı eksik")?
        .split(' ');
    let yontem = parcalar
        .next()
        .filter(|x| matches!(*x, "GET" | "POST" | "PUT"))
        .context("desteklenmeyen yöntem")?
        .to_string();
    let hedef = parcalar
        .next()
        .filter(|x| {
            x.starts_with('/') && !x.starts_with("//") && x.bytes().all(|b| b.is_ascii_graphic())
        })
        .context("geçersiz hedef")?;
    anyhow::ensure!(
        parcalar.next() == Some("HTTP/1.1") && parcalar.next().is_none(),
        "HTTP/1.1 gerekli"
    );
    let (yol, sorgu) = hedef.split_once('?').unwrap_or((hedef, ""));
    let (yol, sorgu) = (yol.to_string(), sorgu.to_string());

    let mut uzunluk = None;
    let mut host = None;
    let mut origin = None;
    let mut oturum = None;
    loop {
        let mut satir = String::new();
        r.read_line(&mut satir)?;
        let baslik = satir
            .strip_suffix("\r\n")
            .context("başlıklar eksik ya da çok büyük")?;
        if baslik.is_empty() {
            break;
        }
        let (ad, deger) = baslik.split_once(':').context("geçersiz başlık")?;
        anyhow::ensure!(
            !ad.is_empty()
                && ad
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)),
            "geçersiz başlık adı"
        );
        anyhow::ensure!(
            deger.bytes().all(|b| b == b'\t' || b >= 32 && b != 127),
            "geçersiz başlık değeri"
        );
        let deger = deger.trim_matches([' ', '\t']);
        match ad.to_ascii_lowercase().as_str() {
            "transfer-encoding" | "expect" => bail!("desteklenmeyen HTTP başlığı"),
            "host" => anyhow::ensure!(
                host.replace(deger.to_ascii_lowercase()).is_none(),
                "tekrarlanan Host"
            ),
            "origin" => anyhow::ensure!(
                origin.replace(deger.to_owned()).is_none(),
                "tekrarlanan Origin"
            ),
            "content-length" => {
                anyhow::ensure!(
                    uzunluk.is_none()
                        && !deger.is_empty()
                        && deger.bytes().all(|b| b.is_ascii_digit()),
                    "geçersiz Content-Length"
                );
                uzunluk = Some(deger.parse::<usize>().context("geçersiz Content-Length")?);
            }
            "cookie" => {
                oturum = deger
                    .split(';')
                    .filter_map(|c| c.trim().split_once('='))
                    .find(|(ad, _)| *ad == CEREZ)
                    .map(|(_, v)| v.to_owned())
                    .filter(|v| !v.is_empty());
            }
            _ => {}
        }
    }
    let host = host.context("Host eksik")?;
    anyhow::ensure!(
        ["127.0.0.1", "localhost", "[::1]"]
            .iter()
            .any(|ad| host == format!("{ad}:{port}") || (port == 80 && host == *ad)),
        "geçersiz Host"
    );
    if yontem != "GET" || origin.is_some() {
        anyhow::ensure!(
            origin.as_deref() == Some(&format!("http://{host}")),
            "aynı Origin gerekli"
        );
    }
    let uzunluk = uzunluk.unwrap_or(0);
    let sinir = match (yontem.as_str(), yol.as_str()) {
        ("GET", _) => 0,
        ("POST", "/api/yukle" | "/api/metin") => MAX_YUKLEME,
        ("POST", "/api/sor") | ("PUT", "/api/sohbetler") => 8 * 1024 * 1024,
        _ => 16 * 1024,
    };
    anyhow::ensure!(uzunluk <= sinir, "gövde boyutu sınırı aşıldı");
    let mut govde = Vec::new();
    let okunan = std::io::Read::take(r.into_inner(), uzunluk as u64).read_to_end(&mut govde)?;
    anyhow::ensure!(okunan == uzunluk, "eksik istek gövdesi");
    Ok(Istek {
        yontem,
        yol,
        sorgu,
        oturum,
        govde,
    })
}

fn durum_metni(kod: u16) -> &'static str {
    match kod {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Error",
    }
}

fn cevap(w: &mut impl Write, kod: u16, tur: &str, govde: &[u8]) -> Result<()> {
    cevap_basliklarla(w, kod, tur, "", govde)
}

/// `ek_basliklar`: her biri "\r\n" ile biten ek başlık satırları (ör. Set-Cookie)
fn cevap_basliklarla(
    w: &mut impl Write,
    kod: u16,
    tur: &str,
    ek_basliklar: &str,
    govde: &[u8],
) -> Result<()> {
    write!(
        w,
        "HTTP/1.1 {kod} {}\r\nContent-Type: {tur}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nContent-Security-Policy: frame-ancestors 'none'; base-uri 'none'; object-src 'none'\r\n{ek_basliklar}Connection: close\r\n\r\n",
        durum_metni(kod),
        govde.len()
    )?;
    w.write_all(govde)?;
    w.flush()?;
    Ok(())
}

fn json_cevap(w: &mut impl Write, kod: u16, deger: &impl Serialize) -> Result<()> {
    cevap(
        w,
        kod,
        "application/json; charset=utf-8",
        &serde_json::to_vec(deger)?,
    )
}

fn json_hata(w: &mut impl Write, kod: u16, hata: impl AsRef<str>) -> Result<()> {
    json_cevap(w, kod, &serde_json::json!({ "hata": hata.as_ref() }))
}

fn sorgu_degeri<'a>(sorgu: &'a str, anahtar: &str) -> Option<&'a str> {
    sorgu
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find_map(|(k, v)| (k == anahtar).then_some(v))
}

fn ders_uyeleri(w: &mut TcpStream, p: &Paylasilan, kod: &str, istek: &Istek) -> Result<()> {
    let hesaplar = p.hesaplar.kullanici_listesi()?;
    if istek.yontem == "PUT" {
        #[derive(serde::Deserialize)]
        struct Govde {
            kullanici_adi: String,
            rol: Option<crate::dersler::Rol>,
        }
        let sonuc = (|| {
            let g: Govde = serde_json::from_slice(&istek.govde).context("üye bilgisi geçersiz")?;
            let hesap = hesaplar
                .iter()
                .find(|h| h.kullanici_adi.eq_ignore_ascii_case(g.kullanici_adi.trim()))
                .context("bu kullanıcı adıyla kayıtlı hesap bulunamadı")?;
            anyhow::ensure!(!hesap.yonetici, "yöneticinin bütün derslere erişimi var");
            p.dersler.uye_degistir(kod, &hesap.id, g.rol)
        })();
        if let Err(e) = sonuc {
            return json_hata(w, 400, format!("{e:#}"));
        }
    }
    let uyeler = p.dersler.uyeler(kod)?;
    let liste: Vec<_> = hesaplar.iter().filter_map(|h| uyeler.get(&h.id).map(|rol| {
        serde_json::json!({ "kullanici_adi": h.kullanici_adi, "gorunen_ad": h.gorunen_ad, "rol": rol })
    })).collect();
    json_cevap(w, 200, &liste)
}

fn ders_belge_adi(sorgu: &str) -> Result<String> {
    let ad = yuzde_coz(sorgu_degeri(sorgu, "ad").context("dosya adı gerekli")?)?;
    anyhow::ensure!(
        !ad.contains(['/', '\\']) && ad.len() <= 240,
        "geçersiz belge adı"
    );
    guvenli_ad(&ad)
}

fn ders_yukle(
    p: &Paylasilan,
    kod: &str,
    kimlik: &crate::hesap::Kimlik,
    istek: &Istek,
) -> Result<String> {
    let ad = ders_belge_adi(&istek.sorgu)?;
    let baytlar = &istek.govde;
    if ad.to_ascii_lowercase().ends_with(".pdf") {
        anyhow::ensure!(baytlar.starts_with(b"%PDF-"), "geçersiz PDF başlığı");
    } else {
        std::str::from_utf8(baytlar).context("metin dosyası UTF-8 olmalı")?;
    }
    let sayfalar = belge::sayfalari_coz(&ad, baytlar)?;
    anyhow::ensure!(
        sayfalar.iter().any(|s| !s.trim().is_empty()),
        "dosyadan metin çıkarılamadı (taranmış PDF olabilir)"
    );
    anyhow::ensure!(
        p.dersler.erisim(kod, kimlik, true)?,
        "ders yükleme yetkisi değişti"
    );
    let degistir = sorgu_degeri(&istek.sorgu, "degistir") == Some("1");
    p.dersler.belge_yaz(kod, &ad, baytlar, degistir)?;
    Ok(ad)
}

fn ders_belgesi(w: &mut TcpStream, notlar: &Path, sorgu: &str) -> Result<()> {
    let ad = match ders_belge_adi(sorgu) {
        Ok(ad) => ad,
        Err(e) => return json_hata(w, 400, e.to_string()),
    };
    let yol = notlar.join(&ad);
    let uygun =
        std::fs::symlink_metadata(&yol).is_ok_and(|m| m.is_file() && !belge::baglanti_mi(&m));
    if !uygun {
        return json_hata(w, 404, "belge bulunamadı");
    }
    let mut dosya = std::fs::File::open(yol)?;
    let boyut = dosya.metadata()?.len();
    let tur = if ad.to_ascii_lowercase().ends_with(".pdf") {
        "application/pdf"
    } else {
        "text/plain; charset=utf-8"
    };
    write!(
        w,
        "HTTP/1.1 200 OK\r\nContent-Type: {tur}\r\nContent-Length: {boyut}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nConnection: close\r\n\r\n"
    )?;
    std::io::copy(&mut dosya, w)?;
    w.flush()?;
    Ok(())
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
fn ayar_islemi(
    w: &mut TcpStream,
    p: &Paylasilan,
    istek: &Istek,
    kimlik: &crate::hesap::Kimlik,
) -> Result<()> {
    let g: AyarGovdesi = match serde_json::from_slice(&istek.govde) {
        Ok(g) => g,
        Err(_) => {
            return json_cevap(
                w,
                400,
                &serde_json::json!({"hata": "ayar gövdesi geçersiz"}),
            );
        }
    };
    let anahtar = istek.oturum.as_deref().unwrap_or("");
    let h = &p.hesaplar;
    let _kota = if matches!(istek.yol.as_str(), "/api/hesap/parola" | "/api/hesap/sil") {
        match parola_kotasi() {
            Some(k) => Some(k),
            None => {
                return json_cevap(
                    w,
                    429,
                    &serde_json::json!({"hata": "hesap işlemleri yoğun, yeniden deneyin"}),
                );
            }
        }
    } else {
        None
    };
    let sonuc: Result<serde_json::Value> = match istek.yol.as_str() {
        "/api/hesap/ad" => h
            .ad_degistir(kimlik, &g.gorunen_ad)
            .map(|k| serde_json::json!(k)),
        "/api/hesap/kisilik" => h
            .kisilik_degistir(kimlik, &g.kisilik)
            .map(|k| serde_json::json!(k)),
        "/api/hesap/parola" => h
            .parola_degistir(kimlik, anahtar, &g.eski, &g.yeni)
            .map(|_| serde_json::json!({})),
        "/api/hesap/oturumlar" => h
            .diger_oturumlari_kapat(kimlik, anahtar)
            .map(|n| serde_json::json!({ "kapanan": n })),
        "/api/hesap/sil" => {
            return match h.hesabi_sil(kimlik, &g.parola) {
                Ok(()) => {
                    // Hesap silindi; ders üyeliklerinin temizlenememesi silmeyi geri almaz
                    if let Err(e) = p.dersler.kullaniciyi_cikar(&kimlik.id) {
                        eprintln!("[ders] silinen hesabın üyelikleri kaldırılamadı: {e:#}");
                    }
                    let silme = format!(
                        "Set-Cookie: {CEREZ}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0\r\n"
                    );
                    cevap_basliklarla(
                        w,
                        200,
                        "application/json; charset=utf-8",
                        &silme,
                        b"{\"tamam\":true}",
                    )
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

/// Parola özetleme işlerinin bellek tüketimini sınırlayan ortak kapı.
fn parola_kotasi() -> Option<impl Drop> {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    static AKTIF: AtomicUsize = AtomicUsize::new(0);
    struct Kota;
    impl Drop for Kota {
        fn drop(&mut self) {
            AKTIF.fetch_sub(1, Relaxed);
        }
    }
    AKTIF
        .try_update(Relaxed, Relaxed, |n| (n < 2).then_some(n + 1))
        .ok()
        .map(|_| Kota)
}

/// Kayıt ya da giriş: başarılıysa oturum çerezini ayarlar.
fn hesap_islemi(w: &mut TcpStream, p: &Paylasilan, istek: &Istek) -> Result<()> {
    let g: HesapGovdesi = match serde_json::from_slice(&istek.govde) {
        Ok(g) => g,
        Err(_) => return json_cevap(w, 400, &serde_json::json!({ "hata": "eksik bilgi" })),
    };
    let Some(_kota) = parola_kotasi() else {
        return json_cevap(
            w,
            429,
            &serde_json::json!({"hata": "hesap işlemleri yoğun, yeniden deneyin"}),
        );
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
fn panel_akisi(
    w: &mut TcpStream,
    p: &Paylasilan,
    oturum: &str,
    kimlik: &crate::hesap::Kimlik,
) -> Result<()> {
    w.set_nodelay(true)?;
    write!(
        w,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
    )?;
    for tur in 0u64.. {
        if tur % 10 == 9 && !p.hesaplar.dogrula(oturum).is_some_and(|k| k.yonetici) {
            break;
        }
        let veri = serde_json::to_string(&p.panel_goruntu(&kimlik.id))?;
        if write!(w, "data: {veri}\n\n")
            .and_then(|_| w.flush())
            .is_err()
        {
            break; // panel kapatıldı
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Ok(())
}

/// Soruyu kuyruğa alır ve cevabı Server-Sent Events olarak akıtır.
/// Gövde: {"soru": "...", "gecmis": [...], "ekler": [{ad, metin}], "resimler": ["base64"...]}
fn soru_akisi(
    w: &mut TcpStream,
    p: &Paylasilan,
    govde: &[u8],
    kimlik: &crate::hesap::Kimlik,
    ders: Option<&str>,
) -> Result<()> {
    let mut istek: SoruIstegi = match serde_json::from_slice(govde) {
        Ok(g) => g,
        Err(e) => return json_cevap(w, 400, &serde_json::json!({ "hata": e.to_string() })),
    };
    // Ad oturumdan gelir; istemci kendini başkası olarak tanıtamaz
    istek.kullanici_adi = Some(kimlik.gorunen_ad.clone());
    istek.kisilik = kimlik.kisilik.clone();
    istek.kullanici_id = Some(kimlik.id.clone());
    if let Some(kod) = ders {
        if !istek.ekler.is_empty() || !istek.resimler.is_empty() {
            return json_hata(w, 400, "ders sohbetinde seçilen dersin notları kullanılır");
        }
        istek.ders_id = Some(kod.to_owned());
    }
    if istek.soru.trim().is_empty() && istek.ekler.is_empty() && istek.resimler.is_empty() {
        return json_cevap(w, 400, &serde_json::json!({ "hata": "mesaj boş" }));
    }
    w.set_nodelay(true)?;
    write!(
        w,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
    )?;

    let (onunuzde, cevaplar) = match p.soru_kuyruga_al(istek) {
        Ok(x) => x,
        Err(e) => {
            sse_yaz(
                w,
                &Yanit::Hata {
                    mesaj: format!("{e:#}"),
                },
            )?;
            return sse_bitir(w);
        }
    };
    if onunuzde > 0 {
        sse_yaz(w, &Yanit::Kuyruk { onunuzde })?;
    }
    loop {
        let y = match cevaplar.al(std::time::Duration::from_secs(2)) {
            Ok(Some(y)) => y,
            Ok(None) => {
                w.write_all(b": bekleniyor\n\n")?;
                w.flush()?;
                continue;
            }
            Err(e) => Yanit::Hata {
                mesaj: e.to_string(),
            },
        };
        sse_yaz(w, &y)?;
        if y.son_mu() {
            break;
        }
    }
    sse_bitir(w)
}

fn sse_bitir(w: &TcpStream) -> Result<()> {
    // Düzgün kapanış: önce yazma yönünü kapat (karşıya FIN gider, "veri bitti"). Soket
    // doğrudan kapatılınca Windows bazen bağlantıyı sıfırlıyor (RST) ve tarayıcı tüm cevabı
    // aldığı halde "network error" görüyordu.
    w.shutdown(std::net::Shutdown::Write)?;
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
    if !klasor.try_exists()? {
        return Ok(Vec::new());
    }
    let mut liste: Vec<BelgeBilgi> = belge::dosyalari_bul(klasor)?
        .into_iter()
        .map(|yol| BelgeBilgi {
            boyut_kb: std::fs::metadata(&yol).map(|m| m.len() / 1024).unwrap_or(0),
            ad: yol
                .strip_prefix(klasor)
                .unwrap_or(&yol)
                .to_string_lossy()
                .replace('\\', "/"),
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
    anyhow::ensure!(
        !belge::baglanti_mi(&std::fs::symlink_metadata(&klasor)?),
        "yükleme klasörü bir bağlantı"
    );
    if ad.to_ascii_lowercase().ends_with(".pdf") {
        anyhow::ensure!(govde.starts_with(b"%PDF-"), "geçersiz PDF başlığı");
    } else {
        std::str::from_utf8(govde).context("metin dosyası UTF-8 olmalı")?;
    }
    crate::dosya::atomik_yayinla(&klasor.join(&ad), |w| {
        w.write_all(govde)?;
        Ok(())
    })?;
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
    if ad.is_empty()
        || ad.starts_with('.')
        || ad
            .chars()
            .any(|c| c.is_control() || "<>:\\\"|?*".contains(c))
    {
        bail!("geçersiz dosya adı");
    }
    let kok = ad
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let aygit = matches!(kok.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].into_iter().any(|on_ek| {
            kok.strip_prefix(on_ek).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    anyhow::ensure!(!aygit, "ayrılmış dosya adı");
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
            b'%' => bail!("eksik % kodu"),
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
        let ham = b"POST /api/yukle?ad=not.txt HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nOrigin: http://127.0.0.1:7878\r\ncontent-length: 5\r\n\r\nmerhaba";
        let i = istek_oku(&mut &ham[..], 7878).unwrap();
        assert_eq!(
            (i.yontem.as_str(), i.yol.as_str(), i.sorgu.as_str()),
            ("POST", "/api/yukle", "ad=not.txt")
        );
        assert_eq!(i.govde, b"merha"); // tam Content-Length kadar okunur
        assert!(i.oturum.is_none());
    }

    #[test]
    fn cerez_okuma() {
        let ham = b"GET /api/ben HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nCookie: tema=koyu; yakamoz_oturum=abc123; x=1\r\n\r\n";
        assert_eq!(
            istek_oku(&mut &ham[..], 7878).unwrap().oturum.as_deref(),
            Some("abc123")
        );
        // Benzer adlı başka bir çerez karışmamalı, boş değer yok sayılmalı
        let ham = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:7878\r\ncookie: eski_yakamoz_oturum=zzz; yakamoz_oturum=\r\n\r\n";
        assert!(istek_oku(&mut &ham[..], 7878).unwrap().oturum.is_none());
    }

    #[test]
    fn dizin_atlama_engellenir() {
        assert_eq!(guvenli_ad("../../Windows/ders.pdf").unwrap(), "ders.pdf");
        assert_eq!(guvenli_ad("C:\\x\\notlar.txt").unwrap(), "notlar.txt");
        assert!(guvenli_ad("..").is_err());
        assert!(guvenli_ad("virus.exe").is_err());
        assert!(guvenli_ad(".gizli.pdf").is_err());
        assert!(guvenli_ad("CON.txt").is_err());
        assert!(guvenli_ad("COM¹.txt").is_err());
    }

    #[test]
    fn yuzde_kodlama() {
        assert_eq!(yuzde_coz("ders%C3%A7+notu.pdf").unwrap(), "dersç notu.pdf");
    }

    #[test]
    fn parcali_http_okunur() {
        let ham = b"POST /api/sor HTTP/1.1\r\nHost: localhost:7878\r\nOrigin: http://localhost:7878\r\nContent-Length: 2\r\n\r\n{}";
        let mut parcali = BufReader::with_capacity(1, &ham[..]);
        assert_eq!(istek_oku(&mut parcali, 7878).unwrap().govde, b"{}");
    }

    #[test]
    fn sinirlar_ve_host_origin_denetlenir() {
        let cap = "x".repeat(MAX_BASLIK);
        let buyuk = format!("GET /{cap} HTTP/1.1\r\nHost: localhost:7878\r\n\r\n");
        assert!(istek_oku(&mut buyuk.as_bytes(), 7878).is_err());
        let dis = b"GET / HTTP/1.1\r\nHost: dis.invalid:7878\r\n\r\n";
        assert!(istek_oku(&mut &dis[..], 7878).is_err());
        let origin_yok = b"POST /api/sor HTTP/1.1\r\nHost: localhost:7878\r\n\r\n";
        assert!(istek_oku(&mut &origin_yok[..], 7878).is_err());
        let eksik = b"POST /api/sor HTTP/1.1\r\nHost: localhost:7878\r\nOrigin: http://localhost:7878\r\nContent-Length: 2\r\n\r\n{";
        assert!(istek_oku(&mut &eksik[..], 7878).is_err());
    }

    #[test]
    fn sse_yazma_yonu_kapaninca_son_olay_okunur() {
        use std::net::TcpListener;
        use std::time::Duration;
        let dinleyici = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut istemci = TcpStream::connect(dinleyici.local_addr().unwrap()).unwrap();
        istemci
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let (mut sunucu, _) = dinleyici.accept().unwrap();
        sse_yaz(
            &mut sunucu,
            &Yanit::Bitti {
                sure_ms: 42,
                imza: None,
            },
        )
        .unwrap();
        sse_bitir(&sunucu).unwrap();
        let mut veri = String::new();
        istemci.read_to_string(&mut veri).unwrap();
        assert_eq!(veri, "data: {\"tip\":\"bitti\",\"sure_ms\":42}\n\n");
    }
}
