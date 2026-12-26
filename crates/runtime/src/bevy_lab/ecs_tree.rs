//! Default query filters and recursive despawning in a live hierarchy.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    ecs::entity_disabling::Disabled,
    prelude::*,
    render::render_resource::TextureFormat,
};
use std::f32::consts::PI;

const BLUE: Color = Color::srgb_u8(83, 153, 255);
const GOLD: Color = Color::srgb_u8(255, 191, 86);
const MINT: Color = Color::srgb_u8(94, 234, 194);
const NAVY: Color = Color::srgb_u8(15, 27, 46);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            (reenable, list_shapes)
                .chain()
                .run_if(any_with_component::<ShapeList>),
            (rotate, count_sprites)
                .chain()
                .run_if(any_with_component::<Cycle>),
        ),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    match id {
        "entity_disabling" => shapes(root, commands),
        "hierarchy" => {
            commands.spawn((
                Cycle(Timer::from_seconds(5., TimerMode::Repeating)),
                label(root),
            ));
            sprites(root, commands);
            commands.queue(move |world: &mut World| viewport(world, root));
        }
        _ => return false,
    }
    true
}

fn label(root: Entity) -> impl Bundle {
    (
        ChildOf(root),
        Node {
            position_type: PositionType::Absolute,
            left: percent(10),
            top: percent(77),
            width: percent(80),
            padding: UiRect::all(px(10)),
            ..default()
        },
        BackgroundColor(NAVY),
        Text::default(),
        TextFont::from_font_size(17.),
    )
}

#[derive(Component)]
struct Shape;

#[derive(Component)]
struct ShapeList;

fn shapes(root: Entity, commands: &mut Commands) {
    commands.spawn((ShapeList, label(root)));
    for (x, name, color, radius, turn) in [
        (24., "Circle", BLUE, 50., 0.),
        (50., "Square", MINT, 5., 0.),
        (76., "Diamond", GOLD, 5., PI / 4.),
    ] {
        commands
            .spawn((
                ChildOf(root),
                Shape,
                Name::new(name),
                BackgroundColor(color),
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(x),
                    top: percent(47),
                    width: percent(14),
                    aspect_ratio: Some(1.),
                    border_radius: BorderRadius::all(percent(radius)),
                    ..default()
                },
                UiTransform {
                    translation: Val2::percent(-50., -50.),
                    rotation: Rot2::radians(turn),
                    ..default()
                },
            ))
            .observe(disable);
    }
}

fn disable(click: On<PointerClick>, blocked: Option<Res<ControlsBlocked>>, mut commands: Commands) {
    if !blocked.is_some_and(|b| b.0) {
        commands.entity(click.entity).insert(Disabled);
    }
}

fn reenable(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    blocked: Option<Res<ControlsBlocked>>,
    disabled: Query<Entity, (With<Shape>, With<Disabled>)>,
) {
    if blocked.is_some_and(|b| b.0) {
        return;
    }
    if keys.just_pressed(KeyCode::Space) {
        for entity in &disabled {
            commands.entity(entity).remove::<Disabled>();
        }
    }
}

fn list_shapes(
    enabled: Query<&Name, With<Shape>>,
    disabled: Query<&Name, (With<Shape>, With<Disabled>)>,
    mut labels: Query<&mut Text, With<ShapeList>>,
) {
    let names = |mut names: Vec<&str>| {
        names.sort_unstable();
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        }
    };
    for mut label in &mut labels {
        label.set_if_neq(Text::new(format!(
            "Normal query: {}\nWith<Disabled>: {}",
            names(enabled.iter().map(Name::as_str).collect()),
            names(disabled.iter().map(Name::as_str).collect()),
        )));
    }
}

#[derive(Component)]
struct Cycle(Timer);

#[derive(Component)]
struct Member;

fn layer() -> RenderLayers {
    RenderLayers::none().with(66)
}

fn viewport(world: &mut World, root: Entity) {
    let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
        return;
    };
    let target = images.add(Image::new_target_texture(
        640,
        400,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    world.spawn((
        ChildOf(root),
        Camera2d,
        Camera {
            order: -1,
            clear_color: ClearColorConfig::Custom(NAVY),
            ..default()
        },
        RenderTarget::Image(target.clone().into()),
        layer(),
    ));
    world.spawn((
        ChildOf(root),
        ImageNode::new(target),
        Node {
            position_type: PositionType::Absolute,
            top: percent(18),
            left: percent(50),
            height: percent(57),
            aspect_ratio: Some(1.6),
            ..default()
        },
        UiTransform::from_translation(Val2::percent(-50., 0.)),
    ));
}

fn sprites(root: Entity, commands: &mut Commands) {
    let parent = commands
        .spawn((
            ChildOf(root),
            Member,
            layer(),
            Sprite::from_color(BLUE, Vec2::splat(82.)),
        ))
        .id();
    for (y, color) in [(130., MINT), (-130., GOLD)] {
        commands.spawn((
            ChildOf(parent),
            Member,
            layer(),
            Sprite::from_color(color, Vec2::new(62., 38.)),
            Transform::from_xyz(0., y, 1.),
        ));
    }
}

fn rotate(
    mut commands: Commands,
    time: Res<Time>,
    mut cycles: Query<(&mut Cycle, &ChildOf)>,
    parents: Query<(Entity, &Children), With<Member>>,
    mut transforms: Query<&mut Transform, With<Member>>,
) {
    for (mut cycle, owner) in &mut cycles {
        if cycle.0.tick(time.delta()).just_finished() {
            sprites(owner.parent(), &mut commands);
            continue;
        }
        for (parent, children) in &parents {
            let turn = PI * time.delta_secs();
            if let Ok(mut transform) = transforms.get_mut(parent) {
                transform.rotate_z(-turn / 2.);
            }
            for child in children {
                if let Ok(mut transform) = transforms.get_mut(*child) {
                    transform.rotate_z(turn);
                }
            }
            if cycle.0.elapsed_secs() >= 4. {
                // ChildOf's linked despawn takes care of the remaining child.
                commands.entity(parent).despawn();
            } else if cycle.0.elapsed_secs() >= 2. && children.len() == 2 {
                commands.entity(children[1]).despawn();
            }
        }
    }
}

fn count_sprites(
    members: Query<(), (With<Member>, With<Sprite>)>,
    mut labels: Query<&mut Text, With<Cycle>>,
) {
    for mut label in &mut labels {
        label.set_if_neq(Text::new(match members.iter().count() {
            3 => "Parent + 2 children",
            2 => "One child removed: parent + 1 child",
            0 => "Parent removed: 0 sprites left. Restarting...",
            _ => "Unexpected sprite count",
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::{
        camera::NormalizedRenderTarget,
        picking::{
            backend::HitData,
            pointer::{Location, PointerId},
        },
    };
    use std::time::Duration;

    fn scene(id: &str) -> App {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let root = app.world_mut().spawn(Node::default()).id();
        assert!(spawn(id, root, &mut app.world_mut().commands()));
        app.world_mut().flush();
        app.update();
        app
    }

    fn readout(world: &mut World) -> &str {
        world.query::<&Text>().single(world).unwrap().0.as_str()
    }

    #[test]
    fn click_filters_shape_until_space() {
        let mut app = scene("entity_disabling");
        let world = app.world_mut();
        let entity = world
            .query_filtered::<(Entity, &Name), With<Shape>>()
            .iter(world)
            .find(|(_, name)| name.as_str() == "Circle")
            .unwrap()
            .0;
        world.trigger(PointerClick {
            entity,
            pointer: Pointer::new(
                PointerId::Mouse,
                Location {
                    target: NormalizedRenderTarget::None {
                        width: 800,
                        height: 600,
                    },
                    position: Vec2::ZERO,
                },
            ),
            button: PointerButton::Primary,
            hit: HitData::new(Entity::PLACEHOLDER, 0., None, None),
            count: 1,
            duration: Duration::from_millis(50),
        });
        world.flush();
        app.update();
        assert!(app.world().get::<Disabled>(entity).is_some());
        assert_eq!(
            readout(app.world_mut()),
            "Normal query: Diamond, Square\nWith<Disabled>: Circle"
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Space);
        app.update();
        assert!(app.world().get::<Disabled>(entity).is_none());
        assert_eq!(
            readout(app.world_mut()),
            "Normal query: Circle, Diamond, Square\nWith<Disabled>: none"
        );
    }

    #[test]
    fn rotation_child_removal_recursive_despawn_and_rebuild() {
        let mut app = scene("hierarchy");
        let world = app.world_mut();
        let (parent, children) = world
            .query_filtered::<(Entity, &Children), With<Member>>()
            .single(world)
            .unwrap();
        let (first, second) = (children[0], children[1]);
        for second_count in 1..=5 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs(1));
            app.update();
            let world = app.world_mut();
            match second_count {
                1 => {
                    for entity in [parent, first, second] {
                        assert_ne!(
                            world.get::<Transform>(entity).unwrap().rotation,
                            Quat::IDENTITY
                        );
                    }
                }
                2 => {
                    assert!(world.get_entity(second).is_err());
                    assert_eq!(world.get::<ChildOf>(first).unwrap().parent(), parent);
                }
                4 => {
                    assert!(world.get_entity(first).is_err());
                    assert!(world.get_entity(parent).is_err());
                    assert!(readout(world).contains("0 sprites"));
                }
                5 => {
                    assert_eq!(world.query::<&Sprite>().iter(world).count(), 3);
                    assert_eq!(readout(world), "Parent + 2 children");
                }
                _ => {}
            }
        }
    }
}
