use crate::{EntityId, Scene};
use serde::{Deserialize, Serialize};

/// Scene-wide, optional screen-space light scattering from a distant sun.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SunShafts {
    pub enabled: bool,
    /// World-space direction *toward* the sun; normalized when rendered.
    pub direction: [f32; 3],
    /// Linear light tint.
    pub color: [f32; 3],
    pub intensity: f32,
    /// Falloff radius as a fraction of the viewport height.
    pub radius: f32,
}

impl Default for SunShafts {
    fn default() -> Self {
        Self {
            enabled: true,
            direction: [0.15, 0.25, -1.0],
            color: [1.0, 0.78, 0.48],
            intensity: 0.8,
            radius: 0.35,
        }
    }
}

impl SunShafts {
    pub const KIND: &'static str = "SunShafts";

    pub fn from_data(data: &serde_json::Value) -> Option<Self> {
        if !data.is_object() {
            return None;
        }
        let effect: Self = serde_json::from_value(data.clone()).ok()?;
        (effect.direction.iter().all(|v| (-1.0..=1.0).contains(v))
            && effect.direction.iter().map(|v| v * v).sum::<f32>() > 1e-8
            && effect.color.iter().all(|v| (0.0..=1.0).contains(v))
            && (0.0..=4.0).contains(&effect.intensity)
            && (0.05..=1.0).contains(&effect.radius))
        .then_some(effect)
    }

    pub fn from_scene(scene: &Scene) -> Option<(EntityId, Self)> {
        scene.entities.iter().find_map(|entity| {
            entity.components.iter().find_map(|component| {
                (component.kind == Self::KIND)
                    .then(|| Self::from_data(&component.data))
                    .flatten()
                    .map(|effect| (entity.id.clone(), effect))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_optional_sun_shafts_authoring() {
        assert_eq!(SunShafts::from_scene(&Scene::default()), None);
        assert_eq!(SunShafts::from_data(&json!({})), Some(SunShafts::default()));
        assert!(
            !SunShafts::from_data(&json!({"enabled": false}))
                .unwrap()
                .enabled
        );
        for invalid in [
            json!([]),
            json!({"direction": [0, 0, 0]}),
            json!({"direction": [0, 0, -2]}),
            json!({"color": [1, 2, 0]}),
            json!({"radius": 0.01}),
            json!({"intensity": -1}),
            json!({"typo": 1}),
        ] {
            assert!(SunShafts::from_data(&invalid).is_none(), "{invalid}");
        }
    }
}
