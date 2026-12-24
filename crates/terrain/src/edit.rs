use std::collections::BTreeMap;

use arcana_project::{
    terrain::{
        terrain_bake_sha256, TerrainBrush, TerrainEditRecipe, TerrainFalloff, TerrainHeightDelta,
        TerrainLayout, TerrainMaskBlend, TerrainMaskSource, TerrainOperation, TerrainSource,
        TerrainSplinePoint, TerrainStamp, TerrainStampBlend, TerrainWaterBody, MAX_HEIGHT_MM,
        MAX_TERRAIN_LAYERS, MAX_TERRAIN_SCATTER_INSTANCES, MAX_TERRAIN_WEIGHT, TERRAIN_BASE_LAYER,
    },
    AssetId,
};

use crate::{visual::MAX_REGIONS, ChunkCoord, Heightfield, TerrainError, TerrainVisualBake};

/// Combined upper bound on sample visits (or scatter candidates) per bake.
pub const MAX_TERRAIN_EDIT_WORK: usize = 48_000_000;
const FULL: i64 = MAX_TERRAIN_WEIGHT as i64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainScatterInstance {
    pub asset: AssetId,
    /// Terrain-local X/Y/Z in millimetres. Y is grounded to the final surface.
    pub position_mm: [i32; 3],
    pub yaw_millidegrees: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainBake {
    pub source: Heightfield,
    pub heightfield: Heightfield,
    /// Named masks in row-major sample order (weights in `0..=1000`).
    pub masks: BTreeMap<String, Vec<u16>>,
    /// Named material weights in row-major sample order, including `base`.
    pub paint: BTreeMap<String, Vec<u16>>,
    pub scatter: Vec<TerrainScatterInstance>,
    pub water: Vec<TerrainWaterBody>,
    /// Biome region names mapped to named masks.
    pub biomes: BTreeMap<String, String>,
}

impl TerrainBake {
    /// Asset bytes are needed only for imported PNG or previously baked terrain
    /// sources; scatter asset IDs remain references in the result.
    pub fn bake<'a>(
        layout: TerrainLayout,
        recipe: &TerrainEditRecipe,
        resolve_asset: impl FnMut(&AssetId) -> Option<&'a [u8]>,
    ) -> Result<Self, TerrainError> {
        Self::bake_with(layout, recipe, resolve_asset, |_| None)
    }

    /// Resolve library assets and project-local immutable bakes separately.
    pub fn bake_with<'a>(
        layout: TerrainLayout,
        recipe: &TerrainEditRecipe,
        mut resolve_asset: impl FnMut(&AssetId) -> Option<&'a [u8]>,
        resolve_project_bake: impl FnOnce(&str) -> Option<&'a [u8]>,
    ) -> Result<Self, TerrainError> {
        recipe.validate(layout)?;
        let mut bytes = |asset: &AssetId| {
            resolve_asset(asset).ok_or_else(|| TerrainError::SourceAsset(asset.0.clone()))
        };
        let visual = match &recipe.source {
            TerrainSource::Generated { recipe } => {
                TerrainVisualBake::from_heightfield(Heightfield::bake(layout, *recipe)?)
            }
            TerrainSource::Heightmap { asset, options } => TerrainVisualBake::from_heightfield(
                Heightfield::import_png(layout, *options, bytes(asset)?)?,
            ),
            TerrainSource::Baked { asset } => TerrainVisualBake::from_bytes(bytes(asset)?)?,
            TerrainSource::ProjectBake { path, sha256 } => {
                let bytes = resolve_project_bake(path)
                    .ok_or_else(|| TerrainError::SourceProjectBake(path.clone()))?;
                if terrain_bake_sha256(bytes) != *sha256 {
                    return Err(TerrainError::SourceDigest(path.clone()));
                }
                TerrainVisualBake::from_bytes(bytes)?
            }
        };
        if visual.heightfield.layout() != layout {
            return Err(TerrainError::SourceLayout);
        }
        let mut bake = Self {
            source: visual.heightfield.clone(),
            heightfield: visual.heightfield,
            masks: visual.masks,
            paint: visual.paint,
            scatter: visual.scatter,
            water: visual.water,
            biomes: visual.biomes,
        };
        bake.paint
            .entry(TERRAIN_BASE_LAYER.into())
            .or_insert_with(|| vec![MAX_TERRAIN_WEIGHT; bake.heightfield.samples_mm.len()]);
        let grid = Grid::new(layout);
        let mut remaining = MAX_TERRAIN_EDIT_WORK;
        for (index, operation) in recipe.operations.iter().enumerate() {
            bake.apply(operation, grid, index, &mut remaining)?;
        }
        for instance in &mut bake.scatter {
            let [x, _, z] = instance.position_mm;
            instance.position_mm[1] =
                grid.ground_mm(&bake.heightfield.samples_mm, i64::from(x), i64::from(z));
        }
        Ok(bake)
    }

    /// Emit sparse source-to-result differences for use in a `SculptDelta`.
    pub fn height_deltas(&self) -> impl Iterator<Item = TerrainHeightDelta> + '_ {
        let [width, _] = self.source.layout.sample_dimensions();
        self.source
            .samples_mm()
            .iter()
            .zip(self.heightfield.samples_mm())
            .enumerate()
            .filter_map(move |(i, (&source, &height))| {
                (height != source).then_some(TerrainHeightDelta {
                    sample: [(i % width) as u16, (i / width) as u16],
                    delta_mm: height - source,
                })
            })
    }

    /// Chunks with changed mesh heights or normals relative to the source.
    pub fn changed_height_chunks(&self) -> Vec<ChunkCoord> {
        self.heightfield.changed_chunks_since(&self.source).unwrap()
    }
}

impl Heightfield {
    /// Chunks with changed mesh heights or normals relative to `previous`.
    /// Returns `None` if the layouts differ and the old chunk IDs cannot be
    /// reused.
    pub fn changed_chunks_since(&self, previous: &Self) -> Option<Vec<ChunkCoord>> {
        let layout = self.layout;
        if layout != previous.layout {
            return None;
        }
        let size = layout.chunk_cells;
        let [nx, nz] = [layout.cells_x.div_ceil(size), layout.cells_z.div_ceil(size)];
        let [width, _] = layout.sample_dimensions();
        let mut changed = vec![false; usize::from(nx) * usize::from(nz)];
        for (i, (height, prior)) in self.samples_mm.iter().zip(&previous.samples_mm).enumerate() {
            if height == prior {
                continue;
            }
            let [x, z] = [(i % width) as u16, (i / width) as u16];
            for (sx, sz) in [
                (x, z),
                (x.saturating_sub(1), z),
                ((x + 1).min(layout.cells_x), z),
                (x, z.saturating_sub(1)),
                (x, (z + 1).min(layout.cells_z)),
            ] {
                for cx in sx.saturating_sub(1) / size..=(sx / size).min(nx - 1) {
                    for cz in sz.saturating_sub(1) / size..=(sz / size).min(nz - 1) {
                        changed[usize::from(cz) * usize::from(nx) + usize::from(cx)] = true;
                    }
                }
            }
        }
        Some(
            self.chunks()
                .zip(changed)
                .filter_map(|(coord, changed)| changed.then_some(coord))
                .collect(),
        )
    }
}

impl TerrainBake {
    fn apply(
        &mut self,
        operation: &TerrainOperation,
        grid: Grid,
        index: usize,
        remaining: &mut usize,
    ) -> Result<(), TerrainError> {
        use TerrainOperation::*;
        let budget = |budget| TerrainError::EditBudget { index, budget };
        let mut charge = |work| {
            *remaining = remaining
                .checked_sub(work)
                .ok_or_else(|| budget("sample work"))?;
            Ok::<_, TerrainError>(())
        };
        let mask = |name: Option<&str>| {
            name.map(|name| {
                self.masks
                    .get(name)
                    .map(Vec::as_slice)
                    .ok_or_else(|| TerrainError::MissingMask {
                        index,
                        name: name.into(),
                    })
            })
            .transpose()
        };
        let heights = &mut self.heightfield.samples_mm;
        match operation {
            Sculpt { brush, delta_mm } => {
                let region = grid.brush(*brush);
                charge(region.len())?;
                region.brush_samples(grid, *brush, |i, _, weight| {
                    heights[i] =
                        height(i64::from(heights[i]) + scale(i64::from(*delta_mm), weight));
                });
            }
            Smooth {
                brush,
                strength,
                iterations,
            } => {
                let region = grid.brush(*brush);
                charge(region.len() * usize::from(*iterations))?;
                let mut next = Vec::with_capacity(region.len());
                for _ in 0..*iterations {
                    region.brush_samples(grid, *brush, |i, [x, z], weight| {
                        let mut sum = i64::from(heights[i]);
                        let mut count = 1;
                        for neighbor in [
                            (x > 0).then(|| i - 1),
                            (x + 1 < grid.width).then(|| i + 1),
                            (z > 0).then(|| i - grid.width),
                            (z + 1 < grid.depth).then(|| i + grid.width),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            sum += i64::from(heights[neighbor]);
                            count += 1;
                        }
                        next.push((
                            i,
                            lerp(
                                heights[i],
                                (sum / count) as i32,
                                scale(weight, i64::from(*strength)),
                            ),
                        ));
                    });
                    for (i, sample) in next.drain(..) {
                        heights[i] = sample;
                    }
                }
            }
            Flatten {
                brush,
                target_mm,
                strength,
            } => {
                let region = grid.brush(*brush);
                charge(region.len())?;
                region.brush_samples(grid, *brush, |i, _, weight| {
                    heights[i] = lerp(heights[i], *target_mm, scale(weight, i64::from(*strength)));
                });
            }
            Stamp {
                brush,
                stamp,
                blend,
                strength,
            } => {
                let region = grid.brush(*brush);
                charge(region.len())?;
                region.brush_samples(grid, *brush, |i, sample, weight| {
                    let point = grid.position(sample);
                    let current = i64::from(heights[i]);
                    let value = i64::from(stamp_sample(stamp, *brush, point));
                    let target = match blend {
                        TerrainStampBlend::Add => current + value,
                        TerrainStampBlend::Subtract => current - value,
                        TerrainStampBlend::Replace => value,
                        TerrainStampBlend::Min => current.min(value),
                        TerrainStampBlend::Max => current.max(value),
                    };
                    heights[i] = height(
                        current + scale(target - current, scale(weight, i64::from(*strength))),
                    );
                });
            }
            Paint {
                brush,
                layer,
                weight,
                mask: name,
            } => {
                let mask = mask(name.as_deref())?;
                let region = grid.brush(*brush);
                charge(region.len() * MAX_TERRAIN_LAYERS)?;
                if !self.paint.contains_key(layer) && self.paint.len() == MAX_TERRAIN_LAYERS {
                    return Err(budget("paint layer count"));
                }
                self.paint
                    .entry(layer.clone())
                    .or_insert_with(|| vec![0; grid.len()]);
                let layer = self.paint.keys().position(|key| key == layer).unwrap();
                let base = self
                    .paint
                    .keys()
                    .position(|key| key == TERRAIN_BASE_LAYER)
                    .unwrap();
                let mut streams = self.paint.values_mut().collect::<Vec<_>>();
                region.brush_samples(grid, *brush, |i, _, factor| {
                    let factor = mask.map_or(factor, |m| scale(factor, i64::from(m[i])));
                    paint_sample(&mut streams, layer, base, i, *weight, factor);
                });
            }
            Mask { name, source } => {
                if !self.masks.contains_key(name) && self.masks.len() == MAX_TERRAIN_LAYERS {
                    return Err(budget("mask count"));
                }
                if let TerrainMaskSource::Combine { left, right, blend } = source {
                    charge(grid.len())?;
                    let left = mask(Some(left))?.unwrap();
                    let right = mask(Some(right))?.unwrap();
                    let values = left
                        .iter()
                        .zip(right)
                        .map(|(&a, &b)| match blend {
                            TerrainMaskBlend::Multiply => scale(i64::from(a), i64::from(b)) as u16,
                            TerrainMaskBlend::Max => a.max(b),
                            TerrainMaskBlend::Subtract => a.saturating_sub(b),
                        })
                        .collect();
                    self.masks.insert(name.clone(), values);
                    return Ok(());
                }
                let values = self
                    .masks
                    .entry(name.clone())
                    .or_insert_with(|| vec![0; grid.len()]);
                match *source {
                    TerrainMaskSource::Height {
                        min_mm,
                        max_mm,
                        invert,
                    } => {
                        charge(grid.len())?;
                        for (out, sample) in values.iter_mut().zip(heights) {
                            *out = if (min_mm..=max_mm).contains(sample) != invert {
                                MAX_TERRAIN_WEIGHT
                            } else {
                                0
                            };
                        }
                    }
                    TerrainMaskSource::Slope {
                        min_permille,
                        max_permille,
                        invert,
                    } => {
                        charge(grid.len())?;
                        for (i, out) in values.iter_mut().enumerate() {
                            let selected = (min_permille..=max_permille)
                                .contains(&grid.slope(heights, [i % grid.width, i / grid.width]));
                            *out = if selected != invert {
                                MAX_TERRAIN_WEIGHT
                            } else {
                                0
                            };
                        }
                    }
                    TerrainMaskSource::Brush { brush, weight } => {
                        let region = grid.brush(brush);
                        charge(region.len())?;
                        region.brush_samples(grid, brush, |i, _, factor| {
                            values[i] =
                                lerp(i32::from(values[i]), i32::from(weight), factor) as u16;
                        });
                    }
                    TerrainMaskSource::Combine { .. } => unreachable!(),
                }
            }
            ClearVisual { target } => {
                use arcana_project::terrain::TerrainVisualTarget::*;
                match target {
                    Layer { name } => {
                        if let Some(removed) = self.paint.remove(name) {
                            charge(grid.len())?;
                            let base = self.paint.get_mut(TERRAIN_BASE_LAYER).unwrap();
                            for (weight, restored) in base.iter_mut().zip(removed) {
                                *weight += restored;
                            }
                        }
                    }
                    Mask { name } => {
                        self.masks.remove(name);
                        self.biomes.retain(|_, mask| mask != name);
                    }
                    Biome { name } => {
                        self.biomes.remove(name);
                    }
                    Water => self.water.clear(),
                    Scatter => self.scatter.clear(),
                }
            }
            Water { body } => {
                if self.water.len() == MAX_REGIONS {
                    return Err(budget("water body count"));
                }
                self.water.push(*body);
            }
            Biome { name, mask: source } => {
                mask(Some(source))?;
                if !self.biomes.contains_key(name) && self.biomes.len() == MAX_REGIONS {
                    return Err(budget("biome count"));
                }
                self.biomes.insert(name.clone(), source.clone());
            }
            Scatter {
                assets,
                seed,
                spacing_mm,
                density,
                min_height_mm,
                max_height_mm,
                max_slope_permille,
                mask: name,
            } => {
                let mask = mask(name.as_deref())?;
                let spacing = i64::from(*spacing_mm);
                let pitch = 2 * spacing;
                let extent = grid.position([grid.width - 1, grid.depth - 1]);
                let [columns, rows] = extent.map(|mm| mm / pitch + 1);
                charge(
                    (columns * rows)
                        .try_into()
                        .map_err(|_| budget("sample work"))?,
                )?;
                for z in 0..rows {
                    for x in 0..columns {
                        let mut rng = Random::new(*seed, x, z);
                        let px = x * pitch + rng.below(spacing);
                        let pz = z * pitch + rng.below(spacing);
                        if px > extent[0] || pz > extent[1] {
                            continue;
                        }
                        let sample = grid.nearest([px, pz]);
                        let threshold = mask.map_or(i64::from(*density), |m| {
                            scale(i64::from(*density), i64::from(m[grid.index(sample)]))
                        });
                        if rng.below(FULL) >= threshold
                            || grid.slope(heights, sample) > *max_slope_permille
                        {
                            continue;
                        }
                        let py = grid.ground_mm(heights, px, pz);
                        if !(*min_height_mm..=*max_height_mm).contains(&py) {
                            continue;
                        }
                        if self.scatter.len() == MAX_TERRAIN_SCATTER_INSTANCES {
                            return Err(budget("scatter instance count"));
                        }
                        self.scatter.push(TerrainScatterInstance {
                            asset: assets[rng.below(assets.len() as i64) as usize].clone(),
                            position_mm: [px as i32, py, pz as i32],
                            yaw_millidegrees: rng.below(360_000) as u32,
                        });
                    }
                }
            }
            Erode {
                iterations,
                talus_mm,
                strength,
            } => {
                charge(2 * grid.len() * usize::from(*iterations))?;
                erode(
                    heights,
                    grid,
                    *iterations,
                    i64::from(*talus_mm),
                    i64::from(*strength),
                );
            }
            Spline {
                points,
                radius_mm,
                falloff,
                strength,
            } => {
                grade_spline(
                    heights,
                    grid,
                    points,
                    i64::from(*radius_mm),
                    *falloff,
                    i64::from(*strength),
                    &mut charge,
                )?;
            }
            SculptDelta { deltas } => {
                charge(deltas.len())?;
                for &TerrainHeightDelta { sample, delta_mm } in deltas {
                    let i = grid.index(sample.map(usize::from));
                    heights[i] = height(i64::from(heights[i]) + i64::from(delta_mm));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Grid {
    width: usize,
    depth: usize,
    spacing: i64,
}

impl Grid {
    pub(crate) fn new(layout: TerrainLayout) -> Self {
        let [width, depth] = layout.sample_dimensions();
        Self {
            width,
            depth,
            spacing: i64::from(layout.spacing_mm),
        }
    }

    fn len(self) -> usize {
        self.width * self.depth
    }

    fn index(self, [x, z]: [usize; 2]) -> usize {
        z * self.width + x
    }

    fn position(self, point: [usize; 2]) -> [i64; 2] {
        point.map(|axis| axis as i64 * self.spacing)
    }

    fn nearest(self, point: [i64; 2]) -> [usize; 2] {
        point.map(|axis| ((axis + self.spacing / 2) / self.spacing) as usize)
    }

    fn region(self, low: [i64; 2], high: [i64; 2]) -> Region {
        let bounds = |lo: i64, hi: i64, dimension: usize| {
            let lo = (lo + self.spacing - 1)
                .div_euclid(self.spacing)
                .clamp(0, dimension as i64);
            let hi = (hi.div_euclid(self.spacing) + 1).clamp(0, dimension as i64);
            lo as usize..hi as usize
        };
        Region {
            x: bounds(low[0], high[0], self.width),
            z: bounds(low[1], high[1], self.depth),
        }
    }

    fn brush(self, brush: TerrainBrush) -> Region {
        let radius = i64::from(brush.radius_mm);
        self.region(
            brush.center_mm.map(|mm| i64::from(mm) - radius),
            brush.center_mm.map(|mm| i64::from(mm) + radius),
        )
    }

    fn slope(self, heights: &[i32], [x, z]: [usize; 2]) -> u32 {
        let [l, r] = [x.saturating_sub(1), (x + 1).min(self.width - 1)];
        let [n, s] = [z.saturating_sub(1), (z + 1).min(self.depth - 1)];
        let value = |x, z| i64::from(heights[self.index([x, z])]);
        let dx = (value(r, z) - value(l, z)) * FULL / ((r - l) as i64 * self.spacing);
        let dz = (value(x, s) - value(x, n)) * FULL / ((s - n) as i64 * self.spacing);
        (u128::from(dx.unsigned_abs()).pow(2) + u128::from(dz.unsigned_abs()).pow(2))
            .isqrt()
            .min(u128::from(u32::MAX)) as u32
    }

    /// Matches the ARTH triangles, including the cell diagonal and border.
    pub(crate) fn ground_mm(self, heights: &[i32], x: i64, z: i64) -> i32 {
        let ix = ((x / self.spacing) as usize).min(self.width - 2);
        let iz = ((z / self.spacing) as usize).min(self.depth - 2);
        let [u, v] = [x - ix as i64 * self.spacing, z - iz as i64 * self.spacing];
        let index = self.index([ix, iz]);
        let [b, c] = [
            i64::from(heights[index + 1]),
            i64::from(heights[index + self.width]),
        ];
        let weighted = if u + v <= self.spacing {
            i64::from(heights[index]) * (self.spacing - u - v) + b * u + c * v
        } else {
            let d = i64::from(heights[index + self.width + 1]);
            d * (u + v - self.spacing) + b * (self.spacing - v) + c * (self.spacing - u)
        };
        (weighted / self.spacing) as i32
    }
}

struct Region {
    x: std::ops::Range<usize>,
    z: std::ops::Range<usize>,
}

impl Region {
    fn len(&self) -> usize {
        self.x.len() * self.z.len()
    }

    fn samples(&self, grid: Grid, mut visit: impl FnMut(usize, [usize; 2])) {
        for z in self.z.clone() {
            for x in self.x.clone() {
                visit(grid.index([x, z]), [x, z]);
            }
        }
    }

    fn brush_samples(
        &self,
        grid: Grid,
        brush: TerrainBrush,
        mut visit: impl FnMut(usize, [usize; 2], i64),
    ) {
        let center = brush.center_mm.map(i64::from);
        let radius = i64::from(brush.radius_mm);
        self.samples(grid, |i, sample| {
            let [x, z] = grid.position(sample);
            let dist2 = distance_squared([x, z], center);
            if dist2 <= (radius * radius) as u64 {
                let weight = falloff(dist2, radius, brush.falloff);
                if weight != 0 {
                    visit(i, sample, weight);
                }
            }
        });
    }
}

fn distance_squared(a: [i64; 2], b: [i64; 2]) -> u64 {
    ((a[0] - b[0]).pow(2) + (a[1] - b[1]).pow(2)) as u64
}

fn falloff(distance_squared: u64, radius: i64, kind: TerrainFalloff) -> i64 {
    match kind {
        TerrainFalloff::Constant => FULL,
        TerrainFalloff::Linear | TerrainFalloff::Smooth => {
            let t = FULL
                - (u128::from(distance_squared) * (FULL * FULL) as u128).isqrt() as i64 / radius;
            if kind == TerrainFalloff::Linear {
                t
            } else {
                t * t * (3 * FULL - 2 * t) / (FULL * FULL)
            }
        }
    }
}

fn scale(value: i64, weight: i64) -> i64 {
    let weighted = value * weight;
    (weighted + weighted.signum() * (FULL / 2)) / FULL
}

fn height(mm: i64) -> i32 {
    mm.clamp(-i64::from(MAX_HEIGHT_MM), i64::from(MAX_HEIGHT_MM)) as i32
}

fn lerp(start: i32, target: i32, weight: i64) -> i32 {
    (i64::from(start) + scale(i64::from(target) - i64::from(start), weight)) as i32
}

fn stamp_sample(stamp: &TerrainStamp, brush: TerrainBrush, point: [i64; 2]) -> i32 {
    let [width, depth] = stamp.dimensions.map(usize::from);
    let radius = i64::from(brush.radius_mm);
    let diameter = radius * 2;
    let coord = |axis: usize, n: usize| {
        let scaled = (point[axis] - i64::from(brush.center_mm[axis]) + radius) * (n - 1) as i64;
        let cell = ((scaled / diameter) as usize).min(n - 2);
        (cell, (scaled - cell as i64 * diameter) * FULL / diameter)
    };
    let [(x, u), (z, v)] = [coord(0, width), coord(1, depth)];
    let i = z * width + x;
    let s = &stamp.samples_mm;
    lerp(
        lerp(s[i], s[i + 1], u),
        lerp(s[i + width], s[i + width + 1], u),
        v,
    )
}

fn paint_sample(
    layers: &mut [&mut Vec<u16>],
    layer: usize,
    base: usize,
    i: usize,
    target: u16,
    factor: i64,
) {
    if layers.len() < 2 {
        return;
    }
    let old = layers[layer][i];
    let new = lerp(i32::from(old), i32::from(target), factor) as u16;
    if new == old {
        return;
    }
    let mut before = 0;
    let mut after = 0;
    let total = u32::from(MAX_TERRAIN_WEIGHT - old);
    let remainder = u32::from(MAX_TERRAIN_WEIGHT - new);
    if total == 0 {
        let fallback = if layer != base {
            base
        } else {
            usize::from(base == 0)
        };
        layers[layer][i] = new;
        layers[fallback][i] = remainder as u16;
        return;
    }
    for (index, weights) in layers.iter_mut().enumerate() {
        if index == layer {
            weights[i] = new;
        } else {
            // Cumulative apportionment preserves the exact total without a
            // floating-point normalization pass or per-sample allocation.
            before += u32::from(weights[i]);
            let next = before * remainder / total;
            weights[i] = (next - after) as u16;
            after = next;
        }
    }
}

fn erode(heights: &mut [i32], grid: Grid, iterations: u8, talus: i64, strength: i64) {
    let transfer = |heights: &mut [i32], a: usize, b: usize| {
        let diff = i64::from(heights[a]) - i64::from(heights[b]);
        let excess = (diff.abs() - talus).max(0);
        let moved = ((excess / 2) * strength / FULL * diff.signum()) as i32;
        heights[a] -= moved;
        heights[b] += moved;
    };
    for pass in 0..iterations {
        // Sweep both directions across alternating iterations to reduce bias.
        for j in 0..grid.len() {
            if pass % 2 == 0 {
                let i = j;
                if i % grid.width + 1 < grid.width {
                    transfer(heights, i, i + 1);
                }
                if i + grid.width < grid.len() {
                    transfer(heights, i, i + grid.width);
                }
            } else {
                let i = grid.len() - 1 - j;
                if i >= grid.width {
                    transfer(heights, i, i - grid.width);
                }
                if !i.is_multiple_of(grid.width) {
                    transfer(heights, i, i - 1);
                }
            }
        }
    }
}

fn grade_spline(
    heights: &mut [i32],
    grid: Grid,
    points: &[TerrainSplinePoint],
    radius: i64,
    kind: TerrainFalloff,
    strength: i64,
    charge: &mut impl FnMut(usize) -> Result<(), TerrainError>,
) -> Result<(), TerrainError> {
    charge(grid.len())?;
    let mut nearest = vec![(u64::MAX, 0); grid.len()];
    for pair in points.windows(2) {
        let [a, b] = [pair[0], pair[1]].map(|p| p.position_mm.map(i64::from));
        let region = grid.region(
            [a[0].min(b[0]) - radius, a[1].min(b[1]) - radius],
            [a[0].max(b[0]) + radius, a[1].max(b[1]) + radius],
        );
        charge(region.len())?;
        let [vx, vz] = [b[0] - a[0], b[1] - a[1]];
        let length = vx * vx + vz * vz;
        region.samples(grid, |i, sample| {
            let [x, z] = grid.position(sample);
            let dot = ((x - a[0]) * vx + (z - a[1]) * vz).clamp(0, length);
            let project = |axis: i64| {
                let product = i128::from(axis) * i128::from(dot);
                ((product + product.signum() * i128::from(length / 2)) / i128::from(length)) as i64
            };
            let distance = distance_squared([x, z], [a[0] + project(vx), a[1] + project(vz)]);
            if distance <= (radius * radius) as u64 && distance < nearest[i].0 {
                let dy = i64::from(pair[1].height_mm) - i64::from(pair[0].height_mm);
                nearest[i] = (distance, pair[0].height_mm + project(dy) as i32);
            }
        });
    }
    for (sample, (distance, grade)) in heights.iter_mut().zip(nearest) {
        if distance != u64::MAX {
            *sample = lerp(
                *sample,
                grade,
                scale(falloff(distance, radius, kind), strength),
            );
        }
    }
    Ok(())
}

struct Random(u64);

impl Random {
    fn new(seed: u32, x: i64, z: i64) -> Self {
        Self(
            u64::from(seed)
                ^ (x as u64).wrapping_mul(0x9e37_79b9)
                ^ (z as u64).wrapping_mul(0x85eb_ca6b),
        )
    }

    fn below(&mut self, limit: i64) -> i64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut bits = self.0;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((bits ^ (bits >> 31)) % limit as u64) as i64
    }
}
