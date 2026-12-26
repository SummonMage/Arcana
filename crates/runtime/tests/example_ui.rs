//! Headless counterparts of Bevy UI examples. Only the window surface is
//! synthetic: Bevy runs target propagation, Taffy, text shaping and hit tests.

use bevy::{
    camera::{CameraPlugin, RenderTargetInfo},
    image::TextureAtlasPlugin,
    input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput},
    },
    input_focus::{
        FocusCause, InputDispatchPlugin, InputFocus, InputFocusPlugin,
        directional_navigation::{DirectionalNavigationMap, DirectionalNavigationPlugin},
        tab_navigation::{TabGroup, TabIndex, TabNavigationPlugin},
    },
    math::CompassOctant,
    mesh::MeshPlugin,
    picking::DefaultPickingPlugins,
    prelude::*,
    text::{
        ComputedTextBlock, EditableText, EditableTextFilter, LetterSpacing, LineBreak,
        TextLayoutInfo, TextPlugin,
    },
    ui::{
        CalculatedClip, ComputedUiTargetCamera, FixedNode, InteractionDisabled, UiPlugin, Val2,
        auto_directional_navigation::{AutoDirectionalNavigation, AutoDirectionalNavigator},
        widget::InlineImage,
    },
    ui_widgets::{self as widgets, TextInput, TextInputPlugin},
    window::{Ime, PrimaryWindow, WindowPlugin},
};

fn ui() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        WindowPlugin::default(),
        InputPlugin,
        AssetPlugin::default(),
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        CameraPlugin,
        DefaultPickingPlugins,
        InputFocusPlugin,
        InputDispatchPlugin,
        TextPlugin,
        UiPlugin::default(),
        TextInputPlugin,
    ));
    app.world_mut().spawn((Camera2d, IsDefaultUiCamera));
    resize(&mut app, 640, 480);
    app
}

fn resize(app: &mut App, width: u32, height: u32) {
    let world = app.world_mut();
    let mut camera = world.query::<&mut Camera>().single_mut(world).unwrap();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(width, height),
        scale_factor: 1.,
    });
}

fn panel(width: f32, height: f32) -> Node {
    Node {
        width: px(width),
        height: px(height),
        flex_shrink: 0.,
        ..default()
    }
}

fn size(app: &App, entity: Entity) -> Vec2 {
    app.world().get::<ComputedNode>(entity).unwrap().size()
}

fn center(app: &App, entity: Entity) -> Vec2 {
    app.world()
        .get::<UiGlobalTransform>(entity)
        .unwrap()
        .affine()
        .translation
}

#[test]
fn size_constraints() {
    let mut app = ui();
    let panel = app.world_mut().spawn(Node {
        width: percent(50),
        min_width: px(120),
        max_width: px(400),
        height: px(60),
        ..default()
    }).id();
    for (viewport, expected) in [(640, 320.), (160, 120.), (1200, 400.)] {
        resize(&mut app, viewport, 480);
        app.update();
        assert_eq!(size(&app, panel).x, expected);
    }
}

#[test]
fn flex_layout() {
    let mut app = ui();
    for (justify_content, align_items, x, y) in [
        (JustifyContent::SpaceBetween, AlignItems::Start, [20., 280.], 10.),
        (JustifyContent::SpaceEvenly, AlignItems::Center, [93., 207.], 50.),
        (JustifyContent::Center, AlignItems::End, [130., 170.], 90.),
    ] {
        let mut row = app.world_mut().spawn(Node {
            justify_content,
            align_items,
            ..panel(300., 100.)
        });
        let children = row.with_children(|row| {
            row.spawn(panel(40., 20.));
            row.spawn(panel(40., 20.));
        }).get::<Children>().unwrap().to_vec();
        app.update();
        for (child, expected) in children.into_iter().zip(x) {
            assert_eq!(center(&app, child), Vec2::new(expected, y));
        }
    }
}

#[test]
fn display_and_visibility() {
    let mut app = ui();
    let [first, second, last] = std::array::from_fn(|_| app.world_mut().spawn(panel(50., 30.)).id());
    app.world_mut().spawn(panel(300., 30.)).add_children(&[first, second, last]);
    app.update();
    let before = center(&app, last);
    app.world_mut().entity_mut(first).insert(Visibility::Hidden);
    app.update();
    assert!(!app.world().get::<InheritedVisibility>(first).unwrap().get());
    assert_eq!(center(&app, last), before);
    app.world_mut().get_mut::<Node>(second).unwrap().display = Display::None;
    app.update();
    assert_eq!(center(&app, last), before - Vec2::new(50., 0.));
}

#[test]
fn fixed_node() {
    let mut app = ui();
    let ordinary = app.world_mut().spawn(panel(24., 24.)).id();
    let fixed = app.world_mut().spawn((FixedNode, Node {
        position_type: PositionType::Absolute,
        right: px(10),
        bottom: px(10),
        ..panel(20., 20.)
    })).id();
    let parent = app.world_mut().spawn(panel(100., 100.)).add_children(&[ordinary, fixed]).id();
    app.update();
    let before = center(&app, ordinary);
    app.world_mut().get_mut::<Node>(parent).unwrap().left = px(140);
    app.update();
    assert_eq!(center(&app, ordinary), before + Vec2::new(140., 0.));
    assert_eq!(center(&app, fixed), Vec2::new(620., 460.));
}

#[test]
fn ui_transform() {
    let mut app = ui();
    let [left, middle, right] = std::array::from_fn(|_| app.world_mut().spawn(panel(60., 20.)).id());
    app.world_mut().spawn(panel(200., 100.)).add_children(&[left, middle, right]);
    app.update();
    let before = [left, middle, right].map(|e| center(&app, e));
    app.world_mut().entity_mut(middle).insert(UiTransform {
        translation: Val2::px(0, 40),
        rotation: Rot2::degrees(90.),
        scale: Vec2::splat(2.),
    });
    app.update();
    assert_eq!(center(&app, left), before[0]);
    assert_eq!(center(&app, right), before[2]);
    let transformed = app.world().get::<UiGlobalTransform>(middle).unwrap().affine();
    let tip = transformed.transform_point2(Vec2::new(30., 0.));
    assert!(tip.abs_diff_eq(before[1] + Vec2::new(0., 100.), 0.001));
}

#[test]
fn ui_target_camera() {
    let mut app = ui();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(300, 200),
        scale_factor: 1.,
    });
    let other = app.world_mut().spawn((Camera2d, camera)).id();
    let [a, b] = ["default", "secondary"].map(|label| app.world_mut().spawn(Text::new(label)).id());
    let panel = Node {
        width: percent(100),
        justify_content: JustifyContent::Center,
        ..default()
    };
    app.world_mut().spawn(panel.clone()).add_child(a);
    app.world_mut().spawn((panel, UiTargetCamera(other))).add_child(b);
    app.update();
    let target = |e| app.world().get::<ComputedUiTargetCamera>(e).unwrap().get().unwrap();
    assert_ne!(target(a), other);
    assert_eq!(target(b), other);
    assert!((center(&app, a).x - 320.).abs() <= 0.5);
    assert!((center(&app, b).x - 150.).abs() <= 0.5);
}

fn visible_at(app: &App, entity: Entity, point: Vec2) -> bool {
    let node = app.world().get::<ComputedNode>(entity).unwrap();
    let transform = *app.world().get::<UiGlobalTransform>(entity).unwrap();
    node.contains_point(transform, point)
        && app.world().get::<CalculatedClip>(entity).is_none_or(|clip| clip.contains_point(point))
}

#[test]
fn overflow() {
    let mut app = ui();
    let [clipped, visible] = [Overflow::clip(), Overflow::visible()].map(|overflow| {
        let child = app.world_mut().spawn(panel(140., 40.)).id();
        app.world_mut().spawn(Node {overflow, ..panel(80., 40.)}).add_child(child);
        child
    });
    app.update();
    for child in [clipped, visible] {
        let inside = center(&app, child);
        assert!(visible_at(&app, child, inside));
        assert_eq!(visible_at(&app, child, inside + Vec2::new(40., 0.)), child == visible);
    }
}

#[test]
fn overflow_clip_margin() {
    let mut app = ui();
    let child = app.world_mut().spawn(panel(160., 50.)).id();
    let parent = app.world_mut().spawn(Node {
        overflow: Overflow::clip(),
        ..panel(100., 50.)
    }).add_child(child).id();
    app.update();
    let point = Vec2::new(110., 25.);
    assert!(!visible_at(&app, child, point));
    app.world_mut().get_mut::<Node>(parent).unwrap().overflow_clip_margin.margin = 15.;
    app.update();
    assert!(visible_at(&app, child, point));
    assert!(!visible_at(&app, child, Vec2::new(120., 25.)));
}

#[test]
fn scroll() {
    let mut app = ui();
    let label = app.world_mut().spawn(Text::new("Inventory")).id();
    let items: [Entity; 4] = std::array::from_fn(|_| app.world_mut().spawn(panel(100., 40.)).id());
    let list = app.world_mut().spawn(Node {
        overflow: Overflow::scroll_y(),
        flex_direction: FlexDirection::Column,
        ..panel(100., 80.)
    }).add_children(&items).id();
    app.world_mut().spawn(Node {
        flex_direction: FlexDirection::Column,
        overflow: Overflow::scroll_y(),
        ..panel(120., 120.)
    }).add_children(&[label, list]);
    app.update();
    let outside = center(&app, label);
    let sample = center(&app, items[0]);
    assert!(visible_at(&app, items[0], sample));
    assert!(!visible_at(&app, items[3], center(&app, items[3])));
    app.world_mut().entity_mut(list).insert(ScrollPosition(Vec2::new(0., 80.)));
    app.update();
    assert_eq!(center(&app, label), outside);
    assert!(!visible_at(&app, items[0], center(&app, items[0])));
    assert!(visible_at(&app, items[2], sample));
    assert!(visible_at(&app, items[3], center(&app, items[3])));
}

fn window(app: &mut App) -> Entity {
    let world = app.world_mut();
    world.query_filtered::<Entity, With<PrimaryWindow>>().single(world).unwrap()
}

fn key(app: &mut App, key_code: KeyCode, logical_key: Key) {
    let window = window(app);
    let text = match &logical_key {
        Key::Character(text) => Some(text.clone()),
        _ => None,
    };
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(KeyboardInput {
            window,
            key_code,
            logical_key: logical_key.clone(),
            text: text.clone(),
            state,
            repeat: false,
        });
        app.update();
    }
}

fn field(app: &mut App) -> Entity {
    let input = app.world_mut().spawn((TextInput, TextFont::from_font_size(20.), panel(200., 80.))).id();
    app.world_mut().resource_mut::<InputFocus>().set(input, FocusCause::Navigated);
    app.update();
    input
}

fn value(app: &App, input: Entity) -> String {
    app.world().get::<EditableText>(input).unwrap().value().to_string()
}

fn layout(app: &App, entity: Entity) -> &TextLayoutInfo {
    app.world().get::<TextLayoutInfo>(entity).unwrap()
}

#[test]
fn text_input() {
    let mut app = ui();
    let input = field(&mut app);
    key(&mut app, KeyCode::KeyA, Key::Character("a".into()));
    let cursor = layout(&app, input).cursor.unwrap().1;
    key(&mut app, KeyCode::KeyB, Key::Character("b".into()));
    assert_eq!(value(&app, input), "ab");
    assert!(layout(&app, input).cursor.unwrap().1.min.x > cursor.min.x);
    key(&mut app, KeyCode::Backspace, Key::Backspace);
    assert_eq!(value(&app, input), "a");
    assert_eq!(layout(&app, input).cursor.unwrap().1, cursor);
    assert_eq!(layout(&app, input).glyphs.len(), 1);
}

#[test]
fn editable_text_filter() {
    let mut app = ui();
    let input = field(&mut app);
    app.world_mut().entity_mut(input).insert(EditableTextFilter::new(|c| c.is_ascii_hexdigit()));
    for (code, ch) in [(KeyCode::KeyA, "A"), (KeyCode::KeyG, "g"), (KeyCode::Digit2, "2")] {
        key(&mut app, code, Key::Character(ch.into()));
    }
    assert_eq!(value(&app, input), "A2");
}

#[test]
fn multiple_text_inputs() {
    let mut app = ui();
    let a = field(&mut app);
    key(&mut app, KeyCode::KeyA, Key::Character("a".into()));
    let b = field(&mut app);
    key(&mut app, KeyCode::KeyB, Key::Character("b".into()));
    app.world_mut().resource_mut::<InputFocus>().set(a, FocusCause::Navigated);
    key(&mut app, KeyCode::KeyC, Key::Character("c".into()));
    assert_eq!(value(&app, a), "ac");
    assert_eq!(value(&app, b), "b");
}

#[test]
fn multiline_text_input() {
    let mut app = ui();
    let input = field(&mut app);
    app.world_mut().get_mut::<EditableText>(input).unwrap().allow_newlines = true;
    key(&mut app, KeyCode::KeyA, Key::Character("a".into()));
    key(&mut app, KeyCode::Enter, Key::Enter);
    key(&mut app, KeyCode::KeyB, Key::Character("b".into()));
    assert_eq!(value(&app, input), "a\nb");
    let info = layout(&app, input);
    assert!(info.glyphs.last().unwrap().position.y > info.glyphs[0].position.y);
    assert!(info.cursor.unwrap().1.min.y > info.glyphs[0].position.y);
}

#[test]
fn ime_support() {
    let mut app = ui();
    let input = field(&mut app);
    let window = window(&mut app);
    app.world_mut().write_message(Ime::Enabled { window });
    app.world_mut().write_message(Ime::Preedit {
        window,
        value: "ab".into(),
        cursor: Some((2, 2)),
    });
    app.update();
    assert!(!layout(&app, input).preedit_underline_rects.is_empty());
    app.world_mut().write_message(Ime::Commit { window, value: "abc".into() });
    app.update();
    assert!(layout(&app, input).preedit_underline_rects.is_empty());
    assert_eq!(value(&app, input), "abc");
}

#[test]
fn overflow_transform() {
    let mut app = ui();
    let child = app.world_mut().spawn(panel(200., 200.)).id();
    let inner = app.world_mut().spawn(Node {
        overflow: Overflow::clip(),
        ..panel(80., 50.)
    }).add_child(child).id();
    app.world_mut().spawn((Node {
        overflow: Overflow::clip(),
        ..panel(60., 90.)
    }, UiTransform {
        rotation: Rot2::degrees(35.),
        scale: Vec2::splat(1.5),
        translation: Val2::px(100, 100),
    })).add_child(inner);
    app.update();
    let transform = app.world().get::<UiGlobalTransform>(inner).unwrap().affine();
    let sample = |x, y| visible_at(&app, child, transform.transform_point2(Vec2::new(x, y)));
    assert!(sample(19., 24.));
    assert!(!sample(21., 24.), "outer panel clips the right edge");
    assert!(!sample(19., 26.), "inner panel clips the bottom edge");
}

#[test]
fn overflow_debug() {
    let mut app = ui();
    let child = app.world_mut().spawn(panel(200., 120.)).id();
    let inner = app.world_mut().spawn(Node {
        overflow: Overflow::clip(),
        left: px(20),
        top: px(30),
        ..panel(130., 40.)
    }).add_child(child).id();
    let outer = app.world_mut().spawn(Node {
        overflow: Overflow::clip(),
        ..panel(100., 100.)
    }).add_child(inner).id();
    for edge in [100_f32, 140., 170.] {
        app.world_mut().get_mut::<Node>(outer).unwrap().width = px(edge);
        app.update();
        let clip = app.world().get::<CalculatedClip>(child).unwrap();
        let right = edge.min(150.);
        for (x, y, visible) in [
            (19., 31., false), (21., 31., true), (right - 1., 69., true),
            (right + 1., 69., false), (21., 71., false),
        ] {
            assert_eq!(clip.contains_point(Vec2::new(x, y)), visible);
        }
    }
}

#[test]
fn letter_spacing() {
    let mut app = ui();
    let labels = [-2., 0., 3.].map(|spacing| app.world_mut().spawn((
        Text::new("TRACKING"), LetterSpacing::Px(spacing)
    )).id());
    app.update();
    let [tight, normal, loose] = labels.map(|e| layout(&app, e).size.x);
    assert!(tight < normal && normal < loose);
    assert_eq!(labels.map(|e| layout(&app, e).glyphs.len()), [8; 3]);
}

#[test]
fn text_wrap_debug() {
    let mut app = ui();
    let [word, character] = [LineBreak::WordBoundary, LineBreak::AnyCharacter].map(|rule| {
        app.world_mut().spawn((
            Text::new("aa bbbbbbb"), TextLayout::linebreak(rule),
            TextFont::from_font_size(20.), panel(150., 100.),
        )).id()
    });
    app.update();
    for e in [word, character] {
        assert_eq!(layout(&app, e).glyphs.last().unwrap().line_index, 0);
        app.world_mut().get_mut::<Node>(e).unwrap().width = px(90);
    }
    app.update();
    let first_line = |e| layout(&app, e).glyphs.iter().take_while(|g| g.line_index == 0).count();
    assert!(first_line(word) < first_line(character));
    assert!(layout(&app, character).glyphs.last().unwrap().line_index > 0);
}

#[test]
fn text_debug() {
    let mut app = ui();
    let label = app.world_mut().spawn((
        Text::new("one two three four five six seven"), panel(400., 160.),
    )).id();
    app.update();
    let original = layout(&app, label).size;
    app.world_mut().get_mut::<Node>(label).unwrap().width = px(90);
    app.update();
    let info = layout(&app, label);
    let block = app.world().get::<ComputedTextBlock>(label).unwrap();
    // TextLayoutInfo includes trailing spaces, which may extend past the wrap width.
    assert!(info.size.y > original.y && block.buffer().width() <= 90.);
    assert_eq!(info.size.x, block.buffer().full_width().ceil());
    let baselines: Vec<_> = block.buffer().lines().map(|line| line.metrics().baseline).collect();
    assert!(baselines.len() > 1);
    assert!(baselines.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(info.run_geometry.len(), baselines.len());
    for (run, baseline) in info.run_geometry.iter().zip(baselines) {
        assert!((run.bounds.min.y..run.bounds.max.y).contains(&baseline));
    }
    for glyph in &info.glyphs {
        let run = &info.run_geometry[glyph.line_index as usize];
        assert!(run.bounds.contains(glyph.position));
    }
}

#[test]
fn font_atlas_debug() {
    let mut app = ui();
    let input = field(&mut app);
    key(&mut app, KeyCode::KeyA, Key::Character("a".into()));
    let first = layout(&app, input).glyphs[0].atlas_info.clone();
    let pixels = |app: &App| app.world().resource::<Assets<Image>>().get(first.texture).unwrap().data.clone();
    let one = pixels(&app);
    key(&mut app, KeyCode::KeyB, Key::Character("b".into()));
    let two = pixels(&app);
    assert_ne!(one.as_deref(), two.as_deref());
    key(&mut app, KeyCode::KeyA, Key::Character("a".into()));
    let repeated = &layout(&app, input).glyphs[2].atlas_info;
    assert_eq!((first.texture, first.rect), (repeated.texture, repeated.rect));
    assert!(pixels(&app) == two, "reusing a glyph should not rewrite the atlas");
}

fn image(app: &mut App, width: u32, height: u32) -> Handle<Image> {
    let mut image = Image::default();
    let mut extent = image.texture_descriptor.size;
    extent.width = width;
    extent.height = height;
    image.resize(extent);
    app.world_mut().resource_mut::<Assets<Image>>().add(image)
}

#[test]
fn image_node() {
    let mut app = ui();
    let handle = image(&mut app, 60, 30);
    let child = app.world_mut().spawn(ImageNode::new(handle)).id();
    let parent = app.world_mut().spawn(Node {
        align_items: AlignItems::Center,
        justify_content: JustifyContent::End,
        ..panel(200., 100.)
    }).add_child(child).id();
    app.update();
    assert_eq!(size(&app, child), Vec2::new(60., 30.));
    assert_eq!(center(&app, child), Vec2::new(170., 50.));
    app.world_mut().get_mut::<Node>(parent).unwrap().width = px(300);
    app.update();
    assert_eq!(center(&app, child), Vec2::new(270., 50.));
}

#[test]
fn inline_image() {
    let mut app = ui();
    let handle = image(&mut app, 32, 20);
    let icon = app.world_mut().spawn(InlineImage {image: handle, ..default()}).id();
    let tail = app.world_mut().spawn(TextSpan::new("B")).id();
    let label = app.world_mut().spawn((
        Text::new("aaaaa "), TextFont::from_font_size(20.), panel(200., 120.)
    )).add_children(&[icon, tail]).id();
    app.update();
    let original = layout(&app, label);
    let (entity, _, rect) = original.inline_boxes[0];
    assert_eq!(entity, icon);
    assert_eq!(rect.size(), Vec2::new(32., 20.));
    assert!(rect.min.x > original.glyphs[0].position.x);
    assert!(rect.max.x <= original.glyphs.last().unwrap().position.x);
    app.world_mut().get_mut::<Node>(label).unwrap().width = px(70);
    app.update();
    let wrapped = layout(&app, label);
    let (entity, _, moved) = wrapped.inline_boxes[0];
    assert_eq!(entity, icon);
    assert!(moved.min.y > rect.min.y && moved.min.x < rect.min.x);
    let last = wrapped.glyphs.last().unwrap();
    assert!(last.position.x >= moved.max.x && last.line_index > 0);
}

fn focus(app: &mut App, e: Entity) {
    app.world_mut().resource_mut::<InputFocus>().set(e, FocusCause::Navigated);
}

fn focused(app: &App) -> Entity {
    app.world().resource::<InputFocus>().get().unwrap()
}

#[test]
fn tab_navigation() {
    let mut app = ui();
    app.add_plugins(TabNavigationPlugin);
    let [first, skipped, second, last] = [1, -1, 2, 3].map(|index| {
        app.world_mut().spawn((panel(30., 30.), TabIndex(index))).id()
    });
    // InteractionDisabled blocks activation; TabIndex(-1) removes the control from traversal.
    app.world_mut().entity_mut(skipped).insert(InteractionDisabled);
    app.world_mut()
        .spawn((Node::default(), TabGroup::default()))
        .add_children(&[last, skipped, second, first]);
    focus(&mut app, first);
    app.update();
    key(&mut app, KeyCode::Tab, Key::Tab);
    assert_eq!(focused(&app), second);
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::ShiftLeft);
    key(&mut app, KeyCode::Tab, Key::Tab);
    assert_eq!(focused(&app), first);
    key(&mut app, KeyCode::Tab, Key::Tab);
    assert_eq!(focused(&app), last);
}

fn navigation_grid(app: &mut App) -> [Entity; 6] {
    app.add_plugins((DirectionalNavigationPlugin, widgets::ButtonPlugin));
    let buttons = std::array::from_fn(|_| app.world_mut().spawn((
        panel(40., 40.), widgets::Button, AutoDirectionalNavigation::default(),
    )).id());
    app.world_mut().spawn(Node {
        flex_wrap: FlexWrap::Wrap,
        // Touching corners and touching edges both score zero in Bevy's navigator.
        column_gap: px(4),
        row_gap: px(4),
        ..panel(128., 84.)
    }).add_children(&buttons);
    app.add_systems(Update, |mut nav: AutoDirectionalNavigator, keys: Res<ButtonInput<KeyCode>>| {
        if keys.just_pressed(KeyCode::ArrowRight) {
            nav.navigate(CompassOctant::East).unwrap();
        }
        if keys.just_pressed(KeyCode::ArrowDown) {
            nav.navigate(CompassOctant::South).unwrap();
        }
    });
    focus(app, buttons[0]);
    app.update();
    buttons
}

#[test]
fn directional_navigation() {
    let mut app = ui();
    let buttons = navigation_grid(&mut app);
    app.world_mut().entity_mut(buttons[4]).observe(|ev: On<widgets::Activate>, mut commands: Commands| {
        commands.entity(ev.entity).insert(Text::new("selected"));
    });
    key(&mut app, KeyCode::ArrowRight, Key::ArrowRight);
    assert_eq!(focused(&app), buttons[1]);
    key(&mut app, KeyCode::ArrowDown, Key::ArrowDown);
    assert_eq!(focused(&app), buttons[4]);
    key(&mut app, KeyCode::Enter, Key::Enter);
    assert_eq!(app.world().get::<Text>(buttons[4]).unwrap().0, "selected");
}

#[test]
fn directional_navigation_overrides() {
    let mut app = ui();
    let buttons = navigation_grid(&mut app);
    app.world_mut().resource_mut::<DirectionalNavigationMap>().add_edge(
        buttons[0], buttons[2], CompassOctant::East
    );
    key(&mut app, KeyCode::ArrowRight, Key::ArrowRight);
    assert_eq!(focused(&app), buttons[2]);
    key(&mut app, KeyCode::ArrowDown, Key::ArrowDown);
    assert_eq!(focused(&app), buttons[5]);
}
