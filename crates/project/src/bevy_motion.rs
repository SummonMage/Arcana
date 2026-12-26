//! Optional, composable motion relative to an entity's authored Transform.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyMotion";
pub const DESCRIBE: &str = r#"BevyMotion: any nonempty subset of {"orbit":{"center":[0,0,0],"axis":[0,1,0],"degrees_per_second":30},"spin":{"axis":[0,1,0],"degrees_per_second":90},"bob":{"axis":[0,1,0],"amplitude":0.2,"hz":1},"breathe":{"amplitude":0.1,"hz":0.5},"path":{"points":[[0,0,0],[2,1,0]],"seconds":2,"ease":"sine_in_out","playback":"ping_pong"}}. Path uses 2-128 world offsets from authored position; one-way 0.01-3600 seconds, playback once|loop|ping_pong, easing per segment linear|quad_in|quad_out|sine_in_out|cubic_in_out|smoothstep|bounce_out. Orbit and bob in world space, spin in local space; nonzero axes default to +Y. Signed nonzero speeds up to 3600 deg/s. Positive hz up to 20; positive amplitudes up to 10000 world units (bob) or 0.95 fractional scale (breathe)."#;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub orbit: Option<Orbit>,
    pub spin: Option<Spin>,
    pub bob: Option<Bob>,
    pub breathe: Option<Breathe>,
    pub path: Option<MotionPath>,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionPath {
    pub points: Vec<[f32; 3]>,
    pub seconds: f32,
    #[serde(default)]
    pub ease: Easing,
    #[serde(default)]
    pub playback: Playback,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Playback {
    Once,
    Loop,
    #[default]
    PingPong,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Easing {
    #[default]
    Linear,
    SineInOut,
    QuadIn,
    QuadOut,
    CubicInOut,
    Smoothstep,
    BounceOut,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Orbit {
    pub center: [f32; 3],
    #[serde(default = "up")]
    pub axis: [f32; 3],
    pub degrees_per_second: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spin {
    #[serde(default = "up")]
    pub axis: [f32; 3],
    pub degrees_per_second: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bob {
    #[serde(default = "up")]
    pub axis: [f32; 3],
    pub amplitude: f32,
    pub hz: f32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Breathe {
    pub amplitude: f32,
    pub hz: f32,
}

fn up() -> [f32; 3] {
    [0.0, 1.0, 0.0]
}

fn axis_valid(axis: [f32; 3]) -> bool {
    (1e-12..=1e12).contains(&axis.iter().map(|v| v * v).sum::<f32>())
}

fn positive(value: f32, max: f32) -> bool {
    value > 0.0 && value <= max
}

impl Motion {
    pub fn from_data(data: &Value) -> Option<Self> {
        // Serde also accepts positional structs and explicit null Options.
        let fields = data.as_object()?;
        if fields.is_empty() || !fields.values().all(Value::is_object) {
            return None;
        }
        let motion = Self::deserialize(data).ok()?;
        if let Some(path) = &motion.path {
            if !(2..=128).contains(&path.points.len())
                || !(0.01..=3600.0).contains(&path.seconds)
                || path
                    .points
                    .iter()
                    .flatten()
                    .any(|v| !v.is_finite() || v.abs() > 1e5)
            {
                return None;
            }
        }
        if let Some(orbit) = &motion.orbit {
            if !orbit.center.iter().all(|v| v.abs() <= 1e6)
                || !axis_valid(orbit.axis)
                || !positive(orbit.degrees_per_second.abs(), 3600.0)
            {
                return None;
            }
        }
        if let Some(spin) = &motion.spin {
            if !axis_valid(spin.axis) || !positive(spin.degrees_per_second.abs(), 3600.0) {
                return None;
            }
        }
        if let Some(bob) = &motion.bob {
            if !axis_valid(bob.axis) || !positive(bob.amplitude, 10000.0) || !positive(bob.hz, 20.0)
            {
                return None;
            }
        }
        if let Some(breathe) = &motion.breathe {
            if !positive(breathe.amplitude, 0.95) || !positive(breathe.hz, 20.0) {
                return None;
            }
        }
        Some(motion)
    }
}

pub fn valid(data: &Value) -> bool {
    Motion::from_data(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_individual_and_combined_channels() {
        let spin = json!({"spin":{"degrees_per_second":-3600}});
        assert_eq!(Motion::from_data(&spin).unwrap().spin.unwrap().axis, up());
        assert!(valid(&json!({
            "orbit":{"center":[0,0,0],"axis":[2,0,0],"degrees_per_second":30},
            "spin":{"degrees_per_second":90},
            "bob":{"amplitude":0.2,"hz":1},
            "breathe":{"amplitude":0.95,"hz":20}
        })));
    }

    #[test]
    fn rejects_malformed_or_unbounded_motion() {
        for data in [
            json!({}),
            json!([]),
            json!({"rotate":{"degrees_per_second":1}}),
            json!({"spin":{"degrees_per_second":1},"bob":null}),
            json!({"spin":[[0,1,0],1]}),
            json!({"spin":{"degrees_per_second":"30"}}),
            json!({"spin":{"degrees_per_second":1,"extra":1}}),
            json!({"spin":{"axis":[0,0,0],"degrees_per_second":1}}),
            json!({"spin":{"degrees_per_second":-3601}}),
            json!({"orbit":{"center":[0,0],"degrees_per_second":1}}),
            json!({"orbit":{"center":[1e40,0,0],"degrees_per_second":1}}),
            json!({"orbit":{"center":[0,0,0],"degrees_per_second":0}}),
            json!({"bob":{"axis":[1e40,0,0],"amplitude":1,"hz":1}}),
            json!({"bob":{"amplitude":-1,"hz":1}}),
            json!({"bob":{"amplitude":1,"hz":21}}),
            json!({"breathe":{"amplitude":1,"hz":1}}),
            json!({"breathe":{"amplitude":0.2,"hz":0}}),
        ] {
            assert!(!valid(&data), "{data}");
        }
    }
}
