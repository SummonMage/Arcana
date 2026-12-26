//! Windowless, software Vulkan pixel tests for the Bevy material examples.
#![cfg(feature = "sky")]

use bevy::{
    camera::{RenderTarget, ScalingMode},
    core_pipeline::{
        fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin},
        prepass::{DepthPrepass, MotionVectorPrepass, NormalPrepass},
        tonemapping::Tonemapping,
    },
    ecs::system::{SystemParamItem, SystemState, lifetimeless::SRes},
    mesh::{MeshVertexAttribute, MeshVertexBufferLayoutRef},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::{
        RenderApp, RenderPlugin,
        extract_component::ExtractComponent,
        gpu_readback::{Readback, ReadbackComplete},
        material_bind_groups::FallbackBuffer,
        pipelined_rendering::PipelinedRenderingPlugin,
        render_asset::RenderAssets,
        render_resource::{binding_types::{sampler, texture_2d}, *},
        renderer::{RenderAdapterInfo, RenderDevice},
        settings::{Backends, WgpuSettings},
        storage::GpuShaderBuffer,
        texture::{FallbackImage, GpuImage},
    },
    shader::ShaderRef,
    window::ExitCondition,
    winit::WinitPlugin,
};
use std::{num::NonZeroU32, path::PathBuf, sync::mpsc, time::{Duration, Instant}};

type Pixel = [u8; 4];
const BLACK: Pixel = [0, 0, 0, 255];
const WHITE: Pixel = [255; 4];
const RED: Pixel = [255, 0, 0, 255];
const GREEN: Pixel = [0, 255, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];

struct Scene {
    app: App,
    camera: Entity,
    frames: mpsc::Receiver<Vec<u8>>,
}

impl Scene {
    fn new<M>(plugins: impl bevy::app::Plugins<M>, shaders: &[&str], is_3d: bool) -> Self {
        let root = std::env::var_os("BEVY_ROOT").map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../bevy")
        });
        let assets = root.join("assets");
        for shader in shaders {
            let path = assets.join("shaders").join(format!("{shader}.wesl"));
            assert!(path.is_file(), "missing {} (set BEVY_ROOT)", path.display());
        }
        let mut app = App::new();
        app.add_plugins(DefaultPlugins
            .set(AssetPlugin { file_path: assets.to_str().unwrap().into(), ..default() })
            .set(WindowPlugin { primary_window: None, exit_condition: ExitCondition::DontExit, ..default() })
            .set(RenderPlugin {
                render_creation: WgpuSettings {
                    backends: Some(Backends::VULKAN),
                    force_fallback_adapter: std::env::var_os("ARCANA_TEST_HARDWARE").is_none(),
                    ..default()
                }.into(),
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<WinitPlugin>()
            .disable::<bevy::gilrs::GilrsPlugin>()
            .disable::<bevy::audio::AudioPlugin>()
            .disable::<PipelinedRenderingPlugin>()
            .disable::<bevy::log::LogPlugin>())
            .add_plugins(plugins);
        app.finish();
        app.cleanup();
        let adapter = app.sub_app(RenderApp).world().resource::<RenderAdapterInfo>();
        assert_eq!(adapter.device_type == wgpu::DeviceType::Cpu,
                   std::env::var_os("ARCANA_TEST_HARDWARE").is_none());
        let world = app.world_mut();
        // A complete row is two WGPU copy alignments, so readback needs no depadding.
        let mut image = Image::new_target_texture(128, 128, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(image);
        let (tx, frames) = mpsc::channel();
        world.spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
            tx.send(event.data.clone()).unwrap();
        });
        let mut camera = world.spawn((
            RenderTarget::Image(target.into()),
            Camera { clear_color: Color::BLACK.into(), ..default() },
            Msaa::Off,
            Tonemapping::None,
        ));
        if is_3d {
            camera.insert((
                Camera3d::default(),
                Transform::from_xyz(0., 0., 3.),
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::FixedVertical { viewport_height: 2. },
                    ..OrthographicProjection::default_3d()
                }),
            ));
        } else {
            camera.insert(Camera2d);
        }
        let camera = camera.id();
        Self { app, camera, frames }
    }

    fn add<A: Asset>(&mut self, asset: A) -> Handle<A> {
        self.app.world_mut().resource_mut::<Assets<A>>().add(asset)
    }

    fn quad<M: Material>(&mut self, material: M) -> (Entity, Handle<M>) {
        let material = self.add(material);
        let mesh = self.add(Mesh::from(Rectangle::new(2., 2.)));
        let id = self.app.world_mut().spawn((Mesh3d(mesh), MeshMaterial3d(material.clone()))).id();
        (id, material)
    }

    fn replace<A: Asset>(&mut self, handle: &Handle<A>, value: A) {
        *self.app.world_mut().resource_mut::<Assets<A>>().get_mut(handle).unwrap() = value;
    }

    // Check all probes on the same completed frame, allowing for asynchronous
    // shader loading, image preparation and frames already in flight.
    fn expect(&mut self, probes: &[(usize, usize, Pixel)]) {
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
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("expected {probes:?}, got {actual:?}");
    }
}

fn solid(color: Pixel) -> Image {
    Image::new_fill(Extent3d::default(), TextureDimension::D2, &color, TextureFormat::Rgba8UnormSrgb, default())
}

#[derive(Component, ExtractComponent, Clone, Copy, ShaderType, Default)]
#[extract_app(RenderApp)]
struct Fringe {
    intensity: f32,
}

impl FullscreenMaterial for Fringe {
    fn fragment_shader() -> ShaderRef {
        "shaders/fullscreen_effect.wesl".into()
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct OptionalTextures {
    #[texture(0, dimension = "1d")]
    #[sampler(1)]
    line: Option<Handle<Image>>,
    #[texture(2)]
    #[sampler(3)]
    plane: Option<Handle<Image>>,
    #[texture(4, dimension = "2d_array")]
    #[sampler(5)]
    layers: Option<Handle<Image>>,
    #[texture(6, dimension = "cube")]
    #[sampler(7)]
    cube: Option<Handle<Image>>,
    #[texture(8, dimension = "cube_array")]
    #[sampler(9)]
    cubes: Option<Handle<Image>>,
    #[texture(10, dimension = "3d")]
    #[sampler(11)]
    volume: Option<Handle<Image>>,
}

impl Material for OptionalTextures {
    fn fragment_shader() -> ShaderRef {
        "shaders/fallback_image_test.wesl".into()
    }
}

#[test]
#[ignore = "requires Bevy example shaders and lavapipe"]
fn fallback_image() {
    let mut scene = Scene::new(MaterialPlugin::<OptionalTextures>::default(), &["fallback_image_test"], true);
    let missing = OptionalTextures {
        line: None, plane: None, layers: None, cube: None, cubes: None, volume: None,
    };
    let (_, handle) = scene.quad(missing.clone());
    // The example's fragment function has no color output. Inspect the
    // resources prepared for each dimension rather than guessing a color.
    let green = scene.add(solid(GREEN));
    let supplied = OptionalTextures { plane: Some(green.clone()), ..missing.clone() };
    scene.replace(&handle, supplied.clone());
    let deadline = Instant::now() + Duration::from_secs(10);
    while scene.app.sub_app(RenderApp).world().resource::<RenderAssets<GpuImage>>().get(&green).is_none() {
        assert!(Instant::now() < deadline, "texture never prepared");
        scene.app.update();
    }
    let world = scene.app.sub_app_mut(RenderApp).world_mut();
    let mut state = SystemState::<<OptionalTextures as AsBindGroup>::Param>::new(world);
    let mut params = state.get(world).unwrap();
    let device = world.resource::<RenderDevice>();
    let layout = OptionalTextures::bind_group_layout(device);
    for material in [missing, supplied] {
        let mut builder = BindGroupBuilder::default();
        material.build_bind_group(&layout, device, &mut params, false, &mut builder).unwrap();
        use TextureViewDimension::*;
        for (i, dimension) in [D1, D2, D2Array, Cube, CubeArray, D3].into_iter().enumerate() {
            let expected = if dimension == D2 && material.plane.is_some() {
                params.0.get(&green).unwrap()
            } else {
                params.1.get(dimension)
            };
            let binding = |n| &builder.binding_resources.0.iter().find(|(index, _)| *index == n).unwrap().1;
            let slot = 2 * i as u32;
            assert!(matches!(binding(slot), UnpreparedBindingResource::TextureView(d, view)
                if *d == dimension && view.id() == expected.texture_view.id()));
            assert!(matches!(binding(slot + 1), UnpreparedBindingResource::Sampler(_, sampler)
                if sampler.id() == expected.sampler.id()));
        }
    }
}

#[test]
#[ignore = "requires Bevy example shaders and lavapipe"]
fn fullscreen_material() {
    let mut scene = Scene::new(FullscreenMaterialPlugin::<Fringe>::default(), &["fullscreen_effect"], true);
    let (quad, _) = scene.quad(StandardMaterial { unlit: true, ..default() });
    scene.app.world_mut().entity_mut(quad).insert(Transform::from_scale(Vec3::splat(0.5)));
    scene.expect(&[(40, 64, WHITE), (20, 64, BLACK)]);
    // Red shifts up-right, green left, blue down.
    scene.app.world_mut().entity_mut(scene.camera).insert(Fringe { intensity: 0.125 });
    scene.expect(&[(40, 64, [255, 0, 255, 255]), (88, 64, [0, 255, 255, 255]), (64, 88, [255, 255, 0, 255])]);
    scene.app.world_mut().entity_mut(scene.camera).remove::<Fringe>();
    scene.expect(&[(40, 64, WHITE), (88, 64, WHITE)]);
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Slider {
    #[uniform(0)]
    color: Vec4,
    #[uniform(1)]
    slider: Vec4,
    #[texture(2)]
    #[sampler(3)]
    texture: Handle<Image>,
    #[uniform(4)]
    border: Vec4,
}

impl UiMaterial for Slider {
    fn fragment_shader() -> ShaderRef {
        "shaders/custom_ui_material.wesl".into()
    }
}

#[test]
#[ignore = "requires Bevy example shaders and lavapipe"]
fn ui_material() {
    let mut scene = Scene::new(UiMaterialPlugin::<Slider>::default(), &["custom_ui_material"], false);
    let slider = Slider {
        color: Vec4::ONE, slider: Vec4::splat(0.5), texture: scene.add(solid(RED)), border: Vec4::new(0., 1., 0., 1.),
    };
    let handle = scene.add(slider.clone());
    scene.app.world_mut().spawn((
        Node { width: px(128.), height: px(128.), border: UiRect::all(px(8.)), ..default() },
        MaterialNode(handle.clone()),
        UiTargetCamera(scene.camera),
    ));
    scene.expect(&[(3, 64, GREEN), (32, 64, RED), (96, 64, BLACK)]);
    scene.replace(&handle, Slider { slider: Vec4::ONE, ..slider });
    scene.expect(&[(3, 64, GREEN), (96, 64, RED)]);
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Dissolve {
    #[uniform(20)]
    edge: LinearRgba,
    #[uniform(20)]
    amount: f32,
    #[uniform(20)]
    width: f32,
}

impl MaterialExtension2d for Dissolve {
    fn fragment_shader() -> Option<ShaderRef> {
        Some("shaders/sprite_material.wesl".into())
    }
}

#[test]
#[ignore = "requires Bevy example shaders and lavapipe"]
fn sprite_material() {
    let mut scene = Scene::new(SpriteMaterialPlugin::<Dissolve>::default(), &["sprite_material"], false);
    let visible = Dissolve { edge: LinearRgba::RED, amount: 0., width: 0.1 };
    let handle = scene.add(visible.clone());
    scene.app.world_mut().spawn((
        Sprite::from_color(Color::srgb(0., 1., 0.), Vec2::splat(80.)),
        SpriteMaterial(handle.clone()),
    ));
    scene.expect(&[(50, 60, GREEN), (84, 70, GREEN), (8, 8, BLACK)]);
    scene.replace(&handle, Dissolve { amount: 1., ..visible.clone() });
    scene.expect(&[(50, 60, BLACK), (84, 70, BLACK)]);
    scene.replace(&handle, visible);
    scene.expect(&[(50, 60, GREEN), (84, 70, GREEN)]);
}

const BLEND: MeshVertexAttribute =
    MeshVertexAttribute::new("BlendColor", 988540917, VertexFormat::Float32x4);

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct VertexBlend {
    #[uniform(0)]
    color: LinearRgba,
}

impl Material for VertexBlend {
    fn vertex_shader() -> ShaderRef {
        "shaders/custom_vertex_attribute.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        Self::vertex_shader()
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            BLEND.at_shader_location(1),
        ])?];
        Ok(())
    }
}

#[test]
#[ignore = "requires Bevy example shaders and lavapipe"]
fn custom_vertex_attribute() {
    let mut scene = Scene::new(MaterialPlugin::<VertexBlend>::default(), &["custom_vertex_attribute"], true);
    let mut mesh = Mesh::from(Rectangle::new(2., 2.));
    let colors = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap()
        .iter().map(|&[x, _, _]| [0.5 - x * 0.5, 1., 0.5 + x * 0.5, 1.]).collect::<Vec<_>>();
    mesh.insert_attribute(BLEND, colors);
    let mesh = scene.add(mesh);
    let handle = scene.add(VertexBlend { color: LinearRgba::WHITE });
    scene.app.world_mut().spawn((Mesh3d(mesh), MeshMaterial3d(handle.clone())));
    scene.expect(&[(32, 64, [224, 255, 138, 255]), (96, 64, [136, 255, 225, 255])]);
    scene.replace(&handle, VertexBlend { color: LinearRgba::RED });
    scene.expect(&[(32, 64, [224, 0, 0, 255]), (96, 64, [136, 0, 0, 255])]);
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Steps {
    #[uniform(100)]
    count: u32,
}

impl MaterialExtension for Steps {
    fn fragment_shader() -> ShaderRef {
        "shaders/extended_material.wesl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        Self::fragment_shader()
    }
}

#[test]
#[ignore = "requires Bevy example shaders and lavapipe"]
fn extended_material() {
    type Quantized = ExtendedMaterial<StandardMaterial, Steps>;
    let mut scene = Scene::new(MaterialPlugin::<Quantized>::default(), &["extended_material"], true);
    let material = Quantized {
        base: StandardMaterial {
            base_color: Color::BLACK,
            emissive: LinearRgba::rgb(0.16, 0.32, 0.48),
            reflectance: 0.,
            ..default()
        },
        extension: Steps { count: 4 },
    };
    let (_, handle) = scene.quad(material.clone());
    // floor(emission * steps) / steps * 2, followed by linear-to-sRGB.
    scene.expect(&[(64, 64, [0, 188, 188, 255])]);
    scene.replace(&handle, Quantized { extension: Steps { count: 8 }, ..material });
    scene.expect(&[(64, 64, [137, 188, 225, 255])]);
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct Prepass {
    #[uniform(0)]
    modes: UVec4,
    #[uniform(0)]
    padding: u32,
}

impl Prepass {
    fn show(modes: UVec4) -> Self {
        Self { modes, padding: 0 }
    }
}

impl Material for Prepass {
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn fragment_shader() -> ShaderRef {
        "shaders/show_prepass.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }
}

#[test]
#[ignore = "requires Bevy example shaders and lavapipe"]
fn shader_prepass() {
    let mut scene = Scene::new(MaterialPlugin::<Prepass>::default(), &["show_prepass"], true);
    scene.app.world_mut().entity_mut(scene.camera).insert((DepthPrepass, NormalPrepass, MotionVectorPrepass));
    scene.quad(StandardMaterial { base_color: Color::srgb(1., 0., 0.), unlit: true, ..default() });
    let (overlay, handle) = scene.quad(Prepass::show(UVec4::ZERO));
    scene.app.world_mut().entity_mut(overlay).insert(Transform::from_xyz(0., 0., 1.));
    scene.expect(&[(64, 64, RED)]);
    scene.replace(&handle, Prepass::show(UVec4::Y));
    scene.expect(&[(64, 64, BLUE)]);
    scene.replace(&handle, Prepass::show(UVec4::X));
    scene.expect(&[(64, 64, WHITE)]);
    scene.replace(&handle, Prepass::show(UVec4::Z));
    scene.expect(&[(64, 64, BLACK)]);
}

#[derive(Asset, TypePath, Clone)]
struct Tiles(Vec<Handle<Image>>);

impl Material for Tiles {
    fn fragment_shader() -> ShaderRef {
        "shaders/texture_binding_array.wesl".into()
    }
}

impl AsBindGroup for Tiles {
    type Data = ();
    type Param = (SRes<RenderAssets<GpuImage>>, SRes<FallbackImage>);

    fn bind_group_data(&self) -> Self::Data {}

    fn build_bind_group(
        &self,
        _: &BindGroupLayout,
        _: &RenderDevice,
        _: &mut SystemParamItem<'_, '_, Self::Param>,
        _: bool,
        _: &mut BindGroupBuilder,
    ) -> Result<(), AsBindGroupError> {
        Err(AsBindGroupError::CreateBindGroupDirectly)
    }

    fn as_bind_group(
        &self,
        layout: &BindGroupLayoutDescriptor,
        device: &RenderDevice,
        pipelines: &PipelineCache,
        _: &FallbackBuffer,
        _: &RenderAssets<GpuShaderBuffer>,
        (images, fallback): &mut SystemParamItem<'_, '_, Self::Param>,
    ) -> Result<PreparedBindGroup, AsBindGroupError> {
        let mut views = [&*fallback.d2.texture_view; 16];
        for (slot, handle) in views.iter_mut().zip(&self.0) {
            *slot = &images.get(handle).ok_or(AsBindGroupError::RetryNextUpdate)?.texture_view;
        }
        let bind_group = device.create_bind_group(
            Self::label(), &pipelines.get_bind_group_layout(layout), &BindGroupEntries::sequential((&views[..], &fallback.d2.sampler)),
        );
        Ok(PreparedBindGroup { bindings: BindingResources::default(), bind_group })
    }

    fn bind_group_layout_entries(_: &RenderDevice, _: bool) -> Vec<BindGroupLayoutEntry> {
        BindGroupLayoutEntries::with_indices(ShaderStages::FRAGMENT, (
            (0, texture_2d(TextureSampleType::Float { filterable: true }).count(NonZeroU32::new(16).unwrap())),
            (1, sampler(SamplerBindingType::Filtering)),
        )).to_vec()
    }

    fn label() -> &'static str {
        "tile_array"
    }
}

#[test]
#[ignore = "requires Bevy example shaders and lavapipe"]
fn texture_binding_array() {
    let mut scene = Scene::new(MaterialPlugin::<Tiles>::default(), &["texture_binding_array"], true);
    let red = scene.add(solid(RED));
    let green = scene.add(solid(GREEN));
    let blue = scene.add(solid(BLUE));
    let (_, handle) = scene.quad(Tiles(vec![red.clone(), green.clone(), red.clone(), red.clone(), blue.clone()]));
    scene.expect(&[(16, 16, RED), (48, 16, GREEN), (16, 48, BLUE), (112, 112, WHITE)]);
    let mut tiles = vec![green; 16];
    tiles[15] = blue;
    scene.replace(&handle, Tiles(tiles));
    scene.expect(&[(16, 16, GREEN), (16, 48, GREEN), (112, 112, BLUE)]);
}
