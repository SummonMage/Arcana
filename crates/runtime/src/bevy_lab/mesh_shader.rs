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
    let limits = device.limits();
    device.features().contains(WgpuFeatures::EXPERIMENTAL_MESH_SHADER)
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
        let mut pass = context.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("Procedural rosette"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &image.texture_view,
                depth_slice: None,
                resolve_target: None,
                ops: default(),
            })],
            ..default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &*group, &[]);
        if mesh {
            pass.draw_mesh_tasks(KITES, 1, 1);
        } else {
            pass.draw(0..KITES * 6, 0..1);
        }
    }
}
