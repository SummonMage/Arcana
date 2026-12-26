//! Headless port of Bevy's examples/mobile/src/lib.rs (MIT OR Apache-2.0).
//! The systems are private and its entry point starts winit. No native startup,
//! iOS main.rs, OS gesture recognition, or rendering is exercised here.
#![cfg(target_os = "linux")]

use arcana_runtime::HeadlessPlugin;
use bevy::{
    audio::{AudioPlugin, PlaybackMode},
    camera::{CameraPlugin, RenderTargetInfo},
    color::palettes::basic::{BLUE, GRAY, WHITE},
    image::TextureAtlasPlugin,
    input::{gestures::RotationGesture, touch::TouchPhase, InputPlugin},
    input_focus::{InputDispatchPlugin, InputFocusPlugin},
    mesh::MeshPlugin,
    picking::{hover::Hovered, DefaultPickingPlugins},
    platform::collections::HashSet,
    prelude::*,
    text::TextPlugin,
    ui::{Pressed, UiGlobalTransform, UiPlugin},
    ui_widgets::{Button, UiWidgetsPlugins},
    window::{AppLifecycle, PrimaryWindow, WindowEvent, WindowPlugin},
};
use std::{env, fs, io::Write, process::Command, time::Duration};

const SIZE: UVec2 = UVec2::new(400, 800);

fn setup_scene(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut tones: ResMut<Assets<Pitch>>,
) {
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(5.0, 5.0))),
        MeshMaterial3d(materials.add(Color::srgb(0.1, 0.2, 0.1))),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::default())),
        MeshMaterial3d(materials.add(Color::srgb(0.5, 0.4, 0.3))),
        Transform::from_xyz(0.0, 0.5, 0.0),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(0.5).mesh().ico(4).unwrap())),
        MeshMaterial3d(materials.add(Color::srgb(0.1, 0.4, 0.8))),
        Transform::from_xyz(1.5, 1.5, 1.5),
    ));
    commands.spawn((
        PointLight {
            intensity: 1_000_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(4.0, 8.0, 4.0),
    ));
    // Supply viewport information normally computed by the renderer.
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: SIZE,
        scale_factor: 1.0,
    });
    commands.spawn((
        Camera3d::default(),
        camera,
        Transform::from_xyz(-2.0, 2.5, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands
        .spawn((
            Button,
            Hovered::default(),
            Node {
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                position_type: PositionType::Absolute,
                left: px(50),
                right: px(50),
                bottom: px(50),
                ..default()
            },
        ))
        .with_child((
            Text::new("Test Button"),
            TextFont {
                font_size: FontSize::Px(30.0),
                ..default()
            },
            TextColor::BLACK,
            TextLayout::justify(Justify::Center),
        ));
    // Use a calibration tone instead of the example's external music asset.
    commands.spawn((
        AudioPlayer(tones.add(Pitch::new(997.0, Duration::from_secs(1)))),
        PlaybackSettings::LOOP,
    ));
}

fn touch_camera(
    window: Single<&Window>,
    mut touches: MessageReader<TouchInput>,
    mut camera: Single<&mut Transform, With<Camera3d>>,
    mut last_position: Local<Option<Vec2>>,
    mut rotations: MessageReader<RotationGesture>,
) {
    for touch in touches.read() {
        if touch.phase == TouchPhase::Started {
            *last_position = None;
        }
        if let Some(last) = *last_position {
            let delta = (touch.position - last) / window.size() * 5.0;
            **camera = Transform::from_translation(
                camera.translation + Vec3::new(delta.x, 0.0, delta.y),
            )
            .looking_at(Vec3::ZERO, Vec3::Y);
        }
        *last_position = Some(touch.position);
    }
    for rotation in rotations.read() {
        let forward = camera.forward();
        camera.rotate_axis(forward, rotation.0 / 10.0);
    }
}

fn button_handler(
    mut buttons: Query<
        (
            Entity,
            Option<Ref<Pressed>>,
            Ref<Hovered>,
            &mut BackgroundColor,
        ),
        With<Button>,
    >,
    mut removed: RemovedComponents<Pressed>,
) {
    let released: HashSet<_> = removed.read().collect();
    for (entity, pressed, hovered, mut color) in &mut buttons {
        if hovered.is_changed()
            || pressed.as_ref().is_some_and(Ref::is_changed)
            || released.contains(&entity)
        {
            *color = match (pressed.is_some(), hovered.get()) {
                (true, _) => BLUE.into(),
                (_, true) => GRAY.into(),
                _ => WHITE.into(),
            };
        }
    }
}

fn handle_lifetime(mut events: MessageReader<AppLifecycle>, sink: Single<&AudioSink>) {
    for event in events.read() {
        match event {
            AppLifecycle::Idle | AppLifecycle::WillSuspend | AppLifecycle::WillResume => {}
            AppLifecycle::Suspended => sink.pause(),
            AppLifecycle::Running => sink.play(),
        }
    }
}

#[test]
fn bevy_mobile_example() {
    // ALSA configuration is process-global. Only start Bevy audio in a child
    // with a private null device, never the user's sound server.
    if env::var_os("ARCANA_MOBILE_CHILD").is_none() {
        let path = env::temp_dir().join(format!("arcana-mobile-{}.conf", std::process::id()));
        fs::File::create_new(&path)
            .unwrap()
            .write_all(b"pcm.default { type null }\n")
            .unwrap();
        let result = Command::new(env::current_exe().unwrap())
            .args(["--exact", "bevy_mobile_example", "--nocapture"])
            .env("ARCANA_MOBILE_CHILD", "1")
            .env("ALSA_CONFIG_PATH", &path)
            .status();
        fs::remove_file(path).unwrap();
        assert!(result.unwrap().success());
        return;
    }

    let mut app = App::new();
    app.add_plugins((
        HeadlessPlugin::default(),
        WindowPlugin {
            primary_window: Some(Window {
                resolution: SIZE.into(),
                recognize_rotation_gesture: true,
                ..default()
            }),
            ..default()
        },
        TransformPlugin,
        AssetPlugin::default(),
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        TextPlugin,
        CameraPlugin,
        InputPlugin,
        InputFocusPlugin,
        InputDispatchPlugin,
        DefaultPickingPlugins,
        UiPlugin,
        UiWidgetsPlugins,
    ))
    .add_plugins(AudioPlugin::default())
    .init_asset::<StandardMaterial>()
    .add_systems(Startup, setup_scene)
    .add_systems(
        Update,
        (
            touch_camera,
            button_handler,
            handle_lifetime.run_if(any_with_component::<AudioSink>),
        ),
    )
    .finish();
    app.cleanup();
    app.update();
    app.update();
    let world = app.world_mut();
    assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 3);
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    let camera = world
        .query_filtered::<Entity, With<Camera3d>>()
        .single(world)
        .unwrap();
    let button = world
        .query_filtered::<Entity, With<Button>>()
        .single(world)
        .unwrap();
    let player = world
        .query_filtered::<Entity, With<AudioPlayer<Pitch>>>()
        .single(world)
        .unwrap();
    assert!(matches!(
        world.get::<PlaybackSettings>(player).unwrap().mode,
        PlaybackMode::Loop
    ));
    let center = world
        .get::<UiGlobalTransform>(button)
        .unwrap()
        .affine()
        .translation;
    assert!(center.y > SIZE.y as f32 / 2.0);
    let transform = |app: &App| *app.world().get::<Transform>(camera).unwrap();
    let color = |app: &App| app.world().get::<BackgroundColor>(button).unwrap().0;
    let touch = |app: &mut App, phase, position| {
        let input = TouchInput {
            phase,
            position,
            window,
            force: None,
            id: 1,
        };
        // Like winit, deliver both the ordered window event (for picking)
        // and its typed counterpart (for the camera).
        app.world_mut().write_message(WindowEvent::TouchInput(input));
        app.world_mut().write_message(input);
        app.update();
    };
    let start = Vec2::new(100.0, 300.0);
    let end = Vec2::new(180.0, 220.0);
    touch(&mut app, TouchPhase::Started, start);
    touch(&mut app, TouchPhase::Moved, end);
    let moved = transform(&app);
    assert_eq!(moved.translation, Vec3::new(-1.0, 2.5, 4.5));
    assert!(
        moved
            .forward()
            .abs_diff_eq(-moved.translation.normalize(), 1e-5)
    );
    touch(&mut app, TouchPhase::Ended, end);
    // iOS supplies this message; test only the system consuming it.
    app.world_mut().write_message(RotationGesture(2.5));
    app.update();
    let rolled = transform(&app);
    let expected = Quat::from_axis_angle(*moved.forward(), 0.25) * moved.rotation;
    assert!(rolled.rotation.abs_diff_eq(expected, 1e-5));

    // Drive picking through real touch messages, not synthetic Pressed states.
    assert_eq!(color(&app), Color::from(WHITE));
    touch(&mut app, TouchPhase::Started, center);
    assert_eq!(transform(&app), rolled);
    assert!(app.world().get::<Pressed>(button).is_some());
    assert_eq!(color(&app), Color::from(BLUE));
    touch(&mut app, TouchPhase::Ended, center);
    assert!(app.world().get::<Pressed>(button).is_none());
    // Bevy derives Hovered from the mouse only, so a touch release is white.
    assert!(!app.world().get::<Hovered>(button).unwrap().get());
    assert_eq!(color(&app), Color::from(WHITE));

    let paused = |app: &App| app.world().get::<AudioSink>(player).unwrap().is_paused();
    assert!(!paused(&app));
    for (event, expected) in [
        (AppLifecycle::WillSuspend, false),
        (AppLifecycle::Suspended, true),
        (AppLifecycle::Idle, true),
        (AppLifecycle::WillResume, true),
        (AppLifecycle::Running, false),
    ] {
        app.world_mut().write_message(event);
        app.update();
        assert_eq!(paused(&app), expected, "{event:?}");
    }
}
