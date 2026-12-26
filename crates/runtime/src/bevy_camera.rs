//! Scene lens settings and opt-in player controls for an existing camera.

use arcana_project::{
    bevy_camera::{Settings, Tone, KIND},
    LoadedProject, Scene,
};
use bevy::{
    anti_alias::{contrast_adaptive_sharpening::ContrastAdaptiveSharpening, fxaa::Fxaa},
    camera::{CameraUpdateSystems, Exposure, Hdr},
    core_pipeline::tonemapping::Tonemapping,
    ecs::{
        query::QueryData,
        system::{EntityCommands, SystemParam},
    },
    post_process::{
        bloom::Bloom,
        dof::DepthOfField,
        effect_stack::{ChromaticAberration, Vignette},
    },
    prelude::*,
};

/// Both the free camera and the walking/follow cameras are `Camera3d` entities.
/// Apply settings before Bevy updates the camera matrices, without spawning a camera.
pub fn install_player(app: &mut App) {
    app.add_systems(PostUpdate, rigs::drive.before(TransformSystems::Propagate).before(sync_player));
    app.add_systems(PostUpdate, sync_player.before(CameraUpdateSystems));
}

mod rigs;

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
    fxaa: Option<Fxaa>,
    msaa: Option<Msaa>,
    aberration: Option<ChromaticAberration>,
    focus: Option<DepthOfField>,
    sharpen: Option<ContrastAdaptiveSharpening>,
    vignette: Option<Vignette>,
}

#[derive(QueryData)]
#[query_data(mutable)]
struct CameraView {
    entity: Entity,
    projection: &'static mut Projection,
    exposure: Option<&'static Exposure>,
    tone: Option<&'static Tonemapping>,
    bloom: Option<&'static Bloom>,
    hdr: Has<Hdr>,
    fxaa: Option<&'static Fxaa>,
    msaa: Option<&'static Msaa>,
    aberration: Option<&'static ChromaticAberration>,
    focus: Option<&'static DepthOfField>,
    sharpen: Option<&'static ContrastAdaptiveSharpening>,
    vignette: Option<&'static Vignette>,
}

// Snapshot only on the first override. Explicit off removes a component but
// retains its snapshot, whereas omitting the field restores the host's value.
fn override_component<T: Component + Clone, V: PartialEq>(
    camera: &mut EntityCommands,
    saved: &mut Option<T>,
    current: Option<&T>,
    previous: Option<V>,
    next: Option<V>,
    build: impl FnOnce(V, Option<T>) -> Option<T>,
) {
    if previous == next {
        return;
    }
    if previous.is_none() {
        *saved = current.cloned();
    }
    let target = match next {
        Some(value) => build(value, saved.clone()),
        None => saved.take(),
    };
    if let Some(target) = target {
        camera.insert(target);
    } else {
        camera.remove::<T>();
    }
}

fn anti_alias(settings: Settings) -> (Option<bool>, Option<Msaa>) {
    match (settings.fxaa, settings.msaa_samples) {
        (Some(true), _) => (Some(true), Some(Msaa::Off)),
        (_, Some(4)) => (Some(false), Some(Msaa::Sample4)),
        (fxaa, Some(1)) => (fxaa, Some(Msaa::Off)),
        (fxaa, _) => (fxaa, None),
    }
}

fn focus(settings: Settings) -> Option<(f64, Option<f64>)> {
    settings
        .focus_distance
        .map(|distance| (distance, settings.aperture_f_stops))
}

/// Select the host's scene camera by marker, excluding other views such as editor previews.
#[derive(SystemParam)]
pub struct CameraSync<'w, 's, Marker: Component> {
    commands: Commands<'w, 's>,
    state: Local<'s, CameraState>,
    cameras: Query<'w, 's, CameraView, With<Marker>>,
}

impl<Marker: Component> CameraSync<'_, '_, Marker> {
    /// Read the scene on edits and camera replacement, keeping the lens in sync with navigation.
    pub fn sync(mut self, scene: Option<&Scene>, changed: bool) {
        let Ok(view) = self.cameras.single_mut() else {
            return;
        };
        let entity = view.entity;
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

            override_component(
                &mut camera,
                &mut state.exposure,
                view.exposure,
                previous.exposure_ev100,
                settings.exposure_ev100,
                |ev100, _| {
                    Some(Exposure {
                        ev100: ev100 as f32,
                    })
                },
            );
            override_component(
                &mut camera,
                &mut state.tone,
                view.tone,
                previous.tonemapping,
                settings.tonemapping,
                |value, _| Some(tonemapping(value)),
            );
            if previous.bloom_intensity.is_none() {
                state.hdr = view.hdr;
            }
            override_component(
                &mut camera,
                &mut state.bloom,
                view.bloom,
                previous.bloom_intensity,
                settings.bloom_intensity,
                |intensity, original| {
                    (intensity > 0.0).then(|| Bloom {
                        intensity: intensity as f32,
                        ..original.unwrap_or_default()
                    })
                },
            );
            // Bloom requires Hdr, but removing it doesn't undo that insertion.
            if !state.hdr
                && previous.bloom_intensity.is_some_and(|v| v > 0.0)
                && !settings.bloom_intensity.is_some_and(|v| v > 0.0)
            {
                camera.remove::<Hdr>();
            }
            let (old_fxaa, old_msaa) = anti_alias(previous);
            let (fxaa, msaa) = anti_alias(settings);
            override_component(
                &mut camera,
                &mut state.fxaa,
                view.fxaa,
                old_fxaa,
                fxaa,
                |enabled, original| {
                    enabled.then(|| Fxaa {
                        enabled,
                        ..original.unwrap_or_default()
                    })
                },
            );
            override_component(
                &mut camera,
                &mut state.msaa,
                view.msaa,
                old_msaa,
                msaa,
                |mode, _| Some(mode),
            );
            override_component(
                &mut camera,
                &mut state.aberration,
                view.aberration,
                previous.chromatic_aberration,
                settings.chromatic_aberration,
                |intensity, original| {
                    (intensity > 0.0).then(|| ChromaticAberration {
                        intensity: intensity as f32,
                        ..original.unwrap_or_default()
                    })
                },
            );
            // Bevy extracts this effect only for a perspective projection.
            override_component(
                &mut camera,
                &mut state.focus,
                view.focus,
                focus(previous),
                focus(settings),
                |(distance, aperture), original| {
                    (distance > 0.0).then(|| {
                        let mut effect = original.unwrap_or_default();
                        effect.focal_distance = distance as f32;
                        if let Some(stops) = aperture {
                            effect.aperture_f_stops = stops as f32;
                        }
                        effect
                    })
                },
            );
            override_component(
                &mut camera,
                &mut state.sharpen,
                view.sharpen,
                previous.sharpen_strength,
                settings.sharpen_strength,
                |strength, original| {
                    (strength > 0.0).then(|| ContrastAdaptiveSharpening {
                        enabled: true,
                        sharpening_strength: strength as f32,
                        ..original.unwrap_or_default()
                    })
                },
            );
            override_component(
                &mut camera,
                &mut state.vignette,
                view.vignette,
                previous.vignette_intensity,
                settings.vignette_intensity,
                |intensity, original| {
                    (intensity > 0.0).then(|| Vignette {
                        intensity: intensity as f32,
                        ..original.unwrap_or_default()
                    })
                },
            );
        }

        // Navigation can replace the projection without a scene edit. Never replace
        // orthographic/custom projections, or reset aspect and clipping planes.
        let mut projection = view.projection;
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

    fn project(data: serde_json::Value) -> LoadedProject {
        LoadedProject {
            scene: serde_json::from_value(json!({
                "name":"test", "entities":[{"id":"lens","components":[{"kind":KIND,"data":data}]}]
            }))
            .unwrap(),
            ..default()
        }
    }

    #[test]
    fn fixed_camera_requires_an_eye_and_follows_edits() {
        let mut loaded = project(json!({"rig":"look_at_origin"}));
        assert!(!arcana_project::validate_scene(&loaded.scene).is_valid());
        loaded.scene.entities[0].components.push(arcana_project::Component {
            kind: "Transform".into(),
            data: json!([0., 0., 0.]),
        });
        assert!(!arcana_project::validate_scene(&loaded.scene).is_valid());
        let mut app = App::new();
        install_player(&mut app);
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        for eye in [Vec3::new(-2.5, 4.5, 9.), Vec3::new(5., 10., 10.)] {
            loaded.scene.entities[0].components[1].data = json!({"translation":eye.to_array()});
            assert!(arcana_project::validate_scene(&loaded.scene).is_valid());
            app.insert_resource(loaded.clone());
            app.update();
            let pose = app.world().get::<Transform>(camera).unwrap();
            assert_eq!(pose.translation, eye);
            assert!(pose.forward().as_vec3().abs_diff_eq(-eye.normalize(), 1e-5));
        }
    }

    #[test]
    fn camera_orbit() {
        use bevy::input::mouse::AccumulatedMouseMotion;
        let mut app = App::new();
        app.add_plugins(TransformPlugin);
        app.insert_resource(project(json!({"rig":"orbit"})));
        install_player(&mut app);
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        app.update();
        let start = app.world().get::<GlobalTransform>(camera).unwrap().compute_transform();
        let look = Transform::from_xyz(5., 5., 5.).looking_at(Vec3::ZERO, Vec3::Y);
        assert!(start.translation.abs_diff_eq(*look.back() * 20., 1e-4));
        app.insert_resource(AccumulatedMouseMotion { delta: Vec2::new(50., -30.) });
        app.update();
        let (yaw, pitch, roll) = look.rotation.to_euler(EulerRot::YXZ);
        let rotated = Quat::from_euler(EulerRot::YXZ, yaw + 0.2, pitch - 0.09, roll);
        let expected = rotated * Vec3::Z * 20.;
        let position = |app: &App| app.world().get::<GlobalTransform>(camera).unwrap().translation();
        assert!(position(&app).abs_diff_eq(expected, 1e-4));
        app.insert_resource(AccumulatedMouseMotion::default());
        app.world_mut().entity_mut(camera).insert(Transform::IDENTITY);
        app.update();
        assert!(position(&app).abs_diff_eq(expected, 1e-4));
    }

    #[test]
    fn projection_zoom() {
        use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollPixelsPerLine};
        let mut app = App::new();
        app.add_plugins(TransformPlugin);
        app.insert_resource(project(json!({"rig":"projection_zoom"})));
        app.init_resource::<MouseScrollPixelsPerLine>();
        app.init_resource::<ButtonInput<KeyCode>>();
        install_player(&mut app);
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        let scroll = |app: &mut App, lines| {
            app.insert_resource(AccumulatedMouseScroll {
                delta: Vec2::new(0., lines),
                ..default()
            });
            app.update();
            app.world().get::<Projection>(camera).unwrap().clone()
        };
        assert!(matches!(scroll(&mut app, 1.), Projection::Orthographic(o) if (o.scale - 0.8).abs() < 1e-6));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Space);
        assert!(matches!(scroll(&mut app, -2.), Projection::Perspective(p)
            if (p.fov - std::f32::consts::PI / 5. - 0.1).abs() < 1e-6));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
        assert!(matches!(scroll(&mut app, -100.), Projection::Perspective(p)
            if (p.fov - (std::f32::consts::PI - 0.2)).abs() < 1e-6));
        let pose = app.world().get::<GlobalTransform>(camera).unwrap();
        assert!(pose.translation().abs_diff_eq(Vec3::splat(5.), 1e-6));
        assert!(pose.forward().abs_diff_eq(-Vec3::ONE.normalize(), 1e-6));
    }

    #[test]
    fn player_switches_anti_aliasing_and_restores_the_original_camera() {
        let mut app = App::new();
        install_player(&mut app);
        app.insert_resource(project(json!({"fxaa":true})));
        let id = app
            .world_mut()
            .spawn((
                Camera3d::default(),
                Msaa::Off,
                Fxaa {
                    enabled: false,
                    ..default()
                },
            ))
            .id();
        app.update();
        let camera = app.world().entity(id);
        assert!(camera.get::<Fxaa>().unwrap().enabled);
        assert_eq!(camera.get::<Msaa>(), Some(&Msaa::Off));

        app.insert_resource(project(json!({"msaa_samples":4})));
        app.update();
        let camera = app.world().entity(id);
        assert!(!camera.contains::<Fxaa>());
        assert_eq!(camera.get::<Msaa>(), Some(&Msaa::Sample4));

        app.insert_resource(project(json!({"fov_degrees":60})));
        app.update();
        let camera = app.world().entity(id);
        assert!(!camera.get::<Fxaa>().unwrap().enabled);
        assert_eq!(camera.get::<Msaa>(), Some(&Msaa::Off));
    }

    #[test]
    fn player_applies_lens_to_existing_and_replacement_cameras_without_moving_them() {
        let mut app = App::new();
        app.insert_resource(project(json!({
            "fov_degrees":65,"tonemapping":"agx","exposure_ev100":8,"bloom_intensity":0.3,
            "fxaa":true, "focus_distance":4, "aperture_f_stops":0.5,
            "chromatic_aberration":0.04, "sharpen_strength":0.6, "vignette_intensity":0.7
        })));
        install_player(&mut app);
        let ui = app.world_mut().spawn(Camera2d).id();
        app.update();
        assert!(!app.world().entity(ui).contains::<Bloom>());
        assert!(!app.world().entity(ui).contains::<Fxaa>());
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
            assert!(camera.get::<Fxaa>().unwrap().enabled);
            assert_eq!(camera.get::<Msaa>(), Some(&Msaa::Off));
            let focus = camera.get::<DepthOfField>().unwrap();
            assert_eq!((focus.focal_distance, focus.aperture_f_stops), (4.0, 0.5));
            assert_eq!(camera.get::<ChromaticAberration>().unwrap().intensity, 0.04);
            let cas = camera.get::<ContrastAdaptiveSharpening>().unwrap();
            assert!(cas.enabled);
            assert_eq!(cas.sharpening_strength, 0.6);
            assert_eq!(camera.get::<Vignette>().unwrap().intensity, 0.7);
            app.world_mut().despawn(id);
        }
    }
}
