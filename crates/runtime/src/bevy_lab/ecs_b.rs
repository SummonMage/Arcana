use crate::bevy_controls::{self, ControlsBlocked};
use bevy::{
    ecs::{
        schedule::SingleThreadedExecutor,
        system::{RunSystemError, RunSystemOnce, SystemParam},
    },
    input::common_conditions::input_just_pressed,
    prelude::*,
};

pub(super) fn run(id: &str) -> Option<String> {
    Some(match id {
        "relationships" => relationships(),
        "error_handling" => error_handling(),
        "startup_system" => startup_system(),
        "system_piping" => system_piping(),
        "system_closure" => system_closure(),
        "system_param" => system_param(),
        "nondeterministic_system_order" => system_order(),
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
    let scout = world.spawn((Drone, Name::new("Scout"), Tracks(a))).id();
    let guard = world.spawn((Drone, Name::new("Guard"), Tracks(a))).id();
    let followers = |world: &World, target| {
        world
            .get::<TrackedBy>(target)
            .unwrap()
            .0
            .iter()
            .map(|&id| world.get::<Name>(id).unwrap().as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let before = followers(&world, a);
    world.entity_mut(scout).insert(Tracks(b));
    assert_eq!(world.get::<TrackedBy>(a).unwrap().0, [guard]);
    assert_eq!(world.get::<TrackedBy>(b).unwrap().0, [scout]);
    format!(
        "Before: A ← {before}\nAfter: A ← {}; B ← {}",
        followers(&world, a),
        followers(&world, b)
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
    struct Frames(Vec<&'static str>);

    let mut app = App::new();
    app.init_resource::<Frames>()
        .add_systems(Startup, |mut f: ResMut<Frames>| f.0.push("Startup"))
        .add_systems(Update, |mut f: ResMut<Frames>| f.0.push("Update"));
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
    for _ in 0..3 {
        app.update();
    }
    app.world().resource::<Frames>().0.join(" → ")
}

fn system_piping() -> String {
    use std::num::ParseIntError;

    #[derive(Resource)]
    struct InputText(String);
    fn parse(input: Res<InputText>) -> Result<usize, ParseIntError> {
        input.0.parse()
    }
    fn handle(In(result): In<Result<usize, ParseIntError>>) -> String {
        match result {
            Ok(value) => format!("parsed {value}"),
            Err(error) => format!("handled parse error: {error}"),
        }
    }

    let mut world = World::new();
    let parser = world.register_system(parse.pipe(handle));
    ["42", "not a number"]
        .map(|text| {
            world.insert_resource(InputText(text.to_owned()));
            let outcome = world.run_system(parser).unwrap();
            format!("{text:?} → {outcome}")
        })
        .join("\n")
}

fn system_closure() -> String {
    #[derive(Resource, Default)]
    struct Readings(Vec<(usize, usize)>);

    let mut app = App::new();
    let mut next = 1;
    app.init_resource::<Count>()
        .init_resource::<Readings>()
        .add_systems(
            Update,
            move |mut round: ResMut<Count>, mut readings: ResMut<Readings>| {
                round.0 += 1;
                readings.0.push((round.0, next));
                next *= 2;
            },
        );
    for _ in 0..4 {
        app.update();
    }
    let sequence = &app.world().resource::<Readings>().0;
    format!("(ECS round, captured value): {sequence:?}")
}

fn system_param() -> String {
    #[derive(Component)]
    struct Player;
    #[derive(SystemParam)]
    struct Census<'w, 's> {
        players: Query<'w, 's, (), With<Player>>,
        count: ResMut<'w, Count>,
    }

    let mut world = World::new();
    world.init_resource::<Count>();
    world.spawn_batch([Player, Player, Player]);
    world.spawn(Drone);
    world
        .run_system_once(|mut census: Census| census.count.0 = census.players.iter().count())
        .unwrap();
    let count = world.resource::<Count>().0;
    format!("Player count: {count} (drone excluded)")
}

fn system_order() -> String {
    #[derive(Resource, Default)]
    struct Order(Vec<&'static str>);
    fn increment(mut count: ResMut<Count>, mut order: ResMut<Order>) {
        count.0 += 1;
        order.0.push("+1");
    }
    fn double(mut count: ResMut<Count>, mut order: ResMut<Order>) {
        count.0 *= 2;
        order.0.push("×2");
    }

    let mut world = World::new();
    let [unordered, ordered] = [false, true].map(|chain| {
        world.insert_resource(Count(1));
        world.insert_resource(Order::default());
        let mut schedule = local_schedule();
        if chain {
            schedule.add_systems((increment, double).chain());
        } else {
            schedule.add_systems((increment, double));
        }
        schedule.run(&mut world);
        let conflicts = schedule.graph().conflicting_systems().len();
        let value = world.resource::<Count>().0;
        let order = world.resource::<Order>().0.join(" → ");
        format!("1 → {order} = {value} (conflicts: {conflicts})")
    });
    format!("Unordered (order not guaranteed): {unordered}\nChained: {ordered}")
}

fn observer_propagation() -> String {
    #[derive(EntityEvent)]
    #[entity_event(propagate, auto_propagate)]
    struct Impact {
        entity: Entity,
        damage: usize,
    }
    #[derive(Resource, Default)]
    struct Absorbed(usize);

    let mut world = World::new();
    world.init_resource::<Absorbed>();
    world.insert_resource(Count(10));
    let hull = world
        .spawn(Drone)
        .observe(|hit: On<Impact>, mut health: ResMut<Count>| health.0 -= hit.damage)
        .id();
    let shield = world
        .spawn(ChildOf(hull))
        .observe(|mut hit: On<Impact>, mut absorbed: ResMut<Absorbed>| {
            absorbed.0 = hit.damage.min(3);
            hit.damage -= absorbed.0;
            if hit.damage == 0 {
                hit.propagate(false);
            }
        })
        .id();
    world.flush();
    [2, 7]
        .map(|damage| {
            let before = world.resource::<Count>().0;
            world.trigger(Impact {
                entity: shield,
                damage,
            });
            let absorbed = world.resource::<Absorbed>().0;
            let hp = world.resource::<Count>().0;
            let received = before - hp;
            format!("Hit {damage}: shield absorbed {absorbed}, hull took {received} (HP {hp})")
        })
        .join("\n")
}

fn contiguous_query() -> String {
    #[derive(Component)]
    struct Health(f32);
    #[derive(Component)]
    struct Decay(f32);

    fn decay(mut query: Query<(&mut Health, &Decay)>, mut batches: ResMut<Count>) {
        for (mut health, decay) in query.contiguous_iter_mut().unwrap() {
            assert_eq!(health.len(), decay.len());
            for (hp, factor) in health.iter_mut().zip(decay) {
                hp.0 *= factor.0;
            }
            batches.0 += 1;
        }
    }

    let mut world = World::new();
    world.init_resource::<Count>();
    let first = world.spawn((Health(2.0), Decay(0.5))).id();
    world.spawn((Health(8.0), Decay(0.5)));
    world.spawn((Drone, Health(12.0), Decay(0.75)));
    let baseline: Vec<_> = world
        .query::<(Entity, &Health, &Decay)>()
        .iter(&world)
        .map(|(entity, hp, rate)| (entity, hp.0 * rate.0))
        .collect();
    world.run_system_once(decay).unwrap();
    let batches = world.resource::<Count>().0;
    for (entity, expected) in baseline {
        assert_eq!(world.get::<Health>(entity).unwrap().0, expected);
    }
    // As in Bevy's finish_off_first, deal one more point of damage after decay.
    let mut hp = world.get_mut::<Health>(first).unwrap();
    hp.0 -= 1.0;
    let mut removed = Vec::new();
    if hp.0 <= 0.0 {
        removed.push(hp.0);
        assert!(world.despawn(first));
    }
    let mut remaining: Vec<_> = world
        .query::<&Health>()
        .iter(&world)
        .map(|hp| hp.0)
        .collect();
    remaining.sort_by(f32::total_cmp);
    format!(
        "{batches} contiguous batches match per-entity decay\nRemoved at HP {removed:?}; remaining HP: {remaining:?}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn pipe_handles_success_and_failure_in_the_same_system() {
        let trace = run("system_piping").unwrap();
        let (valid, invalid) = trace.split_once('\n').unwrap();
        assert_eq!(valid, "\"42\" → parsed 42");
        assert!(invalid.starts_with("\"not a number\" → handled parse error: "));
    }

    #[test]
    fn update_keeps_captured_state_separate_from_the_ecs_counter() {
        assert_eq!(
            run("system_closure").unwrap(),
            "(ECS round, captured value): [(1, 1), (2, 2), (3, 4), (4, 8)]"
        );
    }

    #[test]
    fn traces_show_startup_order_and_filtered_player_count() {
        assert_eq!(
            run("startup_system").unwrap(),
            "Startup → Update → Update → Update"
        );
        assert_eq!(
            run("system_param").unwrap(),
            "Player count: 3 (drone excluded)"
        );
    }

    #[test]
    fn only_the_chained_order_is_guaranteed() {
        let trace = run("nondeterministic_system_order").unwrap();
        let (unordered, ordered) = trace.split_once('\n').unwrap();
        assert!(unordered.contains("order not guaranteed"));
        assert!(
            unordered.ends_with("1 → +1 → ×2 = 4 (conflicts: 1)")
                || unordered.ends_with("1 → ×2 → +1 = 3 (conflicts: 1)")
        );
        assert_eq!(ordered, "Chained: 1 → +1 → ×2 = 4 (conflicts: 0)");
    }

    #[test]
    fn reverse_links_and_propagated_damage_show_both_sides() {
        assert_eq!(
            run("relationships").unwrap(),
            "Before: A ← Scout, Guard\nAfter: A ← Guard; B ← Scout"
        );
        assert_eq!(
            run("observer_propagation").unwrap(),
            "Hit 2: shield absorbed 2, hull took 0 (HP 10)\nHit 7: shield absorbed 3, hull took 4 (HP 6)"
        );
    }

    #[test]
    fn decay_matches_scalar_updates_and_removes_at_the_threshold() {
        assert_eq!(
            run("contiguous_query").unwrap(),
            "2 contiguous batches match per-entity decay\nRemoved at HP [0.0]; remaining HP: [4.0, 9.0]"
        );
    }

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
