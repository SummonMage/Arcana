//! The interactive target lives in the lab tree, separate from the scripted BRP fixture.
use bevy::{
    input::{keyboard::KeyboardInput, ButtonState},
    input_focus::{
        tab_navigation::{TabGroup, TabIndex},
        FocusCause, FocusedInput, InputFocus,
    },
    prelude::*,
    ui_widgets::Button,
};

const POSITIONS: [(i32, i32); 5] = [(18, 32), (59, 61), (8, 69), (56, 28), (34, 51)];

#[derive(Component)]
struct MovingButton {
    timer: Timer,
    position: usize,
    stage: Stage,
}

#[derive(PartialEq)]
enum Stage {
    Click,
    Keyboard,
    Complete,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(Update, move_button);
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "app_under_test" {
        return false;
    }
    commands.entity(root).insert(TabGroup::new(0));
    let button = commands
        .spawn((
            ChildOf(root),
            Button,
            TabIndex(0),
            MovingButton {
                timer: Timer::from_seconds(5., TimerMode::Repeating),
                position: 0,
                stage: Stage::Click,
            },
            Node {
                position_type: PositionType::Absolute,
                left: percent(POSITIONS[0].0),
                top: percent(POSITIONS[0].1),
                width: px(150),
                height: px(65),
                border: UiRect::all(px(3)),
                border_radius: BorderRadius::all(px(8)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BorderColor::all(Color::WHITE),
            BackgroundColor(Color::srgb(0.14, 0.23, 0.34)),
        ))
        .id();
    let label = commands
        .spawn((
            ChildOf(button),
            Text::new("Click me"),
            TextFont::from_font_size(17.),
            Pickable::IGNORE,
        ))
        .id();

    // Both clicks and key presses emit Activate. Distinguish their sources so that
    // a double click or pressing Space twice cannot complete the sequence.
    commands
        .entity(button)
        .observe(
            move |click: On<PointerClick>,
                  mut focus: ResMut<InputFocus>,
                  mut buttons: Query<&mut MovingButton>,
                  mut labels: Query<&mut Text>| {
                if click.button != PointerButton::Primary {
                    return;
                }
                focus.set(button, FocusCause::Pressed);
                let mut target = buttons.get_mut(button).unwrap();
                if target.stage == Stage::Click {
                    target.stage = Stage::Keyboard;
                    labels.get_mut(label).unwrap().0 = "Space or Enter".into();
                }
            },
        )
        .observe(
            move |key: On<FocusedInput<KeyboardInput>>,
                  mut buttons: Query<(&mut MovingButton, &mut BackgroundColor)>,
                  mut labels: Query<&mut Text>| {
                let (mut target, mut color) = buttons.get_mut(button).unwrap();
                if target.stage == Stage::Keyboard
                    && key.input.state == ButtonState::Pressed
                    && !key.input.repeat
                    && matches!(
                        key.input.key_code,
                        KeyCode::Space | KeyCode::Enter | KeyCode::NumpadEnter
                    )
                {
                    target.stage = Stage::Complete;
                    color.0 = Color::srgb(0.02, 0.45, 0.32);
                    labels.get_mut(label).unwrap().0 = "Complete!".into();
                }
            },
        );
    true
}

fn move_button(time: Res<Time>, mut buttons: Query<(&mut MovingButton, &mut Node)>) {
    for (mut target, mut node) in &mut buttons {
        if target.stage != Stage::Complete && target.timer.tick(time.delta()).just_finished() {
            target.position = (target.position + 1) % POSITIONS.len();
            let (left, top) = POSITIONS[target.position];
            node.left = percent(left);
            node.top = percent(top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{click, Activations};
    use super::*;
    use bevy::{
        input::keyboard::Key,
        ui_widgets::{Activate, ButtonPlugin},
    };
    use std::time::Duration;

    #[test]
    fn moving_target_needs_click_then_focused_activation() {
        let mut app = App::new();
        app.add_plugins(ButtonPlugin)
            .init_resource::<Time>()
            .init_resource::<InputFocus>()
            .init_resource::<Activations>()
            .add_observer(|_: On<Activate>, mut count: ResMut<Activations>| count.0 += 1);
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("app_under_test", root, &mut world.commands()));
        world.flush();
        let button = world
            .query_filtered::<Entity, With<Button>>()
            .single(world)
            .unwrap();
        let label = world.get::<Children>(button).unwrap()[0];
        let start = world.get::<Node>(button).unwrap().left;
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(5));
        app.update();
        let world = app.world_mut();
        assert_ne!(world.get::<Node>(button).unwrap().left, start);
        let window = world.spawn_empty().id();
        let space = || {
            FocusedInput::new(
                button,
                KeyboardInput {
                    key_code: KeyCode::Space,
                    logical_key: Key::Space,
                    state: ButtonState::Pressed,
                    text: None,
                    repeat: false,
                    window,
                },
                window,
            )
        };
        world.trigger(space());
        world.flush();
        assert_eq!(world.get::<Text>(label).unwrap().0, "Click me");
        click(world, button);
        assert_eq!(world.resource::<InputFocus>().get(), Some(button));
        click(world, button);
        assert_eq!(world.get::<Text>(label).unwrap().0, "Space or Enter");
        world.trigger(space());
        world.flush();
        assert_eq!(world.resource::<Activations>().0, 4);
        assert_eq!(world.get::<Text>(label).unwrap().0, "Complete!");
    }
}
