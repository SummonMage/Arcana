//! Headless layout and widget examples. Pointer input goes through Bevy's UI
//! picking backend, not directly to the widget observers.

use bevy::{
    camera::{CameraPlugin, RenderTargetInfo},
    image::TextureAtlasPlugin,
    input::{
        ButtonState, InputPlugin,
        keyboard::{Key, KeyboardInput},
    },
    input_focus::{
        FocusCause, InputDispatchPlugin, InputFocus, InputFocusPlugin,
        tab_navigation::TabIndex,
    },
    mesh::MeshPlugin,
    picking::{
        DefaultPickingPlugins,
        pointer::{Location, PointerAction, PointerId, PointerInput},
    },
    prelude::*,
    text::{EditableText, TextEdit, TextPlugin},
    ui::{Checked, InteractionDisabled, Pressed, UiPlugin, widget::NodeImageMode},
    ui_widgets::{self as widgets, Activate, ControlOrientation, UiWidgetsPlugins},
    window::{PrimaryWindow, WindowPlugin},
};

fn ui() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        WindowPlugin::default(),
        AssetPlugin::default(),
        ImagePlugin::default(),
        TextureAtlasPlugin,
        MeshPlugin,
        TextPlugin,
        CameraPlugin,
        InputPlugin,
        InputFocusPlugin,
        InputDispatchPlugin,
        DefaultPickingPlugins,
        UiPlugin,
        UiWidgetsPlugins,
    ))
    .finish();
    app.cleanup();
    let world = app.world_mut();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.,
    });
    world.spawn((Camera2d, camera));
    app
}

fn window(app: &mut App) -> Entity {
    let world = app.world_mut();
    world.query_filtered::<Entity, With<PrimaryWindow>>().single(world).unwrap()
}

fn panel(width: f32, height: f32) -> Node {
    Node { width: px(width), height: px(height), flex_shrink: 0., ..default() }
}

fn rect(app: &App, entity: Entity) -> Rect {
    let node = app.world().entity(entity);
    let center = node.get::<UiGlobalTransform>().unwrap().affine().translation;
    Rect::from_center_size(center, node.get::<ComputedNode>().unwrap().size())
}

fn pointer(app: &mut App, position: Vec2, action: PointerAction) {
    let target = bevy::camera::RenderTarget::default().normalize(Some(window(app))).unwrap();
    app.world_mut().write_message(PointerInput {
        pointer_id: PointerId::Mouse,
        location: Location { target, position },
        action,
    });
    app.update();
}

fn move_to(app: &mut App, position: Vec2, delta: Vec2) {
    pointer(app, position, PointerAction::Move { delta });
}

fn click(app: &mut App, position: Vec2) {
    move_to(app, position, Vec2::ZERO);
    pointer(app, position, PointerAction::Press(PointerButton::Primary));
    pointer(app, position, PointerAction::Release(PointerButton::Primary));
}

fn drag(app: &mut App, start: Vec2, end: Vec2) {
    move_to(app, start, Vec2::ZERO);
    pointer(app, start, PointerAction::Press(PointerButton::Primary));
    let delta = (end - start) / 2.;
    move_to(app, start + delta, delta);
    move_to(app, end, delta);
    pointer(app, end, PointerAction::Release(PointerButton::Primary));
}

fn key(app: &mut App, key_code: KeyCode, logical_key: Key) {
    let window = window(app);
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(KeyboardInput {
            window,
            key_code,
            logical_key: logical_key.clone(),
            text: None,
            state,
            repeat: false,
        });
        app.update();
    }
}

#[test]
fn grid() {
    let mut app = ui();
    let root = app.world_mut().spawn(Node {
        display: Display::Grid,
        grid_template_columns: vec![GridTrack::min_content(), GridTrack::flex(1.)],
        grid_template_rows: vec![GridTrack::auto(), GridTrack::flex(1.), GridTrack::px(20.)],
        ..panel(320., 200.)
    }).id();
    let span = Node { grid_column: GridPlacement::span(2), ..default() };
    let header = app.world_mut().spawn((Node { height: px(30), ..span.clone() }, ChildOf(root))).id();
    let sidebar = app.world_mut().spawn((Node { width: px(80), ..default() }, ChildOf(root))).id();
    let body = app.world_mut().spawn((Node::default(), ChildOf(root))).id();
    let footer = app.world_mut().spawn((span, ChildOf(root))).id();
    app.update();
    assert_eq!(rect(&app, header), Rect::new(0., 0., 320., 30.));
    assert_eq!(rect(&app, body), Rect::new(80., 30., 320., 180.));
    assert_eq!(rect(&app, footer), Rect::new(0., 180., 320., 200.));
    app.world_mut().get_mut::<Node>(sidebar).unwrap().width = px(120);
    app.update();
    assert_eq!(rect(&app, body), Rect::new(120., 30., 320., 180.));
    assert_eq!(rect(&app, header).width(), 320.);
}

#[test]
fn ui_scaling() {
    let mut app = ui();
    let root = app.world_mut().spawn(Node {
        width: percent(100),
        height: percent(100),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    }).id();
    let child = app.world_mut().spawn((panel(100., 40.), ChildOf(root))).id();
    for scale in [1., 2., 0.5] {
        app.world_mut().resource_mut::<UiScale>().0 = scale;
        app.update();
        assert_eq!(rect(&app, root).size(), Vec2::new(640., 480.));
        assert_eq!(rect(&app, child).size(), Vec2::new(100., 40.) * scale);
        assert_eq!(rect(&app, child).center(), rect(&app, root).center());
    }
}

#[test]
fn image_node_resizing() {
    let mut app = ui();
    let mut image = Image::default();
    let mut size = image.texture_descriptor.size;
    size.width = 60;
    size.height = 30;
    image.resize(size);
    let handle = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let group = app.world_mut().spawn(Node {
        align_items: AlignItems::Start,
        ..panel(200., 80.)
    }).id();
    let auto = app.world_mut().spawn((ImageNode::new(handle.clone()), ChildOf(group))).id();
    let stretch = app.world_mut().spawn((
        Node { width: percent(50), height: percent(100), ..default() },
        ImageNode { image_mode: NodeImageMode::Stretch, ..ImageNode::new(handle) },
        ChildOf(group),
    )).id();
    for (width, height) in [(200., 80.), (300., 50.)] {
        let mut node = app.world_mut().get_mut::<Node>(group).unwrap();
        node.width = px(width);
        node.height = px(height);
        app.update();
        assert_eq!(rect(&app, auto).size(), Vec2::new(60., 30.));
        assert_eq!(rect(&app, stretch).size(), Vec2::new(width / 2., height));
    }
}

#[test]
fn virtual_keyboard() {
    // Feathers is not enabled here. Use headless Bevy buttons to issue the
    // same edit commands and restore focus to the text field after activation.
    let mut app = ui();
    let root = app.world_mut().spawn(panel(400., 40.)).id();
    let field = app.world_mut().spawn((widgets::TextInput, panel(200., 40.), ChildOf(root))).id();
    for edit in [TextEdit::Insert("A".into()), TextEdit::Insert(" ".into()), TextEdit::Left(false), TextEdit::Backspace] {
        app.world_mut().spawn((widgets::Button, panel(50., 40.), ChildOf(root)))
            .observe(move |_: On<Activate>, mut inputs: Query<&mut EditableText>, mut focus: ResMut<InputFocus>| {
                inputs.get_mut(field).unwrap().queue_edit(edit.clone());
                focus.set(field, FocusCause::Navigated);
            });
    }
    app.update();
    for (x, expected) in [(225., "A"), (275., "A "), (325., "A "), (375., " ")] {
        click(&mut app, Vec2::new(x, 20.));
        assert_eq!(app.world().get::<EditableText>(field).unwrap().value(), expected);
        assert_eq!(app.world().resource::<InputFocus>().get(), Some(field));
    }
}

#[test]
fn button() {
    #[derive(Component, Default)]
    struct Counter(u32);
    let mut app = ui();
    let button = app.world_mut().spawn((widgets::Button, panel(100., 40.), Counter::default()))
        .observe(|event: On<Activate>, mut counters: Query<&mut Counter>| {
            counters.get_mut(event.entity).unwrap().0 += 1;
        }).id();
    app.update();
    let inside = rect(&app, button).center();
    move_to(&mut app, inside, Vec2::ZERO);
    pointer(&mut app, inside, PointerAction::Press(PointerButton::Primary));
    assert!(app.world().entity(button).contains::<Pressed>());
    assert_eq!(app.world().get::<Counter>(button).unwrap().0, 0);
    pointer(&mut app, inside, PointerAction::Release(PointerButton::Primary));
    assert!(!app.world().entity(button).contains::<Pressed>());
    assert_eq!(app.world().get::<Counter>(button).unwrap().0, 1);
    drag(&mut app, inside, Vec2::new(200., 200.));
    assert_eq!(app.world().get::<Counter>(button).unwrap().0, 1);
}

#[test]
fn ui_drag_and_drop() {
    let mut app = ui();
    let root = app.world_mut().spawn(Node {
        display: Display::Grid,
        grid_template_columns: vec![GridTrack::px(80.), GridTrack::px(80.)],
        ..panel(160., 80.)
    }).id();
    fn swap(event: On<PointerDragDrop>, mut nodes: Query<&mut Node>) {
        let [mut target, mut source] = nodes.get_many_mut([event.entity, event.dropped]).unwrap();
        std::mem::swap(&mut target.grid_column, &mut source.grid_column);
    }
    let [a, b] = [1, 2].map(|column| {
        app.world_mut().spawn((Node {
            grid_row: GridPlacement::start(1),
            grid_column: GridPlacement::start(column),
            ..panel(80., 80.)
        }, ChildOf(root))).observe(swap).id()
    });
    app.update();
    let (left, right) = (rect(&app, a), rect(&app, b));
    drag(&mut app, left.center(), right.center());
    assert_eq!(rect(&app, a), right);
    assert_eq!(rect(&app, b), left);
    drag(&mut app, right.center(), left.center());
    assert_eq!(rect(&app, a), left);
    assert_eq!(rect(&app, b), right);
}

fn scroll_area(app: &mut App) -> (Entity, Entity) {
    let area = app.world_mut().spawn((Node {
        overflow: Overflow::scroll_y(),
        ..panel(100., 100.)
    }, ScrollPosition::default())).id();
    let content = app.world_mut().spawn((panel(100., 400.), ChildOf(area))).id();
    (area, content)
}

#[test]
fn drag_to_scroll() {
    let mut app = ui();
    let (area, content) = scroll_area(&mut app);
    #[derive(Component, Default)]
    struct Start(Vec2);
    app.world_mut().entity_mut(area)
        .insert(Start::default())
        .observe(|_: On<PointerDragStart>, mut query: Query<(&ComputedNode, &mut Start)>| {
            let (node, mut start) = query.single_mut().unwrap();
            start.0 = node.scroll_position * node.inverse_scale_factor;
        })
        .observe(|event: On<PointerDrag>, scale: Res<UiScale>, mut query: Query<(&mut ScrollPosition, &Start)>| {
            let (mut position, start) = query.single_mut().unwrap();
            position.0 = (start.0 - event.distance / scale.0).max(Vec2::ZERO);
        });
    app.update();
    drag(&mut app, Vec2::new(50., 90.), Vec2::new(50., 30.));
    assert_eq!(app.world().get::<ScrollPosition>(area).unwrap().0.y, 60.);
    assert_eq!(rect(&app, content).min.y, -60.);
    drag(&mut app, Vec2::new(50., 30.), Vec2::new(50., 70.));
    assert_eq!(rect(&app, content).min.y, -20.);
}

#[test]
fn scrollbars() {
    let mut app = ui();
    let (area, content) = scroll_area(&mut app);
    let track = app.world_mut().spawn((
        Node { left: px(100), ..panel(16., 100.) },
        widgets::Scrollbar { target: area, orientation: ControlOrientation::Vertical, min_thumb_length: 10. },
    )).id();
    let thumb = app.world_mut().spawn((
        widgets::ScrollbarThumb::default(),
        Node { position_type: PositionType::Absolute, ..default() },
        ChildOf(track),
    )).id();
    app.update();
    assert_eq!(rect(&app, thumb).height(), 25.);
    assert!(app.world().resource::<bevy::ui::UiStack>().uinodes.contains(&thumb));
    let start = rect(&app, thumb).center();
    drag(&mut app, start, start + Vec2::Y * 50.);
    assert_eq!(rect(&app, content).min.y, -200.);
    assert_eq!(rect(&app, thumb).min.y, 50.);
    app.world_mut().get_mut::<Node>(content).unwrap().height = px(200);
    app.update();
    assert_eq!(rect(&app, thumb).height(), 50.);
    assert_eq!(rect(&app, thumb).max.y, rect(&app, track).max.y);
}

#[test]
fn scrollbar_lab_thumb_drag() {
    let mut app = ui();
    let world = app.world_mut();
    let camera = world.query_filtered::<Entity, With<Camera2d>>().single(world).unwrap();
    let scene = serde_json::from_value(serde_json::json!({
        "name": "scrollbars", "entities": [{"id": "lab", "components": [
            {"kind": "BevyLab", "data": {"id": "scrollbars", "caption": "Scroll"}}
        ]}]
    })).unwrap();
    arcana_runtime::bevy_lab::spawn(&mut world.commands(), camera, &scene).unwrap();
    world.flush();
    app.update();
    let world = app.world_mut();
    let thumb = world.query_filtered::<Entity, With<widgets::ScrollbarThumb>>().single(world).unwrap();
    let (track, bar) = world.query::<(Entity, &widgets::Scrollbar)>().single(world).unwrap();
    let area = bar.target;
    let start = rect(&app, thumb).center();
    let middle = rect(&app, track).center();
    assert!(start.y < middle.y);
    drag(&mut app, start, middle);
    assert!((rect(&app, thumb).center().y - middle.y).abs() < 1.);
    assert!(app.world().get::<ScrollPosition>(area).unwrap().0.y > rect(&app, area).height());
}

#[test]
fn vertical_slider() {
    let mut app = ui();
    let slider = app.world_mut().spawn((
        panel(30., 210.),
        widgets::Slider { orientation: widgets::SliderOrientation::Vertical, track_click: widgets::TrackClick::Snap },
        widgets::SliderValue(0.),
        widgets::SliderRange::new(0., 100.),
        widgets::SliderPrecision(0),
        widgets::SliderStep(5.),
    )).observe(widgets::slider_self_update).id();
    app.world_mut().spawn((widgets::SliderThumb, panel(10., 10.), ChildOf(slider), Pickable::IGNORE));
    app.update();
    for (y, expected) in [(55., 75.), (155., 25.), (209., 0.)] {
        click(&mut app, Vec2::new(15., y));
        assert_eq!(app.world().get::<widgets::SliderValue>(slider).unwrap().0, expected);
    }
    app.world_mut().resource_mut::<InputFocus>().set(slider, FocusCause::Navigated);
    key(&mut app, KeyCode::ArrowRight, Key::ArrowRight);
    assert_eq!(app.world().get::<widgets::SliderValue>(slider).unwrap().0, 5.);
}

#[test]
fn standard_widgets() {
    let mut app = ui();
    let group = app.world_mut().spawn((widgets::RadioGroup, panel(200., 40.)))
        .observe(widgets::radio_self_update).id();
    let [a, b] = [0, 1].map(|_| {
        app.world_mut().spawn((widgets::RadioButton, panel(100., 40.), ChildOf(group))).id()
    });
    app.update();
    let checked = |app: &App| [a, b].map(|id| app.world().entity(id).contains::<Checked>());
    click(&mut app, Vec2::new(50., 20.));
    assert_eq!(checked(&app), [true, false]);
    click(&mut app, Vec2::new(150., 20.));
    assert_eq!(checked(&app), [false, true]);
    app.world_mut().entity_mut(a).insert(InteractionDisabled);
    click(&mut app, Vec2::new(50., 20.));
    assert_eq!(checked(&app), [false, true]);
}

#[test]
fn standard_widgets_observers() {
    let mut app = ui();
    let checkbox = app.world_mut().spawn((widgets::Checkbox, panel(80., 40.), BackgroundColor(Color::BLACK)))
        .observe(widgets::checkbox_self_update)
        .observe(|event: On<Add<Checked>>, mut colors: Query<&mut BackgroundColor>| {
            colors.get_mut(event.entity).unwrap().0 = Color::WHITE;
        })
        .observe(|event: On<Remove<Checked>>, mut colors: Query<&mut BackgroundColor>| {
            colors.get_mut(event.entity).unwrap().0 = Color::BLACK;
        }).id();
    app.update();
    for color in [Color::WHITE, Color::BLACK] {
        click(&mut app, Vec2::new(40., 20.));
        assert_eq!(app.world().get::<BackgroundColor>(checkbox).unwrap().0, color);
    }
}

#[test]
fn headless_tabs() {
    let mut app = ui();
    let list = app.world_mut().spawn((widgets::TabList::default(), panel(240., 40.)))
        .observe(widgets::tablist_self_update).id();
    let [first, disabled, last] = [0, 1, 2].map(|_| {
        app.world_mut().spawn((widgets::Tab, panel(80., 40.), ChildOf(list))).id()
    });
    app.world_mut().entity_mut(disabled).insert(InteractionDisabled);
    app.world_mut().entity_mut(list).insert(widgets::SelectedTab(Some(first)));
    app.world_mut().resource_mut::<InputFocus>().set(first, FocusCause::Navigated);
    app.update();
    let selected = |app: &App| app.world().get::<widgets::SelectedTab>(list).unwrap().0;
    key(&mut app, KeyCode::ArrowRight, Key::ArrowRight);
    assert_eq!(app.world().get::<TabIndex>(last).unwrap().0, 0);
    assert_eq!(selected(&app), Some(first));
    key(&mut app, KeyCode::Enter, Key::Enter);
    assert_eq!(selected(&app), Some(last));
    app.world_mut().get_mut::<widgets::TabList>(list).unwrap().activation = widgets::TabActivation::Automatic;
    key(&mut app, KeyCode::ArrowRight, Key::ArrowRight);
    assert_eq!(selected(&app), Some(first));
}
