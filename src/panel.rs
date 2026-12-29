//! Sistem paneli için gözlem (telemetri) verisi.
//!
//! Çıkarım işçisi ve bağlantı thread'leri olup biteni buraya yazar; yönetici panelini açınca
//! http.rs her yarım saniyede bir anlık görüntü (`goruntu`) alıp tarayıcıya SSE ile akıtır.
//!
//! Eşzamanlılık: sayaçlar atomik (kilitsiz); mesaj yolculukları ve yüklü model bilgisi
//! Mutex ile korunur. Kilitler çok kısa tutulur (sadece kopyalama), GPU sorgusu gibi yavaş
//! işler kilit dışında yapılır; böylece panel, cevap üreten işçiyi yavaşlatmaz.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};

use serde::Serialize;

/// Panelde tutulan en fazla mesaj yolculuğu
const MAX_YOLCULUK: usize = 12;

/// Bir mesajın sistem içindeki yolculuğu: kuyruğa girişinden cevabın bitişine kadar.
#[derive(Clone)]
struct Yolculuk {
    no: u64,
    /// Mesajı gönderen kullanıcının kimliği (gizlilik süzgeci için; panele gönderilmez)
    sahip: Option<String>,
    /// Mesajın kısaltılmış metni (sadece sahibi panelde görür)
    metin: String,
    baslangic: Instant,
    adimlar: Vec<Adim>,
    /// "kuyrukta", "isleniyor", "bitti", "hata"
    durum: &'static str,
    token: u64,
    uretim_baslangic: Option<Instant>,
    sure_ms: Option<u64>,
    kuyruk_ms: Option<u64>,
    ilk_parca_ms: Option<u64>,
}

#[derive(Clone, Serialize)]
pub struct Adim {
    /// Adımın başlangıçtan itibaren zamanı (ms)
    ms: u64,
    ad: String,
    detay: String,
}

/// Yüklü modelin durumu
#[derive(Clone, Serialize, Default)]
pub struct ModelDurumu {
    /// "Sohbet", "Ders", "Gorsel" ya da boş
    tur: String,
    dosya: String,
    /// Şu an yükleniyor mu (panelde animasyon)
    yukleniyor: bool,
    /// Kaç kez model değişti
    degisim: u64,
    son_yukleme_ms: u64,
}

pub struct Gozlem {
    yolculuklar: Mutex<VecDeque<Yolculuk>>,
    sira: AtomicU64,
    basarili: AtomicU64,
    basarisiz: AtomicU64,
    iptal: AtomicU64,
    gecikmeler: Mutex<VecDeque<u64>>,
    /// Servis açıldığından beri üretilen toplam token (hız = fark / süre)
    pub token_toplam: AtomicU64,
    model: Mutex<ModelDurumu>,
    /// İşçinin o an üzerinde çalıştığı yolculuk (0 = boşta)
    isci_yolculuk: AtomicU64,
    gpu_onbellek: Mutex<Option<(Instant, Option<Gpu>)>>,
}

#[derive(Clone, Serialize)]
pub struct Gpu {
    ad: String,
    bellek_kullanilan_mb: u64,
    bellek_toplam_mb: u64,
    kullanim_yuzde: u64,
    sicaklik: u64,
}

impl Default for Gozlem {
    fn default() -> Self {
        Self {
            yolculuklar: Mutex::new(VecDeque::new()),
            sira: AtomicU64::new(0),
            basarili: AtomicU64::new(0),
            basarisiz: AtomicU64::new(0),
            iptal: AtomicU64::new(0),
            gecikmeler: Mutex::new(VecDeque::new()),
            token_toplam: AtomicU64::new(0),
            model: Mutex::new(ModelDurumu::default()),
            isci_yolculuk: AtomicU64::new(0),
            gpu_onbellek: Mutex::new(None),
        }
    }
}

fn kisalt(s: &str, n: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>())
    } else {
        s
    }
}

impl Gozlem {
    /// Yeni bir mesajın yolculuğunu başlatır (mesaj kuyruğa girerken). Numarasını döndürür.
    pub fn yolculuk_baslat(&self, sahip: Option<String>, metin: &str, onunde: usize) -> u64 {
        let no = self.sira.fetch_add(1, SeqCst) + 1;
        let y = Yolculuk {
            no,
            sahip,
            metin: kisalt(metin, 80),
            baslangic: Instant::now(),
            adimlar: vec![Adim {
                ms: 0,
                ad: "Kuyruğa alındı".into(),
                detay: if onunde == 0 {
                    "önünde iş yok".into()
                } else {
                    format!("önünde {onunde} iş var")
                },
            }],
            durum: "kuyrukta",
            token: 0,
            uretim_baslangic: None,
            sure_ms: None,
            kuyruk_ms: None,
            ilk_parca_ms: None,
        };
        if let Ok(mut v) = self.yolculuklar.lock() {
            v.push_back(y);
            while v.len() > MAX_YOLCULUK {
                v.pop_front();
            }
        }
        no
    }

    fn duzenle(&self, no: u64, f: impl FnOnce(&mut Yolculuk)) {
        if let Ok(mut v) = self.yolculuklar.lock()
            && let Some(y) = v.iter_mut().find(|y| y.no == no)
        {
            f(y);
        }
    }

    /// Yolculuğa bir adım ekler ("Sınıflandırıldı", "SOHBET" gibi).
    pub fn adim(&self, no: u64, ad: &str, detay: impl Into<String>) {
        let detay = detay.into();
        self.duzenle(no, |y| {
            y.adimlar.push(Adim {
                ms: y.baslangic.elapsed().as_millis() as u64,
                ad: ad.into(),
                detay,
            });
        });
    }

    /// İşçi bu mesajı kuyruktan aldı.
    pub fn isleme_basla(&self, no: u64) {
        self.isci_yolculuk.store(no, SeqCst);
        self.duzenle(no, |y| {
            y.durum = "isleniyor";
            let bekleme = y.baslangic.elapsed().as_millis() as u64;
            y.kuyruk_ms = Some(bekleme);
            y.adimlar.push(Adim {
                ms: bekleme,
                ad: "İşçi aldı".into(),
                detay: format!("{bekleme} ms kuyrukta bekledi"),
            });
        });
    }

    /// Model istemi okumaya ve cevap yazmaya başladı.
    pub fn uretim_basla(&self, no: u64, model: &str) {
        self.duzenle(no, |y| {
            y.adimlar.push(Adim {
                ms: y.baslangic.elapsed().as_millis() as u64,
                ad: "Cevap üretiliyor".into(),
                detay: format!("{model} modeli"),
            });
        });
    }

    /// Üretilen her parça (≈ token) için çağrılır. Hız ilk token'dan itibaren ölçülür;
    /// böylece istemin okunması (prefill) ve model yükleme süresi hıza karışmaz.
    pub fn token(&self, no: u64) {
        self.token_toplam.fetch_add(1, SeqCst);
        self.duzenle(no, |y| {
            y.token += 1;
            if y.uretim_baslangic.is_none() {
                let simdi = Instant::now();
                let ms = simdi.duration_since(y.baslangic).as_millis() as u64;
                y.uretim_baslangic = Some(simdi);
                y.ilk_parca_ms = Some(ms);
                y.adimlar.push(Adim {
                    ms,
                    ad: "İlk akış parçası".into(),
                    detay: String::new(),
                });
            }
        });
    }

    /// İşçinin şu an üzerinde çalıştığı yolculuk (0 = boşta)
    pub fn aktif(&self) -> u64 {
        self.isci_yolculuk.load(SeqCst)
    }

    pub fn iptal_et(&self, no: u64) {
        self.iptal.fetch_add(1, SeqCst);
        self.sonlandir(no, Some("istek iptal edildi".into()), "iptal");
    }

    pub fn bitir(&self, no: u64, hata: Option<String>) {
        let (sayac, durum) = if hata.is_some() {
            (&self.basarisiz, "hata")
        } else {
            (&self.basarili, "bitti")
        };
        sayac.fetch_add(1, SeqCst);
        self.sonlandir(no, hata, durum);
    }

    fn sonlandir(&self, no: u64, hata: Option<String>, durum: &'static str) {
        let _ = self.isci_yolculuk.compare_exchange(no, 0, SeqCst, SeqCst);
        self.duzenle(no, |y| {
            let ms = y.baslangic.elapsed().as_millis() as u64;
            y.sure_ms = Some(ms);
            y.durum = durum;
            if durum == "bitti"
                && let Ok(mut gecikme) = self.gecikmeler.lock()
            {
                if gecikme.len() >= 256 {
                    gecikme.pop_front();
                }
                gecikme.push_back(ms);
            }
            let detay = match (&hata, y.uretim_baslangic) {
                (Some(h), _) => kisalt(h, 80),
                (None, Some(t)) if y.token > 0 => {
                    let sn = t.elapsed().as_secs_f64().max(0.001);
                    format!("{} token, {:.1} token/sn", y.token, y.token as f64 / sn)
                }
                _ => "sabit metin (model çalışmadı)".into(),
            };
            y.adimlar.push(Adim {
                ms,
                ad: match durum {
                    "iptal" => "İptal",
                    "hata" => "Hata",
                    _ => "Bitti",
                }
                .into(),
                detay,
            });
        });
    }

    pub fn model_yukleniyor(&self, tur: &str, dosya: &str) {
        if let Ok(mut m) = self.model.lock() {
            m.tur = tur.into();
            m.dosya = dosya.into();
            m.yukleniyor = true;
        }
    }

    pub fn model_yukleme_hatasi(&self) {
        if let Ok(mut m) = self.model.lock() {
            m.yukleniyor = false;
            m.tur.clear();
            m.dosya.clear();
        }
    }

    pub fn model_yuklendi(&self, sure: Duration) {
        if let Ok(mut m) = self.model.lock() {
            m.yukleniyor = false;
            m.degisim += 1;
            m.son_yukleme_ms = sure.as_millis() as u64;
        }
    }

    /// GPU bilgisi: nvidia-smi ile okunur, en fazla saniyede bir (sonuç önbellekte tutulur).
    /// Ayrı bir süreç (process) başlatmak pahalı olduğu için birden çok panel açık olsa da
    /// sorgu sayısı artmaz. Kilit, yavaş sorgu sırasında TUTULMAZ.
    fn gpu(&self) -> Option<Gpu> {
        if let Ok(o) = self.gpu_onbellek.lock()
            && let Some((t, g)) = o.as_ref()
            && t.elapsed() < Duration::from_millis(900)
        {
            return g.clone();
        }
        let g = gpu_sorgula();
        if let Ok(mut o) = self.gpu_onbellek.lock() {
            *o = Some((Instant::now(), g.clone()));
        }
        g
    }

    /// Panel için anlık görüntü. `izleyen`: paneli açan yöneticinin kimliği; mesaj metni
    /// sadece kendi mesajları için gösterilir, diğer kullanıcıların mesajları gizlenir.
    pub fn goruntu(&self, izleyen: &str, genel: serde_json::Value) -> serde_json::Value {
        let yolculuklar: Vec<serde_json::Value> = self
            .yolculuklar
            .lock()
            .map(|v| v.iter().rev().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|y| {
                let kendi = y.sahip.as_deref() == Some(izleyen);
                serde_json::json!({
                    "no": y.no,
                    "kendi": kendi,
                    "metin": if kendi { y.metin } else { String::new() },
                    "durum": y.durum,
                    "adimlar": y.adimlar,
                    "token": y.token,
                    "ilk_parca_ms": y.ilk_parca_ms,
                    "kuyruk_ms": y.kuyruk_ms,
                    "gecen_ms": y.sure_ms.unwrap_or_else(|| y.baslangic.elapsed().as_millis() as u64),
                })
            })
            .collect();
        let mut gecikmeler = self
            .gecikmeler
            .lock()
            .map(|m| m.iter().copied().collect::<Vec<_>>())
            .unwrap_or_default();
        gecikmeler.sort_unstable();
        let yuzdelik = |p: usize| {
            gecikmeler
                .get((gecikmeler.len() * p).div_ceil(100).saturating_sub(1))
                .copied()
        };
        serde_json::json!({
            "genel": genel,
            "istekler": {
                "basarili": self.basarili.load(SeqCst),
                "basarisiz": self.basarisiz.load(SeqCst),
                "iptal": self.iptal.load(SeqCst),
                "ornek": gecikmeler.len(),
                "p50_ms": yuzdelik(50),
                "p95_ms": yuzdelik(95),
                "p99_ms": yuzdelik(99),
            },
            "gpu": self.gpu(),
            "model": self.model.lock().map(|m| m.clone()).unwrap_or_default(),
            "token_toplam": self.token_toplam.load(SeqCst),
            "isci_yolculuk": self.isci_yolculuk.load(SeqCst),
            "yolculuklar": yolculuklar,
        })
    }
}

/// nvidia-smi çıktısını okur: "NVIDIA GeForce RTX 3050..., 4606, 6144, 37, 52"
fn gpu_sorgula() -> Option<Gpu> {
    let mut komut = std::process::Command::new("nvidia-smi");
    komut.args([
        "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu",
        "--format=csv,noheader,nounits",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        komut.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: her sorguda konsol penceresi açılmasın
    }
    let cikti = komut.output().ok()?;
    if !cikti.status.success() {
        return None;
    }
    let satir = String::from_utf8_lossy(&cikti.stdout);
    gpu_satiri_coz(satir.lines().next()?)
}

fn gpu_satiri_coz(satir: &str) -> Option<Gpu> {
    let p: Vec<&str> = satir.split(',').map(str::trim).collect();
    if p.len() < 5 {
        return None;
    }
    let sayi = |s: &str| s.parse::<u64>().ok();
    Some(Gpu {
        ad: p[0].to_string(),
        bellek_kullanilan_mb: sayi(p[1])?,
        bellek_toplam_mb: sayi(p[2])?,
        kullanim_yuzde: sayi(p[3]).unwrap_or(0),
        sicaklik: sayi(p[4]).unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_satiri() {
        let g =
            gpu_satiri_coz("NVIDIA GeForce RTX 3050 6GB Laptop GPU, 4606, 6144, 37, 52").unwrap();
        assert_eq!(
            (
                g.bellek_kullanilan_mb,
                g.bellek_toplam_mb,
                g.kullanim_yuzde,
                g.sicaklik
            ),
            (4606, 6144, 37, 52)
        );
        assert!(gpu_satiri_coz("bozuk").is_none());
    }

    #[test]
    fn yolculuk_ve_gizlilik() {
        let g = Gozlem::default();
        let benim = g.yolculuk_baslat(Some("yonetici".into()), "Hanoi kuleleri", 0);
        let baskasi = g.yolculuk_baslat(Some("baska".into()), "çok özel bir dert", 1);
        g.isleme_basla(benim);
        g.adim(benim, "Sınıflandırıldı", "BILGI");
        g.uretim_basla(benim, "Ders");
        for _ in 0..5 {
            g.token(benim);
        }
        g.bitir(benim, None);

        let v = g.goruntu("yonetici", serde_json::json!({}));
        let y = v["yolculuklar"].as_array().unwrap();
        assert_eq!(y.len(), 2);
        let (son, ilk) = (&y[0], &y[1]); // en yenisi başta
        assert_eq!(son["no"], baskasi);
        assert_eq!(son["metin"], "", "başkasının mesajı gizli");
        assert_eq!(ilk["metin"], "Hanoi kuleleri");
        assert_eq!(ilk["durum"], "bitti");
        assert_eq!(ilk["token"], 5);
        assert_eq!(v["token_toplam"], 5);
        let metin = v.to_string();
        assert!(
            !metin.contains("özel bir dert"),
            "gizli metin hiçbir alanda sızmamalı"
        );
    }
}
