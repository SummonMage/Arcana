//! A local BRP client. Only the scratch app receives protocol requests; the
//! scene owns the client, server and all of the visuals through its lab root.
use super::{brp, query};
use crate::bevy_controls::ControlsBlocked;
use bevy::{app::SubApp, platform::cell::SyncCell, prelude::*, reflect::TypePath};
use bevy_remote::{
    builtin_methods::{
        BRP_MUTATE_COMPONENTS_METHOD, BRP_REPARENT_ENTITIES_METHOD, BRP_SPAWN_ENTITY_METHOD,
    },
    RemotePlugin,
};
use serde_json::json;

const LANES: [f32; 6] = [3., 2., 4., 1., 5., 0.];
const GOLD: Color = Color::srgb(1., 0.76, 0.27);
const CYAN: Color = Color::srgb(0.28, 0.88, 1.);
const INK: Color = Color::srgb(0.03, 0.05, 0.09);

#[derive(Component)]
struct Client {
    server: SyncCell<SubApp>,
    base: Entity,
    selected: Entity,
    cubes: Vec<Mirror>,
    refreshes: u32,
    poll: Option<Timer>,
}

struct Mirror {
    entity: Entity,
    name: String,
    position: Vec3,
}

fn spawn_cube(app: &mut App, base: Entity, index: usize) -> Option<Entity> {
    let response = brp(
        app,
        1,
        BRP_SPAWN_ENTITY_METHOD,
        json!({"components": {
            (Name::type_path()): format!("Cube {}", index + 1),
            (Transform::type_path()): Transform::from_xyz(0., LANES[index], 0.),
        }}),
    )?;
    let entity: Entity = serde_json::from_value(response["entity"].clone()).ok()?;
    brp(
        app,
        2,
        BRP_REPARENT_ENTITIES_METHOD,
        json!({"entities": [entity], "parent": base}),
    )?;
    Some(entity)
}

fn snapshot(app: &mut App, base: Entity) -> Option<Vec<Mirror>> {
    let rows = query(app, 4, json!({"with": [ChildOf::type_path()]}))?;
    let mut cubes = Vec::new();
    for row in rows {
        let child: ChildOf =
            serde_json::from_value(row.components.get(ChildOf::type_path())?.clone()).ok()?;
        if child.parent() == base {
            let transform: Transform =
                serde_json::from_value(row.components.get(Transform::type_path())?.clone()).ok()?;
            cubes.push(Mirror {
                entity: row.entity,
                name: row.components.get(Name::type_path())?.as_str()?.to_owned(),
                position: transform.translation,
            });
        }
    }
    cubes.sort_by(|a, b| a.name.cmp(&b.name));
    Some(cubes)
}

enum Action {
    Refresh,
    Spawn,
    Next,
    Move(f32),
}

impl Client {
    fn new(animated: bool) -> Option<Self> {
        let mut app = App::new();
        app.register_type::<Name>()
            .register_type::<Transform>()
            .register_type::<ChildOf>()
            .add_plugins(RemotePlugin::default());
        if animated {
            app.add_systems(Update, bounce);
        }
        let base = app.world_mut().spawn(Name::new("Base")).id();
        app.update();
        let selected = spawn_cube(&mut app, base, 0)?;
        let cubes = snapshot(&mut app, base)?;
        Some(Self {
            server: SyncCell::new(std::mem::take(app.main_mut())),
            base,
            selected,
            cubes,
            refreshes: 1,
            poll: animated.then(|| Timer::from_seconds(0.1, TimerMode::Repeating)),
        })
    }

    fn send(&mut self, action: Action) -> Option<()> {
        // Keep the main sub-app, not the non-Send runner. Like Bevy's own
        // SubApp::run_as_app, lend it to an empty App for each update.
        let mut app = App::empty();
        std::mem::swap(app.main_mut(), self.server.get());
        let result = self.request(&mut app, action);
        std::mem::swap(app.main_mut(), self.server.get());
        result
    }

    fn request(&mut self, app: &mut App, action: Action) -> Option<()> {
        let index = self.cubes.iter().position(|c| c.entity == self.selected)?;
        match action {
            Action::Spawn if self.cubes.len() < LANES.len() => {
                self.selected = spawn_cube(app, self.base, self.cubes.len())?;
            }
            Action::Next => self.selected = self.cubes[(index + 1) % self.cubes.len()].entity,
            Action::Move(delta) => {
                let x = (self.cubes[index].position.x + delta).clamp(-4., 4.);
                brp(
                    app,
                    3,
                    BRP_MUTATE_COMPONENTS_METHOD,
                    json!({
                        "entity": self.selected, "component": Transform::type_path(),
                        "path": "translation.x", "value": x,
                    }),
                )?;
            }
            _ => {}
        }
        self.cubes = snapshot(app, self.base)?;
        self.refreshes += 1;
        Some(())
    }

    fn hierarchy(&self) -> String {
        let mode = if self.poll.is_some() {
            "BRP server"
        } else {
            "BRP inspector"
        };
        let mut body = format!(
            "{mode}   /   query {}\n\nBase  {}\n",
            self.refreshes, self.base
        );
        for cube in &self.cubes {
            let cursor = if cube.entity == self.selected {
                ">"
            } else {
                " "
            };
            body.push_str(&format!("{cursor}  |- {}  {}\n", cube.name, cube.entity));
        }
        if let Some(cube) = self.cubes.iter().find(|c| c.entity == self.selected) {
            let p = cube.position;
            body.push_str(&format!(
                "\n{}.translation\nx {:+.1}   y {:+.2}",
                cube.name, p.x, p.y
            ));
        }
        if self.cubes.len() == LANES.len() {
            body.push_str("\nAll lanes occupied");
        }
        body
    }
}

fn bounce(mut cubes: Query<&mut Transform, With<ChildOf>>, mut phase: Local<f32>) {
    *phase += 0.25;
    for mut cube in &mut cubes {
        let lane = cube.translation.y.round();
        cube.translation.y = lane + 0.28 * (*phase + lane).sin();
    }
}

#[derive(Component)]
struct Marker {
    client: Entity,
    index: usize,
}

fn place(client: &Client, index: usize, node: &mut Node, color: &mut BackgroundColor) {
    let Some(cube) = client.cubes.get(index) else {
        node.display = Display::None;
        return;
    };
    node.display = Display::Flex;
    node.left = percent(50. + 10. * cube.position.x);
    node.top = percent(85. - 14. * cube.position.y);
    color.0 = if cube.entity == client.selected {
        GOLD
    } else {
        CYAN
    };
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let animated = match id {
        "server" => true,
        "remote_inspector" => false,
        _ => return false,
    };
    let panel = commands
        .spawn((
            ChildOf(root),
            Pickable::IGNORE,
            Node {
                position_type: PositionType::Absolute,
                top: percent(15),
                left: percent(6),
                width: percent(88),
                height: percent(70),
                padding: UiRect::all(px(12)),
                ..default()
            },
            BackgroundColor(INK),
        ))
        .id();
    let Some(client) = Client::new(animated) else {
        commands.spawn((ChildOf(panel), Text::new("Local BRP connection failed")));
        return true;
    };
    let inspector = commands
        .spawn((
            ChildOf(panel),
            Pickable::IGNORE,
            Node {
                width: percent(38),
                ..default()
            },
            Text::new(client.hierarchy()),
            TextFont::from_font_size(16.),
            TextColor(CYAN),
        ))
        .id();
    let chart = commands
        .spawn((
            ChildOf(panel),
            Pickable::IGNORE,
            Node {
                flex_grow: 1.,
                ..default()
            },
            BackgroundColor(Color::srgb(0.055, 0.1, 0.16)),
        ))
        .id();
    for tick in 1..=9 {
        commands.spawn((
            ChildOf(chart),
            Pickable::IGNORE,
            Node {
                position_type: PositionType::Absolute,
                left: percent(10 * tick),
                width: px(1),
                height: percent(100),
                ..default()
            },
            BackgroundColor(Color::srgb(0.12, 0.22, 0.3)),
        ));
    }
    for index in 0..LANES.len() {
        let mut node = Node {
            position_type: PositionType::Absolute,
            width: px(26),
            height: px(26),
            margin: UiRect::all(px(-13)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border: UiRect::bottom(px(4)),
            ..default()
        };
        let mut color = BackgroundColor(CYAN);
        place(&client, index, &mut node, &mut color);
        commands.spawn((
            ChildOf(chart),
            Pickable::IGNORE,
            Marker {
                client: inspector,
                index,
            },
            node,
            color,
            BorderColor::all(Color::srgba(0., 0., 0., 0.32)),
            Text::new((index + 1).to_string()),
            TextFont::from_font_size(16.),
            TextColor(INK),
        ));
    }
    commands.entity(inspector).insert(client);
    true
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(Update, update.run_if(any_with_component::<Client>));
}

fn update(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    time: Option<Res<Time>>,
    mut clients: Query<(Entity, &mut Client, &mut Text)>,
    mut markers: Query<(&Marker, &mut Node, &mut BackgroundColor)>,
) {
    let pressed = |key| {
        !blocked.as_deref().is_some_and(|b| b.0)
            && keys.as_deref().is_some_and(|k| k.just_pressed(key))
    };
    for (entity, mut client, mut text) in &mut clients {
        let poll = client.poll.as_mut().is_some_and(|timer| {
            time.as_ref()
                .is_some_and(|time| timer.tick(time.delta()).just_finished())
        });
        let action = if pressed(KeyCode::KeyN) {
            Action::Spawn
        } else if pressed(KeyCode::Tab) {
            Action::Next
        } else if pressed(KeyCode::ArrowLeft) {
            Action::Move(-1.)
        } else if pressed(KeyCode::ArrowRight) {
            Action::Move(1.)
        } else if pressed(KeyCode::KeyR) || poll {
            Action::Refresh
        } else {
            continue;
        };
        if client.send(action).is_none() {
            text.0 = "BRP request failed".into();
            continue;
        }
        text.0 = client.hierarchy();
        for (marker, mut node, mut color) in &mut markers {
            if marker.client == entity {
                place(&client, marker.index, &mut node, &mut color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(key);
        app.update();
    }

    #[test]
    fn inspector_keys_round_trip_through_brp_and_redraw_the_mirror() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(!spawn("client", root, &mut world.commands()));
        assert!(spawn("remote_inspector", root, &mut world.commands()));
        world.flush();
        let inspector = world
            .query_filtered::<Entity, With<Client>>()
            .single(world)
            .unwrap();
        press(&mut app, KeyCode::KeyN);
        press(&mut app, KeyCode::ArrowRight);
        press(&mut app, KeyCode::KeyR);
        let world = app.world_mut();
        let client = world.get::<Client>(inspector).unwrap();
        assert_eq!(client.refreshes, 4);
        assert_eq!(client.cubes.len(), 2);
        assert_eq!(client.cubes[1].position.x, 1.);
        assert!(world
            .get::<Text>(inspector)
            .unwrap()
            .0
            .contains(">  |- Cube 2"));
        let (_, node, color) = world
            .query::<(&Marker, &Node, &BackgroundColor)>()
            .iter(world)
            .find(|(marker, _, _)| marker.index == 1)
            .unwrap();
        assert_eq!(node.left, percent(60));
        assert_eq!(color.0, GOLD);
        assert!(!world.contains_resource::<bevy_remote::BrpSender>());
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::ArrowLeft);
        let world = app.world_mut();
        let client = world.get::<Client>(inspector).unwrap();
        assert_eq!(client.cubes[0].position.x, -1.);
        assert_eq!(client.cubes[1].position.x, 1.);
        world.despawn(root);
        assert!(world.get::<Client>(inspector).is_none());
        assert_eq!(world.query::<&Marker>().iter(world).count(), 0);
    }

    #[test]
    fn server_poll_runs_its_own_schedule_without_keyboard_input() {
        let mut app = App::new();
        app.init_resource::<Time>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(spawn("server", root, &mut world.commands()));
        world.flush();
        let mut clients = world.query::<&Client>();
        let before = clients.single(world).unwrap().cubes[0].position;
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(110));
        app.update();
        let client = clients.single(app.world()).unwrap();
        assert_eq!(client.refreshes, 2);
        assert_ne!(client.cubes[0].position.y, before.y);
    }
}
