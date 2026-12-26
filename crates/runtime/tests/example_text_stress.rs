//! Bounded CPU versions of Bevy's UI and text stress examples. Use the bundled font
//! instead of the examples' external fonts, and deterministic samples instead of RNG.

use std::time::Duration;

use bevy::{
    asset::AssetPlugin,
    camera::{CameraPlugin, RenderTarget, primitives::Aabb},
    color::palettes::css::{BLUE, DARK_CYAN, GREEN, LIME, ORANGE, ORANGE_RED, RED, YELLOW},
    image::ImagePlugin,
    input::InputPlugin,
    mesh::MeshPlugin,
    picking::{DefaultPickingPlugins, hover::Hovered, pointer::{Location, PointerAction, PointerId, PointerInput}},
    prelude::*,
    render::{camera::camera_system, texture::ManualTextureViews},
    sprite::{Anchor, SpritePlugin, Text2d},
    text::{FontAtlasSet, FontHinting, LineBreak, TextBounds, TextLayoutInfo, TextPlugin},
    time::TimeUpdateStrategy,
    ui::{InterpolationColorSpace, UiPlugin},
    ui_widgets::Button,
    window::{PrimaryWindow, WindowPlugin, WindowResolution},
};

fn scene() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        AssetPlugin::default(),
        WindowPlugin {
            primary_window: Some(Window {
                resolution: WindowResolution::new(1200, 600),
                ..default()
            }),
            ..default()
        },
        InputPlugin,
        DefaultPickingPlugins,
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
        TextPlugin,
        SpritePlugin,
        UiPlugin,
    ))
    .init_resource::<ManualTextureViews>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
    .add_systems(PostUpdate, camera_system.in_set(bevy::camera::CameraUpdateSystems));
    let camera = app.world_mut().spawn(Camera2d).id();
    (app, camera)
}

fn get<T: Component>(app: &App, id: Entity) -> &T {
    app.world().get::<T>(id).unwrap()
}

fn font(size: f32) -> TextFont {
    TextFont { font_size: FontSize::Px(size), ..default() }
}

fn atlas_bytes(app: &App) -> u64 {
    app.world().resource::<FontAtlasSet>().total_bytes(app.world().resource::<Assets<Image>>())
}

#[test]
fn many_buttons() {
    // The grid + text variant. Pick through the label, then move to a different cell.
    #[derive(Component)]
    struct IdleColor(Color);
    fn recolor(mut buttons: Query<(&Hovered, &mut BackgroundColor, &IdleColor), Changed<Hovered>>) {
        for (hovered, mut bg, idle) in &mut buttons {
            bg.0 = if hovered.get() { ORANGE_RED.into() } else { idle.0 };
        }
    }
    let (mut app, _) = scene();
    app.add_systems(Update, recolor);
    let root = app.world_mut().spawn(Node {
        width: percent(100),
        height: percent(100),
        display: Display::Grid,
        grid_template_columns: RepeatedGridTrack::flex(10, 1.),
        grid_template_rows: RepeatedGridTrack::flex(10, 1.),
        ..default()
    }).id();
    let mut buttons = Vec::new();
    for i in 0..100 {
        let idle = Color::hsl(((i % 10) % (i / 10).max(1)) as f32 * 36., 0.9, 0.8);
        let button = app.world_mut().spawn((
            Button,
            Hovered::default(),
            BackgroundColor(idle),
            IdleColor(idle),
            Node {
                width: vw(9.),
                height: vh(9.),
                margin: UiRect::axes(vw(0.45), vh(0.45)),
                border: UiRect::all(vmin(0.45)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            ChildOf(root),
        )).id();
        let label = app.world_mut().spawn((
            Text::new(format!("{}, ", i / 10)),
            font(7.),
            TextColor(Color::srgb(0.5, 0.2, 0.2)),
            Pickable::IGNORE,
            ChildOf(button),
        )).id();
        app.world_mut().spawn((
            TextSpan::new((i % 10).to_string()),
            font(7.),
            TextColor(Color::srgb(0.2, 0.2, 0.5)),
            ChildOf(label),
        ));
        buttons.push((button, label, idle));
    }
    app.update();
    let window = app.world_mut().query_filtered::<Entity, With<PrimaryWindow>>().single(app.world()).unwrap();
    let target = RenderTarget::Window(Default::default()).normalize(Some(window)).unwrap();
    for i in [0, 99] {
        let position = get::<UiGlobalTransform>(&app, buttons[i].0).translation;
        app.world_mut().write_message(PointerInput::new(
            PointerId::Mouse,
            Location {
                target: target.clone(),
                position,
            },
            PointerAction::Move { delta: Vec2::ZERO },
        ));
        app.update();
        for (j, &(button, label, idle)) in buttons.iter().enumerate() {
            assert_eq!(get::<ComputedNode>(&app, button).size(), Vec2::new(108., 54.));
            assert_eq!(get::<TextLayoutInfo>(&app, label).glyphs.last().unwrap().section_index, 1);
            assert_eq!(get::<BackgroundColor>(&app, button).0, if i == j { ORANGE_RED.into() } else { idle });
        }
    }
}

#[test]
fn many_gradients() {
    #[derive(Component)]
    struct Index(usize);
    const POSITIONS: [i32; 7] = [0, 100, 20, 40, 60, 80, 90];
    fn animate(time: Res<Time>, mut backgrounds: Query<(&mut BackgroundGradient, &Index)>) {
        for (mut background, index) in &mut backgrounds {
            let shift = (time.elapsed_secs() + index.0 as f32 * 0.01).sin() * 0.5 + 0.5;
            if let Gradient::Linear(linear) = &mut background.0[0] {
                linear.stops = POSITIONS.into_iter().zip([0., 0.3, 0.1, 0.15, 0.2, 0.25, 0.28])
                    .map(|(p, offset)| ColorStop::new(
                        Color::hsl((shift + offset) * 360. % 360., 1., 0.5), percent(p),
                    )).collect();
            }
        }
    }
    let (mut app, _) = scene();
    app.add_systems(Update, animate);
    // Two full rows and a partial row, including a wrapped angle in the second row.
    let root = app.world_mut().spawn(Node {
        width: percent(100),
        height: percent(100),
        display: Display::Grid,
        grid_template_columns: RepeatedGridTrack::flex(30, 1.),
        grid_template_rows: RepeatedGridTrack::flex(3, 1.),
        ..default()
    }).id();
    let mut cells = Vec::new();
    for i in 0..61 {
        let stops = POSITIONS.into_iter().zip([RED, BLUE, GREEN, YELLOW, ORANGE, LIME, DARK_CYAN])
            .map(|(p, color)| ColorStop::new(color, percent(p))).collect::<Vec<_>>();
        let mut gradient = LinearGradient::new(i as f32 * 10. % 360., stops);
        gradient.color_space = InterpolationColorSpace::Oklaba;
        cells.push(app.world_mut().spawn((
            Node { width: percent(100), height: percent(100), ..default() },
            BackgroundGradient(vec![Gradient::Linear(gradient)]),
            Index(i),
            ChildOf(root),
        )).id());
    }
    for _ in 0..3 {
        app.update();
    }
    for (i, &cell) in cells.iter().enumerate() {
        assert_eq!(get::<ComputedNode>(&app, cell).size(), Vec2::new(40., 200.));
        let center = Vec2::new(20. + (i % 30) as f32 * 40., 100. + (i / 30) as f32 * 200.);
        assert_eq!(get::<UiGlobalTransform>(&app, cell).translation, center);
        let [Gradient::Linear(linear)] = get::<BackgroundGradient>(&app, cell).0.as_slice() else {
            panic!("expected a single linear gradient")
        };
        assert_eq!(linear.angle, i as f32 * 10. % 360.);
        assert!(linear.stops.iter().map(|stop| stop.point).eq(POSITIONS.map(percent)));
        let hue = ((0.2 + i as f32 * 0.01).sin() * 0.5 + 0.5) * 360.;
        assert_eq!(linear.stops[0].color, Color::hsl(hue, 1., 0.5));
    }
}

#[test]
fn many_glyphs() {
    let (mut app, _) = scene();
    let digits = "0123456789".repeat(200);
    let layout = TextLayout { justify: Justify::Left, linebreak: LineBreak::AnyCharacter };
    let parent = app.world_mut().spawn(Node { width: px(1000), ..default() }).id();
    let ui = app.world_mut().spawn((Text::new(digits.clone()), font(4.), layout, ChildOf(parent))).id();
    let world = app.world_mut().spawn((
        Text2d::new(digits.clone()),
        font(4.),
        // UI enables hinting by default; match it to exercise shared atlas entries.
        FontHinting::Enabled,
        TextColor(RED.into()),
        Anchor::CENTER,
        TextBounds::new_horizontal(1000.),
        layout,
    )).id();
    app.update();
    app.update();
    let bytes = atlas_bytes(&app);
    assert!(bytes > 0);
    for id in [ui, world] {
        app.world_mut().get_mut::<TextLayout>(id).unwrap().set_changed();
    }
    app.update();
    let a = get::<TextLayoutInfo>(&app, ui);
    let b = get::<TextLayoutInfo>(&app, world);
    assert_eq!(a.glyphs.len(), digits.len());
    assert_eq!(b.glyphs.len(), digits.len());
    assert!(a.glyphs.last().unwrap().line_index > 0);
    for (left, right) in a.glyphs.iter().zip(&b.glyphs) {
        assert_eq!(left.line_index, right.line_index);
        assert_eq!(left.atlas_info.texture, right.atlas_info.texture);
        assert_eq!(left.atlas_info.rect, right.atlas_info.rect);
    }
    assert_eq!(atlas_bytes(&app), bytes);
}

#[test]
fn many_text2d() {
    fn move_camera(time: Res<Time>, mut camera: Single<&mut Transform, With<Camera>>) {
        camera.rotate_z(time.delta_secs() * 0.5);
        **camera = **camera * Transform::from_translation(Vec3::X * 1000. * time.delta_secs());
    }
    let (mut app, camera) = scene();
    app.add_systems(Update, move_camera);
    let mut texts = Vec::new();
    for y in -6..6 {
        for x in -12..12 {
            let size = (x + 12) % 6 + 1;
            texts.push(app.world_mut().spawn((
                Text2d::new("Bevy"),
                font(size as f32 * 10.),
                TextLayout::justify(Justify::Center),
                FontHinting::Enabled,
                Transform::from_xyz(x as f32 * 64., y as f32 * 64., 0.)
                    .with_rotation(Quat::from_rotation_z(size as f32 * 0.1)),
            )).id());
        }
    }
    app.update();
    app.update();
    let visible = |app: &App| texts.iter().copied()
        .filter(|&id| get::<ViewVisibility>(app, id).get()).collect::<Vec<_>>();
    let before = visible(&app);
    assert!(!before.is_empty() && before.len() < texts.len());
    let bytes = atlas_bytes(&app);
    assert!(bytes > 0);
    app.update();
    assert!(get::<Transform>(&app, camera).translation.length() > 190.);
    assert_ne!(before, visible(&app));
    for id in texts {
        assert_eq!(get::<TextLayoutInfo>(&app, id).glyphs.len(), 4);
        assert!(get::<Aabb>(&app, id).half_extents.x > 0.);
    }
    assert_eq!(atlas_bytes(&app), bytes);
}

#[test]
fn many_text() {
    // Two paragraphs, as separate text entities and as spans, in 250px columns.
    const FIRST: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.";
    const SECOND: &str = "Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur.";
    let (mut app, _) = scene();
    let root = app.world_mut().spawn(Node {
        width: percent(100),
        flex_wrap: FlexWrap::Wrap,
        ..default()
    }).id();
    let mut blocks = Vec::new();
    for justify in [Justify::Left, Justify::Center, Justify::Right, Justify::Justified] {
        for linebreak in [LineBreak::AnyCharacter, LineBreak::WordBoundary] {
            let column = app.world_mut().spawn((
                Node { width: px(250), flex_direction: FlexDirection::Column, ..default() },
                ChildOf(root),
            )).id();
            let layout = TextLayout { justify, linebreak };
            let first = app.world_mut().spawn((Text::new(FIRST), font(10.), layout, ChildOf(column))).id();
            let second = app.world_mut().spawn((Text::new(SECOND), font(11.), layout, ChildOf(column))).id();
            let block = app.world_mut().spawn((Text::new(FIRST), font(12.), ChildOf(column))).id();
            app.world_mut().spawn((TextSpan::new(" "), font(13.), ChildOf(block)));
            let span = app.world_mut().spawn((TextSpan::new(SECOND), font(13.), ChildOf(block))).id();
            blocks.push((block, first, second, span));
        }
    }
    app.update();
    let initial = get::<TextLayoutInfo>(&app, blocks[0].0).glyphs.len();
    assert!(initial > 100);
    assert!(get::<UiGlobalTransform>(&app, blocks[4].0).translation.y
        > get::<UiGlobalTransform>(&app, blocks[0].0).translation.y);
    app.world_mut().resource_mut::<FontAtlasSet>().clear();
    assert_eq!(atlas_bytes(&app), 0);
    for &(block, first, second, span) in &blocks {
        app.world_mut().get_mut::<Text>(first).unwrap().0 = SECOND.into();
        app.world_mut().get_mut::<Text>(second).unwrap().0 = FIRST.into();
        app.world_mut().get_mut::<Text>(block).unwrap().0 = SECOND.into();
        app.world_mut().get_mut::<TextSpan>(span).unwrap().0 = FIRST.into();
    }
    app.update();
    assert!(atlas_bytes(&app) > 0);
    for (block, first, second, _) in blocks {
        let layout = get::<TextLayoutInfo>(&app, block);
        assert_eq!(layout.glyphs.len(), initial);
        assert_eq!(layout.glyphs.iter().filter(|g| g.section_index == 2).count(), get::<TextLayoutInfo>(&app, second).glyphs.len());
        assert!(get::<TextLayoutInfo>(&app, first).glyphs.len() < get::<TextLayoutInfo>(&app, second).glyphs.len());
        assert_eq!(get::<ComputedNode>(&app, block).size().x, 250.);
        assert!(layout.glyphs.last().unwrap().line_index > 0);
        assert!(layout.glyphs.iter().all(|g| app.world().resource::<Assets<Image>>().contains(g.atlas_info.texture)));
    }
}

#[test]
fn text_pipeline() {
    let (mut app, _) = scene();
    let block = app.world_mut().spawn((
        Text2d::default(),
        TextLayout { justify: Justify::Center, linebreak: LineBreak::AnyCharacter },
        TextBounds::new_horizontal(600.),
    )).id();
    for i in 1..16 {
        app.world_mut().spawn((
            TextSpan::new("text".repeat(i)),
            font((4 + i % 10) as f32),
            TextColor(BLUE.into()),
            ChildOf(block),
        ));
        app.world_mut().spawn((
            TextSpan::new("pipeline".repeat(i)),
            font((4 + i % 11) as f32),
            TextColor(YELLOW.into()),
            ChildOf(block),
        ));
    }
    app.update();
    app.update();
    let wide = get::<TextLayoutInfo>(&app, block);
    let wide_size = wide.size;
    let sections: Vec<_> = wide.glyphs.iter().map(|g| g.section_index).collect();
    assert_eq!(sections.len(), (1..16).sum::<usize>() * 12);
    assert_eq!(sections.last(), Some(&30));
    app.world_mut().get_mut::<TextBounds>(block).unwrap().width = Some(150.);
    app.update();
    let narrow = get::<TextLayoutInfo>(&app, block);
    assert!(narrow.size.x < wide_size.x && narrow.size.y > wide_size.y);
    assert!(narrow.glyphs.iter().map(|g| g.section_index).eq(sections));
    app.world_mut().get_mut::<TextBounds>(block).unwrap().width = Some(600.);
    app.update();
    assert_eq!(get::<TextLayoutInfo>(&app, block).size, wide_size);
}
