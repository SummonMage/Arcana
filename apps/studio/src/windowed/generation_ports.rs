//! Local, isolated Rust workers. Only assets cross the process boundary; a
//! generator exits (and frees its GPU memory) before the critic starts.
use super::model_review;
use serde::Deserialize;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const PINS: &str = include_str!("../../generators.lock");

fn revision(name: &str) -> Option<&'static str> {
    PINS.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        if fields.next()? != name {
            return None;
        }
        fields.nth(1)
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, serde::Serialize)]
pub(super) enum Port {
    TripoSr,
    TripoSf,
    PartCrafter,
    DirectS2,
    TrellisTexture,
    DirectTexture,
    TripoBake,
    Ideogram,
    OpenMoss,
    ZImage,
    Wan,
    Ltx,
    MossSound,
    Dasheng,
    Qwen,
}

impl Port {
    pub(super) fn accepts_mesh(self) -> bool {
        self.texture() || self == Self::TripoSf
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::TripoSr => "TripoSR",
            Self::TripoSf => "TripoSF",
            Self::PartCrafter => "PartCrafter",
            Self::DirectS2 => "Direct3D-S2",
            Self::TrellisTexture => "TRELLIS.2",
            Self::DirectTexture => "Direct3D-V3 1.1",
            Self::TripoBake => "TripoSR · Bake",
            Self::Ideogram => "Ideogram 4.6",
            Self::OpenMoss => "OpenMOSS · MOSS-Image",
            Self::ZImage => "Z-Image",
            Self::Wan => "Wan 2.2",
            Self::Ltx => "LTX-Video · 2.5",
            Self::MossSound => "MOSS-SoundEffect V2",
            Self::Dasheng => "Dasheng-AudioGen",
            Self::Qwen => "Qwen3-VL Q4",
        }
    }

    fn binary(self) -> &'static str {
        match self {
            Self::TripoSr | Self::TripoBake => "triposr",
            Self::TripoSf => "triposf",
            Self::PartCrafter => "partcrafter",
            Self::DirectS2 => "direct3d-s2",
            Self::TrellisTexture => "trellis-texture",
            Self::DirectTexture => "direct3d-v3-texture",
            Self::Ideogram => "ideogram",
            Self::OpenMoss => "openmoss",
            Self::ZImage => "z-image",
            Self::Wan => "wan22",
            Self::Ltx => "ltx-video",
            Self::MossSound => "moss-soundeffect",
            Self::Dasheng => "dasheng-audiogen",
            Self::Qwen => "qwen3-vl",
        }
    }

    pub(super) fn texture(self) -> bool {
        matches!(
            self,
            Self::TrellisTexture | Self::DirectTexture | Self::TripoBake
        )
    }

    fn accelerator(self, rocm: bool, vulkan: bool) -> Option<&'static str> {
        let both = matches!(self, Self::PartCrafter | Self::MossSound | Self::DirectTexture | Self::DirectS2);
        match (rocm && (both || self == Self::Dasheng), vulkan && both) {
            (true, true) => Some("mixed-q4-rocm-vulkan-v1"),
            (true, false) => Some("mixed-q4-rocm-v1"),
            (false, true) => Some("mixed-q4-vulkan-v1"),
            (false, false) => None,
        }
    }

    fn command(self) -> Result<Command, String> {
        let name = self.binary();
        let enabled = |key: &str| std::env::var_os(key).as_deref() == Some("1".as_ref());
        let accelerator = self.accelerator(enabled("ARCANA_Q4_ROCM"), enabled("ARCANA_Q4_VULKAN"));
        let bin = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let installed = || {
            let root = std::env::var_os("CARGO_HOME")
                .map(PathBuf::from)
                .or_else(|| dirs::home_dir().map(|p| p.join(".cargo")))?;
            let root = root.join("arcana").join(revision(name)?);
            if let Some(profile) = accelerator {
                return Some(root.join(profile).join("bin").join(&bin));
            }
            let packed = root.join("mixed-q4-v1/bin").join(&bin);
            if packed.is_file() {
                Some(packed)
            } else {
                Some(root.join("bin").join(&bin))
            }
        };
        let exe = std::env::var_os("ARCANA_GENERATORS")
            .map(|dir| PathBuf::from(dir).join(&bin))
            .or_else(|| installed().filter(|p| p.is_file()))
            .or_else(|| {
                if accelerator.is_some() {
                    return None;
                }
                std::env::current_exe()
                    .ok()
                    .map(|p| p.with_file_name(&bin))
                    .filter(|p| p.is_file())
            })
            .ok_or_else(|| format!("Install {} with apps/studio/install-generators.sh {name} or set ARCANA_GENERATORS.", self.name()))?;
        let key = format!(
            "ARCANA_{}_MODELS",
            name.replace('-', "_").to_ascii_uppercase()
        );
        let weights = std::env::var_os(&key)
            .map(PathBuf::from)
            .or_else(|| match self {
                Self::TrellisTexture => std::env::var_os("ARCANA_TRELLIS_MODELS")
                    .map(PathBuf::from)
                    .or_else(|| {
                        dirs::cache_dir()
                            .map(|p| p.join("arcana/models/trellis2-gguf-q4"))
                            .filter(|p| p.join("tex_flow_512.gguf").is_file())
                    }),
                Self::Qwen => dirs::home_dir()
                    .map(|p| p.join("models/vision/Qwen3-VL-2B-Instruct"))
                    .filter(|p| p.is_dir()),
                _ => None,
            })
            .or_else(|| dirs::cache_dir().map(|dir| dir.join("arcana/models").join(name)))
            .ok_or_else(|| format!("Set {key} to the local {} checkpoint folder.", self.name()))?;
        if !weights.is_dir() {
            return Err(format!(
                "{} weights not found. Set {key} or install in {}.",
                self.name(),
                weights.display()
            ));
        }
        let mut cmd = Command::new(exe);
        if !accelerator.is_some_and(|profile| profile.starts_with("mixed-q4-rocm-")) {
            cmd.env_remove("ARCANA_Q4_ROCM");
        }
        if !accelerator.is_some_and(|profile| profile.ends_with("-vulkan-v1")) {
            cmd.env_remove("ARCANA_Q4_VULKAN");
        }
        if std::env::var_os("ARCANA_GENERATOR_Q4").is_none() {
            cmd.env("ARCANA_GENERATOR_Q4", "1");
        }
        cmd.arg("--weights").arg(weights);
        Ok(cmd)
    }
}

fn run(cmd: &mut Command, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Generation cancelled.".into());
    }
    let mut out = tempfile::tempfile().map_err(|e| e.to_string())?;
    let mut err = tempfile::tempfile().map_err(|e| e.to_string())?;
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(out.try_clone().map_err(|e| e.to_string())?)
        .stderr(err.try_clone().map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("Cannot start {program}: {e}. Check ARCANA_GENERATORS."))?;
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Generation cancelled.".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    };
    if !status.success() {
        let offset = err.stream_position().unwrap_or(0).saturating_sub(2048);
        let _ = err.seek(SeekFrom::Start(offset));
        let mut message = Vec::new();
        let _ = err.take(2048).read_to_end(&mut message);
        return Err(format!(
            "{program} ({status}): {}",
            String::from_utf8_lossy(&message).trim()
        ));
    }
    out.rewind().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    out.take(16384)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn output(
    port: Port,
    mut cmd: Command,
    dir: &Path,
    ext: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let staging = tempfile::tempdir_in(dir).map_err(|e| e.to_string())?;
    let temp = staging.path().join(format!("result.{ext}"));
    run(cmd.arg("--output").arg(&temp), cancel)?;
    let metadata = temp
        .symlink_metadata()
        .map_err(|e| format!("Missing {} result: {e}", port.name()))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(format!("{} did not produce an asset.", port.name()));
    }
    if ext == "glb" {
        arcana_content::import_local(arcana_content::ContentFormat::Glb, &temp)
            .map_err(|e| format!("Invalid {} GLB: {e}", port.name()))?;
    } else if ext == "png" {
        image::open(&temp).map_err(|e| format!("Invalid PNG: {e}"))?;
    } else {
        let mut header = [0; 12];
        fs::File::open(&temp)
            .and_then(|mut f| f.read_exact(&mut header))
            .map_err(|e| e.to_string())?;
        if (ext == "wav" && (&header[..4] != b"RIFF" || &header[8..] != b"WAVE"))
            || (ext == "mp4" && &header[4..8] != b"ftyp")
        {
            return Err(format!("Invalid {ext} output from {}.", port.name()));
        }
    }
    let path = dir.join(format!(
        "{}-{:016x}.{ext}",
        port.binary(),
        rand::random::<u64>()
    ));
    fs::hard_link(temp, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

pub(super) fn media(
    port: Port,
    prompt: &str,
    dir: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let ext = match port {
        Port::Ideogram | Port::OpenMoss | Port::ZImage => "png",
        Port::Wan | Port::Ltx => "mp4",
        Port::MossSound | Port::Dasheng => "wav",
        _ => return Err("Not a prompt-based generator.".into()),
    };
    if prompt.trim().is_empty() {
        return Err("Enter a prompt first.".into());
    }
    let mut cmd = port.command()?;
    cmd.arg("--prompt")
        .arg(prompt)
        .arg("--seed")
        .arg(rand::random::<u32>().to_string());
    output(port, cmd, dir, ext, cancel)
}

pub(super) fn mesh(
    port: Port,
    image: Option<&Path>,
    mesh: Option<&Path>,
    dir: &Path,
    seed: u32,
    retry: bool,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let mut cmd = port.command()?;
    if port != Port::TripoSf {
        cmd.arg("--image")
            .arg(image.ok_or("Attach a reference image first.")?);
    }
    if port.texture() || port == Port::TripoSf {
        cmd.arg("--mesh").arg(mesh.ok_or("Open a mesh first.")?);
    }
    if matches!(port, Port::TripoBake | Port::TripoSr)
        && std::env::var("ARCANA_TRIPOSR_Q4").as_deref() != Ok("0")
    {
        cmd.arg("--q4");
    }
    match port {
        Port::TripoBake | Port::TripoSr if retry => {
            cmd.args(["--texture-size", "2048"]);
            if port == Port::TripoSr {
                cmd.args(["--resolution", "256"]);
            }
        }
        Port::TripoBake | Port::TripoSr => {}
        _ => {
            cmd.arg("--seed").arg(seed.to_string());
        }
    }
    output(port, cmd, dir, "glb", cancel)
}

#[derive(Debug, Deserialize)]
pub(super) struct Review {
    pub(super) accepted: bool,
    pub(super) score: u8,
    pub(super) reason: String,
}

pub(super) fn review(
    image: &Path,
    path: &Path,
    texture: bool,
    cancel: &AtomicBool,
) -> Result<Review, String> {
    review_checked(model_review::visual_check(path)?, |png| {
        qwen_review(image, png, texture, cancel)
    })
}

fn review_checked(
    check: model_review::VisualCheck,
    critic: impl FnOnce(Vec<u8>) -> Result<Review, String>,
) -> Result<Review, String> {
    match check {
        model_review::VisualCheck::Rejected(report) => Ok(Review {
            accepted: false,
            score: 0,
            reason: format!("Invalid mesh; visual critic skipped. {report}."),
        }),
        model_review::VisualCheck::Ready { png, report } => {
            let mut review = critic(png).map_err(|err| format!("{report}. {err}"))?;
            review.reason = format!("{report}. {}", review.reason);
            Ok(review)
        }
    }
}

fn qwen_review(
    image: &Path,
    png: Vec<u8>,
    texture: bool,
    cancel: &AtomicBool,
) -> Result<Review, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let sheet = dir.path().join("views.png");
    fs::write(&sheet, png).map_err(|e| e.to_string())?;
    let bytes = run(
        Port::Qwen
            .command()?
            .arg("--reference")
            .arg(image)
            .arg("--candidate")
            .arg(sheet)
            .arg("--task")
            .arg(if texture { "texture" } else { "geometry" }),
        cancel,
    )?;
    let review: Review =
        serde_json::from_slice(&bytes).map_err(|e| format!("Invalid Qwen3-VL response: {e}"))?;
    if review.score > 100 || review.reason.trim().is_empty() {
        return Err("Qwen3-VL returned an invalid score or missing reason.".into());
    }
    Ok(review)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_edges_reach_the_visible_reason_even_if_the_critic_fails() {
        let report = "Position-welded: 12 boundary edges, 0 nonmanifold edges";
        let ready = || model_review::VisualCheck::Ready {
            png: vec![],
            report: report.into(),
        };
        let review = review_checked(ready(), |_| {
            Ok(Review {
                accepted: true,
                score: 95,
                reason: "Reference matches.".into(),
            })
        })
        .unwrap();
        assert!(review.accepted);
        assert_eq!(review.score, 95);
        assert_eq!(review.reason, format!("{report}. Reference matches."));
        let error = review_checked(ready(), |_| Err("No worker".into())).unwrap_err();
        assert_eq!(error, format!("{report}. No worker"));
    }

    #[test]
    fn accelerator_profiles_match_installer_capabilities() {
        for worker in [Port::PartCrafter, Port::MossSound, Port::DirectTexture, Port::DirectS2] {
            assert_eq!(worker.accelerator(false, false), None);
            assert_eq!(worker.accelerator(false, true), Some("mixed-q4-vulkan-v1"));
            assert_eq!(worker.accelerator(true, false), Some("mixed-q4-rocm-v1"));
            assert_eq!(worker.accelerator(true, true), Some("mixed-q4-rocm-vulkan-v1"));
        }
        assert_eq!(Port::Dasheng.accelerator(false, true), None);
        assert_eq!(Port::Dasheng.accelerator(true, true), Some("mixed-q4-rocm-v1"));
        for worker in [Port::Wan, Port::Ltx, Port::TripoSf, Port::OpenMoss, Port::Ideogram, Port::ZImage] {
            assert_eq!(worker.accelerator(true, true), None);
        }
    }

    #[test]
    fn each_worker_has_one_revision_pin() {
        for port in [
            Port::TripoSr,
            Port::TripoSf,
            Port::PartCrafter,
            Port::DirectS2,
            Port::TrellisTexture,
            Port::DirectTexture,
            Port::TripoBake,
            Port::Ideogram,
            Port::OpenMoss,
            Port::ZImage,
            Port::Wan,
            Port::Ltx,
            Port::MossSound,
            Port::Dasheng,
            Port::Qwen,
        ] {
            let rev = revision(port.binary()).expect("worker not pinned");
            assert_eq!(rev.len(), 40);
            assert!(rev.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert_eq!(
                PINS.lines()
                    .filter(|line| line.split_whitespace().next() == Some(port.binary()))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn reject_wrong_input_type_before_launching_a_worker() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        assert!(media(Port::Qwen, "wind", dir.path(), &cancel).is_err());
        assert!(media(Port::Wan, "   ", dir.path(), &cancel).is_err());
        assert!(dir.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    #[ignore = "requires installed local workers and checkpoints for ARCANA_TEST_PORTS"]
    fn installed_media_workers() {
        let names = std::env::var("ARCANA_TEST_PORTS").expect("choose workers to exercise");
        let ports = [
            (Port::Wan, "light"),
            (Port::Ltx, "word"),
            (Port::MossSound, "wind"),
            (Port::Dasheng, "wind"),
            (Port::Ideogram, "sun"),
            (Port::OpenMoss, "sun"),
            (Port::ZImage, "sun"),
        ];
        let temp = tempfile::tempdir().unwrap();
        for name in names.split(',') {
            let (port, prompt) = ports
                .iter()
                .find(|(p, _)| p.binary() == name)
                .expect("known worker");
            let path = media(*port, prompt, temp.path(), &AtomicBool::new(false)).unwrap();
            let size = path.metadata().unwrap().len();
            assert!(size > 44);
            eprintln!(
                "Studio: {name} produced {size} bytes ({})",
                path.extension().unwrap().display()
            );
        }
    }
}
