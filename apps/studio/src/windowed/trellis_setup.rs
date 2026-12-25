//! On-demand consent and local checkpoint installation for image-to-3D models.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use trellis2::gguf::{Gguf, Kind};

const BASE_URL: &str = "https://huggingface.co/ilintar/trellis2-gguf/resolve/b351a711f70feb136c98297c501a69b28586e594/q4";
const BACKGROUND_URL: &str =
    "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx";
const MODEL_DIR: &str = "arcana/models/trellis2-gguf-q4";
const ENV: &str = "ARCANA_TRELLIS_MODELS";
const TRIPOSG_DIR: &str = "arcana/models/triposg-2c1c516";
const TRIPOSG_URL: &str =
    "https://huggingface.co/VAST-AI/TripoSG/resolve/2c1c516d22d58db486a058d98d31bb6177344e06";
const DIRECT3D_DIR: &str = "arcana/models/direct3d-v3-1.1-int8-512";
const DIRECT3D_ENV: &str = "ARCANA_DIRECT3D_DIR";
const DINO_URL: &str = "https://huggingface.co/ilintar/direct3d-v3-gguf/resolve/0098c0afd52522f233791882be67ba3f76dbeade/dinov3_vithplus.gguf?download=true";
const SHAPE_URL: &str = "https://huggingface.co/visualbruno/Direct3D-V3-1.1-int8/resolve/c0a2b66f8e7427480542ecc03d4248e32fd5755a/shape_transformers_512/model.safetensors?download=true";
use trellis2::generation::CHECKPOINTS as FILES;
const BASE_FILES: usize = 5;

#[derive(Clone, Copy)]
struct Artifact {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

// Published LFS sizes and SHA-256 OIDs at BASE_URL's revision.
const ARTIFACTS: [Artifact; FILES.len()] = [
    Artifact {
        name: FILES[0],
        bytes: 172_662_976,
        sha256: "6473cf96fd275bf84f5cc0556975a2abaa10b641e4a07101dcad561df1917ef2",
    },
    Artifact {
        name: FILES[1],
        bytes: 730_496_672,
        sha256: "a43c6393ee4a763a03e382de750d4f62752bacf969940442fd856230e62b88c2",
    },
    Artifact {
        name: FILES[2],
        bytes: 147_379_392,
        sha256: "2790b5eecb261cc877d9bf175ce2bd6dd48cd65be8c042c5f5bc023dfca01cf7",
    },
    Artifact {
        name: FILES[3],
        bytes: 730_520_576,
        sha256: "de7b87a92280035258c94314258e3b8314de39e5f001eac1ada0b4087785fb63",
    },
    Artifact {
        name: FILES[4],
        bytes: 845_423_552,
        sha256: "79a52ddfed3454f724683940c11cfbfcf76c427ab3b7fdeb4c3cfc6d26647de4",
    },
    Artifact {
        name: FILES[5],
        bytes: 730_520_576,
        sha256: "54e49e3408b9f77bdc85c3f5a400a58a1d9fc091e111986eda7caeaea621b305",
    },
];
const BACKGROUND: Artifact = Artifact {
    name: "u2netp.onnx",
    bytes: 4_574_861,
    sha256: "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8",
};

// The native TripoSG snapshot. Weight digests are upstream LFS OIDs; JSON
// SHA-256s were computed from local files matching upstream Git blob IDs.
const TRIPOSG: &[Artifact] = &[
    Artifact {
        name: "model_index.json",
        bytes: 525,
        sha256: "750af638d10fc67a5f43d19ef0a0d1d3d446174e24b73bddd0a49226016c80c2",
    },
    Artifact {
        name: "image_encoder_dinov2/config.json",
        bytes: 1_104,
        sha256: "8ed81b0d5ffd2c8b2cecd7dc1326d3eefa409bc9d525537b6b2a3c70a992fd02",
    },
    Artifact {
        name: "image_encoder_dinov2/model.safetensors",
        bytes: 1_217_522_888,
        sha256: "399fba97a95f22c36834418bc69373364a99af3a1153da1c0fb31db567c92e23",
    },
    Artifact {
        name: "transformer/config.json",
        bytes: 191,
        sha256: "54ad779e68f9bc7303122cdf291f6db48dec7c67e41d28c05ac359daf914128a",
    },
    Artifact {
        name: "transformer/diffusion_pytorch_model.safetensors",
        bytes: 5_758_280_104,
        sha256: "9192b5923f7b605b394192809aa2ceb73bf0f4009674d8e3b999b45bb97d4bf2",
    },
    Artifact {
        name: "vae/config.json",
        bytes: 335,
        sha256: "2fb6ba9b364d42c9681879dca0f7edcb978f2db974a1ca4b15d28f9b15a5baed",
    },
    Artifact {
        name: "vae/diffusion_pytorch_model.safetensors",
        bytes: 970_685_468,
        sha256: "a2e667c24927a5a35e5f19fcb4c75890e9399aa966b6db8131d7df733a750c8b",
    },
];

// Direct3D-V3 uses local aliases for checkpoints from two different repositories.
const DIRECT3D: &[Artifact] = &[
    Artifact {
        name: "dino.gguf",
        bytes: 1_682_365_792,
        sha256: "9f20ac63e3f7f2b4cdbb4bfa4af3e431e8301a87da0bfbeeeab709fac1b79546",
    },
    Artifact {
        name: "shape.safetensors",
        bytes: 1_713_254_124,
        sha256: "0f707e945634f3ea8515e239924703f24ed7d41198c865e9c7db2d07956f902a",
    },
];

fn artifacts(high: bool) -> &'static [Artifact] {
    &ARTIFACTS[..if high { FILES.len() } else { BASE_FILES }]
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Model {
    Trellis { high: bool },
    TripoSg,
    Direct3d,
    Background,
}

impl Model {
    fn manifest(self) -> &'static [Artifact] {
        match self {
            Self::Trellis { high } => artifacts(high),
            Self::TripoSg => TRIPOSG,
            Self::Direct3d => DIRECT3D,
            Self::Background => std::slice::from_ref(&BACKGROUND),
        }
    }

    fn path(self, dir: &Path) -> PathBuf {
        match self {
            Self::Background => dir.join(BACKGROUND.name),
            _ => dir.to_owned(),
        }
    }

    fn url(self, artifact: Artifact) -> String {
        let base = match self {
            Self::Trellis { .. } => BASE_URL,
            Self::TripoSg => TRIPOSG_URL,
            Self::Direct3d => match artifact.name {
                "dino.gguf" => return DINO_URL.to_owned(),
                "shape.safetensors" => return SHAPE_URL.to_owned(),
                _ => unreachable!("unknown Direct3D-V3 checkpoint"),
            },
            Self::Background => return BACKGROUND_URL.to_owned(),
        };
        format!("{base}/{}?download=true", artifact.name)
    }
}

pub(super) enum Availability {
    Ready(PathBuf),
    Missing(InstallOffer),
}

#[derive(Clone)]
pub(super) struct Paths {
    external: Option<PathBuf>,
    managed: PathBuf,
    triposg: PathBuf,
    direct3d: PathBuf,
    external_direct3d: Option<PathBuf>,
}

impl Paths {
    pub(super) fn current() -> Self {
        Self::new(
            std::env::var_os(ENV),
            std::env::var_os(DIRECT3D_ENV),
            dirs::cache_dir().unwrap_or_else(std::env::temp_dir),
        )
    }

    fn new(external: Option<OsString>, direct3d: Option<OsString>, cache: PathBuf) -> Self {
        Self {
            external: external.filter(|path| !path.is_empty()).map(PathBuf::from),
            managed: cache.join(MODEL_DIR),
            triposg: cache.join(TRIPOSG_DIR),
            direct3d: cache.join(DIRECT3D_DIR),
            external_direct3d: direct3d.filter(|path| !path.is_empty()).map(PathBuf::from),
        }
    }

    fn external(&self, high: bool) -> Option<&Path> {
        self.external.as_deref().filter(|dir| {
            artifacts(high)
                .iter()
                .zip([
                    ("patch_embed.proj.weight", 16),
                    ("input_layer.weight", 8),
                    ("input_layer.weight", 3),
                    ("input_layer.weight", 32),
                    ("from_latent.weight", 32),
                    ("input_layer.weight", 32),
                ])
                .all(|(artifact, (tensor, width))| {
                    let path = dir.join(artifact.name);
                    path.is_file()
                        && Gguf::open(path).is_ok_and(|model| {
                            model.tensors().get(tensor).is_some_and(|info| {
                                info.dims.first() == Some(&width)
                                    && model
                                        .tensors()
                                        .values()
                                        .all(|tensor| !matches!(tensor.kind, Kind::Other(_)))
                            })
                        })
                })
        })
    }

    fn external_background(&self) -> Option<PathBuf> {
        self.external
            .as_ref()
            .map(|dir| dir.join(BACKGROUND.name))
            .filter(|path| fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() != 0))
    }

    /// Discover only the model needed by this run. Missing checkpoints are
    /// offered only when the cache has enough available space for staging.
    pub(super) fn availability(
        &self,
        model: Model,
        progress: impl FnMut(&str) -> Result<()>,
    ) -> Result<Availability> {
        let dir = match model {
            Model::Trellis { high } => {
                if let Some(dir) = self.external(high) {
                    return Ok(Availability::Ready(dir.to_owned()));
                }
                &self.managed
            }
            Model::Background => {
                if let Some(path) = self.external_background() {
                    return Ok(Availability::Ready(path));
                }
                &self.managed
            }
            Model::TripoSg => &self.triposg,
            Model::Direct3d => {
                // Trust user-provided weights without writing verification stamps there.
                if let Some(dir) = self.external_direct3d.as_ref().filter(|dir| {
                    DIRECT3D.iter().all(|artifact| {
                        fs::metadata(dir.join(artifact.name))
                            .is_ok_and(|meta| meta.is_file() && meta.len() == artifact.bytes)
                    })
                }) {
                    return Ok(Availability::Ready(dir.clone()));
                }
                &self.direct3d
            }
        };
        InstallOffer::check(dir, model, model.manifest(), progress)
    }
}

pub(super) struct InstallOffer {
    dir: PathBuf,
    model: Model,
    manifest: &'static [Artifact],
    missing: Vec<Artifact>,
}

impl InstallOffer {
    fn check(
        dir: &Path,
        model: Model,
        manifest: &'static [Artifact],
        mut progress: impl FnMut(&str) -> Result<()>,
    ) -> Result<Availability> {
        let missing = missing_artifacts(dir, manifest, &mut progress)?;
        if missing.is_empty() {
            return Ok(Availability::Ready(model.path(dir)));
        }
        let offer = Self {
            dir: dir.to_owned(),
            model,
            manifest,
            missing,
        };
        ensure_space(dir, offer.missing_bytes())?;
        Ok(Availability::Missing(offer))
    }

    pub(super) fn missing_bytes(&self) -> u64 {
        artifact_bytes(&self.missing)
    }

    pub(super) fn description(&self) -> String {
        let (purpose, source) = match self.model {
            Model::Trellis { high: false } => (
                "the TRELLIS.2 512 model",
                "Hugging Face (ilintar/trellis2-gguf)",
            ),
            Model::Trellis { high: true } => (
                "the higher-resolution TRELLIS.2 model",
                "Hugging Face (ilintar/trellis2-gguf)",
            ),
            Model::TripoSg => ("TripoSG", "Hugging Face (VAST-AI/TripoSG)"),
            Model::Direct3d => (
                "Direct3D-V3 geometry refinement",
                "Hugging Face (ilintar/direct3d-v3-gguf and visualbruno/Direct3D-V3-1.1-int8)",
            ),
            Model::Background => ("background removal", "the rembg release on GitHub"),
        };
        format!(
            "Download {} of verified files for {purpose} from {source}? Processing stays on this computer.",
            display_bytes(self.missing_bytes())
        )
    }

    /// Call only after consent. Recheck for concurrent downloads or cache
    /// changes, without expanding the set of files the user approved.
    pub(super) fn download(&self, mut progress: impl FnMut(&str) -> Result<()>) -> Result<PathBuf> {
        let missing = missing_artifacts(&self.dir, self.manifest, &mut progress)?;
        if missing.iter().any(|artifact| {
            !self
                .missing
                .iter()
                .any(|offered| offered.name == artifact.name)
        }) {
            bail!("The model cache changed; request the download again for an updated estimate");
        }
        if !missing.is_empty() {
            ensure_space(&self.dir, artifact_bytes(&missing))?;
            install(&self.dir, self.model, &missing, progress)?;
        }
        Ok(self.model.path(&self.dir))
    }
}

fn missing_artifacts(
    dir: &Path,
    manifest: &[Artifact],
    progress: &mut impl FnMut(&str) -> Result<()>,
) -> Result<Vec<Artifact>> {
    let mut missing = Vec::new();
    for &artifact in manifest {
        if !verified(dir, artifact, progress)? {
            missing.push(artifact);
        }
    }
    Ok(missing)
}

fn artifact_bytes(artifacts: &[Artifact]) -> u64 {
    artifacts.iter().map(|artifact| artifact.bytes).sum()
}

fn display_bytes(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * MIB;
    let (unit, divisor) = if bytes >= GIB {
        ("GiB", GIB)
    } else {
        ("MiB", MIB)
    };
    format!(
        "{:.2} {unit} ({bytes} bytes)",
        bytes as f64 / divisor as f64
    )
}

fn ensure_space(dir: &Path, required: u64) -> Result<()> {
    if required == 0 {
        return Ok(());
    }
    // The cache need not exist yet. Query the closest existing directory,
    // without creating any directories while preparing a consent prompt.
    let mut existing = dir;
    loop {
        match fs::metadata(existing) {
            Ok(metadata) if metadata.is_dir() => break,
            Ok(_) => bail!(
                "Model cache path is not a directory: {}",
                existing.display()
            ),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                existing = existing
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
            }
            Err(error) => {
                return Err(error).with_context(|| format!("Inspect {}", existing.display()));
            }
        }
    }
    let available = available_space(existing)
        .with_context(|| format!("Check disk space for {}", dir.display()))?;
    if available < required {
        bail!(
            "Not enough disk space for {}: need {}, have {} available",
            dir.display(),
            display_bytes(required),
            display_bytes(available),
        );
    }
    Ok(())
}

#[cfg(unix)]
fn available_space(dir: &Path) -> io::Result<u64> {
    use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};

    let path = CString::new(dir.as_os_str().as_bytes())?;
    let mut stats = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: valid NUL-terminated input path and writable statvfs output.
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs initialized the output on success.
    let stats = unsafe { stats.assume_init() };
    Ok((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(windows)]
fn available_space(dir: &Path) -> io::Result<u64> {
    use std::{os::windows::ffi::OsStrExt, ptr};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            free_for_user: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    // A canonical path makes the probe independent of the current directory.
    let path: Vec<_> = dir
        .canonicalize()?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut free = 0;
    // SAFETY: valid NUL-terminated input path and writable free-space output.
    if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, ptr::null_mut(), ptr::null_mut()) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(free)
}

#[cfg(not(any(unix, windows)))]
fn available_space(_: &Path) -> io::Result<u64> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "disk-space checks are unsupported",
    ))
}

fn checkpoint_metadata(path: &Path, artifact: Artifact) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            Ok((metadata.is_file() && metadata.len() == artifact.bytes).then_some(metadata))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Inspect {}", path.display())),
    }
}

// Remember successful verification only for this exact file and pinned digest.
// ctime also catches in-place writes that restore the original mtime.
#[cfg(unix)]
fn verification_stamp(artifact: Artifact, metadata: &fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    Some(format!(
        "v1 {} {} {} {} {} {} {} {}\n",
        artifact.sha256,
        metadata.len(),
        metadata.dev(),
        metadata.ino(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
    ))
}

#[cfg(not(unix))]
fn verification_stamp(_: Artifact, _: &fs::Metadata) -> Option<String> {
    None
}

fn stamp_path(dir: &Path, artifact: Artifact) -> PathBuf {
    let path = dir.join(artifact.name);
    let mut name = OsString::from(".");
    name.push(path.file_name().expect("artifact has a filename"));
    name.push(".verified");
    path.with_file_name(name)
}

fn stamp_matches(path: &Path, expected: &str) -> bool {
    let size = expected.len() as u64;
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == size) {
        return false;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(size + 1).read_to_end(&mut bytes))
        .is_ok()
        && bytes == expected.as_bytes()
}

fn save_stamp(path: &Path, stamp: &str) -> io::Result<()> {
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().expect("stamp in model directory"))?;
    temp.write_all(stamp.as_bytes())?;
    temp.persist(path)?;
    Ok(())
}

fn verified(
    dir: &Path,
    artifact: Artifact,
    progress: &mut impl FnMut(&str) -> Result<()>,
) -> Result<bool> {
    let path = dir.join(artifact.name);
    let Some(metadata) = checkpoint_metadata(&path, artifact)? else {
        return Ok(false);
    };
    let stamp = verification_stamp(artifact, &metadata);
    let stamp_path = stamp_path(dir, artifact);
    if let Some(stamp) = &stamp {
        if stamp_matches(&stamp_path, stamp) {
            return Ok(true);
        }
    }

    let file = File::open(&path).with_context(|| format!("Open {}", path.display()))?;
    if let Some(stamp) = &stamp {
        if verification_stamp(artifact, &file.metadata()?).as_ref() != Some(stamp) {
            bail!("{} changed before verification; try again", artifact.name);
        }
    }
    let valid = copy_verified(file, io::sink(), artifact, "Checking", progress)?;
    if valid {
        if let Some(stamp) = &stamp {
            let current = checkpoint_metadata(&path, artifact)?
                .and_then(|metadata| verification_stamp(artifact, &metadata));
            if current.as_ref() != Some(stamp) {
                bail!("{} changed during verification; try again", artifact.name);
            }
            // Verification still succeeds on read-only cache directories.
            let _ = save_stamp(&stamp_path, stamp);
        }
    }
    Ok(valid)
}

fn copy_verified(
    mut reader: impl Read,
    mut writer: impl Write,
    artifact: Artifact,
    phase: &str,
    progress: &mut impl FnMut(&str) -> Result<()>,
) -> Result<bool> {
    const MIB: f64 = 1024.0 * 1024.0;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut bytes = 0;
    loop {
        progress(&format!(
            "{phase} {} · {:.1} / {:.1} MiB · {}%",
            artifact.name,
            bytes as f64 / MIB,
            artifact.bytes as f64 / MIB,
            100 * bytes / artifact.bytes.max(1),
        ))?;
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > artifact.bytes {
            return Ok(false);
        }
        hash.update(&buffer[..n]);
        writer.write_all(&buffer[..n])?;
    }
    Ok(bytes == artifact.bytes && format!("{:x}", hash.finalize()) == artifact.sha256)
}

fn install(
    dir: &Path,
    model: Model,
    missing: &[Artifact],
    mut progress: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    // This is the only routine that creates model directories or makes a network request.
    progress("Preparing the local checkpoint directory…")?;
    fs::create_dir_all(dir).with_context(|| format!("Create {}", dir.display()))?;
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .user_agent("Arcana-Studio")
        .build()
        .new_agent();
    for &artifact in missing {
        if verified(dir, artifact, &mut progress)? {
            continue;
        }
        let target = dir.join(artifact.name);
        let parent = target
            .parent()
            .context("Missing checkpoint parent directory")?;
        fs::create_dir_all(parent).with_context(|| format!("Create {}", parent.display()))?;
        ensure_space(parent, artifact.bytes)?;
        progress(&format!("Connecting to download {}…", artifact.name))?;
        let url = model.url(artifact);
        let get = |url: &str| agent.get(url).header("accept-encoding", "identity").call();
        let mut response = match get(&url) {
            // An expired cached CDN signature can return Forbidden. Vary only the query.
            Err(ureq::Error::StatusCode(403)) if !matches!(model, Model::Background) => {
                progress(&format!("Retrying {}…", artifact.name))?;
                let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
                get(&format!("{url}&arcana={nonce}"))
            }
            result => result,
        }
        .with_context(|| format!("Download {}", artifact.name))?;
        if response.status().as_u16() != 200 {
            bail!(
                "{}: unexpected HTTP status {}",
                artifact.name,
                response.status()
            );
        }
        let mut temp = tempfile::Builder::new()
            .prefix(".arcana-model-")
            .tempfile_in(parent)
            .with_context(|| format!("Stage {}", artifact.name))?;
        if !copy_verified(
            response.body_mut().as_reader(),
            temp.as_file_mut(),
            artifact,
            "Downloading",
            &mut progress,
        )
        .with_context(|| format!("Read or write {}", artifact.name))?
        {
            bail!(
                "{} does not match the pinned size and SHA-256",
                artifact.name
            );
        }
        temp.as_file().sync_all()?;
        progress(&format!("Saving {}…", artifact.name))?;
        let file = temp
            .persist(target)
            .with_context(|| format!("Save {}", artifact.name))?;
        if let Some(stamp) = file
            .metadata()
            .ok()
            .and_then(|meta| verification_stamp(artifact, &meta))
        {
            let _ = save_stamp(&stamp_path(dir, artifact), &stamp);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A minimal F32 GGUF with the tensor inspected by external compatibility.
    fn gguf(path: &Path, name: &str, width: u64) -> Result<()> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(1u64.to_le_bytes()); // tensor count
        bytes.extend(0u64.to_le_bytes()); // metadata count
        bytes.extend((name.len() as u64).to_le_bytes());
        bytes.extend(name.as_bytes());
        bytes.extend(1u32.to_le_bytes()); // rank
        bytes.extend(width.to_le_bytes());
        bytes.extend(0u32.to_le_bytes()); // type
        bytes.extend(0u64.to_le_bytes()); // offset
        bytes.resize(bytes.len().next_multiple_of(32) + (4 * width) as usize, 0);
        Ok(fs::write(path, bytes)?)
    }

    #[test]
    fn external_512_is_ready_without_high_or_background() -> Result<()> {
        let external = tempfile::tempdir()?;
        let cache = tempfile::tempdir()?;
        let paths = Paths::new(
            Some(external.path().as_os_str().to_os_string()),
            None,
            cache.path().to_owned(),
        );
        for (file, (name, width)) in FILES.iter().zip([
            ("patch_embed.proj.weight", 16),
            ("input_layer.weight", 8),
            ("input_layer.weight", 3),
            ("input_layer.weight", 32),
            ("from_latent.weight", 32),
        ]) {
            gguf(&external.path().join(file), name, width)?;
        }
        assert!(matches!(
            paths.availability(Model::Trellis { high: false }, |_| Ok(()))?,
            Availability::Ready(path) if path == external.path()
        ));
        assert!(paths.external(true).is_none());
        assert!(!paths.managed.exists());

        let high = external.path().join(FILES[5]);
        gguf(&high, "input_layer.weight", 8)?;
        assert!(paths.external(true).is_none());
        gguf(&high, "input_layer.weight", 32)?;
        assert!(matches!(
            paths.availability(Model::Trellis { high: true }, |_| Ok(()))?,
            Availability::Ready(path) if path == external.path()
        ));
        assert_eq!(paths.external_background(), None);

        let background = external.path().join(BACKGROUND.name);
        fs::write(&background, [])?;
        assert_eq!(paths.external_background(), None);
        fs::write(&background, b"trusted external ONNX")?;
        assert!(matches!(
            paths.availability(Model::Background, |_| Ok(()))?,
            Availability::Ready(path) if path == background
        ));
        assert!(!paths.managed.exists());
        Ok(())
    }

    #[test]
    fn direct3d_offer_maps_root_files_to_separate_repositories() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let model = Model::Direct3d;
        let manifest = model
            .manifest()
            .iter()
            .map(|artifact| Artifact {
                bytes: 3,
                ..*artifact
            })
            .collect::<Vec<_>>()
            .leak();
        let Availability::Missing(offer) =
            InstallOffer::check(dir.path(), model, manifest, |_| Ok(()))?
        else {
            panic!("both checkpoints are missing");
        };
        assert_eq!(offer.missing_bytes(), 6);
        assert!(offer.description().contains("Direct3D-V3"));
        assert_eq!(offer.missing[0].name, "dino.gguf");
        assert_eq!(model.url(offer.missing[0]), DINO_URL);
        assert_eq!(offer.missing[1].name, "shape.safetensors");
        assert_eq!(model.url(offer.missing[1]), SHAPE_URL);
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn managed_offer_reuses_verified_base_and_prices_only_missing_high() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let manifest = ARTIFACTS.map(|artifact| Artifact {
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ..artifact
        });
        let manifest = Box::leak(Box::new(manifest));
        for artifact in &manifest[..BASE_FILES] {
            fs::write(dir.path().join(artifact.name), b"abc")?;
        }
        let model = Model::Trellis { high: true };
        let Availability::Missing(seen) =
            InstallOffer::check(dir.path(), model, manifest, |_| Ok(()))?
        else {
            panic!("high checkpoint is missing");
        };
        assert_eq!(seen.missing.len(), 1);
        assert_eq!(seen.missing[0].name, FILES[5]);
        assert_eq!(seen.missing_bytes(), 3);
        assert!(seen.description().contains("3 bytes"));

        // A same-sized file with the wrong hash must not be reused.
        fs::write(dir.path().join(FILES[0]), b"bad")?;
        assert!(seen
            .download(|_| Ok(()))
            .unwrap_err()
            .to_string()
            .contains("cache changed"));
        let Availability::Missing(seen) =
            InstallOffer::check(dir.path(), model, manifest, |_| Ok(()))?
        else {
            panic!("high and corrupt checkpoints are missing");
        };
        assert_eq!(seen.missing_bytes(), 6);
        assert_eq!(
            seen.missing
                .iter()
                .map(|artifact| artifact.name)
                .collect::<Vec<_>>(),
            [FILES[0], FILES[5]]
        );
        // Files installed after the offer do not get downloaded again.
        fs::write(dir.path().join(FILES[0]), b"abc")?;
        fs::write(dir.path().join(FILES[5]), b"abc")?;
        assert_eq!(seen.download(|_| Ok(()))?, dir.path());
        Ok(())
    }

    #[test]
    fn insufficient_space_prevents_offer_without_creating_directories() -> Result<()> {
        const HUGE: &[Artifact] = &[Artifact {
            name: "large",
            bytes: u64::MAX,
            sha256: BACKGROUND.sha256,
        }];
        let dir = tempfile::tempdir()?;
        let cache = dir.path().join("not-yet-created").join("cache");
        let Err(error) = InstallOffer::check(&cache, Model::TripoSg, HUGE, |_| Ok(())) else {
            panic!("a download cannot be offered when it will not fit");
        };
        assert!(error.to_string().contains("Not enough disk space"));
        assert!(!cache.parent().unwrap().exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn managed_verification_reuses_only_unchanged_checkpoints() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let artifact = Artifact {
            name: "nested/test.gguf",
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let path = dir.path().join(artifact.name);
        let receipt = stamp_path(dir.path(), artifact);
        fs::create_dir(path.parent().unwrap())?;
        fs::write(&path, b"abc")?;

        let mut checked = false;
        assert!(verified(dir.path(), artifact, &mut |_| {
            checked = true;
            Ok(())
        })?);
        assert!(checked && receipt.is_file());
        assert!(verified(dir.path(), artifact, &mut |_| {
            bail!("unchanged checkpoint should not be read")
        })?);
        let new_digest = Artifact {
            sha256: BACKGROUND.sha256,
            ..artifact
        };
        assert!(!verified(dir.path(), new_digest, &mut |_| Ok(()))?);

        fs::write(&receipt, b"incomplete stamp")?;
        assert!(verified(dir.path(), artifact, &mut |_| Ok(()))?);
        let replacement = dir.path().join("replacement");
        fs::write(&replacement, b"bad")?;
        File::options()
            .write(true)
            .open(&replacement)?
            .set_modified(fs::metadata(&path)?.modified()?)?;
        fs::rename(&replacement, &path)?;
        assert!(!verified(dir.path(), artifact, &mut |_| Ok(()))?);
        Ok(())
    }
}
