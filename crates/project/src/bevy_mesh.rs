//! Native primitive geometry and its inline PBR material, independent of Bevy.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyMesh";
pub const DESCRIBE: &str = r#"BevyMesh: required shape cuboid|sphere|plane|cylinder|cone|frustum|capsule|torus|tetrahedron. Centered unit bounds (plane is XZ); size with Transform.scale. Optional color and emissive are sRGB [r,g,b] in 0..1; metallic, roughness, reflectance, alpha 0..1; emissive_strength 0..1000; unlit and double_sided booleans. Example: {"shape":"sphere","color":[0.8,0.2,0.1],"metallic":0.9,"roughness":0.2}"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Cuboid,
    Sphere,
    Plane,
    Cylinder,
    Cone,
    Frustum,
    Capsule,
    Torus,
    Tetrahedron,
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
    #[serde(default)]
    pub emissive: [f64; 3],
    #[serde(default = "one")]
    pub emissive_strength: f64,
    #[serde(default = "one")]
    pub alpha: f64,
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
        let spec = Self::deserialize(data).ok()?;
        let unit = [spec.metallic, spec.roughness, spec.reflectance, spec.alpha];
        (unit
            .into_iter()
            .chain(spec.color)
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
        assert_eq!(spec.metallic, 0.0);
        assert_eq!(spec.emissive, [0.0; 3]);
        assert!(!spec.unlit && !spec.double_sided);
        assert!(valid(&json!({
            "shape": "plane", "alpha": 0, "metallic": 1, "roughness": 0,
            "reflectance": 1, "emissive": [0, 0.5, 1], "emissive_strength": 1000
        })));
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
            json!({"shape": "sphere", "emissive_strength": 1001}),
            json!({"shape": "sphere", "double_sided": 1}),
            json!({"shape": "sphere", "unlit": "false"}),
        ] {
            assert!(!valid(&data), "{data}");
        }
    }
}
