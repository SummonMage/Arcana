use crate::bevy_controls::{self, ControlsBlocked};
use bevy::{
    ecs::{
        schedule::SingleThreadedExecutor,
        system::{RunSystemError, RunSystemOnce, SystemParam},
    },
    input::common_conditions::input_just_pressed,
    prelude::*,
    state::{
        state::{setup_state_transitions_in_world, FreelyMutableState},
        state_scoped::despawn_entities_on_exit_state,
    },
    time::{check_delayed_command_queues, DelayedCommandsExt},
};
use std::time::Duration;

pub(super) fn run(id: &str) -> Option<String> {
    Some(match id {
        "relationships" => relationships(),
        "removal_detection" => removal_detection(),
        "fallible_params" => fallible_params(),
        "error_handling" => error_handling(),
        "startup_system" => startup_system(),
        "delayed_commands" => delayed_commands(),
        "system_piping" => system_piping(),
        "state_scoped" => state_scoped(),
        "system_closure" => system_closure(),
        "system_param" => system_param(),
        "nondeterministic_system_order" => system_order(),
        "observers" => observers(),
        "observer_propagation" => observer_propagation(),
        "contiguous_query" => contiguous_query(),
        _ => return None,
    })
}

#[derive(Component)]
struct Drone;

#[derive(Resource, Default)]
struct Count(usize);

fn local_schedule() -> Schedule {
    let mut schedule = Schedule::default();
    schedule.set_executor(SingleThreadedExecutor::new());
    schedule
}

fn relationships() -> String {
    #[derive(Component)]
    #[relationship(relationship_target = TrackedBy)]
    struct Tracks(Entity);

    #[derive(Component)]
    #[relationship_target(relationship = Tracks)]
    struct TrackedBy(Vec<Entity>);

    let mut world = World::new();
    let a = world.spawn_empty().id();
    let b = world.spawn_empty().id();
    let scout = world.spawn((Drone, Tracks(a))).id();
    world.spawn((Drone, Tracks(a)));
    let before = world.get::<TrackedBy>(a).unwrap().0.len();
    world.entity_mut(scout).insert(Tracks(b));
    let left = &world.get::<TrackedBy>(a).unwrap().0;
    let right = &world.get::<TrackedBy>(b).unwrap().0;
    assert_eq!(before, 2);
    assert!(!left.contains(&scout));
    assert_eq!(right.as_slice(), &[scout]);
    format!(
        "Drones tracking A: {before} → {}; B: {}",
        left.len(),
        right.len()
    )
}

fn removal_detection() -> String {
    #[derive(Component)]
    struct Shield;

    let mut world = World::new();
    let drone = world.spawn((Drone, Shield)).id();
    world.entity_mut(drone).remove::<Shield>();
    let removed = world
        .run_system_once(|mut lost: RemovedComponents<Shield>| lost.read().collect::<Vec<_>>())
        .unwrap();
    let alive = world.get::<Drone>(drone).is_some();
    assert_eq!(removed, [drone]);
    assert!(alive);
    format!(
        "Shield removals: {}; drone still alive: {alive}",
        removed.len()
    )
}

#[derive(Component)]
struct InputCounter {
    delay: Timer,
    inputs: u32,
}

pub(super) fn plugin(app: &mut App) {
    let pressed = input_just_pressed(KeyCode::Space)
        .or_else(input_just_pressed(KeyCode::Enter))
        .or_else(|mouse: Option<Res<ButtonInput<MouseButton>>>| {
            mouse.is_some_and(|m| m.any_just_pressed([MouseButton::Left, MouseButton::Right]))
        })
        .or_else(|touches: Option<Res<Touches>>| touches.is_some_and(|t| t.any_just_pressed()));
    app.add_systems(
        Update,
        (
            tick_delay,
            count_inputs.run_if(input_ready.and_then(pressed)),
        )
            .chain()
            .after(bevy_controls::update)
            .run_if(any_with_component::<InputCounter>),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "run_conditions" {
        return false;
    }
    commands.spawn((
        super::ecs_a::ecs_panel(root, "Waiting two seconds…\nInputs: 0"),
        InputCounter {
            delay: Timer::from_seconds(2.0, TimerMode::Once),
            inputs: 0,
        },
    ));
    true
}

fn tick_delay(time: Res<Time>, mut panels: Query<(&mut InputCounter, &mut Text)>) {
    for (mut counter, mut text) in &mut panels {
        if !counter.delay.is_finished() && counter.delay.tick(time.delta()).just_finished() {
            text.0 = "Ready\nInputs: 0".into();
            info!("Two seconds elapsed. Accepting inputs.");
        }
    }
}

fn input_ready(blocked: Option<Res<ControlsBlocked>>, counters: Query<&InputCounter>) -> bool {
    !blocked.is_some_and(|blocked| blocked.0)
        && counters.iter().any(|counter| counter.delay.is_finished())
}

fn count_inputs(mut panels: Query<(&mut InputCounter, &mut Text)>) {
    for (mut counter, mut text) in &mut panels {
        if counter.delay.is_finished() {
            counter.inputs += 1;
            info!("Input counter: {}", counter.inputs);
            text.0 = format!("Ready\nInputs: {}", counter.inputs);
        }
    }
}

fn fallible_params() -> String {
    fn locate(drone: Single<Entity, With<Drone>>) -> Entity {
        *drone
    }

    let mut world = World::new();
    let outcomes = [0, 1, 2].map(|n| {
        if n > 0 {
            world.spawn(Drone);
        }
        match world.run_system_once(locate) {
            Ok(_) => "ran",
            Err(RunSystemError::Skipped(_)) => "skipped",
            Err(error) => panic!("Unexpected Single failure: {error:?}"),
        }
    });
    assert_eq!(outcomes, ["skipped", "ran", "skipped"]);
    format!("Single (0 / 1 / 2 drones): {}", outcomes.join(" / "))
}

fn error_handling() -> String {
    fn launch(fuel: Res<Count>) -> Result {
        if fuel.0 == 0 {
            return Err("empty fuel tank".into());
        }
        Ok(())
    }

    let mut world = World::new();
    world.init_resource::<Count>();
    let first: Result<(), RunSystemError> = world.run_system_once(launch);
    let Err(RunSystemError::Failed(reason)) = first else {
        panic!("Launch should fail without fuel");
    };
    world.resource_mut::<Count>().0 = 1;
    let retry: Result<(), RunSystemError> = world.run_system_once(launch);
    assert!(retry.is_ok());
    format!("Launch: {reason}; refueled retry: {retry:?}")
}

fn startup_system() -> String {
    #[derive(Resource, Default)]
    struct Frames {
        startup: usize,
        update: usize,
    }

    let mut app = App::new();
    app.init_resource::<Frames>()
        .add_systems(Startup, |mut f: ResMut<Frames>| f.startup += 1)
        .add_systems(Update, |mut f: ResMut<Frames>| f.update += 1);
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
    for _ in 0..3 {
        app.update();
    }
    let f = app.world().resource::<Frames>();
    assert_eq!((f.startup, f.update), (1, 3));
    format!("Startup: {} run; Update: {} runs", f.startup, f.update)
}

fn delayed_commands() -> String {
    let mut world = World::new();
    world.init_resource::<Time>();
    world
        .run_system_once(|mut commands: Commands| {
            commands.delayed().secs(1.0).spawn(Drone);
        })
        .unwrap();
    let mut drones = world.query::<&Drone>();
    let counts = [0, 500, 500].map(|ms| {
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(ms));
        world.run_system_once(check_delayed_command_queues).unwrap();
        drones.iter(&world).count()
    });
    assert_eq!(counts, [0, 0, 1]);
    format!("Drones at 0 / 500 / 1000 ms: {counts:?}")
}

#[derive(Component)]
struct Signal(u32);

fn system_piping() -> String {
    fn sample(values: Query<&Signal>) -> u32 {
        values.iter().map(|value| value.0).sum()
    }
    fn amplify(In(total): In<u32>) -> (u32, u32) {
        (total, total * 3)
    }

    let mut world = World::new();
    world.spawn_batch([Signal(3), Signal(8)]);
    let (raw, scaled) = world.run_system_once(sample.pipe(amplify)).unwrap();
    assert_eq!((raw, scaled), (11, 33));
    format!("Sensor sum {raw} → In<u32> × 3 → {scaled}")
}

fn state_scoped() -> String {
    #[derive(States, Clone, Debug, Hash, PartialEq, Eq)]
    enum Screen {
        Menu,
        Flight,
    }

    let mut world = World::new();
    world.init_resource::<Messages<StateTransitionEvent<Screen>>>();
    world.insert_resource(State::new(Screen::Menu));
    world.insert_resource(NextState::Pending(Screen::Flight));
    setup_state_transitions_in_world(&mut world);
    world.schedule_scope(StateTransition, |_, schedule| {
        schedule.set_executor(SingleThreadedExecutor::new());
        Screen::register_state(schedule);
    });
    let menu = world.spawn(DespawnOnExit(Screen::Menu)).id();
    let drone = world.spawn(Drone).id();
    world.run_schedule(StateTransition);
    world
        .run_system_once(despawn_entities_on_exit_state::<Screen>)
        .unwrap();
    let screen = world.resource::<State<Screen>>().get();
    let menu_alive = world.get_entity(menu).is_ok();
    let drone_alive = world.get_entity(drone).is_ok();
    assert_eq!(*screen, Screen::Flight);
    assert!(!menu_alive && drone_alive);
    format!("{screen:?} | menu alive: {menu_alive}; drone alive: {drone_alive}")
}

fn system_closure() -> String {
    let mut world = World::new();
    world.init_resource::<Count>();
    let mut schedule = local_schedule();
    let mut next = 1;
    schedule.add_systems(move |mut output: ResMut<Count>| {
        output.0 = next;
        next *= 2;
    });
    let sequence = [(); 4].map(|_| {
        schedule.run(&mut world);
        world.resource::<Count>().0
    });
    assert_eq!(sequence, [1, 2, 4, 8]);
    format!("Captured value over four runs: {sequence:?}")
}

fn system_param() -> String {
    #[derive(SystemParam)]
    struct Fleet<'w, 's> {
        drones: Query<'w, 's, (), With<Drone>>,
        count: ResMut<'w, Count>,
    }

    let mut world = World::new();
    world.init_resource::<Count>();
    world.spawn_batch([Drone, Drone, Drone]);
    world.spawn(Signal(5));
    world
        .run_system_once(|mut fleet: Fleet| fleet.count.0 = fleet.drones.iter().count())
        .unwrap();
    let count = world.resource::<Count>().0;
    assert_eq!(count, 3);
    format!("Fleet parameter counted {count} drones, excluding the sensor")
}

fn system_order() -> String {
    fn increment(mut count: ResMut<Count>) {
        count.0 += 1;
    }
    fn double(mut count: ResMut<Count>) {
        count.0 *= 2;
    }

    let mut world = World::new();
    let [unordered, ordered] = [false, true].map(|chain| {
        world.insert_resource(Count(1));
        let mut schedule = local_schedule();
        if chain {
            schedule.add_systems((increment, double).chain());
        } else {
            schedule.add_systems((increment, double));
        }
        schedule.run(&mut world);
        (
            schedule.graph().conflicting_systems().len(),
            world.resource::<Count>().0,
        )
    });
    assert_eq!(unordered.0, 1);
    assert!(matches!(unordered.1, 3 | 4));
    assert_eq!(ordered, (0, 4));
    format!("(Conflicts, value) unordered: {unordered:?}; +1 then ×2: {ordered:?}")
}

fn observers() -> String {
    #[derive(EntityEvent)]
    struct Ping {
        entity: Entity,
    }
    #[derive(Resource, Default)]
    struct Hits {
        global: usize,
        local: usize,
    }

    let mut world = World::new();
    world.init_resource::<Hits>();
    world.add_observer(|_: On<Ping>, mut hits: ResMut<Hits>| hits.global += 1);
    let a = world
        .spawn(Drone)
        .observe(|_: On<Ping>, mut hits: ResMut<Hits>| hits.local += 1)
        .id();
    let b = world.spawn(Drone).id();
    world.flush();
    for entity in [a, b] {
        world.trigger(Ping { entity });
    }
    let hits = world.resource::<Hits>();
    assert_eq!((hits.global, hits.local), (2, 1));
    format!(
        "Pings heard globally: {}; on A only: {}",
        hits.global, hits.local
    )
}

fn observer_propagation() -> String {
    #[derive(EntityEvent)]
    #[entity_event(propagate, auto_propagate)]
    struct Impact {
        entity: Entity,
        damage: usize,
    }

    let mut world = World::new();
    world.insert_resource(Count(10));
    let hull = world
        .spawn(Drone)
        .observe(|hit: On<Impact>, mut health: ResMut<Count>| health.0 -= hit.damage)
        .id();
    let shield = world
        .spawn(ChildOf(hull))
        .observe(|mut hit: On<Impact>| {
            if hit.damage <= 3 {
                hit.propagate(false);
            } else {
                hit.damage -= 3;
            }
        })
        .id();
    world.flush();
    let health = [2, 7].map(|damage| {
        world.trigger(Impact {
            entity: shield,
            damage,
        });
        world.resource::<Count>().0
    });
    assert_eq!(health, [10, 6]);
    format!("Shield blocks 3 per hit; hull HP after hits 2 and 7: {health:?}")
}

fn contiguous_query() -> String {
    #[derive(Component)]
    struct Gain(u32);

    let mut world = World::new();
    world.spawn_batch([(Signal(2), Gain(3)), (Signal(4), Gain(2))]);
    world.spawn((Drone, Signal(5), Gain(4)));
    let slices = world
        .run_system_once(|mut channels: Query<(&mut Signal, &Gain)>| {
            let mut slices = 0;
            for (mut values, gains) in channels.contiguous_iter_mut().unwrap() {
                assert_eq!(values.len(), gains.len());
                for (signal, gain) in values.iter_mut().zip(gains) {
                    signal.0 *= gain.0;
                }
                slices += 1;
            }
            slices
        })
        .unwrap();
    let total: u32 = world.query::<&Signal>().iter(&world).map(|s| s.0).sum();
    assert_eq!((slices, total), (2, 34));
    format!("{slices} contiguous batches; amplified signal total: {total}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(app: &mut App, key: Option<KeyCode>) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.clear();
        if let Some(key) = key {
            keys.release(key);
            keys.press(key);
        }
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(1));
        app.update();
    }

    #[test]
    fn gate_and_input_edges_are_scoped_to_the_panel() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("run_conditions", root, &mut world.commands()));
        world.flush();
        let panel = world.get::<Children>(root).unwrap()[0];
        let inputs = |app: &App| app.world().get::<InputCounter>(panel).unwrap().inputs;
        frame(&mut app, Some(KeyCode::Space));
        assert_eq!(inputs(&app), 0);
        frame(&mut app, None); // Holding Space through the gate is not a new press.
        assert_eq!(inputs(&app), 0);
        frame(&mut app, Some(KeyCode::Space));
        frame(&mut app, None);
        assert_eq!(inputs(&app), 1);

        app.insert_resource(ControlsBlocked(true));
        frame(&mut app, Some(KeyCode::Enter));
        app.insert_resource(ControlsBlocked(false));
        frame(&mut app, None);
        assert_eq!(inputs(&app), 1);
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(inputs(&app), 2);
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        frame(&mut app, None);
        assert_eq!(inputs(&app), 3);

        let world = app.world_mut();
        world.despawn(root);
        assert!(world.get::<InputCounter>(panel).is_none());
        let root = world.spawn(Node::default()).id();
        assert!(spawn("run_conditions", root, &mut world.commands()));
        world.flush();
        let panel = world.get::<Children>(root).unwrap()[0];
        frame(&mut app, Some(KeyCode::Space));
        assert_eq!(app.world().get::<InputCounter>(panel).unwrap().inputs, 0);
    }
}
