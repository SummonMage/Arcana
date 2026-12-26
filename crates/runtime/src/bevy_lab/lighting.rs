//! Self-contained lighting examples. The lab's UI owns the render target and
//! cameras, so closing it never needs to undo changes to a Studio camera.
use bevy::{
    asset::RenderAssetUsages,
    camera::{CameraOutputMode, RenderTarget, Viewport, visibility::RenderLayers},
    light::{IrradianceVolume, LightProbe, Skybox},
    pbr::Lightmap,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::FocusPolicy,
};

const STAGE: RenderLayers = RenderLayers::layer(35);
const FEED: RenderLayers = RenderLayers::layer(36);

#[derive(Component, Clone, Copy, PartialEq)]
enum Demo {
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
struct Quadrant(u32);

#[derive(Component)]
enum Motion {
    Spin,
    Sweep,
    Lamp,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (setup, resize, animate).chain());
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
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
        commands.spawn((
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
        ));
        let split = demo == Demo::Split;
        let eyes = [
            Vec3::new(0., 2.6, 6.),
            Vec3::new(5., 2., 3.),
            Vec3::new(-5., 1., -3.),
            Vec3::new(0., 6., -0.1),
        ];
        for i in 0..if split { 4 } else { 1 } {
            let mut view = commands.spawn((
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
            perceptual_roughness: 0.21,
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
            Demo::Sky => {
                commands.spawn(object(0.));
            }
            Demo::Probes => {
                commands.spawn((object(0.), Motion::Sweep));
                // Meet at x = 0 so the sphere crosses directly from warm to cool.
                for x in [-1.5, 1.5] {
                    commands.spawn((
                        LightProbe::default(),
                        environment(&mut images, x < 0.),
                        Transform::from_xyz(x, 0., 0.).with_scale(Vec3::new(3., 4., 4.)),
                        STAGE,
                        ChildOf(root),
                    ));
                }
            }
            Demo::Volume => {
                commands.spawn((object(0.), Motion::Sweep));
                commands.spawn((
                    LightProbe::default(),
                    IrradianceVolume {
                        voxels: images.add(irradiance()),
                        intensity: 1800.,
                        ..default()
                    },
                    Transform::from_scale(Vec3::new(6., 4., 5.)),
                    STAGE,
                    ChildOf(root),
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_scenes_are_owned_by_the_lab() {
        for id in [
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
        assert!(!spawn("lighting", root, &mut world.commands()));
        assert!(spawn("split_screen", root, &mut world.commands()));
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
