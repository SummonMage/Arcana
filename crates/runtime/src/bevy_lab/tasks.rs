//! Live frame diagnostics and isolated state, diagnostic and task examples.
use bevy::{
    diagnostic::{
        Diagnostic, DiagnosticPath, Diagnostics, DiagnosticsStore, FrameCountPlugin,
        FrameTimeDiagnosticsPlugin, LogDiagnosticsPlugin, RegisterDiagnostic,
    },
    ecs::{
        schedule::{ScheduleLabel, Schedules, SingleThreadedExecutor},
        world::CommandQueue,
    },
    prelude::*,
    state::app::StatesPlugin,
    tasks::TaskPoolBuilder,
};
use std::{sync::mpsc, thread, time::Duration};

#[derive(Component)]
struct FrameLog(Timer);

pub(super) fn plugin(app: &mut App) {
    // Use Bevy's sampler, but only while the lab is open. A global log plugin
    // would keep logging the host's diagnostics after the scene is closed.
    if !app.is_plugin_added::<FrameTimeDiagnosticsPlugin>() {
        app.register_diagnostic(
            Diagnostic::new(FrameTimeDiagnosticsPlugin::FRAME_TIME).with_suffix("ms"),
        )
        .register_diagnostic(Diagnostic::new(FrameTimeDiagnosticsPlugin::FPS))
        .add_systems(
            Update,
            FrameTimeDiagnosticsPlugin::diagnostic_system.run_if(any_with_component::<FrameLog>),
        );
    }
    app.add_systems(
        PostUpdate,
        log_frames.run_if(any_with_component::<FrameLog>),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "log_diagnostics" {
        return false;
    }
    commands.spawn((
        ChildOf(root),
        FrameLog(Timer::new(
            LogDiagnosticsPlugin::default().wait_duration,
            TimerMode::Repeating,
        )),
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
    true
}

fn log_frames(
    time: Res<Time<Real>>,
    store: Res<DiagnosticsStore>,
    mut logs: Query<(&mut FrameLog, &mut Text)>,
) {
    if time.delta().is_zero() {
        return;
    }
    for (mut log, mut text) in &mut logs {
        if !log.0.tick(time.delta()).just_finished() {
            continue;
        }
        let (Some(ms), Some(fps)) = (
            store.get_measurement(&FrameTimeDiagnosticsPlugin::FRAME_TIME),
            store.get_measurement(&FrameTimeDiagnosticsPlugin::FPS),
        ) else {
            continue;
        };
        text.0 = format!("Frame time: {:.2} ms   FPS: {:.2}", ms.value, fps.value);
        info!(target: "bevy_diagnostic", "{}", text.0);
    }
}

pub(super) fn run(id: &str) -> Option<String> {
    Some(match id {
        "states" => states(),
        "sub_states" => sub_states(),
        "computed_states" => computed_states(),
        "custom_transitions" => custom_transitions(),
        "enabling_disabling_diagnostic" => toggle_diagnostics(),
        "custom_diagnostic" => custom_diagnostic(),
        "async_compute" => async_compute(),
        "async_channel_pattern" => async_channel(),
        "external_source_external_thread" => external_thread(),
        _ => return None,
    })
}

fn local_schedules(app: &mut App) {
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
}

#[derive(States, Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
enum Screen {
    #[default]
    Menu,
    Game,
}

fn state_app() -> App {
    let mut app = App::new();
    app.add_plugins(StatesPlugin).init_state::<Screen>();
    app
}

fn switch(app: &mut App, screen: Screen) {
    app.world_mut()
        .resource_mut::<NextState<Screen>>()
        .set_if_different(screen);
    app.update();
}

fn states() -> String {
    let mut app = state_app();
    app.add_systems(OnEnter(Screen::Menu), |mut commands: Commands| {
        commands.spawn(DespawnOnExit(Screen::Menu));
    });
    local_schedules(&mut app);
    let mut menu = app.world_mut().query::<&DespawnOnExit<Screen>>();
    app.update();
    let start = *app.world().resource::<State<Screen>>().get();
    let before = menu.iter(app.world()).count();
    switch(&mut app, Screen::Game);
    let end = app.world().resource::<State<Screen>>().get();
    let after = menu.iter(app.world()).count();
    format!("{start:?} → {end:?}; menu entities: {before} → {after}")
}

#[derive(SubStates, Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
#[source(Screen = Screen::Game)]
enum Play {
    #[default]
    Running,
    Paused,
}

fn sub_states() -> String {
    let mut app = state_app();
    app.add_sub_state::<Play>();
    local_schedules(&mut app);
    let play = |app: &App| app.world().get_resource::<State<Play>>().map(|s| *s.get());
    app.update();
    let menu = play(&app);
    switch(&mut app, Screen::Game);
    let game = play(&app);
    app.world_mut()
        .resource_mut::<NextState<Play>>()
        .set(Play::Paused);
    app.update();
    let paused = play(&app);
    switch(&mut app, Screen::Menu);
    format!("Play: {menu:?} → {game:?} → {paused:?} → {:?}", play(&app))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct InGame;

impl ComputedStates for InGame {
    type SourceStates = Screen;

    fn compute(screen: Screen) -> Option<Self> {
        (screen == Screen::Game).then_some(Self)
    }
}

fn computed_states() -> String {
    let mut app = state_app();
    app.add_computed_state::<InGame>();
    local_schedules(&mut app);
    let active = |app: &App| app.world().contains_resource::<State<InGame>>();
    app.update();
    let menu = active(&app);
    switch(&mut app, Screen::Game);
    let game = active(&app);
    switch(&mut app, Screen::Menu);
    format!("InGame: {menu} → {game} → {}", active(&app))
}

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct Reenter(Screen);

#[derive(Resource, Default)]
struct Entries {
    normal: usize,
    including_repeats: usize,
}

fn custom_transitions() -> String {
    let mut app = state_app();
    app.init_resource::<Entries>()
        .add_systems(OnEnter(Screen::Game), |mut entries: ResMut<Entries>| {
            entries.normal += 1;
        })
        .add_systems(Reenter(Screen::Game), |mut entries: ResMut<Entries>| {
            entries.including_repeats += 1;
        })
        .add_systems(
            StateTransition,
            last_transition::<Screen>
                .pipe(run_reenter)
                .in_set(EnterSchedules::<Screen>::default()),
        );
    local_schedules(&mut app);
    app.update();
    switch(&mut app, Screen::Game);
    switch(&mut app, Screen::Game);
    let counts = app.world().resource::<Entries>();
    format!(
        "Game entries: OnEnter {}, Reenter {}",
        counts.normal, counts.including_repeats
    )
}

fn run_reenter(transition: In<Option<StateTransitionEvent<Screen>>>, world: &mut World) {
    if let Some(entered) = transition.0.and_then(|event| event.entered) {
        let _ = world.try_run_schedule(Reenter(entered));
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

fn toggle_diagnostics() -> String {
    // A controlled input clock, not a measurement of the editor's frame rate.
    let step = Duration::from_millis(20);
    let mut app = App::new();
    app.init_resource::<Time<Real>>()
        .add_plugins((FrameCountPlugin, FrameTimeDiagnosticsPlugin::default()));
    local_schedules(&mut app);
    let mut samples = Vec::new();
    for enabled in [true, false, true] {
        let mut store = app.world_mut().resource_mut::<DiagnosticsStore>();
        for diagnostic in store.iter_mut() {
            diagnostic.is_enabled = enabled;
        }
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(step);
        app.update();
        let store = app.world().resource::<DiagnosticsStore>();
        let fps = store.get(&FrameTimeDiagnosticsPlugin::FPS).unwrap();
        samples.push(fps.values().count());
    }
    format!("FPS samples (on/off/on): {samples:?}")
}

fn async_compute() -> String {
    let mut world = World::new();
    let entity = world.spawn_empty().id();
    // Local pool, no AsyncComputeTaskPool initialization or detached work.
    let pool = TaskPoolBuilder::new().num_threads(1).build();
    let queues = pool.scope(|scope| {
        scope.spawn(async move {
            let offset = Vec3::new(3., 0., 4.).normalize();
            let mut queue = CommandQueue::default();
            queue.push(move |world: &mut World| {
                world
                    .entity_mut(entity)
                    .insert(Transform::from_translation(offset));
            });
            queue
        });
    });
    for mut queue in queues {
        queue.apply(&mut world);
    }
    let offset = world.get::<Transform>(entity).unwrap().translation;
    format!(
        "CommandQueue applied: ({:.2}, {:.2}, {:.2})",
        offset.x, offset.y, offset.z
    )
}

fn async_channel() -> String {
    let pool = TaskPoolBuilder::new().num_threads(1).build();
    let (tx, rx) = mpsc::channel();
    pool.scope(|scope| {
        for x in -1..=1 {
            let tx = tx.clone();
            scope.spawn(async move {
                let _ = tx.send(Transform::from_xyz(x as f32, 0.5, 0.));
            });
        }
    });
    let mut world = World::new();
    for transform in rx.try_iter() {
        world.spawn(transform);
    }
    let mut positions: Vec<_> = world
        .query::<&Transform>()
        .iter(&world)
        .map(|t| t.translation.x)
        .collect();
    positions.sort_by(f32::total_cmp);
    format!(
        "Channel → {} transforms; x = {positions:?}",
        positions.len()
    )
}

#[derive(Message)]
struct Sample(u32);

#[derive(Resource, Default)]
struct Received(Vec<u32>);

fn external_thread() -> String {
    let (tx, rx) = mpsc::channel();
    let worker = thread::Builder::new().spawn(move || {
        for value in 1..=3 {
            let _ = tx.send(value * value);
        }
    });
    match worker {
        Err(error) => return format!("Producer failed to start: {error}"),
        Ok(handle) => {
            if handle.join().is_err() {
                return "Producer failed".into();
            }
        }
    }
    let mut app = App::new();
    app.add_message::<Sample>()
        .init_resource::<Received>()
        .add_systems(
            Update,
            |mut reader: MessageReader<Sample>, mut output: ResMut<Received>| {
                output.0.extend(reader.read().map(|sample| sample.0));
            },
        );
    local_schedules(&mut app);
    app.world_mut()
        .write_message_batch(rx.try_iter().map(Sample));
    app.update();
    format!(
        "Thread → MessageReader: {:?}",
        app.world().resource::<Received>().0
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_lifetimes_and_reentry() {
        assert_eq!(states(), "Menu → Game; menu entities: 1 → 0");
        assert_eq!(
            sub_states(),
            "Play: None → Some(Running) → Some(Paused) → None"
        );
        assert_eq!(computed_states(), "InGame: false → true → false");
        assert_eq!(custom_transitions(), "Game entries: OnEnter 1, Reenter 2");
    }

    #[test]
    fn diagnostics_record_only_while_enabled() {
        assert!(custom_diagnostic().contains("[1.0, 2.0, 3.0]"));
        assert!(toggle_diagnostics().ends_with("[1, 1, 2]"));
    }

    #[test]
    fn log_diagnostics_tracks_live_frames_only_while_open() {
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

        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .add_plugins(FrameCountPlugin);
        plugin(&mut app);
        local_schedules(&mut app);
        let lines = Lines::default();
        let _guard = registry().with(lines.clone()).set_default();
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(spawn("log_diagnostics", root, &mut world.commands()));
        world.flush();
        let tick = |app: &mut App, ms| {
            app.world_mut()
                .resource_mut::<Time<Real>>()
                .advance_by(Duration::from_millis(ms));
            app.update();
        };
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
        assert_eq!(
            *lines.0.lock().unwrap(),
            [
                "Frame time: 20.00 ms   FPS: 50.00",
                "Frame time: 10.00 ms   FPS: 100.00",
            ]
        );
    }

    #[test]
    fn finite_producers_apply_all_results() {
        assert!(async_compute().ends_with("(0.60, 0.00, 0.80)"));
        assert!(async_channel().ends_with("[-1.0, 0.0, 1.0]"));
        assert!(external_thread().ends_with("[1, 4, 9]"));
        assert_eq!(run("unknown"), None);
    }
}
