//! Bounded lights and optional shadow maps authored on scene entities.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyLight";
pub const MAX_LIGHTS: usize = 8;
pub const DESCRIBE: &str = r#"BevyLight: one per entity, max 8 per scene. Transform sets position; spot/directional/rect shine along local -Z. Only kind required; color defaults to white (sRGB 0..1), show_gizmo to false.
{"kind":"point","color":[1,0.6,0.3],"intensity":1000000,"range":20,"radius":0.3,"show_gizmo":true}
{"kind":"spot","inner_degrees":0,"outer_degrees":45,"shadow_maps_enabled":true,"shadow_depth_bias":0.02,"shadow_normal_bias":1.8,"shadow_map_near_z":0.1}
{"kind":"directional","illuminance":10000,"shadow_maps_enabled":true,"cascades":{"num_cascades":4,"minimum_distance":0.1,"first_cascade_far_bound":10,"maximum_distance":150,"overlap_proportion":0.2}}
{"kind":"rect","width":2,"height":0.5,"intensity":50000,"range":10}
Point/spot/rect: intensity 0..10000000 lumens (default 1000000), range 0.1..1000 m (20). Rect width/height 0.001..1000 m (1). Point/spot radius 0..range (0), shadow_map_near_z 0.001..range (0.1; strictly below range with shadows). Spot cone half-angles: outer 1..89 degrees, 0 <= inner < outer.
Point/spot/directional: shadow_maps_enabled defaults false; shadow_depth_bias and shadow_normal_bias 0..10 (point 0.08/0.6, others 0.02/1.8); affects_lightmapped_mesh_diffuse defaults true.
Directional: illuminance 0..150000 lux. Optional cascades as above (defaults): 1..4, 0 <= minimum_distance < maximum_distance; maximum_distance and first_cascade_far_bound 0.001..10000 m; first_cascade_far_bound strictly between near and far for multiple cascades, overlap_proportion in [0,1)."#;

/// Matches Bevy's desktop CascadeShadowConfigBuilder defaults and constraints.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cascades {
    pub num_cascades: usize,
    pub minimum_distance: f64,
    pub maximum_distance: f64,
    pub first_cascade_far_bound: f64,
    pub overlap_proportion: f64,
}

impl Default for Cascades {
    fn default() -> Self {
        Self {
            num_cascades: 4,
            minimum_distance: 0.1,
            maximum_distance: 150.0,
            first_cascade_far_bound: 10.0,
            overlap_proportion: 0.2,
        }
    }
}

impl Cascades {
    pub fn valid(self) -> bool {
        // The builder asserts these inequalities after narrowing to f32.
        let near = self.minimum_distance as f32;
        let far = self.maximum_distance as f32;
        let first = self.first_cascade_far_bound as f32;
        (1..=4).contains(&self.num_cascades)
            && self.minimum_distance >= 0.0
            && (0.001..=10_000.0).contains(&self.maximum_distance)
            && near < far
            && (0.001..=10_000.0).contains(&self.first_cascade_far_bound)
            && (self.num_cascades == 1 || (near < first && first < far))
            && self.overlap_proportion >= 0.0
            && (self.overlap_proportion as f32) < 1.0
    }
}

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
        #[serde(default)]
        radius: f64,
        #[serde(default)]
        shadow_maps_enabled: bool,
        #[serde(default = "point_depth_bias")]
        shadow_depth_bias: f64,
        #[serde(default = "point_normal_bias")]
        shadow_normal_bias: f64,
        #[serde(default = "near_z")]
        shadow_map_near_z: f64,
        #[serde(default = "enabled")]
        affects_lightmapped_mesh_diffuse: bool,
        #[serde(default)]
        show_gizmo: bool,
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
        #[serde(default)]
        radius: f64,
        #[serde(default)]
        shadow_maps_enabled: bool,
        #[serde(default = "depth_bias")]
        shadow_depth_bias: f64,
        #[serde(default = "normal_bias")]
        shadow_normal_bias: f64,
        #[serde(default = "near_z")]
        shadow_map_near_z: f64,
        #[serde(default = "enabled")]
        affects_lightmapped_mesh_diffuse: bool,
        #[serde(default)]
        show_gizmo: bool,
    },
    Directional {
        #[serde(default = "white")]
        color: [f64; 3],
        #[serde(default = "illuminance")]
        illuminance: f64,
        #[serde(default)]
        shadow_maps_enabled: bool,
        #[serde(default = "depth_bias")]
        shadow_depth_bias: f64,
        #[serde(default = "normal_bias")]
        shadow_normal_bias: f64,
        #[serde(default = "enabled")]
        affects_lightmapped_mesh_diffuse: bool,
        #[serde(default)]
        cascades: Cascades,
        #[serde(default)]
        show_gizmo: bool,
    },
    Rect {
        #[serde(default = "white")]
        color: [f64; 3],
        #[serde(default = "intensity")]
        intensity: f64,
        #[serde(default = "range")]
        range: f64,
        #[serde(default = "size")]
        width: f64,
        #[serde(default = "size")]
        height: f64,
        #[serde(default)]
        show_gizmo: bool,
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

fn point_depth_bias() -> f64 {
    0.08
}

fn point_normal_bias() -> f64 {
    0.6
}

fn depth_bias() -> f64 {
    0.02
}

fn normal_bias() -> f64 {
    1.8
}

fn near_z() -> f64 {
    0.1
}

fn size() -> f64 {
    1.0
}

fn enabled() -> bool {
    true
}

fn valid_local(intensity: f64, range: f64) -> bool {
    (0.0..=10_000_000.0).contains(&intensity) && (0.1..=1000.0).contains(&range)
}

fn valid_biases(depth: f64, normal: f64) -> bool {
    (0.0..=10.0).contains(&depth) && (0.0..=10.0).contains(&normal)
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
                radius,
                shadow_maps_enabled,
                shadow_depth_bias,
                shadow_normal_bias,
                shadow_map_near_z,
                ..
            }
            | Self::Spot {
                color,
                intensity,
                range,
                radius,
                shadow_maps_enabled,
                shadow_depth_bias,
                shadow_normal_bias,
                shadow_map_near_z,
                ..
            } => (
                color,
                valid_local(intensity, range)
                    && (0.0..=range).contains(&radius)
                    && valid_biases(shadow_depth_bias, shadow_normal_bias)
                    && (0.001..=range).contains(&shadow_map_near_z)
                    && (!shadow_maps_enabled || (shadow_map_near_z as f32) < range as f32),
            ),
            Self::Directional {
                color,
                illuminance,
                shadow_depth_bias,
                shadow_normal_bias,
                cascades,
                ..
            } => (
                color,
                (0.0..=150_000.0).contains(&illuminance)
                    && valid_biases(shadow_depth_bias, shadow_normal_bias)
                    && cascades.valid(),
            ),
            Self::Rect {
                color,
                intensity,
                range,
                width,
                height,
                ..
            } => (
                color,
                valid_local(intensity, range)
                    && (0.001..=1000.0).contains(&width)
                    && (0.001..=1000.0).contains(&height),
            ),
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
        // A single cascade doesn't use the first bound (default 10 m).
        assert!(valid(&json!({
            "kind":"directional","shadow_maps_enabled":true,
            "cascades":{"num_cascades":1,"maximum_distance":5}
        })));
    }

    #[test]
    fn rejects_ambiguous_or_out_of_bounds_data() {
        for bad in [
            json!({}),
            json!({"kind":"sun"}),
            json!({"kind":"point","shadow_maps_enabled":1}),
            json!({"kind":"point","radius":-0.1}),
            json!({"kind":"spot","range":5,"radius":6}),
            json!({"kind":"point","shadow_normal_bias":-0.01}),
            json!({"kind":"directional","shadow_depth_bias":10.1}),
            json!({"kind":"point","shadow_map_near_z":0}),
            json!({"kind":"spot","shadow_map_near_z":1.0,"range":1.00000001,"shadow_maps_enabled":true}),
            json!({"kind":"rect","width":0}),
            json!({"kind":"rect","height":1001}),
            json!({"kind":"rect","shadow_maps_enabled":true}),
            json!({"kind":"spot","cascades":{}}),
            json!({"kind":"directional","radius":1}),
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

    #[test]
    fn rejects_degenerate_cascades_including_after_f32_rounding() {
        for cascades in [
            json!({"num_cascades":0}),
            json!({"num_cascades":5}),
            json!({"minimum_distance":-1}),
            json!({"minimum_distance":10}),
            json!({"maximum_distance":9}),
            json!({"num_cascades":1,"maximum_distance":0.100000001}),
            json!({"first_cascade_far_bound":149.9999999}),
            json!({"overlap_proportion":0.9999999999}),
            json!({"overlap_proportion":-0.1}),
            json!({"count":3}),
        ] {
            let value = json!({"kind":"directional","cascades":cascades});
            assert!(!valid(&value), "{value}");
        }
    }
}
