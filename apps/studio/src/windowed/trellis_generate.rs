use super::{
    modeling_gpu,
    reference_images::ReferenceImage,
    trellis_background,
    trellis_setup::{Paths, FILES as MODELS},
    trellis_shape_decoder::ShapeDecoder,
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use trellis2::{
    attention::{self, AttentionShape},
    dino_encoder::DinoEncoder,
    gpu::Vulkan,
    input, mesh,
    q4::Matrix,
    ss_decoder::SparseStructureDecoder,
    structure_flow::{denormalize_shape, structure_coords, Flow, Stage},
};

const PARAM_BYTES: usize = 4 * size_of::<u32>();
const STEPS: usize = 12;
const CASCADE_TOKEN_LIMIT: usize = 49_152;
// The pinned TRELLIS attention API stores each token axis in 16 bits.
const MAX_ATTENTION_TOKENS: usize = u16::MAX as usize;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub(super) enum Resolution {
    #[default]
    #[serde(rename = "512")]
    R512,
    #[serde(rename = "1024")]
    R1024,
    #[serde(rename = "1536")]
    R1536,
}

impl Resolution {
    pub(super) const ALL: [Self; 3] = [Self::R512, Self::R1024, Self::R1536];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::R512 => "512",
            Self::R1024 => "1024",
            Self::R1536 => "1536",
        }
    }

    fn side(self) -> u32 {
        match self {
            Self::R512 => 512,
            Self::R1024 => 1024,
            Self::R1536 => 1536,
        }
    }

    fn cascade(self) -> bool {
        self != Self::R512
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Budget(u32);

impl Budget {
    pub(super) fn gib(gib: u32) -> Self {
        Self(gib)
    }

    pub(super) fn label(self) -> String {
        match self.0 {
            0 => "CPU only".into(),
            gib => format!("{gib} GB"),
        }
    }

    fn bytes(self) -> usize {
        usize::try_from(u64::from(self.0) * modeling_gpu::GIB).unwrap_or(usize::MAX)
    }

    fn open_gpu(self) -> io::Result<Option<Vulkan>> {
        if self.0 == 0 {
            return Ok(None);
        }
        let gpu = Vulkan::open(None, false).map_err(|err| {
            io::Error::other(format!(
                "TRELLIS.2 could not open Vulkan: {err}. Select CPU only to run without a GPU."
            ))
        })?;
        // Enforce the cap again on the device the compute job actually opened.
        modeling_gpu::limit_for_adapter(gpu.info()).verify(self.0)?;
        Ok(Some(gpu))
    }
}

enum Event {
    Status(String),
    Phase(Phase, String),
    Done(Result<Generated, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Checkpoints,
    Reference,
    EncodeCoarse,
    SampleStructure,
    DecodeStructure,
    SampleCoarse,
    Subdivide,
    EncodeFine,
    SampleFine,
    DecodeShape,
    Mesh,
    Write,
}

impl Phase {
    // Count completed phases, not wall-clock time. The cascade adds three
    // phases between coarse sampling and final decoding.
    fn percent(self, cascade: bool) -> u8 {
        let skipped = if cascade {
            0
        } else {
            Self::DecodeShape as u16 - Self::Subdivide as u16
        };
        let completed = self as u16
            - if self as u16 >= Self::DecodeShape as u16 {
                skipped
            } else {
                0
            };
        let total = Self::Write as u16 + 1 - skipped;
        (completed * 100 / total) as u8
    }
}

pub(super) struct Generated {
    pub(super) path: PathBuf,
    pub(super) resolution: u32,
}

pub(super) struct Job {
    events: Mutex<mpsc::Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    stage: String,
    phase: Phase,
    resolution: Resolution,
    started: Instant,
    phase_started: Instant,
}

impl Job {
    pub(super) fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.stage = "Cancelling TRELLIS.2…".into();
    }

    pub(super) fn status(&self) -> String {
        let elapsed = self.started.elapsed();
        let frame = ["|", "/", "-", "\\"][(elapsed.as_millis() / 140 % 4) as usize];
        let total = elapsed_label(elapsed);
        let stage = &self.stage;
        if self.cancel.load(Ordering::Relaxed) || self.phase == Phase::Checkpoints {
            format!("{frame}  {total} elapsed\n{stage}")
        } else {
            let percent = self.phase.percent(self.resolution.cascade());
            let phase_time = elapsed_label(self.phase_started.elapsed());
            format!("{frame}  {percent}% of stages · {total} elapsed\n{stage} ({phase_time})")
        }
    }
}

fn elapsed_label(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(super) fn start(
    root: &Path,
    image: ReferenceImage,
    budget: Budget,
    resolution: Resolution,
) -> Result<Job, String> {
    let paths = Paths::current();
    let output = root.join("generated");
    let (send, events) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let started = Instant::now();
    std::thread::Builder::new()
        .name("arcana-trellis".into())
        .spawn(move || {
            let run = || -> Result<Generated, String> {
                let models = paths
                    .ready(resolution.cascade(), |stage| {
                        if worker_cancel.load(Ordering::Relaxed) {
                            anyhow::bail!("Generation cancelled.");
                        }
                        let _ = send.send(Event::Status(stage.to_owned()));
                        Ok(())
                    })
                    .map_err(|error| format!("Could not check TRELLIS.2 checkpoints: {error:#}"))?
                    .ok_or_else(|| format!(
                        "TRELLIS.2 {} checkpoints are missing or incomplete. Reopen Studio to install them or set ARCANA_TRELLIS_MODELS to a complete GGUF directory.",
                        resolution.label(),
                    ))?;
                let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
                let image = image.write_to(temp.path(), 0)?;
                generate(
                    &paths, models, &image, &output, budget, resolution, &worker_cancel,
                    |event| { let _ = send.send(event); },
                )
                .map_err(|err| err.to_string())
            };
            let _ = send.send(Event::Done(run()));
        })
        .map_err(|err| format!("Could not start TRELLIS.2: {err}"))?;
    Ok(Job {
        events: Mutex::new(events),
        cancel,
        phase: Phase::Checkpoints,
        resolution,
        started,
        phase_started: started,
        stage: format!(
            "Starting TRELLIS.2 {} · {}",
            resolution.label(),
            budget.label()
        ),
    })
}

impl Job {
    pub(super) fn poll(&mut self) -> Option<Result<Generated, String>> {
        let events = self
            .events
            .get_mut()
            .expect("TRELLIS receiver mutex poisoned");
        let result = loop {
            match events.try_recv() {
                Ok(Event::Status(stage)) => {
                    if !self.cancel.load(Ordering::Relaxed) {
                        self.stage = stage;
                    }
                }
                Ok(Event::Phase(phase, stage)) => {
                    if !self.cancel.load(Ordering::Relaxed) {
                        self.stage = stage;
                        if self.phase != phase {
                            self.phase = phase;
                            self.phase_started = Instant::now();
                        }
                    }
                }
                Ok(Event::Done(result)) => break result,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err("TRELLIS.2 worker stopped.".into())
                }
            }
        };
        Some(if self.cancel.load(Ordering::Relaxed) {
            Err("Generation cancelled.".into())
        } else {
            result
        })
    }
}

struct Compute<'a> {
    gpu: Option<Vulkan>,
    bytes: usize,
    cancel: &'a AtomicBool,
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::other("TRELLIS.2 generation cancelled."));
    }
    Ok(())
}

// Includes the packed weight upload (padded to four bytes), the parameter
// buffer, one input, one output and one output-sized readback.
fn projection_rows(bytes: usize, matrix: &Matrix<'_>) -> usize {
    let fixed = matrix.bytes().len().next_multiple_of(4) + PARAM_BYTES;
    let per_row = (matrix.inputs() + 2 * matrix.outputs()) * size_of::<f32>();
    bytes.saturating_sub(fixed) / per_row
}

fn attention_bytes(q: usize, k: usize, v: usize) -> usize {
    // Q, K, V, output, readback and four u32 parameters.
    q.saturating_mul(3)
        .saturating_add(k)
        .saturating_add(v)
        .saturating_mul(size_of::<f32>())
        .saturating_add(PARAM_BYTES)
}

impl Compute<'_> {
    fn project(&self, matrix: &Matrix<'_>, x: &[f32]) -> io::Result<Vec<f32>> {
        check_cancel(self.cancel)?;
        let batch = matrix.batch_size(x)?;
        let rows = projection_rows(self.bytes, matrix).min(batch);
        if let Some(gpu) = self.gpu.as_ref().filter(|_| rows != 0) {
            if rows == batch {
                return gpu.project(matrix, x).or_else(|_| matrix.project(x));
            }
            let mut output = Vec::new();
            for chunk in x.chunks(rows * matrix.inputs()) {
                check_cancel(self.cancel)?;
                output.extend(
                    gpu.project(matrix, chunk)
                        .or_else(|_| matrix.project(chunk))?,
                );
            }
            return Ok(output);
        }

        // Also chunk the CPU fallback so cancellation is checked on large batches.
        let mut output = Vec::new();
        for chunk in x.chunks(16 * matrix.inputs()) {
            check_cancel(self.cancel)?;
            output.extend(matrix.project(chunk)?);
        }
        Ok(output)
    }

    fn attention(
        &self,
        shape: AttentionShape,
        q: &[f32],
        k: &[f32],
        v: &[f32],
    ) -> io::Result<Vec<f32>> {
        check_cancel(self.cancel)?;
        batched_attention(self.bytes, shape, q, k, v, |bytes, shape, q, k, v| {
            check_cancel(self.cancel)?;
            if let Some(gpu) = self.gpu.as_ref().filter(|_| bytes <= self.bytes) {
                return gpu
                    .attention(shape, q, k, v)
                    .or_else(|_| attention::reference(shape, q, k, v));
            }
            attention::reference(shape, q, k, v)
        })
    }
}

// Every query sees the full set of keys and values for its head, so
// splitting by head or query does not change the attention window.
fn batched_attention(
    budget: usize,
    shape: AttentionShape,
    q: &[f32],
    k: &[f32],
    v: &[f32],
    mut dispatch: impl FnMut(usize, AttentionShape, &[f32], &[f32], &[f32]) -> io::Result<Vec<f32>>,
) -> io::Result<Vec<f32>> {
    let bytes = attention_bytes(q.len(), k.len(), v.len());
    let q_head = shape.query_tokens.saturating_mul(shape.channels);
    let kv_head = shape.key_tokens.saturating_mul(shape.channels);
    if bytes <= budget
        || q_head == 0
        || kv_head == 0
        || shape.heads == 0
        || q_head.checked_mul(shape.heads) != Some(q.len())
        || kv_head.checked_mul(shape.heads) != Some(k.len())
        || k.len() != v.len()
    {
        return dispatch(bytes, shape, q, k, v);
    }
    let mut result = Vec::with_capacity(q.len());
    let head_bytes = attention_bytes(q_head, kv_head, kv_head) - PARAM_BYTES;
    let heads_per_dispatch = budget.saturating_sub(PARAM_BYTES) / head_bytes;
    if heads_per_dispatch > 0 {
        for first in (0..shape.heads).step_by(heads_per_dispatch) {
            let end = first.saturating_add(heads_per_dispatch).min(shape.heads);
            let q = &q[first * q_head..end * q_head];
            let k = &k[first * kv_head..end * kv_head];
            let v = &v[first * kv_head..end * kv_head];
            let subshape = AttentionShape {
                heads: end - first,
                ..shape
            };
            result.extend(dispatch(
                attention_bytes(q.len(), k.len(), v.len()),
                subshape,
                q,
                k,
                v,
            )?);
        }
    } else {
        let per_query = attention_bytes(shape.channels, 0, 0) - PARAM_BYTES;
        let rows = budget.saturating_sub(attention_bytes(0, kv_head, kv_head)) / per_query;
        // If even one query exceeds the limit, dispatch short chunks to CPU.
        let rows = if rows == 0 { 16 } else { rows };
        for (head, q) in q.chunks_exact(q_head).enumerate() {
            let k = &k[head * kv_head..(head + 1) * kv_head];
            let v = &v[head * kv_head..(head + 1) * kv_head];
            for q in q.chunks(rows.min(shape.query_tokens) * shape.channels) {
                let subshape = AttentionShape {
                    heads: 1,
                    query_tokens: q.len() / shape.channels,
                    ..shape
                };
                result.extend(dispatch(
                    attention_bytes(q.len(), k.len(), v.len()),
                    subshape,
                    q,
                    k,
                    v,
                )?);
            }
        }
    }
    Ok(result)
}

fn image_features(
    models: &Path,
    image: &image::RgbImage,
    side: u32,
    compute: &Compute<'_>,
) -> io::Result<Vec<f32>> {
    let image = input::normalize(image, side).map_err(io::Error::other)?;
    let features = DinoEncoder::load(models.join(MODELS[0]))
        .map_err(io::Error::other)?
        .forward(
            &image,
            |m, x| compute.project(m, x),
            |q, k, v, heads, tokens, channels| {
                let shape = AttentionShape {
                    heads,
                    query_tokens: tokens,
                    key_tokens: tokens,
                    channels,
                };
                compute.attention(shape, q, k, v)
            },
        )
        .map_err(io::Error::other)?
        .flatten_all()
        .and_then(|tensor| tensor.to_vec1::<f32>())
        .map_err(io::Error::other)?;
    if !features.iter().all(|x| x.is_finite()) {
        return Err(io::Error::other(
            "TRELLIS.2 produced a non-finite image embedding.",
        ));
    }
    Ok(features)
}

fn sample_shape(
    checkpoint: PathBuf,
    coords: &[[i32; 3]],
    features: &[f32],
    seed: u32,
    compute: &Compute<'_>,
) -> io::Result<Vec<f32>> {
    let mut latent = trellis2::seeded_shape_noise(seed, coords.len() * Stage::Shape.channels());
    Flow::load(checkpoint, Stage::Shape)?.sample(
        &mut latent,
        coords,
        features,
        &Stage::Shape.sampler(STEPS),
        |m, x| compute.project(m, x),
        |shape, q, k, v| compute.attention(shape, q, k, v),
    )?;
    denormalize_shape(&mut latent)?;
    Ok(latent)
}

fn cascade_grid(
    coords: &[[i32; 3]],
    target: u32,
    token_limit: usize,
    cancel: &AtomicBool,
) -> io::Result<(u32, Vec<[i32; 3]>)> {
    // Upstream uses each subdivided voxel's center and quantizes it to the
    // target latent grid (one latent cell per 16 output voxels).
    let steps = target
        .checked_sub(1024)
        .ok_or_else(|| io::Error::other("Invalid TRELLIS.2 cascade resolution."))?
        / 128;
    for step in (0..=steps).rev() {
        let side = 1024 + step * 128;
        check_cancel(cancel)?;
        let cells = (side / 16) as i32;
        let mut unique: Vec<_> = coords
            .iter()
            .map(|coord| coord.map(|axis| ((2 * axis + 1) * cells) / 1024))
            .collect();
        unique.sort_unstable();
        unique.dedup();
        if unique.len() < token_limit || side == 1024 {
            if unique.len() > MAX_ATTENTION_TOKENS {
                return Err(io::Error::other(format!(
                    "TRELLIS.2 found {} shape cells at 1024, above the attention limit of {MAX_ATTENTION_TOKENS}. Try the 512 preset or a simpler reference.",
                    unique.len()
                )));
            }
            return Ok((side, unique));
        }
    }
    Err(io::Error::other("Invalid TRELLIS.2 cascade resolution."))
}

#[allow(clippy::too_many_arguments)]
fn generate(
    paths: &Paths,
    models: &Path,
    image: &Path,
    output: &Path,
    budget: Budget,
    resolution: Resolution,
    cancel: &AtomicBool,
    progress: impl Fn(Event),
) -> io::Result<Generated> {
    check_cancel(cancel)?;
    let label = budget.label();
    let stage = |phase, name: &str| {
        check_cancel(cancel)?;
        progress(Event::Phase(phase, format!("TRELLIS.2 · {name} · {label}")));
        Ok::<_, io::Error>(())
    };
    stage(Phase::Reference, "Preparing reference image")?;
    let gpu = budget.open_gpu()?;
    let compute = Compute {
        gpu,
        bytes: budget.bytes(),
        cancel,
    };
    let seed = rand::random::<u32>();

    let image = trellis_background::prepare(image, || {
        let background = paths
            .background(|status| {
                check_cancel(cancel)?;
                progress(Event::Status(status.to_owned()));
                Ok(())
            })
            .map_err(io::Error::other)?;
        stage(Phase::Reference, "Removing image background locally")?;
        Ok(background)
    })?;
    stage(Phase::EncodeCoarse, "Encoding image at 512")?;
    let features = image_features(models, &image, 512, &compute)?;

    stage(Phase::SampleStructure, "Sampling structure")?;
    let coords = {
        let coords = structure_coords();
        let mut latent = trellis2::seeded_noise(seed, coords.len() * Stage::Structure.channels());
        Flow::load(models.join(MODELS[1]), Stage::Structure)?.sample(
            &mut latent,
            &coords,
            &features,
            &Stage::Structure.sampler(STEPS),
            |m, x| compute.project(m, x),
            |shape, q, k, v| compute.attention(shape, q, k, v),
        )?;
        stage(Phase::DecodeStructure, "Decoding structure")?;
        SparseStructureDecoder::load(models.join(MODELS[2]))?.decode(&latent)?
    };
    if coords.is_empty() {
        return Err(io::Error::other("TRELLIS.2 produced an empty structure."));
    }

    stage(Phase::SampleCoarse, "Sampling shape at 512")?;
    let latent = sample_shape(models.join(MODELS[3]), &coords, &features, seed, &compute)?;
    drop(features);
    let mut decoder = ShapeDecoder::load(models.join(MODELS[4]))?;
    let (side, coords, latent) = if resolution.cascade() {
        stage(Phase::Subdivide, "Subdividing the coarse shape")?;
        let fine = decoder.upsample(&latent, &coords, |m, x| compute.project(m, x))?;
        drop(latent);
        let (side, coords) = cascade_grid(&fine, resolution.side(), CASCADE_TOKEN_LIMIT, cancel)?;
        drop(fine);
        stage(Phase::EncodeFine, "Encoding image at 1024")?;
        let features = image_features(models, &image, 1024, &compute)?;
        stage(Phase::SampleFine, &format!("Sampling shape at {side}"))?;
        let latent = sample_shape(
            models.join(MODELS[5]),
            &coords,
            &features,
            seed.wrapping_add(1),
            &compute,
        )?;
        (side, coords, latent)
    } else {
        (512, coords, latent)
    };
    stage(Phase::DecodeShape, &format!("Decoding shape at {side}"))?;
    let decoded = decoder.decode(&latent, &coords, side, |m, x| compute.project(m, x))?;
    drop(compute);

    stage(Phase::Mesh, "Building the mesh and closing small holes")?;
    let mut mesh = mesh::dual_grid_to_mesh(&decoded.coords, &decoded.feats7, side)?;
    drop(decoded);
    super::trellis_mesh::close_pinholes(&mut mesh.vertices, &mut mesh.triangles);

    stage(Phase::Write, "Writing GLB")?;
    std::fs::create_dir_all(output)?;
    let temp = tempfile::NamedTempFile::new_in(output)?;
    mesh::write_glb(temp.path(), &mesh)?;
    check_cancel(cancel)?;
    let path = output.join(format!("trellis-{seed:08x}.glb"));
    temp.persist_noclobber(&path)?;
    Ok(Generated {
        path,
        resolution: side,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_counts_only_finished_stages_for_each_pipeline() {
        assert_eq!(Phase::Checkpoints.percent(false), 0);
        assert_eq!(Phase::Reference.percent(false), 11);
        assert_eq!(Phase::DecodeShape.percent(false), 66);
        assert_eq!(Phase::Write.percent(false), 88);
        assert_eq!(Phase::Checkpoints.percent(true), 0);
        assert_eq!(Phase::Subdivide.percent(true), 50);
        assert_eq!(Phase::SampleFine.percent(true), 66);
        assert_eq!(Phase::DecodeShape.percent(true), 75);
        assert_eq!(Phase::Write.percent(true), 91);
        assert_eq!(elapsed_label(Duration::from_secs(3605)), "60:05");
    }

    #[test]
    fn cascade_quantizes_voxel_centers_and_sorts_unique_latent_cells() {
        let cancel = AtomicBool::new(false);
        let coords = [[511, 511, 511], [0, 5, 8], [0, 0, 0], [0, 0, 0]];
        assert_eq!(
            cascade_grid(&coords, 1536, 10, &cancel).unwrap(),
            (1536, vec![[0, 0, 0], [0, 1, 1], [95, 95, 95]])
        );
        assert_eq!(
            cascade_grid(&coords, 1024, 10, &cancel).unwrap(),
            (1024, vec![[0, 0, 0], [0, 0, 1], [63, 63, 63]])
        );
    }

    #[test]
    fn cascade_steps_down_under_token_pressure_and_keeps_its_floor() {
        let cancel = AtomicBool::new(false);
        let coords = [[0, 0, 0], [5, 0, 0]];
        assert_eq!(
            cascade_grid(&coords, 1536, 2, &cancel).unwrap(),
            (1408, vec![[0, 0, 0]])
        );
        assert_eq!(
            cascade_grid(&coords, 1536, 1, &cancel).unwrap(),
            (1024, vec![[0, 0, 0]])
        );
        cancel.store(true, Ordering::Relaxed);
        assert!(cascade_grid(&coords, 1536, 2, &cancel).is_err());
    }

    #[test]
    fn cascade_rejects_more_cells_than_attention_can_address_at_1024() {
        let coords: Vec<_> = (0..65_536)
            .map(|i| [i % 64 * 8, i / 64 % 64 * 8, i / (64 * 64) * 8])
            .collect();
        let err =
            cascade_grid(&coords, 1024, CASCADE_TOKEN_LIMIT, &AtomicBool::new(false)).unwrap_err();
        assert!(err.to_string().contains("attention limit"));
    }

    #[test]
    fn projection_budget_counts_padding_parameters_and_readback() {
        let weight = [0; 18];
        let matrix = Matrix::new(&weight, 32, 1).unwrap();
        assert_eq!(projection_rows(171, &matrix), 0);
        assert_eq!(projection_rows(172, &matrix), 1);
        assert_eq!(projection_rows(308, &matrix), 2);
    }

    #[test]
    fn attention_budget_counts_all_buffers() {
        assert_eq!(attention_bytes(128, 64, 64), 2064);
        assert_eq!(attention_bytes(usize::MAX, 1, 1), usize::MAX);
    }

    #[test]
    fn attention_batches_preserve_full_context_and_order() {
        let shape = AttentionShape {
            heads: 3,
            query_tokens: 5,
            key_tokens: 3,
            channels: 4,
        };
        let data: Vec<_> = (0..60).map(|i| (i as f32 / 14.0).sin()).collect();
        let (q, k, v) = (&data[..], &data[..36], &data[17..53]);
        let reference = attention::reference(shape, q, k, v).unwrap();
        let mut calls = 0;
        for budget in [attention_bytes(40, 24, 24), attention_bytes(8, 12, 12)] {
            let result = batched_attention(budget, shape, q, k, v, |bytes, s, q, k, v| {
                calls += 1;
                assert!(bytes <= budget);
                attention::reference(s, q, k, v)
            })
            .unwrap();
            assert_eq!(result, reference);
        }
        assert_eq!(calls, 11);
    }

    #[test]
    fn budget_choices_convert_to_gibibytes() {
        let cpu = Budget::gib(0);
        assert_eq!(cpu.label(), "CPU only");
        assert_eq!(cpu.bytes(), 0);
        assert!(cpu.open_gpu().unwrap().is_none());
        for gib in [1, 6, 22, 46] {
            let budget = Budget::gib(gib);
            assert_eq!(budget.bytes() as u64, u64::from(gib) * modeling_gpu::GIB);
            assert_eq!(budget.label(), format!("{gib} GB"));
        }
    }

    #[test]
    fn cpu_budget_preserves_projection_and_honors_cancellation() {
        let weights = [0; 18];
        let matrix = Matrix::new(&weights, 32, 1).unwrap();
        let input = vec![1.0; 32 * 19];
        let cancel = AtomicBool::new(false);
        let compute = Compute {
            gpu: None,
            bytes: 0,
            cancel: &cancel,
        };
        assert_eq!(
            compute.project(&matrix, &input).unwrap(),
            matrix.project(&input).unwrap()
        );
        cancel.store(true, Ordering::Relaxed);
        assert!(compute.project(&matrix, &input).is_err());
    }

    #[test]
    #[ignore = "requires a discrete Vulkan GPU and ARCANA_TEST_VRAM_CAP_GIB"]
    fn detected_vulkan_budget_is_enforced_on_the_compute_adapter() {
        let expected: u32 = std::env::var("ARCANA_TEST_VRAM_CAP_GIB")
            .expect("set the expected GPU budget in GiB")
            .parse()
            .unwrap();
        assert!(expected > 0);
        assert_eq!(modeling_gpu::detected_limit().max_gib(), expected);
        assert!(Budget::gib(expected).open_gpu().unwrap().is_some());
        let rejected = Budget::gib(expected + 1)
            .open_gpu()
            .err()
            .expect("the compute adapter must reject the over-budget job");
        assert!(rejected
            .to_string()
            .contains(&format!("at most {expected} GB")));
    }

    #[test]
    #[ignore = "requires hardware Vulkan"]
    fn constrained_vulkan_matches_auto_and_cpu() {
        let cancel = AtomicBool::new(false);
        let mut compute = Compute {
            gpu: Some(Vulkan::open(None, false).unwrap()),
            bytes: usize::MAX,
            cancel: &cancel,
        };
        let mut weights = [0x98; 18 * 8];
        for block in weights.chunks_exact_mut(18) {
            block[..2].copy_from_slice(&[0, 0x3c]); // FP16 scale of one
        }
        let matrix = Matrix::new(&weights, 32, 8).unwrap();
        let data: Vec<_> = (0..1024).map(|i| (i as f32).sin()).collect();
        let shape = AttentionShape {
            heads: 2,
            query_tokens: 16,
            key_tokens: 8,
            channels: 8,
        };
        let (q, k, v) = (&data[..256], &data[256..384], &data[384..512]);
        let gpu = compute.gpu.as_ref().unwrap();
        let expected_projection = gpu.project(&matrix, &data).unwrap();
        let expected_attention = gpu.attention(shape, q, k, v).unwrap();
        let budget = attention_bytes(16, 64, 64);
        assert!(projection_rows(budget, &matrix) < 32);
        for bytes in [budget, 0] {
            compute.bytes = bytes;
            let projected = compute.project(&matrix, &data).unwrap();
            let attended = compute.attention(shape, q, k, v).unwrap();
            for (actual, expected) in projected
                .iter()
                .zip(&expected_projection)
                .chain(attended.iter().zip(&expected_attention))
            {
                assert!((actual - expected).abs() <= 1e-5, "{actual} vs {expected}");
            }
        }
    }
}
