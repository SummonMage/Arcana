//! Pixel-space mesh drawings, distinct from UI sprites and PBR primitives.
use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyMesh2d";
pub const DESCRIPTION: &str = r#"BevyMesh2d {"shape":"rectangle","color":[0.5,0.0,0.5,1.0]}. Transform translation and scale use screen-centered pixels (Y up). Shapes: rectangle, circle, sector, segment, ellipse, annulus, capsule, rhombus, hexagon, triangle, star. Set ring=true for a hollow profile except star/annulus. Optional texture is a relative project PNG. alpha_mode: opaque, blend, mask. corners is a list of four linear RGBA colors for a filled rectangle."#;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Rectangle,
    Circle,
    Sector,
    Segment,
    Ellipse,
    Annulus,
    Capsule,
    Rhombus,
    Hexagon,
    Triangle,
    Line,
    Polyline,
    Star,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alpha {
    Opaque,
    Mask,
    #[default]
    Blend,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flat {
    pub shape: Shape,
    pub color: [f32; 4],
    #[serde(default)]
    pub ring: bool,
    pub turns: Option<f32>,
    #[serde(default)]
    pub alpha_mode: Alpha,
    pub texture: Option<String>,
    pub corners: Option<[[f32; 4]; 4]>,
}

pub fn parse(data: &Value) -> Option<Flat> {
    let spec: Flat = serde_json::from_value(data.clone()).ok()?;
    let color = |rgba: &[f32; 4]| rgba.iter().all(|v| (0.0..=1.0).contains(v));
    (color(&spec.color)
        && spec.turns.is_none_or(|turns| {
            matches!(spec.shape, Shape::Sector | Shape::Segment)
                && !spec.ring && (0.01..=1.).contains(&turns)
        })
        && !(spec.ring && matches!(spec.shape, Shape::Star | Shape::Annulus | Shape::Line | Shape::Polyline))
        && spec.corners.as_ref().is_none_or(|corners| {
            !spec.ring && spec.shape == Shape::Rectangle && corners.iter().all(color)
        })
        && spec.texture.as_ref().is_none_or(|path| {
            path.ends_with(".png")
                && path.len() <= 240
                && path.split('/').all(|part| {
                    !part.is_empty()
                        && !part.starts_with('.')
                        && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                })
        }))
    .then_some(spec)
}

pub fn valid(data: &Value) -> bool {
    parse(data).is_some()
}

#[test]
fn validate_flat_materials_and_paths() {
    use serde_json::json;
    let mut spec = json!({"shape":"rectangle","color":[1,1,1,1],"texture":"branding/icon.png"});
    assert!(valid(&spec));
    for path in ["../a.png", "a/../a.png", "/a.png", "a.png#asset", "a\\b.png"] {
        spec["texture"] = json!(path);
        assert!(!valid(&spec));
    }
    spec["texture"] = Value::Null;
    spec["corners"] = json!(([[0., 0., 0., 1.]; 4]));
    assert!(valid(&spec));
    spec["shape"] = json!("circle");
    assert!(!valid(&spec));
}
