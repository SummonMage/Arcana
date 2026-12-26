//! Short-lived apps never install desktop, renderer, logging or global pool plugins.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    app::TaskPoolOptions,
    asset::uuid::Uuid,
    camera::{visibility::RenderLayers, RenderTarget},
    diagnostic::{FrameCount, FrameCountPlugin},
    input::keyboard::KeyboardInput,
    log::{
        tracing,
        tracing_subscriber::{self, filter::LevelFilter, layer::SubscriberExt, Layer},
    },
    prelude::*,
    render::RenderApp,
    tasks::TaskPoolBuilder,
    window::{
        FileDragAndDrop, PrimaryWindow, WindowCloseRequested, WindowPlugin, WindowPosition,
        WindowRef, WindowResolution,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc,
};

pub(super) fn plugin(app: &mut App) {
    app.add_message::<FileDragAndDrop>()
        .add_systems(Update, (edit_settings, window_settings, drag_and_drop));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let output = match id {
        "drag_and_drop" => "Waiting for a file…".into(),
        "empty_defaults" => empty_defaults(),
        "logs" | "log_layers" | "log_layers_ecs" => logs(id),
        "return_after_run" => return_after_run(),
        "thread_pool_resources" => thread_pool(),
        "no_renderer" => no_renderer(),
        "settings" => String::new(),
        "persisting_window_settings" => "Press O to open the sample window.".into(),
        _ => return false,
    };
    let mut panel = commands.spawn((
        ChildOf(root),
        Node {
            position_type: PositionType::Absolute,
            top: percent(25),
            left: percent(6),
            width: percent(88),
            padding: UiRect::all(px(18)),
            ..default()
        },
        BackgroundColor(Color::srgb(0.035, 0.075, 0.105)),
        Text::new(output),
        TextFont::from_font_size(20.),
    ));
    if id == "drag_and_drop" {
        panel.insert(DropPanel);
    }
    if id == "persisting_window_settings" {
        panel.insert(WindowPanel(config_home().map(|home| settings_path(&home))));
    }
    if id == "settings" {
        let mut world = World::new();
        world.init_resource::<Counter>();
        panel.insert(Sandbox {
            world,
            saved: String::new(),
        });
    }
    true
}

#[derive(Resource, Default)]
struct Lines(Vec<String>);

fn window_app() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins(WindowPlugin::default());
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<Window>>()
        .single(world)
        .unwrap();
    (app, window)
}

#[derive(Component)]
struct DropPanel;

fn drag_and_drop(
    mut events: MessageReader<FileDragAndDrop>,
    mut panels: Query<&mut Text, With<DropPanel>>,
    primary: Query<(), With<bevy::window::PrimaryWindow>>,
) {
    use FileDragAndDrop::*;
    for event in events.read() {
        let window = match event {
            HoveredFile { window, .. }
            | DroppedFile { window, .. }
            | HoveredFileCanceled { window } => *window,
        };
        if !primary.contains(window) {
            continue;
        }
        for mut panel in &mut panels {
            if panel.0.lines().count() >= 8 {
                if let Some(first) = panel.0.find('\n') {
                    panel.0.drain(..=first);
                }
            }
            panel.0.push_str(&format!("\n{event:?}"));
        }
    }
}

#[test]
fn real_drop_messages_reach_the_active_panel_only() {
    use FileDragAndDrop::*;
    let (mut app, window) = window_app();
    plugin(&mut app);
    let panel = app.world_mut().spawn((DropPanel, Text::default())).id();
    app.world_mut().write_message_batch([
        HoveredFile {
            window,
            path_buf: "first.png".into(),
        },
        HoveredFileCanceled { window },
        HoveredFile {
            window,
            path_buf: "second.png".into(),
        },
        DroppedFile {
            window,
            path_buf: "second.png".into(),
        },
        DroppedFile {
            window: Entity::PLACEHOLDER,
            path_buf: "unrelated.png".into(),
        },
    ]);
    app.update();
    let output = &app.world().get::<Text>(panel).unwrap().0;
    assert!(output.contains("HoveredFileCanceled") && output.contains("DroppedFile"));
    assert!(output.contains("second.png") && !output.contains("unrelated.png"));
}

fn empty_defaults() -> String {
    // Inspect the actual group, but run only the safe subset in this process.
    let defaults = DefaultPlugins.build();
    let (mut app, window) = window_app();
    app.add_plugins(FrameCountPlugin).update();
    format!(
        "DefaultPlugins: WindowPlugin = {}, FrameCountPlugin = {}\nWindow: {}   •   Frame {}",
        defaults.enabled::<WindowPlugin>(),
        defaults.enabled::<FrameCountPlugin>(),
        app.world().get::<Window>(window).unwrap().title,
        app.world().resource::<FrameCount>().0,
    )
}

fn no_renderer() -> String {
    let (mut app, window) = window_app();
    app.add_plugins(FrameCountPlugin);
    for _ in 0..3 {
        app.update();
    }
    format!(
        "Virtual window: {}\nRenderApp present: {}\nMain world updates: {}",
        app.world().get::<Window>(window).unwrap().title,
        app.get_sub_app(RenderApp).is_some(),
        app.world().resource::<FrameCount>().0,
    )
}

fn return_after_run() -> String {
    let (mut app, window) = window_app();
    app.world_mut()
        .write_message(WindowCloseRequested { window });
    // WindowPlugin first marks the window for closing, then despawns it.
    app.set_runner(|mut app| {
        for _ in 0..4 {
            app.update();
            if let Some(exit) = app.should_exit() {
                return exit;
            }
        }
        AppExit::error()
    });
    format!("WindowCloseRequested → App::run returned {:?}", app.run())
}

fn thread_pool() -> String {
    let options = TaskPoolOptions::with_num_threads(2);
    let pool = TaskPoolBuilder::new()
        .num_threads(options.max_total_threads)
        .build();
    let mut results = pool.scope(|scope| {
        for n in 1..=6 {
            scope.spawn(async move { n * n });
        }
    });
    results.sort_unstable();
    format!(
        "Private pool: {} threads\nScoped squares: {results:?}",
        pool.thread_num()
    )
}

#[derive(Message)]
struct LogLine(String);

struct Capture(mpsc::Sender<LogLine>);

impl<S: tracing::Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let mut line = event.metadata().level().to_string();
        event.record(
            &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                line.push_str(&format!("   {}: {value:?}", field.name()));
            },
        );
        let _ = self.0.send(LogLine(line));
    }
}

fn logs(id: &str) -> String {
    let (tx, rx) = mpsc::channel();
    let (alerts, warnings) = mpsc::channel();
    let subscriber = tracing_subscriber::registry()
        .with(Capture(tx))
        .with((id == "log_layers").then(|| Capture(alerts).with_filter(LevelFilter::WARN)));
    tracing::subscriber::with_default(subscriber, || {
        trace!("Starting");
        debug!(frame = 1, "Update");
        info!("Ready");
        warn!("Low power");
        error!("Out of power");
    });
    if id == "log_layers_ecs" {
        let mut app = App::new();
        app.insert_non_send(rx)
            .init_resource::<Lines>()
            .add_message::<LogLine>()
            .add_systems(Update, (transfer, collect).chain());
        app.update();
        return app.world().resource::<Lines>().0.join("\n");
    }
    let mut lines: Vec<_> = rx.try_iter().map(|line| line.0).collect();
    if id == "log_layers" {
        lines.push("\nWARN layer".into());
        lines.extend(warnings.try_iter().map(|line| line.0));
    }
    lines.join("\n")
}

fn transfer(rx: NonSend<mpsc::Receiver<LogLine>>, mut writer: MessageWriter<LogLine>) {
    writer.write_batch(rx.try_iter());
}

fn collect(mut reader: MessageReader<LogLine>, mut lines: ResMut<Lines>) {
    lines.0.extend(reader.read().map(|line| line.0.clone()));
}

// The counter example keeps its private world and its in-memory save.
#[derive(Component)]
struct Sandbox {
    world: World,
    saved: String,
}

#[derive(Resource, Default, Serialize, Deserialize)]
struct Counter(i32);

fn edit_settings(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut panels: Query<(&mut Sandbox, &mut Text)>,
) {
    let pressed = |key| {
        !blocked.as_ref().is_some_and(|b| b.0) && keys.as_ref().is_some_and(|k| k.just_pressed(key))
    };
    for (mut sandbox, mut text) in &mut panels {
        let Sandbox { world, saved } = &mut *sandbox;
        let reload = pressed(KeyCode::Enter) && !saved.is_empty();
        let delta = pressed(KeyCode::Space) as i32 - pressed(KeyCode::Backspace) as i32;
        if reload {
            *world = World::new();
            world.insert_resource(serde_json::from_str::<Counter>(saved).unwrap());
        } else if delta != 0 || saved.is_empty() {
            let mut value = world.resource_mut::<Counter>();
            value.0 += delta;
            *saved = serde_json::to_string(&*value).unwrap();
        } else {
            continue;
        }
        let action = if reload { "Restored" } else { "Saved" };
        text.0 = format!(
            "Counter: {}\n{action} in memory: {saved}",
            world.resource::<Counter>().0
        );
    }
}

#[derive(Component)]
struct WindowPanel(Option<PathBuf>);

#[derive(Component)]
struct SampleWindow;

fn config_home() -> Option<PathBuf> {
    let absolute = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    #[cfg(windows)]
    let home = absolute("LOCALAPPDATA");
    #[cfg(target_os = "macos")]
    let home = absolute("HOME").map(|path| path.join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let home = absolute("XDG_CONFIG_HOME").or_else(|| absolute("HOME").map(|p| p.join(".config")));
    home
}

fn settings_path(home: &Path) -> PathBuf {
    home.join("arcana/bevy-examples/persisting_window_settings.json")
}

#[derive(Serialize, Deserialize)]
struct Bounds {
    position: [i32; 2],
    size: [u32; 2],
}

fn load_bounds(path: &Path) -> io::Result<Bounds> {
    let bounds: Bounds = serde_json::from_slice(&fs::read(path)?)?;
    if bounds.size.iter().any(|n| !(1..=16384).contains(n)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid window size",
        ));
    }
    Ok(bounds)
}

fn save_bounds(path: &Path, window: &Window, replace: bool) -> io::Result<()> {
    let WindowPosition::At(position) = window.position else {
        return Err(io::Error::other("Window position unavailable"));
    };
    let bytes = serde_json::to_vec_pretty(&Bounds {
        position: position.to_array(),
        size: window.physical_size().to_array(),
    })?;
    fs::create_dir_all(path.parent().unwrap())?;
    if !replace {
        return fs::File::create_new(path)?.write_all(&bytes);
    }
    // Replace only on explicit Save. Never truncate through a link or lose a
    // previous save if writing the replacement fails.
    let temp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let mut file = fs::File::create_new(&temp)?;
    let result = file.write_all(&bytes);
    drop(file);
    result
        .and_then(|_| fs::rename(&temp, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(temp);
        })
}

const SAMPLE_KEYS: &str =
    "Move or resize this window\nC: save new & close   S: save & replace   Esc: discard";

fn open_sample(commands: &mut Commands, root: Entity, path: &Path, status: &mut Text) {
    let bounds = match load_bounds(path) {
        Ok(bounds) => {
            status.0 = format!(
                "Restored {} × {} px from {}",
                bounds.size[0],
                bounds.size[1],
                path.display()
            );
            bounds
        }
        Err(error) => {
            status.0 = if error.kind() == io::ErrorKind::NotFound {
                format!("No save yet: {}", path.display())
            } else {
                format!(
                    "Could not load {}: {error}. Using defaults.",
                    path.display()
                )
            };
            Bounds {
                position: [80, 60],
                size: [800, 480],
            }
        }
    };
    let sample = commands
        .spawn((
            SampleWindow,
            ChildOf(root),
            Transform::default(),
            Visibility::default(),
            Window {
                title: "Arcana • Window settings".into(),
                position: WindowPosition::At(bounds.position.into()),
                // Without an override winit interprets the initial size as logical.
                resolution: WindowResolution::new(bounds.size[0], bounds.size[1])
                    .with_scale_factor_override(1.0),
                ..default()
            },
        ))
        .id();
    let layer = RenderLayers::none().with(32);
    commands.spawn((
        Camera2d,
        RenderTarget::Window(WindowRef::Entity(sample)),
        layer.clone(),
        ChildOf(sample),
    ));
    commands.spawn((
        Text2d::new(SAMPLE_KEYS),
        TextLayout::justify(Justify::Center),
        TextFont::from_font_size(18.),
        layer,
        ChildOf(sample),
    ));
}

fn window_settings(
    mut commands: Commands,
    keys: Option<MessageReader<KeyboardInput>>,
    close: Option<MessageReader<WindowCloseRequested>>,
    blocked: Option<Res<ControlsBlocked>>,
    primary: Query<(), With<PrimaryWindow>>,
    samples: Query<(Entity, &Window), (With<SampleWindow>, Without<PrimaryWindow>)>,
    mut panels: Query<(&WindowPanel, &ChildOf, &mut Text)>,
) {
    let Ok((panel, root, mut status)) = panels.single_mut() else {
        return;
    };
    let sample = samples.single().ok();
    if let (Some(mut close), Some((id, _))) = (close, sample) {
        if close.read().any(|request| request.window == id) {
            commands.entity(id).try_despawn();
            status.0 = "Closed without saving. Press O to reopen.".into();
            return;
        }
    }
    let Some(mut keys) = keys else { return };
    for key in keys
        .read()
        .filter(|key| key.state.is_pressed() && !key.repeat)
    {
        if blocked.as_ref().is_some_and(|b| b.0) {
            continue;
        }
        let Some(path) = &panel.0 else {
            status.0 = "No local configuration directory available.".into();
            return;
        };
        let Some((id, window)) = sample else {
            if key.key_code == KeyCode::KeyO && primary.contains(key.window) {
                open_sample(&mut commands, root.parent(), path, &mut status);
                return;
            }
            continue;
        };
        if key.window != id {
            continue;
        }
        match key.key_code {
            KeyCode::Escape => status.0 = "Closed without saving. Press O to reopen.".into(),
            KeyCode::KeyC | KeyCode::KeyS => {
                match save_bounds(path, window, key.key_code == KeyCode::KeyS) {
                    Ok(()) => status.0 = format!("Saved {}. Press O to reopen.", path.display()),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        status.0 =
                            "Save already exists. Press S in the sample to replace it.".into();
                        return;
                    }
                    Err(error) => {
                        status.0 = format!("Could not save {}: {error}", path.display());
                        return;
                    }
                }
            }
            _ => continue,
        }
        commands.entity(id).try_despawn();
        return;
    }
}

#[test]
fn sample_window_persists_only_on_explicit_actions() {
    use bevy::input::{keyboard::Key, ButtonState};

    fn press(app: &mut App, window: Entity, key_code: KeyCode) {
        app.world_mut().write_message(KeyboardInput {
            window,
            key_code,
            logical_key: Key::Space,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
        });
        app.update();
    }

    fn open(app: &mut App, host: Entity) -> Entity {
        press(app, host, KeyCode::KeyO);
        let world = app.world_mut();
        world
            .query_filtered::<Entity, With<SampleWindow>>()
            .single(world)
            .unwrap()
    }

    let home = std::env::temp_dir().join(format!("arcana-window-{}", Uuid::new_v4()));
    let mut dir = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.create(&home).unwrap();
    let path = settings_path(&home);
    let (mut app, host) = window_app();
    app.add_message::<KeyboardInput>();
    plugin(&mut app);
    let root = app.world_mut().spawn_empty().id();
    app.world_mut().spawn((
        WindowPanel(Some(path.clone())),
        ChildOf(root),
        Text::default(),
    ));
    let host_window = app.world().get::<Window>(host).unwrap();
    let original = (host_window.position, host_window.physical_size());

    let sample = open(&mut app, host);
    app.world_mut()
        .write_message(WindowCloseRequested { window: sample });
    app.update();
    assert!(!path.parent().unwrap().exists());

    let sample = open(&mut app, host);
    let position = WindowPosition::At(IVec2::new(-300, 120));
    {
        let mut window = app.world_mut().get_mut::<Window>(sample).unwrap();
        window.position = position;
        window.resolution = WindowResolution::new(1024, 768).with_scale_factor_override(2.);
    }
    press(&mut app, host, KeyCode::KeyS);
    assert!(!path.exists());
    press(&mut app, sample, KeyCode::KeyC);
    assert!(app.world().get::<Window>(sample).is_none());
    let first = fs::read(&path).unwrap();

    let sample = open(&mut app, host);
    {
        let mut window = app.world_mut().get_mut::<Window>(sample).unwrap();
        assert_eq!(window.position, position);
        assert_eq!(window.physical_size(), UVec2::new(1024, 768));
        window.resolution.set_physical_resolution(900, 600);
    }
    press(&mut app, sample, KeyCode::KeyC);
    assert_eq!(fs::read(&path).unwrap(), first);
    press(&mut app, sample, KeyCode::KeyS);
    assert_eq!(load_bounds(&path).unwrap().size, [900, 600]);
    let host_window = app.world().get::<Window>(host).unwrap();
    assert_eq!(
        (host_window.position, host_window.physical_size()),
        original
    );
    fs::remove_dir_all(home).unwrap();
}
