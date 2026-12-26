//! Apply scene lens settings after navigation without owning camera pose or sky.

use arcana_runtime::bevy_camera::CameraSync;
use arcana_studio::{input::camera::SceneCameraEntity, session::StudioSession};
use bevy::prelude::*;

pub(super) fn sync(session: Res<StudioSession>, camera: CameraSync<SceneCameraEntity>) {
    camera.sync(session.scene(), session.is_changed());
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_project::{bevy_camera::KIND, Entity as SceneEntity, EntityId};
    use arcana_studio::{edit_history::EditSource, proposals::component};
    use bevy::{
        camera::{Exposure, Hdr},
        core_pipeline::tonemapping::Tonemapping,
        post_process::bloom::Bloom,
    };
    use serde_json::{json, Value};

    fn app(data: Value) -> App {
        let mut session = StudioSession::new();
        session.set_scene("Camera test").unwrap();
        let proposal = ChangeProposal::new(
            "camera",
            session.revision(),
            vec![Change::AddEntity {
                entity: SceneEntity {
                    id: EntityId("lens".into()),
                    prefab: None,
                    components: vec![component(KIND, data)],
                },
            }],
        );
        session.apply(proposal, EditSource::Manual).unwrap();
        let mut app = App::new();
        app.insert_resource(session).add_systems(Update, sync);
        app
    }

    fn lens(app: &App, camera: Entity) -> &PerspectiveProjection {
        let Projection::Perspective(lens) = app.world().get::<Projection>(camera).unwrap() else {
            panic!("expected perspective");
        };
        lens
    }

    fn undo(app: &mut App) {
        app.world_mut()
            .resource_mut::<StudioSession>()
            .undo()
            .unwrap()
            .unwrap();
        app.update();
    }

    #[test]
    fn overrides_only_the_scene_camera_and_undo_restores_absent_components() {
        let mut app = app(json!({
            "fov_degrees":70, "exposure_ev100":8, "tonemapping":"agx", "bloom_intensity":0.4
        }));
        let camera = app
            .world_mut()
            .spawn((
                SceneCameraEntity,
                Projection::Perspective(PerspectiveProjection {
                    fov: 0.75,
                    near: 0.3,
                    ..default()
                }),
            ))
            .id();
        let other = app.world_mut().spawn(Projection::default()).id();
        app.update();
        assert_eq!(lens(&app, camera).fov, 70_f32.to_radians());
        assert_eq!(lens(&app, camera).near, 0.3);
        let scene = app.world().entity(camera);
        assert_eq!(scene.get::<Exposure>().unwrap().ev100, 8.0);
        assert_eq!(scene.get::<Tonemapping>(), Some(&Tonemapping::AgX));
        assert_eq!(scene.get::<Bloom>().unwrap().intensity, 0.4);
        assert!(scene.contains::<Hdr>());
        assert_eq!(lens(&app, other).fov, PerspectiveProjection::default().fov);
        assert!(!app.world().entity(other).contains::<Bloom>());

        undo(&mut app);
        assert_eq!(lens(&app, camera).fov, 0.75);
        let scene = app.world().entity(camera);
        assert!(!scene.contains::<Exposure>());
        assert!(!scene.contains::<Tonemapping>());
        assert!(!scene.contains::<Bloom>());
        assert!(!scene.contains::<Hdr>());
    }

    #[test]
    fn partial_edits_and_projection_switches_preserve_custom_defaults() {
        let mut app = app(json!({
            "fov_degrees":55, "exposure_ev100":8, "tonemapping":"linear", "bloom_intensity":0.5
        }));
        let camera = app
            .world_mut()
            .spawn((
                SceneCameraEntity,
                Projection::Orthographic(OrthographicProjection::default_3d()),
                Tonemapping::Reinhard,
                Exposure { ev100: 11.0 },
                Bloom::OLD_SCHOOL,
            ))
            .id();
        app.update();
        assert!(matches!(
            app.world().get::<Projection>(camera),
            Some(Projection::Orthographic(_))
        ));
        app.world_mut()
            .entity_mut(camera)
            .insert(Projection::default());
        app.update();
        assert_eq!(lens(&app, camera).fov, 55_f32.to_radians());

        let mut session = app.world_mut().resource_mut::<StudioSession>();
        let edit = ChangeProposal::new(
            "disable-bloom",
            session.revision(),
            vec![Change::SetComponent {
                entity: EntityId("lens".into()),
                component: component(KIND, json!({"bloom_intensity":0})),
            }],
        );
        session.apply(edit, EditSource::Manual).unwrap();
        app.update();
        assert_eq!(lens(&app, camera).fov, PerspectiveProjection::default().fov);
        let scene = app.world().entity(camera);
        assert_eq!(scene.get::<Exposure>().unwrap().ev100, 11.0);
        assert_eq!(scene.get::<Tonemapping>(), Some(&Tonemapping::Reinhard));
        assert!(!scene.contains::<Bloom>());
        assert!(scene.contains::<Hdr>());

        undo(&mut app);
        assert_eq!(app.world().get::<Bloom>(camera).unwrap().intensity, 0.5);
        undo(&mut app);
        let restored = app.world().get::<Bloom>(camera).unwrap();
        assert_eq!(restored.intensity, Bloom::OLD_SCHOOL.intensity);
        assert_eq!(restored.composite_mode, Bloom::OLD_SCHOOL.composite_mode);
    }
}
