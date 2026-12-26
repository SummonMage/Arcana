//! Scene -> entity spawning: maps scene `Component { kind, data }` entries to
//! Bevy components.
//!
//! Supported kinds:
//!
//! - `Transform`: `{"translation": [x, y, z]}` with optional `rotation` and `scale` -> Bevy `Transform`.
//! - `BoxMesh`: `{}` -> [`BoxMesh`].
//! - `Velocity`: `{"linear": [x, y, z]}` -> [`Velocity`].
//! - `WalkablePlatform`: `{"top":[x,y,z],"size":[width,depth]}` -> [`PlatformCollider`].
//! - `PlayerController`: `{"spawn":[x,y,z],"size":1,"speed":4}` -> [`ControlledCube`].
//! - `PlayerVisual`: optional render-only character data on the controlled entity.
//!
//! Unknown kinds (and malformed data) are logged and skipped; the counts are
//! tracked in [`SceneSpawnStats`].

use std::collections::BTreeMap;

use bevy::log::warn;
use bevy::math::{Quat, Vec3, Vec4};
use bevy::prelude::{ChildOf, Component, Resource, World};
use bevy::transform::components::Transform;

use arcana_project::{Entity, LoadedProject, Scene, SkyEnvironment};
use serde_json::Value;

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
    use arcana_project::{
        bevy_camera, bevy_controls, bevy_gizmo, bevy_hud, bevy_light, bevy_mesh, bevy_motion,
        bevy_sprite,
    };
    let mut stats = SceneSpawnStats::default();
    let mut meshes = std::collections::HashMap::new();

    for entity_def in &scene.entities {
        let mut entity = world.spawn_empty();
        stats.entities_spawned += 1;

        for component in &entity_def.components {
            match component.kind.as_str() {
                bevy_mesh::KIND if bevy_mesh::valid(&component.data) => {}
                arcana_project::bevy_playback::KIND
                    if arcana_project::bevy_playback::valid(&component.data) => {}
                bevy_mesh::PARENT => {
                    if let Some(parent) = bevy_mesh::parent_id(&component.data)
                        .and_then(|id| meshes.get(id))
                    {
                        entity.insert(ChildOf(*parent));
                    } else {
                        stats.record_skip(bevy_mesh::PARENT);
                    }
                }
                bevy_motion::KIND if bevy_motion::valid(&component.data) => {}
                bevy_light::KIND if bevy_light::valid(&component.data) => {}
                bevy_camera::KIND if bevy_camera::valid(&component.data) => {}
                bevy_hud::KIND if bevy_hud::valid(&component.data) => {}
                arcana_project::bevy_lab::KIND if arcana_project::bevy_lab::valid(&component.data) => {}
                bevy_sprite::KIND if bevy_sprite::valid(&component.data) => {}
                arcana_project::bevy_flat::KIND if arcana_project::bevy_flat::valid(&component.data) => {}
                bevy_controls::KIND => {
                    if let Some(controls) =
                        crate::bevy_controls::BevyControls::from_data(&component.data)
                    {
                        entity.insert(controls);
                    } else {
                        stats.record_skip(bevy_controls::KIND);
                    }
                }
                bevy_gizmo::KIND => {
                    if let Some(spec) = bevy_gizmo::parse(&component.data) {
                        entity.insert(crate::bevy_gizmo::BevyGizmo(spec));
                    } else {
                        stats.record_skip(bevy_gizmo::KIND);
                    }
                }
                arcana_project::ContentModel::KIND => {
                    if let Some(model) = arcana_project::ContentModel::from_entity(entity_def) {
                        entity.insert(PlacedContentModel(model.asset_id));
                    } else {
                        stats.record_skip(arcana_project::ContentModel::KIND);
                    }
                }
                arcana_project::terrain::TerrainRef::KIND => {}
                "Transform" => match parse_transform(&component.data) {
                    Some(transform) => {
                        entity.insert(transform);
                    }
                    None => stats.record_skip("Transform"),
                },
                BoxMesh::KIND => match BoxMesh::from_data(&component.data) {
                    Some(mesh) => {
                        entity.insert(mesh);
                    }
                    None => stats.record_skip(BoxMesh::KIND),
                },
                "Velocity" => match parse_velocity(&component.data) {
                    Some(velocity) => {
                        entity.insert(velocity);
                    }
                    None => stats.record_skip("Velocity"),
                },
                arcana_project::WalkablePlatform::KIND => {
                    if arcana_project::WalkablePlatform::from_data(&component.data).is_none() {
                        stats.record_skip(arcana_project::WalkablePlatform::KIND);
                    }
                }
                arcana_project::PlayerController::KIND => {
                    if arcana_project::PlayerController::from_data(&component.data).is_none() {
                        stats.record_skip(arcana_project::PlayerController::KIND);
                    }
                }
                arcana_project::PlayerVisual::KIND => {
                    if arcana_project::PlayerVisual::from_data(&component.data).is_none() {
                        stats.record_skip(arcana_project::PlayerVisual::KIND);
                    }
                }
                arcana_project::PlayerCustomization::KIND => {
                    if arcana_project::PlayerCustomization::from_data(&component.data).is_none() {
                        stats.record_skip(arcana_project::PlayerCustomization::KIND);
                    }
                }
                SkyEnvironment::KIND => {
                    // Windowed hosts apply these scene settings to cameras, not this entity.
                    if SkyEnvironment::from_data(&component.data).is_none() {
                        stats.record_skip(SkyEnvironment::KIND);
                    }
                }
                arcana_project::WaterSurface::KIND => {
                    if arcana_project::WaterSurface::from_data(&component.data).is_none() {
                        stats.record_skip(arcana_project::WaterSurface::KIND);
                    }
                }
                arcana_project::ParticleEmitter::KIND => {
                    if arcana_project::ParticleEmitter::from_data(&component.data).is_none() {
                        stats.record_skip(arcana_project::ParticleEmitter::KIND);
                    }
                }
                arcana_project::SunShafts::KIND => {
                    if arcana_project::SunShafts::from_data(&component.data).is_none() {
                        stats.record_skip(arcana_project::SunShafts::KIND);
                    }
                }
                other => stats.record_skip(other),
            }
        }
        if let Some(platform) = arcana_project::WalkablePlatform::from_entity(entity_def) {
            entity.remove::<Velocity>();
            entity.insert((
                PlatformCollider(platform),
                Transform::from_translation(Vec3::from_array(platform.center())),
            ));
        } else if let Some(player) = arcana_project::PlayerController::from_entity(entity_def) {
            entity.remove::<Velocity>();
            entity.insert((
                ControlledCube(player),
                Transform::from_translation(Vec3::from_array(player.center())),
            ));
            if let Some(visual) = arcana_project::PlayerVisual::from_entity(entity_def) {
                entity.insert(PlayerAppearance(visual));
            }
            if let Some(customization) =
                arcana_project::PlayerCustomization::from_entity(entity_def)
            {
                entity.insert(PlayerAppearanceChoices(customization));
            }
        }
        crate::bevy_mesh::attach(&mut entity, entity_def);
        if entity_def.components.iter().any(|c| c.kind == bevy_mesh::KIND) {
            meshes.insert(entity_def.id.0.as_str(), entity.id());
        }
        if entity.contains::<ControlledCube>() || entity.contains::<PlatformCollider>() {
            entity.remove::<crate::bevy_controls::BevyControls>();
        }
        crate::bevy_light::attach(&mut entity, entity_def);
        crate::bevy_motion::attach(&mut entity, entity_def);
        if let Some(track) = crate::bevy_playback::track_for(entity_def) {
            let target = track.target().and_then(|id| meshes.get(id)).copied();
            let base = entity.get::<Transform>().copied().unwrap_or_default();
            entity.insert(crate::bevy_playback::Playback::new(track, base, target));
        }
    }

    stats
}

/// A unit cube centered at the entity's transform origin.
#[derive(Component, Debug, Clone, Copy)]
#[require(Transform)]
pub struct BoxMesh;

#[derive(Component, Debug)]
pub struct PlacedContentModel(pub String);

impl BoxMesh {
    pub const KIND: &str = "BoxMesh";

    pub fn from_data(data: &Value) -> Option<Self> {
        data.as_object()?.is_empty().then_some(Self)
    }

    pub fn from_entity(entity: &Entity) -> Option<Self> {
        entity
            .components
            .iter()
            .filter(|component| component.kind == Self::KIND)
            .find_map(|component| Self::from_data(&component.data))
    }
}

/// The authored cube and movement settings, ready for a windowed player to drive.
#[derive(Component, Debug, Clone, Copy)]
pub struct ControlledCube(pub arcana_project::PlayerController);

#[derive(Component)]
pub struct PlayerAppearance(pub arcana_project::PlayerVisual);

/// Authored in-game appearances available to this controller.
#[derive(Component, Debug, Clone)]
pub struct PlayerAppearanceChoices(pub arcana_project::PlayerCustomization);

/// A platform spawned from a scene plugin, available in headless and windowed runs.
#[derive(Component, Debug, Clone, Copy)]
pub struct PlatformCollider(pub arcana_project::WalkablePlatform);

impl PlatformCollider {
    /// Land on the highest surface crossed during downward motion.
    pub fn landing_height(self, previous: Vec3, next: Vec3) -> Option<f32> {
        let height = self.0.top[1];
        (next.y <= height && previous.y >= height && self.0.contains(next.x, next.z))
            .then_some(height)
    }
}

/// Parse a `Transform` scene component with required `translation`, optional
/// quaternion `rotation` in `[x, y, z, w]` order, and optional positive `scale`.
///
/// Bare `[x, y, z]` translations are still accepted. Missing rotation and scale
/// default to identity and unit scale. Nonzero quaternions are normalized.
/// Returns `None` when the data is missing or malformed.
pub fn parse_transform(data: &Value) -> Option<Transform> {
    let translation = parse_vec3(data, "translation")?;
    if !translation.is_finite() {
        return None;
    }
    let mut transform = Transform::from_translation(translation);
    if let Some(rotation) = data.get("rotation") {
        let rotation = Vec4::from_array(parse_array(rotation)?);
        let max = rotation.abs().max_element();
        if !rotation.is_finite() || max == 0.0 {
            return None;
        }
        // Rescale before normalizing to avoid overflow/underflow in the norm.
        transform.rotation = Quat::from_array((rotation / max).normalize().to_array());
    }
    if let Some(scale) = data.get("scale") {
        let scale = Vec3::from_array(parse_array(scale)?);
        if !scale.is_finite() || scale.min_element() <= 0.0 {
            return None;
        }
        transform.scale = scale;
    }
    Some(transform)
}

/// Parse a [`Velocity`] scene component: `{"linear": [x, y, z]}`.
///
/// Returns `None` when the data is missing or malformed.
pub fn parse_velocity(data: &Value) -> Option<Velocity> {
    Some(Velocity {
        linear: parse_vec3(data, "linear")?,
    })
}

/// Read a `[x, y, z]` array from `value[<field>]`, or directly from `value`
/// itself when it is already a 3-element array.
fn parse_vec3(value: &Value, field: &str) -> Option<Vec3> {
    let value = if value.is_array() {
        value
    } else {
        value.get(field)?
    };
    Some(Vec3::from_array(parse_array(value)?))
}

fn parse_array<const N: usize>(value: &Value) -> Option<[f32; N]> {
    let array = value.as_array()?;
    if array.len() != N {
        return None;
    }
    let mut coords = [0.0; N];
    for (slot, item) in coords.iter_mut().zip(array) {
        *slot = item.as_f64()? as f32;
    }
    Some(coords)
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
    fn saved_platform_replaces_marker_extent_and_provides_a_walkable_surface() {
        let scene = scene_with(vec![
            (
                "Transform",
                serde_json::json!({"translation": [1.0, 2.0, 3.0]}),
            ),
            ("Velocity", serde_json::json!({"linear": [1.0, 0.0, 0.0]})),
            (
                arcana_project::WalkablePlatform::KIND,
                serde_json::json!({"top":[0,-0.41,0],"size":[40,40]}),
            ),
        ]);
        let mut world = World::new();
        spawn_scene(&mut world, &scene);
        let (transform, platform) = world
            .query::<(&Transform, &PlatformCollider)>()
            .single(&world)
            .unwrap();
        assert_eq!(transform.translation, Vec3::from_array(platform.0.center()));
        assert_eq!(platform.0.dimensions(), [40.0, 0.2, 40.0]);
        assert_eq!(
            platform.landing_height(Vec3::ZERO, Vec3::new(19.0, -1.0, 0.0)),
            Some(-0.41)
        );
        assert_eq!(
            platform.landing_height(Vec3::ZERO, Vec3::new(21.0, -1.0, 0.0)),
            None
        );
        assert_eq!(platform.landing_height(Vec3::NEG_Y, Vec3::ZERO), None);
        assert_eq!(world.query::<&Velocity>().iter(&world).count(), 0);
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
        let single = entities.single(&world).unwrap();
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
        assert_eq!(transform.rotation, Quat::IDENTITY);
        assert_eq!(transform.scale, Vec3::ONE);
        assert_eq!(
            parse_transform(&serde_json::json!({"translation": [1, 2, 3]})),
            Some(transform)
        );
        let velocity = parse_velocity(&serde_json::json!([0.0, 1.0, 0.0])).unwrap();
        assert_eq!(velocity.linear, Vec3::new(0.0, 1.0, 0.0));
    }

    #[test]
    fn box_mesh_spawns_with_the_canonical_transform() {
        let scene = scene_with(vec![
            (BoxMesh::KIND, serde_json::json!({})),
            (
                "Transform",
                serde_json::json!({
                    "translation": [1, 2, 3],
                    "rotation": [0, 0, 2, 2],
                    "scale": [2, 3, 4],
                }),
            ),
        ]);
        let mut world = world();
        let stats = spawn_scene(&mut world, &scene);
        assert_eq!(stats.skipped_components, 0);
        let (_, transform) = world
            .query::<(&BoxMesh, &Transform)>()
            .single(&world)
            .unwrap();
        assert_eq!(transform.translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(transform.scale, Vec3::new(2.0, 3.0, 4.0));
        assert!((transform.rotation * Vec3::X).abs_diff_eq(Vec3::Y, 1e-6));
    }

    #[test]
    fn box_mesh_defaults_to_identity_and_rejects_nonempty_data() {
        let mut world = world();
        let scene = scene_with(vec![(BoxMesh::KIND, serde_json::json!({}))]);
        assert_eq!(spawn_scene(&mut world, &scene).skipped_components, 0);
        let (_, transform) = world
            .query::<(&BoxMesh, &Transform)>()
            .single(&world)
            .unwrap();
        assert_eq!(*transform, Transform::IDENTITY);

        for data in [serde_json::json!(null), serde_json::json!({"size": 2})] {
            let scene = scene_with(vec![(BoxMesh::KIND, data)]);
            let stats = spawn_scene(&mut world, &scene);
            assert_eq!(stats.skipped_kinds.get(BoxMesh::KIND), Some(&1));
            assert!(BoxMesh::from_entity(&scene.entities[0]).is_none());
        }
        assert_eq!(world.query::<&BoxMesh>().iter(&world).count(), 1);
    }

    #[test]
    fn sky_is_recognized_as_metadata_without_a_mesh() {
        let mut world = world();
        let scene = scene_with(vec![(
            SkyEnvironment::KIND,
            serde_json::json!({"color": [0.28, 0.58, 0.92], "clouds": true}),
        )]);
        assert_eq!(spawn_scene(&mut world, &scene).skipped_components, 0);
        assert_eq!(world.query::<&BoxMesh>().iter(&world).count(), 0);

        let invalid = scene_with(vec![(SkyEnvironment::KIND, serde_json::json!(null))]);
        let skipped = spawn_scene(&mut world, &invalid).skipped_kinds;
        assert_eq!(skipped.get(SkyEnvironment::KIND), Some(&1));
    }

    #[test]
    fn malformed_transform_fields_are_rejected() {
        for data in [
            serde_json::json!({"scale": [1, 1, 1]}),
            serde_json::json!({"translation": [1e40, 0, 0]}),
            serde_json::json!({"translation": [0, 0, 0], "rotation": null}),
            serde_json::json!({"translation": [0, 0, 0], "rotation": [0, 1, 0]}),
            serde_json::json!({"translation": [0, 0, 0], "rotation": [0, 0, 0, 0]}),
            serde_json::json!({"translation": [0, 0, 0], "scale": [1, 0, 1]}),
            serde_json::json!({"translation": [0, 0, 0], "scale": [-1, 1, 1]}),
            serde_json::json!({"translation": [0, 0, 0], "scale": [1e40, 1, 1]}),
        ] {
            assert!(parse_transform(&data).is_none(), "accepted {data}");
        }
    }
}
