use serde::{Deserialize, Serialize};

use crate::{invalid, ContentError, ContentFormat, ValidatedAsset, CONTENT_VERSION};

/// Deterministic seamless square-tile material. Tint and all scalar inputs
/// are linear. `tiles` is the number of tiles along either texture edge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PbrTextureRecipe {
    pub version: u32,
    pub size: u32,
    pub tiles: u16,
    pub seed: u32,
    pub tint: [f32; 3],
    pub relief: f32,
    pub metallic: f32,
    pub roughness: f32,
}

impl Default for PbrTextureRecipe {
    fn default() -> Self {
        Self {
            version: CONTENT_VERSION,
            size: 256,
            tiles: 4,
            seed: 0,
            tint: [0.42, 0.31, 0.19],
            relief: 0.35,
            metallic: 0.0,
            roughness: 0.65,
        }
    }
}

impl PbrTextureRecipe {
    pub fn validate(&self) -> Result<(), ContentError> {
        let t = u32::from(self.tiles);
        if self.version != CONTENT_VERSION
            || !(32..=1024).contains(&self.size)
            || !self.size.is_power_of_two()
            || !(1..=32).contains(&t)
            || self.size / t < 8
            || self.size % t != 0
        {
            return Err(invalid(
                "PBR texture layout",
                "expected version 1, power-of-two size 32-1024 and 1-32 tiles that evenly divide size with at least 8 pixels per tile",
            ));
        }
        if self
            .tint
            .into_iter()
            .chain([self.relief, self.metallic, self.roughness])
            .any(|value| !(0.0..=1.0).contains(&value))
        {
            return Err(invalid(
                "PBR texture factors",
                "expected finite values in 0..=1",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PbrTextureSet {
    /// RGB, sRGB transfer function.
    pub base_color: ValidatedAsset,
    /// RGB tangent-space normal; linear, +Y (glTF convention).
    pub normal: ValidatedAsset,
    pub roughness: ValidatedAsset,
    pub metallic: ValidatedAsset,
    pub ambient_occlusion: ValidatedAsset,
    /// glTF-ready RGB map: occlusion (R), roughness (G), metallic (B).
    pub metallic_roughness: ValidatedAsset,
}

pub fn generate_pbr_textures(recipe: &PbrTextureRecipe) -> Result<PbrTextureSet, ContentError> {
    recipe.validate()?;
    let size = recipe.size;
    let count = (size * size) as usize;
    let mut color = Vec::with_capacity(count * 3);
    let mut normal = Vec::with_capacity(count * 3);
    let mut roughness = Vec::with_capacity(count);
    let mut metallic = Vec::with_capacity(count);
    let mut ambient_occlusion = Vec::with_capacity(count);
    let mut packed = Vec::with_capacity(count * 3);
    let tile_edge = size / u32::from(recipe.tiles);
    let bevel_width = (tile_edge / 12).max(1) as f32;
    let height_at = |x: u32, y: u32| {
        let z = |value: u32| {
            let local = value % tile_edge;
            local.min(tile_edge - 1 - local)
        };
        let t = ((z(x).min(z(y)) as f32 + 0.5) / bevel_width).min(1.0);
        t * t * (3.0 - 2.0 * t)
    };
    for y in 0..size {
        for x in 0..size {
            let face = height_at(x, y);
            let mut tile = u32::from(recipe.tiles) * (y / tile_edge) + x / tile_edge;
            // Fixed integer mixing for reproducible per-tile tone variation.
            tile ^= recipe.seed;
            tile ^= tile >> 16;
            tile = tile.wrapping_mul(0x7feb_352d);
            tile ^= tile >> 15;
            tile = tile.wrapping_mul(0x846c_a68b);
            tile ^= tile >> 16;
            let tone = 1.0 + (f32::from((tile & 255) as u8) * (0.18 / 255.0) - 0.09) * face;
            let shade = (1.0 - recipe.relief * (1.0 - face) * 0.55) * tone;
            color.extend(recipe.tint.map(|channel| srgb(channel * shade)));
            let dx = recipe.relief
                * (height_at((x + 1) % size, y) - height_at((x + size - 1) % size, y));
            let dy = recipe.relief
                * (height_at(x, (y + 1) % size) - height_at(x, (y + size - 1) % size));
            let normalize = (1.0 + dx * dx + dy * dy).sqrt().recip();
            normal.extend([-dx, dy, 1.0].map(|axis| byte(axis * normalize * 0.5 + 0.5)));
            let r =
                byte(recipe.roughness + (1.0 - recipe.roughness) * recipe.relief * (1.0 - face));
            let m = byte(recipe.metallic);
            let ao = byte(1.0 - recipe.relief * (1.0 - face) * 0.8);
            roughness.push(r);
            metallic.push(m);
            ambient_occlusion.push(ao);
            packed.extend([ao, r, m]);
        }
    }
    Ok(PbrTextureSet {
        base_color: encode_png(size, png::ColorType::Rgb, &color, true)?,
        normal: encode_png(size, png::ColorType::Rgb, &normal, false)?,
        roughness: encode_png(size, png::ColorType::Grayscale, &roughness, false)?,
        metallic: encode_png(size, png::ColorType::Grayscale, &metallic, false)?,
        ambient_occlusion: encode_png(size, png::ColorType::Grayscale, &ambient_occlusion, false)?,
        metallic_roughness: encode_png(size, png::ColorType::Rgb, &packed, false)?,
    })
}

fn encode_png(
    size: u32,
    color: png::ColorType,
    pixels: &[u8],
    srgb: bool,
) -> Result<ValidatedAsset, ContentError> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, size, size);
    encoder.set_color(color);
    if srgb {
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    }
    let err = |e: png::EncodingError| invalid("PBR texture PNG", e.to_string());
    let mut writer = encoder.write_header().map_err(err)?;
    writer.write_image_data(pixels).map_err(err)?;
    writer.finish().map_err(err)?;
    ValidatedAsset::from_bytes(ContentFormat::Png, data)
}

fn byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn srgb(linear: f32) -> u8 {
    byte(if linear <= 0.003_130_8 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    })
}
