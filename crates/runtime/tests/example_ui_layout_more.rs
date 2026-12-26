//! Headless UI layout, renderer extraction and picking on Bevy 0.20.1.

use bevy::{
    asset::AssetPlugin,
    camera::{CameraPlugin, CameraUpdateSystems, RenderTarget},
    ecs::system::RunSystemOnce,
    image::ImagePlugin,
    input::InputPlugin,
    mesh::MeshPlugin,
    picking::{
        hover::HoverMap,
        pointer::{Location, PointerAction, PointerId, PointerInput, PointerLocation},
    },
    prelude::*,
    render::{
        MainWorld,
        camera::camera_system,
        render_resource::TextureFormat,
        sync_world::{MainEntity, RenderEntity},
        texture::ManualTextureViews,
    },
    text::TextPlugin,
    ui::{UiPlugin, UiTargetCamera, widget::ViewportNode},
    ui_render::box_shadow::{ExtractedBoxShadows, extract_shadows},
    window::WindowPlugin,
};

fn ui_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        AssetPlugin::default(),
        WindowPlugin::default(),
        InputPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
        TextPlugin,
        DefaultPickingPlugins,
        UiPlugin,
    ))
    .init_asset::<TextureAtlasLayout>()
    .init_resource::<ManualTextureViews>()
    .add_systems(PostUpdate, camera_system.in_set(CameraUpdateSystems));
    app.finish();
    app.cleanup();
    app
}

fn texture_camera(app: &mut App, size: u32) -> (Entity, Handle<Image>) {
    let image = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::new_target_texture(
            size,
            size,
            TextureFormat::Bgra8UnormSrgb,
            None,
        ));
    let camera = app
        .world_mut()
        .spawn((
            Camera2d,
            Camera {
                order: -1,
                ..default()
            },
            RenderTarget::Image(image.clone().into()),
        ))
        .id();
    (camera, image)
}

#[test]
fn box_shadow() {
    let mut app = ui_app();
    let mut render = World::new();
    let extracted_camera = render.spawn_empty().id();
    let camera = app
        .world_mut()
        .spawn((Camera2d, RenderEntity::from(extracted_camera)))
        .id();
    let node = app
        .world_mut()
        .spawn((
            UiTargetCamera(camera),
            Node {
                width: px(200),
                height: px(100),
                border_radius: BorderRadius::all(px(10)),
                ..default()
            },
            BoxShadow(vec![
                ShadowStyle {
                    color: Color::BLACK,
                    x_offset: percent(10),
                    y_offset: px(-8),
                    spread_radius: percent(25),
                    blur_radius: px(6),
                },
                ShadowStyle {
                    color: Color::NONE,
                    ..default()
                },
            ]),
        ))
        .id();
    app.update();

    // Run Bevy's render-world extraction on the actual computed layout, without a GPU.
    let mut main = MainWorld::default();
    std::mem::swap(&mut *main, app.world_mut());
    render.insert_resource(main);
    render.init_resource::<ExtractedBoxShadows>();
    render.run_system_once(extract_shadows).unwrap();
    let shadows = &render.resource::<ExtractedBoxShadows>().box_shadows;
    let (camera, layers) = &shadows[&MainEntity::from(node)];
    assert_eq!(*camera, extracted_camera);
    assert_eq!(layers.len(), 1, "transparent shadows should be culled");
    let layer = &layers[0];
    assert_eq!(layer.transform.translation, vec2(120., 42.));
    assert_eq!(layer.size, vec2(250., 125.));
    assert_eq!(layer.radius.top_left, Vec2::splat(12.5));
    assert_eq!(layer.bounds, vec2(286., 161.));
}

fn move_pointer(app: &mut App, id: PointerId, location: Location) {
    app.world_mut().write_message(PointerInput::new(
        id,
        location,
        PointerAction::Move { delta: Vec2::ZERO },
    ));
    app.update();
}

#[test]
fn viewport_node() {
    let mut app = ui_app();
    let outer = app.world_mut().spawn(Camera2d).id();
    let (inner, image) = texture_camera(&mut app, 1);
    let viewport = app
        .world_mut()
        .spawn((
            UiTargetCamera(outer),
            ViewportNode::new(inner),
            Node {
                left: px(100),
                top: px(60),
                width: px(320),
                height: px(180),
                ..default()
            },
        ))
        .id();
    app.update();
    app.update();
    let images = app.world().resource::<Assets<Image>>();
    assert_eq!(images.get(&image).unwrap().size(), uvec2(320, 180));

    let window = app
        .world_mut()
        .query_filtered::<Entity, With<Window>>()
        .single(app.world())
        .unwrap();
    let mut location = Location {
        target: RenderTarget::default().normalize(Some(window)).unwrap(),
        position: vec2(110., 70.),
    };
    move_pointer(&mut app, PointerId::Mouse, location.clone());
    assert!(app.world().resource::<HoverMap>()[&PointerId::Mouse].contains_key(&viewport));
    location.position = vec2(180., 105.);
    move_pointer(&mut app, PointerId::Mouse, location);
    let forwarded = app
        .world()
        .get::<PointerLocation>(viewport)
        .unwrap()
        .location()
        .unwrap();
    assert_eq!(
        forwarded.target,
        RenderTarget::Image(image.into()).normalize(None).unwrap()
    );
    assert_eq!(forwarded.position, vec2(80., 45.));
}

#[test]
fn render_ui_to_texture() {
    let mut app = ui_app();
    let (camera, image) = texture_camera(&mut app, 512);
    let button = app
        .world_mut()
        .spawn((
            UiTargetCamera(camera),
            Node {
                left: percent(50),
                top: percent(25),
                width: percent(25),
                height: percent(25),
                ..default()
            },
            BackgroundColor(Color::BLACK),
        ))
        .observe(
            |over: On<PointerOver>, mut colors: Query<&mut BackgroundColor>| {
                colors.get_mut(over.entity).unwrap().0 = Color::WHITE;
            },
        )
        .id();

    let handle = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::from_length(2.));
    let material = app
        .init_asset::<StandardMaterial>()
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::from(image));
    app.world_mut()
        .spawn((Mesh3d(handle), MeshMaterial3d(material)));
    let pointer = PointerId::Touch(42);
    app.world_mut().spawn(pointer);
    app.update();
    // Route the ray hit through the cube's material, not the window camera.
    let (entity, uv) = app
        .world_mut()
        .run_system_once(|mut ray_cast: MeshRayCast| {
            let ray = Ray3d::new(vec3(0.25, -0.25, 3.), Dir3::NEG_Z);
            let settings =
                MeshRayCastSettings::default().with_visibility(RayCastVisibility::Visible);
            let (entity, hit) = &ray_cast.cast_ray(ray, &settings)[0];
            (*entity, hit.uv.unwrap())
        })
        .unwrap();
    let material = app
        .world()
        .get::<MeshMaterial3d<StandardMaterial>>(entity)
        .unwrap();
    let materials = app.world().resource::<Assets<StandardMaterial>>();
    let image = materials
        .get(&material.0)
        .unwrap()
        .base_color_texture
        .clone()
        .unwrap();
    let images = app.world().resource::<Assets<Image>>();
    let size = images.get(&image).unwrap().size();
    let location = Location {
        target: RenderTarget::Image(image.into()).normalize(None).unwrap(),
        position: uv * size.as_vec2(),
    };
    move_pointer(&mut app, pointer, location);
    assert_eq!(
        app.world().get::<BackgroundColor>(button).unwrap().0,
        Color::WHITE
    );
}
