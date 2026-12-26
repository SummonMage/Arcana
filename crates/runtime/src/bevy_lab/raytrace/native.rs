use super::*;
use bevy::{
    camera::{CameraMainTextureUsages, Exposure, RenderTarget},
    render::{
        gpu_readback::{Readback, ReadbackComplete},
        render_resource::TextureUsages,
    },
    solari::{SolariPlugins, prelude::*},
};

#[derive(Resource, Default)]
struct Frame(Option<Vec<u8>>);

const LAMP: LinearRgba = LinearRgba::rgb(40000., 38000., 34000.);

pub(super) struct Renderer {
    pub(super) owner: Entity,
    app: App,
    camera: Entity,
    ball: Entity,
    floor: Handle<StandardMaterial>,
    lamp: Handle<StandardMaterial>,
    sun: Option<Entity>,
    reflections: bool,
    paused: bool,
    elapsed: f32,
    #[cfg(test)]
    frames: usize,
}

// Solari needs the same mesh for rasterized surface attributes and ray intersections.
fn object(
    world: &mut World,
    shape: impl Into<Mesh>,
    position: Vec3,
    material: Handle<StandardMaterial>,
) -> Entity {
    let mut mesh = shape.into();
    mesh.generate_tangents().unwrap();
    mesh.enable_raytracing = true;
    let handle = world.resource_mut::<Assets<Mesh>>().add(mesh);
    world.spawn((
        Mesh3d(handle.clone()),
        RaytracingMesh3d(handle),
        MeshMaterial3d(material),
        Transform::from_translation(position),
    )).id()
}

fn diffuse(color: Vec3) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::linear_rgb(color.x, color.y, color.z),
        perceptual_roughness: 0.9,
        ..default()
    }
}

impl Renderer {
    pub(super) fn start(owner: Entity, device: Option<&RenderDevice>, view: &Trace) -> Option<Self> {
        let required = SolariPlugins::required_wgpu_features();
        if !device.is_some_and(|d| d.features().contains(required)) {
            warn!("Solari requires hardware ray queries and binding arrays; using CPU tracing");
            return None;
        }
        let mut app = offscreen(required);
        app.add_plugins(SolariPlugins);
        finish(&mut app);
        let world = app.world_mut();
        if !world.resource::<RenderDevice>().features().contains(required) {
            return None;
        }

        let mut target =
            Image::new_target_texture(WIDTH, HEIGHT, TextureFormat::Rgba8UnormSrgb, None);
        target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(target);
        world.init_resource::<Frame>();
        world.spawn(Readback::texture(target.clone())).observe(
            |mut event: On<ReadbackComplete>, mut frame: ResMut<Frame>| {
                frame.0 = Some(std::mem::take(&mut event.data));
            },
        );
        let camera = world.spawn((
            Camera3d::default(),
            RenderTarget::Image(target.into()),
            Transform::from_xyz(0., 1.45, 5.4).looking_at(Vec3::new(0., 0.6, 0.), Vec3::Y),
            Exposure::INDOOR,
            CameraMainTextureUsages::default().with(TextureUsages::STORAGE_BINDING),
            Msaa::Off,
            SolariLighting { restir: true, ..default() },
        )).id();

        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let floor = materials.add(match view.roughness {
            Some(level) => StandardMaterial {
                metallic: 1.,
                perceptual_roughness: f32::from(level) / 8.,
                ..default()
            },
            None => diffuse(Vec3::splat(0.68)),
        });
        let lamp = materials.add(StandardMaterial {
            emissive: LAMP,
            ..default()
        });
        object(world, Plane3d::new(Vec3::Y, Vec2::splat(6.)), Vec3::ZERO, floor.clone());
        object(world, Plane3d::new(Vec3::NEG_Y, Vec2::splat(0.65)), LIGHT, lamp.clone());
        for (normal, position, color) in [
            (Vec3::Z, Vec3::new(0., 2., -3.), Vec3::splat(0.65)),
            (Vec3::X, Vec3::new(-3., 2., 0.), Vec3::new(0.82, 0.07, 0.04)),
            (Vec3::NEG_X, Vec3::new(3., 2., 0.), Vec3::new(0.07, 0.74, 0.18)),
        ] {
            let wall = world.resource_mut::<Assets<StandardMaterial>>().add(diffuse(color));
            object(world, Plane3d::new(normal, Vec2::splat(6.)), position, wall);
        }
        let [ball, _, _] = Scene::new(0.).0.map(|b| {
            let material = world.resource_mut::<Assets<StandardMaterial>>().add(diffuse(b.color));
            object(world, Sphere::new(b.radius), b.center, material)
        });
        Some(Self {
            owner, app, camera, ball, floor, lamp,
            sun: None,
            reflections: view.roughness.is_some(),
            paused: false,
            elapsed: 0.,
            #[cfg(test)]
            frames: 0,
        })
    }

    pub(super) fn update_scene(
        &mut self,
        keys: Option<&ButtonInput<KeyCode>>,
        dt: f32,
        bounce: bool,
    ) {
        let pressed = |key| keys.is_some_and(|keys| keys.just_pressed(key));
        let world = self.app.world_mut();
        if pressed(KeyCode::Space) {
            self.paused = !self.paused;
        }
        if !self.paused && dt > 0. {
            self.elapsed += dt;
            world.get_mut::<Transform>(self.ball).unwrap().translation.x = 1.55 * self.elapsed.sin();
        }

        let mut changed = false;
        if self.reflections {
            let preset = [
                (KeyCode::Digit3, 0.),
                (KeyCode::Digit4, 0.0314),
                (KeyCode::Digit5, 0.12),
                (KeyCode::Digit6, 0.24),
                (KeyCode::Digit7, 1.),
            ].into_iter().find_map(|(key, value)| pressed(key).then_some(value));
            let step = i8::from(pressed(KeyCode::ArrowRight)) - i8::from(pressed(KeyCode::ArrowLeft));
            let metal = pressed(KeyCode::Digit1);
            if metal || preset.is_some() || step != 0 {
                let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
                let mut floor = materials.get_mut(&self.floor).unwrap();
                if metal {
                    floor.metallic = 1. - floor.metallic;
                }
                floor.perceptual_roughness = preset.unwrap_or_else(|| {
                    (floor.perceptual_roughness + f32::from(step) / 8.).clamp(0., 1.)
                });
                changed = true;
            }
        } else {
            if pressed(KeyCode::Digit1) {
                if let Some(sun) = self.sun.take() {
                    world.despawn(sun);
                } else {
                    self.sun = Some(world.spawn((
                        DirectionalLight { illuminance: 10000., ..default() },
                        Transform::from_xyz(2., 4., 1.).looking_at(Vec3::ZERO, Vec3::Y),
                    )).id());
                }
                changed = true;
            }
            if pressed(KeyCode::Digit2) {
                let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
                let mut lamp = materials.get_mut(&self.lamp).unwrap();
                lamp.emissive = if lamp.emissive == LAMP { LinearRgba::BLACK } else { LAMP };
                changed = true;
            }
        }
        let mut lighting = world.get_mut::<SolariLighting>(self.camera).unwrap();
        // The first vertex samples direct lighting. Further vertices add indirect paths.
        let bounces = if bounce { 3 } else { 1 };
        if changed || lighting.max_bounces != bounces {
            lighting.max_bounces = bounces;
            lighting.reset = true;
        }
    }

    pub(super) fn draw(&mut self, images: &mut Assets<Image>, canvas: &Handle<Image>) -> bool {
        self.app.update();
        if self.app.should_exit().is_some() {
            return false;
        }
        // Asynchronous readback: leave the previous preview on screen until a frame arrives.
        if let Some(bytes) = self.app.world_mut().resource_mut::<Frame>().0.take() {
            let row = WIDTH as usize * 4;
            let stride = RenderDevice::align_copy_bytes_per_row(row);
            let Some(mut image) = images.get_mut(canvas) else { return false };
            let Some(pixels) = image.data.as_mut() else { return false };
            for (src, dst) in bytes.chunks_exact(stride).zip(pixels.chunks_exact_mut(row)) {
                dst.copy_from_slice(&src[..row]);
            }
            #[cfg(test)]
            {
                self.frames += 1;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
