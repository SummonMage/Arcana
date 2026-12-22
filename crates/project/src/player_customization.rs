use crate::{Entity, PlayerVisual};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// An ordered list of appearances the player can choose in a walking game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerCustomization {
    pub presets: Vec<PlayerCustomizationPreset>,
    /// An authored preset ID; defaults to the first item in `presets`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_preset: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerCustomizationPreset {
    pub id: String,
    pub label: String,
    pub visual: PlayerVisual,
}

impl PlayerCustomization {
    pub const KIND: &str = "PlayerCustomization";

    pub fn from_data(data: &serde_json::Value) -> Option<Self> {
        let customization: Self = serde_json::from_value(data.clone()).ok()?;
        customization.is_valid().then_some(customization)
    }

    pub fn from_entity(entity: &Entity) -> Option<Self> {
        Self::from_data(
            &entity
                .components
                .iter()
                .find(|c| c.kind == Self::KIND)?
                .data,
        )
    }

    pub fn is_valid(&self) -> bool {
        let mut ids = HashSet::new();
        (1..=16).contains(&self.presets.len())
            && self.presets.iter().all(|preset| {
                (1..=48).contains(&preset.id.len())
                    && preset.id.bytes().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_')
                    })
                    && ids.insert(preset.id.as_str())
                    && !preset.label.trim().is_empty()
                    && preset.label.chars().count() <= 64
                    && !preset.label.chars().any(char::is_control)
                    && preset.visual.is_valid()
            })
            && self
                .default_preset
                .as_deref()
                .is_none_or(|default| ids.contains(default))
    }

    pub fn default_index(&self) -> usize {
        self.default_preset
            .as_deref()
            .and_then(|id| self.presets.iter().position(|preset| preset.id == id))
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{validate_scene, Component, Scene};
    use serde_json::json;

    #[test]
    fn validates_authored_presets_and_round_trips_scene() {
        let data = json!({
            "presets": [
                {"id":"orange", "label":"Orange Cube", "visual":{"mode":"preset", "preset":"cube"}},
                {"id":"robot", "label":"Robot", "visual":{"mode":"preset", "preset":"robot"}}
            ],
            "default_preset":"robot"
        });
        let mut scene: Scene = serde_json::from_value(json!({
            "name":"Game",
            "entities":[{"id":"player", "components":[
                {"kind":"PlayerController", "data":{"spawn":[0,0,0], "size":1, "speed":5}},
                {"kind":"PlayerCustomization", "data":data}
            ]}]
        }))
        .unwrap();
        assert!(validate_scene(&scene).is_valid());
        let saved = serde_json::to_vec(&scene).unwrap();
        let decoded: Scene = serde_json::from_slice(&saved).unwrap();
        let choices = PlayerCustomization::from_entity(&decoded.entities[0]).unwrap();
        assert_eq!(choices.default_index(), 1);
        assert_eq!(choices.presets[choices.default_index()].label, "Robot");

        {
            let components = &mut scene.entities[0].components;
            components.push(Component {
                kind: PlayerCustomization::KIND.into(),
                data: data.clone(),
            });
        }
        assert!(!validate_scene(&scene).is_valid(), "duplicates are invalid");
        scene.entities[0].components.pop();
        scene.entities[0].components.remove(0);
        assert!(!validate_scene(&scene).is_valid(), "requires a controller");

        let mut edited = data.clone();
        edited.as_object_mut().unwrap().remove("default_preset");
        assert_eq!(
            PlayerCustomization::from_data(&edited)
                .unwrap()
                .default_index(),
            0
        );
        for (path, invalid) in [
            ("/presets", json!([])),
            ("/presets/1/id", json!("orange")),
            ("/presets/1/id", json!("Not an ID")),
            ("/presets/0/label", json!("  ")),
            ("/presets/1/visual", json!({"mode":"parts", "parts":[]})),
            ("/default_preset", json!("missing")),
        ] {
            let mut edited = data.clone();
            *edited.pointer_mut(path).unwrap() = invalid;
            assert!(PlayerCustomization::from_data(&edited).is_none(), "{path}");
        }
    }
}
