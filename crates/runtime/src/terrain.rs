//! Offline baked terrain shared by the renderer and walking runtime.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use arcana_project::terrain::{TerrainRef, MAX_TERRAIN_WEIGHT, TERRAIN_BASE_LAYER};
use arcana_project::{project_file, AssetId, ProjectError};
use arcana_terrain::{Heightfield, TerrainBake, TerrainVisualBake, MAX_TERRAIN_VISUAL_BYTES};
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

#[derive(Debug, Clone, Resource)]
pub struct TerrainGround {
    visuals: TerrainVisualBake,
    origin: Vec3,
}

#[derive(Debug, Clone, Copy)]
pub struct TerrainScatterPlacement<'a> {
    pub asset: &'a AssetId,
    pub position: Vec3,
    pub yaw_radians: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct TerrainWaterSurface {
    pub center: Vec3,
    /// Width and depth of the surface along the world X and Z axes.
    pub size: Vec2,
}

pub fn water_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgba(0.09, 0.38, 0.48, 0.58),
        alpha_mode: AlphaMode::Blend,
        perceptual_roughness: 0.22,
        ..default()
    }
}

impl TerrainGround {
    pub fn from_heightfield(heightfield: Heightfield, origin: [f32; 3]) -> Self {
        Self::from_visual_bake(origin, TerrainVisualBake::from_heightfield(heightfield))
    }

    pub fn from_bake(origin: [f32; 3], bake: &TerrainBake) -> Self {
        Self::from_visual_bake(origin, bake.visual_bake())
    }

    pub fn from_visual_bake(origin: [f32; 3], visuals: TerrainVisualBake) -> Self {
        Self {
            visuals,
            origin: Vec3::from_array(origin),
        }
    }

    pub fn visuals(&self) -> &TerrainVisualBake {
        &self.visuals
    }

    /// Read only the validated project-relative bake, never the source or recipe.
    pub fn load(project_dir: &Path, reference: &TerrainRef) -> Result<Self, ProjectError> {
        reference.validate()?;
        let path = project_file(project_dir, &reference.path)?;
        if !path.metadata()?.is_file() {
            return Err(ProjectError::Scene(format!(
                "terrain {} is not a regular file",
                reference.path
            )));
        }
        let max_bytes = MAX_TERRAIN_VISUAL_BYTES as u64;
        let mut bytes = Vec::new();
        File::open(path)?
            .take(max_bytes + 1)
            .read_to_end(&mut bytes)?;
        let visuals = TerrainVisualBake::from_bytes(&bytes)
            .map_err(|error| ProjectError::Scene(format!("terrain {}: {error}", reference.path)))?;
        Ok(Self::from_visual_bake(reference.origin, visuals))
    }

    /// Mesh positions are world-space; render each chunk with an identity transform.
    pub fn render_chunks(&self) -> impl Iterator<Item = Mesh> + '_ {
        self.render_selected_chunks(self.visuals.heightfield().chunks())
            .map(|(_, mesh)| mesh)
    }

    pub fn render_selected_chunks<'a>(
        &'a self,
        chunks: impl Iterator<Item = arcana_terrain::ChunkCoord> + 'a,
    ) -> impl Iterator<Item = (arcana_terrain::ChunkCoord, Mesh)> + 'a {
        let heightfield = self.visuals.heightfield();
        let layout = heightfield.layout();
        let palette: Vec<_> = if self.visuals.has_paint() {
            self.visuals
                .paint
                .iter()
                .map(|(name, weights)| (paint_color(name), weights))
                .collect()
        } else {
            Vec::new()
        };
        chunks.filter_map(move |coord| {
            let chunk = heightfield.chunk_mesh(coord)?;
            let positions: Vec<_> = chunk
                .positions
                .into_iter()
                .map(|p| (self.origin + Vec3::from_array(p)).to_array())
                .collect();
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, chunk.normals)
            .with_inserted_indices(Indices::U32(chunk.indices));
            if !palette.is_empty() {
                let x0 = coord.x * layout.chunk_cells;
                let z0 = coord.z * layout.chunk_cells;
                let x1 = (x0 + layout.chunk_cells).min(layout.cells_x);
                let z1 = (z0 + layout.chunk_cells).min(layout.cells_z);
                let stride = layout.sample_dimensions()[0];
                let mut colors = Vec::with_capacity(mesh.count_vertices());
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        let i = usize::from(z) * stride + usize::from(x);
                        let mut rgb = Vec3::ZERO;
                        for (color, weights) in &palette {
                            let weight = weights.get(i).copied().unwrap_or(0);
                            rgb += *color * (f32::from(weight) / f32::from(MAX_TERRAIN_WEIGHT));
                        }
                        colors.push([rgb.x, rgb.y, rgb.z, 1.0]);
                    }
                }
                mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
            }
            Some((coord, mesh))
        })
    }

    pub fn material() -> StandardMaterial {
        StandardMaterial {
            base_color: Color::srgb(0.30, 0.39, 0.21),
            perceptual_roughness: 0.95,
            // Keep slopes readable even where the low sun contributes no light.
            emissive: LinearRgba::rgb(0.025, 0.035, 0.020),
            ..default()
        }
    }

    /// Mesh colors are linear and already contain the weighted layer tint.
    pub fn render_material(&self) -> StandardMaterial {
        let mut material = Self::material();
        if self.visuals.has_paint() {
            material.base_color = Color::WHITE;
        }
        material
    }

    pub fn scatter_instances(&self) -> impl Iterator<Item = TerrainScatterPlacement<'_>> + '_ {
        self.visuals.scatter.iter().map(|instance| {
            let [x, y, z] = instance.position_mm.map(|mm| mm as f32 / 1000.0);
            TerrainScatterPlacement {
                asset: &instance.asset,
                position: self.origin + Vec3::new(x, y, z),
                yaw_radians: (instance.yaw_millidegrees as f32 / 1000.0).to_radians(),
            }
        })
    }

    pub fn water_surfaces(&self) -> impl Iterator<Item = TerrainWaterSurface> + '_ {
        self.visuals.water.iter().map(|body| {
            let [x0, z0] = body.min_mm.map(|mm| mm as f32 / 1000.0);
            let [x1, z1] = body.max_mm.map(|mm| mm as f32 / 1000.0);
            TerrainWaterSurface {
                center: self.origin
                    + Vec3::new(
                        (x0 + x1) / 2.0,
                        body.level_mm as f32 / 1000.0,
                        (z0 + z1) / 2.0,
                    ),
                size: Vec2::new(x1 - x0, z1 - z0),
            }
        })
    }

    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        self.visuals
            .heightfield
            .ground_height(x - self.origin.x, z - self.origin.z)
            .map(|height| height + self.origin.y)
    }

    /// Default feet position, at the center of the baked surface.
    pub fn walking_spawn(&self) -> Vec3 {
        let field = self.visuals.heightfield();
        let layout = field.layout();
        let spacing = layout.spacing_mm as f32 / 1000.0;
        let (x, z) = (
            f32::from(layout.cells_x) * spacing * 0.5,
            f32::from(layout.cells_z) * spacing * 0.5,
        );
        self.origin + Vec3::new(x, field.ground_height(x, z).unwrap_or(0.0), z)
    }
}

fn paint_color(name: &str) -> Vec3 {
    let color = match name {
        TERRAIN_BASE_LAYER | "grass" => Color::srgb(0.30, 0.39, 0.21),
        "rock" | "stone" => Color::srgb(0.46, 0.44, 0.41),
        "sand" => Color::srgb(0.79, 0.67, 0.44),
        "snow" => Color::srgb(0.92, 0.95, 0.98),
        "dirt" | "soil" => Color::srgb(0.48, 0.31, 0.20),
        _ => {
            // Stable fallback palette for arbitrary authored layer names.
            let hash = name.bytes().fold(2_166_136_261u32, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
            });
            Color::hsl((hash % 360) as f32, 0.48, 0.51)
        }
    }
    .to_linear();
    Vec3::new(color.red, color.green, color.blue)
}
