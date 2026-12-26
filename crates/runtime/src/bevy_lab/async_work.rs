//! The scene owns every pending task, receiver and rendered result. Virtual time
//! controls job submission and stream consumption, not the workers' clocks.
use crate::bevy_controls::ControlsBlocked;
use async_channel::{bounded, Receiver, Sender};
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    prelude::*,
    render::render_resource::TextureFormat,
    tasks::{futures::check_ready, AsyncComputeTaskPool, Task},
    ui::FocusPolicy,
};
use std::thread::{self, JoinHandle};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (setup_grid, control, fill_grid, read_stream).chain(),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    match id {
        "async_compute" | "async_channel_pattern" => {
            commands.entity(root).insert((
                Playback::new(0.16),
                Grid::new(id == "async_channel_pattern"),
            ));
        }
        "external_source_external_thread" => {
            commands.entity(root).insert((
                Playback::new(0.5),
                Stream::new(),
                BackgroundColor(Color::srgb(0.04, 0.09, 0.16)),
            ));
            for i in 0..8 {
                number(commands, root, sample(i), (7 - i) as f32 * 0.5);
            }
        }
        _ => return false,
    }
    true
}

#[derive(Component)]
struct Playback {
    paused: bool,
    timer: Timer,
}

impl Playback {
    fn new(seconds: f32) -> Self {
        Self {
            paused: false,
            timer: Timer::from_seconds(seconds, TimerMode::Repeating),
        }
    }
}

#[derive(Component)]
struct Output;

fn control(
    mut commands: Commands,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    mut runs: Query<(
        Entity,
        &mut Playback,
        Option<&mut Grid>,
        Option<&mut Stream>,
    )>,
    outputs: Query<(Entity, &ChildOf), With<Output>>,
) {
    let Some(keys) = keys.filter(|_| !blocked.is_some_and(|b| b.0)) else {
        return;
    };
    for (root, mut playback, grid, stream) in &mut runs {
        if keys.just_pressed(KeyCode::KeyR) {
            for (entity, parent) in &outputs {
                if parent.parent() == root {
                    commands.entity(entity).despawn();
                }
            }
            playback.timer.reset();
            playback.paused = false;
            if let Some(mut grid) = grid {
                *grid = Grid::new(matches!(grid.jobs, Jobs::Channel(..)));
            }
            if let Some(mut stream) = stream {
                *stream = Stream::new();
            }
        } else if keys.just_pressed(KeyCode::Space) {
            playback.paused = !playback.paused;
        }
    }
}

// Submit a small group per tick instead of sleeping on the shared worker pool.
// Each position has exactly one producer; even a stalled consumer has a fixed cap.
const BATCH: usize = 6;
const PREVIEW: usize = 24;
const VOLUME: usize = 6 * 6 * 6;
const PLANE: usize = 12 * 12;

enum Jobs {
    Poll(Vec<Task<Vec3>>),
    Channel(Sender<Vec3>, Receiver<Vec3>),
}

#[derive(Component)]
#[require(Transform, Visibility)]
struct Grid {
    jobs: Jobs,
    next: usize,
}

impl Grid {
    fn new(channel: bool) -> Self {
        let jobs = if channel {
            let (tx, rx) = bounded(PLANE);
            Jobs::Channel(tx, rx)
        } else {
            Jobs::Poll(Vec::new())
        };
        Self { jobs, next: 0 }
    }

    fn submit(&mut self) {
        let flat = matches!(self.jobs, Jobs::Channel(..));
        let end = (self.next + BATCH).min(if flat { PLANE } else { VOLUME });
        for i in self.next..end {
            let pool = AsyncComputeTaskPool::get();
            match &mut self.jobs {
                Jobs::Poll(tasks) => tasks.push(pool.spawn(async move { position(i, false) })),
                Jobs::Channel(tx, _) => {
                    let tx = tx.clone();
                    pool.spawn(async move {
                        let _ = tx.try_send(position(i, true));
                    })
                    .detach();
                }
            }
        }
        self.next = end;
    }
}

fn position(i: usize, flat: bool) -> Vec3 {
    // Coprime stride visits every cell once, in a scattered order.
    if flat {
        let cell = i * 53 % PLANE;
        Vec3::new((cell % 12) as f32 - 5.5, 0., (cell / 12) as f32 - 5.5)
    } else {
        let cell = i * 53 % VOLUME;
        Vec3::new((cell % 6) as f32, (cell / 6 % 6) as f32, (cell / 36) as f32) - Vec3::splat(2.5)
    }
}

fn layer() -> RenderLayers {
    RenderLayers::none().with(64)
}

#[derive(Component)]
struct Cubes {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    camera: Entity,
}

impl Cubes {
    fn place(&self, commands: &mut Commands, root: Entity, point: Vec3) {
        commands.spawn((
            ChildOf(root),
            Output,
            layer(),
            Mesh3d(self.mesh.clone()),
            MeshMaterial3d(self.material.clone()),
            Transform::from_translation(point),
        ));
    }
}

fn setup_grid(
    mut commands: Commands,
    mut grids: Query<(Entity, &mut Grid), Added<Grid>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let (Some(mut images), Some(mut meshes), Some(mut materials)) = (images, meshes, materials)
    else {
        return;
    };
    for (root, mut grid) in &mut grids {
        let flat = matches!(grid.jobs, Jobs::Channel(..));
        let image = images.add(Image::new_target_texture(
            1280,
            720,
            TextureFormat::Rgba8Unorm,
            Some(TextureFormat::Rgba8UnormSrgb),
        ));
        commands.spawn((
            ChildOf(root),
            ImageNode::new(image.clone()),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
        let eye = if flat {
            Vec3::new(9., 14., 11.)
        } else {
            Vec3::new(8., 6., 11.)
        };
        let camera = commands
            .spawn((
                ChildOf(root),
                layer(),
                Camera3d::default(),
                Camera {
                    order: -15,
                    clear_color: ClearColorConfig::Custom(Color::srgb(0.04, 0.09, 0.16)),
                    ..default()
                },
                Msaa::Off,
                RenderTarget::Image(image.into()),
                Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y),
            ))
            .id();
        commands.spawn((
            ChildOf(root),
            layer(),
            DirectionalLight::default(),
            Transform::from_xyz(1., 3., 2.).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        let cubes = Cubes {
            mesh: meshes.add(Cuboid::from_length(if flat { 0.72 } else { 0.42 })),
            material: materials.add(StandardMaterial::from(if flat {
                Color::srgb(0.1, 0.85, 0.8)
            } else {
                Color::srgb(1., 0.28, 0.32)
            })),
            camera,
        };
        // Frozen previews have no frames in which to collect worker results.
        for i in 0..PREVIEW {
            cubes.place(&mut commands, root, position(i, flat));
        }
        grid.next = PREVIEW;
        commands.entity(root).insert(cubes);
    }
}

fn fill_grid(
    mut commands: Commands,
    time: Option<Res<Time>>,
    mut grids: Query<(Entity, &mut Playback, &mut Grid, &Cubes)>,
    mut cameras: Query<&mut Transform, With<Camera3d>>,
) {
    let Some(time) = time.filter(|t| !t.delta().is_zero()) else {
        return;
    };
    for (root, mut playback, mut grid, cubes) in &mut grids {
        if playback.paused {
            continue;
        }
        if let Ok(mut camera) = cameras.get_mut(cubes.camera) {
            camera.rotate_around(Vec3::ZERO, Quat::from_rotation_y(time.delta_secs() * 0.23));
        }
        if playback.timer.tick(time.delta()).just_finished() {
            grid.submit();
        }
        match &mut grid.jobs {
            Jobs::Poll(tasks) => tasks.retain_mut(|task| match check_ready(task) {
                Some(point) => {
                    cubes.place(&mut commands, root, point);
                    false
                }
                None => true,
            }),
            Jobs::Channel(_, rx) => {
                while let Ok(point) = rx.try_recv() {
                    cubes.place(&mut commands, root, point);
                }
            }
        }
    }
}

#[derive(Component)]
struct Stream {
    rx: Receiver<u32>,
    worker: Option<JoinHandle<()>>,
}

impl Stream {
    fn new() -> Self {
        let (tx, rx) = bounded(1);
        let worker = thread::spawn(move || {
            for i in 8_u32.. {
                if tx.send_blocking(sample(i)).is_err() {
                    break;
                }
            }
        });
        Self {
            rx,
            worker: Some(worker),
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // Wake a producer blocked on its one-slot channel before joining it.
        self.rx.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn sample(i: u32) -> u32 {
    (i.wrapping_mul(2_654_435_761).rotate_left(7) ^ 0x1c31) % 2000
}

#[derive(Component)]
struct Falling(f32);

fn number(commands: &mut Commands, root: Entity, value: u32, age: f32) {
    commands.spawn((
        ChildOf(root),
        Output,
        Falling(age),
        Node {
            position_type: PositionType::Absolute,
            left: percent(12. + (value % 7) as f32 * 11.),
            top: percent(16. + age * 17.),
            padding: UiRect::axes(px(14), px(5)),
            ..default()
        },
        Text::new(value.to_string()),
        TextFont::from_font_size(24.),
        BackgroundColor(Color::srgb(0.07, 0.25 + value as f32 / 6000., 0.53)),
        Pickable::IGNORE,
        FocusPolicy::Pass,
    ));
}

fn read_stream(
    mut commands: Commands,
    time: Option<Res<Time>>,
    mut streams: Query<(Entity, &mut Playback, &Stream)>,
    mut numbers: Query<(Entity, &ChildOf, &mut Falling, &mut Node)>,
) {
    let Some(time) = time.filter(|t| !t.delta().is_zero()) else {
        return;
    };
    for (root, mut playback, stream) in &mut streams {
        if playback.paused {
            continue;
        }
        for (entity, parent, mut age, mut node) in &mut numbers {
            if parent.parent() != root {
                continue;
            }
            age.0 += time.delta_secs();
            if age.0 >= 5. {
                commands.entity(entity).despawn();
            } else {
                node.top = percent(16. + age.0 * 17.);
            }
        }
        if playback.timer.tick(time.delta()).just_finished() {
            if let Ok(value) = stream.rx.try_recv() {
                number(&mut commands, root, value, 0.);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn scene(id: &str) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ButtonInput<KeyCode>>();
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn(Node::default()).id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        app.update();
        (app, root)
    }

    fn count(app: &mut App) -> usize {
        let world = app.world_mut();
        world.query::<&Output>().iter(world).count()
    }

    fn tick(app: &mut App, millis: u64) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(millis));
        app.update();
    }

    #[test]
    fn frozen_previews_then_worker_results_fill_each_grid_once() {
        AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        for (id, total) in [("async_compute", VOLUME), ("async_channel_pattern", PLANE)] {
            let (mut app, root) = scene(id);
            tick(&mut app, 0);
            assert_eq!(count(&mut app), PREVIEW);
            assert_eq!(app.world().get::<Grid>(root).unwrap().next, PREVIEW);
            tick(&mut app, 160);
            assert_eq!(app.world().get::<Grid>(root).unwrap().next, PREVIEW + BATCH);
            let deadline = Instant::now() + Duration::from_secs(5);
            while count(&mut app) < total {
                assert!(Instant::now() < deadline, "{id} did not finish");
                tick(&mut app, 160);
                thread::yield_now();
            }
            tick(&mut app, 160);
            assert_eq!(count(&mut app), total);
            let world = app.world_mut();
            let points = world
                .query_filtered::<&Transform, With<Output>>()
                .iter(world)
                .map(|t| (2. * t.translation).as_ivec3())
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(points.len(), total);
            world.despawn(root);
            assert_eq!(count(&mut app), 0);
        }
    }

    #[test]
    fn stream_is_bounded_and_stops_on_restart_and_despawn() {
        let (mut app, root) = scene("external_source_external_thread");
        let rx = app.world().get::<Stream>(root).unwrap().rx.clone();
        let deadline = Instant::now() + Duration::from_secs(5);
        while rx.is_empty() {
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        tick(&mut app, 0);
        assert_eq!(count(&mut app), 8);
        for (key, blocked) in [
            (KeyCode::Space, true),
            (KeyCode::Space, false),
            (KeyCode::KeyR, true),
            (KeyCode::KeyR, false),
        ] {
            app.insert_resource(ControlsBlocked(blocked));
            let mut keys = ButtonInput::default();
            keys.press(key);
            app.insert_resource(keys);
            tick(&mut app, 500);
            if key == KeyCode::KeyR && !blocked {
                assert!(rx.is_closed());
                assert!(count(&mut app) <= 1);
            } else {
                assert!(!rx.is_closed());
                assert_eq!(count(&mut app), 9);
            }
        }
        app.insert_resource(ButtonInput::<KeyCode>::default());
        for _ in 0..40 {
            tick(&mut app, 500);
            assert!(count(&mut app) <= 10);
        }
        let rx = app.world().get::<Stream>(root).unwrap().rx.clone();
        app.world_mut().despawn(root);
        assert!(rx.is_closed());
        assert_eq!(count(&mut app), 0);
    }
}
