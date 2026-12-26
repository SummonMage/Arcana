//! Closed, in-memory JSON-RPC examples. Only the fixtures below can issue calls.
use std::time::Duration;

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
    reflect::TypePath,
    ui_widgets::{Activate, Button, ButtonPlugin},
};
use bevy_remote::{
    builtin_methods::{
        BrpQueryResponse, BrpQueryRow, BRP_MUTATE_COMPONENTS_METHOD, BRP_QUERY_METHOD,
        BRP_REMOVE_COMPONENTS_METHOD, BRP_REPARENT_ENTITIES_METHOD, BRP_WRITE_MESSAGE_METHOD,
    },
    BrpMessage, BrpRequest, BrpResponse, BrpSender, RemotePlugin,
};
use serde_json::{json, Value};

#[derive(Component, Reflect)]
#[reflect(Component)]
struct Cube;

#[derive(Resource, Default)]
struct Activations(u32);

// Only the button fixtures use these local input commands.
fn request(app: &mut App, id: u32, method: &str, params: Value) -> Option<Value> {
    let bytes = serde_json::to_vec(&json!({
        "jsonrpc": "2.0", "id": id, "method": method, "params": params
    }))
    .ok()?;
    let req: Value = serde_json::from_slice(&bytes).ok()?;
    let world = app.world_mut();
    let params = &req["params"];
    let result = match req["method"].as_str()? {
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

// A one-shot transport for the scratch app's BRP mailbox. No HTTP plugin or
// listener is installed, and the host World is never passed to this module.
fn brp(app: &mut App, id: u32, method: &str, params: Value) -> Option<Value> {
    let bytes = serde_json::to_vec(&BrpRequest {
        method: method.to_owned(),
        id: Some(json!(id)),
        params: Some(params),
    })
    .ok()?;
    let req: BrpRequest = serde_json::from_slice(&bytes).ok()?;
    let (sender, receiver) = async_channel::bounded(1);
    app.world()
        .get_resource::<BrpSender>()?
        .try_send(BrpMessage {
            method: req.method,
            params: req.params,
            sender,
        })
        .ok()?;
    app.update();
    let response = BrpResponse::new(req.id, receiver.try_recv().ok()?);
    let bytes = serde_json::to_vec(&response).ok()?;
    let mut response: Value = serde_json::from_slice(&bytes).ok()?;
    if response["jsonrpc"] != "2.0" || response["id"] != id {
        return None;
    }
    Some(response.get_mut("result")?.take())
}

fn query(app: &mut App, id: u32, filter: Value) -> Option<BrpQueryResponse> {
    let rows = brp(
        app,
        id,
        BRP_QUERY_METHOD,
        json!({
            "data": {
                "components": [Name::type_path()],
                "option": [Transform::type_path(), ChildOf::type_path()],
            },
            "filter": filter,
        }),
    )?;
    serde_json::from_value(rows).ok()
}

fn translation(row: &BrpQueryRow) -> Option<&Value> {
    row.components
        .get(Transform::type_path())?
        .get("translation")
}

fn edit(app: &mut App, id: u32, entity: Entity) -> Option<()> {
    brp(
        app,
        id,
        BRP_MUTATE_COMPONENTS_METHOD,
        json!({
            "entity": entity, "component": Transform::type_path(),
            "path": "translation.x", "value": 7.0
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
    app.world_mut()
        .spawn((Cube, Name::new("Cube"), Transform::IDENTITY));
    let cubes = json!({"with": [Cube::type_path()]});
    let before = query(app, 1, cubes.clone())?;
    let cube = before.first()?.entity;
    edit(app, 2, cube)?;
    let after = query(app, 3, cubes.clone())?;
    brp(
        app,
        4,
        BRP_REMOVE_COMPONENTS_METHOD,
        json!({"entity": cube, "components": [Cube::type_path()]}),
    )?;
    let remaining = query(app, 5, cubes)?.len();
    Some(format!(
        "Cube translation: {} -> {}\nAfter marker removal: {remaining} cubes",
        translation(before.first()?)?,
        translation(after.first()?)?
    ))
}

fn hierarchy(app: &mut App, inspector: bool) -> Option<String> {
    let root = app
        .world_mut()
        .spawn((Name::new("Base"), Transform::from_xyz(2., 3., 4.)))
        .id();
    let child = app
        .world_mut()
        .spawn((Name::new("Child"), Transform::IDENTITY))
        .id();
    app.world_mut().spawn(Name::new("Label"));
    brp(
        app,
        1,
        BRP_REPARENT_ENTITIES_METHOD,
        json!({"entities": [child], "parent": root}),
    )?;
    let all = query(app, 2, json!({}))?;
    let transforms = json!({"with": [Transform::type_path()]});
    if !inspector {
        let transforms = query(app, 3, transforms)?.len();
        let roots = query(app, 4, json!({"without": [ChildOf::type_path()]}))?.len();
        brp(
            app,
            5,
            BRP_WRITE_MESSAGE_METHOD,
            json!({"message": AppExit::type_path(), "value": "Success"}),
        )?;
        return Some(format!(
            "{} named entities, {transforms} transforms, {roots} roots\nScratch exit: {:?}",
            all.len(),
            app.should_exit()?
        ));
    }
    let mut mirror = World::new();
    let mut ids = std::collections::HashMap::new();
    for row in &all {
        let name = row.components.get(Name::type_path())?.as_str()?;
        ids.insert(row.entity, mirror.spawn(Name::new(name.to_owned())).id());
    }
    let child = all
        .iter()
        .find(|row| row.components.contains_key(ChildOf::type_path()))?;
    let local = *ids.get(&child.entity)?;
    let relation: ChildOf =
        serde_json::from_value(child.components.get(ChildOf::type_path())?.clone()).ok()?;
    let parent = *ids.get(&relation.parent())?;
    mirror.entity_mut(local).insert(ChildOf(parent));
    edit(app, 3, child.entity)?;
    let updated = query(app, 4, transforms)?;
    let row = updated.iter().find(|row| row.entity == child.entity)?;
    let parent = mirror.get::<ChildOf>(local)?.parent();
    Some(format!(
        "Mirror: {} > {}\nChild translation: {} -> {}",
        mirror.get::<Name>(parent)?,
        mirror.get::<Name>(local)?,
        translation(child)?,
        translation(row)?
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
    let protocol = if matches!(id, "app_under_test" | "integration_test") {
        "Local JSON-RPC subset (no network or BRP plugin)"
    } else {
        app.register_type::<Transform>()
            .register_type::<Name>()
            .register_type::<ChildOf>()
            .register_type::<Cube>()
            .register_type::<AppExit>()
            .add_plugins(RemotePlugin::default());
        app.update(); // PreStartup creates the BRP mailbox.
        "Bevy Remote Protocol (in-memory, no network)"
    };
    let result = example(&mut app).unwrap_or_else(|| "Scratch request failed".to_owned());
    Some(format!("{protocol}\n{result}"))
}

#[cfg(test)]
mod tests {
    use super::run;

    #[test]
    fn scratch_brp_round_trips_filters_hierarchy_and_edits() {
        let client = run("client").unwrap();
        assert!(
            client.contains("3 named entities, 2 transforms, 2 roots"),
            "{client}"
        );
        assert!(client.contains("Scratch exit: Success"), "{client}");
        let server = run("server").unwrap();
        assert!(server.contains(" -> [7.0,"), "{server}");
        assert!(server.contains("After marker removal: 0 cubes"), "{server}");
        let inspector = run("remote_inspector").unwrap();
        assert!(inspector.contains("Mirror: Base > Child"), "{inspector}");
        assert!(inspector.contains(" -> [7.0,0.0,0.0]"), "{inspector}");
    }
}
