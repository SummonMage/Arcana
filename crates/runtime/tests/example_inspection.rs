//! Bevy 0.20.1 predates the inspector crate. Exercise local inspection with its
//! reflected ECS access and keyboard-driven list and tab widgets instead.

use std::{any::TypeId, time::Duration};

use bevy::{
    input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput},
    },
    input_focus::{FocusCause, InputDispatchPlugin, InputFocus, InputFocusPlugin},
    prelude::*,
    reflect::GetPath,
    time::TimeUpdateStrategy,
    ui::Selected,
    ui_widgets::{
        ListBox, ListBoxPlugin, ListItem, SelectedTab, Tab, TabList, TabPlugin,
        listbox_update_selection, tablist_self_update,
    },
};

fn inspector() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        WindowPlugin::default(),
        InputPlugin,
        InputFocusPlugin,
        InputDispatchPlugin,
        ListBoxPlugin,
        TabPlugin,
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
    .init_resource::<Assets<Mesh>>()
    .init_resource::<Assets<StandardMaterial>>()
    .register_type::<Transform>();
    app
}

fn key(app: &mut App, key_code: KeyCode, logical_key: Key) {
    let world = app.world_mut();
    let window = world.query_filtered::<Entity, With<Window>>().single(world).unwrap();
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(KeyboardInput {
            window,
            key_code,
            logical_key: logical_key.clone(),
            text: None,
            state,
            repeat: false,
        });
        app.update();
    }
}

#[derive(Component, Reflect)]
#[reflect(Component)]
struct Showcase {
    tint: Color,
    shape: Shape,
}

#[derive(Reflect, Clone, Copy, PartialEq)]
enum Shape {
    Hidden,
    Sphere { radius: f32 },
    Cuboid(f32, f32, f32),
}

fn apply_showcase(
    mut changed: Query<
        (&Showcase, &mut Mesh3d, &mut Visibility, &MeshMaterial3d<StandardMaterial>),
        Changed<Showcase>,
    >,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut applied: Local<Option<Shape>>,
) {
    for (showcase, mut mesh, mut visibility, material) in &mut changed {
        materials.get_mut(&material.0).unwrap().base_color = showcase.tint;
        if *applied != Some(showcase.shape) {
            *applied = Some(showcase.shape);
            let size = |v| if v > 0.0 { v } else { 0.5 };
            *visibility = Visibility::Inherited;
            match showcase.shape {
                Shape::Hidden => *visibility = Visibility::Hidden,
                Shape::Sphere { radius } => mesh.0 = meshes.add(Sphere::new(size(radius))),
                Shape::Cuboid(w, h, d) => mesh.0 = meshes.add(Cuboid::new(size(w), size(h), size(d))),
            }
        }
    }
}

fn demo_scene(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Name::new("Camera"),
        Camera3d::default(),
        Transform::from_xyz(0.0, 3.5, 8.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        Name::new("Sun"),
        DirectionalLight { shadow_maps_enabled: true, ..default() },
        Transform::from_xyz(4.0, 8.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        Name::new("Ground"),
        Mesh3d(meshes.add(Circle::new(6.0))),
        MeshMaterial3d(materials.add(Color::srgb(0.25, 0.28, 0.3))),
        Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)),
    ));
    let tint = Color::srgb(0.95, 0.55, 0.2);
    commands.spawn((
        Name::new("Props"),
        Transform::default(),
        Visibility::default(),
        children![
            (
                Name::new("Left Cube"),
                Mesh3d(meshes.add(Cuboid::default())),
                MeshMaterial3d(materials.add(Color::srgb(0.8, 0.3, 0.3))),
                Transform::from_xyz(-1.5, 0.5, 0.0),
            ),
            (
                Name::new("Right Cube"),
                Mesh3d(meshes.add(Cuboid::default())),
                MeshMaterial3d(materials.add(Color::srgb(0.3, 0.5, 0.8))),
                Transform::from_xyz(1.5, 0.5, 0.0),
                children![(
                    Name::new("Marker"),
                    Transform::from_xyz(0.0, 1.2, 0.0),
                    Visibility::default(),
                )],
            ),
            (
                Name::new("Showcase"),
                Visibility::Inherited,
                Mesh3d(meshes.add(Sphere::new(0.4))),
                MeshMaterial3d(materials.add(tint)),
                Transform::from_xyz(3.0, 0.4, 1.0),
                Showcase { tint, shape: Shape::Sphere { radius: 0.4 } },
            ),
        ],
    ));
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(0.5))),
        MeshMaterial3d(materials.add(Color::srgb(0.9, 0.8, 0.3))),
        Transform::from_xyz(0.0, 1.8, -2.0),
    ));
}

#[derive(Component)]
struct Inspect(Entity);

fn add_rows(world: &mut World, list: Entity, target: Entity, depth: f32) {
    let name = world.get::<Name>(target).unwrap().to_string();
    world.spawn((
        ListItem,
        Inspect(target),
        Node { padding: UiRect::left(px(depth * 12.0)), ..default() },
        ChildOf(list),
        children![Text::new(name)],
    ));
    if let Some(children) = world.get::<Children>(target) {
        for child in children.to_vec() {
            add_rows(world, list, child, depth + 1.0);
        }
    }
}

fn selection(world: &mut World) -> Entity {
    world.query_filtered::<&Inspect, With<Selected>>().single(world).unwrap().0
}

#[test]
fn local_inspector() {
    let mut app = inspector();
    app.register_type::<Showcase>()
        .add_systems(Startup, demo_scene)
        .add_systems(Update, apply_showcase);
    app.update();
    let world = app.world_mut();
    let props = world.query::<(Entity, &Name)>().iter(world)
        .find(|(_, name)| name.as_str() == "Props").unwrap().0;
    let list = world.spawn((
        ListBox,
        Node { flex_direction: FlexDirection::Column, ..default() },
    )).observe(listbox_update_selection).id();
    add_rows(world, list, props, 0.0);
    world.resource_mut::<InputFocus>().set(list, FocusCause::Navigated);
    app.update();
    key(&mut app, KeyCode::End, Key::End);
    key(&mut app, KeyCode::ArrowUp, Key::ArrowUp);
    key(&mut app, KeyCode::Enter, Key::Enter);
    let world = app.world_mut();
    let marker = selection(world);
    let parent = world.get::<ChildOf>(marker).unwrap().parent();
    assert_eq!(world.get::<Name>(parent).unwrap().as_str(), "Right Cube");
    let transform = world.get_reflect(marker, TypeId::of::<Transform>()).unwrap();
    assert_eq!(*transform.path::<Vec3>("translation").unwrap(), Vec3::Y * 1.2);

    key(&mut app, KeyCode::ArrowDown, Key::ArrowDown);
    key(&mut app, KeyCode::Enter, Key::Enter);
    let world = app.world_mut();
    let target = selection(world);
    let id = TypeId::of::<Showcase>();
    let sphere = world.get::<Mesh3d>(target).unwrap().0.clone();
    let blue = Color::srgb(0.3, 0.5, 0.8);
    {
        let mut value = world.get_reflect_mut(target, id).unwrap();
        assert_eq!(*value.path::<f32>("shape.radius").unwrap(), 0.4);
        *value.path_mut::<Color>("tint").unwrap() = blue;
        *value.path_mut::<Shape>("shape").unwrap() = Shape::Hidden;
    }
    app.update();
    let world = app.world_mut();
    assert_eq!(*world.get::<Visibility>(target).unwrap(), Visibility::Hidden);
    let material = world.get::<MeshMaterial3d<StandardMaterial>>(target).unwrap();
    assert_eq!(world.resource::<Assets<StandardMaterial>>().get(&material.0).unwrap().base_color, blue);
    *world.get_reflect_mut(target, id).unwrap().path_mut::<Shape>("shape").unwrap() =
        Shape::Cuboid(2.0, 1.0, -1.0);
    app.update();
    let world = app.world();
    assert_eq!(*world.get::<Visibility>(target).unwrap(), Visibility::Inherited);
    let cube = &world.get::<Mesh3d>(target).unwrap().0;
    assert_ne!(*cube, sphere);
    let mesh = world.resource::<Assets<Mesh>>().get(cube).unwrap();
    let expected = Mesh::from(Cuboid::new(2.0, 1.0, 0.5));
    assert_eq!(
        mesh.create_packed_vertex_buffer_data(),
        expected.create_packed_vertex_buffer_data()
    );
}

#[derive(Component)]
struct Spinner;

#[derive(Component)]
struct AngleText;

fn spin(time: Res<Time>, mut cube: Single<&mut Transform, With<Spinner>>) {
    cube.rotate_y(time.delta_secs());
}

fn show_angle(
    cube: Single<&Transform, With<Spinner>>,
    mut text: Single<&mut Text, With<AngleText>>,
) {
    let (angle, ..) = cube.rotation.to_euler(EulerRot::YXZ);
    text.0 = format!("Cube angle: {:.0} degrees", angle.to_degrees());
}

#[test]
fn custom_inspector_panel() {
    let mut app = inspector();
    app.add_systems(Update, (spin, show_angle).chain());
    let world = app.world_mut();
    world.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 2.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    world.spawn((
        DirectionalLight::default(),
        Transform::from_xyz(3.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(Color::srgb(0.8, 0.5, 0.3));
    let cube = world.spawn((
        Name::new("Cube"), Spinner, Mesh3d(mesh), MeshMaterial3d(material),
    )).id();
    let dock = world.spawn(Node {
        position_type: PositionType::Absolute,
        bottom: px(0),
        width: percent(100),
        flex_direction: FlexDirection::Column,
        ..default()
    }).id();
    let tabs = world.spawn((Node::default(), TabList::default(), ChildOf(dock)))
        .observe(tablist_self_update).id();
    let app_tab = world.spawn((Tab, Text::new("App"), ChildOf(tabs))).id();
    let spin_tab = world.spawn((Tab, Text::new("Spin"), ChildOf(tabs))).id();
    world.entity_mut(tabs).insert(SelectedTab(Some(app_tab)));
    let panel = world.spawn((
        Node { padding: UiRect::all(px(8)), ..default() },
        ChildOf(dock),
        children![(AngleText, Text::default())],
    )).id();
    app.add_systems(Update, move |tabs: Query<&SelectedTab>, mut panels: Query<&mut Node>| {
        panels.get_mut(panel).unwrap().display = if tabs.single().unwrap().0 == Some(spin_tab) {
            Display::Flex
        } else {
            Display::None
        };
    });
    app.update();
    assert_eq!(app.world().get::<Node>(panel).unwrap().display, Display::None);
    app.world_mut().resource_mut::<InputFocus>().set(app_tab, FocusCause::Navigated);
    key(&mut app, KeyCode::ArrowRight, Key::ArrowRight);
    assert_eq!(app.world().resource::<InputFocus>().get(), Some(spin_tab));
    key(&mut app, KeyCode::Enter, Key::Enter);
    assert_eq!(app.world().get::<Node>(panel).unwrap().display, Display::Flex);
    for _ in 0..3 {
        app.update();
        let world = app.world();
        let angle = world.resource::<Time>().elapsed_secs();
        let transform = world.get_reflect(cube, TypeId::of::<Transform>()).unwrap();
        let rotation = transform.path::<Quat>("rotation").unwrap();
        assert!(rotation.abs_diff_eq(Quat::from_rotation_y(angle), 1e-5));
        let label = world.get::<Children>(panel).unwrap()[0];
        assert_eq!(world.get::<Text>(label).unwrap().0, format!("Cube angle: {:.0} degrees", angle.to_degrees()));
    }
}
