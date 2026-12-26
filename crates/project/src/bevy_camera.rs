//! Scene-wide lens and post-processing overrides for the existing camera.

use serde::Deserialize;
use serde_json::Value;

pub const KIND: &str = "BevyCamera";
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Rig {
    LookAtOrigin,
    Orbit,
    ProjectionZoom,
}

pub const DESCRIBE: &str = r#"BevyCamera: one per scene, on any entity; overrides the existing camera. Optional rig: look_at_origin (uses this entity's nonzero Transform translation as the eye), orbit, or projection_zoom (space switches projection; omit fov_degrees). Without a rig, preserves the player camera pose. Nonempty settings, e.g. {"fov_degrees":60,"exposure_ev100":9.7,"tonemapping":"agx","bloom_intensity":0.15,"fxaa":true,"msaa_samples":1,"chromatic_aberration":0.02,"focus_distance":4,"aperture_f_stops":1.4,"sharpen_strength":0.6,"vignette_intensity":0.5}. Vertical perspective FOV 10..150 degrees; EV100 0..18 (higher is darker). Tonemapping: linear, reinhard, reinhard_luminance, aces_fitted, agx, tony_mc_mapface, blender_filmic, khronos_pbr_neutral. Bloom, chromatic aberration, sharpening and vignette 0..1 (0 disables). FXAA boolean; true disables MSAA. msaa_samples 1 (off) or 4 (disables FXAA). Perspective depth of field: focus_distance 0 (off) or 0.001..100000 metres; optional aperture_f_stops 0.1..128 only with positive focus_distance (lower blurs more). Omitted effects keep camera defaults."#;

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
    pub rig: Option<Rig>,
    pub fov_degrees: Option<f64>,
    pub exposure_ev100: Option<f64>,
    pub tonemapping: Option<Tone>,
    pub bloom_intensity: Option<f64>,
    pub fxaa: Option<bool>,
    pub msaa_samples: Option<u8>,
    pub chromatic_aberration: Option<f64>,
    pub focus_distance: Option<f64>,
    pub aperture_f_stops: Option<f64>,
    pub sharpen_strength: Option<f64>,
    pub vignette_intensity: Option<f64>,
}

impl Settings {
    pub fn from_data(data: &Value) -> Option<Self> {
        // Reject positional structs, null Options and externally tagged enum objects.
        let fields = data.as_object()?;
        if fields.is_empty()
            || !fields
                .values()
                .all(|v| v.is_number() || v.is_string() || v.is_boolean())
        {
            return None;
        }
        let settings = Self::deserialize(data).ok()?;
        if settings.rig == Some(Rig::ProjectionZoom) && settings.fov_degrees.is_some() {
            return None;
        }
        // Check the original precision before narrowing to Bevy's f32 values.
        (settings
            .fov_degrees
            .is_none_or(|v| (10.0..=150.0).contains(&v))
            && settings
                .exposure_ev100
                .is_none_or(|v| (0.0..=18.0).contains(&v))
            && [
                settings.bloom_intensity,
                settings.chromatic_aberration,
                settings.sharpen_strength,
                settings.vignette_intensity,
            ]
            .into_iter()
            .flatten()
            .all(|v| (0.0..=1.0).contains(&v))
            // Use only sample counts guaranteed across Bevy's render backends.
            && matches!(settings.msaa_samples, None | Some(1 | 4))
            && !(settings.fxaa == Some(true) && settings.msaa_samples == Some(4))
            && settings
                .focus_distance
                .is_none_or(|v| v == 0.0 || (0.001..=100_000.0).contains(&v))
            && settings.aperture_f_stops.is_none_or(|v| {
                (0.1..=128.0).contains(&v) && settings.focus_distance.is_some_and(|d| d > 0.0)
            }))
        .then_some(settings)
    }
}

pub fn valid(data: &Value) -> bool {
    Settings::from_data(data).is_some()
}

/// A fixed camera needs a finite, normalizable vector from the origin.
pub fn eye(entity: &crate::Entity) -> Option<[f32; 3]> {
    let transform = &entity.components.iter().find(|c| c.kind == "Transform")?.data;
    let xyz = transform.get("translation").unwrap_or(transform);
    let eye = <[f32; 3]>::deserialize(xyz).ok()?;
    let norm = eye.iter().map(|x| x * x).sum::<f32>();
    (norm.is_finite() && norm > 0.).then_some(eye)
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
    fn accepts_portable_anti_aliasing_and_effect_bounds() {
        for data in [
            json!({"fxaa":true}),
            json!({"fxaa":false,"msaa_samples":4}),
            json!({"fxaa":true,"msaa_samples":1}),
            json!({"focus_distance":0.001,"aperture_f_stops":0.1}),
            json!({"focus_distance":100000,"aperture_f_stops":128}),
            json!({"focus_distance":0}),
            json!({"chromatic_aberration":0.04,"sharpen_strength":0,"vignette_intensity":1}),
        ] {
            assert!(valid(&data), "{data}");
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
            json!({"fxaa":"true"}),
            json!({"msaa_samples":2}),
            json!({"msaa_samples":1.5}),
            json!({"fxaa":true,"msaa_samples":4}),
            json!({"focus_distance":1e-50}),
            json!({"focus_distance":-1}),
            json!({"focus_distance":0,"aperture_f_stops":2}),
            json!({"focus_distance":3,"aperture_f_stops":0}),
            json!({"aperture_f_stops":1.2}),
            json!({"chromatic_aberration":1.00000001}),
            json!({"sharpen_strength":-0.1}),
            json!({"vignette_intensity":null,"fov_degrees":45}),
        ] {
            assert!(!valid(&bad), "{bad}");
        }
    }
}
