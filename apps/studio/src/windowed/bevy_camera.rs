//! Apply scene lens settings after navigation without owning camera pose or sky.

use arcana_project::bevy_camera::{Settings, Tone, KIND};
use arcana_studio::{input::camera::SceneCameraEntity, session::StudioSession};
use bevy::{
    camera::{Exposure, Hdr},
    core_pipeline::tonemapping::Tonemapping,
    post_process::bloom::Bloom,
    prelude::*,
};

fn tonemapping(tone: Tone) -> Tonemapping {
    match tone {
        Tone::Linear => Tonemapping::Linear,
        Tone::Reinhard => Tonemapping::Reinhard,
        Tone::ReinhardLuminance => Tonemapping::ReinhardLuminance,
        Tone::AcesFitted => Tonemapping::AcesFitted,
        Tone::Agx => Tonemapping::AgX,
        Tone::TonyMcMapface => Tonemapping::TonyMcMapface,
        Tone::BlenderFilmic => Tonemapping::BlenderFilmic,
        Tone::KhronosPbrNeutral => Tonemapping::KhronosPbrNeutral,
    }
}

#[derive(Default)]
pub(super) struct CameraState {
    entity: Option<Entity>,
    applied: Settings,
    fov: Option<f32>,
    exposure: Option<Exposure>,
    tone: Option<Tonemapping>,
    bloom: Option<Bloom>,
    hdr: bool,
}

pub(super) fn sync(
    mut commands: Commands,
    session: Res<StudioSession>,
    mut state: Local<CameraState>,
    mut cameras: Query<
        (
            Entity,
            &mut Projection,
            Option<&Exposure>,
            Option<&Tonemapping>,
            Option<&Bloom>,
            Has<Hdr>,
        ),
        With<SceneCameraEntity>,
    >,
) {
    let Ok((entity, mut projection, exposure, tone, bloom, hdr)) = cameras.single_mut() else {
        return;
    };
    if state.entity != Some(entity) || session.is_changed() {
        if state.entity != Some(entity) {
            *state = CameraState::default();
            state.entity = Some(entity);
        }
        let settings = session
            .scene()
            .into_iter()
            .flat_map(|scene| &scene.entities)
            .flat_map(|entity| &entity.components)
            .find(|component| component.kind == KIND)
            .and_then(|component| Settings::from_data(&component.data))
            .unwrap_or_default();
        let previous = state.applied;
        state.applied = settings;
        let mut camera = commands.entity(entity);

        // Snapshot only fields we override, once, even across repeated edits.
        if settings.exposure_ev100 != previous.exposure_ev100 {
            if previous.exposure_ev100.is_none() {
                state.exposure = exposure.copied();
            }
            if let Some(ev100) = settings.exposure_ev100 {
                camera.insert(Exposure {
                    ev100: ev100 as f32,
                });
            } else if let Some(original) = state.exposure.take() {
                camera.insert(original);
            } else {
                camera.remove::<Exposure>();
            }
        }
        if settings.tonemapping != previous.tonemapping {
            if previous.tonemapping.is_none() {
                state.tone = tone.copied();
            }
            if let Some(value) = settings.tonemapping {
                camera.insert(tonemapping(value));
            } else if let Some(original) = state.tone.take() {
                camera.insert(original);
            } else {
                camera.remove::<Tonemapping>();
            }
        }
        if settings.bloom_intensity != previous.bloom_intensity {
            if previous.bloom_intensity.is_none() {
                state.bloom = bloom.cloned();
                state.hdr = hdr;
            }
            if let Some(intensity) = settings.bloom_intensity.filter(|v| *v > 0.0) {
                camera.insert(Bloom {
                    intensity: intensity as f32,
                    ..state.bloom.clone().unwrap_or(Bloom::NATURAL)
                });
            } else {
                if let (None, Some(original)) = (settings.bloom_intensity, &state.bloom) {
                    camera.insert(original.clone());
                } else {
                    camera.remove::<Bloom>();
                }
                // Bloom requires Hdr, but removing it doesn't undo that insertion.
                if !state.hdr && previous.bloom_intensity.is_some_and(|v| v > 0.0) {
                    camera.remove::<Hdr>();
                }
            }
        }
    }

    // Navigation can replace the projection without a scene edit. Never replace
    // orthographic/custom projections, or reset aspect and clipping planes.
    if let Projection::Perspective(lens) = &*projection {
        let target = if let Some(degrees) = state.applied.fov_degrees {
            state.fov.get_or_insert(lens.fov);
            Some((degrees as f32).to_radians())
        } else {
            state.fov.take()
        };
        if let Some(fov) = target.filter(|fov| *fov != lens.fov) {
            if let Projection::Perspective(lens) = &mut *projection {
                lens.fov = fov;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_project::{Entity as SceneEntity, EntityId};
    use arcana_studio::{edit_history::EditSource, proposals::component};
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
