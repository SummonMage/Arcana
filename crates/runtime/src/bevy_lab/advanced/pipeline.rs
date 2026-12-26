use bevy::{
    asset::RenderAssetUsages,
    core_pipeline::{Core3d, Core3dSystems, core_3d::CORE_3D_DEPTH_FORMAT},
    mesh::{
        Indices, MeshAttributeCompressionFlags, MeshCompressionArgs, MeshVertexBufferLayoutRef,
        VertexBufferLayout,
    },
    prelude::*,
    render::{
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        mesh::{allocator::MeshAllocator, RenderMesh, RenderMeshBufferInfo},
        render_asset::RenderAssets,
        render_resource::{binding_types::uniform_buffer, *},
        renderer::{RenderContext, RenderDevice, ViewQuery},
        view::{ViewDepthStencilTexture, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms},
        Render, RenderApp, RenderSystems,
    },
};

// Keep strong handles on the originating camera, not just in the render world.
#[derive(Component, Clone, ExtractComponent)]
#[extract_app(RenderApp)]
pub(super) struct Gallery(Vec<Batch>);

#[derive(Clone)]
struct Batch {
    mesh: Handle<Mesh>,
    // Translation + scale, then linear RGBA.
    instances: Vec<[f32; 8]>,
}

impl Gallery {
    pub(super) fn new(meshes: &mut Assets<Mesh>, instances: bool) -> Self {
        if instances {
            let mut grid = Vec::with_capacity(100);
            for x in 1..=10 {
                for y in 1..=10 {
                    let color = Color::hsla(x as f32 * 36.0, y as f32 / 10.0, 0.5, 1.0);
                    let [r, g, b, a] = LinearRgba::from(color).to_f32_array();
                    grid.push([x as f32 - 5.0, y as f32 - 5.0, 0.0, 1.0, r, g, b, a]);
                }
            }
            return Self(vec![Batch {
                mesh: meshes.add(Cuboid::new(0.5, 0.5, 0.5)),
                instances: grid,
            }]);
        }
        let triangle = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_indices(Indices::U32(vec![0, 1, 2]))
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[-0.5, -0.5, 0.0], [0.5, -0.5, 0.0], [0.0, 0.25, 0.0]],
            )
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_COLOR,
                vec![
                    [1.0, 0.0, 0.0, 1.0],
                    [0.0, 1.0, 0.0, 1.0],
                    [0.0, 0.0, 1.0, 1.0],
                ],
            );
        let rectangle = Rectangle::new(0.5, 0.5)
            .mesh()
            .build()
            .with_removed_attribute(Mesh::ATTRIBUTE_NORMAL)
            .with_removed_attribute(Mesh::ATTRIBUTE_UV_0)
            .compressed_mesh(&MeshCompressionArgs::regular())
            .expect("valid rectangle positions");
        Self(vec![
            Batch {
                mesh: meshes.add(triangle),
                instances: [(-0.5, -0.25), (0.0, 0.5), (0.5, -0.25)]
                    .map(|(x, y)| [x, y, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0])
                    .into(),
            },
            Batch {
                mesh: meshes.add(rectangle),
                // Packed positions are normalized around the origin; restore the half extent.
                instances: vec![[0.0, -1.0 / 3.0, -1.0, 0.25, 1.0, 1.0, 1.0, 1.0]],
            },
        ])
    }
}

#[derive(Resource)]
struct GalleryPipeline(BindGroupLayoutDescriptor);

impl Default for GalleryPipeline {
    fn default() -> Self {
        Self(BindGroupLayoutDescriptor::new(
            "lab gallery view",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::VERTEX,
                (uniform_buffer::<ViewUniform>(true),),
            ),
        ))
    }
}

impl SpecializedMeshPipeline for GalleryPipeline {
    type Key = (PrimitiveTopology, TextureFormat);

    fn specialize(
        &self,
        (topology, format): Self::Key,
        layout: &MeshVertexBufferLayoutRef,
    ) -> Result<RenderPipelineDescriptor, SpecializedMeshPipelineError> {
        let mut shader_defs = Vec::new();
        let mut attributes = vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0)];
        if layout.0.contains(Mesh::ATTRIBUTE_COLOR) {
            attributes.push(Mesh::ATTRIBUTE_COLOR.at_shader_location(1));
            shader_defs.push("VERTEX_COLORS".into());
        }
        if layout.0.get_attribute_compression().contains(MeshAttributeCompressionFlags::COMPRESS_POSITION) {
            shader_defs.push("PACKED".into());
        }
        let mut instances = VertexBufferLayout::from_vertex_formats(
            VertexStepMode::Instance,
            [VertexFormat::Float32x4, VertexFormat::Float32x4],
        );
        instances.attributes[0].shader_location = 2;
        instances.attributes[1].shader_location = 3;
        Ok(RenderPipelineDescriptor {
            label: Some("lab gallery pipeline".into()),
            layout: vec![self.0.clone()],
            vertex: VertexState {
                shader: super::shader(4),
                shader_defs,
                buffers: vec![layout.0.get_layout(&attributes)?, instances],
                ..default()
            },
            primitive: PrimitiveState { topology, ..default() },
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: default(),
                bias: default(),
            }),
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
struct PreparedGallery(Vec<GalleryDraw>);

struct GalleryDraw {
    pipeline: CachedRenderPipelineId,
    mesh: AssetId<Mesh>,
    instances: Buffer,
    count: u32,
}

pub(super) fn install(app: &mut App) {
    app.add_plugins(ExtractComponentPlugin::<Gallery>::default());
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render
        .init_resource::<GalleryPipeline>()
        .init_resource::<SpecializedMeshPipelines<GalleryPipeline>>()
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
    base: Res<GalleryPipeline>,
    mut pipelines: ResMut<SpecializedMeshPipelines<GalleryPipeline>>,
) {
    'view: for (entity, gallery, target) in &views {
        let mut draws = Vec::new();
        for batch in &gallery.0 {
            let Some(mesh) = meshes.get(&batch.mesh) else { continue 'view };
            let topology = mesh.primitive_topology();
            let key = (topology, target.main_texture_format());
            let Ok(pipeline) = pipelines.specialize(&cache, &base, key, &mesh.layout)
            else { continue 'view };
            let data = &batch.instances;
            let bytes: Vec<_> = data.iter().flatten().flat_map(|v| v.to_ne_bytes()).collect();
            let instances = device.create_buffer_with_data(&BufferInitDescriptor {
                label: Some("lab gallery instances"),
                contents: &bytes,
                usage: BufferUsages::VERTEX,
            });
            draws.push(GalleryDraw { pipeline, mesh: batch.mesh.id(), instances, count: data.len() as u32 });
        }
        commands.entity(entity).insert(PreparedGallery(draws));
    }
}

fn draw(
    view: ViewQuery<(&ViewTarget, &ViewDepthStencilTexture, &ViewUniformOffset, &PreparedGallery)>,
    mut ctx: RenderContext,
    cache: Res<PipelineCache>,
    allocator: Res<MeshAllocator>,
    base: Res<GalleryPipeline>,
    uniforms: Res<ViewUniforms>,
    meshes: Res<RenderAssets<RenderMesh>>,
) {
    let (target, depth, offset, gallery) = view.into_inner();
    let Some(binding) = uniforms.uniforms.binding() else { return };
    let group = ctx.render_device().create_bind_group(
        "lab gallery view",
        &cache.get_bind_group_layout(&base.0),
        &BindGroupEntries::sequential((binding,)),
    );
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("lab gallery pass"),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
        ..default()
    });
    for draw in &gallery.0 {
        let Some(pipeline) = cache.get_render_pipeline(draw.pipeline) else { continue };
        let Some(mesh) = meshes.get(draw.mesh) else { continue };
        let Some(vertices) = allocator.mesh_vertex_slice(&draw.mesh) else { continue };
        pass.set_render_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[offset.offset]);
        pass.set_vertex_buffer(0, vertices.buffer.slice(..));
        pass.set_vertex_buffer(1, draw.instances.slice(..));
        match &mesh.buffer_info {
            RenderMeshBufferInfo::Indexed { count, index_format } => {
                let Some(indices) = allocator.mesh_index_slice(&draw.mesh) else { continue };
                pass.set_index_buffer(indices.buffer.slice(..), *index_format);
                let start = indices.range.start;
                pass.draw_indexed(start..start + count, vertices.range.start as i32, 0..draw.count);
            }
            RenderMeshBufferInfo::NonIndexed => pass.draw(vertices.range, 0..draw.count),
        }
    }
}
