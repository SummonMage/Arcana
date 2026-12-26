//! Implicit-LOD sampling of the large-scenes mipmap generator examples.
#![cfg(feature = "sky")]

mod mipmap_generator {
    use bevy::{
        asset::AssetPlugin,
        camera::RenderTarget,
        core_pipeline::tonemapping::Tonemapping,
        gltf::{Gltf, GltfMaterial},
        image::ImageSampler,
        prelude::*,
        render::{
            RenderApp, RenderPlugin,
            gpu_readback::{Readback, ReadbackComplete},
            pipelined_rendering::PipelinedRenderingPlugin,
            renderer::{RenderAdapterInfo, RenderDevice},
            settings::{Backends, WgpuSettings},
        },
        window::ExitCondition,
        winit::WinitPlugin,
    };
    use std::{
        path::PathBuf,
        sync::mpsc,
        time::{Duration, Instant},
    };
    use wgpu::{Extent3d, TextureDimension, TextureFormat, TextureUsages};

    const SIDE: u32 = 64;

    fn app() -> App {
        let root = std::env::var_os("BEVY_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../bevy"));
        let mut app = App::new();
        let plugins = DefaultPlugins
            .set(AssetPlugin {
                file_path: root.join("assets").to_str().unwrap().into(),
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
            .disable::<bevy::gilrs::GilrsPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<PipelinedRenderingPlugin>()
            .disable::<bevy::log::LogPlugin>();
        app.add_plugins(plugins);
        app.finish();
        app.cleanup();
        let info = app
            .sub_app(RenderApp)
            .world()
            .resource::<RenderAdapterInfo>();
        assert_eq!(info.device_type == wgpu::DeviceType::Cpu,
                   std::env::var_os("ARCANA_TEST_HARDWARE").is_none());
        app
    }

    // Same Julia set and wrapping color ramp as the examples, at test resolution.
    fn julia() -> Image {
        let n = 512;
        let pixels = (0..n * n)
            .flat_map(|i| {
                let mut x = 4. * (i % n) as f32 / (n - 1) as f32 - 2.;
                let mut y = 2. * (i / n) as f32 / (n - 1) as f32 - 1.;
                let mut count = 0u8;
                while count < 255 && x * x + y * y < 4. {
                    (x, y) = (x * x - y * y - 0.8, 2. * x * y + 0.156);
                    count += 1;
                }
                [2, 5, 13, 0].map(|k| 255 - count.wrapping_mul(k))
            })
            .collect();
        Image::new(
            Extent3d {
                width: n,
                height: n,
                ..default()
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            default(),
        )
    }

    // Encode the R channel in BC4's eight-value mode, one 64-bit block per 4x4.
    fn bc4(level: &[u8], width: usize, out: &mut Vec<u8>) {
        for y in (0..width).step_by(4) {
            for x in (0..width).step_by(4) {
                let red: [u8; 16] =
                    std::array::from_fn(|i| level[4 * ((y + i / 4) * width + x + i % 4)]);
                let hi = *red.iter().max().unwrap();
                let lo = *red.iter().min().unwrap();
                out.extend([hi, lo]);
                let span = u64::from(hi - lo).max(1);
                let mut indices = 0u64;
                for (i, r) in red.into_iter().enumerate() {
                    let step = (7 * u64::from(hi - r) + span / 2) / span;
                    let index = match step {
                        0 => 0,
                        7 => 1,
                        s => s + 1,
                    };
                    indices |= index << (3 * i);
                }
                out.extend(&indices.to_le_bytes()[..6]);
            }
        }
    }

    fn sample(mut app: App, mut base: Image, compressed: bool) {
        assert_eq!(base.width(), base.height());
        assert!(base.width().is_power_of_two() && base.width() > SIDE);
        assert_eq!(
            base.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        let mut level = base.clone().try_into_dynamic().unwrap();
        let mut chain = Vec::new();
        let mut expected = Vec::new();
        let mut mips = 0;
        while level.width() >= 4 {
            let width = level.width();
            if width == SIDE {
                expected = level.as_bytes().to_vec();
            }
            if compressed {
                bc4(level.as_bytes(), width as usize, &mut chain);
            } else {
                chain.extend_from_slice(level.as_bytes());
            }
            mips += 1;
            level = level.thumbnail_exact(width / 2, width / 2);
        }
        base.sampler = ImageSampler::linear();
        if compressed {
            base.texture_descriptor.format = TextureFormat::Bc4RUnorm;
            base.data = Some(chain[..(base.width() * base.height() / 2) as usize].to_vec());
            // BC4 is linear R, whereas the readback target is sRGB.
            for rgba in expected.chunks_exact_mut(4) {
                let r = f32::from(rgba[0]) / 255.;
                rgba.copy_from_slice(&Color::linear_rgb(r, 0., 0.).to_srgba().to_u8_array());
            }
        }
        let mut filtered = base.clone();
        filtered.texture_descriptor.mip_level_count = mips;
        filtered.data = Some(chain);

        // Two equal footprints: left samples the mip chain, right has only LOD 0.
        // Integer power-of-two minification puts every fragment at a mip texel center.
        let world = app.world_mut();
        let mut target =
            Image::new_target_texture(2 * SIDE, SIDE, TextureFormat::Rgba8UnormSrgb, None);
        target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(target);
        let (tx, rx) = mpsc::channel();
        world.spawn(Readback::texture(target.clone())).observe(
            move |event: On<ReadbackComplete>| {
                tx.send(event.data.clone()).unwrap();
            },
        );
        world.spawn((
            Camera2d,
            RenderTarget::Image(target.into()),
            Tonemapping::None,
            Msaa::Off,
        ));
        for (image, x) in [(filtered, -0.5), (base, 0.5)] {
            let handle = world.resource_mut::<Assets<Image>>().add(image);
            world.spawn((
                Sprite {
                    image: handle,
                    custom_size: Some(Vec2::splat(SIDE as f32)),
                    ..default()
                },
                Transform::from_xyz(x * SIDE as f32, 0., 0.),
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut errors = [f32::INFINITY; 2];
        while Instant::now() < deadline {
            app.update();
            for frame in rx.try_iter() {
                let row = SIDE as usize * 4;
                assert_eq!(frame.len(), expected.len() * 2);
                errors = [0, row].map(|offset| {
                    let total: u32 = frame
                        .chunks_exact(2 * row)
                        .flat_map(|line| &line[offset..offset + row])
                        .zip(&expected)
                        .map(|(a, b)| u32::from(a.abs_diff(*b)))
                        .sum();
                    total as f32 / expected.len() as f32
                });
                let control_drawn = frame.chunks_exact(2 * row).any(|line| {
                    line[row..]
                        .chunks_exact(4)
                        .any(|p| p != &line[row..row + 4])
                });
                if control_drawn && errors[0] < 1.5 && errors[1] > errors[0] + 0.5 {
                    return;
                }
            }
        }
        panic!("mean byte error against 64x64 mip (chain, base only): {errors:?}");
    }

    #[test]
    #[ignore = "requires Vulkan lavapipe"]
    fn test_image() {
        sample(app(), julia(), false);
    }

    #[test]
    #[ignore = "requires Vulkan lavapipe with BC texture compression"]
    fn test_compression() {
        let app = app();
        let device = app.sub_app(RenderApp).world().resource::<RenderDevice>();
        assert!(
            device
                .features()
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        );
        sample(app, julia(), true);
    }

    #[test]
    #[ignore = "requires Vulkan lavapipe and Bevy FlightHelmet assets"]
    fn load_gltf() {
        let mut app = app();
        let server = app.world().resource::<AssetServer>().clone();
        let handle: Handle<Gltf> = server.load("models/FlightHelmet/FlightHelmet.gltf");
        let deadline = Instant::now() + Duration::from_secs(60);
        while !server.is_loaded_with_dependencies(&handle) {
            app.update();
            assert!(
                Instant::now() < deadline,
                "FlightHelmet: {:?}",
                server.load_state(&handle)
            );
        }
        let gltf = app.world().resource::<Assets<Gltf>>().get(&handle).unwrap();
        let leather = app
            .world()
            .resource::<Assets<GltfMaterial>>()
            .get(&gltf.named_materials["LeatherPartsMat"])
            .unwrap();
        let texture = leather.base_color_texture.as_ref().unwrap();
        let image = app
            .world()
            .resource::<Assets<Image>>()
            .get(texture)
            .unwrap()
            .clone();
        sample(app, image, false);
    }
}
