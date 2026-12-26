//! MeshletPlugin requires every camera to have MSAA disabled. Keep it in a
//! private offscreen app so requesting it never changes other lab views.
use super::*;
use crate::bevy_lab::raytrace::{finish, offscreen};
use bevy::{
    pbr::experimental::meshlet::{MeshletMesh, MeshletMesh3d, MeshletPlugin},
    render::{
        gpu_readback::{Readback, ReadbackComplete},
        render_resource::TextureUsages,
        settings::WgpuFeatures,
    },
};

// The readback row pitch must be a multiple of 256 bytes.
const SIZE: UVec2 = UVec2::new(960, 540);

#[derive(Default, Resource)]
struct Frame(Option<Vec<u8>>);

pub(super) struct Renderer {
    pub(super) screen: Entity,
    app: App,
    camera: Entity,
    canvas: Handle<Image>,
}

fn geometry(demo: Demo) -> Mesh {
    match demo {
        Demo::Relief => {
            // Use the continuous CPU height field, not the CPU patch LODs.
            // Meshlet conversion accepts only positions, normals and UV0.
            let samples = surface();
            let positions: Vec<_> = samples.iter().map(|s| s.position).collect();
            let normals: Vec<_> = samples.iter().map(|s| s.normal).collect();
            Plane3d::default()
                .mesh()
                .subdivisions((WIDTH - 2) as u32)
                .build()
                .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
                .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        }
        Demo::Palette => Sphere::new(0.49).mesh().ico(8).unwrap(),
    }
}

fn target() -> Image {
    Image::new_target_texture(SIZE.x, SIZE.y, TextureFormat::Rgba8UnormSrgb, None)
}

impl Renderer {
    pub(super) fn start(
        screen: Entity,
        demo: Demo,
        device: Option<&RenderDevice>,
        images: &mut Assets<Image>,
    ) -> Option<Self> {
        let required = MeshletPlugin::required_wgpu_features();
        if !device?.features().contains(required) {
            return None;
        }
        let mut app = offscreen(WgpuFeatures::empty());
        app.add_plugins(MeshletPlugin { cluster_buffer_slots: 1 << 14 });
        finish(&mut app);
        let world = app.world_mut();
        // The offscreen adapter can differ from the host. Check before the
        // first update: Bevy exits the process on missing meshlet features.
        if !world.resource::<RenderDevice>().features().contains(required) {
            return None;
        }
        let mesh = MeshletMesh::from_mesh(&geometry(demo), 12).ok()?;
        let mesh = world.resource_mut::<Assets<MeshletMesh>>().add(mesh);
        let count = match demo {
            Demo::Relief => 1,
            Demo::Palette => SIDE * SIDE,
        };
        for i in 0..count {
            let (material, position) = match demo {
                Demo::Relief => (
                    StandardMaterial {
                        base_color: Color::srgb(0.18, 0.65, 0.75),
                        perceptual_roughness: 0.66,
                        ..default()
                    },
                    Vec3::ZERO,
                ),
                Demo::Palette => {
                    let n = (SIDE as f32 - 1.) / 2.;
                    (tile_material(i), Vec3::new((i % SIDE) as f32 - n, 0., (i / SIDE) as f32 - n))
                }
            };
            let material = world.resource_mut::<Assets<StandardMaterial>>().add(material);
            world.spawn((
                MeshletMesh3d(mesh.clone()),
                MeshMaterial3d(material),
                Transform::from_translation(position),
            ));
        }
        let mut image = target();
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = world.resource_mut::<Assets<Image>>().add(image);
        world.init_resource::<Frame>();
        world.spawn(Readback::texture(image.clone())).observe(
            |mut event: On<ReadbackComplete>, mut frame: ResMut<Frame>| {
                frame.0 = Some(std::mem::take(&mut event.data));
            },
        );
        let camera = world
            .spawn((
                Camera3d::default(),
                RenderTarget::Image(image.into()),
                Msaa::Off,
                eye(0.),
            ))
            .id();
        world.spawn((
            DirectionalLight {
                illuminance: 14_000.,
                ..default()
            },
            Transform::from_xyz(8., 11., -7.).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        Some(Self { screen, app, camera, canvas: images.add(target()) })
    }

    pub(super) fn draw(
        &mut self,
        camera: Transform,
        images: &mut Assets<Image>,
        node: &mut ImageNode,
    ) -> bool {
        *self.app.world_mut().get_mut::<Transform>(self.camera).unwrap() = camera;
        self.app.update();
        if self.app.should_exit().is_some() {
            return false;
        }
        if let Some(data) = self.app.world_mut().resource_mut::<Frame>().0.take() {
            let Some(mut image) = images.get_mut(&self.canvas) else { return false };
            image.data = Some(data);
            if node.image != self.canvas {
                node.image = self.canvas.clone();
            }
        }
        true
    }
}

#[test]
#[ignore = "requires Vulkan, subgroup operations and 64-bit texture atomics"]
fn native_meshlet_readback() {
    use std::time::{Duration, Instant};
    let mut host = offscreen(WgpuFeatures::empty());
    finish(&mut host);
    let device = host.world().resource::<RenderDevice>();
    for demo in [Demo::Relief, Demo::Palette] {
        let mut images = Assets::default();
        let mut renderer = Renderer::start(Entity::PLACEHOLDER, demo, Some(device), &mut images)
            .expect("meshlet features unavailable");
        let mut node = ImageNode::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut previous = None;
        for t in [0., 4.] {
            let mut received = 0;
            loop {
                assert!(renderer.draw(eye(t), &mut images, &mut node));
                if let Some(bytes) = images.get(&node.image).and_then(|image| image.data.as_ref()) {
                    received += 1;
                    let different = bytes.chunks_exact(4).filter(|p| *p != &bytes[..4]).count();
                    if received > 5 && different > 512 && previous.as_ref() != Some(bytes) {
                        eprintln!("rendered {different} meshlet pixels at {t}s");
                        previous = Some(bytes.clone());
                        break;
                    }
                }
                assert!(Instant::now() < deadline, "missing native meshlet image");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}
