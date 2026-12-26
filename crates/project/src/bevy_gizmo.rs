//! Local-space debug drawing. The project format does not depend on Bevy.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyGizmo";
pub const DESCRIBE: &str = r#"BevyGizmo: native wire drawing in Transform local space, no physics. Choose kind and its fields: line or arrow (start,end XYZ; line optional end_color), ray (start,vector), axes (length, RGB axes), cross (half_size), polyline (points: 2..256 XYZ, optional closed), bezier (points: four XYZ cubic controls), grid (cells:[x,z] 1..128, spacing), grid_3d (cells:[x,y,z] 1..16, spacing), rect (size:[x,z]), ellipse (radii:[x,z]), circle or sphere (radius), arc (radius, angle_degrees ±360), cuboid (size:XYZ), cylinder/cone/capsule (radius,height), torus (inner_radius,outer_radius). Flat shapes use XZ. Positive dimensions; optional color sRGB [r,g,b] 0..1, width 0.1..32 pixels, style solid|dashed|dotted, speed ±100 cycles/sec for animated dashes/dots. Example: {"kind":"arrow","start":[0,0,0],"end":[0,2,0],"color":[0,1,1],"style":"dashed","speed":1}"#;

type Point = [f32; 3];

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct GizmoSpec {
    #[serde(flatten)]
    pub shape: Shape,
    #[serde(default = "white")]
    pub color: [f32; 3],
    #[serde(default = "default_width")]
    pub width: f32,
    #[serde(default)]
    pub style: Style,
    #[serde(default)]
    pub speed: f32,
}

fn white() -> [f32; 3] {
    [1.; 3]
}

fn default_width() -> f32 {
    2.
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

// Keep the parameters on their own variants so a typo or an irrelevant
// parameter fails validation rather than silently producing the wrong drawing.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Text {
        text: String,
        size: f32,
        #[serde(default)]
        anchor: [f32; 2],
    },
    Line {
        start: Point,
        end: Point,
        end_color: Option<[f32; 3]>,
    },
    Arrow {
        start: Point,
        end: Point,
    },
    Ray {
        start: Point,
        vector: Point,
    },
    Axes {
        length: f32,
    },
    Cross {
        half_size: f32,
    },
    Polyline {
        points: Vec<Point>,
        #[serde(default)]
        closed: bool,
    },
    Bezier {
        points: [Point; 4],
    },
    Grid {
        cells: [u32; 2],
        spacing: f32,
    },
    #[serde(rename = "grid_3d")]
    Grid3d {
        cells: [u32; 3],
        spacing: f32,
    },
    Rect {
        size: [f32; 2],
    },
    Ellipse {
        radii: [f32; 2],
    },
    Circle {
        radius: f32,
    },
    Arc {
        radius: f32,
        angle_degrees: f32,
    },
    Sphere {
        radius: f32,
    },
    Cuboid {
        size: Point,
    },
    Cylinder {
        radius: f32,
        height: f32,
    },
    Cone {
        radius: f32,
        height: f32,
    },
    Capsule {
        radius: f32,
        height: f32,
    },
    Torus {
        inner_radius: f32,
        outer_radius: f32,
    },
}

fn color_ok(color: [f32; 3]) -> bool {
    color.into_iter().all(|v| (0.0..=1.0).contains(&v))
}

fn dimension(v: f32) -> bool {
    (0.0001..=100_000.).contains(&v)
}

fn point(p: &Point) -> bool {
    p.iter().all(|v| v.abs() <= 100_000.)
}

impl Shape {
    fn valid(&self) -> bool {
        use Shape::*;
        match self {
            Text { text, size, anchor } => {
                !text.trim().is_empty()
                    && text.len() <= 512
                    && text.bytes().all(|b| matches!(b, b'\n' | b'\t' | 32..=126))
                    && (0.001..=1000.).contains(size)
                    && anchor.iter().all(|x| (-0.5..=0.5).contains(x))
            }
            Line {
                start,
                end,
                end_color,
            } => point(start) && point(end) && start != end && end_color.is_none_or(color_ok),
            // Bevy normalizes the shaft to construct the arrowhead.
            Arrow { start, end } => {
                point(start)
                    && point(end)
                    && start.iter().zip(end).any(|(a, b)| (a - b).abs() >= 1e-6)
            }
            Ray { start, vector } => point(start) && point(vector) && *vector != [0.; 3],
            Axes { length } => dimension(*length),
            Cross { half_size } => dimension(*half_size),
            Polyline { points, closed } => {
                let min = if *closed { 3 } else { 2 };
                (min..=256).contains(&points.len())
                    && points.iter().all(point)
                    && points.windows(2).all(|pair| pair[0] != pair[1])
                    && (!closed || points.first() != points.last())
            }
            Bezier { points } => points.iter().all(point) && points.iter().any(|p| *p != points[0]),
            Grid { cells, spacing } => {
                dimension(*spacing) && cells.iter().all(|n| (1..=128).contains(n))
            }
            Grid3d { cells, spacing } => {
                dimension(*spacing) && cells.iter().all(|n| (1..=16).contains(n))
            }
            Rect { size } | Ellipse { radii: size } => size.iter().copied().all(dimension),
            Circle { radius } | Sphere { radius } => dimension(*radius),
            Arc {
                radius,
                angle_degrees,
            } => dimension(*radius) && (0.001..=360.).contains(&angle_degrees.abs()),
            Cuboid { size } => size.iter().copied().all(dimension),
            Cylinder { radius, height } | Cone { radius, height } | Capsule { radius, height } => {
                dimension(*radius) && dimension(*height)
            }
            Torus {
                inner_radius,
                outer_radius,
            } => {
                dimension(*inner_radius) && dimension(*outer_radius) && inner_radius < outer_radius
            }
        }
    }
}

pub fn parse(data: &Value) -> Option<GizmoSpec> {
    data.get("kind")?.as_str()?;
    if data.get("style").is_some_and(|v| !v.is_string())
        || data
            .get("points")
            .is_some_and(|v| v.as_array().is_none_or(|points| points.len() > 256))
    {
        return None;
    }
    let spec = GizmoSpec::deserialize(data).ok()?;
    (color_ok(spec.color)
        && (0.1..=32.).contains(&spec.width)
        && spec.speed.abs() <= 100.
        && (spec.speed == 0. || spec.style != Style::Solid)
        && spec.shape.valid())
    .then_some(spec)
}

pub fn valid(data: &Value) -> bool {
    parse(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn description_example_and_defaults_parse() {
        let example = DESCRIBE.split_once("Example: ").unwrap().1;
        let spec = parse(&serde_json::from_str(example).unwrap()).unwrap();
        assert_eq!(spec.style, Style::Dashed);
        assert_eq!(spec.speed, 1.);
        let axes = parse(&json!({"kind":"axes","length":2})).unwrap();
        assert_eq!(axes.color, [1.; 3]);
        assert_eq!(axes.style, Style::Solid);
        assert_eq!(axes.speed, 0.);
    }

    #[test]
    fn accepts_gradients_curves_and_bounded_grids() {
        for data in [
            json!({"kind":"line","start":[0,0,0],"end":[0,1,0],"end_color":[0,1,1]}),
            json!({"kind":"bezier","points":[[0,0,0],[1,1,0],[2,1,0],[3,0,0]]}),
            json!({"kind":"grid","cells":[128,1],"spacing":0.25}),
            json!({"kind":"grid_3d","cells":[16,16,16],"spacing":1}),
            json!({"kind":"arc","angle_degrees":-90,"radius":1,"style":"dotted","speed":-2}),
        ] {
            assert!(valid(&data), "{data}");
        }
    }

    #[test]
    fn rejects_invalid_or_unbounded_draws() {
        for data in [
            json!({}),
            json!({"kind":"unknown"}),
            json!({"kind":"sphere","radius":1,"size":3}),
            json!({"kind":"sphere","radius":1e100}),
            json!({"kind":"sphere","radius":1,"width":0}),
            json!({"kind":"sphere","radius":1,"speed":1}),
            json!({"kind":"sphere","radius":1,"color":[0,2,0]}),
            json!({"kind":"sphere","radius":1,"style":{"solid":null}}),
            json!({"kind":"arrow","start":[0,0,0],"end":[0,0,0]}),
            json!({"kind":"grid","cells":[0,1],"spacing":1}),
            json!({"kind":"grid_3d","cells":[17,16,16],"spacing":1}),
            json!({"kind":"bezier","points":[[0,0,0],[0,1,0]]}),
            json!({"kind":"polyline","points":[[0,0,0],[1,1,1]],"closed":true}),
            json!({"kind":"polyline","points":vec![[0;3];257]}),
            json!({"kind":"torus","inner_radius":2,"outer_radius":1}),
        ] {
            assert!(!valid(&data), "{data}");
        }
    }
}
