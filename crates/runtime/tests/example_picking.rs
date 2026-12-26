//! Headless Picking examples. Supply a viewport and mouse input, but let Bevy
//! create the rays, resolve hits and dispatch pointer events to observers.
//! The sibling examples match Bevy 0.20.1 apart from the slider's boolean
//! toggle syntax. Here we exercise its capture-enabled path.

use bevy::{
    camera::{CameraPlugin, CameraProjection, RenderTarget, RenderTargetInfo},
    image::TextureAtlasPlugin,
    input::InputPlugin,
    mesh::MeshPlugin,
    picking::{
        backend::{ray::RayMap, HitData, PointerHits},
        pointer::{
            Location, PointerAction, PointerId, PointerInput, PointerInteraction, PointerLocation,
        },
        PickingSystems,
    },
    prelude::*,
    text::TextPlugin,
    ui::UiPlugin,
    window::{PrimaryWindow, WindowPlugin},
};

fn scene() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        WindowPlugin::default(),
        InputPlugin,
        AssetPlugin::default(),
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        CameraPlugin,
        DefaultPickingPlugins,
    ));
    let mut projection = OrthographicProjection::default_2d();
    projection.update(320., 200.);
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(320, 200),
        scale_factor: 1.,
    });
    camera.computed.clip_from_view = projection.get_clip_from_view();
    app.world_mut().spawn((
        Camera2d,
        camera,
        Projection::Orthographic(projection),
        IsDefaultUiCamera,
    ));
    app
}

fn ui_scene() -> App {
    let mut app = scene();
    app.add_plugins((TextPlugin, UiPlugin::default()));
    app
}

fn node(x: f32, width: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: px(x),
        top: px(80),
        width: px(width),
        height: px(40),
        ..default()
    }
}

fn cube(world: &mut World, x: f32) -> Entity {
    let mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::from_length(60.));
    world
        .spawn((
            Mesh3d(mesh),
            Transform::from_xyz(x, 0., 0.),
            Pickable::default(),
        ))
        .id()
}

fn input(app: &mut App, x: f32, action: PointerAction) {
    let world = app.world_mut();
    let window = world
        .query_filtered::<Entity, With<PrimaryWindow>>()
        .single(world)
        .unwrap();
    let location = Location {
        target: RenderTarget::default().normalize(Some(window)).unwrap(),
        position: Vec2::new(x, 100.),
    };
    world.write_message(PointerInput::new(PointerId::Mouse, location, action));
    app.update();
}

fn move_to(app: &mut App, x: f32) {
    let world = app.world_mut();
    let previous = world
        .query::<&PointerLocation>()
        .single(world)
        .unwrap()
        .location
        .as_ref()
        .map_or(Vec2::ZERO, |location| location.position);
    let delta = Vec2::new(x, 100.) - previous;
    input(app, x, PointerAction::Move { delta });
}

fn press(app: &mut App, x: f32) {
    move_to(app, x);
    input(app, x, PointerAction::Press(PointerButton::Primary));
}

fn release(app: &mut App, x: f32) {
    input(app, x, PointerAction::Release(PointerButton::Primary));
}

fn nearest(app: &mut App) -> Option<&(Entity, HitData)> {
    let world = app.world_mut();
    world
        .query::<&PointerInteraction>()
        .single(world)
        .unwrap()
        .get_nearest_hit()
}

#[test]
fn simple_picking() {
    let mut app = ui_scene();
    app.world_mut()
        .spawn((node(80., 160.), Text::new("Click Me to get a box")))
        .observe(|_: On<PointerClick>, mut commands: Commands| {
            commands.queue(|world: &mut World| {
                cube(world, 0.);
            });
        });
    app.update();
    press(&mut app, 160.);
    let mut cubes = app.world_mut().query::<&Mesh3d>();
    assert_eq!(cubes.iter(app.world()).count(), 0);
    release(&mut app, 160.);
    assert_eq!(cubes.iter(app.world()).count(), 1);
    press(&mut app, 300.);
    release(&mut app, 300.);
    assert_eq!(cubes.iter(app.world()).count(), 1);
}

#[test]
fn mesh_picking() {
    let mut app = scene();
    app.add_plugins(MeshPickingPlugin);
    let target = cube(app.world_mut(), 0.);
    let other = cube(app.world_mut(), 100.);
    app.world_mut().entity_mut(target).observe(
        |drag: On<PointerDrag>, mut transforms: Query<&mut Transform>| {
            transforms
                .get_mut(drag.entity)
                .unwrap()
                .rotate_y(drag.delta.x * 0.02);
        },
    );
    app.update();
    press(&mut app, 160.);
    let (entity, hit) = nearest(&mut app).unwrap();
    assert_eq!(*entity, target);
    assert!((hit.position.unwrap() - Vec3::Z * 30.).length() < 0.001);
    move_to(&mut app, 165.);
    move_to(&mut app, 175.);
    release(&mut app, 175.);
    assert_ne!(
        app.world().get::<Transform>(target).unwrap().rotation,
        Quat::IDENTITY
    );
    assert_eq!(
        app.world().get::<Transform>(other).unwrap().rotation,
        Quat::IDENTITY
    );
}

#[test]
fn sprite_picking() {
    let mut app = scene();
    app.add_plugins(SpritePickingPlugin);
    let mut image = Image::default();
    image.resize(bevy::render::render_resource::Extent3d {
        width: 2,
        height: 1,
        depth_or_array_layers: 1,
    });
    image.set_color_at(0, 0, Color::NONE).unwrap();
    image.set_color_at(1, 0, Color::WHITE).unwrap();
    let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let back = app
        .world_mut()
        .spawn((
            Sprite::from_color(Color::BLACK, Vec2::splat(100.)),
            Transform::from_xyz(0., 0., -1.),
            Pickable::default(),
        ))
        .id();
    let front = app
        .world_mut()
        .spawn((
            Sprite {
                image,
                custom_size: Some(Vec2::splat(100.)),
                ..default()
            },
            Pickable::default(),
        ))
        .id();
    app.update();
    move_to(&mut app, 185.);
    assert_eq!(nearest(&mut app).unwrap().0, front);
    move_to(&mut app, 135.);
    assert_eq!(nearest(&mut app).unwrap().0, back);
}

#[test]
fn custom_hit_data() {
    #[derive(Debug)]
    struct Triangle([Vec3; 3]);

    fn backend(rays: Res<RayMap>, mut cast: MeshRayCast, mut hits: MessageWriter<PointerHits>) {
        for (id, &ray) in rays.iter() {
            let picks = cast
                .cast_ray(ray, &MeshRayCastSettings::default())
                .iter()
                .map(|(entity, hit)| {
                    let data = HitData::new_with_extra(
                        id.camera,
                        hit.distance,
                        Some(hit.point),
                        Some(hit.normal),
                        Triangle(hit.triangle.unwrap()),
                    );
                    (*entity, data)
                })
                .collect();
            hits.write(PointerHits::new(id.pointer, picks, 0.));
        }
    }

    let mut app = scene();
    app.add_systems(PreUpdate, backend.in_set(PickingSystems::Backend));
    let target = cube(app.world_mut(), 0.);
    app.update();
    move_to(&mut app, 170.);
    let (entity, hit) = nearest(&mut app).unwrap();
    assert_eq!(*entity, target);
    let triangle = &hit.extra_as::<Triangle>().unwrap().0;
    assert!(triangle.iter().all(|p| p.z == 30.));
    assert_eq!(hit.normal, Some(Vec3::Z));
    assert!((hit.position.unwrap() - Vec3::new(10., 0., 30.)).length() < 0.001);
}

#[test]
fn draggable_slider() {
    #[derive(Component)]
    struct Value(f32);

    let mut app = ui_scene();
    let slider = app
        .world_mut()
        .spawn((node(80., 160.), Value(0.5)))
        .observe(
            |press: On<PointerPress>, mut captures: ResMut<PointerCaptureMap>| {
                captures.capture(press.pointer.id, press.entity, press.hit.clone());
            },
        )
        .observe(
            |event: On<PointerMove>,
             mut sliders: Query<(&ComputedNode, &mut Value)>,
             captures: Res<PointerCaptureMap>| {
                if captures.is_captured(&event.pointer.id) {
                    let (node, mut value) = sliders.get_mut(event.entity).unwrap();
                    value.0 = (value.0 + event.delta.x / node.size().x).clamp(0., 1.);
                }
            },
        )
        .id();
    app.update();
    press(&mut app, 160.);
    move_to(&mut app, 200.);
    assert_eq!(app.world().get::<Value>(slider).unwrap().0, 0.75);
    move_to(&mut app, 300.);
    assert_eq!(app.world().get::<Value>(slider).unwrap().0, 1.);
    move_to(&mut app, 10.);
    assert_eq!(app.world().get::<Value>(slider).unwrap().0, 0.);
    release(&mut app, 10.);
    assert!(!app
        .world()
        .resource::<PointerCaptureMap>()
        .is_captured(&PointerId::Mouse));
    move_to(&mut app, 160.);
    assert_eq!(app.world().get::<Value>(slider).unwrap().0, 0.);
}

#[test]
fn dragdrop_picking() {
    let mut app = ui_scene();
    let source = app
        .world_mut()
        .spawn((node(20., 80.), BackgroundColor(Color::WHITE)))
        .id();
    let target = app
        .world_mut()
        .spawn((node(220., 80.), BackgroundColor(Color::BLACK)))
        .observe(
            |drop: On<PointerDragDrop>, mut colors: Query<&mut BackgroundColor>| {
                let [mut from, mut to] = colors.get_many_mut([drop.dropped, drop.entity]).unwrap();
                std::mem::swap(&mut from.0, &mut to.0);
            },
        )
        .id();
    app.update();
    press(&mut app, 60.);
    move_to(&mut app, 70.);
    move_to(&mut app, 260.);
    let color = |app: &App, entity| app.world().get::<BackgroundColor>(entity).unwrap().0;
    assert_eq!(color(&app, target), Color::BLACK);
    release(&mut app, 260.);
    assert_eq!(color(&app, target), Color::WHITE);
    assert_eq!(color(&app, source), Color::BLACK);
}

#[test]
fn debug_picking() {
    // The runtime omits bevy_dev_tools. Drive a Text overlay with the same
    // pointer interaction data used by its picking inspector.
    let mut app = scene();
    app.add_plugins(MeshPickingPlugin);
    let left = cube(app.world_mut(), -70.);
    let right = cube(app.world_mut(), 70.);
    let overlay = app
        .world_mut()
        .spawn((Text::default(), Pickable::IGNORE))
        .id();
    app.add_systems(
        Update,
        |pointer: Single<(&PointerId, &PointerInteraction)>, mut text: Single<&mut Text>| {
            let (id, interaction) = *pointer;
            let entity = interaction.get_nearest_hit().map(|hit| hit.0);
            text.0 = format!("{id:?}: {entity:?}");
        },
    );
    app.update();
    for (x, entity) in [(90., left), (230., right)] {
        move_to(&mut app, x);
        assert_eq!(
            app.world().get::<Text>(overlay).unwrap().0,
            format!("Mouse: Some({entity:?})")
        );
    }
}
