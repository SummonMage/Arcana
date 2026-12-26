//! A private render target per lab. The display, camera(s), and scene are all
//! descendants of the lab, so undo never has to restore a Studio camera.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{
        visibility::RenderLayers, CameraProjection, RenderTarget, ScalingMode, SubCameraView,
    },
    core_pipeline::Skybox,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll},
    prelude::*,
    render::render_resource::TextureFormat,
    ui::{FocusPolicy, RelativeCursorPosition},
};
use std::f32::consts::{FRAC_PI_2, PI};

const WORLD: usize = 24;
const ARM: usize = 25;
const GOLD: Color = Color::srgb_u8(255, 180, 65);
const TEAL: Color = Color::srgb_u8(42, 196, 175);
const BLUE: Color = Color::srgb_u8(88, 125, 215);
const RED: Color = Color::srgb_u8(230, 74, 75);
const NAVY: Color = Color::srgb_u8(23, 35, 57);

#[derive(Component, Clone, Copy, PartialEq)]
enum Demo {
    Follow,
    Shake,
    Overlay,
    Pan,
    Oblique,
    Fly,
    ViewModel,
    Orbit,
    Cad,
    Ortho,
}

#[derive(Component)]
struct Screen;

#[derive(Component)]
struct Player;

#[derive(Component)]
struct Part(Vec3);

#[derive(Component)]
struct Rig {
    demo: Demo,
    screen: Entity,
    focus: Vec3,
    distance: f32,
    speed: f32,
    shake: f32,
    fixed_up: bool,
    exploded: bool,
    shift: Vec2,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (setup, resize, control).chain());
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let mode = match id {
        "2d_top_down_camera" => Demo::Follow,
        "2d_screen_shake" => Demo::Shake,
        "2d_on_ui" => Demo::Overlay,
        "pan_camera_controller" => Demo::Pan,
        "custom_projection" => Demo::Oblique,
        "free_camera_controller" => Demo::Fly,
        "first_person_view_model" => Demo::ViewModel,
        "pan_orbit_camera_minimal" => Demo::Orbit,
        "pan_orbit_camera_cad" => Demo::Cad,
        "pan_orbit_camera_ortho" => Demo::Ortho,
        _ => return false,
    };
    commands.entity(root).insert(mode);
    true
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
        let target = images.add(Image::new_target_texture(
            960,
            540,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ));
        let overlay = demo == Demo::Overlay;
        if overlay {
            commands.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(NAVY),
                ChildOf(root),
                children![(
                    Text::new("BEVY    •    USER INTERFACE"),
                    TextFont::from_font_size(42.0),
                    Pickable::IGNORE,
                    FocusPolicy::Pass,
                )],
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ));
        }
        let screen = commands
            .spawn((
                Screen,
                Pickable::IGNORE,
                FocusPolicy::Pass,
                RelativeCursorPosition::default(),
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    ..default()
                },
                ImageNode::new(target.clone()),
                ChildOf(root),
            ))
            .id();
        let rig = Rig {
            demo,
            screen,
            focus: Vec3::ZERO,
            distance: 11.0,
            speed: 5.0,
            shake: 0.0,
            fixed_up: true,
            exploded: false,
            shift: Vec2::new(0.24, 0.12),
        };
        let camera = commands
            .spawn((
                Camera {
                    order: -20,
                    clear_color: ClearColorConfig::Custom(if overlay { Color::NONE } else { NAVY }),
                    ..default()
                },
                RenderTarget::Image(target.clone().into()),
                RenderLayers::layer(WORLD),
                ChildOf(root),
            ))
            .id();
        if matches!(demo, Demo::Follow | Demo::Shake | Demo::Overlay | Demo::Pan) {
            commands.entity(camera).insert((
                Camera2d,
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::FixedVertical {
                        viewport_height: 540.0,
                    },
                    ..OrthographicProjection::default_2d()
                }),
                rig,
            ));
            scene_2d(&mut commands, root, overlay);
        } else {
            let projection = match demo {
                Demo::Ortho => ortho(rig.distance),
                Demo::Oblique => oblique(rig.shift),
                _ => Projection::Perspective(default()),
            };
            let rotation = Quat::from_euler(EulerRot::YXZ, 0.58, -0.38, 0.0);
            commands.entity(camera).insert((
                Camera3d::default(),
                // Opt out of the runtime's automatic procedural sky.
                Skybox::default(),
                projection,
                Transform::from_translation(rotation * Vec3::Z * rig.distance)
                    .with_rotation(rotation),
                rig,
            ));
            scene_3d(&mut commands, root, demo, &mut meshes, &mut materials);
            if demo == Demo::ViewModel {
                let view = commands
                    .spawn((
                        Camera3d::default(),
                        Skybox::default(),
                        Camera {
                            order: -19,
                            clear_color: ClearColorConfig::None,
                            ..default()
                        },
                        RenderTarget::Image(target.into()),
                        RenderLayers::layer(ARM),
                        ChildOf(camera),
                    ))
                    .id();
                for (size, position, color) in [
                    (
                        Vec3::new(0.16, 0.16, 0.7),
                        Vec3::new(0.26, -0.25, -0.5),
                        BLUE,
                    ),
                    (Vec3::splat(0.19), Vec3::new(0.26, -0.21, -0.86), GOLD),
                ] {
                    commands.spawn((
                        Mesh3d(meshes.add(Cuboid::from_size(size))),
                        MeshMaterial3d(materials.add(StandardMaterial {
                            base_color: color,
                            unlit: true,
                            ..default()
                        })),
                        Transform::from_translation(position),
                        RenderLayers::layer(ARM),
                        ChildOf(view),
                    ));
                }
            }
        }
    }
}

fn resize(
    screens: Query<(&ComputedNode, &ImageNode), (With<Screen>, Changed<ComputedNode>)>,
    images: Option<ResMut<Assets<Image>>>,
) {
    let Some(mut images) = images else { return };
    for (node, display) in &screens {
        let size = node.size().round().as_uvec2();
        if size.min_element() == 0 {
            continue;
        }
        let Some(mut image) = images.get_mut(&display.image) else {
            continue;
        };
        if image.size() != size {
            let mut extent = image.texture_descriptor.size;
            extent.width = size.x;
            extent.height = size.y;
            image.resize(extent);
        }
    }
}

fn scene_2d(commands: &mut Commands, root: Entity, overlay: bool) {
    if !overlay {
        for y in -8..=8 {
            for x in -12..=12 {
                let color = match (x * x + y * y + 3 * x + y + 200) % 11 {
                    0 => TEAL,
                    3 => BLUE,
                    _ => Color::srgb_u8(39, 57, 84),
                };
                commands.spawn((
                    Sprite::from_color(color, Vec2::splat(72.0)),
                    Transform::from_xyz(x as f32 * 80.0, y as f32 * 80.0, 0.0),
                    RenderLayers::layer(WORLD),
                    ChildOf(root),
                ));
            }
        }
    }
    let size = if overlay {
        Vec2::new(72.0, 210.0)
    } else {
        Vec2::splat(37.0)
    };
    commands.spawn((
        Player,
        Sprite::from_color(GOLD, size),
        Transform::from_xyz(0.0, 0.0, 1.0),
        RenderLayers::layer(WORLD),
        ChildOf(root),
    ));
}

fn scene_3d(
    commands: &mut Commands,
    root: Entity,
    demo: Demo,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    commands.spawn((
        DirectionalLight {
            illuminance: 8_000.0,
            ..default()
        },
        Transform::from_xyz(5.0, 9.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
        RenderLayers::layer(WORLD),
        ChildOf(root),
    ));
    let cube = meshes.add(Cuboid::default());
    let paints = [GOLD, BLUE, TEAL, RED, Color::srgb_u8(78, 88, 108)]
        .map(|color| materials.add(StandardMaterial::from(color)));
    let mut block = |position: Vec3, scale, paint: usize| {
        let mut part = commands.spawn((
            Mesh3d(cube.clone()),
            MeshMaterial3d(paints[paint].clone()),
            Transform::from_translation(position).with_scale(scale),
            RenderLayers::layer(WORLD),
            ChildOf(root),
        ));
        if demo == Demo::Cad {
            part.insert(Part(position));
        }
    };
    if demo == Demo::Cad {
        block(Vec3::ZERO, Vec3::new(3.0, 1.5, 2.0), 1);
        for side in [-1.0, 1.0] {
            block(Vec3::Y * side, Vec3::new(3.6, 0.35, 2.5), 2);
            for corner in [-1.0, 1.0] {
                block(
                    Vec3::new(side * 1.3, 1.32, corner * 0.84),
                    Vec3::splat(0.3),
                    0,
                );
            }
        }
    } else {
        block(-Vec3::Y * 1.1, Vec3::new(18.0, 0.2, 18.0), 4);
        for x in -2..=2 {
            for z in -2..=2 {
                let index = ((x * x + 5 * z + x + 32) % 4) as usize;
                let height = 1.0 + index as f32 * 0.7;
                block(
                    // Embed each base slightly below the floor. Coplanar base
                    // edges otherwise fight the floor in orthographic MSAA.
                    Vec3::new(x as f32 * 3.0, height * 0.5 - 1.01, z as f32 * 3.0),
                    Vec3::new(1.2, height + 0.02, 1.2),
                    index,
                );
            }
        }
    }
}

fn ortho(distance: f32) -> Projection {
    Projection::Orthographic(OrthographicProjection {
        scaling_mode: ScalingMode::FixedVertical {
            viewport_height: 1.0,
        },
        scale: distance * 0.83,
        ..OrthographicProjection::default_3d()
    })
}

#[derive(Debug, Clone)]
struct Oblique(PerspectiveProjection, Vec2);

fn oblique(shift: Vec2) -> Projection {
    Projection::custom(Oblique(default(), shift))
}

impl CameraProjection for Oblique {
    fn get_clip_from_view(&self) -> Mat4 {
        let mut matrix = self.0.get_clip_from_view();
        matrix.z_axis.x = self.1.x;
        matrix.z_axis.y = self.1.y;
        matrix
    }

    fn get_clip_from_view_for_sub(&self, sub: &SubCameraView) -> Mat4 {
        let mut matrix = self.0.get_clip_from_view_for_sub(sub);
        matrix.z_axis.x += self.1.x;
        matrix.z_axis.y += self.1.y;
        matrix
    }

    fn update(&mut self, width: f32, height: f32) {
        self.0.update(width, height);
    }

    fn far(&self) -> f32 {
        self.0.far
    }

    fn get_frustum_corners(&self, near: f32, far: f32) -> [Vec3A; 8] {
        self.0.get_frustum_corners(near, far)
    }
}

#[allow(clippy::too_many_arguments)]
fn control(
    time: Option<Res<Time>>,
    blocked: Option<Res<ControlsBlocked>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    motion: Option<Res<AccumulatedMouseMotion>>,
    scroll: Option<Res<AccumulatedMouseScroll>>,
    screens: Query<(&RelativeCursorPosition, &ComputedNode), With<Screen>>,
    mut rigs: Query<(&mut Rig, &mut Transform, &mut Projection)>,
    mut player: Query<&mut Transform, (With<Player>, Without<Rig>)>,
    mut parts: Query<(&Part, &mut Transform), (Without<Player>, Without<Rig>)>,
) {
    let (Some(time), Some(keys)) = (time, keys) else {
        return;
    };
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    let dt = time.delta_secs().min(0.1);
    let axis = |a, b| keys.pressed(a) as i8 as f32 - keys.pressed(b) as i8 as f32;
    let arrows = Vec2::new(
        axis(KeyCode::ArrowRight, KeyCode::ArrowLeft),
        axis(KeyCode::ArrowUp, KeyCode::ArrowDown),
    );
    let wasd = Vec2::new(
        axis(KeyCode::KeyD, KeyCode::KeyA),
        axis(KeyCode::KeyW, KeyCode::KeyS),
    );
    for (mut rig, mut transform, mut projection) in &mut rigs {
        let Ok((cursor, node)) = screens.get(rig.screen) else {
            continue;
        };
        let hovering = cursor.cursor_over();
        let down = |button| hovering && buttons.as_ref().is_some_and(|b| b.pressed(button));
        let left = down(MouseButton::Left);
        let right = down(MouseButton::Right);
        let delta = motion.as_ref().map_or(Vec2::ZERO, |m| m.delta);
        let wheel = if hovering {
            scroll
                .as_ref()
                .map_or(0.0, |s| s.to_lines(&default()).delta.y * 0.15)
        } else {
            0.0
        };
        match rig.demo {
            Demo::Follow => {
                let Ok(mut target) = player.single_mut() else {
                    continue;
                };
                let direction = (arrows + wasd).normalize_or_zero();
                target.translation += direction.extend(0.0) * dt * 280.0;
                target.translation.x = target.translation.x.clamp(-900.0, 900.0);
                target.translation.y = target.translation.y.clamp(-600.0, 600.0);
                let center = target.translation.truncate().extend(0.0);
                transform.translation = transform.translation.lerp(center, 1.0 - (-6.0 * dt).exp());
            }
            Demo::Shake => {
                if keys.just_pressed(KeyCode::Space) {
                    rig.shake = (rig.shake + 0.55).min(1.0);
                }
                let t = time.elapsed_secs();
                let intensity = rig.shake * rig.shake;
                transform.translation =
                    Vec3::new((t * 73.0).sin(), (t * 53.0).cos(), 0.0) * intensity * 42.0;
                transform.rotation = Quat::from_rotation_z((t * 45.0).sin() * intensity * 0.14);
                rig.shake = (rig.shake - dt).max(0.0);
            }
            Demo::Overlay => {
                if let Ok(mut sprite) = player.single_mut() {
                    sprite.rotate_z(dt);
                }
            }
            Demo::Pan => {
                if let Projection::Orthographic(p) = &mut *projection {
                    let zoom = wheel + axis(KeyCode::Equal, KeyCode::Minus) * dt;
                    p.scale = (p.scale * (-zoom).exp()).clamp(0.15, 2.5);
                    let pan = (arrows + wasd).normalize_or_zero() * dt * 350.0 * p.scale;
                    transform.translation += pan.extend(0.0);
                    transform.translation.x = transform.translation.x.clamp(-900.0, 900.0);
                    transform.translation.y = transform.translation.y.clamp(-600.0, 600.0);
                }
            }
            Demo::Fly | Demo::ViewModel => {
                if right || (left && rig.demo == Demo::ViewModel) {
                    look(&mut transform, delta, true);
                }
                if rig.demo == Demo::Fly {
                    rig.speed = (rig.speed * wheel.exp()).clamp(0.25, 50.0);
                    let run = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
                    let up = axis(KeyCode::KeyE, KeyCode::KeyQ);
                    let velocity =
                        transform.rotation * Vec3::new(wasd.x, 0.0, -wasd.y) + Vec3::Y * up;
                    transform.translation +=
                        velocity.normalize_or_zero() * rig.speed * dt * if run { 3.0 } else { 1.0 };
                } else if let Projection::Perspective(p) = &mut *projection {
                    p.fov = (p.fov - arrows.y * dt).clamp(0.35, 1.9);
                }
            }
            Demo::Oblique | Demo::Cad | Demo::Orbit | Demo::Ortho => {
                if rig.demo == Demo::Cad {
                    if keys.just_pressed(KeyCode::KeyC) {
                        rig.fixed_up = !rig.fixed_up;
                    }
                    if keys.just_pressed(KeyCode::KeyP) {
                        *projection = if matches!(*projection, Projection::Orthographic(_)) {
                            Projection::Perspective(default())
                        } else {
                            ortho(rig.distance)
                        };
                    }
                    if keys.just_pressed(KeyCode::KeyE) {
                        rig.exploded = !rig.exploded;
                        for (part, mut piece) in &mut parts {
                            piece.translation = part.0 * if rig.exploded { 2.0 } else { 1.0 };
                        }
                    }
                    for (key, yaw, pitch) in [
                        (KeyCode::Digit1, 0.0, 0.0),
                        (KeyCode::Digit2, PI, 0.0),
                        (KeyCode::Digit3, FRAC_PI_2, 0.0),
                        (KeyCode::Digit4, -FRAC_PI_2, 0.0),
                        (KeyCode::Digit5, 0.0, -FRAC_PI_2),
                        (KeyCode::Digit6, 0.0, FRAC_PI_2),
                    ] {
                        if keys.just_pressed(key) {
                            transform.rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
                            rig.focus = Vec3::ZERO;
                        }
                    }
                }
                if rig.demo == Demo::Oblique && arrows != Vec2::ZERO {
                    rig.shift =
                        (rig.shift + arrows * dt).clamp(Vec2::splat(-0.7), Vec2::splat(0.7));
                    *projection = oblique(rig.shift);
                }
                if right || (left && rig.demo == Demo::Oblique) {
                    look(&mut transform, delta, rig.fixed_up);
                } else if left {
                    let units = rig.distance * 0.83 / node.size().y.max(1.0);
                    rig.focus += transform.rotation * Vec3::new(-delta.x, delta.y, 0.0) * units;
                }
                rig.distance = (rig.distance * (-wheel).exp()).clamp(1.0, 65.0);
                if let Projection::Orthographic(p) = &mut *projection {
                    p.scale = rig.distance * 0.83;
                }
                transform.translation = rig.focus + transform.rotation * Vec3::Z * rig.distance;
            }
        }
    }
}

fn look(camera: &mut Transform, delta: Vec2, fixed_up: bool) {
    let delta = delta * -0.005;
    if fixed_up {
        let (yaw, pitch, _) = camera.rotation.to_euler(EulerRot::YXZ);
        camera.rotation = Quat::from_euler(
            EulerRot::YXZ,
            yaw + delta.x,
            (pitch + delta.y).clamp(-1.56, 1.56),
            0.0,
        );
    } else {
        camera.rotate_local_y(delta.x);
        camera.rotate_local_x(delta.y);
    }
}
