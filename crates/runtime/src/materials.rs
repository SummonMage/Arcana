//! Scene-authored transparent materials and their per-instance live WGSL overrides.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{mpsc::Sender, Arc, Mutex},
    time::Instant,
};

use arcana_project::{
    MaterialId, MaterialKind, ParticleEffect, ParticleEmitter, Scene, WaterSurface,
};
use bevy::{
    core_pipeline::core_3d::{
        graph::{Core3d, Node3d},
        CORE_3D_DEPTH_FORMAT,
    },
    image::BevyDefault,
    prelude::*,
    render::{
        camera::ExtractedCamera,
        render_graph::{
            NodeRunError, RenderGraphApp, RenderGraphContext, RenderLabel, ViewNode, ViewNodeRunner,
        },
        render_resource::{binding_types::uniform_buffer, *},
        renderer::{RenderContext, RenderDevice, RenderQueue},
        view::{ExtractedView, ViewDepthTexture, ViewTarget},
        Extract, ExtractSchedule, Render, RenderApp, RenderSet,
    },
};

const TEMPLATE: &str = include_str!("materials/material.wgsl");
const WATER: &str = include_str!("materials/water.wgsl");
const SMOKE: &str = include_str!("materials/smoke.wgsl");
const FIRE: &str = include_str!("materials/fire.wgsl");
const DEFAULTS: [(MaterialKind, &str); 3] = [
    (MaterialKind::Water, WATER),
    (MaterialKind::Smoke, SMOKE),
    (MaterialKind::Fire, FIRE),
];
const MAX_SOURCE_BYTES: usize = 32 * 1024;
const MAX_QUEUED_EDITS: usize = 16;

fn bundled(kind: MaterialKind) -> Option<&'static str> {
    DEFAULTS
        .iter()
        .find(|(id, _)| *id == kind)
        .map(|(_, source)| *source)
}

#[derive(Debug, Clone, PartialEq)]
enum Surface {
    Water(WaterSurface),
    Particles(ParticleEmitter),
}

#[derive(Debug, Clone, PartialEq)]
struct Target {
    id: MaterialId,
    world_from_local: Mat4,
    surface: Surface,
}

impl Target {
    fn bounds(&self) -> (Vec3, f32) {
        let matrix = self.world_from_local;
        let origin = matrix.w_axis.truncate();
        let sx = matrix.x_axis.truncate().length();
        let sy = matrix.y_axis.truncate().length();
        let sz = matrix.z_axis.truncate().length();
        match self.surface {
            Surface::Water(water) => (
                origin,
                Vec2::new(sx * water.size[0], sz * water.size[1]).length() * 0.5,
            ),
            Surface::Particles(emitter) => {
                let rise = emitter.speed * emitter.lifetime;
                let center = matrix.transform_point3(Vec3::Y * (rise * 0.5));
                let spread = emitter.size * 1.6 + emitter.lifetime * 0.45;
                (center, rise * sy * 0.5 + spread * sx.max(sy).max(sz))
            }
        }
    }

    fn draw(&self, time: f64, view: &ExtractedView) -> (DrawUniform, u32) {
        let matrix = self.world_from_local;
        let (settings, clock, instances) = match self.surface {
            Surface::Water(water) => (
                Vec4::new(water.size[0], water.size[1], 0.0, 0.0),
                Vec4::new((time % 4096.0) as f32, 0.0, 0.0, 0.0),
                1,
            ),
            Surface::Particles(emitter) => {
                let count = (emitter.rate * emitter.lifetime).ceil() as u32;
                let duration = f64::from(count) / f64::from(emitter.rate);
                let scale = matrix
                    .x_axis
                    .truncate()
                    .length()
                    .max(matrix.y_axis.truncate().length())
                    .max(matrix.z_axis.truncate().length());
                (
                    Vec4::new(
                        emitter.lifetime,
                        emitter.size,
                        emitter.speed,
                        if emitter.effect == ParticleEffect::Fire {
                            2.0
                        } else {
                            1.0
                        },
                    ),
                    Vec4::new(
                        (time % 4096.0) as f32,
                        (time % duration) as f32,
                        1.0 / emitter.rate,
                        scale,
                    ),
                    count,
                )
            }
        };
        let camera = view.world_from_view.compute_matrix();
        (
            DrawUniform {
                clip_from_world: view
                    .clip_from_world
                    .unwrap_or_else(|| view.clip_from_view * camera.inverse()),
                world_from_local: matrix,
                camera_position: camera.w_axis,
                camera_right: camera.x_axis,
                camera_up: camera.y_axis,
                settings,
                clock,
            },
            instances,
        )
    }
}

/// Authored instances rendered by [`SceneMaterialPlugin`].
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct ActiveSceneMaterials {
    scope: String,
    targets: Vec<Target>,
}

impl ActiveSceneMaterials {
    pub fn from_scene(scene: &Scene) -> Self {
        let mut targets = Vec::new();
        for entity in &scene.entities {
            let world_from_local = entity
                .components
                .iter()
                .filter(|component| component.kind == "Transform")
                .filter_map(|component| crate::scene::parse_transform(&component.data))
                .next_back()
                .unwrap_or_default()
                .compute_matrix();
            if !world_from_local.is_finite() {
                continue;
            }
            if let Some(water) = WaterSurface::from_entity(entity) {
                targets.push(Target {
                    id: MaterialId {
                        entity: entity.id.clone(),
                        kind: MaterialKind::Water,
                    },
                    world_from_local,
                    surface: Surface::Water(water),
                });
            }
            if let Some(emitter) = ParticleEmitter::from_entity(entity) {
                targets.push(Target {
                    id: MaterialId {
                        entity: entity.id.clone(),
                        kind: emitter.effect.material_kind(),
                    },
                    world_from_local,
                    surface: Surface::Particles(emitter),
                });
            }
        }
        Self {
            scope: scene.name.clone(),
            targets,
        }
    }

    /// Set the unique document identity when using the plugin with multiple scenes.
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = scope.into();
        self
    }

    pub fn ids(&self) -> impl Iterator<Item = &MaterialId> {
        self.targets.iter().map(|target| &target.id)
    }

    pub fn preview_bounds(&self, id: &MaterialId) -> Option<(Vec3, f32)> {
        self.targets
            .iter()
            .find(|target| &target.id == id)
            .map(Target::bounds)
    }
}

/// Main-world handle for replacing or restoring individual shaders.
#[derive(Resource, Default, Clone)]
pub struct LiveMaterialShaders(Arc<Mutex<LiveState>>);

#[derive(Default)]
struct LiveState {
    scope: String,
    targets: HashSet<MaterialId>,
    overrides: HashMap<MaterialId, Arc<str>>,
    requests: VecDeque<Request>,
    revision: u64,
}

struct Request {
    id: MaterialId,
    source: Option<String>,
    deadline: Option<Instant>,
    reply: Sender<Result<(), String>>,
}

impl Request {
    fn check_deadline(&self) -> Result<(), String> {
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            Err("material edit expired; the previous shader is unchanged".into())
        } else {
            Ok(())
        }
    }
}

impl LiveMaterialShaders {
    pub fn source(&self, id: &MaterialId) -> String {
        if let Some(source) = self.0.lock().unwrap().overrides.get(id) {
            source.to_string()
        } else {
            bundled(id.kind).unwrap_or_default().to_string()
        }
    }

    /// Submit source for GPU validation. `None` restores this instance's bundled source.
    pub fn submit(
        &self,
        id: MaterialId,
        source: Option<String>,
        reply: Sender<Result<(), String>>,
    ) {
        self.enqueue(Request {
            id,
            source,
            deadline: None,
            reply,
        });
    }

    /// As [`Self::submit`], but never accepts an edit whose compile misses `deadline`.
    pub fn submit_with_deadline(
        &self,
        id: MaterialId,
        source: Option<String>,
        deadline: Instant,
        reply: Sender<Result<(), String>>,
    ) {
        self.enqueue(Request {
            id,
            source,
            deadline: Some(deadline),
            reply,
        });
    }

    fn enqueue(&self, request: Request) {
        let mut state = self.0.lock().unwrap();
        let error = if !state.targets.contains(&request.id) {
            Some("material target does not exist in the active scene")
        } else if request
            .source
            .as_ref()
            .is_some_and(|source| source.len() > MAX_SOURCE_BYTES)
        {
            Some("material WGSL exceeds 32 KiB")
        } else if state.requests.len() >= MAX_QUEUED_EDITS {
            Some("material edit queue is full")
        } else {
            None
        };
        if let Some(error) = error {
            let _ = request.reply.send(Err(error.into()));
        } else if let Err(error) = request.check_deadline() {
            let _ = request.reply.send(Err(error));
        } else {
            state.requests.push_back(request);
        }
    }

    fn set_active(&self, active: &ActiveSceneMaterials) {
        let mut state = self.0.lock().unwrap();
        let targets: HashSet<_> = active.ids().cloned().collect();
        let scope_changed = state.scope != active.scope;
        if !scope_changed && state.targets == targets {
            return;
        }
        state.revision = state.revision.wrapping_add(1);
        state.targets = targets;
        state.scope.clone_from(&active.scope);
        if scope_changed {
            state.overrides.clear();
        } else {
            let LiveState {
                targets, overrides, ..
            } = &mut *state;
            overrides.retain(|id, _| targets.contains(id));
        }
        for request in state.requests.drain(..) {
            let _ = request.reply.send(Err(
                "active material targets changed before the edit ran".into()
            ));
        }
    }
}

/// Run after updating the authored material list, before submitting live edits for the new scene.
pub fn sync(active: Res<ActiveSceneMaterials>, live: Res<LiveMaterialShaders>) {
    if active.is_changed() {
        live.set_active(&active);
    }
}

/// Renders material instances in every active 3D view using its existing depth buffer.
pub struct SceneMaterialPlugin;

impl Plugin for SceneMaterialPlugin {
    fn build(&self, app: &mut App) {
        let live = LiveMaterialShaders::default();
        app.init_resource::<ActiveSceneMaterials>()
            .insert_resource(live.clone());
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .insert_resource(live)
                .init_resource::<RenderFrame>()
                .add_systems(ExtractSchedule, extract)
                .add_systems(Render, prepare.in_set(RenderSet::PrepareBindGroups))
                .add_render_graph_node::<ViewNodeRunner<DrawNode>>(Core3d, MaterialPass)
                .add_render_graph_edges(
                    Core3d,
                    (
                        Node3d::MainTransparentPass,
                        MaterialPass,
                        Node3d::EndMainPass,
                    ),
                );
        }
    }

    fn finish(&self, app: &mut App) {
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.init_resource::<Pipelines>();
        }
    }
}

#[derive(Resource)]
struct ExtractedMaterials {
    active: ActiveSceneMaterials,
    revision: u64,
    clock: f64,
}

fn extract(
    mut commands: Commands,
    active: Extract<Res<ActiveSceneMaterials>>,
    live: Extract<Res<LiveMaterialShaders>>,
    time: Extract<Res<Time>>,
) {
    live.set_active(&active);
    commands.insert_resource(ExtractedMaterials {
        active: active.clone(),
        revision: live.0.lock().unwrap().revision,
        clock: time.elapsed_secs_f64(),
    });
}

// ShaderType's layout assertions generate unused `check` functions.
#[allow(dead_code)]
mod uniform {
    use super::*;

    #[derive(ShaderType)]
    pub(super) struct DrawUniform {
        pub clip_from_world: Mat4,
        pub world_from_local: Mat4,
        pub camera_position: Vec4,
        pub camera_right: Vec4,
        pub camera_up: Vec4,
        pub settings: Vec4,
        pub clock: Vec4,
    }
}
use uniform::DrawUniform;

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
struct PipelineKey(TextureFormat, u32);

struct Variant {
    module: wgpu::ShaderModule,
    pipelines: HashMap<PipelineKey, Result<RenderPipeline, String>>,
}

impl Variant {
    fn new(device: &wgpu::Device, source: &str) -> Result<Self, String> {
        let ir = parse(source)?;
        let module = checked(device, || {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("arcana material WGSL"),
                source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(ir)),
            })
        })?;
        Ok(Self {
            module,
            pipelines: HashMap::new(),
        })
    }

    fn pipeline(
        &mut self,
        key: PipelineKey,
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
    ) -> Result<&RenderPipeline, String> {
        self.pipelines
            .entry(key)
            .or_insert_with(|| {
                checked(device, || build_pipeline(device, layout, &self.module, key))
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

#[derive(Resource)]
struct Pipelines {
    group_layout: BindGroupLayout,
    layout: wgpu::PipelineLayout,
    bundled: HashMap<MaterialKind, Variant>,
    overrides: HashMap<MaterialId, (Arc<str>, Variant)>,
}

impl FromWorld for Pipelines {
    fn from_world(world: &mut World) -> Self {
        let device = world.resource::<RenderDevice>();
        let group_layout = device.create_bind_group_layout(
            "arcana materials bind group layout",
            &BindGroupLayoutEntries::single(
                ShaderStages::VERTEX_FRAGMENT,
                uniform_buffer::<DrawUniform>(true),
            ),
        );
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("arcana materials pipeline layout"),
            bind_group_layouts: &[&group_layout],
            push_constant_ranges: &[],
        });
        let bundled = DEFAULTS
            .into_iter()
            .map(|(kind, source)| {
                (
                    kind,
                    Variant::new(device.wgpu_device(), source)
                        .expect("bundled material WGSL must validate"),
                )
            })
            .collect();
        Self {
            group_layout,
            layout,
            bundled,
            overrides: HashMap::new(),
        }
    }
}

impl Pipelines {
    fn edit(
        &mut self,
        live: &LiveMaterialShaders,
        revision: u64,
        keys: &HashSet<PipelineKey>,
        device: &wgpu::Device,
    ) {
        let request = {
            let mut state = live.0.lock().unwrap();
            if state.revision != revision {
                return;
            }
            self.overrides
                .retain(|id, (source, _)| state.overrides.get(id) == Some(source));
            state.requests.pop_front()
        };
        let Some(request) = request else { return };
        let result = (|| {
            request.check_deadline()?;
            let mut candidate = if let Some(source) = &request.source {
                Some(Variant::new(device, source)?)
            } else {
                None
            };
            let variant = if let Some(variant) = &mut candidate {
                variant
            } else {
                self.bundled
                    .get_mut(&request.id.kind)
                    .ok_or("unsupported material kind")?
            };
            for &key in keys {
                variant.pipeline(key, device, &self.layout)?;
            }
            let mut state = live.0.lock().unwrap();
            if state.revision != revision || !state.targets.contains(&request.id) {
                return Err("active material targets changed during validation".into());
            }
            request.check_deadline()?;
            // A disconnected editor has no way to observe acceptance.
            if request.reply.send(Ok(())).is_err() {
                return Ok(());
            }
            if let Some((source, variant)) = request.source.as_deref().zip(candidate) {
                let source: Arc<str> = Arc::from(source);
                state.overrides.insert(request.id.clone(), source.clone());
                self.overrides.insert(request.id.clone(), (source, variant));
            } else {
                state.overrides.remove(&request.id);
                self.overrides.remove(&request.id);
            }
            Ok(())
        })();
        if let Err(error) = result {
            let _ = request.reply.send(Err(error));
        }
    }
}

fn parse(source: &str) -> Result<wgpu::naga::Module, String> {
    use wgpu::naga::{self, AddressSpace, Statement};

    fn contains_loop(block: &naga::Block) -> bool {
        block.iter().any(|statement| match statement {
            Statement::Loop { .. } => true,
            Statement::Block(block) => contains_loop(block),
            Statement::If { accept, reject, .. } => contains_loop(accept) || contains_loop(reject),
            Statement::Switch { cases, .. } => cases.iter().any(|case| contains_loop(&case.body)),
            _ => false,
        })
    }

    let text = format!("{source}\n{TEMPLATE}");
    let module =
        naga::front::wgsl::parse_str(&text).map_err(|error| error.emit_to_string(&text))?;
    if module.entry_points.len() != 2
        || module.global_variables.iter().any(|(_, global)| {
            global.space != AddressSpace::Uniform || global.name.as_deref() != Some("arcana_draw")
        })
    {
        return Err("material WGSL cannot add entry points or global variables".into());
    }
    if module
        .functions
        .iter()
        .any(|(_, function)| contains_loop(&function.body))
    {
        return Err("loops are not supported in live material WGSL".into());
    }
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|error| error.emit_to_string(&text))?;
    Ok(module)
}

fn checked<T>(device: &wgpu::Device, build: impl FnOnce() -> T) -> Result<T, String> {
    let filters = [
        wgpu::ErrorFilter::OutOfMemory,
        wgpu::ErrorFilter::Internal,
        wgpu::ErrorFilter::Validation,
    ];
    for filter in filters {
        device.push_error_scope(filter);
    }
    let result = build();
    let mut error = None;
    for _ in filters {
        if let Some(scoped) = bevy::tasks::block_on(device.pop_error_scope()) {
            error.get_or_insert_with(|| scoped.to_string());
        }
    }
    error.map_or(Ok(result), Err)
}

fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    PipelineKey(format, samples): PipelineKey,
) -> RenderPipeline {
    device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("arcana scene material"),
            layout: Some(layout),
            vertex: RawVertexState {
                module,
                entry_point: Some("arcana_vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(RawFragmentState {
                module,
                entry_point: Some("arcana_fragment"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: CompareFunction::GreaterEqual,
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState {
                count: samples,
                ..default()
            },
            multiview: None,
            cache: None,
        })
        .into()
}

#[derive(Resource, Default)]
struct RenderFrame {
    uniforms: DynamicUniformBuffer<DrawUniform>,
    group: Option<BindGroup>,
    draws: HashMap<Entity, Vec<Draw>>,
}

struct Draw {
    pipeline: RenderPipeline,
    offset: u32,
    instances: u32,
}

fn prepare(
    mut frame: ResMut<RenderFrame>,
    mut pipelines: ResMut<Pipelines>,
    live: Res<LiveMaterialShaders>,
    extracted: Res<ExtractedMaterials>,
    views: Query<(Entity, &ExtractedView, &ViewTarget, &Msaa), With<ViewDepthTexture>>,
    render_device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    let device = render_device.wgpu_device();
    let mut keys: HashSet<_> = views
        .iter()
        .map(|(_, _, target, msaa)| PipelineKey(target.main_texture_format(), msaa.samples()))
        .collect();
    keys.extend([
        PipelineKey(TextureFormat::bevy_default(), 1),
        PipelineKey(ViewTarget::TEXTURE_FORMAT_HDR, 1),
    ]);
    pipelines.edit(&live, extracted.revision, &keys, device);
    let visible_state = live.0.lock().unwrap();
    let use_overrides = visible_state.revision == extracted.revision;
    drop(visible_state);

    frame.uniforms.clear();
    frame.draws.clear();
    if extracted.active.targets.is_empty() {
        return;
    }
    let Pipelines {
        layout,
        bundled,
        overrides,
        group_layout,
    } = &mut *pipelines;
    for (entity, view, target, msaa) in &views {
        let key = PipelineKey(target.main_texture_format(), msaa.samples());
        let camera = view.world_from_view.translation();
        let mut targets: Vec<_> = extracted.active.targets.iter().collect();
        // Back to front at the instance level for alpha blending.
        targets.sort_by(|a, b| {
            b.bounds()
                .0
                .distance_squared(camera)
                .total_cmp(&a.bounds().0.distance_squared(camera))
        });
        let mut draws = Vec::with_capacity(targets.len());
        for target in targets {
            let mut chosen = None;
            if use_overrides {
                if let Some((_, variant)) = overrides.get_mut(&target.id) {
                    chosen = variant.pipeline(key, device, layout).ok().cloned();
                }
            }
            if chosen.is_none() {
                chosen = bundled
                    .get_mut(&target.id.kind)
                    .and_then(|variant| variant.pipeline(key, device, layout).ok())
                    .cloned();
            }
            let Some(pipeline) = chosen else { continue };
            let (uniform, instances) = target.draw(extracted.clock, view);
            draws.push(Draw {
                pipeline,
                offset: frame.uniforms.push(&uniform),
                instances,
            });
        }
        frame.draws.insert(entity, draws);
    }
    frame.uniforms.write_buffer(&render_device, &queue);
    frame.group = frame.uniforms.binding().map(|binding| {
        render_device.create_bind_group(
            "arcana materials bind group",
            group_layout,
            &[BindGroupEntry {
                binding: 0,
                resource: binding,
            }],
        )
    });
}

#[derive(Debug, Clone, Eq, PartialEq, Hash, RenderLabel)]
pub struct MaterialPass;

#[derive(Default)]
struct DrawNode;

impl ViewNode for DrawNode {
    type ViewQuery = (
        &'static ViewTarget,
        &'static ViewDepthTexture,
        &'static ExtractedCamera,
    );

    fn run<'w>(
        &self,
        graph: &mut RenderGraphContext,
        render_context: &mut RenderContext<'w>,
        (target, depth, camera): bevy::ecs::query::QueryItem<'w, Self::ViewQuery>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let frame = world.resource::<RenderFrame>();
        let (Some(draws), Some(group)) = (frame.draws.get(&graph.view_entity()), &frame.group)
        else {
            return Ok(());
        };
        if draws.is_empty() {
            return Ok(());
        }
        let mut pass = render_context.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("arcana scene materials"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        if let Some(viewport) = &camera.viewport {
            pass.set_camera_viewport(viewport);
        }
        for draw in draws {
            pass.set_render_pipeline(&draw.pipeline);
            pass.set_bind_group(0, group, &[draw.offset]);
            pass.draw(0..6, 0..draw.instances);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    const FLAT: &str = "fn shade_material(uv: vec2f, world: vec3f, camera: vec3f, time: f32, age: f32, seed: f32) -> vec4f { return vec4f(0.9, 0.01, 0.8, 1.0); }";

    fn active() -> ActiveSceneMaterials {
        ActiveSceneMaterials::from_scene(
            &Scene::from_json(
                r#"{
                "name":"material-test",
                "entities":[
                    {"id":"left","components":[{"kind":"Transform","data":[-5,0,0]},
                      {"kind":"WaterSurface","data":{"size":[3,5]}}]},
                    {"id":"right","components":[{"kind":"Transform","data":[5,0,0]},
                      {"kind":"WaterSurface","data":{"size":[3,5]}}]},
                    {"id":"smoke","components":[{"kind":"Transform","data":[-1.7,0,0]},
                      {"kind":"ParticleEmitter","data":{"size":1.45}}]},
                    {"id":"fire","components":[{"kind":"Transform","data":[1.7,0,0]},
                      {"kind":"ParticleEmitter","data":{"size":1.45,"effect":"fire"}}]}
                ]
            }"#,
            )
            .unwrap(),
        )
    }

    #[test]
    fn sources_are_renderable_and_reject_new_bindings_and_loops() {
        for (_, source) in DEFAULTS {
            parse(source).unwrap();
        }
        assert!(parse(FLAT).is_ok());
        assert!(parse("invalid WGSL").is_err());
        assert!(parse(&format!("var<private> hidden: f32;\n{FLAT}")).is_err());
        assert!(parse(&format!("fn spins() {{ loop {{}} }}\n{FLAT}")).is_err());
        assert!(parse(&format!(
            "@compute @workgroup_size(1) fn extra() {{}}\n{FLAT}"
        ))
        .is_err());
    }

    #[test]
    fn loading_and_switching_scenes_scopes_edits() {
        let active = active();
        let live = LiveMaterialShaders::default();
        let ids: Vec<_> = active.ids().cloned().collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(ids[0].kind, ids[1].kind);
        assert_ne!(ids[0], ids[1]);
        assert_eq!(active.preview_bounds(&ids[0]).unwrap().0.x, -5.0);
        assert_eq!(active.preview_bounds(&ids[3]).unwrap().0.x, 1.7);
        live.set_active(&active);
        live.0
            .lock()
            .unwrap()
            .overrides
            .insert(ids[0].clone(), FLAT.into());
        let (send, receive) = mpsc::channel();
        live.submit(ids[1].clone(), None, send);
        assert_eq!(live.source(&ids[0]), FLAT);
        assert_eq!(live.source(&ids[1]), WATER);
        live.set_active(&active.with_scope("second-document"));
        assert_eq!(live.source(&ids[0]), WATER);
        assert!(receive.try_recv().unwrap().is_err());
    }

    #[test]
    #[ignore = "requires a wgpu adapter; runs headless with a Vulkan adapter"]
    fn offscreen_materials_render_validate_and_reset_per_instance() {
        use bevy::{
            app::PluginsState,
            core_pipeline::tonemapping::Tonemapping,
            render::{
                camera::RenderTarget,
                gpu_readback::{Readback, ReadbackComplete},
                pipelined_rendering::PipelinedRenderingPlugin,
            },
            time::TimeUpdateStrategy,
            window::ExitCondition,
            winit::WinitPlugin,
        };

        #[derive(Resource, Default)]
        struct Frame(Vec<u8>);
        const SIZE: u32 = 256;

        fn capture(app: &mut App) -> Vec<u8> {
            for _ in 0..8 {
                app.update();
                app.sub_app(RenderApp)
                    .world()
                    .resource::<RenderDevice>()
                    .poll(Maintain::Wait);
            }
            let frame = app.world().resource::<Frame>().0.clone();
            assert_eq!(frame.len(), (SIZE * SIZE * 4) as usize);
            frame
        }
        fn peak(frame: &[u8], left: u32, right: u32, value: impl Fn(&[u8]) -> i32) -> i32 {
            frame
                .chunks_exact((SIZE * 4) as usize)
                .flat_map(|row| {
                    row.chunks_exact(4)
                        .skip(left as usize)
                        .take((right - left) as usize)
                })
                .map(value)
                .max()
                .unwrap()
        }

        let active = active();
        let ids: Vec<_> = active.ids().cloned().collect();
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                })
                .disable::<WinitPlugin>()
                .disable::<PipelinedRenderingPlugin>(),
        )
        .add_plugins(SceneMaterialPlugin)
        .insert_resource(active)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
        .insert_resource(ClearColor(Color::BLACK))
        .init_resource::<Frame>();
        while app.plugins_state() == PluginsState::Adding {
            std::thread::yield_now();
        }
        app.finish();
        app.cleanup();

        let mut image = Image::new_fill(
            Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            &[0; 4],
            TextureFormat::Bgra8UnormSrgb,
            default(),
        );
        image.texture_descriptor.usage |=
            TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut().spawn((
            Camera3d::default(),
            Camera {
                target: RenderTarget::Image(image.clone()),
                ..default()
            },
            Msaa::Sample4,
            Tonemapping::None,
            Transform::from_xyz(0.0, 7.0, 12.0).looking_at(Vec3::new(0.0, 0.6, 0.0), Vec3::Y),
        ));
        app.world_mut().spawn(Readback::texture(image)).observe(
            |event: Trigger<ReadbackComplete>, mut frame: ResMut<Frame>| {
                frame.0.clone_from(&event.event().0);
            },
        );

        let baseline = capture(&mut app);
        assert!(
            peak(&baseline, 20, 64, |p| i32::from(p[0]) - i32::from(p[2])) > 25,
            "left water must be visible"
        );
        assert!(
            peak(&baseline, 192, 236, |p| i32::from(p[0]) - i32::from(p[2])) > 25,
            "right water must be visible"
        );
        assert!(
            peak(&baseline, 95, 115, |p| i32::from(p[1])) > 45,
            "smoke must be visible"
        );
        assert!(
            peak(&baseline, 140, 162, |p| i32::from(p[2]) - i32::from(p[0])) > 70,
            "fire must be visible"
        );
        let live = app.world().resource::<LiveMaterialShaders>().clone();
        let (send, receive) = mpsc::channel();
        live.submit(ids[0].clone(), Some(FLAT.into()), send);
        let changed = capture(&mut app);
        receive.try_recv().unwrap().unwrap();
        assert_ne!(baseline, changed);
        assert!(peak(&changed, 20, 64, |p| i32::from(p[2]) - i32::from(p[1])) > 90);
        for (before, after) in baseline
            .chunks_exact((SIZE * 4) as usize)
            .zip(changed.chunks_exact((SIZE * 4) as usize))
        {
            assert_eq!(before[(SIZE * 2) as usize..], after[(SIZE * 2) as usize..]);
        }
        assert_eq!(live.source(&ids[0]), FLAT);
        assert_eq!(live.source(&ids[1]), WATER);

        let (send, receive) = mpsc::channel();
        live.submit(ids[0].clone(), Some("broken shader".into()), send);
        assert_eq!(changed, capture(&mut app));
        assert!(receive.try_recv().unwrap().is_err());
        assert_eq!(live.source(&ids[0]), FLAT);

        let (send, receive) = mpsc::channel();
        live.submit_with_deadline(ids[0].clone(), None, Instant::now(), send);
        assert!(receive.try_recv().unwrap().is_err());
        assert_eq!(live.source(&ids[0]), FLAT);

        let (send, receive) = mpsc::channel();
        live.submit(ids[0].clone(), None, send);
        assert_eq!(baseline, capture(&mut app));
        receive.try_recv().unwrap().unwrap();
        assert_eq!(live.source(&ids[0]), WATER);
    }
}
