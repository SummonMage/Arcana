//! Live frame diagnostics and isolated diagnostic examples.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    diagnostic::{
        Diagnostic, DiagnosticPath, Diagnostics, DiagnosticsStore, EntityCountDiagnosticsPlugin,
        FrameCount, FrameTimeDiagnosticsPlugin, LogDiagnosticsPlugin, RegisterDiagnostic,
        SystemInformationDiagnosticsPlugin as SystemInfo,
    },
    ecs::schedule::{Schedules, SingleThreadedExecutor},
    prelude::*,
};

#[derive(Component)]
struct FrameLog {
    timer: Timer,
    filtering: bool,
    frames: bool,
    entities: bool,
    system: bool,
}

#[derive(Component)]
struct ToggleDiagnostics {
    sampler: World,
    timer: Timer,
}

pub(super) fn plugin(app: &mut App) {
    // Use Bevy's sampler, but only while the lab is open. A global log plugin
    // would keep logging the host's diagnostics after the scene is closed.
    if !app.is_plugin_added::<FrameTimeDiagnosticsPlugin>() {
        app.register_diagnostic(
            Diagnostic::new(FrameTimeDiagnosticsPlugin::FRAME_TIME).with_suffix("ms"),
        )
        .register_diagnostic(Diagnostic::new(FrameTimeDiagnosticsPlugin::FPS))
        .register_diagnostic(Diagnostic::new(FrameTimeDiagnosticsPlugin::FRAME_COUNT))
        .add_systems(
            Update,
            FrameTimeDiagnosticsPlugin::diagnostic_system.run_if(any_with_component::<FrameLog>),
        );
    }
    if !app.is_plugin_added::<EntityCountDiagnosticsPlugin>() {
        app.register_diagnostic(Diagnostic::new(EntityCountDiagnosticsPlugin::ENTITY_COUNT))
            .add_systems(
                Update,
                EntityCountDiagnosticsPlugin::diagnostic_system
                    .run_if(any_with_component::<FrameLog>),
            );
    }
    app.add_systems(
        PostUpdate,
        (
            log_frames.run_if(any_with_component::<FrameLog>),
            toggle_diagnostics.run_if(any_with_component::<ToggleDiagnostics>),
        ),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if !matches!(id, "log_diagnostics" | "enabling_disabling_diagnostic") {
        return false;
    }
    let mut panel = commands.spawn((
        ChildOf(root),
        Text::new("Waiting for frame measurements…"),
        TextFont::from_font_size(19.),
        Node {
            position_type: PositionType::Absolute,
            left: percent(6),
            top: percent(24),
            width: percent(88),
            padding: UiRect::all(px(16)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
        Pickable::IGNORE,
    ));
    if id == "log_diagnostics" {
        panel.insert(FrameLog {
            timer: Timer::new(
                LogDiagnosticsPlugin::default().wait_duration,
                TimerMode::Repeating,
            ),
            filtering: false,
            frames: false,
            entities: false,
            system: false,
        });
    } else {
        // Run Bevy's frame sampler against its own store, never disabling the
        // host's diagnostics or leaving them paused when the panel closes.
        let mut sampler = World::new();
        let mut store = DiagnosticsStore::default();
        for path in [
            FrameTimeDiagnosticsPlugin::FRAME_TIME,
            FrameTimeDiagnosticsPlugin::FPS,
            FrameTimeDiagnosticsPlugin::FRAME_COUNT,
        ] {
            store.add(Diagnostic::new(path));
        }
        sampler.insert_resource(store);
        panel.insert(ToggleDiagnostics {
            sampler,
            timer: Timer::from_seconds(10., TimerMode::Repeating),
        });
    }
    true
}

fn reading(store: &DiagnosticsStore, path: DiagnosticPath, suffix: &str) -> String {
    store
        .get_measurement(&path)
        .map(|sample| format!("{:.2}{suffix}", sample.value))
        .unwrap_or_else(|| "unavailable".into())
}

fn count(store: &DiagnosticsStore, path: DiagnosticPath) -> String {
    store
        .get_measurement(&path)
        .map(|sample| format!("{:.0}", sample.value))
        .unwrap_or_else(|| "unavailable".into())
}

fn log_frames(
    time: Res<Time<Real>>,
    store: Res<DiagnosticsStore>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut logs: Query<(&mut FrameLog, &mut Text)>,
) {
    let keys = keys.filter(|_| !blocked.is_some_and(|blocked| blocked.0));
    for (mut log, mut text) in &mut logs {
        if let Some(keys) = &keys {
            if keys.just_pressed(KeyCode::KeyQ) {
                log.filtering = !log.filtering;
            }
            if keys.just_pressed(KeyCode::Digit1) {
                log.frames = !log.frames;
            }
            if keys.just_pressed(KeyCode::Digit2) {
                log.entities = !log.entities;
            }
            if keys.just_pressed(KeyCode::Digit3) {
                log.system = !log.system;
            }
        }
        // A newly opened panel hasn't measured a frame yet. Don't display
        // counts from the previous scene while the real clock is stationary.
        if time.delta().is_zero() {
            continue;
        }
        let refresh = log.is_changed();
        let due = log.timer.tick(time.delta()).just_finished();
        if !refresh && !due {
            continue;
        }
        let mut lines = Vec::new();
        if !log.filtering || log.frames {
            lines.push(format!(
                "Frame time: {}   FPS: {}   Frame count: {}",
                reading(&store, FrameTimeDiagnosticsPlugin::FRAME_TIME, " ms"),
                reading(&store, FrameTimeDiagnosticsPlugin::FPS, ""),
                count(&store, FrameTimeDiagnosticsPlugin::FRAME_COUNT),
            ));
        }
        if !log.filtering || log.entities {
            lines.push(format!(
                "Entity count: {}",
                count(&store, EntityCountDiagnosticsPlugin::ENTITY_COUNT)
            ));
        }
        if !log.filtering || log.system {
            lines.push(format!(
                "System CPU: {}   Memory: {}\nProcess CPU: {}   Memory: {}",
                reading(&store, SystemInfo::SYSTEM_CPU_USAGE, "%"),
                reading(&store, SystemInfo::SYSTEM_MEM_USAGE, "%"),
                reading(&store, SystemInfo::PROCESS_CPU_USAGE, "%"),
                reading(&store, SystemInfo::PROCESS_MEM_USAGE, " GiB"),
            ));
        }
        let mut output = lines.join("\n");
        if output.is_empty() {
            output.push_str("No diagnostic groups selected");
        } else if due {
            info!(target: "bevy_diagnostic", "{output}");
        }
        let on = |selected| if selected { "on" } else { "off" };
        text.0 = format!(
            "[Q] Filter: {}   [1] Frames: {}   [2] Entities: {}   [3] System: {}\n{output}",
            if log.filtering {
                "on"
            } else {
                "off (show all)"
            },
            on(log.frames),
            on(log.entities),
            on(log.system),
        );
    }
}

fn toggle_diagnostics(
    time: Res<Time<Real>>,
    frame: Res<FrameCount>,
    mut panels: Query<(&mut ToggleDiagnostics, &mut Text)>,
) {
    if time.delta().is_zero() {
        return;
    }
    for (mut panel, mut text) in &mut panels {
        if panel.timer.tick(time.delta()).times_finished_this_tick() % 2 == 1 {
            let mut store = panel.sampler.resource_mut::<DiagnosticsStore>();
            for diagnostic in store.iter_mut() {
                diagnostic.is_enabled = !diagnostic.is_enabled;
            }
        }
        panel.sampler.insert_resource(*time);
        panel.sampler.insert_resource(*frame);
        panel
            .sampler
            .run_system_cached(FrameTimeDiagnosticsPlugin::diagnostic_system)
            .unwrap();
        let store = panel.sampler.resource::<DiagnosticsStore>();
        // Read retained values directly: get_measurement hides disabled diagnostics.
        let fps = store.get(&FrameTimeDiagnosticsPlugin::FPS).unwrap();
        let sampled = store.get(&FrameTimeDiagnosticsPlugin::FRAME_COUNT).unwrap();
        text.0 = format!(
            "Sampling: {}   Next toggle: {:.1} s\nLast sampled frame: {}   FPS: {}   Host frame: {}",
            if fps.is_enabled { "on" } else { "off" },
            panel.timer.remaining_secs(),
            sampled.value().map_or_else(|| "unavailable".into(), |v| format!("{v:.0}")),
            fps.value().map_or_else(|| "unavailable".into(), |v| format!("{v:.2}")),
            frame.0,
        );
    }
}

pub(super) fn run(id: &str) -> Option<String> {
    Some(match id {
        "custom_diagnostic" => custom_diagnostic(),
        _ => return None,
    })
}

fn local_schedules(app: &mut App) {
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
}

const ITERATIONS: DiagnosticPath = DiagnosticPath::const_new("system_iteration_count");

fn custom_diagnostic() -> String {
    let mut app = App::new();
    app.register_diagnostic(Diagnostic::new(ITERATIONS).with_suffix(" iterations"))
        .add_systems(
            Update,
            |mut diagnostics: Diagnostics, mut runs: Local<u32>| {
                *runs += 1;
                diagnostics.add_measurement(&ITERATIONS, || f64::from(*runs));
            },
        );
    local_schedules(&mut app);
    for _ in 0..3 {
        app.update();
    }
    let store = app.world().resource::<DiagnosticsStore>();
    let diagnostic = store.get(&ITERATIONS).unwrap();
    format!(
        "Iterations: {:?}; average: {}",
        diagnostic.values().copied().collect::<Vec<_>>(),
        diagnostic.average().unwrap()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::diagnostic::FrameCountPlugin;
    use std::time::Duration;

    fn live(id: &str) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .add_plugins(FrameCountPlugin);
        plugin(&mut app);
        local_schedules(&mut app);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        (app, root)
    }

    fn tick(app: &mut App, ms: u64) {
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_millis(ms));
        app.update();
    }

    #[test]
    fn a_stopped_clock_never_publishes_unmeasured_host_frames() {
        for id in ["log_diagnostics", "enabling_disabling_diagnostic"] {
            let (mut app, root) = live(id);
            let panel = app.world().get::<Children>(root).unwrap()[0];
            let initial = app.world().get::<Text>(panel).unwrap().0.clone();
            tick(&mut app, 0);
            tick(&mut app, 0);
            assert_eq!(app.world().get::<Text>(panel).unwrap().0, initial);
            tick(&mut app, 1000);
            let measured = app.world().get::<Text>(panel).unwrap().0.clone();
            assert_ne!(measured, initial);
            tick(&mut app, 0);
            assert_eq!(app.world().get::<Text>(panel).unwrap().0, measured);
        }
    }

    #[test]
    fn diagnostics_record_only_while_enabled() {
        assert!(custom_diagnostic().contains("[1.0, 2.0, 3.0]"));
        let (mut app, root) = live("enabling_disabling_diagnostic");
        let panel = app.world().get::<Children>(root).unwrap()[0];
        let mut samples = Vec::new();
        for (ms, enabled) in [(20, true), (9980, false), (10000, true)] {
            tick(&mut app, ms);
            let state = app.world().get::<ToggleDiagnostics>(panel).unwrap();
            let store = state.sampler.resource::<DiagnosticsStore>();
            assert!(store.iter().all(|d| d.is_enabled == enabled));
            let fps = store.get(&FrameTimeDiagnosticsPlugin::FPS).unwrap();
            samples.push(fps.values().count());
            let host = app.world().resource::<DiagnosticsStore>();
            assert!(host.iter().all(|d| d.is_enabled && d.value().is_none()));
            if !enabled {
                let text = &app.world().get::<Text>(panel).unwrap().0;
                assert!(text.contains("Sampling: off"));
                assert!(text.contains("Last sampled frame: 0   FPS: 50.00   Host frame: 1"));
            }
        }
        assert_eq!(samples, [1, 1, 2]);
        app.world_mut().despawn(root);
        tick(&mut app, 20);
        assert!(app.world().get::<ToggleDiagnostics>(panel).is_none());
    }

    use bevy::log::{
        tracing::{field::Field, Event, Subscriber},
        tracing_subscriber::{layer::Context, prelude::*, registry, Layer},
    };
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<String>>>);

    impl<S: Subscriber> Layer<S> for Lines {
        fn on_event(&self, event: &Event, _: Context<S>) {
            if event.metadata().target() == "bevy_diagnostic" {
                event.record(&mut |field: &Field, value: &dyn std::fmt::Debug| {
                    if field.name() == "message" {
                        self.0.lock().unwrap().push(format!("{value:?}"));
                    }
                });
            }
        }
    }

    #[test]
    fn log_diagnostics_tracks_live_frames_only_while_open() {
        let (mut app, root) = live("log_diagnostics");
        let lines = Lines::default();
        let _guard = registry().with(lines.clone()).set_default();
        tick(&mut app, 0);
        tick(&mut app, 980);
        tick(&mut app, 0);
        assert!(lines.0.lock().unwrap().is_empty());
        tick(&mut app, 20);
        assert_eq!(lines.0.lock().unwrap().len(), 1);
        tick(&mut app, 0);
        tick(&mut app, 990);
        assert_eq!(lines.0.lock().unwrap().len(), 1);
        tick(&mut app, 10);
        app.world_mut().despawn(root);
        tick(&mut app, 1000);
        let events = lines.0.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert!(events[0].starts_with("Frame time: 20.00 ms   FPS: 50.00   Frame count: 3"));
        assert!(events[1].starts_with("Frame time: 10.00 ms   FPS: 100.00   Frame count: 6"));
        assert!(events[1].contains("Entity count: "));
        assert!(events[1].contains("System CPU: unavailable"));
    }

    #[test]
    fn log_filters_are_local_and_respect_blocked_controls() {
        use bevy::diagnostic::DiagnosticMeasurement;
        use KeyCode::*;

        let (mut app, root) = live("log_diagnostics");
        let lines = Lines::default();
        let _guard = registry().with(lines.clone()).set_default();
        let panel = app.world().get::<Children>(root).unwrap()[0];
        let mut cpu = Diagnostic::new(SystemInfo::SYSTEM_CPU_USAGE);
        cpu.add_measurement(DiagnosticMeasurement {
            time: bevy::platform::time::Instant::now(),
            value: 12.5,
        });
        app.world_mut().resource_mut::<DiagnosticsStore>().add(cpu);
        let press = |app: &mut App, keys: &[KeyCode], blocked| {
            let mut input = ButtonInput::default();
            for &key in keys {
                input.press(key);
            }
            app.insert_resource(input)
                .insert_resource(ControlsBlocked(blocked));
            tick(app, 1000);
            app.world().get::<Text>(panel).unwrap().0.clone()
        };

        let all = press(&mut app, &[KeyQ, Digit1, Digit2, Digit3], true);
        assert!(all.contains("Filter: off (show all)"));
        assert!(all.contains("Frames: off   [2] Entities: off   [3] System: off"));
        assert!(all.contains("System CPU: 12.50%   Memory: unavailable"));
        assert!(press(&mut app, &[KeyQ], false).contains("No diagnostic groups selected"));
        assert_eq!(lines.0.lock().unwrap().len(), 1);
        press(&mut app, &[Digit1], false);
        press(&mut app, &[Digit1, Digit2], false);
        press(&mut app, &[Digit2, Digit3], false);
        press(&mut app, &[KeyQ, Digit1], false);
        press(&mut app, &[KeyQ], false);
        let events = lines.0.lock().unwrap();
        assert_eq!(events.len(), 6);
        assert!(events[1].starts_with("Frame time: "));
        assert!(!events[1].contains('\n'));
        assert_eq!(
            events[2],
            format!("Entity count: {}", app.world().entities().count_spawned())
        );
        assert_eq!(
            events[3],
            "System CPU: 12.50%   Memory: unavailable\nProcess CPU: unavailable   Memory: unavailable"
        );
        assert!(events[4].contains("Entity count: "));
        assert!(events[5].contains("Frame time: "));
        assert!(events[5].contains("System CPU: "));
        assert!(!events[5].contains("Entity count: "));
    }

    #[test]
    fn unknown_route_returns_none() {
        assert_eq!(run("unknown"), None);
    }
}
