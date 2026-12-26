mod camera_orbit;
mod projection_zoom;
mod scenes;

use bevy::{
    input::mouse::{
        AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollPixelsPerLine, MouseScrollUnit,
    },
    prelude::*,
};
use std::time::Duration;

fn headless() -> App {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Time>()
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<AccumulatedMouseMotion>()
        .init_resource::<AccumulatedMouseScroll>()
        .init_resource::<MouseScrollPixelsPerLine>();
    app
}

fn player(name: &str) -> App {
    let mut app = headless();
    let ops = scenes::starter(name).expect("missing Studio starter");
    let entities: Vec<_> = ops
        .as_array()
        .unwrap()
        .iter()
        .map(|op| {
            assert_eq!(op["op"], "createEntity");
            serde_json::json!({"id":op["id"], "components":op["components"]})
        })
        .collect();
    let scene = serde_json::from_value(serde_json::json!({
        "name":name, "entities":entities
    }))
    .unwrap();
    let stats = arcana_runtime::scene::spawn_scene(app.world_mut(), &scene);
    assert_eq!(stats.entities_spawned, entities.len());
    assert_eq!(stats.skipped_components, 0, "{name}: {:?}", stats.skipped_kinds);
    app.insert_resource(arcana_project::LoadedProject { scene, ..default() });
    app.world_mut().spawn(Camera3d::default());
    arcana_runtime::bevy_camera::install_player(&mut app);
    app
}

#[derive(Default, Debug)]
struct Input {
    motion: Vec2,
    buttons: &'static [MouseButton],
    space: bool,
    lines: f32,
    pixels: f32,
}

fn step(app: &mut App, input: &Input) -> (Transform, Projection) {
    let world = app.world_mut();
    world.resource_mut::<Time>().advance_by(Duration::from_millis(40));
    world.resource_mut::<AccumulatedMouseMotion>().delta = input.motion;
    let mut buttons = world.resource_mut::<ButtonInput<MouseButton>>();
    buttons.reset_all();
    for &button in input.buttons {
        buttons.press(button);
    }
    let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
    keys.clear();
    if input.space {
        keys.press(KeyCode::Space);
    } else {
        keys.release(KeyCode::Space);
    }
    let mut scroll = world.resource_mut::<AccumulatedMouseScroll>();
    (scroll.unit, scroll.delta.y) = if input.pixels != 0.0 {
        (MouseScrollUnit::Pixel, input.pixels)
    } else {
        (MouseScrollUnit::Line, input.lines)
    };
    app.update();
    let world = app.world_mut();
    let (pose, projection) = world
        .query_filtered::<(&Transform, &Projection), With<Camera3d>>()
        .single(world)
        .unwrap();
    (*pose, projection.clone())
}

fn compare(name: &str, install: fn(&mut App), frames: &[Input]) {
    let mut native = headless();
    install(&mut native);
    let mut arcana = player(name);
    for (n, input) in frames.iter().enumerate() {
        let (expected, mut upstream) = step(&mut native, input);
        let (actual, mut player) = step(&mut arcana, input);
        let label = format!("{name} frame {n} {input:?}");
        assert!(
            expected.to_matrix().abs_diff_eq(actual.to_matrix(), 1e-5),
            "{label}: expected {expected:?}, got {actual:?}"
        );
        assert_eq!(
            std::mem::discriminant(&upstream),
            std::mem::discriminant(&player),
            "{label}: expected {upstream:?}, got {player:?}"
        );
        // Exercise scaling mode and aspect ratio as well as FOV, scale and clip planes.
        for size in [Vec2::new(1280., 720.), Vec2::new(480., 640.)] {
            upstream.update(size.x, size.y);
            player.update(size.x, size.y);
            assert!(
                upstream.get_clip_from_view().abs_diff_eq(player.get_clip_from_view(), 1e-5),
                "{label} {size}: expected {upstream:?}, got {player:?}"
            );
        }
    }
    println!("{name}: {} frames matched upstream camera transforms and projections", frames.len());
}

fn check_alignment() {
    use arcana_runtime::bevy_controls::{update, BevyControls};
    let mut app = player("align");
    app.add_plugins(TransformPlugin).add_systems(Update, update);
    let forward = Vec3::new(-0.2588389, 0.30497244, 0.916512).normalize();
    let right = Vec3::new(-0.6787573, -0.46761543, -0.566237)
        .reject_from_normalized(forward)
        .normalize();
    for step in 0..3 {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.clear();
        match step {
            0 => keys.press(KeyCode::KeyT),
            2 => keys.release(KeyCode::KeyT),
            _ => (),
        }
        app.update();
        let world = app.world_mut();
        let (ship, children) = world
            .query_filtered::<(Entity, &Children), With<BevyControls>>()
            .single(world)
            .unwrap();
        assert_eq!(children.len(), 2);
        for entity in std::iter::once(ship).chain(children.iter()) {
            let pose = world.get::<GlobalTransform>(entity).unwrap().affine();
            let z = pose.transform_vector3(Vec3::NEG_Z).normalize();
            let x = pose.transform_vector3(Vec3::X).normalize();
            assert!(z.abs_diff_eq(if step == 2 { Vec3::NEG_Z } else { forward }, 1e-5));
            assert!(x.abs_diff_eq(if step == 2 { Vec3::X } else { right }, 1e-5));
        }
    }
    println!("align: press, hold and release matched both axes on hull, wings and cockpit");
}

fn main() {
    check_alignment();
    use MouseButton::{Left, Right};
    let orbit = [
        default(),
        Input { motion: Vec2::new(40., -25.), ..default() },
        Input { buttons: &[Left], ..default() },
        Input { buttons: &[Left, Right], ..default() },
        Input { motion: Vec2::new(-12., 8.), buttons: &[Right], ..default() },
        Input { motion: Vec2::new(0., 1400.), ..default() },
        Input { motion: Vec2::new(0., -1400.), ..default() },
        default(),
    ];
    compare("camera_orbit", camera_orbit::install, &orbit);
    // Upstream's two Update systems have no explicit ordering: toggle on
    // separate frames from wheel events and exercise held Space as well.
    let zoom = [
        default(),
        Input { lines: 2., ..default() },
        Input { pixels: -48., ..default() },
        Input { lines: -200., ..default() },
        Input { lines: 200., ..default() },
        Input { space: true, ..default() },
        Input { space: true, lines: -4., ..default() },
        Input { pixels: 32., ..default() },
        Input { lines: -200., ..default() },
        Input { lines: 200., ..default() },
        Input { space: true, ..default() },
        default(),
    ];
    compare("projection_zoom", projection_zoom::install, &zoom);
}
