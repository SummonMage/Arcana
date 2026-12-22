use serde::{Deserialize, Serialize};

use crate::{EntityId, Scene};

/// Distance fog applied to scene geometry. The sky remains unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fog {
    pub enabled: bool,
    /// Linear RGB fog color.
    pub color: [f32; 3],
    /// Extinction per world unit.
    pub density: f32,
    /// Clear distance from the camera, in world units.
    pub start_distance: f32,
}

impl Default for Fog {
    fn default() -> Self {
        Self {
            enabled: true,
            color: [0.55, 0.63, 0.72],
            density: 0.06,
            start_distance: 3.0,
        }
    }
}

impl Fog {
    pub const KIND: &'static str = "Fog";

    pub fn from_data(data: &serde_json::Value) -> Option<Self> {
        if !data.is_object() {
            return None;
        }
        let fog: Self = serde_json::from_value(data.clone()).ok()?;
        (fog.color.iter().all(|v| (0.0..=1.0).contains(v))
            && (0.0..=4.0).contains(&fog.density)
            && (0.0..=10_000.0).contains(&fog.start_distance))
        .then_some(fog)
    }

    pub fn from_scene(scene: &Scene) -> Option<(EntityId, Self)> {
        scene.entities.iter().find_map(|entity| {
            entity.components.iter().find_map(|component| {
                (component.kind == Self::KIND)
                    .then(|| Self::from_data(&component.data))
                    .flatten()
                    .map(|fog| (entity.id.clone(), fog))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fog_defaults_and_validates_authored_settings() {
        assert_eq!(Fog::from_scene(&Scene::default()), None);
        assert_eq!(Fog::from_data(&json!({})), Some(Fog::default()));
        assert_eq!(Fog::from_data(&json!({"density": -0.1})), None);
        assert_eq!(Fog::from_data(&json!({"color": [0.1, 0.2, 1.5]})), None);
        assert_eq!(Fog::from_data(&json!({"start_distance": -1.0})), None);
    }
}
