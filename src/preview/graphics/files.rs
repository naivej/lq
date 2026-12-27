//! Validate the exact file we publish and keep reading it across cache eviction.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

pub(super) fn validated_png_width(mut png: impl BufRead + Seek, size: u64) -> Option<u32> {
    let mut options = png::DecodeOptions::default();
    options.set_ignore_checksums(false);
    options.set_skip_ancillary_crc_failures(false);
    options.set_ignore_text_chunk(true);
    options.set_ignore_iccp_chunk(true);
    let width = {
        let mut reader = png::Decoder::new_with_options(&mut png, options)
            .read_info()
            .ok()?;
        let width = reader.info().width;
        // Decode and unfilter each row using the decoder's bounded buffers.
        while reader.next_row().ok()?.is_some() {}
        reader.finish().ok()?;
        width
    };
    (png.stream_position().ok()? == size).then_some(width)
}

/// A file in a panel's private directory survives eviction from the
/// document cache. Only link between two generations under that panel
/// root, never to the workspace or the persistent cache.
pub(super) struct RenderAssets {
    pub dir: PathBuf,
    previous: Option<PathBuf>,
}

impl RenderAssets {
    pub fn new(path: &Path) -> Self {
        Self {
            dir: path.to_owned(),
            previous: None,
        }
    }

    pub fn reuse_previous(&mut self, leaf: &str) {
        fn generation(name: &str) -> bool {
            name.strip_prefix("render-")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        }
        if generation(leaf)
            && let Some(current) = self.dir.file_name().and_then(|s| s.to_str())
            && generation(current)
            && !current.eq_ignore_ascii_case(leaf)
        {
            self.previous = Some(self.dir.with_file_name(leaf));
        }
    }

    pub fn link_previous(&self, dest: &Path, checks: &mut RasterChecks) -> Option<RasterFile> {
        let dir = self.previous.as_ref()?;
        let source = dir.join(dest.file_name()?);
        if !dir.symlink_metadata().ok()?.is_dir()
            || !self.dir.symlink_metadata().ok()?.is_dir()
            || !source.symlink_metadata().ok()?.is_file()
        {
            return None;
        }
        // The previous page might be retired while a cancelled process
        // is still running. Validate our own link after taking it.
        fs::hard_link(source, dest).ok()?;
        let raster = checks.open(dest, true);
        if raster.is_none() {
            let _ = fs::remove_file(dest);
        }
        raster
    }
}

// A line drawing can occupy only a few KiB on disk but expand into
// millions of pixels. Only a match against the last displayed page can
// skip row decoding. The on-disk cache always goes through the decoder.
#[derive(Default)]
pub(super) struct RasterChecks {
    enabled: bool,
    previous: std::collections::HashSet<String>,
    current: std::collections::BTreeSet<String>,
}

impl RasterChecks {
    // 128 SHA-256 values fit in an 8 KiB environment variable.
    const LIMIT: usize = 128;
    const MAX_BYTES: u64 = 256 * 1024;

    pub fn new(validated: &str) -> Self {
        let mut checks = Self {
            enabled: true,
            ..Self::default()
        };
        if validated.len() <= 64 * Self::LIMIT
            && validated.len().is_multiple_of(64)
            && validated.bytes().all(|b| b.is_ascii_hexdigit())
        {
            for i in (0..validated.len()).step_by(64) {
                checks.previous.insert(validated[i..i + 64].to_owned());
            }
        }
        checks
    }

    pub fn finish(self) -> String {
        self.current.into_iter().collect()
    }

    pub fn open(&mut self, path: &Path, private: bool) -> Option<RasterFile> {
        self.validate(File::open(path).ok()?, path, private)
    }

    fn validate(&mut self, mut file: File, path: &Path, private: bool) -> Option<RasterFile> {
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let len = meta.len();
        file.rewind().ok()?;
        let width = if self.enabled && self.current.len() < Self::LIMIT && len <= Self::MAX_BYTES {
            // Hash the source/recipe key and the exact bytes given to
            // the decoder. A timestamp or matching header isn't enough.
            let name = path.file_name()?.as_encoded_bytes();
            let start = name.len() + 1;
            let mut bytes = vec![0; start + len as usize];
            bytes[..name.len()].copy_from_slice(name);
            file.read_exact(&mut bytes[start..]).ok()?;
            let digest = crate::cache::hash_bytes(&bytes);
            let png = &bytes[start..];
            let width = if private && self.previous.contains(&digest) {
                super::png_pixel_width_bytes(png)?
            } else {
                validated_png_width(io::Cursor::new(png), len)?
            };
            self.current.insert(digest);
            width
        } else {
            validated_png_width(BufReader::new(&mut file), len)?
        };
        Some(RasterFile { file, len, width })
    }
}

pub(super) struct RasterFile {
    file: File,
    pub len: u64,
    pub width: u32,
}

pub(super) fn open_cached_raster(path: &Path) -> Option<RasterFile> {
    RasterChecks::default().open(path, false)
}

impl RasterFile {
    pub(super) fn publish(&mut self, dest: &Path) -> io::Result<()> {
        publish_from(dest, |out| copy_raster(&mut self.file, self.len, out))
    }

    pub(super) fn refresh_asset(&mut self, path: &Path) -> bool {
        refresh_asset(path, SystemTime::now(), &mut self.file, self.len)
    }

    pub(super) fn bytes(&mut self) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        copy_raster(&mut self.file, self.len, &mut bytes)?;
        Ok(bytes)
    }
}

pub(super) fn copy_raster(
    input: &mut (impl Read + Seek),
    len: u64,
    dest: &mut impl Write,
) -> io::Result<()> {
    input.rewind()?;
    if io::copy(&mut input.take(len), dest)? != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

pub(super) fn publish_raster(dest: &Path, png: &[u8]) -> io::Result<()> {
    publish_from(dest, |file| file.write_all(png))
}

pub(super) fn publish_from(
    dest: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let mut pending = PendingRaster::create(dest)?;
    write(&mut pending.file)?;
    drop(pending.file);
    pending.path.publish(dest)
}

struct TempPath(PathBuf);

impl TempPath {
    fn publish(mut self, dest: &Path) -> io::Result<()> {
        fs::rename(&self.0, dest)?;
        self.0.clear();
        Ok(())
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

// Create the temporary file in the destination directory for atomic rename.
pub(super) struct PendingRaster<'a> {
    file: File,
    path: TempPath,
    dest: &'a Path,
}

impl<'a> PendingRaster<'a> {
    pub(super) fn create(dest: &'a Path) -> io::Result<Self> {
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        loop {
            let index = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let temp = dest.with_extension(format!("png.{}.{index}.tmp", std::process::id()));
            match File::create_new(&temp) {
                Ok(file) => {
                    return Ok(Self {
                        file,
                        path: TempPath(temp),
                        dest,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }

    // A failed rename (e.g. a locked destination on Windows) does not
    // invalidate the new frame. We can still copy or embed its contents.
    pub(super) fn convert(
        self,
        checks: &mut RasterChecks,
        render: impl FnOnce(File) -> io::Result<()>,
    ) -> Option<(RasterFile, bool)> {
        render(self.file.try_clone().ok()?).ok()?;
        let image = checks.validate(self.file, self.dest, false)?;
        let published = self.path.publish(self.dest).is_ok();
        Some((image, published))
    }
}

// Legacy clients keep using the document's assets across renders. Keep
// existing readers and modification times in sync even if Windows prevents
// replacing a file with a newer encoding of the same source and recipe.
pub(super) fn refresh_asset(
    path: &Path,
    now: SystemTime,
    mut input: impl Read + Seek,
    len: u64,
) -> bool {
    if matches_asset(path, &mut input, len).unwrap_or(false) {
        if let Ok(existing) = fs::OpenOptions::new().write(true).open(path) {
            let _ = existing.set_modified(now);
        }
        return true;
    }
    publish_from(path, |file| copy_raster(&mut input, len, file)).is_ok()
        || open_cached_raster(path).is_some()
}

fn matches_asset(path: &Path, input: &mut (impl Read + Seek), mut len: u64) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != len {
        return Ok(false);
    }
    input.rewind()?;
    let mut expected = [0; 16 * 1024];
    let mut existing = [0; 16 * 1024];
    while len > 0 {
        let size = len.min(existing.len() as u64) as usize;
        input.read_exact(&mut expected[..size])?;
        file.read_exact(&mut existing[..size])?;
        if expected[..size] != existing[..size] {
            return Ok(false);
        }
        len -= size as u64;
    }
    Ok(true)
}
