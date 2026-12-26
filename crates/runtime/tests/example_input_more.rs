//! Headless input examples: inject Bevy messages, then inspect ECS state, not hardware.
#![cfg(feature = "sky")]

use arcana_project::{Component as SceneComponent, Entity as SceneEntity, EntityId, Scene};
use arcana_runtime::bevy_sprite;
use bevy::{
    camera::RenderTargetInfo,
    input::{
        ButtonState, InputPlugin,
        gamepad::{
            GamepadAxisChangedEvent, GamepadButtonChangedEvent, GamepadConnection,
            GamepadConnectionEvent, RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent,
            RawGamepadEvent,
        },
        keyboard::{Key, KeyboardInput},
        mouse::MouseButtonInput,
    },
    input_focus::{FocusCause, InputDispatchPlugin, InputFocus, InputFocusPlugin},
    math::CompassOctant,
    prelude::*,
    text::TextIterScratch,
    ui_widgets::{Activate, Button as WidgetButton, ButtonPlugin},
    window::PrimaryWindow,
};
use serde_json::json;
use std::time::Duration;

fn app_window() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins(InputPlugin).init_resource::<Time>();
    let window = app
        .world_mut()
        .spawn((Window::default(), PrimaryWindow))
        .id();
    (app, window)
}

fn frame(app: &mut App, millis: u64) {
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(millis));
    app.update();
}

fn key(app: &mut App, window: Entity, key_code: KeyCode, state: ButtonState) {
    let logical_key = match key_code {
        KeyCode::ArrowLeft => Key::ArrowLeft,
        KeyCode::ArrowRight => Key::ArrowRight,
        KeyCode::ArrowUp => Key::ArrowUp,
        KeyCode::Space => Key::Space,
        KeyCode::KeyA => Key::Character("a".into()),
        KeyCode::KeyD => Key::Character("d".into()),
        KeyCode::KeyS => Key::Character("s".into()),
        _ => unreachable!(),
    };
    app.world_mut().write_message(KeyboardInput {
        key_code,
        logical_key,
        state,
        text: None,
        repeat: false,
        window,
    });
}

// Exercise Arcana's actual screen-space sprite adapter with a logical 800x600 viewport.
fn sprite(spec: serde_json::Value) -> (App, Entity, Entity) {
    let (mut app, window) = app_window();
    app.init_resource::<UiScale>()
        .add_plugins(bevy_sprite::plugin);
    let world = app.world_mut();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(800, 600),
        ..default()
    });
    let camera = world.spawn((Camera2d, camera)).id();
    let mut scene = Scene::default();
    scene.entities.push(SceneEntity {
        id: EntityId("ship".into()),
        prefab: None,
        components: vec![SceneComponent {
            kind: "BevySprite".into(),
            data: spec,
        }],
    });
    let root = bevy_sprite::spawn(&mut world.commands(), camera, &scene).unwrap();
    world.flush();
    let child = world.get::<Children>(root).unwrap()[0];
    (app, window, child)
}

#[test]
fn move_sprite() {
    let (mut app, _, ship) = sprite(json!({
        "size": [32, 32], "velocity": [150, 0], "x_range": [-200, 200]
    }));
    // Crossing either boundary preserves overshoot and reverses the *next* step.
    for (ms, x) in [
        (1000, 150),
        (400, 210),
        (200, 180),
        (2600, -210),
        (100, -195),
    ] {
        frame(&mut app, ms);
        assert_eq!(
            app.world().get::<UiTransform>(ship).unwrap().translation,
            Val2::px(x - 16, -16)
        );
    }
}

#[test]
fn rotate_to_cursor() {
    // Bevy's ship faces +Y; the adapter uses clockwise angles with +X as zero.
    let (mut app, window, ship) = sprite(json!({"cursor":"rotate","rotation":90}));
    for (cursor, forward) in [
        (Some(Vec2::new(400., 100.)), Vec2::NEG_Y),
        (Some(Vec2::new(600., 300.)), Vec2::X),
        (Some(Vec2::new(300., 400.)), Vec2::new(-1., 1.).normalize()),
        (None, Vec2::new(-1., 1.).normalize()),
    ] {
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(cursor);
        app.update();
        let rotation = app.world().get::<UiTransform>(ship).unwrap().rotation;
        assert!((rotation * Vec2::NEG_Y).abs_diff_eq(forward, 1e-5));
    }
}

#[test]
fn rotation() {
    use ButtonState::{Pressed, Released};
    let (mut app, window) = app_window();
    let ship = app.world_mut().spawn(Transform::default()).id();
    // examples/2d/rotation.rs: turn before moving, then clamp to the 1200x640 level.
    app.add_systems(
        Update,
        |keys: Res<ButtonInput<KeyCode>>, time: Res<Time>, mut ship: Single<&mut Transform>| {
            let turn =
                keys.pressed(KeyCode::ArrowLeft) as i32 - keys.pressed(KeyCode::ArrowRight) as i32;
            ship.rotate_z(turn as f32 * 360f32.to_radians() * time.delta_secs());
            if keys.pressed(KeyCode::ArrowUp) {
                let forward = ship.rotation * Vec3::Y;
                ship.translation += forward * 500. * time.delta_secs();
            }
            let extents = Vec3::new(600., 320., 0.);
            ship.translation = ship.translation.clamp(-extents, extents);
        },
    );
    let position = |app: &App| app.world().get::<Transform>(ship).unwrap().translation;
    key(&mut app, window, KeyCode::ArrowUp, Pressed);
    key(&mut app, window, KeyCode::ArrowLeft, Pressed);
    frame(&mut app, 250);
    assert!(position(&app).abs_diff_eq(Vec3::new(-125., 0., 0.), 1e-4));
    key(&mut app, window, KeyCode::ArrowLeft, Released);
    frame(&mut app, 1000);
    assert!(position(&app).abs_diff_eq(Vec3::new(-600., 0., 0.), 1e-4));
    key(&mut app, window, KeyCode::ArrowRight, Pressed);
    frame(&mut app, 250);
    key(&mut app, window, KeyCode::ArrowRight, Released);
    frame(&mut app, 500);
    assert!(position(&app).abs_diff_eq(Vec3::new(-600., 320., 0.), 1e-4));
}

#[test]
fn window_drag_move() {
    use ButtonState::{Pressed, Released};
    use CompassOctant::*;
    let (mut app, window) = app_window();
    // The example starts in Move mode, with North selected for Resize.
    app.add_systems(
        Update,
        |keys: Res<ButtonInput<KeyCode>>,
         buttons: Res<ButtonInput<MouseButton>>,
         mut mode: Local<usize>,
         mut direction: Local<usize>,
         mut window: Single<&mut Window>| {
            let dirs = [
                North, NorthEast, East, SouthEast, South, SouthWest, West, NorthWest,
            ];
            if keys.just_pressed(KeyCode::KeyA) {
                *mode = (*mode + 1) % 3;
            }
            if keys.just_pressed(KeyCode::KeyS) {
                *direction = direction.checked_sub(1).unwrap_or(dirs.len() - 1);
            }
            if keys.just_pressed(KeyCode::KeyD) {
                *direction = (*direction + 1) % dirs.len();
            }
            if buttons.just_pressed(MouseButton::Left) {
                match *mode {
                    0 => window.start_drag_move(),
                    1 => window.start_drag_resize(dirs[*direction]),
                    _ => {}
                }
            }
        },
    );
    // Consume the requests where a window backend normally would.
    let click = |app: &mut App, state| {
        app.world_mut().write_message(MouseButtonInput {
            window,
            button: MouseButton::Left,
            state,
        });
        app.update();
        let mut w = app.world_mut().get_mut::<Window>(window).unwrap();
        (
            w.internal.take_move_request(),
            w.internal.take_resize_request(),
        )
    };
    assert_eq!(click(&mut app, Pressed), (true, None));
    key(&mut app, window, KeyCode::KeyA, Pressed);
    key(&mut app, window, KeyCode::KeyS, Pressed);
    assert_eq!(click(&mut app, Released), (false, None));
    key(&mut app, window, KeyCode::KeyA, Released);
    assert_eq!(click(&mut app, Pressed), (false, Some(NorthWest)));
    key(&mut app, window, KeyCode::KeyD, Pressed);
    assert_eq!(click(&mut app, Released), (false, None));
    assert_eq!(click(&mut app, Pressed), (false, Some(North)));
    key(&mut app, window, KeyCode::KeyA, Pressed);
    assert_eq!(click(&mut app, Released), (false, None));
    assert_eq!(click(&mut app, Pressed), (false, None));
}

#[test]
fn cooldown() {
    use ButtonState::{Pressed, Released};
    let (mut app, window) = app_window();
    app.add_plugins((InputFocusPlugin, InputDispatchPlugin, ButtonPlugin));
    // The apple in examples/usage/cooldown.rs takes two seconds to recharge.
    #[derive(Component)]
    struct Cooldown(Timer);
    #[derive(Component)]
    struct ActiveCooldown;
    let status = app.world_mut().spawn(Text::new("*Click some food to eat it*")).id();
    let overlay = app.world_mut().spawn(Node::default()).id();
    let button = app
        .world_mut()
        .spawn((
            WidgetButton,
            Name::new("an apple"),
            Cooldown(Timer::from_seconds(2., TimerMode::Once)),
        ))
        .add_child(overlay)
        .observe(
            |activate: On<Activate>,
             mut commands: Commands,
             mut foods: Query<(&Name, &mut Cooldown, Has<ActiveCooldown>)>,
             mut status: Single<&mut Text>| {
                let (name, mut cooldown, active) = foods.get_mut(activate.entity).unwrap();
                if active {
                    let seconds = cooldown.0.remaining_secs().ceil();
                    status.0 = format!("You can eat {name} again in {seconds} seconds.");
                } else {
                    cooldown.0.reset();
                    commands.entity(activate.entity).insert(ActiveCooldown);
                    status.0 = format!("You ate {name}");
                }
            },
        )
        .id();
    app.add_systems(
        Update,
        |mut commands: Commands,
         time: Res<Time>,
         mut timers: Query<(Entity, &mut Cooldown, &Children), With<ActiveCooldown>>,
         mut nodes: Query<&mut Node>| {
            for (entity, mut cooldown, children) in &mut timers {
                cooldown.0.tick(time.delta());
                nodes.get_mut(children[0]).unwrap().height =
                    percent(100. * cooldown.0.fraction_remaining());
                if cooldown.0.is_finished() {
                    commands.entity(entity).remove::<ActiveCooldown>();
                }
            }
        },
    );
    app.update();
    app.world_mut()
        .resource_mut::<InputFocus>()
        .set(button, FocusCause::Navigated);
    let height = |app: &App| app.world().get::<Node>(overlay).unwrap().height;
    key(&mut app, window, KeyCode::Space, Pressed);
    frame(&mut app, 0);
    assert_eq!(height(&app), percent(100));
    assert_eq!(app.world().get::<Text>(status).unwrap().0, "You ate an apple");
    assert!(app.world().get::<ActiveCooldown>(button).is_some());
    key(&mut app, window, KeyCode::Space, Released);
    frame(&mut app, 1000);
    assert_eq!(height(&app), percent(50));
    // The button stays interactive so a second activation can report the time left.
    key(&mut app, window, KeyCode::Space, Pressed);
    frame(&mut app, 1000);
    assert_eq!(
        app.world().get::<Text>(status).unwrap().0,
        "You can eat an apple again in 1 seconds."
    );
    assert_eq!(height(&app), percent(0));
    assert!(app.world().get::<ActiveCooldown>(button).is_none());
    key(&mut app, window, KeyCode::Space, Released);
    frame(&mut app, 0);
    key(&mut app, window, KeyCode::Space, Pressed);
    frame(&mut app, 0);
    assert_eq!(height(&app), percent(100));
    assert_eq!(app.world().get::<Text>(status).unwrap().0, "You ate an apple");
}

#[test]
fn gamepad_indicators_follow_raw_input_and_reset_on_disconnect() {
    let (mut app, _, stick) = sprite(json!({
        "gamepad":"left_stick", "position":[-150,135], "size":[12,12]
    }));
    let pad = app.world_mut().spawn_empty().id();
    let connect = |app: &mut App, state| {
        app.world_mut().write_message(GamepadConnectionEvent::new(pad, state));
        app.update();
    };
    connect(&mut app, GamepadConnection::Connected {
        name: "test".into(), vendor_id: None, product_id: None,
    });
    let position = |app: &App| app.world().get::<UiTransform>(stick).unwrap().translation;
    let origin = position(&app);
    assert_eq!(origin, Val2::px(-156., 129.));
    for axis in [GamepadAxis::LeftStickX, GamepadAxis::LeftStickY] {
        app.world_mut().write_message(RawGamepadEvent::Axis(
            RawGamepadAxisChangedEvent::new(pad, axis, 1.),
        ));
    }
    app.update();
    assert_eq!(position(&app), Val2::px(-56., 29.));
    connect(&mut app, GamepadConnection::Disconnected);
    assert_eq!(position(&app), origin);

    for (input, button) in [
        ("south", GamepadButton::South),
        ("left_trigger2", GamepadButton::LeftTrigger2),
    ] {
        let (mut app, _, lamp) = sprite(json!({"gamepad":input,"color":[0.3,0.3,0.3,1]}));
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        let fill = |app: &App| app.world().get::<BackgroundColor>(lamp).unwrap().0.to_srgba();
        let rest = fill(&app);
        for value in [1., 0.] {
            app.world_mut().write_message(RawGamepadEvent::Button(
                RawGamepadButtonChangedEvent::new(pad, button, value),
            ));
            app.update();
            let expected = if value == 1. { Srgba::rgb(0.5, 0., 0.5) } else { rest };
            assert_eq!(fill(&app), expected);
        }
    }
}

#[test]
fn gamepad_viewer() {
    // Drive one stick, its labels and a trigger through the raw gamepad pipeline.
    #[derive(Component)]
    struct Trigger;
    let (mut app, _) = app_window();
    app.init_resource::<TextIterScratch>();
    let pad = app.world_mut().spawn_empty().id();
    let mut materials = Assets::<ColorMaterial>::default();
    let normal = materials.add(Color::srgb(0.3, 0.3, 0.3));
    let active = materials.add(Color::srgb(0.5, 0., 0.5));
    let world = app.world_mut();
    world.insert_resource(materials);
    let stick = world.spawn(Transform::default()).id();
    let axes = world
        .spawn((
            Text2d::default(),
            children![
                TextSpan::new("0.000"),
                TextSpan::new(", "),
                TextSpan::new("0.000")
            ],
        ))
        .id();
    let trigger = world.spawn(MeshMaterial2d(normal.clone())).id();
    let value = world.spawn((Trigger, Text2d::new("0.000"))).id();
    let connected = world.spawn(TextSpan::new("None")).id();
    world
        .spawn(Text::new("Connected Gamepads:\n"))
        .add_child(connected);
    let (off, on) = (normal.clone(), active.clone());
    app.add_systems(
        Update,
        (
            move |mut events: MessageReader<GamepadAxisChangedEvent>,
                  mut positions: Query<&mut Transform>,
                  mut writer: Text2dWriter| {
                let mut pos = positions.get_mut(stick).unwrap();
                for event in events.read() {
                    let axis = match event.axis {
                        GamepadAxis::LeftStickX => 0,
                        GamepadAxis::LeftStickY => 1,
                        _ => continue,
                    };
                    pos.translation[axis] = event.value * 100.;
                    *writer.text(axes, 1 + 2 * axis) = format!("{:.3}", event.value);
                }
            },
            |mut events: MessageReader<GamepadButtonChangedEvent>,
             mut label: Single<&mut Text2d, With<Trigger>>| {
                for event in events.read() {
                    if event.button == GamepadButton::LeftTrigger2 {
                        label.0 = format!("{:.3}", event.value);
                    }
                }
            },
            move |pads: Query<&Gamepad>,
                  mut material: Single<&mut MeshMaterial2d<ColorMaterial>>| {
                for pad in &pads {
                    if pad.just_pressed(GamepadButton::LeftTrigger2) {
                        material.0 = on.clone();
                    }
                    if pad.just_released(GamepadButton::LeftTrigger2) {
                        material.0 = off.clone();
                    }
                }
            },
            move |mut events: MessageReader<GamepadConnectionEvent>,
                  pads: Query<Entity, With<Gamepad>>,
                  mut labels: Query<&mut TextSpan>| {
                if events.read().count() != 0 {
                    labels.get_mut(connected).unwrap().0 = if pads.is_empty() {
                        "None".into()
                    } else {
                        pads.iter().map(|id| format!("- {id:?}\n")).collect()
                    };
                }
            },
        ),
    );
    let connect = |app: &mut App, connection| {
        app.world_mut()
            .write_message(GamepadConnectionEvent::new(pad, connection));
        app.update();
    };
    connect(
        &mut app,
        GamepadConnection::Connected {
            name: "Test controller".into(),
            vendor_id: None,
            product_id: None,
        },
    );
    let label = |app: &App, id| app.world().get::<TextSpan>(id).unwrap().0.clone();
    assert_eq!(label(&app, connected), format!("- {pad:?}\n"));
    for (axis, value) in [
        (GamepadAxis::LeftStickX, 1.),
        (GamepadAxis::LeftStickY, -1.),
        (GamepadAxis::RightStickX, -1.),
    ] {
        let event = RawGamepadAxisChangedEvent::new(pad, axis, value);
        app.world_mut().write_message(RawGamepadEvent::Axis(event));
    }
    let squeeze = |app: &mut App, value| {
        let event = RawGamepadButtonChangedEvent::new(pad, GamepadButton::LeftTrigger2, value);
        app.world_mut().write_message(RawGamepadEvent::Button(event));
        app.update();
    };
    squeeze(&mut app, 1.);
    assert_eq!(
        app.world().get::<Transform>(stick).unwrap().translation.xy(),
        Vec2::new(100., -100.)
    );
    let spans = app.world().get::<Children>(axes).unwrap();
    assert_eq!(label(&app, spans[0]), "1.000");
    assert_eq!(label(&app, spans[2]), "-1.000");
    let check_trigger = |app: &App, text: &str, material: &Handle<ColorMaterial>| {
        let mesh = app
            .world()
            .get::<MeshMaterial2d<ColorMaterial>>(trigger)
            .unwrap();
        assert_eq!(&mesh.0, material);
        assert_eq!(app.world().get::<Text2d>(value).unwrap().0, text);
    };
    check_trigger(&app, "1.000", &active);
    squeeze(&mut app, 0.);
    check_trigger(&app, "0.000", &normal);
    connect(&mut app, GamepadConnection::Disconnected);
    assert_eq!(label(&app, connected), "None");
}
