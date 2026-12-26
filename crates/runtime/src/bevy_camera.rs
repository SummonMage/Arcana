//! Scene lens settings for an existing camera. Navigation owns its pose and projection type.

use arcana_project::{
    bevy_camera::{Settings, Tone, KIND},
    LoadedProject, Scene,
};
use bevy::{
    camera::{CameraUpdateSystems, Exposure, Hdr},
    core_pipeline::tonemapping::Tonemapping,
    ecs::system::SystemParam,
    post_process::bloom::Bloom,
    prelude::*,
};

/// Both the free camera and the walking/follow cameras are `Camera3d` entities.
/// Apply settings before Bevy updates the camera matrices, without spawning a camera.
pub fn install_player(app: &mut App) {
    app.add_systems(PostUpdate, sync_player.before(CameraUpdateSystems));
}

fn sync_player(project: Res<LoadedProject>, camera: CameraSync<Camera3d>) {
    camera.sync(Some(&project.scene), project.is_changed());
}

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
struct CameraState {
    entity: Option<Entity>,
    applied: Settings,
    fov: Option<f32>,
    exposure: Option<Exposure>,
    tone: Option<Tonemapping>,
    bloom: Option<Bloom>,
    hdr: bool,
}

/// Select the host's scene camera by marker, excluding other views such as editor previews.
#[derive(SystemParam)]
pub struct CameraSync<'w, 's, Marker: Component> {
    commands: Commands<'w, 's>,
    state: Local<'s, CameraState>,
    cameras: Query<
        'w,
        's,
        (
            Entity,
            &'static mut Projection,
            Option<&'static Exposure>,
            Option<&'static Tonemapping>,
            Option<&'static Bloom>,
            Has<Hdr>,
        ),
        With<Marker>,
    >,
}

impl<Marker: Component> CameraSync<'_, '_, Marker> {
    /// Read the scene on edits and camera replacement, keeping the lens in sync with navigation.
    pub fn sync(mut self, scene: Option<&Scene>, changed: bool) {
        let Ok((entity, mut projection, exposure, tone, bloom, hdr)) = self.cameras.single_mut()
        else {
            return;
        };
        let state = &mut *self.state;
        if state.entity != Some(entity) || changed {
            if state.entity != Some(entity) {
                *state = CameraState::default();
                state.entity = Some(entity);
            }
            let settings = scene
                .into_iter()
                .flat_map(|scene| &scene.entities)
                .flat_map(|entity| &entity.components)
                .find(|component| component.kind == KIND)
                .and_then(|component| Settings::from_data(&component.data))
                .unwrap_or_default();
            let previous = state.applied;
            state.applied = settings;
            let mut camera = self.commands.entity(entity);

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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn player_applies_lens_to_existing_and_replacement_cameras_without_moving_them() {
        let mut app = App::new();
        app.insert_resource(LoadedProject {
            scene: serde_json::from_value(json!({
                "name":"test", "entities":[{"id":"lens","components":[{"kind":KIND,"data":{
                    "fov_degrees":65,"tonemapping":"agx","exposure_ev100":8,"bloom_intensity":0.3
                }}]}]
            }))
            .unwrap(),
            ..default()
        });
        install_player(&mut app);
        let ui = app.world_mut().spawn(Camera2d).id();
        app.update();
        assert!(!app.world().entity(ui).contains::<Bloom>());
        for x in [1.0, 2.0] {
            let pose = Transform::from_xyz(x, 3.0, 4.0);
            let id = app.world_mut().spawn((Camera3d::default(), pose)).id();
            app.update();
            let camera = app.world().entity(id);
            assert_eq!(camera.get::<Transform>(), Some(&pose));
            let Projection::Perspective(lens) = camera.get::<Projection>().unwrap() else {
                panic!("expected perspective");
            };
            assert_eq!(lens.fov, 65_f32.to_radians());
            assert_eq!(camera.get::<Tonemapping>(), Some(&Tonemapping::AgX));
            assert_eq!(camera.get::<Exposure>().unwrap().ev100, 8.0);
            assert_eq!(camera.get::<Bloom>().unwrap().intensity, 0.3);
            assert!(camera.contains::<Hdr>());
            app.world_mut().despawn(id);
        }
    }
}
