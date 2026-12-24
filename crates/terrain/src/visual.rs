//! The ARTV envelope carries render-only terrain data beside a complete ARTH
//! heightfield. Legacy ARTH files remain valid visual bakes with default styling.

use std::collections::BTreeMap;

use arcana_project::{
    terrain::{
        TerrainWaterBody, MAX_TERRAIN_LAYERS, MAX_TERRAIN_OPERATIONS,
        MAX_TERRAIN_SCATTER_INSTANCES, MAX_TERRAIN_WEIGHT, TERRAIN_BASE_LAYER,
    },
    AssetId,
};

use crate::{edit::Grid, Heightfield, TerrainBake, TerrainError, TerrainScatterInstance};

const HEADER: &[u8] = b"ARTV\x01\0\0\0";
pub const MAX_TERRAIN_VISUAL_BYTES: usize = 40 * 1024 * 1024;
pub(crate) const MAX_REGIONS: usize = MAX_TERRAIN_OPERATIONS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerrainVisualBake {
    pub heightfield: Heightfield,
    pub masks: BTreeMap<String, Vec<u16>>,
    pub paint: BTreeMap<String, Vec<u16>>,
    pub scatter: Vec<TerrainScatterInstance>,
    pub water: Vec<TerrainWaterBody>,
    pub biomes: BTreeMap<String, String>,
}

impl TerrainBake {
    pub fn visual_bake(&self) -> TerrainVisualBake {
        TerrainVisualBake {
            heightfield: self.heightfield.clone(),
            masks: self.masks.clone(),
            paint: self.paint.clone(),
            scatter: self.scatter.clone(),
            water: self.water.clone(),
            biomes: self.biomes.clone(),
        }
    }

    pub fn to_visual_bytes(&self) -> Result<Vec<u8>, TerrainError> {
        self.visual_bake().to_bytes()
    }
}

impl TerrainVisualBake {
    pub fn from_heightfield(heightfield: Heightfield) -> Self {
        Self {
            heightfield,
            masks: BTreeMap::new(),
            paint: BTreeMap::new(),
            scatter: Vec::new(),
            water: Vec::new(),
            biomes: BTreeMap::new(),
        }
    }

    pub fn heightfield(&self) -> &Heightfield {
        &self.heightfield
    }

    pub fn into_heightfield(self) -> Heightfield {
        self.heightfield
    }

    pub fn has_paint(&self) -> bool {
        self.paint.len() > 1
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TerrainError> {
        if bytes.len() > MAX_TERRAIN_VISUAL_BYTES {
            return Err(invalid("size limit"));
        }
        if bytes.starts_with(b"ARTH") {
            return Heightfield::from_bytes(bytes).map(Self::from_heightfield);
        }
        let mut input = Input(bytes.strip_prefix(HEADER).ok_or(invalid("header"))?);
        let len = input.u32()? as usize;
        let heightfield = Heightfield::from_bytes(input.take(len)?)?;
        let samples = heightfield.samples_mm().len();
        let masks = input.weights(samples)?;
        let paint = input.weights(samples)?;
        let mut scatter = Vec::new();
        for _ in 0..input.count(MAX_TERRAIN_SCATTER_INSTANCES)? {
            scatter.push(TerrainScatterInstance {
                asset: AssetId(input.string(128)?),
                position_mm: [input.i32()?, input.i32()?, input.i32()?],
                yaw_millidegrees: input.u32()?,
            });
        }
        let mut water = Vec::new();
        for _ in 0..input.count(MAX_REGIONS)? {
            water.push(TerrainWaterBody {
                min_mm: [input.i32()?, input.i32()?],
                max_mm: [input.i32()?, input.i32()?],
                level_mm: input.i32()?,
            });
        }
        let mut biomes = BTreeMap::new();
        for _ in 0..input.count(MAX_REGIONS)? {
            let name = input.name()?;
            let mask = input.name()?;
            insert_ordered(&mut biomes, name, mask)?;
        }
        if !input.0.is_empty() {
            return Err(invalid("trailing bytes"));
        }
        let bake = Self {
            heightfield,
            masks,
            paint,
            scatter,
            water,
            biomes,
        };
        bake.validate()?;
        Ok(bake)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, TerrainError> {
        self.validate()?;
        let heightfield = self.heightfield.to_bytes();
        if !self.has_paint()
            && self.masks.is_empty()
            && self.scatter.is_empty()
            && self.water.is_empty()
            && self.biomes.is_empty()
        {
            return Ok(heightfield);
        }
        let mut out = HEADER.to_vec();
        out.extend((heightfield.len() as u32).to_le_bytes());
        out.extend(heightfield);
        write_weights(&mut out, &self.masks);
        write_weights(&mut out, &self.paint);
        out.extend((self.scatter.len() as u16).to_le_bytes());
        for instance in &self.scatter {
            write_string(&mut out, &instance.asset.0);
            for coordinate in instance.position_mm {
                out.extend(coordinate.to_le_bytes());
            }
            out.extend(instance.yaw_millidegrees.to_le_bytes());
        }
        out.extend((self.water.len() as u16).to_le_bytes());
        for body in &self.water {
            for coordinate in body
                .min_mm
                .into_iter()
                .chain(body.max_mm)
                .chain([body.level_mm])
            {
                out.extend(coordinate.to_le_bytes());
            }
        }
        out.extend((self.biomes.len() as u16).to_le_bytes());
        for (name, mask) in &self.biomes {
            write_string(&mut out, name);
            write_string(&mut out, mask);
        }
        if out.len() > MAX_TERRAIN_VISUAL_BYTES {
            return Err(invalid("size limit"));
        }
        Ok(out)
    }

    fn validate(&self) -> Result<(), TerrainError> {
        let layout = self.heightfield.layout();
        let heights = self.heightfield.samples_mm();
        for streams in [&self.masks, &self.paint] {
            if streams.len() > MAX_TERRAIN_LAYERS {
                return Err(invalid("layer count"));
            }
            if streams.iter().any(|(name, values)| {
                !valid_name(name)
                    || values.len() != heights.len()
                    || values.iter().any(|&value| value > MAX_TERRAIN_WEIGHT)
            }) {
                return Err(invalid("weight stream"));
            }
        }
        if !self.paint.is_empty()
            && (!self.paint.contains_key(TERRAIN_BASE_LAYER)
                || (0..heights.len()).any(|i| {
                    self.paint.values().map(|weights| weights[i]).sum::<u16>() != MAX_TERRAIN_WEIGHT
                }))
        {
            return Err(invalid("paint is not normalized"));
        }
        let grid = Grid::new(layout);
        let max_x = i32::from(layout.cells_x) * layout.spacing_mm as i32;
        let max_z = i32::from(layout.cells_z) * layout.spacing_mm as i32;
        if self.scatter.len() > MAX_TERRAIN_SCATTER_INSTANCES {
            return Err(invalid("scatter count"));
        }
        for instance in &self.scatter {
            let [x, y, z] = instance.position_mm;
            if instance.asset.0.trim().is_empty()
                || instance.asset.0.len() > 128
                || instance.asset.0.chars().any(char::is_control)
                || !(0..=max_x).contains(&x)
                || !(0..=max_z).contains(&z)
                || instance.yaw_millidegrees >= 360_000
                || grid.ground_mm(heights, i64::from(x), i64::from(z)) != y
            {
                return Err(invalid("scatter instance"));
            }
        }
        if self.water.len() > MAX_REGIONS || self.biomes.len() > MAX_REGIONS {
            return Err(invalid("region count"));
        }
        for body in &self.water {
            body.validate(layout)?;
        }
        if self
            .biomes
            .iter()
            .any(|(name, mask)| !valid_name(name) || !self.masks.contains_key(mask))
        {
            return Err(invalid("biome name or mask"));
        }
        Ok(())
    }
}

fn invalid(reason: &'static str) -> TerrainError {
    TerrainError::Visual(reason)
}

fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn insert_ordered<T>(
    map: &mut BTreeMap<String, T>,
    key: String,
    value: T,
) -> Result<(), TerrainError> {
    if map.last_key_value().is_some_and(|(last, _)| &key <= last) {
        return Err(invalid("name order"));
    }
    map.insert(key, value);
    Ok(())
}

fn write_string(out: &mut Vec<u8>, string: &str) {
    out.push(string.len() as u8);
    out.extend(string.as_bytes());
}

fn write_weights(out: &mut Vec<u8>, streams: &BTreeMap<String, Vec<u16>>) {
    out.extend((streams.len() as u16).to_le_bytes());
    for (name, weights) in streams {
        write_string(out, name);
        for weight in weights {
            out.extend(weight.to_le_bytes());
        }
    }
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], TerrainError> {
        let (taken, rest) = self.0.split_at_checked(len).ok_or(invalid("truncated"))?;
        self.0 = rest;
        Ok(taken)
    }

    fn i32(&mut self) -> Result<i32, TerrainError> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, TerrainError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn count(&mut self, limit: usize) -> Result<usize, TerrainError> {
        let count = u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as usize;
        (count <= limit)
            .then_some(count)
            .ok_or(invalid("entry count"))
    }

    fn string(&mut self, limit: usize) -> Result<String, TerrainError> {
        let len = self.take(1)?[0] as usize;
        if !(1..=limit).contains(&len) {
            return Err(invalid("string length"));
        }
        std::str::from_utf8(self.take(len)?)
            .map(str::to_owned)
            .map_err(|_| invalid("string encoding"))
    }

    fn name(&mut self) -> Result<String, TerrainError> {
        let name = self.string(64)?;
        valid_name(&name).then_some(name).ok_or(invalid("name"))
    }

    fn weights(&mut self, samples: usize) -> Result<BTreeMap<String, Vec<u16>>, TerrainError> {
        let mut streams = BTreeMap::new();
        for _ in 0..self.count(MAX_TERRAIN_LAYERS)? {
            let name = self.name()?;
            let weights = self
                .take(2 * samples)?
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            insert_ordered(&mut streams, name, weights)?;
        }
        Ok(streams)
    }
}
