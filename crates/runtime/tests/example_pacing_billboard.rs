//! Behavioral counterparts for window/framepace and 3d/billboard on Bevy 0.20.
#![cfg(all(feature = "sky", target_os = "linux"))]

use std::{
    env,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use arcana_project::{Component, EntityId, ParticleEmitter, Scene};
use arcana_runtime::materials::{ActiveSceneMaterials, LiveMaterialShaders, SceneMaterialPlugin};
use bevy::{
    app::PluginsState,
    camera::{RenderTarget, ScalingMode},
    core_pipeline::tonemapping::Tonemapping,
    prelude::*,
    render::{
        gpu_readback::{Readback, ReadbackComplete},
        pipelined_rendering::PipelinedRenderingPlugin,
        render_resource::{PollType, TextureFormat, TextureUsages},
        renderer::RenderDevice,
        settings::{Backends, WgpuSettings},
        RenderApp, RenderPlugin,
    },
    time::TimeUpdateStrategy,
    window::ExitCondition,
    winit::{UpdateMode, WinitPlugin, WinitSettings},
};

struct XServer(Child);

impl Drop for XServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires Xvfb and timeout"]
fn framepace() {
    const CHILD: &str = "ARCANA_PACING_TEST_DISPLAY";
    let Ok(display) = env::var(CHILD) else {
        // Isolate Winit's process-global event loop and never touch the user's display.
        let mut server = XServer(
            Command::new("Xvfb")
                .args(["-displayfd", "1", "-screen", "0", "320x240x24"])
                .args(["-nolisten", "tcp"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("start private Xvfb"),
        );
        let number = BufReader::new(server.0.stdout.take().unwrap())
            .lines()
            .next()
            .expect("Xvfb display number")
            .unwrap();
        let display = format!(":{}", number.parse::<u32>().unwrap());
        let output = Command::new("timeout")
            .arg("20")
            .arg(env::current_exe().unwrap())
            .args(["--exact", "framepace", "--ignored", "--nocapture"])
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env("DISPLAY", &display)
            .env(CHILD, display)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stdout);
        print!("{log}");
        assert!(
            output.status.success() && log.contains("1 passed"),
            "pacing subprocess: {output:?}"
        );
        return;
    };
    assert_eq!(env::var("DISPLAY").unwrap(), display);

    // The pinned release predates FramepacePlugin. Measure the actual Winit runner,
    // not simulated Time deltas or the requested interval. Omit rendering so that
    // swapchain vsync cannot cap the continuous phases.
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::input::InputPlugin,
        WindowPlugin::default(),
        bevy::a11y::AccessibilityPlugin,
        AssetPlugin::default(),
        ImagePlugin::default(),
        WinitPlugin {
            run_on_any_thread: true,
            ..default()
        },
    ))
    .insert_resource(WinitSettings::continuous())
    .add_systems(Update, measure_cadence);
    assert_eq!(app.run(), AppExit::Success);
}

fn measure_cadence(
    mut settings: ResMut<WinitSettings>,
    mut samples: Local<Vec<Instant>>,
    mut medians: Local<Vec<Duration>>,
    mut exit: MessageWriter<AppExit>,
) {
    samples.push(Instant::now());
    if samples.len() < 20 {
        return;
    }
    // Ignore startup redraws and any pending wake from the previous mode.
    let mut intervals: Vec<_> = samples[4..].windows(2).map(|w| w[1] - w[0]).collect();
    let target = if medians.len() == 1 {
        "30 fps (33.33 ms)"
    } else {
        "unlimited"
    };
    println!("target {target}, measured frame intervals: {intervals:.2?}");
    intervals.sort_unstable();
    medians.push(intervals[intervals.len() / 2]);
    samples.clear();
    match medians.len() {
        1 => {
            let mode = UpdateMode::Reactive {
                wait: Duration::from_secs_f64(1.0 / 30.0),
                react_to_device_events: false,
                react_to_user_events: false,
                react_to_window_events: false,
            };
            *settings = WinitSettings {
                focused_mode: mode,
                unfocused_mode: mode,
            };
        }
        2 => *settings = WinitSettings::continuous(),
        _ => {
            let paced = medians[1];
            assert!(
                (Duration::from_millis(29)..Duration::from_millis(50)).contains(&paced)
                    && medians[0] < paced / 2
                    && medians[2] < paced / 2,
                "median frame intervals (off, 30 fps, off): {medians:?}"
            );
            exit.write(AppExit::Success);
        }
    }
}

#[derive(Resource, Default)]
struct Pixels(Vec<u8>);

#[test]
#[ignore = "requires a Vulkan software adapter"]
fn billboard() {
    let scene = Scene {
        name: "Billboard".into(),
        entities: vec![arcana_project::Entity {
            id: EntityId("particle".into()),
            prefab: None,
            components: vec![Component {
                kind: ParticleEmitter::KIND.into(),
                data: serde_json::json!({"rate": 1., "lifetime": 1., "size": 1., "speed": 0.}),
            }],
        }],
    };
    let active = ActiveSceneMaterials::from_scene(&scene);
    let id = active.ids().next().unwrap().clone();
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                render_creation: WgpuSettings {
                    backends: Some(Backends::VULKAN),
                    force_fallback_adapter: std::env::var_os("ARCANA_TEST_HARDWARE").is_none(),
                    ..default()
                }
                .into(),
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<WinitPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<PipelinedRenderingPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>(),
    )
    .add_plugins(SceneMaterialPlugin)
    .insert_resource(active)
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
    .insert_resource(ClearColor(Color::BLACK))
    .init_resource::<Pixels>();
    while app.plugins_state() == PluginsState::Adding {
        std::thread::yield_now();
    }
    app.finish();
    app.cleanup();

    const SIZE: u32 = 64;
    let mut image = Image::new_target_texture(SIZE, SIZE, TextureFormat::Bgra8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    app.world_mut()
        .spawn(Readback::texture(target.clone()))
        .observe(|event: On<ReadbackComplete>, mut pixels: ResMut<Pixels>| {
            pixels.0.clone_from(&event.data);
        });
    let camera = app
        .world_mut()
        .spawn((
            Camera3d::default(),
            RenderTarget::Image(target.into()),
            Tonemapping::None,
            Msaa::Off,
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::FixedVertical {
                    viewport_height: 2.,
                },
                ..OrthographicProjection::default_3d()
            }),
            Transform::from_xyz(0., 0., 3.),
        ))
        .id();
    app.update();

    // Color the four quadrants independently. The real Arcana particle vertex
    // shader still supplies both the world-space quad and its UV coordinates.
    let (tx, rx) = mpsc::channel();
    app.world().resource::<LiveMaterialShaders>().submit(
        id,
        Some(
            "fn shade_material(uv: vec2<f32>, world: vec3<f32>, camera: vec3<f32>,
                time: f32, age: f32, seed: f32) -> vec4<f32> {
                return vec4(step(0.5, uv.x), step(0.5, uv.y), 1.0, 1.0);
            }"
            .into(),
        ),
        tx,
    );
    app.update();
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    // A unique clear color per camera pose catches stale GPU readbacks.
    for (eye, up, background) in [
        (Vec3::Z, Vec3::Y, [0, 0, 0]),
        (Vec3::X, Vec3::Y, [0, 255, 0]),
        (Vec3::Y, Vec3::X, [0, 0, 255]),
    ] {
        app.world_mut().resource_mut::<ClearColor>().0 =
            Color::srgb_u8(background[2], background[1], background[0]);
        *app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::from_translation(eye * 3.).looking_at(Vec3::ZERO, up);
        for _ in 0..6 {
            app.update();
            app.sub_app(RenderApp)
                .world()
                .resource::<RenderDevice>()
                .poll(PollType::wait_indefinitely())
                .unwrap();
        }
        let frame = &app.world().resource::<Pixels>().0;
        assert_eq!(frame.len(), (SIZE * SIZE * 4) as usize);
        for (x, y, bgr) in [
            (26, 26, [255, 255, 0]),
            (38, 26, [255, 255, 255]),
            (26, 38, [255, 0, 0]),
            (38, 38, [255, 0, 255]),
            (10, 32, background),
        ] {
            let offset = (y * SIZE + x) as usize * 4;
            assert_eq!(&frame[offset..offset + 3], &bgr, "{eye:?} at ({x}, {y})");
        }
    }
}
