//! Bekçi (supervisor): servisi ayrı bir süreçte çalıştırır, çökerse yeniden başlatır.
//!
//! llama.cpp ve CUDA native koddur: oradaki bir çökme (erişim ihlali, CUDA hatası sonrası
//! abort) Rust'ın `catch_unwind`'iyle yakalanamaz ve süreci tümüyle düşürür. Bu yüzden
//! `ders_asistani bekci` komutu servisi bir ALT SÜREÇ olarak başlatır ve izler:
//! - Alt süreç başarıyla (0 koduyla, ör. Ctrl+C) biterse bekçi de biter.
//! - Başka bir kodla biterse (çökme) artan bekleme ile (1, 2, 4 ... en fazla 30 sn) yeniden
//!   başlatılır. Hesaplar, sohbetler ve indeksler diske atomik yazıldığı için veri kaybolmaz;
//!   o an üretilmekte olan cevap kesilir, tarayıcı yeniden bağlanır.
//! - Çökme döngüsü: 2 dakika içinde 5 çökme olursa bekçi vazgeçer (sürekli GPU'yu
//!   yeniden yüklemek yerine hatayı görünür kılar).
//!
//! Bekçi ölürse (ör. Görev Yöneticisi'nden sonlandırılırsa) alt sürecin stdin borusu kapanır;
//! servis bunu görür ve düzgünce kapanır. Böylece arkada sahipsiz bir süreç kalmaz.

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

/// Alt süreçte bu ortam değişkeni varsa servis stdin'i bekçi bağlantısı olarak izler.
pub const BEKCI_ORTAMI: &str = "YAKAMOZ_BEKCI";

const DONGU_PENCERESI: Duration = Duration::from_secs(120);
const DONGU_SINIRI: usize = 5;
const EN_UZUN_BEKLEME_SN: u64 = 30;

/// Komut satırındaki `bekci` alt komutunu `servis` ile değiştirip aynı programı başlatır.
pub fn calistir() -> Result<()> {
    let exe = std::env::current_exe().context("program yolu bulunamadı")?;
    let mut argumanlar: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let yer = argumanlar
        .iter()
        .rposition(|a| a == "bekci")
        .context("bekci komutu bulunamadı")?;
    argumanlar[yer] = "servis".into();

    let kapaniyor = Arc::new(AtomicBool::new(false));
    {
        let k = kapaniyor.clone();
        // Ctrl+C konsoldaki tüm süreçlere gider: servis kendisi düzgün kapanır, bekçi yalnızca
        // yeniden başlatmamayı öğrenir.
        ctrlc::set_handler(move || k.store(true, SeqCst))?;
    }

    let mut cokmeler: Vec<Instant> = Vec::new();
    loop {
        let baslangic = Instant::now();
        let mut cocuk = Command::new(&exe)
            .args(&argumanlar)
            .env(BEKCI_ORTAMI, "1")
            .stdin(Stdio::piped())
            .spawn()
            .context("servis başlatılamadı")?;
        // stdin ucunu tutuyoruz: bekçi yaşadığı sürece boru açık kalır.
        let _bag = cocuk.stdin.take();
        let durum = cocuk.wait()?;
        if durum.success() || kapaniyor.load(SeqCst) {
            return Ok(());
        }
        let simdi = Instant::now();
        cokmeler.retain(|t| simdi.duration_since(*t) < DONGU_PENCERESI);
        cokmeler.push(simdi);
        if cokmeler.len() >= DONGU_SINIRI {
            bail!(
                "servis {} dakika içinde {} kez çöktü, yeniden başlatılmıyor (son durum: {durum})",
                DONGU_PENCERESI.as_secs() / 60,
                cokmeler.len()
            );
        }
        // Uzun süre çalıştıysa ilk çökme gibi davran (bekleme süresi sıfırlanır)
        let n = if baslangic.elapsed() > DONGU_PENCERESI {
            0
        } else {
            cokmeler.len() - 1
        };
        let bekleme = (1u64 << n.min(5)).min(EN_UZUN_BEKLEME_SN);
        eprintln!(
            "[bekçi] servis beklenmedik şekilde bitti ({durum}); {bekleme} sn sonra yeniden başlatılıyor"
        );
        let son = Instant::now() + Duration::from_secs(bekleme);
        while Instant::now() < son {
            if kapaniyor.load(SeqCst) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Servis tarafı: bekçi altında çalışıyorsa stdin kapanınca (bekçi öldü) `kapat` çağrılır.
pub fn bekciyi_izle(kapat: impl FnOnce() + Send + 'static) {
    if std::env::var_os(BEKCI_ORTAMI).is_none_or(|v| v != "1") {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("bekci-izleyici".into())
        .spawn(move || {
            use std::io::Read;
            let mut tampon = [0u8; 64];
            let mut stdin = std::io::stdin();
            // Bekçi hiçbir şey yazmaz; okuma ancak boru kapanınca (EOF/hata) döner.
            while let Ok(n) = stdin.read(&mut tampon) {
                if n == 0 {
                    break;
                }
            }
            eprintln!("[bekçi] bekçi süreci gitti, servis kapanıyor");
            kapat();
        });
}
