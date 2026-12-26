//! Render into a private image. Only the pixels returned by the GPU reach the UI.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    prelude::*,
    render::{
        gpu_readback::{ReadbackComplete, ReadbackOnce},
        render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages},
        renderer::RenderDevice,
    },
};

// RGBA rows are a multiple of the GPU's 256-byte copy alignment.
const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;

#[derive(Component)]
struct Capture {
    target: Handle<Image>,
    preview: Entity,
    status: Entity,
    warmup: u8,
    frames: u32,
    driver: Option<World>,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, drive.run_if(any_with_component::<Capture>));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let external = match id {
        "headless_renderer" => false,
        "externally_driven_headless_renderer" => true,
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err() {
            return;
        }
        let status = world
            .spawn((
                ChildOf(root),
                Text::new("Offscreen rendering requires an active renderer"),
                TextFont::from_font_size(18.),
                Node {
                    position_type: PositionType::Absolute,
                    top: percent(83),
                    left: percent(12),
                    ..default()
                },
            ))
            .id();
        if world.contains_resource::<RenderDevice>()
            && world.contains_resource::<Assets<Image>>()
            && world.contains_resource::<Assets<Mesh>>()
            && world.contains_resource::<Assets<StandardMaterial>>()
        {
            setup(world, root, status, external);
        }
    });
    true
}

fn setup(world: &mut World, root: Entity, status: Entity, external: bool) {
    // Even two copies of the same example must not see each other's scene.
    let mut layers = world.query::<&RenderLayers>();
    let layer = (64..)
        .map(|index| RenderLayers::from_layers(&[index]))
        .find(|candidate| !layers.iter(world).any(|l| l.intersects(candidate)))
        .unwrap();
    let mut image = Image::new_target_texture(
        WIDTH,
        HEIGHT,
        TextureFormat::Rgba8Unorm,
        Some(TextureFormat::Rgba8UnormSrgb),
    );
    image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = world.resource_mut::<Assets<Image>>().add(image);
    let preview = world
        .spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                width: percent(76),
                aspect_ratio: Some(WIDTH as f32 / HEIGHT as f32),
                max_height: percent(68),
                left: percent(12),
                top: percent(12),
                ..default()
            },
        ))
        .id();
    world.get_mut::<Text>(status).unwrap().0 = "Rendering offscreen…".into();

    for (mesh, color, transform) in [
        (
            Mesh::from(Circle::new(3.)),
            Color::WHITE,
            Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)),
        ),
        (
            Mesh::from(Cuboid::new(1., 1., 1.)),
            Color::srgb(0.49, 0.29, 0.73),
            Transform::from_xyz(0., 0.5, 0.),
        ),
    ] {
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(color);
        world.spawn((
            ChildOf(root),
            layer.clone(),
            Mesh3d(mesh),
            MeshMaterial3d(material),
            transform,
        ));
    }
    world.spawn((
        ChildOf(root),
        layer.clone(),
        PointLight {
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(4., 8., 4.),
    ));
    let pose = Transform::from_xyz(-2.5, 4.5, 6.).looking_at(Vec3::ZERO, Vec3::Y);
    // The host owns the device. Manually step just this scene's simulation,
    // never the Studio app or a second renderer on its device.
    let driver = external.then(|| {
        let mut scene = World::new();
        scene.spawn(pose);
        let mut update = Schedule::new(Update);
        update.add_systems(|mut poses: Query<&mut Transform>| {
            for mut pose in &mut poses {
                pose.rotate_around(Vec3::ZERO, Quat::from_rotation_y(0.35));
            }
        });
        scene.add_schedule(update);
        scene
    });
    world
        .spawn((
            ChildOf(root),
            layer,
            Camera3d::default(),
            Camera {
                order: -1,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.06, 0.09, 0.15)),
                ..default()
            },
            RenderTarget::Image(target.clone().into()),
            pose,
            Capture {
                target,
                preview,
                status,
                warmup: 40,
                frames: 0,
                driver,
            },
        ))
        .observe(receive);
}

fn drive(
    mut commands: Commands,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut captures: Query<(Entity, &mut Camera, &mut Transform, &mut Capture)>,
) {
    let step =
        !blocked.is_some_and(|b| b.0) && keys.is_some_and(|k| k.just_pressed(KeyCode::Space));
    for (entity, mut camera, mut pose, mut capture) in &mut captures {
        if !camera.is_active && step {
            if let Some(scene) = &mut capture.driver {
                scene.run_schedule(Update);
                *pose = *scene.query::<&Transform>().single(scene).unwrap();
            }
            camera.is_active = true;
            capture.warmup = 2;
        }
        if capture.warmup > 0 {
            capture.warmup -= 1;
            if capture.warmup == 0 {
                commands
                    .entity(entity)
                    .insert(ReadbackOnce::texture(capture.target.clone()));
            }
        }
    }
}

fn receive(
    event: On<ReadbackComplete>,
    mut commands: Commands,
    mut captures: Query<(&mut Camera, &mut Capture)>,
    mut images: ResMut<Assets<Image>>,
    mut labels: Query<&mut Text>,
) {
    let Ok((mut camera, mut capture)) = captures.get_mut(event.entity) else {
        return;
    };
    let image = Image::new(
        Extent3d {
            width: WIDTH,
            height: HEIGHT,
            ..default()
        },
        TextureDimension::D2,
        event.data.clone(),
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    commands
        .entity(capture.preview)
        .insert(ImageNode::new(images.add(image)));
    camera.is_active = false;
    capture.frames += 1;
    let action = if capture.driver.is_some() {
        "Space: step scene and capture"
    } else {
        "Space: capture again"
    };
    if let Ok(mut label) = labels.get_mut(capture.status) {
        label.0 = format!(
            "GPU readback #{} · {WIDTH} × {HEIGHT} · {} bytes · {action}",
            capture.frames,
            event.data.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_renderer_never_starts_a_capture_or_touches_the_host_camera() {
        let mut app = App::new();
        plugin(&mut app);
        let host = app.world_mut().spawn(Camera3d::default()).id();
        for id in ["headless_renderer", "externally_driven_headless_renderer"] {
            let world = app.world_mut();
            let root = world
                .spawn((Node::default(), Transform::default(), UiTargetCamera(host)))
                .id();
            assert!(spawn(id, root, &mut world.commands()));
            world.flush();
            app.update();
            let world = app.world_mut();
            assert_eq!(world.query::<&Capture>().iter(world).count(), 0);
            assert_eq!(world.query::<&Text>().iter(world).count(), 1);
            world.despawn(root);
            assert_eq!(world.query::<&Text>().iter(world).count(), 0);
            assert!(world.get::<Camera>(host).unwrap().is_active);
        }
    }
}
