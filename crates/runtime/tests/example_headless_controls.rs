//! Behavior equivalents for the upstream tree and split pane examples.
//! Bevy 0.20.1 lacks TreeView and SplitPane, so these compose its headless
//! widgets, picking and flex layout. All gestures enter through PointerInput.

use bevy::{
    camera::{CameraPlugin, RenderTargetInfo},
    image::TextureAtlasPlugin,
    input::InputPlugin,
    input_focus::{InputDispatchPlugin, InputFocusPlugin},
    mesh::MeshPlugin,
    picking::{
        DefaultPickingPlugins,
        pointer::{Location, PointerAction, PointerId, PointerInput},
    },
    prelude::*,
    text::TextPlugin,
    ui::{Checked, Selected, UiPlugin},
    ui_widgets::{
        Checkbox, ListBox, ListItem, UiWidgetsPlugins, ValueChange, checkbox_self_update,
        listbox_update_selection,
    },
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
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.,
    });
    app.world_mut().spawn((Camera2d, camera));
    app
}

fn rect(app: &App, id: Entity) -> Rect {
    let entity = app.world().entity(id);
    let center = entity.get::<UiGlobalTransform>().unwrap().affine().translation;
    Rect::from_center_size(center, entity.get::<ComputedNode>().unwrap().size())
}

fn pointer(app: &mut App, position: Vec2, action: PointerAction) {
    let world = app.world_mut();
    let window = world.query_filtered::<Entity, With<PrimaryWindow>>().single(world).unwrap();
    let target = bevy::camera::RenderTarget::default().normalize(Some(window)).unwrap();
    world.write_message(PointerInput {
        pointer_id: PointerId::Mouse,
        location: Location { target, position },
        action,
    });
    app.update();
}

fn gesture(app: &mut App, start: Vec2, motion: Vec2) {
    pointer(app, start, PointerAction::Move { delta: Vec2::ZERO });
    pointer(app, start, PointerAction::Press(PointerButton::Primary));
    if motion != Vec2::ZERO {
        let delta = motion / 2.;
        pointer(app, start + delta, PointerAction::Move { delta });
        pointer(app, start + motion, PointerAction::Move { delta });
    }
    pointer(app, start + motion, PointerAction::Release(PointerButton::Primary));
}

#[test]
fn headless_tree() {
    let mut app = ui();
    let world = app.world_mut();
    let column = Node { width: px(200), flex_direction: FlexDirection::Column, ..default() };
    let row = Node { height: px(30), ..default() };
    let tree = world.spawn((ListBox, column.clone())).observe(listbox_update_selection).id();
    let camera = world.spawn((ListItem, row.clone(), ChildOf(tree))).id();
    let scene = world.spawn((column.clone(), ChildOf(tree))).id();
    let branch = world.spawn((Node { display: Display::None, ..column }, ChildOf(scene))).id();
    let ground = world.spawn((ListItem, row.clone(), ChildOf(branch))).id();
    let player = world.spawn((ListItem, row.clone(), ChildOf(branch))).id();
    let toggle = world.spawn((Checkbox, row.clone()))
        .observe(checkbox_self_update)
        .observe(move |change: On<ValueChange<bool>>, mut nodes: Query<&mut Node>| {
            nodes.get_mut(branch).unwrap().display =
                if change.value { Display::Flex } else { Display::None };
        })
        .id();
    world.entity_mut(scene).insert_child(0, toggle);
    let assets = world.spawn((ListItem, row, ChildOf(tree))).id();
    app.update();

    let disclosure = rect(&app, toggle).center();
    let collapsed = rect(&app, assets);
    gesture(&mut app, disclosure, Vec2::ZERO);
    assert!(app.world().entity(toggle).contains::<Checked>());
    assert_eq!(rect(&app, assets).min.y - collapsed.min.y, 60.);
    let player_position = rect(&app, player).center();
    let ground_position = rect(&app, ground).center();
    gesture(&mut app, ground_position, Vec2::ZERO);
    assert!(app.world().entity(ground).contains::<Selected>());
    gesture(&mut app, player_position, Vec2::ZERO);
    assert!(app.world().entity(player).contains::<Selected>());
    assert!(!app.world().entity(ground).contains::<Selected>());

    gesture(&mut app, disclosure, Vec2::ZERO);
    assert!(!app.world().entity(toggle).contains::<Checked>());
    assert_eq!(rect(&app, assets), collapsed);
    assert_eq!(rect(&app, player).size(), Vec2::ZERO);
    let camera_position = rect(&app, camera).center();
    gesture(&mut app, camera_position, Vec2::ZERO);
    gesture(&mut app, player_position, Vec2::ZERO);
    assert!(app.world().entity(camera).contains::<Selected>());
    assert!(!app.world().entity(player).contains::<Selected>());
}

#[test]
fn headless_split_pane() {
    let mut app = ui();
    let world = app.world_mut();
    let root = world.spawn(Node { width: px(612), height: px(240), ..default() }).id();
    // The outer split is 1:2:1 with 6px handles. The center absorbs changes
    // in available space; only the left pane's basis is controlled by the drag.
    let outer = Node { flex_basis: px(150), min_width: px(60), ..default() };
    let divider = Node { width: px(6), flex_shrink: 0., ..default() };
    let left = world.spawn((outer.clone(), ChildOf(root))).id();
    let handle = world.spawn((divider.clone(), ChildOf(root))).id();
    let middle = world.spawn((
        Node { flex_grow: 1., min_width: px(120), ..default() },
        ChildOf(root),
    )).id();
    world.spawn((divider, ChildOf(root)));
    let right = world.spawn((Node { flex_shrink: 0., ..outer }, ChildOf(root))).id();
    #[derive(Component, Default)]
    struct DragOrigin(f32);
    world.entity_mut(handle)
        .insert(DragOrigin::default())
        .observe(move |event: On<PointerDragStart>, nodes: Query<&ComputedNode>, mut origins: Query<&mut DragOrigin>| {
            origins.get_mut(event.entity).unwrap().0 = nodes.get(left).unwrap().size().x;
        })
        .observe(move |event: On<PointerDrag>, origins: Query<&DragOrigin>, mut nodes: Query<&mut Node>| {
            let start = origins.get(event.entity).unwrap().0;
            nodes.get_mut(left).unwrap().flex_basis = px(start + event.distance.x);
        });
    app.update();

    let fixed = rect(&app, right);
    for (motion, expected) in [
        (Vec2::new(80., 36.), 80.),
        (Vec2::new(-40., -12.), -40.),
        (Vec2::new(200., 0.), 140.), // middle reaches its minimum
        (Vec2::new(-300., 0.), -270.), // left reaches its minimum
    ] {
        let before = [left, handle, middle].map(|id| rect(&app, id));
        gesture(&mut app, before[1].center(), motion);
        assert_eq!(rect(&app, left).width() - before[0].width(), expected);
        assert_eq!(rect(&app, handle).center() - before[1].center(), Vec2::X * expected);
        assert_eq!(before[2].width() - rect(&app, middle).width(), expected);
        assert_eq!(rect(&app, right), fixed);
    }
}
