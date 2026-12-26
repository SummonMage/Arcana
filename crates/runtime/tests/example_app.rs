//! Application, plugin and clock criteria in checks/bevy-examples/cases.txt.
use arcana_runtime::HeadlessPlugin;
use bevy::{
    app::PluginGroupBuilder,
    prelude::*,
    tasks::AsyncComputeTaskPool,
    time::TimeUpdateStrategy,
    window::{PrimaryWindow, WindowCloseRequested, WindowPosition},
};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

fn headless_app() -> App {
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin {
        timestep: Duration::from_millis(100),
        ..default()
    });
    app
}

fn assert_no_window(app: &mut App) {
    let mut windows = app.world_mut().query::<&Window>();
    assert!(windows.iter(app.world()).next().is_none());
}

#[test]
fn empty() {
    let mut app = App::new();
    app.update();
    assert_no_window(&mut app);
    assert!(app.should_exit().is_none());
}

#[test]
fn headless() {
    use arcana_runtime::HeadlessTicker;
    #[derive(Resource, Default)]
    struct Counts(Vec<usize>);
    let mut app = headless_app();
    app.init_resource::<Counts>().add_systems(
        PostUpdate,
        |ticks: Res<HeadlessTicker>, mut history: ResMut<Counts>| {
            let elapsed = ticks.total - ticks.remaining;
            println!("tick {elapsed}");
            history.0.push(elapsed);
        },
    );
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(app.world().resource::<Counts>().0, [1, 2, 3, 4]);
    assert_no_window(&mut app);
}

#[test]
fn custom_loop() {
    use std::io::{BufRead, Cursor};
    use std::sync::mpsc;
    #[derive(Resource)]
    struct Line(String);
    let (send, recv) = mpsc::channel();
    let mut app = App::new();
    app.add_systems(Update, move |input: Res<Line>| {
        println!("{}", input.0);
        send.send(input.0.clone()).unwrap();
    });
    app.set_runner(|mut app| {
        app.finish();
        app.cleanup();
        for line in Cursor::new("first line\nsecond line\n").lines() {
            app.insert_resource(Line(line.unwrap()));
            app.update();
        }
        AppExit::Success
    });
    assert!(matches!(app.run(), AppExit::Success));
    assert_eq!(
        recv.try_iter().collect::<Vec<_>>(),
        ["first line", "second line"]
    );
}

#[test]
fn without_winit() {
    let mut app = headless_app();
    let entity = app.world_mut().spawn(Transform::default()).id();
    app.add_systems(Update, |mut transforms: Query<&mut Transform>| {
        for mut transform in &mut transforms {
            transform.translation.x += 1.;
        }
    });
    app.update();
    assert_eq!(
        app.world().get::<Transform>(entity).unwrap().translation,
        Vec3::X
    );
    assert_no_window(&mut app);
}

#[test]
fn transform_hierarchy() {
    for (depth, width) in [(128, 1), (3, 256)] {
        let mut app = headless_app();
        app.add_plugins(TransformPlugin);
        let root = app.world_mut().spawn(Transform::default()).id();
        let mut leaves = Vec::new();
        for _ in 0..width {
            let mut parent = root;
            for _ in 0..depth {
                parent = app
                    .world_mut()
                    .spawn((Transform::from_xyz(1., 0., 0.), ChildOf(parent)))
                    .id();
            }
            leaves.push(parent);
        }
        app.update();
        app.world_mut()
            .get_mut::<Transform>(root)
            .unwrap()
            .translation
            .y = 9.;
        let start = std::time::Instant::now();
        app.update();
        let elapsed = start.elapsed();
        let expected = Vec3::new(depth as f32, 9., 0.);
        for leaf in leaves {
            let transform = app.world().get::<GlobalTransform>(leaf).unwrap();
            assert_eq!(transform.translation(), expected);
        }
        println!("depth={depth} width={width}: {elapsed:?}, leaf={expected:?}");
    }
}

#[derive(Resource, Default)]
struct Lines(Vec<&'static str>);

#[test]
fn hello_world() {
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin {
        ticks: 1,
        ..default()
    })
    .init_resource::<Lines>()
    .add_systems(Startup, |mut lines: ResMut<Lines>| {
        let greeting = "Hello, World!";
        println!("{greeting}");
        lines.0.push(greeting);
    });
    app.update();
    assert_eq!(app.world().resource::<Lines>().0, ["Hello, World!"]);
    assert!(matches!(app.should_exit(), Some(AppExit::Success)));
    assert_no_window(&mut app);
}

struct Greeting(Duration);

impl Plugin for Greeting {
    fn build(&self, app: &mut App) {
        let mut timer = Timer::new(self.0, TimerMode::Repeating);
        app.init_resource::<Lines>().add_systems(
            Update,
            move |clock: Res<Time>, mut lines: ResMut<Lines>| {
                if timer.tick(clock.delta()).just_finished() {
                    println!("hello");
                    lines.0.push("hello");
                }
            },
        );
    }
}

#[test]
fn plugin() {
    let mut app = headless_app();
    app.add_plugins(Greeting(Duration::from_millis(300)));
    for expected in [0, 0, 1, 1, 1, 2, 2] {
        app.update();
        assert_eq!(app.world().resource::<Lines>().0.len(), expected);
    }
}

struct WorldGreeting;

impl Plugin for WorldGreeting {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, |mut lines: ResMut<Lines>| {
            println!("world");
            lines.0.push("world");
        });
    }
}

struct Greetings;

impl PluginGroup for Greetings {
    fn build(self) -> PluginGroupBuilder {
        PluginGroupBuilder::start::<Self>()
            .add(Greeting(Duration::from_millis(100)))
            .add(WorldGreeting)
    }
}

#[test]
fn plugin_group() {
    let mut app = headless_app();
    app.add_plugins(Greetings);
    app.update();
    assert_eq!(app.world().resource::<Lines>().0, ["hello", "world"]);
}

#[test]
fn time() {
    let mut app = headless_app();
    app.world_mut()
        .resource_mut::<Time<Virtual>>()
        .set_relative_speed(0.5);
    let start = app.world().resource::<Time<Real>>().elapsed();
    for (step, expected) in [
        (80, (80, 40, 0)),
        (140, (220, 110, 100)),
        (200, (420, 210, 200)),
    ] {
        let delta = Duration::from_millis(step);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(delta));
        app.update();
        let world = app.world();
        let real = (world.resource::<Time<Real>>().elapsed() - start).as_millis();
        let virtual_ms = world.resource::<Time<Virtual>>().elapsed().as_millis();
        let fixed = world.resource::<Time<Fixed>>().elapsed().as_millis();
        println!("real={real} virtual={virtual_ms} fixed={fixed} ms");
        assert_eq!((real, virtual_ms, fixed), expected);
    }
}

#[test]
fn timers() {
    let mut app = headless_app();
    let period = Duration::from_millis(200);
    let mut once = Timer::new(period, TimerMode::Once);
    let mut repeating = Timer::new(period, TimerMode::Repeating);
    app.init_resource::<Lines>().add_systems(
        Update,
        move |clock: Res<Time>, mut lines: ResMut<Lines>| {
            for (label, timer) in [("once", &mut once), ("repeat", &mut repeating)] {
                if timer.tick(clock.delta()).just_finished() {
                    println!("{label}");
                    lines.0.push(label);
                }
            }
        },
    );
    for _ in 0..7 {
        app.update();
    }
    assert_eq!(
        app.world().resource::<Lines>().0,
        ["once", "repeat", "repeat", "repeat"]
    );
}

// WindowPlugin manages real window entities and close requests without a native event loop.
fn window_app() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, WindowPlugin::default()));
    let primary = app
        .world_mut()
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world())
        .unwrap();
    (app, primary)
}

#[test]
fn drag_and_drop() {
    use bevy::window::FileDragAndDrop::{DroppedFile, HoveredFile};
    #[derive(Resource, Default)]
    struct Log(Vec<FileDragAndDrop>);

    let (mut app, window) = window_app();
    app.init_resource::<Log>().add_systems(
        Update,
        |mut files: MessageReader<FileDragAndDrop>, mut log: ResMut<Log>| {
            log.0.extend(files.read().cloned());
        },
    );
    let path_buf = std::path::PathBuf::from("models/blue cube.glb");
    let hover = HoveredFile {
        window,
        path_buf: path_buf.clone(),
    };
    let drop = DroppedFile { window, path_buf };
    app.world_mut().write_message(hover.clone());
    app.update();
    assert_eq!(app.world().resource::<Log>().0, [hover.clone()]);
    app.world_mut().write_message(drop.clone());
    app.update();
    app.update();
    assert_eq!(app.world().resource::<Log>().0, [hover, drop]);
}

#[test]
fn empty_defaults() {
    let (mut app, window) = window_app();
    app.update();
    let mut primary = app.world_mut().get_mut::<Window>(window).unwrap();
    assert_eq!(primary.title, Window::default().title);
    assert!(primary.resizable);
    primary.resolution.set(740., 520.);
    app.update();
    let primary = app.world().get::<Window>(window).unwrap();
    assert_eq!(primary.size(), Vec2::new(740., 520.));
    let mut scene = app
        .world_mut()
        .query_filtered::<Entity, Or<(With<Camera>, With<Mesh3d>, With<Sprite>)>>();
    assert!(scene.iter(app.world()).next().is_none());
    app.world_mut()
        .write_message(WindowCloseRequested { window });
    app.update();
    app.update();
    assert_no_window(&mut app);
    assert_eq!(app.should_exit(), Some(AppExit::Success));
}

#[test]
fn return_after_run() {
    use bevy::app::ScheduleRunnerPlugin;
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(Duration::ZERO)),
        WindowPlugin::default(),
    ))
    .add_systems(
        Startup,
        |primary: Single<Entity, With<PrimaryWindow>>,
         mut requests: MessageWriter<WindowCloseRequested>| {
            requests.write(WindowCloseRequested { window: *primary });
        },
    )
    .add_systems(Last, |mut frames: Local<u32>| {
        *frames += 1;
        assert!(*frames < 10, "window close failed to stop the runner");
    });
    assert_eq!(app.run(), AppExit::Success);
    println!("Window closed; control returned to the caller.");
}

#[test]
fn no_renderer() {
    use bevy::render::{renderer::RenderDevice, RenderApp, RenderPlugin};
    #[derive(Resource, Default)]
    struct Frames(u32);
    let (mut app, window) = window_app();
    app.init_resource::<Frames>().add_systems(
        Update,
        |_: Single<&Window>, mut frames: ResMut<Frames>| {
            frames.0 += 1;
        },
    );
    for _ in 0..3 {
        app.update();
    }
    assert!(app.world().get::<Window>(window).is_some());
    assert_eq!(app.world().resource::<Frames>().0, 3);
    assert!(!app.is_plugin_added::<RenderPlugin>());
    assert!(app.get_sub_app(RenderApp).is_none());
    assert!(!app.world().contains_resource::<RenderDevice>());
}

#[test]
fn log_layers_ecs() {
    use bevy::log::{
        tracing::{Event, Subscriber},
        tracing_subscriber::{layer::Context, prelude::*, registry, Layer},
    };

    struct Forward(mpsc::Sender<String>);
    impl<S: Subscriber> Layer<S> for Forward {
        fn on_event(&self, event: &Event, _: Context<S>) {
            if event.metadata().target() == "example_app" {
                event.record(&mut |field: &bevy::log::tracing::field::Field,
                                   value: &dyn std::fmt::Debug| {
                    if field.name() == "message" {
                        self.0.send(format!("{value:?}")).unwrap();
                    }
                });
            }
        }
    }
    let (tx, rx) = mpsc::channel();
    let _guard = registry().with(Forward(tx)).set_default();
    let mut app = App::new();
    app.insert_non_send(rx).add_systems(
        Update,
        |mut commands: Commands, logs: NonSend<mpsc::Receiver<String>>| {
            for line in logs.try_iter() {
                commands.spawn(Text::new(line));
            }
        },
    );
    let mut text = app.world_mut().query::<&Text>();
    info!(target: "example_app", "loading");
    app.update();
    assert_eq!(text.single(app.world()).unwrap().0, "loading");
    warn!(target: "example_app", "retry {}", 2);
    app.update();
    app.update();
    let lines: Vec<_> = text.iter(app.world()).map(|line| line.0.as_str()).collect();
    assert_eq!(lines, ["loading", "retry 2"]);
}

// bevy_settings isn't enabled in this build. Exercise the persistence boundary
// with a private JSON file and actual ECS input, change detection and close messages.
struct TestFile(std::path::PathBuf);

impl TestFile {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("arcana-{}-{name}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir.join(name))
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_dir(self.0.parent().unwrap());
    }
}

#[test]
fn settings() {
    #[derive(Resource)]
    struct Counter(i32);

    fn launch(path: std::path::PathBuf) -> App {
        let initial = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
            Err(err) => panic!("{err}"),
        };
        let mut app = App::new();
        app.insert_resource(Counter(initial))
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(
                Update,
                (
                    |keys: Res<ButtonInput<KeyCode>>, mut counter: ResMut<Counter>| {
                        if keys.just_pressed(KeyCode::Space) {
                            counter.0 += 1;
                        }
                        if keys.just_pressed(KeyCode::Backspace) {
                            counter.0 -= 1;
                        }
                    },
                    move |counter: Res<Counter>, mut text: Single<&mut Text>| {
                        if counter.is_changed() {
                            text.0 = counter.0.to_string();
                            std::fs::write(&path, serde_json::to_vec(&counter.0).unwrap()).unwrap();
                        }
                    },
                )
                    .chain(),
            );
        app.world_mut().spawn(Text::default());
        app.update();
        app
    }
    let file = TestFile::new("counter.json");
    let mut app = launch(file.0.clone());
    let mut text = app.world_mut().query::<&Text>();
    assert_eq!(text.single(app.world()).unwrap().0, "0");
    for (key, expected) in [
        (KeyCode::Space, "1"),
        (KeyCode::Space, "2"),
        (KeyCode::Backspace, "1"),
    ] {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(key);
        app.update();
        assert_eq!(text.single(app.world()).unwrap().0, expected);
    }
    drop(app);
    let restarted = launch(file.0.clone());
    assert_eq!(restarted.world().resource::<Counter>().0, 1);
}

#[test]
fn persisting_window_settings() {
    let file = TestFile::new("bounds.json");
    let path = file.0.clone();
    let (mut app, window) = window_app();
    app.add_systems(
        PreUpdate,
        move |mut requests: MessageReader<WindowCloseRequested>, windows: Query<&Window>| {
            for request in requests.read() {
                let window = windows.get(request.window).unwrap();
                if let WindowPosition::At(pos) = window.position {
                    let bounds = (pos.to_array(), window.physical_size().to_array());
                    std::fs::write(&path, serde_json::to_vec(&bounds).unwrap()).unwrap();
                }
            }
        },
    );
    app.update();
    let mut primary = app.world_mut().get_mut::<Window>(window).unwrap();
    primary.position = WindowPosition::At(IVec2::new(-90, 42));
    primary.resolution.set_physical_resolution(850, 475);
    app.update();
    assert!(!file.0.exists());
    app.world_mut()
        .write_message(WindowCloseRequested { window });
    app.update();
    app.update();
    assert_no_window(&mut app);
    drop(app);

    let (pos, size): ([i32; 2], [u32; 2]) =
        serde_json::from_slice(&std::fs::read(&file.0).unwrap()).unwrap();
    let mut reopened = App::new();
    reopened.add_plugins(WindowPlugin {
        primary_window: Some(Window {
            position: WindowPosition::At(pos.into()),
            resolution: (size[0], size[1]).into(),
            ..default()
        }),
        ..default()
    });
    reopened.update();
    let primary = reopened
        .world_mut()
        .query::<&Window>()
        .single(reopened.world())
        .unwrap();
    assert_eq!(primary.position, WindowPosition::At(IVec2::new(-90, 42)));
    assert_eq!(primary.physical_size(), UVec2::new(850, 475));
}

fn pump_until(app: &mut App, mut done: impl FnMut(&mut World) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.update();
        if done(app.world_mut()) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for Bevy");
        std::thread::yield_now();
    }
}

#[test]
fn async_compute() {
    use bevy::{
        ecs::world::CommandQueue,
        tasks::{futures::check_ready, Task},
    };
    #[derive(Component)]
    struct ComputeTransform(Task<CommandQueue>);

    let mut app = App::new();
    app.add_plugins(MinimalPlugins).add_systems(
        Update,
        |mut commands: Commands, mut tasks: Query<(Entity, &mut ComputeTransform)>| {
            for (entity, mut task) in &mut tasks {
                if let Some(mut queue) = check_ready(&mut task.0) {
                    commands.append(&mut queue);
                    commands.entity(entity).remove::<ComputeTransform>();
                }
            }
        },
    );
    let entities = [-2., 0., 2.].map(|x| {
        let entity = app.world_mut().spawn_empty().id();
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let mut queue = CommandQueue::default();
            let transform = Transform::from_xyz(x, x * x, 0.);
            queue.push(move |world: &mut World| {
                world
                    .entity_mut(entity)
                    .insert((Mesh3d::default(), transform));
            });
            queue
        });
        app.world_mut()
            .entity_mut(entity)
            .insert(ComputeTransform(task));
        assert!(app.world().get::<Mesh3d>(entity).is_none());
        entity
    });
    pump_until(&mut app, |world| {
        entities
            .iter()
            .all(|&id| world.get::<ComputeTransform>(id).is_none())
    });
    app.update();
    for (id, expected) in entities.into_iter().zip([(-2., 4.), (0., 0.), (2., 4.)]) {
        assert!(app.world().get::<Mesh3d>(id).is_some());
        let position = app.world().get::<Transform>(id).unwrap().translation;
        assert_eq!(position, Vec3::new(expected.0, expected.1, 0.));
    }
}

#[test]
fn async_channel_pattern() {
    let mut app = App::new();
    let (tx, rx) = mpsc::channel::<Transform>();
    let mut meshes = Assets::<Mesh>::default();
    let cube = meshes.add(Cuboid::default());
    let shared = cube.clone();
    app.add_plugins(MinimalPlugins)
        .insert_resource(meshes)
        .insert_non_send(rx)
        .add_systems(
            Update,
            move |mut commands: Commands, inbox: NonSend<mpsc::Receiver<Transform>>| {
                for transform in inbox.try_iter() {
                    commands.spawn((Mesh3d(shared.clone()), transform));
                }
            },
        );
    for x in 0..4 {
        let tx = tx.clone();
        AsyncComputeTaskPool::get()
            .spawn(async move {
                tx.send(Transform::from_xyz(x as f32, 1., 0.)).unwrap();
            })
            .detach();
    }
    drop(tx);
    let mut cubes = app.world_mut().query::<(&Mesh3d, &Transform)>();
    pump_until(&mut app, |world| cubes.iter(world).count() == 4);
    app.update();
    let mut positions: Vec<_> = cubes
        .iter(app.world())
        .map(|(mesh, transform)| {
            assert_eq!(mesh.0, cube);
            transform.translation.x
        })
        .collect();
    positions.sort_by(f32::total_cmp);
    assert_eq!(positions, [0., 1., 2., 3.]);
}

#[test]
fn external_source_external_thread() {
    #[derive(Message)]
    struct StreamMessage(u32);
    let (tx, rx) = mpsc::sync_channel(2);
    let worker = std::thread::spawn(move || {
        for value in [17_u32, 52] {
            tx.send(value).unwrap();
        }
    });
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_non_send(rx)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            200,
        )))
        .add_message::<StreamMessage>()
        .add_systems(
            Update,
            (
                |rx: NonSend<mpsc::Receiver<u32>>, mut events: MessageWriter<StreamMessage>| {
                    events.write_batch(rx.try_iter().map(StreamMessage));
                },
                |mut commands: Commands, mut events: MessageReader<StreamMessage>| {
                    for (i, message) in events.read().enumerate() {
                        commands.spawn((
                            Text2d::new(message.0.to_string()),
                            Transform::from_xyz(i as f32 * 100., 300., 0.),
                        ));
                    }
                },
                |mut commands: Commands,
                 mut texts: Query<(Entity, &mut Transform), With<Text2d>>,
                 time: Res<Time>| {
                    for (entity, mut transform) in &mut texts {
                        transform.translation.y -= 100. * time.delta_secs();
                        if transform.translation.y < -300. {
                            commands.entity(entity).despawn();
                        }
                    }
                },
            )
                .chain(),
        );
    worker.join().unwrap();
    app.update();
    app.update();
    let mut texts = app.world_mut().query::<(&Text2d, &Transform)>();
    let mut lines: Vec<_> = texts
        .iter(app.world())
        .map(|(text, t)| (text.0.as_str(), t.translation))
        .collect();
    lines.sort_by_key(|line| line.0);
    assert_eq!(
        lines,
        [
            ("17", Vec3::new(0., 280., 0.)),
            ("52", Vec3::new(100., 280., 0.))
        ]
    );
    for _ in 0..30 {
        app.update();
    }
    assert_eq!(texts.iter(app.world()).count(), 0);
}

fn offscreen_app() -> (App, Handle<Image>, Entity) {
    use bevy::{
        app::PluginsState,
        camera::RenderTarget,
        render::{
            pipelined_rendering::PipelinedRenderingPlugin,
            render_resource::{TextureFormat, TextureUsages},
            RenderPlugin,
        },
        window::ExitCondition,
        winit::WinitPlugin,
    };

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    );
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    assert_no_window(&mut app);
    // An intentionally unaligned width exercises the padded GPU readback path.
    let mut image = Image::new_target_texture(37, 24, TextureFormat::Rgba8UnormSrgb, None);
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let camera = app
        .world_mut()
        .spawn((
            Camera2d,
            Camera {
                clear_color: Color::srgb(0., 1., 0.).into(),
                ..default()
            },
            RenderTarget::from(image.clone()),
            Msaa::Off,
        ))
        .id();
    (app, image, camera)
}

#[test]
#[ignore = "requires a wgpu adapter; runs headless with software Vulkan"]
fn headless_renderer() {
    use bevy::image::{CompressedImageFormats, ImageType};
    use bevy::render::{
        gpu_readback::{Readback, ReadbackComplete},
        renderer::RenderDevice,
    };

    let (mut app, image, _) = offscreen_app();
    app.world_mut().spawn(Sprite::from_color(
        Color::srgb(1., 0., 0.),
        Vec2::splat(12.),
    ));
    let (tx, rx) = mpsc::channel();
    app.world_mut()
        .spawn(Readback::texture(image.clone()))
        .observe(move |read: On<ReadbackComplete>| {
            tx.send(read.data.clone()).unwrap();
        });
    let stride = RenderDevice::align_copy_bytes_per_row(37 * 4);
    let mut pixels = Vec::new();
    pump_until(&mut app, |_| {
        for bytes in rx.try_iter() {
            assert_eq!(bytes.len(), stride * 24);
            pixels = bytes
                .chunks_exact(stride)
                .flat_map(|row| &row[..37 * 4])
                .copied()
                .collect::<Vec<_>>();
        }
        let center = (12 * 37 + 18) * 4;
        pixels.get(center..center + 4) == Some(&[255, 0, 0, 255])
    });
    assert_eq!(pixels.len(), 37 * 24 * 4);
    assert_eq!(&pixels[..4], &[0, 255, 0, 255]);
    assert_eq!(&pixels[pixels.len() - 4..], &[0, 255, 0, 255]);
    let file = TestFile::new("frame.png");
    let mut frame = app
        .world()
        .resource::<Assets<Image>>()
        .get(&image)
        .unwrap()
        .clone();
    frame.data = Some(pixels.clone());
    frame.try_into_dynamic().unwrap().save(&file.0).unwrap();
    let reloaded = Image::from_buffer(
        &std::fs::read(&file.0).unwrap(),
        ImageType::Extension("png"),
        CompressedImageFormats::NONE,
        true,
        default(),
        default(),
    )
    .unwrap();
    assert_eq!(reloaded.data.unwrap(), pixels);
}

#[test]
#[ignore = "requires a wgpu adapter; runs headless with software Vulkan"]
fn externally_driven_headless_renderer() {
    use bevy::render::{
        render_resource::PollType,
        renderer::RenderDevice,
        view::screenshot::{Screenshot, ScreenshotCaptured},
    };

    let (mut app, image, camera) = offscreen_app();
    let mut apps = std::mem::take(app.sub_apps_mut());
    // Prepare the new render target and camera before requesting the first frame.
    for _ in 0..3 {
        apps.update();
    }
    for color in [Color::srgb(0., 1., 0.), Color::srgb(0., 0., 1.)] {
        let world = apps.main.world_mut();
        world.get_mut::<Camera>(camera).unwrap().clear_color = color.into();
        let (tx, rx) = mpsc::channel();
        world.spawn(Screenshot::image(image.clone())).observe(
            move |capture: On<ScreenshotCaptured>| {
                tx.send(capture.image.clone()).unwrap();
            },
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        let frame = loop {
            apps.update();
            apps.main
                .world()
                .resource::<RenderDevice>()
                .poll(PollType::wait_indefinitely())
                .unwrap();
            if let Ok(frame) = rx.try_recv() {
                break frame;
            }
            assert!(Instant::now() < deadline, "screenshot was never delivered");
        };
        assert_eq!(frame.size(), UVec2::new(37, 24));
        assert_eq!(
            frame.get_color_at(18, 12).unwrap().to_srgba(),
            color.to_srgba()
        );
    }
}

#[test]
#[ignore = "requires a wgpu adapter; runs headless with software Vulkan"]
fn render_recovery() {
    use bevy::render::{
        error_handler::{ErrorType, RenderErrorHandler, RenderErrorPolicy},
        gpu_readback::{Readback, ReadbackComplete},
        render_resource::{BufferDescriptor, BufferUsages},
        renderer::RenderDevice,
        RenderApp, RenderStartup,
    };

    #[derive(Resource, Default)]
    struct Attempts(u32);
    let (mut app, image, _) = offscreen_app();
    app.init_resource::<Attempts>()
        .insert_resource(RenderErrorHandler(|error, main, _| {
            assert_eq!(error.ty, ErrorType::Validation);
            let mut attempts = main.resource_mut::<Attempts>();
            attempts.0 += 1;
            if attempts.0 == 1 {
                RenderErrorPolicy::StopRendering
            } else {
                RenderErrorPolicy::Recover(default())
            }
        }));
    let (tx, rx) = mpsc::channel();
    app.sub_app_mut(RenderApp)
        .add_systems(RenderStartup, move |device: Res<RenderDevice>| {
            tx.send(device.clone()).unwrap();
        });
    app.update();
    let first = rx.try_recv().unwrap();
    // An empty usage mask fails validation without making a large allocation.
    let _ = first.create_buffer(&BufferDescriptor {
        label: Some("invalid buffer for recovery"),
        size: 16,
        usage: BufferUsages::empty(),
        mapped_at_creation: false,
    });
    app.update();
    assert_eq!(app.world().resource::<Attempts>().0, 1);
    assert!(rx.try_recv().is_err());
    pump_until(&mut app, |_| rx.try_recv().is_ok());
    // RenderStartup ran again. Check the recovered renderer also produces
    // pixels from the original camera and target, not just a fresh device.
    let (tx, pixels) = mpsc::channel();
    app.world_mut()
        .spawn(Readback::texture(image))
        .observe(move |read: On<ReadbackComplete>| {
            tx.send(read.data[..4].to_vec()).unwrap();
        });
    pump_until(&mut app, |_| {
        pixels.try_iter().any(|rgba| rgba == [0, 255, 0, 255])
    });
    assert_eq!(app.world().resource::<Attempts>().0, 2);
    assert_eq!(app.should_exit(), None);
}
