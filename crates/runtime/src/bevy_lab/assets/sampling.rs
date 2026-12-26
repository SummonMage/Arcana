use bevy::{
    image::{ImageAddressMode, ImageSampler},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    ui::{widget::NodeImageMode, FocusPolicy},
};

#[derive(Component, Clone, Copy)]
enum Sample {
    Nearest,
    Linear,
    Repeat,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(Update, setup);
}

pub(crate) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let samples: &[Sample] = match id {
        "asset_settings" => &[Sample::Nearest, Sample::Linear],
        "repeated_texture" => &[Sample::Repeat],
        _ => return false,
    };
    let row = commands
        .spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                top: percent(20),
                width: percent(100),
                height: percent(76),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: percent(4),
                ..default()
            },
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ))
        .id();
    for &sample in samples {
        let aspect = match sample {
            Sample::Nearest | Sample::Linear => 1.,
            Sample::Repeat => 2.,
        };
        commands.spawn((
            ChildOf(row),
            sample,
            Node {
                width: percent(42. * aspect),
                max_width: Val::Vh(68. * aspect),
                aspect_ratio: Some(aspect),
                ..default()
            },
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
    }
    true
}

fn setup(
    mut commands: Commands,
    samples: Query<(Entity, &Sample), Added<Sample>>,
    images: Option<ResMut<Assets<Image>>>,
) {
    let Some(mut images) = images else { return };
    for (entity, sample) in &samples {
        let mut image = jewel();
        image.sampler = match sample {
            Sample::Linear => ImageSampler::linear(),
            Sample::Nearest | Sample::Repeat => ImageSampler::nearest(),
        };
        let mut node = ImageNode {
            image_mode: NodeImageMode::Stretch,
            ..default()
        };
        if matches!(sample, Sample::Repeat) {
            let sampler = image.sampler.get_or_init_descriptor();
            sampler.address_mode_u = ImageAddressMode::Repeat;
            sampler.address_mode_v = ImageAddressMode::Repeat;
            // One quad: the source rectangle is in texels, so its far UV is (6, 3).
            let extent = image.size_f32() * Vec2::new(6., 3.);
            node.rect = Some(Rect::from_corners(Vec2::ZERO, extent));
        }
        node.image = images.add(image);
        commands.entity(entity).insert(node);
    }
}

fn jewel() -> Image {
    // The gold accents in the corners join up across the tile boundaries.
    let rows = [
        "++............++",
        "+......ww......+",
        "......wcca......",
        ".....wwccca.....",
        "....wwcccaaa....",
        "...wwccccaaaa...",
        "..wwccccaaaaab..",
        ".wwccccaaaaabbb.",
        ".ccaaaabbbbbbbv.",
        "..caaabbbbbbbv..",
        "...aabbbbbbbv...",
        "....abbbbbvv....",
        ".....abbbvv.....",
        "......abvv......",
        "+......av......+",
        "++............++",
    ];
    let data = rows
        .iter()
        .flat_map(|row| row.bytes())
        .flat_map(|pixel| match pixel {
            b'+' => [255, 186, 76, 255],
            b'w' => [230, 255, 247, 255],
            b'c' => [69, 248, 221, 255],
            b'a' => [28, 173, 221, 255],
            b'b' => [64, 94, 214, 255],
            b'v' => [128, 92, 238, 255],
            _ => [16, 26, 52, 255],
        })
        .collect();
    Image::new(
        Extent3d {
            width: rows[0].len() as u32,
            height: rows.len() as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::image::ImageFilterMode;

    fn demo(id: &str) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        app.update();
        (app, root)
    }

    #[test]
    fn identical_pixels_have_distinct_magnification_filters() {
        let (mut app, root) = demo("asset_settings");
        let world = app.world_mut();
        let row = world.get::<Children>(root).unwrap()[0];
        let panels = world.get::<Children>(row).unwrap();
        assert_eq!(panels.len(), 2);
        let images = world.resource::<Assets<Image>>();
        let [left, right] = [panels[0], panels[1]].map(|entity| {
            let node = world.get::<ImageNode>(entity).unwrap();
            images.get(&node.image).unwrap()
        });
        assert_eq!(left.data, right.data);
        for (image, filter) in [
            (left, ImageFilterMode::Nearest),
            (right, ImageFilterMode::Linear),
        ] {
            let ImageSampler::Descriptor(sampler) = &image.sampler else {
                panic!("missing explicit sampler");
            };
            assert_eq!(sampler.mag_filter, filter);
        }
        world.despawn(root);
        app.update();
        assert!(app.world().resource::<Assets<Image>>().is_empty());
    }

    #[test]
    fn one_quad_wraps_in_both_directions() {
        let (mut app, _) = demo("repeated_texture");
        let world = app.world_mut();
        let node = world.query::<&ImageNode>().single(world).unwrap();
        let image = world.resource::<Assets<Image>>().get(&node.image).unwrap();
        assert_eq!(node.rect.unwrap().max / image.size_f32(), Vec2::new(6., 3.));
        let ImageSampler::Descriptor(sampler) = &image.sampler else {
            panic!("missing explicit sampler");
        };
        assert_eq!(sampler.address_mode_u, ImageAddressMode::Repeat);
        assert_eq!(sampler.address_mode_v, ImageAddressMode::Repeat);
    }
}
