//! Closed, in-memory JSON-RPC examples. Only the fixtures below can issue calls.
use std::{any::TypeId, time::Duration};

use bevy::{
    camera::NormalizedRenderTarget,
    input::{
        keyboard::{Key, KeyboardInput},
        ButtonState,
    },
    input_focus::{FocusCause, FocusedInput, InputFocus},
    picking::{
        backend::HitData,
        events::{Pointer, PointerClick, PointerPress, PointerRelease},
        pointer::{Location, PointerButton, PointerId},
    },
    prelude::*,
    ui_widgets::{Activate, Button, ButtonPlugin},
};
use serde_json::{json, Value};

#[derive(Component)]
struct Cube;

#[derive(Resource, Default)]
struct Activations(u32);

// Both ends serialize to bytes. There is no listener, general-purpose command
// executor, or access to the host World. Paths and inputs are fixed here.
fn request(app: &mut App, id: u32, method: &str, params: Value) -> Option<Value> {
    let bytes = serde_json::to_vec(&json!({
        "jsonrpc": "2.0", "id": id, "method": method, "params": params
    }))
    .ok()?;
    let req: Value = serde_json::from_slice(&bytes).ok()?;
    let world = app.world_mut();
    let params = &req["params"];
    let result = match req["method"].as_str()? {
        "world.query" => {
            let filter = params["filter"].as_str()?;
            let mut query = world.query::<(
                Entity,
                &Name,
                Option<&Transform>,
                Option<&ChildOf>,
                Has<Cube>,
            )>();
            let rows: Vec<_> = query
                .iter(world)
                .filter(|(_, _, transform, parent, cube)| match filter {
                    "all" => true,
                    "roots" => parent.is_none(),
                    "transforms" => transform.is_some(),
                    "cubes" => *cube,
                    _ => false,
                })
                .map(|(entity, name, transform, parent, _)| {
                    json!({
                        "entity": entity.to_bits(), "name": name.as_str(),
                        "parent": parent.map(|p| p.parent().to_bits()),
                        "translation": transform.map(|t| t.translation.to_array()),
                    })
                })
                .collect();
            Value::Array(rows)
        }
        "world.mutate_components" if params["path"] == ".translation.x" => {
            let entity = Entity::try_from_bits(params["entity"].as_u64()?)?;
            let mut transform = world
                .get_reflect_mut(entity, TypeId::of::<Transform>())
                .ok()?;
            *transform.path_mut::<f32>("translation.x").ok()? = params["value"].as_f64()? as f32;
            Value::Null
        }
        "world.write_message" if params["message"] == "AppExit" => {
            world.write_message(AppExit::Success)?;
            Value::Null
        }
        "input.click" => {
            let button = world
                .query_filtered::<Entity, With<Button>>()
                .single(world)
                .ok()?;
            click(world, button);
            Value::Null
        }
        "input.key" if params["key_code"] == "Space" => {
            let entity = world
                .query_filtered::<Entity, With<Button>>()
                .single(world)
                .ok()?;
            let mut focus = world.resource_mut::<InputFocus>();
            focus.set(entity, FocusCause::Navigated);
            let target = focus.get()?;
            let window = world.spawn_empty().id();
            let key = KeyboardInput {
                key_code: KeyCode::Space,
                logical_key: Key::Space,
                state: ButtonState::Pressed,
                text: None,
                repeat: false,
                window,
            };
            world.trigger(FocusedInput::new(target, key, window));
            world.flush();
            Value::Null
        }
        "world.get_resources" => json!({"activations": world.get_resource::<Activations>()?.0}),
        _ => return None,
    };
    let bytes = serde_json::to_vec(&json!({
        "jsonrpc": "2.0", "id": req["id"], "result": result
    }))
    .ok()?;
    let mut response: Value = serde_json::from_slice(&bytes).ok()?;
    (response["jsonrpc"] == "2.0" && response["id"] == id).then(|| response["result"].take())
}

fn click(world: &mut World, entity: Entity) {
    let pointer = Pointer::new(
        PointerId::Mouse,
        Location {
            target: NormalizedRenderTarget::None {
                width: 100,
                height: 100,
            },
            position: Vec2::splat(50.),
        },
    );
    let button = PointerButton::Primary;
    let hit = HitData::new(world.spawn(Camera::default()).id(), 0., None, None);
    world.trigger(PointerPress {
        entity,
        pointer: pointer.clone(),
        button,
        hit: hit.clone(),
        count: 1,
    });
    world.flush();
    world.trigger(PointerClick {
        entity,
        pointer: pointer.clone(),
        button,
        hit: hit.clone(),
        duration: Duration::from_millis(50),
        count: 1,
    });
    world.trigger(PointerRelease {
        entity,
        pointer,
        button,
        hit,
    });
    world.flush();
}

fn buttons(app: &mut App, keyboard: bool) -> Option<String> {
    app.add_plugins(ButtonPlugin)
        .init_resource::<InputFocus>()
        .init_resource::<Activations>();
    app.world_mut()
        .spawn((Button, Node::default()))
        .observe(|_: On<Activate>, mut count: ResMut<Activations>| count.0 += 1);
    app.update();
    request(app, 1, "input.click", json!({}))?;
    let clicks = request(app, 2, "world.get_resources", json!({}))?["activations"].as_u64()?;
    if !keyboard {
        return Some(format!(
            "Pointer press + click + release: {clicks} activation(s)"
        ));
    }
    request(app, 3, "input.key", json!({"key_code":"Space"}))?;
    let total = request(app, 4, "world.get_resources", json!({}))?["activations"].as_u64()?;
    let passed = clicks == 1 && total == 2;
    Some(format!(
        "Activations after click: {clicks}; after Space: {total}\nCheck passed: {passed}"
    ))
}

fn query(app: &mut App, id: u32, filter: &str) -> Option<Vec<Value>> {
    match request(app, id, "world.query", json!({"filter":filter}))? {
        Value::Array(rows) => Some(rows),
        _ => None,
    }
}

fn edit(app: &mut App, id: u32, row: &Value) -> Option<()> {
    request(
        app,
        id,
        "world.mutate_components",
        json!({
            "entity":row["entity"], "path":".translation.x", "value":7.0
        }),
    )?;
    Some(())
}

fn server(app: &mut App) -> Option<String> {
    app.add_systems(
        Update,
        |mut cubes: Query<&mut Transform, With<Cube>>, mut tick: Local<u32>| {
            for mut cube in &mut cubes {
                cube.translation.y = 1.5 - (*tick as f32 * 0.1).cos();
            }
            *tick += 1;
        },
    );
    let cube = app
        .world_mut()
        .spawn((Cube, Name::new("Cube"), Transform::IDENTITY))
        .id();
    app.update();
    let before = query(app, 1, "cubes")?;
    edit(app, 2, before.first()?)?;
    app.update();
    let after = query(app, 3, "cubes")?;
    app.world_mut().entity_mut(cube).remove::<Cube>();
    let remaining = query(app, 4, "cubes")?.len();
    Some(format!(
        "Cube translation: {} -> {}\nAfter marker removal: {remaining} cubes",
        before.first()?["translation"],
        after.first()?["translation"]
    ))
}

fn hierarchy(app: &mut App, inspector: bool) -> Option<String> {
    let root = app
        .world_mut()
        .spawn((Name::new("Base"), Transform::from_xyz(2., 3., 4.)))
        .id();
    app.world_mut()
        .spawn((Name::new("Child"), ChildOf(root), Transform::IDENTITY));
    app.world_mut().spawn(Name::new("Label"));
    let all = query(app, 1, "all")?;
    if !inspector {
        let transforms = query(app, 2, "transforms")?.len();
        let roots = query(app, 3, "roots")?.len();
        request(app, 4, "world.write_message", json!({"message":"AppExit"}))?;
        return Some(format!(
            "{} named entities, {transforms} transforms, {roots} roots\nScratch exit: {:?}",
            all.len(),
            app.should_exit()?
        ));
    }
    let mut mirror = World::new();
    let mut ids = std::collections::HashMap::new();
    for row in &all {
        let entity = mirror
            .spawn(Name::new(row["name"].as_str()?.to_owned()))
            .id();
        ids.insert(row["entity"].as_u64()?, entity);
    }
    let child = all.iter().find(|row| !row["parent"].is_null())?;
    let local = *ids.get(&child["entity"].as_u64()?)?;
    let parent = *ids.get(&child["parent"].as_u64()?)?;
    mirror.entity_mut(local).insert(ChildOf(parent));
    edit(app, 2, child)?;
    let updated = query(app, 3, "transforms")?;
    let row = updated
        .iter()
        .find(|row| row["entity"] == child["entity"])?;
    let parent = mirror.get::<ChildOf>(local)?.parent();
    Some(format!(
        "Mirror: {} > {}\nChild translation: {} -> {}",
        mirror.get::<Name>(parent)?,
        mirror.get::<Name>(local)?,
        child["translation"],
        row["translation"]
    ))
}

pub(super) fn run(id: &str) -> Option<String> {
    let example: fn(&mut App) -> Option<String> = match id {
        "client" => |app| hierarchy(app, false),
        "server" => server,
        "app_under_test" => |app| buttons(app, false),
        "integration_test" => |app| buttons(app, true),
        "remote_inspector" => |app| hierarchy(app, true),
        _ => return None,
    };
    let mut app = App::new();
    app.register_type::<Transform>();
    let result = example(&mut app).unwrap_or_else(|| "Scratch request failed".to_owned());
    Some(format!(
        "Local JSON-RPC subset (no network or BRP plugin)\n{result}"
    ))
}
