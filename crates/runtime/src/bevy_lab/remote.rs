//! Isolated BRP examples. The native client uses a private loopback HTTP pair.
pub(super) mod button;
mod integration;
pub(super) mod live;
#[cfg(not(target_arch = "wasm32"))]
mod loopback;
use std::time::Duration;

use bevy::{
    camera::NormalizedRenderTarget,
    picking::{
        backend::HitData,
        events::{Pointer, PointerClick, PointerPress, PointerRelease},
        pointer::{Location, PointerButton, PointerId},
    },
    prelude::*,
    reflect::TypePath,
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

#[cfg(test)]
#[derive(Resource, Default)]
struct Activations(u32);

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

#[derive(Resource)]
struct Client;

// Dispatch only to the scratch app's BRP mailbox, never to the host.
fn brp(app: &mut App, id: u32, method: &str, params: Value) -> Option<Value> {
    let bytes = serde_json::to_vec(&BrpRequest {
        method: method.to_owned(),
        id: Some(json!(id)),
        params: Some(params),
    })
    .ok()?;
    #[cfg(not(target_arch = "wasm32"))]
    let pair = if app.world().contains_resource::<Client>() {
        Some(loopback::Pair::connect().ok()?)
    } else {
        None
    };
    #[cfg(not(target_arch = "wasm32"))]
    let bytes = match &pair {
        Some(pair) => pair.post(&bytes).ok()?,
        None => bytes,
    };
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
    #[cfg(not(target_arch = "wasm32"))]
    let bytes = match &pair {
        Some(pair) => pair.reply(&bytes).ok()?,
        None => bytes,
    };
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
        let transforms = query(app, 3, transforms)?;
        let roots = query(app, 4, json!({"without": [ChildOf::type_path()]}))?.len();
        let before = translation(transforms.iter().find(|row| row.entity == root)?)?;
        edit(app, 5, root)?;
        let updated = query(app, 6, json!({"with": [Transform::type_path()]}))?;
        let after = translation(updated.iter().find(|row| row.entity == root)?)?;
        brp(
            app,
            7,
            BRP_WRITE_MESSAGE_METHOD,
            json!({"message": AppExit::type_path(), "value": "Success"}),
        )?;
        return Some(format!(
            "{} named entities, {} transforms, {roots} roots\nBase: {before} -> {after}\nScratch exit: {:?}",
            all.len(),
            transforms.len(),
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
        "integration_test" => integration::run,
        "remote_inspector" => |app| hierarchy(app, true),
        _ => return None,
    };
    let mut app = App::new();
    if id != "integration_test" {
        app.register_type::<Transform>()
            .register_type::<Name>()
            .register_type::<ChildOf>()
            .register_type::<Cube>()
            .register_type::<AppExit>()
            .add_plugins(RemotePlugin::default());
        app.update(); // PreStartup creates the BRP mailbox.
    }
    let transport = if id == "client" && cfg!(not(target_arch = "wasm32")) {
        app.insert_resource(Client);
        "private loopback HTTP"
    } else {
        "in-memory"
    };
    let result = example(&mut app).unwrap_or_else(|| "Scratch request failed".to_owned());
    Some(format!("Bevy Remote Protocol ({transport})\n{result}"))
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
        assert!(client.contains(" -> [7.0,"), "{client}");
        #[cfg(not(target_arch = "wasm32"))]
        assert!(client.contains("private loopback HTTP"));
        let server = run("server").unwrap();
        assert!(server.contains(" -> [7.0,"), "{server}");
        assert!(server.contains("After marker removal: 0 cubes"), "{server}");
        let inspector = run("remote_inspector").unwrap();
        assert!(inspector.contains("Mirror: Base > Child"), "{inspector}");
        assert!(inspector.contains(" -> [7.0,0.0,0.0]"), "{inspector}");
    }
}
