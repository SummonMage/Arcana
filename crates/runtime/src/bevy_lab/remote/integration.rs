//! Drive a headless button through the scratch app's BRP mailbox.
use bevy::{
    input::{
        keyboard::{Key, KeyboardInput},
        ButtonState,
    },
    input_focus::{dispatch_focused_input, InputFocus},
    prelude::*,
    reflect::TypePath,
    ui_widgets::{Activate, Button, ButtonPlugin},
    window::PrimaryWindow,
};
use bevy_remote::{
    builtin_methods::{parse_some, BrpQueryResponse, BRP_QUERY_METHOD, BRP_WRITE_MESSAGE_METHOD},
    BrpResult, RemotePlugin,
};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Resource, Default)]
struct ActivationCount(u32);

// No picking backend runs here. Only substitute the hit test; the real
// app_under_test handlers must still handle the click and set keyboard focus.
fn click_button(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let [target]: [Entity; 1] = parse_some(params)?;
    if world.get::<Button>(target).is_none() {
        return Ok(json!(false));
    }
    super::click(world, target);
    Ok(json!(true))
}

fn discover(app: &mut App, id: u32) -> Option<(Entity, Val)> {
    let response = super::brp(
        app,
        id,
        BRP_QUERY_METHOD,
        json!({
            "data": {"components": [Node::type_path()]},
            "filter": {"with": [Button::type_path()]},
        }),
    )?;
    let rows: BrpQueryResponse = serde_json::from_value(response).ok()?;
    let [button] = rows.as_slice() else {
        return None;
    };
    let left = &button.components.get(Node::type_path())?["left"];
    Some((button.entity, serde_json::from_value(left.clone()).ok()?))
}

fn label(app: &mut App, id: u32) -> Option<String> {
    let response = super::brp(
        app,
        id,
        BRP_QUERY_METHOD,
        json!({"data": {"components": [Text::type_path()]}}),
    )?;
    let rows: BrpQueryResponse = serde_json::from_value(response).ok()?;
    let [label] = rows.as_slice() else {
        return None;
    };
    let text = label.components.get(Text::type_path())?;
    Some(text.as_str()?.to_owned())
}

pub(super) fn run(app: &mut App) -> Option<String> {
    app.add_plugins((
        RemotePlugin::default().with_method_main("input.click", click_button),
        ButtonPlugin,
    ))
    .register_type::<Button>()
    .register_type::<Node>()
    .register_type::<Text>()
    .register_type::<KeyboardInput>()
    .add_message::<KeyboardInput>()
    .init_resource::<Time>()
    .init_resource::<InputFocus>()
    .init_resource::<ActivationCount>()
    .add_systems(PreUpdate, dispatch_focused_input::<KeyboardInput>)
    .add_observer(|_: On<Activate>, mut count: ResMut<ActivationCount>| count.0 += 1);
    super::button::plugin(app);
    let world = app.world_mut();
    let window = world.spawn(PrimaryWindow).id();
    let root = world.spawn(Node::default()).id();
    super::button::spawn("app_under_test", root, &mut world.commands()).then_some(())?;
    world.flush();
    app.update(); // Initialize the mailbox.

    let (initial, start) = discover(app, 1)?;
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs(5));
    let (target, moved) = discover(app, 2)?;
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::ZERO);
    let clicked = super::brp(app, 3, "input.click", json!([target]))?.as_bool()?;
    let after_click = label(app, 4)?;
    let clicks = app.world().resource::<ActivationCount>().0;
    let space = KeyboardInput {
        key_code: KeyCode::Space,
        logical_key: Key::Space,
        state: ButtonState::Pressed,
        text: None,
        repeat: false,
        window,
    };
    super::brp(
        app,
        5,
        BRP_WRITE_MESSAGE_METHOD,
        json!({"message": KeyboardInput::type_path(), "value": space}),
    )?;
    let after_space = label(app, 6)?;
    let total = app.world().resource::<ActivationCount>().0;
    let passed = initial == target
        && start != moved
        && clicked
        && after_click == "Space or Enter"
        && clicks == 1
        && after_space == "Complete!"
        && total == 2;
    Some(format!(
        "Button {target}: {start:?} -> {moved:?}\nClick: {after_click} ({clicks})\nSpace: {after_space} ({total})\nCheck passed: {passed}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_and_activates_moving_button_over_brp() {
        let result = run(&mut App::new()).unwrap();
        assert!(result.contains("Click: Space or Enter (1)"), "{result}");
        assert!(result.contains("Space: Complete! (2)"), "{result}");
        assert!(result.contains("Check passed: true"), "{result}");
    }
}
