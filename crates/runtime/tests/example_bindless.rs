//! Exercise the bindless paths of Bevy's material examples on headless lavapipe.
//! Set BEVY_ROOT if the example shaders aren't in the adjacent Bevy checkout.
use bevy::{
    camera::{RenderTarget, ScalingMode},
    core_pipeline::tonemapping::Tonemapping,
    image::ImageSampler,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::{
        gpu_readback::{Readback, ReadbackComplete},
        material_bind_groups::{material_uses_bindless_resources, RenderMaterialBindings},
        pipelined_rendering::PipelinedRenderingPlugin,
        render_resource::{
            AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages,
        },
        renderer::{RenderAdapterInfo, RenderDevice},
        settings::{Backends, WgpuSettings},
        RenderApp, RenderPlugin,
    },
    shader::ShaderRef,
    sprite_render::{AlphaMode2d, Material2d, Material2dPlugin},
    window::ExitCondition,
    winit::WinitPlugin,
};
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

type Pixel = [u8; 4];
const RED: Pixel = [255, 0, 0, 255];
const GREEN: Pixel = [0, 255, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];
const CYAN: Pixel = [0, 255, 255, 255];
const YELLOW: Pixel = [255, 255, 0, 255];
const MAGENTA: Pixel = [255, 0, 255, 255];
const WHITE: Pixel = [255; 4];

struct Scene {
    app: App,
    frames: mpsc::Receiver<Vec<u8>>,
}

impl Scene {
    fn new<P>(plugins: impl bevy::app::Plugins<P>, is_3d: bool) -> Self {
        let assets = std::env::var_os("BEVY_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../bevy"))
            .join("assets");
        assert!(
            assets.is_dir(),
            "missing {} (set BEVY_ROOT)",
            assets.display()
        );
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(AssetPlugin {
                    file_path: assets.to_str().unwrap().into(),
                    ..default()
                })
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                })
                .set(RenderPlugin {
                    render_creation: WgpuSettings {
                        backends: Some(Backends::VULKAN),
                        force_fallback_adapter: std::env::var_os("ARCANA_TEST_HARDWARE").is_none(),
                        ..default()
                    }
                    .into(),
                    synchronous_pipeline_compilation: true,
                    ..default()
                })
                .disable::<WinitPlugin>()
                .disable::<PipelinedRenderingPlugin>()
                .disable::<bevy::log::LogPlugin>(),
        )
        .add_plugins(plugins);
        app.finish();
        app.cleanup();
        let adapter = app
            .sub_app(RenderApp)
            .world()
            .resource::<RenderAdapterInfo>();
        assert_eq!(adapter.device_type == wgpu::DeviceType::Cpu,
                   std::env::var_os("ARCANA_TEST_HARDWARE").is_none());
        let world = app.world_mut();
        let mut image = Image::new_target_texture(128, 128, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(image);
        let (tx, frames) = mpsc::channel();
        world.spawn(Readback::texture(target.clone())).observe(
            move |event: On<ReadbackComplete>| {
                tx.send(event.data.clone()).unwrap();
            },
        );
        let mut camera = world.spawn((
            RenderTarget::Image(target.into()),
            Camera {
                clear_color: ClearColorConfig::Custom(Color::BLACK),
                ..default()
            },
            Msaa::Off,
            Tonemapping::None,
        ));
        if is_3d {
            camera.insert((
                Camera3d::default(),
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::FixedVertical {
                        viewport_height: 128.,
                    },
                    ..OrthographicProjection::default_3d()
                }),
                Transform::from_xyz(0., 0., 100.),
            ));
        } else {
            camera.insert(Camera2d);
        }
        Self { app, frames }
    }

    fn add<A: Asset>(&mut self, asset: A) -> Handle<A> {
        self.app.world_mut().resource_mut::<Assets<A>>().add(asset)
    }

    fn image(&mut self, color: Pixel) -> Handle<Image> {
        self.add(Image::new_fill(
            Extent3d::default(),
            TextureDimension::D2,
            &color,
            TextureFormat::Rgba8UnormSrgb,
            default(),
        ))
    }

    fn check<M: Asset + AsBindGroup>(
        &mut self,
        materials: &[Handle<M>],
        probes: &[(usize, usize, Pixel)],
    ) {
        let device = self
            .app
            .sub_app(RenderApp)
            .world()
            .resource::<RenderDevice>();
        assert!(
            material_uses_bindless_resources::<M>(device),
            "non-bindless fallback"
        );
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut actual = Vec::new();
        while Instant::now() < deadline {
            self.app.update();
            for frame in self.frames.try_iter() {
                actual.clear();
                for &(x, y, _) in probes {
                    let i = 4 * (128 * y + x);
                    actual.push(<Pixel>::try_from(&frame[i..i + 4]).unwrap());
                }
                if actual.iter().zip(probes).all(|(pixel, (_, _, expected))| {
                    pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(*b) <= 3)
                }) {
                    // Correct pixels alone would also pass with a separate bind group per draw.
                    let bindings = self
                        .app
                        .sub_app(RenderApp)
                        .world()
                        .resource::<RenderMaterialBindings>();
                    let group = bindings[&materials[0].id().untyped()].group;
                    let mut slots = std::collections::HashSet::new();
                    for material in materials {
                        let binding = &bindings[&material.id().untyped()];
                        assert_eq!(binding.group, group);
                        assert!(slots.insert(binding.slot.0), "aliased material slots");
                    }
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("expected {probes:?}, got {actual:?}");
    }
}

// Both upstream shaders use the same bindings but address the table via different
// per-instance slot fields in the 3D and 2D mesh buffers.
#[derive(Asset, TypePath, Clone, AsBindGroup)]
#[uniform(0, Tint, binding_array(10))]
#[bindless(limit(16))]
struct Textured {
    tint: LinearRgba,
    #[texture(1)]
    #[sampler(2)]
    image: Handle<Image>,
}

#[derive(ShaderType)]
struct Tint {
    color: LinearRgba,
}

impl From<&Textured> for Tint {
    fn from(value: &Textured) -> Self {
        Self { color: value.tint }
    }
}

impl Material for Textured {
    fn fragment_shader() -> ShaderRef {
        "shaders/bindless_material.wesl".into()
    }
}

impl Material2d for Textured {
    fn fragment_shader() -> ShaderRef {
        "shaders/custom_material_2d_bindless.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Mask(0.5)
    }
}

#[test]
#[ignore = "requires headless Vulkan/lavapipe and the Bevy example shaders"]
fn shader_material_bindless() {
    let mut scene = Scene::new(MaterialPlugin::<Textured>::default(), true);
    let materials = [
        (YELLOW, LinearRgba::new(1., 0., 1., 1.)),
        (CYAN, LinearRgba::new(1., 1., 0., 1.)),
        (MAGENTA, LinearRgba::new(0., 1., 1., 1.)),
    ]
    .map(|(color, tint)| {
        let image = scene.image(color);
        scene.add(Textured { image, tint })
    });
    let mesh = scene.add(Mesh::from(Cuboid::new(32., 32., 8.)));
    // Draw in a different order from creation and reuse the blue material.
    for (x, y, index) in [
        (-32., 32., 2),
        (32., 32., 0),
        (-32., -32., 1),
        (32., -32., 2),
    ] {
        scene.app.world_mut().spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(materials[index].clone()),
            Transform::from_xyz(x, y, 0.),
        ));
    }
    scene.check(
        &materials,
        &[
            (32, 32, BLUE),
            (96, 32, RED),
            (32, 96, GREEN),
            (96, 96, BLUE),
        ],
    );
}

#[derive(Asset, Clone, Reflect, AsBindGroup)]
#[data(50, Tint, binding_array(101))]
// The limit counts resources, not materials. Use the upstream slab size:
// StandardMaterial plus the extension can exhaust 16 slots before draw three.
#[bindless(index_table(range(50..53), binding(100)))]
struct Modulate {
    tint: LinearRgba,
    #[texture(51)]
    #[sampler(52)]
    mask: Handle<Image>,
}

impl From<&Modulate> for Tint {
    fn from(value: &Modulate) -> Self {
        Self { color: value.tint }
    }
}

impl MaterialExtension for Modulate {
    fn fragment_shader() -> ShaderRef {
        "shaders/extended_material_bindless.wesl".into()
    }
}

#[test]
#[ignore = "requires headless Vulkan/lavapipe and the Bevy example shaders"]
fn extended_material_bindless() {
    type Extended = ExtendedMaterial<StandardMaterial, Modulate>;
    let mut scene = Scene::new(MaterialPlugin::<Extended>::default(), true);
    // The example always calls apply_pbr_lighting. Saturate the diffuse term
    // under neutral light and disable specular so the channel tests stay exact.
    scene.app.insert_resource(GlobalAmbientLight {
        brightness: 5000.,
        ..default()
    });
    let mesh = scene.add(Mesh::from(Rectangle::new(32., 64.)));
    let mut materials = Vec::new();
    // Each result requires the intersection of two different color channels:
    // base × mask, mask × extension tint, then base × extension tint.
    for (x, base, mask, tint) in [
        (-40., YELLOW, MAGENTA, WHITE),
        (0., WHITE, CYAN, YELLOW),
        (40., MAGENTA, WHITE, CYAN),
    ] {
        let mask = scene.image(mask);
        let material = scene.add(Extended {
            base: StandardMaterial {
                base_color: Color::srgba_u8(base[0], base[1], base[2], 255),
                reflectance: 0.,
                ..default()
            },
            extension: Modulate {
                mask,
                tint: Color::srgba_u8(tint[0], tint[1], tint[2], 255).to_linear(),
            },
        });
        scene.app.world_mut().spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_xyz(x, 0., 0.),
        ));
        materials.push(material);
    }
    scene.check(
        &materials,
        &[(24, 64, RED), (64, 64, GREEN), (104, 64, BLUE)],
    );
}

#[test]
#[ignore = "requires headless Vulkan/lavapipe and the Bevy example shaders"]
fn shader_material_2d_bindless() {
    let mut scene = Scene::new(Material2dPlugin::<Textured>::default(), false);
    let mesh = scene.add(Mesh::from(Rectangle::new(48., 48.)));
    let mut materials = Vec::new();
    // Two images shared by four slots. Probe each half of each quad so neither
    // an instance-order mixup nor a tint-only implementation can pass.
    let [a, b] = [
        ([RED, GREEN], ImageSampler::nearest()),
        ([BLUE, YELLOW], ImageSampler::linear()),
    ]
    .map(|(pixels, sampler)| {
        let mut image = Image::new(
            Extent3d {
                width: 2,
                ..default()
            },
            TextureDimension::D2,
            pixels.concat(),
            TextureFormat::Rgba8UnormSrgb,
            default(),
        );
        image.sampler = sampler;
        scene.add(image)
    });
    for (x, y, image, tint) in [
        (32., -32., b.clone(), LinearRgba::WHITE),
        (-32., 32., a.clone(), LinearRgba::WHITE),
        (32., 32., b, LinearRgba::new(0., 1., 1., 1.)),
        (-32., -32., a, LinearRgba::GREEN),
    ] {
        let material = scene.add(Textured { image, tint });
        scene.app.world_mut().spawn((
            Mesh2d(mesh.clone()),
            MeshMaterial2d(material.clone()),
            Transform::from_xyz(x, y, 0.),
        ));
        materials.push(material);
    }
    scene.check(
        &materials,
        &[
            (20, 32, RED),
            (44, 32, GREEN),
            (80, 32, BLUE),
            (112, 32, GREEN),
            (20, 96, [0, 0, 0, 255]),
            (44, 96, GREEN),
            (80, 96, BLUE),
            (112, 96, YELLOW),
            // Half a pixel left of center: nearest stays red, linear blends
            // 23/48 yellow with 25/48 blue before conversion to sRGB.
            (31, 32, RED),
            (95, 96, [184, 184, 191, 255]),
        ],
    );
}
