use super::*;
use bevy::input::{
    gamepad::{RawGamepadButtonChangedEvent, RawGamepadEvent},
    touch::TouchPhase,
    ButtonState, InputPlugin,
};
use serde_json::json;

fn app(modes: &[&str]) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((InputPlugin, super::super::plugin));
    app.world_mut().spawn(HudRoot);
    let window = app
        .world_mut()
        .spawn((Window::default(), PrimaryWindow))
        .id();
    for mode in modes {
        app.world_mut()
            .spawn(BevyControls::from_data(&json!({"input": mode})).unwrap());
    }
    (app, window)
}

fn readout(app: &mut App) -> String {
    let world = app.world_mut();
    world
        .query_filtered::<&Text, With<Readout>>()
        .single(world)
        .map(|text| text.0.clone())
        .unwrap_or_default()
}

fn press(app: &mut App, window: Entity, key_code: KeyCode, logical_key: Key) {
    app.world_mut().write_message(KeyboardInput {
        window,
        key_code,
        logical_key,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
    });
    app.update();
}

#[test]
fn logical_characters_and_physical_keys_are_distinct_and_blocked_typing_is_discarded() {
    let (mut app, window) = app(&["keyboard", "characters"]);
    press(&mut app, window, KeyCode::KeyQ, Key::Character("é".into()));
    let text = readout(&mut app);
    assert!(text.contains("KeyQ") && text.contains('é'), "{text}");
    app.world_mut().resource_mut::<ControlsBlocked>().0 = true;
    press(&mut app, window, KeyCode::KeyS, Key::Character("ß".into()));
    assert!(readout(&mut app).is_empty());
    app.world_mut().resource_mut::<ControlsBlocked>().0 = false;
    app.update();
    let text = readout(&mut app);
    assert!(!text.contains('ß') && !text.contains("KeyS"), "{text}");
}

#[test]
fn space_locks_cursor_escape_and_removing_the_scene_release_it() {
    let (mut app, window) = app(&["mouse_grab"]);
    let cursor = |app: &App| {
        let options = app.world().get::<CursorOptions>(window).unwrap();
        (options.grab_mode, options.visible)
    };
    press(&mut app, window, KeyCode::Space, Key::Space);
    assert_eq!(cursor(&app), (CursorGrabMode::Locked, false));
    press(&mut app, window, KeyCode::Escape, Key::Escape);
    assert_eq!(cursor(&app), (CursorGrabMode::None, true));
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .release(KeyCode::Space);
    press(&mut app, window, KeyCode::Space, Key::Space);
    assert_eq!(cursor(&app), (CursorGrabMode::Locked, false));
    let world = app.world_mut();
    let id = world
        .query_filtered::<Entity, With<BevyControls>>()
        .single(world)
        .unwrap();
    world.despawn(id);
    app.update();
    assert_eq!(cursor(&app), (CursorGrabMode::None, true));
    assert!(readout(&mut app).is_empty());
}

#[test]
fn mouse_and_touch_events_reach_hud_without_consuming_other_readers() {
    let (mut app, window) = app(&["mouse", "mouse_events", "touch", "touch_events"]);
    app.world_mut().write_message(MouseMotion {
        delta: Vec2::new(12., 6.),
    });
    app.update();
    let text = readout(&mut app);
    assert!(
        text.contains("MouseMotion") && text.contains("12.0"),
        "{text}"
    );
    assert_eq!(app.world().resource::<Messages<MouseMotion>>().len(), 1);
    app.world_mut().write_message(TouchInput {
        window,
        phase: TouchPhase::Started,
        position: Vec2::new(47., 22.),
        force: None,
        id: 3,
    });
    app.update();
    let text = readout(&mut app);
    assert!(
        text.contains("Touches: 1") && text.contains("Started") && text.contains("#3"),
        "{text}"
    );
}

#[test]
fn rumble_targets_only_the_pressed_pad_and_stops_on_start_or_blocking() {
    let (mut app, _) = app(&["gamepad", "gamepad_events", "gamepad_rumble"]);
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    app.world_mut().spawn(Gamepad::default());
    let push = |app: &mut App, button| {
        app.world_mut()
            .write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(
                pad, button, 1.0,
            )));
        app.update();
    };
    let requests = |app: &mut App| {
        app.world_mut()
            .resource_mut::<Messages<GamepadRumbleRequest>>()
            .drain()
            .collect::<Vec<_>>()
    };
    push(&mut app, GamepadButton::South);
    assert!(
        matches!(requests(&mut app).as_slice(), [GamepadRumbleRequest::Add { gamepad, intensity, duration }]
        if *gamepad == pad && *duration == Duration::from_millis(500)
            && intensity.strong_motor == 0.0 && intensity.weak_motor == 0.25)
    );
    assert!(readout(&mut app).contains("South"));
    app.update();
    assert!(requests(&mut app).is_empty());
    push(&mut app, GamepadButton::Start);
    assert!(
        matches!(requests(&mut app).as_slice(), [GamepadRumbleRequest::Stop { gamepad }] if *gamepad == pad)
    );
    push(&mut app, GamepadButton::North);
    assert!(
        matches!(requests(&mut app).as_slice(), [GamepadRumbleRequest::Add { intensity, duration, .. }]
            if *duration == Duration::from_secs(5) && intensity.strong_motor == 0.1 && intensity.weak_motor == 0.0)
    );
    app.world_mut().resource_mut::<ControlsBlocked>().0 = true;
    app.update();
    assert!(
        matches!(requests(&mut app).as_slice(), [GamepadRumbleRequest::Stop { gamepad }] if *gamepad == pad)
    );
}
