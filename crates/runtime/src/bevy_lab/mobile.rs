//! Shared touch scene for the embedded preview and standalone mobile entry point.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    audio::Volume,
    input_focus::{
        tab_navigation::{TabGroup, TabIndex},
        AutoFocus,
    },
    prelude::*,
    ui_widgets::{Activate, ActivateOnPress, Button},
};
use std::time::Duration;

#[derive(Component)]
struct MobileCube {
    bounce: f32,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, animate.run_if(any_with_component::<MobileCube>));
}

pub fn mobile_main() -> AppExit {
    let mut app = App::new();
    app.add_plugins((DefaultPlugins, plugin))
        .add_systems(Startup, standalone);
    app.run()
}

fn standalone(mut commands: Commands) {
    let camera = commands.spawn(Camera3d::default()).id();
    let root = commands.spawn((
        Node { width: percent(100), height: percent(100), ..default() },
        Transform::default(),
        UiTargetCamera(camera),
    )).id();
    spawn("bevy_mobile_example:bin", root, &mut commands);
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if !matches!(id, "bevy_mobile_example" | "bevy_mobile_example:bin") {
        return false;
    }
    commands.queue(move |world: &mut World| {
        let Some(&UiTargetCamera(camera)) = world.get::<UiTargetCamera>(root) else {
            return;
        };
        let Some(&view) = world.get::<Transform>(camera) else {
            return;
        };
        if !world.contains_resource::<Assets<Mesh>>()
            || !world.contains_resource::<Assets<StandardMaterial>>()
        {
            return;
        }
        let stage = world
            .spawn((
                ChildOf(root),
                Visibility::default(),
                Transform::from_translation(view.transform_point(Vec3::NEG_Z * 5.))
                    .with_rotation(view.rotation),
            ))
            .id();
        let cube = world.resource_mut::<Assets<Mesh>>().add(Cuboid::default());
        let ring = world
            .resource_mut::<Assets<Mesh>>()
            .add(Torus::new(0.76, 0.86));
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let gold = materials.add(Color::srgb(1., 0.56, 0.08));
        let mint = materials.add(Color::srgb(0.05, 0.85, 0.74));
        let cube = world
            .spawn((
                ChildOf(stage),
                MobileCube { bounce: 0. },
                Mesh3d(cube),
                MeshMaterial3d(gold),
                Transform::from_rotation(Quat::from_rotation_x(0.45)),
            ))
            .id();
        world.spawn((
            ChildOf(stage),
            Mesh3d(ring),
            MeshMaterial3d(mint),
            Transform::from_xyz(0., -0.84, 0.).with_rotation(Quat::from_rotation_x(0.3)),
        ));
        world.spawn((
            ChildOf(stage),
            PointLight {
                intensity: 55_000.,
                range: 6.,
                ..default()
            },
            Transform::from_xyz(-2., 2., 2.),
        ));

        world.entity_mut(root).insert(TabGroup::new(0));
        // Button unifies touch, mouse and focused Space/Enter. Do not also handle
        // raw touch events: one tap must generate only one activation.
        world
            .spawn((
                ChildOf(root),
                Button,
                ActivateOnPress,
                TabIndex(0),
                AutoFocus,
                Node {
                    position_type: PositionType::Absolute,
                    bottom: percent(6),
                    left: percent(20),
                    width: percent(60),
                    min_height: px(60),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(Color::srgb(0.02, 0.34, 0.35)),
                children![(
                    Text::new("Play tone"),
                    TextFont::from_font_size(22.),
                    Pickable::IGNORE
                )],
            ))
            .observe(
                move |_: On<Activate>,
                      mut cubes: Query<&mut MobileCube>,
                      blocked: Option<Res<ControlsBlocked>>,
                      pitches: Option<ResMut<Assets<Pitch>>>,
                      mut commands: Commands| {
                    if blocked.is_some_and(|blocked| blocked.0) {
                        return;
                    }
                    let Ok(mut cube) = cubes.get_mut(cube) else {
                        return;
                    };
                    cube.bounce = 1.;
                    if let Some(mut pitches) = pitches {
                        let tone = pitches.add(Pitch::new(520., Duration::from_millis(140)));
                        commands.spawn((
                            ChildOf(root),
                            AudioPlayer(tone),
                            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(0.15)),
                        ));
                    }
                },
            );
    });
    true
}

fn animate(time: Res<Time>, mut cubes: Query<(&mut MobileCube, &mut Transform)>) {
    for (mut cube, mut pose) in &mut cubes {
        cube.bounce = (cube.bounce - 2. * time.delta_secs()).max(0.);
        pose.translation.y = 0.56 * (cube.bounce * std::f32::consts::PI).sin();
        pose.rotate_local_y(time.delta_secs() * (0.8 + cube.bounce * 5.));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{
        camera::NormalizedRenderTarget,
        picking::{
            backend::HitData,
            events::{Pointer, PointerPress},
            pointer::{Location, PointerButton, PointerId},
        },
        ui_widgets::ButtonPlugin,
    };

    #[test]
    fn touch_activates_one_scoped_tone_without_an_audio_device() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, ButtonPlugin))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Pitch>>();
        plugin(&mut app);
        let world = app.world_mut();
        let camera = world.spawn(Camera3d::default()).id();
        let root = world
            .spawn((
                Node::default(),
                Transform::default(),
                UiTargetCamera(camera),
            ))
            .id();
        assert!(!spawn("unknown", root, &mut world.commands()));
        assert!(spawn("bevy_mobile_example", root, &mut world.commands()));
        world.flush();
        app.update();
        let world = app.world_mut();
        let mut players = world.query::<(&AudioPlayer<Pitch>, &ChildOf)>();
        assert_eq!(players.iter(world).count(), 0);
        let button = world
            .query_filtered::<Entity, With<Button>>()
            .single(world)
            .unwrap();
        world.trigger(PointerPress {
            entity: button,
            pointer: Pointer::new(
                PointerId::Touch(7),
                Location {
                    target: NormalizedRenderTarget::None {
                        width: 320,
                        height: 640,
                    },
                    position: Vec2::new(160., 570.),
                },
            ),
            hit: HitData::new(camera, 0., None, None),
            button: PointerButton::Primary,
            count: 1,
        });
        world.flush();
        let (player, parent) = players.single(world).unwrap();
        assert_eq!(parent.parent(), root);
        let tone = world.resource::<Assets<Pitch>>().get(&player.0).unwrap();
        assert_eq!(tone.duration, Duration::from_millis(140));
        assert_eq!(
            world.query::<&MobileCube>().single(world).unwrap().bounce,
            1.
        );
        world.despawn(root);
        assert_eq!(players.iter(world).count(), 0);
        assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 0);
        assert!(world.get_entity(camera).is_ok());
    }
}
