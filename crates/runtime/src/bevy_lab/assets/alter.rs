use crate::bevy_controls::ControlsBlocked;
use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

#[derive(Component)]
struct Right {
    left: Entity,
    alternate: Handle<Image>,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(Update, alter);
}

// Keep both textures local to the demo. Inverting all four channels turns
// the bird into a cutout in the previously transparent background.
fn icon(rows: [&str; 12]) -> Image {
    let pixels = rows
        .iter()
        .flat_map(|row| row.bytes())
        .flat_map(|pixel| match pixel {
            b'#' => [82, 210, 245, 255],
            b'+' => [255, 183, 57, 255],
            b'o' => [25, 39, 61, 255],
            _ => [33, 110, 32, 0],
        })
        .collect();
    let mut image = Image::new(
        Extent3d {
            width: 12,
            height: 12,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::all(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "alter_sprite" {
        return false;
    }
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err() {
            return;
        }
        let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
            return;
        };
        let shared = images.add(icon([
            "............",
            "......###...",
            ".....###o#..",
            ".....#####++",
            ".#...#####..",
            ".##+######..",
            ".#+++#####..",
            "..#######...",
            "...#####....",
            "....+.+.....",
            "...++..++...",
            "............",
        ]));
        let alternate = images.add(icon([
            "............",
            ".....++.....",
            ".....++.....",
            "....++++....",
            ".++++++++++.",
            "..++o++o++..",
            "...++++++...",
            "...++++++...",
            "..+++..+++..",
            "..++....++..",
            "............",
            "............",
        ]));
        let stage = world
            .spawn((
                Node {
                    width: percent(100),
                    height: percent(100),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    row_gap: px(20),
                    ..default()
                },
                ChildOf(root),
            ))
            .id();
        let row = world
            .spawn((
                Node {
                    width: percent(100),
                    height: percent(55),
                    justify_content: JustifyContent::SpaceEvenly,
                    align_items: AlignItems::Center,
                    ..default()
                },
                ChildOf(stage),
            ))
            .id();
        let sprite = || {
            (
                ImageNode::new(shared.clone()),
                Node {
                    width: percent(38),
                    max_width: px(260),
                    aspect_ratio: Some(1.0),
                    ..default()
                },
                ChildOf(row),
            )
        };
        let left = world.spawn((Name::new("Left"), sprite())).id();
        world.spawn((Name::new("Right"), sprite(), Right { left, alternate }));
        world.spawn((
            Text::new(
                "Space: swap the right image handle\nEnter: invert the left image wherever it is used",
            ),
            TextFont::from_font_size(18.0),
            ChildOf(stage),
        ));
    });
    true
}

fn alter(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    images: Option<ResMut<Assets<Image>>>,
    left: Query<&ImageNode, Without<Right>>,
    mut sprites: Query<(&Right, &mut ImageNode)>,
) {
    let (Some(keys), Some(mut images)) = (keys, images) else {
        return;
    };
    if blocked.is_some_and(|gate| gate.0) {
        return;
    }
    for (right, mut node) in &mut sprites {
        let Ok(shared) = left.get(right.left) else {
            continue;
        };
        if keys.just_pressed(KeyCode::Space) {
            node.image = if node.image == shared.image {
                right.alternate.clone()
            } else {
                shared.image.clone()
            };
        }
        if keys.just_pressed(KeyCode::Enter) {
            let Some(mut image) = images.get_mut(&shared.image) else {
                continue;
            };
            for byte in image.data.iter_mut().flatten() {
                *byte = 255 - *byte;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("alter_sprite", root, &mut world.commands()));
        world.flush();
        let (right, state) = world.query::<(Entity, &Right)>().single(world).unwrap();
        let left = state.left;
        (app, left, right)
    }

    fn press(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(key);
        app.update();
    }

    fn snapshot(app: &App, entity: Entity) -> (AssetId<Image>, Vec<u8>) {
        let id = app.world().get::<ImageNode>(entity).unwrap().image.id();
        let images = app.world().resource::<Assets<Image>>();
        (id, images.get(id).unwrap().data.clone().unwrap())
    }

    #[test]
    fn enter_edits_shared_pixels_and_space_only_swaps_the_right_handle() {
        let (mut app, left, right) = setup();
        let original = snapshot(&app, left);
        assert_eq!(snapshot(&app, right), original);

        press(&mut app, KeyCode::Enter);
        let inverted = snapshot(&app, left);
        assert_eq!(inverted.0, original.0);
        assert_eq!(
            inverted.1,
            original.1.iter().map(|b| 255 - b).collect::<Vec<_>>()
        );
        assert_eq!(snapshot(&app, right), inverted);

        press(&mut app, KeyCode::Space);
        let alternate = snapshot(&app, right);
        assert_ne!(alternate.0, original.0);
        assert_ne!(alternate.1, inverted.1);
        assert_eq!(snapshot(&app, left), inverted);

        press(&mut app, KeyCode::Enter);
        assert_eq!(snapshot(&app, left), original);
        assert_eq!(snapshot(&app, right), alternate);
        press(&mut app, KeyCode::Space);
        assert_eq!(snapshot(&app, right), original);
    }

    #[test]
    fn blocked_controls_leave_both_images_untouched() {
        let (mut app, left, right) = setup();
        let original = snapshot(&app, left);
        app.insert_resource(ControlsBlocked(true));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Space);
        assert_eq!(snapshot(&app, left), original);
        assert_eq!(snapshot(&app, right), original);
    }
}
