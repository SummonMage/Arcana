//! Headless panel gestures. Bevy 0.20.1 has draggable dialogs but no DockTree;
//! the dock example's edge splits here use UI picking and a two-pane flex layout.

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
    ui::{Selected, UiPlugin},
    ui_widgets::{Dialog, DialogDragHandle, SelectedTab, Tab, TabList, UiWidgetsPlugins, tablist_self_update},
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
        physical_size: UVec2::new(960, 640),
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

fn drag(app: &mut App, start: Vec2, end: Vec2) {
    pointer(app, start, PointerAction::Move { delta: Vec2::ZERO });
    pointer(app, start, PointerAction::Press(PointerButton::Primary));
    let delta = (end - start) / 2.;
    pointer(app, start + delta, PointerAction::Move { delta });
    pointer(app, end, PointerAction::Move { delta });
    pointer(app, end, PointerAction::Release(PointerButton::Primary));
}

#[test]
fn draggable_panel() {
    let mut app = ui();
    let panel = app.world_mut().spawn((Dialog, Node {
        position_type: PositionType::Absolute,
        left: px(100.),
        top: px(80.),
        width: px(200.),
        height: px(160.),
        ..default()
    })).id();
    let title = app.world_mut().spawn((DialogDragHandle, Node {
        width: percent(100.),
        height: px(32.),
        ..default()
    }, ChildOf(panel))).id();
    app.update();

    let original = rect(&app, panel);
    drag(&mut app, original.center(), original.center() + Vec2::splat(30.));
    assert_eq!(rect(&app, panel), original, "body is not a drag handle");

    let mut expected = original;
    for delta in [Vec2::new(160., 80.), Vec2::new(-60., 40.)] {
        let start = rect(&app, title).center();
        drag(&mut app, start, start + delta);
        expected = Rect::from_center_size(expected.center() + delta, original.size());
        assert_eq!(rect(&app, panel), expected);
        assert_eq!(rect(&app, title).center(), start + delta);
    }
    pointer(&mut app, Vec2::ZERO, PointerAction::Move { delta: -Vec2::splat(60.) });
    assert_eq!(rect(&app, panel), expected, "release ends the drag");
}

fn dock_panes(app: &mut App) -> [Entity; 2] {
    let host = app.world_mut().spawn(Node {
        width: px(600.),
        height: px(360.),
        ..default()
    }).id();
    let [editor, inspector] = std::array::from_fn(|_| {
        app.world_mut().spawn((Node {
            flex_basis: px(0.),
            flex_grow: 1.,
            flex_direction: FlexDirection::Column,
            ..default()
        }, ChildOf(host))).id()
    });
    app.world_mut().entity_mut(editor).observe(
        move |drop: On<PointerDragDrop>,
              layout: Query<(&ComputedNode, &UiGlobalTransform)>,
              parents: Query<&ChildOf>,
              mut nodes: Query<&mut Node>| {
            if drop.dropped != inspector && !parents.iter_ancestors(drop.dropped).any(|id| id == inspector) {
                return;
            }
            let (node, transform) = layout.get(editor).unwrap();
            let p = node.normalize_point(*transform, drop.pointer.position).unwrap();
            // Same nearest-edge quarter bands as upstream DockDropZone::at.
            let edges = [
                (0.5 + p.x, FlexDirection::RowReverse),
                (0.5 - p.x, FlexDirection::Row),
                (0.5 + p.y, FlexDirection::ColumnReverse),
                (0.5 - p.y, FlexDirection::Column),
            ];
            if let Some((_, direction)) = edges.into_iter()
                .filter(|(distance, _)| *distance < 0.25)
                .min_by(|a, b| a.0.total_cmp(&b.0))
            {
                nodes.get_mut(host).unwrap().flex_direction = direction;
            }
        },
    );
    [editor, inspector]
}

#[test]
fn dock() {
    let mut app = ui();
    let [editor, inspector] = dock_panes(&mut app);
    app.update();
    assert_eq!(rect(&app, inspector), Rect::new(300., 0., 600., 360.));
    // Each drop must pick the editor at its *new* location after the last split.
    for (end, pane, other) in [
        (Vec2::new(150., 350.), Rect::new(0., 180., 600., 360.), Rect::new(0., 0., 600., 180.)),
        (Vec2::new(10., 90.), Rect::new(0., 0., 300., 360.), Rect::new(300., 0., 600., 360.)),
        (Vec2::new(450., 10.), Rect::new(0., 0., 600., 180.), Rect::new(0., 180., 600., 360.)),
        (Vec2::new(590., 270.), Rect::new(300., 0., 600., 360.), Rect::new(0., 0., 300., 360.)),
    ] {
        let start = rect(&app, inspector).center();
        drag(&mut app, start, end);
        assert_eq!(rect(&app, inspector), pane);
        assert_eq!(rect(&app, editor), other);
    }
}

// Behavioral equivalent only: no bevy_feathers plugin, theme resolution or
// rendering. Use its dark tab colors locally. Dragging a tab moves the entire
// pane in this fixture, not a single tab between DockTree groups.
#[test]
fn feathers_dock() {
    const HEADER: Color = Color::oklcha(0.2414, 0.0095, 285.67, 1.);
    const BODY: Color = Color::oklcha(0.2866, 0.0072, 285.93, 1.);

    let mut app = ui();
    let [editor, inspector] = dock_panes(&mut app);
    let list = app.world_mut().spawn((
        TabList::default(), Node { height: px(40.), ..default() },
        BackgroundColor(HEADER), ChildOf(inspector),
    )).observe(tablist_self_update).id();
    let tabs = ["Properties", "History"].map(|name| {
        app.world_mut().spawn((
            Name::new(name), Tab, Node { width: px(100.), ..default() }, ChildOf(list),
        )).id()
    });
    let pages = tabs.map(|_| {
        app.world_mut().spawn((
            Node { flex_grow: 1., ..default() }, BackgroundColor(BODY), ChildOf(inspector),
        )).id()
    });
    app.world_mut().entity_mut(list).insert(SelectedTab(Some(tabs[0])));
    app.add_systems(Update, move |selection: Query<&SelectedTab>, mut colors: Query<&mut BackgroundColor>,
                                  mut nodes: Query<&mut Node>| {
        let selected = selection.get(list).unwrap().0;
        for (tab, page) in tabs.into_iter().zip(pages) {
            let active = selected == Some(tab);
            colors.get_mut(tab).unwrap().0 = if active { BODY } else { Color::NONE };
            nodes.get_mut(page).unwrap().display = if active { Display::Flex } else { Display::None };
        }
    });
    let click = |app: &mut App, tab| {
        let p = rect(app, tab).center();
        pointer(app, p, PointerAction::Move { delta: Vec2::ZERO });
        pointer(app, p, PointerAction::Press(PointerButton::Primary));
        pointer(app, p, PointerAction::Release(PointerButton::Primary));
    };
    let check = |app: &App, expected| {
        assert_eq!(app.world().get::<SelectedTab>(list).unwrap().0, Some(expected));
        for (tab, page) in tabs.into_iter().zip(pages) {
            let active = tab == expected;
            assert_eq!(app.world().entity(tab).contains::<Selected>(), active);
            let color = app.world().get::<BackgroundColor>(tab).unwrap().0;
            assert_eq!(color, if active { BODY } else { Color::NONE });
            assert_eq!(rect(app, page).height() > 0., active);
        }
    };
    app.update();
    click(&mut app, tabs[1]);
    check(&app, tabs[1]);
    let start = rect(&app, tabs[1]).center();
    drag(&mut app, start, Vec2::new(150., 350.));
    assert_eq!(rect(&app, editor), Rect::new(0., 0., 600., 180.));
    assert_eq!(rect(&app, inspector), Rect::new(0., 180., 600., 360.));
    check(&app, tabs[1]);
    for tab in tabs {
        click(&mut app, tab);
        check(&app, tab);
    }
}

// 0.20.1 takes numbered grid lines. Resolve this example's single-row named
// areas and unique line names in the fixture, not with a native Bevy parser.
#[test]
fn named_grid() {
    let mut app = ui();
    let grid = app.world_mut().spawn(Node {
        display: Display::Grid,
        width: px(960.),
        height: px(640.),
        padding: UiRect::all(px(12.)),
        row_gap: px(12.),
        column_gap: px(12.),
        grid_template_columns: vec![GridTrack::px(180.), GridTrack::flex(1.), GridTrack::px(200.)],
        grid_template_rows: vec![GridTrack::px(64.), GridTrack::flex(1.), GridTrack::px(48.)],
        ..default()
    }).id();
    let areas = [
        ["header", "header", "header"],
        ["sidebar", "main", "inspector"],
        ["footer", "footer", "footer"],
    ];
    // Deliberately insert out of visual order so auto-placement cannot pass.
    let [footer, inspector, main, sidebar, header] =
        ["footer", "inspector", "main", "sidebar", "header"].map(|name| {
            let row = areas.iter().position(|r| r.contains(&name)).unwrap();
            let start = areas[row].iter().position(|&n| n == name).unwrap();
            let end = areas[row].iter().rposition(|&n| n == name).unwrap();
            let node = Node {
                grid_row: GridPlacement::start(row as i16 + 1),
                grid_column: GridPlacement::start_end(start as i16 + 1, end as i16 + 2),
                ..default()
            };
            app.world_mut().spawn((node, ChildOf(grid))).id()
        });
    let mut panel = app.world_mut().get_mut::<Node>(main).unwrap();
    panel.display = Display::Grid;
    panel.padding = UiRect::all(px(12.));
    panel.row_gap = px(8.);
    panel.column_gap = px(8.);
    panel.grid_template_columns = vec![GridTrack::px(80.), GridTrack::flex(1.), GridTrack::px(80.)];
    panel.grid_template_rows = vec![GridTrack::px(40.), GridTrack::flex(1.)];

    let columns = ["outer-start", "content-start", "content-end", "outer-end"];
    let rows = ["top", "body-start", "body-end"];
    let line = |lines: &[&str], name: &str| {
        lines.iter().position(|&n| n == name).unwrap() as i16 + 1
    };
    let [card, banner] = [
        ("content-start", "content-end", "body-start", "body-end"),
        ("outer-start", "outer-end", "top", "body-start"),
    ].map(|(left, right, top, bottom)| {
        let node = Node {
            grid_column: GridPlacement::start_end(line(&columns, left), line(&columns, right)),
            grid_row: GridPlacement::start_end(line(&rows, top), line(&rows, bottom)),
            ..default()
        };
        app.world_mut().spawn((node, ChildOf(main))).id()
    });

    for (width, height) in [(960., 640.), (800., 480.)] {
        let mut node = app.world_mut().get_mut::<Node>(grid).unwrap();
        node.width = px(width);
        node.height = px(height);
        app.update();
        let right = width - 224.;
        let bottom = height - 72.;
        assert_eq!(rect(&app, header), Rect::new(12., 12., width - 12., 76.));
        assert_eq!(rect(&app, footer), Rect::new(12., bottom + 12., width - 12., height - 12.));
        assert_eq!(rect(&app, sidebar), Rect::new(12., 88., 192., bottom));
        assert_eq!(rect(&app, inspector), Rect::new(right + 12., 88., width - 12., bottom));
        assert_eq!(rect(&app, main), Rect::new(204., 88., right, bottom));
        assert_eq!(rect(&app, banner), Rect::new(216., 100., right - 12., 140.));
        assert_eq!(rect(&app, card), Rect::new(304., 148., right - 100., bottom - 12.));
    }
}
