use bevy::{
    ecs::message::MessageCursor,
    input::keyboard::KeyboardInput,
    prelude::*,
    text::{
        FontAtlasSet, FontCx, FontStyle, FontVariationTag, FontVariations, FontWidth,
        GenericFontFamily, LetterSpacing, LineBreak, StrikethroughColor, TextBackgroundColor,
        TextLayoutInfo, UnderlineColor,
    },
};

const MINT: Color = Color::srgb(0.39, 0.92, 0.78);
const CORAL: Color = Color::srgb(1.0, 0.46, 0.38);
const SAMPLE: &str = "Pack my box with five dozen liquor jugs.";

#[derive(Component)]
struct Probe {
    stats: Entity,
    atlas: Option<Entity>,
}

#[derive(Component)]
struct WrapSample;

#[derive(Component)]
struct SpacingLabel(Entity);

#[derive(Component)]
struct Catalog {
    names: Vec<String>,
    rows: Vec<Entity>,
    page: usize,
}

pub(super) fn plugin(app: &mut App) {
    app.add_systems(Update, (edit_sample, navigate, inspect_layout));
}

fn label(parent: Entity, content: impl Into<String>, size: f32) -> impl Bundle {
    (
        Text::new(content),
        TextFont::from_font_size(size),
        ChildOf(parent),
    )
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let title = match id {
        "text_debug" => "Text layout   /   Type to edit, Backspace to erase",
        "strikethrough_and_underline" => "Text decorations",
        "letter_spacing" => "Letter spacing   /   Left and Right adjust tracking",
        "text_wrap_debug" => "Line breaking   /   Left and Right adjust width",
        "font_query" => "Font query",
        "font_weights" => "Font weights",
        "font_variations" => "Variable font axes",
        "font_atlas_debug" => "Glyph atlas   /   Type to add glyphs",
        "generic_font_families" => "Generic font families",
        "system_fonts" => "System fonts   /   Left and Right turn pages",
        "inline_image" => "Inline images",
        _ => return false,
    };
    let panel = commands
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexStart,
                padding: px(22).all(),
                row_gap: px(9),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.045, 0.065, 0.11)),
            ChildOf(root),
        ))
        .id();
    commands.spawn((label(panel, title, 20.), TextColor(MINT)));
    match id {
        "text_debug" | "font_atlas_debug" => {
            let sample = commands
                .spawn((
                    label(panel, SAMPLE, 32.),
                    TextBackgroundColor(Color::srgb(0.13, 0.21, 0.32)),
                ))
                .id();
            let stats = commands.spawn(label(panel, "", 16.)).id();
            let atlas = (id == "font_atlas_debug").then(|| {
                commands
                    .spawn((
                        ImageNode::default(),
                        Node {
                            width: px(320),
                            max_width: percent(100),
                            aspect_ratio: Some(1.),
                            ..default()
                        },
                        ChildOf(panel),
                    ))
                    .id()
            });
            commands.entity(sample).insert(Probe { stats, atlas });
        }
        "strikethrough_and_underline" => {
            commands.spawn((
                label(panel, "Strikethrough", 36.),
                Strikethrough,
                StrikethroughColor(CORAL),
            ));
            commands.spawn((
                label(panel, "Underline", 36.),
                Underline,
                UnderlineColor(MINT),
            ));
            commands.spawn((
                label(panel, "Both decorations", 36.),
                Underline,
                UnderlineColor(MINT),
                Strikethrough,
                StrikethroughColor(CORAL),
            ));
            let line = commands.spawn(label(panel, "Revision: ", 28.)).id();
            commands.spawn((
                TextSpan::new("yesterday"),
                TextFont::from_font_size(28.),
                Strikethrough,
                TextColor(CORAL),
                ChildOf(line),
            ));
            commands.spawn((
                TextSpan::new(" today"),
                TextFont::from_font_size(28.),
                Underline,
                TextColor(MINT),
                ChildOf(line),
            ));
        }
        "letter_spacing" => {
            for spacing in [
                LetterSpacing::Px(-2.),
                LetterSpacing::Px(0.),
                LetterSpacing::Px(3.),
                LetterSpacing::Rem(0.5),
            ] {
                let caption = commands
                    .spawn((label(panel, format!("{spacing:?}"), 15.), TextColor(MINT)))
                    .id();
                commands.spawn((
                    label(panel, "Typography 0123", 32.),
                    spacing,
                    SpacingLabel(caption),
                ));
            }
        }
        "text_wrap_debug" => {
            for mode in [
                LineBreak::WordBoundary,
                LineBreak::AnyCharacter,
                LineBreak::WordOrCharacter,
                LineBreak::NoWrap,
            ] {
                commands.spawn((label(panel, format!("{mode:?}"), 15.), TextColor(MINT)));
                commands.spawn((
                    label(
                        panel,
                        "How will Supercalifragilisticexpialidocious wrap?",
                        18.,
                    ),
                    TextLayout::linebreak(mode),
                    Node {
                        width: px(260),
                        min_width: px(0),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.13, 0.21, 0.32)),
                    WrapSample,
                ));
            }
        }
        "inline_image" => commands.queue(move |world: &mut World| {
            let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
                world.spawn(label(panel, "Image assets are unavailable.", 18.));
                return;
            };
            let image = images.add(diamond());
            let line = world.spawn(label(panel, "Collect a ", 32.)).id();
            for (size, color, text) in [(26., CORAL, " and a "), (48., MINT, " to open the gate.")]
            {
                world.spawn((
                    InlineImage {
                        image: image.clone(),
                        color,
                        width: Some(size),
                        height: Some(size),
                        ..default()
                    },
                    ChildOf(line),
                ));
                world.spawn((
                    TextSpan::new(text),
                    TextFont::from_font_size(32.),
                    ChildOf(line),
                ));
            }
        }),
        _ => {
            let id = id.to_owned();
            commands.queue(move |world: &mut World| font_samples(world, panel, &id));
        }
    }
    true
}

fn diamond() -> Image {
    let mut image = Image::default();
    let mut size = image.texture_descriptor.size;
    size.width = 32;
    size.height = 32;
    image.resize(size);
    for y in 0..size.height {
        for x in 0..size.width {
            let distance = x.abs_diff(16) + y.abs_diff(16);
            let alpha = if (5..=15).contains(&distance) { 255 } else { 0 };
            image
                .pixel_bytes_mut(UVec3::new(x, y, 0))
                .unwrap()
                .copy_from_slice(&[255, 255, 255, alpha]);
        }
    }
    image
}

fn font_samples(world: &mut World, panel: Entity, id: &str) {
    let Some(mut fonts) = world.get_resource_mut::<FontCx>() else {
        world.spawn(label(panel, "Font discovery is unavailable.", 18.));
        return;
    };
    if id == "generic_font_families" {
        use GenericFontFamily::*;
        let samples = [Serif, SansSerif, Monospace, Cursive, Fantasy, SystemUi].map(|family| {
            let source = FontSource::Generic(family);
            let name = fonts.get_family(&source).map(str::to_owned);
            (family, source, name)
        });
        for (family, source, name) in samples {
            if let Some(name) = name {
                world.spawn((
                    Text::new(format!("{family:?} / {name}    Aa 123")),
                    TextFont {
                        font: source,
                        font_size: 23.0.into(),
                        ..default()
                    },
                    ChildOf(panel),
                ));
            } else {
                world.spawn(label(panel, format!("{family:?} / not mapped"), 18.));
            }
        }
        return;
    }
    let mut names: Vec<_> = fonts.collection.family_names().map(str::to_owned).collect();
    names.sort_unstable();
    names.dedup();
    if names.is_empty() {
        world.spawn(label(panel, "No font families were discovered.", 18.));
        return;
    }
    if id == "system_fonts" {
        let rows = (0..names.len().min(9))
            .map(|_| world.spawn(label(panel, "", 23.)).id())
            .collect();
        world.entity_mut(panel).insert(Catalog {
            names,
            rows,
            page: 0,
        });
        return;
    }
    // Prefer a variable face, then the family with the widest choice of static faces.
    let mut best = None;
    let mut score = 0;
    for name in &names {
        let Some(family) = fonts.collection.family_by_name(name) else {
            continue;
        };
        let Some(face) = family.default_font() else {
            continue;
        };
        if id == "font_variations" {
            if let Some(axis) = face.axes().iter().find(|axis| axis.min < axis.max) {
                let tag = axis.tag.to_be_bytes();
                let (min, max) = (axis.min, axis.max);
                world.spawn(label(
                    panel,
                    format!("{name} / {}", String::from_utf8_lossy(&tag)),
                    19.,
                ));
                for i in 0..=4 {
                    let value = min + (max - min) * i as f32 / 4.;
                    world.spawn((
                        Text::new(format!("{value:6.1}   Variable type")),
                        TextFont {
                            font_variations: FontVariations::builder()
                                .set(FontVariationTag::new(&tag), value)
                                .build(),
                            ..TextFont::from_font_size(32.).with_family(name.as_str())
                        },
                        ChildOf(panel),
                    ));
                }
                return;
            }
        } else if family.fonts().len() > score || face.has_weight_axis() {
            best = Some(name);
            score = family.fonts().len();
            if face.has_weight_axis() || score >= 12 {
                break;
            }
        }
    }
    let Some(name) = best else {
        let message = if id == "font_variations" {
            "No variable face found. Install a variable font to sample its axes."
        } else {
            "No usable font face found."
        };
        world.spawn(label(panel, message, 18.));
        return;
    };
    world.spawn(label(
        panel,
        format!("{name} / nearest available face"),
        18.,
    ));
    let base = TextFont::from_font_size(24.).with_family(name.as_str());
    if id == "font_weights" {
        for weight in (100..=900).step_by(100) {
            world.spawn((
                Text::new(format!("{weight}    The quick brown fox")),
                base.clone().with_font_weight(FontWeight(weight)),
                ChildOf(panel),
            ));
        }
    } else {
        let normal = FontWeight::NORMAL;
        let bold = FontWeight::BOLD;
        let width = FontWidth::NORMAL;
        for (request, weight, style, width) in [
            ("Regular", normal, FontStyle::Normal, width),
            ("Bold", bold, FontStyle::Normal, width),
            ("Italic", normal, FontStyle::Italic, width),
            ("Bold italic", bold, FontStyle::Italic, width),
            ("Condensed", normal, FontStyle::Normal, FontWidth::CONDENSED),
        ] {
            world.spawn((
                Text::new(format!("{request}    Aa Bb 0123")),
                TextFont {
                    weight,
                    style,
                    width,
                    ..base.clone()
                },
                ChildOf(panel),
            ));
        }
    }
}

fn navigate(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut wraps: Query<&mut Node, With<WrapSample>>,
    mut spacing: Query<(&SpacingLabel, &mut LetterSpacing)>,
    mut catalogs: Query<&mut Catalog>,
    mut rows: Query<(&mut Text, &mut TextFont)>,
) {
    let step = keys.map_or(0, |keys| {
        keys.just_pressed(KeyCode::ArrowRight) as i32 - keys.just_pressed(KeyCode::ArrowLeft) as i32
    });
    if step != 0 {
        for (caption, mut tracking) in &mut spacing {
            *tracking = match *tracking {
                LetterSpacing::Px(v) => LetterSpacing::Px((v + step as f32).clamp(-6., 12.)),
                LetterSpacing::Rem(v) => {
                    LetterSpacing::Rem((v + step as f32 / 16.).clamp(-0.25, 1.))
                }
            };
            if let Ok((mut text, _)) = rows.get_mut(caption.0) {
                text.0 = format!("{:?}", *tracking);
            }
        }
        for mut node in &mut wraps {
            if let Val::Px(width) = node.width {
                node.width = px((width + 32. * step as f32).clamp(140., 640.));
            }
        }
    }
    for mut catalog in &mut catalogs {
        if step == 0 && !catalog.is_added() {
            continue;
        }
        let count = catalog.rows.len();
        let pages = catalog.names.len().div_ceil(count);
        catalog.page = (catalog.page as i32 + step).rem_euclid(pages as i32) as usize;
        for (index, &row) in catalog.rows.iter().enumerate() {
            let Ok((mut text, mut font)) = rows.get_mut(row) else {
                continue;
            };
            let index = catalog.page * count + index;
            if let Some(name) = catalog.names.get(index) {
                text.0 = format!(
                    "{} / {}    {name}    Aa Zz 0123",
                    index + 1,
                    catalog.names.len()
                );
                font.font = FontSource::family(name.as_str());
            } else {
                text.0.clear();
            }
        }
    }
}

fn edit_sample(
    input: Option<Res<Messages<KeyboardInput>>>,
    mut cursor: Local<MessageCursor<KeyboardInput>>,
    mut probes: Query<&mut Text, With<Probe>>,
) {
    let Some(input) = input else { return };
    for event in cursor.read(&input).filter(|event| event.state.is_pressed()) {
        for mut text in &mut probes {
            if event.key_code == KeyCode::Backspace {
                text.0.pop();
            } else if let Some(chars) = &event.text {
                text.0.extend(chars.chars().filter(|c| !c.is_control()));
            }
        }
    }
}

fn inspect_layout(
    probes: Query<(&Probe, &TextLayoutInfo), Changed<TextLayoutInfo>>,
    mut stats: Query<&mut Text>,
    atlases: Option<Res<FontAtlasSet>>,
    mut images: Query<&mut ImageNode>,
) {
    for (probe, layout) in &probes {
        let lines = layout.glyphs.last().map_or(0, |glyph| glyph.line_index + 1);
        if let Ok(mut text) = stats.get_mut(probe.stats) {
            text.0 = format!(
                "{} glyphs   /   {lines} lines   /   {:.0} x {:.0} px",
                layout.glyphs.len(),
                layout.size.x,
                layout.size.y
            );
        }
        let (Some(entity), Some(atlases), Some(glyph)) =
            (probe.atlas, atlases.as_ref(), layout.glyphs.last())
        else {
            continue;
        };
        if let Some(atlas) = atlases
            .values()
            .flatten()
            .find(|atlas| atlas.texture.id() == glyph.atlas_info.texture)
        {
            if let Ok(mut image) = images.get_mut(entity) {
                image.image = atlas.texture.clone();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_controls_resize_all_four_modes_together() {
        let mut app = App::new();
        plugin(&mut app);
        app.init_resource::<ButtonInput<KeyCode>>();
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(!spawn("unknown", root, &mut world.commands()));
        assert!(spawn("text_wrap_debug", root, &mut world.commands()));
        world.flush();
        assert_eq!(world.get::<Children>(root).unwrap().len(), 1);
        world
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ArrowLeft);
        app.update();
        let world = app.world_mut();
        let mut samples = world.query_filtered::<(&Node, &TextLayout), With<WrapSample>>();
        let mut modes = Vec::new();
        for (node, layout) in samples.iter(world) {
            assert_eq!(node.width, px(228));
            assert!(!modes.contains(&layout.linebreak));
            modes.push(layout.linebreak);
        }
        assert_eq!(modes.len(), 4);
    }

    #[test]
    fn inline_images_share_a_generated_texture_and_text_parent() {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        let root = world.spawn(Node::default()).id();
        assert!(spawn("inline_image", root, &mut world.commands()));
        world.flush();
        let mut icons = world.query::<(&InlineImage, &ChildOf)>();
        let icons: Vec<_> = icons.iter(&world).collect();
        assert_eq!(icons.len(), 2);
        assert_eq!(icons[0].1.parent(), icons[1].1.parent());
        assert!(world.get::<Text>(icons[0].1.parent()).is_some());
        assert_eq!(icons[0].0.image, icons[1].0.image);
        assert_ne!(icons[0].0.width, icons[1].0.width);
        let images = world.resource::<Assets<Image>>();
        let texture = images.get(&icons[0].0.image).unwrap();
        assert_eq!(
            texture.pixel_bytes(UVec3::new(16, 6, 0)).unwrap(),
            &[255; 4]
        );
        assert_eq!(texture.pixel_bytes(UVec3::new(16, 16, 0)).unwrap()[3], 0);
    }
}
