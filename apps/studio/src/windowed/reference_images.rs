//! Immutable, bounded snapshots of reference images for a single Mage invocation.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};

pub(super) const MAX_IMAGES: usize = 4;
const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
// Match Mage's interactive limit of ~5 MB after base64 encoding.
const MAX_PNG_BYTES: usize = 3_750_000;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 8 * 1024 * 1024;
const MAX_DECODE_ALLOC: u64 = 96 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct ReferenceImage {
    pub(super) name: String,
    png: Arc<[u8]>,
}

impl fmt::Debug for ReferenceImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReferenceImage")
            .field("name", &self.name)
            .field("png_bytes", &self.png.len())
            .finish()
    }
}

impl ReferenceImage {
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy())
            .ok_or_else(|| "Select an image file, not a directory.".to_owned())?
            .chars()
            .map(|c| if c.is_control() { '�' } else { c })
            .collect::<String>();
        let source = read_source(path).map_err(|error| format!("{name}: {error}"))?;
        let png = normalize_image(&source).map_err(|error| format!("{name}: {error}"))?;
        Ok(Self {
            name,
            png: png.into(),
        })
    }

    /// Materialize this snapshot in the invocation's private temporary directory.
    pub(super) fn write_to(&self, directory: &Path, index: usize) -> Result<PathBuf, String> {
        let path = directory.join(format!("reference-{index}.png"));
        let write = || -> io::Result<()> {
            let mut temp = tempfile::NamedTempFile::new_in(directory)?;
            temp.write_all(&self.png)?;
            temp.persist_noclobber(&path)?;
            Ok(())
        };
        write().map_err(|error| format!("Could not stage {}: {error}", self.name))?;
        Ok(path)
    }
}

fn read_source(path: &Path) -> io::Result<Vec<u8>> {
    // Reject special files before opening them (in particular a FIFO with no writer).
    check_source(&fs::metadata(path)?)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A regular file can be replaced by a FIFO after the path check.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    check_source(&metadata)?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(source_too_large());
    }
    Ok(bytes)
}

fn check_source(metadata: &fs::Metadata) -> io::Result<()> {
    if !metadata.is_file() {
        return Err(io::Error::other("Select a regular image file."));
    }
    if metadata.len() > MAX_SOURCE_BYTES as u64 {
        return Err(source_too_large());
    }
    Ok(())
}

fn source_too_large() -> io::Error {
    io::Error::other("Image file exceeds the 16 MiB limit.")
}

pub(super) fn load_pixels(path: &Path) -> Result<DynamicImage, String> {
    decode(&read_source(path).map_err(|error| error.to_string())?)
}

fn decode(source: &[u8]) -> Result<DynamicImage, String> {
    let format = image::guess_format(source).map_err(|_| unsupported_format())?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(unsupported_format());
    }

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = ImageReader::with_format(Cursor::new(source), format);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(dimensions_error());
    }
    // `into_decoder` applies codec limits but doesn't reserve the output buffer.
    limits
        .reserve(decoder.total_bytes())
        .map_err(decode_error)?;
    decoder.set_limits(limits).map_err(decode_error)?;
    let orientation = decoder.orientation().map_err(decode_error)?;
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    decoded.apply_orientation(orientation);
    Ok(decoded)
}

fn normalize_image(source: &[u8]) -> Result<Vec<u8>, String> {
    let decoded = decode(source)?;
    // A new static PNG strips source metadata and trailing bytes. Convert to
    // eight bits per channel for consistent support in Mage's image providers.
    let (width, height) = (decoded.width(), decoded.height());
    let (pixels, color) = if decoded.color().has_alpha() {
        (
            decoded.into_rgba8().into_raw(),
            image::ExtendedColorType::Rgba8,
        )
    } else {
        (
            decoded.into_rgb8().into_raw(),
            image::ExtendedColorType::Rgb8,
        )
    };
    let mut png = BoundedPng(Vec::new());
    PngEncoder::new_with_quality(&mut png, CompressionType::Default, FilterType::Adaptive)
        .write_image(&pixels, width, height, color)
        .map_err(|error| format!("Could not normalize image: {error}"))?;
    Ok(png.0)
}

fn unsupported_format() -> String {
    "Select a PNG, JPEG, or WebP image.".to_owned()
}

fn dimensions_error() -> String {
    format!("Image exceeds the decode limits ({MAX_SIDE} pixels per side, 8 Mi pixels total).")
}

fn decode_error(error: image::ImageError) -> String {
    match error {
        image::ImageError::Limits(_) => dimensions_error(),
        _ => format!("Could not decode image: {error}"),
    }
}

struct BoundedPng(Vec<u8>);

impl Write for BoundedPng {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_PNG_BYTES - self.0.len() {
            return Err(io::Error::other(
                "Normalized PNG exceeds the 3.75 MB limit.",
            ));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Call from a worker after the window has started. On macOS the worker waits
/// while rfd presents the native panel on the AppKit thread.
pub(super) fn pick_files() -> Result<Vec<PathBuf>, String> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        // rfd reports both a dismissed dialog and a backend failure as `None`.
        Ok(rfd::FileDialog::new()
            .set_title("Attach reference images")
            .add_filter("Reference images", &["png", "jpg", "jpeg", "webp"])
            .pick_files()
            .unwrap_or_default())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        Err("No native reference image picker is available for this platform.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::fs::File;

    fn encoded_image(format: ImageFormat) -> Vec<u8> {
        let image = RgbImage::from_pixel(3, 2, Rgb([50, 100, 150]));
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut bytes, format)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn loads_supported_formats_by_content_and_stages_owned_png() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("reference.not-a-known-extension");
        for (index, format) in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP]
            .into_iter()
            .enumerate()
        {
            let mut bytes = encoded_image(format);
            bytes.extend_from_slice(b"untrusted trailing content");
            fs::write(&source, bytes).unwrap();
            let reference = ReferenceImage::load(&source).unwrap();
            let cloned = reference.clone();
            assert_eq!(cloned.name, "reference.not-a-known-extension");
            assert!(Arc::ptr_eq(&reference.png, &cloned.png));
            fs::remove_file(&source).unwrap();
            drop(reference);

            let staged = cloned.write_to(dir.path(), index).unwrap();
            assert_eq!(staged, dir.path().join(format!("reference-{index}.png")));
            let png = fs::read(&staged).unwrap();
            assert_eq!(image::guess_format(&png).unwrap(), ImageFormat::Png);
            assert_eq!(image::load_from_memory(&png).unwrap().width(), 3);
            assert!(!png.ends_with(b"untrusted trailing content"));
            assert!(cloned.write_to(dir.path(), index).is_err());
            assert_eq!(fs::read(&staged).unwrap(), png);
        }
    }

    #[test]
    fn rejects_non_images_corrupt_images_and_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("reference.png");
        fs::write(&source, b"not an image").unwrap();
        assert!(ReferenceImage::load(&source).unwrap_err().contains("PNG"));
        let bytes = encoded_image(ImageFormat::Png);
        fs::write(&source, &bytes[..bytes.len() / 2]).unwrap();
        assert!(ReferenceImage::load(&source)
            .unwrap_err()
            .contains("Could not decode"));

        File::create(&source)
            .unwrap()
            .set_len(MAX_SOURCE_BYTES as u64 + 1)
            .unwrap();
        assert!(ReferenceImage::load(&source)
            .unwrap_err()
            .contains("16 MiB"));
        assert!(ReferenceImage::load(dir.path())
            .unwrap_err()
            .contains("regular"));
    }

    #[test]
    fn rejects_dimensions_before_decoding_pixel_data() {
        for (width, height) in [(MAX_SIDE + 1, 1), (MAX_SIDE, MAX_SIDE)] {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, width, height);
            encoder.validate_sequence(false);
            let mut writer = encoder.write_header().unwrap();
            // The decoder can inspect dimensions without allocating pixels; the
            // tiny IDAT would not contain enough data to decode the image.
            writer.write_chunk(png::chunk::IDAT, b"too short").unwrap();
            writer.finish().unwrap();
            assert!(normalize_image(&bytes)
                .unwrap_err()
                .contains("decode limits"));
        }
    }

    #[test]
    fn png_writer_rejects_output_past_the_bound() {
        let mut writer = BoundedPng(vec![0; MAX_PNG_BYTES - 1]);
        writer.write_all(b"x").unwrap();
        assert!(writer
            .write_all(b"y")
            .unwrap_err()
            .to_string()
            .contains("3.75 MB"));
        assert_eq!(writer.0.len(), MAX_PNG_BYTES);
    }
}
