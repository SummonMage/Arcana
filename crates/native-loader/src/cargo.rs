//! Cargo helpers for explicitly trusted local projects. Cargo build scripts,
//! test binaries and native libraries execute with the caller's permissions.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

/// An isolated directory removed when its owner goes out of scope.
#[derive(Debug)]
pub struct ScratchDir(PathBuf);

impl ScratchDir {
    /// Create a fresh directory for staging sources or build output.
    pub fn new() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir().canonicalize()?;
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("arcana-native-{}-{id}", std::process::id()));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
    }

    /// The path remains valid until this directory is dropped.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A trusted, offline Cargo invocation rooted at a specific manifest.
pub fn command(subcommand: &str, manifest: &Path) -> Command {
    let mut command =
        Command::new(std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")));
    command
        .current_dir(manifest.parent().expect("manifest has a parent"))
        .arg(subcommand)
        .args(["--offline", "--manifest-path"])
        .arg(manifest);
    command
}

/// Cargo compiler messages plus the process status and non-JSON output.
pub struct Output {
    pub success: bool,
    pub messages: Vec<Value>,
    pub text: String,
}

/// Capture rustc diagnostics and Cargo's artifact records.
pub fn run(mut command: Command, target: &Path) -> io::Result<Output> {
    let output = command
        .args(["--message-format", "json", "--target-dir"])
        .arg(target)
        .output()?;
    let mut messages = Vec::new();
    let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        match serde_json::from_str::<Value>(line) {
            Ok(message) if message.get("reason").is_some() => messages.push(message),
            _ => {
                text.push('\n');
                text.push_str(line);
            }
        }
    }
    Ok(Output {
        success: output.status.success(),
        messages,
        text,
    })
}

/// Find the actual host dynamic library reported for the selected manifest.
pub fn cdylib(messages: &[Value], manifest: &Path) -> Option<PathBuf> {
    let manifest = manifest.to_str()?;
    messages
        .iter()
        .filter(|message| {
            message["reason"] == "compiler-artifact"
                && message["manifest_path"] == manifest
                && message["target"]["crate_types"]
                    .as_array()
                    .is_some_and(|types| types.iter().any(|ty| ty == "cdylib"))
        })
        .filter_map(|message| message["filenames"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .map(Path::new)
        .find(|path| {
            path.extension()
                .is_some_and(|ext| ext == std::env::consts::DLL_EXTENSION)
        })
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cdylib_uses_selected_package_and_platform_extension() {
        let manifest = Path::new("selected/Cargo.toml");
        let filename = format!("target/debug/plugin.{}", std::env::consts::DLL_EXTENSION);
        let artifact = |reason, manifest_path, crate_type, filename: &str| {
            json!({
                "reason": reason,
                "manifest_path": manifest_path,
                "target": { "crate_types": [crate_type] },
                "filenames": [filename],
            })
        };
        let mut messages = vec![
            artifact(
                "compiler-artifact",
                "dependency/Cargo.toml",
                "cdylib",
                &filename,
            ),
            artifact(
                "compiler-artifact",
                "selected/Cargo.toml",
                "rlib",
                &filename,
            ),
            artifact(
                "compiler-artifact",
                "selected/Cargo.toml",
                "cdylib",
                "target/debug/plugin.rlib",
            ),
            artifact(
                "compiler-message",
                "selected/Cargo.toml",
                "cdylib",
                &filename,
            ),
        ];
        assert_eq!(cdylib(&messages, manifest), None);
        messages.push(artifact(
            "compiler-artifact",
            "selected/Cargo.toml",
            "cdylib",
            &filename,
        ));
        assert_eq!(cdylib(&messages, manifest), Some(PathBuf::from(filename)));
    }
}
