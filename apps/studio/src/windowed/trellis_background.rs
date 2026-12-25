//! Local CPU background removal with the rembg U²-Net portable ONNX export.

use std::{
    io,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context, Result};
use image::{imageops, GrayImage, RgbImage, RgbaImage};
use ort::{session::Session, value::Tensor};
use trellis2::input::crop_masked;

const SIDE: u32 = 320;
const PIXELS: usize = SIDE as usize * SIDE as usize;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STDDEV: [f32; 3] = [0.229, 0.224, 0.225];

/// Keep supplied alpha untouched. Only a fully opaque reference needs a model.
#[cfg(test)]
pub(super) fn prepare(
    image: &Path,
    locate: impl FnOnce() -> io::Result<Option<PathBuf>>,
) -> io::Result<RgbImage> {
    let image = prepare_rgba(image, locate)?;
    frame(&image)
}

pub(super) fn frame(image: &RgbaImage) -> io::Result<RgbImage> {
    crop_masked(image).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, UNCLEAR_SUBJECT))
}

// Neither backend can register a detail crop against a whole object.
pub(super) fn whole_views(mut images: Vec<RgbaImage>) -> Vec<RgbaImage> {
    if images.len() <= 1 {
        return images;
    }
    let clipped = |image: &RgbaImage| {
        let (w, h) = image.dimensions();
        if w == 0 || h == 0 {
            return false;
        }
        let row = |y| (0..w).filter(|&x| image[(x, y)][3] >= 128).count() > w as usize / 10;
        let col = |x| (0..h).filter(|&y| image[(x, y)][3] >= 128).count() > h as usize / 10;
        (row(0) && row(h - 1)) || (col(0) && col(w - 1))
    };
    if images.iter().any(|image| !clipped(image)) {
        images.retain(|image| !clipped(image));
    }
    images
}

/// Keep the alpha mask for backends that do their own framing.
pub(super) fn prepare_rgba(
    image: &Path,
    locate: impl FnOnce() -> io::Result<Option<PathBuf>>,
) -> io::Result<RgbaImage> {
    let mut image = image::open(image)
        .with_context(|| format!("opening reference image {}", image.display()))
        .map_err(io::Error::other)?
        .into_rgba8();
    if image.pixels().all(|pixel| pixel[3] == 255) {
        let model = locate()?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "opaque references need the U²-Net background model or an image with transparent background",
            )
        })?;
        let mask = infer_mask(&image, &model).map_err(io::Error::other)?;
        let mask = imageops::resize(
            &mask,
            image.width(),
            image.height(),
            imageops::FilterType::Lanczos3,
        );
        for (pixel, alpha) in image.pixels_mut().zip(mask.pixels()) {
            pixel[3] = alpha[0];
        }
    }
    Ok(image)
}

const UNCLEAR_SUBJECT: &str =
    "automatic background removal could not separate a clear foreground and background; use a reference with a distinct subject or supply a transparent background";

fn infer_mask(image: &RgbaImage, model: &Path) -> Result<GrayImage> {
    let env = crate::hunyuan_pipeline::onnx_environment()?;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    // Do not inherit Hunyuan's acceleration settings, even when the runtime
    // has a GPU plugin registered. ONNX Runtime's default provider is CPU.
    let mut session = Session::builder(&env)
        .context("creating U²-Net CPU inference session")?
        .with_no_environment_execution_providers()
        .map_err(|err| anyhow::anyhow!("selecting local CPU background removal: {err}"))?
        .with_intra_threads(threads)
        .map_err(|err| anyhow::anyhow!("configuring U²-Net CPU inference: {err}"))?
        .commit_from_file(model)
        .with_context(|| format!("loading U²-Net background model {}", model.display()))?;

    let input = Tensor::from_array(([1, 3, SIDE as usize, SIDE as usize], tensor_pixels(image)))
        .context("creating the U²-Net image tensor")?;
    let output = session
        .run(ort::inputs![input])
        .context("running local U²-Net background removal")?;
    // The first output of the rembg export is the fused saliency map;
    // the other six outputs are auxiliary predictions.
    let primary = output.values().next().context("U²-Net returned no mask")?;
    let (shape, pixels) = primary
        .try_extract_tensor::<f32>()
        .context("reading the U²-Net foreground mask")?;
    ensure!(
        &shape[..] == [1, 1, i64::from(SIDE), i64::from(SIDE)],
        "unexpected U²-Net mask shape {shape:?}"
    );
    mask_to_alpha(pixels)
}

fn tensor_pixels(image: &RgbaImage) -> Vec<f32> {
    let image = imageops::resize(image, SIDE, SIDE, imageops::FilterType::Lanczos3);
    let max = image
        .pixels()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .max()
        .unwrap_or(0)
        .max(1);
    let mut chw = vec![0.0; 3 * PIXELS];
    for (i, pixel) in image.pixels().enumerate() {
        for c in 0..3 {
            chw[c * PIXELS + i] = (f32::from(pixel[c]) / f32::from(max) - MEAN[c]) / STDDEV[c];
        }
    }
    chw
}

fn mask_to_alpha(pixels: &[f32]) -> Result<GrayImage> {
    ensure!(pixels.len() == PIXELS, "unexpected U²-Net mask size");
    let mut low = 1.0_f32;
    let mut high = 0.0_f32;
    let mut foreground = 0;
    let mut background = 0;
    for &score in pixels {
        ensure!((0.0..=1.0).contains(&score), "invalid U²-Net mask score");
        low = low.min(score);
        high = high.max(score);
        foreground += usize::from(score > 0.8);
        background += usize::from(score < 0.2);
    }
    // Reject a nearly empty or nearly full mask before contrast normalization
    // could turn a few uncertain predictions into a seemingly valid subject.
    ensure!(
        foreground >= PIXELS / 100 && background >= PIXELS / 100,
        "{UNCLEAR_SUBJECT}"
    );
    let alpha = pixels
        .iter()
        .map(|score| (((score - low) / (high - low)) * 255.0).round() as u8)
        .collect();
    GrayImage::from_raw(SIDE, SIDE, alpha).context("invalid U²-Net mask dimensions")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, Rgba};

    #[test]
    fn detail_crops_do_not_drive_geometry_when_whole_views_exist() {
        let crop = RgbaImage::from_pixel(20, 20, Rgba([0, 0, 0, 255]));
        let mut whole = RgbaImage::new(20, 20);
        whole.put_pixel(10, 10, Rgba([0, 0, 0, 255]));
        assert_eq!(whole_views(vec![crop.clone(), whole.clone()]), [whole]);
        assert_eq!(whole_views(vec![crop.clone()]), [crop]);
    }

    #[test]
    fn supplied_alpha_skips_the_model_and_uses_the_same_crop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("masked.png");
        let image = RgbaImage::from_fn(21, 15, |x, y| {
            let alpha = match (x, y) {
                (7..=12, 6..=8) => 255,
                (6 | 13, 6..=8) => 128,
                _ => 0,
            };
            Rgba([210, 60, 20, alpha])
        });
        image.save(&path).unwrap();
        let actual = prepare(&path, || panic!("masked input must not look up a model")).unwrap();
        assert_eq!(actual, crop_masked(&image).unwrap());
    }

    #[test]
    fn empty_alpha_does_not_trigger_automatic_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.png");
        RgbaImage::new(12, 8).save(&path).unwrap();
        let err =
            prepare(&path, || panic!("explicit alpha must never be overwritten")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn opaque_image_needs_a_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opaque.png");
        RgbImage::from_pixel(12, 8, Rgb([20, 100, 200]))
            .save(&path)
            .unwrap();
        let err = prepare(&path, || Ok(None)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(err.to_string().contains("background model"));
    }

    #[test]
    fn inference_tensor_uses_chw_and_reference_normalization() {
        let tensor = tensor_pixels(&RgbaImage::from_pixel(15, 5, Rgba([150, 75, 0, 255])));
        assert_eq!(tensor.len(), 3 * PIXELS);
        let expected = [1.0, 0.5, 0.0];
        for c in 0..3 {
            assert_eq!(tensor[c * PIXELS], (expected[c] - MEAN[c]) / STDDEV[c]);
        }
    }

    #[test]
    fn uncertain_or_nearly_uniform_masks_are_rejected_before_normalization() {
        let mut mask = vec![0.15; PIXELS];
        mask[0] = 0.99;
        assert!(mask_to_alpha(&mask)
            .unwrap_err()
            .to_string()
            .contains("clear foreground"));
        mask.fill(0.99);
        mask[0] = 0.01;
        assert!(mask_to_alpha(&mask).is_err());
        mask[0] = f32::NAN;
        assert!(mask_to_alpha(&mask)
            .unwrap_err()
            .to_string()
            .contains("invalid"));
    }

    #[test]
    fn confident_mask_keeps_soft_alpha_and_resizes_to_original_shape() {
        let mut mask = vec![0.0; PIXELS];
        mask[PIXELS / 3..2 * PIXELS / 3].fill(1.0);
        mask[PIXELS / 2] = 0.5;
        let alpha = mask_to_alpha(&mask).unwrap();
        assert_eq!(alpha.as_raw()[PIXELS / 2], 128);
        let resized = imageops::resize(&alpha, 73, 45, imageops::FilterType::Lanczos3);
        assert_eq!(resized.dimensions(), (73, 45));
        assert_eq!(resized.get_pixel(36, 2)[0], 0);
        assert_eq!(resized.get_pixel(36, 20)[0], 255);
    }

    #[test]
    #[ignore = "requires a real U²-Net ONNX model, runtime, and opaque subject image"]
    fn local_onnx_smoke() {
        let model = PathBuf::from(std::env::var_os("ARCANA_TEST_U2NETP_MODEL").unwrap());
        let reference = PathBuf::from(std::env::var_os("ARCANA_TEST_U2NETP_REFERENCE").unwrap());
        assert!(image::open(&reference)
            .unwrap()
            .into_rgba8()
            .pixels()
            .all(|p| p[3] == 255));
        let cropped = prepare(&reference, || Ok(Some(model.clone()))).unwrap();
        assert!(cropped.width() > 10);
        assert_eq!(cropped.width(), cropped.height());
        assert!(cropped.pixels().any(|p| *p == Rgb([0, 0, 0])));
        assert!(cropped.pixels().any(|p| *p != Rgb([0, 0, 0])));
        let dir = tempfile::tempdir().unwrap();
        let blank = dir.path().join("blank.png");
        RgbImage::from_pixel(120, 80, Rgb([128, 128, 128]))
            .save(&blank)
            .unwrap();
        let err = prepare(&blank, || Ok(Some(model))).unwrap_err();
        assert!(err.to_string().contains("clear foreground"));
    }
}
