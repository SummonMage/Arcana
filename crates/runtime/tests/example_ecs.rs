//! Headless runtime checks for the ECS cases in `checks/bevy-examples/cases.txt`.
//! Run with `-- --nocapture` to see the observations used by the assertions.

use arcana_runtime::{HeadlessPlugin, Velocity};
use bevy::{
    app::MainScheduleOrder,
    ecs::{
        query::{QueryData, QueryFilter},
        schedule::{FixedBitSet, ScheduleLabel, SystemExecutor, SystemSchedule},
        system::{SystemId, SystemParam},
    },
    prelude::*,
    time::TimeUpdateStrategy,
};
use std::time::Duration;

fn headless() -> App {
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin {
        timestep: Duration::from_millis(100),
        ..default()
    });
    app
}

#[derive(Resource, Default)]
struct Trace(Vec<&'static str>);

fn record(label: &'static str) -> impl Fn(ResMut<Trace>) {
    move |mut trace| {
        println!("{label}");
        trace.0.push(label);
    }
}

#[derive(Resource, Default)]
struct Counter(u32);

#[derive(Component)]
struct Player;

#[test]
fn startup_system() {
    let mut app = headless();
    app.init_resource::<Trace>()
        .add_systems(Startup, record("start"))
        .add_systems(Update, record("update"));
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(
        app.world().resource::<Trace>().0,
        ["start", "update", "update", "update"]
    );
}

#[test]
fn custom_schedule() {
    #[derive(ScheduleLabel, Debug, Clone, Hash, PartialEq, Eq)]
    struct Between;

    let mut app = headless();
    app.init_resource::<Trace>()
        .add_systems(Startup, record("start"))
        .add_systems(PreUpdate, record("pre"))
        .add_systems(Between, record("between"))
        .add_systems(Update, record("update"));
    app.world_mut()
        .resource_mut::<MainScheduleOrder>()
        .insert_after(PreUpdate, Between);
    app.update();
    app.update();
    assert_eq!(
        app.world().resource::<Trace>().0,
        ["start", "pre", "between", "update", "pre", "between", "update"]
    );
}

#[test]
fn fixed_timestep() {
    #[derive(Resource, Default)]
    struct Stamps {
        frames: Vec<u128>,
        ticks: Vec<u128>,
    }

    let mut app = headless();
    app.init_resource::<Stamps>()
        .add_systems(
            FixedUpdate,
            |time: Res<Time<Fixed>>, mut log: ResMut<Stamps>| {
                log.ticks.push(time.elapsed().as_millis());
            },
        )
        .add_systems(
            Update,
            |time: Res<Time<Virtual>>, mut log: ResMut<Stamps>| {
                log.frames.push(time.elapsed().as_millis());
                println!("frame {:?} ms, fixed {:?} ms", log.frames, log.ticks);
            },
        );
    // HeadlessPlugin primes Time<Real>; drive frames with zero, one and two fixed updates.
    for ms in [40, 80, 210, 70] {
        let delta = Duration::from_millis(ms);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(delta));
        app.update();
    }
    let stamps = app.world().resource::<Stamps>();
    assert_eq!(stamps.frames, [40, 120, 330, 400]);
    assert_eq!(stamps.ticks, [100, 200, 300, 400]);
}

#[test]
fn callbacks() {
    #[derive(Component)]
    struct Callback(SystemId<(), (&'static str, usize)>);

    let mut world = World::new();
    let count = world.register_system(|q: Query<&Callback>| ("callbacks", q.iter().count()));
    let census = world.register_system(|world: &mut World| {
        ("players", world.query::<&Player>().iter(world).count())
    });
    let ordinary = world.spawn(Callback(count)).id();
    let exclusive = world.spawn((Callback(census), Player)).id();
    let results = [ordinary, exclusive].map(|owner| {
        let id = world.get::<Callback>(owner).unwrap().0;
        world.run_system(id).unwrap()
    });
    println!("{results:?}");
    assert_eq!(results, [("callbacks", 2), ("players", 1)]);
}

#[test]
fn one_shot_systems() {
    #[derive(Resource)]
    struct Actions([(KeyCode, SystemId); 2]);

    let mut app = headless();
    let a = app.world_mut().register_system(record("A"));
    let b = app.world_mut().register_system(record("B"));
    app.init_resource::<Trace>()
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(Actions([(KeyCode::KeyA, a), (KeyCode::KeyB, b)]))
        .add_systems(
            Update,
            |keys: Res<ButtonInput<KeyCode>>, actions: Res<Actions>, mut commands: Commands| {
                for (key, system) in actions.0 {
                    if keys.just_pressed(key) {
                        commands.run_system(system);
                    }
                }
            },
        );

    for (key, expected) in [
        (KeyCode::KeyA, &["A"][..]),
        (KeyCode::KeyB, &["A", "B"][..]),
        (KeyCode::KeyA, &["A", "B", "A"][..]),
    ] {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
        assert_eq!(app.world().resource::<Trace>().0, expected);
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.update(); // held
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(key);
        app.update();
        assert_eq!(app.world().resource::<Trace>().0, expected);
    }
}

#[test]
fn run_conditions() {
    let mut app = headless();
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<Counter>()
        .add_systems(
            Update,
            (|mut n: ResMut<Counter>| {
                n.0 += 1;
                println!("accepted: {}", n.0);
            })
            .run_if(|keys: Res<ButtonInput<KeyCode>>| keys.just_pressed(KeyCode::Space))
            .run_if(|clock: Res<Time>| clock.elapsed() >= Duration::from_secs(2)),
        );

    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Space);
    app.update();
    assert_eq!(app.world().resource::<Counter>().0, 0);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .reset(KeyCode::Space);
    for _ in 0..19 {
        app.update();
    }
    assert_eq!(
        app.world().resource::<Time>().elapsed(),
        Duration::from_secs(2)
    );
    assert_eq!(app.world().resource::<Counter>().0, 0);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Space);
    app.update();
    assert_eq!(app.world().resource::<Counter>().0, 1);
}

#[test]
fn system_closure() {
    #[derive(Resource, Default)]
    struct Readings(Vec<(String, u32)>);

    let label = String::from("round");
    let mut app = headless();
    app.init_resource::<Counter>()
        .init_resource::<Readings>()
        .add_systems(
            Update,
            move |mut number: ResMut<Counter>, mut readings: ResMut<Readings>| {
                number.0 += 1;
                println!("{label}: {}", number.0);
                readings.0.push((label.clone(), number.0));
            },
        );
    app.update();
    app.update();
    assert_eq!(
        app.world().resource::<Readings>().0,
        [("round".into(), 1), ("round".into(), 2)]
    );
}

#[test]
fn system_param() {
    #[derive(SystemParam)]
    struct Census<'w, 's> {
        members: Query<'w, 's, Entity, With<Player>>,
        total: ResMut<'w, Counter>,
    }

    let mut app = headless();
    app.init_resource::<Counter>()
        .add_systems(Update, |mut census: Census| {
            census.total.0 = census.members.iter().count() as u32;
            println!("players: {}", census.total.0);
        });
    app.world_mut().spawn(Velocity::zero());
    app.world_mut().spawn(Player);
    let second = app.world_mut().spawn(Player).id();
    app.update();
    assert_eq!(app.world().resource::<Counter>().0, 2);
    app.world_mut().despawn(second);
    app.update();
    assert_eq!(app.world().resource::<Counter>().0, 1);
}

#[test]
fn system_piping() {
    use std::num::ParseIntError;

    let mut world = World::new();
    let parser = world.register_system((|In(text): In<&'static str>| text.parse::<i32>()).pipe(
        |In(value): In<Result<i32, ParseIntError>>| match value {
            Ok(n) => format!("parsed: {n}"),
            Err(err) => format!("handled: {:?}", err.kind()),
        },
    ));
    let results = ["-42", "abc"].map(|s| world.run_system_with(parser, s).unwrap());
    println!("{results:?}");
    assert_eq!(results, ["parsed: -42", "handled: InvalidDigit"]);
}

#[test]
fn error_handling() {
    use std::sync::Mutex;
    static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    let mut app = headless();
    app.set_error_handler(|error, _| {
        println!("caught: {error}");
        ERRORS.lock().unwrap().push(error.to_string());
    })
    .init_resource::<Trace>()
    .add_systems(
        Update,
        (
            || -> bevy::prelude::Result { Err("invalid player slot".into()) },
            record("continued"),
        )
            .chain(),
    );
    app.update();
    let errors = ERRORS.lock().unwrap();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("invalid player slot"), "{errors:?}");
    assert_eq!(app.world().resource::<Trace>().0, ["continued"]);
}

#[test]
fn change_detection() {
    let mut app = headless();
    app.init_resource::<Counter>()
        .init_resource::<Trace>()
        .add_systems(
            Update,
            |counter: Res<Counter>,
             changed: Query<Entity, Changed<Velocity>>,
             mut log: ResMut<Trace>| {
                if counter.is_changed() {
                    log.0.push("counter");
                }
                for _ in &changed {
                    log.0.push("velocity");
                }
            },
        );
    let actor = app.world_mut().spawn(Velocity::zero()).id();
    app.update(); // Drain initial insertions.
    for (change_counter, change_velocity, expected) in [
        (true, false, &["counter"][..]),
        (false, true, &["velocity"][..]),
        (true, true, &["counter", "velocity"][..]),
        (false, false, &[][..]),
    ] {
        if change_counter {
            app.world_mut().resource_mut::<Counter>().0 += 1;
        }
        if change_velocity {
            app.world_mut().get_mut::<Velocity>(actor).unwrap().linear += Vec3::X;
        }
        app.world_mut().resource_mut::<Trace>().0.clear();
        app.update();
        let notifications = &app.world().resource::<Trace>().0;
        println!("changes: {notifications:?}");
        assert_eq!(notifications, expected);
    }
}

#[test]
fn component_hooks() {
    #[derive(Resource, Default)]
    struct Roster(Vec<Entity>);

    let mut world = World::new();
    world.init_resource::<Roster>();
    world
        .register_component_hooks::<Player>()
        .on_add(|mut world, ctx| {
            let mut roster = world.resource_mut::<Roster>();
            roster.0.push(ctx.entity);
            println!("added: {:?}", roster.0);
        })
        .on_remove(|mut world, ctx| {
            let mut roster = world.resource_mut::<Roster>();
            roster.0.retain(|&member| member != ctx.entity);
            println!("removed: {:?}", roster.0);
        });
    let first = world.spawn(Player).id();
    assert_eq!(world.resource::<Roster>().0, [first]);
    let second = world.spawn(Player).id();
    assert_eq!(world.resource::<Roster>().0, [first, second]);
    world.entity_mut(first).remove::<Player>();
    assert_eq!(world.resource::<Roster>().0, [second]);
    world.despawn(second);
    assert!(world.resource::<Roster>().0.is_empty());
}

#[test]
fn immutable_components() {
    use std::collections::HashMap;

    #[derive(Component)]
    #[component(immutable)]
    struct Alias(&'static str);

    #[derive(Resource, Default)]
    struct Directory(HashMap<&'static str, Entity>);

    let mut world = World::new();
    world.init_resource::<Directory>();
    world
        .register_component_hooks::<Alias>()
        .on_insert(|mut world, ctx| {
            let key = world.get::<Alias>(ctx.entity).unwrap().0;
            world.resource_mut::<Directory>().0.insert(key, ctx.entity);
        })
        .on_discard(|mut world, ctx| {
            let key = world.get::<Alias>(ctx.entity).unwrap().0;
            world.resource_mut::<Directory>().0.remove(key);
        });
    let actor = world.spawn(Alias("Ada")).id();
    assert_eq!(world.resource::<Directory>().0.get("Ada"), Some(&actor));
    world.entity_mut(actor).insert(Alias("Grace"));
    let names = &world.resource::<Directory>().0;
    assert_eq!(names.get("Ada"), None);
    assert_eq!(names.get("Grace"), Some(&actor));
}

#[test]
fn relationships() {
    #[derive(Component)]
    #[relationship(relationship_target = Followers)]
    struct Following(Entity);

    #[derive(Component)]
    #[relationship_target(relationship = Following)]
    struct Followers(Vec<Entity>);

    let mut world = World::new();
    let old = world.spawn_empty().id();
    let new = world.spawn_empty().id();
    let moving = world.spawn(Following(old)).id();
    let stationary = world.spawn(Following(old)).id();
    assert!(world.get::<Followers>(old).unwrap().0.contains(&moving));
    world.entity_mut(moving).insert(Following(new));
    let graph = [old, new].map(|id| (id, &world.get::<Followers>(id).unwrap().0));
    println!("followers: {graph:?}");
    assert_eq!(graph[0].1.as_slice(), [stationary]);
    assert_eq!(graph[1].1.as_slice(), [moving]);
    assert_eq!(world.get::<Following>(moving).unwrap().0, new);
}

#[test]
fn custom_query_param() {
    #[derive(QueryData)]
    struct Reading {
        name: &'static Name,
        velocity: &'static Velocity,
    }

    #[derive(QueryFilter)]
    struct Active {
        player: With<Player>,
        mobile: Without<Frozen>,
    }

    #[derive(Component)]
    struct Frozen;

    let mut world = World::new();
    world.spawn((Name::new("runner"), Player, Velocity::new(Vec3::X)));
    world.spawn((Name::new("statue"), Player, Velocity::zero(), Frozen));
    world.spawn((Name::new("wind"), Velocity::new(Vec3::Y)));
    let matches: Vec<_> = world
        .query_filtered::<Reading, Active>()
        .iter(&world)
        .map(|row| (row.name.as_str(), row.velocity.linear))
        .collect();
    println!("active: {matches:?}");
    assert_eq!(matches, [("runner", Vec3::X)]);
}

#[test]
fn generic_system() {
    fn collect<T: Component>(query: Query<Entity, With<T>>) -> Vec<Entity> {
        let mut ids = query.iter().collect::<Vec<_>>();
        ids.sort();
        println!("{}: {ids:?}", std::any::type_name::<T>());
        ids
    }

    let mut world = World::new();
    let idle = world.spawn(Player).id();
    let moving = world.spawn((Player, Velocity::zero())).id();
    let projectile = world.spawn(Velocity::new(Vec3::Z)).id();
    let players = world.register_system(collect::<Player>);
    let mobile = world.register_system(collect::<Velocity>);
    let mut expected_players = [idle, moving];
    let mut expected_mobile = [moving, projectile];
    expected_players.sort();
    expected_mobile.sort();
    assert_eq!(world.run_system(players).unwrap(), expected_players);
    assert_eq!(world.run_system(mobile).unwrap(), expected_mobile);
}

#[test]
fn extraction() {
    use bevy::app::SubApp;

    #[derive(Resource, Default)]
    struct CopyRequested(bool);

    fn velocities(world: &mut World) -> Vec<Vec3> {
        world
            .query::<&Velocity>()
            .iter(world)
            .map(|v| v.linear)
            .collect()
    }

    let mut source = World::new();
    source.init_resource::<CopyRequested>();
    let selected = source.spawn((Player, Velocity::new(Vec3::Y))).id();
    source.spawn(Velocity::new(Vec3::Z));
    let mut view = SubApp::new();
    view.set_extract(|source, destination| {
        if std::mem::take(&mut source.resource_mut::<CopyRequested>().0) {
            for velocity in source
                .query_filtered::<&Velocity, With<Player>>()
                .iter(source)
            {
                destination.spawn(*velocity);
            }
        }
    });
    view.extract(&mut source);
    let before = velocities(&mut source);
    let empty = velocities(view.world_mut());
    println!("before: source {before:?}, destination {empty:?}");
    assert!(empty.is_empty());
    source.resource_mut::<CopyRequested>().0 = true;
    view.extract(&mut source);
    let after = velocities(&mut source);
    let snapshot = velocities(view.world_mut());
    println!("after: source {after:?}, destination {snapshot:?}");
    assert_eq!(after, before);
    assert_eq!(snapshot, [Vec3::Y]);
    assert_eq!(
        view.world_mut()
            .query::<&Player>()
            .iter(view.world())
            .count(),
        0
    );
    source.entity_mut(selected).insert(Velocity::zero());
    view.extract(&mut source);
    assert_eq!(velocities(view.world_mut()), snapshot);
}

#[test]
#[expect(
    unsafe_code,
    reason = "Bevy's runtime-defined component layout and untyped access"
)]
fn dynamic() {
    use bevy::ecs::{
        component::{ComponentCloneBehavior, ComponentDescriptor, StorageType},
        ptr::OwningPtr,
        query::QueryBuilder,
        world::FilteredEntityRef,
    };
    use std::{alloc::Layout, collections::HashMap};

    let mut world = World::new();
    let mut types = HashMap::new();
    let actor = world.spawn_empty().id();
    world.spawn_empty(); // A nonmatching entity must not appear in either query.
    let input = "armor=35\nenergy=-2\n";
    for line in input.lines() {
        let (name, value) = line.split_once('=').unwrap();
        // SAFETY: Each descriptor stores only i32, which is Send + Sync and has no drop glue.
        let descriptor = unsafe {
            ComponentDescriptor::new_with_layout(
                name.to_owned(),
                StorageType::Table,
                Layout::new::<i32>(),
                None,
                true,
                false,
                ComponentCloneBehavior::Default,
                None,
            )
        };
        let id = world.register_component_with_descriptor(descriptor);
        types.insert(name, id);
        OwningPtr::make(value.parse::<i32>().unwrap(), |ptr| {
            // SAFETY: id was just registered for this i32 layout in the same world.
            unsafe { world.entity_mut(actor).insert_by_id(id, ptr) };
        });
    }
    for (name, expected) in [("energy", -2), ("armor", 35)] {
        let id = types[name];
        let mut builder = QueryBuilder::<FilteredEntityRef>::new(&mut world);
        builder.ref_id(id);
        let mut query = builder.build();
        let row = query.single(&world).unwrap();
        let ptr = row.get_by_id(id).unwrap();
        // SAFETY: all components in types were registered and populated with i32.
        let observed = unsafe { *ptr.deref::<i32>() };
        println!("{name}: {observed}");
        assert_eq!((row.id(), observed), (actor, expected));
    }
}

#[derive(Component, Debug, PartialEq, Eq)]
struct Health(u32);

#[test]
fn contiguous_query() {
    #[derive(Component)]
    struct Decay(f32);

    #[derive(Component)]
    struct Life(f32);

    #[derive(Component)]
    struct Baseline;

    #[derive(Resource, Default)]
    struct Deaths(Vec<Entity>);

    fn decay(mut chunks: Query<(&mut Life, &Decay), Without<Baseline>>) {
        for (mut lives, rates) in chunks.contiguous_iter_mut().unwrap() {
            for (life, rate) in lives.iter_mut().zip(rates) {
                life.0 *= rate.0;
            }
        }
    }

    fn individual(mut players: Query<(&mut Life, &Decay), With<Baseline>>) {
        for (mut life, rate) in &mut players {
            life.0 *= rate.0;
        }
    }

    fn reap(query: Query<(Entity, &Life)>, mut commands: Commands, mut deaths: ResMut<Deaths>) {
        for (id, life) in &query {
            if life.0 <= 1.0 {
                println!("removed {id} at {}", life.0);
                deaths.0.push(id);
                commands.entity(id).despawn();
            }
        }
    }

    let mut app = headless();
    app.init_resource::<Deaths>()
        .add_systems(Update, ((decay, individual), reap).chain());
    let world = app.world_mut();
    let pairs = [0.5, 0.25, 1.0].map(|rate| {
        [
            world.spawn((Life(16.0), Decay(rate))).id(),
            world.spawn((Life(16.0), Decay(rate), Baseline)).id(),
        ]
    });
    for (tick, expected) in [
        [Some(8.0), Some(4.0), Some(16.0)],
        [Some(4.0), None, Some(16.0)],
        [Some(2.0), None, Some(16.0)],
        [None, None, Some(16.0)],
    ]
    .into_iter()
    .enumerate()
    {
        app.update();
        for (pair, value) in pairs.into_iter().zip(expected) {
            let observed = pair.map(|id| app.world().get::<Life>(id).map(|life| life.0));
            assert_eq!(observed, [value, value], "tick {}", tick + 1);
        }
    }
    let removed = &app.world().resource::<Deaths>().0;
    assert_eq!(removed.len(), 4);
    assert!(pairs[..2].iter().flatten().all(|id| removed.contains(id)));
}

#[test]
fn message() {
    #[derive(Message)]
    struct Hit(Entity, u32);

    #[derive(Debug, PartialEq)]
    enum Observation {
        HealthLeft(u32),
        Flash(u32),
    }
    use Observation::{Flash, HealthLeft};

    #[derive(Resource, Default)]
    struct Reactions(Vec<Observation>);

    fn wound(
        mut inbox: MessageReader<Hit>,
        mut targets: Query<&mut Health>,
        mut log: ResMut<Reactions>,
    ) {
        for &Hit(target, amount) in inbox.read() {
            let mut health = targets.get_mut(target).unwrap();
            health.0 -= amount;
            log.0.push(HealthLeft(health.0));
        }
    }

    fn effects(mut inbox: MessageReader<Hit>, mut log: ResMut<Reactions>) {
        for &Hit(_, amount) in inbox.read() {
            log.0.push(Flash(amount));
        }
    }

    let mut app = headless();
    app.add_message::<Hit>()
        .init_resource::<Reactions>()
        .add_systems(Update, (wound, effects).chain());
    let actor = app.world_mut().spawn(Health(25)).id();
    for amount in [7, 3] {
        app.world_mut().write_message(Hit(actor, amount));
        app.update();
    }
    app.update(); // Neither reader should replay a previous hit.
    let reactions = &app.world().resource::<Reactions>().0;
    println!("{reactions:?}");
    assert_eq!(
        reactions,
        &[HealthLeft(18), Flash(7), HealthLeft(15), Flash(3)]
    );
    assert_eq!(app.world().get::<Health>(actor), Some(&Health(15)));
}

#[test]
fn observer_propagation() {
    #[derive(Clone, EntityEvent)]
    #[entity_event(propagate, auto_propagate)]
    struct Blow {
        entity: Entity,
        force: u32,
    }

    #[derive(Component)]
    struct Armor(u32);

    let mut world = World::new();
    let owner = world.spawn(Health(30)).id();
    let shield = world.spawn((ChildOf(owner), Armor(8))).id();
    world
        .entity_mut(shield)
        .observe(|mut hit: On<Blow>, pieces: Query<&Armor>| {
            let protection = pieces.get(hit.entity).unwrap().0;
            println!("equipment absorbed {}", hit.force.min(protection));
            hit.force = hit.force.saturating_sub(protection);
            if hit.force == 0 {
                hit.propagate(false);
            }
        });
    world
        .entity_mut(owner)
        .observe(|hit: On<Blow>, mut owners: Query<&mut Health>| {
            assert!(hit.force > 0, "a fully blocked hit propagated");
            println!("parent took {}", hit.force);
            owners.get_mut(hit.entity).unwrap().0 -= hit.force;
        });
    for (force, expected) in [(6, 30), (13, 25)] {
        world.trigger(Blow {
            entity: shield,
            force,
        });
        assert_eq!(world.get::<Health>(owner), Some(&Health(expected)));
    }
}

#[test]
fn ecs_guide() {
    #[derive(Component)]
    struct Score {
        rate: u32,
        points: u32,
    }

    #[derive(Resource, Default)]
    struct Match {
        rounds: Vec<Vec<(Entity, u32)>>,
        winner: Option<Entity>,
    }

    let mut app = headless();
    let competitors = [2, 3].map(|rate| {
        app.world_mut()
            .spawn((Player, Score { rate, points: 0 }))
            .id()
    });
    app.init_resource::<Match>().add_systems(
        Update,
        (|mut players: Query<(Entity, &mut Score), With<Player>>, mut game: ResMut<Match>| {
            let mut round = Vec::new();
            for (id, mut score) in &mut players {
                score.points += score.rate;
                round.push((id, score.points));
                if score.points >= 10 {
                    game.winner = Some(id);
                }
            }
            println!("scores: {round:?}, winner {:?}", game.winner);
            game.rounds.push(round);
        })
        .run_if(|game: Res<Match>| game.winner.is_none()),
    );
    for _ in 0..6 {
        app.update();
    }
    let game = app.world().resource::<Match>();
    assert_eq!(game.winner, Some(competitors[1]));
    assert_eq!(game.rounds.len(), 4);
    for (round, n) in game.rounds.iter().zip(1..) {
        assert_eq!(round.len(), 2);
        assert!(round.contains(&(competitors[0], 2 * n)));
        assert!(round.contains(&(competitors[1], 3 * n)));
    }
}

#[test]
fn nondeterministic_system_order() {
    use bevy::ecs::schedule::{LogLevel, ScheduleBuildSettings};

    fn double(mut n: ResMut<Counter>, mut trace: ResMut<Trace>) {
        trace.0.push("double");
        n.0 *= 2;
    }
    fn increment(mut n: ResMut<Counter>, mut trace: ResMut<Trace>) {
        trace.0.push("increment");
        n.0 += 1;
    }

    let mut world = World::new();
    world.init_resource::<Trace>();
    world.insert_resource(Counter(4));
    let mut schedule = Schedule::default();
    schedule.set_build_settings(ScheduleBuildSettings {
        ambiguity_detection: LogLevel::Warn,
        ..default()
    });
    schedule.add_systems((double, increment));
    schedule.run(&mut world);
    let ambiguities = schedule.graph().conflicting_systems();
    let order = world.resource::<Trace>().0.as_slice();
    println!("observed {order:?}; do not rely on this ordering: {ambiguities:?}");
    assert_eq!(ambiguities.len(), 1);
    let value = world.resource::<Counter>().0;
    assert!(matches!(
        (order, value),
        (["double", "increment"], 9) | (["increment", "double"], 10)
    ));
}

/// This executor only drives unconditional systems without deferred commands.
/// In stepping mode it consumes at most one request per schedule invocation.
#[derive(Default)]
struct ManualExecutor {
    cursor: usize,
}

#[derive(Resource)]
struct Paused {
    advance: bool,
}

impl SystemExecutor for ManualExecutor {
    fn init(&mut self, _: &SystemSchedule) {
        self.cursor = 0;
    }

    #[expect(
        unsafe_code,
        reason = "Bevy exposes a schedule's systems only to unsafe executors"
    )]
    fn run(
        &mut self,
        schedule: &mut SystemSchedule,
        world: &mut World,
        skip: Option<&FixedBitSet>,
        _: fn(bevy::ecs::error::BevyError, bevy::ecs::error::ErrorContext),
    ) {
        assert!(skip.is_none());
        // SAFETY: Hold exclusive world and schedule borrows, call only System::run,
        // and never move, add or replace any system.
        let systems = unsafe { schedule.systems_mut() };
        if let Some(mut paused) = world.get_resource_mut::<Paused>() {
            if std::mem::take(&mut paused.advance) {
                systems[self.cursor].run((), world).unwrap();
                self.cursor = (self.cursor + 1) % systems.len();
            }
        } else {
            world.resource_mut::<Trace>().0.push("executor entered");
            for system in systems {
                system.run((), world).unwrap();
            }
            world.resource_mut::<Trace>().0.push("executor finished");
        }
    }

    fn set_apply_final_deferred(&mut self, _: bool) {
        // System::run applies deferred buffers immediately.
    }
}

#[test]
fn custom_executor() {
    let mut world = World::new();
    world.init_resource::<Trace>();
    world.init_resource::<Counter>();
    let mut schedule = Schedule::default();
    schedule.set_executor(ManualExecutor::default());
    schedule.add_systems(
        (
            |mut n: ResMut<Counter>| n.0 += 3,
            |mut n: ResMut<Counter>| n.0 *= 5,
        )
            .chain(),
    );
    schedule.run(&mut world);
    let trace = &world.resource::<Trace>().0;
    let count = world.resource::<Counter>().0;
    println!("{trace:?}; final count {count}");
    assert_eq!(trace, &["executor entered", "executor finished"]);
    assert_eq!(count, 15);
}

#[test]
fn system_stepping() {
    // Arcana does not enable Bevy's optional `bevy_debug_stepping` feature.
    // Exercise pause/step via a Bevy schedule executor, not the gated Stepping API.
    let mut world = World::new();
    world.init_resource::<Trace>();
    world.insert_resource(Paused { advance: false });
    let mut schedule = Schedule::default();
    schedule.set_executor(ManualExecutor::default());
    let expected = ["input", "simulate", "publish"];
    schedule.add_systems((record("input"), record("simulate"), record("publish")).chain());
    schedule.run(&mut world);
    assert!(world.resource::<Trace>().0.is_empty());
    for count in 1..=expected.len() {
        world.resource_mut::<Paused>().advance = true;
        schedule.run(&mut world);
        assert_eq!(world.resource::<Trace>().0, expected[..count]);
        schedule.run(&mut world);
        assert_eq!(world.resource::<Trace>().0, expected[..count]);
    }
}
