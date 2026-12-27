//! Preview raster cache and shared hashing helpers.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

static MAX_CACHE_ENTRIES: AtomicUsize = AtomicUsize::new(50);

pub fn set_max_cache_entries(n: usize) {
    MAX_CACHE_ENTRIES.store(n, Ordering::Relaxed);
}

pub(crate) fn max_cache_entries() -> usize {
    MAX_CACHE_ENTRIES.load(Ordering::Relaxed)
}

pub(crate) fn hex_digest(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn hash_bytes(data: &[u8]) -> String {
    hex_digest(&Sha256::digest(data))
}

pub fn hash_text(text: &str) -> String {
    hash_bytes(text.as_bytes())
}

pub(crate) fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(hex_digest(&hash.finalize())),
            Ok(n) => hash.update(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Prune cached PNGs to the configured limit.
pub(crate) fn prune_raster_dir(dir: &Path, max: usize) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(PathBuf, Option<SystemTime>)> = Vec::new();
    for ent in rd.flatten() {
        let path = ent.path();
        if path.extension().and_then(|s| s.to_str()) != Some("png") {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let atime = fs::metadata(&path).ok().and_then(|m| m.accessed().ok());
        entries.push((path, atime));
    }
    if entries.len() <= max {
        return;
    }
    entries.sort_by_key(|(_, t)| t.unwrap_or(SystemTime::UNIX_EPOCH));
    let excess = entries.len() - max;
    for (path, _) in entries.into_iter().take(excess) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_text_sha256_abc() {
        assert_eq!(
            hash_text("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn raster_pruning_caps_pngs_and_preserves_other_files() {
        let raster = std::env::temp_dir().join(format!(
            "lq_raster_prune_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&raster).unwrap();
        for name in ["one.png", "two.png", "three.png", "pending.png.tmp"] {
            fs::write(raster.join(name), []).unwrap();
        }

        prune_raster_dir(&raster, 2);

        let pngs = fs::read_dir(&raster)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
            .count();
        assert_eq!(pngs, 2);
        assert!(raster.join("pending.png.tmp").is_file());
        fs::remove_dir_all(raster).unwrap();
    }
}
