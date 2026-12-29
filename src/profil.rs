//! Donanım profili: model seçimini makinenin GPU belleğine göre yapar.
//!
//! Varsayılan modeller (Qwen 7B + Turkish-Llama 8B, Q4) 6 GB GPU'da sırayla yüklenir; tepe
//! VRAM ~5,7 GB'tır. Daha küçük GPU'da ya da sadece CPU'da bu modeller ya yüklenmez ya da
//! saniyede birkaç token'a düşer. `hafif` profil tek bir 3B modeli hem ders hem sohbet için
//! kullanır (model değişimi de olmaz).

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Profil {
    Otomatik,
    Guclu,
    Hafif,
}

pub struct Secim {
    pub model: PathBuf,
    pub sohbet_model: PathBuf,
    pub aciklama: String,
}

/// `guclu` profil için gereken en az GPU belleği (MiB).
const GUCLU_VRAM_MIB: u64 = 5800;

const DERS_7B: &str = "../models/qwen2.5-7b-instruct-q4_k_m.gguf";
const SOHBET_8B: &str = "../models/turkish-llama-8b-dpo-Q4_K_M.gguf";
const HAFIF_3B: &str = "../models/qwen2.5-3b-instruct-q4_k_m.gguf";

/// İlk NVIDIA GPU'nun toplam belleği (MiB). nvidia-smi yoksa ya da hata verirse `None`.
fn gpu_bellegi_mib() -> Option<u64> {
    let cikti = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"])
        .output()
        .ok()?;
    if !cikti.status.success() {
        return None;
    }
    String::from_utf8_lossy(&cikti.stdout)
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .max()
}

/// Otomatik profil kararı (saf fonksiyon; test edilebilir).
fn karar(gpu_derlemesi: bool, gpu_katmani: u32, vram_mib: Option<u64>) -> (Profil, String) {
    if !gpu_derlemesi || gpu_katmani == 0 {
        return (Profil::Hafif, "GPU kullanılmıyor".into());
    }
    match vram_mib {
        Some(v) if v >= GUCLU_VRAM_MIB => (Profil::Guclu, format!("GPU belleği {v} MiB")),
        Some(v) => (
            Profil::Hafif,
            format!("GPU belleği {v} MiB < {GUCLU_VRAM_MIB}"),
        ),
        None => (Profil::Hafif, "NVIDIA GPU bulunamadı".into()),
    }
}

pub fn sec(profil: Profil, gpu_katmani: u32) -> Secim {
    let (profil, sebep) = match profil {
        Profil::Otomatik => {
            let vram = if cfg!(feature = "gpu") {
                gpu_bellegi_mib()
            } else {
                None
            };
            karar(cfg!(feature = "gpu"), gpu_katmani, vram)
        }
        p => (p, "elle seçildi".into()),
    };
    match profil {
        Profil::Hafif => Secim {
            model: HAFIF_3B.into(),
            sohbet_model: HAFIF_3B.into(),
            aciklama: format!("hafif ({sebep}): tek model qwen2.5-3b, ders + sohbet"),
        },
        _ => Secim {
            model: DERS_7B.into(),
            sohbet_model: SOHBET_8B.into(),
            aciklama: format!("güçlü ({sebep}): ders qwen2.5-7b, sohbet turkish-llama-8b"),
        },
    }
}

#[cfg(test)]
mod testler {
    use super::*;

    #[test]
    fn otomatik_profil_kararlari() {
        assert_eq!(karar(true, 99, Some(6144)).0, Profil::Guclu);
        assert_eq!(karar(true, 99, Some(4096)).0, Profil::Hafif);
        assert_eq!(karar(true, 99, None).0, Profil::Hafif);
        assert_eq!(karar(true, 0, Some(24576)).0, Profil::Hafif);
        assert_eq!(karar(false, 99, Some(24576)).0, Profil::Hafif);
    }

    #[test]
    fn hafif_profil_tek_model_kullanir() {
        let s = sec(Profil::Hafif, 99);
        assert_eq!(s.model, s.sohbet_model);
        assert_ne!(sec(Profil::Guclu, 99).model, s.model);
    }
}
