//! Offline heightfield baking and runtime-independent surface derivation.

use arcana_project::terrain::{
    validate_height_range, HeightmapImport, TerrainLayout, TerrainRecipe, TerrainShape,
    TerrainValidationError,
};
use std::io::Cursor;

mod edit;
mod visual;
pub use edit::{TerrainBake, TerrainScatterInstance, MAX_TERRAIN_EDIT_WORK};
pub use visual::{TerrainVisualBake, MAX_TERRAIN_VISUAL_BYTES};

const MAGIC: &[u8; 4] = b"ARTH";
const HEADER_BYTES: usize = 16;
const PNG_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum TerrainError {
    #[error(transparent)]
    Validation(#[from] TerrainValidationError),
    #[error("invalid terrain file header")]
    Header,
    #[error("expected {expected} terrain samples, got {actual}")]
    Samples { expected: usize, actual: usize },
    #[error("terrain payload length does not match its grid")]
    Length,
    #[error("heightmap must be a non-animated, {width} × {height}, 16-bit grayscale PNG")]
    PngFormat { width: usize, height: usize },
    #[error("heightmap exceeds the PNG input budget")]
    PngBudget,
    #[error("could not decode heightmap: {0}")]
    Png(#[from] png::DecodingError),
    #[error("missing terrain source asset {0}")]
    SourceAsset(String),
    #[error("missing project terrain source {0}")]
    SourceProjectBake(String),
    #[error("project terrain source {0} differs from the pinned bake")]
    SourceDigest(String),
    #[error("baked source terrain layout does not match the requested layout")]
    SourceLayout,
    #[error("terrain operation {index} names an undefined mask {name}")]
    MissingMask { index: usize, name: String },
    #[error("terrain operation {index} exceeds the {budget} budget")]
    EditBudget { index: usize, budget: &'static str },
    #[error("invalid terrain visual data: {0}")]
    Visual(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heightfield {
    layout: TerrainLayout,
    samples_mm: Vec<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkCoord {
    pub x: u16,
    pub z: u16,
}

/// Chunk vertices are in terrain-local space, not relative to the chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl Heightfield {
    pub fn new(layout: TerrainLayout, samples_mm: Vec<i32>) -> Result<Self, TerrainError> {
        layout.validate()?;
        let [width, height] = layout.sample_dimensions();
        if samples_mm.len() != width * height {
            return Err(TerrainError::Samples {
                expected: width * height,
                actual: samples_mm.len(),
            });
        }
        for &sample in &samples_mm {
            validate_height_range(sample, sample)?;
        }
        Ok(Self { layout, samples_mm })
    }

    pub fn layout(&self) -> TerrainLayout {
        self.layout
    }

    pub fn samples_mm(&self) -> &[i32] {
        &self.samples_mm
    }

    /// ARTH, version/x cells/z cells/chunk cells (u16), spacing (u32),
    /// then row-major signed i32 millimetres. All fields are little endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_BYTES + self.samples_mm.len() * 4);
        bytes.extend_from_slice(MAGIC);
        for field in [
            self.layout.version,
            self.layout.cells_x,
            self.layout.cells_z,
            self.layout.chunk_cells,
        ] {
            bytes.extend_from_slice(&field.to_le_bytes());
        }
        bytes.extend_from_slice(&self.layout.spacing_mm.to_le_bytes());
        for sample in &self.samples_mm {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TerrainError> {
        if bytes.len() < HEADER_BYTES || !bytes.starts_with(MAGIC) {
            return Err(TerrainError::Header);
        }
        let field = |offset| u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        let layout = TerrainLayout {
            version: field(4),
            cells_x: field(6),
            cells_z: field(8),
            chunk_cells: field(10),
            spacing_mm: u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
        };
        layout.validate()?;
        let [width, height] = layout.sample_dimensions();
        let payload = &bytes[HEADER_BYTES..];
        if payload.len() != width * height * 4 {
            return Err(TerrainError::Length);
        }
        Self::new(
            layout,
            payload
                .chunks_exact(4)
                .map(|sample| i32::from_le_bytes(sample.try_into().unwrap()))
                .collect(),
        )
    }

    pub fn bake(layout: TerrainLayout, recipe: TerrainRecipe) -> Result<Self, TerrainError> {
        layout.validate()?;
        recipe.validate()?;
        let [width, height] = layout.sample_dimensions();
        let mut samples = Vec::with_capacity(width * height);
        for z in 0..=layout.cells_z {
            for x in 0..=layout.cells_x {
                let offset = match recipe.shape {
                    TerrainShape::Flat => 0,
                    TerrainShape::Hills {
                        amplitude_mm,
                        feature_cells,
                    } => {
                        let value = value_noise(recipe.seed, x, z, feature_cells);
                        i64::from(amplitude_mm) * value / Q
                    }
                    TerrainShape::Ridges {
                        amplitude_mm,
                        feature_cells,
                    } => {
                        let value = value_noise(recipe.seed, x, z, feature_cells);
                        i64::from(amplitude_mm) * (Q - value.abs()) / Q
                    }
                };
                samples.push(recipe.base_mm + offset as i32);
            }
        }
        Self::new(layout, samples)
    }

    pub fn import_png(
        layout: TerrainLayout,
        options: HeightmapImport,
        bytes: &[u8],
    ) -> Result<Self, TerrainError> {
        layout.validate()?;
        options.validate()?;
        if bytes.len() > PNG_LIMIT {
            return Err(TerrainError::PngBudget);
        }
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_limits(png::Limits { bytes: PNG_LIMIT });
        decoder.set_ignore_text_chunk(true);
        decoder.set_ignore_iccp_chunk(true);
        let [width, height] = layout.sample_dimensions();
        let info = decoder.read_header_info()?;
        if (info.width as usize, info.height as usize) != (width, height)
            || info.color_type != png::ColorType::Grayscale
            || info.bit_depth != png::BitDepth::Sixteen
        {
            return Err(TerrainError::PngFormat { width, height });
        }
        let mut reader = decoder.read_info()?;
        if reader.info().animation_control.is_some() {
            return Err(TerrainError::PngFormat { width, height });
        }
        let mut data = vec![0; width * height * 2];
        reader.next_frame(&mut data)?;
        reader.finish()?;
        let span = i64::from(options.max_mm) - i64::from(options.min_mm);
        Self::new(
            layout,
            data.chunks_exact(2)
                .map(|sample| {
                    let value = i64::from(u16::from_be_bytes([sample[0], sample[1]]));
                    options.min_mm + ((span * value + 32767) / 65535) as i32
                })
                .collect(),
        )
    }

    pub fn chunks(&self) -> impl Iterator<Item = ChunkCoord> {
        let chunk = self.layout.chunk_cells;
        let (nx, nz) = (
            self.layout.cells_x.div_ceil(chunk),
            self.layout.cells_z.div_ceil(chunk),
        );
        (0..nz).flat_map(move |z| (0..nx).map(move |x| ChunkCoord { x, z }))
    }

    pub fn chunk_mesh(&self, coord: ChunkCoord) -> Option<ChunkMesh> {
        let chunk = self.layout.chunk_cells;
        let x0 = coord.x.checked_mul(chunk)?;
        let z0 = coord.z.checked_mul(chunk)?;
        if x0 >= self.layout.cells_x || z0 >= self.layout.cells_z {
            return None;
        }
        let x1 = (x0 + chunk).min(self.layout.cells_x);
        let z1 = (z0 + chunk).min(self.layout.cells_z);
        let stride = u32::from(x1 - x0 + 1);
        let mut positions = Vec::with_capacity(stride as usize * usize::from(z1 - z0 + 1));
        let mut normals = Vec::with_capacity(positions.capacity());
        let mut indices = Vec::with_capacity(usize::from(x1 - x0) * usize::from(z1 - z0) * 6);
        for z in z0..=z1 {
            for x in x0..=x1 {
                positions.push([self.axis(x), self.y(x, z), self.axis(z)]);
                normals.push(self.normal(x, z));
                if x < x1 && z < z1 {
                    let a = u32::from(z - z0) * stride + u32::from(x - x0);
                    let (b, c, d) = (a + 1, a + stride, a + stride + 1);
                    indices.extend_from_slice(&[a, c, b, b, c, d]);
                }
            }
        }
        Some(ChunkMesh {
            positions,
            normals,
            indices,
        })
    }

    /// Local ground height in metres on the same two triangles used by the mesh.
    /// Includes the outside border; nonfinite and out-of-footprint positions miss.
    pub fn ground_height(&self, x: f32, z: f32) -> Option<f32> {
        let (ix, u) = self.cell_at(x, self.layout.cells_x)?;
        let (iz, v) = self.cell_at(z, self.layout.cells_z)?;
        let b = self.y(ix + 1, iz);
        let c = self.y(ix, iz + 1);
        if u + v <= 1.0 {
            let a = self.y(ix, iz);
            Some(a * (1.0 - u - v) + b * u + c * v)
        } else {
            let d = self.y(ix + 1, iz + 1);
            Some(b * (1.0 - v) + c * (1.0 - u) + d * (u + v - 1.0))
        }
    }

    fn axis(&self, sample: u16) -> f32 {
        (u32::from(sample) * self.layout.spacing_mm) as f32 / 1000.0
    }

    fn cell_at(&self, point: f32, cells: u16) -> Option<(u16, f32)> {
        if !(0.0..=self.axis(cells)).contains(&point) {
            return None;
        }
        // Compare against the emitted vertex positions even when spacing in
        // metres is not exactly representable.
        let (mut lo, mut hi) = (0, cells);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if point < self.axis(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let start = self.axis(lo);
        Some((lo, (point - start) / (self.axis(hi) - start)))
    }

    fn y(&self, x: u16, z: u16) -> f32 {
        let [width, _] = self.layout.sample_dimensions();
        self.samples_mm[usize::from(z) * width + usize::from(x)] as f32 / 1000.0
    }

    fn normal(&self, x: u16, z: u16) -> [f32; 3] {
        let (l, r) = (x.saturating_sub(1), (x + 1).min(self.layout.cells_x));
        let (n, s) = (z.saturating_sub(1), (z + 1).min(self.layout.cells_z));
        let dx = (self.y(l, z) - self.y(r, z)) / (self.axis(r) - self.axis(l));
        let dz = (self.y(x, n) - self.y(x, s)) / (self.axis(s) - self.axis(n));
        let length = (dx * dx + 1.0 + dz * dz).sqrt();
        [dx / length, 1.0 / length, dz / length]
    }
}

const Q: i64 = 65536;

fn value_noise(seed: u32, x: u16, z: u16, period: u16) -> i64 {
    let hash = |x: u16, z: u16| {
        let mut bits =
            seed ^ u32::from(x).wrapping_mul(0x9e37_79b9) ^ u32::from(z).wrapping_mul(0x85eb_ca6b);
        bits = (bits ^ (bits >> 16)).wrapping_mul(0x7feb_352d);
        bits = (bits ^ (bits >> 15)).wrapping_mul(0x846c_a68b);
        i64::from((bits ^ (bits >> 16)) & 0x1ffff) - Q
    };
    let weight = |coord| {
        let t = i64::from(coord % period) * Q / i64::from(period);
        t * t * (3 * Q - 2 * t) / (Q * Q)
    };
    let lerp = |a, b, t| a + (b - a) * t / Q;
    let (u, v) = (weight(x), weight(z));
    let (x, z) = (x / period, z / period);
    lerp(
        lerp(hash(x, z), hash(x + 1, z), u),
        lerp(hash(x, z + 1), hash(x + 1, z + 1), u),
        v,
    )
}
