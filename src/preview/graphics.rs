//! ImageMagick discovery and rasterization (DL148). Info icons (031).

mod files;
mod icons;
use files::{PendingRaster, RasterChecks, RenderAssets, publish_raster, validated_png_width};
pub(crate) use icons::{Icons, ToolbarImage};

use super::Article;
use super::insets::graphic_file_attrs;
use crate::cache::{hash_bytes, hash_file, max_cache_entries, prune_raster_dir};

use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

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
    args.push("-define".into());
    args.push("png:exclude-chunk=date,tIME".into());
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
const PNG_DATA_URI_PREFIX: &str = "data:image/png;base64,";

// The deployed extension limits stdout to 16 MiB. Reserve half for the rest of the response.
const INLINE_PREVIEW_BUDGET: usize = 8 * 1024 * 1024;
const LEGACY_ASSET_RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);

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

#[derive(Debug)]
pub(crate) enum RasterSource {
    File(PathBuf),
    Inline(String),
    Deferred(usize),
}

#[derive(Debug)]
pub(crate) struct RasterImage {
    pub source: RasterSource,
    pub pixel_width: u32,
}

impl RasterImage {
    fn inline(png: &[u8], pixel_width: u32) -> Self {
        Self {
            source: RasterSource::Inline(png_data_uri(png)),
            pixel_width,
        }
    }

    fn file(path: PathBuf, pixel_width: u32) -> Self {
        Self {
            source: RasterSource::File(path),
            pixel_width,
        }
    }
}

pub(crate) struct RasterImages {
    cache_dir: Option<PathBuf>,
    assets: Option<RenderAssets>,
    checks: RasterChecks,
    max_entries: usize,
    memo: HashMap<PathBuf, Option<RasterImage>>,
    legacy: Option<LegacyRasters>,
}

impl RasterImages {
    pub(crate) fn new(cache_dir: Option<PathBuf>, asset_dir: Option<&Path>) -> Self {
        let max_entries = max_cache_entries();
        Self {
            cache_dir: cache_dir.filter(|_| max_entries > 0),
            assets: asset_dir.map(RenderAssets::new),
            checks: RasterChecks::default(),
            max_entries,
            memo: HashMap::new(),
            legacy: None,
        }
    }

    pub(crate) fn take_checks(&mut self) -> String {
        std::mem::take(&mut self.checks).finish()
    }

    pub(crate) fn reuse_previous(&mut self, leaf: &str, validated: &str) {
        if self.max_entries > 0
            && let Some(assets) = &mut self.assets
        {
            assets.reuse_previous(leaf);
            self.checks = RasterChecks::new(validated);
        }
    }

    pub(crate) fn enable_legacy_output(&mut self, cache: &Path, document: &Path) {
        let storage = (self.max_entries > 0).then(|| {
            let document = document
                .canonicalize()
                .unwrap_or_else(|_| document.to_owned());
            LegacyDirectory {
                cache: cache.to_owned(),
                identity: hash_bytes(document.as_os_str().as_encoded_bytes()),
            }
        });
        // Even a cache-free response should own only one image per source.
        self.legacy = Some(LegacyRasters {
            storage,
            ..Default::default()
        });
    }

    pub(crate) fn get(&mut self, source: &Path, magick: Option<&Path>) -> Option<&RasterImage> {
        let result = self
            .memo
            .entry(source.to_path_buf())
            .or_insert_with(|| {
                resolve_raster(
                    source,
                    magick,
                    self.cache_dir.as_deref(),
                    self.assets.as_ref(),
                    self.max_entries,
                    self.legacy.as_mut(),
                    &mut self.checks,
                )
            })
            .as_ref()?;
        if let RasterSource::Deferred(id) = result.source
            && let Some(legacy) = &mut self.legacy
        {
            legacy.inline_size = legacy
                .inline_size
                .saturating_add(inline_size(legacy.images[id].png.len()));
        }
        Some(result)
    }

    pub(super) fn resolve(&mut self, article: &mut Article, body_start: usize) {
        if let Some(legacy) = self.legacy.take() {
            article.rasters = legacy.resolve(|| article.body_bytes(body_start));
        }
    }
}

fn resolve_raster(
    source: &Path,
    magick: Option<&Path>,
    cache_dir: Option<&Path>,
    assets: Option<&RenderAssets>,
    max_entries: usize,
    mut legacy: Option<&mut LegacyRasters>,
    checks: &mut RasterChecks,
) -> Option<RasterImage> {
    if !source.is_file() {
        return None;
    }
    let filename = (cache_dir.is_some()
        || assets.is_some()
        || legacy.as_ref().is_some_and(|r| r.storage.is_some()))
    .then(|| raster_name(source))
    .flatten();
    let asset = assets
        .zip(filename.as_deref())
        .map(|(assets, name)| assets.dir.join(name));
    if let Some(path) = &asset
        && let Some(file) = checks
            .open(path, false)
            .or_else(|| assets?.link_previous(path, checks))
    {
        return Some(RasterImage::file(path.clone(), file.width));
    }

    let cache = cache_dir
        .zip(filename.as_deref())
        .map(|(dir, name)| dir.join(name));
    let mut frame = cache.as_deref().and_then(|path| checks.open(path, false));
    if frame.is_none() {
        let magick = magick?;
        // Direct stdout into the final directory. Use the private asset if
        // caching is disabled or its directory is unavailable.
        let render = |out| magick_to_file(source, magick, out);
        if let Some(path) = cache.as_deref()
            && let Some(dir) = path.parent()
            && fs::create_dir_all(dir).is_ok()
            && let Ok(pending) = PendingRaster::create(path)
        {
            let (file, published) = pending.convert(checks, render)?;
            if published {
                prune_raster_dir(dir, max_entries);
            }
            frame = Some(file);
        } else if let Some(path) = asset.as_deref()
            && let Ok(pending) = PendingRaster::create(path)
        {
            let (file, published) = pending.convert(checks, render)?;
            if published {
                return Some(RasterImage::file(path.to_owned(), file.width));
            }
            frame = Some(file);
        }
    }

    let (png, width) = if let Some(mut file) = frame {
        if let Some(path) = asset
            && file.publish(&path).is_ok()
        {
            return Some(RasterImage::file(path, file.width));
        }
        if let Some(legacy) = legacy.as_deref_mut()
            && let Some(name) = &filename
            && let Some(path) = legacy.store_large(name, &mut file)
        {
            return Some(RasterImage::file(path, file.width));
        }
        (file.bytes().ok()?, file.width)
    } else {
        // No usable on-disk target. Cache-free callers still get inline
        // images, even when a directory is blocked by a regular file.
        let png = magick_png_bytes(source, magick)?;
        let width = validated_png_width(Cursor::new(&png), png.len() as u64)?;
        if let Some(assets) = assets {
            let asset = assets.dir.join(
                filename
                    .clone()
                    .unwrap_or_else(|| format!("{}-{RASTER_RECIPE}.png", hash_bytes(&png))),
            );
            if publish_raster(&asset, &png).is_ok() {
                return Some(RasterImage::file(asset, width));
            }
        }
        (png, width)
    };

    if let Some(legacy) = legacy {
        let id = legacy.images.len();
        // The source and recipe stay stable when ImageMagick varies PNG metadata.
        let identity = if legacy.storage.is_some() {
            filename.map_or_else(|| hash_bytes(&png), |name| hash_bytes(name.as_bytes()))
        } else {
            String::new()
        };
        legacy.images.push(LegacyRaster { identity, png });
        return Some(RasterImage {
            source: RasterSource::Deferred(id),
            pixel_width: width,
        });
    }
    Some(RasterImage::inline(&png, width))
}

fn png_data_uri(png: &[u8]) -> String {
    format!("{PNG_DATA_URI_PREFIX}{}", base64_encode(png))
}

struct LegacyDirectory {
    cache: PathBuf,
    identity: String,
}

#[derive(Default)]
struct LegacyRasters {
    storage: Option<LegacyDirectory>,
    images: Vec<LegacyRaster>,
    published: HashSet<PathBuf>,
    inline_size: usize,
}

struct LegacyRaster {
    identity: String,
    png: Vec<u8>,
}

fn inline_size(bytes: usize) -> usize {
    bytes
        .div_ceil(3)
        .saturating_mul(4)
        .saturating_add(PNG_DATA_URI_PREFIX.len())
}

impl LegacyRasters {
    // The HTML length is only known at finish. Once the PNGs alone are
    // over budget, no later markup can make an inline response possible.
    fn store_large(&mut self, name: &str, frame: &mut files::RasterFile) -> Option<PathBuf> {
        let bytes = usize::try_from(frame.len).unwrap_or(usize::MAX);
        if self.published.is_empty()
            && self.inline_size.saturating_add(inline_size(bytes)) <= INLINE_PREVIEW_BUDGET
        {
            return None;
        }
        let (dir, _lock) = self.storage.as_ref()?.open(true).ok()?;
        let path = dir.join(format!("{}.png", hash_bytes(name.as_bytes())));
        if !self.published.contains(&path) && !frame.refresh_asset(&path) {
            return None;
        }
        self.published.insert(path.clone());
        Some(path)
    }

    fn resolve(self, body_bytes: impl FnOnce() -> usize) -> Vec<String> {
        let use_files = !self.published.is_empty()
            || (!self.images.is_empty()
                && self.inline_size.saturating_add(body_bytes()) > INLINE_PREVIEW_BUDGET);
        let assets = self
            .storage
            .as_ref()
            .and_then(|storage| storage.open(use_files).ok());
        let mut referenced = self.published;
        let now = SystemTime::now();
        let attrs: Vec<_> = self
            .images
            .into_iter()
            .map(|image| {
                if use_files && let Some((dir, _lock)) = &assets {
                    let file = dir.join(format!("{}.png", image.identity));
                    if files::refresh_asset(
                        &file,
                        now,
                        Cursor::new(&image.png),
                        image.png.len() as u64,
                    ) {
                        referenced.insert(file.clone());
                        return graphic_file_attrs(&file);
                    }
                }
                // The encoder emits ASCII without HTML metacharacters. Write directly
                // into the final attribute instead of copying the entire URL twice.
                let mut attr = String::with_capacity(inline_size(image.png.len()) + 7);
                attr.push_str(" src=\"");
                attr.push_str(PNG_DATA_URI_PREFIX);
                append_base64(&mut attr, &image.png);
                attr.push('"');
                attr
            })
            .collect();
        if let Some((dir, _lock)) = assets {
            prune_legacy_assets(&dir, now, &referenced);
        }
        attrs
    }
}

impl LegacyDirectory {
    fn open(&self, create: bool) -> io::Result<(PathBuf, fs::File)> {
        if create {
            fs::create_dir_all(&self.cache)?;
        }
        let root = asset_subdir(&self.cache, "preview-assets", create)?;
        let dir = asset_subdir(&root, &self.identity, create)?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".lock"))?;
        lock.lock()?;
        Ok((dir, lock))
    }
}

fn asset_subdir(parent: &Path, name: &str, create: bool) -> io::Result<PathBuf> {
    let path = parent.join(name);
    if create {
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
    }
    if !path.is_dir() || path.canonicalize()? != parent.canonicalize()?.join(name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(path)
}

fn prune_legacy_assets(dir: &Path, now: SystemTime, referenced: &HashSet<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(hash) = name.to_str().and_then(|name| name.strip_suffix(".png")) else {
            continue;
        };
        let path = entry.path();
        if !referenced.contains(&path)
            && hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| {
                    now.duration_since(modified)
                        .is_ok_and(|age| age > LEGACY_ASSET_RETENTION)
                })
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn raster_name(source: &Path) -> Option<String> {
    let hash = hash_file(source).ok()?;
    Some(format!("{hash}-{RASTER_RECIPE}.png"))
}

fn magick_command(path: &Path, magick: &Path) -> std::process::Command {
    record_magick_spawn();
    let mut cmd = std::process::Command::new(magick);
    cmd.args(raster_magick_args(path))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    if let Some(gs_bin) = ghostscript_bin_dir(magick)
        && let Some(path_var) = prepend_path_dir(&gs_bin)
    {
        cmd.env("PATH", path_var);
    }
    cmd
}

fn magick_to_file(path: &Path, magick: &Path, out: fs::File) -> io::Result<()> {
    let status = magick_command(path, magick).stdout(out).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other("ImageMagick conversion failed"))
    }
}

fn magick_png_bytes(path: &Path, magick: Option<&Path>) -> Option<Vec<u8>> {
    if !path.is_file() {
        return None;
    }
    let output = magick_command(path, magick?).output().ok()?;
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
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    append_base64(&mut out, bytes);
    out
}

fn append_base64(out: &mut String, bytes: &[u8]) {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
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
}

#[cfg(test)]
mod tests {
    use super::files::{copy_raster, open_cached_raster, publish_from};
    use super::*;
    use crate::preview::insets::graphic_inline_attrs;
    use flate2::write::{GzEncoder, ZlibEncoder};
    use flate2::{Compression, Crc};
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    use proptest::prelude::*;
    use regex::Regex;

    fn resolve_inline(images: &mut RasterImages, html: String) -> String {
        let mut page = Article::new(html.into(), Vec::new());
        images.resolve(&mut page, 0);
        page.into()
    }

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

    proptest! {
        #![proptest_config(ProptestConfig { cases: 32, ..ProptestConfig::default() })]
        #[test]
        fn inline_output_matches_the_embedded_page_for_mixed_images(
            order in prop::collection::vec(0..6u8, 1..30),
            copies in 1..12usize,
            prefix in prop::sample::select(vec![0, 30, 65481, 65540, 70010]),
            caption in "[A-zé字\"&]{1,14}",
        ) {
            use crate::preview::{
                LiveRenderOptions, LiveRenderResult, PreviewAssetOutput, PreviewSourceOptions,
                build_live_response_with_options,
            };

            let dir = temp_dir("inline-mix");
            let cache = dir.join("cache");
            let raster = cache.join("raster");
            let layouts = dir.join("layouts");
            let images = dir.join("images");
            fs::create_dir_all(&raster).unwrap();
            fs::create_dir(&layouts).unwrap();
            fs::create_dir(&images).unwrap();
            fs::write(layouts.join("article.layout"), "Style Standard\nEnd\n").unwrap();
            fs::write(images.join("first.png"), PNG_FIXTURE).unwrap();
            let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
            gzip.write_all(b"<svg><rect/></svg>").unwrap();
            fs::write(images.join("second.svgz"), gzip.finish().unwrap()).unwrap();
            let pdf = dir.join("graph.pdf");
            fs::write(&pdf, b"cached document").unwrap();
            publish_raster(&raster.join(raster_name(&pdf).unwrap()), PNG_FIXTURE).unwrap();

            let mut paragraph = String::from("\\begin_layout Standard\n");
            for &slot in &order {
                match slot {
                    0..=2 => {
                        let name = ["first", "second", "absent"][slot as usize];
                        paragraph.push_str(&format!(
                            "\\begin_inset Info\ntype \"icon\"\narg \"{name}\"\n\\end_inset\n"
                        ));
                    }
                    3 => paragraph
                        .push_str("\\begin_inset Graphics\n\tfilename graph.pdf\n\\end_inset\n"),
                    4 => paragraph.push_str("Before data-lq-raster=\"0\" data-lq-icon=\"1\" after\n"),
                    _ => paragraph.push_str(&format!("Before {caption} after\n")),
                }
            }
            paragraph.push_str("\\end_layout\n");
            let source = format!(
                "#LyX\n\\lyxformat 643\n\\begin_document\n\\begin_header\n\\textclass article\n\\end_header\n\\begin_body\n\\begin_layout Standard\n{}\n\\end_layout\n{}\\end_body\n\\end_document\n",
                "x".repeat(prefix),
                paragraph.repeat(copies)
            );
            let file = dir.join("graphics.lyx");
            let ast = crate::parse(&source, false).unwrap();
            let options = LiveRenderOptions {
                layouts_dir: Some(layouts),
                raster_dir: Some(raster),
                ..Default::default()
            };
            let expected: LiveRenderResult = build_live_response_with_options(
                &file,
                &ast,
                &source,
                Some("hash"),
                options.clone(),
                PreviewSourceOptions::default(),
                PreviewAssetOutput::Embedded,
            )
            .unwrap();
            let actual: LiveRenderResult<Vec<crate::preview::LiveToken>, Vec<crate::preview::LiveChangeEntry>, Article> = build_live_response_with_options(
                &file,
                &ast,
                &source,
                Some("hash"),
                options,
                PreviewSourceOptions::default(),
                PreviewAssetOutput::LegacyCache(&cache),
            )
            .unwrap();
            let wanted = serde_json::to_vec_pretty(&expected.response).unwrap();
            let got = serde_json::to_vec_pretty(&actual.response).unwrap();
            prop_assert!(
                wanted == got,
                "first difference at {:?}",
                wanted.iter().zip(&got).position(|(a, b)| a != b)
            );
            prop_assert_eq!(actual.warnings, expected.warnings);
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn raster_budget_counts_every_expanded_icon_and_excludes_the_article_tag(
            copies in 1..32usize,
            len in 0..190usize,
            margin in -3..4isize,
            prefix in 0..42usize,
        ) {
            let dir = temp_dir("inline-budget");
            let opening = format!("<article{}>", " ".repeat(prefix));
            let svg = format!("data:image/svg+xml;base64,{}", "X".repeat(len));
            let buttons = r#"<img data-lq-icon="0">"#.repeat(copies);
            let expanded = format!(r#"<img src="{svg}">"#).repeat(copies);
            let image = r#"<img data-lq-raster="0">"#;
            let html = format!("{opening}{buttons}{image}");
            let mut page = Article::new(
                html.into(),
                vec![ToolbarImage {
                    key: None,
                    src: Some(svg),
                }],
            );
            let mut graphics = RasterImages::new(None, None);
            graphics.enable_legacy_output(&dir, &dir.join("book.lyx"));
            let legacy = graphics.legacy.as_mut().unwrap();
            legacy.images.push(LegacyRaster {
                identity: "graph".into(),
                png: PNG_FIXTURE.to_vec(),
            });
            let remaining = INLINE_PREVIEW_BUDGET - expanded.len() - image.len();
            legacy.inline_size = remaining.checked_add_signed(margin).unwrap();
            graphics.resolve(&mut page, opening.len());
            let actual = page.to_string();
            prop_assert!(actual.starts_with(&(opening + &expanded)));
            prop_assert!(!actual.contains("data-lq-"));
            prop_assert_eq!(actual.contains("data-filepath="), margin > 0);
            prop_assert_eq!(actual.contains(&png_data_uri(PNG_FIXTURE)), margin <= 0);
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn disabled_cache_keeps_one_inline_image_per_source_even_over_budget(
            tail in prop::collection::vec(any::<u8>(), 0..100),
            count in 1..15usize,
            over in any::<bool>(),
        ) {
            // Seed the converted image bytes so this property never has
            // to start ImageMagick. Output caching has its own directory.
            let dir = temp_dir("inline-only");
            let cache = dir.join("no-cache");
            let mut graphics = RasterImages::new(None, None);
            graphics.max_entries = 0;
            graphics.enable_legacy_output(&cache, &dir.join("chapter.lyx"));
            let bytes = [PNG_FIXTURE, &tail].concat();
            let expected = graphic_inline_attrs(&png_data_uri(&bytes));
            let legacy = graphics.legacy.as_mut().expect("standalone image table");
            legacy.images.push(LegacyRaster {
                identity: "graph".to_owned(),
                png: bytes,
            });
            if over {
                legacy.inline_size = INLINE_PREVIEW_BUDGET;
            }
            let markers = r#"<img data-lq-raster="0">"#.repeat(count);
            let mut page = Article::new(markers.into(), Vec::new());
            graphics.resolve(&mut page, 0);
            prop_assert_eq!(page.rasters.len(), 1);
            prop_assert_eq!(page.to_string(), format!("<img{expected}>").repeat(count));
            prop_assert!(!cache.exists());
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn the_first_decodable_toolbar_source_wins_across_themes(
            choices in prop::array::uniform4(0u8..5),
            fallback in any::<bool>(),
            text in "[a-z字]{1,12}",
            upper in any::<bool>(),
        ) {
            let dir = temp_dir("icon-source");
            let mut expected = None;
            for (theme, choice) in ["", "oxygen", "adwaita", "classic"]
                .into_iter()
                .zip(choices)
            {
                let folder = dir.join(theme);
                fs::create_dir_all(&folder).unwrap();
                let svg = if upper { "SVG" } else { "svg" };
                let source = format!("<{svg}><title>{theme}-{text}</title></{svg}>");
                let path = folder.join("tool.svgz");
                let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
                match choice {
                    0 => continue,
                    1 => encoder.write_all(b"not an icon").unwrap(),
                    2 => encoder.write_all(&[0xff, 0xde]).unwrap(),
                    _ => encoder.write_all(source.as_bytes()).unwrap(),
                }
                let mut bytes = encoder.finish().unwrap();
                if choice == 3 {
                    bytes.truncate(bytes.len() - 4);
                }
                if choice == 4 {
                    expected.get_or_insert_with(|| {
                        format!(
                            "data:image/svg+xml;base64,{}",
                            base64_encode(source.as_bytes())
                        )
                    });
                }
                fs::write(path, bytes).unwrap();
            }
            if fallback {
                fs::write(dir.join("classic/tool.png"), PNG_FIXTURE).unwrap();
                expected.get_or_insert_with(|| png_data_uri(PNG_FIXTURE));
            }
            let mut icons = Icons::new(Some(dir.clone()), false);
            let mut warnings = crate::preview::Warnings::default();
            let actual = icons
                .lookup("tool", None, &mut warnings)
                .source_attr
                .clone();
            fs::remove_dir_all(dir).unwrap();
            let attr = expected.map(|uri| format!(r#"src="{uri}""#));
            prop_assert_eq!(actual.as_deref(), attr.as_deref());
        }

        #[test]
        fn toolbar_saves_reuse_only_verified_bytes_after_switching_themes_and_order(
            suffix in "[a-z字]{2,8}",
            edit in 0..5usize,
            reverse in any::<bool>(),
            offer in any::<bool>(),
        ) {
            let dir = temp_dir("icon-reuse");
            let path = dir.join("tool.svgz");
            let other = dir.join("pin.svgz");
            let image = |text: &str| {
                let mut enc = GzEncoder::new(Vec::new(), Compression::none());
                enc.write_all(format!("<svg>{text}</svg>").as_bytes())
                    .unwrap();
                enc.finish().unwrap()
            };
            let original = image(&format!("a{suffix}"));
            let companion = image("unchanged");
            fs::write(&path, &original).unwrap();
            fs::write(&other, &companion).unwrap();
            let load = |known: &str, reverse| {
                let mut icons = Icons::new(Some(dir.clone()), true);
                icons.offer(known);
                let mut warnings = crate::preview::Warnings::default();
                for name in if reverse {
                    ["pin", "tool"]
                } else {
                    ["tool", "pin"]
                } {
                    icons.lookup(name, None, &mut warnings);
                }
                let mut html = String::new();
                let mut rows = icons.finish(&mut html);
                assert!(html.is_empty());
                if reverse {
                    rows.reverse();
                }
                rows
            };
            let cold = load("", false);
            let keys = if offer {
                format!("{}{}", hash_bytes(&original), hash_bytes(&companion))
            } else {
                String::new()
            };
            let revised = image(&format!("b{suffix}"));
            prop_assert_eq!(original.len(), revised.len());
            match edit {
                0 => {}
                1 => fs::write(&path, &revised).unwrap(),
                2 => fs::write(&path, &companion).unwrap(),
                3 => {
                    fs::create_dir(dir.join("oxygen")).unwrap();
                    fs::write(dir.join("oxygen/tool.svgz"), &original).unwrap();
                    fs::write(&path, &original[..original.len() - 2]).unwrap();
                }
                _ => {
                    fs::write(&path, b"not compressed").unwrap();
                    fs::write(dir.join("tool.png"), PNG_FIXTURE).unwrap();
                }
            }
            let warm = load(&keys, reverse);
            let expected = load("", reverse);
            fs::remove_dir_all(dir).unwrap();
            prop_assert_eq!(warm.len(), 2);
            prop_assert_eq!(cold[0].key.as_deref(), Some(&*hash_bytes(&original)));
            for (row, fresh) in warm.iter().zip(&expected) {
                prop_assert_eq!(&row.key, &fresh.key);
                let existing = cold
                    .iter()
                    .find(|image| image.key.is_some() && image.key == row.key);
                prop_assert_eq!(row.src.is_none(), offer && existing.is_some());
                let resolved = row
                    .src
                    .as_deref()
                    .or_else(|| existing.and_then(|image| image.src.as_deref()));
                prop_assert_eq!(resolved, fresh.src.as_deref());
            }
        }

        #[test]
        fn compact_toolbar_carries_one_image_per_file_regardless_of_aliases(
            commands in prop::collection::vec((0..4u8, any::<bool>()), 1..50),
        ) {
            let dir = temp_dir("icon-table");
            fs::write(dir.join("icon.aliases"), "dialog-toggle dialog-show\n").unwrap();
            let mut icons = Icons::new(Some(dir.clone()), true);
            let mut files = Vec::new();
            let mut expected = Vec::new();
            let mut warnings = crate::preview::Warnings::default();
            for (n, alias) in commands {
                let action = if alias { "dialog-toggle" } else { "dialog-show" };
                let name = format!("dialog-show_page{n}");
                let index = files.iter().position(|f| f == &name).unwrap_or_else(|| {
                    let svg = format!("<svg><title>button-{n}</title></svg>");
                    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
                    enc.write_all(svg.as_bytes()).unwrap();
                    fs::write(dir.join(format!("{name}.svgz")), enc.finish().unwrap()).unwrap();
                    expected.push(format!("data:image/svg+xml;base64,{}", base64_encode(svg.as_bytes())));
                    files.push(name.clone());
                    files.len() - 1
                });
                let icon = icons.lookup(&format!("{action} page{n}"), None, &mut warnings);
                prop_assert_eq!(&icon.file, &name);
                let attr = format!(r#"data-lq-icon="{index}""#);
                prop_assert_eq!(icon.source_attr.as_deref(), Some(attr.as_str()));
            }
            let mut html = String::new();
            icons.finish(&mut html);
            let _ = fs::remove_dir_all(&dir);
            prop_assert!(warnings.finish().is_empty());
            prop_assert_eq!(html, format!("<template data-lq-icons>{}</template>", expected.join("\n")));
        }

        #[test]
        fn compressed_checks_cover_content_and_recipe_and_expire_with_the_page(
            width in 1..72u32, height in 1..200u32, byte in any::<u8>(),
            bad_byte in any::<usize>(), private in any::<bool>(),
        ) {
            let dir = temp_dir("session");
            let path = dir.join("one.png");
            let other = dir.join("two.png");
            let mut png = Vec::new();
            let mut encoder = png::Encoder::new(&mut png, width, height);
            encoder.set_compression(png::Compression::NoCompression);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&vec![byte; (width * height) as usize]).unwrap();
            writer.finish().unwrap();
            fs::write(&path, &png).unwrap();
            fs::write(&other, &png).unwrap();
            let mut checks = files::RasterChecks::new("");
            let first = checks.open(&path, false).unwrap();
            prop_assert_eq!(first.width, width);
            drop(first);
            let approved = checks.finish();
            prop_assert_eq!(approved.len(), 64);
            let mut repeated = files::RasterChecks::new(&approved);
            for _ in 0..2 {
                prop_assert_eq!(repeated.open(&path, private).unwrap().width, width);
            }
            prop_assert_eq!(repeated.finish(), approved.clone());
            let mut sibling = files::RasterChecks::new(&approved);
            prop_assert_eq!(sibling.open(&other, true).unwrap().width, width);
            prop_assert_ne!(sibling.finish(), approved.clone());
            // Equal length, even the IHDR can match. Never keep a bit flip.
            let index = bad_byte % png.len();
            png[index] ^= 1;
            fs::write(&path, &png).unwrap();
            let mut damaged = files::RasterChecks::new(&approved);
            prop_assert!(damaged.open(&path, private).is_none());
            prop_assert!(damaged.finish().is_empty());
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn only_valid_requested_rasters_follow_the_displayed_revision(
            change in prop::sample::select(vec!["same", "same", "modified", "truncated", "disabled", "escape", "locked"]),
            bytes in prop::collection::vec(any::<u8>(), 1..256),
            cut in 0..PNG_FIXTURE.len(),
        ) {
            let base = temp_dir("displayed");
            let cache = base.join("cache");
            let dir = base.join("doc");
            let previous = dir.join("render-held");
            let fresh = dir.join("render-next");
            fs::create_dir_all(&previous).unwrap();
            fs::create_dir(&fresh).unwrap();
            fs::create_dir(&cache).unwrap();
            let source = base.join("shown.eps");
            fs::write(&source, &bytes).unwrap();
            let original = raster_name(&source).unwrap();
            let prior = previous.join(&original);
            let existing = if change == "truncated" { &PNG_FIXTURE[..cut] } else { PNG_FIXTURE };
            fs::write(&prior, existing).unwrap();
            fs::write(previous.join("unused.png"), PNG_FIXTURE).unwrap();
            let links = fs::hard_link(&prior, base.join("probe")).is_ok();
            if change == "modified" {
                let mut updated = bytes;
                updated[0] ^= 1;
                fs::write(&source, updated).unwrap();
            }
            let name = raster_name(&source).unwrap();
            let output = fresh.join(&name);
            let allowed = change == "same" && links;
            if change == "locked" {
                fs::write(&output, b"invalid").unwrap();
            }
            let mut next = RasterImages::new(Some(cache.clone()), Some(&fresh));
            if change == "disabled" {
                next.max_entries = 0;
                next.cache_dir = None;
            }
            let leaf = if change == "escape" { "../doc/render-held" } else { "render-held" };
            next.reuse_previous(leaf, "");
            if !allowed && change != "disabled" {
                let mut no_cache = RasterImages::new(None, Some(&fresh));
                no_cache.reuse_previous(leaf,"");
                prop_assert!(no_cache.get(&source, None).is_none());
                // The normal cache must remain usable, even after a failed link.
                fs::write(cache.join(&name), PNG_FIXTURE).unwrap();
            }
            let image = next.get(&source, None);
            prop_assert_eq!(image.is_some(), change != "disabled");
            prop_assert_eq!(fs::read(&prior).unwrap(), existing);
            prop_assert!(!fresh.join("unused.png").exists());
            fs::remove_dir_all(&previous).unwrap();
            if let Some(image) = image {
                prop_assert!(matches!(&image.source,RasterSource::File(p) if p == &output));
                prop_assert_eq!(fs::read(&output).unwrap(), PNG_FIXTURE);
                prop_assert_eq!(fs::read_dir(&fresh).unwrap().count(), 1);
            }
            fs::remove_dir_all(base).unwrap();
        }

        // Cached data is never a partial frame. A corrupt entry or failed
        // publication must leave an already materialized asset intact.
        #[test]
        fn only_complete_png_data_can_survive_cache_eviction(
            width in 1..96u32, height in 1..110u32, cut in any::<usize>(),
            byte in any::<u8>(), suffix in any::<bool>(),
            source_len in prop::sample::select(vec![0usize,1,8191,8192,65535,65536,65537,210000])
        ) {
            let dir = temp_dir("cache-prop");
            let cache = dir.join("raster");
            let assets = dir.join("assets #1");
            fs::create_dir(&cache).unwrap();
            fs::create_dir(&assets).unwrap();
            let source = dir.join("résumé %+.eps");
            let bytes = vec![byte;source_len];
            fs::write(&source,&bytes).unwrap();
            let name = format!("{}-{RASTER_RECIPE}.png",hash_bytes(&bytes));
            prop_assert_eq!(raster_name(&source),Some(name.clone()));
            let cached = cache.join(&name);
            let asset = assets.join(&name);
            let mut png = Vec::new();
            let mut encoder = png::Encoder::new(&mut png,width,height);
            encoder.set_compression(png::Compression::NoCompression);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&vec![byte; (width*height) as usize]).unwrap();
            writer.finish().unwrap();
            let corrupt = if suffix {
                let mut extra = png.clone();
                extra.push(byte);
                extra
            } else {
                png[..cut % png.len()].to_vec()
            };
            fs::write(&cached, &corrupt).unwrap();
            prop_assert!(open_cached_raster(&cached).is_none());
            let mut invalid = RasterImages::new(Some(cache.clone()),Some(&assets));
            prop_assert!(invalid.get(&source,None).is_none());
            prop_assert!(!asset.exists());
            fs::write(&asset,&corrupt).unwrap();
            publish_raster(&cached,&png).unwrap();
            let mut images = RasterImages::new(Some(cache.clone()),Some(&assets));
            let image = images.get(&source,None).unwrap();
            prop_assert_eq!(image.pixel_width,width);
            prop_assert!(matches!(&image.source,RasterSource::File(p) if p == &asset));
            prop_assert_eq!(fs::read(&asset).unwrap(),png.clone());
            prune_raster_dir(&cache,0);
            prop_assert!(!cached.exists());
            let mut next = RasterImages::new(Some(cache), Some(&assets));
            prop_assert_eq!(next.get(&source,None).unwrap().pixel_width,width);
            prop_assert_eq!(fs::read(&asset).unwrap(),png);
            prop_assert_eq!(fs::read_dir(&assets).unwrap().count(),1);
            fs::remove_dir_all(dir).unwrap();
        }

        // The converter can fail after emitting a complete first frame or
        // succeed with a truncated frame. Neither may replace a live image.
        #[test]
        fn conversion_requires_both_success_and_a_complete_frame(
            cut in 0..=PNG_FIXTURE.len(),
            complete in any::<bool>(),
            successful in any::<bool>(),
            suffix in prop::collection::vec(any::<u8>(), 0..4),
        ) {
            let dir = temp_dir("convert");
            let path = dir.join("active.png");
            let previous = b"previous";
            fs::write(&path, previous).unwrap();
            let size = if complete { PNG_FIXTURE.len() } else { cut };
            let result = PendingRaster::create(&path).unwrap().convert(&mut RasterChecks::default(), |mut file| {
                file.write_all(&PNG_FIXTURE[..size])?;
                file.write_all(&suffix)?;
                if !successful { return Err(io::Error::other("converter failed")); }
                Ok(())
            });
            if successful && size == PNG_FIXTURE.len() && suffix.is_empty() {
                let (mut image, published) = result.unwrap();
                prop_assert!(published);
                prop_assert_eq!(fs::read(&path).unwrap(), PNG_FIXTURE);
                fs::remove_file(&path).unwrap();
                // The same validated handle must remain usable after eviction.
                let asset = dir.join("copy.png");
                image.publish(&asset).unwrap();
                prop_assert_eq!(fs::read(asset).unwrap(), PNG_FIXTURE);
            } else {
                prop_assert!(result.is_none());
                prop_assert_eq!(fs::read(&path).unwrap(), previous);
            }
            prop_assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn crossing_the_inline_limit_keeps_files_visible_after_eviction(
            slack in 0..(PNG_FIXTURE.len() * 2),
            count in 2..10usize,
            copies in 1..6usize,
        ) {
            let dir = temp_dir("large-legacy");
            let raster = dir.join("raster");
            fs::create_dir(&raster).unwrap();
            let mut images = RasterImages::new(Some(raster.clone()), None);
            images.enable_legacy_output(&dir, &dir.join("document.lyx"));
            images.legacy.as_mut().unwrap().inline_size = INLINE_PREVIEW_BUDGET - slack;
            let mut html = String::new();
            for index in 0..count {
                let source = dir.join(format!("{index}.pdf"));
                fs::write(&source,index.to_string()).unwrap();
                let cached = raster.join(raster_name(&source).unwrap());
                publish_raster(&cached,PNG_FIXTURE).unwrap();
                for _ in 0..copies {
                    let result = images.get(&source,None).unwrap();
                    let attrs = match &result.source {
                        RasterSource::File(path) => graphic_file_attrs(path),
                        RasterSource::Deferred(id) => format!(r#" data-lq-raster="{id}""#),
                        RasterSource::Inline(_) => panic!("expected files"),
                    };
                    html.push_str(&format!("<img{attrs}>"));
                }
                fs::remove_file(cached).unwrap();
            }
            // At most the first distinct frame can fit in the remaining budget.
            prop_assert!(images.legacy.as_ref().unwrap().images.len() <= 1);
            let output = resolve_inline(&mut images, html);
            prop_assert!(!output.contains("data-lq-raster="));
            let pattern = Regex::new(r#"data-filepath="([^"]+)""#).unwrap();
            let paths: Vec<_> = pattern.captures_iter(&output).map(|c| PathBuf::from(&c[1])).collect();
            prop_assert_eq!(paths.len(),count * copies);
            prop_assert_eq!(paths.iter().collect::<HashSet<_>>().len(),count);
            for path in paths {
                prop_assert_eq!(fs::read(path).unwrap(),PNG_FIXTURE);
            }
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn short_asset_copies_preserve_the_last_complete_frame(cut in 0..PNG_FIXTURE.len()) {
            let dir = temp_dir("short-copy");
            let dest = dir.join("figure.png");
            publish_raster(&dest,PNG_FIXTURE).unwrap();
            let err = publish_from(&dest,|out|copy_raster(&mut Cursor::new(&PNG_FIXTURE[..cut]),PNG_FIXTURE.len() as u64,out)).unwrap_err();
            prop_assert_eq!(err.kind(),io::ErrorKind::UnexpectedEof);
            prop_assert_eq!(fs::read(dest).unwrap(),PNG_FIXTURE);
            prop_assert_eq!(fs::read_dir(&dir).unwrap().count(),1);
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn unrelated_files_survive_pruning_and_newer_sources_do_not_reuse_the_old_image(
            n in 1..10usize, keep in 0..7usize, bytes in prop::collection::vec(any::<u8>(),0..300)
        ) {
            let dir = temp_dir("prune-prop");
            let raster = dir.join("cache");
            fs::create_dir(&raster).unwrap();
            let source = dir.join("figure.pdf");
            fs::write(&source,&bytes).unwrap();
            let cached = raster.join(raster_name(&source).unwrap());
            publish_raster(&cached,PNG_FIXTURE).unwrap();
            for i in 1..n { publish_raster(&raster.join(format!("file{i}.png")),PNG_FIXTURE).unwrap(); }
            let pending = raster.join("other.png.123.tmp");
            fs::write(&pending,&bytes).unwrap();
            let mut updated = bytes.clone();
            updated.push(0);
            fs::write(&source,&updated).unwrap();
            let mut next = RasterImages::new(Some(raster.clone()),None);
            prop_assert!(next.get(&source,None).is_none());
            prune_raster_dir(&raster,keep);
            prop_assert_eq!(fs::read_dir(&raster).unwrap().count(),n.min(keep)+1);
            prop_assert_eq!(fs::read(pending).unwrap(),bytes);
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn missing_source_does_not_spawn_magick() {
        let dir = temp_dir("miss");
        let log = dir.join("calls.txt");
        let fake_magick = dir.join("magick.exe");
        fs::write(&fake_magick, b"x").unwrap();
        let missing = dir.join("nope.pdf");
        let mut cache = RasterImages::new(Some(dir.join("raster")), None);
        let none = with_magick_call_log(&log, || cache.get(&missing, Some(&fake_magick)));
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
        let dest = raster.join(raster_name(&src).unwrap());
        fs::write(&dest, PNG_FIXTURE).unwrap();
        let log = dir.join("calls.txt");
        let fake_magick = dir.join("magick.exe");
        fs::write(&fake_magick, b"x").unwrap();
        let mut cache = RasterImages::new(Some(raster), None);
        let got = with_magick_call_log(&log, || cache.get(&src, Some(&fake_magick))).unwrap();
        let expected = format!("data:image/png;base64,{}", base64_encode(PNG_FIXTURE));
        assert!(matches!(&got.source, RasterSource::Inline(uri) if *uri == expected));
        assert!(!log.exists() || fs::read_to_string(&log).unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn materialized_asset_survives_eviction_and_can_be_reused() {
        let dir = temp_dir("eviction");
        let raster = dir.join("raster");
        let assets = dir.join("assets");
        fs::create_dir(&raster).unwrap();
        fs::create_dir(&assets).unwrap();
        let source = dir.join("fig.eps");
        fs::write(&source, b"figure").unwrap();
        let name = raster_name(&source).unwrap();
        let cached = raster.join(&name);
        let asset = assets.join(name);
        fs::write(&cached, PNG_FIXTURE).unwrap();

        let mut images = RasterImages::new(Some(raster.clone()), Some(&assets));
        let image = images.get(&source, None).unwrap();
        assert!(matches!(&image.source, RasterSource::File(path) if *path == asset));
        fs::remove_file(cached).unwrap();
        assert_eq!(fs::read(&asset).unwrap(), PNG_FIXTURE);
        let mut next_render = RasterImages::new(Some(raster), Some(&assets));
        let image = next_render.get(&source, None).unwrap();
        assert!(matches!(&image.source, RasterSource::File(path) if *path == asset));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_preview_embeds_small_outputs_and_keeps_large_documents_separate() {
        let dir = temp_dir("legacy-preview");
        let cache = dir.join("cache");
        let raster_dir = cache.join("raster");
        fs::create_dir_all(&raster_dir).unwrap();
        let source = dir.join("fig.eps");
        fs::write(&source, b"figure").unwrap();
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 1024, 1024);
        encoder.set_compression(png::Compression::NoCompression);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![7; 1024 * 1024]).unwrap();
        writer.finish().unwrap();
        fs::write(raster_dir.join(raster_name(&source).unwrap()), &png).unwrap();

        let render = |name: &str, repeats: usize| {
            let document = dir.join(name);
            fs::write(&document, b"document").unwrap();
            let mut images = RasterImages::new(Some(raster_dir.clone()), None);
            images.enable_legacy_output(&cache, &document);
            let mut html = String::new();
            for _ in 0..repeats {
                let result = images.get(&source, None).unwrap();
                let RasterSource::Deferred(id) = result.source else {
                    panic!("expected deferred raster");
                };
                html.push_str(&format!(r#"<img data-lq-raster="{id}">"#));
            }
            resolve_inline(&mut images, html)
        };
        assert!(render("small.lyx", 1).contains("data:image/png;base64,"));
        assert!(!cache.join("preview-assets").exists());

        let repeats = INLINE_PREVIEW_BUDGET / png.len().div_ceil(3) / 4 + 1;
        let extract = Regex::new(r#"data-filepath="([^"]+)""#).unwrap();
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| render("first.lyx", repeats));
            let second = render("second.lyx", repeats);
            (first.join().unwrap(), second)
        });
        assert_eq!(extract.captures_iter(&first).count(), repeats);
        assert_eq!(extract.captures_iter(&second).count(), repeats);
        let first_asset = PathBuf::from(&extract.captures(&first).unwrap()[1]);
        let second_asset = PathBuf::from(&extract.captures(&second).unwrap()[1]);
        assert_ne!(first_asset.parent(), second_asset.parent());
        assert_eq!(fs::read(first_asset).unwrap(), png);
        assert_eq!(fs::read(second_asset).unwrap(), png);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_preview_reuses_the_asset_when_only_png_metadata_changes() {
        let dir = temp_dir("legacy-metadata");
        let cache = dir.join("cache");
        let raster_dir = cache.join("raster");
        fs::create_dir_all(&raster_dir).unwrap();
        let source = dir.join("figure.eps");
        let document = dir.join("document.lyx");
        fs::write(&document, "document").unwrap();
        fs::write(&source, "original figure").unwrap();
        let render = |timestamp: &str, pixels: [u8; 2]| {
            let mut png = Vec::new();
            let mut encoder = png::Encoder::new(&mut png, 2, 1);
            encoder
                .add_text_chunk("date:create".into(), timestamp.into())
                .unwrap();
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&pixels).unwrap();
            writer.finish().unwrap();
            fs::write(raster_dir.join(raster_name(&source).unwrap()), &png).unwrap();

            let mut images = RasterImages::new(Some(raster_dir.clone()), None);
            images.enable_legacy_output(&cache, &document);
            let result = images.get(&source, None).unwrap();
            let RasterSource::Deferred(id) = result.source else {
                panic!("expected deferred raster");
            };
            images.legacy.as_mut().unwrap().inline_size = INLINE_PREVIEW_BUDGET;
            let html = resolve_inline(&mut images, format!(r#"<img data-lq-raster="{id}">"#));
            let path = Regex::new(r#"data-filepath="([^"]+)""#).unwrap();
            (PathBuf::from(&path.captures(&html).unwrap()[1]), png)
        };

        let (first, first_png) = render("2026-12-11T19:00:00Z", [0, 255]);
        let (rerendered, newer_png) = render("2026-12-11T19:00:01Z", [0, 255]);
        assert_ne!(first_png, newer_png);
        assert_eq!(rerendered, first);
        assert_eq!(fs::read(&first).unwrap(), newer_png);
        let retained = || {
            fs::read_dir(first.parent().unwrap())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "png"))
                .count()
        };
        assert_eq!(retained(), 1);

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

            let stale = SystemTime::now() - LEGACY_ASSET_RETENTION - Duration::from_secs(60);
            fs::OpenOptions::new()
                .write(true)
                .open(&first)
                .unwrap()
                .set_modified(stale)
                .unwrap();
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&first)
                .unwrap();
            assert!(publish_raster(&first, &newer_png).is_err());
            let (still_held, _) = render("2026-12-11T19:00:01Z", [0, 255]);
            assert_eq!(still_held, first);
            let (changed_metadata, _) = render("2026-12-11T19:00:02Z", [0, 255]);
            assert_eq!(changed_metadata, first);
            assert_eq!(fs::read(&first).unwrap(), newer_png);
            assert_eq!(retained(), 1);
            drop(held);
            fs::OpenOptions::new()
                .write(true)
                .open(&first)
                .unwrap()
                .set_modified(SystemTime::now())
                .unwrap();
        }

        fs::write(&source, "changed figure").unwrap();
        let (changed, changed_png) = render("2026-12-11T19:00:02Z", [255, 0]);
        assert_ne!(changed, first);
        assert_eq!(fs::read(&first).unwrap(), newer_png);
        assert_eq!(fs::read(changed).unwrap(), changed_png);
        assert_eq!(retained(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_cleanup_keeps_recent_rasters_and_unrelated_files() {
        let dir = temp_dir("legacy-cleanup");
        let older = SystemTime::now() - LEGACY_ASSET_RETENTION - Duration::from_secs(60);
        let stale = dir.join(format!("{}.png", "a".repeat(64)));
        let recent = dir.join(format!("{}.png", "b".repeat(64)));
        let referenced = dir.join(format!("{}.png", "c".repeat(64)));
        let unrelated = dir.join("other.png");
        for old in [&stale, &unrelated, &referenced] {
            fs::File::create(old).unwrap().set_modified(older).unwrap();
        }
        fs::write(&recent, b"raster").unwrap();
        prune_legacy_assets(
            &dir,
            SystemTime::now(),
            &HashSet::from([referenced.clone()]),
        );
        assert!(!stale.exists());
        assert!(recent.is_file());
        assert!(unrelated.is_file());
        assert!(referenced.is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn truncated_cached_raster_attempts_a_conversion() {
        let dir = temp_dir("truncated");
        let source = dir.join("fig.pdf");
        fs::write(&source, b"%PDF-1.4 fake").unwrap();
        let raster = dir.join("raster");
        fs::create_dir_all(&raster).unwrap();
        let dest = raster.join(raster_name(&source).unwrap());
        let truncated = &PNG_FIXTURE[..PNG_FIXTURE.len() - 5];
        fs::write(&dest, truncated).unwrap();
        let log = dir.join("calls.txt");
        let fake_magick = dir.join("magick.exe");
        fs::write(&fake_magick, b"invalid executable").unwrap();

        let mut cache = RasterImages::new(Some(raster), None);
        let got = with_magick_call_log(&log, || cache.get(&source, Some(&fake_magick)));
        let calls = fs::read_to_string(&log);
        let remaining = fs::read(&dest).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(got.is_none());
        assert_eq!(calls.unwrap(), "1\n");
        assert_eq!(remaining, truncated);
    }

    #[test]
    fn idat_corruption_is_rejected_even_with_a_recomputed_crc() {
        let mut png = PNG_FIXTURE.to_vec();
        let idat = png.windows(4).position(|bytes| bytes == b"IDAT").unwrap();
        let chunk_len = u32::from_be_bytes(png[idat - 4..idat].try_into().unwrap()) as usize;
        let checksum = idat + 4 + chunk_len;
        png[checksum] ^= 1;
        assert!(validated_png_width(Cursor::new(&png), png.len() as u64).is_none());
        // Corrupt the zlib header and leave the chunk framing intact.
        png[idat + 4] ^= 0x80;
        assert!(validated_png_width(Cursor::new(&png), png.len() as u64).is_none());
        let mut crc = Crc::new();
        crc.update(&png[idat..checksum]);
        png[checksum..checksum + 4].copy_from_slice(&crc.sum().to_be_bytes());
        assert!(validated_png_width(Cursor::new(&png), png.len() as u64).is_none());
    }

    #[test]
    fn invalid_png_scanline_filter_invalidates_the_cache() {
        let dir = temp_dir("filter");
        let source = dir.join("fig.eps");
        fs::write(&source, b"figure").unwrap();
        let mut bad_raster = Vec::new();
        let mut encoder = png::Encoder::new(&mut bad_raster, 1, 1);
        encoder.set_color(png::ColorType::Grayscale);
        let mut writer = encoder.write_header().unwrap();
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        // Filter 5 is invalid. Recompression and write_chunk give both checksums valid values.
        zlib.write_all(&[5, 127]).unwrap();
        writer
            .write_chunk(png::chunk::IDAT, &zlib.finish().unwrap())
            .unwrap();
        writer.finish().unwrap();
        let cached = dir.join(raster_name(&source).unwrap());
        fs::write(&cached, bad_raster).unwrap();
        assert!(open_cached_raster(&cached).is_none());
        let mut images = RasterImages::new(Some(dir.clone()), None);
        assert!(images.get(&source, None).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_raster_writers_replace_a_truncated_file() {
        let dir = temp_dir("raster-replace");
        let dest = dir.join("cached.png");
        fs::write(&dest, &PNG_FIXTURE[..33]).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let write = || {
            barrier.wait();
            assert!(
                publish_raster(&dest, PNG_FIXTURE).is_ok() || open_cached_raster(&dest).is_some()
            );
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
        let name = raster_name(&src).unwrap();
        assert!(
            name.ends_with("-d120-p0c.png"),
            "crop recipe in cache name: {name}"
        );
        assert!(
            !name.ends_with("-d120-p0.png"),
            "old page recipe must not be reused: {name}"
        );
        let old = dir
            .join("raster")
            .join(name.replace("-d120-p0c.png", "-d120-p0.png"));
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, b"old-page-png").unwrap();
        let fake_magick = dir.join("magick.exe");
        fs::write(&fake_magick, b"x").unwrap();
        let mut cache = RasterImages::new(Some(dir.join("raster")), None);
        assert!(cache.get(&src, Some(&fake_magick)).is_none());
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
        let cached = raster.join(raster_name(&src).unwrap());
        fs::write(&cached, &PNG_FIXTURE[..33]).unwrap();
        let mut cache = RasterImages::new(Some(raster), None);
        let Some(raster) = cache.get(&src, Some(&magick)) else {
            eprintln!("skip: Magick/Ghostscript failed to raster crop-box fixture");
            let _ = fs::remove_dir_all(&dir);
            return;
        };
        assert_eq!(raster.pixel_width, 120);
        let Some((w, h)) = png_ihdr_size(&cached) else {
            panic!("raster is not a PNG: {}", cached.display());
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
        let mut icons = Icons::new(Some(dir.clone()), false);
        let mut warnings = crate::preview::Warnings::default();
        let uri = icons
            .lookup("foo", None, &mut warnings)
            .source_attr
            .clone()
            .unwrap();
        assert!(uri.starts_with("src=\"data:image/svg+xml;base64,"));
        fs::remove_file(dir.join("foo.svgz")).unwrap();
        let again = icons.lookup("foo", None, &mut warnings);
        assert_eq!(Some(&*uri), again.source_attr.as_deref());
        assert!(warnings.finish().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
