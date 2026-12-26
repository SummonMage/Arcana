use std::collections::HashMap;

use crate::bevy_controls::{self, ControlsBlocked};
use bevy::{
    app::{MainScheduleOrder, SubApp},
    ecs::{
        error::{BevyError, ErrorContext},
        query::{QueryData, QueryFilter},
        schedule::{
            FixedBitSet, ScheduleLabel, SingleThreadedExecutor, SystemExecutor, SystemSchedule,
        },
        system::{RunSystemOnce, SystemId},
    },
    prelude::*,
};

pub(super) fn run(id: &str) -> Option<String> {
    let mut world = World::new();
    Some(match id {
        "ecs_guide" => guide(&mut world),
        "change_detection" => changes(&mut world),
        "callbacks" => callbacks(&mut world),
        "component_hooks" => hooks(&mut world),
        "custom_executor" => executor(&mut world),
        "custom_schedule" => schedules(),
        "extraction" => extraction(&mut world),
        "custom_query_param" => custom_query(&mut world),
        "dynamic" => dynamic(
            &mut world,
            "comp Position 2, Speed 1, Active
             spawn Position 4 8, Speed 3, Active
             spawn Position 9 1
             query &mut Position, &Speed, Active
             query &Position, ?&Speed
             event OnMove
             emit OnMove",
        ),
        "message" => messages(&mut world),
        "generic_system" => generic(&mut world),
        "immutable_components" => immutable(&mut world),
        _ => return None,
    })
}

#[derive(Component)]
struct Player(&'static str, u32);

#[derive(Component, PartialEq)]
struct Points(u32);

#[derive(Resource, Default, PartialEq)]
struct Round(u32);

fn guide(world: &mut World) -> String {
    world.init_resource::<Round>();
    world.spawn((Player("Ivy", 2), Points(0)));
    world.spawn((Player("Rio", 3), Points(0)));
    let mut play = Schedule::default();
    play.add_systems(
        (
            |mut round: ResMut<Round>| round.0 += 1,
            |mut players: Query<(&Player, &mut Points)>| {
                for (player, mut score) in &mut players {
                    score.0 += player.1;
                }
            },
        )
            .chain(),
    );
    let mut players = world.query::<(&Player, &Points)>();
    for _ in 0..5 {
        play.run(world);
        if let Some((winner, score)) = players.iter(world).find(|(_, score)| score.0 >= 8) {
            let round = world.resource::<Round>().0;
            assert_eq!((winner.0, round, score.0), ("Rio", 3, 9));
            return format!(
                "Round {round}: {} wins with {} points (goal 8)",
                winner.0, score.0
            );
        }
    }
    unreachable!("the players must reach the target")
}

fn changes(world: &mut World) -> String {
    let entity = world.spawn(Points(0)).id();
    world.init_resource::<Round>();
    let monitor = world.register_system(
        |points: Query<&Points, Changed<Points>>, round: Res<Round>| {
            (points.iter().count(), round.is_changed())
        },
    );
    let added = world.run_system(monitor).unwrap();
    world
        .get_mut::<Points>(entity)
        .unwrap()
        .set_if_neq(Points(0));
    world.resource_mut::<Round>().set_if_neq(Round(0));
    let equal = world.run_system(monitor).unwrap();
    world.get_mut::<Points>(entity).unwrap().0 += 1;
    world.resource_mut::<Round>().0 += 1;
    let edited = world.run_system(monitor).unwrap();
    assert_eq!([added, equal, edited], [(1, true), (0, false), (1, true)]);
    format!("(changed scores, round changed): added {added:?}, equal {equal:?}, edited {edited:?}")
}

#[derive(Resource, Default)]
struct Trace(Vec<&'static str>);

fn callbacks(world: &mut World) -> String {
    #[derive(Component)]
    struct Popup(SystemId);
    #[derive(Component)]
    struct Open;

    world.init_resource::<Trace>();
    let accept = world.register_system(|mut log: ResMut<Trace>| log.0.push("accepted"));
    let close = world.register_system(|mut log: ResMut<Trace>| log.0.push("closed"));
    let confirm = world.spawn(Popup(accept)).id();
    let cancel = world.spawn(Popup(close)).id();
    let dispatch = world.register_system(
        |opened: Query<&Popup, Added<Open>>, mut commands: Commands| {
            for popup in &opened {
                commands.run_system(popup.0);
            }
        },
    );
    for entity in [confirm, cancel] {
        world.entity_mut(entity).insert(Open);
        world.run_system(dispatch).unwrap();
    }
    let calls = &world.resource::<Trace>().0;
    assert_eq!(calls, &["accepted", "closed"]);
    format!("Popup callbacks: {}", calls.join(" → "))
}

fn hooks(world: &mut World) -> String {
    #[derive(Component)]
    struct Binding(KeyCode);
    #[derive(Resource, Default)]
    struct Bindings(HashMap<KeyCode, Entity>);

    world.init_resource::<Bindings>();
    world.init_resource::<Trace>();
    world
        .register_component_hooks::<Binding>()
        .on_add(|mut world, ctx| {
            let key = world.get::<Binding>(ctx.entity).unwrap().0;
            world.resource_mut::<Bindings>().0.insert(key, ctx.entity);
            world.resource_mut::<Trace>().0.push("added");
        })
        .on_remove(|mut world, ctx| {
            let key = world.get::<Binding>(ctx.entity).unwrap().0;
            world.resource_mut::<Bindings>().0.remove(&key);
            world.resource_mut::<Trace>().0.push("removed");
        });
    let key = KeyCode::Space;
    let entity = world.spawn(Binding(key)).id();
    assert_eq!(world.resource::<Bindings>().0[&key], entity);
    world.entity_mut(entity).remove::<Binding>();
    let remaining = world.resource::<Bindings>().0.len();
    assert_eq!(remaining, 0);
    let events = world.resource::<Trace>().0.join(" → ");
    format!("{key:?}: {events}; {remaining} bindings left")
}

struct TracingExecutor(SingleThreadedExecutor);

impl SystemExecutor for TracingExecutor {
    fn init(&mut self, schedule: &SystemSchedule) {
        self.0.init(schedule);
    }

    fn run(
        &mut self,
        schedule: &mut SystemSchedule,
        world: &mut World,
        skip: Option<&FixedBitSet>,
        handler: fn(BevyError, ErrorContext),
    ) {
        world.resource_mut::<Trace>().0.push("begin");
        self.0.run(schedule, world, skip, handler);
        world.resource_mut::<Trace>().0.push("end");
    }

    fn set_apply_final_deferred(&mut self, value: bool) {
        self.0.set_apply_final_deferred(value);
    }
}

fn executor(world: &mut World) -> String {
    world.init_resource::<Trace>();
    let mut schedule = Schedule::default();
    schedule.set_executor(TracingExecutor(SingleThreadedExecutor::new()));
    schedule.add_systems(
        (
            |mut log: ResMut<Trace>| log.0.push("move"),
            |mut log: ResMut<Trace>| log.0.push("collide"),
        )
            .chain(),
    );
    schedule.run(world);
    let events = &world.resource::<Trace>().0;
    assert_eq!(events, &["begin", "move", "collide", "end"]);
    events.join(" → ")
}

fn schedules() -> String {
    #[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
    struct Prepare;
    #[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
    struct Score;

    let mut app = App::new();
    app.init_resource::<Trace>()
        .add_systems(Startup, |mut log: ResMut<Trace>| log.0.push("startup"))
        .add_systems(Prepare, |mut log: ResMut<Trace>| log.0.push("prepare"))
        .add_systems(Update, |mut log: ResMut<Trace>| log.0.push("update"))
        .add_systems(Score, |mut log: ResMut<Trace>| log.0.push("score"));
    let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
    order.insert_startup_after(Startup, Prepare);
    order.insert_after(Update, Score);
    app.update();
    app.update();
    let events = &app.world().resource::<Trace>().0;
    assert_eq!(
        events,
        &["startup", "prepare", "update", "score", "update", "score"]
    );
    events.join(" → ")
}

fn extraction(world: &mut World) -> String {
    #[derive(Component)]
    struct ScreenX(f32);

    let source = world
        .spawn((Transform::from_xyz(2., 0., 0.), Points(5)))
        .id();
    let mut view = SubApp::new();
    let target = view.world_mut().spawn_empty().id();
    view.set_extract(move |main, view| {
        let x = main.get::<Transform>(source).unwrap().translation.x;
        view.entity_mut(target).insert(ScreenX(x * 16.));
    });
    view.extract(world);
    let before = view.world().get::<ScreenX>(target).unwrap().0;
    world.get_mut::<Transform>(source).unwrap().translation.x += 1.;
    view.extract(world);
    let after = view.world().get::<ScreenX>(target).unwrap().0;
    assert_eq!((before, after), (32., 48.));
    assert!(view.world().get::<Points>(target).is_none());
    format!("View world: x = {before} → {after} px; score stays in main world")
}

#[derive(Component)]
struct Benched;

#[derive(QueryData)]
#[query_data(mutable)]
struct ScoreRow {
    player: &'static Player,
    points: &'static mut Points,
}

#[derive(QueryFilter)]
struct Active {
    _playing: Without<Benched>,
    _new: Added<Player>,
}

fn custom_query(world: &mut World) -> String {
    let reserve = world.spawn((Player("Rio", 3), Points(4), Benched)).id();
    world.spawn((Player("Ivy", 2), Points(4)));
    let mut query = world.query_filtered::<ScoreRow, Active>();
    let mut row = query.single_mut(world).unwrap();
    row.points.0 += row.player.1;
    let result = (row.player.0, row.points.0);
    let unchanged = world.get::<Points>(reserve).unwrap().0;
    assert_eq!((result, unchanged), (("Ivy", 6), 4));
    format!(
        "{} earned a bonus: {} points; benched Rio: {unchanged}",
        result.0, result.1
    )
}

// Replay the console example's input without blocking Studio on stdin. Only
// the supplied script defines names and layouts, never a Rust component type.
#[allow(unsafe_code)]
fn dynamic(world: &mut World, script: &str) -> String {
    use bevy::{
        ecs::{
            component::{ComponentCloneBehavior, ComponentDescriptor, StorageType},
            event::EventKey,
            observer::{Observer, ObserverRunner},
            world::FilteredEntityMut,
        },
        ptr::{OwningPtr, PtrMut},
    };
    use std::{alloc::Layout, ptr::NonNull, slice};

    #[derive(Resource, Default)]
    struct Fires(HashMap<EventKey, usize>);

    let mut components = HashMap::new();
    let mut events = HashMap::new();
    let mut trace = Vec::new();
    for line in script.lines() {
        let Some((command, args)) = line.trim().split_once(' ') else {
            continue;
        };
        let fields = args.split(',').map(str::trim);
        match command {
            "comp" | "c" => {
                for field in fields {
                    let mut parts = field.split_whitespace();
                    let name = parts.next().unwrap();
                    let len = parts.next().map_or(0, |n| n.parse().unwrap());
                    // SAFETY: every instance is [u64; len], Send + Sync, no drop.
                    let id = world.register_component_with_descriptor(unsafe {
                        ComponentDescriptor::new_with_layout(
                            name.to_owned(),
                            StorageType::Table,
                            Layout::array::<u64>(len).unwrap(),
                            None,
                            true,
                            false,
                            ComponentCloneBehavior::Ignore,
                            None,
                        )
                    });
                    components.insert(name, (id, len));
                    trace.push(format!("{name}: {len} × u64"));
                }
            }
            "spawn" | "s" => {
                let mut row = world.spawn_empty();
                for field in fields {
                    let mut parts = field.split_whitespace();
                    let (id, len) = components[parts.next().unwrap()];
                    let mut values = vec![0u64; len];
                    for (value, input) in values.iter_mut().zip(parts) {
                        *value = input.parse().unwrap();
                    }
                    // SAFETY: id and length come from the same registration.
                    // The aligned slice lives through insertion, even for a tag
                    // of length zero. Copying u64s transfers no drop obligations.
                    unsafe {
                        let ptr = NonNull::from(values.as_mut_slice()).cast();
                        row.insert_by_id(id, OwningPtr::new(ptr));
                    }
                }
            }
            "query" | "q" => {
                let mut builder = QueryBuilder::<FilteredEntityMut>::new(world);
                let mut columns = Vec::new();
                let mut term = |builder: &mut QueryBuilder, input: &str| {
                    let input = input.trim();
                    let access = input.trim_start_matches('?');
                    let write = access.starts_with("&mut ");
                    let name = access.trim_start_matches("&mut ").trim_start_matches('&');
                    let (id, len) = components[name];
                    let add = |b: &mut QueryBuilder| {
                        if write {
                            b.mut_id(id);
                        } else if access.starts_with('&') {
                            b.ref_id(id);
                        } else {
                            b.with_id(id);
                        }
                    };
                    if input.starts_with('?') {
                        builder.optional(add);
                    } else {
                        add(builder);
                    }
                    if access.starts_with('&') {
                        columns.push((name.to_owned(), id, len, write));
                    }
                };
                for field in fields {
                    if field.contains("||") {
                        builder.or(|b| field.split("||").for_each(|part| term(b, part)));
                    } else {
                        builder.and(|b| term(b, field));
                    }
                }
                trace.push(format!("query {args}"));
                for mut row in builder.build().iter_mut(world) {
                    let mut output = Vec::new();
                    for (name, id, len, write) in &columns {
                        if *write {
                            let Some(data) = row.get_mut_by_id(*id) else {
                                continue;
                            };
                            let ptr = data.into_inner().as_ptr().cast::<u64>();
                            // SAFETY: exclusive access to this registered [u64; len].
                            for n in unsafe { slice::from_raw_parts_mut(ptr, *len) } {
                                *n += 1;
                            }
                        }
                        if let Some(data) = row.get_by_id(*id) {
                            // SAFETY: this shared view of the registered array
                            // never outlives the row borrow.
                            let values = unsafe {
                                slice::from_raw_parts(data.as_ptr().cast::<u64>(), *len)
                            };
                            output.push(format!("{name} {values:?}"));
                        }
                    }
                    trace.push(format!("  {}", output.join(", ")));
                }
            }
            "event" | "e" => {
                world.init_resource::<Fires>();
                for name in fields {
                    let runner: ObserverRunner = |mut world, _, ctx, _, _| {
                        let mut fires = world.get_resource_mut::<Fires>().unwrap();
                        *fires.0.entry(ctx.event_key).or_default() += 1;
                    };
                    // SAFETY: each fresh id represents a unit event in this
                    // world only. The runner ignores both payload pointers.
                    let (key, observer) = unsafe {
                        let id = world.register_component_with_descriptor(
                            ComponentDescriptor::new_with_layout(
                                format!("event:{name}"),
                                StorageType::Table,
                                Layout::new::<()>(),
                                None,
                                false,
                                false,
                                ComponentCloneBehavior::Ignore,
                                None,
                            ),
                        );
                        let key = EventKey::new(id);
                        (key, Observer::with_dynamic_runner(runner).with_event_key(key))
                    };
                    world.spawn(observer);
                    events.insert(name, key);
                }
            }
            "emit" | "t" => {
                let key = events[args];
                // SAFETY: this key was registered above for a unit payload and trigger.
                unsafe {
                    world.trigger_dynamic(key, PtrMut::from(&mut ()), PtrMut::from(&mut ()));
                }
                let count = world.resource::<Fires>().0[&key];
                trace.push(format!("{args} observer calls: {count}"));
            }
            _ => panic!("unknown command in dynamic lab: {command}"),
        }
    }
    trace.join("\n")
}

fn messages(world: &mut World) -> String {
    #[derive(Message)]
    struct Damage(u32);
    #[derive(Resource, Default)]
    struct Hits(u32, Vec<u32>);

    world.init_resource::<Messages<Damage>>();
    world.init_resource::<Hits>();
    let mut schedule = Schedule::default();
    schedule.add_systems(
        (
            |mut damage: MessageWriter<Damage>| {
                damage.write_batch([Damage(3), Damage(8)]);
            },
            |mut damage: MessageMutator<Damage>| {
                for hit in damage.read() {
                    hit.0 = hit.0.saturating_sub(2);
                }
            },
            |mut damage: MessageReader<Damage>, mut hits: ResMut<Hits>| {
                hits.0 += damage.read().map(|hit| hit.0).sum::<u32>();
            },
            |mut damage: MessageReader<Damage>, mut hits: ResMut<Hits>| {
                hits.1.extend(damage.read().map(|hit| hit.0));
            },
        )
            .chain(),
    );
    schedule.run(world);
    let hits = world.resource::<Hits>();
    assert_eq!(hits.1, [1, 6]);
    assert_eq!(hits.0, 7);
    format!(
        "Armor −2 per hit: log {:?}, total damage {}",
        hits.1, hits.0
    )
}

fn generic(world: &mut World) -> String {
    #[derive(Component)]
    struct Menu;
    #[derive(Component)]
    struct Level;

    fn cleanup<T: Component>(query: Query<Entity, With<T>>, mut commands: Commands) -> usize {
        for entity in &query {
            commands.entity(entity).despawn();
        }
        query.iter().count()
    }

    world.spawn(Menu);
    world.spawn(Menu);
    let level = world.spawn(Level).id();
    let menus = world.run_system_once(cleanup::<Menu>).unwrap();
    assert!(world.get::<Level>(level).is_some());
    let levels = world.run_system_once(cleanup::<Level>).unwrap();
    assert_eq!((menus, levels), (2, 1));
    assert!(world.get_entity(level).is_err());
    format!("Menu closed: {menus} removed; level unloaded: {levels} removed")
}

fn immutable(world: &mut World) -> String {
    #[derive(Component)]
    #[component(immutable)]
    struct Tile(IVec2);
    #[derive(Resource, Default)]
    struct Grid(HashMap<IVec2, Entity>);

    world.init_resource::<Grid>();
    world
        .register_component_hooks::<Tile>()
        .on_insert(|mut world, ctx| {
            let cell = world.get::<Tile>(ctx.entity).unwrap().0;
            world.resource_mut::<Grid>().0.insert(cell, ctx.entity);
        })
        .on_discard(|mut world, ctx| {
            let cell = world.get::<Tile>(ctx.entity).unwrap().0;
            world.resource_mut::<Grid>().0.remove(&cell);
        });
    let start = IVec2::new(1, 2);
    let end = start + IVec2::X;
    let entity = world.spawn(Tile(start)).id();
    assert_eq!(world.resource::<Grid>().0[&start], entity);
    world.entity_mut(entity).insert(Tile(end));
    let grid = &world.resource::<Grid>().0;
    assert_eq!(grid.get(&end), Some(&entity));
    assert!(!grid.contains_key(&start));
    format!("Tile moved {start} → {end}; {} indexed cell", grid.len())
}

#[derive(Component)]
struct Callback(KeyCode, SystemId);

pub(super) fn ecs_panel(root: Entity, body: &str) -> impl Bundle {
    (
        ChildOf(root),
        Transform::default(),
        Pickable::IGNORE,
        Node {
            position_type: PositionType::Absolute,
            top: percent(24),
            left: percent(6),
            width: percent(88),
            padding: UiRect::all(px(16)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.025, 0.045, 0.075, 0.94)),
        Text::new(body),
        TextFont::from_font_size(19.),
    )
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        trigger_callbacks
            .after(bevy_controls::update)
            .run_if(any_with_component::<Callback>),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "one_shot_systems" {
        return false;
    }
    let panel = commands.spawn(ecs_panel(root, "Last triggered: —")).id();
    let callback = move |label: char, source: &'static str| {
        move |mut texts: Query<&mut Text>, mut calls: Local<u32>| {
            *calls += 1;
            info!("{label}: One shot system registered with {source} was triggered");
            if let Ok(mut text) = texts.get_mut(panel) {
                text.0 = format!("Last triggered: {label}\nSystem {label} calls: {}", *calls);
            }
        }
    };
    // Parent the registrations themselves so their local state leaves with the lab.
    let a = commands.register_system(callback('A', "Commands"));
    commands
        .entity(a.entity())
        .insert((ChildOf(root), Callback(KeyCode::KeyA, a)));
    commands.queue(move |world: &mut World| {
        let b = world.register_system(callback('B', "World"));
        world
            .entity_mut(b.entity())
            .insert((ChildOf(root), Callback(KeyCode::KeyB, b)));
    });
    true
}

fn trigger_callbacks(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    callbacks: Query<&Callback>,
    mut commands: Commands,
) {
    if blocked.is_some_and(|blocked| blocked.0) {
        return;
    }
    for callback in &callbacks {
        if keys.just_pressed(callback.0) {
            commands.run_system(callback.1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_queries_filter_mutate_and_read_back_named_arrays() {
        let trace = dynamic(
            &mut World::new(),
            "comp Pair 2, Label, Other
             spawn Pair 6, Label
             spawn Pair 5 9, Other
             spawn Pair 2 3
             query &mut Pair, Label || Other
             query &Pair, ?&Label",
        );
        let (writes, reads) = trace.split_once("query &Pair, ?&Label").unwrap();
        assert!(writes.contains("Pair [7, 1]"));
        assert!(writes.contains("Pair [6, 10]"));
        assert!(!writes.contains("Pair [3, 4]"));
        assert!(reads.contains("Pair [7, 1], Label []"));
        assert!(reads.contains("Pair [6, 10]"));
        assert!(reads.contains("Pair [2, 3]"));
    }

    #[test]
    fn dynamic_observers_route_by_runtime_event_key() {
        let trace = dynamic(&mut World::new(), "e Hit, Move\nt Hit\nt Move\nt Hit");
        assert_eq!(
            trace,
            "Hit observer calls: 1\nMove observer calls: 1\nHit observer calls: 2"
        );
    }

    #[test]
    fn each_key_runs_only_its_registered_system_on_the_edge() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("one_shot_systems", root, &mut world.commands()));
        world.flush();
        let panel = world
            .query_filtered::<Entity, With<Text>>()
            .single(world)
            .unwrap();
        let systems: HashMap<_, _> = world
            .query::<&Callback>()
            .iter(world)
            .map(|callback| (callback.0, callback.1))
            .collect();
        let a = systems[&KeyCode::KeyA];
        let b = systems[&KeyCode::KeyB];
        assert_ne!(a, b);
        let text = |app: &App| app.world().get::<Text>(panel).unwrap().0.clone();

        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        app.update();
        assert_eq!(text(&app), "Last triggered: A\nSystem A calls: 1");
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.update();
        // Direct invocation observes the same Local as the callback used by the key.
        app.world_mut().run_system(a).unwrap();
        assert_eq!(text(&app), "Last triggered: A\nSystem A calls: 2");

        app.insert_resource(ControlsBlocked(true));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyB);
        app.update();
        assert_eq!(text(&app), "Last triggered: A\nSystem A calls: 2");
        app.insert_resource(ControlsBlocked(false));
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.clear();
        keys.release(KeyCode::KeyB);
        keys.press(KeyCode::KeyB);
        app.update();
        assert_eq!(text(&app), "Last triggered: B\nSystem B calls: 1");

        app.world_mut().despawn(root);
        assert!(app.world_mut().run_system(a).is_err());
        assert!(app.world_mut().run_system(b).is_err());
    }
}
