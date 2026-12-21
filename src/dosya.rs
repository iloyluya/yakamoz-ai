//! Kalıcı dosyaları aynı dosya sistemi üzerinde yayımlama.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::Result;

/// Aynı dizindeki eşsiz geçici dosyadan hedefi tek adımda yayımlar.
pub fn atomik_yayinla(
    yol: &Path,
    yaz: impl FnOnce(&mut BufWriter<File>) -> Result<()>,
) -> Result<()> {
    let mut rastgele = [0; 16];
    getrandom::getrandom(&mut rastgele)
        .map_err(|e| anyhow::anyhow!("rastgele dosya adı üretilemedi: {e}"))?;
    let gecici = yol.with_file_name(format!(".{:032x}.tmp", u128::from_le_bytes(rastgele)));
    let mut w = BufWriter::new(File::options().write(true).create_new(true).open(&gecici)?);
    let sonuc = yaz(&mut w).and_then(|()| {
        w.flush()?;
        w.get_ref().sync_all()?;
        Ok(())
    });
    drop(w);
    let sonuc = sonuc.and_then(|()| {
        std::fs::rename(&gecici, yol)?;
        Ok(())
    });
    if sonuc.is_err() {
        let _ = std::fs::remove_file(&gecici);
    }
    sonuc
}
