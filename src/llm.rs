//! Yerel dil modeli (LLM) katmanı.
//!
//! llama.cpp kütüphanesini Rust üzerinden kullanır. Model dosyası (GGUF) diskten
//! belleğe eşlenir (mmap) ve tamamen internetsiz çalışır.
//!
//! Akış:  metin -> token'lar -> model (decode) -> sıradaki token örneklenir -> metin

use std::io::Write;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::mtmd::{MtmdBitmap, MtmdContext, MtmdContextParams, MtmdInputText};
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::logit_bias::LlamaLogitBias;

use crate::protokol::GecmisMesaj;

/// Metin modelinin bağlam penceresi: modelin aynı anda "görebildiği" en fazla token sayısı.
/// Soru + ders notu parçaları / ekli belge + sohbet geçmişi + cevap bu sınıra sığmalı.
/// 8192 token ≈ 25-30 bin Türkçe karakter. KV önbelleği bununla doğru orantılı büyür
/// (Qwen 7B'de ~470 MB VRAM); 6 GB'lık ekran kartına model + gömme modeliyle birlikte sığıyor.
pub const N_CTX_METIN: u32 = 8192;
/// Görsel (resim anlayan) model için daha küçük pencere: projektör de VRAM'de yer kaplıyor.
pub const N_CTX_GORSEL: u32 = 4096;

/// llama.cpp motorunu başlatır. Süreç başına yalnızca BİR kez çağrılabilir;
/// hem sohbet modeli hem gömme modeli bu ortak motoru kullanır.
pub fn motoru_baslat() -> Result<LlamaBackend> {
    let mut backend = LlamaBackend::init().context("llama.cpp başlatılamadı")?;
    backend.void_logs(); // llama.cpp'nin iç ayrıntı loglarını sustur
    // Görsel modülün (mtmd/clip) ayrı bir log mekanizması var; onu da boş bir C geri
    // çağırma (callback) fonksiyonuna yönlendiriyoruz. Aksi halde her yüklemede yüzlerce
    // satır tensör bilgisi basıyor.
    unsafe extern "C" fn sessiz(
        _seviye: llama_cpp_sys_2::ggml_log_level,
        _metin: *const std::os::raw::c_char,
        _veri: *mut std::os::raw::c_void,
    ) {
    }
    // SAFETY: Fonksiyon işaretçisi programın ömrü boyunca geçerli; global durumu sadece
    // tek seferlik başlangıçta, başka thread model kullanmadan önce değiştiriyoruz.
    unsafe { llama_cpp_sys_2::mtmd_log_set(Some(sessiz), std::ptr::null_mut()) };
    Ok(backend)
}

/// Yüklenmiş model. Bir kere yüklenir, her soru için yeni bir bağlam (context) açılır.
pub struct Llm {
    model: LlamaModel,
    /// Üretilmesi yasak token'lar (Çince/Japonca/Korece karakter içerenler)
    yasakli: Vec<LlamaLogitBias>,
    n_ctx: u32,
    /// Görsel projektör (mmproj): resmi modelin anlayacağı vektörlere çevirir.
    /// Sadece resim destekli modelde (Gemma 3) yüklüdür. Kodlama `&mut` istediği için
    /// Mutex içinde; zaten tek çıkarım işçisi kullandığı için kilit hiç beklemez.
    gorsel: Option<Mutex<MtmdContext>>,
    /// Gündelik sohbet modeli mi? (daha yüksek sıcaklık, her seferinde farklı tohum)
    sohbet_modu: bool,
}

impl Llm {
    /// Modeli sohbet için ayarlar: ders cevaplarındaki düşük sıcaklık (0.3) notlara sadakat
    /// için iyi, ama sohbette cevapları tekdüze ve tekrarcı yapıyor.
    pub fn sohbet_icin(mut self) -> Self {
        self.sohbet_modu = true;
        self
    }

    /// Metin modelini diskten yükler.
    /// `gpu_katman`: GPU'ya taşınacak katman sayısı (0 = sadece CPU).
    pub fn yukle(backend: &LlamaBackend, yol: &Path, gpu_katman: u32) -> Result<Self> {
        let params = LlamaModelParams::default().with_n_gpu_layers(gpu_katman);
        let model = LlamaModel::load_from_file(backend, yol, &params)
            .with_context(|| format!("model yüklenemedi: {}", yol.display()))?;
        let yasakli = cjk_tokenleri(&model);
        Ok(Self {
            model,
            yasakli,
            n_ctx: N_CTX_METIN,
            gorsel: None,
            sohbet_modu: false,
        })
    }

    /// Resim anlayan modeli yükler: dil modeli + görsel projektör (mmproj) dosyası.
    pub fn gorsel_yukle(
        backend: &LlamaBackend,
        yol: &Path,
        mmproj: &Path,
        gpu_katman: u32,
    ) -> Result<Self> {
        let mut llm = Self::yukle(backend, yol, gpu_katman)?;
        let params = MtmdContextParams {
            use_gpu: gpu_katman > 0,
            print_timings: false,
            ..Default::default()
        };
        let ctx = MtmdContext::init_from_file(&mmproj.to_string_lossy(), &llm.model, &params)
            .map_err(|e| {
                anyhow::anyhow!("görsel projektör yüklenemedi ({}): {e}", mmproj.display())
            })?;
        anyhow::ensure!(ctx.support_vision(), "bu projektör resim desteklemiyor");
        llm.n_ctx = N_CTX_GORSEL;
        llm.gorsel = Some(Mutex::new(ctx));
        Ok(llm)
    }

    /// Sistem talimatı + kullanıcı mesajından cevap üretir.
    /// Üretilen her parça anında `her_parca` fonksiyonuna verilir (akış/streaming).
    /// `her_parca` false döndürürse üretim yarıda kesilir (ör. istemci bağlantıyı kopardı).
    pub fn uret(
        &self,
        backend: &LlamaBackend,
        sistem: &str,
        kullanici: &str,
        max_token: usize,
        her_parca: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        // Tek seferlik üretim (ör. SOHBET/BILGI sınıflandırması) her zaman düşük sıcaklık ve
        // sabit tohumla: aynı mesaj her seferinde aynı sınıfa düşmeli.
        self.uret_ic(
            backend,
            sistem,
            &[],
            kullanici,
            &[],
            max_token,
            true,
            her_parca,
        )
    }

    /// `uret` ile aynı, ama önceki sohbet mesajlarını da modele verir (çok turlu sohbet).
    pub fn uret_sohbet(
        &self,
        backend: &LlamaBackend,
        sistem: &str,
        gecmis: &[GecmisMesaj],
        kullanici: &str,
        max_token: usize,
        her_parca: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        self.uret_resimli(
            backend,
            sistem,
            gecmis,
            kullanici,
            &[],
            max_token,
            her_parca,
        )
    }

    /// Ortak üretim fonksiyonu. `resimler` boş değilse (ham PNG/JPEG baytları) son kullanıcı
    /// mesajına resimler de eklenir; bunun için model `gorsel_yukle` ile yüklenmiş olmalı.
    ///
    /// Bağlam penceresi sınırlı olduğu için geçmiş sığmazsa EN ESKİ mesajlar atılır;
    /// sistem talimatı ve son kullanıcı mesajı her zaman korunur.
    #[allow(clippy::too_many_arguments)]
    pub fn uret_resimli(
        &self,
        backend: &LlamaBackend,
        sistem: &str,
        gecmis: &[GecmisMesaj],
        kullanici: &str,
        resimler: &[Vec<u8>],
        max_token: usize,
        her_parca: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        // Kullanıcıya giden her cevap "sen" diline çevrilir (talimat tek başına yetmiyordu)
        let mut filtre = crate::hitap::SenDili::new(her_parca);
        let ham = self.uret_ic(
            backend,
            sistem,
            gecmis,
            kullanici,
            resimler,
            max_token,
            false,
            |p| filtre.parca(p),
        )?;
        filtre.bitir();
        Ok(crate::hitap::metni_cevir(&ham))
    }

    #[allow(clippy::too_many_arguments)]
    fn uret_ic(
        &self,
        backend: &LlamaBackend,
        sistem: &str,
        gecmis: &[GecmisMesaj],
        kullanici: &str,
        resimler: &[Vec<u8>],
        max_token: usize,
        sabit: bool,
        mut her_parca: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        let vocab = self.model.vocab();
        let n_ctx = self.n_ctx as usize;

        // 1) Resimleri çöz (sadece görsel modelde)
        let mut gorsel = match (&self.gorsel, resimler.is_empty()) {
            (_, true) => None,
            (Some(g), false) => Some(
                g.lock()
                    .map_err(|_| anyhow::anyhow!("projektör kilidi bozuk"))?,
            ),
            (None, false) => anyhow::bail!("bu model resim desteklemiyor"),
        };
        let bitmapler = match &gorsel {
            Some(g) => resimler
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    MtmdBitmap::from_buffer(g, r, false).map_err(|e| {
                        anyhow::anyhow!("{}. resim okunamadı (PNG/JPEG olmalı): {e}", i + 1)
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            None => Vec::new(),
        };
        // Resimler son kullanıcı mesajında "işaretçi" (marker) olarak durur; mtmd bunları
        // resim token'larıyla değiştirir.
        let kullanici = if bitmapler.is_empty() {
            kullanici.to_string()
        } else {
            let isaretci = llama_cpp_2::mtmd::mtmd_default_marker();
            format!("{}\n{kullanici}", isaretci.repeat(bitmapler.len()))
        };

        // 2) Mesajları modelin kendi sohbet şablonuna dök (Qwen: <|im_start|>..., Gemma: <start_of_turn>...)
        // Gemma gibi BOS (başlangıç) token'ı bekleyen modeller için add_special = true;
        // şablon BOS eklemediği için onu tokenizer ekler (Qwen'de BOS yok, etkisi olmaz).
        let sablon = self
            .model
            .chat_template(None)
            .context("sohbet şablonu yok")?;
        let mut bas = 0; // geçmişin kullanılan kısmı: gecmis[bas..]
        let istem = loop {
            let mut mesajlar = vec![LlamaChatMessage::new("system".into(), sistem.into())?];
            for m in &gecmis[bas..] {
                let rol = if m.rol == "asistan" {
                    "assistant"
                } else {
                    "user"
                };
                mesajlar.push(LlamaChatMessage::new(rol.into(), m.metin.clone())?);
            }
            mesajlar.push(LlamaChatMessage::new("user".into(), kullanici.clone())?);
            let istem = self.model.apply_chat_template(&sablon, &mesajlar, true)?;

            // Sığıyor mu? (resim başına ~300 token pay bırak) Sığmıyorsa en eski mesajı at.
            let uzunluk =
                vocab.tokenize(istem.as_bytes(), true, true).len() + bitmapler.len() * 300;
            if uzunluk + max_token <= n_ctx {
                break istem;
            }
            anyhow::ensure!(
                bas < gecmis.len(),
                "istem çok uzun: {uzunluk} token (sınır {n_ctx})"
            );
            bas += 1;
        };

        // 3) Bu soru için yeni bir bağlam aç (KV önbelleği burada tutulur)
        let ctx_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(self.n_ctx))
            .with_n_batch(self.n_ctx);
        let mut ctx = self
            .model
            .new_context(backend, ctx_params)
            .context("bağlam oluşturulamadı")?;

        // 4) İstemin tamamını modele ver (prefill). Resim varsa mtmd önce resmi görsel
        //    kodlayıcıdan geçirir, çıkan vektörleri metin token'larıyla aynı diziye yerleştirir.
        let mut batch = LlamaBatch::new(self.n_ctx as usize, 1);
        let (mut konum, mut son_indeks) = if let Some(g) = gorsel.as_deref_mut() {
            let girdi = MtmdInputText {
                text: istem,
                add_special: true,
                parse_special: true,
            };
            let referanslar: Vec<&MtmdBitmap> = bitmapler.iter().collect();
            let parcalar = g
                .tokenize(girdi, &referanslar)
                .map_err(|e| anyhow::anyhow!("resimli istem hazırlanamadı: {e}"))?;
            let n_past = parcalar
                .eval_chunks(g, &mut ctx, 0, 0, 512, true)
                .map_err(|e| anyhow::anyhow!("resim işlenemedi: {e}"))?;
            (n_past, -1) // -1: son değerlendirilen token'ın olasılıkları
        } else {
            let tokenler = vocab.tokenize(istem.as_bytes(), true, true);
            let son = tokenler.len() as i32 - 1;
            for (i, t) in tokenler.iter().enumerate() {
                let i = i as i32;
                batch.add(*t, i, &[0], i == son)?; // sadece son token için olasılık hesapla
            }
            ctx.decode(&mut batch)?;
            (tokenler.len() as i32, son)
        };

        // 5) Örnekleyici zinciri:
        //    - logit_bias: yasaklı token'ların olasılığını -sonsuz yap (asla seçilmesinler)
        //    - düşük sıcaklık: notlara sadık, daha az "yaratıcı" cevap
        //    - penalties + DRY: küçük modellerin aynı cümleyi döngüye sokarak tekrarlamasını
        //      engeller. DRY, daha önce geçen bir token dizisini uzatacak token'ı cezalandırır
        //      (uzun tekrarlar katlanarak pahalılaşır); satır sonu vb. diziyi "kırar".
        //    - sohbet modunda sıcaklık daha yüksek ve tohum (seed) her seferinde farklı:
        //      0.3'te model gündelik sohbette tekdüzeleşip aynı kalıpları tekrarlıyordu.
        let (sicaklik, tohum) = if self.sohbet_modu && !sabit {
            let zaman = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            (0.45, zaman.subsec_nanos()) // 0.7 denendi: olmamış olaylar uydurmaya başladı
        } else {
            (0.3, 42)
        };
        let mut sampler = LlamaSampler::chain_simple([
            LlamaSampler::logit_bias(self.model.n_vocab(), &self.yasakli),
            LlamaSampler::penalties(self.model.n_vocab(), 256, 1.1, 0.0, 0.0),
            LlamaSampler::dry(&self.model, 0.8, 1.75, 2, 1024, ["\n", ":", "\"", "*"]),
            LlamaSampler::top_k(40),
            LlamaSampler::top_p(0.9, 1),
            LlamaSampler::temp(sicaklik),
            LlamaSampler::dist(tohum),
        ]);
        // Asistanın son iki cevabını örnekleyiciye "daha önce üretilmiş" diye tanıt: böylece
        // tekrar cezası ve DRY önceki cevabı kelimesi kelimesine yinelemeyi de cezalandırır
        // (görüldü: "daha daha" mesajına bir önceki cevabın aynısı geldi).
        let onceki: Vec<_> = gecmis[bas..]
            .iter()
            .filter(|m| m.rol == "asistan")
            .collect();
        for m in &onceki[onceki.len().saturating_sub(2)..] {
            sampler.accept_many(vocab.tokenize(m.metin.as_bytes(), false, false));
        }

        // 6) Token token üretim döngüsü
        let mut cevap = String::new();
        let mut bayt_tampon: Vec<u8> = Vec::new(); // yarım kalmış UTF-8 karakterleri için

        for _ in 0..max_token {
            if konum as usize >= n_ctx {
                break; // bağlam penceresi doldu
            }
            let token = sampler.sample(&ctx, son_indeks);
            sampler.accept(token);
            if vocab.is_eog(token) {
                break; // model "bitti" dedi
            }

            // Türkçe karakterler (ş, ğ, ı) birden fazla bayttır; bir token yarım karakter
            // içerebilir. Geçerli UTF-8 oluşana kadar baytları biriktiriyoruz.
            bayt_tampon.extend(vocab.token_to_piece(token, false, None));
            if let Ok(parca) = std::str::from_utf8(&bayt_tampon) {
                cevap.push_str(parca);
                let devam = her_parca(parca);
                bayt_tampon.clear();
                if !devam {
                    break; // iptal edildi
                }
            }

            batch.clear();
            batch.add(token, konum, &[0], true)?;
            konum += 1;
            son_indeks = 0;
            ctx.decode(&mut batch)?;
        }

        Ok(cevap)
    }
}

/// Çince, Japonca, Korece (ve Kiril / Arap) karakter üretebilecek tüm token'ları bulur.
///
/// Qwen modelleri Çince ağırlıklı veriyle eğitildiği için uzun Türkçe cevaplarda
/// zaman zaman Çince'ye kayabiliyor. Talimat vermek bunu tamamen engellemez; bu yüzden
/// bu token'ları örnekleme aşamasında matematiksel olarak imkansız hale getiriyoruz.
///
/// UTF-8'de U+3000..U+DFFF aralığındaki karakterler (CJK, kana, hangul) 0xE3..=0xED
/// baytlarıyla başlar. Bir token'ın baytlarında bu "başlangıç baytı" varsa, token tek
/// başına bir karakterin yarısı olsa bile yasaklanır. Türkçe karakterler (ç, ş, ğ, ı, ö, ü)
/// 2 baytlıktır (0xC3/0xC4/0xC5 ile başlar) ve etkilenmez.
fn cjk_tokenleri(model: &LlamaModel) -> Vec<LlamaLogitBias> {
    let vocab = model.vocab();
    vocab
        .tokens()
        .filter(|&t| {
            let bayt = vocab.token_to_piece(t, false, None);
            let cjk_bayti = bayt.iter().any(|b| (0xE3..=0xED).contains(b));
            // 0xD0..=0xDB: Kiril, Ermeni, İbrani, Arap harflerinin başlangıç baytları.
            // Türkçe modelde "Öncелик" gibi kelimenin ortasında Kiril'e kayma görüldü.
            // Yunanca (0xCE/0xCF) serbest: notlarda Ω, Θ gösterimleri geçiyor.
            let kiril_arap = bayt.iter().any(|b| (0xD0..=0xDB).contains(b));
            let tam_genislik = String::from_utf8_lossy(&bayt)
                .chars()
                .any(|c| ('\u{FF00}'..='\u{FFEF}').contains(&c));
            cjk_bayti || kiril_arap || tam_genislik
        })
        .map(|t| LlamaLogitBias::new(t, f32::NEG_INFINITY))
        .collect()
}

/// Yardımcı: parçaları terminale anında yazdırır.
pub fn terminale_yaz(parca: &str) -> bool {
    print!("{parca}");
    let _ = std::io::stdout().flush();
    true
}
