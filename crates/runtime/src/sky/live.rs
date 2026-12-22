//! Session-only sky previews. Candidate pipelines are isolated from Bevy's
//! bundled shader handle so a failed compile cannot invalidate the live sky.

use super::*;
use bevy::render::Extract;
use std::{
    collections::{HashMap, HashSet},
    sync::{mpsc::Sender, Arc, Mutex},
    time::{Duration, Instant},
};
use wgpu::naga::{self, Expression, Statement};

const BUNDLED: &str = include_str!("../sky.wgsl");
const MAX_BYTES: usize = 32 * 1024;
const REQUEST_LIFETIME: Duration = Duration::from_secs(7);
// Shared across nested loops and function calls in one vertex/fragment invocation.
const LIVE_LOOP_BUDGET: u32 = 512;
const VIEW_IMPORT: &str = "#import bevy_render::view::View";
// Only for older live drafts that use the legacy import. Keep this prefix in
// sync with sky.wgsl and Bevy's ViewUniform, which the bind group supplies.
const VIEW_PREFIX: &str = "\
struct View {
    clip_from_world: mat4x4<f32>,
    unjittered_clip_from_world: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    world_from_view: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    clip_from_view: mat4x4<f32>,
    view_from_clip: mat4x4<f32>,
    world_position: vec3<f32>,
    exposure: f32,
};\n";

type Reply = Sender<Result<(), String>>;
type PipelineKey = (TextureFormat, u32);

/// Temporary live WGSL for the procedural sky; never writes project files.
#[derive(Clone, Default, Resource)]
pub struct LiveSkyShader(Arc<Mutex<Shared>>);

#[derive(Default)]
struct Shared {
    active: Option<String>,
    pending: Option<Request>,
    busy: bool,
}

struct Request {
    source: Option<String>,
    reply: Reply,
    deadline: Instant,
}

impl LiveSkyShader {
    /// Currently installed source (the bundled shader if no preview is active).
    pub fn source(&self) -> String {
        self.0
            .lock()
            .unwrap()
            .active
            .as_deref()
            .unwrap_or(BUNDLED)
            .to_owned()
    }

    /// Queue a full WGSL replacement, or restore the bundled sky with `None`.
    /// The reply confirms pipeline creation and replacement, or reports a diagnostic.
    pub fn submit(&self, source: Option<String>, reply: Reply) {
        let mut shared = self.0.lock().unwrap();
        let error = match &source {
            Some(source) if source.trim().is_empty() || source.len() > MAX_BYTES => {
                Some("Sky WGSL must be nonempty and at most 32 KiB.")
            }
            _ if shared.busy => Some("Another sky shader request is still running."),
            _ => None,
        };
        if let Some(error) = error {
            let _ = reply.send(Err(error.into()));
            return;
        }
        shared.busy = true;
        shared.pending = Some(Request {
            source,
            reply,
            deadline: Instant::now() + REQUEST_LIFETIME,
        });
    }
}

pub(super) fn extract(mut commands: Commands, live: Extract<Res<LiveSkyShader>>) {
    commands.insert_resource(live.clone());
}

#[derive(Default, Resource)]
pub(super) struct LivePipelines {
    module: Option<wgpu::ShaderModule>,
    variants: HashMap<PipelineKey, Option<RenderPipeline>>,
}

impl LivePipelines {
    pub(super) fn get(&self, key: PipelineKey) -> Option<&RenderPipeline> {
        self.variants.get(&key)?.as_ref()
    }
}

pub(super) fn prepare(
    views: Query<(&ViewTarget, &Msaa), With<SceneSky>>,
    live: Res<LiveSkyShader>,
    mut current: ResMut<LivePipelines>,
    pipeline: Res<SkyPipeline>,
    device: Res<RenderDevice>,
) {
    if current.module.is_none() && !live.0.lock().unwrap().busy {
        return;
    }
    let keys: HashSet<_> = views
        .iter()
        .map(|(target, msaa)| (target.main_texture_format(), msaa.samples()))
        .collect();
    let request = live.0.lock().unwrap().pending.take();
    if let Some(request) = request {
        let candidate = match &request.source {
            _ if Instant::now() >= request.deadline => Err("Sky shader request expired.".into()),
            None => Ok(LivePipelines::default()),
            Some(_) if keys.is_empty() => Err("No active procedural sky camera to preview.".into()),
            Some(source) => build_candidate(source, &keys, &pipeline, device.wgpu_device()),
        };
        let mut shared = live.0.lock().unwrap();
        match candidate {
            Ok(candidate) if Instant::now() < request.deadline => {
                if request.reply.send(Ok(())).is_ok() {
                    *current = candidate;
                    shared.active = request.source;
                }
            }
            Ok(_) => {
                let _ = request
                    .reply
                    .send(Err("Sky shader request expired.".into()));
            }
            Err(error) => {
                let _ = request.reply.send(Err(error));
            }
        }
        shared.busy = false;
    }
    // Offscreen capture cameras can introduce a new format or MSAA setting later.
    // If a new variant fails, only that variant uses the bundled pipeline.
    let current = &mut *current;
    if let Some(module) = &current.module {
        for key in keys {
            current.variants.entry(key).or_insert_with(|| {
                checked(device.wgpu_device(), || {
                    build_pipeline(&pipeline, device.wgpu_device(), module, key)
                })
                .map_err(|error| warn!("Live sky unavailable for {key:?}: {error}"))
                .ok()
            });
        }
    }
}

fn build_candidate(
    source: &str,
    keys: &HashSet<PipelineKey>,
    pipeline: &SkyPipeline,
    device: &wgpu::Device,
) -> Result<LivePipelines, String> {
    let ir = parse(source)?;
    checked(device, || {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("arcana_live_sky"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(ir)),
        });
        let variants = keys
            .iter()
            .map(|&key| (key, Some(build_pipeline(pipeline, device, &module, key))))
            .collect();
        LivePipelines {
            module: Some(module),
            variants,
        }
    })
}

pub(crate) fn checked<T>(device: &wgpu::Device, build: impl FnOnce() -> T) -> Result<T, String> {
    // Declare guards separately so unwinding, too, drops them in LIFO order.
    let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = build();
    let validation = validation.pop();
    let internal = internal.pop();
    let oom = oom.pop();
    let error = bevy::tasks::block_on(validation)
        .or(bevy::tasks::block_on(internal))
        .or(bevy::tasks::block_on(oom));
    error.map_or(Ok(result), |error| Err(error.to_string()))
}

fn build_pipeline(
    pipeline: &SkyPipeline,
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    key: PipelineKey,
) -> RenderPipeline {
    let desc = pipeline.specialize(key);
    let fragment = desc.fragment.unwrap();
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("arcana_live_sky"),
        bind_group_layouts: &[Some(&pipeline.layout)],
        immediate_size: desc.immediate_size,
    });
    device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("arcana_live_sky"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: desc.vertex.entry_point.as_deref(),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: fragment.entry_point.as_deref(),
                compilation_options: Default::default(),
                targets: &fragment.targets,
            }),
            primitive: desc.primitive,
            depth_stencil: desc.depth_stencil,
            multisample: desc.multisample,
            multiview_mask: None,
            cache: None,
        })
        .into()
}

fn parse(source: &str) -> Result<naga::Module, String> {
    // Replace the one supported import after parsing-friendly line preservation.
    // Validate the user module *before* adding our private execution counter.
    let mut text = String::new();
    let mut import = false;
    for line in source.lines() {
        if line.trim() == VIEW_IMPORT {
            if import {
                return Err("The Bevy View import may appear only once.".into());
            }
            import = true;
            text.push('\n');
        } else {
            text.push_str(line);
            text.push('\n');
        }
    }
    if import {
        text.push_str(VIEW_PREFIX);
    }
    let mut module =
        naga::front::wgsl::parse_str(&text).map_err(|error| error.emit_to_string(&text))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|error| error.emit_to_string(&text))?;
    for (_, var) in module.global_variables.iter() {
        match (&var.space, &var.binding) {
            (naga::AddressSpace::Private, None) => {}
            (naga::AddressSpace::Uniform, Some(binding))
                if binding.group == 0 && binding.binding <= 1 => {}
            _ => {
                return Err("Live sky WGSL only supports the sky and view uniform bindings.".into())
            }
        }
    }
    bound_loops(&mut module);
    Ok(module)
}

pub(crate) fn bound_loops(module: &mut naga::Module) {
    let span = naga::Span::UNDEFINED;
    let ty = module.types.insert(
        naga::Type {
            name: None,
            inner: naga::TypeInner::Scalar(naga::Scalar::U32),
        },
        span,
    );
    let init = module.global_expressions.append(
        Expression::Literal(naga::Literal::U32(LIVE_LOOP_BUDGET)),
        span,
    );
    let budget = module.global_variables.append(
        naga::GlobalVariable {
            name: None,
            space: naga::AddressSpace::Private,
            binding: None,
            ty,
            init: Some(init),
            memory_decorations: Default::default(),
        },
        span,
    );
    for function in module
        .functions
        .iter_mut()
        .map(|(_, function)| function)
        .chain(
            module
                .entry_points
                .iter_mut()
                .map(|entry| &mut entry.function),
        )
    {
        guard_block(&mut function.body, &mut function.expressions, budget);
    }
}

fn guard_block(
    block: &mut naga::Block,
    expressions: &mut naga::Arena<Expression>,
    budget: naga::Handle<naga::GlobalVariable>,
) {
    let span = naga::Span::UNDEFINED;
    for statement in block.iter_mut() {
        match statement {
            Statement::Block(block) => guard_block(block, expressions, budget),
            Statement::If { accept, reject, .. } => {
                guard_block(accept, expressions, budget);
                guard_block(reject, expressions, budget);
            }
            Statement::Switch { cases, .. } => {
                for case in cases {
                    guard_block(&mut case.body, expressions, budget);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                guard_block(body, expressions, budget);
                guard_block(continuing, expressions, budget);
                let pointer = expressions.append(Expression::GlobalVariable(budget), span);
                let zero = expressions.append(Expression::Literal(naga::Literal::U32(0)), span);
                let one = expressions.append(Expression::Literal(naga::Literal::U32(1)), span);
                let start = expressions.len();
                let left = expressions.append(Expression::Load { pointer }, span);
                let condition = expressions.append(
                    Expression::Binary {
                        op: naga::BinaryOperator::Equal,
                        left,
                        right: zero,
                    },
                    span,
                );
                let value = expressions.append(
                    Expression::Binary {
                        op: naga::BinaryOperator::Subtract,
                        left,
                        right: one,
                    },
                    span,
                );
                let guard = naga::Block::from_vec(vec![
                    Statement::Emit(expressions.range_from(start)),
                    Statement::If {
                        condition,
                        accept: naga::Block::from_vec(vec![Statement::Break]),
                        reject: naga::Block::new(),
                    },
                    Statement::Store { pointer, value },
                ]);
                body.splice(0..0, guard);
            }
            _ => {}
        }
    }
}
