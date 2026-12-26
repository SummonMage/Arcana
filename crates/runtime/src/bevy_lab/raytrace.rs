//! CPU ray tracing with an opt-in, isolated Bevy Solari renderer.
use bevy::{
    app::PluginsState,
    prelude::*,
    render::{
        RenderPlugin, pipelined_rendering::PipelinedRenderingPlugin,
        render_resource::{Extent3d, TextureDimension, TextureFormat},
        renderer::RenderDevice,
        settings::{WgpuFeatures, WgpuSettings},
    },
    ui::FocusPolicy,
    window::ExitCondition,
    winit::WinitPlugin,
};

mod native;

// Keep experimental plugins, mesh allocation and deferred rendering out of the editor.
// A manual RenderCreation sharing the device would replace its error callbacks.
pub(super) fn offscreen(features: WgpuFeatures) -> App {
    let mut app = App::new();
    let mut settings = WgpuSettings::default();
    settings.features |= features;
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin { render_creation: settings.into(), ..default() })
            .disable::<WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>()
            .disable::<bevy::log::LogPlugin>()
            .disable::<PipelinedRenderingPlugin>(),
    );
    app
}

pub(super) fn finish(app: &mut App) {
    while app.plugins_state() == PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
}

const WIDTH: u32 = 192;
const HEIGHT: u32 = 108;
const LIGHT: Vec3 = Vec3::new(-2.2, 3.6, 1.1);
const EPS: f32 = 0.001;

#[derive(Component)]
struct Trace {
    roughness: Option<u8>,
    bounce: bool,
    last_frame: Option<f32>,
}

pub(super) fn plugin(app: &mut App) {
    app.insert_non_send(None::<native::Renderer>)
        .add_systems(Update, draw);
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let roughness = match id {
        "solari" => None,
        "solari_reflections" => Some(0),
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err() {
            return;
        }
        let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else { return };
        let image = images.add(Image::new_fill(
            Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 },
            TextureDimension::D2,
            &[0, 0, 0, 255],
            TextureFormat::Rgba8UnormSrgb,
            default(),
        ));
        world.spawn((
            ChildOf(root),
            ImageNode::new(image),
            Node { width: percent(100), height: percent(100), ..default() },
            Pickable::IGNORE,
            FocusPolicy::Pass,
            Trace { roughness, bounce: true, last_frame: None },
        ));
    });
    true
}

fn draw(
    mut views: Query<(Entity, &ImageNode, &mut Trace)>,
    images: Option<ResMut<Assets<Image>>>,
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<crate::bevy_controls::ControlsBlocked>>,
    device: Option<Res<RenderDevice>>,
    mut native: NonSendMut<Option<native::Renderer>>,
) {
    let native = &mut *native;
    if native.as_ref().is_some_and(|renderer| !views.contains(renderer.owner)) {
        *native = None;
    }
    let Some(mut images) = images else { return };
    let now = time.as_ref().map_or(0., |time| time.elapsed_secs());
    let keys = keys.as_deref().filter(|_| !blocked.as_ref().is_some_and(|b| b.0));
    let pressed = |key| keys.is_some_and(|keys| keys.just_pressed(key));
    for (entity, node, mut view) in &mut views {
        if pressed(KeyCode::KeyT) {
            *native = if native.is_some() {
                None
            } else {
                native::Renderer::start(entity, device.as_deref(), &view)
            };
            view.last_frame = None;
        }
        let bounce_changed = view.roughness.is_none() && pressed(KeyCode::KeyB);
        if bounce_changed {
            view.bounce = !view.bounce;
        }
        if let Some(renderer) = native.as_mut().filter(|renderer| renderer.owner == entity) {
            let dt = time.as_ref().map_or(0., |time| time.delta_secs());
            renderer.update_scene(keys, dt, view.bounce);
            if renderer.draw(&mut images, &node.image) {
                continue;
            }
            *native = None;
            view.last_frame = None;
        }
        let x = if let Some(level) = view.roughness {
            let next = (level + u8::from(pressed(KeyCode::ArrowRight)))
                .saturating_sub(u8::from(pressed(KeyCode::ArrowLeft)))
                .min(8);
            // Hold the scene still for a like-for-like comparison of reflection sharpness.
            if view.last_frame.is_some() && next == level {
                continue;
            }
            view.roughness = Some(next);
            0.45
        } else {
            if !bounce_changed && view.last_frame.is_some_and(|last| now - last < 0.1) {
                continue;
            }
            1.55 * now.sin()
        };
        let Some(mut image) = images.get_mut(&node.image) else { continue };
        let Some(data) = image.data.as_deref_mut() else { continue };
        Scene::new(x).render(&view, data);
        view.last_frame = Some(now);
    }
}

struct Ball {
    center: Vec3,
    radius: f32,
    color: Vec3,
}

impl Ball {
    // All rays start outside the balls and have unit direction.
    fn distance(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        let offset = self.center - origin;
        let along = offset.dot(dir);
        let discriminant = along * along + self.radius * self.radius - offset.length_squared();
        if discriminant < 0. {
            return None;
        }
        let t = along - discriminant.sqrt();
        (t > EPS).then_some(t)
    }
}

struct Hit {
    point: Vec3,
    normal: Vec3,
    color: Vec3,
}

struct Scene([Ball; 3]);

impl Scene {
    fn new(x: f32) -> Self {
        Self([
            Ball {
                center: Vec3::new(x, 0.75, 0.55),
                radius: 0.75,
                color: Vec3::new(1., 0.19, 0.045),
            },
            Ball {
                center: Vec3::new(-1.2, 0.95, -1.35),
                radius: 0.95,
                color: Vec3::new(0.04, 0.65, 0.85),
            },
            Ball {
                center: Vec3::new(1.4, 0.55, -1.25),
                radius: 0.55,
                color: Vec3::new(1., 0.72, 0.08),
            },
        ])
    }

    fn cast(&self, origin: Vec3, dir: Vec3) -> Option<Hit> {
        let mut nearest = f32::INFINITY;
        let mut result = None;
        let mut record = |t: f32, normal, color| {
            if t > EPS && t < nearest {
                nearest = t;
                result = Some(Hit { point: origin + t * dir, normal, color });
            }
        };
        if dir.y < 0. {
            record(-origin.y / dir.y, Vec3::Y, Vec3::splat(0.68));
        }
        if dir.z < 0. {
            record((-2.6 - origin.z) / dir.z, Vec3::Z, Vec3::splat(0.72));
        }
        if dir.x < 0. {
            record((-3. - origin.x) / dir.x, Vec3::X, Vec3::new(0.95, 0.23, 0.17));
        } else if dir.x > 0. {
            record((3. - origin.x) / dir.x, Vec3::NEG_X, Vec3::new(0.08, 0.65, 0.58));
        }
        for ball in &self.0 {
            if let Some(t) = ball.distance(origin, dir) {
                record(t, (origin + t * dir - ball.center).normalize(), ball.color);
            }
        }
        result
    }

    fn direct(&self, hit: &Hit) -> Vec3 {
        let origin = hit.point + EPS * hit.normal;
        let delta = LIGHT - origin;
        let distance = delta.length();
        let dir = delta / distance;
        let cosine = hit.normal.dot(dir);
        // The room is convex and the lamp is inside: only balls can block this segment.
        if cosine <= 0. || self.0.iter().any(|b| b.distance(origin, dir).is_some_and(|t| t < distance)) {
            return Vec3::ZERO;
        }
        hit.color * (14. * cosine / distance.powi(2))
    }

    fn secondary(&self, hit: &Hit, dir: Vec3) -> Vec3 {
        self.cast(hit.point + EPS * hit.normal, dir)
            .map_or(Vec3::ZERO, |other| self.direct(&other))
    }

    fn shade(&self, hit: &Hit, incoming: Vec3, view: &Trace, samples: &[Vec3]) -> Vec3 {
        let direct = self.direct(hit);
        if let Some(level) = view.roughness {
            if hit.normal != Vec3::Y {
                return direct;
            }
            let mirror = incoming.reflect(Vec3::Y);
            let reflected = if level == 0 {
                self.secondary(hit, mirror)
            } else {
                let spread = level as f32 * 0.055;
                let (u, v) = mirror.any_orthonormal_pair();
                samples.iter().map(|s| {
                    let dir = (mirror + spread * (s.x * u + s.y * v)).normalize();
                    if dir.y > 0. { self.secondary(hit, dir) } else { Vec3::ZERO }
                }).sum::<Vec3>() / samples.len() as f32
            };
            return 0.12 * direct + 0.88 * reflected;
        }
        if !view.bounce {
            return direct;
        }
        // Cosine-weighted hemisphere: Lambert's cosine / pi cancels the sampling density.
        let (u, v) = hit.normal.any_orthonormal_pair();
        let indirect = samples.iter().map(|s| {
            self.secondary(hit, u * s.x + v * s.y + hit.normal * s.z)
        }).sum::<Vec3>() / samples.len() as f32;
        direct + hit.color * indirect
    }

    fn render(&self, view: &Trace, data: &mut [u8]) {
        // Spiral disk quadrature keeps successive moving frames free of random flicker.
        let count = if view.roughness.is_some() { 48 } else { 12 };
        let samples: Vec<_> = (0..count).map(|i| {
            let r2 = (i as f32 + 0.5) / count as f32;
            let (sin, cos) = (i as f32 * 2.3999631).sin_cos();
            Vec3::new(r2.sqrt() * cos, r2.sqrt() * sin, (1. - r2).sqrt())
        }).collect();
        let eye = Vec3::new(0., 1.45, 5.4);
        for (i, pixel) in data.chunks_exact_mut(4).enumerate() {
            let x = (i as u32 % WIDTH) as f32 + 0.5 - WIDTH as f32 * 0.5;
            let y = HEIGHT as f32 * 0.5 - (i as u32 / WIDTH) as f32 - 0.5;
            let dir = Vec3::new(x, y - 20., -128.).normalize();
            let rgb = self.cast(eye, dir)
                .map_or(Vec3::ZERO, |hit| self.shade(&hit, dir, view, &samples));
            let [r, g, b] = rgb.to_array().map(|c| (255. * (c / (1. + c)).sqrt()) as u8);
            pixel.copy_from_slice(&[r, g, b, 255]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_solari_labs_render_and_respond_to_controls_without_a_gpu() {
        for (id, key) in [
            ("solari", KeyCode::KeyB),
            ("solari_reflections", KeyCode::ArrowRight),
        ] {
            let mut app = App::new();
            app.init_resource::<Assets<Image>>()
                .init_resource::<ButtonInput<KeyCode>>();
            plugin(&mut app);
            let root = app.world_mut().spawn_empty().id();
            assert!(spawn(id, root, &mut app.world_mut().commands()));
            app.world_mut().flush();
            let (screen, node) = app
                .world_mut()
                .query_filtered::<(Entity, &ImageNode), With<Trace>>()
                .single(app.world())
                .unwrap();
            let canvas = node.image.clone();
            let pixels = |app: &App| {
                let image = app.world().resource::<Assets<Image>>().get(&canvas).unwrap();
                image.data.clone().unwrap()
            };
            app.update();
            let before = pixels(&app);
            assert_eq!(before.len(), (WIDTH * HEIGHT * 4) as usize);
            assert!(before.chunks_exact(4).any(|p| p[0] != 0 && p[3] == 255));

            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyT);
            app.update();
            assert!(app.world().non_send::<Option<native::Renderer>>().is_none());
            assert_eq!(pixels(&app), before);
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();

            // No Time resource: any change must be from the control, not motion.
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
            app.update();
            let view = app.world().get::<Trace>(screen).unwrap();
            assert_eq!(view.last_frame, Some(0.));
            assert_eq!(view.roughness, (id == "solari_reflections").then_some(1));
            assert_eq!(view.bounce, id != "solari");
            assert!(pixels(&app) != before, "{id} did not redraw after {key:?}");
        }
    }

    #[test]
    fn moving_ball_blocks_lamp_but_not_diffuse_wall_bounce() {
        let scene = Scene::new(0.);
        let floor = scene.cast(Vec3::new(0.95, 1., 0.4), Vec3::NEG_Y).unwrap();
        assert_eq!(floor.normal, Vec3::Y);
        assert_eq!(scene.direct(&floor), Vec3::ZERO);
        assert!(Scene::new(-1.55).direct(&floor).min_element() > 0.);
        let dir = Vec3::new(1., 0.5, 0.).normalize();
        let bounce = scene.secondary(&floor, dir);
        assert!(bounce.y > bounce.x && bounce.x > 0.);
        let (u, v) = floor.normal.any_orthonormal_pair();
        let samples = [Vec3::new(dir.dot(u), dir.dot(v), dir.dot(floor.normal))];
        let mut view = Trace { roughness: None, bounce: true, last_frame: None };
        let lit = scene.shade(&floor, Vec3::NEG_Y, &view, &samples);
        assert!((lit - floor.color * bounce).length() < EPS);
        view.bounce = false;
        assert_eq!(scene.shade(&floor, Vec3::NEG_Y, &view, &samples), Vec3::ZERO);
    }

    #[test]
    fn mirror_ray_hits_nearest_ball_and_rough_rays_spread_to_other_surfaces() {
        let scene = Scene::new(0.);
        let floor = scene.cast(Vec3::new(-0.6, 1., 2.05), Vec3::NEG_Y).unwrap();
        let incoming = Vec3::new(0., -1., -2.).normalize();
        let ray = incoming.reflect(floor.normal);
        let ball = scene.cast(floor.point + EPS * floor.normal, ray).unwrap();
        assert_eq!(ball.color, scene.0[0].color);
        assert!(scene.direct(&ball).x > 0.);
        assert!(((ball.point - scene.0[0].center).length() - 0.75).abs() < EPS);
        let mut view = Trace { roughness: Some(0), bounce: true, last_frame: None };
        let samples = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y];
        let mirror = scene.shade(&floor, incoming, &view, &samples);
        assert_eq!(mirror, 0.12 * scene.direct(&floor) + 0.88 * scene.direct(&ball));
        view.roughness = Some(8);
        assert_ne!(scene.shade(&floor, incoming, &view, &samples), mirror);
    }
}
