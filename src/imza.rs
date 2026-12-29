//! Asistan mesajlarının imzası (HMAC-SHA256).
//!
//! Servis durumsuzdur: sohbet geçmişini istemci tutar ve her soruyla geri gönderir. Bu yüzden
//! istemci geçmişe "asistan şunu demişti" diye uydurma bir mesaj koyup modeli yönlendirebilirdi
//! (geçmiş üzerinden istem enjeksiyonu). Servis ürettiği her cevabı, kullanıcı kimliğine bağlı
//! bir HMAC ile imzalar; geçmişteki imzasız ya da imzası tutmayan asistan mesajları modele
//! verilmeden atılır. Anahtar veri klasöründe saklanır, böylece yeniden başlatmada geçmiş korunur.

use std::path::Path;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

const BLOK: usize = 64;

pub struct Imzaci {
    anahtar: [u8; 32],
}

impl Imzaci {
    /// `klasor/imza.anahtar` dosyasını okur; yoksa 32 rastgele bayt üretip yazar.
    pub fn ac(klasor: &Path) -> Result<Self> {
        let yol = klasor.join("imza.anahtar");
        if let Ok(b) = std::fs::read(&yol)
            && let Ok(anahtar) = <[u8; 32]>::try_from(b.as_slice())
        {
            return Ok(Self { anahtar });
        }
        std::fs::create_dir_all(klasor)?;
        let anahtar: [u8; 32] = crate::hesap::rastgele(32)?.try_into().expect("32 bayt");
        std::fs::write(&yol, anahtar)
            .with_context(|| format!("imza anahtarı yazılamadı: {}", yol.display()))?;
        Ok(Self { anahtar })
    }

    #[cfg(test)]
    pub fn sabit(anahtar: [u8; 32]) -> Self {
        Self { anahtar }
    }

    fn hmac(&self, kullanici: &str, metin: &str) -> [u8; 32] {
        // Kullanıcı kimliği uzunluk önekli: ("ab","c") ile ("a","bc") karışmasın
        let uzunluk = (kullanici.len() as u64).to_le_bytes();
        self.hmac_ham(&[&uzunluk, kullanici.as_bytes(), metin.as_bytes()])
    }

    /// HMAC-SHA256 (RFC 2104). Anahtar blok boyutundan kısa olduğu için sıfırla doldurulur.
    fn hmac_ham(&self, veri: &[&[u8]]) -> [u8; 32] {
        let mut k = [0u8; BLOK];
        k[..32].copy_from_slice(&self.anahtar);
        let ic: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
        let dis: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
        let mut h = Sha256::new();
        h.update(&ic);
        for v in veri {
            h.update(v);
        }
        let ic_ozet = h.finalize();
        let mut h = Sha256::new();
        h.update(&dis);
        h.update(ic_ozet);
        h.finalize().into()
    }

    /// Bu kullanıcıya gönderilen asistan metninin imzası (hex).
    pub fn imzala(&self, kullanici: &str, metin: &str) -> String {
        crate::hesap::hex(&self.hmac(kullanici, metin))
    }

    /// İmza doğru mu? Karşılaştırma sabit zamanlıdır.
    pub fn dogrula(&self, kullanici: &str, metin: &str, imza: &str) -> bool {
        let beklenen = self.imzala(kullanici, metin);
        beklenen.len() == imza.len()
            && beklenen
                .bytes()
                .zip(imza.bytes())
                .fold(0u8, |f, (a, b)| f | (a ^ b))
                == 0
    }
}

#[cfg(test)]
mod testler {
    use super::*;

    #[test]
    fn imza_metne_ve_kullaniciya_baglidir() {
        let i = Imzaci::sabit([7; 32]);
        let s = i.imzala("u1", "Merhaba!");
        assert!(i.dogrula("u1", "Merhaba!", &s));
        assert!(!i.dogrula("u1", "Merhaba?", &s));
        assert!(!i.dogrula("u2", "Merhaba!", &s));
        assert!(!i.dogrula("u1", "Merhaba!", ""));
        assert!(!Imzaci::sabit([8; 32]).dogrula("u1", "Merhaba!", &s));
    }

    #[test]
    fn hmac_sha256_rfc4231_deger() {
        // RFC 4231, test 1: 20 baytlık 0x0b anahtarı (sıfırla doldurmak HMAC'te aynı anahtardır)
        let mut anahtar = [0u8; 32];
        anahtar[..20].fill(0x0b);
        let h = Imzaci::sabit(anahtar).hmac_ham(&[b"Hi There"]);
        assert_eq!(
            crate::hesap::hex(&h),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }
}
