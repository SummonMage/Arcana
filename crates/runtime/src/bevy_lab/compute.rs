//! Scene-owned compute inputs. Only the pipelines survive a scene change.
use crate::bevy_controls::ControlsBlocked;
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::{NoFrustumCulling, RenderLayers},
    core_pipeline::schedule::camera_driver,
    image::ImageSampler,
    mesh::Indices,
    prelude::*,
    render::{
        RenderApp,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        gpu_readback::{Readback, ReadbackComplete, ReadbackOnce},
        mesh::allocator::MeshAllocator,
        render_asset::RenderAssets,
        render_resource::{binding_types::*, *},
        renderer::{RenderContext, RenderDevice, RenderGraph},
        storage::{GpuShaderBuffer, ShaderBuffer},
        texture::{FallbackImage, GpuImage},
    },
};

const GRID: u32 = 96;
const VERTICES: u32 = GRID * GRID;
const STRIDE: u64 = 24; // Float32x3 position and normal
const INDEX_BYTES: u64 = VERTICES as u64 * 6 * 4;
const LAYER: usize = 26;

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
enum Work {
    Life(Handle<Image>, Handle<Image>),
    Read(Handle<ShaderBuffer>, Handle<Image>),
    Mesh(Handle<Mesh>, Handle<ShaderBuffer>, Handle<ShaderBuffer>),
    Fallback(Handle<Image>),
}

#[derive(Resource)]
struct Programs([Handle<Shader>; 4]);

pub(super) fn plugin(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    let Some(mut assets) = app.world_mut().get_resource_mut::<Assets<Shader>>() else {
        return;
    };
    let programs = Programs([
        assets.add(Shader::from_wgsl(include_str!("compute/life.wgsl"), "lab/life.wgsl")),
        assets.add(Shader::from_wgsl(include_str!("compute/read.wgsl"), "lab/read.wgsl")),
        assets.add(Shader::from_wgsl(include_str!("compute/mesh.wgsl"), "lab/mesh.wgsl")),
        assets.add(Shader::from_wgsl(include_str!("compute/fallback.wgsl"), "lab/fallback.wgsl")),
    ]);
    app.add_plugins(ExtractComponentPlugin::<Work>::default())
        .add_systems(Update, (rotate, snapshot));
    app.sub_app_mut(RenderApp)
        .insert_resource(programs)
        .add_systems(RenderGraph, dispatch.before(camera_driver));
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let setup = match id {
        "compute_shader_game_of_life" => life,
        "gpu_readback" => readback,
        "compute_mesh" => mesh,
        "fallback_image" => fallback,
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_ok() && world.contains_resource::<RenderDevice>() {
            setup(world, root);
        }
    });
    true
}

fn surface(width: u32, height: u32, format: TextureFormat) -> Image {
    let mut image = Image::new_uninit(
        Extent3d { width, height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |= TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC;
    image.sampler = ImageSampler::nearest();
    image
}

fn display(world: &mut World, root: Entity, image: Handle<Image>, work: Work) {
    world.spawn((
        ChildOf(root),
        ImageNode::new(image),
        Node { width: percent(100), height: percent(100), ..default() },
        work,
    ));
}

fn life(world: &mut World, root: Entity) {
    let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else { return };
    let mut seed = surface(256, 144, TextureFormat::Rgba8Unorm);
    let next = images.add(seed.clone());
    let mut rng = 0x519f_32c1u32;
    seed.data = Some((0..256 * 144).flat_map(|_| {
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        if rng >> 30 == 0 { [80, 255, 190, 255] } else { [4, 8, 24, 255] }
    }).collect());
    let cells = images.add(seed);
    display(world, root, cells.clone(), Work::Life(cells, next));
}

fn fallback(world: &mut World, root: Entity) {
    let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else { return };
    let image = images.add(surface(768, 432, TextureFormat::Rgba8Unorm));
    display(world, root, image.clone(), Work::Fallback(image));
}

#[derive(Component)]
struct Row(&'static str);

fn readback(world: &mut World, root: Entity) {
    let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else { return };
    let image = images.add(surface(16, 1, TextureFormat::R32Uint));
    let Some(mut buffers) = world.get_resource_mut::<Assets<ShaderBuffer>>() else { return };
    let buffer = buffers.add(ShaderBuffer::from(vec![0u32; 16]));
    world.spawn((ChildOf(root), Work::Read(buffer.clone(), image.clone())))
        .observe(show_readback);
    for (i, (label, read)) in [
        ("Buffer", Readback::buffer(buffer.clone())),
        ("Bytes 16..48", Readback::buffer_range(buffer, 16, 32)),
        ("Texture", Readback::texture(image)),
    ].into_iter().enumerate() {
        world.spawn((ChildOf(root), read, readback_row(label, i)))
            .observe(show_readback);
    }
}

fn readback_row(label: &'static str, index: usize) -> impl Bundle {
    (
        Row(label),
        Text::new(format!("{label} · awaiting GPU")),
        TextFont { font_size: FontSize::Px(19.), ..default() },
        BackgroundColor(Color::srgb(0.03, 0.06, 0.12)),
        Node {
            position_type: PositionType::Absolute,
            left: percent(6),
            top: percent(25. + index as f32 * 20.),
            width: percent(88),
            padding: UiRect::all(px(12)),
            ..default()
        },
    )
}

fn snapshot(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    blocked: Option<Res<ControlsBlocked>>,
    jobs: Query<(Entity, &Work)>,
    mut commands: Commands,
) {
    if blocked.is_some_and(|b| b.0) || !keys.is_some_and(|k| k.just_pressed(KeyCode::Space)) {
        return;
    }
    for (entity, job) in &jobs {
        if let Work::Read(buffer, _) = job {
            // Bevy removes the one-shot request after extraction. Keep its result
            // on this scene's job while the three live rows continue updating.
            commands.entity(entity).insert((
                ReadbackOnce::buffer(buffer.clone()),
                readback_row("Buffer (once)", 3),
            ));
        }
    }
}

fn show_readback(event: On<ReadbackComplete>, mut rows: Query<(&Row, &mut Text)>) {
    if let Ok((label, mut text)) = rows.get_mut(event.entity) {
        // A texture row can include alignment padding after the 16 texels.
        let values = event.data.chunks_exact(4).take(16)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]).to_string())
            .collect::<Vec<_>>();
        text.0 = format!("{}\n{}", label.0, values.join("   "));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::gpu_readback::GpuReadbackPlugin;

    #[test]
    fn space_snapshots_the_live_buffer_once_unless_controls_are_blocked() {
        let mut app = App::new();
        app.add_plugins(GpuReadbackPlugin::default())
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<ShaderBuffer>>()
            .add_systems(Update, snapshot);
        let world = app.world_mut();
        let root = world.spawn_empty().id();
        readback(world, root);
        let (job, Work::Read(buffer, _)) = world.query::<(Entity, &Work)>().single(world).unwrap()
        else {
            panic!("expected readback job");
        };
        let buffer_id = buffer.id();
        let mut requests = world.query::<&Readback>();
        assert_eq!(requests.iter(world).count(), 3);

        let mut keys = ButtonInput::default();
        keys.press(KeyCode::Space);
        app.insert_resource(keys)
            .insert_resource(ControlsBlocked(true));
        app.update();
        assert!(app.world().get::<Readback>(job).is_none());
        app.insert_resource(ControlsBlocked(false));
        app.update();
        assert!(app.world().get::<ReadbackOnce>(job).is_some());
        assert!(matches!(
            app.world().get::<Readback>(job),
            Some(Readback::Buffer { buffer, start_offset_and_size: None }) if buffer.id() == buffer_id
        ));

        // The GPU result arrives after the one-shot components are removed.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.update();
        assert_eq!(requests.iter(app.world()).count(), 3);
        app.world_mut().trigger(ReadbackComplete {
            entity: job,
            data: 42u32.to_le_bytes().to_vec(),
        });
        app.update();
        assert_eq!(app.world().get::<Text>(job).unwrap().0, "Buffer (once)\n42");
        app.world_mut().despawn(root);
        assert!(app.world().get_entity(job).is_err());
        assert_eq!(requests.iter(app.world()).count(), 0);
    }
}

fn mesh(world: &mut World, root: Entity) {
    let Some(mut buffers) = world.get_resource_mut::<Assets<ShaderBuffer>>() else { return };
    let vertices = buffers.add(ShaderBuffer::with_size(VERTICES as u64 * STRIDE, RenderAssetUsages::RENDER_WORLD));
    let indices = buffers.add(ShaderBuffer::with_size(INDEX_BYTES, RenderAssetUsages::RENDER_WORLD));
    let Some(mut meshes) = world.get_resource_mut::<Assets<Mesh>>() else { return };
    let mut geometry = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    geometry.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0f32; 3]; VERTICES as usize]);
    geometry.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0f32; 3]; VERTICES as usize]);
    geometry.insert_indices(Indices::U32(vec![0; VERTICES as usize * 6]));
    let handle = meshes.add(geometry);
    let Some(mut materials) = world.get_resource_mut::<Assets<StandardMaterial>>() else { return };
    let material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.78, 0.93),
        perceptual_roughness: 0.34,
        ..default()
    });
    world.spawn((
        ChildOf(root), RenderLayers::layer(LAYER), Mesh3d(handle.clone()),
        MeshMaterial3d(material), NoFrustumCulling, Work::Mesh(handle, vertices, indices),
    ));
    world.spawn((
        ChildOf(root), RenderLayers::layer(LAYER), Camera3d::default(),
        Camera { order: 8, ..default() },
        Transform::from_xyz(0., 2.4, 4.3).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    world.spawn((
        ChildOf(root), RenderLayers::layer(LAYER), DirectionalLight::default(),
        Transform::from_xyz(-2., 4., 3.).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn rotate(time: Res<Time>, mut meshes: Query<&mut Transform, (With<Work>, With<Mesh3d>)>) {
    for mut transform in &mut meshes {
        transform.rotate_local_x(time.delta_secs() * 0.38);
        transform.rotate_local_y(time.delta_secs() * 0.53);
    }
}

struct Pipeline {
    layout: BindGroupLayoutDescriptor,
    id: CachedComputePipelineId,
}

impl Work {
    fn index(&self) -> usize {
        match self {
            Self::Life(..) => 0,
            Self::Read(..) => 1,
            Self::Mesh(..) => 2,
            Self::Fallback(..) => 3,
        }
    }

    fn pipeline(&self, cache: &PipelineCache, programs: &Programs) -> Pipeline {
        let stage = ShaderStages::COMPUTE;
        let float = TextureSampleType::Float { filterable: true };
        let output = texture_storage_2d(TextureFormat::Rgba8Unorm, StorageTextureAccess::WriteOnly);
        let storage = || storage_buffer_sized(false, None);
        let layout = match self {
            Self::Life(..) => BindGroupLayoutDescriptor::new("life",
                &BindGroupLayoutEntries::sequential(stage, (texture_2d(float), output))),
            Self::Read(..) => BindGroupLayoutDescriptor::new("readback",
                &BindGroupLayoutEntries::sequential(stage, (storage(),
                    texture_storage_2d(TextureFormat::R32Uint, StorageTextureAccess::WriteOnly)))),
            Self::Mesh(..) => BindGroupLayoutDescriptor::new("mesh",
                &BindGroupLayoutEntries::sequential(stage, (storage(), storage()))),
            Self::Fallback(..) => BindGroupLayoutDescriptor::new("fallback",
                &BindGroupLayoutEntries::sequential(stage, (
                    texture_1d(float), texture_2d(float), texture_2d_array(float), texture_cube(float),
                    texture_cube_array(float), texture_3d(float), sampler(SamplerBindingType::Filtering), output,
                ))),
        };
        let id = cache.queue_compute_pipeline(ComputePipelineDescriptor {
            layout: vec![layout.clone()],
            shader: programs.0[self.index()].clone(),
            ..default()
        });
        Pipeline { layout, id }
    }
}

fn dispatch(
    jobs: Query<&Work>,
    programs: Res<Programs>,
    mut pipelines: Local<[Option<Pipeline>; 4]>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    images: Res<RenderAssets<GpuImage>>,
    buffers: Option<Res<RenderAssets<GpuShaderBuffer>>>,
    allocator: Option<Res<MeshAllocator>>,
    fallback: Option<Res<FallbackImage>>,
    mut context: RenderContext,
) {
    for job in &jobs {
        let state = pipelines[job.index()].get_or_insert_with(|| job.pipeline(&cache, &programs));
        let Some(pipeline) = cache.get_compute_pipeline(state.id) else { continue };
        let layout = cache.get_bind_group_layout(&state.layout);
        let encoder = context.command_encoder();
        let mut run = |group: BindGroup, x, y| {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(x, y, 1);
        };
        match job {
            Work::Life(a, b) => {
                let (Some(a), Some(b)) = (images.get(a), images.get(b)) else { continue };
                let group = device.create_bind_group(None, &layout,
                    &BindGroupEntries::sequential((&a.texture_view, &b.texture_view)));
                let size = a.texture_descriptor.size;
                run(group, size.width.div_ceil(8), size.height.div_ceil(8));
                encoder.copy_texture_to_texture(b.texture.as_image_copy(), a.texture.as_image_copy(), size);
            }
            Work::Read(buffer, image) => {
                let Some(buffer) = buffers.as_ref().and_then(|b| b.get(buffer)) else { continue };
                let Some(image) = images.get(image) else { continue };
                let group = device.create_bind_group(None, &layout, &BindGroupEntries::sequential((
                    buffer.buffer.as_entire_buffer_binding(), &image.texture_view)));
                run(group, 1, 1);
            }
            Work::Mesh(mesh, vertices, indices) => {
                let (Some(buffers), Some(allocator)) = (&buffers, &allocator) else { continue };
                let (Some(v), Some(i)) = (buffers.get(vertices), buffers.get(indices)) else { continue };
                let (Some(dst_v), Some(dst_i)) = (allocator.mesh_vertex_slice(&mesh.id()),
                    allocator.mesh_index_slice(&mesh.id())) else { continue };
                let group = device.create_bind_group(None, &layout, &BindGroupEntries::sequential((
                    v.buffer.as_entire_buffer_binding(), i.buffer.as_entire_buffer_binding())));
                run(group, GRID.div_ceil(8), GRID.div_ceil(8));
                // Copy only this mesh's ranges. No global STORAGE flag on shared allocator slabs.
                encoder.copy_buffer_to_buffer(&v.buffer, 0, dst_v.buffer,
                    dst_v.range.start as u64 * STRIDE, VERTICES as u64 * STRIDE);
                encoder.copy_buffer_to_buffer(&i.buffer, 0, dst_i.buffer,
                    dst_i.range.start as u64 * 4, INDEX_BYTES);
            }
            Work::Fallback(image) => {
                let (Some(f), Some(out)) = (&fallback, images.get(image)) else { continue };
                let group = device.create_bind_group(None, &layout, &BindGroupEntries::sequential((
                    &f.d1.texture_view, &f.d2.texture_view, &f.d2_array.texture_view,
                    &f.cube.texture_view, &f.cube_array.texture_view, &f.d3.texture_view,
                    &f.d2.sampler, &out.texture_view)));
                let size = out.texture_descriptor.size;
                run(group, size.width.div_ceil(8), size.height.div_ceil(8));
            }
        }
    }
}
