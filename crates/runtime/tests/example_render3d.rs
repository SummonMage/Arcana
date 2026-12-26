//! Headless 3D examples: run Bevy's camera, visibility, picking and transform
//! systems and inspect mesh data and material uniforms, not framebuffer pixels.

use bevy::{
    asset::RenderAssetUsages,
    camera::{
        CameraPlugin, CameraUpdateSystems, RenderTarget, SubCameraView, Viewport,
        visibility::{RenderLayers, VisibilityRange, VisibleEntities},
    },
    ecs::system::RunSystemOnce,
    light::Skybox,
    mesh::{Indices, MeshPlugin, PrimitiveTopology, VertexAttributeValues},
    pbr::{StandardMaterialFlags, StandardMaterialKey, StandardMaterialUniform},
    picking::mesh_picking::ray_cast::{RayCastVisibility, RayMeshHit},
    prelude::*,
    render::{
        camera::camera_system,
        render_resource::{AsBindGroupShaderType, Extent3d, TextureDimension, TextureFormat},
        texture::ManualTextureViews,
    },
    time::TimeUpdateStrategy,
    window::{WindowPlugin, WindowResized, WindowResolution},
};
use std::{any::TypeId, f32::consts::FRAC_PI_2, time::Duration};

fn scene() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        WindowPlugin {
            primary_window: Some(Window {
                resolution: WindowResolution::new(800, 600),
                ..default()
            }),
            ..default()
        },
        TransformPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
    ))
    .init_asset::<StandardMaterial>()
    .init_resource::<ManualTextureViews>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
    .add_systems(PostUpdate, camera_system.in_set(CameraUpdateSystems));
    app
}

fn surface(app: &mut App, mesh: impl Into<Mesh>, material: StandardMaterial) -> Entity {
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    let material = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(material);
    app.world_mut().spawn((Mesh3d(mesh), MeshMaterial3d(material))).id()
}

fn material(app: &App, entity: Entity) -> &StandardMaterial {
    let handle = app.world().get::<MeshMaterial3d<StandardMaterial>>(entity).unwrap();
    app.world().resource::<Assets<StandardMaterial>>().get(&handle.0).unwrap()
}

fn uniform(material: &StandardMaterial) -> StandardMaterialUniform {
    material.as_bind_group_shader_type(&default())
}

fn project(app: &App, entity: Entity, point: Vec3) -> Vec2 {
    let camera = app.world().get::<Camera>(entity).unwrap();
    let transform = app.world().get::<GlobalTransform>(entity).unwrap();
    camera.world_to_viewport(transform, point).unwrap().xy()
}

fn ray(app: &App, entity: Entity, cursor: Vec2) -> Ray3d {
    let camera = app.world().get::<Camera>(entity).unwrap();
    let transform = app.world().get::<GlobalTransform>(entity).unwrap();
    camera.viewport_to_world(transform, cursor).unwrap()
}

fn visible(app: &App, camera: Entity) -> &[Entity] {
    app.world().get::<VisibleEntities>(camera).unwrap().get(TypeId::of::<Mesh3d>())
}

#[test]
fn _3d_viewport_to_world() {
    let mut app = scene();
    let camera = app.world_mut().spawn((
        Camera3d::default(),
        Transform::from_xyz(0., 5., 5.).looking_at(Vec3::ZERO, Vec3::Y),
    )).id();
    let ground = surface(&mut app, Plane3d::default().mesh().size(20., 20.), default());
    app.update();

    let hit = |app: &App, cursor| {
        let plane = app.world().get::<GlobalTransform>(ground).unwrap();
        ray(app, camera, cursor).plane_intersection_point(
            plane.translation(), InfinitePlane3d::new(plane.up()),
        )
    };
    assert!(hit(&app, Vec2::new(400., 300.)).unwrap().length() < 0.001);
    let cursor = Vec2::new(550., 400.);
    let before = hit(&app, cursor).unwrap();
    assert!(before.x > 0. && before.z > 0. && before.y.abs() < 0.001);
    app.world_mut().get_mut::<Transform>(camera).unwrap().translation.x += 2.;
    app.update();
    let after = hit(&app, cursor).unwrap();
    assert!(after.abs_diff_eq(before + Vec3::X * 2., 0.001));
    assert!(project(&app, camera, after).abs_diff_eq(cursor, 0.001));
    app.world_mut().get_mut::<Transform>(camera).unwrap().rotation = Quat::IDENTITY;
    app.update();
    assert!(hit(&app, Vec2::new(400., 200.)).is_none());
}

#[test]
fn camera_sub_view() {
    let mut app = scene();
    let camera = app.world_mut().spawn(Camera3d::default()).id();
    app.update();
    let pixel = Vec2::new(350., 180.);
    let point = ray(&app, camera, pixel).get_point(4.);
    for offset in [Vec2::new(100., 50.), Vec2::new(250., 125.)] {
        app.world_mut().get_mut::<Camera>(camera).unwrap().sub_camera_view = Some(SubCameraView {
            full_size: UVec2::new(800, 600),
            size: UVec2::new(400, 300),
            offset,
        });
        app.update();
        let enlarged = (pixel - offset) * 2.;
        assert!(project(&app, camera, point).abs_diff_eq(enlarged, 0.001));
        assert!(ray(&app, camera, enlarged).get_point(4.).abs_diff_eq(point, 0.001));
    }
}

#[test]
fn orthographic() {
    let mut app = scene();
    let camera = app.world_mut().spawn((
        Camera3d::default(),
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::FixedVertical { viewport_height: 6. },
            ..OrthographicProjection::default_3d()
        }),
    )).id();
    app.update();
    for z in [-2., -40.] {
        for y in [-0.5, 0.5] {
            let left = project(&app, camera, Vec3::new(-0.5, y, z));
            let right = project(&app, camera, Vec3::new(0.5, y, z));
            assert!((right - left).abs_diff_eq(Vec2::new(100., 0.), 0.001));
        }
    }
    let a = ray(&app, camera, Vec2::new(100., 300.));
    let b = ray(&app, camera, Vec2::new(700., 300.));
    assert_eq!(a.direction, b.direction);
    assert!((b.origin - a.origin).abs_diff_eq(Vec3::X * 6., 0.001));
}

#[test]
fn split_screen() {
    #[derive(Component)]
    struct Quadrant(UVec2);
    fn resize(
        mut events: MessageReader<WindowResized>,
        windows: Query<&Window>,
        mut cameras: Query<(&Quadrant, &mut Camera)>,
    ) {
        for event in events.read() {
            let size = windows.get(event.window).unwrap().physical_size() / 2;
            for (quadrant, mut camera) in &mut cameras {
                camera.viewport = Some(Viewport {
                    physical_position: quadrant.0 * size,
                    physical_size: size,
                    ..default()
                });
            }
        }
    }
    let mut app = scene();
    app.add_systems(Update, resize);
    let window = app.world_mut().query::<EntityRef>().iter(app.world())
        .find(|e| e.contains::<Window>()).unwrap().id();
    let cube = surface(&mut app, Cuboid::default(), default());
    let cameras = [Vec3::Z, Vec3::X, Vec3::NEG_Z, Vec3::NEG_X].map(|axis| {
        let quadrant = UVec2::new(u32::from(axis.x != 0.), u32::from(axis.min_element() < 0.));
        app.world_mut().spawn((
            Camera3d::default(),
            Transform::from_translation(axis * 4.).looking_at(Vec3::ZERO, Vec3::Y),
            Quadrant(quadrant),
        )).id()
    });
    for (width, height) in [(800., 600.), (1200., 500.)] {
        app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(width, height);
        app.world_mut().write_message(WindowResized { window, width, height });
        app.update();
        for (index, camera) in cameras.into_iter().enumerate() {
            let center = Vec2::new(width, height)
                * Vec2::new((index % 2) as f32 + 0.5, (index / 2) as f32 + 0.5) * 0.5;
            assert!(project(&app, camera, Vec3::ZERO).abs_diff_eq(center, 0.001));
            assert!(visible(&app, camera).contains(&cube));
            let line = ray(&app, camera, center);
            assert!(line.origin.cross(*line.direction).length() < 0.001);
        }
    }
}

#[test]
fn parenting() {
    let mut app = scene();
    let parent = surface(&mut app, Cuboid::from_length(2.), default());
    let child = surface(&mut app, Cuboid::from_length(2.), default());
    app.world_mut().entity_mut(parent).insert(Transform::from_xyz(0., 0., 1.)).add_child(child);
    let offset = Transform::from_xyz(0., 0., 3.);
    app.world_mut().entity_mut(child).insert(offset);
    for expected in [Vec3::Z * 4., Vec3::new(0., -3., 1.), Vec3::NEG_Z * 2.] {
        app.update();
        assert_eq!(*app.world().get::<Transform>(child).unwrap(), offset);
        let global = app.world().get::<GlobalTransform>(child).unwrap();
        assert!(global.translation().abs_diff_eq(expected, 0.001));
        app.world_mut().get_mut::<Transform>(parent).unwrap().rotate_x(FRAC_PI_2);
    }
}

#[test]
fn visibility_range() {
    let mut app = scene();
    let camera = app.world_mut().spawn(Camera3d::default()).id();
    let cube = surface(&mut app, Cuboid::default(), default());
    app.world_mut().entity_mut(cube).insert(VisibilityRange::abrupt(3., 8.));
    for (distance, expected) in [(9., false), (7., true), (2., false), (4., true)] {
        app.world_mut().get_mut::<Transform>(camera).unwrap().translation.z = distance;
        app.update();
        assert_eq!(visible(&app, camera).contains(&cube), expected, "distance {distance}");
    }
}

#[test]
fn render_to_texture() {
    let mut app = scene();
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(Image::new_target_texture(
        512, 512, TextureFormat::Rgba8Unorm, Some(TextureFormat::Rgba8UnormSrgb),
    ));
    let first = app.world_mut().spawn((
        Camera3d::default(),
        Camera { order: -1, ..default() },
        RenderTarget::Image(target.clone().into()),
        RenderLayers::layer(1),
        Transform::from_xyz(0., 0., 5.),
    )).id();
    let main = app.world_mut().spawn((Camera3d::default(), Transform::from_xyz(0., 0., 5.))).id();
    let source = surface(&mut app, Cuboid::default(), default());
    app.world_mut().entity_mut(source).insert(RenderLayers::layer(1));
    let screen = surface(&mut app, Cuboid::default(), StandardMaterial {
        base_color_texture: Some(target.clone()),
        ..default()
    });
    for x in [0., 12., 1.] {
        app.world_mut().get_mut::<Transform>(source).unwrap().translation.x = x;
        app.update();
        assert_eq!(app.world().get::<Camera>(first).unwrap().physical_target_size(), Some(UVec2::splat(512)));
        assert_eq!(visible(&app, first).contains(&source), x < 12.);
        assert!(!visible(&app, first).contains(&screen));
        assert_eq!(visible(&app, main), &[screen]);
        assert_eq!(material(&app, screen).base_color_texture.as_ref(), Some(&target));
    }
}

fn cast(app: &mut App, ray: Ray3d) -> (Entity, RayMeshHit) {
    app.world_mut().run_system_once(move |mut cast: MeshRayCast| {
        let settings = MeshRayCastSettings::default().with_visibility(RayCastVisibility::Any);
        cast.cast_ray(ray, &settings).first().cloned().unwrap()
    }).unwrap()
}

#[test]
fn mesh_ray_cast() {
    let mut app = scene();
    let floor = surface(&mut app, Plane3d::default().mesh().size(8., 8.), default());
    let block = surface(&mut app, Cuboid::default(), default());
    app.world_mut().entity_mut(block).insert(Transform::from_xyz(2., 2., 0.));
    app.update();
    let incident = Ray3d::new(Vec3::new(-2., 2., 0.), Dir3::new(Vec3::new(1., -1., 0.)).unwrap());
    let (entity, hit) = cast(&mut app, incident);
    assert_eq!(entity, floor);
    assert!(hit.point.length() < 0.001);
    assert!(hit.normal.abs_diff_eq(Vec3::Y, 0.001));
    let reflected = Dir3::new(incident.direction.reflect(hit.normal)).unwrap();
    let (entity, bounce) = cast(&mut app, Ray3d::new(hit.point + reflected * 0.001, reflected));
    assert_eq!(entity, block);
    assert!(bounce.point.abs_diff_eq(Vec3::new(1.5, 1.5, 0.), 0.001));
    assert!(bounce.triangle.is_some());
}

fn atlas(app: &mut App) -> StandardMaterial {
    let mut image = Image::new_fill(
        Extent3d { width: 1, height: 2, ..default() },
        TextureDimension::D2,
        &[255, 0, 0, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.set_color_at(0, 1, Color::srgb(0., 0., 1.)).unwrap();
    StandardMaterial {
        base_color_texture: Some(app.world_mut().resource_mut::<Assets<Image>>().add(image)),
        ..default()
    }
}

fn sample(app: &App, entity: Entity, hit: &RayMeshHit) -> Color {
    let texture = material(app, entity).base_color_texture.as_ref().unwrap();
    let image = app.world().resource::<Assets<Image>>().get(texture).unwrap();
    let pixel = (hit.uv.unwrap() * image.size().as_vec2()).as_uvec2();
    image.get_color_at(pixel.x, pixel.y).unwrap()
}

#[test]
fn generate_custom_mesh() {
    // Duplicate face vertices so each side has its own normal and UV island.
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for n in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
        let u = if n.y.abs() == 1. { Vec3::X } else { Vec3::Y.cross(n) };
        let v = n.cross(u);
        let start = positions.len() as u16;
        for corner in [-u - v, u - v, u + v, -u + v] {
            positions.push(((n + corner) * 0.5).to_array());
            normals.push(n.to_array());
        }
        uvs.extend([[0., 0.375], [1., 0.375], [1., 0.125], [0., 0.125]]);
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| start + i));
    }
    let cube = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U16(indices));
    fn toggle(
        mut keys: ResMut<ButtonInput<KeyCode>>,
        handle: Single<&Mesh3d>,
        mut meshes: ResMut<Assets<Mesh>>,
    ) {
        if keys.clear_just_pressed(KeyCode::Space) {
            let mut mesh = meshes.get_mut(&handle.0).unwrap();
            let VertexAttributeValues::Float32x2(uvs) = mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0).unwrap()
            else { panic!("expected two-dimensional UVs") };
            for uv in uvs {
                uv[1] += if uv[1] < 0.5 { 0.5 } else { -0.5 };
            }
        }
    }
    let mut app = scene();
    app.init_resource::<ButtonInput<KeyCode>>().add_systems(Update, toggle);
    let material = atlas(&mut app);
    let entity = surface(&mut app, cube, material);
    for (press, blue) in [(false, false), (true, true), (false, true), (true, false)] {
        if press {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.release(KeyCode::Space);
            keys.press(KeyCode::Space);
        }
        app.update();
        for axis in [Dir3::X, Dir3::NEG_X, Dir3::Y, Dir3::NEG_Y, Dir3::Z, Dir3::NEG_Z] {
            let (object, hit) = cast(&mut app, Ray3d::new(axis * 2., -axis));
            assert_eq!(object, entity);
            assert!(hit.point.abs_diff_eq(axis * 0.5, 0.001));
            assert_eq!(hit.normal, *axis);
            assert_eq!(sample(&app, entity, &hit), if blue { Color::srgb(0., 0., 1.) } else { Color::srgb(1., 0., 0.) });
        }
    }
}

#[test]
fn texture() {
    let mut app = scene();
    let camera = app.world_mut().spawn(Camera3d::default()).id();
    let texture = atlas(&mut app);
    let entity = surface(&mut app, Rectangle::new(2., 2.), texture);
    let flags = StandardMaterialFlags::from_bits_retain(uniform(material(&app, entity)).flags);
    assert!(flags.contains(StandardMaterialFlags::BASE_COLOR_TEXTURE));
    assert!(!flags.contains(StandardMaterialFlags::UNLIT));
    for x in [-2., 0., 2.] {
        *app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::from_xyz(x, 0., 3.).looking_at(Vec3::ZERO, Vec3::Y);
        app.update();
        for (y, color) in [(0.5, Color::srgb(1., 0., 0.)), (-0.5, Color::srgb(0., 0., 1.))] {
            let point = Vec3::new(0.25, y, 0.);
            let line = ray(&app, camera, project(&app, camera, point));
            let (object, hit) = cast(&mut app, line);
            assert_eq!(object, entity);
            assert!(hit.point.abs_diff_eq(point, 0.001));
            assert_eq!(sample(&app, entity, &hit), color);
        }
    }
}

#[test]
fn vertex_colors() {
    let mut app = scene();
    let triangle = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]])
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![
            [1., 0., 0., 1.], [0., 1., 0., 1.], [0., 0., 1., 1.],
        ]);
    let entity = surface(&mut app, triangle, default());
    app.update();
    for x in [0.125, 0.25, 0.5] {
        let (_, hit) = cast(&mut app, Ray3d::new(Vec3::new(x, 0.25, 1.), Dir3::NEG_Z));
        let handle = app.world().get::<Mesh3d>(entity).unwrap();
        let mesh = app.world().resource::<Assets<Mesh>>().get(&handle.0).unwrap();
        let VertexAttributeValues::Float32x4(colors) = mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap()
        else { panic!("expected RGBA vertex colors") };
        let interpolated: Vec4 = colors.iter().zip(hit.barycentric_coords.to_array())
            .map(|(&color, weight)| Vec4::from(color) * weight).sum();
        assert!(interpolated.abs_diff_eq(Vec4::new(0.75 - x, x, 0.25, 1.), 0.001));
    }
}

#[test]
fn animated_material() {
    fn animate(time: Res<Time>, mut materials: ResMut<Assets<StandardMaterial>>, handles: Query<&MeshMaterial3d<StandardMaterial>>) {
        for handle in &handles {
            let mut material = materials.get_mut(&handle.0).unwrap();
            if let Color::Hsla(color) = &mut material.base_color {
                *color = color.rotate_hue(time.delta_secs() * 100.);
            }
        }
    }
    let mut app = scene();
    app.add_systems(Update, animate);
    let entity = surface(&mut app, Cuboid::default(), StandardMaterial {
        base_color: Color::hsl(350., 1., 0.5),
        ..default()
    });
    let control = surface(&mut app, Cuboid::default(), default());
    for hue in [350., 0., 10.] {
        app.update();
        let expected = Color::hsl(hue, 1., 0.5).to_linear().to_vec4();
        assert!(uniform(material(&app, entity)).base_color.abs_diff_eq(expected, 0.001));
        assert_eq!(uniform(material(&app, control)).base_color, Vec4::ONE);
        assert_eq!(app.world().get::<GlobalTransform>(entity).unwrap(), &GlobalTransform::IDENTITY);
    }
}

#[test]
fn anisotropy() {
    let mut brushed = StandardMaterial::default();
    assert!(!StandardMaterialKey::from(&brushed).contains(StandardMaterialKey::ANISOTROPY));
    brushed.anisotropy_strength = 0.8;
    let key = StandardMaterialKey::from(&brushed);
    assert!(key.contains(StandardMaterialKey::ANISOTROPY));
    for (angle, axis) in [(0., Vec2::X), (FRAC_PI_2, Vec2::Y), (-FRAC_PI_2, Vec2::NEG_Y)] {
        brushed.anisotropy_rotation = angle;
        let gpu = uniform(&brushed);
        assert_eq!(gpu.anisotropy_strength, 0.8);
        assert!(gpu.anisotropy_rotation.abs_diff_eq(axis, 0.001));
        assert!(StandardMaterialKey::from(&brushed) == key);
    }
}

#[test]
fn rotate_environment_map() {
    fn rotate(time: Res<Time>, mut views: Query<(&mut Skybox, &mut EnvironmentMapLight)>) {
        for (mut sky, mut light) in &mut views {
            sky.rotation = Quat::from_rotation_y(0.2 * time.elapsed_secs());
            light.rotation = sky.rotation;
        }
    }
    let mut app = scene();
    app.add_systems(Update, rotate);
    let camera = app.world_mut().spawn((Camera3d::default(), Skybox::default(), EnvironmentMapLight::default())).id();
    for angle in [0_f32, 0.02, 0.04] {
        app.update();
        let sky = app.world().get::<Skybox>(camera).unwrap();
        let environment = app.world().get::<EnvironmentMapLight>(camera).unwrap();
        let sample_direction = sky.rotation.inverse() * Vec3::Z;
        assert!(sample_direction.abs_diff_eq(Vec3::new(-angle.sin(), 0., angle.cos()), 0.0001));
        assert!((environment.rotation * sample_direction).abs_diff_eq(Vec3::Z, 0.0001));
    }
}
