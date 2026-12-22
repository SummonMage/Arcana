use serde::{Deserialize, Serialize};

use crate::{ComponentData, Entity, EntityId};

/// Shader family and component slot on an entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialKind {
    Water,
    Smoke,
    Fire,
    SunShafts,
    Fog,
}

impl MaterialKind {
    pub const ALL: [Self; 5] = [
        Self::Water,
        Self::Smoke,
        Self::Fire,
        Self::SunShafts,
        Self::Fog,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Water => "water",
            Self::Smoke => "smoke",
            Self::Fire => "fire",
            Self::SunShafts => "sun_shafts",
            Self::Fog => "fog",
        }
    }
}

impl std::str::FromStr for MaterialKind {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| format!("unknown material kind {text:?}"))
    }
}

/// Stable address of a material instance within the active scene.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MaterialId {
    pub entity: EntityId,
    pub kind: MaterialKind,
}

/// A rendered rectangular water surface in the entity's local XZ plane.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WaterSurface {
    pub size: [f32; 2],
}

impl Default for WaterSurface {
    fn default() -> Self {
        Self { size: [8.0; 2] }
    }
}

impl WaterSurface {
    pub const KIND: &str = "WaterSurface";

    pub fn from_data(data: &ComponentData) -> Option<Self> {
        let value: Self = serde_json::from_value(data.clone()).ok()?;
        value
            .size
            .iter()
            .all(|size| (0.01..=10_000.0).contains(size))
            .then_some(value)
    }

    pub fn from_entity(entity: &Entity) -> Option<Self> {
        let component = entity.components.iter().find(|c| c.kind == Self::KIND)?;
        Self::from_data(&component.data)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParticleEffect {
    #[default]
    Smoke,
    Fire,
}

impl ParticleEffect {
    pub fn material_kind(self) -> MaterialKind {
        match self {
            Self::Smoke => MaterialKind::Smoke,
            Self::Fire => MaterialKind::Fire,
        }
    }
}

/// A visual-only looping particle emitter along the local +Y axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ParticleEmitter {
    pub effect: ParticleEffect,
    /// Particles per second.
    pub rate: f32,
    /// Seconds from emission to expiration.
    pub lifetime: f32,
    /// Initial diameter in local units.
    pub size: f32,
    /// Rise speed in local units per second.
    pub speed: f32,
}

impl Default for ParticleEmitter {
    fn default() -> Self {
        Self {
            effect: ParticleEffect::Smoke,
            rate: 24.0,
            lifetime: 2.5,
            size: 0.65,
            speed: 1.2,
        }
    }
}

impl ParticleEmitter {
    pub const KIND: &str = "ParticleEmitter";

    pub fn from_data(data: &ComponentData) -> Option<Self> {
        let value: Self = serde_json::from_value(data.clone()).ok()?;
        ((0.1..=256.0).contains(&value.rate)
            && (0.05..=30.0).contains(&value.lifetime)
            && value.rate * value.lifetime <= 512.0
            && (0.01..=100.0).contains(&value.size)
            && (0.0..=100.0).contains(&value.speed))
        .then_some(value)
    }

    pub fn from_entity(entity: &Entity) -> Option<Self> {
        let component = entity.components.iter().find(|c| c.kind == Self::KIND)?;
        Self::from_data(&component.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{validate_scene, Scene};
    use serde_json::json;

    #[test]
    fn validates_scene_materials_and_round_trips() {
        let mut scene = Scene::from_json(
            r#"{"name":"effects","entities":[
                {"id":"pond","components":[{"kind":"WaterSurface","data":{}}]},
                {"id":"river","components":[{"kind":"WaterSurface","data":{"size":[8,32]}}]},
                {"id":"torch","components":[{"kind":"ParticleEmitter","data":{"effect":"fire"}}]}
            ]}"#,
        )
        .unwrap();
        assert!(validate_scene(&scene).is_valid());
        assert_eq!(Scene::from_json(&scene.to_json().unwrap()).unwrap(), scene);
        let emitter = ParticleEmitter::from_entity(&scene.entities[2]).unwrap();
        assert_eq!(emitter.effect.material_kind(), MaterialKind::Fire);
        assert_eq!(
            WaterSurface::from_entity(&scene.entities[0]),
            Some(WaterSurface::default())
        );
        let duplicate = scene.entities[0].components[0].clone();
        scene.entities[0].components.push(duplicate);
        scene.entities[2].components[0].data = json!({"rate":256,"lifetime":30});
        assert_eq!(validate_scene(&scene).issues.len(), 2);
    }
}
