use super::{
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
}

impl Backend {
    pub(super) const ALL: [Self; 2] = [Self::Trellis, Self::TripoSg];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Trellis => "TRELLIS.2",
            Self::TripoSg => "TripoSG",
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
    backend: Backend,
    download: Option<Mutex<mpsc::Sender<bool>>>,
    resolution: Resolution,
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
        } else if self.cancel.load(Ordering::Relaxed)
            || self.phase == Phase::Checkpoints
            || self.backend == Backend::TripoSg
        {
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
    backend: Backend,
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
                let model = match backend {
                    Backend::Trellis => Model::Trellis {
                        high: resolution.cascade(),
                    },
                    Backend::TripoSg => Model::TripoSg,
                };
                let models = ensure_model(&paths, model, &worker_cancel, &progress)
                    .map_err(|err| err.to_string())?;
                let temp = tempfile::tempdir().map_err(|err| err.to_string())?;
                let image = image.write_to(temp.path(), 0)?;
                let seed = rand::random();
                match backend {
                    Backend::Trellis => generate(
                        &paths, &models, &image, &output, budget, resolution, seed, &worker_cancel,
                        progress,
                    ),
                    Backend::TripoSg => generate_triposg(
                        &paths, &models, &image, &output, budget, resolution, seed, &worker_cancel,
                        progress,
                    ),
                }
                .map_err(|err| err.to_string())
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
        resolution,
        started,
        phase_started: started,
        stage: format!(
            "Starting {} {} · {}",
            backend.label(),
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

#[allow(clippy::too_many_arguments)]
fn generate(
    paths: &Paths,
    models: &Path,
    image: &Path,
    output: &Path,
    budget: Budget,
    resolution: Resolution,
    seed: u32,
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
    let image = trellis_background::prepare(image, || {
        let background = ensure_model(paths, Model::Background, cancel, &progress)?;
        stage(Phase::Reference, "Removing image background locally")?;
        Ok(Some(background))
    })?;
    let generated = generation::generate_cropped(
        models,
        &image,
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
        |phase, name, percent| {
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
            if let Some(percent) = percent {
                progress(Event::Phase(
                    phase,
                    format!("TRELLIS.2 · {name} ({percent}%) · {label}"),
                ));
            } else {
                progress(Event::Phase(phase, format!("TRELLIS.2 · {name} · {label}")));
            }
        },
    )?;
    stage(Phase::Write, "Writing GLB")?;
    std::fs::create_dir_all(output)?;
    let temp = tempfile::NamedTempFile::new_in(output)?;
    mesh::write_glb(temp.path(), &generated.mesh)?;
    if let Some(bytes) = super::trellis_mesh::two_sided_glb(&std::fs::read(temp.path())?)
        .map_err(io::Error::other)?
    {
        std::fs::write(temp.path(), bytes)?;
    }
    check_cancel(cancel)?;
    let path = output.join(format!("trellis-{seed:08x}.glb"));
    temp.persist_noclobber(&path)?;
    Ok(Generated {
        path,
        resolution: generated.resolution,
    })
}

#[allow(clippy::too_many_arguments)]
fn generate_triposg(
    paths: &Paths,
    models: &Path,
    image: &Path,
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
    progress(Event::Status("TripoSG · Preparing reference image".into()));
    let image = trellis_background::prepare_rgba(image, || {
        ensure_model(paths, Model::Background, cancel, &progress).map(Some)
    })?;
    let vram_limit = if budget.bytes() == 0 {
        None
    } else {
        modeling_gpu::detected_limit().verify(budget.0)?;
        Some(budget.bytes() as u64)
    };
    let side = resolution.side();
    let mut last_progress = None;
    let mesh = model::generate_with_progress_and_vram_limit(
        models,
        &image,
        Options {
            resolution: side,
            seed,
            vulkan: vram_limit.is_some(),
            ..Options::default()
        },
        vram_limit,
        |update| {
            if cancel.load(Ordering::Relaxed) {
                return ControlFlow::Break(());
            }
            let stage = match update.stage {
                Stage::Preparing => "Preparing model",
                Stage::Encoding => "Encoding reference",
                Stage::Denoising => "Denoising",
                Stage::Decoding => "Decoding shape",
                Stage::Extracting => "Extracting mesh",
            };
            let count = update.total.map_or_else(String::new, |total| {
                format!(" ({}/{total})", update.completed)
            });
            let status = format!("TripoSG · {stage}{count}");
            if last_progress.as_ref() != Some(&status) {
                last_progress = Some(status.clone());
                progress(Event::Status(status));
            }
            ControlFlow::Continue(())
        },
    )
    .map_err(io::Error::other)?;
    progress(Event::Status("TripoSG · Writing GLB".into()));
    check_cancel(cancel)?;
    std::fs::create_dir_all(output)?;
    let temp = tempfile::NamedTempFile::new_in(output)?;
    triposg::mesh::write_glb(temp.path(), &mesh)?;
    check_cancel(cancel)?;
    let path = output.join(format!("triposg-{seed:08x}.glb"));
    temp.persist_noclobber(&path)?;
    Ok(Generated {
        path,
        resolution: side as u32,
    })
}
#[cfg(test)]
mod tests {
    use super::*;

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
            &path("ARCANA_TEST_TRELLIS_IMAGE"),
            output.path(),
            Budget::gib(cap),
            Resolution::default(),
            42,
            &AtomicBool::new(false),
            |event| {
                if let Event::Phase(phase, text) = event {
                    eprintln!("{:.2}s: {text}", start.elapsed().as_secs_f64());
                    let percent = text
                        .split_once("Sampling structure (")
                        .and_then(|(_, suffix)| suffix.split_once("%)"));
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
