//! Self-contained lighting examples. The lab's UI owns the render target and
//! cameras, so closing it never needs to undo changes to a Studio camera.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    asset::RenderAssetUsages,
    camera::{CameraOutputMode, RenderTarget, Viewport, visibility::RenderLayers},
    light::{AmbientLight, GeneratedEnvironmentMapLight, IrradianceVolume, LightProbe, Skybox},
    pbr::Lightmap,
    prelude::*,
    render::render_resource::{
        Extent3d, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor,
        TextureViewDimension,
    },
    ui::{FocusPolicy, RelativeCursorPosition},
};

mod lights;

const STAGE: RenderLayers = RenderLayers::layer(35);
const FEED: RenderLayers = RenderLayers::layer(36);

#[derive(Component, Clone, Copy, PartialEq)]
enum Demo {
    Lights,
    Baked,
    Mixed,
    Volume,
    Sky,
    Probes,
    Split,
    Texture,
}

#[derive(Component)]
struct Screen;

#[derive(Component)]
struct Orbit(bool);

#[derive(Component)]
struct VolumeDemo {
    screen: Entity,
    probe: Entity,
    volume: IrradianceVolume,
    model: Entity,
    sphere: Entity,
    fox: Entity,
    voxels: Entity,
}

#[derive(Clone, Copy, PartialEq)]
enum ReflectionMode {
    Local,
    Generated,
    Baked,
}

#[derive(Component)]
struct ReflectionDemo {
    mode: ReflectionMode,
    probes: [(Entity, EnvironmentMapLight); 2],
    world: EnvironmentMapLight,
    material: Handle<StandardMaterial>,
}

#[derive(Component)]
struct Quadrant(u32);

#[derive(Component)]
enum Motion {
    Spin,
    Sweep,
    Lamp,
    Sun,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (setup, resize, animate, orbit, volume_input, reflection_input, lights::update).chain(),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "lighting" => Demo::Lights,
        "lightmaps" => Demo::Baked,
        "mixed_lighting" => Demo::Mixed,
        "irradiance_volumes" => Demo::Volume,
        "skybox" => Demo::Sky,
        "reflection_probes" => Demo::Probes,
        "split_screen" => Demo::Split,
        "render_to_texture" => Demo::Texture,
        _ => return false,
    };
    commands.entity(root).insert(demo);
    true
}

fn target(size: UVec2) -> Image {
    Image::new_target_texture(
        size.x,
        size.y,
        TextureFormat::Rgba8Unorm,
        Some(TextureFormat::Rgba8UnormSrgb),
    )
}

fn quadrant(size: UVec2, index: u32) -> Viewport {
    let tile = UVec2::new(index % 2, index / 2);
    let min = size * tile / 2;
    Viewport {
        physical_position: min,
        physical_size: size * (tile + UVec2::ONE) / 2 - min,
        ..default()
    }
}

fn resize(
    screens: Query<(&ComputedNode, &ImageNode), (With<Screen>, Changed<ComputedNode>)>,
    mut views: Query<(&Quadrant, &RenderTarget, &mut Camera)>,
    images: Option<ResMut<Assets<Image>>>,
) {
    let Some(mut images) = images else { return };
    for (node, screen) in &screens {
        let size = node.size().as_uvec2();
        if size.min_element() < 2 {
            continue;
        }
        let Some(mut image) = images.get_mut(&screen.image) else {
            continue;
        };
        if image.size() != size {
            image.resize(Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            });
            for (tile, target, mut camera) in &mut views {
                if matches!(target, RenderTarget::Image(t) if t.handle == screen.image) {
                    camera.viewport = Some(quadrant(size, tile.0));
                }
            }
        }
    }
}

fn setup(
    roots: Query<(Entity, &Demo), Added<Demo>>,
    mut commands: Commands,
    server: Option<Res<AssetServer>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials)
    else {
        return;
    };
    for (root, &demo) in &roots {
        let size = UVec2::new(960, 540);
        let screen = images.add(target(size));
        let screen_node = commands.spawn((
            Screen,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ImageNode::new(screen.clone()),
            Pickable::IGNORE,
            FocusPolicy::Pass,
            ChildOf(root),
        )).id();
        let split = demo == Demo::Split;
        let eyes = [
            Vec3::new(0., 2.6, 6.),
            Vec3::new(5., 2., 3.),
            Vec3::new(-5., 1., -3.),
            Vec3::new(0., 6., -0.1),
        ];
        let main_view = commands.spawn_empty().id();
        for i in 0..if split { 4 } else { 1 } {
            let mut view = if i == 0 {
                commands.entity(main_view)
            } else {
                commands.spawn_empty()
            };
            view.insert((
                Camera3d::default(),
                Camera {
                    order: -10 + i as isize,
                    viewport: split.then(|| quadrant(size, i)),
                    clear_color: ClearColorConfig::Custom(Color::srgb(0.055, 0.08, 0.15)),
                    // Clear each view, but preserve earlier quadrants on the shared output.
                    output_mode: if i == 0 {
                        default()
                    } else {
                        CameraOutputMode::Write {
                            blend_state: None,
                            clear_color: ClearColorConfig::None,
                        }
                    },
                    ..default()
                },
                RenderTarget::Image(screen.clone().into()),
                Transform::from_translation(eyes[i as usize]).looking_at(Vec3::ZERO, Vec3::Y),
                Skybox::default(),
                STAGE,
                ChildOf(root),
            ));
            if split {
                view.insert(Quadrant(i));
            }
            if demo == Demo::Sky {
                let sky = environment(&mut images, true);
                view.insert((
                    Skybox {
                        image: Some(sky.specular_map.clone()),
                        brightness: sky.intensity,
                        ..default()
                    },
                    sky,
                    Transform::from_xyz(0., 0.4, 4.).looking_at(Vec3::ZERO, Vec3::Y),
                ));
            }
        }

        let sphere = meshes.add(Sphere::new(0.86));
        let white = materials.add(StandardMaterial {
            metallic: if matches!(demo, Demo::Probes | Demo::Sky) {
                1.
            } else {
                0.
            },
            perceptual_roughness: if demo == Demo::Probes { 0.2 } else { 0.21 },
            ..default()
        });
        let object = |x| {
            (
                Mesh3d(sphere.clone()),
                MeshMaterial3d(white.clone()),
                Transform::from_xyz(x, 0., 0.),
                STAGE,
                ChildOf(root),
            )
        };
        match demo {
            Demo::Lights => lights::setup(
                root, main_view, &mut commands, &mut meshes, &mut materials, &mut images,
                server.as_deref(),
            ),
            Demo::Sky => {
                commands.spawn(object(0.));
            }
            Demo::Probes => {
                commands.spawn((object(0.), Motion::Sweep));
                // Meet at x = 0 so the sphere crosses directly from warm to cool.
                let probes = [-1.5, 1.5].map(|x| {
                    let map = environment(&mut images, x < 0.);
                    let probe = commands.spawn((
                        LightProbe::default(),
                        map.clone(),
                        Transform::from_xyz(x, 0., 0.).with_scale(Vec3::new(3., 4., 4.)),
                        STAGE,
                        ChildOf(root),
                    )).id();
                    (probe, map)
                });
                let world = reflection_map(&mut images);
                commands.entity(main_view).insert((
                    Orbit(false),
                    world.clone(),
                    ReflectionDemo {
                        mode: ReflectionMode::Local,
                        probes,
                        world,
                        material: white,
                    },
                ));
            }
            Demo::Volume => {
                commands.entity(screen_node).insert(RelativeCursorPosition::default());
                let model = commands.spawn((
                    Transform::default(), Visibility::Inherited, Motion::Sweep, ChildOf(root),
                )).id();
                let sphere = commands.spawn((
                    Mesh3d(sphere), MeshMaterial3d(white), STAGE, ChildOf(model),
                )).id();
                let fox = commands.spawn((
                    Transform::from_xyz(0., -0.86, 0.),
                    Visibility::Hidden,
                    ChildOf(model),
                )).id();
                commands.queue(move |world: &mut World| {
                    super::foxes::Fox::new(world).attach(world, fox, STAGE);
                });
                let volume = IrradianceVolume {
                    voxels: images.add(irradiance()),
                    intensity: 1800.,
                    ..default()
                };
                let probe = commands.spawn((
                    LightProbe::default(),
                    volume.clone(),
                    Transform::from_scale(VOLUME_SIZE),
                    STAGE,
                    ChildOf(root),
                )).id();
                let voxels = voxel_grid(&mut commands, root, &mut meshes, &mut materials);
                commands.entity(main_view).insert((
                    Orbit(true),
                    AmbientLight { brightness: 0., ..default() },
                    VolumeDemo { screen: screen_node, probe, volume, model, sphere, fox, voxels },
                ));
            }
            Demo::Baked | Demo::Mixed => {
                let mut floor = Plane3d::default().mesh().size(8., 6.).build();
                let uv = floor.attribute(Mesh::ATTRIBUTE_UV_0).unwrap().clone();
                floor.insert_attribute(Mesh::ATTRIBUTE_UV_1, uv);
                commands.spawn((
                    Mesh3d(meshes.add(floor)),
                    MeshMaterial3d(materials.add(StandardMaterial {
                        lightmap_exposure: 1350.,
                        ..default()
                    })),
                    Lightmap {
                        image: images.add(baked_floor()),
                        ..default()
                    },
                    Transform::from_xyz(0., -0.86, 0.),
                    STAGE,
                    ChildOf(root),
                ));
                commands.spawn(object(0.));
                let mut lamp = commands.spawn((
                    PointLight {
                        intensity: 180_000.,
                        affects_lightmapped_mesh_diffuse: demo == Demo::Mixed,
                        shadow_maps_enabled: demo == Demo::Mixed,
                        ..default()
                    },
                    Transform::from_xyz(-2., 2., 1.),
                    STAGE,
                    ChildOf(root),
                ));
                if demo == Demo::Mixed {
                    lamp.insert(Motion::Lamp);
                }
            }
            Demo::Split | Demo::Texture => {
                let layer = if split { STAGE } else { FEED };
                commands.spawn((
                    Mesh3d(meshes.add(Cuboid::new(1.55, 1.55, 1.55))),
                    MeshMaterial3d(materials.add(Color::srgb(1., 0.32, 0.08))),
                    Motion::Spin,
                    layer.clone(),
                    ChildOf(root),
                ));
                commands.spawn((
                    PointLight {
                        intensity: 400_000.,
                        ..default()
                    },
                    Transform::from_xyz(-2., 4., 3.),
                    layer,
                    ChildOf(root),
                ));
                if split {
                    commands.spawn(object(-1.8));
                } else {
                    let feed = images.add(target(UVec2::splat(512)));
                    commands.spawn((
                        Camera3d::default(),
                        Camera {
                            order: -11,
                            clear_color: ClearColorConfig::Custom(Color::srgb(0.04, 0.29, 0.39)),
                            ..default()
                        },
                        Skybox::default(),
                        RenderTarget::Image(feed.clone().into()),
                        Transform::from_xyz(0., 1.5, 4.).looking_at(Vec3::ZERO, Vec3::Y),
                        FEED,
                        ChildOf(root),
                    ));
                    commands.spawn((
                        Mesh3d(meshes.add(Cuboid::new(3.3, 3.3, 0.45))),
                        MeshMaterial3d(materials.add(StandardMaterial {
                            base_color_texture: Some(feed),
                            unlit: true,
                            ..default()
                        })),
                        Transform::from_rotation(Quat::from_rotation_y(-0.32)),
                        STAGE,
                        ChildOf(root),
                    ));
                }
            }
        }
    }
}

fn environment(images: &mut Assets<Image>, warm: bool) -> EnvironmentMapLight {
    let horizon = if warm {
        LinearRgba::rgb(1., 0.24, 0.035)
    } else {
        LinearRgba::rgb(0.02, 0.7, 1.)
    };
    EnvironmentMapLight::hemispherical_gradient(
        images,
        LinearRgba::rgb(0.025, 0.08, 0.35),
        horizon,
        LinearRgba::rgb(0.025, 0.012, 0.055),
    )
    .with_intensity(1700.)
}

// The 1×1 gradient maps used by the local probes have no mip chain to filter.
// Give the generated mode a real power-of-two HDR source with bright windows.
fn reflection_map(images: &mut Assets<Image>) -> EnvironmentMapLight {
    const SIZE: u32 = 128;
    let mut source = Image::new_fill(
        Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 6 },
        TextureDimension::D2,
        &[0; 8],
        TextureFormat::Rgba16Float,
        RenderAssetUsages::default(),
    );
    source.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    source.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    for face in 0..6 {
        for y in 0..SIZE {
            for x in 0..SIZE {
                let light = match face {
                    2 => 0.7,
                    3 => 0.04,
                    _ if (32..96).contains(&x) && (30..64).contains(&y) => 3.,
                    _ => 0.14,
                };
                source.set_color_at_3d(x, y, face, Color::linear_rgb(light, light * 0.9, light * 0.7)).unwrap();
            }
        }
    }
    let mut map = environment(images, false);
    map.specular_map = images.add(source);
    map
}

const VOLUME_SIZE: Vec3 = Vec3::new(6., 4., 5.);

fn voxel_grid(
    commands: &mut Commands,
    root: Entity,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> Entity {
    let grid = commands.spawn((Transform::default(), Visibility::Hidden, ChildOf(root))).id();
    let point = meshes.add(Sphere::new(0.055));
    for x in 0..8 {
        let t = x as f32 / 7.;
        let material = materials.add(StandardMaterial {
            base_color: Color::linear_rgb(1. - t, (32. + 92. * t) / 255., t),
            unlit: true,
            ..default()
        });
        for y in 0..4 {
            for z in 0..4 {
                let position = (Vec3::new(x as f32, y as f32, z as f32) + 0.5)
                    / Vec3::new(8., 4., 4.) - 0.5;
                commands.spawn((
                    Mesh3d(point.clone()), MeshMaterial3d(material.clone()),
                    Transform::from_translation(position * VOLUME_SIZE),
                    STAGE, ChildOf(grid),
                ));
            }
        }
    }
    grid
}

fn orbit(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    time: Option<Res<Time>>,
    mut cameras: Query<(&mut Orbit, &mut Transform)>,
) {
    let toggle = !blocked.is_some_and(|b| b.0)
        && keys.is_some_and(|k| k.just_pressed(KeyCode::Enter));
    for (mut rotating, mut transform) in &mut cameras {
        if toggle {
            rotating.0 = !rotating.0;
        }
        if rotating.0 {
            if let Some(time) = &time {
                transform.rotate_around(Vec3::ZERO, Quat::from_rotation_y(0.2 * time.delta_secs()));
            }
        }
    }
}

fn reflection_input(
    mut commands: Commands,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut views: Query<(Entity, &mut ReflectionDemo)>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(mut materials) = materials else { return };
    let Some(keys) = keys.filter(|_| !blocked.is_some_and(|b| b.0)) else { return };
    let delta = if keys.pressed(KeyCode::ArrowUp) {
        0.01
    } else if keys.pressed(KeyCode::ArrowDown) {
        -0.01
    } else {
        0.
    };
    for (camera, mut demo) in &mut views {
        if delta != 0. {
            if let Some(mut material) = materials.get_mut(&demo.material) {
                material.perceptual_roughness = (material.perceptual_roughness + delta).clamp(0., 1.);
            }
        }
        if !keys.just_pressed(KeyCode::Space) {
            continue;
        }
        demo.mode = match demo.mode {
            ReflectionMode::Local => {
                for (probe, _) in &demo.probes {
                    commands.entity(*probe).remove::<EnvironmentMapLight>();
                }
                commands.entity(camera).remove::<EnvironmentMapLight>().insert(
                    GeneratedEnvironmentMapLight {
                        environment_map: demo.world.specular_map.clone(),
                        intensity: demo.world.intensity,
                        ..default()
                    }
                );
                ReflectionMode::Generated
            }
            ReflectionMode::Generated => {
                commands.entity(camera).remove::<GeneratedEnvironmentMapLight>().insert(demo.world.clone());
                ReflectionMode::Baked
            }
            ReflectionMode::Baked => {
                for (probe, map) in &demo.probes {
                    commands.entity(*probe).insert(map.clone());
                }
                ReflectionMode::Local
            }
        };
    }
}

fn volume_input(
    mut commands: Commands,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut views: Query<(&VolumeDemo, &Camera, &GlobalTransform, &mut AmbientLight)>,
    screens: Query<&RelativeCursorPosition, With<Screen>>,
    volumes: Query<&IrradianceVolume>,
    mut visibility: Query<&mut Visibility>,
    mut transforms: Query<&mut Transform>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let pressed = |key| keys.as_ref().is_some_and(|keys| keys.just_pressed(key));
    for (demo, camera, global, mut ambient) in &mut views {
        if pressed(KeyCode::Space) {
            if volumes.contains(demo.probe) {
                commands.entity(demo.probe).remove::<IrradianceVolume>();
                ambient.brightness = 0.06 * demo.volume.intensity;
            } else {
                commands.entity(demo.probe).insert(demo.volume.clone());
                ambient.brightness = 0.;
            }
        }
        if pressed(KeyCode::Tab) {
            for entity in [demo.sphere, demo.fox] {
                visibility.get_mut(entity).unwrap().toggle_inherited_hidden();
            }
        }
        if pressed(KeyCode::Backspace) {
            visibility.get_mut(demo.voxels).unwrap().toggle_inherited_hidden();
        }
        if !buttons.as_ref().is_some_and(|buttons| buttons.pressed(MouseButton::Left)) {
            continue;
        }
        let Ok(screen) = screens.get(demo.screen) else { continue };
        let Some(position) = screen.normalized.filter(|_| screen.cursor_over()) else { continue };
        let Some(size) = camera.logical_viewport_size() else { continue };
        let Ok(ray) = camera.viewport_to_world(global, (position + 0.5) * size) else { continue };
        let Some(distance) = ray.intersect_plane(Vec3::NEG_Y * 0.86, InfinitePlane3d::new(Vec3::Y)) else { continue };
        let point = ray.get_point(distance);
        transforms.get_mut(demo.model).unwrap().translation = Vec3::new(point.x, 0., point.z);
        commands.entity(demo.model).remove::<Motion>();
    }
}

// Bevy packs six ambient cube faces into a 1×2×3 grid of voxel blocks.
fn irradiance() -> Image {
    let mut pixels = Vec::new();
    for z in 0..12 {
        for y in 0..8 {
            let weight = if z / 4 == 1 && y < 4 { 1. } else { 0.55 };
            for x in 0..8 {
                let t = x as f32 / 7.;
                pixels.extend_from_slice(&[
                    (255. * weight * (1. - t)) as u8,
                    (weight * (32. + 92. * t)) as u8,
                    (255. * weight * t) as u8,
                    255,
                ]);
            }
        }
    }
    Image::new(
        Extent3d {
            width: 8,
            height: 8,
            depth_or_array_layers: 12,
        },
        TextureDimension::D3,
        pixels,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    )
}

// Bake two point sources and the sphere's contact shadow once, in floor UVs.
fn baked_floor() -> Image {
    let mut pixels = Vec::new();
    for y in 0..96 {
        for x in 0..128 {
            let p = (Vec2::new(x as f32, y as f32) + 0.5) / 16. - Vec2::new(4., 3.);
            let source = |x| (1. + p.distance_squared(Vec2::new(x, 0.))).powf(-1.5);
            let warm = source(-1.8);
            let cool = source(1.8);
            let shadow = 255. * (1. - (-p.length_squared() * 2.).exp());
            pixels.extend_from_slice(&[
                (shadow * warm) as u8,
                (shadow * (0.38 * warm + 0.55 * cool)) as u8,
                (shadow * cool) as u8,
                255,
            ]);
        }
    }
    Image::new(
        Extent3d {
            width: 128,
            height: 96,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    )
}

fn animate(time: Option<Res<Time>>, mut objects: Query<(&Motion, &mut Transform)>) {
    let Some(time) = time else { return };
    let t = time.elapsed_secs();
    for (motion, mut transform) in &mut objects {
        match motion {
            Motion::Spin => transform.rotation = Quat::from_euler(EulerRot::YXZ, t, t * 0.7, 0.),
            Motion::Sweep => transform.translation.x = 1.9 * t.sin(),
            Motion::Lamp => transform.translation.x = 2.6 * t.sin(),
            Motion::Sun => transform.rotate_y(time.delta_secs() * 0.5),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_scenes_are_owned_by_the_lab() {
        for id in [
            "lighting",
            "lightmaps",
            "mixed_lighting",
            "irradiance_volumes",
            "skybox",
            "reflection_probes",
            "split_screen",
            "render_to_texture",
        ] {
            let mut app = App::new();
            plugin(&mut app);
            let world = app.world_mut();
            world.init_resource::<Assets<Mesh>>();
            world.init_resource::<Assets<Image>>();
            world.init_resource::<Assets<StandardMaterial>>();
            world.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
            world.init_resource::<Assets<AnimationClip>>();
            world.init_resource::<Assets<AnimationGraph>>();
            let scene = world.spawn(Camera3d::default()).id();
            let root = world
                .spawn((Node::default(), Transform::default(), UiTargetCamera(scene)))
                .id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            app.update();
            let world = app.world_mut();
            assert_eq!(world.query::<&Screen>().iter(world).count(), 1, "{id}");
            match id {
                "lighting" => {
                    use bevy::{camera::Exposure, light::AmbientLight};
                    let view = world
                        .query_filtered::<Entity, (With<Camera3d>, With<AmbientLight>)>()
                        .single(world)
                        .unwrap();
                    assert_ne!(view, scene);
                    assert_eq!(world.query::<&PointLight>().iter(world).count(), 2);
                    let spot = world.query::<&SpotLight>().single(world).unwrap();
                    assert!(spot.shadow_maps_enabled);
                    let sun = world
                        .query_filtered::<Entity, With<DirectionalLight>>()
                        .single(world)
                        .unwrap();
                    let rotation = world.get::<Transform>(sun).unwrap().rotation;
                    let ev = world.get::<Exposure>(view).unwrap().ev100;
                    let mut moving =
                        world.query_filtered::<(Entity, &Transform), With<lights::Movable>>();
                    let positions: Vec<_> = moving
                        .iter(world)
                        .map(|(id, t)| (id, t.translation))
                        .collect();
                    assert_eq!(positions.len(), 3);

                    let mut keys = ButtonInput::default();
                    keys.press(KeyCode::Space);
                    keys.press(KeyCode::Digit2);
                    keys.press(KeyCode::ArrowUp);
                    world.insert_resource(keys);
                    let mut time = Time::<()>::default();
                    time.advance_by(std::time::Duration::from_millis(250));
                    world.insert_resource(time);
                    world.insert_resource(ControlsBlocked(true));
                    app.update();
                    let world = app.world_mut();
                    assert_eq!(world.get::<AmbientLight>(view).unwrap().brightness, 200.);
                    assert_eq!(world.get::<Exposure>(view).unwrap().ev100, ev);
                    world.insert_resource(ControlsBlocked(false));
                    app.update();
                    let world = app.world_mut();
                    assert_eq!(world.get::<AmbientLight>(view).unwrap().brightness, 0.);
                    assert!(world.get::<Exposure>(view).unwrap().ev100 > ev);
                    assert_ne!(world.get::<Transform>(sun).unwrap().rotation, rotation);
                    for (id, start) in positions {
                        assert_eq!(
                            world.get::<Transform>(id).unwrap().translation,
                            start + Vec3::Y * 0.5
                        );
                    }
                    let mut keys = ButtonInput::default();
                    keys.press(KeyCode::KeyR);
                    world.insert_resource(keys);
                    app.update();
                    assert_eq!(app.world().get::<Exposure>(view).unwrap().ev100, ev);
                }
                "lightmaps" | "mixed_lighting" => {
                    let floor = world
                        .query_filtered::<&Mesh3d, With<Lightmap>>()
                        .single(world)
                        .unwrap();
                    let mesh = world.resource::<Assets<Mesh>>().get(&floor.0).unwrap();
                    assert!(mesh.contains_attribute(Mesh::ATTRIBUTE_UV_1));
                    let lamp = world.query::<&PointLight>().single(world).unwrap();
                    assert_eq!(
                        lamp.affects_lightmapped_mesh_diffuse,
                        id == "mixed_lighting"
                    );
                }
                "irradiance_volumes" => {
                    let volume = world.query::<&IrradianceVolume>().single(world).unwrap();
                    let voxels = world
                        .resource::<Assets<Image>>()
                        .get(&volume.voxels)
                        .unwrap();
                    assert_eq!(voxels.texture_descriptor.dimension, TextureDimension::D3);
                }
                "skybox" => {
                    let sky = world.query::<&Skybox>().single(world).unwrap();
                    assert!(sky.image.is_some());
                }
                "reflection_probes" => {
                    assert_eq!(world.query::<&LightProbe>().iter(world).count(), 2);
                    world.init_resource::<Time>();
                    for (seconds, side) in [(1.5, 1.), (3., -1.)] {
                        app.world_mut()
                            .resource_mut::<Time>()
                            .advance_by(std::time::Duration::from_secs_f32(seconds));
                        app.update();
                        let world = app.world_mut();
                        let x = world
                            .query_filtered::<&Transform, With<Mesh3d>>()
                            .single(world)
                            .unwrap()
                            .translation
                            .x;
                        assert!(x * side > 0.86);
                        let inside = world
                            .query_filtered::<&Transform, With<LightProbe>>()
                            .iter(world)
                            .any(|p| (x - p.translation.x).abs() + 0.86 < p.scale.x * 0.5);
                        assert!(inside);
                    }
                }
                "split_screen" => {
                    for size in [UVec2::new(800, 600), UVec2::new(901, 501)] {
                        let world = app.world_mut();
                        let (mut node, screen) = world
                            .query_filtered::<(&mut ComputedNode, &ImageNode), With<Screen>>()
                            .single_mut(world)
                            .unwrap();
                        node.size = size.as_vec2();
                        let image = screen.image.clone();
                        app.update();
                        let world = app.world_mut();
                        let images = world.resource::<Assets<Image>>();
                        assert_eq!(images.get(&image).unwrap().size(), size);
                        let mut seen = [false; 4];
                        let mut views = world.query::<(&Quadrant, &RenderTarget, &Camera)>();
                        for (tile, target, camera) in views.iter(world) {
                            assert!(matches!(target, RenderTarget::Image(t) if t.handle == image));
                            let viewport = camera.viewport.as_ref().unwrap();
                            let expected = quadrant(size, tile.0);
                            assert_eq!(viewport.physical_position, expected.physical_position);
                            assert_eq!(viewport.physical_size, expected.physical_size);
                            let preserves = matches!(
                                camera.output_mode,
                                CameraOutputMode::Write {
                                    clear_color: ClearColorConfig::None,
                                    ..
                                }
                            );
                            assert_eq!(preserves, tile.0 != 0);
                            seen[tile.0 as usize] = true;
                        }
                        assert_eq!(seen, [true; 4]);
                    }
                }
                "render_to_texture" => {
                    let (_, material) = world
                        .resource::<Assets<StandardMaterial>>()
                        .iter()
                        .find(|(_, m)| m.base_color_texture.is_some())
                        .unwrap();
                    let feed = material.base_color_texture.clone().unwrap();
                    assert!(world.query::<&RenderTarget>().iter(world).any(
                        |target| matches!(target, RenderTarget::Image(t) if t.handle == feed)
                    ));
                }
                _ => unreachable!(),
            }
            let world = app.world_mut();
            world.despawn(root);
            assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 0, "{id}");
            assert_eq!(world.query::<&Camera3d>().iter(world).count(), 1, "{id}");
        }
    }

    #[test]
    fn headless_and_unrelated_ids_do_not_spawn_views() {
        let mut app = App::new();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        assert!(!spawn("unrelated", root, &mut world.commands()));
        assert!(spawn("lighting", root, &mut world.commands()));
        world.flush();
        app.update();
        assert!(app.world().get::<Children>(root).is_none());
    }

    #[test]
    fn odd_sized_split_views_reach_the_last_pixel() {
        let size = UVec2::new(901, 601);
        let first = quadrant(size, 0);
        let last = quadrant(size, 3);
        assert_eq!(first.physical_size, last.physical_position);
        assert_eq!(last.physical_position + last.physical_size, size);
    }
}
