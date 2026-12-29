//! Veri klasörünün dosya sistemi sınırı.
//!
//! Hesaplar, oturum özetleri, sohbetler, imza anahtarı ve CLI anahtarı `veri/` altında durur.
//! Servis açılırken:
//! - `veri/` ve alt klasörleri bir bağlantı (symlink / junction / reparse noktası) olmamalı:
//!   aksi hâlde yazmalar başka bir yere yönlendirilebilir.
//! - Windows'ta klasörün ACL'i yalnızca servisi çalıştıran kullanıcı ve SYSTEM'e daraltılır
//!   (`icacls /inheritance:r`). Alt dosyalar bu izni kalıtımla alır; makinedeki başka bir
//!   Windows kullanıcısı hesap dosyasını da CLI anahtarını da okuyamaz.
//!
//! CLI kimliği bu sınıra dayanır: servis her açılışta rastgele bir anahtar üretip
//! `veri/cli.anahtar` dosyasına yazar, NDJSON istemcisi bu anahtarı ilk satırda gönderir.
//! Anahtarı okuyabilen tek kullanıcı servisin sahibi olduğundan loopback'e bağlanabilen
//! başka bir süreç (başka kullanıcı, tarayıcıdaki bir sayfa) CLI protokolünü kullanamaz.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

/// CLI anahtarının dosya adı (veri klasörü altında).
const CLI_ANAHTAR_DOSYASI: &str = "cli.anahtar";

/// Veri kökünü ve bilinen alt klasörleri denetler, Windows'ta ACL'i daraltır.
pub fn veri_kokunu_hazirla(veri: &Path) -> Result<()> {
    std::fs::create_dir_all(veri).context("veri klasörü oluşturulamadı")?;
    for alt in [PathBuf::new(), "sohbetler".into(), "dersler".into()] {
        let yol = veri.join(alt);
        match std::fs::symlink_metadata(&yol) {
            Ok(m) => ensure!(
                !crate::belge::baglanti_mi(&m),
                "veri klasöründe bağlantı (symlink/junction) var, güvenlik için açılmadı: {}",
                yol.display()
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    #[cfg(windows)]
    if let Err(e) = acl_daralt(veri) {
        // Servis yine çalışır; uyarı görünür kalsın.
        eprintln!("[izin] UYARI: veri klasörünün erişim izni daraltılamadı: {e:#}");
    }
    Ok(())
}

/// Geçerli kullanıcının SID'i (ör. S-1-5-21-...-1001).
#[cfg(windows)]
fn kullanici_sid() -> Result<String> {
    let cikti = std::process::Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .context("whoami çalıştırılamadı")?;
    ensure!(cikti.status.success(), "whoami başarısız");
    // Çıktı: "makine\ad","S-1-5-21-..."; ad OEM kod sayfasında olabilir, SID her zaman ASCII.
    let metin = String::from_utf8_lossy(&cikti.stdout);
    let sid = metin
        .trim()
        .rsplit(',')
        .next()
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    ensure!(
        sid.starts_with("S-1-")
            && sid
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'-' || b == b'S'),
        "SID okunamadı"
    );
    Ok(sid)
}

#[cfg(windows)]
fn acl_daralt(klasor: &Path) -> Result<()> {
    let sid = kullanici_sid()?;
    let cikti = std::process::Command::new("icacls")
        .arg(klasor)
        .args(["/inheritance:r", "/grant:r"])
        .arg(format!("*{sid}:(OI)(CI)F"))
        .arg("*S-1-5-18:(OI)(CI)F") // SYSTEM (yedekleme, gölge kopya)
        .arg("/Q")
        .output()
        .context("icacls çalıştırılamadı")?;
    ensure!(
        cikti.status.success(),
        "icacls başarısız: {}",
        String::from_utf8_lossy(&cikti.stderr).trim()
    );
    Ok(())
}

/// Servis tarafı: yeni bir CLI anahtarı üretip veri klasörüne yazar.
pub fn cli_anahtari_uret(veri: &Path) -> Result<String> {
    let anahtar = crate::hesap::hex(&crate::hesap::rastgele(32)?);
    crate::dosya::atomik_yayinla(&veri.join(CLI_ANAHTAR_DOSYASI), |w| {
        use std::io::Write;
        w.write_all(anahtar.as_bytes())?;
        Ok(())
    })?;
    Ok(anahtar)
}

/// İstemci tarafı: servisin yazdığı CLI anahtarını okur.
pub fn cli_anahtari_oku(veri: &Path) -> Result<String> {
    let yol = veri.join(CLI_ANAHTAR_DOSYASI);
    let metin = std::fs::read_to_string(&yol).with_context(|| {
        format!(
            "CLI anahtarı okunamadı ({}). Servisi bu kullanıcıyla ve aynı --veri klasörüyle çalıştırın.",
            yol.display()
        )
    })?;
    Ok(metin.trim().to_string())
}

/// Sabit zamanlı karşılaştırma: anahtarın kaç baytının tuttuğu süreden anlaşılmasın.
pub fn ayni_mi(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |f, (x, y)| f | (x ^ y)) == 0
}

#[cfg(test)]
mod testler {
    use super::*;

    #[test]
    fn cli_anahtari_yazilir_okunur_ve_karsilastirilir() {
        let k = std::env::temp_dir().join(format!("yakamoz-izin-{}", std::process::id()));
        veri_kokunu_hazirla(&k).unwrap();
        let a = cli_anahtari_uret(&k).unwrap();
        assert_eq!(a.len(), 64);
        assert_eq!(cli_anahtari_oku(&k).unwrap(), a);
        assert!(ayni_mi(&a, &a.clone()));
        assert!(!ayni_mi(&a, &a[..63]));
        assert!(!ayni_mi(&a, &"0".repeat(64)));
        let _ = std::fs::remove_dir_all(k);
    }
}
