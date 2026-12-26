//! Shared walking kinematics, ordered race rules, and snapshot replay.

use std::time::Duration;

use crate::terrain::TerrainGround;
use arcana_project::{EntityId, PlayerController, Race, Scene, WalkablePlatform};
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::{AccumulatedMouseMotion, MouseScrollUnit, MouseWheel};
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::window::{CursorOptions, PrimaryWindow, WindowEvent};
use bevy::winit::WinitWindows;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use winit::dpi::PhysicalPosition;
use winit::window::{CursorGrabMode, Window as NativeWindow};

use crate::{
    detect_checkpoints, resolve_checkpoint_positions, PlatformCollider, DEFAULT_PASSAGE_RADIUS,
};

pub const CAMERA_WALK_SPEED: f32 = 4.0;
pub const MAX_MOVEMENT_DELTA: f32 = 0.05;

/// Third-person distance relative to the authored follow distance.
#[derive(Default)]
pub struct FollowCameraZoom(f32);

impl FollowCameraZoom {
    pub fn scroll(&mut self, lines: f32) {
        if lines.is_finite() {
            self.0 = (self.0 - lines * 0.12).clamp(0.35_f32.ln(), 3.0_f32.ln());
        }
    }

    pub fn distance_scale(&self) -> f32 {
        self.0.exp()
    }
}

fn scroll_lines(event: &MouseWheel) -> f32 {
    match event.unit {
        MouseScrollUnit::Line => event.y,
        MouseScrollUnit::Pixel => event.y / 48.0,
    }
}

#[derive(SystemParam)]
pub struct WalkingCameraMouse<'w, 's> {
    windows: Query<
        'w,
        's,
        (Entity, &'static Window, Option<&'static CursorOptions>),
        With<PrimaryWindow>,
    >,
    native_windows: Option<NonSend<'w, WinitWindows>>,
    motion: Res<'w, AccumulatedMouseMotion>,
    events: MessageReader<'w, 's, WindowEvent>,
    wheel: MessageReader<'w, 's, MouseWheel>,
    state: Local<'s, MouseDrag>,
}

#[derive(Default)]
struct MouseDrag {
    window: Option<Entity>,
    button: Option<MouseButton>,
    cursor: Option<Vec2>,
    grab: Option<OrbitGrab>,
    visible: bool,
}

enum OrbitGrab {
    Free,
    Locked(PhysicalPosition<f64>),
    Confined(PhysicalPosition<f64>),
}

impl OrbitGrab {
    fn begin(window: Option<&NativeWindow>, origin: Option<Vec2>, capture: bool) -> Self {
        let (Some(window), Some(origin)) = (window.filter(|_| capture), origin) else {
            return Self::Free;
        };
        let origin = PhysicalPosition::new(f64::from(origin.x), f64::from(origin.y));
        if window.set_cursor_grab(CursorGrabMode::Locked).is_ok() {
            let _ = window.set_cursor_position(origin);
            window.set_cursor_visible(false);
            Self::Locked(origin)
        } else if window.set_cursor_grab(CursorGrabMode::Confined).is_ok() {
            window.set_cursor_visible(false);
            Self::Confined(origin)
        } else {
            Self::Free
        }
    }

    fn end(self, window: Option<&NativeWindow>, visible: bool) {
        let Some((window, origin)) = window.zip(match self {
            Self::Locked(origin) | Self::Confined(origin) => Some(origin),
            Self::Free => None,
        }) else {
            return;
        };
        // Wayland accepts a final position hint only while locked. X11's
        // confined fallback instead restores the physical position after release.
        let restored =
            matches!(self, Self::Locked(_)) && window.set_cursor_position(origin).is_ok();
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        if !restored {
            let _ = window.set_cursor_position(origin);
        }
        window.set_cursor_visible(visible);
    }
}

impl MouseDrag {
    fn release(&mut self, native_windows: Option<&WinitWindows>) {
        if let Some(grab) = self.grab.take() {
            let native = self
                .window
                .and_then(|entity| native_windows?.get_window(entity));
            grab.end(native.map(|window| &**window), self.visible);
        }
    }
}

#[derive(Default)]
pub struct WalkingCameraMotion {
    pub active: bool,
    pub look: Vec2,
    pub zoom_lines: f32,
}

impl WalkingCameraMouse<'_, '_> {
    pub fn focused(&self) -> bool {
        self.windows
            .single()
            .is_ok_and(|(_, window, _)| window.focused)
    }

    /// Sample once every frame, including when walking is disabled, to release
    /// a drag on focus loss, in another camera mode, or when a modal opens.
    /// `on_scene` applies on press and scroll, not to motion during a drag.
    pub fn sample(
        &mut self,
        enabled: bool,
        button: MouseButton,
        capture: bool,
        zoom: bool,
        on_scene: impl Fn(Vec2) -> bool,
    ) -> WalkingCameraMotion {
        let Ok((entity, window, cursor_options)) = self.windows.single() else {
            self.state.release(self.native_windows.as_deref());
            *self.state = MouseDrag::default();
            self.events.clear();
            self.wheel.clear();
            return WalkingCameraMotion::default();
        };
        if self.state.window != Some(entity) {
            self.state.release(self.native_windows.as_deref());
            *self.state = MouseDrag {
                window: Some(entity),
                cursor: window.cursor_position(),
                ..default()
            };
        }
        let native = self
            .native_windows
            .as_ref()
            .and_then(|windows| windows.get_window(entity))
            .map(|window| &**window);
        let enabled = enabled && window.focused;
        if self.state.grab.as_ref().is_some_and(|grab| {
            !enabled
                || self.state.button != Some(button)
                || (!capture && !matches!(grab, OrbitGrab::Free))
        }) {
            self.state.release(self.native_windows.as_deref());
        }
        self.state.button = Some(button);

        // This stream preserves the order of mouse presses and cursor moves,
        // unlike reading the frame's final cursor position for the press.
        let mut started = false;
        let mut moved = false;
        for event in self.events.read() {
            match event {
                WindowEvent::CursorMoved(event) if event.window == entity => {
                    self.state.cursor = Some(event.position);
                    moved = true;
                }
                WindowEvent::CursorLeft(event) if event.window == entity => {
                    self.state.cursor = None;
                    if matches!(self.state.grab, Some(OrbitGrab::Free)) {
                        self.state.grab = None;
                    }
                }
                WindowEvent::WindowFocused(event) if event.window == entity && !event.focused => {
                    self.state.release(self.native_windows.as_deref());
                }
                WindowEvent::MouseButtonInput(event)
                    if event.window == entity && event.button == button =>
                {
                    self.state.release(self.native_windows.as_deref());
                    if event.state == ButtonState::Pressed
                        && enabled
                        && self.state.cursor.is_some_and(&on_scene)
                    {
                        let origin = self
                            .state
                            .cursor
                            .map(|position| position * window.scale_factor());
                        self.state.visible = cursor_options.is_none_or(|options| options.visible);
                        self.state.grab = Some(OrbitGrab::begin(native, origin, capture));
                        started = true;
                    }
                }
                _ => {}
            }
        }

        if matches!(self.state.grab, Some(OrbitGrab::Confined(_))) {
            if let Some(native) = native {
                // X11 doesn't support Locked. Keep the confined cursor away
                // from the edges; look still uses relative device motion.
                let size = native.inner_size();
                let center = Vec2::new((size.width / 2) as f32, (size.height / 2) as f32);
                if started
                    || (moved
                        && self.state.cursor.map(|p| p * window.scale_factor()) != Some(center))
                {
                    let _ = native.set_cursor_position(PhysicalPosition::new(center.x, center.y));
                }
            }
        }

        let active = self.state.grab.is_some();
        let look = if active && !started {
            self.motion.delta
        } else {
            Vec2::ZERO
        };
        let zoom_lines = self
            .wheel
            .read()
            .filter(|event| {
                zoom && enabled
                    && event.window == entity
                    && (active || self.state.cursor.is_some_and(&on_scene))
            })
            .map(scroll_lines)
            .filter(|lines| lines.is_finite())
            .sum();
        WalkingCameraMotion {
            active,
            look,
            zoom_lines,
        }
    }
}

#[derive(Component)]
pub struct Walker {
    feet: Vec3,
    spawn: Vec3,
    fall_speed: f32,
    speed: f32,
}

#[derive(Default)]
struct TickOutcome {
    moved: bool,
    checkpoint: Option<usize>,
    respawned: bool,
}

impl Walker {
    pub fn new(spawn: Vec3, speed: f32) -> Self {
        Self {
            feet: spawn,
            spawn,
            fall_speed: 0.0,
            speed,
        }
    }

    pub fn feet(&self) -> Vec3 {
        self.feet
    }

    pub fn spawn(&self) -> Vec3 {
        self.spawn
    }

    /// Update authoring parameters without moving a player already in the world.
    pub fn configure(&mut self, spawn: Vec3, speed: f32) {
        self.spawn = spawn;
        self.speed = speed;
    }

    /// A manual restart resets both the walker and the route (if present).
    pub fn restart(&mut self, race: Option<&mut WalkingRace>) {
        self.respawn();
        if let Some(race) = race {
            race.reset();
        }
    }

    fn respawn(&mut self) {
        self.feet = self.spawn;
        self.fall_speed = 0.0;
    }

    pub fn step<'a>(
        &mut self,
        direction: Vec3,
        dt: f32,
        platforms: impl Iterator<Item = &'a PlatformCollider>,
    ) {
        self.step_with_terrain(direction, dt, platforms, None);
    }

    fn step_with_terrain<'a>(
        &mut self,
        direction: Vec3,
        dt: f32,
        platforms: impl Iterator<Item = &'a PlatformCollider>,
        terrain: Option<&TerrainGround>,
    ) {
        let was_falling = self.fall_speed != 0.0;
        self.fall_speed += 9.81 * dt;
        let mut next = self.feet + direction.normalize_or_zero() * (self.speed * dt);
        next.y -= self.fall_speed * dt;
        let terrain_height = terrain.and_then(|ground| {
            let height = ground.height_at(next.x, next.z)?;
            let previous = ground.height_at(self.feet.x, self.feet.z);
            let follows_surface =
                !was_falling && previous.is_some_and(|y| (self.feet.y - y).abs() <= 0.001);
            let crossed_surface =
                next.y <= height && self.feet.y >= previous.unwrap_or(height) - 0.001;
            (follows_surface || crossed_surface).then_some(height)
        });
        if let Some(height) = platforms
            .filter_map(|platform| platform.landing_height(self.feet, next))
            .chain(terrain_height)
            .max_by(f32::total_cmp)
        {
            next.y = height;
            self.fall_speed = 0.0;
        }
        self.feet = next;
    }

    /// Apply a frame of movement, then sample the race, then respawn if fallen.
    /// The race uses the full frame delta, even if movement is clamped.
    pub fn advance<'a>(
        &mut self,
        direction: Vec3,
        delta: Duration,
        platforms: impl Iterator<Item = &'a PlatformCollider>,
        race: Option<&mut WalkingRace>,
    ) {
        self.advance_with_terrain(direction, delta, platforms, None, race);
    }

    pub fn advance_with_terrain<'a>(
        &mut self,
        direction: Vec3,
        delta: Duration,
        platforms: impl Iterator<Item = &'a PlatformCollider>,
        terrain: Option<&TerrainGround>,
        race: Option<&mut WalkingRace>,
    ) {
        self.advance_frame(direction, delta, platforms, terrain, race);
    }

    fn advance_frame<'a>(
        &mut self,
        direction: Vec3,
        delta: Duration,
        platforms: impl Iterator<Item = &'a PlatformCollider>,
        terrain: Option<&TerrainGround>,
        race: Option<&mut WalkingRace>,
    ) -> TickOutcome {
        let previous = self.feet;
        self.step_with_terrain(
            direction,
            delta.as_secs_f32().min(MAX_MOVEMENT_DELTA),
            platforms,
            terrain,
        );
        let moved = previous.x != self.feet.x || previous.z != self.feet.z;
        let checkpoint = race.and_then(|race| race.step(self.feet, moved, delta));
        let respawned = self.feet.y < self.spawn.y - 20.0;
        if respawned {
            self.respawn();
        }
        TickOutcome {
            moved,
            checkpoint,
            respawned,
        }
    }

    fn grounded(&self, platforms: &[PlatformCollider], terrain: Option<&TerrainGround>) -> bool {
        self.fall_speed == 0.0
            && (terrain
                .and_then(|ground| ground.height_at(self.feet.x, self.feet.z))
                .is_some_and(|height| (height - self.feet.y).abs() <= 0.001)
                || platforms
                    .iter()
                    .any(|platform| platform.landing_height(self.feet, self.feet).is_some()))
    }
}

#[derive(Resource)]
pub struct WalkingRace {
    checkpoints: Vec<(EntityId, Vec3)>,
    limit: Option<Duration>,
    next: usize,
    elapsed: Duration,
    status: RaceStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RaceStatus {
    NoRace,
    Ready,
    Running,
    Finished,
    TimedOut,
}

mod save;

impl WalkingRace {
    pub fn from_scene(race: &Race, scene: &Scene) -> Option<Self> {
        let checkpoints = resolve_checkpoint_positions(race, scene);
        if checkpoints.is_empty() || checkpoints.len() != race.checkpoints.len() {
            return None;
        }
        Some(Self {
            checkpoints,
            limit: race.time_limit_ms.map(Duration::from_millis),
            next: 0,
            elapsed: Duration::ZERO,
            status: RaceStatus::Ready,
        })
    }

    pub fn checkpoints(&self) -> &[(EntityId, Vec3)] {
        &self.checkpoints
    }

    pub fn next(&self) -> usize {
        self.next
    }

    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    pub fn limit(&self) -> Option<Duration> {
        self.limit
    }

    pub fn status(&self) -> RaceStatus {
        self.status
    }

    fn reset(&mut self) {
        self.next = 0;
        self.elapsed = Duration::ZERO;
        self.status = RaceStatus::Ready;
    }

    fn step(&mut self, feet: Vec3, moved: bool, delta: Duration) -> Option<usize> {
        match self.status {
            RaceStatus::Ready if moved => self.status = RaceStatus::Running,
            RaceStatus::Running => self.elapsed = self.elapsed.saturating_add(delta),
            _ => return None,
        }
        if let Some(limit) = self.limit.filter(|limit| self.elapsed > *limit) {
            self.elapsed = limit;
            self.status = RaceStatus::TimedOut;
            return None;
        }
        // Sample only the next checkpoint, at the feet rather than the mesh or
        // camera center. A later checkpoint must be visited again in order.
        let advanced = detect_checkpoints(
            &self.checkpoints[self.next..=self.next],
            &[feet],
            DEFAULT_PASSAGE_RADIUS,
            0,
        )
        .completed;
        if advanced {
            self.next += 1;
            if self.next == self.checkpoints.len() {
                self.status = RaceStatus::Finished;
                return Some(self.next - 1);
            }
        }
        if self.limit == Some(self.elapsed) {
            self.status = RaceStatus::TimedOut;
        }
        advanced.then(|| self.next - 1)
    }
}

/// The fixed simulation step and limits for one snapshot replay.
pub const REPLAY_TICK_MS: u64 = 50;
pub const MAX_REPLAY_SEGMENTS: usize = 64;
pub const MAX_REPLAY_TICKS: usize = 1_200;

/// Scripted keyboard input with optional assertions against the replay result.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayRequest {
    pub inputs: Vec<ReplayInput>,
    #[serde(default)]
    pub expect: ReplayExpectations,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayInput {
    /// Any combination of distinct lowercase WASD keys, empty for idle, or `r`.
    /// `r` restarts on the segment's first tick and idles for the rest.
    pub keys: String,
    pub ticks: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayExpectations {
    pub finished: Option<bool>,
    /// Number of checkpoints passed in the current attempt at the end of replay.
    pub checkpoints: Option<usize>,
    pub status: Option<RaceStatus>,
    pub grounded: Option<bool>,
    /// Whether the walker moved horizontally on any simulated tick.
    pub moved: Option<bool>,
    /// Number of manual restarts, not automatic respawns after falling.
    pub resets: Option<usize>,
}

enum SegmentInput {
    Walk(Vec3),
    Restart,
}

impl ReplayInput {
    fn parse(&self, segment: usize) -> Result<SegmentInput, String> {
        if self.keys == "r" {
            return Ok(SegmentInput::Restart);
        }
        let mut seen = 0;
        let mut direction = Vec3::ZERO;
        for key in self.keys.bytes() {
            let (bit, axis) = match key {
                b'w' => (1, Vec3::NEG_Z),
                b'a' => (2, Vec3::NEG_X),
                b's' => (4, Vec3::Z),
                b'd' => (8, Vec3::X),
                _ => return Err(format!(
                    "inputs[{segment}].keys must be empty, distinct lowercase WASD keys, or 'r' alone"
                )),
            };
            if seen & bit != 0 {
                return Err(format!("inputs[{segment}].keys contains a repeated key"));
            }
            seen |= bit;
            direction += axis;
        }
        Ok(SegmentInput::Walk(direction))
    }
}

#[derive(Serialize)]
struct ReplayState {
    feet: [f32; 3],
    grounded: bool,
    elapsed_ms: u64,
    time_limit_ms: Option<u64>,
    checkpoints: usize,
    checkpoint_count: usize,
    status: RaceStatus,
    finished: bool,
}

impl ReplayState {
    fn capture(
        walker: &Walker,
        platforms: &[PlatformCollider],
        terrain: Option<&TerrainGround>,
        race: Option<&WalkingRace>,
    ) -> Self {
        let status = race.map_or(RaceStatus::NoRace, WalkingRace::status);
        Self {
            feet: walker.feet().to_array(),
            grounded: walker.grounded(platforms, terrain),
            elapsed_ms: race.map_or(0, |race| race.elapsed().as_millis() as u64),
            time_limit_ms: race
                .and_then(WalkingRace::limit)
                .map(|limit| limit.as_millis() as u64),
            checkpoints: race.map_or(0, WalkingRace::next),
            checkpoint_count: race.map_or(0, |race| race.checkpoints().len()),
            status,
            finished: status == RaceStatus::Finished,
        }
    }
}

/// Replay fixed 50 ms ticks without changing the scene, opening a window, or
/// running other scene systems. The first authored controller supplies the
/// walker; without one, use the first platform or terrain and Player's camera-walk speed.
/// An empty route behaves like no race, as in Player. A nonempty unresolved
/// route, or a scene with no walking spawn, is an error.
pub fn replay(scene: &Scene, race: Option<&Race>, request: ReplayRequest) -> Result<Value, String> {
    replay_with_terrain(scene, race, None, request)
}

pub fn replay_with_terrain(
    scene: &Scene,
    race: Option<&Race>,
    terrain: Option<&TerrainGround>,
    request: ReplayRequest,
) -> Result<Value, String> {
    if request.inputs.len() > MAX_REPLAY_SEGMENTS {
        return Err(format!(
            "inputs may contain at most {MAX_REPLAY_SEGMENTS} segments"
        ));
    }
    let mut total_ticks = 0;
    let mut actions = Vec::with_capacity(request.inputs.len());
    for (segment, input) in request.inputs.iter().enumerate() {
        if input.ticks == 0 {
            return Err(format!("inputs[{segment}].ticks must be positive"));
        }
        if input.ticks > MAX_REPLAY_TICKS - total_ticks {
            return Err(format!(
                "inputs may contain at most {MAX_REPLAY_TICKS} total ticks"
            ));
        }
        total_ticks += input.ticks;
        actions.push(input.parse(segment)?);
    }

    let mut platforms = Vec::new();
    let mut controller = None;
    // Like spawn_scene, a platform takes precedence over a controller on the same entity.
    for entity in &scene.entities {
        if let Some(platform) = WalkablePlatform::from_entity(entity) {
            platforms.push(PlatformCollider(platform));
        } else if controller.is_none() {
            controller = PlayerController::from_entity(entity);
        }
    }
    let mut walker = controller
        .map(|player| Walker::new(Vec3::from_array(player.spawn), player.speed))
        .or_else(|| {
            platforms
                .first()
                .map(|platform| Walker::new(Vec3::from_array(platform.0.top), CAMERA_WALK_SPEED))
        })
        .or_else(|| terrain.map(|ground| Walker::new(ground.walking_spawn(), CAMERA_WALK_SPEED)))
        .ok_or("scene has no walking spawn (PlayerController, WalkablePlatform or Terrain)")?;
    let mut race = race
        .filter(|race| !race.checkpoints.is_empty())
        .map(|race| WalkingRace::from_scene(race, scene).ok_or("race has no fully resolved route"))
        .transpose()?;

    let initial = ReplayState::capture(&walker, &platforms, terrain, race.as_ref());
    let mut segments = Vec::with_capacity(actions.len());
    let mut checkpoint_events = Vec::new();
    let mut tick = 0;
    let mut moved = false;
    let mut resets = 0;
    let delta = Duration::from_millis(REPLAY_TICK_MS);
    for (segment, (input, action)) in request.inputs.iter().zip(actions).enumerate() {
        let mut segment_moved = false;
        let mut respawns = 0;
        for offset in 0..input.ticks {
            tick += 1;
            let direction = match action {
                SegmentInput::Restart if offset == 0 => {
                    walker.restart(race.as_mut());
                    resets += 1;
                    continue;
                }
                SegmentInput::Restart => Vec3::ZERO,
                SegmentInput::Walk(direction) => direction,
            };
            let outcome =
                walker.advance_frame(direction, delta, platforms.iter(), terrain, race.as_mut());
            if !walker.feet().is_finite() {
                return Err(format!("walking position is not finite at tick {tick}"));
            }
            segment_moved |= outcome.moved;
            respawns += usize::from(outcome.respawned);
            if let (Some(index), Some(race)) = (outcome.checkpoint, race.as_ref()) {
                let (id, _) = &race.checkpoints()[index];
                checkpoint_events.push(json!({
                    "segment": segment,
                    "tick": tick,
                    "checkpoint": id.0,
                    "checkpoints": index + 1,
                    "elapsed_ms": race.elapsed().as_millis() as u64,
                }));
            }
        }
        moved |= segment_moved;
        segments.push(json!({
            "segment": segment,
            "keys": input.keys,
            "ticks": input.ticks,
            "end_tick": tick,
            "moved": segment_moved,
            "reset": matches!(action, SegmentInput::Restart),
            "respawns": respawns,
            "state": ReplayState::capture(&walker, &platforms, terrain, race.as_ref()),
        }));
    }
    let final_state = ReplayState::capture(&walker, &platforms, terrain, race.as_ref());
    let mut assertions = serde_json::Map::new();
    let mut passed = true;
    macro_rules! assert_field {
        ($field:ident, $actual:expr) => {
            if let Some(expected) = request.expect.$field {
                let actual = $actual;
                let ok = expected == actual;
                passed &= ok;
                assertions.insert(
                    stringify!($field).into(),
                    json!({"expected": expected, "actual": actual, "passed": ok}),
                );
            }
        };
    }
    assert_field!(finished, final_state.finished);
    assert_field!(checkpoints, final_state.checkpoints);
    assert_field!(status, final_state.status);
    assert_field!(grounded, final_state.grounded);
    assert_field!(moved, moved);
    assert_field!(resets, resets);
    Ok(json!({
        "tick_ms": REPLAY_TICK_MS,
        "total_ticks": total_ticks,
        "limits": {"segments": MAX_REPLAY_SEGMENTS, "ticks": MAX_REPLAY_TICKS},
        "initial": initial,
        "final": final_state,
        "segments": segments,
        "checkpoint_events": checkpoint_events,
        "moved": moved,
        "resets": resets,
        "assertions": assertions,
        "passed": passed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Scene {
        serde_json::from_value(json!({
            "name": "test track",
            "entities": [
                {"id":"floor","components":[{"kind":"WalkablePlatform","data":{
                    "top":[0,0,0],"size":[20,20]
                }}]},
                {"id":"player","components":[{"kind":"PlayerController","data":{
                    "spawn":[0,0,0],"size":1,"speed":10
                }}]},
                {"id":"east","components":[{"kind":"Transform","data":{"translation":[2,0,0]}}]},
                {"id":"north","components":[{"kind":"Transform","data":{"translation":[2,0,-2]}}]}
            ]
        }))
        .unwrap()
    }

    fn route(limit: u64) -> Race {
        Race {
            checkpoints: vec![EntityId("east".into()), EntityId("north".into())],
            time_limit_ms: Some(limit),
            ..Default::default()
        }
    }

    fn request(payload: Value) -> ReplayRequest {
        serde_json::from_value(payload).unwrap()
    }

    #[test]
    fn replay_finishes_in_order_at_the_exact_limit() {
        let scene = scene();
        let race = route(250);
        let payload = json!({
            "inputs":[{"keys":"d","ticks":4},{"keys":"w","ticks":2},{"keys":"","ticks":9}],
            "expect":{"finished":true,"status":"finished","checkpoints":2,"grounded":true,
                "moved":true,"resets":0}
        });
        let result = replay(&scene, Some(&race), request(payload.clone())).unwrap();
        assert_eq!(
            result,
            replay(&scene, Some(&race), request(payload)).unwrap()
        );
        assert_eq!(result["passed"], true);
        assert_eq!(result["tick_ms"], 50);
        assert_eq!(result["total_ticks"], 15);
        assert_eq!(result["initial"]["status"], "ready");
        assert_eq!(result["segments"][0]["state"]["status"], "running");
        assert_eq!(result["final"]["elapsed_ms"], 250);
        assert_eq!(result["final"]["feet"], json!([2.0, 0.0, -1.0]));
        assert_eq!(
            result["checkpoint_events"],
            json!([
                {"segment":0,"tick":2,"checkpoint":"east","checkpoints":1,"elapsed_ms":50},
                {"segment":1,"tick":6,"checkpoint":"north","checkpoints":2,"elapsed_ms":250}
            ])
        );
    }

    #[test]
    fn replay_reset_restores_walking_and_race_once_per_segment() {
        let result = replay(
            &scene(),
            Some(&route(250)),
            request(json!({
                "inputs":[{"keys":"d","ticks":4},{"keys":"r","ticks":3},{"keys":"d","ticks":2}],
                "expect":{"status":"running","finished":false,"checkpoints":1,"resets":1}
            })),
        )
        .unwrap();
        assert_eq!(result["passed"], true);
        let reset = &result["segments"][1];
        assert_eq!(reset["reset"], true);
        assert_eq!(reset["state"], result["initial"]);
        assert_eq!(result["checkpoint_events"][0]["tick"], 2);
        assert_eq!(result["checkpoint_events"][1]["tick"], 9);
        assert_eq!(result["final"]["elapsed_ms"], 50);
    }

    #[test]
    fn replay_times_out_and_keeps_partial_progress() {
        let result = replay(
            &scene(),
            Some(&route(225)),
            request(json!({
                "inputs":[{"keys":"d","ticks":4},{"keys":"w","ticks":12}],
                "expect":{"status":"timed_out","finished":false,"checkpoints":1}
            })),
        )
        .unwrap();
        assert_eq!(result["passed"], true);
        assert_eq!(result["final"]["elapsed_ms"], 225);
        assert_eq!(result["checkpoint_events"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn replay_idle_and_opposing_keys_do_not_start_the_clock() {
        let result = replay(
            &scene(),
            Some(&route(100)),
            request(json!({
                "inputs":[{"keys":"","ticks":10},{"keys":"wsda","ticks":2}],
                "expect":{"moved":false,"grounded":true,"status":"ready","checkpoints":0}
            })),
        )
        .unwrap();
        assert_eq!(result["passed"], true);
        assert_eq!(result["final"], result["initial"]);
        assert_eq!(result["checkpoint_events"], json!([]));
    }

    #[test]
    fn replay_without_a_controller_uses_camera_speed_and_reports_fall_respawns() {
        let mut scene = scene();
        scene.entities.remove(1);
        let result = replay(
            &scene,
            None,
            request(json!({
                "inputs":[{"keys":"d","ticks":5},{"keys":"d","ticks":90}],
                "expect":{"status":"no_race","finished":false,"moved":true,"resets":0}
            })),
        )
        .unwrap();
        assert_eq!(result["passed"], true);
        assert_eq!(
            result["segments"][0]["state"]["feet"],
            json!([1.0, 0.0, 0.0])
        );
        assert_eq!(result["segments"][1]["respawns"], 1);
    }

    #[test]
    fn replay_reports_each_assertion_failure_without_discarding_state() {
        let result = replay(
            &scene(),
            Some(&route(250)),
            request(json!({
                "inputs":[],
                "expect":{"finished":true,"checkpoints":2,"status":"finished","grounded":true,
                    "moved":true,"resets":1}
            })),
        )
        .unwrap();
        assert_eq!(result["passed"], false);
        assert_eq!(
            result["assertions"]["status"],
            json!({
                "expected":"finished","actual":"ready","passed":false
            })
        );
        assert_eq!(result["assertions"]["grounded"]["passed"], true);
        for field in ["finished", "checkpoints", "moved", "resets"] {
            assert_eq!(result["assertions"][field]["passed"], false);
        }
        assert_eq!(result["initial"], result["final"]);
    }

    #[test]
    fn replay_rejects_invalid_inputs_and_limits() {
        for input in [
            json!({"keys":"d","ticks":-1}),
            json!({"keys":"d","ticks":0.25}),
            json!({"keys":"d","ticks":1,"unexpected":true}),
            json!({"keys":"d"}),
        ] {
            assert!(serde_json::from_value::<ReplayRequest>(json!({"inputs":[input]})).is_err());
        }
        let scene = scene();
        for (inputs, error) in [
            (json!([{"keys":"","ticks":0}]), "positive"),
            (json!([{"keys":"dr","ticks":1}]), "'r' alone"),
            (json!([{"keys":"D","ticks":1}]), "lowercase"),
            (json!([{"keys":"ww","ticks":1}]), "repeated"),
            (
                json!([{"keys":"d","ticks":1200},{"keys":"","ticks":1}]),
                "1200",
            ),
            (json!(vec![json!({"keys":"d","ticks":1}); 65]), "64"),
        ] {
            let message = replay(&scene, None, request(json!({"inputs": inputs}))).unwrap_err();
            assert!(message.contains(error), "{message}");
        }
        let mut race = route(250);
        race.checkpoints.push(EntityId("missing".into()));
        assert!(replay(&scene, Some(&race), request(json!({"inputs":[]}))).is_err());
        assert_eq!(
            replay(
                &scene,
                Some(&Race::default()),
                request(json!({"inputs":[]}))
            )
            .unwrap()["final"]["status"],
            "no_race"
        );
    }
}
