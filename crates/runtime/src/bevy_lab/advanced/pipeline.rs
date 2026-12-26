use bevy::{
    asset::RenderAssetUsages,
    core_pipeline::{Core3d, Core3dSystems},
    mesh::{MeshVertexBufferLayoutRef, VertexBufferLayout},
    prelude::*,
    render::{
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        mesh::{allocator::MeshAllocator, RenderMesh},
        render_asset::RenderAssets,
        render_resource::*,
        renderer::{RenderContext, RenderDevice, ViewQuery},
        view::ViewTarget,
        Render, RenderApp, RenderSystems,
    },
};

// Keep strong handles on the originating camera, not just in the render world.
#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
pub(super) struct Gallery {
    solid: Handle<Mesh>,
    lines: Option<Handle<Mesh>>,
}

impl Gallery {
    pub(super) fn new(meshes: &mut Assets<Mesh>, instances: bool) -> Self {
        let solid = meshes.add(tile(PrimitiveTopology::TriangleList));
        let lines = (!instances).then(|| meshes.add(tile(PrimitiveTopology::LineList)));
        Self { solid, lines }
    }
}

fn tile(topology: PrimitiveTopology) -> Mesh {
    let mut positions = Vec::new();
    let corner = |i: i32| {
        let (y, x) = (i as f32 * std::f32::consts::FRAC_PI_3).sin_cos();
        [x, y, 0.0]
    };
    for i in 0..6 {
        if topology == PrimitiveTopology::TriangleList {
            positions.push([0.0; 3]);
        }
        positions.extend([corner(i), corner(i + 1)]);
    }
    Mesh::new(topology, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
}

struct TilePipeline;

impl SpecializedMeshPipeline for TilePipeline {
    type Key = (PrimitiveTopology, TextureFormat);

    fn specialize(
        &self,
        (topology, format): Self::Key,
        layout: &MeshVertexBufferLayoutRef,
    ) -> Result<RenderPipelineDescriptor, SpecializedMeshPipelineError> {
        let positions = layout.0.get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])?;
        let instances = VertexBufferLayout {
            array_stride: 16,
            step_mode: VertexStepMode::Instance,
            attributes: vec![VertexAttribute {
                format: VertexFormat::Float32x4,
                offset: 0,
                shader_location: 1,
            }],
        };
        Ok(RenderPipelineDescriptor {
            label: Some("lab tile pipeline".into()),
            vertex: VertexState {
                shader: super::shader(4),
                buffers: vec![positions, instances],
                ..default()
            },
            primitive: PrimitiveState { topology, ..default() },
            fragment: Some(FragmentState {
                shader: super::shader(4),
                targets: vec![Some(format.into())],
                ..default()
            }),
            ..default()
        })
    }
}

#[derive(Component)]
struct PreparedGallery(Vec<TileDraw>);

struct TileDraw {
    pipeline: CachedRenderPipelineId,
    mesh: AssetId<Mesh>,
    instances: Buffer,
    count: u32,
}

pub(super) fn install(app: &mut App) {
    app.add_plugins(ExtractComponentPlugin::<Gallery>::default());
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render
        .init_resource::<SpecializedMeshPipelines<TilePipeline>>()
        .add_systems(Render, prepare.in_set(RenderSystems::PrepareResources))
        .add_systems(
            Core3d,
            draw.after(Core3dSystems::MainPass).before(Core3dSystems::EarlyPostProcess),
        );
}

fn prepare(
    mut commands: Commands,
    views: Query<(Entity, &Gallery, &ViewTarget), Without<PreparedGallery>>,
    meshes: Res<RenderAssets<RenderMesh>>,
    device: Res<RenderDevice>,
    cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedMeshPipelines<TilePipeline>>,
) {
    'view: for (entity, gallery, target) in &views {
        let mut draws = Vec::new();
        for handle in std::iter::once(&gallery.solid).chain(&gallery.lines) {
            let Some(mesh) = meshes.get(handle) else { continue 'view };
            let topology = mesh.primitive_topology();
            let key = (topology, target.main_texture_format());
            let Ok(pipeline) = pipelines.specialize(&cache, &TilePipeline, key, &mesh.layout)
            else { continue 'view };
            let mut data: Vec<[f32; 4]> = Vec::new();
            if gallery.lines.is_some() {
                let line = topology == PrimitiveTopology::LineList;
                data.push([if line { 0.44 } else { -0.44 }, 0.0, 0.68, if line { 3.0 } else { 0.0 }]);
            } else {
                for x in -12..=12 {
                    for y in -6..=6 {
                        let phase = (x * x + y * y) as f32 * 0.06;
                        data.push([x as f32 * 0.076, y as f32 * 0.14, 0.053 + 0.012 * phase.sin(), phase]);
                    }
                }
            }
            let bytes: Vec<_> = data.iter().flatten().flat_map(|v| v.to_ne_bytes()).collect();
            let instances = device.create_buffer_with_data(&BufferInitDescriptor {
                label: Some("lab tile instances"),
                contents: &bytes,
                usage: BufferUsages::VERTEX,
            });
            draws.push(TileDraw { pipeline, mesh: handle.id(), instances, count: data.len() as u32 });
        }
        commands.entity(entity).insert(PreparedGallery(draws));
    }
}

fn draw(
    view: ViewQuery<(&ViewTarget, &PreparedGallery)>,
    mut ctx: RenderContext,
    cache: Res<PipelineCache>,
    allocator: Res<MeshAllocator>,
) {
    let (target, gallery) = view.into_inner();
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("lab tile pass"),
        color_attachments: &[Some(target.get_color_attachment())],
        ..default()
    });
    for draw in &gallery.0 {
        let Some(pipeline) = cache.get_render_pipeline(draw.pipeline) else { continue };
        let Some(vertices) = allocator.mesh_vertex_slice(&draw.mesh) else { continue };
        pass.set_render_pipeline(pipeline);
        pass.set_vertex_buffer(0, vertices.buffer.slice(..));
        pass.set_vertex_buffer(1, draw.instances.slice(..));
        pass.draw(vertices.range, 0..draw.count);
    }
}
