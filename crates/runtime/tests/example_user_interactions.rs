//! Headless versions of the usage examples: route pointer input through UI picking
//! and let the widgets produce the value changes, rather than fabricating them.

use bevy::{
    camera::{CameraPlugin, RenderTarget, RenderTargetInfo},
    color::palettes::basic,
    image::TextureAtlasPlugin,
    input::InputPlugin,
    input_focus::{InputDispatchPlugin, InputFocusPlugin},
    mesh::MeshPlugin,
    picking::{
        DefaultPickingPlugins,
        pointer::{Location, PointerAction, PointerId, PointerInput},
    },
    prelude::*,
    text::{EditableText, TextEdit, TextPlugin},
    ui::{Checked, UiPlugin},
    ui_widgets::{
        ListBox, ListItem, RadioButton, RadioGroup, Slider, SliderOrientation, SliderPrecision,
        SliderRange, SliderValue, TextInput, TrackClick, UiWidgetsPlugins, ValueChange,
        radio_self_update,
    },
    window::{PrimaryWindow, WindowPlugin},
};

fn ui() -> App {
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
        DefaultPickingPlugins,
        UiPlugin,
        UiWidgetsPlugins,
    ))
    .finish();
    app.cleanup();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.,
    });
    app.world_mut().spawn((Camera2d, camera));
    app
}

fn click(app: &mut App, position: Vec2) {
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    let target = RenderTarget::default().normalize(Some(window)).unwrap();
    for action in [
        PointerAction::Move { delta: Vec2::ZERO },
        PointerAction::Press(PointerButton::Primary),
        PointerAction::Release(PointerButton::Primary),
    ] {
        app.world_mut().write_message(PointerInput {
            pointer_id: PointerId::Mouse,
            location: Location {
                target: target.clone(),
                position,
            },
            action,
        });
        app.update();
    }
}

fn row() -> Node {
    Node {
        width: px(200),
        height: px(40),
        ..default()
    }
}

#[test]
fn character_creation() {
    #[derive(Component, Clone, Copy, Debug, PartialEq)]
    enum Hat {
        None,
        Top,
    }
    #[derive(Resource)]
    struct Character {
        name: String,
        age: u32,
        hat: Hat,
    }

    let mut app = ui();
    app.insert_resource(Character {
        name: String::new(),
        age: 18,
        hat: Hat::None,
    });
    let world = app.world_mut();
    let form = world
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            ..default()
        })
        .id();
    let name = world.spawn((TextInput, row(), ChildOf(form))).id();
    let age = world
        .spawn((
            Slider {
                track_click: TrackClick::Snap,
                orientation: SliderOrientation::Horizontal,
            },
            SliderRange::new(18., 100.),
            SliderValue(18.),
            SliderPrecision(0),
            row(),
            ChildOf(form),
        ))
        .observe(
            |change: On<ValueChange<f32>>, mut model: ResMut<Character>, mut commands: Commands| {
                model.age = change.value as u32;
                commands
                    .entity(change.source)
                    .insert(SliderValue(change.value));
            },
        )
        .id();
    let group = world
        .spawn((RadioGroup, row(), ChildOf(form)))
        .observe(radio_self_update)
        .observe(
            |change: On<ValueChange<Entity>>, hats: Query<&Hat>, mut model: ResMut<Character>| {
                model.hat = *hats.get(change.value).unwrap();
            },
        )
        .id();
    let bare = world
        .spawn((RadioButton, Hat::None, Checked, row(), ChildOf(group)))
        .id();
    let top = world
        .spawn((RadioButton, Hat::Top, row(), ChildOf(group)))
        .id();
    let preview = world.spawn((Text::default(), ChildOf(form))).id();
    app.add_systems(
        Update,
        move |input: Query<&EditableText>,
              mut model: ResMut<Character>,
              mut text: Query<&mut Text>| {
            let name = input.get(name).unwrap().value().to_string();
            if model.name != name {
                model.name = name;
            }
            if model.is_changed() {
                text.get_mut(preview).unwrap().0 =
                    format!("{} / {} / {:?}", model.name, model.age, model.hat);
            }
        },
    );
    app.update();
    app.world_mut()
        .get_mut::<EditableText>(name)
        .unwrap()
        .queue_edit(TextEdit::Insert("Ada".into()));
    click(&mut app, Vec2::new(100., 60.));
    assert_eq!(app.world().get::<SliderValue>(age).unwrap().0, 59.);
    assert_eq!(
        app.world().get::<Text>(preview).unwrap().0,
        "Ada / 59 / None"
    );
    for (x, selected, other, expected) in [
        (150., top, bare, "Ada / 59 / Top"),
        (50., bare, top, "Ada / 59 / None"),
    ] {
        click(&mut app, Vec2::new(x, 100.));
        assert!(app.world().entity(selected).contains::<Checked>());
        assert!(!app.world().entity(other).contains::<Checked>());
        assert_eq!(app.world().get::<Text>(preview).unwrap().0, expected);
    }
}

#[test]
fn context_menu() {
    #[derive(Component)]
    struct Menu;
    #[derive(Component)]
    struct Swatch(Srgba);
    #[derive(Event)]
    struct CloseMenus;

    let mut app = ui();
    app.insert_resource(ClearColor(Color::BLACK));
    app.add_observer(
        |_: On<CloseMenus>, menus: Query<Entity, With<Menu>>, mut commands: Commands| {
            for menu in &menus {
                commands.entity(menu).despawn();
            }
        },
    );
    app.world_mut()
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ZIndex(-10),
        ))
        .observe(|press: On<PointerPress>, mut commands: Commands| {
            commands.trigger(CloseMenus);
            let pos = press.pointer.position;
            let menu = commands
                .spawn((
                    Menu,
                    ListBox,
                    Node {
                        position_type: PositionType::Absolute,
                        left: px(pos.x),
                        top: px(pos.y),
                        flex_direction: FlexDirection::Column,
                        ..default()
                    },
                ))
                .observe(
                    |change: On<ValueChange<Entity>>,
                     items: Query<&Swatch, With<ListItem>>,
                     mut clear: ResMut<ClearColor>,
                     mut commands: Commands| {
                        clear.0 = items.get(change.value).unwrap().0.into();
                        commands.trigger(CloseMenus);
                    },
                )
                .id();
            for color in [
                basic::FUCHSIA,
                basic::GRAY,
                basic::MAROON,
                basic::PURPLE,
                basic::TEAL,
            ] {
                commands.spawn((ListItem, Swatch(color), row(), ChildOf(menu)));
            }
        });
    app.update();
    let mut menus = app.world_mut().query_filtered::<Entity, With<Menu>>();
    click(&mut app, Vec2::new(20., 20.));
    let first = menus.single(app.world()).unwrap();
    click(&mut app, Vec2::new(300., 50.));
    assert!(app.world().get_entity(first).is_err());
    let replacement = menus.single(app.world()).unwrap();
    let node = app.world().get::<Node>(replacement).unwrap();
    assert_eq!((node.left, node.top), (px(300), px(50)));
    assert_eq!(app.world().resource::<ClearColor>().0, Color::BLACK);
    let items = app.world().get::<Children>(replacement).unwrap().to_vec();
    assert_eq!(items.len(), 5);
    click(&mut app, Vec2::new(320., 230.));
    assert_eq!(
        app.world().resource::<ClearColor>().0,
        Color::from(basic::TEAL)
    );
    assert!(menus.iter(app.world()).next().is_none());
    assert!(items.iter().all(|&id| app.world().get_entity(id).is_err()));
}
