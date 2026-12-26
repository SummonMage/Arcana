//! Camera cases from `checks/bevy-examples/queue.jsonl`, using Studio's controls.

use super::*;
use arcana_studio::input::camera::SceneCameraPlugin;
use bevy::input::{keyboard::KeyboardInput, mouse::MouseMotion, ButtonState};
use std::time::Duration;

const TARGET: Vec3 = Vec3::new(3.0, 2.0, -4.0);
const HEIGHT: f32 = 600.0;

fn framed() -> (Navigation, CameraPose) {
    let mut nav = Navigation::default();
    let mut pose = CameraPose::default();
    nav.frame(&mut pose, TARGET, 8.0);
    (nav, pose)
}

// Measure what would appear on screen, not just changes to navigation state.
fn screen(nav: &Navigation, pose: CameraPose, point: Vec3) -> Vec2 {
    let mut projection = Projection::Perspective(default());
    nav.apply_projection(&mut projection, default(), true);
    projection.update(800.0, HEIGHT);
    let view = nav.view_rotation(pose).inverse() * (point - Vec3::from(pose.position));
    assert!(view.z < 0.0);
    let ndc = projection.get_clip_from_view().project_point3(view);
    ndc.truncate() * Vec2::new(400.0, -HEIGHT / 2.0)
}

fn drag(nav: &mut Navigation, pose: &mut CameraPose, shift: bool, delta: Vec2) {
    let binding = drag_binding(
        NavigationPreset::Blender,
        MouseButton::Middle,
        Modifiers { shift, ..default() },
    );
    nav.move_pointer(pose, binding, delta, 0.0, HEIGHT);
}

#[test]
fn camera_orbit() {
    let (mut nav, mut pose) = framed();
    drag(&mut nav, &mut pose, false, Vec2::new(90.0, 45.0));
    let offset = Vec3::from(pose.position) - TARGET;
    assert!(offset.x.abs() > 1.0 && offset.y.abs() > 1.0);
    assert!((offset.length() - 8.0).abs() < 1e-5);
    assert!(screen(&nav, pose, TARGET).length() < 0.001);

    let before = screen(&nav, pose, TARGET + Vec3::Y);
    nav.apply(&mut pose, Command::Roll(FRAC_PI_2));
    let after = screen(&nav, pose, TARGET + Vec3::Y);
    assert!(after.abs_diff_eq(before.perp(), 0.001));
    assert!(screen(&nav, pose, TARGET).length() < 0.001);
}

#[test]
fn free_camera_controller() {
    let mut app = App::new();
    app.init_resource::<Time>().add_plugins(SceneCameraPlugin);
    let entity = app
        .world_mut()
        .spawn((SceneCameraEntity, Transform::default()))
        .id();
    app.update();
    let camera = |app: &App| *app.world().get::<Transform>(entity).unwrap();
    let initial = camera(&app);
    app.world_mut()
        .write_message(MouseMotion {
            delta: Vec2::new(100.0, 0.0),
        })
        .unwrap();
    app.update();
    let turned = camera(&app);
    assert_eq!(initial.translation, turned.translation);
    assert_ne!(turned.forward(), initial.forward());

    app.world_mut()
        .write_message(KeyboardInput {
            key_code: KeyCode::KeyW,
            logical_key: bevy::input::keyboard::Key::Character("w".into()),
            state: ButtonState::Pressed,
            text: Some("w".into()),
            repeat: false,
            window: Entity::PLACEHOLDER,
        })
        .unwrap();
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(100));
    app.update();
    let moved = camera(&app);
    assert_eq!(moved.rotation, turned.rotation);
    let travel = moved.translation - turned.translation;
    assert!(travel.normalize().abs_diff_eq(*turned.forward(), 1e-5));
}

#[test]
fn projection_zoom() {
    let (mut nav, mut pose) = framed();
    let edge = TARGET + Vec3::X;
    let mut width = screen(&nav, pose, edge).x;
    for orthographic in [false, true] {
        if orthographic {
            nav.apply(&mut pose, Command::Projection);
            assert!((screen(&nav, pose, edge).x - width).abs() < 0.001);
        }
        nav.move_pointer(&mut pose, None, Vec2::ZERO, 2.0, HEIGHT);
        let zoomed = screen(&nav, pose, edge).x;
        assert!(zoomed > width);
        assert!(screen(&nav, pose, TARGET).length() < 0.001);
        let farther = screen(&nav, pose, edge - Vec3::Z * 2.0).x;
        if orthographic {
            assert!((farther - zoomed).abs() < 0.001);
        } else {
            assert!(farther < zoomed);
        }
        width = zoomed;
    }
}

#[test]
fn pan_camera_controller() {
    let (mut nav, mut pose) = framed();
    nav.apply(&mut pose, Command::Projection);
    let other = TARGET + Vec3::new(1.0, 2.0, 0.0);
    let separation = screen(&nav, pose, other);
    let delta = Vec2::new(72.0, -36.0);
    drag(&mut nav, &mut pose, true, delta);
    assert!(screen(&nav, pose, TARGET).abs_diff_eq(delta, 0.001));
    assert!(screen(&nav, pose, other).abs_diff_eq(delta + separation, 0.001));
    let (_, lines) = wheel_binding(
        NavigationPreset::Blender,
        default(),
        MouseScrollUnit::Pixel,
        Vec2::Y * 75.0,
    );
    nav.move_pointer(&mut pose, None, Vec2::ZERO, lines, HEIGHT);
    let zoomed = screen(&nav, pose, other) - screen(&nav, pose, TARGET);
    assert!(zoomed.length() > separation.length());
    assert!(zoomed.normalize().abs_diff_eq(separation.normalize(), 1e-5));
}

#[test]
fn pan_orbit_camera_minimal() {
    let (mut nav, mut pose) = framed();
    drag(&mut nav, &mut pose, false, Vec2::new(50.0, 20.0));
    assert!(screen(&nav, pose, TARGET).length() < 0.001);
    drag(&mut nav, &mut pose, true, Vec2::X * 80.0);
    let shifted = nav.pivot;
    assert!(shifted.distance(TARGET) > 0.1);
    nav.move_pointer(&mut pose, None, Vec2::ZERO, 1.0, HEIGHT);
    let radius = Vec3::from(pose.position).distance(shifted);
    assert!(radius < 8.0);
    let before = pose.position;
    drag(&mut nav, &mut pose, false, Vec2::new(-80.0, 30.0));
    assert_ne!(pose.position, before);
    assert!((Vec3::from(pose.position).distance(shifted) - radius).abs() < 1e-5);
    assert!(screen(&nav, pose, shifted).length() < 0.001);
}

#[test]
fn pan_orbit_camera_cad() {
    let (mut nav, mut pose) = framed();
    let preset = NavigationPreset::IndustryCompatible;
    let mods = Modifiers {
        alt: true,
        ..default()
    };
    let pan = drag_binding(preset, MouseButton::Middle, mods);
    nav.move_pointer(&mut pose, pan, Vec2::X * 45.0, 0.0, HEIGHT);
    let pivot = nav.pivot;
    assert!(pivot.distance(TARGET) > 0.1);
    let orbit = drag_binding(preset, MouseButton::Left, mods);
    for (key, axis) in [
        (KeyCode::F1, Vec3::Z),
        (KeyCode::F2, Vec3::X),
        (KeyCode::F3, Vec3::Y),
    ] {
        for (ctrl, side) in [(false, 1.0), (true, -1.0)] {
            let snap = key_binding(preset, key, Modifiers { ctrl, ..default() }).unwrap();
            nav.apply(&mut pose, snap);
            let snapped = pivot + axis * side * 8.0;
            assert!(Vec3::from(pose.position).abs_diff_eq(snapped, 1e-5));
            let delta = Vec2::new(40.0, -50.0 * side);
            nav.move_pointer(&mut pose, orbit, delta, 0.0, HEIGHT);
            assert!(Vec3::from(pose.position).distance(snapped) > 0.1);
            assert!(screen(&nav, pose, pivot).length() < 0.001);
        }
    }
}

#[test]
fn pan_orbit_camera_ortho() {
    let (mut nav, mut pose) = framed();
    nav.apply(&mut pose, Command::Projection);
    drag(&mut nav, &mut pose, false, Vec2::new(100.0, -30.0));
    let rotation = nav.view_rotation(pose);
    assert_ne!(rotation, Quat::IDENTITY);
    let delta = Vec2::new(60.0, 30.0);
    drag(&mut nav, &mut pose, true, delta);
    assert!(screen(&nav, pose, TARGET).abs_diff_eq(delta, 0.001));
    let near = TARGET + rotation * Vec3::X;
    let far = near - rotation * Vec3::Z * 5.0;
    let before = screen(&nav, pose, near);
    assert!(before.abs_diff_eq(screen(&nav, pose, far), 0.001));
    nav.move_pointer(&mut pose, None, Vec2::ZERO, 2.0, HEIGHT);
    let after = screen(&nav, pose, near);
    assert!(after.x > before.x);
    assert!(after.abs_diff_eq(screen(&nav, pose, far), 0.001));
}
