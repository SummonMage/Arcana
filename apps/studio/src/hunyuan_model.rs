//! Explicit installation of the pinned Hunyuan3D-2mini Turbo ONNX models.
//!
//! `ARCANA_HUNYUAN_MODEL_DIR` can point to the exact model directory, including
//! an offline copy. Discovery never downloads or hashes files.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Sizes and LFS SHA-256 OIDs from the pinned repository tree:
// https://huggingface.co/api/models/creador/hunyuan3d-2mini-turbo-onnx/tree/a7ba7383016f58d2552876244864bf5a91700eb9
const BASE_URL: &str = "https://huggingface.co/creador/hunyuan3d-2mini-turbo-onnx/resolve/a7ba7383016f58d2552876244864bf5a91700eb9";
pub(crate) const LICENSE_URL: &str = "https://huggingface.co/tencent/Hunyuan3D-2mini/blob/f90a0f7df7d5e6f71109cf333f6a95a0ae3194a6/LICENSE";
pub(crate) const DOWNLOAD_BYTES: u64 =
    ARTIFACTS[0].bytes + ARTIFACTS[1].bytes + ARTIFACTS[2].bytes + ARTIFACTS[3].bytes;

struct Artifact {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

const ARTIFACTS: [Artifact; 4] = [
    Artifact {
        name: "dinov2_giant_1022_int8.onnx",
        bytes: 1_223_988_105,
        sha256: "8429fb4bde0bccf4ed87429cd457f18993bcbc88a090512ea93192c8931c0de2",
    },
    Artifact {
        name: "dit_turbo.onnx",
        bytes: 1_122_074_487,
        sha256: "c86df6cba75bb91874d521004a650d3d5ac7ce6b2406955e62ca6d54a9b6be7a",
    },
    Artifact {
        name: "vae_kv.onnx",
        bytes: 405_541_775,
        sha256: "e508ca1b332394f0c996fd0157f4f0b4a4f76178e8fcbaa13e3e4a51b9de217e",
    },
    Artifact {
        name: "vae_query.onnx",
        bytes: 2_167_151,
        sha256: "22c85052811c07ebac315b55a2c94a767723105767ed257832167d1a5838f310",
    },
];

pub(crate) fn directory() -> PathBuf {
    std::env::var_os("ARCANA_HUNYUAN_MODEL_DIR")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::cache_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("arcana/models/hunyuan3d-2mini-turbo-onnx")
        })
}

/// Cheap readiness check (regular files of the expected sizes, not a digest check).
pub(crate) fn is_installed(dir: &Path) -> bool {
    fs::symlink_metadata(dir).is_ok_and(|metadata| metadata.is_dir())
        && ARTIFACTS
            .iter()
            .all(|artifact| has_expected_size(&dir.join(artifact.name), artifact).unwrap_or(false))
}

/// Installs only on explicit request. A callback error cancels the operation;
/// completed, verified artifacts remain reusable on the next attempt.
pub(crate) fn install(dir: &Path, mut progress: impl FnMut(&str) -> Result<()>) -> Result<()> {
    progress("Checking Hunyuan3D model files")?;
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    if !fs::symlink_metadata(dir)?.is_dir() {
        bail!("model destination is not a directory: {}", dir.display());
    }
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .user_agent("Arcana-Studio")
        .build()
        .new_agent();
    for artifact in &ARTIFACTS {
        let path = dir.join(artifact.name);
        if verified(&path, artifact, &mut progress)
            .with_context(|| format!("verify {}", path.display()))?
        {
            continue;
        }
        download(&agent, dir, artifact, &mut progress)
            .with_context(|| format!("download pinned {}", artifact.name))?;
    }
    Ok(())
}

fn has_expected_size(path: &Path, artifact: &Artifact) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(metadata.len() == artifact.bytes),
        Ok(_) => bail!("not a regular model file: {}", path.display()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("inspect {}", path.display())),
    }
}

fn verified(
    path: &Path,
    artifact: &Artifact,
    progress: &mut impl FnMut(&str) -> Result<()>,
) -> Result<bool> {
    if !has_expected_size(path, artifact)? {
        return Ok(false);
    }
    copy_verified(
        File::open(path)?,
        io::sink(),
        artifact,
        report_bytes("Verifying", artifact, progress),
    )
}

fn download(
    agent: &ureq::Agent,
    dir: &Path,
    artifact: &Artifact,
    progress: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    progress(&format!("Connecting to download {}", artifact.name))?;
    let url = format!("{BASE_URL}/{}?download=true", artifact.name);
    let get = |url: &str| agent.get(url).header("accept-encoding", "identity").call();
    let mut response = match get(&url) {
        Err(ureq::Error::StatusCode(403)) => {
            // A cached Hugging Face redirect may contain an expired CDN signature.
            // Vary only the query; the repository path and revision remain pinned.
            progress(&format!("Retrying download of {}", artifact.name))?;
            let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            get(&format!("{url}&arcana={nonce}"))?
        }
        result => result?,
    };
    if response.status().as_u16() != 200 {
        bail!("unexpected HTTP status {}", response.status());
    }
    publish(dir, artifact, response.body_mut().as_reader(), progress)
}

fn publish(
    dir: &Path,
    artifact: &Artifact,
    reader: impl Read,
    progress: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let mut temp = tempfile::Builder::new()
        .prefix(".arcana-hunyuan-")
        .tempfile_in(dir)
        .with_context(|| format!("stage model file in {}", dir.display()))?;
    if !copy_verified(
        reader,
        temp.as_file_mut(),
        artifact,
        report_bytes("Downloading", artifact, progress),
    )? {
        bail!("response does not match the pinned size and SHA-256");
    }
    temp.as_file().sync_all()?;
    progress(&format!("Saving {}", artifact.name))?;
    let path = dir.join(artifact.name);
    temp.persist(&path)
        .with_context(|| format!("publish {}", path.display()))?;
    Ok(())
}

fn report_bytes<'a>(
    action: &'a str,
    artifact: &'a Artifact,
    progress: &'a mut impl FnMut(&str) -> Result<()>,
) -> impl FnMut(u64) -> Result<()> + 'a {
    let mut last_report = Instant::now();
    move |bytes| {
        if bytes == 0
            || bytes == artifact.bytes
            || last_report.elapsed() >= Duration::from_millis(250)
        {
            progress(&format!(
                "{action} {} ({:.1}/{:.1} MiB)",
                artifact.name,
                bytes as f64 / 1_048_576.0,
                artifact.bytes as f64 / 1_048_576.0,
            ))?;
            last_report = Instant::now();
        }
        Ok(())
    }
}

/// Consume at most the expected length plus one byte, and check both size and digest.
/// Callers that write output must stage it until this returns `Ok(true)`.
fn copy_verified(
    reader: impl Read,
    mut writer: impl Write,
    artifact: &Artifact,
    mut progress: impl FnMut(u64) -> Result<()>,
) -> Result<bool> {
    let mut reader = reader.take(artifact.bytes + 1);
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut total = 0;
    progress(total)?;
    loop {
        let read = match reader.read(&mut buf) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > artifact.bytes {
            return Ok(false);
        }
        hash.update(&buf[..read]);
        writer.write_all(&buf[..read])?;
        progress(total)?;
    }
    Ok(total == artifact.bytes && format!("{:x}", hash.finalize()) == artifact.sha256)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: Artifact = Artifact {
        name: "fixture.onnx",
        bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };

    #[test]
    fn checks_length_and_digest_and_bounds_reads() {
        let mut output = Vec::new();
        let mut reports = Vec::new();
        assert!(copy_verified(&b"abc"[..], &mut output, &FIXTURE, |bytes| {
            reports.push(bytes);
            Ok(())
        })
        .unwrap());
        assert_eq!(output, b"abc");
        assert_eq!(reports, [0, 3]);
        for invalid in [&b"ab"[..], &b"abd"[..]] {
            assert!(!copy_verified(invalid, io::sink(), &FIXTURE, |_| Ok(())).unwrap());
        }
        let mut oversized = &b"abcdef"[..];
        assert!(!copy_verified(&mut oversized, io::sink(), &FIXTURE, |_| Ok(())).unwrap());
        assert_eq!(oversized, b"ef");
    }

    #[test]
    fn verified_reuse_checks_contents_not_just_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FIXTURE.name);
        assert!(!verified(&path, &FIXTURE, &mut |_| Ok(())).unwrap());
        fs::write(&path, b"abd").unwrap();
        assert!(has_expected_size(&path, &FIXTURE).unwrap());
        assert!(!verified(&path, &FIXTURE, &mut |_| Ok(())).unwrap());
        fs::write(&path, b"abc").unwrap();
        assert!(verified(&path, &FIXTURE, &mut |_| Ok(())).unwrap());
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(verified(&path, &FIXTURE, &mut |_| Ok(())).is_err());
    }

    #[test]
    fn cancellation_and_bad_digest_preserve_destination_and_remove_staging() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FIXTURE.name);
        fs::write(&path, b"old").unwrap();
        for cancel_at in [2, 3] {
            let mut reports = 0;
            let error = publish(dir.path(), &FIXTURE, &b"abc"[..], &mut |_| {
                reports += 1;
                if reports == cancel_at {
                    bail!("cancelled");
                }
                Ok(())
            })
            .unwrap_err();
            assert_eq!(error.to_string(), "cancelled");
            assert_eq!(fs::read(&path).unwrap(), b"old");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }

        assert!(publish(dir.path(), &FIXTURE, &b"abd"[..], &mut |_| Ok(())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

        publish(dir.path(), &FIXTURE, &b"abc"[..], &mut |_| Ok(())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"abc");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn cancelling_install_before_setup_creates_no_directory() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("models");
        let error = install(&destination, |_| bail!("cancelled")).unwrap_err();
        assert_eq!(error.to_string(), "cancelled");
        assert!(!destination.exists());
    }
}
