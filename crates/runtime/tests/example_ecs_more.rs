//! Headless ECS examples using deterministic input and Arcana's manual clock.

use arcana_runtime::HeadlessPlugin;
use bevy::{
    camera::{CameraProjection, NormalizedRenderTarget, RenderTargetInfo},
    ecs::{batching::BatchingStrategy, entity_disabling::Disabled},
    picking::{
        backend::HitData,
        pointer::{Location, PointerId},
    },
    prelude::*,
    state::app::StatesPlugin,
};
use std::{f32::consts::PI, time::Duration};

fn headless() -> App {
    let mut app = App::new();
    app.add_plugins(HeadlessPlugin {
        timestep: Duration::from_millis(100),
        ..default()
    });
    app
}

fn click(entity: Entity, camera: Entity) -> PointerClick {
    PointerClick {
        entity,
        pointer: Pointer::new(
            PointerId::Mouse,
            Location {
                target: NormalizedRenderTarget::None {
                    width: 800,
                    height: 600,
                },
                position: Vec2::new(400., 300.),
            },
        ),
        button: PointerButton::Primary,
        hit: HitData::new(camera, 0., None, None),
        count: 1,
        duration: Duration::from_millis(50),
    }
}

#[test]
fn delayed_commands() {
    let mut app = headless();
    let mut camera = Camera::default();
    camera.computed.target_info = Some(RenderTargetInfo {
        physical_size: UVec2::new(800, 600),
        scale_factor: 1.,
    });
    let mut projection = OrthographicProjection::default_2d();
    projection.update(800., 600.);
    camera.computed.clip_from_view = projection.get_clip_from_view();
    let camera = app.world_mut().spawn((camera, Camera2d)).id();
    app.add_observer(
        |click: On<PointerClick>,
         mut commands: Commands,
         camera: Single<(&Camera, &GlobalTransform)>,
         squares: Query<(Entity, &Transform), With<Sprite>>| {
            let origin = camera
                .0
                .viewport_to_world_2d(camera.1, click.pointer.position)
                .unwrap();
            let mut delayed = commands.delayed();
            for (id, square) in &squares {
                let delay = origin.distance(square.translation.truncate()) / 1000.;
                for (at, color) in [(delay, Color::WHITE), (delay + 0.1, Color::BLACK)] {
                    delayed
                        .secs(at)
                        .entity(id)
                        .insert(Sprite::from_color(color, Vec2::splat(45.)));
                }
            }
        },
    );
    // Click 10 pixels off the first cell's center, avoiding frame-boundary deadlines.
    let squares = [(10., 0.), (110., 0.), (210., 0.), (10., 200.)].map(|(x, y)| {
        app.world_mut()
            .spawn((
                Sprite::from_color(Color::BLACK, Vec2::splat(45.)),
                Transform::from_xyz(x, y, 0.),
            ))
            .id()
    });
    app.world_mut().trigger(click(squares[0], camera));
    app.world_mut().flush();
    let (b, w) = (Color::BLACK, Color::WHITE);
    for expected in [[w, b, b, b], [b, w, b, b], [b, b, w, w], [b, b, b, b]] {
        app.update();
        let colors = squares.map(|id| app.world().get::<Sprite>(id).unwrap().color);
        println!("ripple: {colors:?}");
        assert_eq!(colors, expected);
    }
}

#[test]
fn removal_detection() {
    #[derive(Component)]
    struct Marker;

    let mut app = headless();
    app.add_observer(
        |remove: On<Remove<Marker>>, mut sprites: Query<&mut Sprite>| {
            sprites.get_mut(remove.entity).unwrap().color = Color::srgb(0.5, 1., 1.);
        },
    )
    .add_systems(
        Update,
        |time: Res<Time>, mut commands: Commands, marked: Query<Entity, With<Marker>>| {
            if time.elapsed_secs() > 2. {
                for id in &marked {
                    commands.entity(id).remove::<Marker>();
                }
            }
        },
    );
    let red = Color::srgb(1., 0., 0.);
    let target = app
        .world_mut()
        .spawn((Sprite::from_color(red, Vec2::splat(32.)), Marker))
        .id();
    let other = app.world_mut().spawn(Sprite::default()).id();
    for _ in 0..20 {
        app.update();
    }
    assert!(app.world().get::<Marker>(target).is_some());
    assert_eq!(app.world().get::<Sprite>(target).unwrap().color, red);
    app.update();
    assert!(app.world().get::<Marker>(target).is_none());
    let tint = app.world().get::<Sprite>(target).unwrap().color;
    println!("after marker removal: {tint:?}");
    assert_eq!(tint, Color::srgb(0.5, 1., 1.));
    assert_eq!(
        app.world().get::<Sprite>(other).unwrap().color,
        Color::WHITE
    );
}

#[test]
fn entity_disabling() {
    #[derive(Resource, Default, Debug)]
    struct Names {
        enabled: Vec<String>,
        disabled: Vec<String>,
    }

    let mut app = headless();
    app.init_resource::<Names>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_observer(
            |click: On<PointerClick>, mut commands: Commands, shapes: Query<(), With<Mesh2d>>| {
                if shapes.contains(click.entity) {
                    commands.entity(click.entity).insert(Disabled);
                }
            },
        )
        .add_systems(
            Update,
            (
                |keys: Res<ButtonInput<KeyCode>>,
                 disabled: Query<Entity, With<Disabled>>,
                 mut commands: Commands| {
                    if keys.just_pressed(KeyCode::Space) {
                        for id in &disabled {
                            commands.entity(id).remove::<Disabled>();
                        }
                    }
                },
                |enabled: Query<&Name>,
                 disabled: Query<&Name, With<Disabled>>,
                 mut names: ResMut<Names>| {
                    names.enabled = enabled.iter().map(ToString::to_string).collect();
                    names.enabled.sort();
                    names.disabled = disabled.iter().map(ToString::to_string).collect();
                },
            )
                .chain(),
        );
    let circle = app
        .world_mut()
        .spawn((Name::new("Circle"), Mesh2d::default()))
        .id();
    app.world_mut()
        .spawn((Name::new("Triangle"), Mesh2d::default()));
    let camera = app.world_mut().spawn(Camera2d).id();
    app.world_mut().trigger(click(camera, camera));
    app.world_mut().trigger(click(circle, camera));
    app.update();
    assert!(app.world().get::<Disabled>(camera).is_none());
    let names = app.world().resource::<Names>();
    println!("after click: {names:?}");
    assert_eq!(names.enabled, ["Triangle"]);
    assert_eq!(names.disabled, ["Circle"]);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::Space);
    app.update();
    let names = app.world().resource::<Names>();
    assert_eq!(names.enabled, ["Circle", "Triangle"]);
    assert!(names.disabled.is_empty());
}

#[test]
fn hierarchy() {
    let mut app = headless();
    app.add_plugins(TransformPlugin).add_systems(
        Update,
        |time: Res<Time>,
         mut commands: Commands,
         roots: Query<(Entity, &Children)>,
         mut transforms: Query<&mut Transform>| {
            for (root, children) in &roots {
                let turn = PI * time.delta_secs();
                transforms.get_mut(root).unwrap().rotate_z(-turn / 2.);
                for child in children {
                    transforms.get_mut(*child).unwrap().rotate_z(turn);
                }
                if time.elapsed_secs() >= 2. && children.len() == 2 {
                    commands.entity(children[1]).despawn();
                }
                if time.elapsed_secs() >= 4. {
                    commands.entity(root).despawn();
                }
            }
        },
    );
    let root = app
        .world_mut()
        .spawn((Sprite::default(), Transform::from_scale(Vec3::splat(0.75))))
        .with_children(|parent| {
            parent.spawn((Sprite::default(), Transform::from_xyz(250., 0., 0.)));
        })
        .id();
    let first = app.world().get::<Children>(root).unwrap()[0];
    let second = app
        .world_mut()
        .spawn((Sprite::default(), Transform::from_xyz(0., 250., 0.)))
        .id();
    app.world_mut().entity_mut(root).add_child(second);
    for _ in 0..10 {
        app.update();
    }
    let child = app.world().get::<GlobalTransform>(first).unwrap();
    println!("first child after 1s: {child:?}");
    assert!(child.translation().abs_diff_eq(-Vec3::Y * 187.5, 0.001));
    assert!((child.rotation() * Vec3::X).abs_diff_eq(Vec3::Y, 0.001));
    assert_eq!(app.world().get::<Children>(root).unwrap().len(), 2);
    for _ in 0..10 {
        app.update();
    }
    assert!(app.world().get_entity(second).is_err());
    assert_eq!(&app.world().get::<Children>(root).unwrap()[..], &[first]);
    for _ in 0..20 {
        app.update();
    }
    assert!(app.world().get_entity(root).is_err());
    assert!(app.world().get_entity(first).is_err());
}

#[test]
fn iter_combinations() {
    #[derive(Component)]
    struct Mass(f32);
    #[derive(Component)]
    struct Acceleration(Vec3);
    #[derive(Component)]
    struct LastPos(Vec3);

    fn gravity(mut bodies: Query<(&Mass, &GlobalTransform, &mut Acceleration)>) {
        let mut pairs = bodies.iter_combinations_mut();
        while let Some([(ma, a, mut aa), (mb, b, mut ab)]) = pairs.fetch_next() {
            let delta = b.translation() - a.translation();
            let force = delta * (0.001 / delta.length_squared());
            aa.0 += force * mb.0;
            ab.0 -= force * ma.0;
        }
    }

    fn integrate(
        time: Res<Time>,
        mut bodies: Query<(&mut Transform, &mut LastPos, &mut Acceleration)>,
    ) {
        for (mut pos, mut last, mut acc) in &mut bodies {
            let next = 2. * pos.translation - last.0 + acc.0 * time.delta_secs().powi(2);
            last.0 = pos.translation;
            pos.translation = next;
            acc.0 = Vec3::ZERO;
        }
    }

    let mut app = headless();
    app.add_plugins(TransformPlugin)
        .add_systems(FixedUpdate, (gravity, integrate).chain());
    let bodies = [(0., 1000.), (1., 2000.), (2., 4000.)].map(|(x, mass)| {
        let pos = Vec3::X * x;
        app.world_mut()
            .spawn((
                Mass(mass),
                Transform::from_translation(pos),
                GlobalTransform::from_translation(pos),
                LastPos(pos - Vec3::Y * (x - 1.) * 0.1),
                Acceleration(Vec3::ZERO),
            ))
            .id()
    });
    app.update();
    let positions = bodies.map(|id| app.world().get::<Transform>(id).unwrap().translation);
    println!("after pairwise gravity: {positions:?}");
    for (actual, expected) in positions.into_iter().zip([0.04, 1.03, 1.975]) {
        assert!((actual.x - expected).abs() < 1e-6);
    }
    app.update();
    let left = app.world().get::<Transform>(bodies[0]).unwrap().translation;
    let right = app.world().get::<Transform>(bodies[2]).unwrap().translation;
    // Both orbits bend inward from their original tangential velocities.
    assert!(left.x > positions[0].x && (-0.2..-0.1).contains(&left.y));
    assert!(right.x < positions[2].x && (0.1..0.2).contains(&right.y));
}

#[test]
fn parallel_query() {
    #[derive(Component)]
    struct Velocity(Vec2);

    let mut app = headless();
    app.world_mut().spawn(Window {
        resolution: (100, 50).into(),
        ..default()
    });
    app.add_systems(
        Update,
        (
            |mut sprites: Query<(&mut Transform, &Velocity)>| {
                sprites.par_iter_mut().for_each(|(mut pos, velocity)| {
                    pos.translation += velocity.0.extend(0.);
                });
            },
            |window: Single<&Window>, mut sprites: Query<(&Transform, &mut Velocity)>| {
                let half = window.size() / 2.;
                sprites
                    .par_iter_mut()
                    .batching_strategy(BatchingStrategy::fixed(32))
                    .for_each(|(pos, mut velocity)| {
                        if pos.translation.truncate().abs().cmpge(half).any() {
                            velocity.0 = -velocity.0;
                        }
                    });
            },
        )
            .chain(),
    );
    let mut sprites = Vec::new();
    for z in 0..128 {
        let speed = [Vec2::ONE, Vec2::new(-50., 2.), Vec2::new(2., 26.)][z % 3];
        let id = app
            .world_mut()
            .spawn((
                Sprite::default(),
                Transform::from_xyz(0., 0., z as f32),
                Velocity(speed),
            ))
            .id();
        sprites.push((id, speed));
    }
    app.update();
    app.update();
    for (id, speed) in sprites {
        let pos = app
            .world()
            .get::<Transform>(id)
            .unwrap()
            .translation
            .truncate();
        let velocity = app.world().get::<Velocity>(id).unwrap().0;
        if speed == Vec2::ONE {
            assert_eq!((pos, velocity), (2. * speed, speed));
        } else {
            assert_eq!((pos, velocity), (Vec2::ZERO, -speed));
        }
    }
}

#[test]
fn fallible_params() {
    #[derive(Component)]
    struct Player;
    #[derive(Component)]
    struct Enemy;
    #[derive(Resource, Default)]
    struct OrbitTicks(u32);

    fn input(
        mut commands: Commands,
        keys: Res<ButtonInput<KeyCode>>,
        enemies: Query<Entity, With<Enemy>>,
    ) {
        if keys.just_pressed(KeyCode::KeyA) {
            commands.spawn((Enemy, Sprite::default()));
        }
        if keys.just_pressed(KeyCode::KeyR) {
            if let Some(id) = enemies.iter().next() {
                commands.entity(id).despawn();
            }
        }
    }

    fn press(app: &mut App, key: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset(key);
    }

    fn orbit(
        mut enemies: Populated<&mut Transform, With<Enemy>>,
        mut ticks: ResMut<OrbitTicks>,
        time: Res<Time>,
    ) {
        ticks.0 += 1;
        for mut enemy in &mut *enemies {
            enemy.rotate_z(time.delta_secs());
            enemy.translation = enemy.rotation * Vec3::X * 100.;
        }
    }

    fn track(
        mut player: Single<&mut Transform, With<Player>>,
        target: Option<Single<&Transform, (With<Enemy>, Without<Player>)>>,
        time: Res<Time>,
    ) {
        if let Some(enemy) = target {
            let delta = enemy.translation - player.translation;
            let front = delta.normalize();
            player.rotation = Quat::from_rotation_arc(Vec3::Y, front);
            player.translation +=
                front * (delta.length() - 50.).clamp(0., 100. * time.delta_secs());
        } else {
            player.rotate_z(2. * time.delta_secs());
        }
    }

    let mut app = headless();
    app.init_resource::<OrbitTicks>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(Update, (input, orbit, track).chain());
    let player = app.world_mut().spawn((Player, Sprite::default())).id();
    app.update();
    assert_eq!(app.world().resource::<OrbitTicks>().0, 0);
    let searching = *app.world().get::<Transform>(player).unwrap();
    assert_ne!(searching.rotation, Quat::IDENTITY);
    assert_eq!(searching.translation, Vec3::ZERO);
    press(&mut app, KeyCode::KeyA);
    let tracking = *app.world().get::<Transform>(player).unwrap();
    let mut enemies = app.world_mut().query_filtered::<&Transform, With<Enemy>>();
    let target = enemies.single(app.world()).unwrap().translation;
    assert!(tracking
        .translation
        .abs_diff_eq(target.normalize() * 10., 1e-5));
    assert!((tracking.rotation * Vec3::Y).abs_diff_eq(target.normalize(), 1e-5));
    press(&mut app, KeyCode::KeyA);
    assert_eq!(enemies.iter(app.world()).count(), 2);
    let searching = *app.world().get::<Transform>(player).unwrap();
    assert_eq!(searching.translation, tracking.translation);
    assert_ne!(searching.rotation, tracking.rotation);
    press(&mut app, KeyCode::KeyR);
    let resumed = *app.world().get::<Transform>(player).unwrap();
    let target = enemies.single(app.world()).unwrap().translation;
    assert!(resumed.translation.distance(target) < searching.translation.distance(target));
    app.world_mut().spawn((Player, Transform::default()));
    app.update();
    assert_eq!(*app.world().get::<Transform>(player).unwrap(), resumed);
    assert_eq!(app.world().resource::<OrbitTicks>().0, 4);
}

#[test]
fn state_scoped() {
    #[derive(States, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    enum Scene {
        #[default]
        A,
        B,
        C(u8),
    }

    let mut app = headless();
    app.add_plugins(StatesPlugin)
        .init_state::<Scene>()
        .add_systems(OnEnter(Scene::A), |mut commands: Commands| {
            commands.spawn((
                Node::default(),
                DespawnOnExit(Scene::A),
                children![Text::new("State A")],
            ));
        });
    app.update();
    let mut screens = app
        .world_mut()
        .query_filtered::<Entity, With<DespawnOnExit<Scene>>>();
    let screen = screens.single(app.world()).unwrap();
    let child = app.world().get::<Children>(screen).unwrap()[0];
    let returning = app.world_mut().spawn(DespawnOnEnter(Scene::A)).id();
    let leaving_c = app
        .world_mut()
        .spawn(DespawnWhen::new(|transition| {
            matches!(transition.exited, Some(Scene::C(_)))
        }))
        .id();
    let entering_c1 = app
        .world_mut()
        .spawn(DespawnWhen::new(|transition| {
            matches!(transition.entered, Some(Scene::C(1)))
        }))
        .id();
    for (scene, expected) in [
        (Scene::B, [true, true, true]),
        (Scene::C(1), [true, true, false]),
        (Scene::A, [false, false, false]),
    ] {
        app.world_mut()
            .resource_mut::<NextState<Scene>>()
            .set(scene);
        app.update();
        assert!(app.world().get_entity(screen).is_err());
        assert!(app.world().get_entity(child).is_err());
        assert_eq!(
            screens.iter(app.world()).count(),
            usize::from(scene == Scene::A)
        );
        let alive =
            [returning, leaving_c, entering_c1].map(|id| app.world().get_entity(id).is_ok());
        println!("{scene:?}: {alive:?}");
        assert_eq!(alive, expected);
    }
    app.update();
    let recreated = screens.single(app.world()).unwrap();
    assert_eq!(app.world().get::<Children>(recreated).unwrap().len(), 1);
}

#[test]
fn observers() {
    #[derive(Component)]
    struct Mine(Vec2);
    #[derive(Resource, Default)]
    struct Mines(Vec<Entity>);
    #[derive(Resource, Default)]
    struct Enabled(bool);
    #[derive(Event)]
    struct Blast(Vec2, f32);
    #[derive(EntityEvent)]
    struct Explode(Entity);

    fn ignite(blast: On<Blast>, index: Res<Mines>, mines: Query<&Mine>, mut commands: Commands) {
        for &id in &index.0 {
            if mines.get(id).unwrap().0.distance(blast.0) < blast.1 + 10. {
                commands.trigger(Explode(id));
            }
        }
    }

    let mut app = headless();
    app.init_resource::<Mines>()
        .init_resource::<Enabled>()
        .add_observer(|add: On<Add<Mine>>, mut index: ResMut<Mines>| {
            index.0.push(add.entity);
        })
        .add_observer(|remove: On<Remove<Mine>>, mut index: ResMut<Mines>| {
            index.0.retain(|&id| id != remove.entity);
        })
        .add_observer(ignite.run_if(|enabled: Res<Enabled>| enabled.0));
    let mut observer = Observer::new(
        |explode: On<Explode>, mut commands: Commands, mines: Query<&Mine>| {
            let pos = mines.get(explode.0).unwrap().0;
            commands.entity(explode.0).despawn();
            commands.trigger(Blast(pos, 10.));
        },
    );
    let ids = [0., 15., 30., 50.].map(|x| {
        let id = app.world_mut().spawn(Mine(Vec2::X * x)).id();
        observer.watch_entity(id);
        id
    });
    app.world_mut().spawn(observer);
    app.world_mut().trigger(Blast(Vec2::ZERO, 1.));
    app.update();
    assert_eq!(app.world().resource::<Mines>().0, ids);
    app.world_mut().resource_mut::<Enabled>().0 = true;
    app.world_mut().trigger(Blast(Vec2::ZERO, 1.));
    app.update();
    let survivors = app.world().resource::<Mines>();
    println!("after cascade: {:?}", survivors.0);
    assert_eq!(survivors.0, [ids[3]]);
    for id in ids {
        assert_eq!(app.world().get_entity(id).is_ok(), id == ids[3]);
    }
}
