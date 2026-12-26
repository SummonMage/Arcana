//! Motion driven by pairwise and parallel ECS queries.
use bevy::{
    camera::{visibility::RenderLayers, RenderTarget},
    ecs::batching::BatchingStrategy,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

const SIZE: UVec2 = UVec2::new(960, 540);
const DIAMETER: f32 = 14.;
const COLORS: [Color; 4] = [
    Color::srgb_u8(89, 198, 255),
    Color::srgb_u8(255, 119, 112),
    Color::srgb_u8(100, 240, 194),
    Color::srgb_u8(184, 151, 255),
];
const HISTORY: usize = 32;

#[derive(Component)]
struct Body {
    mass: f32,
    velocity: Vec2,
    history: [Vec2; HISTORY],
}

#[derive(Component)]
struct Trail {
    body: Entity,
    age: usize,
}

#[derive(Component)]
struct Bouncer(Vec2);

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        (
            gravity.run_if(any_with_component::<Body>),
            bounce.run_if(any_with_component::<Bouncer>),
        ),
    );
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let setup: fn(&mut World, Entity, &Handle<Image>) = match id {
        "iter_combinations" => orbits,
        "parallel_query" => field,
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err() {
            return;
        }
        let mut images = world.get_resource_or_init::<Assets<Image>>();
        let target = images.add(Image::new_target_texture(
            SIZE.x,
            SIZE.y,
            TextureFormat::Rgba8UnormSrgb,
            None,
        ));
        let dot = images.add(disc());
        world.spawn((
            ChildOf(root),
            ImageNode::new(target.clone()),
            Node {
                position_type: PositionType::Absolute,
                top: percent(16),
                left: percent(10),
                width: percent(80),
                height: percent(80),
                ..default()
            },
            Pickable::IGNORE,
        ));
        world.spawn((
            ChildOf(root),
            Camera2d,
            Camera {
                order: -1,
                clear_color: ClearColorConfig::Custom(Color::srgb_u8(10, 20, 39)),
                ..default()
            },
            RenderTarget::Image(target.into()),
            layer(),
        ));
        setup(world, root, &dot);
    });
    true
}

fn layer() -> RenderLayers {
    RenderLayers::none().with(67)
}

fn disc() -> Image {
    let mut pixels = Vec::new();
    for y in 0..32 {
        for x in 0..32 {
            let radius = (Vec2::new(x as f32, y as f32) - Vec2::splat(15.5)).length();
            let alpha = (16. - radius).clamp(0., 1.);
            pixels.extend([255, 255, 255, (alpha * 255.) as u8]);
        }
    }
    Image::new(
        Extent3d {
            width: 32,
            height: 32,
            ..default()
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    )
}

fn actor(
    root: Entity,
    dot: &Handle<Image>,
    color: Color,
    size: f32,
    position: Vec3,
) -> impl Bundle {
    (
        ChildOf(root),
        layer(),
        Transform::from_translation(position),
        Sprite {
            image: dot.clone(),
            color,
            custom_size: Some(Vec2::splat(size)),
            ..default()
        },
    )
}

const G: f32 = 4000.;
const STAR_MASS: f32 = 1000.;

fn orbits(world: &mut World, root: Entity, dot: &Handle<Image>) {
    world.spawn((
        actor(root, dot, Color::srgb_u8(255, 197, 83), 42., Vec3::Z),
        Body {
            mass: STAR_MASS,
            velocity: Vec2::ZERO,
            history: [Vec2::ZERO; HISTORY],
        },
    ));
    // Opposed pairs start with zero net momentum, so the system stays in frame.
    for (i, color) in COLORS.into_iter().enumerate() {
        let radius = 75. + 53. * i as f32;
        let axis = Vec2::from_angle(i as f32 * 1.2);
        for direction in [axis, -axis] {
            let position = direction * radius;
            let body = world
                .spawn((
                    actor(root, dot, color, DIAMETER, position.extend(1.)),
                    Body {
                        mass: 1.,
                        velocity: direction.perp() * (G * STAR_MASS / radius).sqrt(),
                        history: [position; HISTORY],
                    },
                ))
                .id();
            for age in (1..HISTORY).step_by(2) {
                let fade = 1. - age as f32 / HISTORY as f32;
                world.spawn((
                    actor(
                        root,
                        dot,
                        color.with_alpha(fade),
                        3. + 5. * fade,
                        position.extend(0.),
                    ),
                    Trail { body, age },
                ));
            }
        }
    }
}

fn gravity(
    time: Res<Time>,
    mut bodies: Query<(&mut Transform, &mut Body)>,
    mut trails: Query<(&mut Transform, &Trail), Without<Body>>,
) {
    let dt = time.delta_secs();
    let mut pairs = bodies.iter_combinations_mut();
    while let Some([(a, mut first), (b, mut second)]) = pairs.fetch_next() {
        let delta = (b.translation - a.translation).truncate();
        // Soften close approaches and apply each pair's impulse before moving any body.
        let r2 = delta.length_squared() + 16.;
        let impulse = delta * (G * dt / (r2 * r2.sqrt()));
        first.velocity += impulse * second.mass;
        second.velocity -= impulse * first.mass;
    }
    for (mut transform, mut body) in &mut bodies {
        body.history.rotate_right(1);
        body.history[0] = transform.translation.truncate();
        transform.translation += (body.velocity * dt).extend(0.);
    }
    for (mut transform, trail) in &mut trails {
        if let Ok((_, body)) = bodies.get(trail.body) {
            transform.translation = body.history[trail.age].extend(0.);
        }
    }
}

fn field(world: &mut World, root: Entity, dot: &Handle<Image>) {
    let spacing = SIZE.as_vec2() / Vec2::new(16., 8.);
    for i in 0..128 {
        let cell = Vec2::new((i % 16) as f32, (i / 16) as f32);
        let position = (cell + Vec2::splat(0.5)) * spacing - SIZE.as_vec2() * 0.5;
        let velocity = Vec2::from_angle(i as f32 * 2.4) * (90. + 17. * (i % 7) as f32);
        let color = COLORS[i % COLORS.len()];
        world.spawn((
            actor(root, dot, color, DIAMETER, position.extend(0.)),
            Bouncer(velocity),
        ));
    }
}

fn bounce(time: Res<Time>, mut sprites: Query<(&mut Transform, &mut Bouncer)>) {
    let bounds = (SIZE.as_vec2() - Vec2::splat(DIAMETER)) * 0.5;
    sprites
        .par_iter_mut()
        .batching_strategy(BatchingStrategy::fixed(32))
        .for_each(|(mut transform, mut velocity)| {
            let mut next = transform.translation.truncate() + velocity.0 * time.delta_secs();
            for axis in 0..2 {
                if next[axis].abs() > bounds[axis] {
                    // Reflect the overshoot as well as the normal component of velocity.
                    next[axis] = 2. * bounds[axis].copysign(next[axis]) - next[axis];
                    velocity.0[axis] = -velocity.0[axis];
                }
            }
            transform.translation = next.extend(0.);
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn scene(id: &str) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        plugin(&mut app);
        let world = app.world_mut();
        let root = world.spawn((Node::default(), Transform::default())).id();
        assert!(spawn(id, root, &mut world.commands()));
        world.flush();
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(1. / 64.));
        let (layers, target) = world
            .query_filtered::<(&RenderLayers, &RenderTarget), With<Camera2d>>()
            .single(world)
            .unwrap();
        assert_eq!(layers, &layer());
        let RenderTarget::Image(image) = target else {
            panic!("expected an offscreen camera");
        };
        let handle = image.handle.clone();
        assert_eq!(
            world.query::<&ImageNode>().single(world).unwrap().image,
            handle
        );
        (app, root)
    }

    fn cleanup(world: &mut World, root: Entity) {
        world.despawn(root);
        assert_eq!(world.query::<&Sprite>().iter(world).count(), 0);
        assert_eq!(world.query::<&Camera>().iter(world).count(), 0);
        assert_eq!(world.query::<&ImageNode>().iter(world).count(), 0);
    }

    #[test]
    fn planets_curve_inward_and_leave_a_trail() {
        let (mut app, root) = scene("iter_combinations");
        let world = app.world_mut();
        let (planet, start) = world
            .query_filtered::<(Entity, &Transform), (With<Body>, With<Sprite>)>()
            .iter(world)
            .find(|(_, t)| t.translation.x > 0.)
            .map(|(id, t)| (id, t.translation.truncate()))
            .unwrap();
        for _ in 0..8 {
            world.run_schedule(FixedUpdate);
        }
        let velocity = world.get::<Body>(planet).unwrap().velocity;
        assert!(velocity.dot(start) < 0.);
        let end = world
            .get::<Transform>(planet)
            .unwrap()
            .translation
            .truncate();
        assert!(end.dot(start.perp()) > 0.);
        assert!(world
            .query::<(&Trail, &Transform)>()
            .iter(world)
            .any(|(trail, t)| {
                trail.body == planet
                    && t.translation.truncate() != start
                    && t.translation.truncate() != end
            }));
        cleanup(world, root);
    }

    #[test]
    fn parallel_sprites_reflect_at_both_edges_of_a_corner() {
        let (mut app, root) = scene("parallel_query");
        let world = app.world_mut();
        let mut sprites = world.query_filtered::<(&mut Transform, &mut Bouncer), With<Sprite>>();
        assert_eq!(sprites.iter(world).count(), 128);
        let (mut transform, mut velocity) = sprites.iter_mut(world).next().unwrap();
        transform.translation = Vec3::new(472., -262., 0.);
        velocity.0 = Vec2::new(192., -192.);
        world.run_schedule(FixedUpdate);
        let (transform, velocity) = sprites.iter(world).next().unwrap();
        assert_eq!(transform.translation, Vec3::new(471., -261., 0.));
        assert_eq!(velocity.0, Vec2::new(-192., 192.));
        cleanup(world, root);
    }
}
