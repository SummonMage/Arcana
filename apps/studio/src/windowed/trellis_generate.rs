use super::{
    modeling_gpu, reference_images::ReferenceImage, trellis_background, trellis_setup::Paths,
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
            // Nice is per-thread on Linux. Keep CPU-side model staging and
            // mesh work below the interactive Studio/compositor threads.
            #[cfg(target_os = "linux")]
            unsafe {
                libc::nice(5);
            }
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
                    &paths, models, &image, &output, budget, resolution, rand::random(), &worker_cancel,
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
                    break Err("TRELLIS.2 worker stopped.".into());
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
        return Err(io::Error::other("TRELLIS.2 generation cancelled."));
    }
    Ok(())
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
    let generated = generation::generate_cropped(
        models,
        &image,
        generation::Options {
            resolution: match resolution {
                Resolution::R512 => generation::Resolution::R512,
                Resolution::R1024 => generation::Resolution::R1024,
                Resolution::R1536 => generation::Resolution::R1536,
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
#[cfg(test)]
mod tests {
    use super::*;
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
