//! Lose the sample view locally or exercise device loss in a separate renderer.
mod device;
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    prelude::*,
    render::render_resource::TextureFormat,
    ui::FocusPolicy,
};

const DIAL: RenderLayers = RenderLayers::layer(57);

struct View {
    camera: Entity,
    image: AssetId<Image>,
}

// The hand's transform is the animation state, independent of the disposable view.
#[derive(Component)]
struct Recovery {
    screen: Entity,
    status: Entity,
    view: Option<View>,
    remaining: f32,
    generation: u32,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, update);
    device::plugin(app);
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "render_recovery" {
        return false;
    }
    let screen = commands
        .spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            BackgroundColor(Color::srgb(0.04, 0.06, 0.1)),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ))
        .id();
    let status = commands
        .spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                bottom: percent(5),
                left: percent(6),
                ..default()
            },
            Text::new("Waiting for render target"),
            TextFont::from_font_size(20.),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ))
        .id();
    for i in 0..60 {
        let rotation = Quat::from_rotation_z(std::f32::consts::TAU * i as f32 / 60.);
        let size = if i % 5 == 0 {
            Vec2::new(8., 26.)
        } else {
            Vec2::new(4., 10.)
        };
        commands.spawn((
            ChildOf(root),
            DIAL,
            Sprite::from_color(Color::srgb(0.2, 0.82, 0.79), size),
            Transform::from_translation(rotation * Vec3::Y * 170.).with_rotation(rotation),
        ));
    }
    commands.spawn((
        ChildOf(root),
        DIAL,
        Sprite::from_color(Color::srgb(1., 0.69, 0.24), Vec2::new(10., 150.)),
        bevy::sprite::Anchor::BOTTOM_CENTER,
        Transform::from_xyz(0., 0., 1.),
        Recovery {
            screen,
            status,
            view: None,
            remaining: 0.,
            generation: 0,
        },
    ));
    true
}

fn update(
    mut commands: Commands,
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    images: Option<ResMut<Assets<Image>>>,
    mut hands: Query<(&ChildOf, &mut Transform, &mut Recovery)>,
) {
    let (Some(time), Some(mut images)) = (time, images) else {
        return;
    };
    let lose = !blocked.is_some_and(|b| b.0) && keys.is_some_and(|k| k.just_pressed(KeyCode::KeyR));
    for (parent, mut hand, mut state) in &mut hands {
        if state.view.is_some() {
            if !lose {
                hand.rotate_z(-time.delta_secs());
                continue;
            }
            let view = state.view.take().unwrap();
            commands.entity(view.camera).despawn();
            commands.entity(state.screen).remove::<ImageNode>();
            images.remove(view.image);
            commands.entity(state.status).insert(Text::new(
                "Rebuilding • simulated target loss; device remains live",
            ));
            state.remaining = 0.75;
            continue;
        }

        state.remaining -= time.delta_secs();
        if state.remaining > 0. {
            continue;
        }
        let target = images.add(Image::new_target_texture(
            960,
            540,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ));
        let camera = commands
            .spawn((
                ChildOf(parent.parent()),
                DIAL,
                Camera2d,
                Camera {
                    order: -10,
                    clear_color: ClearColorConfig::Custom(Color::srgb(0.06, 0.1, 0.17)),
                    ..default()
                },
                RenderTarget::Image(target.clone().into()),
            ))
            .id();
        state.view = Some(View {
            camera,
            image: target.id(),
        });
        state.generation += 1;
        commands.entity(state.screen).insert(ImageNode::new(target));
        commands
            .entity(state.status)
            .insert(Text::new(format!("Live • target #{}", state.generation)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn loss_replaces_only_the_view_and_resumes_the_same_hand() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Time>();
        plugin(&mut app);
        let world = app.world_mut();
        let host = world.spawn(Camera2d).id();
        let root = world
            .spawn((Node::default(), Transform::default(), UiTargetCamera(host)))
            .id();
        assert!(spawn("render_recovery", root, &mut world.commands()));
        world.flush();
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(250));
        world.run_schedule(Update);
        world.run_schedule(Update);
        let (hand, state) = world.query::<(Entity, &Recovery)>().single(world).unwrap();
        let screen = state.screen;
        let old = state.view.as_ref().unwrap();
        let (camera, image) = (old.camera, old.image);
        let rotation = world.get::<Transform>(hand).unwrap().rotation;
        assert_ne!(rotation, Quat::IDENTITY);
        assert!(world.resource::<Assets<Image>>().contains(image));

        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyR);
        world.run_schedule(Update);
        assert!(world.get_entity(camera).is_err());
        assert!(!world.resource::<Assets<Image>>().contains(image));
        assert!(world.get::<ImageNode>(screen).is_none());
        assert!(world.get::<Camera>(host).is_some());

        world.resource_mut::<ButtonInput<KeyCode>>().clear();
        for _ in 0..3 {
            world.run_schedule(Update);
        }
        let new = world.get::<Recovery>(hand).unwrap().view.as_ref().unwrap();
        assert_ne!(new.camera, camera);
        assert_ne!(new.image, image);
        assert!(world.resource::<Assets<Image>>().contains(new.image));
        assert_eq!(
            world.get::<ImageNode>(screen).unwrap().image.id(),
            new.image
        );
        assert!(matches!(world.get::<RenderTarget>(new.camera),
            Some(RenderTarget::Image(t)) if t.handle.id() == new.image));
        let restored_camera = new.camera;
        assert_eq!(world.get::<Transform>(hand).unwrap().rotation, rotation);
        world.run_schedule(Update);
        assert_ne!(world.get::<Transform>(hand).unwrap().rotation, rotation);
        world.despawn(root);
        assert!(world.get_entity(restored_camera).is_err());
        assert!(world.get_entity(hand).is_err());
        assert!(world.get::<Camera>(host).is_some());
    }
}
