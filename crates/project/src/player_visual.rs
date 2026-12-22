use crate::Entity;
use serde::{Deserialize, Serialize};

/// Render-only geometry attached to the entity with the scene's PlayerController.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlayerVisual {
    Preset {
        preset: PlayerVisualPreset,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        primary: Option<[f32; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        accent: Option<[f32; 3]>,
    },
    Parts {
        parts: Vec<PlayerVisualPart>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerVisualPreset {
    Cube,
    Robot,
    Explorer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerVisualShape {
    Box,
    Cylinder,
    Icosphere,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerVisualPart {
    pub shape: PlayerVisualShape,
    /// Center relative to the player's feet, in world units.
    pub offset: [f32; 3],
    /// Dimensions before rotation, in world units.
    pub size: [f32; 3],
    /// Intrinsic XYZ Euler angles in degrees.
    #[serde(default)]
    pub rotation: [f32; 3],
    /// sRGB channels in 0–1.
    pub color: [f32; 3],
}

impl Default for PlayerVisual {
    fn default() -> Self {
        Self::Preset {
            preset: PlayerVisualPreset::Robot,
            primary: None,
            accent: None,
        }
    }
}

impl PlayerVisual {
    pub const KIND: &str = "PlayerVisual";

    pub fn from_data(data: &serde_json::Value) -> Option<Self> {
        let visual: Self = serde_json::from_value(data.clone()).ok()?;
        visual.is_valid().then_some(visual)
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
        let valid_color = |color: &[f32; 3]| color.iter().all(|c| (0.0..=1.0).contains(c));
        match self {
            Self::Preset {
                primary, accent, ..
            } => primary.iter().chain(accent).all(valid_color),
            Self::Parts { parts } => {
                (1..=32).contains(&parts.len())
                    && parts.iter().all(|part| {
                        part.offset.iter().all(|v| v.abs() <= 10.0)
                            && part.size.iter().all(|v| (0.01..=10.0).contains(v))
                            && part.rotation.iter().all(|v| v.abs() <= 360.0)
                            && valid_color(&part.color)
                    })
            }
        }
    }
}
