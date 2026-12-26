//! Live lifecycle, fallible system parameter and event examples.
use crate::bevy_controls::ControlsBlocked;
use bevy::{prelude::*, time::DelayedCommandQueue};

const RED: Color = Color::srgb_u8(240, 79, 86);
const BLUE: Color = Color::srgb_u8(55, 138, 255);
const MINT: Color = Color::srgb_u8(94, 234, 194);
const GOLD: Color = Color::srgb_u8(255, 191, 86);
const SLATE: Color = Color::srgb_u8(44, 70, 99);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            remove_marker.run_if(any_with_component::<Square>),
            (edit_fleet, orbit, track, fleet_status).chain().run_if(any_with_component::<Scout>),
            keyboard_ripple.run_if(any_with_component::<Grid>),
            mine_controls.run_if(any_with_component::<Field>),
        ),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let setup: fn(Entity, &mut Commands) = match id {
        "removal_detection" => removal,
        "fallible_params" => fleet,
        "delayed_commands" => grid,
        "observers" => minefield,
        _ => return false,
    };
    let board = commands.spawn((
        rect(12., 19., 76., 68.),
        BackgroundColor(Color::srgb_u8(15, 27, 46)),
        ChildOf(root),
    )).id();
    setup(board, commands);
    true
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: percent(x),
        top: percent(y),
        width: percent(w),
        height: percent(h),
        border_radius: BorderRadius::all(px(5)),
        ..default()
    }
}

fn label(board: Entity, commands: &mut Commands, text: &str) -> Entity {
    commands.spawn((
        Text::new(text),
        TextFont::from_font_size(17.),
        rect(4., 89., 92., 10.),
        ChildOf(board),
    )).id()
}

#[derive(Component)]
struct Square;

#[derive(Component)]
struct Marker(Timer);

fn marker() -> Marker {
    Marker(Timer::from_seconds(2., TimerMode::Once))
}

fn removal(board: Entity, commands: &mut Commands) {
    commands.spawn((
        Square,
        marker(),
        Node {
            width: Val::Auto,
            aspect_ratio: Some(1.),
            left: percent(50),
            ..rect(0., 21., 0., 58.)
        },
        UiTransform::from_translation(Val2::percent(-50., 0.)),
        BackgroundColor(RED),
        ChildOf(board),
    )).observe(|event: On<Remove<Marker>>, mut colors: Query<&mut BackgroundColor, With<Square>>| {
        if let Ok(mut color) = colors.get_mut(event.entity) {
            color.0 = BLUE;
        }
    });
}

fn remove_marker(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut squares: Query<(Entity, Option<&mut Marker>, &mut BackgroundColor), With<Square>>,
    mut commands: Commands,
) {
    let toggle = !blocked.is_some_and(|b| b.0) && keys.just_pressed(KeyCode::Space);
    for (entity, marker_timer, mut color) in &mut squares {
        if let Some(mut timer) = marker_timer {
            if toggle || timer.0.tick(time.delta()).just_finished() {
                commands.entity(entity).remove::<Marker>();
            }
        } else if toggle {
            color.0 = RED;
            commands.entity(entity).insert(marker());
        }
    }
}

#[derive(Component)]
struct Scout(Vec2);

#[derive(Component)]
struct Enemy(f32);

impl Enemy {
    fn position(&self) -> Vec2 {
        Vec2::new(50., 44.) + Vec2::from_angle(self.0) * Vec2::new(35., 31.)
    }
}

#[derive(Component)]
struct FleetStatus;

fn fleet(board: Entity, commands: &mut Commands) {
    ship(board, commands, Vec2::new(50., 44.), MINT).insert(Scout(Vec2::new(50., 44.)));
    let status = label(board, commands, "0 enemies  /  waiting");
    commands.entity(status).insert(FleetStatus);
}

fn ship<'a>(board: Entity, commands: &'a mut Commands, pos: Vec2, color: Color) -> EntityCommands<'a> {
    let mut ship = commands.spawn((
        rect(pos.x - 2., pos.y - 2., 4., 4.),
        BackgroundColor(color),
        ChildOf(board),
    ));
    ship.with_children(|body| {
        body.spawn((rect(10., -45., 32., 190.), BackgroundColor(color)));
        body.spawn((rect(72., 28., 34., 44.), BackgroundColor(Color::WHITE)));
    });
    ship
}

fn edit_fleet(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    board: Single<&ChildOf, With<Scout>>,
    enemies: Query<(Entity, &Enemy)>,
    mut commands: Commands,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    if keys.just_pressed(KeyCode::KeyA) {
        let angle = enemies.iter().last().map_or(0., |(_, enemy)| enemy.0 + 2.4);
        let enemy = Enemy(angle);
        ship(board.parent(), &mut commands, enemy.position(), RED).insert(enemy);
    }
    if keys.just_pressed(KeyCode::KeyR) {
        if let Some((entity, _)) = enemies.iter().last() {
            commands.entity(entity).despawn();
        }
    }
}

fn place(node: &mut Node, position: Vec2) {
    node.left = percent(position.x - 2.);
    node.top = percent(position.y - 2.);
}

// Bevy skips orbit for an empty fleet and track for anything but one enemy.
fn orbit(time: Res<Time>, mut enemies: Populated<(&mut Enemy, &mut Node, &mut UiTransform)>) {
    for (mut enemy, mut node, mut transform) in &mut enemies {
        enemy.0 += time.delta_secs() * 0.75;
        place(&mut node, enemy.position());
        transform.rotation = Rot2::radians(enemy.0 + std::f32::consts::FRAC_PI_2);
    }
}

fn track(time: Res<Time>, enemy: Single<&Enemy>, scout: Single<(&mut Scout, &mut Node, &mut UiTransform)>) {
    let (mut scout, mut node, mut transform) = scout.into_inner();
    let offset = enemy.position() - scout.0;
    transform.rotation = Rot2::radians(offset.to_angle());
    let step = (offset.length() - 9.).max(0.).min(time.delta_secs() * 32.);
    scout.0 += offset.normalize_or_zero() * step;
    place(&mut node, scout.0);
}

fn fleet_status(enemies: Query<&Enemy>, mut status: Single<&mut Text, With<FleetStatus>>) {
    let message = match enemies.iter().count() {
        0 => "0 enemies  /  waiting".to_owned(),
        1 => "1 enemy  /  tracking".to_owned(),
        n => format!("{n} enemies  /  tracking suspended"),
    };
    if status.0 != message {
        status.0 = message;
    }
}

#[derive(Component)]
struct Grid;

#[derive(Component)]
struct Cell(Vec2);

fn grid(board: Entity, commands: &mut Commands) {
    commands.entity(board).insert(Grid);
    let mut cells = Vec::new();
    for y in -4..=4 {
        for x in -6..=6 {
            let pos = Vec2::new(x as f32, y as f32);
            cells.push(commands.spawn((
                Cell(pos),
                rect(47. - pos.x * 7.2, 45.5 - pos.y * 10.6, 6., 9.),
                BackgroundColor(SLATE),
                ChildOf(board),
            )).id());
        }
    }
    commands.spawn(Observer::new(click_cell).with_entities(cells));
}

fn click_cell(
    click: On<PointerClick>,
    blocked: Option<Res<ControlsBlocked>>,
    cells: Query<(Entity, &Cell, &ChildOf)>,
    mut commands: Commands,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    if let Ok((_, cell, board)) = cells.get(click.entity) {
        ripple(board.parent(), cell.0, &cells, &mut commands);
    }
}

fn keyboard_ripple(
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    board: Single<Entity, With<Grid>>,
    cells: Query<(Entity, &Cell, &ChildOf)>,
    mut commands: Commands,
) {
    if !blocked.is_some_and(|b| b.0) && keys.just_pressed(KeyCode::Space) {
        ripple(*board, Vec2::ZERO, &cells, &mut commands);
    }
}

fn ripple(board: Entity, origin: Vec2, cells: &Query<(Entity, &Cell, &ChildOf)>, commands: &mut Commands) {
    // DelayedCommands spawns its own queue entities on drop. Parent only the
    // batch we're about to enqueue so closing the lab also cancels its timers.
    let scope = commands.add_observer(move |add: On<Add<DelayedCommandQueue>>, mut commands: Commands, mut queues: Query<&mut DelayedCommandQueue>| {
        queues.get_mut(add.entity).unwrap().queue.silence_drop_warning();
        commands.entity(add.entity).insert(ChildOf(board));
    }).id();
    {
        let mut delayed = commands.delayed();
        for (entity, cell, parent) in cells {
            if parent.parent() != board {
                continue;
            }
            let delay = cell.0.distance(origin) * 0.14;
            for (offset, color) in [(0., Color::WHITE), (0.14, MINT), (0.42, SLATE)] {
                delayed.secs(delay + offset).entity(entity).try_insert(BackgroundColor(color));
            }
        }
    }
    commands.entity(scope).despawn();
}

#[derive(Component)]
struct Field {
    paused: bool,
    status: Entity,
}

#[derive(Component)]
struct Mine {
    position: Vec2,
    armed: bool,
    fuse: Timer,
}

#[derive(Event)]
struct Blast {
    board: Entity,
    center: Vec2,
}

#[derive(EntityEvent)]
struct Detonate {
    entity: Entity,
}

fn minefield(board: Entity, commands: &mut Commands) {
    let status = label(board, commands, "Armed  /  select a mine");
    commands.entity(board).insert(Field { paused: false, status });
    let mut mines = Vec::new();
    for center in [Vec2::new(21., 32.), Vec2::new(50., 57.), Vec2::new(79., 32.)] {
        for offset in [(0., 0.), (-7., -8.), (7., 8.), (0., 16.), (0., -16.)] {
            let position = center + Vec2::from(offset);
            mines.push(commands.spawn((
                Mine { position, armed: true, fuse: Timer::from_seconds(0.2, TimerMode::Once) },
                Node {
                    border_radius: BorderRadius::MAX,
                    border: UiRect::all(px(3)),
                    ..rect(position.x - 3., position.y - 4.5, 6., 9.)
                },
                BorderColor::all(GOLD),
                BackgroundColor(RED),
                ChildOf(board),
            )).id());
        }
    }
    commands.spawn(Observer::new(click_mine).with_entities(mines.iter().copied()));
    commands.spawn(Observer::new(detonate).with_entities(mines));
    commands.spawn((Observer::new(spread).run_if(explosions_enabled), ChildOf(board)));
}

fn explosions_enabled(fields: Query<&Field>) -> bool {
    fields.iter().any(|field| !field.paused)
}

fn click_mine(
    click: On<PointerClick>,
    blocked: Option<Res<ControlsBlocked>>,
    mines: Query<(&Mine, &ChildOf)>,
    mut commands: Commands,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    if let Ok((mine, parent)) = mines.get(click.entity) {
        if mine.armed {
            commands.trigger(Blast { board: parent.parent(), center: mine.position });
        }
    }
}

fn spread(blast: On<Blast>, mines: Query<(Entity, &Mine, &ChildOf)>, mut commands: Commands) {
    for (entity, mine, parent) in &mines {
        if mine.armed && parent.parent() == blast.board && mine.position.distance(blast.center) < 11. {
            commands.trigger(Detonate { entity });
        }
    }
}

fn detonate(
    event: On<Detonate>,
    mut mines: Query<(&mut Mine, &mut BackgroundColor, &mut BorderColor)>,
) {
    let Ok((mut mine, mut color, mut border)) = mines.get_mut(event.entity) else { return };
    if mine.armed {
        mine.armed = false;
        color.0 = GOLD;
        *border = BorderColor::all(Color::WHITE);
    }
}

fn mine_controls(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut field: Single<&mut Field>,
    mut mines: Query<(&mut Mine, &ChildOf, &mut BackgroundColor, &mut BorderColor)>,
    mut labels: Query<&mut Text>,
    mut commands: Commands,
) {
    let enabled = !blocked.is_some_and(|b| b.0);
    if enabled && keys.just_pressed(KeyCode::Space) {
        field.paused = !field.paused;
    }
    let mut remaining = 0;
    for (mut mine, parent, mut color, mut border) in &mut mines {
        if enabled && keys.just_pressed(KeyCode::KeyR) {
            mine.armed = true;
            mine.fuse.reset();
            color.0 = RED;
            *border = BorderColor::all(GOLD);
        } else if !field.paused && !mine.armed && mine.fuse.tick(time.delta()).just_finished() {
            color.0 = SLATE;
            *border = BorderColor::all(GOLD);
            commands.trigger(Blast { board: parent.parent(), center: mine.position });
        }
        remaining += usize::from(mine.armed);
    }
    if let Ok(mut text) = labels.get_mut(field.status) {
        let state = if field.paused { "Paused" } else { "Active" };
        let message = format!("{state}  /  {remaining} mines armed");
        if text.0 != message {
            text.0 = message;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::time::TimeUpdateStrategy;
    use std::time::Duration;

    fn scene(id: &str) -> (App, Entity, u32) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
            .init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        app.update();
        let world = app.world_mut();
        let baseline = world.entities().count_spawned();
        let root = world.spawn_empty().id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        app.update();
        (app, root, baseline)
    }

    fn press(app: &mut App, key: KeyCode) {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
    }

    fn close(app: &mut App, root: Entity, baseline: u32) {
        app.world_mut().despawn(root);
        app.update();
        assert_eq!(app.world().entities().count_spawned(), baseline);
    }

    #[test]
    fn removal_preserves_the_square() {
        let (mut app, root, baseline) = scene("removal_detection");
        let world = app.world_mut();
        let square = world.query_filtered::<Entity, With<Square>>().single(world).unwrap();
        assert_eq!(world.get::<BackgroundColor>(square).unwrap().0, RED);
        for _ in 0..20 {
            app.update();
        }
        assert!(app.world().get::<Marker>(square).is_none());
        assert_eq!(app.world().get::<BackgroundColor>(square).unwrap().0, BLUE);
        press(&mut app, KeyCode::Space);
        assert!(app.world().get::<Marker>(square).is_some());
        close(&mut app, root, baseline);
    }

    #[test]
    fn tracking_requires_one_ship() {
        let (mut app, root, baseline) = scene("fallible_params");
        let position = |world: &mut World| world.query::<&Scout>().single(world).unwrap().0;
        let start = position(app.world_mut());
        app.update();
        assert_eq!(position(app.world_mut()), start);
        press(&mut app, KeyCode::KeyA);
        let tracking = position(app.world_mut());
        assert_ne!(tracking, start);
        press(&mut app, KeyCode::KeyA);
        app.update();
        assert_eq!(position(app.world_mut()), tracking);
        press(&mut app, KeyCode::KeyR);
        assert_ne!(position(app.world_mut()), tracking);
        close(&mut app, root, baseline);
    }

    #[test]
    fn delayed_rings_and_queues_are_scoped() {
        let (mut app, root, baseline) = scene("delayed_commands");
        let lit = |world: &mut World| world.query_filtered::<&BackgroundColor, With<Cell>>()
            .iter(world).filter(|c| c.0 != SLATE).count();
        assert_eq!(lit(app.world_mut()), 0);
        press(&mut app, KeyCode::Space);
        app.update();
        assert_eq!(lit(app.world_mut()), 1);
        app.update();
        assert!(lit(app.world_mut()) > 1);
        close(&mut app, root, baseline);
    }

    #[test]
    fn paused_and_distant_mines_do_not_explode() {
        let (mut app, root, baseline) = scene("observers");
        let world = app.world_mut();
        let board = world.query_filtered::<Entity, With<Field>>().single(world).unwrap();
        let blast = |app: &mut App| {
            app.world_mut().trigger(Blast { board, center: Vec2::new(21., 16.) });
            app.world_mut().flush();
        };
        let armed = |world: &mut World| world.query::<&Mine>().iter(world).filter(|m| m.armed).count();
        press(&mut app, KeyCode::Space);
        blast(&mut app);
        assert_eq!(armed(app.world_mut()), 15);
        press(&mut app, KeyCode::Space);
        blast(&mut app);
        assert_eq!(armed(app.world_mut()), 13);
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(armed(app.world_mut()), 10);
        press(&mut app, KeyCode::KeyR);
        assert_eq!(armed(app.world_mut()), 15);
        close(&mut app, root, baseline);
    }
}
