//! Validate the exact file we publish and keep reading it across cache eviction.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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

pub(super) struct RasterFile {
    file: File,
    pub len: u64,
    pub width: u32,
}

pub(super) fn open_cached_raster(path: &Path) -> Option<RasterFile> {
    RasterFile::validate(File::open(path).ok()?)
}

impl RasterFile {
    fn validate(mut file: File) -> Option<Self> {
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let len = meta.len();
        file.rewind().ok()?;
        let width = validated_png_width(BufReader::new(&mut file), len)?;
        Some(Self { file, len, width })
    }

    pub(super) fn publish(&mut self, dest: &Path) -> io::Result<()> {
        publish_from(dest, |out| copy_raster(&mut self.file, self.len, out))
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
        render: impl FnOnce(File) -> io::Result<()>,
    ) -> Option<(RasterFile, bool)> {
        render(self.file.try_clone().ok()?).ok()?;
        let image = RasterFile::validate(self.file)?;
        let published = self.path.publish(self.dest).is_ok();
        Some((image, published))
    }
}
