//! Scene-wide lens and post-processing overrides for the existing camera.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyCamera";
pub const DESCRIBE: &str = r#"BevyCamera: one per scene, on any entity; overrides the existing camera, not its pose. Any nonempty subset of {"fov_degrees":60,"exposure_ev100":9.7,"tonemapping":"agx","bloom_intensity":0.15}. Vertical perspective FOV 10..150 degrees; EV100 0..18 (higher is darker); bloom 0..1 (0 disables). Tonemapping: linear, reinhard, reinhard_luminance, aces_fitted, agx, tony_mc_mapface, blender_filmic, khronos_pbr_neutral. Omitted fields keep camera defaults."#;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Linear,
    Reinhard,
    ReinhardLuminance,
    AcesFitted,
    Agx,
    TonyMcMapface,
    BlenderFilmic,
    KhronosPbrNeutral,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub fov_degrees: Option<f64>,
    pub exposure_ev100: Option<f64>,
    pub tonemapping: Option<Tone>,
    pub bloom_intensity: Option<f64>,
}

impl Settings {
    pub fn from_data(data: &Value) -> Option<Self> {
        // Reject positional structs, null Options and externally tagged enum objects.
        let fields = data.as_object()?;
        if fields.is_empty() || !fields.values().all(|v| v.is_number() || v.is_string()) {
            return None;
        }
        let settings = Self::deserialize(data).ok()?;
        // Check the original precision before narrowing to Bevy's f32 values.
        (settings
            .fov_degrees
            .is_none_or(|v| (10.0..=150.0).contains(&v))
            && settings
                .exposure_ev100
                .is_none_or(|v| (0.0..=18.0).contains(&v))
            && settings
                .bloom_intensity
                .is_none_or(|v| (0.0..=1.0).contains(&v)))
        .then_some(settings)
    }
}

pub fn valid(data: &Value) -> bool {
    Settings::from_data(data).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn partial_and_full_camera_settings_accept_inclusive_bounds() {
        assert!(valid(
            &json!({"fov_degrees":60,"exposure_ev100":9.7,"tonemapping":"agx","bloom_intensity":0.15})
        ));
        assert!(valid(
            &json!({"fov_degrees":10,"exposure_ev100":0,"bloom_intensity":0})
        ));
        assert!(valid(
            &json!({"fov_degrees":150,"exposure_ev100":18,"bloom_intensity":1})
        ));
        for tone in [
            "linear",
            "reinhard",
            "reinhard_luminance",
            "aces_fitted",
            "agx",
            "tony_mc_mapface",
            "blender_filmic",
            "khronos_pbr_neutral",
        ] {
            assert!(valid(&json!({"tonemapping":tone})), "{tone}");
        }
    }

    #[test]
    fn rejects_ambiguous_shapes_unknown_fields_and_out_of_range_values() {
        for bad in [
            json!(null),
            json!({}),
            json!([60, 9.7, "agx", 0.1]),
            json!({"tonemapping":{"agx":null}}),
            json!({"tonemapping":"AgX"}),
            json!({"tonemapping":1}),
            json!({"fov_degrees":"60"}),
            json!({"fov_degrees":60,"bloom_intensity":null}),
            json!({"fov_degrees":60,"extra":1}),
            json!({"fov_degrees":9.99999999}),
            json!({"fov_degrees":151}),
            json!({"exposure_ev100":-1}),
            json!({"exposure_ev100":19}),
            json!({"bloom_intensity":-0.01}),
            json!({"bloom_intensity":1.00000001}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
    }
}
