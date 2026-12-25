//! Input-driven scene camera and the Bevy input bridge.
//!
//! This module is shared by the Studio editor viewport and the exported game so
//! both move, look and follow with one implementation. It has two layers:
//!
//! * A Bevy-free [`SceneCamera`] state machine that turns shaped movement and
//!   look input into a camera pose (free-roam WASD + QE + mouse look, or gamepad
//!   follow mode). It is pure logic and unit-tested without a window.
//! * A Bevy input bridge ([`SceneCameraPlugin`]) that feeds Bevy keyboard, mouse,
//!   window-focus and gamepad events into the crate's [`crate::InputRouter`] /
//!   [`crate::GamepadRouter`] and drives a camera entity's `Transform` from the
//!   [`SceneCamera`] state each frame.
//!
//! The bridge is opt-in via the `bevy` feature; the state machine itself uses no
//! Bevy types.

// ---------------------------------------------------------------------------
// Pure scene camera state machine (Bevy-free)
// ---------------------------------------------------------------------------

/// How the scene camera is controlled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CameraMode {
    /// Free roaming: the camera is moved and looked by input.
    #[default]
    FreeRoam,
    /// Follow: the camera tracks a target entity, keeping its orientation,
    /// distance and height offset.
    Follow,
}

/// An explicit camera instruction attached to a request to spawn entities.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpawnFollow<T> {
    /// Follow the sole requested entity, or the designated player of a group.
    #[default]
    Default,
    /// Preserve both the mode and target (for example, "don't follow").
    Preserve,
    /// Switch to free roam while preserving the current pose.
    FreeRoam,
    /// Follow a specific requested entity.
    Target(T),
}

/// A requested entity successfully created by the committed proposal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FollowCandidate<T> {
    /// The identifier of the spawned entity.
    pub id: T,
    /// Whether the request designates this entity as the controlled player.
    pub designated_player: bool,
}

/// The camera action to take after a spawn request completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnCameraAction<T> {
    /// Do not disturb the current camera.
    Preserve,
    /// Return to free roam.
    FreeRoam,
    /// Follow the identified entity.
    Follow(T),
    /// Leave the camera where it is and ask the user which entity to follow.
    Ask,
}

/// Resolve the camera action from committed, directly requested spawns only.
///
/// Callers exclude incidental entities and prefab children. Pass an empty
/// slice for a rejected, cancelled, or otherwise unsuccessful spawn request.
pub fn resolve_spawn_follow<T: Copy + PartialEq>(
    requested: &[FollowCandidate<T>],
    instruction: SpawnFollow<T>,
) -> SpawnCameraAction<T> {
    if requested.is_empty() {
        return SpawnCameraAction::Preserve;
    }
    match instruction {
        SpawnFollow::Preserve => SpawnCameraAction::Preserve,
        SpawnFollow::FreeRoam => SpawnCameraAction::FreeRoam,
        SpawnFollow::Target(target) if requested.iter().any(|candidate| candidate.id == target) => {
            SpawnCameraAction::Follow(target)
        }
        SpawnFollow::Target(_) => SpawnCameraAction::Ask,
        SpawnFollow::Default => match requested {
            [only] => SpawnCameraAction::Follow(only.id),
            multiple => {
                let mut players = multiple
                    .iter()
                    .filter(|candidate| candidate.designated_player);
                match (players.next(), players.next()) {
                    (Some(player), None) => SpawnCameraAction::Follow(player.id),
                    _ => SpawnCameraAction::Ask,
                }
            }
        },
    }
}

/// A camera pose: a world position plus yaw/pitch orientation in radians.
///
/// Yaw rotates around the world up axis (`+Y`); pitch tilts up/down and is
/// clamped to [`CameraConfig::pitch_limit`]. With zero yaw and pitch the camera
/// looks down the world `-Z` axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    /// World-space position.
    pub position: [f32; 3],
    /// Horizontal rotation in radians.
    pub yaw: f32,
    /// Vertical rotation in radians (clamped).
    pub pitch: f32,
}

impl Default for CameraPose {
    fn default() -> Self {
        Self {
            position: [0.0, 1.5, 5.0],
            yaw: 0.0,
            pitch: 0.0,
        }
    }
}

/// Tunable scene camera behaviour.
#[derive(Clone, Debug)]
pub struct CameraConfig {
    /// Free-roam movement speed in world units per second.
    pub move_speed: f32,
    /// Maximum absolute pitch in radians (avoids gimbal flip at ±90°).
    pub pitch_limit: f32,
    /// Horizontal distance the follow camera keeps from its target.
    pub follow_distance: f32,
    /// Height the follow camera keeps above its target.
    pub follow_height: f32,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            move_speed: 6.0,
            pitch_limit: 89.0_f32.to_radians(),
            follow_distance: 6.0,
            follow_height: 3.0,
        }
    }
}

/// One frame of shaped camera input, consumed by [`SceneCamera::update`].
///
/// Movement and look are expected to be already deadzoned, analog-scaled and
/// diagonal-normalized by the [`InputRouter`] / [`GamepadRouter`].
#[derive(Clone, Copy, Debug)]
pub struct CameraInput {
    /// Strafe axis: `right - left`, in `-1..=1`.
    pub move_x: f32,
    /// Forward axis: `forward - backward`, in `-1..=1`.
    pub move_forward: f32,
    /// Vertical axis: `up - down` (QE), in `-1..=1`.
    pub move_vertical: f32,
    /// Look rotation for this frame, in radians (yaw, pitch). The host scales
    /// raw mouse/stick input into this; the camera applies it directly.
    pub look_delta: (f32, f32),
    /// Whether the viewport currently has focus; movement and look pause while
    /// it does not.
    pub viewport_focused: bool,
}

impl Default for CameraInput {
    fn default() -> Self {
        Self {
            move_x: 0.0,
            move_forward: 0.0,
            move_vertical: 0.0,
            look_delta: (0.0, 0.0),
            viewport_focused: true,
        }
    }
}

/// The scene camera state machine.
///
/// [`SceneCamera::update`] advances the camera one frame and returns the
/// resulting [`CameraPose`]. It is a pure state machine: callers feed it shaped
/// [`CameraInput`] and (in follow mode) the target's world position.
#[derive(Clone, Debug, bevy::prelude::Resource)]
pub struct SceneCamera {
    pose: CameraPose,
    mode: CameraMode,
    follow_target: Option<u64>,
    last_valid_pose: Option<CameraPose>,
    config: CameraConfig,
}

impl Default for SceneCamera {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneCamera {
    /// Create a free-roam camera at the default pose with the default config.
    pub fn new() -> Self {
        Self {
            pose: CameraPose::default(),
            mode: CameraMode::FreeRoam,
            follow_target: None,
            last_valid_pose: None,
            config: CameraConfig::default(),
        }
    }

    /// Create a camera with a custom [`CameraConfig`].
    pub fn with_config(config: CameraConfig) -> Self {
        Self {
            config,
            ..Self::new()
        }
    }

    /// The current pose.
    pub fn pose(&self) -> CameraPose {
        self.pose
    }

    /// The current control mode.
    pub fn mode(&self) -> CameraMode {
        self.mode
    }

    /// The entity bits of the followed target, if any.
    pub fn follow_target(&self) -> Option<u64> {
        self.follow_target
    }

    /// The active configuration.
    pub fn config(&self) -> &CameraConfig {
        &self.config
    }

    /// Mutable access to the configuration.
    pub fn config_mut(&mut self) -> &mut CameraConfig {
        &mut self.config
    }

    /// Switch to follow mode, tracking `target` (entity bits).
    pub fn enter_follow(&mut self, target: u64) {
        self.mode = CameraMode::Follow;
        self.follow_target = Some(target);
    }

    /// Return to free-roam mode, preserving the current pose.
    pub fn enter_free_roam(&mut self) {
        self.mode = CameraMode::FreeRoam;
        self.follow_target = None;
    }

    /// Apply an externally controlled editor pose, including exact axis views.
    pub fn set_free_pose(&mut self, pose: CameraPose) {
        self.enter_free_roam();
        self.pose = pose;
        self.last_valid_pose = Some(pose);
    }

    /// Place the free-roam camera at `position`, looking toward `target`.
    ///
    /// Returns false without changing the pose for invalid or coincident points.
    pub fn frame_at(&mut self, position: [f32; 3], target: [f32; 3]) -> bool {
        let [dx, dy, dz] = std::array::from_fn(|axis| target[axis] - position[axis]);
        if ![dx, dy, dz].iter().all(|delta| delta.is_finite()) || [dx, dy, dz] == [0.0; 3] {
            return false;
        }
        let horizontal = f64::from(dx).hypot(f64::from(dz));
        let yaw = if horizontal == 0.0 {
            self.pose.yaw
        } else {
            (-dx).atan2(-dz)
        };
        let pitch = (f64::from(dy).atan2(horizontal) as f32)
            .clamp(-self.config.pitch_limit, self.config.pitch_limit);
        self.enter_free_roam();
        self.pose = CameraPose {
            position,
            yaw,
            pitch,
        };
        self.last_valid_pose = Some(self.pose);
        true
    }

    /// The followed target was lost: resume from the last valid pose instead of
    /// jumping, and return to free roam.
    pub fn lose_target(&mut self) {
        if let Some(pose) = self.last_valid_pose {
            self.pose = pose;
        }
        self.enter_free_roam();
    }

    /// The horizontal forward direction implied by the current yaw (unit
    /// vector, pitch ignored).
    pub fn forward(&self) -> [f32; 3] {
        let (sin, cos) = self.pose.yaw.sin_cos();
        [-sin, 0.0, -cos]
    }

    /// The right direction implied by the current yaw (unit vector).
    pub fn right(&self) -> [f32; 3] {
        let (sin, cos) = self.pose.yaw.sin_cos();
        [cos, 0.0, -sin]
    }

    /// The full look direction including pitch (unit vector).
    pub fn look_direction(&self) -> [f32; 3] {
        let (sin_yaw, cos_yaw) = self.pose.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pose.pitch.sin_cos();
        [-cos_pitch * sin_yaw, sin_pitch, -cos_pitch * cos_yaw]
    }

    /// Advance the camera one frame and return the resulting pose.
    ///
    /// * Look turns the camera (yaw unclamped and wrapped, pitch clamped to
    ///   [`CameraConfig::pitch_limit`]).
    /// * In [`CameraMode::FreeRoam`], movement translates the camera along its
    ///   forward/right axes plus the vertical (QE) axis.
    /// * In [`CameraMode::Follow`], the camera is placed behind `target_position`
    ///   at the configured distance/height, keeping its orientation. When
    ///   `target_position` is `None` the target is considered lost and the
    ///   camera resumes from its last valid pose.
    /// * Movement and look pause while `input.viewport_focused` is `false`.
    pub fn update(
        &mut self,
        input: &CameraInput,
        dt: f32,
        target_position: Option<[f32; 3]>,
    ) -> CameraPose {
        let active = input.viewport_focused;

        if active {
            // `look_delta` is already in radians (the host scales raw mouse /
            // stick input), so the camera applies it directly.
            self.pose.yaw -= input.look_delta.0;
            self.pose.pitch = (self.pose.pitch - input.look_delta.1)
                .clamp(-self.config.pitch_limit, self.config.pitch_limit);
            self.pose.yaw = wrap_pi(self.pose.yaw);
        }

        match self.mode {
            CameraMode::FreeRoam => {
                if active {
                    let forward = self.forward();
                    let right = self.right();
                    let speed = self.config.move_speed * dt;
                    let mx = input.move_x * speed;
                    let mf = input.move_forward * speed;
                    let mv = input.move_vertical * speed;
                    self.pose.position[0] += forward[0] * mf + right[0] * mx;
                    self.pose.position[1] += forward[1] * mf + right[1] * mx + mv;
                    self.pose.position[2] += forward[2] * mf + right[2] * mx;
                }
                self.last_valid_pose = Some(self.pose);
            }
            CameraMode::Follow => match target_position {
                Some(target) => {
                    if active {
                        let forward = self.forward();
                        self.pose.position = [
                            target[0] - forward[0] * self.config.follow_distance,
                            target[1] + self.config.follow_height,
                            target[2] - forward[2] * self.config.follow_distance,
                        ];
                    }
                    self.last_valid_pose = Some(self.pose);
                }
                None => self.lose_target(),
            },
        }

        self.pose
    }
}

/// Wrap an angle into `(-π, π]`.
fn wrap_pi(mut angle: f32) -> f32 {
    let two_pi = std::f32::consts::TAU;
    while angle > std::f32::consts::PI {
        angle -= two_pi;
    }
    while angle <= -std::f32::consts::PI {
        angle += two_pi;
    }
    angle
}

// ---------------------------------------------------------------------------
// Bevy input bridge
// ---------------------------------------------------------------------------

#[cfg(feature = "bevy")]
mod bridge {
    use super::{CameraInput, CameraMode, SceneCamera};
    use crate::{GamepadEvent, GamepadRouter, InputEvent, InputRouter, Key};
    use bevy::input::gamepad::{GamepadConnection, GamepadEvent as BevyGamepadEvent};
    use bevy::input::keyboard::{Key as BevyLogicalKey, KeyboardInput};
    use bevy::input::mouse::MouseMotion;
    use bevy::prelude::*;
    use bevy::window::WindowFocused;

    /// Radians of camera yaw/pitch per pixel of mouse movement.
    const MOUSE_LOOK_SENSITIVITY: f32 = 0.0025;
    /// Radians per second of camera yaw/pitch at full right-stick deflection.
    const STICK_LOOK_SPEED: f32 = 2.5;

    /// Marker for the entity driven by the [`SceneCamera`].
    #[derive(Component, Debug)]
    pub struct SceneCameraEntity;

    /// Physical movement bindings and optional host routing for viewport focus
    /// and mouse motion. The default bridge reads raw Bevy window events.
    #[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SceneCameraInput {
        pub forward: KeyCode,
        pub backward: KeyCode,
        pub left: KeyCode,
        pub right: KeyCode,
        pub external_pointer: bool,
    }

    impl Default for SceneCameraInput {
        fn default() -> Self {
            Self {
                forward: KeyCode::KeyW,
                backward: KeyCode::KeyS,
                left: KeyCode::KeyA,
                right: KeyCode::KeyD,
                external_pointer: false,
            }
        }
    }

    /// Held Q/E keys, tracked separately because the [`Key`] enum has no
    /// vertical movement variants. Gated like WASD (viewport focus).
    #[derive(Resource, Default)]
    struct VerticalKeys {
        up: bool,
        down: bool,
    }

    /// Cross-frame state for the gamepad bridge: the active device, the latest
    /// stick axes and follow-button edge detection.
    #[derive(Resource, Default)]
    struct GamepadBridgeState {
        connected: Option<Entity>,
        left: (f32, f32),
        right: (f32, f32),
        follow_was_pressed: bool,
    }

    /// Add the scene camera, the input routers and the bridge systems.
    ///
    /// The routers are initialized only if absent, so a host that already
    /// inserts its own (Studio) keeps them. A camera entity is spawned on
    /// startup when the world has none.
    #[derive(Default)]
    pub struct SceneCameraPlugin;

    impl Plugin for SceneCameraPlugin {
        fn build(&self, app: &mut App) {
            app.init_resource::<SceneCamera>();
            app.init_resource::<InputRouter>();
            app.init_resource::<GamepadRouter>();
            app.init_resource::<VerticalKeys>();
            app.init_resource::<SceneCameraInput>();
            app.init_resource::<GamepadBridgeState>();
            app.add_message::<KeyboardInput>();
            app.add_message::<MouseMotion>();
            app.add_message::<WindowFocused>();
            app.add_message::<BevyGamepadEvent>();
            app.add_systems(Startup, spawn_scene_camera);
            app.add_systems(
                Update,
                (
                    route_bevy_input.before(drive_scene_camera),
                    route_bevy_gamepad.before(drive_scene_camera),
                    drive_scene_camera,
                ),
            );
        }
    }

    /// Spawn the scene camera entity if the world does not already have one.
    pub fn spawn_scene_camera(mut commands: Commands, existing: Query<&SceneCameraEntity>) {
        if existing.is_empty() {
            commands.spawn((Camera3d::default(), Transform::default(), SceneCameraEntity));
        }
    }

    /// Feed Bevy keyboard, mouse and window-focus events into the
    /// [`InputRouter`], tracking Q/E for vertical camera movement.
    fn route_bevy_input(
        mut keyboard: MessageReader<KeyboardInput>,
        mut mouse: MessageReader<MouseMotion>,
        mut focus: MessageReader<WindowFocused>,
        mut router: ResMut<InputRouter>,
        mut vertical: ResMut<VerticalKeys>,
        bindings: Res<SceneCameraInput>,
    ) {
        if bindings.is_changed() {
            for key in [Key::W, Key::A, Key::S, Key::D] {
                router.apply(InputEvent::Key {
                    key,
                    pressed: false,
                });
            }
            *vertical = VerticalKeys::default();
        }
        for event in keyboard.read() {
            let pressed = event.state.is_pressed();
            let key = bindings.movement_key(event.key_code);
            if key.is_none() {
                match event.key_code {
                    KeyCode::KeyQ => vertical.up = pressed && router.viewport_focused(),
                    KeyCode::KeyE => vertical.down = pressed && router.viewport_focused(),
                    _ => {}
                }
            }
            if let Some(key) = key.or_else(|| map_bevy_key(event)) {
                router.apply(InputEvent::Key { key, pressed });
            }
        }
        for event in mouse.read() {
            if !bindings.external_pointer {
                router.apply(InputEvent::MouseLook {
                    dx: event.delta.x,
                    dy: event.delta.y,
                });
            }
        }
        for event in focus.read() {
            if !bindings.external_pointer {
                router.apply(InputEvent::FocusChanged {
                    focused: event.focused,
                });
                if !event.focused {
                    *vertical = VerticalKeys::default();
                }
            }
        }
    }

    /// Feed Bevy gamepad connection, axis and button events into the
    /// [`GamepadRouter`].
    fn route_bevy_gamepad(
        mut events: MessageReader<BevyGamepadEvent>,
        mut router: ResMut<GamepadRouter>,
        mut bridge: ResMut<GamepadBridgeState>,
    ) {
        for event in events.read() {
            match event {
                BevyGamepadEvent::Connection(connection) => {
                    let device = connection.gamepad.index_u32();
                    match &connection.connection {
                        GamepadConnection::Connected { .. } => {
                            *bridge = GamepadBridgeState {
                                connected: Some(connection.gamepad),
                                ..default()
                            };
                            router.apply(GamepadEvent::Connect { device_id: device });
                        }
                        GamepadConnection::Disconnected => {
                            if bridge.connected != Some(connection.gamepad) {
                                continue;
                            }
                            *bridge = GamepadBridgeState::default();
                            router.apply(GamepadEvent::Disconnect);
                        }
                    }
                }
                BevyGamepadEvent::Axis(axis) if bridge.connected != Some(axis.entity) => continue,
                BevyGamepadEvent::Axis(axis) => match axis.axis {
                    GamepadAxis::LeftStickX => bridge.left.0 = axis.value,
                    GamepadAxis::LeftStickY => bridge.left.1 = axis.value,
                    GamepadAxis::RightStickX => bridge.right.0 = axis.value,
                    GamepadAxis::RightStickY => bridge.right.1 = axis.value,
                    _ => {}
                },
                BevyGamepadEvent::Button(button) => {
                    if bridge.connected == Some(button.entity)
                        && button.button == GamepadButton::South
                    {
                        let pressed = button.state.is_pressed();
                        if pressed && !bridge.follow_was_pressed {
                            router.apply(GamepadEvent::FollowToggled);
                        }
                        bridge.follow_was_pressed = pressed;
                    }
                }
            }
        }
        if bridge.connected.is_some() {
            router.apply(GamepadEvent::LeftStick {
                x: bridge.left.0,
                y: bridge.left.1,
            });
            router.apply(GamepadEvent::RightStick {
                x: bridge.right.0,
                y: bridge.right.1,
            });
        }
    }

    /// Drive the scene camera entity from the routers and [`SceneCamera`].
    fn drive_scene_camera(
        (mut input_router, gamepad_router): (ResMut<InputRouter>, Res<GamepadRouter>),
        mut follow: Local<(bool, Option<u64>)>,
        mut vertical: ResMut<VerticalKeys>,
        mut camera: ResMut<SceneCamera>,
        time: Res<Time>,
        mut cameras: Query<(&mut Transform, &SceneCameraEntity)>,
        targets: Query<&Transform, Without<SceneCameraEntity>>,
    ) {
        // Only a new toggle should override a host-selected camera mode.
        if gamepad_router.follow_mode() != follow.0 {
            follow.0 = gamepad_router.follow_mode();
            if camera.mode() == CameraMode::Follow {
                // Free roam clears the active target. Keep the previous one
                // for the next toggle, but never follow a despawned entity.
                follow.1 = camera.follow_target();
                camera.enter_free_roam();
            } else if let Some(target) = follow.1.take() {
                if targets.contains(Entity::from_bits(target)) {
                    camera.enter_follow(target);
                }
            }
        }

        let dt = time.delta_secs();
        let input_state = input_router.state();
        let (keyboard_x, keyboard_forward) = input_state.movement_vector();
        let (gamepad_x, gamepad_forward) = gamepad_router.movement_vector();
        let (mouse_dx, mouse_dy) = input_router.take_look();
        let (stick_dx, stick_dy) = gamepad_router.look_delta();

        let move_vertical = if input_state.chat_focus || !input_router.viewport_focused() {
            *vertical = VerticalKeys::default();
            0.0
        } else {
            (i32::from(vertical.up) - i32::from(vertical.down)) as f32
        };

        let target_position = camera
            .follow_target()
            .and_then(|bits| targets.get(Entity::from_bits(bits)).ok())
            .map(|transform| {
                let position = transform.translation;
                [position.x, position.y, position.z]
            });

        // Mouse look is a per-frame pixel delta; stick look is a velocity, so
        // integrate it over the frame. Both become radians for the camera.
        let look_delta = (
            mouse_dx * MOUSE_LOOK_SENSITIVITY + stick_dx * dt * STICK_LOOK_SPEED,
            mouse_dy * MOUSE_LOOK_SENSITIVITY + stick_dy * dt * STICK_LOOK_SPEED,
        );

        let input = CameraInput {
            move_x: (keyboard_x + gamepad_x).clamp(-1.0, 1.0),
            move_forward: (keyboard_forward + gamepad_forward).clamp(-1.0, 1.0),
            move_vertical,
            look_delta,
            viewport_focused: input_router.viewport_focused(),
        };

        let pose = camera.update(&input, dt, target_position);

        for (mut transform, _marker) in &mut cameras {
            transform.translation = Vec3::from(pose.position);
            transform.rotation =
                Quat::from_rotation_y(pose.yaw) * Quat::from_rotation_x(pose.pitch);
        }
    }

    impl SceneCameraInput {
        fn movement_key(&self, code: KeyCode) -> Option<Key> {
            [
                (self.forward, Key::W),
                (self.backward, Key::S),
                (self.left, Key::A),
                (self.right, Key::D),
            ]
            .into_iter()
            .find_map(|(binding, direction)| (binding == code).then_some(direction))
        }
    }

    /// Map non-movement Bevy key events onto the crate's [`Key`].
    fn map_bevy_key(event: &KeyboardInput) -> Option<Key> {
        match event.key_code {
            KeyCode::Escape => Some(Key::Escape),
            KeyCode::Enter => Some(Key::Enter),
            _ => match &event.logical_key {
                BevyLogicalKey::Character(character) => character.chars().next().map(Key::Other),
                _ => None,
            },
        }
    }
}

#[cfg(feature = "bevy")]
pub use bridge::{spawn_scene_camera, SceneCameraEntity, SceneCameraInput, SceneCameraPlugin};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_follow_respects_commit_group_selection_and_explicit_overrides() {
        let other = FollowCandidate {
            id: "crate",
            designated_player: false,
        };
        let player = FollowCandidate {
            id: "driver",
            designated_player: true,
        };
        let group = [other, player];
        assert_eq!(
            resolve_spawn_follow(&[], SpawnFollow::<&str>::FreeRoam),
            SpawnCameraAction::Preserve
        );
        assert_eq!(
            resolve_spawn_follow(&group, SpawnFollow::Default),
            SpawnCameraAction::Follow("driver")
        );
        assert_eq!(
            resolve_spawn_follow(&[other], SpawnFollow::Default),
            SpawnCameraAction::Follow("crate")
        );
        assert_eq!(
            resolve_spawn_follow(&[other, other], SpawnFollow::Default),
            SpawnCameraAction::Ask
        );
        assert_eq!(
            resolve_spawn_follow(&group, SpawnFollow::Target("crate")),
            SpawnCameraAction::Follow("crate")
        );
        assert_eq!(
            resolve_spawn_follow(&group, SpawnFollow::Target("child")),
            SpawnCameraAction::Ask
        );
        assert_eq!(
            resolve_spawn_follow(&group, SpawnFollow::Preserve),
            SpawnCameraAction::Preserve
        );
        assert_eq!(
            resolve_spawn_follow(&group, SpawnFollow::FreeRoam),
            SpawnCameraAction::FreeRoam
        );
    }

    #[test]
    fn framing_points_toward_the_target_and_rejects_invalid_inputs() {
        let mut camera = SceneCamera::new();
        camera.enter_follow(42);
        assert!(!camera.frame_at([1.0; 3], [1.0; 3]));
        assert!(!camera.frame_at([0.0; 3], [f32::NAN; 3]));
        assert_eq!(camera.follow_target(), Some(42));
        assert!(camera.frame_at([0.0; 3], [1.0, 1.0, 0.0]));
        assert_eq!(camera.mode(), CameraMode::FreeRoam);
        assert!((camera.forward()[0] - 1.0).abs() < 1e-6);
        assert!((camera.pose().pitch - std::f32::consts::FRAC_PI_4).abs() < 1e-6);
    }

    fn input(move_x: f32, move_forward: f32, move_vertical: f32) -> CameraInput {
        CameraInput {
            move_x,
            move_forward,
            move_vertical,
            look_delta: (0.0, 0.0),
            viewport_focused: true,
        }
    }

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn free_roam_forward_moves_along_look_direction() {
        let mut camera = SceneCamera::new();
        let before = camera.pose().position;
        camera.update(&input(0.0, 1.0, 0.0), 1.0, None);
        let after = camera.pose().position;
        // Default yaw looks down -Z, so forward movement decreases Z.
        assert!(approx(after[2], before[2] - 6.0));
        assert!(approx(after[0], before[0]));
    }

    #[test]
    fn free_roam_strafe_moves_along_right_axis() {
        let mut camera = SceneCamera::new();
        let before = camera.pose().position;
        camera.update(&input(1.0, 0.0, 0.0), 1.0, None);
        let after = camera.pose().position;
        // Default yaw: right is +X.
        assert!(approx(after[0], before[0] + 6.0));
    }

    #[test]
    fn vertical_movement_changes_height() {
        let mut camera = SceneCamera::new();
        let before = camera.pose().position;
        camera.update(&input(0.0, 0.0, 1.0), 1.0, None);
        let after = camera.pose().position;
        assert!(approx(after[1], before[1] + 6.0));
    }

    #[test]
    fn diagonal_movement_is_not_faster_than_axis_aligned() {
        // The routers normalize diagonals; the camera applies the shaped vector
        // as-is, so a unit diagonal moves the same distance as a unit axis.
        let mut camera = SceneCamera::new();
        let start = camera.pose().position;
        let d = std::f32::consts::FRAC_1_SQRT_2;
        camera.update(&input(d, d, 0.0), 1.0, None);
        let moved = camera.pose().position;
        let distance = ((moved[0] - start[0]).powi(2) + (moved[2] - start[2]).powi(2)).sqrt();
        assert!(approx(distance, 6.0));
    }

    #[test]
    fn look_clamps_pitch() {
        let mut camera = SceneCamera::new();
        let very_large = CameraInput {
            look_delta: (0.0, 100_000.0),
            ..Default::default()
        };
        camera.update(&very_large, 0.0, None);
        assert!(camera.pose().pitch <= camera.config().pitch_limit);
        assert!(camera.pose().pitch >= -camera.config().pitch_limit);

        let mut camera = SceneCamera::new();
        let very_negative = CameraInput {
            look_delta: (0.0, -100_000.0),
            ..Default::default()
        };
        camera.update(&very_negative, 0.0, None);
        assert!(camera.pose().pitch >= -camera.config().pitch_limit);
    }

    #[test]
    fn look_wraps_yaw() {
        let mut camera = SceneCamera::new();
        let huge = CameraInput {
            look_delta: (1_000_000.0, 0.0),
            ..Default::default()
        };
        camera.update(&huge, 0.0, None);
        let yaw = camera.pose().yaw;
        assert!(yaw > -std::f32::consts::PI && yaw <= std::f32::consts::PI);
    }

    #[test]
    fn focus_change_pauses_movement_and_look() {
        let mut camera = SceneCamera::new();
        let mut paused = input(1.0, 1.0, 1.0);
        paused.viewport_focused = false;
        paused.look_delta = (50.0, 50.0);
        let before = camera.pose();
        camera.update(&paused, 1.0, None);
        assert_eq!(camera.pose(), before);
    }

    #[test]
    fn follow_mode_tracks_target_and_keeps_orientation() {
        let mut camera = SceneCamera::new();
        camera.enter_follow(42);
        assert_eq!(camera.mode(), CameraMode::Follow);
        let target = [10.0, 2.0, -5.0];
        camera.update(&input(0.0, 0.0, 0.0), 1.0, Some(target));
        let pose = camera.pose();
        // Camera sits behind the target along -forward at the configured
        // distance/height, keeping yaw/pitch (default: looks down -Z, so behind
        // is +Z).
        let config = camera.config();
        assert!(approx(pose.position[0], target[0]));
        assert!(approx(pose.position[1], target[1] + config.follow_height));
        assert!(approx(pose.position[2], target[2] + config.follow_distance));
        assert!(approx(pose.yaw, 0.0));
        assert!(approx(pose.pitch, 0.0));
    }

    #[test]
    fn losing_target_resumes_last_valid_pose() {
        let mut camera = SceneCamera::new();
        camera.enter_follow(7);
        camera.update(&input(0.0, 0.0, 0.0), 1.0, Some([3.0, 0.0, 3.0]));
        let last = camera.pose();
        // Target disappears.
        camera.update(&input(0.0, 0.0, 0.0), 1.0, None);
        assert_eq!(camera.mode(), CameraMode::FreeRoam);
        assert_eq!(camera.pose(), last);
        assert_eq!(camera.follow_target(), None);
    }

    #[test]
    fn switching_to_free_roam_preserves_pose() {
        let mut camera = SceneCamera::new();
        camera.enter_follow(7);
        camera.update(&input(0.0, 0.0, 0.0), 1.0, Some([0.0, 0.0, 0.0]));
        let pose = camera.pose();
        camera.enter_free_roam();
        assert_eq!(camera.mode(), CameraMode::FreeRoam);
        assert_eq!(camera.pose(), pose);
    }

    #[test]
    fn keyboard_movement_is_independent_of_mode() {
        // Movement input is gathered the same way regardless of mode; the
        // camera applies it in free roam. Switching modes does not change the
        // input routing.
        let mut camera = SceneCamera::new();
        camera.update(&input(0.0, 1.0, 0.0), 1.0, None);
        let free_roam_pose = camera.pose();
        assert!(free_roam_pose.position != CameraPose::default().position);

        let mut camera = SceneCamera::new();
        camera.enter_follow(1);
        // In follow mode with a target, movement does not translate the camera
        // (it tracks the target), but the mode switch preserves pose.
        camera.update(&input(0.0, 1.0, 0.0), 1.0, Some([0.0, 0.0, 0.0]));
        assert_eq!(camera.mode(), CameraMode::Follow);
    }
}

#[cfg(all(test, feature = "bevy"))]
mod bridge_tests {
    use super::bridge::*;
    use super::{CameraMode, SceneCamera};
    use crate::{GamepadRouter, InputRouter};
    use bevy::input::gamepad::{
        GamepadAxisChangedEvent, GamepadConnectionEvent, GamepadEvent as BevyGamepadEvent,
    };
    use bevy::input::keyboard::{Key as BevyLogicalKey, KeyCode, KeyboardInput};
    use bevy::input::mouse::MouseMotion;
    use bevy::input::ButtonState;
    use bevy::math::Vec2;
    use bevy::prelude::*;
    use bevy::window::WindowFocused;
    use std::time::Duration;

    fn test_app() -> App {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.add_plugins(SceneCameraPlugin);
        // Spawn a camera entity directly (Startup is not run by `app.update`).
        app.world_mut()
            .spawn((Transform::default(), SceneCameraEntity));
        app
    }

    fn send<T: Message>(app: &mut App, event: T) {
        app.world_mut().write_message(event).unwrap();
    }

    fn camera_transform(app: &mut App) -> Transform {
        let mut query = app
            .world_mut()
            .query_filtered::<&Transform, bevy::prelude::With<SceneCameraEntity>>();
        *query.single(app.world()).unwrap()
    }

    fn advance(app: &mut App, delta: Duration) {
        app.world_mut().resource_mut::<Time>().advance_by(delta);
    }

    #[test]
    fn keyboard_input_reaches_the_router() {
        let mut app = test_app();
        send(
            &mut app,
            KeyboardInput {
                key_code: KeyCode::KeyW,
                logical_key: BevyLogicalKey::Character("w".into()),
                state: ButtonState::Pressed,
                text: Some("w".into()),
                repeat: false,
                window: Entity::PLACEHOLDER,
            },
        );
        app.update();
        let router = app.world().resource::<InputRouter>();
        assert_eq!(router.state().movement, (0, 1));
    }

    #[test]
    fn mouse_look_rotates_the_camera() {
        let mut app = test_app();
        let before = camera_transform(&mut app).rotation;
        send(
            &mut app,
            MouseMotion {
                delta: Vec2::new(100.0, 0.0),
            },
        );
        app.update();
        let after = camera_transform(&mut app).rotation;
        // Moving the mouse right must turn the camera right.
        assert_ne!(after, before);
        assert!((after * Vec3::NEG_Z).x > 0.0);
    }

    #[test]
    fn host_follow_survives_until_target_loss() {
        let mut app = test_app();
        let target = app
            .world_mut()
            .spawn(Transform::from_xyz(4.0, 0.0, 0.0))
            .id();
        app.world_mut()
            .resource_mut::<SceneCamera>()
            .enter_follow(target.to_bits());
        app.update();
        assert_eq!(
            app.world().resource::<SceneCamera>().mode(),
            CameraMode::Follow
        );
        assert!(approx_f32(camera_transform(&mut app).translation.x, 4.0));
        for mode in [CameraMode::FreeRoam, CameraMode::Follow] {
            app.world_mut()
                .resource_mut::<GamepadRouter>()
                .apply(crate::GamepadEvent::FollowToggled);
            app.update();
            assert_eq!(app.world().resource::<SceneCamera>().mode(), mode);
        }
        app.world_mut().despawn(target);
        app.update();
        assert_eq!(
            app.world().resource::<SceneCamera>().mode(),
            CameraMode::FreeRoam
        );
    }

    #[test]
    fn held_key_moves_the_camera() {
        let mut app = test_app();
        send(
            &mut app,
            KeyboardInput {
                key_code: KeyCode::KeyW,
                logical_key: BevyLogicalKey::Character("w".into()),
                state: ButtonState::Pressed,
                text: Some("w".into()),
                repeat: false,
                window: Entity::PLACEHOLDER,
            },
        );
        advance(&mut app, Duration::from_secs_f32(1.0 / 60.0));
        app.update();
        let moved = camera_transform(&mut app).translation;
        // Default camera looks down -Z; forward movement decreases Z.
        assert!(moved.z < 5.0);
    }

    #[test]
    fn losing_focus_pauses_movement() {
        let mut app = test_app();
        send(
            &mut app,
            KeyboardInput {
                key_code: KeyCode::KeyW,
                logical_key: BevyLogicalKey::Character("w".into()),
                state: ButtonState::Pressed,
                text: Some("w".into()),
                repeat: false,
                window: Entity::PLACEHOLDER,
            },
        );
        send(
            &mut app,
            WindowFocused {
                window: Entity::PLACEHOLDER,
                focused: false,
            },
        );
        advance(&mut app, Duration::from_secs_f32(1.0 / 60.0));
        app.update();
        let router = app.world().resource::<InputRouter>();
        assert!(!router.viewport_focused());
        // Movement is gated by focus, so the camera should not have moved.
        assert!(approx_f32(camera_transform(&mut app).translation.z, 5.0));
    }

    #[test]
    fn gamepad_connection_and_sticks_reach_the_router() {
        let mut app = test_app();
        let active = app.world_mut().spawn_empty().id();
        let inactive = app.world_mut().spawn_empty().id();
        send(
            &mut app,
            BevyGamepadEvent::Connection(GamepadConnectionEvent {
                gamepad: active,
                connection: bevy::input::gamepad::GamepadConnection::Connected {
                    name: "test".into(),
                    vendor_id: None,
                    product_id: None,
                },
            }),
        );
        send(
            &mut app,
            BevyGamepadEvent::Axis(GamepadAxisChangedEvent {
                entity: active,
                axis: GamepadAxis::LeftStickX,
                value: 1.0,
            }),
        );
        app.update();
        send(
            &mut app,
            BevyGamepadEvent::Axis(GamepadAxisChangedEvent {
                entity: inactive,
                axis: GamepadAxis::LeftStickX,
                value: -1.0,
            }),
        );
        send(
            &mut app,
            BevyGamepadEvent::Connection(GamepadConnectionEvent {
                gamepad: inactive,
                connection: bevy::input::gamepad::GamepadConnection::Disconnected,
            }),
        );
        app.update();
        let router = app.world().resource::<GamepadRouter>();
        assert!(router.state().connected);
        assert!(router.state().left_stick.0 > 0.0);
    }

    fn approx_f32(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }
}
