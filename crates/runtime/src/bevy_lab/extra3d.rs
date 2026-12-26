//! Camera passes, planar reflections and cubemap lighting on lab-owned targets.
use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, SubCameraView, visibility::RenderLayers},
    light::{LightProbe, ParallaxCorrection, Skybox},
    math::Affine2,
    post_process::dof::{DepthOfField, DepthOfFieldMode},
    prelude::*,
    render::render_resource::{
        Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
    },
    ui::FocusPolicy,
};

const STAGE: RenderLayers = RenderLayers::layer(37);
const SECOND: RenderLayers = RenderLayers::layer(38);
const SIZE: UVec2 = UVec2::new(960, 540);

#[derive(Component, Clone, Copy, PartialEq)]
enum Demo {
    Passes,
    Blur,
    Crop,
    Sky,
    Mirror,
    Blend,
    Room,
}

#[derive(Component)]
struct View(Demo);

#[derive(Component)]
struct Moving(Demo);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (setup, animate_views, animate_objects).chain());
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let demo = match id {
        "two_passes" => Demo::Passes,
        "blur" => Demo::Blur,
        "camera_sub_view" => Demo::Crop,
        "rotate_environment_map" => Demo::Sky,
        "mirror" => Demo::Mirror,
        "light_probe_blending" => Demo::Blend,
        "pccm" => Demo::Room,
        _ => return false,
    };
    commands.entity(root).insert(demo);
    true
}

fn target() -> Image {
    Image::new_target_texture(
        SIZE.x,
        SIZE.y,
        TextureFormat::Rgba8Unorm,
        Some(TextureFormat::Rgba8UnormSrgb),
    )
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
        let screen = images.add(target());
        commands.spawn((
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
        let background = ClearColorConfig::Custom(Color::srgb(0.045, 0.085, 0.16));
        let eye = Transform::from_xyz(0., 0., 6.);
        let camera = commands
            .spawn((
                View(demo),
                Camera3d::default(),
                Camera {
                    order: -15,
                    clear_color: background,
                    ..default()
                },
                RenderTarget::Image(screen.clone().into()),
                Skybox::default(),
                Msaa::Off,
                eye,
                if demo == Demo::Mirror {
                    STAGE.with(38)
                } else {
                    STAGE
                },
                ChildOf(root),
            ))
            .id();
        let cube = meshes.add(Cuboid::default());
        let coral = materials.add(Color::srgb(0.98, 0.22, 0.1));
        let cyan = materials.add(Color::srgb(0.08, 0.72, 0.86));
        let gold = materials.add(Color::srgb(1., 0.68, 0.1));
        commands.spawn((
            PointLight {
                intensity: 420_000.,
                ..default()
            },
            Transform::from_xyz(-2., 3., 3.),
            STAGE.with(38),
            ChildOf(root),
        ));
        match demo {
            Demo::Passes => {
                commands.spawn((
                    Mesh3d(cube),
                    MeshMaterial3d(cyan),
                    Transform::from_scale(Vec3::splat(1.9))
                        .with_rotation(Quat::from_rotation_x(0.42)),
                    STAGE,
                    ChildOf(root),
                ));
                commands.spawn((
                    Camera3d::default(),
                    Camera {
                        order: -14,
                        clear_color: ClearColorConfig::None,
                        ..default()
                    },
                    RenderTarget::Image(screen.into()),
                    Skybox::default(),
                    Msaa::Off,
                    eye,
                    SECOND,
                    ChildOf(root),
                ));
                commands.spawn((
                    Mesh3d(meshes.add(Torus::new(1.4, 1.68))),
                    MeshMaterial3d(gold),
                    Moving(demo),
                    SECOND,
                    ChildOf(root),
                ));
            }
            Demo::Blur | Demo::Crop => {
                if demo == Demo::Blur {
                    // Keep every fragment well behind the focus plane so the
                    // Gaussian pass is limited by the same radius everywhere.
                    commands.entity(camera).insert(DepthOfField {
                        mode: DepthOfFieldMode::Gaussian,
                        focal_distance: 0.1,
                        aperture_f_stops: 0.5,
                        ..default()
                    });
                }
                for x in -8..=8 {
                    for y in -4..=4 {
                        let color = match (x, y) {
                            (3, 0) => &gold,
                            _ if (x + y) % 2 == 0 => &cyan,
                            _ => &coral,
                        };
                        commands.spawn((
                            Mesh3d(cube.clone()),
                            MeshMaterial3d(color.clone()),
                            Transform::from_xyz(x as f32 * 0.5, y as f32 * 0.5, 0.)
                                .with_scale(Vec3::splat(0.42)),
                            STAGE,
                            ChildOf(root),
                        ));
                    }
                }
            }
            Demo::Mirror => {
                // The eye at +6 reflects across z=-2 to -10. Fit the reflected
                // frustum exactly to the 16:9 rectangle, excluding its layer.
                let reflected = images.add(target());
                commands.spawn((
                    Camera3d::default(),
                    Camera {
                        order: -16,
                        clear_color: background,
                        ..default()
                    },
                    Projection::Perspective(PerspectiveProjection {
                        fov: 2. * (1.8_f32 / 8.).atan(),
                        near: 8.,
                        ..default()
                    }),
                    RenderTarget::Image(reflected.clone().into()),
                    Transform::from_xyz(0., 0., -10.).looking_at(Vec3::ZERO, Vec3::Y),
                    Skybox::default(),
                    STAGE,
                    ChildOf(root),
                ));
                commands.spawn((
                    Mesh3d(meshes.add(Rectangle::new(6.4, 3.6))),
                    MeshMaterial3d(materials.add(StandardMaterial {
                        base_color_texture: Some(reflected),
                        uv_transform: Affine2::from_scale_angle_translation(
                            Vec2::new(-1., 1.),
                            0.,
                            Vec2::X,
                        ),
                        unlit: true,
                        ..default()
                    })),
                    Transform::from_xyz(0., 0., -2.),
                    SECOND,
                    ChildOf(root),
                ));
                commands.spawn((
                    Mesh3d(cube.clone()),
                    MeshMaterial3d(gold),
                    Transform::from_xyz(0., 0., -2.1).with_scale(Vec3::new(6.65, 3.85, 0.1)),
                    SECOND,
                    ChildOf(root),
                ));
                commands.spawn((
                    Mesh3d(cube),
                    MeshMaterial3d(coral),
                    Transform::from_xyz(0., -0.92, 1.),
                    Moving(demo),
                    STAGE,
                    ChildOf(root),
                ));
            }
            Demo::Sky | Demo::Blend | Demo::Room => {
                let chrome = materials.add(StandardMaterial {
                    metallic: 1.,
                    perceptual_roughness: 0.12,
                    ..default()
                });
                let radius = if demo == Demo::Blend { 0.85 } else { 1.35 };
                let sphere = commands
                    .spawn((
                        Mesh3d(meshes.add(Sphere::new(radius))),
                        MeshMaterial3d(chrome),
                        STAGE,
                        ChildOf(root),
                    ))
                    .id();
                match demo {
                    Demo::Sky => {
                        let light = environment(&mut images, WALLS);
                        commands.entity(camera).insert((
                            Skybox {
                                image: Some(light.specular_map.clone()),
                                brightness: light.intensity,
                                ..default()
                            },
                            light,
                        ));
                    }
                    Demo::Blend => {
                        commands.entity(sphere).insert(Moving(demo));
                        for (x, tint) in [(-2., [255, 97, 32]), (2., [32, 166, 255])] {
                            let mut colors = [tint; 6];
                            colors[2] = [255; 3];
                            colors[3] = [24; 3];
                            commands.spawn((
                                LightProbe {
                                    falloff: Vec3::new(0.66, 0., 0.),
                                },
                                ParallaxCorrection::None,
                                environment(&mut images, colors),
                                Transform::from_xyz(x, 0., 0.).with_scale(Vec3::new(6., 4., 4.)),
                                STAGE,
                                ChildOf(root),
                            ));
                        }
                    }
                    Demo::Room => {
                        commands.spawn((
                            LightProbe::default(),
                            ParallaxCorrection::Auto,
                            environment(&mut images, WALLS),
                            Transform::from_scale(Vec3::splat(10.)),
                            STAGE,
                            ChildOf(root),
                        ));
                        // Cube textures have a left-handed Z axis.
                        let axes = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, -Vec3::Z, Vec3::Z];
                        for (axis, [r, g, b]) in axes.into_iter().zip(WALLS) {
                            commands.spawn((
                                Mesh3d(cube.clone()),
                                MeshMaterial3d(materials.add(StandardMaterial {
                                    base_color: Color::srgb_u8(r, g, b),
                                    unlit: true,
                                    ..default()
                                })),
                                Transform::from_translation(axis * 5.05)
                                    .with_scale(Vec3::splat(10.) - axis.abs() * 9.9),
                                STAGE,
                                ChildOf(root),
                            ));
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
}

const WALLS: [[u8; 3]; 6] = [
    [242, 98, 52],
    [28, 166, 213],
    [239, 247, 255],
    [36, 47, 72],
    [78, 102, 144],
    [235, 170, 65],
];

fn environment(images: &mut Assets<Image>, colors: [[u8; 3]; 6]) -> EnvironmentMapLight {
    // Keep each wall distinct even away from the face center. Clamping a
    // one-texel face would otherwise blend the corners across the whole wall.
    let mut pixels = Vec::new();
    for [r, g, b] in colors {
        for _ in 0..16 * 16 {
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    let map = images.add(image);
    EnvironmentMapLight {
        diffuse_map: map.clone(),
        specular_map: map,
        intensity: 800.,
        ..default()
    }
}

fn animate_views(
    time: Option<Res<Time>>,
    mut views: Query<(
        &View,
        &mut Camera,
        &mut Transform,
        &mut Skybox,
        Option<&mut EnvironmentMapLight>,
        Option<&mut DepthOfField>,
    )>,
) {
    let Some(time) = time else { return };
    let t = time.elapsed_secs();
    for (view, mut camera, mut transform, mut sky, light, blur) in &mut views {
        match view.0 {
            Demo::Blur => {
                if let Some(mut blur) = blur {
                    blur.max_circle_of_confusion_diameter = 12. * (1. - t.cos());
                }
            }
            Demo::Crop => {
                camera.sub_camera_view = (t % 6. >= 3.).then_some(SubCameraView {
                    full_size: SIZE,
                    size: SIZE / 2,
                    offset: Vec2::new(400., 135.),
                });
            }
            Demo::Sky => {
                if let Some(mut light) = light {
                    sky.rotation = Quat::from_rotation_y(0.45 * t);
                    light.rotation = sky.rotation;
                }
            }
            Demo::Room => {
                *transform = Transform::from_xyz(3.5 * (0.55 * t).sin(), 0.7, 4.3)
                    .looking_at(Vec3::ZERO, Vec3::Y);
            }
            _ => {}
        }
    }
}

fn animate_objects(time: Option<Res<Time>>, mut objects: Query<(&Moving, &mut Transform)>) {
    let Some(time) = time else { return };
    let t = time.elapsed_secs();
    for (motion, mut transform) in &mut objects {
        match motion.0 {
            Demo::Passes => {
                transform.rotation = Quat::from_rotation_z(t * 0.6) * Quat::from_rotation_x(0.58);
            }
            Demo::Mirror => {
                transform.translation.x = 2.3 * t.sin();
                transform.rotation = Quat::from_rotation_y(t) * Quat::from_rotation_x(t * 0.7);
            }
            Demo::Blend => transform.translation.x = 2.7 * (t * 0.75).sin(),
            _ => {}
        }
    }
}
