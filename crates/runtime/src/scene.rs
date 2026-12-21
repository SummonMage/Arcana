//! Scene -> entity spawning: maps scene `Component { kind, data }` entries to
//! Bevy components.
//!
//! Supported kinds:
//!
//! - `Transform`: `{"translation": [x, y, z]}` -> Bevy `Transform`.
//! - `Velocity`: `{"linear": [x, y, z]}` -> [`Velocity`].
//!
//! Unknown kinds (and malformed data) are logged and skipped; the counts are
//! tracked in [`SceneSpawnStats`].

use std::collections::BTreeMap;

use bevy::log::warn;
use bevy::math::Vec3;
use bevy::prelude::{Resource, World};
use bevy::transform::components::Transform;

use arcana_project::{LoadedProject, Scene};

use crate::components::Velocity;

/// Per-scene spawn statistics, stored as a Bevy resource after spawning.
#[derive(Debug, Clone, Default, PartialEq, Resource)]
pub struct SceneSpawnStats {
    /// Entities spawned from the scene.
    pub entities_spawned: usize,
    /// Total components that could not be mapped (unknown kind or bad data).
    pub skipped_components: usize,
    /// Skipped component count grouped by `kind`.
    pub skipped_kinds: BTreeMap<String, usize>,
}

impl SceneSpawnStats {
    fn record_skip(&mut self, kind: &str) {
        self.skipped_components += 1;
        *self.skipped_kinds.entry(kind.to_string()).or_insert(0) += 1;
        warn!("scene: unknown or malformed component kind {kind:?}, skipped");
    }
}

/// Spawn every entity of a loaded project into `world`.
///
/// Returns the [`SceneSpawnStats`] for the spawn.
pub fn spawn_loaded_project(world: &mut World, loaded: &LoadedProject) -> SceneSpawnStats {
    spawn_scene(world, &loaded.scene)
}

/// Spawn a [`Scene`] into `world`, mapping components by kind.
pub fn spawn_scene(world: &mut World, scene: &Scene) -> SceneSpawnStats {
    let mut stats = SceneSpawnStats::default();

    for entity_def in &scene.entities {
        let mut entity = world.spawn_empty();
        stats.entities_spawned += 1;

        for component in &entity_def.components {
            match component.kind.as_str() {
                "Transform" => match parse_transform(&component.data) {
                    Some(transform) => {
                        entity.insert(transform);
                    }
                    None => stats.record_skip("Transform"),
                },
                "Velocity" => match parse_velocity(&component.data) {
                    Some(velocity) => {
                        entity.insert(velocity);
                    }
                    None => stats.record_skip("Velocity"),
                },
                other => stats.record_skip(other),
            }
        }
    }

    stats
}

/// Parse a `Transform` scene component: `{"translation": [x, y, z]}`.
///
/// Returns `None` when the data is missing or malformed.
pub fn parse_transform(data: &serde_json::Value) -> Option<Transform> {
    let translation = parse_vec3(data, "translation")?;
    Some(Transform::from_translation(translation))
}

/// Parse a [`Velocity`] scene component: `{"linear": [x, y, z]}`.
///
/// Returns `None` when the data is missing or malformed.
pub fn parse_velocity(data: &serde_json::Value) -> Option<Velocity> {
    Some(Velocity {
        linear: parse_vec3(data, "linear")?,
    })
}

/// Read a `[x, y, z]` array from `value[<field>]`, or directly from `value`
/// itself when it is already a 3-element array.
fn parse_vec3(value: &serde_json::Value, field: &str) -> Option<Vec3> {
    let array = match value {
        serde_json::Value::Array(items) => items,
        _ => value.get(field)?.as_array()?,
    };
    if array.len() != 3 {
        return None;
    }
    let mut coords = [0.0f32; 3];
    for (slot, item) in coords.iter_mut().zip(array) {
        *slot = item.as_f64()? as f32;
    }
    Some(Vec3::from(coords))
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::{Component as SceneComponent, Entity, EntityId};

    fn world() -> World {
        World::new()
    }

    fn scene_with(components: Vec<(&str, serde_json::Value)>) -> Scene {
        Scene {
            name: "test".to_string(),
            entities: vec![Entity {
                id: EntityId("e0".to_string()),
                prefab: None,
                components: components
                    .into_iter()
                    .map(|(kind, data)| SceneComponent {
                        kind: kind.to_string(),
                        data,
                    })
                    .collect(),
            }],
        }
    }

    #[test]
    fn spawns_transform_and_velocity() {
        let scene = scene_with(vec![
            (
                "Transform",
                serde_json::json!({"translation": [1.0, 2.0, 3.0]}),
            ),
            ("Velocity", serde_json::json!({"linear": [0.0, 0.0, -5.0]})),
        ]);
        let mut world = world();
        let stats = spawn_scene(&mut world, &scene);

        assert_eq!(stats.entities_spawned, 1);
        assert_eq!(stats.skipped_components, 0);

        let mut entities = world.query::<(&Transform, &Velocity)>();
        let single = entities.single(&world);
        let (transform, velocity) = single;
        assert_eq!(transform.translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(velocity.linear, Vec3::new(0.0, 0.0, -5.0));
    }

    #[test]
    fn unknown_kinds_are_skipped_and_counted() {
        let scene = scene_with(vec![
            (
                "Transform",
                serde_json::json!({"translation": [0.0, 0.0, 0.0]}),
            ),
            ("Mesh", serde_json::json!({"primitive": "box"})),
            ("Physics", serde_json::json!({"mass": 1.0})),
        ]);
        let mut world = world();
        let stats = spawn_scene(&mut world, &scene);

        assert_eq!(stats.entities_spawned, 1);
        assert_eq!(stats.skipped_components, 2);
        assert_eq!(stats.skipped_kinds.get("Mesh"), Some(&1));
        assert_eq!(stats.skipped_kinds.get("Physics"), Some(&1));
        assert!(world.query::<&Transform>().iter(&world).next().is_some());
    }

    #[test]
    fn malformed_data_is_skipped() {
        let scene = scene_with(vec![
            ("Transform", serde_json::json!({"translation": [1.0]})),
            ("Velocity", serde_json::json!({"linear": "fast"})),
        ]);
        let mut world = world();
        let stats = spawn_scene(&mut world, &scene);

        assert_eq!(stats.skipped_components, 2);
        assert_eq!(stats.skipped_kinds.get("Transform"), Some(&1));
        assert_eq!(stats.skipped_kinds.get("Velocity"), Some(&1));
    }

    #[test]
    fn spawn_loaded_project_uses_project_scene() {
        let loaded = LoadedProject {
            scene: scene_with(vec![(
                "Transform",
                serde_json::json!({"translation": [7.0, 8.0, 9.0]}),
            )]),
            ..Default::default()
        };
        let mut world = world();
        let stats = spawn_loaded_project(&mut world, &loaded);
        assert_eq!(stats.entities_spawned, 1);
        assert_eq!(stats.skipped_components, 0);
    }

    #[test]
    fn bare_arrays_are_accepted() {
        let transform = parse_transform(&serde_json::json!([1.0, 2.0, 3.0])).unwrap();
        assert_eq!(transform.translation, Vec3::new(1.0, 2.0, 3.0));
        let velocity = parse_velocity(&serde_json::json!([0.0, 1.0, 0.0])).unwrap();
        assert_eq!(velocity.linear, Vec3::new(0.0, 1.0, 0.0));
    }
}
