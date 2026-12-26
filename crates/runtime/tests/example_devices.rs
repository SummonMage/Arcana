//! Headless device checks: inject Bevy messages, not native input. Window and motor
//! requests stop at the backend boundary; no display, controller or GPU is needed.

use arcana_runtime::{
    bevy_controls::{self, BevyControls},
    bevy_hud::HudRoot,
};
use bevy::{
    input::{
        gamepad::{
            GamepadConnection, GamepadConnectionEvent, GamepadRumbleRequest,
            RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent, RawGamepadEvent,
        },
        gestures::{DoubleTapGesture, PanGesture, PinchGesture, RotationGesture},
        keyboard::{Key, KeyboardInput},
        mouse::{MouseButtonInput, MouseMotion, MouseScrollUnit, MouseWheel},
        touch::{TouchInput, TouchPhase},
        ButtonState::{self, Pressed, Released},
        InputPlugin,
    },
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow},
};
use serde_json::json;
use std::time::Duration;

fn devices(mode: &str) -> (App, Entity) {
    let mut app = App::new();
    app.init_resource::<Time>()
        .add_plugins((InputPlugin, bevy_controls::plugin))
        .add_systems(Update, bevy_controls::update);
    app.world_mut().spawn((HudRoot, Node::default()));
    let window = app.world_mut().spawn((Window::default(), PrimaryWindow)).id();
    app.world_mut()
        .spawn(BevyControls::from_data(&json!({"input": mode})).unwrap());
    (app, window)
}

fn hud(app: &mut App) -> &str {
    let world = app.world_mut();
    &world.query::<&Text>().single(world).unwrap().0
}

fn key(window: Entity, key_code: KeyCode, logical_key: Key, state: ButtonState) -> KeyboardInput {
    KeyboardInput {
        window,
        key_code,
        logical_key,
        state,
        text: None,
        repeat: false,
    }
}

#[test]
fn char_input_events() {
    let (mut app, window) = devices("characters");
    let mut typed = key(window, KeyCode::KeyE, Key::Character("é".into()), Pressed);
    app.world_mut().write_message(typed.clone());
    app.update();
    assert_eq!(hud(&mut app), "Character: \"é\"");
    typed.repeat = true;
    app.world_mut().write_message(typed.clone());
    typed.state = Released;
    app.world_mut().write_message(typed);
    app.world_mut().write_message(key(window, KeyCode::Enter, Key::Enter, Pressed));
    app.update();
    assert_eq!(hud(&mut app), "Character: \"é\" repeat");
}

#[test]
fn keyboard_input() {
    let (mut app, window) = devices("keyboard");
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(250));
    let indicator = app.world_mut().spawn(BevyControls::from_data(&json!({
        "bindings": [{"key":"KeyA","translate":[0,4,0]}]
    })).unwrap()).id();
    let mut a = key(window, KeyCode::KeyA, Key::Character("a".into()), Pressed);
    app.world_mut().write_message(a.clone());
    app.update();
    assert!(hud(&mut app).contains("KeyA"));
    assert_eq!(app.world().get::<Transform>(indicator).unwrap().translation, Vec3::Y);
    app.update();
    assert!(app.world().resource::<ButtonInput<KeyCode>>().pressed(KeyCode::KeyA));
    a.state = Released;
    app.world_mut().write_message(a);
    app.update();
    assert!(hud(&mut app).contains("Keys: []"));
    assert_eq!(app.world().get::<Transform>(indicator).unwrap().translation, Vec3::Y * 2.);
}

#[test]
fn keyboard_input_events() {
    let (mut app, window) = devices("keyboard_events");
    for (state, expected) in [(Pressed, "Pressed"), (Released, "Released")] {
        app.world_mut().write_message(key(window, KeyCode::KeyQ, Key::Character("a".into()), state));
        app.update();
        let text = hud(&mut app);
        assert!(text.contains("KeyQ") && text.contains("\"a\"") && text.contains(expected), "{text}");
    }
}

#[test]
fn keyboard_modifiers() {
    let (mut app, window) = devices("modifiers");
    let mut a = key(window, KeyCode::KeyA, Key::Character("A".into()), Pressed);
    app.world_mut().write_message(key(window, KeyCode::ShiftRight, Key::Shift, Pressed));
    app.world_mut().write_message(a.clone());
    app.update();
    assert_eq!(hud(&mut app), "Shift: true  Ctrl: false\nShift+A");
    a.state = Released;
    app.world_mut().write_message(a.clone());
    app.update();
    a.state = Pressed;
    app.world_mut().write_message(key(window, KeyCode::ControlLeft, Key::Control, Pressed));
    app.world_mut().write_message(a);
    app.update();
    assert_eq!(hud(&mut app), "Shift: true  Ctrl: true\nCtrl+Shift+A");
}

fn click(window: Entity, state: ButtonState) -> MouseButtonInput {
    MouseButtonInput { window, state, button: MouseButton::Left }
}

fn wheel(window: Entity) -> MouseWheel {
    MouseWheel {
        window,
        unit: MouseScrollUnit::Pixel,
        phase: TouchPhase::Moved,
        x: 0.,
        y: -12.,
    }
}

#[test]
fn mouse_input() {
    let (mut app, window) = devices("mouse");
    app.world_mut().write_message(click(window, Pressed));
    for delta in [Vec2::new(4., 1.), Vec2::new(-2., 5.)] {
        app.world_mut().write_message(MouseMotion { delta });
    }
    app.world_mut().write_message(wheel(window));
    app.update();
    let text = hud(&mut app);
    assert!(text.contains("[Left]") && text.contains("2.0, 6.0") && text.contains("-12.0"), "{text}");
    app.update();
    let text = hud(&mut app);
    assert!(text.contains("[Left]") && !text.contains("6.0") && !text.contains("-12.0"), "{text}");
    app.world_mut().write_message(click(window, Released));
    app.update();
    assert!(hud(&mut app).contains("Buttons: []"));
}

#[test]
fn mouse_input_events() {
    let (mut app, window) = devices("mouse_events");
    app.world_mut().write_message(click(window, Pressed));
    app.update();
    let text = hud(&mut app);
    assert!(text.contains("Left") && text.contains("Pressed"));
    app.world_mut().write_message(MouseMotion { delta: Vec2::X });
    app.update();
    assert!(hud(&mut app).contains("MouseMotion"));
    app.world_mut().write_message(wheel(window));
    app.update();
    let text = hud(&mut app);
    assert!(text.contains("MouseWheel") && text.contains("-12.0") && text.contains("Pixel"));
    app.world_mut().write_message(click(window, Released));
    app.update();
    let text = hud(&mut app);
    assert!(text.contains("Left") && text.contains("Released"));
}

// Gestures belong to the mouse_input_events starter, not a separate acceptance ID.
#[test]
fn mouse_input_events_gestures() {
    let (mut app, _) = devices("mouse_events");
    app.world_mut().write_message(PinchGesture(-0.25));
    app.update();
    assert_eq!(hud(&mut app), "PinchGesture(-0.25)");
    app.world_mut().write_message(RotationGesture(12.5));
    app.update();
    assert_eq!(hud(&mut app), "RotationGesture(12.5)");
    app.world_mut().write_message(PanGesture(Vec2::new(2., -5.)));
    app.update();
    assert!(hud(&mut app).contains("-5.0"));
    app.world_mut().write_message(DoubleTapGesture);
    app.update();
    assert_eq!(hud(&mut app), "DoubleTapGesture");
}

#[test]
fn mouse_grab() {
    let (mut app, window) = devices("mouse_grab");
    let other = app.world_mut().spawn(Window::default()).id();
    for (code, logical, mode) in [
        (KeyCode::Space, Key::Space, CursorGrabMode::Locked),
        (KeyCode::Escape, Key::Escape, CursorGrabMode::None),
    ] {
        app.world_mut().write_message(key(window, code, logical, Pressed));
        app.update();
        let cursor = app.world().get::<CursorOptions>(window).unwrap();
        assert_eq!(cursor.grab_mode, mode);
        assert_eq!(cursor.visible, mode == CursorGrabMode::None);
        assert!(app.world().get::<CursorOptions>(other).unwrap().visible);
    }
}

fn contact(window: Entity, id: u64, phase: TouchPhase, x: f32) -> TouchInput {
    TouchInput { window, id, phase, position: Vec2::new(x, 30.), force: None }
}

#[test]
fn touch_input() {
    let (mut app, window) = devices("touch");
    for (id, x) in [(21, 10.), (42, 20.)] {
        app.world_mut().write_message(contact(window, id, TouchPhase::Started, x));
    }
    app.update();
    let mut lines = hud(&mut app).lines();
    assert_eq!(lines.next(), Some("Touches: 2"));
    // Bevy does not guarantee an iteration order for active touches.
    let mut contacts = lines.collect::<Vec<_>>();
    contacts.sort_unstable();
    assert_eq!(contacts, ["#21: [10.0, 30.0]", "#42: [20.0, 30.0]"]);
    app.world_mut().write_message(contact(window, 21, TouchPhase::Ended, 10.));
    app.world_mut().write_message(contact(window, 42, TouchPhase::Moved, 85.));
    app.update();
    assert_eq!(
        hud(&mut app),
        "Touches: 1\n#42: [85.0, 30.0]\nReleased #21: [10.0, 30.0]"
    );
    app.world_mut().write_message(contact(window, 42, TouchPhase::Canceled, 85.));
    app.update();
    assert_eq!(hud(&mut app), "Touches: 0\nReleased #21: [10.0, 30.0]");
}

#[test]
fn touch_input_events() {
    let (mut app, window) = devices("touch_events");
    for (phase, x) in [(TouchPhase::Started, 10.), (TouchPhase::Moved, 40.), (TouchPhase::Ended, 55.)] {
        app.world_mut().write_message(contact(window, 7, phase, x));
        app.update();
        let text = hud(&mut app);
        assert!(text.contains("id: 7") && text.contains(&format!("{phase:?}")) && text.contains(&format!("{x:.1}")), "{text}");
    }
}

fn connect(app: &mut App) -> Entity {
    let pad = app.world_mut().spawn_empty().id();
    let event = GamepadConnectionEvent::new(pad, GamepadConnection::Connected {
        name: "Test pad".into(), vendor_id: None, product_id: None,
    });
    app.world_mut().write_message(event.clone());
    app.world_mut().write_message(RawGamepadEvent::Connection(event));
    app.update();
    assert!(app.world().get::<Gamepad>(pad).is_some());
    pad
}

fn button(pad: Entity, button: GamepadButton, value: f32) -> RawGamepadEvent {
    RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(pad, button, value))
}

#[test]
fn gamepad_input() {
    let (mut app, _) = devices("gamepad");
    let pad = connect(&mut app);
    app.world_mut().write_message(button(pad, GamepadButton::South, 1.));
    app.world_mut().write_message(button(pad, GamepadButton::RightTrigger2, 0.75));
    app.world_mut().write_message(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(
        pad, GamepadAxis::LeftStickX, -1.,
    )));
    app.update();
    let text = hud(&mut app);
    assert!(text.contains("just pressed South") && text.contains("LeftStickX -1.00") && text.contains("Right trigger 0.75"), "{text}");
    app.update();
    let text = hud(&mut app);
    assert!(text.contains("South") && !text.contains("just pressed"), "{text}");
    app.world_mut().write_message(button(pad, GamepadButton::South, 0.));
    app.update();
    assert!(hud(&mut app).contains("just released South"));
    app.update();
    assert!(!hud(&mut app).contains("South"));
}

#[test]
fn gamepad_input_events() {
    let (mut app, _) = devices("gamepad_events");
    let pad = connect(&mut app);
    assert!(hud(&mut app).contains("Connected"));
    app.world_mut().write_message(button(pad, GamepadButton::East, 1.));
    app.update();
    assert!(hud(&mut app).contains("East"));
    app.world_mut().write_message(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(
        pad, GamepadAxis::RightStickY, 0.8,
    )));
    app.update();
    assert!(hud(&mut app).contains("RightStickY"));
    let event = GamepadConnectionEvent::new(pad, GamepadConnection::Disconnected);
    app.world_mut().write_message(event.clone());
    app.world_mut().write_message(RawGamepadEvent::Connection(event));
    app.update();
    assert!(app.world().get::<Gamepad>(pad).is_none());
    assert!(hud(&mut app).contains("Disconnected"));
}

#[test]
fn gamepad_rumble() {
    let (mut app, _) = devices("gamepad_rumble");
    let pad = connect(&mut app);
    let _idle_pad = connect(&mut app);
    let requests = |app: &mut App| {
        app.world_mut().resource_mut::<Messages<GamepadRumbleRequest>>().drain().collect::<Vec<_>>()
    };
    app.world_mut().write_message(button(pad, GamepadButton::East, 1.));
    app.update();
    assert!(matches!(requests(&mut app).as_slice(),
        [GamepadRumbleRequest::Add { gamepad, duration, intensity }]
        if *gamepad == pad && *duration == Duration::from_secs(5)
        && intensity.strong_motor == 1. && intensity.weak_motor == 1.
    ));
    app.update();
    assert!(requests(&mut app).is_empty());
    app.world_mut().write_message(button(pad, GamepadButton::West, 1.));
    app.update();
    assert!(matches!(requests(&mut app).as_slice(),
        [GamepadRumbleRequest::Add { gamepad, duration, intensity }]
        if *gamepad == pad && *duration == Duration::from_secs(5)
        && intensity.strong_motor == 0.5 && intensity.weak_motor == 0.25
    ));
    app.world_mut().write_message(button(pad, GamepadButton::Start, 1.));
    app.update();
    assert!(matches!(requests(&mut app).as_slice(),
        [GamepadRumbleRequest::Stop { gamepad }] if *gamepad == pad
    ));
}
