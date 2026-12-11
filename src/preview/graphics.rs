//! ImageMagick discovery and rasterization (DL148). Info icons (031).

use crate::cache::{hash_file, max_cache_entries, prune_raster_dir};
use crate::paths::{TextReadError, read_text_file};
use flate2::read::GzDecoder;
use std::env;
use std::fs;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Resolve ImageMagick (`magick`). Exported for discovery tests (DL148).
pub fn find_magick(layouts_dir: Option<&Path>) -> Option<PathBuf> {
    if let Ok(env_path) = env::var("MAGICK_BINARY") {
        let p = PathBuf::from(&env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(layouts_dir) = layouts_dir {
        let root = layouts_dir.join("..").join("..");
        candidates.push(root.join("imagemagick").join("magick.exe"));
        candidates.push(root.join("imagemagick").join("magick"));
    }
    if let Ok(local_app) = env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_app)
                .join("Programs")
                .join("LyX 2.5")
                .join("imagemagick")
                .join("magick.exe"),
        );
    }
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    find_on_path("magick")
}

fn find_on_path(command: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    let win_exe = cfg!(windows).then(|| format!("{command}.exe"));
    let names: Vec<&str> = match win_exe.as_deref() {
        Some(exe) => vec![exe, command],
        None => vec![command],
    };
    for dir in env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in &names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// ImageMagick argv for a first-page PNG raster.
/// PDFs pass LyX's crop-box flag (`convertDefault.py`); other formats stay page 0 at 120 dpi.
pub fn raster_magick_args(path: &Path) -> Vec<String> {
    let mut args = vec!["-density".into(), "120".into()];
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if is_pdf {
        args.push("-define".into());
        args.push("pdf:use-cropbox=true".into());
    }
    args.push(format!("{}[0]", path.to_string_lossy()));
    args.push("png:-".into());
    args
}

fn ghostscript_bin_dir(magick: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(im_dir) = magick.parent() {
        candidates.push(im_dir.join("..").join("ghostscript").join("bin"));
    }
    if let Ok(local_app) = env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_app)
                .join("Programs")
                .join("LyX 2.5")
                .join("ghostscript")
                .join("bin"),
        );
    }
    for dir in candidates {
        if gs_bin_has_interpreter(&dir) {
            return Some(dir);
        }
    }
    find_on_path("gswin64c")
        .or_else(|| find_on_path("gs"))
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

fn gs_bin_has_interpreter(dir: &Path) -> bool {
    dir.join("gswin64c.exe").is_file()
        || dir.join("gswin64c").is_file()
        || dir.join("gs.exe").is_file()
        || dir.join("gs").is_file()
}

fn prepend_path_dir(dir: &Path) -> Option<std::ffi::OsString> {
    let mut paths = Vec::new();
    paths.push(dir.to_path_buf());
    if let Some(existing) = env::var_os("PATH") {
        paths.extend(env::split_paths(&existing));
    }
    env::join_paths(paths).ok()
}

const RASTER_RECIPE: &str = "d120-p0c";
const RASTER_DENSITY: f64 = 120.0;
const GUI_DISPLAY_DPI: f64 = 72.0;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Screen CSS pixels for a graphic, matching the LyX window (lyxscale, not print width).
/// Magick rasters at 120 dpi; LyX's loader shows the same PDF around 72 dpi.
pub(crate) fn graphic_display_width_px(
    pixel_w: u32,
    lyxscale: u32,
    rasterized_120dpi: bool,
) -> u32 {
    let mut w = f64::from(pixel_w);
    if rasterized_120dpi {
        w *= GUI_DISPLAY_DPI / RASTER_DENSITY;
    }
    w *= f64::from(lyxscale.max(1)) / 100.0;
    w.round().max(1.0) as u32
}

pub(crate) fn png_pixel_width(path: &Path) -> Option<u32> {
    let mut header = [0; 24];
    fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    png_pixel_width_bytes(&header)
}

fn png_pixel_width_bytes(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_SIGNATURE) {
        return None;
    }
    if &bytes[12..16] != b"IHDR" {
        return None;
    }
    Some(u32::from_be_bytes(bytes[16..20].try_into().ok()?))
}

fn png_has_complete_chunks(mut png: impl Read + Seek, size: u64) -> io::Result<bool> {
    let mut header = [0; 33];
    png.read_exact(&mut header)?;
    if !png_pixel_width_bytes(&header).is_some_and(|width| (1..=i32::MAX as u32).contains(&width))
        || header[8..12] != 13u32.to_be_bytes()
        || !(1..=i32::MAX as u32).contains(&u32::from_be_bytes(header[20..24].try_into().unwrap()))
    {
        return Ok(false);
    }

    let mut remaining = size.saturating_sub(header.len() as u64);
    let mut has_image_data = false;
    let mut chunk = [0; 8];
    // Check chunk boundaries while skipping payloads to keep warm-cache reads small.
    while remaining >= 12 {
        png.read_exact(&mut chunk)?;
        let data_len = u32::from_be_bytes(chunk[..4].try_into().unwrap());
        let chunk_len = u64::from(data_len) + 12; // length, type, payload, and CRC
        if data_len > i32::MAX as u32 || chunk_len > remaining {
            return Ok(false);
        }
        match &chunk[4..] {
            b"IHDR" => return Ok(false),
            b"IDAT" if data_len > 0 => has_image_data = true,
            b"IEND" => {
                if !has_image_data || data_len != 0 || remaining != chunk_len {
                    return Ok(false);
                }
                let mut crc = [0; 4];
                png.read_exact(&mut crc)?;
                return Ok(crc == [0xae, 0x42, 0x60, 0x82]);
            }
            _ => {}
        }
        png.seek(SeekFrom::Current(i64::from(data_len) + 4))?;
        remaining -= chunk_len;
    }
    Ok(false)
}

fn cached_raster_is_complete(path: &Path) -> bool {
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    file.metadata().is_ok_and(|meta| {
        meta.is_file() && png_has_complete_chunks(file, meta.len()).unwrap_or(false)
    })
}

fn publish_raster(dest: &Path, png: &[u8]) -> io::Result<()> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let (temp, mut file) = loop {
        let index = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = dest.with_extension(format!("png.{}.{index}.tmp", std::process::id()));
        match fs::File::create_new(&temp) {
            Ok(file) => break (temp, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let written = file.write_all(png);
    drop(file);
    let result = written.and_then(|()| fs::rename(&temp, dest));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Magick PNG on disk for a non-web figure (031). `None` if Magick skipped or failed.
pub(crate) fn ensure_raster_png(
    source: &Path,
    magick: Option<&Path>,
    raster_dir: Option<&Path>,
) -> Option<PathBuf> {
    if !source.is_file() {
        return None;
    }
    let dest = raster_dest(source, raster_dir)?;
    if cached_raster_is_complete(&dest) {
        return Some(dest);
    }
    let png = magick_png_bytes(source, magick).filter(|bytes| {
        png_has_complete_chunks(Cursor::new(bytes), bytes.len() as u64).unwrap_or(false)
    });
    if max_cache_entries() == 0 {
        return None;
    }
    if cached_raster_is_complete(&dest) {
        return Some(dest);
    }
    let png = png?;
    let dir = dest.parent()?;
    fs::create_dir_all(dir).ok()?;
    if publish_raster(&dest, &png).is_err() {
        return cached_raster_is_complete(&dest).then_some(dest);
    }
    prune_raster_dir(dir);
    Some(dest)
}

fn raster_dest(source: &Path, raster_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = raster_dir?;
    if max_cache_entries() == 0 {
        return None;
    }
    let hash = hash_file(source).ok()?;
    Some(dir.join(format!("{hash}-{RASTER_RECIPE}.png")))
}

fn magick_png_bytes(path: &Path, magick: Option<&Path>) -> Option<Vec<u8>> {
    if !path.is_file() {
        return None;
    }
    let magick = magick?;
    record_magick_spawn();
    let args = raster_magick_args(path);
    let mut cmd = std::process::Command::new(magick);
    cmd.args(&args);
    if let Some(gs_bin) = ghostscript_bin_dir(magick)
        && let Some(path_var) = prepend_path_dir(&gs_bin)
    {
        cmd.env("PATH", path_var);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    Some(output.stdout)
}

#[cfg(test)]
thread_local! {
    static MAGICK_CALL_LOG: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

fn record_magick_spawn() {
    #[cfg(test)]
    MAGICK_CALL_LOG.with(|slot| {
        let Some(path) = slot.borrow().clone() else {
            return;
        };
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = std::io::Write::write_all(&mut f, b"1\n");
        }
    });
}

fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | bytes[i + 2] as u32;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(T[((n >> 6) & 63) as usize] as char);
        out.push(T[(n & 63) as usize] as char);
        i += 3;
    }
    let rest = bytes.len() - i;
    if rest == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rest == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(T[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

pub(crate) fn resolved_info_icon_name(
    name: &str,
    images_dir: Option<&Path>,
    warnings: Option<&mut Vec<String>>,
) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let munged = munge_icon_name(trimmed);
    match images_dir {
        Some(dir) => {
            let aliases = load_icon_aliases(dir, warnings);
            apply_icon_aliases(&munged, &aliases)
        }
        None => munged,
    }
}

pub(crate) fn resolve_info_icon_data_uri(
    name: &str,
    images_dir: Option<&Path>,
    magick_path: Option<&Path>,
    aliases: &[(String, String)],
    memo: &mut std::collections::HashMap<String, Option<String>>,
) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    if let Some(hit) = memo.get(name) {
        return hit.clone();
    }
    let uri = resolve_info_icon_uncached(name, images_dir, magick_path, aliases);
    memo.insert(name.to_string(), uri.clone());
    uri
}

fn resolve_info_icon_uncached(
    name: &str,
    images_dir: Option<&Path>,
    magick_path: Option<&Path>,
    aliases: &[(String, String)],
) -> Option<String> {
    let images_dir = images_dir?;
    let unique = icon_file_bases(name, aliases);
    for base in &unique {
        for file in svgz_paths(images_dir, base) {
            if let Some(uri) = svgz_to_svg_data_uri(&file) {
                return Some(uri);
            }
        }
    }
    for base in &unique {
        let png_candidates = [
            images_dir.join("classic").join(format!("{base}.png")),
            images_dir.join(format!("{base}.png")),
        ];
        for file in png_candidates {
            if !file.is_file() {
                continue;
            }
            if let Ok(bytes) = fs::read(&file)
                && !bytes.is_empty()
            {
                return Some(format!("data:image/png;base64,{}", base64_encode(&bytes)));
            }
        }
    }
    if magick_path.is_some() {
        for base in &unique {
            for file in svgz_paths(images_dir, base) {
                if !file.is_file() {
                    continue;
                }
                if let Some(png) = magick_png_bytes(&file, magick_path) {
                    return Some(format!("data:image/png;base64,{}", base64_encode(&png)));
                }
            }
        }
    }
    None
}

fn svgz_paths(images_dir: &Path, base: &str) -> [PathBuf; 4] {
    [
        images_dir.join(format!("{base}.svgz")),
        images_dir.join("oxygen").join(format!("{base}.svgz")),
        images_dir.join("adwaita").join(format!("{base}.svgz")),
        images_dir.join("classic").join(format!("{base}.svgz")),
    ]
}

fn svgz_to_svg_data_uri(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut decoder = GzDecoder::new(file);
    let mut svg = String::new();
    decoder.read_to_string(&mut svg).ok()?;
    if !svg.to_ascii_lowercase().contains("<svg") {
        return None;
    }
    Some(format!(
        "data:image/svg+xml;base64,{}",
        base64_encode(svg.as_bytes())
    ))
}

fn munge_icon_name(name: &str) -> String {
    name.replace('\\', "backslash").replace([' ', ';'], "_")
}

pub(crate) fn load_icon_aliases(
    images_dir: &Path,
    warnings: Option<&mut Vec<String>>,
) -> Vec<(String, String)> {
    match read_text_file(&images_dir.join("icon.aliases")) {
        Ok(text) => {
            let mut pairs = Vec::new();
            for raw in text.lines() {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let mut parts = line.split_whitespace();
                if let (Some(from), Some(to)) = (parts.next(), parts.next()) {
                    pairs.push((from.to_string(), to.to_string()));
                }
            }
            pairs
        }
        Err(TextReadError::NotUtf8) => {
            if let Some(warnings) = warnings {
                let msg = "icon.aliases exists but is not valid UTF-8.";
                if !warnings.iter().any(|w| w == msg) {
                    warnings.push(msg.to_string());
                }
            }
            Vec::new()
        }
        Err(e) if e.is_not_found() => Vec::new(),
        Err(_) => {
            if let Some(warnings) = warnings {
                let msg = "Could not read icon.aliases.";
                if !warnings.iter().any(|w| w == msg) {
                    warnings.push(msg.to_string());
                }
            }
            Vec::new()
        }
    }
}

fn apply_icon_aliases(name: &str, aliases: &[(String, String)]) -> String {
    let mut out = name.to_string();
    for (from, to) in aliases {
        if out.contains(from.as_str()) {
            out = out.replace(from, to);
        }
    }
    out
}

fn icon_file_bases(name: &str, aliases: &[(String, String)]) -> Vec<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let raw = [
        munge_icon_name(trimmed),
        trimmed.split_whitespace().next().unwrap_or("").to_string(),
    ];
    let mut bases = Vec::new();
    for b in raw {
        if b.is_empty() {
            continue;
        }
        if !bases.contains(&b) {
            bases.push(b.clone());
        }
        let aliased = apply_icon_aliases(&b, aliases);
        if aliased != b && !bases.contains(&aliased) {
            bases.push(aliased);
        }
    }
    bases
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::collections::HashMap;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    const PNG_FIXTURE: &[u8] = include_bytes!("../../tests/fixtures/Synthetic/live-figure.png");

    fn temp_dir(prefix: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "lq_g_{prefix}_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    /// Per-thread spy so parallel tests do not share a process-wide env log.
    fn with_magick_call_log<T>(log: &Path, f: impl FnOnce() -> T) -> T {
        super::MAGICK_CALL_LOG.with(|slot| {
            *slot.borrow_mut() = Some(log.to_path_buf());
        });
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                super::MAGICK_CALL_LOG.with(|slot| *slot.borrow_mut() = None);
            }
        }
        let _clear = Clear;
        f()
    }

    #[test]
    fn missing_source_does_not_spawn_magick() {
        let dir = temp_dir("miss");
        let log = dir.join("calls.txt");
        let fake_magick = dir.join("magick.exe");
        fs::write(&fake_magick, b"x").unwrap();
        let missing = dir.join("nope.pdf");
        let none = with_magick_call_log(&log, || {
            ensure_raster_png(&missing, Some(&fake_magick), Some(&dir.join("raster")))
        });
        assert!(none.is_none());
        assert!(!log.exists() || fs::read_to_string(&log).unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_raster_skips_magick() {
        let dir = temp_dir("hit");
        let src = dir.join("fig.pdf");
        fs::write(&src, b"%PDF-1.4 fake").unwrap();
        let raster = dir.join("raster");
        fs::create_dir_all(&raster).unwrap();
        let dest = raster_dest(&src, Some(&raster)).unwrap();
        fs::write(&dest, PNG_FIXTURE).unwrap();
        let log = dir.join("calls.txt");
        let fake_magick = dir.join("magick.exe");
        fs::write(&fake_magick, b"x").unwrap();
        let got = with_magick_call_log(&log, || {
            ensure_raster_png(&src, Some(&fake_magick), Some(&raster)).unwrap()
        });
        assert_eq!(got, dest);
        assert!(!log.exists() || fs::read_to_string(&log).unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncated_cached_raster_attempts_a_conversion() {
        let dir = temp_dir("truncated");
        let source = dir.join("fig.pdf");
        fs::write(&source, b"%PDF-1.4 fake").unwrap();
        let raster = dir.join("raster");
        fs::create_dir_all(&raster).unwrap();
        let dest = raster_dest(&source, Some(&raster)).unwrap();
        let truncated = &PNG_FIXTURE[..PNG_FIXTURE.len() - 5];
        fs::write(&dest, truncated).unwrap();
        let log = dir.join("calls.txt");
        let fake_magick = dir.join("magick.exe");
        fs::write(&fake_magick, b"invalid executable").unwrap();

        let got = with_magick_call_log(&log, || {
            ensure_raster_png(&source, Some(&fake_magick), Some(&raster))
        });
        let calls = fs::read_to_string(&log);
        let remaining = fs::read(&dest).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(got, None);
        assert_eq!(calls.unwrap(), "1\n");
        assert_eq!(remaining, truncated);
    }

    #[test]
    fn concurrent_raster_writers_replace_a_truncated_file() {
        let dir = temp_dir("raster-replace");
        let dest = dir.join("cached.png");
        fs::write(&dest, &PNG_FIXTURE[..33]).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let write = || {
            barrier.wait();
            assert!(publish_raster(&dest, PNG_FIXTURE).is_ok() || cached_raster_is_complete(&dest));
        };
        std::thread::scope(|scope| {
            scope.spawn(write);
            write();
        });
        let output = fs::read(&dest).unwrap();
        let file_count = fs::read_dir(&dir).unwrap().count();
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(output, PNG_FIXTURE);
        assert_eq!(file_count, 1);
    }

    #[test]
    fn graphic_display_width_matches_lyx_window_dpi_and_lyxscale() {
        assert_eq!(graphic_display_width_px(390, 100, true), 234);
        assert_eq!(graphic_display_width_px(390, 60, true), 140);
        assert_eq!(graphic_display_width_px(200, 100, false), 200);
        assert_eq!(graphic_display_width_px(200, 50, false), 100);
    }

    fn png_ihdr_size(path: &Path) -> Option<(u32, u32)> {
        let bytes = fs::read(path).ok()?;
        const SIG: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10];
        if bytes.len() < 24 || !bytes.starts_with(SIG) {
            return None;
        }
        if &bytes[12..16] != b"IHDR" {
            return None;
        }
        let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        Some((w, h))
    }

    #[test]
    fn png_pixel_width_reads_ihdr() {
        let dir = temp_dir("ihdr");
        let png = dir.join("tiny.png");
        let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&390u32.to_be_bytes());
        bytes.extend_from_slice(&553u32.to_be_bytes());
        bytes.extend_from_slice(&[8, 2, 0, 0, 0]);
        fs::write(&png, &bytes).unwrap();
        assert_eq!(png_pixel_width(&png), Some(390));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn raster_dest_uses_crop_recipe_not_page_recipe() {
        let dir = temp_dir("recipe");
        let src = dir.join("fig.pdf");
        fs::write(&src, b"%PDF-1.4 fake").unwrap();
        let dest = raster_dest(&src, Some(&dir.join("raster"))).unwrap();
        let name = dest.file_name().unwrap().to_string_lossy();
        assert!(
            name.ends_with("-d120-p0c.png"),
            "crop recipe in cache name: {name}"
        );
        assert!(
            !name.ends_with("-d120-p0.png"),
            "old page recipe must not be reused: {name}"
        );
        let old = dest.with_file_name(name.replace("-d120-p0c.png", "-d120-p0.png"));
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, b"old-page-png").unwrap();
        let fake_magick = dir.join("magick.exe");
        fs::write(&fake_magick, b"x").unwrap();
        let got = ensure_raster_png(&src, Some(&fake_magick), Some(&dir.join("raster")));
        assert_ne!(
            got.as_deref(),
            Some(old.as_path()),
            "must not return the old page PNG"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pdf_raster_uses_cropbox_not_full_page() {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/Synthetic/pdf_cropbox.pdf");
        assert!(src.is_file(), "missing crop-box fixture {}", src.display());
        let Some(magick) = find_magick(None) else {
            eprintln!("skip: ImageMagick not found — cannot raster crop-box fixture");
            return;
        };
        let dir = temp_dir("croppdf");
        let raster = dir.join("raster");
        fs::create_dir_all(&raster).unwrap();
        let cached = raster_dest(&src, Some(&raster)).unwrap();
        fs::write(&cached, &PNG_FIXTURE[..33]).unwrap();
        let Some(png) = ensure_raster_png(&src, Some(&magick), Some(&raster)) else {
            eprintln!("skip: Magick/Ghostscript failed to raster crop-box fixture");
            let _ = fs::remove_dir_all(&dir);
            return;
        };
        assert_eq!(png, cached);
        let Some((w, h)) = png_ihdr_size(&png) else {
            panic!("raster is not a PNG: {}", png.display());
        };
        assert_eq!(
            (w, h),
            (120, 120),
            "crop box is 72×72 pt at 120 dpi (page would be 120×240)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn svgz_becomes_svg_data_uri_and_memos() {
        let dir = temp_dir("svgz");
        let svg = "<svg xmlns='http://www.w3.org/2000/svg'></svg>";
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(svg.as_bytes()).unwrap();
        let gz = enc.finish().unwrap();
        fs::write(dir.join("foo.svgz"), gz).unwrap();
        let mut memo = HashMap::new();
        let uri = resolve_info_icon_data_uri("foo", Some(&dir), None, &[], &mut memo).unwrap();
        assert!(uri.starts_with("data:image/svg+xml;base64,"));
        let again = resolve_info_icon_data_uri("foo", Some(&dir), None, &[], &mut memo).unwrap();
        assert_eq!(uri, again);
        assert_eq!(memo.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
