//! Behavioral equivalents, not Feathers rendering tests. The runtime enables Bevy's
//! underlying UI widgets, not `bevy_feathers`. Apply the dark-theme button colors
//! locally and exercise widget observers via the window input and picking pipelines.

use bevy::{
    asset::AssetPlugin,
    camera::{CameraPlugin, RenderTargetInfo},
    color::Luminance,
    image::{ImagePlugin, TextureAtlasPlugin},
    input::{
        keyboard::{Key, KeyboardInput},
        ButtonState, InputPlugin,
    },
    input_focus::{
        tab_navigation::{TabGroup, TabIndex, TabNavigationPlugin},
        AutoFocus, FocusedInput, InputDispatchPlugin, InputFocus, InputFocusPlugin, InputFocusVisible,
    },
    mesh::MeshPlugin,
    picking::{
        hover::Hovered,
        pointer::{Location, PointerAction, PointerId, PointerInput},
        DefaultPickingPlugins,
    },
    prelude::*,
    state::app::StatesPlugin,
    text::{EditableText, TextEdit, TextPlugin},
    ui::{Checked, InteractionDisabled, Pressed, UiPlugin},
    ui_widgets::{self as widgets, Activate, UiWidgetsPlugins, ValueChange},
    window::{PrimaryWindow, WindowPlugin},
};

const SOLID: Color = Color::oklcha(0.3992, 0.0101, 278.38, 1.);
const MUTED: Color = Color::oklcha(0.3373, 0.0071, 274.77, 0.7);

fn ui() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        InputPlugin,
        WindowPlugin::default(),
        AssetPlugin::default(),
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        CameraPlugin,
        TextPlugin,
        InputFocusPlugin,
        InputDispatchPlugin,
        TabNavigationPlugin,
        DefaultPickingPlugins,
        UiPlugin,
        UiWidgetsPlugins,
    ))
    .add_plugins(StatesPlugin)
    .add_systems(Update, style_buttons);
    app.finish();
    app.cleanup();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.,
    });
    app.world_mut().spawn((Camera2d, camera));
    app
}

fn style_buttons(
    mut buttons: Query<
        (
            &Hovered,
            Has<Pressed>,
            Has<InteractionDisabled>,
            &mut BackgroundColor,
        ),
        With<widgets::Button>,
    >,
) {
    for (hovered, pressed, disabled, mut bg) in &mut buttons {
        bg.0 = match (disabled, pressed, hovered.0) {
            (true, _, _) => MUTED,
            (_, true, _) => SOLID.lighter(0.1),
            (_, _, true) => SOLID.lighter(0.05),
            _ => SOLID,
        };
    }
}

fn size() -> Node {
    Node {
        width: px(100),
        height: px(36),
        ..default()
    }
}

fn button() -> impl Bundle {
    (
        widgets::Button,
        size(),
        TabIndex(0),
        Hovered::default(),
        BackgroundColor::default(),
    )
}

fn window(app: &mut App) -> Entity {
    let world = app.world_mut();
    world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap()
}

fn key(app: &mut App, key_code: KeyCode, logical_key: Key) {
    let window = window(app);
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(KeyboardInput {
            window,
            key_code,
            state,
            repeat: false,
            logical_key: logical_key.clone(),
            text: match &logical_key {
                Key::Character(text) => Some(text.clone()),
                _ => None,
            },
        });
        app.update();
    }
}

fn pointer(app: &mut App, target: Entity, action: PointerAction) {
    let position = app
        .world()
        .get::<UiGlobalTransform>(target)
        .unwrap()
        .affine()
        .translation;
    let target = bevy::camera::RenderTarget::default()
        .normalize(Some(window(app)))
        .unwrap();
    app.world_mut().write_message(PointerInput::new(
        PointerId::Mouse,
        Location { target, position },
        action,
    ));
    app.update();
}

fn click(app: &mut App, target: Entity) {
    pointer(app, target, PointerAction::Move { delta: Vec2::ZERO });
    pointer(app, target, PointerAction::Press(PointerButton::Primary));
    pointer(app, target, PointerAction::Release(PointerButton::Primary));
}

#[test]
fn feathers_counter() {
    #[derive(Resource, Default)]
    struct Counter(i32);

    let mut app = ui();
    app.init_resource::<Counter>().add_systems(
        Update,
        |counter: Res<Counter>, mut label: Single<&mut Text>| {
            if counter.is_changed() {
                label.0 = counter.0.to_string();
            }
        },
    );
    let row = app
        .world_mut()
        .spawn((Node::default(), TabGroup::default()))
        .id();
    let minus = app
        .world_mut()
        .spawn((button(), ChildOf(row), AutoFocus))
        .observe(|_: On<Activate>, mut count: ResMut<Counter>| count.0 -= 1)
        .id();
    let label = app.world_mut().spawn((Text::default(), ChildOf(row))).id();
    let plus = app
        .world_mut()
        .spawn((button(), ChildOf(row)))
        .observe(|_: On<Activate>, mut count: ResMut<Counter>| count.0 += 1)
        .id();
    app.update();
    assert_eq!(app.world().resource::<InputFocus>().get(), Some(minus));
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "0");
    key(&mut app, KeyCode::Enter, Key::Enter);
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "-1");
    key(&mut app, KeyCode::Tab, Key::Tab);
    assert_eq!(app.world().resource::<InputFocus>().get(), Some(plus));
    key(&mut app, KeyCode::Space, Key::Space);
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "0");
    click(&mut app, plus);
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "1");
}

#[test]
fn feathers_number_input() {
    // Bevy 0.20 has TextInput and ValueChange, but not the upstream NumericValue
    // component. Model the demo's hard [-100, 100] limit and commit-on-Enter path.
    #[derive(Component)]
    struct Number(f32);

    fn commit(
        ev: On<FocusedInput<KeyboardInput>>,
        texts: Query<&EditableText>,
        mut commands: Commands,
    ) {
        if ev.input.key_code != KeyCode::Enter || ev.input.state != ButtonState::Pressed {
            return;
        }
        let source = ev.focused_entity;
        let raw = texts.get(source).unwrap().value().to_string();
        if let Some(number) = raw.parse::<f32>().ok().filter(|n| n.is_finite()) {
            commands.trigger(ValueChange {
                source,
                value: number.clamp(-100., 100.),
                is_final: true,
            });
        }
    }

    fn update(ev: On<ValueChange<f32>>, mut fields: Query<(&mut Number, &mut EditableText)>) {
        let (mut number, mut text) = fields.get_mut(ev.source).unwrap();
        number.0 = ev.value;
        text.queue_edit(TextEdit::SelectAll);
        text.queue_edit(TextEdit::Insert(ev.value.to_string().into()));
        text.queue_edit(TextEdit::SelectAll);
    }

    let mut app = ui();
    let mut initial = EditableText::new("3");
    initial.queue_edit(TextEdit::SelectAll);
    let field = app
        .world_mut()
        .spawn((widgets::TextInput, initial, size(), AutoFocus, Number(3.0)))
        .observe(commit)
        .observe(update)
        .id();
    app.update();
    let text = |app: &App| {
        app.world()
            .get::<EditableText>(field)
            .unwrap()
            .value()
            .to_string()
    };
    assert_eq!(text(&app), "3");
    for (code, digit) in [
        (KeyCode::Digit1, "1"),
        (KeyCode::Digit9, "9"),
        (KeyCode::Digit2, "2"),
    ] {
        key(&mut app, code, Key::Character(digit.into()));
    }
    assert_eq!(text(&app), "192");
    assert_eq!(app.world().get::<Number>(field).unwrap().0, 3.);
    key(&mut app, KeyCode::Enter, Key::Enter);
    assert_eq!(app.world().get::<Number>(field).unwrap().0, 100.);
    assert_eq!(text(&app), "100");
    key(&mut app, KeyCode::Minus, Key::Character("-".into()));
    key(&mut app, KeyCode::Digit3, Key::Character("3".into()));
    key(&mut app, KeyCode::Enter, Key::Enter);
    assert_eq!(app.world().get::<Number>(field).unwrap().0, -3.);
    assert_eq!(text(&app), "-3");
}

#[test]
fn testbed_feathers() {
    // First transition in the regression testbed, using a real pointer rather
    // than pinning the hovered and pressed components as in its static rows.
    #[derive(States, Default, Debug, Clone, PartialEq, Eq, Hash)]
    enum Page {
        #[default]
        Buttons,
        Checkboxes,
    }

    let mut app = ui();
    app.init_state::<Page>()
        .add_systems(
            OnEnter(Page::Buttons),
            |mut commands: Commands, mut visible: ResMut<InputFocusVisible>| {
                visible.0 = true;
                commands.spawn((button(), AutoFocus, DespawnOnExit(Page::Buttons)));
            },
        )
        .add_systems(
            OnExit(Page::Buttons),
            |mut visible: ResMut<InputFocusVisible>| visible.0 = false,
        )
        .add_systems(
            OnEnter(Page::Checkboxes),
            |mut commands: Commands, mut visible: ResMut<InputFocusVisible>| {
                visible.0 = true;
                commands
                    .spawn((
                        widgets::Checkbox,
                        size(),
                        AutoFocus,
                        DespawnOnExit(Page::Checkboxes),
                    ))
                    .observe(widgets::checkbox_self_update);
            },
        )
        .add_systems(
            Update,
            |keys: Res<ButtonInput<KeyCode>>, mut next: ResMut<NextState<Page>>| {
                if keys.just_pressed(KeyCode::Space) {
                    next.set(Page::Checkboxes);
                }
            },
        );
    app.update();
    let button = app.world().resource::<InputFocus>().get().unwrap();
    assert!(app.world().resource::<InputFocusVisible>().0);
    let fill = |app: &App| app.world().get::<BackgroundColor>(button).unwrap().0;
    assert_eq!(fill(&app), SOLID);
    pointer(&mut app, button, PointerAction::Move { delta: Vec2::ZERO });
    assert_eq!(fill(&app), SOLID.lighter(0.05));
    pointer(
        &mut app,
        button,
        PointerAction::Press(PointerButton::Primary),
    );
    assert_eq!(fill(&app), SOLID.lighter(0.1));
    pointer(
        &mut app,
        button,
        PointerAction::Release(PointerButton::Primary),
    );
    assert_eq!(fill(&app), SOLID.lighter(0.05));
    key(&mut app, KeyCode::Space, Key::Space);
    assert!(app.world().get_entity(button).is_err());
    assert!(app.world().resource::<InputFocusVisible>().0);
    let checkbox = app.world().resource::<InputFocus>().get().unwrap();
    assert!(app.world().entity(checkbox).contains::<widgets::Checkbox>());
    key(&mut app, KeyCode::Enter, Key::Enter);
    assert!(app.world().entity(checkbox).contains::<Checked>());
}

#[test]
fn feathers_gallery() {
    let mut app = ui();
    let row = app.world_mut().spawn(Node::default()).id();
    let label = app.world_mut().spawn((Text::new("Ready"), ChildOf(row))).id();
    let demo = app
        .world_mut()
        .spawn((button(), InteractionDisabled, ChildOf(row)))
        .observe(|_: On<Activate>, mut label: Single<&mut Text>| {
            label.0.push('!');
        })
        .id();
    let toggle = app
        .world_mut()
        .spawn((widgets::Checkbox, Checked, size(), ChildOf(row)))
        .observe(widgets::checkbox_self_update)
        .observe(move |ev: On<ValueChange<bool>>, mut commands: Commands| {
            if ev.value {
                commands.entity(demo).insert(InteractionDisabled);
            } else {
                commands.entity(demo).remove::<InteractionDisabled>();
            }
        })
        .id();
    app.update();
    click(&mut app, demo);
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "Ready");
    click(&mut app, toggle);
    assert!(!app.world().entity(toggle).contains::<Checked>());
    assert_eq!(app.world().get::<BackgroundColor>(demo).unwrap().0, SOLID);
    click(&mut app, demo);
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "Ready!");
    click(&mut app, toggle);
    assert!(app.world().entity(toggle).contains::<Checked>());
    click(&mut app, demo);
    assert_eq!(app.world().get::<BackgroundColor>(demo).unwrap().0, MUTED);
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "Ready!");
}
