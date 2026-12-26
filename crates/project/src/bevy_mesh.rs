//! Native primitive geometry and its inline PBR material, independent of Bevy.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyMesh";
pub const PARENT: &str = "BevyMeshParent";
pub const PARENT_DESCRIBE: &str = r#"BevyMeshParent: {"id":"base"} uses an earlier BevyMesh entity as parent. Child Transform is local to that mesh."#;

pub fn parent_id(data: &Value) -> Option<&str> {
    let object = data.as_object()?;
    let id = object.get("id")?.as_str()?;
    (object.len() == 1 && !id.trim().is_empty()).then_some(id)
}

pub fn parent(entity: &crate::Entity) -> Option<&str> {
    entity.components.iter().find(|c| c.kind == PARENT).and_then(|c| parent_id(&c.data))
}
pub const DESCRIBE: &str = r#"BevyMesh: required shape cuboid|sphere|ico_sphere|plane|circle|cylinder|cone|frustum|capsule|torus|tetrahedron|extruded_triangle|extruded_rhombus|extruded_pentagon|extruded_hexagon|extruded_capsule|extruded_annulus|extruded_sector|extruded_segment|rectangle_frame|capsule_frame|hexagon_frame. Centered unit bounds (plane is XZ; circle is XY; extrusions and frames extend along Z); size with Transform.scale. Optional color, emissive and specular_tint are sRGB [r,g,b] in 0..1; metallic, roughness, reflectance, clearcoat, clearcoat_roughness, alpha 0..1; alpha_mode auto|opaque|blend|mask|premultiplied|alpha_to_coverage|add|multiply (auto blends when alpha < 1); alpha_cutoff 0..1 (mask only, default 0.5); emissive_strength 0..1000; unlit and double_sided booleans. Example: {"shape":"extruded_hexagon","color":[0.8,0.2,0.1],"metallic":0.9,"roughness":0.2,"clearcoat":1}"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Cuboid,
    Sphere,
    IcoSphere,
    Plane,
    Cylinder,
    Circle,
    Cone,
    #[serde(alias = "conical_frustum")]
    Frustum,
    Capsule,
    Torus,
    Tetrahedron,
    ExtrudedTriangle,
    #[serde(alias = "rhombus")]
    ExtrudedRhombus,
    ExtrudedPentagon,
    ExtrudedHexagon,
    ExtrudedCapsule,
    ExtrudedAnnulus,
    ExtrudedSector,
    ExtrudedSegment,
    RectangleFrame,
    CapsuleFrame,
    HexagonFrame,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshAlpha {
    #[default]
    Auto,
    Opaque,
    Blend,
    Mask,
    Premultiplied,
    AlphaToCoverage,
    Add,
    Multiply,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshSpec {
    pub shape: Shape,
    #[serde(default = "white")]
    pub color: [f64; 3],
    #[serde(default)]
    pub metallic: f64,
    #[serde(default = "half")]
    pub roughness: f64,
    #[serde(default = "half")]
    pub reflectance: f64,
    #[serde(default = "white")]
    pub specular_tint: [f64; 3],
    #[serde(default)]
    pub clearcoat: f64,
    #[serde(default = "half")]
    pub clearcoat_roughness: f64,
    #[serde(default)]
    pub emissive: [f64; 3],
    #[serde(default = "one")]
    pub emissive_strength: f64,
    #[serde(default = "one")]
    pub alpha: f64,
    #[serde(default)]
    pub alpha_mode: MeshAlpha,
    #[serde(default = "half")]
    pub alpha_cutoff: f64,
    #[serde(default)]
    pub unlit: bool,
    #[serde(default)]
    pub double_sided: bool,
}

fn white() -> [f64; 3] {
    [1.0; 3]
}

fn half() -> f64 {
    0.5
}

fn one() -> f64 {
    1.0
}

impl MeshSpec {
    pub fn parse(data: &Value) -> Option<Self> {
        // Serde also accepts positional structs and externally tagged unit variants.
        // Only the documented object with a string shape is a scene component.
        data.get("shape")?.as_str()?;
        if let Some(mode) = data.get("alpha_mode") {
            mode.as_str()?;
        }
        let spec = Self::deserialize(data).ok()?;
        if data.get("alpha_cutoff").is_some() && spec.alpha_mode != MeshAlpha::Mask {
            return None;
        }
        let unit = [
            spec.metallic,
            spec.roughness,
            spec.reflectance,
            spec.clearcoat,
            spec.clearcoat_roughness,
            spec.alpha,
            spec.alpha_cutoff,
        ];
        (unit
            .into_iter()
            .chain(spec.color)
            .chain(spec.specular_tint)
            .chain(spec.emissive)
            .all(|v| (0.0..=1.0).contains(&v))
            && (0.0..=1000.0).contains(&spec.emissive_strength))
        .then_some(spec)
    }
}

pub fn valid(data: &Value) -> bool {
    MeshSpec::parse(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_opaque_white_and_non_emitting() {
        let spec = MeshSpec::parse(&json!({"shape": "cuboid"})).unwrap();
        assert_eq!(spec.shape, Shape::Cuboid);
        assert_eq!(spec.color, [1.0; 3]);
        assert_eq!(spec.alpha, 1.0);
        assert_eq!(spec.alpha_mode, MeshAlpha::Auto);
        assert_eq!(spec.specular_tint, [1.0; 3]);
        assert_eq!(spec.clearcoat, 0.0);
        assert_eq!(spec.metallic, 0.0);
        assert_eq!(spec.emissive, [0.0; 3]);
        assert!(!spec.unlit && !spec.double_sided);
        assert!(valid(&json!({
            "shape": "plane", "alpha": 0, "metallic": 1, "roughness": 0,
            "reflectance": 1, "emissive": [0, 0.5, 1], "emissive_strength": 1000
        })));
    }

    #[test]
    fn named_profiles_and_mask_default() {
        let spec = MeshSpec::parse(&json!({"shape":"rhombus","alpha_mode":"mask"})).unwrap();
        assert_eq!(spec.shape, Shape::ExtrudedRhombus);
        assert_eq!(spec.alpha_mode, MeshAlpha::Mask);
        assert_eq!(spec.alpha_cutoff, 0.5);
        let spec = MeshSpec::parse(&json!({"shape":"conical_frustum"})).unwrap();
        assert_eq!(spec.shape, Shape::Frustum);
    }

    #[test]
    fn malformed_components_are_rejected_instead_of_silently_defaulted() {
        for data in [
            json!({}),
            json!(["sphere"]),
            json!({"shape": {"sphere": null}}),
            json!({"shape": "unknown"}),
            json!({"shape": "sphere", "radius": 1}),
            json!({"shape": "sphere", "color": [1, 1]}),
            json!({"shape": "sphere", "emissive": [0, 0, 0, 1]}),
            json!({"shape": "sphere", "emissive": [0, 0, -0.1]}),
            json!({"shape": "sphere", "color": [0, 1.00000001, 0]}),
            json!({"shape": "sphere", "roughness": -1}),
            json!({"shape": "sphere", "metallic": "1"}),
            json!({"shape": "sphere", "reflectance": 2}),
            json!({"shape": "sphere", "alpha": null}),
            json!({"shape": "sphere", "alpha_mode": "invalid"}),
            json!({"shape": "sphere", "alpha_mode": {"mask": null}}),
            json!({"shape": "sphere", "alpha_mode": "mask", "alpha_cutoff": 1.1}),
            json!({"shape": "sphere", "alpha_mode": "add", "alpha_cutoff": 0.4}),
            json!({"shape": "sphere", "clearcoat": -0.1}),
            json!({"shape": "sphere", "clearcoat_roughness": "smooth"}),
            json!({"shape": "sphere", "specular_tint": [0, 1, 1.1]}),
            json!({"shape": "sphere", "emissive_strength": 1001}),
            json!({"shape": "sphere", "double_sided": 1}),
            json!({"shape": "sphere", "unlit": "false"}),
        ] {
            assert!(!valid(&data), "{data}");
        }
    }
}
