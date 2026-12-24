//! Explicit installation of the pinned all-MiniLM-L6-v2 embedding model (Apache-2.0).
//!
//! `ARCANA_MODEL_EMBEDDINGS_DIR` can point to the exact model directory, including
//! a manually provisioned offline copy. An unset or empty override uses the
//! platform data directory. Discovery never downloads files.

use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// Model card: https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/blob/1110a243fdf4706b3f48f1d95db1a4f5529b4d41/README.md
const BASE_URL: &str = "https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/1110a243fdf4706b3f48f1d95db1a4f5529b4d41";

struct Artifact {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

const ARTIFACTS: [Artifact; 3] = [
    Artifact {
        name: "config.json",
        bytes: 612,
        sha256: "953f9c0d463486b10a6871cc2fd59f223b2c70184f49815e7efbcab5d8908b41",
    },
    Artifact {
        name: "tokenizer.json",
        bytes: 466_247,
        sha256: "be50c3628f2bf5bb5e3a7f17b1f74611b2561a3a27eeab05e5aa30f411572037",
    },
    Artifact {
        name: "model.safetensors",
        bytes: 90_868_376,
        sha256: "53aa51172d142c89d9012cce15ae4d6cc0ca6895895114379cacb4fab128d9db",
    },
];

/// Returns the configured path, which might not exist yet.
pub(crate) fn directory() -> Option<PathBuf> {
    std::env::var_os("ARCANA_MODEL_EMBEDDINGS_DIR")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            dirs::data_dir().map(|path| path.join("arcana/model-embeddings/all-MiniLM-L6-v2"))
        })
}

/// Downloads and verifies the model on explicit request; healthy installs need no network.
pub(crate) fn install() -> Result<PathBuf> {
    let target = directory().context("no data directory; set ARCANA_MODEL_EMBEDDINGS_DIR")?;
    let installed = match fs::symlink_metadata(&target) {
        Ok(metadata) if metadata.is_dir() => true,
        Ok(_) => bail!("model destination is not a directory: {}", target.display()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).with_context(|| format!("inspect {}", target.display())),
    };
    let mut needed = Vec::new();
    for artifact in &ARTIFACTS {
        if !installed || !verified(&target.join(artifact.name), artifact)? {
            needed.push(artifact);
        }
    }
    if needed.is_empty() {
        return Ok(target);
    }

    let staging_parent = if installed {
        target.as_path()
    } else {
        let parent = target
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        parent
    };
    let staging = tempfile::Builder::new()
        .prefix(".arcana-embedding-")
        .tempdir_in(staging_parent)
        .with_context(|| format!("stage model files in {}", staging_parent.display()))?;
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(5)
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent("Arcana-Studio")
        .build()
        .new_agent();
    for artifact in &needed {
        download(&agent, artifact, &staging.path().join(artifact.name))
            .with_context(|| format!("download pinned {}", artifact.name))?;
    }

    if installed {
        // Stage everything before touching an existing install. Replace each known
        // bad file in one rename, leaving valid artifacts and unrelated files alone.
        for artifact in needed {
            let dest = target.join(artifact.name);
            if !verified(&dest, artifact)? {
                fs::rename(staging.path().join(artifact.name), &dest)
                    .with_context(|| format!("publish {}", dest.display()))?;
            }
        }
    } else {
        // A first install becomes visible with all three files at once.
        fs::rename(staging.path(), &target)
            .with_context(|| format!("publish model directory {}", target.display()))?;
    }
    Ok(target)
}

fn verified(path: &Path, artifact: &Artifact) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => bail!(
            "refusing to replace non-regular model file {}",
            path.display()
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).with_context(|| format!("inspect {}", path.display())),
    };
    if metadata.len() != artifact.bytes {
        return Ok(false);
    }
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    copy_verified(file, io::sink(), artifact).with_context(|| format!("verify {}", path.display()))
}

fn download(agent: &ureq::Agent, artifact: &Artifact, path: &Path) -> Result<()> {
    let url = format!("{BASE_URL}/{}?download=true", artifact.name);
    let get = |url: &str| agent.get(url).header("accept-encoding", "identity").call();
    let mut response = match get(&url) {
        Err(ureq::Error::StatusCode(403)) => {
            // An intermediary can cache Hugging Face's short-lived signed CDN
            // redirect after it expires. Vary only the query, never the pinned path.
            let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            get(&format!("{url}&arcana={nonce}"))?
        }
        result => result?,
    };
    if response.status().as_u16() != 200 {
        bail!("unexpected HTTP status {}", response.status());
    }
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if !copy_verified(response.body_mut().as_reader(), &mut file, artifact)? {
        bail!("response does not match the pinned size and SHA-256");
    }
    file.sync_all()?;
    Ok(())
}

/// Streams no more than the expected length plus one byte (for overlength detection).
/// The caller must stage the output until the length and digest both match.
fn copy_verified(
    reader: impl Read,
    mut writer: impl Write,
    artifact: &Artifact,
) -> io::Result<bool> {
    let mut reader = reader.take(artifact.bytes + 1);
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut total = 0;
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
    }
    Ok(total == artifact.bytes && format!("{:x}", hash.finalize()) == artifact.sha256)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: Artifact = Artifact {
        name: "fixture",
        bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };

    #[test]
    fn checks_length_and_digest_and_bounds_reads() {
        let mut output = Vec::new();
        assert!(copy_verified(&b"abc"[..], &mut output, &FIXTURE).unwrap());
        assert_eq!(output, b"abc");
        assert!(!copy_verified(&b"ab"[..], io::sink(), &FIXTURE).unwrap());
        assert!(!copy_verified(&b"abd"[..], io::sink(), &FIXTURE).unwrap());

        let mut oversized = &b"abcdef"[..];
        assert!(!copy_verified(&mut oversized, io::sink(), &FIXTURE).unwrap());
        assert_eq!(oversized, b"ef");
    }

    #[test]
    fn refuses_non_regular_artifact_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FIXTURE.name);
        assert!(!verified(&path, &FIXTURE).unwrap());
        fs::create_dir(&path).unwrap();
        assert!(verified(&path, &FIXTURE).is_err());
    }
}
