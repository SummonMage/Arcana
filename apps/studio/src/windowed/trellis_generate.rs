use super::{
    generation_ports::{self as ports, Port},
    modeling_gpu,
    reference_images::ReferenceImage,
    trellis_background,
    trellis_setup::{Availability, Model, Paths},
};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use trellis2::{generation, gpu::Vulkan, mesh};

const STEPS: usize = 12;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub(super) enum Backend {
    #[default]
    Trellis,
    TripoSg,
    Direct3d,
    Worker(Port),
}

impl Backend {
    pub(super) const ALL: [Self; 7] = [
        Self::Trellis, Self::TripoSg, Self::Direct3d,
        Self::Worker(Port::TripoSr), Self::Worker(Port::TripoSf),
        Self::Worker(Port::PartCrafter), Self::Worker(Port::DirectS2),
    ];

    pub(super) fn accepts_mesh(self) -> bool {
        self == Self::Direct3d || matches!(self, Self::Worker(port) if port.accepts_mesh())
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Trellis => "TRELLIS.2",
            Self::TripoSg => "TripoSG",
            Self::Direct3d => "Direct3D-V3 · Refine",
            Self::Worker(port) => port.name(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub(super) enum Resolution {
    #[default]
    #[serde(rename = "512")]
    R512,
    #[serde(rename = "1024")]
    R1024,
    #[serde(rename = "1536")]
    R1536,
    #[serde(rename = "2048")]
    R2048,
}

impl Resolution {
    pub(super) const ALL: [Self; 4] = [Self::R512, Self::R1024, Self::R1536, Self::R2048];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::R512 => "512",
            Self::R1024 => "1024",
            Self::R1536 => "1536",
            Self::R2048 => "2048",
        }
    }

    fn side(self) -> usize {
        match self {
            Self::R512 => 512,
            Self::R1024 => 1024,
            Self::R1536 => 1536,
            Self::R2048 => 2048,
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
    Download(String, mpsc::Sender<bool>),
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
    Remesh,
    Write,
    TripoPrepare,
    TripoEncode,
    TripoDenoise,
    TripoDecode,
}

pub(super) struct Generated {
    pub(super) path: PathBuf,
    pub(super) resolution: u32,
    pub(super) topology: String,
    pub(super) reference_note: String,
}

pub(super) struct Job {
    events: Mutex<mpsc::Receiver<Event>>,
    cancel: Arc<AtomicBool>,
    stage: String,
    phase: Phase,
    backend: Backend,
    download: Option<Mutex<mpsc::Sender<bool>>>,
    started: Instant,
    phase_started: Instant,
}

impl Job {
    pub(super) fn awaiting_download(&self) -> bool {
        self.download.is_some() && !self.cancel.load(Ordering::Relaxed)
    }

    pub(super) fn answer_download(&mut self, accepted: bool) {
        if let Some(sender) = self.download.take() {
            self.stage = if accepted {
                "Starting download…".into()
            } else {
                "Declining download…".into()
            };
            if let Ok(sender) = sender.into_inner() {
                let _ = sender.send(accepted);
            }
        }
    }

    pub(super) fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.download = None;
        self.stage = format!("Cancelling {}…", self.backend.label());
    }

    pub(super) fn status(&self) -> String {
        let elapsed = self.started.elapsed();
        let frame = ["|", "/", "-", "\\"][(elapsed.as_millis() / 140 % 4) as usize];
        let total = elapsed_label(elapsed);
        let stage = &self.stage;
        if self.awaiting_download() {
            stage.clone()
        } else if self.cancel.load(Ordering::Relaxed) || self.phase == Phase::Checkpoints {
            format!("{frame}  {total} elapsed\n{stage}")
        } else {
            let phase_time = elapsed_label(self.phase_started.elapsed());
            format!("{frame}  {total} elapsed\n{stage} ({phase_time} in stage)")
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
    coarse: Option<PathBuf>,
    references: Vec<ReferenceImage>,
    backend: Backend,
    budget: Budget,
    resolution: Resolution,
    visual_check: bool,
) -> Result<Job, String> {
    if backend.accepts_mesh() && coarse.is_none() {
        return Err("Load or generate a mesh before refining it.".into());
    }
    if let Backend::Worker(port) = backend {
        if !Backend::ALL.contains(&backend) && !port.texture() {
            return Err("Not a mesh generator.".into());
        }
        if (port != Port::TripoSf || visual_check) && references.len() != 1 {
            return Err(format!("{} needs one reference image.", port.name()));
        }
    }
    if backend == Backend::Direct3d && references.len() != 1 {
        return Err("Direct3D-V3 needs one reference aligned with the mesh.".into());
    }
    if visual_check && references.is_empty() {
        return Err("Visual checks need a reference image.".into());
    }
    let paths = Paths::current();
    let output = root.join("generated");
    let (send, events) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let started = Instant::now();
    std::thread::Builder::new()
        .name("arcana-local-mesh".into())
        .spawn(move || {
            // Nice is per-thread on Linux. Keep CPU-side model staging and
            // mesh work below the interactive Studio/compositor threads.
            #[cfg(target_os = "linux")]
            unsafe {
                libc::nice(5);
            }
            let run = || -> Result<Generated, String> {
                let progress = |event| {
                    let _ = send.send(event);
                };
                let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
                let images = references
                    .iter()
                    .enumerate()
                    .map(|(index, reference)| reference.write_to(temp.path(), index))
                    .collect::<Result<Vec<_>, _>>()?;
                let texture = matches!(backend, Backend::Worker(port) if port.texture());
                let generate_one = |retry: bool| -> Result<Generated, String> {
                check_cancel(&worker_cancel).map_err(|e| e.to_string())?;
                let seed = rand::random::<u32>();
                let model = match backend {
                    Backend::Worker(port) => {
                        progress(Event::Status(format!("{} · Generating", port.name())));
                        let path = ports::mesh(port, images.first().map(PathBuf::as_path),
                            coarse.as_deref(), &output, seed, retry, &worker_cancel)?;
                        return Ok(Generated {
                            path,
                            resolution: 0,
                            topology: port.name().into(),
                            reference_note: String::new(),
                        });
                    }
                    Backend::Trellis => Model::Trellis {
                        high: resolution.cascade(),
                    },
                    Backend::TripoSg => Model::TripoSg,
                    Backend::Direct3d => Model::Direct3d,
                };
                if backend == Backend::Trellis {
                    progress(Event::Phase(
                        Phase::Checkpoints,
                        "TRELLIS.2 · Checking model files · 0%".into(),
                    ));
                }
                let models = ensure_model(&paths, model, &worker_cancel, &progress)
                    .map_err(|err| err.to_string())?;
                if backend == Backend::Trellis {
                    progress(Event::Phase(
                        Phase::Checkpoints,
                        "TRELLIS.2 · Checking model files · 100%".into(),
                    ));
                }
                match backend {
                    Backend::Worker(_) => unreachable!(),
                    Backend::Direct3d => refine_direct3d(
                        &paths,
                        &models,
                        coarse.as_deref().expect("checked before spawning"),
                        &images[0],
                        &output,
                        budget,
                        seed,
                        &worker_cancel,
                        progress,
                    )
                    .map_err(io::Error::other),
                    Backend::Trellis => generate(
                        &paths, &models, &images, &output, budget, resolution, seed, &worker_cancel,
                        progress,
                    ),
                    Backend::TripoSg => generate_triposg(
                        &paths, &models, &images, &output, budget, resolution, seed, &worker_cancel,
                        progress,
                    ),
                }
                .map_err(|err| err.to_string())
                };
                let first = generate_one(false)?;
                if !visual_check {
                    return Ok(first);
                }
                rank_candidates(first, || generate_one(true), |candidate| {
                    check_cancel(&worker_cancel).map_err(|e| e.to_string())?;
                    progress(Event::Status("Qwen3-VL · Reviewing rendered views".into()));
                    ports::review(&images[0], &candidate.path, texture, &worker_cancel)
                }, &worker_cancel)
            };
            let _ = send.send(Event::Done(run()));
        })
        .map_err(|err| format!("Could not start {}: {err}", backend.label()))?;
    Ok(Job {
        events: Mutex::new(events),
        cancel,
        phase: Phase::Checkpoints,
        backend,
        download: None,
        started,
        phase_started: started,
        stage: if backend == Backend::Direct3d {
            "Direct3D-V3 · Checking 512 refinement weights".into()
        } else {
            format!(
                "Starting {} {} · {}",
                backend.label(),
                resolution.label(),
                budget.label()
            )
        },
    })
}

// Both candidates stay on disk. Never replace the first result with an
// unreviewed retry, and never present a failed check as an acceptance.
fn rank_candidates(
    mut best: Generated,
    retry: impl FnOnce() -> Result<Generated, String>,
    review: impl Fn(&Generated) -> Result<ports::Review, String>,
    cancel: &AtomicBool,
) -> Result<Generated, String> {
    let evaluate = || -> Result<String, String> {
        let mut verdict = review(&best)?;
        if !verdict.accepted {
            let second = retry()?;
            let next = review(&second)?;
            if next.accepted || next.score > verdict.score {
                best = second;
                verdict = next;
            }
        }
        let status = if verdict.accepted { "accepted" } else { "needs review" };
        Ok(format!("Qwen3-VL {status} ({}/100): {}", verdict.score, verdict.reason))
    };
    let note = evaluate().unwrap_or_else(|err| format!("Visual refinement incomplete: {err}"));
    check_cancel(cancel).map_err(|e| e.to_string())?;
    best.reference_note = format!("{} {note}", best.reference_note).trim().into();
    Ok(best)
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
                Ok(Event::Download(description, reply)) => {
                    if !self.cancel.load(Ordering::Relaxed) {
                        self.stage = format!("{description}\nDownload and continue generation?");
                        self.download = Some(Mutex::new(reply));
                    }
                }
                Ok(Event::Done(result)) => break result,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err(format!("{} worker stopped.", self.backend.label()));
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

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::other("Generation cancelled."));
    }
    Ok(())
}

#[derive(Default)]
struct Cleanup {
    changed: bool,
    polygons: Option<autoremesher::PolyMesh>,
}

fn write_polygon_obj(mesh: &autoremesher::PolyMesh, mut out: impl io::Write) -> io::Result<()> {
    writeln!(out, "# AutoRemesher polygon topology")?;
    for vertex in &mesh.vertices {
        writeln!(out, "v {} {} {}", vertex.x, vertex.y, vertex.z)?;
    }
    for face in &mesh.faces {
        write!(out, "f")?;
        for &index in face {
            write!(out, " {}", index + 1)?;
        }
        writeln!(out)?;
    }
    Ok(())
}

impl Cleanup {
    fn export_topology(self, glb: &Path) -> String {
        let Some(polygons) = self.polygons else {
            return if self.changed {
                "AutoRemesher not used; imported triangle cleanup".into()
            } else {
                "AutoRemesher not used; imported original triangles".into()
            };
        };
        let obj = glb.with_extension("obj");
        let quads = polygons.faces.iter().filter(|face| face.len() == 4).count();
        let result = (|| -> io::Result<()> {
            use io::Write as _;
            let mut temp = tempfile::NamedTempFile::new_in(glb.parent().unwrap_or(Path::new(".")))?;
            let mut out = io::BufWriter::new(temp.as_file_mut());
            write_polygon_obj(&polygons, &mut out)?;
            out.flush()?;
            drop(out);
            temp.persist_noclobber(&obj)?;
            Ok(())
        })();
        match result {
            Ok(()) => format!(
                "AutoRemesher accepted ({quads} quads); scene GLB is triangulated. Polygons: {}",
                obj.display()
            ),
            Err(error) => format!("AutoRemesher accepted ({quads} quads); OBJ not saved: {error}"),
        }
    }
}

fn clean_mesh(
    backend: &str,
    vertices: &mut Vec<[f32; 3]>,
    triangles: &mut Vec<[u32; 3]>,
    cancel: &AtomicBool,
    progress: &impl Fn(Event),
) -> io::Result<Cleanup> {
    let method = "AutoRemesher";
    progress(Event::Phase(
        Phase::Remesh,
        format!("{backend} · {method} · 0%"),
    ));
    let report = |label: &str| {
        let milestone = if label.ends_with('%') { "" } else { " · 0%" };
        progress(Event::Phase(
            Phase::Remesh,
            format!("{backend} · {method} · {label}{milestone}"),
        ));
    };
    // Always attempt retopology, but never use it if it fails the surface check.
    let result = match super::trellis_remesh::remesh(vertices, triangles, cancel, report) {
        Err(error) if error.kind() != io::ErrorKind::Interrupted => {
            eprintln!("{backend}: AutoRemesher output not used; trying detail-preserving cleanup: {error}");
            progress(Event::Phase(
                Phase::Remesh,
                format!("{backend} · AutoRemesher output not used: {error}"),
            ));
            super::trellis_remesh::preserve_detail(vertices, triangles, cancel, |label| {
                progress(Event::Phase(
                    Phase::Remesh,
                    format!("{backend} · Detail-preserving cleanup · {label}"),
                ));
            })
            .map(|geometry| {
                progress(Event::Phase(
                    Phase::Remesh,
                    format!("{backend} · AutoRemesher · Pairing adjacent triangles"),
                ));
                // Keep the GLB's exact diagonals, even for slightly nonplanar quads.
                let polygons = match &geometry {
                    Some(g) => super::trellis_remesh::recombine(&g.vertices, &g.triangles),
                    None => super::trellis_remesh::recombine(vertices, triangles),
                }
                .inspect_err(|e| eprintln!("{backend}: quad pairing failed: {e}"))
                .ok()
                .filter(|mesh| mesh.faces.iter().any(|f| f.len() == 4));
                ("AutoRemesher quad pairing", geometry, polygons)
            })
        }
        result => result.map(|result| (method, Some(result.geometry), Some(result.polygons))),
    };
    check_cancel(cancel)?;
    match result {
        Ok((method, Some(cleaned), polygons)) => {
            eprintln!(
                "{backend}: {method} reduced {} triangles to {}",
                triangles.len(),
                cleaned.triangles.len()
            );
            progress(Event::Phase(
                Phase::Remesh,
                format!(
                    "{backend} · {method} · 100% · {} → {} triangles",
                    triangles.len(),
                    cleaned.triangles.len()
                ),
            ));
            *vertices = cleaned.vertices;
            *triangles = cleaned.triangles;
            return Ok(Cleanup {
                changed: true,
                polygons,
            });
        }
        Ok((method, None, polygons)) => {
            eprintln!("{backend}: {method} kept all {} triangles", triangles.len());
            progress(Event::Phase(
                Phase::Remesh,
                format!("{backend} · {method} · 100% · mesh unchanged"),
            ));
            return Ok(Cleanup {
                changed: false,
                polygons,
            });
        }
        Err(error) => {
            eprintln!("{backend}: mesh cleanup failed; keeping generated mesh: {error}");
            progress(Event::Phase(
                Phase::Remesh,
                format!("{backend} · Mesh cleanup failed; keeping generated mesh"),
            ));
        }
    }
    Ok(Cleanup::default())
}

fn ensure_model(
    paths: &Paths,
    model: Model,
    cancel: &AtomicBool,
    progress: &impl Fn(Event),
) -> io::Result<PathBuf> {
    let status = |stage: &str| -> anyhow::Result<()> {
        check_cancel(cancel)?;
        progress(Event::Status(stage.to_owned()));
        Ok(())
    };
    match paths.availability(model, status).map_err(io::Error::other)? {
        Availability::Ready(path) => Ok(path),
        Availability::Missing(offer) => {
            confirm_download(offer.description(), cancel, progress)?;
            offer.download(status).map_err(io::Error::other)
        }
    }
}

fn confirm_download(
    description: String,
    cancel: &AtomicBool,
    progress: &impl Fn(Event),
) -> io::Result<()> {
    check_cancel(cancel)?;
    let (reply, answer) = mpsc::channel();
    progress(Event::Download(description, reply));
    loop {
        check_cancel(cancel)?;
        match answer.recv_timeout(Duration::from_millis(100)) {
            Ok(true) => return check_cancel(cancel),
            Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("Generation skipped: model download declined."));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

// Native callbacks without a work counter only mark stage boundaries.
// Complete the preceding stage on transition, not on failure or cancellation.
struct TrellisStages<'a, F> {
    budget: &'a str,
    emit: F,
    active: Option<(Phase, String, u8)>,
}

impl<F: Fn(Event)> TrellisStages<'_, F> {
    fn report(&mut self, phase: Phase, name: &str, percent: Option<u8>) {
        if self.active.as_ref().is_some_and(|stage| stage.0 != phase) {
            self.finish();
        }
        let previous = self.active.as_ref().map_or(0, |stage| stage.2);
        let percent = percent.unwrap_or(previous).clamp(previous, 100);
        (self.emit)(Event::Phase(
            phase,
            format!("TRELLIS.2 · {name} · {percent}% · {}", self.budget),
        ));
        self.active = Some((phase, name.into(), percent));
    }

    fn finish(&mut self) {
        if let Some((phase, name, percent)) = self.active.take() {
            if percent < 100 {
                self.report(phase, &name, Some(100));
                self.active = None;
            }
        }
    }
}

#[cfg(any(test, not(trellis_multiview), not(triposg_multiview)))]
fn single_reference<'a, T>(views: &'a [T], backend: &str) -> io::Result<&'a T> {
    match views {
        [view] => Ok(view),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("This {backend} build requires exactly one reference image."),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn generate(
    paths: &Paths,
    models: &Path,
    images: &[PathBuf],
    output: &Path,
    budget: Budget,
    resolution: Resolution,
    seed: u32,
    cancel: &AtomicBool,
    progress: impl Fn(Event),
) -> io::Result<Generated> {
    check_cancel(cancel)?;
    let label = budget.label();
    let mut stages = TrellisStages {
        budget: &label,
        emit: &progress,
        active: None,
    };
    stages.report(Phase::Reference, "Preparing reference image", Some(0));
    let gpu = budget.open_gpu()?;
    let requested = budget.bytes();
    let job_bytes = gpu.as_ref().map_or(requested, |gpu| {
        modeling_gpu::job_vram_bytes(gpu.info(), requested as u64) as usize
    });
    if gpu.is_some() && (job_bytes as u64) < modeling_gpu::GIB {
        return Err(io::Error::other(
            "Not enough free VRAM for TRELLIS.2 with desktop headroom. Close other GPU apps or select CPU only.",
        ));
    }
    if job_bytes < requested {
        eprintln!(
            "TRELLIS limiting this job to {:.2} GiB of its selected budget to leave desktop headroom",
            job_bytes as f64 / modeling_gpu::GIB as f64,
        );
    }
    let images = images
        .iter()
        .map(|image| {
            check_cancel(cancel)?;
            trellis_background::prepare_rgba(image, || {
                let background = ensure_model(paths, Model::Background, cancel, &progress)?;
                check_cancel(cancel)?;
                stages.report(Phase::Reference, "Removing image background locally", None);
                Ok(Some(background))
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    let images = trellis_background::whole_views(images)
        .iter()
        .map(trellis_background::frame)
        .collect::<io::Result<Vec<_>>>()?;
    stages.finish();
    #[cfg(trellis_multiview)]
    let (generate_cropped, views) = (generation::generate_cropped_multi, images.as_slice());
    #[cfg(not(trellis_multiview))]
    let (generate_cropped, views) = (
        generation::generate_cropped,
        single_reference(&images, "TRELLIS.2")?,
    );
    let mut generated = generate_cropped(
        models,
        views,
        generation::Options {
            resolution: match resolution {
                Resolution::R512 => generation::Resolution::R512,
                Resolution::R1024 => generation::Resolution::R1024,
                Resolution::R1536 => generation::Resolution::R1536,
                Resolution::R2048 => generation::Resolution::R2048,
            },
            seed,
            steps: STEPS,
            gpu: gpu.as_ref(),
            vram_bytes: job_bytes,
        },
        cancel,
        |phase: generation::Phase, name: &str, percent: Option<u8>| {
            use generation::Phase as Shared;
            let phase = match phase {
                Shared::EncodeCoarse => Phase::EncodeCoarse,
                Shared::SampleStructure => Phase::SampleStructure,
                Shared::DecodeStructure => Phase::DecodeStructure,
                Shared::SampleCoarse => Phase::SampleCoarse,
                Shared::Subdivide => Phase::Subdivide,
                Shared::EncodeFine => Phase::EncodeFine,
                Shared::SampleFine => Phase::SampleFine,
                Shared::DecodeShape => Phase::DecodeShape,
                Shared::Mesh => Phase::Mesh,
            };
            stages.report(phase, name, percent);
        },
    )?;
    check_cancel(cancel)?;
    stages.finish();
    let cleaned = clean_mesh(
        "TRELLIS.2",
        &mut generated.mesh.vertices,
        &mut generated.mesh.triangles,
        cancel,
        &progress,
    )?;
    stages.report(Phase::Write, "Writing GLB", Some(0));
    std::fs::create_dir_all(output)?;
    let temp = tempfile::NamedTempFile::new_in(output)?;
    mesh::write_glb(temp.path(), &generated.mesh)?;
    let bytes = std::fs::read(temp.path())?;
    let bytes = if cleaned.changed {
        super::trellis_mesh::smooth_generated_glb(&bytes).map_err(io::Error::other)?
    } else {
        bytes
    };
    if let Some(bytes) = super::trellis_mesh::two_sided_glb(&bytes).map_err(io::Error::other)? {
        std::fs::write(temp.path(), bytes)?;
    } else if cleaned.changed {
        std::fs::write(temp.path(), bytes)?;
    }
    check_cancel(cancel)?;
    let path = output.join(format!("trellis-{seed:08x}.glb"));
    temp.persist_noclobber(&path)?;
    let topology = cleaned.export_topology(&path);
    stages.finish();
    Ok(Generated {
        path,
        resolution: generated.resolution,
        reference_note: String::new(),
        topology,
    })
}

#[allow(clippy::too_many_arguments)]
fn generate_triposg(
    paths: &Paths,
    models: &Path,
    images: &[PathBuf],
    output: &Path,
    budget: Budget,
    resolution: Resolution,
    seed: u32,
    cancel: &AtomicBool,
    progress: impl Fn(Event),
) -> io::Result<Generated> {
    use std::ops::ControlFlow;
    use triposg::model::{self, Options, Stage};

    check_cancel(cancel)?;
    progress(Event::Phase(
        Phase::Reference,
        "TripoSG · Preparing reference image · 0%".into(),
    ));
    let images = images
        .iter()
        .map(|image| {
            check_cancel(cancel)?;
            trellis_background::prepare_rgba(image, || {
                ensure_model(paths, Model::Background, cancel, &progress).map(Some)
            })
        })
        .collect::<io::Result<Vec<_>>>()?;
    let images = trellis_background::whole_views(images);
    let vram_limit = if budget.bytes() == 0 {
        None
    } else {
        modeling_gpu::detected_limit().verify(budget.0)?;
        Some(budget.bytes() as u64)
    };
    progress(Event::Status(
        "TripoSG · Preparing reference image · 100%".into(),
    ));
    let side = resolution.side();
    let mut last_progress = None;
    let mut mesh_started = None;
    let mut last_mesh_update = None;
    let mut was_tiled = false;
    #[cfg(triposg_multiview)]
    let (generate_mesh, views) = (
        model::generate_multi_with_progress_and_vram_limit,
        images.as_slice(),
    );
    #[cfg(not(triposg_multiview))]
    let (generate_mesh, views) = (
        model::generate_with_progress_and_vram_limit,
        single_reference(&images, "TripoSG")?,
    );
    let mut mesh = generate_mesh(
        models,
        views,
        Options {
            resolution: side,
            seed,
            vulkan: vram_limit.is_some(),
            ..Options::default()
        },
        vram_limit,
        |update: model::Progress| {
            if cancel.load(Ordering::Relaxed) {
                return ControlFlow::Break(());
            }
            let (phase, stage) = match update.stage {
                Stage::Preparing => (Phase::TripoPrepare, "Preparing model"),
                Stage::Encoding => (Phase::TripoEncode, "Encoding reference"),
                Stage::Denoising => (Phase::TripoDenoise, "Denoising"),
                Stage::Decoding => (Phase::TripoDecode, "Decoding shape"),
                Stage::Extracting => (Phase::Mesh, "Extracting mesh"),
            };
            let count = update
                .total
                .filter(|&total| total > 0)
                .map_or_else(String::new, |total| {
                    let percent = 100 * update.completed.min(total) / total;
                    if matches!(update.stage, Stage::Extracting) {
                        format!(" · {percent}%")
                    } else {
                        format!(" ({}/{total}) · {percent}%", update.completed)
                    }
                });
            let detail = if let Some(stats) = update.extraction {
                let now = Instant::now();
                let started = *mesh_started.get_or_insert(now);
                let tiled = stats.tiles.is_some();
                if tiled == was_tiled
                    && update.completed != 100
                    && last_mesh_update.is_some_and(|stamp| {
                        now.duration_since(stamp) < Duration::from_secs(1)
                    })
                {
                    return ControlFlow::Continue(());
                }
                last_mesh_update = Some(now);
                was_tiled = tiled;
                let elapsed = now.duration_since(started).as_secs_f64();
                let rate = if elapsed >= 1.0 {
                    format!(", {:.0} pts/s avg", stats.points as f64 / elapsed)
                } else {
                    String::new()
                };
                let tiles = stats.tiles.map_or_else(String::new, |(done, total)| {
                    format!(" · {done}/{total} tiles (spatial, not ETA)")
                });
                format!(" · {} decoder batches{rate}{tiles}", stats.batches)
            } else {
                String::new()
            };
            let status = format!("TripoSG · {stage}{detail}{count}");
            if last_progress.as_ref() != Some(&status) {
                last_progress = Some(status.clone());
                progress(Event::Phase(phase, status));
            }
            if cancel.load(Ordering::Relaxed) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .map_err(io::Error::other)?;
    let cleaned = clean_mesh(
        "TripoSG",
        &mut mesh.vertices,
        &mut mesh.triangles,
        cancel,
        &progress,
    )?;
    progress(Event::Phase(
        Phase::Write,
        "TripoSG · Saving mesh · 0%".into(),
    ));
    check_cancel(cancel)?;
    std::fs::create_dir_all(output)?;
    let temp = tempfile::NamedTempFile::new_in(output)?;
    triposg::mesh::write_glb(temp.path(), &mesh)?;
    if cleaned.changed {
        let bytes = super::trellis_mesh::smooth_generated_glb(&std::fs::read(temp.path())?)
            .map_err(io::Error::other)?;
        std::fs::write(temp.path(), bytes)?;
    }
    check_cancel(cancel)?;
    let path = output.join(format!("triposg-{seed:08x}.glb"));
    temp.persist_noclobber(&path)?;
    let topology = cleaned.export_topology(&path);
    progress(Event::Status("TripoSG · Saving mesh · 100%".into()));
    Ok(Generated {
        path,
        resolution: side as u32,
        reference_note: String::new(),
        topology,
    })
}
#[allow(clippy::too_many_arguments)]
fn refine_direct3d(
    paths: &Paths,
    models: &Path,
    coarse: &Path,
    image: &Path,
    output: &Path,
    budget: Budget,
    seed: u32,
    cancel: &AtomicBool,
    progress: impl Fn(Event),
) -> anyhow::Result<Generated> {
    check_cancel(cancel)?;
    progress(Event::Phase(
        Phase::Reference,
        "Direct3D-V3 · Preparing mesh and reference".into(),
    ));
    let mesh = direct3d_v3::io::load(coarse)?;
    let rgba = trellis_background::prepare_rgba(image, || {
        ensure_model(paths, Model::Background, cancel, &progress).map(Some)
    })?;
    let reference = tempfile::Builder::new().suffix(".png").tempfile()?;
    rgba.save(reference.path())?;
    check_cancel(cancel)?;
    let options = direct3d_v3::Options {
        seed,
        vulkan: budget.bytes() != 0,
        ..Default::default()
    };
    if options.vulkan {
        modeling_gpu::detected_limit().verify(budget.0)?;
    }
    let device = if options.vulkan { "Vulkan" } else { "CPU" };
    progress(Event::Phase(
        Phase::EncodeCoarse,
        format!("Direct3D-V3 · Encoding reference ({device})"),
    ));
    let refined = direct3d_v3::refine_checked(
        &mesh,
        reference.path(),
        &models.join("dino.gguf"),
        &models.join("shape.safetensors"),
        &options,
        |step, total| {
            progress(Event::Phase(
                Phase::SampleCoarse,
                format!("Direct3D-V3 · Refining geometry ({step}/{total}, {device})"),
            ));
            check_cancel(cancel)?;
            Ok(())
        },
    )?;
    check_cancel(cancel)?;
    std::fs::create_dir_all(output)?;
    let temp = tempfile::NamedTempFile::new_in(output)?;
    direct3d_v3::io::save(temp.path(), &refined)?;
    let bytes = super::trellis_mesh::smooth_generated_glb(&std::fs::read(temp.path())?)?;
    std::fs::write(temp.path(), bytes)?;
    check_cancel(cancel)?;
    let path = output.join(format!("direct3d-{seed:08x}.glb"));
    temp.persist_noclobber(&path)?;
    Ok(Generated {
        path,
        resolution: options.resolution as u32,
        reference_note: String::new(),
        topology: format!("Direct3D-V3 · {} triangles", refined.faces.len()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_view_backends_never_silently_discard_references() {
        assert_eq!(*single_reference(&[7], "backend").unwrap(), 7);
        assert!(single_reference::<u8>(&[], "backend").is_err());
        assert!(single_reference(&[1, 2], "backend").is_err());
    }

    fn candidate(name: &str) -> Generated {
        Generated {
            path: name.into(),
            topology: String::new(),
            reference_note: String::new(),
            resolution: 0,
        }
    }

    #[test]
    fn visual_check_retries_at_most_once_and_keeps_the_best_reviewed_mesh() {
        let cancel = AtomicBool::new(false);
        for (accepted, score, chosen) in [(true, 90, "a"), (false, 75, "b"), (false, 35, "a")] {
            let count = std::cell::Cell::new(0);
            let chosen_mesh = rank_candidates(candidate("a"), || Ok(candidate("b")), |result| {
                count.set(count.get() + 1);
                Ok(ports::Review {
                    accepted,
                    score: if result.path == Path::new("a") { 60 } else { score },
                    reason: "checked silhouette".into(),
                })
            }, &cancel).unwrap();
            assert_eq!(chosen_mesh.path, Path::new(chosen));
            assert_eq!(count.get(), if accepted { 1 } else { 2 });
            assert!(chosen_mesh.reference_note.contains("checked silhouette"));
        }
    }

    #[test]
    fn critic_failure_is_visible_and_preserves_the_original() {
        let cancel = AtomicBool::new(false);
        let result = rank_candidates(candidate("original"), || panic!("unexpected retry"),
            |_| Err("unavailable".into()), &cancel).unwrap();
        assert_eq!(result.path, Path::new("original"));
        assert!(result.reference_note.contains("incomplete: unavailable"));
    }

    #[test]
    fn refinement_validates_inputs_before_requesting_weights() {
        let root = tempfile::tempdir().unwrap();
        let start_refinement = |mesh| {
            start(
                root.path(),
                mesh,
                vec![],
                Backend::Direct3d,
                Budget::gib(0),
                Resolution::R512,
                false,
            )
            .err()
            .expect("missing input should not start a worker")
        };
        assert!(start_refinement(None).contains("mesh"));
        assert!(start_refinement(Some(root.path().join("input.glb"))).contains("one reference"));
    }

    #[test]
    #[ignore = "requires ARCANA_TEST_PAIR_GLB pointing to a cleaned triangle export"]
    fn pair_saved_export() {
        let path = PathBuf::from(std::env::var_os("ARCANA_TEST_PAIR_GLB").unwrap());
        let glb = gltf::Gltf::open(&path).unwrap();
        let primitive = glb.meshes().next().unwrap().primitives().next().unwrap();
        let reader = primitive.reader(|_| glb.blob.as_deref());
        let vertices: Vec<_> = reader.read_positions().unwrap().collect();
        let mut indices = reader.read_indices().unwrap().into_u32();
        let triangles: Vec<_> =
            std::iter::from_fn(|| Some([indices.next()?, indices.next()?, indices.next()?]))
                .collect();
        let mesh = super::super::trellis_remesh::recombine(&vertices, &triangles).unwrap();
        mesh.validate().unwrap();
        let quads = mesh.faces.iter().filter(|f| f.len() == 4).count();
        assert!(quads > 0);
        eprintln!("{quads} quads, {} triangles", mesh.faces.len() - quads);
        if let Some(output) = std::env::var_os("ARCANA_TEST_PAIR_OUTPUT") {
            let file = std::fs::File::create_new(output).unwrap();
            let mut writer = io::BufWriter::new(file);
            write_polygon_obj(&mesh, &mut writer).unwrap();
            io::Write::flush(&mut writer).unwrap();
        }
    }

    #[test]
    fn only_accepted_retopology_writes_polygon_obj() {
        let dir = tempfile::tempdir().unwrap();
        let glb = dir.path().join("model.glb");
        let obj = glb.with_extension("obj");
        let fallback = Cleanup {
            changed: true,
            polygons: None,
        };
        assert!(fallback.export_topology(&glb).contains("triangle cleanup"));
        assert!(!obj.exists());
        let accepted = || Cleanup {
            changed: true,
            polygons: Some(autoremesher::PolyMesh {
                vertices: vec![
                    autoremesher::Vec3::ZERO,
                    autoremesher::Vec3::X,
                    autoremesher::Vec3::X + autoremesher::Vec3::Y,
                    autoremesher::Vec3::Y,
                ],
                faces: vec![vec![0, 1, 2, 3]],
            }),
        };
        assert!(accepted().export_topology(&glb).contains("1 quads"));
        let contents = std::fs::read_to_string(&obj).unwrap();
        assert_eq!(
            contents
                .lines()
                .filter(|l| l.starts_with("f "))
                .collect::<Vec<_>>(),
            ["f 1 2 3 4"]
        );
        assert!(accepted().export_topology(&glb).contains("OBJ not saved"));
        assert_eq!(std::fs::read_to_string(obj).unwrap(), contents);
    }

    #[test]
    #[ignore = "requires ARCANA_TEST_TRELLIS_EXPORT pointing to a generated TRELLIS GLB"]
    fn generated_trellis_export_rejects_lossy_auto_remesher_output() {
        let path = std::env::var_os("ARCANA_TEST_TRELLIS_EXPORT").unwrap();
        let glb = gltf::Gltf::open(path).unwrap();
        let primitive = glb.meshes().next().unwrap().primitives().next().unwrap();
        let reader = primitive.reader(|_| glb.blob.as_deref());
        let mut vertices = reader.read_positions().unwrap().collect::<Vec<_>>();
        let mut indices = reader.read_indices().unwrap().into_u32();
        let mut triangles: Vec<_> =
            std::iter::from_fn(|| Some([indices.next()?, indices.next()?, indices.next()?]))
                .collect();
        drop(glb);
        let before = triangles.len();
        let rejected = std::cell::Cell::new(false);
        let fallback = std::cell::Cell::new(false);
        let cleaned = clean_mesh(
            "TRELLIS.2",
            &mut vertices,
            &mut triangles,
            &AtomicBool::new(false),
            &|event| {
                if let Event::Phase(Phase::Remesh, label) = event {
                    rejected.set(
                        rejected.get()
                            || label.contains("mesh requires tiled simplification")
                            || label.contains("changed surface area")
                            || label.contains("lost input surface coverage"),
                    );
                    fallback.set(
                        fallback.get()
                            || label.starts_with("TRELLIS.2 · AutoRemesher quad pairing · 100% · "),
                    );
                }
            },
        )
        .unwrap();
        assert!(cleaned.changed);
        assert!(cleaned.polygons.unwrap().faces.iter().any(|f| f.len() == 4));
        assert!(rejected.get(), "AutoRemesher result was not rejected");
        assert!(fallback.get(), "the fallback did not supply the result");
        assert!(triangles.len() < before);
        assert!(triangles.len() >= before.div_ceil(16));
        if let Some(path) = std::env::var_os("ARCANA_TEST_TRELLIS_REMESH_OUTPUT") {
            use std::io::Write as _;

            let mesh = trellis2::mesh::Mesh {
                vertices,
                triangles,
            };
            let temp = tempfile::NamedTempFile::new().unwrap();
            trellis2::mesh::write_glb(temp.path(), &mesh).unwrap();
            let bytes = std::fs::read(temp.path()).unwrap();
            let bytes = super::super::trellis_mesh::smooth_generated_glb(&bytes).unwrap();
            std::fs::File::create_new(path)
                .unwrap()
                .write_all(&bytes)
                .unwrap();
        }
    }

    #[test]
    fn download_only_continues_after_affirmative_consent() {
        for answer in [true, false] {
            let cancel = AtomicBool::new(false);
            let result = confirm_download("weights".into(), &cancel, &|event| {
                let Event::Download(description, reply) = event else {
                    panic!("expected download prompt")
                };
                assert_eq!(description, "weights");
                reply.send(answer).unwrap();
            });
            assert_eq!(result.is_ok(), answer);
        }
        let cancel = AtomicBool::new(false);
        let result = confirm_download("weights".into(), &cancel, &|_| {
            cancel.store(true, Ordering::Relaxed);
        });
        assert!(result.unwrap_err().to_string().contains("cancelled"));
    }
    use std::cell::RefCell;

    #[test]
    #[ignore = "requires local TripoSG checkpoints, a masked reference, and hardware Vulkan"]
    fn local_triposg_first_two_steps() {
        let models = PathBuf::from(std::env::var_os("ARCANA_TEST_TRIPOSG_MODELS").unwrap());
        let image = PathBuf::from(std::env::var_os("ARCANA_TEST_TRIPOSG_IMAGE").unwrap());
        let gib = std::env::var("ARCANA_TEST_TRIPOSG_GIB")
            .map(|value| value.parse().unwrap())
            .unwrap_or(1);
        let output = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let steps = RefCell::new(Vec::new());
        let start = std::time::Instant::now();
        let result = generate_triposg(
            &Paths::current(),
            &models,
            &[image],
            output.path(),
            Budget::gib(gib),
            Resolution::R512,
            0,
            &cancel,
            |event| {
                if let Event::Status(status) | Event::Phase(_, status) = event {
                    eprintln!("{:.2?} {status}", start.elapsed());
                    if status.starts_with("TripoSG · Denoising") {
                        let done = status.starts_with("TripoSG · Denoising (2/");
                        steps.borrow_mut().push(status);
                        if done {
                            cancel.store(true, Ordering::Relaxed);
                        }
                    }
                }
            },
        );
        assert_eq!(steps.into_inner().len(), 3);
        assert!(result.err().unwrap().to_string().contains("cancel"));
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
    }

    #[test]
    #[ignore = "requires local TripoSG checkpoints, a masked reference, and hardware Vulkan"]
    fn local_triposg_full_mesh() {
        let models = PathBuf::from(std::env::var_os("ARCANA_TEST_TRIPOSG_MODELS").unwrap());
        let image = PathBuf::from(std::env::var_os("ARCANA_TEST_TRIPOSG_IMAGE").unwrap());
        let gib = std::env::var("ARCANA_TEST_TRIPOSG_GIB")
            .map(|value| value.parse().unwrap())
            .unwrap_or(6);
        let output = tempfile::tempdir().unwrap();
        let progress = RefCell::new(Vec::new());
        let start = std::time::Instant::now();
        let result = generate_triposg(
            &Paths::current(),
            &models,
            &[image],
            output.path(),
            Budget::gib(gib),
            Resolution::R512,
            0,
            &AtomicBool::new(false),
            |event| {
                if let Event::Status(status) | Event::Phase(_, status) = event {
                    eprintln!("{:.2?} {status}", start.elapsed());
                    progress.borrow_mut().push(status);
                }
            },
        )
        .unwrap();
        let bytes = std::fs::read(result.path).unwrap();
        assert_eq!(&bytes[..4], b"glTF");
        let progress = progress.into_inner();
        for stage in [
            "Preparing reference image",
            "Preparing model",
            "Encoding reference",
            "Denoising",
            "Decoding shape",
            "Extracting mesh",
            "Saving mesh",
        ] {
            let prefix = format!("TripoSG · {stage}");
            let values: Vec<u8> = progress
                .iter()
                .filter_map(|line| line.strip_prefix(&prefix))
                .map(|line| {
                    line.rsplit_once(" · ")
                        .unwrap()
                        .1
                        .trim_end_matches('%')
                        .parse()
                        .unwrap()
                })
                .collect();
            assert_eq!(values.first(), Some(&0), "{stage}");
            assert_eq!(values.last(), Some(&100), "{stage}");
            assert!(
                values.windows(2).all(|p| {
                    p[0] < p[1] || (stage == "Extracting mesh" && p[0] == p[1])
                }),
                "{stage}"
            );
        }
        assert!(progress.iter().any(|line| {
            line.starts_with("TripoSG · Extracting mesh") && line.contains("decoder batches")
        }));
        assert_eq!(progress.last().unwrap(), "TripoSG · Saving mesh · 100%");
    }

    #[test]
    fn trellis_percent_resets_on_transition_and_preserves_native_counters() {
        let events = std::cell::RefCell::new(Vec::new());
        let mut stages = TrellisStages {
            budget: "CPU",
            emit: |event| {
                let Event::Phase(phase, text) = event else {
                    panic!("expected a stage update");
                };
                events.borrow_mut().push((phase, text));
            },
            active: None,
        };
        stages.report(Phase::SampleStructure, "Sampling", None);
        stages.report(Phase::SampleStructure, "Sampling", Some(46));
        stages.report(Phase::SampleStructure, "Sampling", None);
        stages.report(Phase::DecodeShape, "Decoding", None);
        stages.finish();
        stages.finish();
        let actual = events.into_inner();
        assert_eq!(
            actual,
            [
                (Phase::SampleStructure, "TRELLIS.2 · Sampling · 0% · CPU"),
                (Phase::SampleStructure, "TRELLIS.2 · Sampling · 46% · CPU"),
                (Phase::SampleStructure, "TRELLIS.2 · Sampling · 46% · CPU"),
                (Phase::SampleStructure, "TRELLIS.2 · Sampling · 100% · CPU"),
                (Phase::DecodeShape, "TRELLIS.2 · Decoding · 0% · CPU"),
                (Phase::DecodeShape, "TRELLIS.2 · Decoding · 100% · CPU"),
            ]
            .map(|(phase, text)| (phase, text.to_owned()))
        );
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
        assert!(
            rejected
                .to_string()
                .contains(&format!("at most {expected} GB"))
        );
    }

    #[test]
    #[ignore = "requires local TRELLIS checkpoints, masked reference, and hardware Vulkan"]
    fn local_mage_vram_smoke() {
        let path = |var| std::path::PathBuf::from(std::env::var_os(var).expect(var));
        let start = Instant::now();
        let output = tempfile::tempdir().unwrap();
        let structure_updates = RefCell::new(Vec::new());
        let cap = std::env::var("ARCANA_TEST_TRELLIS_GIB")
            .map(|value| value.parse().expect("integer VRAM cap"))
            .unwrap_or(16);
        let generated = generate(
            &Paths::current(),
            &path("ARCANA_TEST_TRELLIS_MODELS"),
            &[path("ARCANA_TEST_TRELLIS_IMAGE")],
            output.path(),
            Budget::gib(cap),
            Resolution::default(),
            42,
            &AtomicBool::new(false),
            |event| {
                if let Event::Phase(phase, text) = event {
                    eprintln!("{:.2}s: {text}", start.elapsed().as_secs_f64());
                    let percent = text
                        .split_once("Sampling structure · ")
                        .and_then(|(_, suffix)| suffix.split_once('%'));
                    if let (Phase::SampleStructure, Some((percent, _))) = (phase, percent) {
                        structure_updates
                            .borrow_mut()
                            .push(percent.parse::<u8>().unwrap());
                    }
                }
            },
        )
        .unwrap();
        assert_eq!(
            structure_updates.into_inner(),
            (0..=100).collect::<Vec<u8>>()
        );
        assert!(std::fs::metadata(generated.path).unwrap().len() > 20);
        eprintln!(
            "Seeded 512 generation completed in {:.2}s",
            start.elapsed().as_secs_f64()
        );
    }
}
