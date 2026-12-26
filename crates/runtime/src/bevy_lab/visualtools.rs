use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::{
        Core2d, Core2dSystems,
        core_2d::{CORE_2D_DEPTH_FORMAT, Transparent2d},
    },
    math::FloatOrd,
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        mesh::RenderMesh,
        render_asset::RenderAssets,
        render_phase::{
            AddRenderCommand, DrawFunctions, PhaseItemExtraIndex, RenderCommand,
            RenderCommandResult, SetItemPipeline, SortedRenderPhase, TrackedRenderPass,
            ViewSortedRenderPhases,
        },
        render_resource::*,
        renderer::{RenderContext, ViewQuery},
        sync_world::MainEntity,
        view::{ExtractedView, ViewTarget},
    },
    sprite_render::{DrawMesh2d, RenderMesh2dInstances},
};

#[derive(Component, Clone, Copy, ExtractComponent)]
#[extract_app(RenderApp)]
enum PhaseView {
    Stripes,
    Triangle,
}

#[derive(Component, Clone, Copy, ExtractComponent)]
#[extract_app(RenderApp)]
struct Striped {
    camera: Entity,
}

pub(super) fn spawn(id: &str, root: Entity, commands: &mut Commands) -> bool {
    let mode = match id {
        "custom_render_phase" => PhaseView::Stripes,
        "custom_phase_item" => PhaseView::Triangle,
        _ => return false,
    };
    commands.queue(move |world: &mut World| {
        if world.get_entity(root).is_err()
            || !world.contains_resource::<Assets<Image>>()
            || !world.contains_resource::<Assets<Mesh>>()
            || !world.contains_resource::<Assets<ColorMaterial>>()
        {
            return;
        }
        let image = world
            .resource_mut::<Assets<Image>>()
            .add(Image::new_target_texture(
                960,
                540,
                TextureFormat::Bgra8UnormSrgb,
                None,
            ));
        world.spawn((
            ImageNode::new(image.clone()),
            Node {
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ChildOf(root),
        ));
        let layers = RenderLayers::layer(31);
        let camera = world
            .spawn((
                Camera2d,
                Camera {
                    order: -1,
                    clear_color: ClearColorConfig::Custom(Color::srgb(0.025, 0.048, 0.10)),
                    ..default()
                },
                RenderTarget::Image(image.into()),
                Msaa::Off,
                mode,
                layers.clone(),
                ChildOf(root),
            ))
            .id();
        if matches!(mode, PhaseView::Triangle) {
            return;
        }
        let base = world
            .resource_mut::<Assets<ColorMaterial>>()
            .add(ColorMaterial::from(Color::srgb(0.15, 0.60, 0.86)));
        // Bake the offsets into the geometry so both passes read the same
        // positions without needing a second set of per-object uniforms.
        for x in [-290.0, 0.0, 290.0] {
            let mesh = Mesh::from(Circle::new(116.0)).translated_by(Vec3::new(x, -20.0, 0.0));
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            let mut entity = world.spawn((
                Mesh2d(mesh),
                MeshMaterial2d(base.clone()),
                layers.clone(),
                ChildOf(root),
            ));
            if x != 0.0 {
                entity.insert(Striped { camera });
            }
        }
    });
    true
}

// A distinct per-view phase, reusing the built-in item's draw function registry.
#[derive(Component, Default)]
struct StripePhase(SortedRenderPhase<Transparent2d>);

struct DrawTriangle;

impl RenderCommand<Transparent2d> for DrawTriangle {
    type Param = ();
    type ViewQuery = ();
    type ItemQuery = ();

    fn render<'w>(
        _: &Transparent2d,
        _: (),
        _: Option<()>,
        _: (),
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        pass.draw(0..3, 0..1);
        RenderCommandResult::Success
    }
}

type TriangleCommand = (SetItemPipeline, DrawTriangle);
type StripeCommand = (SetItemPipeline, DrawMesh2d);

pub(super) fn plugin(app: &mut App) {
    let Some(render) = app.get_sub_app(RenderApp) else {
        return;
    };
    if !app.world().contains_resource::<Assets<Shader>>()
        || !render
            .world()
            .contains_resource::<DrawFunctions<Transparent2d>>()
        || render.world().contains_resource::<PhaseShader>()
    {
        return;
    }
    let shader = app
        .world_mut()
        .resource_mut::<Assets<Shader>>()
        .add(Shader::from_wgsl(SHADER, "arcana_lab/visualtools.wgsl"));
    app.add_plugins((
        ExtractComponentPlugin::<PhaseView>::default(),
        ExtractComponentPlugin::<Striped>::default(),
    ));
    app.sub_app_mut(RenderApp)
        .insert_resource(PhaseShader(shader))
        .add_render_command::<Transparent2d, TriangleCommand>()
        .add_render_command::<Transparent2d, StripeCommand>()
        .add_systems(Render, queue.in_set(RenderSystems::QueueMeshes))
        .add_systems(
            Core2d,
            draw_stripes
                .after(Core2dSystems::MainPass)
                .before(Core2dSystems::EarlyPostProcess),
        );
}

#[derive(Resource)]
struct PhaseShader(Handle<Shader>);

fn queue(
    mut commands: Commands,
    views: Query<(Entity, &MainEntity, &ExtractedView, &ViewTarget, &PhaseView)>,
    tagged: Query<(Entity, &MainEntity, &Striped)>,
    meshes: Res<RenderAssets<RenderMesh>>,
    instances: Res<RenderMesh2dInstances>,
    shader: Res<PhaseShader>,
    cache: Res<PipelineCache>,
    mut pipelines: Local<std::collections::HashMap<(TextureFormat, bool), CachedRenderPipelineId>>,
    draws: Res<DrawFunctions<Transparent2d>>,
    mut transparent: ResMut<ViewSortedRenderPhases<Transparent2d>>,
) {
    for (camera, owner, view, target, mode) in &views {
        let format = target.main_texture_format();
        let mut pipeline = |stripes: bool, buffers| {
            *pipelines.entry((format, stripes)).or_insert_with(|| {
                cache.queue_render_pipeline(RenderPipelineDescriptor {
                    label: Some("lab phase geometry".into()),
                    vertex: VertexState {
                        shader: shader.0.clone(),
                        entry_point: Some(if stripes { "mesh_vertex" } else { "triangle" }.into()),
                        buffers,
                        ..default()
                    },
                    fragment: Some(FragmentState {
                        shader: shader.0.clone(),
                        entry_point: Some(if stripes { "stripe" } else { "gradient" }.into()),
                        targets: vec![Some(format.into())],
                        ..default()
                    }),
                    depth_stencil: (!stripes).then_some(DepthStencilState {
                        format: CORE_2D_DEPTH_FORMAT,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(CompareFunction::Always),
                        stencil: default(),
                        bias: default(),
                    }),
                    ..default()
                })
            })
        };
        let item = |entity, pipeline, draw_function, indexed| Transparent2d {
            sort_key: FloatOrd(0.0),
            entity,
            pipeline,
            draw_function,
            batch_range: 0..1,
            extra_index: PhaseItemExtraIndex::None,
            extracted_index: usize::MAX,
            indexed,
        };
        match mode {
            PhaseView::Triangle => {
                if let Some(phase) = transparent.get_mut(&view.retained_view_entity) {
                    phase.add_transient(item(
                        (camera, *owner),
                        pipeline(false, vec![]),
                        draws.read().id::<TriangleCommand>(),
                        false,
                    ));
                }
            }
            PhaseView::Stripes => {
                let mut phase = StripePhase::default();
                for (entity, main, tag) in &tagged {
                    if tag.camera != owner.id() {
                        continue;
                    }
                    let Some(instance) = instances.get(main) else {
                        continue;
                    };
                    let Some(mesh) = meshes.get(instance.mesh_asset_id) else {
                        continue;
                    };
                    let Ok(layout) = mesh
                        .layout
                        .0
                        .get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])
                    else {
                        continue;
                    };
                    phase.0.add_retained(item(
                        (entity, *main),
                        pipeline(true, vec![layout]),
                        draws.read().id::<StripeCommand>(),
                        mesh.indexed(),
                    ));
                }
                phase.0.sort();
                commands.entity(camera).insert(phase);
            }
        }
    }
}

fn draw_stripes(
    world: &World,
    mut ctx: RenderContext,
    view: ViewQuery<(&ViewTarget, Option<&StripePhase>)>,
) {
    let camera = view.entity();
    let (target, Some(phase)) = view.into_inner() else {
        return;
    };
    if phase.0.items.is_empty() {
        return;
    }
    let attachments = [Some(target.get_color_attachment())];
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("lab tagged mesh stripes"),
        color_attachments: &attachments,
        ..default()
    });
    if let Err(err) = phase.0.render(&mut pass, world, camera) {
        error!("Stripe pass failed: {err:?}");
    }
}

const SHADER: &str = r#"
struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
}

@vertex fn triangle(@builtin(vertex_index) i: u32) -> Vertex {
    let p = array(vec2(-0.56, -0.68), vec2(0.56, -0.68), vec2(0.0, 0.74));
    let c = array(vec3(0.06, 0.90, 0.98), vec3(1.0, 0.18, 0.37), vec3(1.0, 0.79, 0.16));
    return Vertex(vec4(p[i], 0.5, 1.0), c[i]);
}

@fragment fn gradient(v: Vertex) -> @location(0) vec4<f32> {
    return vec4(v.color, 1.0);
}

@vertex fn mesh_vertex(@location(0) p: vec3<f32>) -> @builtin(position) vec4<f32> {
    return vec4(p.xy / vec2(480.0, 270.0), 0.5, 1.0);
}

@fragment fn stripe(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    if fract((p.x + p.y) / 28.0) < 0.56 { discard; }
    return vec4(1.0, 0.71, 0.14, 1.0);
}
"#;
