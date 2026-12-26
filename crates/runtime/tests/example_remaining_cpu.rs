//! CPU-side example criteria: inspect generated geometry, live ECS state and animation output.
use arcana_project::{bevy_light::Light, bevy_motion::Motion};
use arcana_runtime::{bevy_light, bevy_motion, HeadlessPlugin};
use bevy::{
    animation::{animated_field, AnimatedBy, AnimationTargetId},
    asset::io::{
        memory::{Dir, MemoryAssetReader},
        AssetSourceBuilder,
    },
    ecs::schedule::ScheduleCleanupPolicy,
    gizmos::{GizmoHandles, GizmoPlugin},
    image::{CompressedImageFormats, ImageLoader},
    light::gizmos::{LightGizmoConfigGroup, LightGizmoPlugin, ShowLightGizmo},
    mesh::{primitives::CircularMeshUvMode, MeshPlugin, VertexAttributeValues},
    prelude::*,
};
use serde_json::json;
use std::{
    any::TypeId,
    f32::consts::FRAC_PI_2,
    path::Path,
    time::{Duration, Instant},
};

fn close(actual: Vec3, expected: Vec3) {
    assert!(actual.abs_diff_eq(expected, 1e-5), "{actual:?} != {expected:?}");
}

#[test]
fn mesh2d_arcs() {
    // Same ninety-degree rim, but the sector fills to the origin and the
    // segment stops at the chord. Rotating the UV mask must not move either.
    let meshes = |angle| {
        let mask = CircularMeshUvMode::Mask { angle };
        [
            CircularSector::from_degrees(2., 90.).mesh().resolution(9).uv_mode(mask).build(),
            CircularSegment::from_degrees(2., 90.).mesh().resolution(9).uv_mode(mask).build(),
        ]
    };
    for (i, (mesh, rotated)) in meshes(0.).into_iter().zip(meshes(FRAC_PI_2)).enumerate() {
        let positions = |m: &Mesh| match m.attribute(Mesh::ATTRIBUTE_POSITION).unwrap() {
            VertexAttributeValues::Float32x3(p) => p.clone(),
            _ => panic!("expected xyz positions"),
        };
        let uv = |m: &Mesh| match m.attribute(Mesh::ATTRIBUTE_UV_0).unwrap() {
            VertexAttributeValues::Float32x2(p) => p.clone(),
            _ => panic!("expected uv coordinates"),
        };
        let p = positions(&mesh);
        assert_eq!(p, positions(&rotated));
        assert_eq!(p.len(), 10);
        assert_eq!(mesh.indices().unwrap().len(), 8 * 3);
        close(p[0].into(), if i == 0 { Vec3::ZERO } else { Vec3::Y * 2f32.sqrt() });
        close(p[5].into(), Vec3::Y * 2.);
        for (a, b) in uv(&mesh).into_iter().zip(uv(&rotated)).skip(1) {
            let a = Vec2::from(a) - Vec2::splat(0.5);
            let b = Vec2::from(b) - Vec2::splat(0.5);
            assert!((a.length() - 0.5).abs() < 1e-5);
            assert!((b.length() - 0.5).abs() < 1e-5 && a.dot(b).abs() < 1e-5);
        }
    }
}

#[test]
fn light_gizmos() {
    let mut app = App::new();
    app.add_plugins((
        HeadlessPlugin::default(),
        AssetPlugin::default(),
        TransformPlugin,
        MeshPlugin,
        GizmoPlugin,
        LightGizmoPlugin,
    ));
    let id = app.world_mut().spawn(Transform::from_xyz(2., 1., -3.)).id();
    let set = |app: &mut App, enabled| {
        let light = Light::from_data(&json!({
            "kind":"point", "range":4, "intensity":500, "show_gizmo":enabled
        })).unwrap();
        bevy_light::insert(&mut app.world_mut().entity_mut(id), light);
        app.update();
    };
    let geometry = |app: &App| {
        let handles = app.world().resource::<GizmoHandles>();
        let Some(handle) = &handles.handles()[&TypeId::of::<LightGizmoConfigGroup>()] else {
            return Vec::new();
        };
        let buf = app.world().resource::<Assets<GizmoAsset>>().get(handle).unwrap().buffer();
        buf.list_positions.iter().chain(&buf.strip_positions).copied()
            .filter(|p| p.is_finite()).collect()
    };
    set(&mut app, true);
    assert!(app.world().get::<ShowLightGizmo>(id).is_some());
    let before = geometry(&app);
    assert!(!before.is_empty());
    app.world_mut().get_mut::<Transform>(id).unwrap().translation.x += 5.;
    app.update();
    let after = geometry(&app);
    assert_eq!(before.len(), after.len());
    for (a, b) in before.into_iter().zip(after) {
        close(b - a, Vec3::X * 5.);
    }
    set(&mut app, false);
    assert!(app.world().get::<ShowLightGizmo>(id).is_none());
    assert!(geometry(&app).is_empty());
    assert_eq!(app.world().get::<PointLight>(id).unwrap().intensity, 500.);
}

fn play<T: Bundle>(bundle: T, target: AnimationTargetId, clip: AnimationClip) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((
        HeadlessPlugin { timestep: Duration::from_millis(250), ..default() },
        AssetPlugin::default(),
        TransformPlugin,
        AnimationPlugin,
    ));
    let (graph, node) = AnimationGraph::from_clip(app.world_mut().add_asset(clip));
    let graph = app.world_mut().add_asset(graph);
    app.update();
    let mut player = AnimationPlayer::default();
    player.play(node).repeat();
    let root = app.world_mut().spawn((player, AnimationGraphHandle(graph))).id();
    let id = app.world_mut().spawn((bundle, target, AnimatedBy(root))).id();
    (app, id)
}

#[test]
fn animated_ui() {
    let target = AnimationTargetId::from_name(&Name::new("label"));
    let mut clip = AnimationClip::default();
    clip.add_curve_to_target(target, AnimatableCurve::new(
        animated_field!(UiTransform::scale),
        UnevenSampleAutoCurve::new([(0., Vec2::ONE), (0.5, Vec2::splat(2.)), (1., Vec2::ONE)]).unwrap(),
    ));
    let (mut app, id) = play((Text::new("label"), UiTransform::default()), target, clip);
    for scale in [1.5, 2., 1.5, 1., 1.5] {
        app.update();
        assert_eq!(app.world().get::<UiTransform>(id).unwrap().scale, Vec2::splat(scale));
    }
}

#[test]
fn animated_transform() {
    let target = AnimationTargetId::from_name(&Name::new("parent"));
    let mut clip = AnimationClip::default();
    clip.add_curve_to_target(target, AnimatableCurve::new(
        animated_field!(Transform::translation),
        UnevenSampleAutoCurve::new([(0., Vec3::ZERO), (1., 4. * Vec3::X)]).unwrap(),
    ));
    clip.add_curve_to_target(target, AnimatableCurve::new(
        animated_field!(Transform::rotation),
        UnevenSampleAutoCurve::new([(0., Quat::IDENTITY), (1., Quat::from_rotation_z(FRAC_PI_2))]).unwrap(),
    ));
    let (mut app, parent) = play(Transform::default(), target, clip);
    let child = app.world_mut().spawn((Transform::from_xyz(1., 0., 0.), ChildOf(parent))).id();
    app.update();
    app.update();
    let offset = Vec3::new(0.5f32.sqrt(), 0.5f32.sqrt(), 0.);
    close(app.world().get::<GlobalTransform>(child).unwrap().translation(), Vec3::X * 2. + offset);
    close(app.world().get::<Transform>(child).unwrap().translation, Vec3::X);
}

fn sample(base: Transform, data: serde_json::Value, seconds: f64) -> Transform {
    bevy_motion::sample_since(base, &Motion::from_data(&data).unwrap(), seconds, seconds)
}

#[test]
fn eased_motion() {
    let path = json!({"path":{"points":[[0,0,0],[4,0,0],[4,8,0]],
        "seconds":2,"ease":"quad_in","playback":"ping_pong"}});
    let base = Transform::from_xyz(1., 2., 3.);
    for (t, x, y) in [(0.5, 2., 2.), (1., 5., 2.), (1.5, 5., 4.), (2., 5., 10.),
        (2.5, 5., 4.), (4., 1., 2.)] {
        close(sample(base, path.clone(), t).translation, Vec3::new(x, y, 3.));
    }
}

#[test]
fn easing_functions() {
    for (ease, expected) in [
        ("linear", 0.25), ("quad_in", 0.0625), ("quad_out", 0.4375),
        ("sine_in_out", 0.1464466), ("cubic_in_out", 0.0625),
        ("smoothstep", 0.15625), ("bounce_out", 0.47265625),
    ] {
        let data = json!({"path":{"points":[[0,0,0],[1,0,0]],"seconds":1,"ease":ease,"playback":"once"}});
        close(sample(Transform::IDENTITY, data.clone(), 0.25).translation, Vec3::X * expected);
        close(sample(Transform::IDENTITY, data, 3.).translation, Vec3::X);
    }
}

#[test]
fn rotation_3d() {
    // 3d_rotation: a local Y spin on a pre-tilted object is not a world Y turn.
    let base = Transform::from_rotation(Quat::from_rotation_z(FRAC_PI_2));
    let spin = json!({"spin":{"axis":[0,2,0],"degrees_per_second":90}});
    let rotated = sample(base, spin.clone(), 1.);
    close(rotated.rotation * Vec3::Z, Vec3::Y);
    close(rotated.rotation * Vec3::Y, -Vec3::X);
    close(sample(base, spin, 4.).rotation * Vec3::Z, Vec3::Z);
}

#[test]
fn scale() {
    let base = Transform::from_scale(Vec3::new(1., 2., 3.));
    let pulse = json!({"breathe":{"amplitude":0.5,"hz":1}});
    for (t, factor) in [(0., 1.), (0.25, 1.5), (0.75, 0.5), (1., 1.)] {
        close(sample(base, pulse.clone(), t).scale, base.scale * factor);
    }
}

#[test]
fn translation() {
    let base = Transform::from_xyz(-4., 2., 3.);
    let path = json!({"path":{"points":[[0,0,0],[10,0,0]],"seconds":2,"playback":"ping_pong"}});
    for (t, x) in [(0., -4.), (0.5, -1.5), (2., 6.), (2.5, 3.5), (4., -4.)] {
        close(sample(base, path.clone(), t).translation, Vec3::new(x, 2., 3.));
    }
}

#[test]
fn transform() {
    let base = Transform::from_xyz(3., 2., 0.).with_scale(Vec3::new(2., 1., 1.));
    let data = json!({"orbit":{"center":[1,2,0],"degrees_per_second":90},
        "spin":{"axis":[0,0,1],"degrees_per_second":-90}});
    let pose = sample(base, data, 1.);
    close(pose.translation, Vec3::new(1., 2., -2.));
    close(pose.transform_point(Vec3::X), Vec3::new(1., 0., -2.));
}

#[test]
fn cubic_splines() {
    // A two-span Hermite spline interpolates the edited knot with a continuous tangent.
    let build = |middle| CubicHermite::new(
        [Vec2::ZERO, middle, Vec2::X * 4.],
        [Vec2::Y, Vec2::X * 2., -Vec2::Y],
    ).to_curve().unwrap();
    let high = build(Vec2::new(2., 2.));
    let low = build(Vec2::new(2., -2.));
    for curve in [&high, &low] {
        assert_eq!(curve.position(0.), Vec2::ZERO);
        assert_eq!(curve.position(2.), Vec2::X * 4.);
        for t in [0.99999, 1.00001] {
            assert!(curve.velocity(t).abs_diff_eq(Vec2::X * 2., 0.001));
        }
    }
    assert_eq!(high.position(1.), Vec2::new(2., 2.));
    for t in [0.5, 1.5] {
        assert!((high.position(t).y - low.position(t).y - 2.).abs() < 1e-5);
    }
}

#[test]
fn image_url_routes_hosts_to_distinct_memory_assets() {
    // Exercise URL routing and real image decoding, not a live network request.
    let dir = Dir::default();
    dir.insert_asset(Path::new("example.org/art/icon.png"), include_bytes!("../../../assets/icon.png").to_vec());
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin::default())
        .register_asset_source("https", AssetSourceBuilder::new(move || {
            Box::new(MemoryAssetReader { root: dir.clone() })
        }))
        .add_plugins(AssetPlugin::default())
        .init_asset::<Image>()
        .register_asset_loader(ImageLoader::new(CompressedImageFormats::NONE));
    let server = app.world().resource::<AssetServer>().clone();
    let image = server.load::<Image>("https://example.org/art/icon.png");
    let missing = server.load::<Image>("https://other.org/art/icon.png");
    let start = Instant::now();
    loop {
        app.update();
        if server.is_loaded(&image) && server.load_state(&missing).is_failed() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}, {:?}",
            server.load_state(&image), server.load_state(&missing));
        std::thread::yield_now();
    }
    let decoded = app.world().resource::<Assets<Image>>().get(&image).unwrap();
    assert!(decoded.width() > 1 && decoded.height() > 1);
    assert_eq!(server.load::<Image>("https://example.org/art/icon.png"), image);
}

#[test]
fn replacing_a_schedule_preserves_the_label() {
    // Runtime replacement via Bevy's schedule API, not a compiler hot-reload test.
    #[derive(Component)]
    struct Counter(i32);
    #[derive(SystemSet, Debug, Hash, PartialEq, Eq, Clone)]
    struct Tick;
    fn increment(mut counter: Single<&mut Counter>) {
        counter.0 += 1;
    }
    fn double(mut counter: Single<&mut Counter>) {
        counter.0 *= 2;
    }
    let mut app = App::new();
    let id = app.world_mut().spawn(Counter(7)).id();
    app.add_systems(Update, increment.in_set(Tick));
    app.update();
    assert_eq!(app.world().get::<Counter>(id).unwrap().0, 8);
    assert_eq!(app.remove_systems_in_set(Update, Tick, ScheduleCleanupPolicy::RemoveSystemsOnly).unwrap(), 1);
    app.add_systems(Update, double.in_set(Tick));
    for expected in [16, 32] {
        app.update();
        assert_eq!(app.world().get::<Counter>(id).unwrap().0, expected);
    }
}
