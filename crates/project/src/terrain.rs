//! Versioned heightfield layout and bake inputs. No renderer or decoder types.

/// A scene's immutable baked heightfield and its world-space translation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainRef {
    pub path: String,
    pub origin: [f32; 3],
}

impl TerrainRef {
    pub const KIND: &'static str = "Terrain";

    pub fn validate(&self) -> Result<(), crate::ProjectError> {
        if !valid_bake_path(&self.path) || !self.origin.iter().all(|v| v.is_finite()) {
            return Err(crate::ProjectError::Scene(
                "terrain requires a baked path under assets/terrain and a finite origin".into(),
            ));
        }
        Ok(())
    }
}

fn valid_bake_path(path: &str) -> bool {
    path.strip_prefix("assets/terrain/")
        .and_then(|name| name.strip_suffix(".arcterrain"))
        .is_some_and(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        })
}

/// Content fingerprint for an immutable source bake, independent of its name.
pub fn terrain_bake_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

use serde::{Deserialize, Serialize};

use crate::AssetId;

pub const TERRAIN_VERSION: u16 = 1;
pub const MAX_CELLS_PER_AXIS: u16 = 1024;
pub const MAX_CHUNK_CELLS: u16 = 128;
pub const MAX_SPACING_MM: u32 = 64_000;
pub const MAX_HEIGHT_MM: i32 = 10_000_000;

/// An axis-aligned regular grid in local metres, with its origin at sample (0, 0).
/// Columns increase towards +X and rows towards +Z. Heights are signed offsets along +Y.
/// A grid of `n` cells has `n + 1` samples; neighbouring chunks share the same
/// authoritative border samples. The last chunks may be smaller than `chunk_cells`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainLayout {
    pub version: u16,
    pub cells_x: u16,
    pub cells_z: u16,
    pub chunk_cells: u16,
    pub spacing_mm: u32,
}

impl TerrainLayout {
    pub fn validate(self) -> Result<(), TerrainValidationError> {
        if self.version != TERRAIN_VERSION {
            return Err(TerrainValidationError::Version(self.version));
        }
        if !(1..=MAX_CELLS_PER_AXIS).contains(&self.cells_x)
            || !(1..=MAX_CELLS_PER_AXIS).contains(&self.cells_z)
        {
            return Err(TerrainValidationError::Grid);
        }
        if !(1..=MAX_CHUNK_CELLS).contains(&self.chunk_cells) {
            return Err(TerrainValidationError::Chunk);
        }
        if !(1..=MAX_SPACING_MM).contains(&self.spacing_mm) {
            return Err(TerrainValidationError::Spacing);
        }
        Ok(())
    }

    /// Returns the row width and number of rows, including the outside border.
    pub fn sample_dimensions(self) -> [usize; 2] {
        [usize::from(self.cells_x) + 1, usize::from(self.cells_z) + 1]
    }
}

/// Generator version is independent of the baked layout version. Amplitude is
/// nonnegative; hills use ±amplitude and ridges rise from base to base + amplitude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainRecipe {
    pub version: u16,
    pub seed: u32,
    pub base_mm: i32,
    pub shape: TerrainShape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerrainShape {
    Flat,
    Hills {
        amplitude_mm: i32,
        feature_cells: u16,
    },
    Ridges {
        amplitude_mm: i32,
        feature_cells: u16,
    },
}

impl TerrainRecipe {
    pub fn validate(self) -> Result<(), TerrainValidationError> {
        if self.version != TERRAIN_VERSION {
            return Err(TerrainValidationError::Version(self.version));
        }
        let (lower, upper) = match self.shape {
            TerrainShape::Flat => (0, 0),
            TerrainShape::Hills {
                amplitude_mm,
                feature_cells,
            }
            | TerrainShape::Ridges {
                amplitude_mm,
                feature_cells,
            } => {
                if !(0..=MAX_HEIGHT_MM).contains(&amplitude_mm)
                    || !(2..=MAX_CELLS_PER_AXIS).contains(&feature_cells)
                {
                    return Err(TerrainValidationError::Recipe);
                }
                let lower = if matches!(self.shape, TerrainShape::Hills { .. }) {
                    -amplitude_mm
                } else {
                    0
                };
                (lower, amplitude_mm)
            }
        };
        validate_height_range(
            self.base_mm
                .checked_add(lower)
                .ok_or(TerrainValidationError::Height)?,
            self.base_mm
                .checked_add(upper)
                .ok_or(TerrainValidationError::Height)?,
        )
    }
}

/// Exact-size import: the first PNG row maps to Z = 0, with no flip, resample
/// or gamma correction. Black maps to `min_mm` and white to `max_mm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeightmapImport {
    pub min_mm: i32,
    pub max_mm: i32,
}

impl HeightmapImport {
    pub fn validate(self) -> Result<(), TerrainValidationError> {
        validate_height_range(self.min_mm, self.max_mm)
    }
}

pub fn validate_height_range(min: i32, max: i32) -> Result<(), TerrainValidationError> {
    if min > max || min < -MAX_HEIGHT_MM || max > MAX_HEIGHT_MM {
        return Err(TerrainValidationError::Height);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TerrainValidationError {
    #[error("unsupported terrain version {0}")]
    Version(u16),
    #[error("terrain cell counts must be in 1..={MAX_CELLS_PER_AXIS}")]
    Grid,
    #[error("terrain chunk size must be in 1..={MAX_CHUNK_CELLS} cells")]
    Chunk,
    #[error("terrain spacing must be in 1..={MAX_SPACING_MM} mm")]
    Spacing,
    #[error("terrain heights must be ordered and within ±{MAX_HEIGHT_MM} mm")]
    Height,
    #[error("terrain amplitude or feature size is out of bounds")]
    Recipe,
    #[error("terrain edit recipe has too many operations (limit {MAX_TERRAIN_OPERATIONS})")]
    Operations,
    #[error("invalid terrain edit: {0}")]
    Edit(&'static str),
}

pub const TERRAIN_EDIT_VERSION: u16 = 1;
pub const MAX_TERRAIN_OPERATIONS: usize = 256;
pub const MAX_TERRAIN_LAYERS: usize = 8;
pub const MAX_TERRAIN_WEIGHT: u16 = 1000;
pub const MAX_TERRAIN_ITERATIONS: u8 = 32;
pub const MAX_TERRAIN_SPLINE_POINTS: usize = 128;
pub const MAX_TERRAIN_STAMP_AXIS: u16 = 129;
pub const MAX_TERRAIN_EXTENT_MM: u32 = MAX_SPACING_MM * MAX_CELLS_PER_AXIS as u32;
pub const MAX_TERRAIN_SCATTER_INSTANCES: usize = 16_384;
pub const TERRAIN_BASE_LAYER: &str = "base";

/// The authoring inputs, separate from the runtime ARTH heightfield.
/// Operations consume the state produced by all earlier operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainEditRecipe {
    pub version: u16,
    pub source: TerrainSource,
    pub operations: Vec<TerrainOperation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerrainSource {
    Generated {
        recipe: TerrainRecipe,
    },
    Heightmap {
        asset: AssetId,
        options: HeightmapImport,
    },
    Baked {
        asset: AssetId,
    },
    /// Existing project-local bake, independent of the asset inventory.
    ProjectBake {
        path: String,
        sha256: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerrainFalloff {
    Constant,
    Linear,
    Smooth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainBrush {
    /// Local terrain X and Z, in millimetres from sample (0, 0).
    pub center_mm: [i32; 2],
    pub radius_mm: u32,
    pub falloff: TerrainFalloff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerrainStampBlend {
    Add,
    Subtract,
    Replace,
    Min,
    Max,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainStamp {
    /// X width and Z height of the signed, row-major raster. The brush
    /// diameter is the raster's extent along both axes; corners are clipped.
    pub dimensions: [u16; 2],
    pub samples_mm: Vec<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerrainMaskBlend {
    /// Soft intersection (product of the two weights).
    Multiply,
    Max,
    /// Left weight minus right weight, floored at zero.
    Subtract,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerrainMaskSource {
    /// Inclusive height and slope limits. Invert to select the complement.
    Height {
        min_mm: i32,
        max_mm: i32,
        invert: bool,
    },
    /// Slope is rise/run in permille, not an angle (1000 = 45°).
    Slope {
        min_permille: u32,
        max_permille: u32,
        invert: bool,
    },
    /// Blend the named mask toward `weight` within this brush (initially zero).
    Brush { brush: TerrainBrush, weight: u16 },
    /// Operate on two masks produced earlier in the recipe. Either input may
    /// also be the destination, in which case its previous value is used.
    Combine {
        left: String,
        right: String,
        blend: TerrainMaskBlend,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainHeightDelta {
    pub sample: [u16; 2],
    pub delta_mm: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainSplinePoint {
    pub position_mm: [i32; 2],
    pub height_mm: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerrainVisualTarget {
    Layer {
        name: String,
    },
    /// Also remove biomes referencing this mask.
    Mask {
        name: String,
    },
    Biome {
        name: String,
    },
    Water,
    Scatter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerrainOperation {
    Sculpt {
        brush: TerrainBrush,
        delta_mm: i32,
    },
    Smooth {
        brush: TerrainBrush,
        strength: u16,
        iterations: u8,
    },
    Flatten {
        brush: TerrainBrush,
        target_mm: i32,
        strength: u16,
    },
    Stamp {
        brush: TerrainBrush,
        stamp: TerrainStamp,
        blend: TerrainStampBlend,
        strength: u16,
    },
    /// Blend this layer toward `weight` and proportionally redistribute other
    /// layers. All weights sum to 1000, with "base" initially at full weight.
    Paint {
        brush: TerrainBrush,
        layer: String,
        weight: u16,
        mask: Option<String>,
    },
    Mask {
        name: String,
        source: TerrainMaskSource,
    },
    /// An authored water surface, independent of generated terrain height.
    Water {
        body: TerrainWaterBody,
    },
    /// A named biome region referencing an authored mask, independent of paint.
    Biome {
        name: String,
        mask: String,
    },
    /// Seeded placement at the current surface, with a minimum planar spacing
    /// between instances within this operation. A mask scales the density.
    Scatter {
        assets: Vec<AssetId>,
        seed: u32,
        spacing_mm: u32,
        density: u16,
        min_height_mm: i32,
        max_height_mm: i32,
        max_slope_permille: u32,
        mask: Option<String>,
    },
    /// Conservative thermal erosion above the specified rise between neighbours.
    Erode {
        iterations: u8,
        talus_mm: u32,
        strength: u16,
    },
    /// Grade the nearest segment of a local XZ polyline toward interpolated
    /// control heights; `radius_mm` is the half width of the graded strip.
    Spline {
        points: Vec<TerrainSplinePoint>,
        radius_mm: u32,
        falloff: TerrainFalloff,
        strength: u16,
    },
    /// Sparse signed edits in strictly increasing row-major order (Z, then X).
    SculptDelta {
        deltas: Vec<TerrainHeightDelta>,
    },
    /// Clear a visual element already present at this point in the recipe.
    ClearVisual {
        target: TerrainVisualTarget,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainWaterBody {
    /// Inclusive terrain-local XZ bounds in millimetres.
    pub min_mm: [i32; 2],
    pub max_mm: [i32; 2],
    pub level_mm: i32,
}

impl TerrainWaterBody {
    pub fn validate(self, layout: TerrainLayout) -> Result<(), TerrainValidationError> {
        layout.validate()?;
        let extent = [
            u32::from(layout.cells_x) * layout.spacing_mm,
            u32::from(layout.cells_z) * layout.spacing_mm,
        ];
        if (0..2).any(|i| {
            self.min_mm[i] < 0
                || self.max_mm[i] <= self.min_mm[i]
                || self.max_mm[i] as u32 > extent[i]
        }) {
            return Err(TerrainValidationError::Edit("water bounds"));
        }
        validate_height_range(self.level_mm, self.level_mm)
    }
}

impl TerrainEditRecipe {
    pub fn validate(&self, layout: TerrainLayout) -> Result<(), TerrainValidationError> {
        layout.validate()?;
        if self.version != TERRAIN_EDIT_VERSION {
            return Err(TerrainValidationError::Version(self.version));
        }
        if self.operations.len() > MAX_TERRAIN_OPERATIONS {
            return Err(TerrainValidationError::Operations);
        }
        match &self.source {
            TerrainSource::Generated { recipe } => recipe.validate()?,
            TerrainSource::Heightmap { asset, options } => {
                valid_asset(asset)?;
                options.validate()?;
            }
            TerrainSource::Baked { asset } => valid_asset(asset)?,
            TerrainSource::ProjectBake { path, sha256 } => {
                if !valid_bake_path(path)
                    || sha256.len() != 64
                    || !sha256
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return Err(TerrainValidationError::Edit("invalid project bake source"));
                }
            }
        }
        for operation in &self.operations {
            operation.validate(layout)?;
        }
        Ok(())
    }
}

impl TerrainOperation {
    /// Checks local shape and parameter ranges. Cross-operation dependencies
    /// and evaluation budgets are enforced by the baker.
    pub fn validate(&self, layout: TerrainLayout) -> Result<(), TerrainValidationError> {
        use TerrainOperation::*;
        match self {
            ClearVisual { target } => match target {
                TerrainVisualTarget::Layer { name } => {
                    valid_name(name)?;
                    if name == TERRAIN_BASE_LAYER {
                        return Err(TerrainValidationError::Edit(
                            "cannot remove base paint layer",
                        ));
                    }
                }
                TerrainVisualTarget::Mask { name } | TerrainVisualTarget::Biome { name } => {
                    valid_name(name)?;
                }
                TerrainVisualTarget::Water | TerrainVisualTarget::Scatter => {}
            },
            Sculpt { brush, delta_mm } => {
                brush.validate()?;
                validate_height_range(*delta_mm, *delta_mm)?;
            }
            Smooth {
                brush,
                strength,
                iterations,
            } => {
                brush.validate()?;
                valid_weight(*strength)?;
                valid_iterations(*iterations)?;
            }
            Flatten {
                brush,
                target_mm,
                strength,
            } => {
                brush.validate()?;
                validate_height_range(*target_mm, *target_mm)?;
                valid_weight(*strength)?;
            }
            Stamp {
                brush,
                stamp,
                strength,
                ..
            } => {
                brush.validate()?;
                valid_weight(*strength)?;
                let [x, z] = stamp.dimensions;
                if !(2..=MAX_TERRAIN_STAMP_AXIS).contains(&x)
                    || !(2..=MAX_TERRAIN_STAMP_AXIS).contains(&z)
                    || usize::from(x) * usize::from(z) != stamp.samples_mm.len()
                {
                    return Err(TerrainValidationError::Edit("stamp dimensions"));
                }
                for &height in &stamp.samples_mm {
                    validate_height_range(height, height)?;
                }
            }
            Paint {
                brush,
                layer,
                weight,
                mask,
            } => {
                brush.validate()?;
                valid_name(layer)?;
                valid_weight(*weight)?;
                if let Some(mask) = mask {
                    valid_name(mask)?;
                }
            }
            Mask { name, source } => {
                valid_name(name)?;
                match source {
                    TerrainMaskSource::Height { min_mm, max_mm, .. } => {
                        validate_height_range(*min_mm, *max_mm)?;
                    }
                    TerrainMaskSource::Slope {
                        min_permille,
                        max_permille,
                        ..
                    } => {
                        if min_permille > max_permille {
                            return Err(TerrainValidationError::Edit("inverted slope limits"));
                        }
                    }
                    TerrainMaskSource::Brush { brush, weight } => {
                        brush.validate()?;
                        valid_weight(*weight)?;
                    }
                    TerrainMaskSource::Combine { left, right, .. } => {
                        valid_name(left)?;
                        valid_name(right)?;
                    }
                }
            }
            Water { body } => body.validate(layout)?,
            Biome { name, mask } => {
                valid_name(name)?;
                valid_name(mask)?;
            }
            Scatter {
                assets,
                spacing_mm,
                density,
                min_height_mm,
                max_height_mm,
                mask,
                ..
            } => {
                if !(1..=MAX_TERRAIN_LAYERS).contains(&assets.len()) {
                    return Err(TerrainValidationError::Edit("scatter asset count"));
                }
                for asset in assets {
                    valid_asset(asset)?;
                }
                valid_radius(*spacing_mm)?;
                valid_weight(*density)?;
                validate_height_range(*min_height_mm, *max_height_mm)?;
                if let Some(mask) = mask {
                    valid_name(mask)?;
                }
            }
            Erode {
                iterations,
                talus_mm,
                strength,
            } => {
                valid_iterations(*iterations)?;
                valid_weight(*strength)?;
                if *talus_mm > MAX_HEIGHT_MM as u32 * 2 {
                    return Err(TerrainValidationError::Edit("erosion talus"));
                }
            }
            Spline {
                points,
                radius_mm,
                strength,
                ..
            } => {
                valid_radius(*radius_mm)?;
                valid_weight(*strength)?;
                if !(2..=MAX_TERRAIN_SPLINE_POINTS).contains(&points.len())
                    || points
                        .windows(2)
                        .any(|p| p[0].position_mm == p[1].position_mm)
                {
                    return Err(TerrainValidationError::Edit("spline control points"));
                }
                for point in points {
                    valid_position(point.position_mm)?;
                    validate_height_range(point.height_mm, point.height_mm)?;
                }
            }
            SculptDelta { deltas } => {
                let [width, height] = layout.sample_dimensions();
                if deltas.len() > width * height {
                    return Err(TerrainValidationError::Edit("too many terrain deltas"));
                }
                let mut previous = None;
                for &TerrainHeightDelta {
                    sample: [x, z],
                    delta_mm,
                } in deltas
                {
                    if x > layout.cells_x
                        || z > layout.cells_z
                        || previous.is_some_and(|coord| coord >= (z, x))
                        || delta_mm == 0
                        || delta_mm.unsigned_abs() > MAX_HEIGHT_MM as u32 * 2
                    {
                        return Err(TerrainValidationError::Edit("invalid terrain delta"));
                    }
                    previous = Some((z, x));
                }
            }
        }
        Ok(())
    }
}

impl TerrainBrush {
    pub fn validate(self) -> Result<(), TerrainValidationError> {
        valid_position(self.center_mm)?;
        valid_radius(self.radius_mm)
    }
}

fn valid_radius(radius_mm: u32) -> Result<(), TerrainValidationError> {
    if !(1..=MAX_TERRAIN_EXTENT_MM).contains(&radius_mm) {
        return Err(TerrainValidationError::Edit("radius or spacing"));
    }
    Ok(())
}

fn valid_position(position_mm: [i32; 2]) -> Result<(), TerrainValidationError> {
    if position_mm
        .iter()
        .any(|&mm| mm.unsigned_abs() > MAX_TERRAIN_EXTENT_MM)
    {
        return Err(TerrainValidationError::Edit("local position"));
    }
    Ok(())
}

fn valid_iterations(iterations: u8) -> Result<(), TerrainValidationError> {
    if !(1..=MAX_TERRAIN_ITERATIONS).contains(&iterations) {
        return Err(TerrainValidationError::Edit("iteration count"));
    }
    Ok(())
}

fn valid_weight(weight: u16) -> Result<(), TerrainValidationError> {
    if weight > MAX_TERRAIN_WEIGHT {
        return Err(TerrainValidationError::Edit("strength or weight"));
    }
    Ok(())
}

fn valid_name(name: &str) -> Result<(), TerrainValidationError> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    {
        return Err(TerrainValidationError::Edit("mask or layer name"));
    }
    Ok(())
}

fn valid_asset(asset: &AssetId) -> Result<(), TerrainValidationError> {
    if asset.0.trim().is_empty() || asset.0.len() > 128 || asset.0.chars().any(char::is_control) {
        return Err(TerrainValidationError::Edit("asset ID"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TerrainEditRecipe, TerrainLayout, TERRAIN_VERSION};

    #[test]
    fn terrain_edit_json_is_typed_versioned_and_rejects_unknown_fields() {
        let json = serde_json::json!({
            "version": 1,
            "source": {
                "kind": "generated",
                "recipe": {"version": 1, "seed": 34, "base_mm": 0, "shape": {"kind": "flat"}}
            },
            "operations": [{
                "kind": "sculpt",
                "brush": {"center_mm": [0, 0], "radius_mm": 100, "falloff": "smooth"},
                "delta_mm": -200
            }]
        });
        let layout = TerrainLayout {
            version: TERRAIN_VERSION,
            cells_x: 8,
            cells_z: 8,
            chunk_cells: 4,
            spacing_mm: 1000,
        };
        let recipe: TerrainEditRecipe = serde_json::from_value(json.clone()).unwrap();
        recipe.validate(layout).unwrap();
        assert_eq!(serde_json::to_value(recipe).unwrap(), json);
        let mut invalid = json.clone();
        invalid["operations"][0]["typo"] = serde_json::json!(false);
        assert!(serde_json::from_value::<TerrainEditRecipe>(invalid).is_err());
        let mut invalid = json;
        invalid["version"] = serde_json::json!(2);
        assert!(serde_json::from_value::<TerrainEditRecipe>(invalid)
            .unwrap()
            .validate(layout)
            .is_err());
    }
}
