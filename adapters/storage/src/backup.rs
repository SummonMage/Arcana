//! Folder backup with per-file verification (Phase 2a of `PLAN.md`).
//!
//! [`backup_folder`] recursively copies a source folder into a destination
//! folder, creating directories and overwriting existing files without
//! wiping the destination first. Every copied file is verified by
//! re-reading both the source and the copy and comparing bytes, so a failed
//! transfer is recorded in the report instead of silently producing a
//! "successful" backup: a broken symlink or an unreadable file becomes a
//! [`BackupFailure`] entry, and [`BackupReport::success`] is `false`
//! whenever any file failed.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Errors produced by [`backup_folder`].
///
/// Only hard errors are returned as `Err`; per-file problems (broken
/// symlinks, unreadable files, copy mismatches) are recorded as
/// [`BackupFailure`] entries in the [`BackupReport`] instead.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// Underlying filesystem failure (e.g. destination not writable).
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// The source folder does not exist (or is not a folder).
    #[error("source folder does not exist: {0}")]
    SourceMissing(String),
    /// Copying between overlapping trees could overwrite the originals.
    #[error("backup source and destination must not overlap")]
    OverlappingFolders,
}

/// One file that could not be copied or verified.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupFailure {
    /// Path of the file relative to the source root (forward slashes).
    pub path: String,
    /// What went wrong.
    pub message: String,
}

/// The outcome of a [`backup_folder`] run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupReport {
    /// Files copied into the destination, relative to the source root.
    pub copied: Vec<String>,
    /// Files whose copy was verified byte-identical against the source.
    pub verified: Vec<String>,
    /// Files that failed to copy or verify.
    pub failures: Vec<BackupFailure>,
}

impl BackupReport {
    /// Whether every file was copied and verified (no failures).
    pub fn success(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Render `path` relative to `root` with forward slashes as the separator,
/// falling back to the full display path when it is not under `root`.
fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|rel| {
            rel.components()
                .map(|component| component.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_else(|_| path.display().to_string())
}

/// Copy one file, then verify the copy by re-reading both sides and
/// comparing bytes. Pushes onto `report`; never fails hard.
fn copy_and_verify(root: &Path, src: &Path, dest: &Path, report: &mut BackupReport) {
    let rel = relative(root, src);
    match fs::copy(src, dest) {
        Ok(_) => report.copied.push(rel.clone()),
        Err(err) => {
            report.failures.push(BackupFailure {
                path: rel,
                message: format!("copy failed: {err}"),
            });
            return;
        }
    }
    match (fs::read(src), fs::read(dest)) {
        (Ok(source_bytes), Ok(copy_bytes)) if source_bytes == copy_bytes => {
            report.verified.push(rel);
        }
        (Ok(_), Ok(_)) => report.failures.push(BackupFailure {
            path: rel,
            message: "copy does not match source bytes".to_string(),
        }),
        (Err(err), _) => report.failures.push(BackupFailure {
            path: rel,
            message: format!("re-reading source failed: {err}"),
        }),
        (_, Err(err)) => report.failures.push(BackupFailure {
            path: rel,
            message: format!("re-reading copy failed: {err}"),
        }),
    }
}

/// Recursively copy `dir` into `dest_dir`, recording every file in
/// `report`. Directories are created as needed; per-file problems become
/// [`BackupFailure`] entries.
fn copy_tree(
    root: &Path,
    dir: &Path,
    dest_dir: &Path,
    report: &mut BackupReport,
) -> Result<(), BackupError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let target = dest_dir.join(entry.file_name());
        if target.is_symlink() {
            report.failures.push(BackupFailure {
                path: relative(root, &path),
                message: "destination is a symlink".to_string(),
            });
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            fs::create_dir_all(&target)?;
            copy_tree(root, &path, &target, report)?;
        } else if file_type.is_symlink() {
            match fs::metadata(&path) {
                Ok(meta) if meta.is_dir() => {
                    fs::create_dir_all(&target)?;
                    copy_tree(root, &path, &target, report)?;
                }
                Ok(meta) if meta.is_file() => copy_and_verify(root, &path, &target, report),
                Ok(_) => report.failures.push(BackupFailure {
                    path: relative(root, &path),
                    message: "symlink target is not a regular file".to_string(),
                }),
                Err(err) => report.failures.push(BackupFailure {
                    path: relative(root, &path),
                    message: format!("broken symlink: {err}"),
                }),
            }
        } else if file_type.is_file() {
            copy_and_verify(root, &path, &target, report);
        }
        // Other entry types (sockets, devices, ...) are skipped.
    }
    Ok(())
}

/// Recursively copy the source folder `src` into the destination folder
/// `dest`, creating directories and overwriting existing files; `dest` is
/// not wiped first.
///
/// After copying each file, both the source and the copy are re-read and
/// compared byte-for-byte: an equal pair lands in [`BackupReport::verified`],
/// a mismatch or a read error lands in [`BackupReport::failures`]. Broken
/// symlinks and unreadable files become failures too, which is how a failed
/// transfer is detected deterministically. The report is returned `Ok` even
/// when some files failed; only hard errors (missing `src`, unwritable
/// `dest`) are [`BackupError`].
pub fn backup_folder(src: &Path, dest: &Path) -> Result<BackupReport, BackupError> {
    if !src.is_dir() {
        return Err(BackupError::SourceMissing(src.display().to_string()));
    }
    fs::create_dir_all(dest)?;
    let source_root = src.canonicalize()?;
    let dest_root = dest.canonicalize()?;
    if dest_root.starts_with(&source_root) || source_root.starts_with(&dest_root) {
        return Err(BackupError::OverlappingFolders);
    }
    let mut report = BackupReport {
        copied: Vec::new(),
        verified: Vec::new(),
        failures: Vec::new(),
    };
    copy_tree(src, src, dest, &mut report)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A unique temp directory for one test, created eagerly.
    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "arcana-backup-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn backup_copies_and_verifies() {
        let base = temp_dir("copy");
        let src = base.join("src");
        let nested = src.join("nested/deeper");
        fs::create_dir_all(&nested).unwrap();
        fs::write(src.join("notes.md"), b"# notes\nbackup me\n").unwrap();
        // Non-UTF8 binary content.
        let binary: &[u8] = &[0x00, 0xFF, 0xD8, 0x01, 0x7F, 0x80, 0x2A];
        fs::write(nested.join("blob.bin"), binary).unwrap();

        let dest = base.join("dest");
        let report = backup_folder(&src, &dest).unwrap();
        assert!(report.success());
        assert!(report.failures.is_empty());
        assert!(report.copied.iter().any(|i| i == "notes.md"));
        assert!(report.copied.iter().any(|i| i == "nested/deeper/blob.bin"));
        assert_eq!(report.verified, report.copied);

        assert_eq!(
            fs::read(dest.join("notes.md")).unwrap(),
            b"# notes\nbackup me\n"
        );
        assert_eq!(
            fs::read(dest.join("nested/deeper/blob.bin")).unwrap(),
            binary
        );

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn failed_transfer_never_reports_success() {
        let base = temp_dir("failed");
        let src = base.join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("ok.txt"), b"fine").unwrap();
        std::os::unix::fs::symlink("nowhere.bin", src.join("broken.link")).unwrap();

        let dest = base.join("dest");
        let report = backup_folder(&src, &dest).unwrap();
        assert!(!report.success());
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].path, "broken.link");
        assert!(report.failures[0].message.contains("broken symlink"));
        // The healthy file was still copied and verified.
        assert!(report.copied.iter().any(|i| i == "ok.txt"));
        assert!(report.verified.iter().any(|i| i == "ok.txt"));

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn overlapping_backups_are_rejected_without_changing_originals() {
        let base = temp_dir("overlap");
        let src = base.join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("original"), b"intact").unwrap();
        for dest in [&src, &src.join("nested"), &base] {
            assert!(matches!(
                backup_folder(&src, dest),
                Err(BackupError::OverlappingFolders)
            ));
        }
        assert_eq!(fs::read(src.join("original")).unwrap(), b"intact");
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn backup_does_not_follow_destination_symlinks() {
        let base = temp_dir("linked-dest");
        let src = base.join("src");
        let dest = base.join("dest");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dest).unwrap();
        fs::write(src.join("original"), b"intact").unwrap();
        std::os::unix::fs::symlink(src.join("original"), dest.join("original")).unwrap();
        assert!(!backup_folder(&src, &dest).unwrap().success());
        assert_eq!(fs::read(src.join("original")).unwrap(), b"intact");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn backup_over_existing_dest_is_repeatable() {
        let base = temp_dir("repeatable");
        let src = base.join("src");
        fs::create_dir_all(src.join("deep")).unwrap();
        let binary: &[u8] = &[1, 2, 3, 250, 255];
        fs::write(src.join("deep/x.bin"), binary).unwrap();

        let dest = base.join("dest");
        let first = backup_folder(&src, &dest).unwrap();
        assert!(first.success());
        // Second run into the same destination: still fine, dest not wiped.
        let second = backup_folder(&src, &dest).unwrap();
        assert!(second.success());
        assert_eq!(fs::read(dest.join("deep/x.bin")).unwrap(), binary);

        fs::remove_dir_all(&base).unwrap();
    }
}
