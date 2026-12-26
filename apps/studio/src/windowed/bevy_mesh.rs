//! Mirror native scene primitives without rebuilding the viewport on every edit.

use super::{LiveSubject, StudioSession};
use arcana_project::bevy_mesh::MeshSpec;
use arcana_runtime::bevy_extra_mesh::{material, primitive};
use arcana_runtime::bevy_mesh::mesh_spec;
use arcana_runtime::bevy_playback::{track_for, Playback};
use arcana_runtime::scene::parse_transform;
use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use std::collections::HashMap;

#[derive(Component, PartialEq)]
pub(super) struct AuthoredMesh {
    spec: MeshSpec,
    // Compare against the authored pose, not the potentially animated transform.
    pose: Transform,
    playback: Option<(arcana_project::bevy_playback::Track, Option<Entity>)>,
}

pub(super) fn sync(
    mut commands: Commands,
    session: Res<StudioSession>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    existing: Query<(
        Entity,
        &LiveSubject,
        &AuthoredMesh,
        &Mesh3d,
        &MeshMaterial3d<StandardMaterial>,
    )>,
) {
    if !session.is_changed() {
        return;
    }
    // Share geometry by shape only for as long as a scene entity uses it.
    // Bevy retires unused assets when the last strong handle is dropped.
    let mut shapes = HashMap::new();
    let mut old = HashMap::new();
    for (id, subject, state, mesh, mat) in &existing {
        shapes
            .entry(state.spec.shape)
            .or_insert_with(|| mesh.clone());
        old.insert(&subject.0, (id, state, mat));
    }
    // Detach before deleting stale parents: linked despawn would otherwise
    // delete retained children on reparent or undo.
    for (id, _, _, _, _) in &existing {
        commands.entity(id).remove::<ChildOf>();
    }
    let mut parents = HashMap::new();
    for entity in session.scene().into_iter().flat_map(|s| &s.entities) {
        let Some(spec) = mesh_spec(entity) else {
            continue;
        };
        let pose = entity
            .components
            .iter()
            .rev()
            .filter(|c| c.kind == "Transform")
            .find_map(|c| parse_transform(&c.data))
            .unwrap_or_default();
        let playback = track_for(entity).map(|track| {
            let target = track.target().and_then(|id| parents.get(id)).copied();
            (track, target)
        });
        let state = AuthoredMesh { spec, pose, playback };
        let mesh = shapes
            .entry(spec.shape)
            .or_insert_with(|| Mesh3d(meshes.add(primitive(spec.shape))));
        if let Some((id, previous, mat)) = old.remove(&entity.id) {
            parents.insert(entity.id.0.as_str(), id);
            if let Some(parent) = arcana_project::bevy_mesh::parent(entity)
                .and_then(|id| parents.get(id))
            {
                commands.entity(id).insert(ChildOf(*parent));
            }
            if previous == &state {
                continue;
            }
            let mut target = commands.entity(id);
            if previous.spec.shape != spec.shape {
                target.insert(mesh.clone()).remove::<Aabb>();
            }
            if previous.pose != pose || previous.playback != state.playback {
                target.insert(pose);
                if let Some((track, linked)) = &state.playback {
                    target.insert(Playback::new(track.clone(), pose, *linked));
                } else {
                    target.remove::<Playback>();
                }
            }
            // Materials are private to the entity, unlike the shared geometry.
            if previous.spec != spec && materials.insert(mat.id(), material(spec)).is_err() {
                target.insert(MeshMaterial3d(materials.add(material(spec))));
            }
            target.insert(state);
        } else {
            let mut target = commands.spawn((
                mesh.clone(),
                MeshMaterial3d(materials.add(material(spec))),
                pose,
                super::LiveSubject(entity.id.clone()),
            ));
            if let Some((track, linked)) = &state.playback {
                target.insert(Playback::new(track.clone(), pose, *linked));
            }
            target.insert(state);
            if let Some(parent) = arcana_project::bevy_mesh::parent(entity)
                .and_then(|id| parents.get(id))
            {
                target.insert(ChildOf(*parent));
            }
            parents.insert(entity.id.0.as_str(), target.id());
        }
    }
    for (id, _, _) in old.into_values() {
        commands.entity(id).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::bevy_mesh::{Shape, KIND};
    use arcana_project::{Component, EntityId, Scene};
    use bevy::camera::primitives::MeshAabb;
    use serde_json::json;

    #[test]
    fn every_primitive_has_centered_unit_bounds() {
        for name in [
            "cuboid",
            "sphere",
            "plane",
            "cylinder",
            "cone",
            "frustum",
            "capsule",
            "torus",
            "tetrahedron",
        ] {
            let spec = MeshSpec::parse(&json!({"shape": name})).unwrap();
            let bounds = primitive(spec.shape).get_aabb().unwrap();
            let size = if name == "plane" {
                Vec3::new(1.0, 0.0, 1.0)
            } else {
                Vec3::ONE
            };
            assert!(bounds.center.length() < 1e-5, "{name}: {bounds:?}");
            let extents = Vec3::from(bounds.half_extents) * 2.0;
            assert!(size.abs_diff_eq(extents, 1e-5), "{name}: {bounds:?}");
        }
    }

    #[test]
    fn pbr_maps_srgb_before_scaling_emission_and_enables_blending() {
        let spec = MeshSpec::parse(&json!({
            "shape": "plane", "color": [1, 0.5, 0], "alpha": 0.25, "metallic": 0.2,
            "roughness": 0.6, "reflectance": 0.7, "unlit": true, "double_sided": true,
            "emissive": [0.5, 0, 1], "emissive_strength": 4
        }))
        .unwrap();
        let mat = material(spec);
        assert_eq!(mat.base_color, Color::srgba(1.0, 0.5, 0.0, 0.25));
        assert_eq!(mat.alpha_mode, AlphaMode::Blend);
        assert!(mat.double_sided && mat.unlit && mat.cull_mode.is_none());
        assert_eq!(mat.metallic, 0.2);
        assert_eq!(mat.perceptual_roughness, 0.6);
        assert_eq!(mat.reflectance, 0.7);
        assert!((mat.emissive.red - 0.85616).abs() < 0.0001);
        assert_eq!(mat.emissive.blue, 4.0);
    }

    fn set_scene(app: &mut App, objects: &[(&str, &str, f32)]) {
        let scene = Scene {
            name: "geometry".into(),
            entities: objects
                .iter()
                .map(|(id, shape, x)| arcana_project::Entity {
                    id: EntityId((*id).into()),
                    prefab: None,
                    components: vec![
                        Component {
                            kind: KIND.into(),
                            data: json!({"shape": shape, "metallic": x}),
                        },
                        Component {
                            kind: "Transform".into(),
                            data: json!({"translation": [x, 0, 0], "scale": [2, 3, 4]}),
                        },
                    ],
                })
                .collect(),
        };
        app.insert_resource(StudioSession::from_scene(&scene).unwrap());
        app.update();
    }

    #[test]
    fn detach_keeps_the_live_child_when_the_parent_is_removed() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), TransformPlugin))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .add_systems(Update, sync);
        let ops = super::super::bevy_examples::starter("parenting").unwrap();
        let scene: Scene = serde_json::from_value(json!({
            "name": "hierarchy", "entities": ops.as_array().unwrap().iter()
                .map(|op| json!({"id":op["id"], "components":op["components"]}))
                .collect::<Vec<_>>()
        })).unwrap();
        app.insert_resource(StudioSession::from_scene(&scene).unwrap());
        app.update();
        let world = app.world_mut();
        let (child, link) = world.query::<(Entity, &ChildOf)>().single(world).unwrap();
        let parent = link.parent();
        assert_eq!(world.get::<GlobalTransform>(child).unwrap().translation(), Vec3::Z * 4.);
        set_scene(&mut app, &[("example-1", "cuboid", 0.5)]);
        let world = app.world();
        assert!(world.get_entity(parent).is_err());
        assert!(world.get::<ChildOf>(child).is_none());
        assert_eq!(world.get::<GlobalTransform>(child).unwrap().translation(), Vec3::X * 0.5);
    }

    #[test]
    fn sync_shares_geometry_preserves_identity_and_releases_unused_assets() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .add_systems(Update, sync);
        set_scene(&mut app, &[("a", "sphere", 0.0), ("b", "sphere", 1.0)]);
        let world = app.world_mut();
        assert_eq!(world.resource::<Assets<Mesh>>().len(), 1);
        assert_eq!(world.resource::<Assets<StandardMaterial>>().len(), 2);
        let (id, _) = world
            .query::<(Entity, &LiveSubject)>()
            .iter(world)
            .find(|(_, subject)| subject.0 == EntityId("a".into()))
            .unwrap();
        let material_id = world
            .get::<MeshMaterial3d<StandardMaterial>>(id)
            .unwrap()
            .id();
        world.get_mut::<Transform>(id).unwrap().translation.y = 8.0;
        set_scene(&mut app, &[("a", "sphere", 0.0)]);
        assert_eq!(app.world().get::<Transform>(id).unwrap().translation.y, 8.0);
        set_scene(&mut app, &[("a", "torus", 0.5)]);
        let world = app.world();
        let pose = world.get::<Transform>(id).unwrap();
        assert_eq!(pose.translation, Vec3::X * 0.5);
        assert_eq!(pose.scale, Vec3::new(2.0, 3.0, 4.0));
        let mat = world.get::<MeshMaterial3d<StandardMaterial>>(id).unwrap();
        assert_eq!(mat.id(), material_id);
        let materials = world.resource::<Assets<StandardMaterial>>();
        assert_eq!(materials.get(mat.id()).unwrap().metallic, 0.5);
        assert_eq!(
            world.get::<AuthoredMesh>(id).unwrap().spec.shape,
            Shape::Torus
        );
        set_scene(&mut app, &[]);
        app.update();
        let world = app.world();
        assert!(world.get_entity(id).is_err());
        assert!(world.resource::<Assets<Mesh>>().is_empty());
        assert!(world.resource::<Assets<StandardMaterial>>().is_empty());
    }
}
