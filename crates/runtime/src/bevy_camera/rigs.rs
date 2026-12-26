use super::*;
use arcana_project::bevy_camera::Rig;
use bevy::camera::ScalingMode;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollPixelsPerLine};

#[derive(Default)]
pub(super) struct State {
    rig: Option<Rig>,
    rotation: Quat,
    eye: Option<Vec3>,
    camera: Option<Entity>,
}

// Store the orbit separately: the player's free camera writes Transform in
// Update. The Studio editing viewport continues to own its navigation.
pub(super) fn drive(
    project: Res<LoadedProject>,
    mut state: Local<State>,
    mut cameras: Query<(Entity, &mut Transform, &mut Projection), With<Camera3d>>,
    motion: Option<Res<AccumulatedMouseMotion>>,
    scroll: Option<Res<AccumulatedMouseScroll>>,
    pixels: Option<Res<MouseScrollPixelsPerLine>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    time: Option<Res<Time>>,
) {
    let Ok((id, mut pose, mut projection)) = cameras.single_mut() else {
        return;
    };
    if project.is_changed() || state.camera != Some(id) {
        let source = project.scene.entities.iter().find_map(|entity| {
            let camera = entity.components.iter().find(|c| c.kind == KIND)?;
            Some((entity, Settings::from_data(&camera.data)?.rig?))
        });
        let rig = source.map(|(_, rig)| rig);
        state.eye = source.and_then(|(entity, _)| arcana_project::bevy_camera::eye(entity))
            .map(Vec3::from_array);
        if rig != state.rig || state.camera != Some(id) {
            if rig == Some(Rig::ProjectionZoom) {
                *projection = orthographic();
            } else if state.rig == Some(Rig::ProjectionZoom) {
                *projection = Projection::default();
            }
            state.rotation = Transform::from_xyz(5., 5., 5.)
                .looking_at(Vec3::ZERO, Vec3::Y).rotation;
            state.rig = rig;
            state.camera = Some(id);
        }
    }
    match state.rig {
        None => {}
        Some(Rig::LookAtOrigin) => {
            if let Some(eye) = state.eye {
                *pose = Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y);
            }
        }
        Some(Rig::Orbit) => {
            let roll = buttons.map_or(0., |b| {
                (i32::from(b.pressed(MouseButton::Right)) - i32::from(b.pressed(MouseButton::Left))) as f32
            });
            state.rotation = orbit(
                state.rotation,
                motion.map_or(Vec2::ZERO, |m| m.delta),
                roll * time.map_or(0., |t| t.delta_secs()),
            );
            pose.rotation = state.rotation;
            pose.translation = pose.back() * 20.0;
        }
        Some(Rig::ProjectionZoom) => {
            *pose = Transform::from_xyz(5., 5., 5.).looking_at(Vec3::ZERO, Vec3::Y);
            let lines = scroll.zip(pixels).map_or(0., |(s, p)| s.to_lines(&p).delta.y);
            let toggle = keys.is_some_and(|k| k.just_pressed(KeyCode::Space));
            if toggle || lines != 0.0 {
                zoom(&mut projection, toggle, lines);
            }
        }
    }
}

fn orbit(previous: Quat, movement: Vec2, roll_delta: f32) -> Quat {
    let (yaw, pitch, roll) = previous.to_euler(EulerRot::YXZ);
    let limit = std::f32::consts::FRAC_PI_2 - 0.01;
    Quat::from_euler(
        EulerRot::YXZ,
        yaw + movement.x * 0.004,
        (pitch + movement.y * 0.003).clamp(-limit, limit),
        roll + roll_delta,
    )
}

fn orthographic() -> Projection {
    Projection::Orthographic(OrthographicProjection {
        scaling_mode: ScalingMode::FixedVertical { viewport_height: 5.0 },
        ..OrthographicProjection::default_3d()
    })
}

fn zoom(projection: &mut Projection, toggle: bool, lines: f32) {
    let min_fov = std::f32::consts::PI / 5.;
    if toggle {
        *projection = match projection {
            Projection::Perspective(_) => orthographic(),
            Projection::Orthographic(_) => Projection::Perspective(PerspectiveProjection {
                fov: min_fov,
                ..default()
            }),
            _ => return,
        };
    }
    match projection {
        Projection::Orthographic(o) => o.scale = (o.scale * (1. - lines * 0.2)).clamp(0.1, 10.),
        Projection::Perspective(p) => {
            p.fov = (p.fov - lines * 0.05).clamp(min_fov, std::f32::consts::PI - 0.2);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_is_frame_independent_and_pitch_stops_short_of_poles() {
        let q = orbit(Quat::IDENTITY, Vec2::new(25., -100.), -0.2);
        let (yaw, pitch, roll) = q.to_euler(EulerRot::YXZ);
        assert!(Vec3::new(yaw, pitch, roll).abs_diff_eq(Vec3::new(0.1, -0.3, -0.2), 1e-5));
        let q = orbit(q, Vec2::new(0., 10000.), 0.);
        assert!((q.to_euler(EulerRot::YXZ).1 - std::f32::consts::FRAC_PI_2 + 0.01).abs() < 1e-4);
    }

    #[test]
    fn projection_switch_and_zoom_match_reference() {
        let mut projection = Projection::default();
        zoom(&mut projection, false, 100.);
        assert!(matches!(&projection, Projection::Perspective(p) if p.fov == std::f32::consts::PI / 5.));
        zoom(&mut projection, true, 1.);
        assert!(matches!(&projection, Projection::Orthographic(o) if o.scale == 0.8));
        zoom(&mut projection, false, 1.);
        assert!(matches!(&projection, Projection::Orthographic(o) if (o.scale-0.64).abs() < 1e-6));
        zoom(&mut projection, true, 0.);
        assert!(matches!(&projection, Projection::Perspective(p) if p.fov == std::f32::consts::PI / 5.));
    }
}
