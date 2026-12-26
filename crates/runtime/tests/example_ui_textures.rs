//! Run UI layout and the renderer's extraction stage without a GPU or a window surface.

use bevy::{
    camera::{CameraPlugin, RenderTargetInfo},
    ecs::schedule::ScheduleLabel,
    extract::{ExtractPlugin, MainEntity, SyncToSubWorld},
    image::TextureAtlasPlugin,
    input::InputPlugin,
    mesh::MeshPlugin,
    picking::DefaultPickingPlugins,
    prelude::*,
    render::{
        ExtractSchedule, Render, RenderApp, RenderSystems,
        render_resource::Extent3d,
    },
    text::{TextBackgroundColor, TextLayoutInfo, TextPlugin},
    ui::{UiPlugin, widget::NodeImageMode},
    ui_render::{
        ExtractedUiItem, ExtractedUiNode, ExtractedUiNodes, extract_text_decorations,
        extract_text_sections, extract_uinode_changes, extract_uinode_images,
        ui_texture_slice_pipeline::{
            ExtractedUiTextureSlice, ExtractedUiTextureSlices, extract_ui_texture_slices,
        },
    },
    ui_widgets::Button,
    window::WindowPlugin,
};

fn ui() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        WindowPlugin::default(),
        InputPlugin,
        TransformPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        TextureAtlasPlugin,
        CameraPlugin,
        TextPlugin,
        DefaultPickingPlugins,
        UiPlugin,
        ExtractPlugin::<RenderApp>::new(
            |_, _| {},
            Render::base_schedule,
            Render.intern(),
            RenderSystems::ExtractCommands.intern(),
            RenderSystems::PostCleanup.intern(),
        ),
    ));
    app.init_resource::<bevy::ui_render::GlobalUiDebugOptions>();
    app.sub_app_mut(RenderApp)
        .init_resource::<ExtractedUiNodes>()
        .init_resource::<ExtractedUiTextureSlices>()
        .add_systems(
            ExtractSchedule,
            (
                extract_uinode_changes,
                extract_uinode_images,
                extract_ui_texture_slices,
                extract_text_sections,
                extract_text_decorations,
            )
                .chain(),
        );
    app.finish();
    app.cleanup();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(1280, 720),
        scale_factor: 1.,
    });
    app.world_mut()
        .spawn((Camera2d, camera, SyncToSubWorld::<RenderApp>::default()));
    app
}

fn image(app: &mut App, size: UVec2) -> Handle<Image> {
    let mut image = Image::default();
    image.resize(Extent3d {
        width: size.x,
        height: size.y,
        depth_or_array_layers: 1,
    });
    app.world_mut().resource_mut::<Assets<Image>>().add(image)
}

fn atlas(app: &mut App, cell: u32, columns: u32) -> ImageNode {
    let layout = TextureAtlasLayout::from_grid(UVec2::splat(cell), columns, 1, None, None);
    let texture = image(app, layout.size);
    let layout = app
        .world_mut()
        .resource_mut::<Assets<TextureAtlasLayout>>()
        .add(layout);
    ImageNode::from_atlas_image(texture, TextureAtlas { layout, index: 0 })
}

fn draws(app: &App, entity: Entity) -> impl Iterator<Item = &ExtractedUiNode> {
    app.sub_app(RenderApp).world().resource::<ExtractedUiNodes>().uinodes[&MainEntity::from(entity)]
        .1
        .values()
}

fn slice(app: &App, entity: Entity) -> &ExtractedUiTextureSlice {
    let slices = app.sub_app(RenderApp).world().resource::<ExtractedUiTextureSlices>();
    let group = &slices.slices[&MainEntity::from(entity)].1;
    assert_eq!(group.len(), 1);
    group.values().next().unwrap()
}

#[test]
fn ui_texture_atlas() {
    let mut app = ui();
    let image = atlas(&mut app, 24, 7);
    let sprite = app.world_mut().spawn((
        image,
        Node { width: px(144), height: px(144), ..default() },
    )).id();
    for frame in 0..=7 {
        app.update();
        let mut items = draws(&app, sprite);
        let ExtractedUiItem::Node { rect, atlas_scaling, .. } = items.next().unwrap().item else {
            panic!("missing atlas quad");
        };
        assert!(items.next().is_none());
        assert_eq!(atlas_scaling, Some(Vec2::splat(6.)));
        assert_eq!(rect.min, Vec2::new(144. * (frame % 7) as f32, 0.));
        assert_eq!(rect.size(), Vec2::splat(144.));
        drop(items);
        let mut node = app.world_mut().get_mut::<ImageNode>(sprite).unwrap();
        let atlas = node.texture_atlas.as_mut().unwrap();
        atlas.index = (atlas.index + 1) % 7;
    }
}

fn panel(image: ImageNode, border: f32, mode: SliceScaleMode) -> ImageNode {
    image.with_mode(NodeImageMode::Sliced(TextureSlicer {
        border: BorderRect::all(border),
        center_scale_mode: mode,
        sides_scale_mode: mode,
        max_corner_scale: 1.,
    }))
}

#[test]
fn ui_texture_atlas_slice() {
    let mut app = ui();
    let image = panel(atlas(&mut app, 64, 2), 22., SliceScaleMode::Stretch);
    let button = app.world_mut().spawn((
        image,
        Node { width: px(170), height: px(135), ..default() },
    )).id();
    for index in [0, 1, 0] {
        app.world_mut().get_mut::<ImageNode>(button).unwrap().texture_atlas.as_mut().unwrap().index = index;
        app.update();
        let draw = slice(&app, button);
        let left = 64. * index as f32;
        assert_eq!(draw.atlas_rect, Some(Rect::new(left, 0., left + 64., 64.)));
        assert_eq!(draw.rect.size(), Vec2::new(170., 135.));
    }
}

#[test]
fn ui_texture_slice() {
    let mut app = ui();
    let texture = image(&mut app, UVec2::splat(64));
    for (w, h) in [(150, 150), (300, 150), (150, 300)] {
        let label = app.world_mut().spawn(Text::new("Button")).id();
        let button = app.world_mut().spawn((
            Button,
            panel(ImageNode::new(texture.clone()), 22., SliceScaleMode::Stretch),
            Node {
                width: px(w),
                height: px(h),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
        )).add_child(label).id();
        app.update();
        let draw = slice(&app, button);
        assert_eq!(draw.rect.size(), Vec2::new(w as f32, h as f32));
        assert_eq!(draw.atlas_rect, None);
        let center = app.world().get::<UiGlobalTransform>(label).unwrap().translation;
        assert!(draw.transform.translation.distance(center) < 1.);
    }
}

#[test]
fn ui_texture_slice_flip_and_tile() {
    let mut app = ui();
    app.insert_resource(UiScale(2.));
    let texture = image(&mut app, UVec2::splat(48));
    let image = panel(ImageNode::new(texture), 16., SliceScaleMode::Tile { stretch_value: 1. });
    let mut panels = Vec::new();
    for flip_x in [false, true] {
        for flip_y in [false, true] {
            let entity = app.world_mut().spawn((
                ImageNode { flip_x, flip_y, ..image.clone() },
                Node {
                    position_type: PositionType::Absolute,
                    left: px(if flip_x { 200 } else { 50 }),
                    top: px(if flip_y { 200 } else { 50 }),
                    width: px(144),
                    height: px(144),
                    ..default()
                },
            )).id();
            panels.push((entity, flip_x, flip_y));
        }
    }
    app.update();
    for (entity, x, y) in panels {
        let draw = slice(&app, entity);
        assert_eq!((draw.flip_x, draw.flip_y), (x, y));
        assert_eq!(draw.rect.size(), Vec2::splat(288.));
        assert_eq!(draw.inverse_scale_factor, 0.5);
        assert_eq!(draw.transform.translation, Vec2::new(
            if x { 544. } else { 244. },
            if y { 544. } else { 244. },
        ));
    }
}

#[test]
fn text() {
    let mut app = ui();
    let value = app.world_mut().spawn((
        TextSpan::new("9"),
        TextFont::from_font_size(33.),
        TextColor(Color::srgb(1., 0.8, 0.)),
    )).id();
    let label = app.world_mut().spawn((
        Text::new("FPS: "),
        TextFont::from_font_size(42.),
    )).add_child(value).id();
    app.update();
    let before = app.world().get::<TextLayoutInfo>(label).unwrap().size.x;
    app.world_mut().get_mut::<TextSpan>(value).unwrap().0 = "123.45".into();
    app.update();
    let layout = app.world().get::<TextLayoutInfo>(label).unwrap();
    assert!(layout.size.x > before);
    assert_eq!(layout.glyphs.iter().filter(|g| g.section_index == 1).count(), 6);
    let glyphs = draws(&app, label).filter_map(|draw| {
        if let ExtractedUiItem::Glyphs { glyphs, .. } = &draw.item {
            Some(glyphs.len())
        } else {
            None
        }
    }).sum::<usize>();
    assert_eq!(glyphs, layout.glyphs.len());
}

fn decorations(app: &App, label: Entity) -> Vec<(LinearRgba, Vec2, Vec2)> {
    draws(app, label).filter_map(|draw| {
        if let ExtractedUiItem::Node { color, rect, .. } = draw.item {
            Some((color, draw.transform.translation, rect.size()))
        } else {
            None
        }
    }).collect()
}

#[test]
fn text_background_colors() {
    let mut app = ui();
    let green = Color::srgb(0., 1., 0.);
    let blue = Color::srgb(0., 0., 1.);
    let label = app.world_mut().spawn((
        Text::new("Text span\n"),
        TextFont::from_font_size(43.),
        TextBackgroundColor(green),
        children![(
            TextSpan::new("background\ncolors"),
            TextFont::from_font_size(43.),
            TextBackgroundColor(blue),
        )],
    )).id();
    app.update();
    let mut backgrounds = decorations(&app, label);
    backgrounds.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    assert_eq!(backgrounds.len(), 3);
    let layout = app.world().get::<TextLayoutInfo>(label).unwrap();
    for ((color, _, size), run) in backgrounds.iter().zip(&layout.run_geometry) {
        assert_eq!(*color, if run.section_index == 0 { green } else { blue }.to_linear());
        assert_eq!(*size, run.bounds.size());
    }
    assert!(backgrounds[1].2.x > backgrounds[2].2.x);
}

#[test]
fn strikethrough_and_underline() {
    let mut app = ui();
    let red = Color::srgb(1., 0., 0.);
    let label = app.world_mut().spawn((
        Text::new("struck\nstruck"),
        TextFont::from_font_size(67.),
        Strikethrough,
        Underline,
        UnderlineColor(red),
    )).id();
    app.update();
    let mut lines = decorations(&app, label);
    lines.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    assert_eq!(lines.len(), 4);
    for pair in lines.chunks_exact(2) {
        assert_eq!(pair[0].0, Color::WHITE.to_linear());
        assert_eq!(pair[1].0, red.to_linear());
        assert!(pair[0].1.y < pair[1].1.y);
        assert_eq!(pair[0].2.x, pair[1].2.x);
        assert!(pair[0].2.x > pair[0].2.y);
    }
    app.world_mut().entity_mut(label).remove::<Underline>();
    app.update();
    assert_eq!(decorations(&app, label).len(), 2);
}
