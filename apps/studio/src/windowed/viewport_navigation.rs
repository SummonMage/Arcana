use std::f32::consts::{FRAC_PI_2, PI};

use arcana_studio::input::camera::{CameraPose, SceneCamera, SceneCameraEntity};
use bevy::camera::ScalingMode;
use bevy::input::mouse::MouseScrollUnit;
use bevy::prelude::*;

use super::{live, preferences::NavigationPreset};

#[cfg(test)]
mod examples;

#[derive(Clone, Copy, Default)]
pub(super) struct Modifiers {
    shift: bool,
    ctrl: bool,
    alt: bool,
    super_key: bool,
}

impl Modifiers {
    pub fn read(keys: &ButtonInput<KeyCode>) -> Self {
        Self {
            shift: keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]),
            ctrl: keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]),
            alt: keys.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]),
            super_key: keys.any_pressed([KeyCode::SuperLeft, KeyCode::SuperRight]),
        }
    }

    pub fn live_camera_switch(self, preset: NavigationPreset, key: KeyCode, walking: bool) -> bool {
        preset != NavigationPreset::IndustryCompatible
            || !matches!(key, KeyCode::F1 | KeyCode::F2 | KeyCode::F3 | KeyCode::F5)
            || walking
            || self.shift
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Drag {
    Orbit,
    Pan,
    Zoom,
    Dolly,
}

pub(super) fn drag_binding(
    preset: NavigationPreset,
    button: MouseButton,
    mods: Modifiers,
) -> Option<Drag> {
    if mods.super_key {
        return None;
    }
    match (preset, button) {
        (NavigationPreset::Blender, MouseButton::Middle) if !mods.alt => {
            Some(match (mods.shift, mods.ctrl) {
                (false, false) => Drag::Orbit,
                (true, false) => Drag::Pan,
                (false, true) => Drag::Zoom,
                (true, true) => Drag::Dolly,
            })
        }
        (NavigationPreset::IndustryCompatible, _) if mods.alt && !mods.ctrl && !mods.shift => {
            match button {
                MouseButton::Left => Some(Drag::Orbit),
                MouseButton::Middle => Some(Drag::Pan),
                MouseButton::Right => Some(Drag::Zoom),
                _ => None,
            }
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Command {
    Axis(f32, f32),
    Orbit(Vec2),
    Opposite,
    Pan(Vec2),
    Roll(f32),
    Projection,
    Zoom(f32),
    Dolly(f32),
    FrameSelected,
    FrameAll,
}

pub(super) fn wheel_binding(
    preset: NavigationPreset,
    mods: Modifiers,
    unit: MouseScrollUnit,
    delta: Vec2,
) -> (Option<Command>, f32) {
    let scroll = delta
        * match unit {
            MouseScrollUnit::Line => 1.0,
            MouseScrollUnit::Pixel => 1.0 / 75.0,
        };
    if mods.super_key {
        return (None, 0.0);
    }
    match preset {
        NavigationPreset::Blender if !mods.alt && mods.shift && mods.ctrl => {
            (Some(Command::Roll(scroll.y * 15_f32.to_radians())), 0.0)
        }
        NavigationPreset::Blender if !mods.alt && mods.shift => {
            (Some(Command::Pan(Vec2::new(scroll.x, scroll.y) * 0.1)), 0.0)
        }
        NavigationPreset::Blender if !mods.alt && mods.ctrl => {
            (Some(Command::Pan(Vec2::new(scroll.y, 0.0) * 0.1)), 0.0)
        }
        NavigationPreset::IndustryCompatible if mods.shift || mods.ctrl => (None, 0.0),
        _ => (
            (scroll.x != 0.0).then_some(Command::Pan(Vec2::new(scroll.x * 0.1, 0.0))),
            scroll.y,
        ),
    }
}

impl Command {
    pub fn repeats(self) -> bool {
        matches!(
            self,
            Self::Orbit(_) | Self::Pan(_) | Self::Roll(_) | Self::Zoom(_) | Self::Dolly(_)
        )
    }
}

pub(super) fn key_binding(
    preset: NavigationPreset,
    key: KeyCode,
    mods: Modifiers,
) -> Option<Command> {
    use KeyCode as K;
    use NavigationPreset as P;

    if mods.alt || mods.super_key {
        return None;
    }
    let axis = match (preset, key) {
        (P::Blender, K::Numpad1) | (P::IndustryCompatible, K::F1) => {
            Some(if mods.ctrl { (PI, 0.0) } else { (0.0, 0.0) })
        }
        (P::Blender, K::Numpad3) | (P::IndustryCompatible, K::F2) => {
            Some((if mods.ctrl { -FRAC_PI_2 } else { FRAC_PI_2 }, 0.0))
        }
        (P::Blender, K::Numpad7) | (P::IndustryCompatible, K::F3) => {
            Some((0.0, if mods.ctrl { FRAC_PI_2 } else { -FRAC_PI_2 }))
        }
        _ => None,
    };
    if let Some((yaw, pitch)) = axis {
        return (!mods.shift).then_some(Command::Axis(yaw, pitch));
    }

    let scroll = match (preset, key, mods.ctrl) {
        (_, K::NumpadAdd, false) | (P::Blender, K::Equal, true) => Some(1.0),
        (_, K::NumpadSubtract, false) | (P::Blender, K::Minus, true) => Some(-1.0),
        _ => None,
    };
    if let Some(lines) = scroll {
        return Some(if mods.shift {
            Command::Dolly(lines)
        } else {
            Command::Zoom(lines)
        });
    }

    let step = 15_f32.to_radians();
    Some(match (preset, key, mods.ctrl, mods.shift) {
        (P::Blender, K::NumpadDecimal, _, false)
        | (P::IndustryCompatible, K::KeyF, false, false) => Command::FrameSelected,
        (P::Blender, K::Home, _, false) | (P::IndustryCompatible, K::KeyA, false, _) => {
            Command::FrameAll
        }
        (P::Blender, K::KeyC, false, true) => Command::FrameAll,
        (P::Blender, K::Numpad5, false, false) => Command::Projection,
        (P::Blender, K::Numpad9, false, false) | (P::IndustryCompatible, K::F5, false, false) => {
            Command::Opposite
        }
        (P::Blender, K::Numpad4, false, true) => Command::Roll(step),
        (P::Blender, K::Numpad6, false, true) => Command::Roll(-step),
        (P::Blender, key, ctrl, false) => {
            let direction = match key {
                K::Numpad2 => Vec2::NEG_Y,
                K::Numpad4 => Vec2::NEG_X,
                K::Numpad6 => Vec2::X,
                K::Numpad8 => Vec2::Y,
                _ => return None,
            };
            if ctrl {
                Command::Pan(direction * 0.1)
            } else {
                Command::Orbit(direction * Vec2::new(step, -step))
            }
        }
        _ => return None,
    })
}

#[derive(Default, Resource)]
pub(super) struct Navigation {
    pivot: Vec3,
    distance: f32,
    roll: f32,
    orthographic: bool,
    axis_view: bool,
    previous: Option<CameraPose>,
    pub drag: Option<(MouseButton, Drag)>,
    /// Retain the consumed press through Update, including a same-frame release.
    pub consumed_left: bool,
}

fn rotation(pose: CameraPose) -> Quat {
    Quat::from_rotation_y(pose.yaw) * Quat::from_rotation_x(pose.pitch)
}

impl Navigation {
    pub fn update_drag(
        &mut self,
        enabled: bool,
        hovering: bool,
        preset: NavigationPreset,
        buttons: &ButtonInput<MouseButton>,
        modifiers: Modifiers,
    ) {
        self.consumed_left = false;
        if !enabled
            || self
                .drag
                .is_some_and(|(button, _)| !buttons.pressed(button))
        {
            self.drag = None;
        }
        if enabled && hovering && self.drag.is_none() {
            self.drag = [MouseButton::Left, MouseButton::Middle, MouseButton::Right]
                .into_iter()
                .filter(|&button| buttons.just_pressed(button))
                .find_map(|button| {
                    drag_binding(preset, button, modifiers).map(|drag| (button, drag))
                });
        }
        self.consumed_left = self
            .drag
            .is_some_and(|(button, _)| button == MouseButton::Left);
    }

    fn sync(&mut self, pose: CameraPose) {
        if self.previous != Some(pose) {
            if self.previous.is_none() {
                self.distance = 5.0;
            }
            self.pivot = Vec3::from(pose.position) - rotation(pose) * Vec3::Z * self.distance;
            self.previous = Some(pose);
        }
    }

    pub fn set_frame(&mut self, pose: CameraPose, center: Vec3) {
        self.pivot = center;
        self.distance = Vec3::from(pose.position).distance(center);
        self.previous = Some(pose);
    }

    pub fn frame(&mut self, pose: &mut CameraPose, center: Vec3, distance: f32) {
        pose.position = (center + rotation(*pose) * Vec3::Z * distance).to_array();
        self.set_frame(*pose, center);
    }

    pub fn apply(&mut self, pose: &mut CameraPose, command: Command) {
        if matches!(command, Command::Pan(delta) | Command::Orbit(delta) if delta == Vec2::ZERO || !delta.is_finite())
            || matches!(command, Command::Roll(angle) if angle == 0.0 || !angle.is_finite())
        {
            return;
        }
        self.sync(*pose);
        match command {
            Command::Axis(yaw, pitch) => {
                pose.yaw = yaw;
                pose.pitch = pitch;
                self.roll = 0.0;
                self.orthographic = true;
                self.axis_view = true;
            }
            Command::Orbit(delta) => {
                pose.yaw = (pose.yaw + delta.x + PI).rem_euclid(2.0 * PI) - PI;
                pose.pitch = (pose.pitch + delta.y).clamp(-FRAC_PI_2, FRAC_PI_2);
                if self.axis_view {
                    self.orthographic = false;
                    self.axis_view = false;
                }
            }
            Command::Opposite => {
                pose.yaw = (pose.yaw + 2.0 * PI).rem_euclid(2.0 * PI) - PI;
                pose.pitch = -pose.pitch;
            }
            Command::Pan(delta) => {
                self.pivot += rotation(*pose)
                    * Quat::from_rotation_z(self.roll)
                    * delta.extend(0.0)
                    * self.distance;
            }
            Command::Roll(angle) => self.roll = (self.roll + angle).rem_euclid(2.0 * PI),
            Command::Projection => {
                self.orthographic = !self.orthographic;
                self.axis_view = false;
                return;
            }
            Command::Zoom(lines) => {
                self.distance = (self.distance * (-0.18 * lines).exp()).clamp(0.02, 100_000.0);
            }
            Command::Dolly(lines) => {
                self.pivot -= rotation(*pose) * Vec3::Z * self.distance * lines * 0.18;
            }
            Command::FrameSelected | Command::FrameAll => return,
        }
        pose.position = (self.pivot + rotation(*pose) * Vec3::Z * self.distance).to_array();
        self.previous = Some(*pose);
    }

    pub fn move_pointer(
        &mut self,
        pose: &mut CameraPose,
        drag: Option<Drag>,
        motion: Vec2,
        wheel: f32,
        viewport_height: f32,
    ) {
        if motion != Vec2::ZERO && motion.is_finite() {
            let command = match drag {
                Some(Drag::Orbit) => Some(Command::Orbit(motion * Vec2::new(-0.006, -0.006))),
                Some(Drag::Pan) => {
                    let scale = 2.0 * (PerspectiveProjection::default().fov * 0.5).tan();
                    Some(Command::Pan(
                        motion * Vec2::new(-scale, scale) / viewport_height.max(1.0),
                    ))
                }
                Some(Drag::Zoom) => Some(Command::Zoom((motion.x - motion.y) / 40.0)),
                Some(Drag::Dolly) => Some(Command::Dolly((motion.x - motion.y) / 40.0)),
                None => None,
            };
            if let Some(command) = command {
                self.apply(pose, command);
            }
        }
        if wheel != 0.0 && wheel.is_finite() {
            self.apply(pose, Command::Zoom(wheel));
        }
    }
    pub fn apply_projection(
        &self,
        projection: &mut Projection,
        perspective: PerspectiveProjection,
        enabled: bool,
    ) {
        if self.orthographic && enabled {
            let scale = self.distance * (perspective.fov * 0.5).tan();
            if let Projection::Orthographic(existing) = projection {
                if existing.scale != scale {
                    existing.scale = scale;
                }
            } else {
                *projection = Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::FixedVertical {
                        viewport_height: 2.0,
                    },
                    scale,
                    near: perspective.near,
                    far: perspective.far,
                    ..OrthographicProjection::default_3d()
                });
            }
        } else if matches!(*projection, Projection::Orthographic(_)) {
            *projection = Projection::Perspective(perspective);
        }
    }

    pub fn view_rotation(&self, pose: CameraPose) -> Quat {
        rotation(pose) * Quat::from_rotation_z(self.roll)
    }
}

pub(super) fn apply_view(
    nav: Res<Navigation>,
    live: Res<live::LiveWalk>,
    camera: Res<SceneCamera>,
    mut cameras: Query<(&mut Projection, &mut Transform), With<SceneCameraEntity>>,
) {
    for (mut projection, mut transform) in &mut cameras {
        nav.apply_projection(
            &mut projection,
            PerspectiveProjection::default(),
            !live.is_walking(),
        );
        if !live.is_walking() {
            let pose = camera.pose();
            transform.set_if_neq(
                Transform::from_translation(Vec3::from(pose.position))
                    .with_rotation(nav.view_rotation(pose)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use NavigationPreset::{Blender, IndustryCompatible};

    #[test]
    fn presets_resolve_exact_mouse_chords() {
        for (preset, button, mods, expected) in [
            (
                Blender,
                MouseButton::Middle,
                Modifiers::default(),
                Some(Drag::Orbit),
            ),
            (
                Blender,
                MouseButton::Middle,
                Modifiers {
                    shift: true,
                    ..default()
                },
                Some(Drag::Pan),
            ),
            (
                Blender,
                MouseButton::Middle,
                Modifiers {
                    ctrl: true,
                    ..default()
                },
                Some(Drag::Zoom),
            ),
            (
                Blender,
                MouseButton::Middle,
                Modifiers {
                    shift: true,
                    ctrl: true,
                    ..default()
                },
                Some(Drag::Dolly),
            ),
            (Blender, MouseButton::Right, Modifiers::default(), None),
            (
                IndustryCompatible,
                MouseButton::Left,
                Modifiers {
                    alt: true,
                    ..default()
                },
                Some(Drag::Orbit),
            ),
            (
                IndustryCompatible,
                MouseButton::Middle,
                Modifiers {
                    alt: true,
                    ..default()
                },
                Some(Drag::Pan),
            ),
            (
                IndustryCompatible,
                MouseButton::Right,
                Modifiers {
                    alt: true,
                    ..default()
                },
                Some(Drag::Zoom),
            ),
            (
                IndustryCompatible,
                MouseButton::Left,
                Modifiers::default(),
                None,
            ),
        ] {
            assert_eq!(drag_binding(preset, button, mods), expected);
        }
    }

    #[test]
    fn industry_orbit_consumes_selection_only_when_started_in_viewport() {
        let mut nav = Navigation::default();
        let mut mouse = ButtonInput::default();
        mouse.press(MouseButton::Left);
        let alt = Modifiers {
            alt: true,
            ..default()
        };
        nav.update_drag(true, false, IndustryCompatible, &mouse, alt);
        assert!(!nav.consumed_left);
        nav.update_drag(true, true, IndustryCompatible, &mouse, alt);
        assert!(nav.consumed_left);
        mouse.clear_just_pressed(MouseButton::Left);
        nav.update_drag(
            true,
            false,
            IndustryCompatible,
            &mouse,
            Modifiers::default(),
        );
        assert_eq!(nav.drag, Some((MouseButton::Left, Drag::Orbit)));
        mouse.release(MouseButton::Left);
        nav.update_drag(true, false, IndustryCompatible, &mouse, alt);
        assert!(nav.drag.is_none());
    }

    #[test]
    fn presets_resolve_framing_axis_views_and_live_play_conflict() {
        let plain = Modifiers::default();
        let ctrl = Modifiers {
            ctrl: true,
            ..default()
        };
        let shift = Modifiers {
            shift: true,
            ..default()
        };
        assert_eq!(
            key_binding(Blender, KeyCode::NumpadDecimal, plain),
            Some(Command::FrameSelected)
        );
        assert_eq!(key_binding(Blender, KeyCode::KeyF, plain), None);
        assert_eq!(
            key_binding(Blender, KeyCode::Numpad5, plain),
            Some(Command::Projection)
        );
        assert_eq!(
            key_binding(Blender, KeyCode::Numpad7, ctrl),
            Some(Command::Axis(0.0, FRAC_PI_2))
        );
        assert_eq!(
            key_binding(IndustryCompatible, KeyCode::KeyF, plain),
            Some(Command::FrameSelected)
        );
        assert_eq!(
            key_binding(IndustryCompatible, KeyCode::KeyA, plain),
            Some(Command::FrameAll)
        );
        assert_eq!(
            key_binding(IndustryCompatible, KeyCode::F2, plain),
            Some(Command::Axis(FRAC_PI_2, 0.0))
        );
        assert!(!plain.live_camera_switch(IndustryCompatible, KeyCode::F2, false));
        assert!(shift.live_camera_switch(IndustryCompatible, KeyCode::F2, false));
        assert!(plain.live_camera_switch(IndustryCompatible, KeyCode::F2, true));
    }

    #[test]
    fn orbit_preserves_framed_pivot_and_top_view_is_exact_orthographic() {
        let mut nav = Navigation::default();
        let mut pose = CameraPose::default();
        let center = Vec3::new(4.0, 5.0, 6.0);
        nav.frame(&mut pose, center, 8.0);
        nav.apply(&mut pose, Command::Axis(0.0, -FRAC_PI_2));
        assert!(Vec3::from(pose.position).abs_diff_eq(center + 8.0 * Vec3::Y, 1e-5));
        let mut projection = Projection::Perspective(default());
        nav.apply_projection(&mut projection, default(), true);
        assert!(matches!(projection, Projection::Orthographic(_)));
        nav.apply(&mut pose, Command::Orbit(Vec2::new(0.1, 0.1)));
        assert!(nav.pivot.abs_diff_eq(center, 1e-5));
        nav.apply_projection(&mut projection, default(), true);
        assert!(matches!(projection, Projection::Perspective(_)));
    }
}
