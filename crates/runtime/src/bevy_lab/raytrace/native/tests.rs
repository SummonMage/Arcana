use super::*;
use bevy::render::renderer::RenderAdapterInfo;
use std::time::{Duration, Instant};

fn press(app: &mut App, key: KeyCode) {
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
    app.update();
    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
}

fn renderer(app: &App) -> &Renderer {
    app.world().non_send::<Option<Renderer>>().as_ref().expect("Solari unavailable or exited")
}

fn pixels<'a>(app: &'a App, canvas: &Handle<Image>) -> &'a [u8] {
    app.world().resource::<Assets<Image>>().get(canvas).unwrap().data.as_deref().unwrap()
}

fn read(app: &mut App, canvas: &Handle<Image>) -> Vec<u8> {
    let start = renderer(app).frames;
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        app.update();
        if renderer(app).frames >= start + 16 {
            // Require lit geometry, not the clear color or pending/black shader output.
            let image = pixels(app, canvas);
            if image.chunks_exact(4).filter(|p| p[0].abs_diff(p[2]) > 40).count() > 512 {
                return image.to_vec();
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no lit Solari readback after {} frames", renderer(app).frames - start);
}

#[test]
#[ignore = "requires a Vulkan GPU with Solari ray queries (e.g. Radeon)"]
fn solari_native_readback() {
    let mut host = offscreen(WgpuFeatures::empty());
    finish(&mut host);
    eprintln!("adapter: {}", host.world().resource::<RenderAdapterInfo>().name);
    for (id, key, presses) in [
        ("solari", KeyCode::KeyB, 1),
        ("solari_reflections", KeyCode::ArrowRight, 8),
    ] {
        let mut app = App::new();
        app.insert_resource(host.world().resource::<RenderDevice>().clone())
            .init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let root = app.world_mut().spawn_empty().id();
        assert!(spawn(id, root, &mut app.world_mut().commands()));
        app.world_mut().flush();
        let canvas = app.world_mut().query::<&ImageNode>().single(app.world()).unwrap().image.clone();
        press(&mut app, KeyCode::KeyT);
        let before = read(&mut app, &canvas);
        for _ in 0..presses {
            press(&mut app, key);
        }
        let native = renderer(&app);
        let world = native.app.world();
        if id == "solari" {
            assert_eq!(world.get::<SolariLighting>(native.camera).unwrap().max_bounces, 1);
        } else {
            let floor = world.resource::<Assets<StandardMaterial>>().get(&native.floor).unwrap();
            assert_eq!(floor.perceptual_roughness, 1.);
        }
        let after = read(&mut app, &canvas);
        let difference: u64 =
            before.iter().zip(&after).map(|(x, y)| u64::from(x.abs_diff(*y))).sum();
        eprintln!("{id}: readback difference {difference}");
        assert!(difference > u64::from(WIDTH * HEIGHT));

        let ball_x = |app: &App| {
            let native = renderer(app);
            native.app.world().get::<Transform>(native.ball).unwrap().translation.x
        };
        let mut time = Time::<()>::default();
        time.advance_by(Duration::from_millis(100));
        app.insert_resource(time);
        let x = ball_x(&app);
        press(&mut app, KeyCode::Space);
        assert_eq!(ball_x(&app), x);
        press(&mut app, KeyCode::Digit1);
        if id == "solari" {
            let native = renderer(&app);
            assert!(native.app.world().get::<DirectionalLight>(native.sun.unwrap()).is_some());
            press(&mut app, KeyCode::Digit2);
            let native = renderer(&app);
            let materials = native.app.world().resource::<Assets<StandardMaterial>>();
            assert_eq!(materials.get(&native.lamp).unwrap().emissive, LinearRgba::BLACK);
        } else {
            press(&mut app, KeyCode::Digit5);
            let native = renderer(&app);
            let materials = native.app.world().resource::<Assets<StandardMaterial>>();
            let floor = materials.get(&native.floor).unwrap();
            assert_eq!(floor.metallic, 0.);
            assert_eq!(floor.perceptual_roughness, 0.12);
        }
        assert_eq!(ball_x(&app), x);
        press(&mut app, KeyCode::Space);
        assert_ne!(ball_x(&app), x);
        press(&mut app, KeyCode::KeyT);
        assert!(app.world().non_send::<Option<Renderer>>().is_none());
        assert!(pixels(&app, &canvas) != after);
    }
}
