use std::f32::consts::{PI, TAU};
use std::fmt;

use serde::de::{self, IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use crate::{
    invalid, ContentError, ContentFormat, ValidatedAsset, CONTENT_VERSION, MAX_MESH_TRIANGLES,
};

#[cfg(test)]
mod tests;

const MAX_PARTS: usize = 128;
const MAX_SEGMENTS: u16 = 64;
const MAX_RINGS: u16 = 32;

/// A version-1 procedural geometry recipe. For example, a two-tone stool:
///
/// ```json
/// {
///   "version": 1,
///   "shape": {
///     "kind": "assembly",
///     "parts": [
///       {"shape": {"kind": "cylinder", "radius": 0.12, "height": 0.6}},
///       {
///         "shape": {"kind": "box", "size": [0.45, 0.08, 0.45]},
///         "translation": [0, 0.6, 0],
///         "rotation_degrees": [0, 30, 0],
///         "material": {"base_color": [0.2, 0.4, 0.6, 1], "metallic": 0, "roughness": 0.75}
///       }
///     ]
///   }
/// }
/// ```
///
/// Each part's `shape` is one of:
///
/// - `{"kind":"box","size":[width,height,depth]}`
/// - `{"kind":"cylinder","radius":0.2,"height":1.0,"segments":24}`
/// - `{"kind":"cone","radius":0.2,"height":1.0,"segments":24}`
/// - `{"kind":"ellipsoid","radii":[0.2,0.3,0.4],"segments":24,"rings":12}`
///
/// `segments` and `rings` are optional; the examples show their defaults. Ellipsoid
/// `radii` are half-extents along X, Y, and Z. Unknown fields are rejected.
///
/// Parts use meters and right-handed, Y-up coordinates; the X/Z center of each primitive's
/// base (its lowest point for an ellipsoid) is its local origin. Rotations are applied about
/// that origin in X, then Y, then Z order, before translation. There is no automatic centering,
/// floor snapping, or Boolean union. Position the parts so their lowest point lies at Y=0 if
/// the assembly is meant to sit on the floor.
///
/// An assembly supports 1–128 non-nested parts and at most 250,000 triangles. Primitive
/// sizes/radii/heights must be finite and in 0.05–100 meters; translation components must be
/// within ±1000 meters and rotation components within ±360 degrees. Both vectors default to
/// zero if omitted. A part without a material inherits the recipe material; if that is
/// also omitted, [`PbrMaterial::default`] is used. Supplied materials require all three fields:
/// `base_color` is linear RGBA, `metallic` and `roughness` are scalars, and all values must
/// be in [0, 1]. Alpha below 1 uses glTF alpha blending.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryRecipe {
    pub version: u32,
    pub shape: GeometryShape,
    #[serde(default)]
    pub material: PbrMaterial,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GeometryShape {
    Crate {
        size: [f32; 3],
    },
    Shelter {
        width: f32,
        depth: f32,
        height: f32,
    },
    Stairs {
        width: f32,
        depth: f32,
        height: f32,
        steps: u16,
    },
    Assembly {
        #[serde(deserialize_with = "deserialize_parts")]
        parts: Vec<GeometryPart>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryPart {
    pub shape: GeometryPrimitive,
    #[serde(default)]
    pub translation: [f32; 3],
    #[serde(default)]
    pub rotation_degrees: [f32; 3],
    #[serde(default)]
    pub material: Option<PbrMaterial>,
}

/// A single closed primitive. Angle resolution `segments` is 3–64 (default 24);
/// ellipsoid `rings` is the number of pole-to-pole latitude intervals, 2–32 (default 12).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GeometryPrimitive {
    Box {
        size: [f32; 3],
    },
    Cylinder {
        radius: f32,
        height: f32,
        #[serde(default = "default_segments")]
        segments: u16,
    },
    /// Circular base at Y=0, with the tip pointing up.
    Cone {
        radius: f32,
        height: f32,
        #[serde(default = "default_segments")]
        segments: u16,
    },
    Ellipsoid {
        radii: [f32; 3],
        #[serde(default = "default_segments")]
        segments: u16,
        #[serde(default = "default_rings")]
        rings: u16,
    },
}

fn default_segments() -> u16 {
    24
}

fn default_rings() -> u16 {
    12
}

fn deserialize_parts<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<GeometryPart>, D::Error> {
    struct PartsVisitor;

    impl<'de> Visitor<'de> for PartsVisitor {
        type Value = Vec<GeometryPart>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(formatter, "a list of at most {MAX_PARTS} geometry parts")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut parts = Vec::new();
            while parts.len() < MAX_PARTS {
                let Some(part) = seq.next_element()? else {
                    return Ok(parts);
                };
                parts.push(part);
            }
            if seq.next_element::<IgnoredAny>()?.is_some() {
                return Err(de::Error::invalid_length(MAX_PARTS + 1, &self));
            }
            Ok(parts)
        }
    }

    deserializer.deserialize_seq(PartsVisitor)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PbrMaterial {
    /// Linear RGBA factors in 0..=1. Alpha < 1 selects glTF BLEND mode.
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
}

impl Default for PbrMaterial {
    fn default() -> Self {
        Self {
            base_color: [0.48, 0.31, 0.17, 1.0],
            metallic: 0.0,
            roughness: 0.75,
        }
    }
}

impl PbrMaterial {
    pub fn validate(&self) -> Result<(), ContentError> {
        if self
            .base_color
            .into_iter()
            .chain([self.metallic, self.roughness])
            .any(|v| !(0.0..=1.0).contains(&v))
        {
            return Err(invalid(
                "PBR material",
                "all factors must be finite and in 0..=1",
            ));
        }
        Ok(())
    }
}

impl GeometryRecipe {
    pub fn validate(&self) -> Result<(), ContentError> {
        if self.version != CONTENT_VERSION {
            return Err(invalid("geometry recipe version", self.version.to_string()));
        }
        match &self.shape {
            GeometryShape::Crate { size } => validate_axes(*size)?,
            GeometryShape::Shelter {
                width,
                depth,
                height,
            } => validate_axes([*width, *height, *depth])?,
            GeometryShape::Stairs {
                width,
                depth,
                height,
                steps,
            } => {
                if !(1..=64).contains(steps) {
                    return Err(invalid("stairs", "1-64 steps are supported"));
                }
                validate_axes([*width, *height, *depth])?;
            }
            GeometryShape::Assembly { parts } => {
                if parts.is_empty() {
                    return Err(invalid(
                        "geometry assembly",
                        "at least one part is required",
                    ));
                }
                if parts.len() > MAX_PARTS {
                    return Err(ContentError::Limit("geometry assembly exceeds 128 parts"));
                }
                let mut triangles = 0;
                for part in parts {
                    triangles += part.triangle_count()?;
                    if triangles > MAX_MESH_TRIANGLES {
                        return Err(ContentError::Limit("geometry assembly triangle budget"));
                    }
                }
            }
        }
        self.material.validate()
    }
}

fn validate_axes(axes: [f32; 3]) -> Result<(), ContentError> {
    if axes.into_iter().any(|v| !(0.05..=100.0).contains(&v)) {
        return Err(invalid(
            "geometry dimensions",
            "expected finite axes in 0.05-100 meters",
        ));
    }
    Ok(())
}

impl GeometryPart {
    fn triangle_count(&self) -> Result<usize, ContentError> {
        if self
            .translation
            .into_iter()
            .any(|v| !(-1000.0..=1000.0).contains(&v))
        {
            return Err(invalid(
                "geometry translation",
                "expected finite components in -1000..=1000 meters",
            ));
        }
        if self
            .rotation_degrees
            .into_iter()
            .any(|v| !(-360.0..=360.0).contains(&v))
        {
            return Err(invalid(
                "geometry rotation",
                "expected finite components in -360..=360 degrees",
            ));
        }
        if let Some(material) = self.material {
            material.validate()?;
        }
        let (segments, triangles_per_segment) = match self.shape {
            GeometryPrimitive::Box { size } => {
                validate_axes(size)?;
                return Ok(12);
            }
            GeometryPrimitive::Cylinder {
                radius,
                height,
                segments,
            } => {
                validate_axes([radius, height, radius])?;
                (segments, 4)
            }
            GeometryPrimitive::Cone {
                radius,
                height,
                segments,
            } => {
                validate_axes([radius, height, radius])?;
                (segments, 2)
            }
            GeometryPrimitive::Ellipsoid {
                radii,
                segments,
                rings,
            } => {
                validate_axes(radii)?;
                if !(2..=MAX_RINGS).contains(&rings) {
                    return Err(invalid("ellipsoid rings", "2-32 rings are supported"));
                }
                (segments, 2 * usize::from(rings - 1))
            }
        };
        if !(3..=MAX_SEGMENTS).contains(&segments) {
            return Err(invalid("geometry segments", "3-64 segments are supported"));
        }
        Ok(usize::from(segments) * triangles_per_segment)
    }

    fn mesh(&self) -> Mesh {
        let mut mesh = Mesh::default();
        match self.shape {
            GeometryPrimitive::Box { size: [x, y, z] } => {
                mesh.cuboid([-x / 2.0, 0.0, -z / 2.0], [x / 2.0, y, z / 2.0]);
            }
            GeometryPrimitive::Cylinder {
                radius,
                height,
                segments,
            } => {
                mesh.round_column(radius, height, segments, false);
            }
            GeometryPrimitive::Cone {
                radius,
                height,
                segments,
            } => {
                mesh.round_column(radius, height, segments, true);
            }
            GeometryPrimitive::Ellipsoid {
                radii,
                segments,
                rings,
            } => {
                mesh.ellipsoid(radii, segments, rings);
            }
        }
        mesh.transform(self.translation, self.rotation_degrees);
        mesh
    }
}

/// Bakes a deterministic, self-contained, indexed glTF 2.0 asset. Legacy shapes
/// have a base-centered pivot; an assembly keeps the recipe's origin at [0, 0, 0].
pub fn generate(recipe: &GeometryRecipe) -> Result<ValidatedAsset, ContentError> {
    recipe.validate()?;
    let mut mesh = Mesh::default();
    let mut glb = GlbBuilder::default();
    let name = match recipe.shape {
        GeometryShape::Crate { size: [x, y, z] } => {
            mesh.cuboid([-x / 2.0, 0.0, -z / 2.0], [x / 2.0, y, z / 2.0]);
            "Crate"
        }
        GeometryShape::Shelter {
            width,
            depth,
            height,
        } => {
            let [x, z] = [width / 2.0, depth / 2.0];
            let beam = width.min(depth).min(height) * 0.10;
            for (x0, x1) in [(-x, -x + beam), (x - beam, x)] {
                for (z0, z1) in [(-z, -z + beam), (z - beam, z)] {
                    mesh.cuboid([x0, 0.0, z0], [x1, height - beam, z1]);
                }
            }
            mesh.cuboid([-x, height - beam, -z], [x, height, z]);
            "Shelter"
        }
        GeometryShape::Stairs {
            width,
            depth,
            height,
            steps,
        } => {
            let x = width / 2.0;
            let z = depth / 2.0;
            // One closed shell: bottom, end, and exposed stair faces. No
            // coincident interior faces between adjacent steps.
            mesh.quad(
                [[-x, 0.0, z], [-x, 0.0, -z], [x, 0.0, -z], [x, 0.0, z]],
                [0.0, -1.0, 0.0],
            );
            mesh.quad(
                [[-x, 0.0, z], [x, 0.0, z], [x, height, z], [-x, height, z]],
                [0.0, 0.0, 1.0],
            );
            for step in 0..steps {
                let start = f32::from(step) / f32::from(steps);
                let end = f32::from(step + 1) / f32::from(steps);
                let lo = depth * start - z;
                let hi = depth * end - z;
                let y0 = height * start;
                let y1 = height * end;
                mesh.quad(
                    [[x, y0, lo], [-x, y0, lo], [-x, y1, lo], [x, y1, lo]],
                    [0.0, 0.0, -1.0],
                );
                mesh.quad(
                    [[-x, y1, lo], [-x, y1, hi], [x, y1, hi], [x, y1, lo]],
                    [0.0, 1.0, 0.0],
                );
                mesh.quad(
                    [[-x, 0.0, lo], [-x, 0.0, hi], [-x, y1, hi], [-x, y1, lo]],
                    [-1.0, 0.0, 0.0],
                );
                mesh.quad(
                    [[x, 0.0, hi], [x, 0.0, lo], [x, y1, lo], [x, y1, hi]],
                    [1.0, 0.0, 0.0],
                );
            }
            "Stairs"
        }
        GeometryShape::Assembly { ref parts } => {
            for part in parts {
                glb.push(&part.mesh(), part.material.unwrap_or(recipe.material));
            }
            return ValidatedAsset::from_bytes(ContentFormat::Glb, glb.finish("Assembly")?);
        }
    };
    glb.push(&mesh, recipe.material);
    ValidatedAsset::from_bytes(ContentFormat::Glb, glb.finish(name)?)
}

#[derive(Default)]
struct Mesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u16>,
}

impl Mesh {
    fn cuboid(&mut self, [x0, y0, z0]: [f32; 3], [x1, y1, z1]: [f32; 3]) {
        self.quad(
            [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
            [0.0, 0.0, 1.0],
        );
        self.quad(
            [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
            [0.0, 0.0, -1.0],
        );
        self.quad(
            [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
            [1.0, 0.0, 0.0],
        );
        self.quad(
            [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
            [-1.0, 0.0, 0.0],
        );
        self.quad(
            [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
            [0.0, 1.0, 0.0],
        );
        self.quad(
            [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
            [0.0, -1.0, 0.0],
        );
    }

    fn quad(&mut self, points: [[f32; 3]; 4], normal: [f32; 3]) {
        // Each validated primitive (including the legacy shapes) fits in u16 indices.
        let start = self.positions.len() as u16;
        self.positions.extend(points);
        self.normals.extend([normal; 4]);
        self.uvs
            .extend([[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
        self.indices
            .extend([start, start + 1, start + 2, start, start + 2, start + 3]);
    }

    fn vertex(&mut self, position: [f32; 3], normal: [f32; 3], uv: [f32; 2]) -> u16 {
        let index = self.positions.len() as u16;
        self.positions.push(position);
        self.normals.push(normal);
        self.uvs.push(uv);
        index
    }

    fn round_column(&mut self, radius: f32, height: f32, segments: u16, cone: bool) {
        // Duplicate the side's UV seam; the separate caps keep their normals flat.
        for i in 0..=segments {
            let (sin, cos) = longitude(i, segments);
            let u = f32::from(i) / f32::from(segments);
            let normal = if cone {
                unit([height * cos, radius, height * sin])
            } else {
                [cos, 0.0, sin]
            };
            self.vertex([radius * cos, 0.0, radius * sin], normal, [u, 1.0]);
            let top = if cone { 0.0 } else { radius };
            self.vertex([top * cos, height, top * sin], normal, [u, 0.0]);
        }
        for i in 0..segments {
            let lo = i * 2;
            self.indices.extend([lo, lo + 1, lo + 2]);
            if !cone {
                self.indices.extend([lo + 1, lo + 3, lo + 2]);
            }
        }
        self.cap(radius, 0.0, segments, false);
        if !cone {
            self.cap(radius, height, segments, true);
        }
    }

    fn cap(&mut self, radius: f32, y: f32, segments: u16, top: bool) {
        let normal = [0.0, if top { 1.0 } else { -1.0 }, 0.0];
        let center = self.vertex([0.0, y, 0.0], normal, [0.5, 0.5]);
        for i in 0..segments {
            let (sin, cos) = longitude(i, segments);
            self.vertex(
                [radius * cos, y, radius * sin],
                normal,
                [0.5 + 0.5 * cos, 0.5 + 0.5 * sin],
            );
        }
        for i in 0..segments {
            let current = center + 1 + i;
            let next = center + 1 + (i + 1) % segments;
            self.indices.extend(if top {
                [center, next, current]
            } else {
                [center, current, next]
            });
        }
    }

    fn ellipsoid(&mut self, [rx, ry, rz]: [f32; 3], segments: u16, rings: u16) {
        for ring in 0..=rings {
            let v = f32::from(ring) / f32::from(rings);
            let (radial, vertical) = match ring {
                0 => (0.0, -1.0),
                r if r == rings => (0.0, 1.0),
                _ => {
                    let (sin, cos) = (PI * v).sin_cos();
                    (sin, -cos)
                }
            };
            for i in 0..=segments {
                let (sin, cos) = longitude(i, segments);
                let x = radial * cos;
                let z = radial * sin;
                // Normals are the inverse-scaled sphere normals, not the radii-scaled positions.
                self.vertex(
                    [rx * x, ry * (1.0 + vertical), rz * z],
                    unit([x / rx, vertical / ry, z / rz]),
                    [f32::from(i) / f32::from(segments), 1.0 - v],
                );
            }
        }
        let stride = segments + 1;
        for ring in 0..rings {
            for i in 0..segments {
                let lo = ring * stride + i;
                let hi = lo + stride;
                // One triangle per segment at the poles rather than a collapsed quad.
                if ring + 1 < rings {
                    self.indices.extend([lo, hi, hi + 1]);
                }
                if ring > 0 {
                    self.indices.extend([lo, hi + 1, lo + 1]);
                }
            }
        }
    }

    fn transform(&mut self, translation: [f32; 3], rotation_degrees: [f32; 3]) {
        let [(sx, cx), (sy, cy), (sz, cz)] = rotation_degrees.map(|a| a.to_radians().sin_cos());
        let rotate = |[x, y, z]: [f32; 3]| {
            let (y, z) = (cx * y - sx * z, sx * y + cx * z);
            let (x, z) = (cy * x + sy * z, -sy * x + cy * z);
            [cz * x - sz * y, sz * x + cz * y, z]
        };
        for position in &mut self.positions {
            let rotated = rotate(*position);
            for i in 0..3 {
                position[i] = rotated[i] + translation[i];
            }
        }
        for normal in &mut self.normals {
            *normal = rotate(*normal);
        }
    }
}

fn longitude(i: u16, segments: u16) -> (f32, f32) {
    (TAU * f32::from(i % segments) / f32::from(segments)).sin_cos()
}

fn unit(vector: [f32; 3]) -> [f32; 3] {
    let length = vector.into_iter().map(|v| v * v).sum::<f32>().sqrt();
    vector.map(|v| v / length)
}

#[derive(Default)]
struct GlbBuilder {
    binary: Vec<u8>,
    primitives: Vec<Value>,
    materials: Vec<Value>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl GlbBuilder {
    fn push(&mut self, mesh: &Mesh, material: PbrMaterial) {
        // The previous primitive's u16 indices can end on a two-byte boundary.
        self.binary.resize(self.binary.len().next_multiple_of(4), 0);
        let position_offset = self.binary.len();
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in &mesh.positions {
            for i in 0..3 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
                self.binary.extend(p[i].to_le_bytes());
            }
        }
        let normal_offset = self.binary.len();
        for n in mesh.normals.iter().flatten() {
            self.binary.extend(n.to_le_bytes());
        }
        let uv_offset = self.binary.len();
        for uv in mesh.uvs.iter().flatten() {
            self.binary.extend(uv.to_le_bytes());
        }
        let index_offset = self.binary.len();
        for i in &mesh.indices {
            self.binary.extend(i.to_le_bytes());
        }

        let position = self.views.len();
        let normal = position + 1;
        let uv = position + 2;
        let index = position + 3;
        self.views.extend([
            json!({"buffer":0,"byteOffset":position_offset,"byteLength":normal_offset-position_offset,"target":34962}),
            json!({"buffer":0,"byteOffset":normal_offset,"byteLength":uv_offset-normal_offset,"target":34962}),
            json!({"buffer":0,"byteOffset":uv_offset,"byteLength":index_offset-uv_offset,"target":34962}),
            json!({"buffer":0,"byteOffset":index_offset,"byteLength":self.binary.len()-index_offset,"target":34963}),
        ]);
        self.accessors.extend([
            json!({"bufferView":position,"componentType":5126,"count":mesh.positions.len(),"type":"VEC3","min":min,"max":max}),
            json!({"bufferView":normal,"componentType":5126,"count":mesh.normals.len(),"type":"VEC3"}),
            json!({"bufferView":uv,"componentType":5126,"count":mesh.uvs.len(),"type":"VEC2"}),
            json!({"bufferView":index,"componentType":5123,"count":mesh.indices.len(),"type":"SCALAR"}),
        ]);

        let material_index = self.materials.len();
        self.materials.push(json!({
            "pbrMetallicRoughness":{"baseColorFactor":material.base_color,"metallicFactor":material.metallic,"roughnessFactor":material.roughness},
            "alphaMode":if material.base_color[3] < 1.0 { "BLEND" } else { "OPAQUE" }
        }));
        self.primitives.push(json!({
            "attributes":{"POSITION":position,"NORMAL":normal,"TEXCOORD_0":uv},
            "indices":index,"material":material_index,"mode":4
        }));
    }

    fn finish(self, name: &str) -> Result<Vec<u8>, ContentError> {
        let mut binary = self.binary;
        let mut text = serde_json::to_vec(&json!({
            "asset": {"version":"2.0","generator":"Arcana Content"},
            "scene":0, "scenes":[{"nodes":[0]}], "nodes":[{"name":name,"mesh":0}],
            "meshes":[{"name":name,"primitives":self.primitives}],
            "materials":self.materials,
            "buffers":[{"byteLength":binary.len()}],
            "bufferViews":self.views,
            "accessors":self.accessors
        }))
        .map_err(|err| invalid("geometry JSON", err.to_string()))?;
        text.resize(text.len().next_multiple_of(4), b' ');
        binary.resize(binary.len().next_multiple_of(4), 0);
        let mut glb = b"glTF".to_vec();
        glb.extend(2_u32.to_le_bytes());
        glb.extend(((28 + text.len() + binary.len()) as u32).to_le_bytes());
        glb.extend((text.len() as u32).to_le_bytes());
        glb.extend(b"JSON");
        glb.extend(text);
        glb.extend((binary.len() as u32).to_le_bytes());
        glb.extend(b"BIN\0");
        glb.extend(binary);
        Ok(glb)
    }
}
