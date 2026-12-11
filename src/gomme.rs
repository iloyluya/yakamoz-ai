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

pub struct Gommeci {
    model: LlamaModel,
}

impl Gommeci {
    pub fn yukle(backend: &LlamaBackend, yol: &Path) -> Result<Self> {
        let model = LlamaModel::load_from_file(backend, yol, &LlamaModelParams::default())
            .with_context(|| format!("gömme modeli yüklenemedi: {}", yol.display()))?;
        Ok(Self { model })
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
            .with_n_ubatch(MAX_TOKEN as u32);
        let ctx = self
            .model
            .new_context(backend, params)
            .context("gömme bağlamı oluşturulamadı")?;
        Ok(GommeOturumu {
            model: &self.model,
            ctx,
            batch: LlamaBatch::new(MAX_TOKEN, 1),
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
        let mut tokenler = self.model.vocab().tokenize(metin.as_bytes(), true, false);
        tokenler.truncate(MAX_TOKEN);

        self.ctx.clear_kv_cache();
        self.batch.clear();
        for (i, t) in tokenler.iter().enumerate() {
            self.batch.add(*t, i as i32, &[0], true)?;
        }
        self.ctx.decode(&mut self.batch)?;

        let ham = self.ctx.embeddings_seq_ith(0)?;
        let norm = ham.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
        Ok(ham.iter().map(|x| x / norm).collect())
    }
}
