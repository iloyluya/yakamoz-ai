//! Gömme (embedding): metni anlamını temsil eden bir sayı vektörüne çevirir.
//!
//! Anlamca benzer metinlerin vektörleri birbirine yakın olur. Örneğin
//! "iş parçacığı" ile "thread" kelimeleri farklı olsa da vektörleri yakındır.
//! Model: bge-m3 (çok dilli, Türkçe destekli), llama.cpp ile çalıştırılır.

use std::num::NonZeroU32;
use std::path::Path;

use anyhow::{Context, Result};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::model::params::LlamaModelParams;

/// Bir metinden en fazla bu kadar token işlenir (parçalarımız ~250 token).
const MAX_TOKEN: usize = 1024;
/// Toplu gömmede tek decode çağrısına sığdırılan en fazla dizi (metin) sayısı.
/// Kısa parçalarda GPU çekirdekleri tek metinle yarı boş çalışıyordu.
const TOPLU_DIZI: usize = 16;

pub struct Gommeci {
    model: LlamaModel,
    /// Model dosyası + parçalama ayarları kimliği (bkz. `kimlik_hesapla`)
    kimlik: String,
}

/// Gömme modelinin ve parçalama ayarlarının kimliği: dosya adı, bayt boyutu, dosyanın ilk
/// 1 MiB'ının SHA-256 özeti (GGUF başlığı ve meta verisi burada) ve parçalama parametreleri.
/// Aynı boyutta vektör üreten başka bir modele geçilince kimlik değişir ve indeks yenilenir.
fn kimlik_hesapla(yol: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut dosya = std::fs::File::open(yol)?;
    let bayt = dosya.metadata()?.len();
    let mut bas = Vec::with_capacity(1 << 20);
    dosya.by_ref().take(1 << 20).read_to_end(&mut bas)?;
    let ozet = Sha256::digest(&bas);
    let ozet: String = ozet[..12].iter().map(|b| format!("{b:02x}")).collect();
    let ad = yol
        .file_name()
        .map_or(String::new(), |a| a.to_string_lossy().into_owned());
    Ok(format!(
        "{ad}|{bayt}|{ozet}|parca={}/{}/v{}",
        crate::belge::PARCA_BOYU,
        crate::belge::ORTUSME,
        crate::belge::PARCALAMA_SURUMU
    ))
}

impl Gommeci {
    pub fn yukle(backend: &LlamaBackend, yol: &Path) -> Result<Self> {
        let model = LlamaModel::load_from_file(backend, yol, &LlamaModelParams::default())
            .with_context(|| format!("gömme modeli yüklenemedi: {}", yol.display()))?;
        let kimlik = kimlik_hesapla(yol)?;
        Ok(Self { model, kimlik })
    }

    /// İndeks kimliği (snapshot'a yazılır, yeniden kullanımda karşılaştırılır).
    pub fn kimlik(&self) -> &str {
        &self.kimlik
    }

    /// Vektör boyutu (bge-m3 için 1024).
    pub fn boyut(&self) -> usize {
        self.model.n_embd() as usize
    }

    /// Bir oturum açar; çok sayıda metni aynı bağlamla verimli şekilde gömmek için.
    pub fn oturum<'a>(&'a self, backend: &LlamaBackend) -> Result<GommeOturumu<'a>> {
        let params = LlamaContextParams::default()
            .with_embeddings(true)
            .with_n_ctx(NonZeroU32::new(MAX_TOKEN as u32))
            .with_n_batch(MAX_TOKEN as u32)
            .with_n_ubatch(MAX_TOKEN as u32)
            // Birden çok metin tek batch'te: diziler ortak KV havuzunu paylaşır
            .with_n_seq_max(TOPLU_DIZI as u32)
            .with_kv_unified(true);
        let ctx = self
            .model
            .new_context(backend, params)
            .context("gömme bağlamı oluşturulamadı")?;
        Ok(GommeOturumu {
            model: &self.model,
            ctx,
            batch: LlamaBatch::new(MAX_TOKEN, TOPLU_DIZI as i32),
        })
    }
}

pub struct GommeOturumu<'a> {
    model: &'a LlamaModel,
    ctx: LlamaContext<'a>,
    batch: LlamaBatch<'static>,
}

impl GommeOturumu<'_> {
    /// Metni L2-normalize edilmiş bir vektöre çevirir.
    /// Normalize vektörlerde kosinüs benzerliği = basit iç çarpım olur (aramada hız kazandırır).
    pub fn gom(&mut self, metin: &str) -> Result<Vec<f32>> {
        Ok(self.gom_toplu(&[metin])?.pop().expect("tek vektör"))
    }

    /// Birden çok metni gömer. Toplam token `MAX_TOKEN`'ı ve dizi sayısı `TOPLU_DIZI`'yi
    /// aşmayacak gruplar halinde tek decode çağrısıyla işlenir (her metin ayrı dizi kimliği).
    /// Sonuç sırası girdiyle aynıdır.
    pub fn gom_toplu(&mut self, metinler: &[&str]) -> Result<Vec<Vec<f32>>> {
        let tokenler: Vec<_> = metinler
            .iter()
            .map(|m| {
                let mut t = self.model.vocab().tokenize(m.as_bytes(), true, false);
                t.truncate(MAX_TOKEN);
                t
            })
            .collect();
        let mut sonuc = Vec::with_capacity(metinler.len());
        let mut bas = 0;
        while bas < tokenler.len() {
            let mut son = bas;
            let mut toplam = 0;
            while son < tokenler.len()
                && son - bas < TOPLU_DIZI
                && (son == bas || toplam + tokenler[son].len() <= MAX_TOKEN)
            {
                toplam += tokenler[son].len();
                son += 1;
            }
            self.ctx.clear_kv_cache();
            self.batch.clear();
            for (dizi, t) in tokenler[bas..son].iter().enumerate() {
                for (i, tok) in t.iter().enumerate() {
                    self.batch.add(*tok, i as i32, &[dizi as i32], true)?;
                }
            }
            self.ctx.decode(&mut self.batch)?;
            for dizi in 0..son - bas {
                let ham = self.ctx.embeddings_seq_ith(dizi as i32)?;
                let norm = ham.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
                sonuc.push(ham.iter().map(|x| x / norm).collect());
            }
            bas = son;
        }
        Ok(sonuc)
    }
}

#[cfg(test)]
mod testler {
    use super::*;

    /// Gerçek model gerektirir: `cargo test --release -- --ignored toplu_gomme`
    #[test]
    #[ignore = "bge-m3 modeli gerekir (../models)"]
    fn toplu_gomme_tekli_ile_ayni() {
        let yol = Path::new(env!("CARGO_MANIFEST_DIR")).join("../models/bge-m3-Q8_0.gguf");
        let backend = LlamaBackend::init().unwrap();
        let g = Gommeci::yukle(&backend, &yol).unwrap();
        let mut o = g.oturum(&backend).unwrap();
        let metinler: Vec<String> = (0..40)
            .map(|i| {
                format!(
                    "Parça {i}: işletim sistemlerinde süreç ve iş parçacığı {}",
                    "x ".repeat(i * 7)
                )
            })
            .collect();
        let refs: Vec<&str> = metinler.iter().map(String::as_str).collect();
        let t0 = std::time::Instant::now();
        let tekli: Vec<_> = refs
            .iter()
            .map(|m| o.gom_toplu(&[m]).unwrap().remove(0))
            .collect();
        let t1 = t0.elapsed();
        let t0 = std::time::Instant::now();
        let toplu = o.gom_toplu(&refs).unwrap();
        let t2 = t0.elapsed();
        eprintln!("tekli {t1:?}, toplu {t2:?}");
        for (a, b) in tekli.iter().zip(&toplu) {
            let cos: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
            assert!(cos > 0.999, "kosinüs {cos}");
        }
    }
}
