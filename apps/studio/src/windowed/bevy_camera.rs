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
        anti_alias::{contrast_adaptive_sharpening::ContrastAdaptiveSharpening, fxaa::Fxaa},
        camera::{Exposure, Hdr},
        core_pipeline::tonemapping::Tonemapping,
        post_process::{
            bloom::Bloom,
            dof::DepthOfField,
            effect_stack::{ChromaticAberration, Vignette},
        },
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
            "fov_degrees":70, "exposure_ev100":8, "tonemapping":"agx", "bloom_intensity":0.4,
            "fxaa":true, "chromatic_aberration":0.04, "focus_distance":4,
            "sharpen_strength":0.6, "vignette_intensity":0.7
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
        assert!(scene.get::<Fxaa>().unwrap().enabled);
        assert_eq!(scene.get::<Msaa>(), Some(&Msaa::Off));
        assert!(scene.contains::<ChromaticAberration>());
        assert!(scene.contains::<DepthOfField>());
        assert!(scene.contains::<ContrastAdaptiveSharpening>());
        assert!(scene.contains::<Vignette>());
        assert_eq!(lens(&app, other).fov, PerspectiveProjection::default().fov);
        assert!(!app.world().entity(other).contains::<Bloom>());
        assert!(!app.world().entity(other).contains::<Fxaa>());

        undo(&mut app);
        assert_eq!(lens(&app, camera).fov, 0.75);
        let scene = app.world().entity(camera);
        assert!(!scene.contains::<Exposure>());
        assert!(!scene.contains::<Tonemapping>());
        assert!(!scene.contains::<Bloom>());
        assert!(!scene.contains::<Hdr>());
        assert!(!scene.contains::<Fxaa>());
        assert!(!scene.contains::<Msaa>());
        assert!(!scene.contains::<ChromaticAberration>());
        assert!(!scene.contains::<DepthOfField>());
        assert!(!scene.contains::<ContrastAdaptiveSharpening>());
        assert!(!scene.contains::<Vignette>());
    }

    #[test]
    fn partial_edits_and_projection_switches_preserve_custom_defaults() {
        let mut app = app(json!({
            "fov_degrees":55, "exposure_ev100":8, "tonemapping":"linear", "bloom_intensity":0.5,
            "fxaa":true, "focus_distance":4, "aperture_f_stops":0.5, "vignette_intensity":0.7
        }));
        let camera = app
            .world_mut()
            .spawn((
                SceneCameraEntity,
                Projection::Orthographic(OrthographicProjection::default_3d()),
                Tonemapping::Reinhard,
                Exposure { ev100: 11.0 },
                Bloom::OLD_SCHOOL,
                Msaa::Sample4,
                Vignette {
                    radius: 0.4,
                    intensity: 0.2,
                    ..default()
                },
                DepthOfField {
                    focal_distance: 12.0,
                    aperture_f_stops: 2.8,
                    ..default()
                },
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
        let scene = app.world().entity(camera);
        assert_eq!(scene.get::<Msaa>(), Some(&Msaa::Off));
        let vignette = scene.get::<Vignette>().unwrap();
        assert_eq!((vignette.intensity, vignette.radius), (0.7, 0.4));
        let focus = scene.get::<DepthOfField>().unwrap();
        assert_eq!((focus.focal_distance, focus.aperture_f_stops), (4.0, 0.5));

        let mut session = app.world_mut().resource_mut::<StudioSession>();
        let edit = ChangeProposal::new(
            "disable-effects",
            session.revision(),
            vec![Change::SetComponent {
                entity: EntityId("lens".into()),
                component: component(
                    KIND,
                    json!({"bloom_intensity":0,"vignette_intensity":0,"focus_distance":5}),
                ),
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
        assert!(!scene.contains::<Vignette>());
        assert!(!scene.contains::<Fxaa>());
        assert_eq!(scene.get::<Msaa>(), Some(&Msaa::Sample4));
        let focus = scene.get::<DepthOfField>().unwrap();
        assert_eq!((focus.focal_distance, focus.aperture_f_stops), (5.0, 2.8));

        undo(&mut app);
        assert_eq!(app.world().get::<Bloom>(camera).unwrap().intensity, 0.5);
        assert_eq!(app.world().get::<Vignette>(camera).unwrap().intensity, 0.7);
        undo(&mut app);
        let scene = app.world().entity(camera);
        assert_eq!(scene.get::<DepthOfField>().unwrap().focal_distance, 12.0);
        assert_eq!(scene.get::<Vignette>().unwrap().intensity, 0.2);
        assert_eq!(scene.get::<Msaa>(), Some(&Msaa::Sample4));
        let restored = app.world().get::<Bloom>(camera).unwrap();
        assert_eq!(restored.intensity, Bloom::OLD_SCHOOL.intensity);
        assert_eq!(restored.composite_mode, Bloom::OLD_SCHOOL.composite_mode);
    }
}
