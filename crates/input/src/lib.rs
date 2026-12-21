//! `arcana-input` — input and gamepad routing as pure, Bevy-free state machines.
//!
//! This crate models the input Arcana cares about — WASD movement, mouse look,
//! focus changes, chat typing, and gamepad sticks — without Bevy or a real
//! input device, so it is shared by the Studio editor and the exported game
//! (the player). Events go into a router ([`InputRouter`] for keyboard/mouse,
//! [`GamepadRouter`] for gamepads) and every event produces an immutable
//! snapshot ([`InputState`] / [`GamepadState`]) describing what the host should
//! do this frame. Keeping the routing Bevy-free means the camera and control
//! behaviour can be proven in CI without a window.
//!
//! # Routing rules (keyboard/mouse)
//!
//! * WASD movement and mouse look are **simultaneous**: held keys contribute
//!   to [`InputState::movement`] while [`InputEvent::MouseLook`] deltas
//!   accumulate into [`InputState::look`] — both are active in the same frame.
//! * When viewport focus leaves, held keys are released and mouse look stops
//!   accumulating; when focus returns, both resume from fresh events.
//! * While the chat field has focus, [`Key`] events go to the chat text, not
//!   to movement.
//!
//! # Routing rules (gamepad)
//!
//! * The left stick drives world movement and the right stick drives look /
//!   camera, each through a **deadzone**: a centered (drifting) stick reports
//!   near-zero axes and produces no movement or look.
//! * Above the deadzone, **analog speed** applies: the output magnitude is
//!   remapped from `[deadzone, 1]` to `[0, 1]`, so a partially-depressed stick
//!   moves slower than a full deflection.
//! * **Follow mode** is a toggle (camera follows the target).
//! * When the **UI has focus**, gamepad movement is routed to the UI, not the
//!   world.
//! * Devices can **disconnect and reconnect** and two devices can be
//!   **switched between**; axes never leak across a connection change.

use std::collections::HashSet;

/// Keyboard keys relevant to editor routing.
///
/// The WASD keys are named explicitly; anything else is preserved verbatim in
/// [`Key::Other`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// Forward (W).
    W,
    /// Left (A).
    A,
    /// Backward (S).
    S,
    /// Right (D).
    D,
    /// Escape.
    Escape,
    /// Enter.
    Enter,
    /// Any other key, kept verbatim.
    Other(char),
}

impl Key {
    /// The character this key types into the chat field, if any.
    ///
    /// WASD map to their lower-case letters and [`Key::Other`] maps to its
    /// lower-case character; navigation keys ([`Key::Escape`], [`Key::Enter`]
    /// and anything without a character form) type nothing.
    pub fn to_chat_char(self) -> Option<char> {
        match self {
            Key::W => Some('w'),
            Key::A => Some('a'),
            Key::S => Some('s'),
            Key::D => Some('d'),
            Key::Other(c) => Some(c.to_ascii_lowercase()),
            Key::Escape | Key::Enter => None,
        }
    }
}

/// An input event routed through the [`InputRouter`].
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    /// A key press or release.
    Key {
        /// The key involved.
        key: Key,
        /// `true` when the key went down, `false` when it was released.
        pressed: bool,
    },
    /// A mouse-look delta, in pixels.
    MouseLook {
        /// Horizontal movement.
        dx: f32,
        /// Vertical movement.
        dy: f32,
    },
    /// The viewport gained or lost focus.
    FocusChanged {
        /// `true` when the viewport gained focus.
        focused: bool,
    },
    /// Text committed from the chat field.
    ChatTyped {
        /// The text typed into the chat field.
        text: String,
    },
    /// The chat field gained or lost focus.
    ChatFocusChanged {
        /// `true` when the chat field gained focus.
        focused: bool,
    },
}

/// An immutable snapshot of editor input produced by [`InputRouter::apply`].
///
/// `movement` and `look` are both populated for the same frame when the user
/// is walking *and* looking around: WASD and mouse look are simultaneous.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputState {
    /// Movement axes derived from held keys: `(right - left, up - down)`,
    /// each in `-1..=1`. Always `(0, 0)` while the viewport lacks focus or
    /// while the chat field has focus.
    pub movement: (i32, i32),
    /// Mouse-look delta accumulated while the viewport has focus.
    pub look: (f32, f32),
    /// Whether the chat field currently has focus.
    pub chat_focus: bool,
}

impl InputState {
    /// Movement as a normalized direction vector (magnitude ≤ 1.0).
    ///
    /// Diagonal movement is normalized so it is not faster than axis-aligned
    /// movement; with no held keys the vector is `(0.0, 0.0)`.
    pub fn movement_vector(&self) -> (f32, f32) {
        let x = self.movement.0 as f32;
        let y = self.movement.1 as f32;
        let mag = (x * x + y * y).sqrt();
        if mag > 0.0 {
            (x / mag, y / mag)
        } else {
            (0.0, 0.0)
        }
    }

    /// The mouse-look delta for this snapshot.
    pub fn look_delta(&self) -> (f32, f32) {
        self.look
    }
}

/// Routes keyboard and mouse events into [`InputState`] snapshots.
///
/// The router is a pure state machine: [`InputRouter::apply`] takes one
/// [`InputEvent`] and returns the state the editor should observe for it.
/// The router keeps the held-key set, the viewport and chat focus flags, the
/// chat text buffer and the pending (unconsumed) mouse-look delta.
#[derive(Clone, Debug)]
pub struct InputRouter {
    pressed: HashSet<Key>,
    viewport_focused: bool,
    chat_focused: bool,
    chat_text: String,
    look: (f32, f32),
}

impl Default for InputRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl InputRouter {
    /// Create a router with the viewport focused, the chat field unfocused
    /// and empty buffers.
    pub fn new() -> Self {
        Self {
            pressed: HashSet::new(),
            viewport_focused: true,
            chat_focused: false,
            chat_text: String::new(),
            look: (0.0, 0.0),
        }
    }

    /// Apply one event and return the resulting [`InputState`].
    ///
    /// * [`InputEvent::Key`] updates the held-key set only while the viewport
    ///   is focused and the chat field is not; while the chat field has focus
    ///   the key's character goes to the chat text instead.
    /// * [`InputEvent::MouseLook`] accumulates into the pending look delta
    ///   only while the viewport is focused.
    /// * [`InputEvent::FocusChanged`] releases all held keys when focus
    ///   leaves the viewport (movement and look stop) and resumes both from
    ///   fresh events when focus returns.
    /// * [`InputEvent::ChatFocusChanged`] sets the chat-focus flag; taking
    ///   chat focus also releases held movement keys.
    /// * [`InputEvent::ChatTyped`] appends to the chat text buffer.
    pub fn apply(&mut self, event: InputEvent) -> InputState {
        match event {
            InputEvent::Key { key, pressed } => self.on_key(key, pressed),
            InputEvent::MouseLook { dx, dy } => {
                if self.viewport_focused {
                    self.look = (self.look.0 + dx, self.look.1 + dy);
                }
                self.snapshot()
            }
            InputEvent::FocusChanged { focused } => {
                self.viewport_focused = focused;
                if !focused {
                    self.pressed.clear();
                    self.look = (0.0, 0.0);
                }
                self.snapshot()
            }
            InputEvent::ChatTyped { text } => {
                self.chat_text.push_str(&text);
                self.snapshot()
            }
            InputEvent::ChatFocusChanged { focused } => {
                self.chat_focused = focused;
                if focused {
                    self.pressed.clear();
                }
                self.snapshot()
            }
        }
    }

    /// The text typed into (or committed by) the chat field so far.
    pub fn chat_text(&self) -> &str {
        &self.chat_text
    }

    /// Take and clear the pending mouse-look delta.
    ///
    /// Callers that consume the look delta every frame should use this rather
    /// than reading [`InputState::look`], which is the running total.
    pub fn take_look(&mut self) -> (f32, f32) {
        std::mem::take(&mut self.look)
    }

    /// Whether the viewport currently has focus.
    pub fn viewport_focused(&self) -> bool {
        self.viewport_focused
    }

    /// The current [`InputState`] snapshot, without applying an event.
    ///
    /// This mirrors [`GamepadRouter::state`] and lets a host (such as the
    /// exported game's camera systems) read the held-key movement and the
    /// accumulated look delta each frame without feeding a synthetic event.
    pub fn state(&self) -> InputState {
        self.snapshot()
    }

    fn on_key(&mut self, key: Key, pressed: bool) -> InputState {
        if self.chat_focused {
            // Keys go to the chat field, never to movement.
            if pressed {
                if let Some(c) = key.to_chat_char() {
                    self.chat_text.push(c);
                }
            }
        } else if self.viewport_focused {
            if pressed {
                self.pressed.insert(key);
            } else {
                self.pressed.remove(&key);
            }
        }
        self.snapshot()
    }

    fn snapshot(&self) -> InputState {
        let ix =
            i32::from(self.pressed.contains(&Key::D)) - i32::from(self.pressed.contains(&Key::A));
        let iy =
            i32::from(self.pressed.contains(&Key::W)) - i32::from(self.pressed.contains(&Key::S));
        InputState {
            movement: (ix, iy),
            look: self.look,
            chat_focus: self.chat_focused,
        }
    }
}

/// The default stick deadzone: axes whose magnitude is at or below this are
/// treated as a centered (drifting) stick and produce nothing.
pub const DEFAULT_DEADZONE: f32 = 0.15;

/// A gamepad event routed through the [`GamepadRouter`].
#[derive(Clone, Debug, PartialEq)]
pub enum GamepadEvent {
    /// Raw left-stick axes (world movement), each in `-1..=1`.
    LeftStick {
        /// Horizontal axis.
        x: f32,
        /// Vertical axis.
        y: f32,
    },
    /// Raw right-stick axes (look / camera), each in `-1..=1`.
    RightStick {
        /// Horizontal axis.
        x: f32,
        /// Vertical axis.
        y: f32,
    },
    /// The UI took or released gamepad focus.
    UiFocusChanged {
        /// `true` when the UI has gamepad focus.
        focused: bool,
    },
    /// Follow mode was toggled (camera follows the target).
    FollowToggled,
    /// A gamepad connected — or the user switched to a different gamepad.
    ///
    /// Any axes reported by the previous device are dropped so state stays
    /// consistent across the switch.
    Connect {
        /// The device identifier.
        device_id: u32,
    },
    /// The active gamepad disconnected; it stops contributing until it (or
    /// another device) reconnects.
    Disconnect,
}

/// An immutable snapshot of gamepad routing produced by [`GamepadRouter`].
#[derive(Clone, Debug, PartialEq)]
pub struct GamepadState {
    /// Left-stick axes as last reported by the connected device.
    pub left_stick: (f32, f32),
    /// Right-stick axes as last reported by the connected device.
    pub right_stick: (f32, f32),
    /// Whether the UI (rather than the world) has gamepad focus.
    pub ui_focus: bool,
    /// Whether camera-follow mode is enabled.
    pub follow_mode: bool,
    /// Whether a gamepad is currently connected.
    pub connected: bool,
}

/// Routes gamepad events into [`GamepadState`] snapshots.
///
/// The router is a pure state machine modelling one active gamepad at a time:
/// stick axes pass through a deadzone (a centered stick produces no drift),
/// analog speed scaling above the deadzone, movement routed to the UI while
/// the UI has focus, a follow-mode toggle, and consistent state across device
/// connect / disconnect / switch.
#[derive(Clone, Debug)]
pub struct GamepadRouter {
    device_id: Option<u32>,
    left_stick: (f32, f32),
    right_stick: (f32, f32),
    ui_focus: bool,
    follow_mode: bool,
    deadzone: f32,
}

impl Default for GamepadRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl GamepadRouter {
    /// Create a router with the default deadzone and no connected device.
    pub fn new() -> Self {
        Self::with_deadzone(DEFAULT_DEADZONE)
    }

    /// Create a router with a custom deadzone and no connected device.
    pub fn with_deadzone(deadzone: f32) -> Self {
        Self {
            device_id: None,
            left_stick: (0.0, 0.0),
            right_stick: (0.0, 0.0),
            ui_focus: false,
            follow_mode: false,
            deadzone,
        }
    }

    /// Apply one event and return the resulting [`GamepadState`].
    ///
    /// Stick events are ignored while no device is connected. [`GamepadEvent::Connect`]
    /// (including a switch to another device) drops the previous device's axes
    /// so they cannot leak into the new connection; [`GamepadEvent::Disconnect`]
    /// marks the device gone and zeroes its axes.
    pub fn apply(&mut self, event: GamepadEvent) -> GamepadState {
        match event {
            GamepadEvent::LeftStick { x, y } => {
                if self.device_id.is_some() {
                    self.left_stick = (x, y);
                }
            }
            GamepadEvent::RightStick { x, y } => {
                if self.device_id.is_some() {
                    self.right_stick = (x, y);
                }
            }
            GamepadEvent::UiFocusChanged { focused } => {
                self.ui_focus = focused;
            }
            GamepadEvent::FollowToggled => {
                self.follow_mode = !self.follow_mode;
            }
            GamepadEvent::Connect { device_id } => {
                self.device_id = Some(device_id);
                self.left_stick = (0.0, 0.0);
                self.right_stick = (0.0, 0.0);
            }
            GamepadEvent::Disconnect => {
                self.device_id = None;
                self.left_stick = (0.0, 0.0);
                self.right_stick = (0.0, 0.0);
            }
        }
        self.state()
    }

    /// The current snapshot, without applying an event.
    pub fn state(&self) -> GamepadState {
        GamepadState {
            left_stick: self.left_stick,
            right_stick: self.right_stick,
            ui_focus: self.ui_focus,
            follow_mode: self.follow_mode,
            connected: self.device_id.is_some(),
        }
    }

    /// World movement from the left stick: deadzoned and analog-scaled, or
    /// `(0.0, 0.0)` while no device is connected or the UI has focus
    /// (movement is routed to the UI instead).
    pub fn movement_vector(&self) -> (f32, f32) {
        if self.device_id.is_none() || self.ui_focus {
            return (0.0, 0.0);
        }
        shape_axis(self.left_stick, self.deadzone)
    }

    /// Look / camera delta from the right stick: deadzoned and analog-scaled,
    /// or `(0.0, 0.0)` while no device is connected. Look is unaffected by UI
    /// focus — only world movement is routed to the UI.
    pub fn look_delta(&self) -> (f32, f32) {
        if self.device_id.is_none() {
            return (0.0, 0.0);
        }
        shape_axis(self.right_stick, self.deadzone)
    }

    /// Whether follow mode (camera follows the target) is enabled.
    pub fn follow_mode(&self) -> bool {
        self.follow_mode
    }

    /// The identifier of the currently connected device, if any.
    pub fn device_id(&self) -> Option<u32> {
        self.device_id
    }
}

// Bevy `Resource` markers, opt-in via the `bevy` feature. The routing logic
// itself stays Bevy-free; the app shells (Studio, the exported game) enable
// the feature so the routers can live in a Bevy `World`/`App` as resources.
#[cfg(feature = "bevy")]
impl bevy::ecs::system::Resource for InputRouter {}

#[cfg(feature = "bevy")]
impl bevy::ecs::system::Resource for GamepadRouter {}

/// Input-driven scene camera and the Bevy input bridge, opt-in via the `bevy`
/// feature. Shared by the Studio editor viewport and the exported game so both
/// move/look/follow with one implementation.
#[cfg(feature = "bevy")]
pub mod camera;

/// Apply deadzone and analog-speed shaping to a raw stick axis pair.
///
/// * If the magnitude is at or below the deadzone the stick is centered
///   (idle drift) and the result is `(0.0, 0.0)`.
/// * Otherwise the direction is preserved and the magnitude is remapped from
///   `[deadzone, 1]` to `[0, 1]` (clamped), so a partially-depressed stick
///   moves slower than a full deflection.
fn shape_axis(raw: (f32, f32), deadzone: f32) -> (f32, f32) {
    let mag = (raw.0 * raw.0 + raw.1 * raw.1).sqrt();
    if mag <= deadzone || mag <= f32::EPSILON {
        return (0.0, 0.0);
    }
    let span = (1.0 - deadzone).max(f32::EPSILON);
    let scaled = ((mag - deadzone) / span).min(1.0);
    let factor = scaled / mag;
    (raw.0 * factor, raw.1 * factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn simultaneous_wasd_and_mouse_look() {
        let mut router = InputRouter::new();

        // Walking: W and D held down.
        let s1 = router.apply(InputEvent::Key {
            key: Key::W,
            pressed: true,
        });
        assert_eq!(s1.movement, (0, 1));
        assert_eq!(s1.look, (0.0, 0.0));

        let s2 = router.apply(InputEvent::Key {
            key: Key::D,
            pressed: true,
        });
        assert_eq!(s2.movement, (1, 1));

        // Same frame also contains mouse look: both are active together.
        let s3 = router.apply(InputEvent::MouseLook { dx: 2.0, dy: -1.0 });
        assert_eq!(s3.movement, (1, 1), "movement stays active");
        assert_eq!(s3.look, (2.0, -1.0), "mouse look is active too");

        // Diagonal movement is normalized, not faster.
        let v = s3.movement_vector();
        assert!(approx(v.0, std::f32::consts::FRAC_1_SQRT_2));
        assert!(approx(v.1, std::f32::consts::FRAC_1_SQRT_2));
        assert_eq!(s3.look_delta(), (2.0, -1.0));

        // Releasing a key only affects that axis.
        let s4 = router.apply(InputEvent::Key {
            key: Key::D,
            pressed: false,
        });
        assert_eq!(s4.movement, (0, 1));
        assert_eq!(s4.look, (2.0, -1.0));
    }

    #[test]
    fn focus_change_stops_and_resumes() {
        let mut router = InputRouter::new();

        let s = router.apply(InputEvent::Key {
            key: Key::W,
            pressed: true,
        });
        assert_eq!(s.movement, (0, 1));

        // Focus leaves the viewport: movement and look stop.
        router.apply(InputEvent::MouseLook { dx: 3.0, dy: -1.0 });
        let s = router.apply(InputEvent::FocusChanged { focused: false });
        assert_eq!(s.movement, (0, 0), "held key is released with focus");
        let s = router.apply(InputEvent::MouseLook { dx: 5.0, dy: 0.0 });
        assert_eq!(s.look, (0.0, 0.0), "mouse look stops while unfocused");
        assert!(!router.viewport_focused());

        // Focus returns: held keys do not leak back in...
        let s = router.apply(InputEvent::FocusChanged { focused: true });
        assert_eq!(s.movement, (0, 0));

        // ...but fresh input resumes normally.
        let s = router.apply(InputEvent::Key {
            key: Key::W,
            pressed: true,
        });
        assert_eq!(s.movement, (0, 1), "movement resumes");
        let s = router.apply(InputEvent::MouseLook { dx: 1.5, dy: 0.0 });
        assert_eq!(s.look, (1.5, 0.0), "mouse look resumes");
    }

    #[test]
    fn chat_typing_goes_to_chat_not_movement() {
        let mut router = InputRouter::new();

        // Chat field takes focus: held movement keys are released.
        let s = router.apply(InputEvent::ChatFocusChanged { focused: true });
        assert!(s.chat_focus);
        assert_eq!(s.movement, (0, 0));

        // Keys typed now go to the chat text, not to movement.
        let s = router.apply(InputEvent::Key {
            key: Key::W,
            pressed: true,
        });
        assert_eq!(s.movement, (0, 0), "W did not start movement");
        assert_eq!(router.chat_text(), "w", "W went to the chat field");

        let s = router.apply(InputEvent::ChatTyped {
            text: "hi".to_string(),
        });
        assert_eq!(router.chat_text(), "whi");
        assert_eq!(s.movement, (0, 0));

        // Leaving chat focus routes keys back to movement.
        router.apply(InputEvent::ChatFocusChanged { focused: false });
        let s = router.apply(InputEvent::Key {
            key: Key::W,
            pressed: true,
        });
        assert_eq!(s.movement, (0, 1));
        assert!(!s.chat_focus);
    }

    #[test]
    fn both_sticks_routed() {
        let mut pad = GamepadRouter::new();
        pad.apply(GamepadEvent::Connect { device_id: 1 });

        let s = pad.apply(GamepadEvent::LeftStick { x: 0.9, y: 0.1 });
        assert_eq!(s.left_stick, (0.9, 0.1));
        let s = pad.apply(GamepadEvent::RightStick { x: -0.5, y: 0.6 });
        assert_eq!(s.right_stick, (-0.5, 0.6));
        assert!(s.connected);

        // Left stick drives movement, right stick drives look — independently.
        let move_vec = pad.movement_vector();
        let look = pad.look_delta();
        assert!(move_vec.0 > 0.0, "left stick produced movement");
        assert!(look.0 < 0.0, "right stick produced look");
        assert!(approx(
            move_vec.0,
            shape_axis((0.9, 0.1), DEFAULT_DEADZONE).0
        ));
        assert!(approx(look.1, shape_axis((-0.5, 0.6), DEFAULT_DEADZONE).1));
    }

    #[test]
    fn idle_stick_below_deadzone_no_drift() {
        let mut pad = GamepadRouter::new();
        pad.apply(GamepadEvent::Connect { device_id: 1 });

        // Both sticks resting slightly off-center: below the deadzone.
        pad.apply(GamepadEvent::LeftStick { x: 0.01, y: -0.02 });
        pad.apply(GamepadEvent::RightStick { x: 0.05, y: 0.05 });

        assert_eq!(pad.movement_vector(), (0.0, 0.0), "no idle drift");
        assert_eq!(pad.look_delta(), (0.0, 0.0), "no idle look drift");

        // A perfectly centered stick is also silent.
        pad.apply(GamepadEvent::LeftStick { x: 0.0, y: 0.0 });
        assert_eq!(pad.movement_vector(), (0.0, 0.0));
    }

    #[test]
    fn analog_speed_scales() {
        let mut pad = GamepadRouter::new();
        pad.apply(GamepadEvent::Connect { device_id: 1 });

        // Full deflection: full speed.
        pad.apply(GamepadEvent::LeftStick { x: 1.0, y: 0.0 });
        let full = pad.movement_vector();
        assert!(approx(full.0, 1.0), "full stick is full speed");

        // Half deflection: strictly slower, but still moving.
        pad.apply(GamepadEvent::LeftStick { x: 0.5, y: 0.0 });
        let half = pad.movement_vector();
        assert!(half.0 > 0.0, "half stick still moves");
        assert!(half.0 < full.0, "half stick is slower than full");
        assert!(half.0 < 0.5, "analog remap: half stick is below raw half");

        // Just above the deadzone: barely any speed.
        pad.apply(GamepadEvent::LeftStick {
            x: DEFAULT_DEADZONE + 0.01,
            y: 0.0,
        });
        let edge = pad.movement_vector();
        assert!(edge.0 > 0.0 && edge.0 < 0.05, "edge of deadzone is slow");
    }

    #[test]
    fn follow_mode_toggle() {
        let mut pad = GamepadRouter::new();
        assert!(!pad.follow_mode(), "follow mode starts off");
        assert!(!pad.state().follow_mode);

        pad.apply(GamepadEvent::FollowToggled);
        assert!(pad.follow_mode(), "follow mode toggled on");
        assert!(pad.state().follow_mode);

        pad.apply(GamepadEvent::FollowToggled);
        assert!(!pad.follow_mode(), "follow mode toggled off");
    }

    #[test]
    fn ui_focus_routes_to_ui() {
        let mut pad = GamepadRouter::new();
        pad.apply(GamepadEvent::Connect { device_id: 1 });
        pad.apply(GamepadEvent::LeftStick { x: 1.0, y: 0.0 });
        pad.apply(GamepadEvent::RightStick { x: 0.8, y: 0.0 });
        assert!(pad.movement_vector().0 > 0.0);

        // UI takes focus: movement goes to the UI, not the world.
        let s = pad.apply(GamepadEvent::UiFocusChanged { focused: true });
        assert!(s.ui_focus);
        assert_eq!(pad.movement_vector(), (0.0, 0.0), "movement routed to UI");
        assert!(pad.look_delta().0 > 0.0, "look is unaffected by UI focus");

        // UI releases focus: world movement resumes.
        pad.apply(GamepadEvent::UiFocusChanged { focused: false });
        assert!(pad.movement_vector().0 > 0.0);
    }

    #[test]
    fn device_disconnect_and_reconnect() {
        let mut pad = GamepadRouter::new();
        pad.apply(GamepadEvent::Connect { device_id: 1 });
        pad.apply(GamepadEvent::LeftStick { x: 1.0, y: 0.0 });
        assert!(pad.movement_vector().0 > 0.0);

        // Disconnect: the gamepad stops contributing.
        let s = pad.apply(GamepadEvent::Disconnect);
        assert!(!s.connected);
        assert_eq!(s.left_stick, (0.0, 0.0), "axes are cleared");
        assert_eq!(pad.device_id(), None);
        assert_eq!(pad.movement_vector(), (0.0, 0.0));
        assert_eq!(pad.look_delta(), (0.0, 0.0));

        // Stick events while disconnected are ignored.
        pad.apply(GamepadEvent::LeftStick { x: -1.0, y: 0.0 });
        assert_eq!(pad.movement_vector(), (0.0, 0.0));

        // Reconnect: fresh device, axes must be re-reported.
        let s = pad.apply(GamepadEvent::Connect { device_id: 1 });
        assert!(s.connected);
        assert_eq!(s.left_stick, (0.0, 0.0));
        assert_eq!(pad.movement_vector(), (0.0, 0.0));

        pad.apply(GamepadEvent::LeftStick { x: 0.7, y: 0.0 });
        assert!(pad.movement_vector().0 > 0.0, "reconnected device works");
    }

    #[test]
    fn device_switching() {
        let mut pad = GamepadRouter::new();

        // Device 1 is active and moving.
        pad.apply(GamepadEvent::Connect { device_id: 1 });
        pad.apply(GamepadEvent::LeftStick { x: 0.9, y: 0.0 });
        pad.apply(GamepadEvent::RightStick { x: 0.9, y: 0.0 });
        assert!(pad.movement_vector().0 > 0.0);

        // Switch to device 2: state stays consistent — no axes leak from 1.
        let s = pad.apply(GamepadEvent::Connect { device_id: 2 });
        assert_eq!(pad.device_id(), Some(2));
        assert!(s.connected);
        assert_eq!(s.left_stick, (0.0, 0.0));
        assert_eq!(s.right_stick, (0.0, 0.0));
        assert_eq!(pad.movement_vector(), (0.0, 0.0));
        assert_eq!(pad.look_delta(), (0.0, 0.0));

        // The new device contributes normally.
        pad.apply(GamepadEvent::LeftStick { x: -0.6, y: 0.0 });
        assert!(pad.movement_vector().0 < 0.0);

        // Settings like follow mode survive a switch.
        pad.apply(GamepadEvent::FollowToggled);
        pad.apply(GamepadEvent::Connect { device_id: 1 });
        assert!(pad.follow_mode(), "follow mode survives device switch");
    }
}
