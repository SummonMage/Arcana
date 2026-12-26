//! Bounded CPU workloads from Bevy's `examples/stress_tests`, not throughput or GPU tests.
//! Each test specifies its population; deterministic inputs replace random draws. No window
//! is opened.

use std::{f32::consts::TAU, time::Duration};

use bevy::{
    asset::AssetPlugin,
    camera::{CameraPlugin, primitives::Aabb},
    diagnostic::FrameCount,
    gizmos::{GizmoAsset, GizmoPlugin},
    image::ImagePlugin,
    input::InputPlugin,
    mesh::MeshPlugin,
    picking::DefaultPickingPlugins,
    prelude::*,
    render::{camera::camera_system, texture::ManualTextureViews},
    sprite::SpritePlugin,
    text::TextPlugin,
    time::TimeUpdateStrategy,
    window::{PrimaryWindow, WindowPlugin, WindowResolution},
};

const STEP: Duration = Duration::from_millis(100);

fn app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, AssetPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(STEP));
    app
}

fn sprite_scene() -> App {
    let mut app = app();
    app.add_plugins((
        WindowPlugin::default(),
        InputPlugin,
        DefaultPickingPlugins,
        ImagePlugin::default(),
        MeshPlugin,
        CameraPlugin,
        TextPlugin,
        SpritePlugin,
    ))
    .init_resource::<ManualTextureViews>()
    .add_systems(PostUpdate, camera_system.in_set(bevy::camera::CameraUpdateSystems));
    let mut window = app.world_mut().query_filtered::<&mut Window, With<PrimaryWindow>>();
    window.single_mut(app.world_mut()).unwrap().resolution = WindowResolution::new(640, 480);
    app
}

fn get<T: Component>(app: &App, id: Entity) -> &T {
    app.world().get::<T>(id).unwrap()
}

#[derive(Component)]
struct Velocity(Vec3);

#[test]
fn bevymark() {
    // 256 birds, two 60 Hz integration steps. All cross the floor, half also hit the side.
    fn step(mut birds: Query<(&mut Transform, &mut Velocity), With<Sprite>>) {
        let half = 256.0 * 0.15 * 0.5;
        for (mut t, mut v) in &mut birds {
            t.translation += v.0 / 60.;
            v.0.y -= 980. / 60.;
            if t.translation.x.abs() + half > 320. && t.translation.x * v.0.x > 0. {
                v.0.x = -v.0.x;
            }
            if t.translation.y - half < -240. && v.0.y < 0. {
                v.0.y = -v.0.y;
            } else if t.translation.y + half > 240. && v.0.y > 0. {
                v.0.y = 0.;
            }
        }
    }
    let mut app = app();
    app.add_systems(Update, step);
    let birds: Vec<_> = (0..256)
        .map(|i| {
            let x = if i % 2 == 0 { 300. } else { 0. };
            app.world_mut()
                .spawn((
                    Sprite::default(),
                    Transform::from_xyz(x, -220., i as f32),
                    Velocity(Vec3::new(120., -120., 0.)),
                ))
                .id()
        })
        .collect();
    app.update();
    app.update();
    for (i, id) in birds.into_iter().enumerate() {
        let p = get::<GlobalTransform>(&app, id).translation();
        assert_eq!(p.x, if i % 2 == 0 { 300. } else { 4. });
        assert!((p.y - (-220. + 980. / 3600.)).abs() < 0.001);
        assert!((get::<Velocity>(&app, id).0.y - 120.).abs() < 0.001);
        assert_eq!(p.z, i as f32);
    }
}

#[test]
fn bevymark_3d() {
    // 128 shared-mesh cubes. The floor reflects, but the ceiling stops upward motion.
    fn step(mut cubes: Query<(&mut Transform, &mut Velocity), With<Mesh3d>>) {
        for (mut t, mut v) in &mut cubes {
            t.translation += v.0 * 0.2;
            v.0.y -= 9.8 * 0.2;
            if t.translation.x.abs() > 24.5 && t.translation.x * v.0.x > 0. {
                v.0.x = -v.0.x;
            }
            if t.translation.z.abs() > 24.5 && t.translation.z * v.0.z > 0. {
                v.0.z = -v.0.z;
            }
            if t.translation.y < -24.5 && v.0.y < 0. {
                v.0.y = -v.0.y;
            } else if t.translation.y > 24.5 && v.0.y > 0. {
                v.0.y = 0.;
            }
        }
    }
    let mut app = app();
    app.add_plugins(MeshPlugin).add_systems(Update, step);
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Cuboid::default());
    let cubes: Vec<_> = (0..128)
        .map(|i| {
            let y = if i % 2 == 0 { 1. } else { -1. };
            app.world_mut()
                .spawn((
                    Mesh3d(mesh.clone()),
                    Transform::from_xyz(-24., 24. * y, i as f32 / 4. - 16.),
                    Velocity(Vec3::new(-5., 5. * y, 2.)),
                ))
                .id()
        })
        .collect();
    app.update();
    app.update();
    for (i, id) in cubes.into_iter().enumerate() {
        let p = get::<GlobalTransform>(&app, id).translation();
        let y = if i % 2 == 0 { 25. } else { -23.608 };
        assert!(p.abs_diff_eq(Vec3::new(-24., y, i as f32 / 4. - 15.2), 0.001));
        assert_eq!(get::<Velocity>(&app, id).0.x, 5.);
    }
}

#[test]
fn transform_hierarchy() {
    // Eight independent chains, depth 32. Animate alternating roots, then move a
    // whole branch between a moving and a stationary chain.
    #[derive(Component)]
    struct Mover;
    let mut app = app();
    app.add_systems(Update, |mut movers: Query<&mut Transform, With<Mover>>| {
        for mut t in &mut movers {
            t.rotate_z(std::f32::consts::FRAC_PI_2);
        }
    });
    let mut chains = Vec::new();
    for i in 0..8 {
        let mut root = app.world_mut().spawn(Transform::from_xyz(i as f32, 0., 0.));
        if i % 2 == 0 {
            root.insert(Mover);
        }
        let mut chain = vec![root.id()];
        for depth in 0..32 {
            chain.push(
                app.world_mut()
                    .spawn((Transform::from_xyz(1., 0., 0.), ChildOf(chain[depth])))
                    .id(),
            );
        }
        chains.push(chain);
    }
    app.update();
    for (i, chain) in chains.iter().enumerate() {
        let direction = if i % 2 == 0 { Vec3::Y } else { Vec3::X };
        for (depth, &id) in chain.iter().enumerate() {
            let p = Vec3::X * i as f32 + direction * depth as f32;
            assert!(get::<GlobalTransform>(&app, id).translation().abs_diff_eq(p, 0.001));
        }
    }
    app.world_mut().entity_mut(chains[0][16]).insert(ChildOf(chains[1][0]));
    app.update();
    for (id, x) in [(chains[0][15], -15.), (chains[0][32], 18.), (chains[1][32], 33.)] {
        assert!(get::<GlobalTransform>(&app, id).translation().abs_diff_eq(Vec3::X * x, 0.001));
    }
}

#[test]
fn many_sprites() {
    // 32x16 grid, 16-pixel tiles. Pan the orthographic camera between updates.
    let mut app = sprite_scene();
    let camera = app.world_mut().spawn(Camera2d).id();
    let mut sprites = Vec::new();
    for y in -8..8 {
        for x in -16..16 {
            let p = Vec3::new(x as f32 * 32., y as f32 * 32., -(y as f32) / 100.);
            let id = app
                .world_mut()
                .spawn((Sprite::from_color(Color::WHITE, Vec2::splat(16.)), Transform::from_translation(p)))
                .id();
            sprites.push((id, p));
        }
    }
    for center in [0., 160.] {
        app.world_mut().get_mut::<Transform>(camera).unwrap().translation.x = center;
        app.update();
        for &(id, p) in &sprites {
            let visible = (p.x - center).abs() < 328. && p.y.abs() < 248.;
            assert_eq!(get::<ViewVisibility>(&app, id).get(), visible, "{center}: {p}");
            assert_eq!(get::<Aabb>(&app, id).half_extents.x, 8.);
        }
    }
}

#[test]
fn many_animated_sprites() {
    // 128 movers staggered across eight atlas frames; one 100 ms timer period.
    #[derive(Component)]
    struct AnimationTimer(Timer);
    fn animate(
        time: Res<Time>,
        frame: Res<FrameCount>,
        layouts: Res<Assets<TextureAtlasLayout>>,
        mut sprites: Query<(&mut Sprite, &mut Transform, &mut AnimationTimer)>,
    ) {
        let offset = if frame.0 % 2 == 0 { 0.5 } else { -0.5 };
        for (mut sprite, mut t, mut timer) in &mut sprites {
            if timer.0.tick(time.delta()).just_finished() {
                let atlas = sprite.texture_atlas.as_mut().unwrap();
                atlas.index = (atlas.index + 1) % layouts.get(&atlas.layout).unwrap().textures.len();
            }
            t.translation.y += offset;
            t.translation.z = 0.5 - t.translation.y / 100_000.;
        }
    }
    let mut app = sprite_scene();
    app.add_systems(Update, animate);
    let layout = app
        .world_mut()
        .resource_mut::<Assets<TextureAtlasLayout>>()
        .add(TextureAtlasLayout::from_grid(UVec2::splat(16), 8, 1, None, None));
    let ids: Vec<_> = (0..128)
        .map(|i| {
            app.world_mut()
                .spawn((
                    Sprite::from_atlas_image(default(), TextureAtlas { layout: layout.clone(), index: i % 8 }),
                    Transform::from_xyz(0., i as f32, 0.),
                    AnimationTimer(Timer::new(STEP, TimerMode::Repeating)),
                ))
                .id()
        })
        .collect();
    app.update();
    for (i, &id) in ids.iter().enumerate() {
        let atlas = get::<Sprite>(&app, id).texture_atlas.as_ref().unwrap();
        assert_eq!(atlas.index, i % 8);
        assert_eq!(get::<Transform>(&app, id).translation.y, i as f32 + 0.5);
    }
    app.update();
    for (i, id) in ids.into_iter().enumerate() {
        let atlas = get::<Sprite>(&app, id).texture_atlas.as_ref().unwrap();
        assert_eq!(atlas.index, (i + 1) % 8);
        let p = get::<GlobalTransform>(&app, id).translation();
        assert_eq!(p.y, i as f32);
        assert_eq!(p.z, 0.5 - p.y / 100_000.);
    }
}

#[test]
fn many_gizmos() {
    // Four independent producers of 128 gradient lines each. Check the merged
    // immediate-mode asset on two frames, including replacement rather than accumulation.
    fn draw(time: Res<Time>, mut gizmos: Gizmos) {
        for i in 0..128 {
            let (x, y) = (i as f32 / 128. * TAU).sin_cos();
            let v = Vec3::new(x, y, time.elapsed_secs().sin());
            gizmos.line_gradient(v, -v, LinearRgba::rgb(x, v.z, 0.5), LinearRgba::rgb(-v.z, -y, 0.5));
        }
    }
    let mut app = app();
    app.add_plugins((MeshPlugin, GizmoPlugin)).add_systems(Update, (draw, draw, draw, draw));
    for t in [0.0_f32, 0.1] {
        app.update();
        let assets = app.world().resource::<Assets<GizmoAsset>>();
        let buffer = assets.iter().next().unwrap().1.buffer();
        assert_eq!(buffer.list_positions.len(), 4 * 128 * 2);
        assert_eq!(buffer.list_colors.len(), buffer.list_positions.len());
        for (i, pair) in buffer.list_positions.chunks_exact(2).enumerate() {
            let (x, y) = ((i % 128) as f32 * TAU / 128.).sin_cos();
            assert!(pair[0].abs_diff_eq(Vec3::new(x, y, t.sin()), 0.0001));
            assert_eq!(pair[1], -pair[0]);
            assert_eq!(buffer.list_colors[i * 2].green, pair[0].z);
            assert_eq!(buffer.list_colors[i * 2 + 1].green, -pair[0].y);
        }
    }
}
