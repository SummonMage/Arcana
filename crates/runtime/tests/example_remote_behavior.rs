//! In-process JSON requests against live Bevy worlds. The runtime doesn't enable
//! bevy_remote or Feathers: this exercises the example workflows, not their HTTP
//! transport, plugin implementations, or screenshot capture.

use std::time::Duration;

use bevy::{
    camera::{CameraPlugin, RenderTarget, RenderTargetInfo},
    ecs::{query::QueryBuilder, reflect::ReflectMessage},
    image::TextureAtlasPlugin,
    input::{
        ButtonState, InputPlugin,
        common_conditions::input_just_pressed,
        keyboard::{Key, KeyboardInput},
    },
    input_focus::{
        InputDispatchPlugin, InputFocus, InputFocusPlugin,
        tab_navigation::{TabGroup, TabIndex, TabNavigationPlugin},
    },
    mesh::MeshPlugin,
    picking::{
        DefaultPickingPlugins,
        pointer::{Location, PointerAction, PointerId, PointerInput},
    },
    prelude::*,
    reflect::serde::{TypedReflectDeserializer, TypedReflectSerializer},
    text::TextPlugin,
    time::TimeUpdateStrategy,
    ui::{UiGlobalTransform, UiPlugin},
    ui_widgets::{Activate, Button, UiWidgetsPlugins},
    window::{PrimaryWindow, WindowPlugin},
};
use serde::de::DeserializeSeed;
use serde_json::{Value, json};

// Keep both sides of the boundary byte-only. In particular, entity IDs and
// reflected values must survive serialization before the client uses them.
fn request(app: &mut App, method: &str, params: Value) -> Value {
    let bytes = serde_json::to_vec(&json!({
        "jsonrpc": "2.0", "id": 1, "method": method, "params": params
    }))
    .unwrap();
    let reply: Value = serde_json::from_slice(&dispatch(app, &bytes)).unwrap();
    assert_eq!(reply["id"], 1);
    reply["result"].clone()
}

fn dispatch(app: &mut App, bytes: &[u8]) -> Vec<u8> {
    let request: Value = serde_json::from_slice(bytes).unwrap();
    let params = &request["params"];
    let world = app.world_mut();
    let registry = world.resource::<AppTypeRegistry>().clone();
    let result = match request["method"].as_str().unwrap() {
        "world.query" => {
            let registry = registry.read();
            let types = |paths: &Value| {
                paths.as_array().into_iter().flatten().map(|path| {
                    registry.get_with_type_path(path.as_str().unwrap()).unwrap().type_id()
                }).collect::<Vec<_>>()
            };
            let required = types(&params["data"]["components"]);
            let option = &params["data"]["option"];
            let optional = types(option);
            let mut include = types(&params["filter"]["with"]);
            include.extend(&required);
            let ids = |types: Vec<_>| {
                types.into_iter().map(|ty| world.components().get_id(ty).unwrap()).collect::<Vec<_>>()
            };
            let include = ids(include);
            let exclude = ids(types(&params["filter"]["without"]));
            let mut builder = QueryBuilder::<Entity>::new(world);
            for id in include {
                builder.with_id(id);
            }
            for id in exclude {
                builder.without_id(id);
            }
            let mut query = builder.build();
            let mut rows = Vec::new();
            for entity in query.iter(world) {
                let mut components = json!({});
                for ty in world.inspect_entity(entity).unwrap().filter_map(|(_, info)| info.type_id()) {
                    if option != "all" && !required.contains(&ty) && !optional.contains(&ty) {
                        continue;
                    }
                    if let Ok(value) = world.get_reflect(entity, ty) {
                        components[value.reflect_type_path()] =
                            serde_json::to_value(TypedReflectSerializer::new(value, &registry))
                                .unwrap();
                    }
                }
                rows.push(json!({"entity": entity, "components": components}));
            }
            Value::Array(rows)
        }
        "world.mutate_components" | "world.mutate_resources" => {
            let registry = registry.read();
            let (entity, ty) = if let Some(resource) = params["resource"].as_str() {
                let ty = registry.get_with_type_path(resource).unwrap();
                let id = world.components().get_id(ty.type_id()).unwrap();
                (world.resource_entities().get(id).unwrap(), ty)
            } else {
                let ty = registry.get_with_type_path(params["component"].as_str().unwrap()).unwrap();
                (serde_json::from_value(params["entity"].clone()).unwrap(), ty)
            };
            let mut component = world.get_reflect_mut(entity, ty.type_id()).unwrap();
            let field = component.reflect_path_mut(params["path"].as_str().unwrap()).unwrap();
            let registration = registry.get(field.get_represented_type_info().unwrap().type_id()).unwrap();
            let value = TypedReflectDeserializer::new(registration, &registry)
                .deserialize(&params["value"])
                .unwrap();
            field.apply(&*value);
            Value::Null
        }
        "world.write_message" => {
            let registry = registry.read();
            let ty = registry.get_with_type_path(params["message"].as_str().unwrap()).unwrap();
            let message = TypedReflectDeserializer::new(ty, &registry)
                .deserialize(&params["value"])
                .unwrap();
            ty.data::<ReflectMessage>().unwrap().write_message(world, &*message, &registry);
            Value::Null
        }
        "input.click" => {
            let entity = serde_json::from_value(params["entity"].clone()).unwrap();
            let position = world.get::<UiGlobalTransform>(entity).unwrap().affine().translation;
            let window = world.query_filtered::<Entity, With<PrimaryWindow>>().single(world).unwrap();
            let target = RenderTarget::default().normalize(Some(window)).unwrap();
            for action in [
                PointerAction::Move { delta: Vec2::ZERO },
                PointerAction::Press(PointerButton::Primary),
                PointerAction::Release(PointerButton::Primary),
            ] {
                app.world_mut().write_message(PointerInput {
                    pointer_id: PointerId::Mouse,
                    location: Location { target: target.clone(), position },
                    action,
                });
                app.update();
            }
            Value::Null
        }
        "input.key" => {
            let (key_code, logical_key) = match params["key_code"].as_str().unwrap() {
                "Tab" => (KeyCode::Tab, Key::Tab),
                "Space" => (KeyCode::Space, Key::Space),
                other => panic!("unsupported key {other}"),
            };
            let window = world.query_filtered::<Entity, With<PrimaryWindow>>().single(world).unwrap();
            for state in [ButtonState::Pressed, ButtonState::Released] {
                app.world_mut().write_message(KeyboardInput {
                    key_code,
                    logical_key: logical_key.clone(),
                    state,
                    text: None,
                    repeat: false,
                    window,
                });
                app.update();
            }
            Value::Null
        }
        other => panic!("unsupported request {other}"),
    };
    serde_json::to_vec(&json!({"jsonrpc":"2.0", "id":request["id"], "result":result})).unwrap()
}

fn exit(app: &mut App) {
    assert!(app.should_exit().is_none());
    request(app, "world.write_message", json!({
        "message": AppExit::type_path(), "value": "Success"
    }));
    assert!(matches!(app.should_exit(), Some(AppExit::Success)));
}

#[test]
fn client() {
    let mut app = App::new();
    app.register_type::<Transform>()
        .register_type::<ChildOf>()
        .register_type::<Name>()
        .register_type::<AppExit>();
    let root = app.world_mut().spawn((Name::new("Base"), Transform::from_xyz(2., 3., 4.))).id();
    let child = app.world_mut().spawn((Transform::IDENTITY, ChildOf(root))).id();
    let other = app.world_mut().spawn(Name::new("No transform")).id();
    let transform = Transform::type_path();
    let all = request(&mut app, "world.query", json!({"data":{"option":"all"}}));
    let other = all.as_array().unwrap().iter().find(|row| row["entity"] == json!(other)).unwrap();
    assert_eq!(other["components"], json!({(Name::type_path()):"No transform"}));
    let rows = request(&mut app, "world.query", json!({"data":{"components":[transform]}}));
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert!(rows.as_array().unwrap().iter().any(|row| row["entity"] == json!(child)));
    let roots = request(&mut app, "world.query", json!({
        "data":{"option":"all"}, "filter":{"without":[ChildOf::type_path()]}
    }));
    let roots = roots.as_array().unwrap();
    assert!(!roots.iter().any(|row| row["entity"] == json!(child)));
    let base = roots.iter().find(|row| row["entity"] == json!(root)).unwrap();
    assert_eq!(base["components"][transform]["translation"], json!([2.,3.,4.]));
    exit(&mut app);
}

#[test]
fn server() {
    #[derive(Component, Reflect)]
    #[reflect(Component)]
    struct Cube(f32);
    #[derive(Resource, Reflect)]
    #[reflect(Resource)]
    struct TestResource {
        foo: Vec2,
        bar: bool,
    }

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, WindowPlugin::default(), InputPlugin))
        .register_type::<Cube>()
        .register_type::<Transform>()
        .register_type::<TestResource>()
        .insert_resource(TestResource { foo: Vec2::new(1., -1.), bar: false })
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
        .add_systems(Update, (
            |mut cubes: Query<&mut Transform, With<Cube>>, time: Res<Time>| {
                for mut transform in &mut cubes {
                    transform.translation.y = 1.5 - time.elapsed_secs().cos();
                }
            },
            (|mut commands: Commands, cube: Single<Entity, With<Cube>>| {
                commands.entity(*cube).remove::<Cube>();
            }).run_if(input_just_pressed(KeyCode::Space)),
        ));
    let cube = app.world_mut().spawn((Cube(1.), Transform::IDENTITY)).id();
    app.update();
    let transform = Transform::type_path();
    let query = json!({"data":{"components":[transform]}, "filter":{"with":[Cube::type_path()]}});
    let rows = request(&mut app, "world.query", query.clone());
    let before = &rows[0]["components"][transform]["translation"];
    assert_eq!(before[1], 0.5);
    request(&mut app, "world.mutate_components", json!({
        "entity":rows[0]["entity"], "component":transform, "path":".translation.x", "value":7.0
    }));
    app.update();
    let after = app.world().get::<Transform>(cube).unwrap().translation;
    assert_eq!(after.x, 7.);
    assert!(after.y > 0.5);
    request(&mut app, "world.mutate_resources", json!({
        "resource":TestResource::type_path(), "path":".bar", "value":true
    }));
    let resource = app.world().resource::<TestResource>();
    assert!(resource.bar);
    assert_eq!(resource.foo, Vec2::new(1., -1.));
    request(&mut app, "input.key", json!({"key_code":"Space"}));
    assert_eq!(request(&mut app, "world.query", query), json!([]));
    let stopped = *app.world().get::<Transform>(cube).unwrap();
    app.update();
    assert_eq!(app.world().get::<Transform>(cube), Some(&stopped));
}

#[test]
fn integration_test() {
    #[derive(Resource, Reflect, Default)]
    #[reflect(Resource)]
    struct Settings {
        move_button: bool,
    }

    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        WindowPlugin::default(),
        AssetPlugin::default(),
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        TextPlugin,
        CameraPlugin,
        InputPlugin,
        InputFocusPlugin,
        InputDispatchPlugin,
        TabNavigationPlugin,
        DefaultPickingPlugins,
        UiPlugin,
        UiWidgetsPlugins,
    ))
    .register_type::<Button>()
    .register_type::<AppExit>()
    .register_type::<Settings>()
    .insert_resource(Settings { move_button: true })
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
    .add_systems(
        Update,
        (|mut node: Single<&mut Node, With<Button>>| {
            node.left = if node.left == percent(10) { percent(40) } else { percent(10) };
        })
        .run_if(|settings: Res<Settings>| settings.move_button)
        .run_if(bevy::time::common_conditions::on_timer(Duration::from_secs(5))),
    )
    .finish();
    app.cleanup();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.,
    });
    app.world_mut().spawn((Camera2d, camera));
    let root = app.world_mut().spawn((
        Node { width: percent(100), height: percent(100), ..default() },
        TabGroup::new(0),
    )).id();
    let (tx, rx) = std::sync::mpsc::channel();
    let entity = app.world_mut().spawn((
        Button,
        TabIndex(0),
        ChildOf(root),
        Node { width: px(150), height: px(65), left: percent(10), ..default() },
    )).observe(move |event: On<Activate>| {
        tx.send(serde_json::to_vec(&json!({"entity":event.entity})).unwrap()).unwrap();
    }).id();
    app.update();
    let position = |app: &App| app.world().get::<UiGlobalTransform>(entity).unwrap().affine().translation;
    let initial = position(&app);
    for _ in 0..50 {
        app.update();
    }
    let moved = position(&app);
    assert_ne!(initial, moved);
    request(&mut app, "world.mutate_resources", json!({
        "resource":Settings::type_path(), "path":".move_button", "value":false
    }));
    let rows = request(&mut app, "world.query", json!({
        "data":{}, "filter":{"with":[Button::type_path()]}
    }));
    assert_eq!(rows.as_array().unwrap().len(), 1);
    let button = &rows[0]["entity"];
    let activation = || serde_json::from_slice::<Value>(&rx.try_recv().unwrap()).unwrap();
    assert!(rx.try_recv().is_err());
    request(&mut app, "input.click", json!({"entity":button}));
    assert_eq!(activation()["entity"], *button);
    request(&mut app, "input.key", json!({"key_code":"Tab"}));
    assert_eq!(json!(app.world().resource::<InputFocus>().get()), *button);
    assert!(rx.try_recv().is_err());
    request(&mut app, "input.key", json!({"key_code":"Space"}));
    assert_eq!(activation()["entity"], *button);
    assert!(rx.try_recv().is_err());
    for _ in 0..50 {
        app.update();
    }
    assert_eq!(position(&app), moved);
    exit(&mut app);
}

#[test]
fn remote_inspector() {
    let mut target = App::new();
    target.register_type::<Name>().register_type::<ChildOf>();
    let root = target.world_mut().spawn(Name::new("Scene")).id();
    let child = target.world_mut().spawn((Name::new("Cube"), ChildOf(root))).id();
    let mut inspector = App::new();
    let refresh = |target: &mut App, inspector: &mut App| {
        let name = Name::type_path();
        let parent = ChildOf::type_path();
        let rows = request(target, "world.query", json!({
            "data":{"components":[name], "option":[parent]}
        }));
        let rows = rows.as_array().unwrap();
        let world = inspector.world_mut();
        let old: Vec<_> = world.query_filtered::<Entity, (With<Name>, Without<ChildOf>)>()
            .iter(world).collect();
        for root in old {
            world.despawn(root);
        }
        let mut local = std::collections::HashMap::new();
        for row in rows {
            let label = row["components"][name].as_str().unwrap().to_owned();
            local.insert(row["entity"].as_u64().unwrap(), world.spawn(Name::new(label)).id());
        }
        for row in rows {
            if let Some(parent) = row["components"][parent].as_u64() {
                let child = local[&row["entity"].as_u64().unwrap()];
                world.entity_mut(child).insert(ChildOf(local[&parent]));
            }
        }
        inspector.update();
    };
    refresh(&mut target, &mut inspector);
    let world = inspector.world_mut();
    let (name, parent) = world.query::<(&Name, &ChildOf)>().single(world).unwrap();
    assert_eq!(name.as_str(), "Cube");
    assert_eq!(world.get::<Name>(parent.parent()).unwrap().as_str(), "Scene");
    target.world_mut().despawn(child);
    target.world_mut().entity_mut(root).insert(Name::new("Empty"));
    refresh(&mut target, &mut inspector);
    let world = inspector.world_mut();
    assert_eq!(world.query::<&Name>().single(world).unwrap().as_str(), "Empty");
    assert_eq!(world.query::<&ChildOf>().iter(world).count(), 0);
}
