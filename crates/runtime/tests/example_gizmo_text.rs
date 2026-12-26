//! Inspect Bevy's stroke text after gizmo collection, without a window or GPU.
use std::any::TypeId;

use arcana_runtime::HeadlessPlugin;
use bevy::{
    camera::{CameraPlugin, CameraUpdateSystems, RenderTarget},
    color::palettes::css::{BLUE, GREEN, ORANGE, RED, YELLOW},
    gizmos::{GizmoHandles, GizmoPlugin},
    math::Isometry2d,
    mesh::MeshPlugin,
    prelude::*,
    render::{camera::camera_system, texture::ManualTextureViews},
    window::WindowPlugin,
};

fn scene(camera: impl Bundle, position: Vec3) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((
        HeadlessPlugin::default(),
        AssetPlugin::default(),
        WindowPlugin {
            primary_window: None,
            ..default()
        },
        TransformPlugin,
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
        GizmoPlugin,
    ))
    .init_resource::<ManualTextureViews>()
    .add_systems(PostUpdate, camera_system.in_set(CameraUpdateSystems));
    let view = app
        .world_mut()
        .spawn((
            camera,
            RenderTarget::None {
                size: UVec2::new(800, 600),
            },
            Transform::from_translation(position),
        ))
        .id();
    (app, view)
}

#[derive(Component)]
struct Label(&'static str, Color);

fn collected(app: &App) -> &GizmoAsset {
    let world = app.world();
    let handles = world.resource::<GizmoHandles>();
    let handle = handles.handles()[&TypeId::of::<DefaultGizmoConfigGroup>()]
        .as_ref()
        .unwrap();
    world.resource::<Assets<GizmoAsset>>().get(handle).unwrap()
}

// Keep each label's strokes separate by ink color. Bevy inserts NaNs between polylines.
fn ink_vertices(app: &App, color: Color) -> Vec<Vec3> {
    let buffer = collected(app).buffer();
    let color = color.to_linear();
    buffer
        .strip_positions
        .iter()
        .zip(&buffer.strip_colors)
        .filter_map(|(&point, &ink)| (point.is_finite() && ink == color).then_some(point))
        .collect()
}

fn strokes(app: &App, view: Entity, object: Entity, offset: Vec3) -> (Vec<Vec3>, Vec2) {
    let world = app.world();
    let vertices = ink_vertices(app, world.get::<Label>(object).unwrap().1);
    let anchor = world.get::<GlobalTransform>(object).unwrap().translation() + offset;
    assert!(vertices.len() > 4);
    let camera = world.get::<Camera>(view).unwrap();
    let pose = world.get::<GlobalTransform>(view).unwrap();
    let project = |p| camera.world_to_viewport(pose, p).unwrap();
    let mut bounds = Rect::EMPTY;
    for &point in &vertices {
        assert!((point.z - anchor.z).abs() < 1e-5);
        bounds = bounds.union_point(project(point));
    }
    let screen = project(anchor);
    assert!(
        bounds.contains(screen),
        "{screen:?} outside label {bounds:?}"
    );
    (vertices, bounds.center())
}

#[test]
fn anchored_text_gizmos() {
    // Expected ink bounds relative to the pivot, in Simplex units (21 per cap height).
    let labels = [
        ("left", Vec2::NEG_X, RED, [4., -11.2, 48., 9.8]),
        ("right", Vec2::X, ORANGE, [-67., -18.2, -2., 10.8]),
        ("center", Vec2::ZERO, YELLOW, [-46., -11.2, 48., 9.8]),
        ("top", Vec2::Y, GREEN, [-23., -36.4, 22., -8.4]),
        ("bottom", Vec2::NEG_Y, BLUE, [-51.5, 7., 51.5, 28.]),
    ];
    let (mut app, _) = scene(Camera2d, Vec3::ZERO);
    app.add_systems(Update, move |mut gizmos: Gizmos, time: Res<Time>| {
        for (label, direction, color, _) in labels {
            let anchor = direction * 0.5;
            let pivot = anchor * 350.;
            gizmos.text_2d(
                Isometry2d::from_translation(pivot),
                "+",
                12.,
                Vec2::ZERO,
                Color::WHITE,
            );
            gizmos.text_2d(
                Isometry2d::new(pivot, Rot2::radians(time.elapsed_secs())),
                label,
                25.,
                anchor,
                color,
            );
        }
    });
    let mut last_angle = None;
    for _ in 0..2 {
        app.update();
        let angle = app.world().resource::<Time>().elapsed_secs();
        assert_ne!(last_angle.replace(angle), Some(angle));
        let undo_rotation = Rot2::radians(-angle);
        let markers = ink_vertices(&app, Color::WHITE);
        assert_eq!(markers.len(), labels.len() * 4);
        for (i, (label, direction, color, [x0, y0, x1, y1])) in labels.into_iter().enumerate() {
            let pivot = direction * 175.;
            // Both arms of the white + stay fixed while the colored ink rotates.
            let cross = [(0., 6.8), (0., -11.2), (-9., -2.2), (9., -2.2)];
            for (j, (x, y)) in cross.into_iter().enumerate() {
                let expected = pivot + Vec2::new(x, y) * (12. / 21.);
                assert!(markers[i * 4 + j].abs_diff_eq(expected.extend(0.), 1e-3));
            }
            let mut bounds = Rect::EMPTY;
            for point in ink_vertices(&app, color.into()) {
                let local = undo_rotation * (point.truncate() - pivot);
                bounds = bounds.union_point(local * (21. / 25.));
            }
            assert!(bounds.min.abs_diff_eq(Vec2::new(x0, y0), 1e-3), "{label}");
            assert!(bounds.max.abs_diff_eq(Vec2::new(x1, y1), 1e-3), "{label}");
        }
    }
}

#[test]
fn text_gizmos_font() {
    const GLYPHS: &str = " !\"#$%&'()*\n\
        +,-./012345\n\
        6789:;<=>?@\n\
        ABCDEFGHIJK\n\
        LMNOPQRSTUV\n\
        WXYZ[\\]^_`a\n\
        bcdefghijkl\n\
        mnopqrstuvw\n\
        xyz{|}~";
    let (mut app, _) = scene(Camera2d, Vec3::ZERO);
    app.add_systems(Update, |mut gizmos: Gizmos| {
        gizmos.text_2d(Isometry2d::IDENTITY, GLYPHS, 40., Vec2::ZERO, Color::WHITE);
    });
    app.update();

    let vertices = ink_vertices(&app, Color::WHITE);
    // Undo the 40px cap scale and centered layout (225 units wide, 36.4 per line).
    // Check each row's vertex count including seam joins, and the actual ink bounds.
    let rows = [
        (141, 20., -7., 184., 25.),
        (95, 4., -7., 211., 25.),
        (188, 4., -4., 216., 21.),
        (118, 1., 0., 203., 21.),
        (128, 4., -2., 224., 21.),
        (74, 2., -7., 181., 25.),
        (127, 4., -7., 163., 22.),
        (127, 4., -7., 202., 21.),
        (116, 3., -7., 107., 25.),
    ];
    let mut remaining = vertices.as_slice();
    for (i, (count, x0, y0, x1, y1)) in rows.into_iter().enumerate() {
        let (row, rest) = remaining.split_at(count);
        remaining = rest;
        let baseline = Vec2::new(-112.5, 134.4 - 36.4 * i as f32);
        let local = |p: Vec3| p.truncate() * (21. / 40.) - baseline;
        let mut bounds = Rect::EMPTY;
        for &point in row {
            assert_eq!(point.z, 0.);
            bounds = bounds.union_point(local(point));
        }
        assert!(bounds.min.abs_diff_eq(Vec2::new(x0, y0), 1e-3), "row {i}");
        assert!(bounds.max.abs_diff_eq(Vec2::new(x1, y1), 1e-3), "row {i}");
        // Sample punctuation after the leading space, a digit, and a capital.
        let samples: &[(usize, f32, f32)] = match i {
            0 => &[(0, 21., 21.), (1, 21., 7.), (4, 21., 0.)], // ! stem and dot
            2 => &[(0, 16., 18.), (7, 4., 7.), (22, 4., 7.)],  // 6 hook and loop
            3 => &[(0, 9., 21.), (4, 4., 7.), (5, 14., 7.)],   // A apex and crossbar
            _ => &[],
        };
        for &(index, x, y) in samples {
            assert!(local(row[index]).abs_diff_eq(Vec2::new(x, y), 1e-3));
        }
    }
    assert!(remaining.is_empty());
}

#[test]
fn _2d_text_gizmos() {
    let (mut app, view) = scene(Camera2d, Vec3::ZERO);
    app.add_systems(
        Update,
        |mut gizmos: Gizmos, labels: Query<(&Transform, &Label)>| {
            for (pose, label) in &labels {
                gizmos.text_2d(
                    Isometry2d::new(pose.translation.truncate(), Rot2::degrees(2.)),
                    label.0,
                    20.,
                    Vec2::ZERO,
                    label.1,
                );
            }
        },
    );
    let anchors = [
        (Vec3::new(-140., 60., 0.), Label("West", RED.into())),
        (Vec3::new(120., -80., 0.), Label("East", YELLOW.into())),
    ]
    .map(|(position, label)| {
        app.world_mut()
            .spawn((Transform::from_translation(position), label))
            .id()
    });
    app.update();
    let before = anchors.map(|id| strokes(&app, view, id, Vec3::ZERO));
    app.world_mut()
        .get_mut::<Transform>(view)
        .unwrap()
        .translation += Vec3::new(48., 32., 0.);
    app.update();
    for (id, (points, screen)) in anchors.into_iter().zip(before) {
        let (after, moved) = strokes(&app, view, id, Vec3::ZERO);
        assert_eq!(points, after);
        assert!((moved - screen).abs_diff_eq(Vec2::new(-48., 32.), 1e-3));
    }
}

#[test]
fn _3d_text_gizmos() {
    let (mut app, view) = scene(Camera3d::default(), Vec3::Z * 10.);
    app.add_systems(
        Update,
        |mut gizmos: Gizmos, objects: Query<(&Transform, &Label), With<Mesh3d>>| {
            for (pose, label) in &objects {
                gizmos.text(
                    Isometry3d::from_translation(pose.translation + Vec3::Y),
                    label.0,
                    0.5,
                    Vec2::ZERO,
                    label.1,
                );
            }
        },
    );
    let cube = app
        .world_mut()
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::from_length(1.));
    let objects = [
        (Vec3::new(-1., 0., 2.), Label("Near", RED.into())),
        (Vec3::new(2., -1., -6.), Label("Far", YELLOW.into())),
    ]
    .map(|(position, label)| {
        app.world_mut()
            .spawn((
                Mesh3d(cube.clone()),
                Transform::from_translation(position),
                label,
            ))
            .id()
    });
    app.update();
    let before = objects.map(|id| strokes(&app, view, id, Vec3::Y));
    app.world_mut()
        .get_mut::<Transform>(view)
        .unwrap()
        .translation
        .x += 1.;
    app.update();
    let shifts = objects.map(|id| strokes(&app, view, id, Vec3::Y));
    for ((points, screen), (after, moved)) in before.iter().zip(&shifts) {
        assert_eq!(points, after);
        assert!(moved.x < screen.x);
        assert!((moved.y - screen.y).abs() < 1e-3);
    }
    // At depths 8 and 16, the nearer label traverses twice as many pixels.
    let [near, far] = [0, 1].map(|i| before[i].1.x - shifts[i].1.x);
    assert!((near - 2. * far).abs() < 1e-3);
}
