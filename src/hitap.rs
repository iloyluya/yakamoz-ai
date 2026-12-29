//! "Siz" hitabını "sen"e çeviren akış filtresi.
//!
//! Talimata "sen diye hitap et" yazmak yetmedi: model uzun cevaplarda yine
//! "kendinizi toparlayın" gibi resmi kalıplara kayıyordu. Bu yüzden düzeltme modelden
//! bağımsız, deterministik kurallarla, üretilen metnin üzerinde yapılır.
//!
//! Token'lar kelimenin ortasında bölünebildiği için (ör. "yapabilir" + "siniz") filtre
//! sondaki yarım kelimeyi tutar; kelime bittiğinde (harf olmayan bir karakter gelince)
//! çevirip gönderir. Kod blokları (` ve ``` arası) olduğu gibi geçer.
//!
//! Aynı filtre talimat sızıntısını da ayıklar: küçük model bazen cevabın sonuna
//! "(Bu cevap kullanıcının mesajına doğrudan yanıt veriyor...)" gibi, istemdeki parantezli
//! notları taklit eden bir satır ekliyordu. "(" ile başlayan satırlar satır bitene kadar
//! tutulur; talimat yankısıysa hiç gönderilmez.

/// Tek başına geçen "siz" zamirinin "sen" karşılıkları.
const ZAMIRLER: &[(&str, &str)] = &[
    ("siz", "sen"),
    ("size", "sana"),
    ("sizi", "seni"),
    ("sizin", "senin"),
    ("sizinle", "seninle"),
    ("sizden", "senden"),
    ("sizde", "sende"),
    ("sizce", "sence"),
    ("sizinki", "seninki"),
];

/// "-iniz" ekinden sonra gelebilen hâl ekleri: "kitabınıza" -> "kitabına".
const HAL_EKLERI: &[&str] = &[
    "", "a", "e", "ı", "i", "u", "ü", "da", "de", "ta", "te", "dan", "den", "tan", "ten", "la",
    "le", "ın", "in", "un", "ün", "dır", "dir", "dur", "dür", "ki", "daki", "deki", "taki", "teki",
];

fn kucuk(c: char) -> char {
    match c {
        'İ' => 'i',
        'I' => 'ı',
        c => c.to_lowercase().next().unwrap_or(c),
    }
}

fn buyuk(c: char) -> char {
    match c {
        'i' => 'İ',
        'ı' => 'I',
        c => c.to_uppercase().next().unwrap_or(c),
    }
}

/// "...XnYz" ile biten gövdeden "Yz"yi atar (2. çoğul kişi / iyelik eki -> 2. tekil):
/// "yapabilirsiniz" -> "yapabilirsin", "dediniz" -> "dedin", "kendiniz" -> "kendin",
/// "isterseniz" -> "istersen". Ünlüler uyumlu olmalı (i-i, ı-ı, u-u, ü-ü); böylece
/// "deniz", "yalnız" gibi kelimeler eşleşmez.
fn cogul_eki_kirp(govde: &[char]) -> Option<&[char]> {
    let n = govde.len();
    if n < 5 || govde[n - 1] != 'z' || govde[n - 3] != 'n' {
        return None;
    }
    let (x, y) = (govde[n - 4], govde[n - 2]);
    let uyumlu = matches!((x, y), ('ı', 'ı') | ('i', 'i') | ('u', 'u') | ('ü', 'ü'));
    // Ünlüyle biten gövde + "-nız": "odaklanmanız" -> "odaklanman", şart kipi "yaparsanız"
    // -> "yaparsan". "Deniz" bu kalıba uyan tek yaygın isim; ayrıca korunur.
    let unlu_sonrasi = matches!((x, y), ('a', 'ı') | ('e', 'i') | ('o', 'u') | ('ö', 'ü'))
        && !govde.ends_with(&['d', 'e', 'n', 'i', 'z']);
    (uyumlu || unlu_sonrasi).then(|| &govde[..n - 2])
}

/// Küçük harfli kelimeyi çevirir; değişiklik yoksa None.
fn kucuk_kelime_cevir(k: &str) -> Option<String> {
    if let Some((_, sen)) = ZAMIRLER.iter().find(|(siz, _)| *siz == k) {
        return Some((*sen).to_string());
    }
    let harfler: Vec<char> = k.chars().collect();
    for ek in HAL_EKLERI {
        let ek: Vec<char> = ek.chars().collect();
        if harfler.len() <= ek.len() || !harfler.ends_with(&ek) {
            continue;
        }
        if let Some(govde) = cogul_eki_kirp(&harfler[..harfler.len() - ek.len()]) {
            return Some(govde.iter().chain(&ek).collect());
        }
    }
    // Çoğul emir: "unutmayın" -> "unutma", "toparlayın" -> "toparla".
    // Gövde kısa olunca isim olabilir ("mayın", "olayın"), dokunulmaz.
    let n = harfler.len();
    if n >= 7 && (k.ends_with("mayın") || k.ends_with("meyin"))
        || n >= 7 && (k.ends_with("layın") || k.ends_with("leyin"))
    {
        return Some(harfler[..n - 3].iter().collect());
    }
    EMIRLER
        .iter()
        .find(|(siz, _)| *siz == k)
        .map(|(_, sen)| (*sen).to_string())
}

/// Sık görülen çoğul emirler. "-in/-ın" eki "kitabın" gibi "sen" iyeliğiyle aynı göründüğü
/// için genel kural yazılamaz; yalnızca isimle karışmayan fiiller listelenir
/// ("gelin", "kalın", "sorun", "koyun", "için" bilerek yok).
const EMIRLER: &[(&str, &str)] = &[
    ("bakın", "bak"),
    ("edin", "et"),
    ("düşünün", "düşün"),
    ("deneyin", "dene"),
    ("yapın", "yap"),
    ("alın", "al"),
    ("verin", "ver"),
    ("okuyun", "oku"),
    ("yazın", "yaz"),
    ("gidin", "git"),
    ("durun", "dur"),
    ("unutun", "unut"),
    ("çalışın", "çalış"),
    ("dinlenin", "dinlen"),
    ("odaklanın", "odaklan"),
    ("olun", "ol"),
    ("bırakın", "bırak"),
    ("yürüyün", "yürü"),
    ("uyuyun", "uyu"),
    ("konuşun", "konuş"),
    ("anlatın", "anlat"),
    ("gösterin", "göster"),
    ("seçin", "seç"),
    ("tutun", "tut"),
    ("isteyin", "iste"),
    ("açın", "aç"),
    ("kapatın", "kapat"),
    ("sakinleşin", "sakinleş"),
    ("gülümseyin", "gülümse"),
    ("inanın", "inan"),
    ("hatırlayın", "hatırla"),
];

/// Bir kelimeyi "sen" diline çevirir; büyük harfle başlıyorsa öyle kalır.
pub fn kelime_cevir(kelime: &str) -> Option<String> {
    let kucuk_hali: String = kelime.chars().map(kucuk).collect();
    let yeni = kucuk_kelime_cevir(&kucuk_hali)?;
    let ilk_buyuk = kelime.chars().next().is_some_and(|c| c != kucuk(c));
    if !ilk_buyuk {
        return Some(yeni);
    }
    let mut c = yeni.chars();
    Some(c.next().map(buyuk).into_iter().chain(c).collect())
}

/// Akış filtresi: parçaları alır, çevrilmiş hâllerini `hedef`e iletir.
pub struct SenDili<F: FnMut(&str) -> bool> {
    hedef: F,
    kelime: String,
    kod: bool,
    /// Satır başında mıyız? ("(" ile başlayan satırı tutmak için)
    satir_basi: bool,
    /// "(" ile başlayan, henüz bitmemiş satır
    tutulan: Option<String>,
}

/// Parantezli satır istemdeki notların yankısı mı? ("(Bu cevap ...)", "(Not: talimat ...)",
/// "(Yalnızca 1)", "(2-4 kısa cümle ...)"). İstemlerdeki parantezli kısıtlar
/// (`rag.rs`: "(2-4 kısa cümle, yalnızca düzgün Türkçe ...)", "(Cevabı yalnızca Türkçe yaz.)")
/// küçük modeller tarafından ara sıra cevabın sonuna kopyalanıyordu.
fn talimat_yankisi_mi(satir: &str) -> bool {
    let s = satir.trim();
    let kucuk: String = s.chars().map(kucuk).collect();
    let ic = kucuk.trim_start_matches('(').trim_end_matches(')').trim();
    s.starts_with('(')
        && s.ends_with(')')
        && ([
            "bu cevap",
            "kullanıcının mesaj",
            "talimat",
            "bu kısa mesaj",
            "kısa cümle",
            "türkçe yaz",
            "madde işareti",
        ]
        .iter()
        .any(|i| kucuk.contains(i))
            // "(Yalnızca 1)", "(yalnızca sayılar)": kanıt seçimi istemindeki kısıt
            || (ic.starts_with("yalnızca") && ic.chars().count() <= 40))
}

impl<F: FnMut(&str) -> bool> SenDili<F> {
    pub fn new(hedef: F) -> Self {
        Self {
            hedef,
            kelime: String::new(),
            kod: false,
            satir_basi: true,
            tutulan: None,
        }
    }

    /// Çevrilmiş metni satır süzgecinden geçirir.
    fn satir_suz(&mut self, metin: &str) -> String {
        let mut cikti = String::new();
        for c in metin.chars() {
            if let Some(satir) = self.tutulan.as_mut() {
                satir.push(c);
                if c == '\n' {
                    let satir = self.tutulan.take().expect("az önce vardı");
                    if !talimat_yankisi_mi(&satir) {
                        cikti.push_str(&satir);
                    }
                    self.satir_basi = true;
                }
                continue;
            }
            if self.satir_basi && c == '(' && !self.kod {
                self.tutulan = Some(String::from("("));
                self.satir_basi = false;
                continue;
            }
            self.satir_basi = c == '\n';
            cikti.push(c);
        }
        cikti
    }

    fn kelimeyi_bosalt(&mut self, cikti: &mut String) {
        match kelime_cevir(&self.kelime) {
            Some(yeni) => cikti.push_str(&yeni),
            None => cikti.push_str(&self.kelime),
        }
        self.kelime.clear();
    }

    /// Yeni parça. `hedef` false döndürürse (istemci gitti) false döner.
    pub fn parca(&mut self, parca: &str) -> bool {
        let mut cikti = String::new();
        for c in parca.chars() {
            if c.is_alphabetic() && !self.kod {
                self.kelime.push(c);
                continue;
            }
            self.kelimeyi_bosalt(&mut cikti);
            if c == '`' {
                self.kod = !self.kod;
            }
            cikti.push(c);
        }
        let cikti = self.satir_suz(&cikti);
        cikti.is_empty() || (self.hedef)(&cikti)
    }

    /// Üretim bitti: tutulan son kelimeyi gönderir.
    pub fn bitir(mut self) {
        let mut cikti = String::new();
        self.kelimeyi_bosalt(&mut cikti);
        let mut cikti = self.satir_suz(&cikti);
        if let Some(satir) = self.tutulan.take()
            && !talimat_yankisi_mi(&satir)
        {
            cikti.push_str(&satir);
        }
        if !cikti.is_empty() {
            (self.hedef)(&cikti);
        }
    }
}

/// Tam metni çevirir (akış filtresiyle aynı sonuç).
pub fn metni_cevir(metin: &str) -> String {
    let mut sonuc = String::new();
    let mut f = SenDili::new(|p: &str| {
        sonuc.push_str(p);
        true
    });
    f.parca(metin);
    f.bitir();
    sonuc
}

#[cfg(test)]
mod testler {
    use super::*;

    #[test]
    fn siz_kaliplari_sen_olur() {
        let ornekler = [
            ("Kendinizi toparlayın.", "Kendini toparla."),
            ("Size yardımcı olabilirim.", "Sana yardımcı olabilirim."),
            ("Bunu yapabilirsiniz!", "Bunu yapabilirsin!"),
            ("Ne dediniz?", "Ne dedin?"),
            ("Hazır mısınız?", "Hazır mısın?"),
            ("İsterseniz anlatırım.", "İstersen anlatırım."),
            (
                "Kitabınıza bakın, sizin için yazdım.",
                "Kitabına bak, senin için yazdım.",
            ),
            (
                "Önce kendinize iyi bakın, sonra devam edin. Düşünün!",
                "Önce kendine iyi bak, sonra devam et. Düşün!",
            ),
            ("Endişelenmeyin, haklısınız.", "Endişelenme, haklısın."),
            (
                "Bu, odaklanmanızı sağlar; hayatınızdaki şarkıyı arabanızda dinleyin.",
                "Bu, odaklanmanı sağlar; hayatındaki şarkıyı arabanda dinle.",
            ),
            ("Sizce nasıl?", "Sence nasıl?"),
        ];
        for (siz, sen) in ornekler {
            assert_eq!(metni_cevir(siz), sen, "{siz}");
        }
    }

    #[test]
    fn baska_kelimelere_dokunmaz() {
        let metin = "Deniz yalnız değil; denizde olayın sonunda mayın bulundu. Sen, onun annesi.";
        assert_eq!(metni_cevir(metin), metin);
    }

    #[test]
    fn talimat_yankisi_ayiklanir() {
        let metin = "Daha fazlasını söylemek ister misin?\n\n(Bu cevap kullanıcının mesajına \
                     doğrudan yanıt veriyor.)";
        assert_eq!(
            metni_cevir(metin),
            "Daha fazlasını söylemek ister misin?\n\n"
        );
        for yanki in [
            "(Yalnızca 1)",
            "(2-4 kısa cümle, yalnızca düzgün Türkçe, madde işareti yok.)",
            "(Cevabı yalnızca Türkçe yaz.)",
        ] {
            assert_eq!(
                metni_cevir(&format!("Tamam.\n{yanki}\n")),
                "Tamam.\n",
                "{yanki}"
            );
        }
        let normal = "Adımlar:\n(1) dosyayı aç\n(isteğe bağlı) kaydet\n(yalnızca yönetici, \
                      ders ve üyeleri düzenleyebilir; diğer kullanıcılar sadece okur)";
        assert_eq!(metni_cevir(normal), normal);
        let mut cikti = String::new();
        let mut f = SenDili::new(|p: &str| {
            cikti.push_str(p);
            true
        });
        for p in ["Tamam.\n", "(Bu ", "cevap ", "kısa", ".)\n", "Sonra"] {
            f.parca(p);
        }
        f.bitir();
        assert_eq!(cikti, "Tamam.\nSonra");
    }

    #[test]
    fn kod_bloguna_dokunmaz() {
        let metin = "Örnek: `siz = 1` ve\n```\nlet sizin = 2;\n```\nsizin için.";
        assert_eq!(
            metni_cevir(metin),
            "Örnek: `siz = 1` ve\n```\nlet sizin = 2;\n```\nsenin için."
        );
    }

    #[test]
    fn bolunmus_tokenlarda_calisir() {
        let mut cikti = String::new();
        let mut f = SenDili::new(|p: &str| {
            cikti.push_str(p);
            true
        });
        for p in ["Bunu yap", "abilir", "siniz", ", ", "Ken", "diniz", "i"] {
            f.parca(p);
        }
        f.bitir();
        assert_eq!(cikti, "Bunu yapabilirsin, Kendini");
    }
}
