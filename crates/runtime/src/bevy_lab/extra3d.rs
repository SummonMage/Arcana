//! Camera passes, planar reflections and cubemap lighting on lab-owned targets.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    asset::RenderAssetUsages,
    camera::{RenderTarget, ScalingMode, SubCameraView, Viewport, visibility::RenderLayers},
    input::mouse::AccumulatedMouseMotion,
    light::{LightProbe, ParallaxCorrection, Skybox},
    math::Affine2,
    post_process::dof::{DepthOfField, DepthOfFieldMode},
    prelude::*,
    render::render_resource::{
        Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
    },
    ui::{FocusPolicy, Pressed},
    ui_widgets::Button,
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

#[derive(Component)]
struct CorrectionChoice(bool);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (setup, animate_views, animate_objects, room_controls).chain());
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

// Share a single target, with one column per projection. The three insets
// above each reference view stretch one half, track a zoom and crop it.
fn subviews(commands: &mut Commands, root: Entity, image: Handle<Image>) {
    let cell = SIZE / UVec2::new(8, 5);
    let side = cell.min_element();
    for column in 0..2 {
        let projection = if column == 0 {
            Projection::Perspective(default())
        } else {
            Projection::Orthographic(OrthographicProjection {
                scaling_mode: ScalingMode::FixedVertical { viewport_height: 6. },
                ..OrthographicProjection::default_3d()
            })
        };
        let origin = UVec2::new(column * 4 * cell.x, 0);
        let half = if column == 0 { 5 } else { 1 };
        let wide = if column == 0 { 800 } else { 200 };
        for (index, (position, size, crop)) in [
            (UVec2::new(0, cell.y), cell * 4, None),
            (
                UVec2::ZERO,
                UVec2::splat(side),
                Some(SubCameraView {
                    full_size: UVec2::splat(2 * half),
                    offset: if column == 0 { Vec2::new(5., 0.) } else { Vec2::ZERO },
                    size: UVec2::new(half, 2 * half),
                }),
            ),
            (
                UVec2::new(cell.x, 0),
                UVec2::splat(side),
                Some(SubCameraView {
                    full_size: UVec2::splat(500),
                    offset: Vec2::ZERO,
                    size: UVec2::splat(100),
                }),
            ),
            (
                UVec2::new(2 * cell.x, 0),
                UVec2::new(side * 2, side),
                Some(SubCameraView {
                    full_size: UVec2::splat(wide),
                    offset: Vec2::ZERO,
                    size: UVec2::new(wide, wide / 2),
                }),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut camera = commands.spawn((
                Camera3d::default(),
                Camera {
                    order: -22 + column as isize * 4 + index as isize,
                    viewport: Some(Viewport {
                        physical_position: origin + position,
                        physical_size: size,
                        ..default()
                    }),
                    sub_camera_view: crop,
                    ..default()
                },
                projection.clone(),
                RenderTarget::Image(image.clone().into()),
                Msaa::Off,
                Transform::from_xyz(-2., 2.5, 5.).looking_at(Vec3::ZERO, Vec3::Y),
                STAGE,
                ChildOf(root),
            ));
            if index == 2 {
                camera.insert(View(Demo::Crop));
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
        if demo == Demo::Crop {
            subviews(&mut commands, root, screen);
            commands.spawn((
                Mesh3d(meshes.add(Plane3d::default().mesh().size(5., 5.))),
                MeshMaterial3d(materials.add(Color::srgb(0.3, 0.5, 0.3))),
                STAGE,
                ChildOf(root),
            ));
            commands.spawn((
                Mesh3d(meshes.add(Cuboid::default())),
                MeshMaterial3d(materials.add(Color::srgb(0.8, 0.7, 0.6))),
                Transform::from_xyz(0., 0.5, 0.),
                STAGE,
                ChildOf(root),
            ));
            commands.spawn((
                PointLight {
                    shadow_maps_enabled: true,
                    ..default()
                },
                Transform::from_xyz(4., 8., 4.),
                STAGE,
                ChildOf(root),
            ));
            continue;
        }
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
            Demo::Crop => unreachable!(),
            Demo::Blur => {
                // Keep every fragment well behind the focus plane so the
                // Gaussian pass is limited by the same radius everywhere.
                commands.entity(camera).insert(DepthOfField {
                    mode: DepthOfFieldMode::Gaussian,
                    focal_distance: 0.1,
                    aperture_f_stops: 0.5,
                    ..default()
                });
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
                        commands.entity(camera).insert(
                            Transform::from_xyz(0., 0.7, 4.3).looking_at(Vec3::ZERO, Vec3::Y),
                        );
                        for (enabled, label, left) in [(true, "PCCM on", 12), (false, "PCCM off", 132)] {
                            commands.spawn((
                                Button,
                                CorrectionChoice(enabled),
                                Node {
                                    position_type: PositionType::Absolute,
                                    bottom: px(12),
                                    left: px(left),
                                    padding: UiRect::all(px(10)),
                                    ..default()
                                },
                                BackgroundColor(choice_color(enabled)),
                                ChildOf(root),
                                children![Text::new(label)],
                            ));
                        }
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

fn choice_color(selected: bool) -> Color {
    if selected {
        Color::srgb(0.10, 0.42, 0.70)
    } else {
        Color::srgb(0.12, 0.13, 0.16)
    }
}

fn room_controls(
    blocked: Option<Res<ControlsBlocked>>,
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    motion: Option<Res<AccumulatedMouseMotion>>,
    mut choices: Query<(&ChildOf, &CorrectionChoice, Option<Ref<Pressed>>, &mut BackgroundColor)>,
    mut probes: Query<(&ChildOf, &mut ParallaxCorrection), With<LightProbe>>,
    mut cameras: Query<(&View, &mut Transform)>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    for (owner, mut correction) in &mut probes {
        for (parent, choice, pressed, _) in &mut choices {
            if parent == owner && pressed.is_some_and(|p| p.is_added()) {
                *correction = if choice.0 {
                    ParallaxCorrection::Auto
                } else {
                    ParallaxCorrection::None
                };
            }
        }
        if correction.is_changed() {
            for (parent, choice, _, mut background) in &mut choices {
                if parent == owner {
                    background.0 = choice_color(choice.0 == matches!(*correction, ParallaxCorrection::Auto));
                }
            }
        }
    }
    for (view, mut camera) in &mut cameras {
        if view.0 != Demo::Room {
            continue;
        }
        if buttons.as_ref().is_some_and(|b| b.pressed(MouseButton::Right)) {
            if let Some(mouse) = &motion {
                let (yaw, pitch, _) = camera.rotation.to_euler(EulerRot::YXZ);
                camera.rotation = Quat::from_euler(
                    EulerRot::YXZ,
                    yaw - mouse.delta.x * 0.003,
                    (pitch - mouse.delta.y * 0.003).clamp(-1.57, 1.57),
                    0.,
                );
            }
        }
        if let (Some(keys), Some(time)) = (&keys, &time) {
            let axis = |a, b| keys.pressed(a) as i8 as f32 - keys.pressed(b) as i8 as f32;
            let direction = camera.right() * axis(KeyCode::KeyD, KeyCode::KeyA)
                + camera.forward() * axis(KeyCode::KeyW, KeyCode::KeyS)
                + Vec3::Y * axis(KeyCode::KeyE, KeyCode::KeyQ);
            let speed = if keys.pressed(KeyCode::ShiftLeft) { 15. } else { 5. };
            camera.translation += direction.normalize_or_zero() * speed * time.delta_secs();
        }
    }
}

fn animate_views(
    time: Option<Res<Time>>,
    mut views: Query<(
        &View,
        &mut Camera,
        Option<&mut Skybox>,
        Option<&mut EnvironmentMapLight>,
        Option<&mut DepthOfField>,
    )>,
) {
    let Some(time) = time else { return };
    let t = time.elapsed_secs();
    for (view, mut camera, sky, light, blur) in &mut views {
        match view.0 {
            Demo::Blur => {
                if let Some(mut blur) = blur {
                    blur.max_circle_of_confusion_diameter = 12. * (1. - t.cos());
                }
            }
            Demo::Crop => {
                if let Some(crop) = &mut camera.sub_camera_view {
                    crop.offset = Vec2::new(200. + 150. * t.sin(), 200. + 150. * t.cos());
                }
            }
            Demo::Sky => {
                if let (Some(mut sky), Some(mut light)) = (sky, light) {
                    sky.rotation = Quat::from_rotation_y(t * 0.2);
                    light.rotation = sky.rotation;
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lab(id: &str) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let root = app.world_mut().spawn(Node::default()).id();
        assert!(spawn(id, root, &mut app.world_mut().commands()));
        app.world_mut().flush();
        app.update();
        (app, root)
    }

    #[test]
    fn both_projections_share_a_target_and_only_the_zoom_moves() {
        let (mut app, root) = lab("camera_sub_view");
        let mut cameras = app.world_mut().query::<(&Camera, &Projection, &RenderTarget)>();
        let screen = app.world_mut().query::<&ImageNode>().single(app.world()).unwrap().image.clone();
        for frame in 0..2 {
            let mut counts = [[0; 4]; 2];
            for (camera, projection, target) in cameras.iter(app.world()) {
                assert_eq!(target.as_image(), Some(&screen));
                let viewport = camera.viewport.as_ref().unwrap();
                let end = viewport.physical_position + viewport.physical_size;
                assert!(end.cmple(SIZE).all());
                let column = usize::from(matches!(projection, Projection::Orthographic(_)));
                assert_eq!(viewport.physical_position.x / (SIZE.x / 2), column as u32);
                let index = match &camera.sub_camera_view {
                    None => 0,
                    Some(crop) if crop.size.x < crop.size.y => {
                        assert_eq!(crop.offset, [Vec2::new(5., 0.), Vec2::ZERO][column]);
                        assert_eq!(crop.size.x * 2, crop.full_size.x);
                        1
                    }
                    Some(crop) if crop.size == UVec2::splat(100) => {
                        assert_eq!(crop.offset.x > 200., frame == 1);
                        assert!(crop.offset.y > 200.);
                        2
                    }
                    Some(crop) => {
                        assert_eq!(crop.size, [UVec2::new(800, 400), UVec2::new(200, 100)][column]);
                        assert_eq!(crop.offset, Vec2::ZERO);
                        3
                    }
                };
                counts[column][index] += 1;
            }
            assert_eq!(counts, [[1; 4]; 2]);
            app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs(1));
            app.update();
        }
        app.world_mut().despawn(root);
        assert_eq!(cameras.iter(app.world()).count(), 0);
    }

    #[test]
    fn room_controls_gate_movement_and_update_the_owned_probe() {
        let (mut app, root) = lab("pccm");
        let mut probes = app.world_mut().query::<&ParallaxCorrection>();
        let mut cameras = app.world_mut().query_filtered::<&Transform, With<View>>();
        let start = cameras.single(app.world()).unwrap().translation;
        let mut choices = app.world_mut().query::<(Entity, &CorrectionChoice)>();
        let mut button = |app: &App, enabled| {
            choices.iter(app.world()).find(|(_, c)| c.0 == enabled).unwrap().0
        };
        let (on, off) = (button(&app, true), button(&app, false));
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(100));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyW);
        app.insert_resource(ControlsBlocked(true));
        app.world_mut().entity_mut(off).insert(Pressed);
        app.update();
        assert!(matches!(probes.single(app.world()).unwrap(), ParallaxCorrection::Auto));
        assert_eq!(cameras.single(app.world()).unwrap().translation, start);
        app.insert_resource(ControlsBlocked(false));
        app.world_mut().entity_mut(off).remove::<Pressed>();
        app.update();
        app.world_mut().entity_mut(off).insert(Pressed);
        app.update();
        assert!(matches!(probes.single(app.world()).unwrap(), ParallaxCorrection::None));
        assert!(cameras.single(app.world()).unwrap().translation.z < start.z);
        app.world_mut().entity_mut(on).insert(Pressed);
        app.update();
        assert!(matches!(probes.single(app.world()).unwrap(), ParallaxCorrection::Auto));
        app.world_mut().despawn(root);
        assert_eq!(choices.iter(app.world()).count(), 0);
        assert_eq!(probes.iter(app.world()).count(), 0);
    }
}
