//! Player-side package revalidation — PLAN.md box 746: "Revalidate packages
//! in the player."
//!
//! Before play, the player revalidates the project's release package so a
//! corrupt package surfaces as reported issues instead of a silently bad run:
//!
//! * When the project directory already contains a built package
//!   (`release.json`, written by [`arcana_package::build`]), the package is
//!   revalidated with [`arcana_package::verify`]: manifest structure, entry
//!   scene presence, packaged asset paths, SHA-256 digests and byte counts.
//! * Otherwise the project itself is revalidated: the manifest and entry scene
//!   are loaded through [`arcana_project::load_project`] (schema issues become
//!   reported issues rather than a hard failure), and every asset record
//!   under `assets/` is checked against its original bytes in
//!   `objects/sha256/` — the layout [`arcana_export`] reads from: parseable
//!   records, present object files, matching digests and byte counts, and
//!   unique record IDs.
//!
//! The binary in `main.rs` wires [`revalidate_package`] into the headless run:
//! hard [`PackageError`]s and reported issues fail the run with a non-zero
//! exit code instead of playing a corrupt package.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use arcana_package::{PackageError, ASSET_RECORD_SUFFIX, RELEASE_FILE};
use arcana_project::{load_project, ProjectError, Report, PROJECT_MANIFEST, RACE_FILE};
use arcana_storage::{AssetRecord, Digest};

/// Revalidate the package for `project_dir` before play.
///
/// Returns the revalidation [`Report`] (empty [`Report::issues`] on a clean
/// package) or a hard [`PackageError`] when the package cannot be assessed at
/// all (missing manifest, malformed `release.json`, unreadable directory).
///
/// When `project_dir` holds a built package (`release.json`), the package is
/// revalidated as published. Otherwise the project's own manifest, entry scene
/// and asset records are revalidated, as described in the [crate
/// docs](crate).
pub fn revalidate_package(project_dir: &Path) -> Result<Report, PackageError> {
    if !matches!(
        project_dir.join(RELEASE_FILE).symlink_metadata(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound
    ) {
        let release = match arcana_package::ReleaseManifest::load(project_dir) {
            Ok(release) => release,
            Err(err) => {
                let mut report = Report::default();
                report.push(Some(RELEASE_FILE), err.to_string());
                return Ok(report);
            }
        };
        let mut report = arcana_package::verify_manifest(project_dir, &release);
        if release.guest_profile == arcana_package::GuestProfile::Native && report.is_valid() {
            // Runtime loads arcana.toml, not release.json. Don't validate one
            // scene and then launch another.
            let loaded =
                load_project(project_dir).map_err(|e| map_project_error(project_dir, e))?;
            if loaded.scene_path != project_dir.join(&release.entry_scene) {
                report.push(Some(PROJECT_MANIFEST), "entry scene differs from release");
            }
            for message in loaded.errors {
                report.push(None, message);
            }
        }
        return Ok(report);
    }
    revalidate_project(project_dir)
}

/// Revalidate an unpackaged project: manifest + entry scene load (schema
/// issues are reported, load errors are hard), plus every asset record's
/// original bytes.
fn revalidate_project(project_dir: &Path) -> Result<Report, PackageError> {
    let mut report = Report::default();
    match load_project(project_dir) {
        Ok(loaded) => {
            for message in &loaded.errors {
                report.push(None, message.clone());
            }
        }
        Err(err) => return Err(map_project_error(project_dir, err)),
    }
    revalidate_asset_records(project_dir, &mut report);
    Ok(report)
}

/// Check every `*.asset.json` record under `<project_dir>/assets/` against its
/// original bytes in `objects/sha256/<digest>`. Unparsable records, missing
/// object files, digest/byte-count mismatches and duplicate record IDs are
/// reported as issues; a project without an `assets/` directory is clean here.
fn revalidate_asset_records(project_dir: &Path, report: &mut Report) {
    let assets_dir = project_dir.join("assets");
    if !assets_dir.is_dir() {
        return;
    }
    let mut files = Vec::new();
    if let Err(err) = collect_record_files(&assets_dir, &mut files) {
        report.push(Some("assets"), err.to_string());
        return;
    }
    files.sort();
    let mut records = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(project_dir)
            .unwrap_or(path.as_path())
            .display()
            .to_string();
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<AssetRecord>(&text) {
                Ok(record) => records.push((rel, record)),
                Err(e) => report.push(Some(rel.as_str()), format!("invalid asset record: {e}")),
            },
            Err(e) => report.push(Some(rel.as_str()), format!("cannot read asset record: {e}")),
        }
    }
    let mut seen = HashSet::new();
    for (rel, record) in &records {
        if !seen.insert(record.id.clone()) {
            report.push(
                Some(rel.as_str()),
                format!("duplicate asset id {:?}", record.id),
            );
        }
    }
    for (rel, record) in &records {
        revalidate_record_bytes(project_dir, rel.as_str(), record, report);
    }
}

/// Revalidate one record's original bytes: the object file must exist under
/// `objects/sha256/` and its digest and byte count must match the record.
fn revalidate_record_bytes(
    project_dir: &Path,
    rel: &str,
    record: &AssetRecord,
    report: &mut Report,
) {
    let object_rel = format!("objects/sha256/{}", record.digest.0);
    if !Digest::is_valid_hex(&record.digest.0) {
        report.push(
            Some(rel),
            format!("invalid SHA-256 object path: {object_rel}"),
        );
        return;
    }
    let object_path = match arcana_project::project_file(project_dir, &object_rel) {
        Ok(path) => path,
        Err(err) => {
            report.push(Some(rel), err.to_string());
            return;
        }
    };
    match std::fs::read(&object_path) {
        Err(_) => report.push(Some(rel), format!("original bytes missing at {object_rel}")),
        Ok(bytes) => {
            let actual = Digest::of(&bytes);
            if actual != record.digest {
                report.push(
                    Some(rel),
                    format!(
                        "digest mismatch: expected {}, got {}",
                        record.digest.0, actual.0
                    ),
                );
            }
            let actual_count = bytes.len() as u64;
            if actual_count != record.byte_count {
                report.push(
                    Some(rel),
                    format!(
                        "byte count mismatch: expected {}, got {}",
                        record.byte_count, actual_count
                    ),
                );
            }
        }
    }
}

/// Recursively collect `*.asset.json` files under `root`.
fn collect_record_files(root: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if root.is_symlink() {
        return Err(std::io::Error::other("symlink in assets"));
    }
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(std::io::Error::other("symlink in assets"));
        } else if kind.is_dir() {
            collect_record_files(&path, out)?;
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(ASSET_RECORD_SUFFIX))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Map a project load error onto the package revalidation error type, so the
/// player reports one error family for "cannot assess this package".
fn map_project_error(project_dir: &Path, err: ProjectError) -> PackageError {
    match err {
        ProjectError::Io(source) => PackageError::Io {
            path: project_dir.display().to_string(),
            source,
        },
        ProjectError::Manifest(message) => PackageError::Invalid {
            file: PROJECT_MANIFEST.into(),
            message,
        },
        ProjectError::Scene(message) => PackageError::Invalid {
            file: PROJECT_MANIFEST.into(),
            message,
        },
        ProjectError::Race(message) => PackageError::Invalid {
            file: RACE_FILE.into(),
            message,
        },
        other => PackageError::Invalid {
            file: PROJECT_MANIFEST.into(),
            message: other.to_string(),
        },
    }
}
