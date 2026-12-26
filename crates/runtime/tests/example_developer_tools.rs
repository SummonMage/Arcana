//! Headless developer-tool behaviors. Arcana enables Bevy diagnostics, UI,
//! gizmos and ECS introspection, not the optional dev_tools or BRP plugins.

use std::time::Duration;

use bevy::{
    camera::{CameraPlugin, CameraProjection, RenderTarget, RenderTargetInfo},
    diagnostic::{
        Diagnostic, DiagnosticPath, Diagnostics, DiagnosticsStore, FrameTimeDiagnosticsPlugin as Frame,
        RegisterDiagnostic,
    },
    ecs::schedule::NodeId,
    gizmos::gizmos::GizmoBuffer,
    image::TextureAtlasPlugin,
    input::{
        ButtonState, InputPlugin,
        common_conditions::input_just_pressed,
        keyboard::{Key, KeyboardInput},
        mouse::{AccumulatedMouseScroll, MouseScrollPixelsPerLine, MouseScrollUnit, MouseWheel},
        touch::TouchPhase,
    },
    input_focus::{
        InputDispatchPlugin, InputFocus, InputFocusPlugin,
        tab_navigation::{TabGroup, TabIndex, TabNavigationPlugin},
    },
    mesh::MeshPlugin,
    picking::{
        DefaultPickingPlugins,
        pointer::{Location, PointerAction, PointerId, PointerInput},
    },
    prelude::*,
    text::TextPlugin,
    time::{TimeUpdateStrategy, common_conditions::on_timer},
    ui::{UiGlobalTransform, UiPlugin},
    ui_widgets::{Activate, Button, UiWidgetsPlugins},
    window::{PrimaryWindow, WindowPlugin},
};

#[derive(Component)]
struct Readout(DiagnosticPath);

fn diagnostics_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, Frame::new(4)))
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(20)))
        .add_systems(
            PostUpdate,
            |store: Res<DiagnosticsStore>, mut rows: Query<(&Readout, &mut Text)>| {
                for (Readout(path), mut text) in &mut rows {
                    if let Some(value) = store.get(path).and_then(Diagnostic::value) {
                        text.0 = format!("{path}: {value:.1}");
                    }
                }
            },
        );
    app
}

fn press(app: &mut App, code: KeyCode) {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(code);
    app.update();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset(code);
}

#[test]
fn fps_overlay() {
    #[derive(Component)]
    struct Bar(usize);

    let mut app = diagnostics_app();
    let green = Color::srgb(0., 1., 0.);
    let red = Color::srgb(1., 0., 0.);
    let label = app.world_mut().spawn((
        Readout(Frame::FPS),
        Text::default(),
        TextColor(green),
        TextFont { font_size: FontSize::Px(42.), ..default() },
    )).id();
    let graph = app.world_mut().spawn(Node::default()).id();
    let bars = [0, 1, 2, 3].map(|i| {
        app.world_mut().spawn((Bar(i), Node::default(), ChildOf(graph))).id()
    });
    app.add_systems(
        PostUpdate,
        move |store: Res<DiagnosticsStore>,
              keys: Res<ButtonInput<KeyCode>>,
              mut nodes: Query<(&mut Node, Option<&Bar>)>,
              mut font: Single<&mut TextFont>,
              mut color: Single<&mut TextColor>| {
            for (toggle, entity) in [
                (keys.just_pressed(KeyCode::Digit4), label),
                (keys.just_released(KeyCode::Digit5), graph),
            ] {
                if toggle {
                    let mut node = nodes.get_mut(entity).unwrap().0;
                    node.display = if node.display == Display::None { Display::Flex } else { Display::None };
                }
            }
            if keys.just_pressed(KeyCode::Digit1) {
                color.0 = if color.0 == green { red } else { green };
            }
            if let FontSize::Px(size) = font.font_size {
                if keys.just_pressed(KeyCode::Digit2) {
                    font.font_size = FontSize::Px((size - 2.).max(2.));
                }
                if keys.just_pressed(KeyCode::Digit3) {
                    font.font_size = FontSize::Px(size + 2.);
                }
            }
            let history = store.get(&Frame::FRAME_TIME).unwrap();
            for (mut node, bar) in &mut nodes {
                if let Some(&ms) = bar.and_then(|Bar(i)| history.values().nth(*i)) {
                    node.height = px(ms as f32);
                }
            }
        },
    );
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "fps: 50.0");
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(40)));
    press(&mut app, KeyCode::Digit4);
    assert_eq!(app.world().get::<Node>(label).unwrap().display, Display::None);
    assert_eq!(app.world().get::<Node>(graph).unwrap().display, Display::Flex);
    assert_eq!(bars.map(|e| app.world().get::<Node>(e).unwrap().height), [px(20), px(20), px(20), px(40)]);
    press(&mut app, KeyCode::Digit2);
    assert_eq!(app.world().get::<TextFont>(label).unwrap().font_size, FontSize::Px(40.));
    press(&mut app, KeyCode::Digit3);
    press(&mut app, KeyCode::Digit1);
    assert_eq!(app.world().get::<TextColor>(label).unwrap().0, red);
    press(&mut app, KeyCode::Digit4);
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Digit5);
    app.update();
    assert_eq!(app.world().get::<Node>(graph).unwrap().display, Display::Flex);
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().release(KeyCode::Digit5);
    app.update();
    assert_eq!(app.world().get::<Node>(graph).unwrap().display, Display::None);
    assert_eq!(app.world().get::<Node>(label).unwrap().display, Display::Flex);
    assert_eq!(app.world().get::<TextFont>(label).unwrap().font_size, FontSize::Px(42.));
    assert_eq!(app.world().get::<Text>(label).unwrap().0, "fps: 25.0");
}

#[test]
fn diagnostics_overlay() {
    // Count actual assets instead of GPU allocations (no RenderApp).
    const MESHES: DiagnosticPath = DiagnosticPath::const_new("meshes");
    const MATERIALS: DiagnosticPath = DiagnosticPath::const_new("materials");
    fn toggle(mut rows: Query<&mut Node, With<Readout>>, entities: &[Entity]) {
        for &entity in entities {
            let mut row = rows.get_mut(entity).unwrap();
            row.display = if row.display == Display::None { Display::Flex } else { Display::None };
        }
    }

    let mut app = diagnostics_app();
    let [fps, time, meshes, materials] = [Frame::FPS, Frame::FRAME_TIME, MESHES, MATERIALS]
        .map(|path| app.world_mut().spawn((Readout(path), Text::default())).id());
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .register_diagnostic(Diagnostic::new(MESHES))
        .register_diagnostic(Diagnostic::new(MATERIALS))
        .add_systems(Update, (
            |mut diagnostics: Diagnostics, meshes: Res<Assets<Mesh>>, materials: Res<Assets<StandardMaterial>>| {
                diagnostics.add_measurement(&MESHES, || meshes.len() as f64);
                diagnostics.add_measurement(&MATERIALS, || materials.len() as f64);
            },
            (move |rows: Query<&mut Node, With<Readout>>| toggle(rows, &[fps, time]))
                .run_if(input_just_pressed(KeyCode::KeyF)),
            (move |rows: Query<&mut Node, With<Readout>>| toggle(rows, &[meshes, materials]))
                .run_if(input_just_pressed(KeyCode::KeyM)),
        ));
    let cube = app.world_mut().resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let material = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    app.world_mut().spawn((Mesh3d(cube), MeshMaterial3d(material)));
    let visible = |app: &App| [fps, time, meshes, materials].map(|e| app.world().get::<Node>(e).unwrap().display != Display::None);
    app.update();
    press(&mut app, KeyCode::KeyF);
    assert_eq!(visible(&app), [false, false, true, true]);
    assert_eq!(app.world().get::<Text>(materials).unwrap().0, "materials: 1.0");
    press(&mut app, KeyCode::KeyM);
    assert_eq!(visible(&app), [false; 4]);
    press(&mut app, KeyCode::KeyF);
    assert_eq!(visible(&app), [true, true, false, false]);
    assert_eq!(app.world().get::<Text>(time).unwrap().0, "frame_time: 20.0");
    let _plane = app.world_mut().resource_mut::<Assets<Mesh>>().add(Plane3d::default());
    press(&mut app, KeyCode::KeyM);
    assert_eq!(visible(&app), [true; 4]);
    assert_eq!(app.world().get::<Text>(meshes).unwrap().0, "meshes: 2.0");
}

#[test]
fn schedule_data() {
    // Use stable execution indices, as this build omits Bevy's debug names.
    let mut app = App::new();
    app.insert_resource(Time::<()>::default()).add_systems(Update, (
        |mut clock: ResMut<Time>| clock.advance_by(Duration::from_millis(20)),
        |clock: Res<Time>| assert_eq!(clock.delta(), Duration::from_millis(20)),
    ).chain());
    app.update();
    let schedule = app.world().resource::<Schedules>().get(Update).unwrap();
    let systems: Vec<_> = schedule.systems().unwrap().map(|(key, _)| NodeId::System(key)).collect();
    let index = |id| systems.iter().position(|&system| system == id).unwrap();
    let mut edges: Vec<_> = schedule.graph().dependency().graph().all_edges()
        .map(|(a, b)| (index(a), index(b))).collect();
    edges.sort_unstable();
    let data = serde_json::json!({
        "schedule": format!("{Update:?}"),
        "systems": systems.len(),
        "dependencies": edges,
    });
    let bytes = serde_json::to_vec(&data).unwrap();
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        serde_json::json!({"schedule":"Update","systems":2,"dependencies":[[0,1]]}));
}

// A world-anchored lattice needs only the cells covering the current view.
// Test the generated lines, not the optional infinite-grid fragment shader.
fn grid(center: Vec2, extent: Vec2, step: f32, ground: bool) -> Vec<Vec3> {
    let center = (center / step).round() * step;
    let cells = (extent / (2. * step)).ceil().as_uvec2() * 2 + UVec2::splat(2);
    let mut lines = GizmoBuffer::<DefaultGizmoConfigGroup, ()>::default();
    if ground {
        let pose = Isometry3d::new(
            Vec3::new(center.x, 0., center.y),
            Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        );
        lines.grid(pose, cells, Vec2::splat(step), Color::WHITE).outer_edges();
    } else {
        lines.grid_2d(center, cells, Vec2::splat(step), Color::WHITE).outer_edges();
    }
    lines.list_positions
}

#[test]
fn infinite_grid() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), MeshPlugin, CameraPlugin))
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(Update, (|mut plane: Single<(&mut Visibility, &InheritedVisibility)>| {
            *plane.0 = if plane.1.get() { Visibility::Hidden } else { Visibility::Visible };
        }).run_if(input_just_pressed(KeyCode::KeyP)));
    let plane = app.world_mut().spawn(Visibility::default()).id();
    app.update();
    let visible = |app: &App| app.world().get::<InheritedVisibility>(plane).unwrap().get();
    assert!(visible(&app));
    press(&mut app, KeyCode::KeyP);
    assert!(!visible(&app));
    press(&mut app, KeyCode::KeyP);
    assert!(visible(&app));

    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {physical_size: UVec2::splat(600), scale_factor: 1.});
    camera.computed.clip_from_view = PerspectiveProjection::default().get_clip_from_view();
    for x in [0., 1024.25] {
        let pose = Transform::from_xyz(x, 10., 0.).looking_to(Vec3::NEG_Y, Vec3::NEG_Z);
        let project = |pixel| {
            let ray = camera.viewport_to_world(&pose.into(), Vec2::splat(pixel)).unwrap();
            let distance = ray.intersect_plane(Vec3::ZERO, InfinitePlane3d::new(Vec3::Y)).unwrap();
            ray.get_point(distance).xz()
        };
        let (min, max) = (project(0.), project(600.));
        let lines = grid(project(300.), max - min, 1., true);
        assert!(lines.iter().all(|p| p.y.abs() < 1e-5 && (p.x - p.x.round()).abs() < 1e-5));
        assert!(lines.iter().any(|p| p.xz().cmple(min).all()));
        assert!(lines.iter().any(|p| p.xz().cmpge(max).all()));
        assert!(lines.chunks_exact(2).any(|pair| pair.iter().all(|p| (p.x - x.round()).abs() < 1e-5)));
    }
}

#[test]
fn infinite_grid_2d() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, InputPlugin))
        .add_systems(Update, |scroll: Res<AccumulatedMouseScroll>, pixels: Res<MouseScrollPixelsPerLine>,
                            mut projection: Single<&mut Projection>| {
            if let Projection::Orthographic(view) = &mut **projection {
                let delta = scroll.to_lines(&pixels).delta.y;
                view.scale = (view.scale * (1. - 0.1 * delta)).clamp(0.1, 5.);
                view.update(800., 600.);
            }
        });
    let camera = app.world_mut().spawn(Camera2d).id();
    let window = app.world_mut().spawn(Window::default()).id();
    for (y, expected) in [(0., 1.), (1., 0.9), (100., 0.1), (-500., 5.)] {
        app.world_mut().write_message(MouseWheel {
            unit: MouseScrollUnit::Line, x: 0., y, window, phase: TouchPhase::Moved,
        });
        app.update();
        let Projection::Orthographic(view) = app.world().get::<Projection>(camera).unwrap() else {
            panic!("expected a 2D orthographic camera");
        };
        assert_eq!(view.scale, expected);
        let points = grid(view.area.center(), view.area.size(), 10., false);
        assert!(points.iter().any(|p| p.truncate().cmple(view.area.min).all()));
        assert!(points.iter().any(|p| p.truncate().cmpge(view.area.max).all()));
        let pitch = points.chunks_exact(2).find(|line| line.iter().all(|p| p.x == 10.)).unwrap();
        assert!((view.get_clip_from_view().project_point3(pitch[0]).x * 400. - 10. / expected).abs() < 0.001);
    }
}

#[test]
fn app_under_test() {
    #[derive(Resource, Default)]
    struct ClickCount(u32);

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
        TabNavigationPlugin,
        DefaultPickingPlugins,
        UiPlugin,
        UiWidgetsPlugins,
    ))
    .init_resource::<ClickCount>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
    .add_systems(Update, (|mut button: Single<&mut Node, With<Button>>| {
        button.left = percent(55);
        button.top = percent(50);
    }).run_if(on_timer(Duration::from_secs(3))))
    .finish();
    app.cleanup();
    let world = app.world_mut();
    let window = world.query_filtered::<Entity, With<PrimaryWindow>>().single(world).unwrap();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(640, 480),
        scale_factor: 1.,
    });
    world.spawn((Camera2d, camera));
    let root = world
        .spawn((
            Node {
                width: percent(100),
                height: percent(100),
                ..default()
            },
            TabGroup::new(0),
        ))
        .id();
    let button = world
        .spawn((
            Button,
            TabIndex(0),
            ChildOf(root),
            Node {
                width: px(150),
                height: px(65),
                left: percent(10),
                top: percent(10),
                ..default()
            },
        ))
        .observe(|_: On<Activate>, mut count: ResMut<ClickCount>| count.0 += 1)
        .id();
    let center = |app: &App| {
        app.world().get::<UiGlobalTransform>(button).unwrap().affine().translation
    };
    app.update();
    let old = center(&app);
    let key = |app: &mut App, key_code, logical_key: Key| {
        for state in [ButtonState::Pressed, ButtonState::Released] {
            app.world_mut().write_message(KeyboardInput {
                key_code,
                logical_key: logical_key.clone(),
                state,
                text: None,
                repeat: false,
                window,
            });
            app.update();
        }
    };
    key(&mut app, KeyCode::Tab, Key::Tab);
    assert_eq!(app.world().resource::<InputFocus>().get(), Some(button));
    key(&mut app, KeyCode::Space, Key::Space);
    assert_eq!(app.world().resource::<ClickCount>().0, 1);
    for _ in 0..26 {
        app.update();
    }
    let new = center(&app);
    assert!(new.distance(old) > 150.);
    let target = RenderTarget::default().normalize(Some(window)).unwrap();
    for (position, expected) in [(old, 1), (new, 2)] {
        for action in [
            PointerAction::Move { delta: Vec2::ZERO },
            PointerAction::Press(PointerButton::Primary),
            PointerAction::Release(PointerButton::Primary),
        ] {
            app.world_mut().write_message(PointerInput {
                pointer_id: PointerId::Mouse,
                location: Location { target: target.clone(), position },
                action,
            });
            app.update();
        }
        assert_eq!(app.world().resource::<ClickCount>().0, expected);
    }
}
