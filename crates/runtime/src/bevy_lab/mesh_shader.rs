//! One mesh workgroup per kite, or six procedural vertices on ordinary devices.
use bevy::{
    core_pipeline::schedule::camera_driver,
    prelude::*,
    render::{
        RenderApp,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        globals::GlobalsBuffer,
        render_asset::RenderAssets,
        render_resource::*,
        renderer::{RenderContext, RenderDevice, RenderGraph},
        texture::GpuImage,
    },
};

const KITES: u32 = 24;
const FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;

#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
struct Canvas(Handle<Image>);

pub(super) fn plugin(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    app.add_plugins(ExtractComponentPlugin::<Canvas>::default());
    app.sub_app_mut(RenderApp)
        .add_systems(RenderGraph, draw.before(camera_driver));
}

// Inspect the negotiated device, not the adapter. Never change startup requirements.
fn native(device: &RenderDevice) -> bool {
    supports_rosette(device.features(), &device.limits())
}

fn supports_rosette(features: WgpuFeatures, limits: &WgpuLimits) -> bool {
    features.contains(WgpuFeatures::EXPERIMENTAL_MESH_SHADER)
        && limits.max_mesh_workgroup_total_count >= KITES
        && limits.max_mesh_workgroups_per_dimension >= KITES
        && limits.max_mesh_invocations_per_workgroup >= 4
        && limits.max_mesh_invocations_per_dimension >= 4
        && limits.max_mesh_output_vertices >= 4
        && limits.max_mesh_output_primitives >= 2
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    if id != "mesh_shader_intro" {
        return false;
    }
    commands.queue(move |world: &mut World| {
        if !world.entities().contains(root) {
            return;
        }
        let device = world.get_resource::<RenderDevice>().map(native);
        let status = match device {
            Some(true) => "Native mesh shader · 24 workgroups, 4 vertices + 2 triangles each",
            Some(false) => "Mesh shaders unavailable on this device · procedural vertex-index fallback",
            None => "Mesh shaders and vertex-index fallback unavailable · no render device",
        };
        world.spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                left: percent(6),
                bottom: percent(5),
                width: percent(88),
                ..default()
            },
            Text::new(status),
            TextFont::from_font_size(16.),
            TextColor(Color::srgb(0.68, 0.88, 1.0)),
        ));
        let (Some(_), Some(mut images)) = (device, world.get_resource_mut::<Assets<Image>>()) else {
            return;
        };
        let target = images.add(Image::new_target_texture(1024, 640, FORMAT, None));
        world.spawn((
            ChildOf(root),
            Node {
                position_type: PositionType::Absolute,
                left: percent(6),
                top: percent(14),
                width: percent(88),
                height: percent(74),
                ..default()
            },
            ImageNode::new(target.clone()),
            Canvas(target),
        ));
    });
    true
}

fn pipeline(device: &RenderDevice, mesh: bool) -> RenderPipeline {
    // Keep the experimental extension out of modules sent to ordinary devices.
    let source = if mesh {
        concat!(include_str!("mesh_shader/mesh.wgsl"), "\n", include_str!("mesh_shader/kite.wgsl"))
    } else {
        concat!(include_str!("mesh_shader/vertex.wgsl"), "\n", include_str!("mesh_shader/kite.wgsl"))
    };
    let label = Some("Procedural rosette");
    let module = device.create_and_validate_shader_module(ShaderModuleDescriptor {
        label,
        source: ShaderSource::Wgsl(source.into()),
    });
    let fragment = Some(RawFragmentState {
        module: &module,
        entry_point: Some("shade"),
        targets: &[Some(FORMAT.into())],
        compilation_options: default(),
    });
    if mesh {
        device.create_mesh_pipeline(&RawMeshPipelineDescriptor {
            label,
            layout: None,
            task: None,
            mesh: RawMeshState {
                module: &module,
                entry_point: Some("emit"),
                compilation_options: default(),
            },
            fragment,
            primitive: default(),
            depth_stencil: None,
            multisample: default(),
            multiview: None,
            cache: None,
        })
    } else {
        device.create_render_pipeline(&RawRenderPipelineDescriptor {
            label,
            layout: None,
            vertex: RawVertexState {
                module: &module,
                entry_point: Some("expand"),
                buffers: &[],
                compilation_options: default(),
            },
            fragment,
            primitive: default(),
            depth_stencil: None,
            multisample: default(),
            multiview_mask: None,
            cache: None,
        })
    }
}

fn draw(
    canvases: Query<&Canvas>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    globals: Res<GlobalsBuffer>,
    mut cached: Local<Option<RenderPipeline>>,
    mut context: RenderContext,
) {
    if canvases.is_empty() {
        return;
    }
    let Some(time) = globals.buffer.binding() else {
        return;
    };
    let mesh = native(&device);
    let pipeline = cached.get_or_insert_with(|| pipeline(&device, mesh));
    let group = device.create_bind_group(
        "Rosette clock",
        &pipeline.get_bind_group_layout(0).into(),
        &BindGroupEntries::single(time),
    );
    for canvas in &canvases {
        let Some(image) = images.get(&canvas.0) else {
            continue;
        };
        render_rosette(context.command_encoder(), &image.texture_view, pipeline, &group, mesh);
    }
}

fn render_rosette(
    encoder: &mut CommandEncoder,
    view: &TextureView,
    pipeline: &RenderPipeline,
    group: &BindGroup,
    mesh: bool,
) {
    let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
        label: Some("Procedural rosette"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: default(),
        })],
        ..default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &**group, &[]);
    if mesh {
        pass.draw_mesh_tasks(KITES, 1, 1);
    } else {
        pass.draw(0..KITES * 6, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::{
        renderer::{RenderQueue, initialize_renderer},
        settings::{Backends, WgpuSettings},
    };
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn rosette_requires_enabled_mesh_feature_and_all_dispatch_and_output_limits() {
        let feature = WgpuFeatures::EXPERIMENTAL_MESH_SHADER;
        let limits = WgpuLimits {
            max_mesh_workgroup_total_count: KITES,
            max_mesh_workgroups_per_dimension: KITES,
            max_mesh_invocations_per_workgroup: 4,
            max_mesh_invocations_per_dimension: 4,
            max_mesh_output_vertices: 4,
            max_mesh_output_primitives: 2,
            ..default()
        };
        assert!(supports_rosette(feature, &limits));
        assert!(!supports_rosette(WgpuFeatures::empty(), &limits));
        let fields: [fn(&mut WgpuLimits) -> &mut u32; 6] = [
            |l| &mut l.max_mesh_workgroup_total_count,
            |l| &mut l.max_mesh_workgroups_per_dimension,
            |l| &mut l.max_mesh_invocations_per_workgroup,
            |l| &mut l.max_mesh_invocations_per_dimension,
            |l| &mut l.max_mesh_output_vertices,
            |l| &mut l.max_mesh_output_primitives,
        ];
        for field in fields {
            let mut constrained = limits.clone();
            *field(&mut constrained) -= 1;
            assert!(!supports_rosette(feature, &constrained));
        }
    }

    fn pixels(device: &RenderDevice, queue: &RenderQueue, mesh: bool, seconds: f32) -> Vec<u8> {
        // Preserve the canvas aspect ratio and keep rows aligned for texture copies.
        let size = Extent3d { width: 256, height: 160, depth_or_array_layers: 1 };
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("Rosette test"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let staging = device.create_buffer(&BufferDescriptor {
            label: Some("Rosette readback"),
            size: u64::from(size.width * size.height * 4),
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let pipeline = pipeline(device, mesh);
        let mut clock = UniformBuffer::from(seconds);
        clock.write_buffer(device, queue);
        let group = device.create_bind_group(
            "Rosette clock",
            &pipeline.get_bind_group_layout(0).into(),
            &BindGroupEntries::single(clock.binding().unwrap()),
        );
        let mut encoder = device.create_command_encoder(&default());
        render_rosette(&mut encoder, &texture.create_view(&default()), &pipeline, &group, mesh);
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &staging,
                layout: TexelCopyBufferLayout { bytes_per_row: Some(size.width * 4), ..default() },
            },
            size,
        );
        let index = queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        let slice = staging.slice(..);
        slice.map_async(MapMode::Read, move |result| tx.send(result).unwrap());
        device
            .poll(PollType::Wait {
                submission_index: Some(index),
                timeout: Some(Duration::from_secs(30)),
            })
            .unwrap();
        rx.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
        let pixels = slice.get_mapped_range().unwrap().to_vec();
        staging.unmap();
        pixels
    }

    #[test]
    #[ignore = "requires a Vulkan device with native mesh shaders"]
    fn native_rosette_matches_vertex_fallback() {
        let resources = bevy::tasks::block_on(initialize_renderer(Backends::VULKAN, None, &WgpuSettings::default()));
        let (device, queue) = (&resources.0, &resources.1);
        assert!(native(device), "mesh shader unavailable on {}", resources.2.name);
        let mesh = pixels(device, queue, true, 0.);
        let fallback = pixels(device, queue, false, 0.);
        let animated = pixels(device, queue, true, 1.);
        let lit = mesh.chunks_exact(4).filter(|pixel| pixel[3] != 0).count();
        assert!((1000..10000).contains(&lit), "{lit} covered pixels");
        let different = |other: &[u8]| {
            mesh.chunks_exact(4)
                .zip(other.chunks_exact(4))
                .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 2))
                .count()
        };
        // Allow small interpolation differences at triangle edges, but not a missing kite.
        assert!(different(&fallback) < lit / 100);
        assert!(different(&animated) > lit / 2);
    }
}
