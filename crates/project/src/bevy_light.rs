//! Bounded, shadow-free lights authored on scene entities.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyLight";
pub const MAX_LIGHTS: usize = 8;
pub const DESCRIBE: &str = r#"BevyLight: one per entity, max 8 per scene, no shadows. Transform sets position; spot/directional shine along local -Z. Only kind required; color defaults to white (sRGB 0..1). Examples show other defaults:
{"kind":"point","color":[1,0.6,0.3],"intensity":1000000,"range":20}
{"kind":"spot","inner_degrees":0,"outer_degrees":45}
{"kind":"directional","illuminance":10000}
Point/spot: intensity 0..10000000 lumens, range 0.1..1000 m. Spot cone half-angles: outer 1..89 degrees, 0 <= inner < outer. Directional: illuminance 0..150000 lux."#;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Light {
    Point {
        #[serde(default = "white")]
        color: [f64; 3],
        #[serde(default = "intensity")]
        intensity: f64,
        #[serde(default = "range")]
        range: f64,
    },
    Spot {
        #[serde(default = "white")]
        color: [f64; 3],
        #[serde(default = "intensity")]
        intensity: f64,
        #[serde(default = "range")]
        range: f64,
        #[serde(default)]
        inner_degrees: f64,
        #[serde(default = "outer_degrees")]
        outer_degrees: f64,
    },
    Directional {
        #[serde(default = "white")]
        color: [f64; 3],
        #[serde(default = "illuminance")]
        illuminance: f64,
    },
}

fn white() -> [f64; 3] {
    [1.0; 3]
}

fn intensity() -> f64 {
    1_000_000.0
}

fn range() -> f64 {
    20.0
}

fn outer_degrees() -> f64 {
    45.0
}

fn illuminance() -> f64 {
    10_000.0
}

impl Light {
    pub fn from_data(data: &Value) -> Option<Self> {
        // Check JSON numbers before narrowing them to Bevy's f32 fields.
        let light = Self::deserialize(data).ok()?;
        let (color, valid) = match light {
            Self::Point {
                color,
                intensity,
                range,
            }
            | Self::Spot {
                color,
                intensity,
                range,
                ..
            } => (
                color,
                (0.0..=10_000_000.0).contains(&intensity) && (0.1..=1000.0).contains(&range),
            ),
            Self::Directional { color, illuminance } => {
                (color, (0.0..=150_000.0).contains(&illuminance))
            }
        };
        if let Self::Spot {
            inner_degrees,
            outer_degrees,
            ..
        } = light
        {
            if !(1.0..=89.0).contains(&outer_degrees)
                || inner_degrees < 0.0
                || (inner_degrees as f32).to_radians() >= (outer_degrees as f32).to_radians()
            {
                return None;
            }
        }
        (valid && color.iter().all(|v| (0.0..=1.0).contains(v))).then_some(light)
    }
}

pub fn valid(data: &Value) -> bool {
    Light::from_data(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn examples_and_limits_are_accepted() {
        for example in DESCRIBE.lines().filter(|line| line.starts_with('{')) {
            assert!(valid(&serde_json::from_str(example).unwrap()));
        }
        assert!(valid(&json!({"kind":"point","intensity":0,"range":0.1})));
        assert!(valid(
            &json!({"kind":"spot","intensity":10000000,"range":1000,
            "inner_degrees":88,"outer_degrees":89})
        ));
        assert!(valid(&json!({"kind":"directional","illuminance":150000})));
    }

    #[test]
    fn rejects_ambiguous_or_out_of_bounds_data() {
        for bad in [
            json!({}),
            json!({"kind":"sun"}),
            json!({"kind":"point","shadow_maps_enabled":true}),
            json!({"kind":"point","outer_degrees":30}),
            json!({"kind":"directional","range":1}),
            json!({"kind":"spot","color":[1,0]}),
            json!({"kind":"point","color":[1.00000001,1,1]}),
            json!({"kind":"point","intensity":-1}),
            json!({"kind":"spot","intensity":10000001}),
            json!({"kind":"spot","range":0}),
            json!({"kind":"point","range":1001}),
            json!({"kind":"directional","illuminance":150001}),
            json!({"kind":"spot","inner_degrees":-1}),
            json!({"kind":"spot","outer_degrees":90}),
            json!({"kind":"spot","inner_degrees":30,"outer_degrees":30}),
            json!({"kind":"spot","inner_degrees":40,"outer_degrees":30}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
    }
}
