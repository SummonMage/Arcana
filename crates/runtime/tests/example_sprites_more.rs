//! Headless 2D examples. Exercise Bevy's camera, sprite, text and mesh systems
//! and the data sent to the renderer, without claiming framebuffer coverage.

use bevy::{
    asset::RenderAssetUsages,
    camera::{
        CameraPlugin, CameraUpdateSystems, Hdr, RenderTarget, Viewport,
        primitives::Aabb,
        visibility::{RenderLayers, VisibleEntities},
    },
    core_pipeline::mip_generation::{MipGenerationJobs, MipGenerationPhaseId},
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    input::InputPlugin,
    math::Affine2,
    mesh::{Indices, MeshPlugin, MeshVertexAttribute, PrimitiveTopology},
    picking::DefaultPickingPlugins,
    post_process::bloom::Bloom,
    prelude::*,
    render::{
        camera::camera_system,
        extract_component::ExtractComponent,
        render_resource::{
            AsBindGroupShaderType, Extent3d, TextureDimension, TextureFormat, TextureUsages,
            VertexFormat,
        },
        texture::ManualTextureViews,
    },
    sprite::{Anchor, SpritePlugin},
    sprite_render::{AlphaMode2d, ColorMaterialFlags, ColorMaterialUniform},
    text::{TextLayoutInfo, TextPlugin},
    window::{PrimaryWindow, WindowPlugin, WindowRef, WindowResized, WindowResolution},
};
use std::any::TypeId;

fn scene() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        WindowPlugin::default(),
        InputPlugin,
        DefaultPickingPlugins,
        TransformPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
        TextPlugin,
        SpritePlugin,
    ))
    .init_asset::<ColorMaterial>()
    .init_resource::<ManualTextureViews>()
    .add_systems(PostUpdate, camera_system.in_set(CameraUpdateSystems));
    app
}

fn mesh_entity(app: &mut App, mesh: impl Into<Mesh>, material: impl Into<ColorMaterial>) -> Entity {
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    let material = app.world_mut().resource_mut::<Assets<ColorMaterial>>().add(material);
    app.world_mut().spawn((Mesh2d(mesh), MeshMaterial2d(material))).id()
}

fn uniform(app: &App, id: Entity) -> ColorMaterialUniform {
    let handle = app.world().get::<MeshMaterial2d<ColorMaterial>>(id).unwrap();
    app.world().resource::<Assets<ColorMaterial>>().get(&handle.0).unwrap()
        .as_bind_group_shader_type(&default())
}

#[test]
fn mesh2d() {
    let mut app = scene();
    app.world_mut().spawn(Camera2d);
    let square = mesh_entity(&mut app, Rectangle::new(128., 128.), Color::srgb(0.5, 0., 0.5));
    app.update();
    let bounds = app.world().get::<Aabb>(square).unwrap();
    assert_eq!(bounds.half_extents.to_array(), [64., 64., 0.]);
    assert!(app.world().get::<ViewVisibility>(square).unwrap().get());
    let color = uniform(&app, square).color;
    assert!(color.abs_diff_eq(Vec4::new(0.21404, 0., 0.21404, 1.), 0.00001));
}

#[test]
fn mesh2d_arcs() {
    let mut app = scene();
    let mut shapes = Vec::new();
    for angle in [90., 180., 270.] {
        let sector = CircularSector::from_degrees(150., angle);
        let segment = CircularSegment::from_degrees(150., angle);
        shapes.push((
            mesh_entity(&mut app, sector.mesh().resolution(65), Color::WHITE),
            mesh_entity(&mut app, segment.mesh().resolution(65), Color::WHITE),
        ));
    }
    app.update();
    let height = |id| app.world().get::<Aabb>(id).unwrap().half_extents.y * 2.;
    // Only the minor segment excludes the wedge down to the origin.
    assert!((height(shapes[0].0) - 150.).abs() < 0.001);
    assert!((height(shapes[0].1) - 43.934).abs() < 0.001);
    for (sector, segment) in &shapes[1..] {
        assert!((height(*sector) - height(*segment)).abs() < 0.001);
    }
    assert!(height(shapes[2].1) > 250.);
}

#[test]
fn mesh2d_alpha_mode() {
    let mut app = scene();
    let texture = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
    for (mode, flag) in [
        (AlphaMode2d::Opaque, ColorMaterialFlags::ALPHA_MODE_OPAQUE),
        (AlphaMode2d::Mask(0.37), ColorMaterialFlags::ALPHA_MODE_MASK),
        (AlphaMode2d::Blend, ColorMaterialFlags::ALPHA_MODE_BLEND),
    ] {
        let id = mesh_entity(&mut app, Rectangle::new(256., 256.), ColorMaterial {
            alpha_mode: mode,
            texture: Some(texture.clone()),
            color: Color::WHITE.with_alpha(0.5),
            ..default()
        });
        let data = uniform(&app, id);
        assert_eq!(data.flags, (flag | ColorMaterialFlags::TEXTURE).bits());
        assert_eq!(data.color.w, 0.5);
        if let AlphaMode2d::Mask(cutoff) = mode {
            assert_eq!(data.alpha_cutoff, cutoff);
        }
    }
}

#[test]
fn mesh2d_repeated_texture() {
    let mut app = scene();
    let mut image = Image::default();
    let original = app.world_mut().resource_mut::<Assets<Image>>().add(image.clone());
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..default()
    });
    let tiled = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    for (texture, scale, repeats) in [
        (original.clone(), Vec2::ONE, false),
        (tiled, Vec2::new(2., 3.), true),
        (original, Vec2::new(2., 3.), false),
    ] {
        let id = mesh_entity(&mut app, Rectangle::new(200., 200.), ColorMaterial {
            texture: Some(texture.clone()),
            uv_transform: Affine2::from_scale(scale),
            ..default()
        });
        let uv = uniform(&app, id).uv_transform.transform_point2(Vec2::ONE);
        assert_eq!(uv, scale);
        let images = app.world().resource::<Assets<Image>>();
        let mut settings = images.get(&texture).unwrap().sampler.clone();
        let sampler = settings.get_or_init_descriptor().as_wgpu();
        assert_eq!(sampler.address_mode_u, sampler.address_mode_v);
        assert_eq!(sampler.address_mode_u == ImageAddressMode::Repeat.into(), repeats);
    }
}

#[test]
fn mesh2d_vertex_color_texture() {
    let mut app = scene();
    let image = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
    let mut mesh = Mesh::from(Rectangle::new(256., 256.));
    let colors = [
        [0., 0., 1., 1.], [1., 1., 1., 1.], [1., 0., 0., 1.], [0., 1., 0., 1.],
    ];
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors.to_vec());
    let id = mesh_entity(&mut app, mesh, image);
    app.update();
    let handle = app.world().get::<Mesh2d>(id).unwrap();
    let mesh = app.world().resource::<Assets<Mesh>>().get(&handle.0).unwrap();
    let data = mesh.create_packed_vertex_buffer_data();
    let stride = mesh.get_vertex_size() as usize;
    for (vertex, expected) in data.chunks_exact(stride).zip(colors) {
        assert_eq!(&vertex[stride - 16..], expected.map(f32::to_ne_bytes).as_flattened());
    }
    assert_ne!(uniform(&app, id).flags & ColorMaterialFlags::TEXTURE.bits(), 0);
}

#[test]
fn mesh2d_manual() {
    let mut app = scene();
    let mut star = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let mut vertices = vec![[0., 0., 0.]];
    let mut indices = vec![0, 1, 10];
    for i in 0..10 {
        let radius = if i % 2 == 0 { 200. } else { 100. };
        let point = Vec2::from_angle(i as f32 * std::f32::consts::TAU / 10.) * radius;
        vertices.push([point.y, point.x, 0.]);
        if i != 0 {
            indices.extend([0, i + 1, i]);
        }
    }
    star.insert_attribute(Mesh::ATTRIBUTE_POSITION, vertices);
    let yellow = LinearRgba::rgb(1., 1., 0.).as_u32();
    let mut colors = vec![yellow; 11];
    colors[0] = LinearRgba::BLACK.as_u32();
    star.insert_attribute(MeshVertexAttribute::new("Vertex_Color", 1, VertexFormat::Uint32), colors);
    star.insert_indices(Indices::U32(indices));
    let id = mesh_entity(&mut app, star, Color::WHITE);
    app.update();
    let handle = app.world().get::<Mesh2d>(id).unwrap();
    let mesh = app.world().resource::<Assets<Mesh>>().get(&handle.0).unwrap();
    let triangles = mesh.triangles().unwrap().collect::<Vec<_>>();
    assert_eq!(triangles.len(), 10);
    assert!(triangles.iter().all(|t| t.normal().unwrap().z > 0.));
    let packed = mesh.create_packed_vertex_buffer_data();
    assert_eq!(&packed[12..16], &LinearRgba::BLACK.as_u32().to_ne_bytes());
    assert_eq!(&packed[28..32], &yellow.to_ne_bytes());
}

#[test]
fn bloom_2d() {
    fn toggle(
        keys: Res<ButtonInput<KeyCode>>,
        camera: Single<(Entity, Option<&Bloom>), With<Camera2d>>,
        mut commands: Commands,
    ) {
        if keys.just_pressed(KeyCode::Space) {
            let (entity, bloom) = *camera;
            if bloom.is_some() {
                commands.entity(entity).remove::<Bloom>();
            } else {
                commands.entity(entity).insert(Bloom::NATURAL);
            }
        }
    }

    let mut app = scene();
    let camera = app.world_mut().spawn((Camera2d, Bloom::NATURAL)).id();
    let circle = mesh_entity(&mut app, Circle::new(100.), Color::linear_rgb(7.5, 0., 7.5));
    app.world_mut()
        .entity_mut(circle)
        .insert(Transform::from_xyz(-200., 0., 0.));
    app.update();
    let position = app.world().get::<GlobalTransform>(circle).unwrap().translation();
    assert!(app.world().get::<Hdr>(camera).is_some());
    assert_eq!(uniform(&app, circle).color, Vec4::new(7.5, 0., 7.5, 1.));

    // Run between input collection and camera extraction, as in the example.
    let mut controls = Schedule::default();
    controls.add_systems(toggle);
    for enabled in [false, true] {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Space);
        controls.run(app.world_mut());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::Space);
        app.update();
        let world = app.world();
        let bloom = world.get::<Bloom>(camera);
        let extracted = bloom.and_then(|settings| {
            Bloom::extract_component((
                settings,
                world.get::<Camera>(camera).unwrap(),
            ))
        });
        assert_eq!(extracted.is_some(), enabled);
        if let Some((settings, _)) = extracted {
            assert!(settings.intensity > 0.);
        }
        assert_eq!(world.get::<GlobalTransform>(circle).unwrap().translation(), position);
    }
}

#[test]
fn _2d_viewport_to_world() {
    let mut app = scene();
    let camera = app.world_mut().spawn((
        Camera2d,
        Camera {
            viewport: Some(Viewport {
                physical_position: UVec2::new(80, 40),
                physical_size: UVec2::new(400, 300),
                ..default()
            }),
            ..default()
        },
    )).id();
    let cursor = Vec2::new(320., 160.);
    for (pan, zoom, expected) in [
        (Vec2::ZERO, 1., Vec2::new(40., 30.)),
        (Vec2::new(-30., 15.), 2., Vec2::new(50., 75.)),
    ] {
        let mut entity = app.world_mut().entity_mut(camera);
        entity.get_mut::<Transform>().unwrap().translation = pan.extend(0.);
        let mut projection = entity.get_mut::<Projection>().unwrap();
        let Projection::Orthographic(ortho) = &mut *projection else {
            panic!()
        };
        ortho.scale = zoom;
        app.update();
        let view = app.world().get::<Camera>(camera).unwrap();
        let transform = app.world().get::<GlobalTransform>(camera).unwrap();
        let marker = view.viewport_to_world_2d(transform, cursor).unwrap();
        assert!(marker.abs_diff_eq(expected, 0.001), "{marker:?}");
        let projected = view.world_to_viewport(transform, marker.extend(0.)).unwrap();
        assert!(projected.xy().abs_diff_eq(cursor, 0.001));
    }
}

#[test]
fn cpu_draw() {
    const SIZE: u32 = 256;
    const CENTER: Vec2 = Vec2::splat(128.);
    fn draw(sprite: Single<&Sprite>, mut images: ResMut<Assets<Image>>, mut step: Local<u32>) {
        let mut image = images.get_mut(&sprite.image).unwrap();
        let radius = (*step as f32 * 0.12345).sin() * CENTER.x;
        let p = (CENTER + Vec2::from_angle(*step as f32 * 0.0123) * radius).as_uvec2();
        let alpha = image.get_color_at(p.x, p.y).unwrap().alpha();
        image.set_color_at(p.x, p.y, Color::srgba(1., 0., 0., alpha)).unwrap();
        *step += 1;
    }

    let mut app = scene();
    app.world_mut().spawn(Camera2d);
    let mut image = Image::new_fill(
        Extent3d { width: SIZE, height: SIZE, ..default() },
        TextureDimension::D2,
        &[245, 245, 220, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    for y in 0..SIZE {
        for x in 0..SIZE {
            let distance = Vec2::new(x as f32, y as f32).distance(CENTER);
            image.pixel_bytes_mut(UVec3::new(x, y, 0)).unwrap()[3] =
                (255. * (1. - distance / CENTER.x).max(0.)) as u8;
        }
    }
    let handle = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let sprite = app.world_mut().spawn(Sprite::from_image(handle.clone())).id();
    app.add_systems(FixedUpdate, draw);
    for painted in 1..=3 {
        app.world_mut().run_schedule(FixedUpdate);
        let sprite = app.world().get::<Sprite>(sprite).unwrap();
        assert_eq!(sprite.image, handle);
        let image = app.world().resource::<Assets<Image>>().get(&sprite.image).unwrap();
        let count = image.data.as_ref().unwrap().chunks_exact(4).filter(|p| p[1] == 0).count();
        assert_eq!(count, painted);
        assert_eq!(image.get_color_at(0, 0).unwrap().alpha(), 0.);
        assert_eq!(image.get_color_at(128, 128).unwrap(), Color::srgb(1., 0., 0.));
    }
}

#[test]
fn text2d() {
    #[derive(Component)]
    struct Moving;

    fn animate(time: Res<Time>, mut label: Single<&mut Transform, With<Moving>>) {
        let (sin, cos) = time.elapsed_secs().sin_cos();
        label.translation = Vec3::new(100. * sin - 400., 100. * cos, 0.);
    }

    let mut app = scene();
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_millis(100),
    ));
    app.add_systems(Update, animate);
    let camera = app.world_mut().spawn(Camera2d).id();
    let left = app
        .world_mut()
        .spawn((Text2d::new("translation"), Anchor::BOTTOM_LEFT, Moving))
        .id();
    let right = app
        .world_mut()
        .spawn((Text2d::new("translation"), Anchor::TOP_RIGHT))
        .id();
    app.update();
    let before = *app.world().get::<GlobalTransform>(left).unwrap();
    let view = *app.world().get::<GlobalTransform>(camera).unwrap();
    app.update();
    let world = app.world();
    let layout = world.get::<TextLayoutInfo>(left).unwrap();
    assert!(!layout.glyphs.is_empty());
    for (entity, sign) in [(left, 1.), (right, -1.)] {
        let bounds = world.get::<Aabb>(entity).unwrap();
        assert!(bounds.center.xy().abs_diff_eq(sign * layout.size / 2., 0.001));
    }
    assert_ne!(world.get::<GlobalTransform>(left).unwrap(), &before);
    assert_eq!(world.get::<GlobalTransform>(camera).unwrap(), &view);
}

#[test]
fn multi_window_text() {
    let mut app = scene();
    let other = app
        .world_mut()
        .spawn(Window {
            resolution: WindowResolution::new(800, 600).with_scale_factor_override(2.),
            ..default()
        })
        .id();
    let first = app.world_mut().spawn(Camera2d).id();
    let second = app
        .world_mut()
        .spawn((
            Camera2d,
            RenderTarget::Window(WindowRef::Entity(other)),
            RenderLayers::layer(1),
        ))
        .id();
    let primary_text = app.world_mut().spawn(Text2d::new("Primary window")).id();
    let other_text = app
        .world_mut()
        .spawn((Text2d::new("Second window"), RenderLayers::layer(1)))
        .id();
    let shared = app
        .world_mut()
        .spawn((Text2d::new("Shared"), RenderLayers::from_layers(&[0, 1])))
        .id();
    app.update();
    app.update();
    let world = app.world();
    for (camera, local, remote) in [
        (first, primary_text, other_text),
        (second, other_text, primary_text),
    ] {
        let visible = world.get::<VisibleEntities>(camera).unwrap().get(TypeId::of::<Sprite>());
        assert!(visible.contains(&local) && visible.contains(&shared));
        assert!(!visible.contains(&remote));
        assert!(!world.get::<TextLayoutInfo>(local).unwrap().glyphs.is_empty());
    }
    assert_eq!(world.get::<TextLayoutInfo>(shared).unwrap().scale_factor, 2.);
    let screen_position = |world: &World, camera, label| {
        world.get::<Camera>(camera).unwrap().world_to_viewport(
            world.get::<GlobalTransform>(camera).unwrap(),
            world.get::<GlobalTransform>(label).unwrap().translation(),
        ).unwrap()
    };
    let stationary = screen_position(world, first, primary_text);
    let moving = screen_position(world, second, other_text);
    app.world_mut().get_mut::<Window>(other).unwrap().resolution.set(600., 400.);
    app.world_mut().write_message(WindowResized {
        window: other,
        width: 600.,
        height: 400.,
    });
    app.update();
    assert_ne!(screen_position(app.world(), second, other_text), moving);
    assert_eq!(screen_position(app.world(), first, primary_text), stationary);
}

#[test]
fn dynamic_mip_generation() {
    // The example queues newly regenerated sources for the render phase only
    // while generation is enabled. Check scheduling, not the GPU downsampler.
    #[derive(Resource)]
    struct Source(Handle<Image>, bool);
    fn queue(mut jobs: ResMut<MipGenerationJobs>, source: Res<Source>) {
        jobs.clear();
        if source.1 {
            jobs.add(MipGenerationPhaseId(0), source.0.id());
        }
    }
    let mut app = scene();
    app.init_resource::<MipGenerationJobs>().add_systems(Update, queue);
    let mut previous = None;
    for (width, height, expected) in [(256u32, 128u32, 9), (11, 65, 7), (1, 1, 1)] {
        let mut image = Image::new_uninit(
            Extent3d { width, height, depth_or_array_layers: 1 },
            TextureDimension::D2,
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::all(),
        );
        let descriptor = &mut image.texture_descriptor;
        descriptor.mip_level_count = descriptor.size.max_mips(descriptor.dimension);
        descriptor.usage |= TextureUsages::STORAGE_BINDING;
        assert_eq!(descriptor.mip_level_count, expected);
        assert!(descriptor.usage.contains(TextureUsages::TEXTURE_BINDING));
        let handle = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        assert_ne!(Some(handle.id()), previous);
        app.insert_resource(Source(handle.clone(), true));
        app.update();
        let jobs = app.world().resource::<MipGenerationJobs>();
        assert_eq!(jobs[&MipGenerationPhaseId(0)].as_slice(), &[handle.id()]);
        app.world_mut().resource_mut::<Source>().1 = false;
        app.update();
        assert!(app.world().resource::<MipGenerationJobs>().is_empty());
        previous = Some(handle.id());
    }
}

#[test]
fn pixel_grid_snap() {
    // The headless SpritePlugin provides bounds but no renderer-specific
    // visibility bucket. Register one so we can inspect each camera separately.
    #[derive(Component)]
    #[component(on_add = bevy::camera::visibility::add_visibility_class::<Sprite>)]
    struct TrackSprite;
    const RESOLUTION: Vec2 = Vec2::new(160., 90.);
    #[derive(Component)]
    struct Outer;

    fn fit_canvas(
        mut resizes: MessageReader<WindowResized>,
        mut projection: Single<&mut Projection, With<Outer>>,
    ) {
        let Projection::Orthographic(ortho) = &mut **projection else {
            panic!()
        };
        for resize in resizes.read() {
            let ratio = Vec2::new(resize.width, resize.height) / RESOLUTION;
            ortho.scale = 1. / ratio.min_element().floor();
        }
    }

    let mut app = scene();
    app.add_systems(Update, fit_canvas);
    let window = app.world_mut().query_filtered::<Entity, With<PrimaryWindow>>()
        .single(app.world()).unwrap();
    let mut canvas = Image::new_target_texture(160, 90, TextureFormat::Rgba8UnormSrgb, None);
    canvas.sampler = ImageSampler::nearest();
    let handle = app.world_mut().resource_mut::<Assets<Image>>().add(canvas);
    let inner = app.world_mut().spawn((
        Camera2d,
        Camera { order: -1, ..default() },
        RenderTarget::from(handle.clone()),
        Msaa::Off,
    )).id();
    let sprite = app.world_mut().spawn((Sprite::from_color(Color::WHITE, Vec2::splat(4.)), TrackSprite)).id();
    let canvas = app.world_mut().spawn((Sprite::from_image(handle), RenderLayers::layer(1), TrackSprite)).id();
    let outer = app.world_mut().spawn((Camera2d, Msaa::Off, Outer, RenderLayers::layer(1))).id();
    // Settle the render-target asset and sprite bounds before the first resize.
    app.update();
    for (size, scale) in [(Vec2::new(500., 350.), 3.), (Vec2::new(840., 382.), 4.)] {
        app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(size.x, size.y);
        app.world_mut().write_message(WindowResized { window, width: size.x, height: size.y });
        app.world_mut().get_mut::<Transform>(sprite).unwrap().translation.x += 1.;
        app.update();
        let world = app.world();
        let camera = world.get::<Camera>(inner).unwrap();
        assert_eq!(camera.logical_viewport_size(), Some(RESOLUTION));
        let transform = world.get::<GlobalTransform>(sprite).unwrap();
        let pixel = camera.world_to_viewport(world.get::<GlobalTransform>(inner).unwrap(), transform.translation()).unwrap();
        assert_eq!(pixel.xy(), pixel.xy().round());
        let screen = world.get::<Camera>(outer).unwrap();
        let view = world.get::<GlobalTransform>(outer).unwrap();
        let project = |p| screen.world_to_viewport(view, p).unwrap().xy();
        assert!((project(Vec3::X) - project(Vec3::ZERO)).abs_diff_eq(Vec2::X * scale, 0.001));
        let visible = world.get::<VisibleEntities>(outer).unwrap().get(TypeId::of::<Sprite>());
        assert!(visible.contains(&canvas) && !visible.contains(&sprite), "{visible:?}");
        let source = world.get::<VisibleEntities>(inner).unwrap().get(TypeId::of::<Sprite>());
        assert!(source.contains(&sprite) && !source.contains(&canvas), "{source:?}");
    }
}
