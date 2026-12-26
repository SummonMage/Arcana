//! Short-lived apps never install desktop, renderer, logging or global pool plugins.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    app::TaskPoolOptions,
    diagnostic::{FrameCount, FrameCountPlugin},
    log::{
        tracing,
        tracing_subscriber::{self, filter::LevelFilter, layer::SubscriberExt, Layer},
    },
    prelude::*,
    render::RenderApp,
    tasks::TaskPoolBuilder,
    window::{FileDragAndDrop, WindowCloseRequested, WindowPlugin, WindowPosition},
};
use serde::{Deserialize, Serialize};
use std::sync::mpsc;

pub(super) fn plugin(app: &mut App) {
    app.add_message::<FileDragAndDrop>()
        .add_systems(Update, (edit_settings, drag_and_drop));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let output = match id {
        "drag_and_drop" => "Waiting for a file…".into(),
        "empty_defaults" => empty_defaults(),
        "logs" | "log_layers" | "log_layers_ecs" => logs(id),
        "return_after_run" => return_after_run(),
        "thread_pool_resources" => thread_pool(),
        "no_renderer" => no_renderer(),
        "settings" | "persisting_window_settings" => String::new(),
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
    if matches!(id, "settings" | "persisting_window_settings") {
        let mut world = World::new();
        if id == "settings" {
            world.init_resource::<Counter>();
        } else {
            world.spawn(Window {
                position: WindowPosition::new(IVec2::new(80, 60)),
                resolution: (800, 480).into(),
                ..default()
            });
        }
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
            HoveredFile { window, .. } | DroppedFile { window, .. } | HoveredFileCanceled { window } => *window,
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

// The child owns the virtual world, including its in-memory save. No Window
// components or settings resources are ever inserted into the host world.
#[derive(Component)]
struct Sandbox {
    world: World,
    saved: String,
}

#[derive(Resource, Default, Serialize, Deserialize)]
struct Counter(i32);

#[derive(Serialize, Deserialize)]
struct Bounds {
    position: [i32; 2],
    size: [u32; 2],
}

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
        if world.contains_resource::<Counter>() {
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
            text.0 = format!("Counter: {}", world.resource::<Counter>().0);
        } else {
            let dx = pressed(KeyCode::ArrowRight) as i32 - pressed(KeyCode::ArrowLeft) as i32;
            let dy = pressed(KeyCode::ArrowDown) as i32 - pressed(KeyCode::ArrowUp) as i32;
            let zoom = pressed(KeyCode::Equal) as i32 - pressed(KeyCode::Minus) as i32;
            if reload {
                *world = World::new();
                let bounds: Bounds = serde_json::from_str(saved).unwrap();
                world.spawn(Window {
                    position: WindowPosition::new(bounds.position.into()),
                    resolution: (bounds.size[0], bounds.size[1]).into(),
                    ..default()
                });
            } else if dx != 0 || dy != 0 || zoom != 0 || saved.is_empty() {
                let mut windows = world.query::<&mut Window>();
                let mut window = windows.single_mut(world).unwrap();
                let WindowPosition::At(mut pos) = window.position else {
                    continue;
                };
                pos += IVec2::new(dx, dy) * 16;
                window.position = WindowPosition::new(pos);
                let size = (window.physical_size().as_ivec2() + IVec2::splat(zoom * 16))
                    .max(IVec2::splat(100))
                    .as_uvec2();
                window.resolution.set_physical_resolution(size.x, size.y);
                *saved = serde_json::to_string(&Bounds {
                    position: pos.to_array(),
                    size: window.physical_size().to_array(),
                })
                .unwrap();
            } else {
                continue;
            }
            let window = world.query::<&Window>().single(world).unwrap();
            text.0 = format!(
                "Window {:?}   •   {} px",
                window.position,
                window.physical_size()
            );
        }
        let action = if reload { "Restored" } else { "Saved" };
        text.0.push_str(&format!("\n{action} in memory: {saved}"));
    }
}
