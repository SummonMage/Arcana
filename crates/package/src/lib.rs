//! Release package format, build and verification.
//!
//! A release package is a directory of payload files (scenes, assets, ...)
//! plus a `release.json` manifest describing exactly what shipped: name,
//! release version, the pinned Arcana engine version, the project format
//! version, the entry scene, the guest profile and every included asset
//! record with the SHA-256 digest of its packaged bytes. This is the format
//! independent builds and immutable Cosmos releases share (see PLAN.md,
//! "Release Package": engine and SDK versions, asset hashes, save schema
//! version).
//!
//! # Package layout
//!
//! ```text
//! <package_dir>/
//!   release.toml                  # build input (see [`ReleaseInput`])
//!   release.json                  # [`ReleaseManifest`], written by [`build`]
//!   scenes/main.scene.json        # payload, e.g. the entry scene
//!   objects/sha256/<digest>       # packaged asset bytes
//! ```
//!
//! [`build`] hashes the packaged files with SHA-256 (via
//! [`arcana_storage::Digest`]) and cross-checks each included asset against
//! its [`AssetRecord`] in `objects_root` (recursively scanned for
//! `*.asset.json` files). [`verify`] re-hashes everything a built
//! `release.json` claims and reports mismatches, missing files and manifest
//! problems as issues ([`Report`]).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use arcana_project::{Report, Version};
use arcana_storage::{AssetRecord, Digest};
use serde::{Deserialize, Serialize};

/// File name of the release manifest inside a package directory.
pub const RELEASE_FILE: &str = "release.json";
/// File name of the build input inside a package directory.
pub const RELEASE_INPUT_FILE: &str = "release.toml";
/// File suffix identifying asset record JSON files in an objects root.
pub const ASSET_RECORD_SUFFIX: &str = ".asset.json";

/// Guest execution profile a release is built for.
///
/// Native builds run Bevy directly inside native systems; metered WASM
/// guests use the metered capability surface (PLAN.md, Architecture
/// Decisions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GuestProfile {
    /// Native plugins and trusted native builds.
    #[default]
    Native,
    /// Untrusted WASM guest with metered host access.
    MeteredWasm,
}

/// An asset included in a release package.
///
/// Mirrors the project's [`AssetRecord`] (stable ID, content type, rights)
/// plus the packaged file location. The digest is over the *packaged*
/// bytes; [`build`] guarantees it equals the record digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncludedAsset {
    /// Stable project-unique asset ID, e.g. `vehicles/car`.
    pub id: String,
    /// Package-relative POSIX path of the packaged file, e.g.
    /// `objects/sha256/<digest>`.
    pub path: String,
    /// Content type of the original bytes, e.g. `model/gltf-binary`.
    pub content_type: String,
    /// SHA-256 (lowercase hex) of the packaged bytes.
    pub digest: Digest,
    /// Byte count of the packaged file.
    pub byte_count: u64,
    /// Rights/licensing metadata for distribution, e.g. `CC0-1.0` or
    /// `original`.
    pub rights: String,
}

/// Build input: `<package_dir>/release.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReleaseInput {
    /// Human-readable release name, e.g. the project ID.
    pub name: String,
    /// Release version.
    pub version: Version,
    /// Pinned Arcana engine version this release is built with.
    pub engine: Version,
    /// Project file format version.
    pub format_version: Version,
    /// Package-relative path of the entry scene; must exist in the package.
    pub entry_scene: String,
    /// Guest execution profile; defaults to [`GuestProfile::Native`].
    #[serde(default)]
    pub guest_profile: GuestProfile,
    /// Assets to include, in manifest order. Each `id` must match an asset
    /// record in `objects_root`; each `path` is the package-relative file
    /// whose bytes ship in the package.
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

/// One asset entry of a [`ReleaseInput`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    /// Stable asset ID; must match an [`AssetRecord`] in `objects_root`.
    pub id: String,
    /// Package-relative POSIX path of the packaged file.
    pub path: String,
}

impl ReleaseInput {
    /// Sanity checks shared by [`build`]: non-empty name and entry scene,
    /// safe relative paths, unique asset IDs and paths.
    pub fn validate(&self) -> Result<(), PackageError> {
        if self.name.trim().is_empty() {
            return Err(PackageError::Invalid {
                file: RELEASE_INPUT_FILE.into(),
                message: "name must not be empty".into(),
            });
        }
        validate_rel_path(&self.entry_scene)?;
        let mut ids = HashSet::new();
        let mut paths = HashSet::new();
        for asset in &self.assets {
            if asset.id.trim().is_empty() {
                return Err(PackageError::Invalid {
                    file: RELEASE_INPUT_FILE.into(),
                    message: "asset id must not be empty".into(),
                });
            }
            validate_rel_path(&asset.path)?;
            if !ids.insert(asset.id.as_str()) {
                return Err(PackageError::DuplicateAsset(asset.id.clone()));
            }
            if !paths.insert(asset.path.as_str()) {
                return Err(PackageError::DuplicateAssetPath(asset.path.clone()));
            }
        }
        Ok(())
    }
}

/// The release manifest: `release.json` inside a package directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseManifest {
    /// Human-readable release name.
    pub name: String,
    /// Release version.
    pub version: Version,
    /// Pinned Arcana engine version this release was built with.
    pub engine: Version,
    /// Project file format version.
    pub format_version: Version,
    /// Package-relative path of the entry scene.
    pub entry_scene: String,
    /// Guest execution profile the release targets.
    pub guest_profile: GuestProfile,
    /// Included assets, with digests of the packaged bytes.
    pub assets: Vec<IncludedAsset>,
}

impl ReleaseManifest {
    /// Serialize to pretty JSON with a trailing newline (the content of
    /// `release.json`).
    pub fn to_json(&self) -> Result<String, PackageError> {
        let mut text = serde_json::to_string_pretty(self).map_err(|e| PackageError::Invalid {
            file: RELEASE_FILE.into(),
            message: e.to_string(),
        })?;
        text.push('\n');
        Ok(text)
    }

    /// Parse from `release.json` content.
    ///
    /// # Examples
    ///
    /// ```
    /// use arcana_package::ReleaseManifest;
    /// let json = r#"{
    ///   "name": "driving-demo",
    ///   "version": { "major": 0, "minor": 1, "patch": 0 },
    ///   "engine": { "major": 0, "minor": 1, "patch": 0 },
    ///   "format_version": { "major": 0, "minor": 1, "patch": 0 },
    ///   "entry_scene": "scenes/main.scene.json",
    ///   "guest_profile": "native",
    ///   "assets": []
    /// }"#;
    /// let manifest = ReleaseManifest::from_json(json).unwrap();
    /// assert_eq!(manifest.name, "driving-demo");
    /// ```
    pub fn from_json(text: &str) -> Result<Self, PackageError> {
        serde_json::from_str(text).map_err(|e| PackageError::Invalid {
            file: RELEASE_FILE.into(),
            message: e.to_string(),
        })
    }

    /// Write `release.json` into `package_dir`.
    pub fn write_to(&self, package_dir: &Path) -> Result<(), PackageError> {
        let text = self.to_json()?;
        check_file_path(package_dir, RELEASE_FILE)?;
        let path = package_dir.join(RELEASE_FILE);
        std::fs::write(&path, text).map_err(|e| PackageError::Io {
            path: path.display().to_string(),
            source: e,
        })?;
        Ok(())
    }

    /// Load `release.json` from `package_dir`.
    pub fn load(package_dir: &Path) -> Result<Self, PackageError> {
        check_file_path(package_dir, RELEASE_FILE)?;
        let path = package_dir.join(RELEASE_FILE);
        let text = std::fs::read_to_string(&path).map_err(|e| PackageError::Io {
            path: path.display().to_string(),
            source: e,
        })?;
        Self::from_json(&text)
    }
}

/// Errors from package operations.
#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error("io error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid {file}: {message}")]
    Invalid { file: String, message: String },
    #[error("{context}: {path:?} is missing")]
    MissingFile { context: String, path: String },
    #[error("asset {id:?}: no asset record found in the objects root")]
    RecordNotFound { id: String },
    #[error("duplicate asset record id {id:?} in the objects root")]
    DuplicateRecord { id: String },
    #[error(
        "asset {id:?}: packaged file {path:?} digest mismatch: expected {expected}, got {actual}"
    )]
    DigestMismatch {
        id: String,
        path: String,
        expected: String,
        actual: String,
    },
    #[error("asset {id:?}: packaged file {path:?} byte count mismatch: expected {expected}, got {actual}")]
    ByteCountMismatch {
        id: String,
        path: String,
        expected: u64,
        actual: u64,
    },
    #[error("invalid package-relative path {0:?}: must be relative, non-empty and free of `.`/`..` components")]
    InvalidPath(String),
    #[error("duplicate asset id {0:?} in the release input")]
    DuplicateAsset(String),
    #[error("duplicate asset path {0:?} in the release input")]
    DuplicateAssetPath(String),
}

/// Validate a package-relative path: relative, non-empty, no `.`/`..` or
/// root components.
fn validate_rel_path(path_str: &str) -> Result<(), PackageError> {
    // Path::components normalizes interior "." and repeated separators.
    // Check the wire spelling so aliases cannot bypass path uniqueness.
    if path_str.contains(['\\', ':', '\0'])
        || path_str
            .split('/')
            .any(|part| matches!(part, "" | "." | ".."))
        || path_str.eq_ignore_ascii_case(RELEASE_FILE)
    {
        return Err(PackageError::InvalidPath(path_str.to_string()));
    }
    Ok(())
}

/// Check each component below the package root without following links.
/// Callers handle missing files (including creation of release.json).
fn check_file_path(root: &Path, relative: &str) -> Result<(), PackageError> {
    let mut path = root.to_path_buf();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        match path.symlink_metadata() {
            Ok(meta) if parts.peek().is_some() && meta.is_dir() => {}
            Ok(meta) if parts.peek().is_none() && meta.is_file() => {}
            Ok(_) => return Err(PackageError::InvalidPath(relative.into())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(source) => {
                return Err(PackageError::Io {
                    path: path.display().to_string(),
                    source,
                });
            }
        }
    }
    Ok(())
}

/// Hash a file's bytes with SHA-256 via [`Digest`].
fn hash_file(path: &Path) -> Result<(Digest, u64), PackageError> {
    let bytes = std::fs::read(path).map_err(|e| PackageError::Io {
        path: path.display().to_string(),
        source: e,
    })?;
    Ok((Digest::of(&bytes), bytes.len() as u64))
}

/// Recursively scan `root` for `*.asset.json` files and index the parsed
/// [`AssetRecord`]s by asset ID. A missing root yields an empty index; a
/// duplicate ID is an error. Files are processed in path order so the
/// result is deterministic.
fn scan_asset_records(root: &Path) -> Result<BTreeMap<String, AssetRecord>, PackageError> {
    let mut records = BTreeMap::new();
    if !root.is_dir() {
        return Ok(records);
    }
    let mut files = Vec::new();
    collect_record_files(root, &mut files)?;
    files.sort();
    for path in files {
        let text = std::fs::read_to_string(&path).map_err(|e| PackageError::Io {
            path: path.display().to_string(),
            source: e,
        })?;
        let record: AssetRecord =
            serde_json::from_str(&text).map_err(|e| PackageError::Invalid {
                file: path.display().to_string(),
                message: e.to_string(),
            })?;
        let id = record.id.clone();
        if records.insert(id.clone(), record).is_some() {
            return Err(PackageError::DuplicateRecord { id });
        }
    }
    Ok(records)
}

/// Recursively collect `*.asset.json` file paths under `root`.
fn collect_record_files(
    root: &Path,
    out: &mut Vec<std::path::PathBuf>,
) -> Result<(), PackageError> {
    let entries = std::fs::read_dir(root).map_err(|e| PackageError::Io {
        path: root.display().to_string(),
        source: e,
    })?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| PackageError::Io {
            path: root.display().to_string(),
            source: e,
        })?;
        paths.push(entry.path());
    }
    paths.sort();
    for path in paths {
        let kind = path.symlink_metadata().map_err(|source| PackageError::Io {
            path: path.display().to_string(),
            source,
        })?;
        if kind.is_dir() {
            collect_record_files(&path, out)?;
        } else if kind.is_file()
            && path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(ASSET_RECORD_SUFFIX))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Build a release package in `package_dir`.
///
/// Reads `<package_dir>/release.toml` ([`ReleaseInput`]), hashes every
/// included file with SHA-256, cross-checks each asset against its record in
/// `objects_root` (recursively scanned for `*.asset.json`), checks the entry
/// scene exists, then writes `<package_dir>/release.json` and returns the
/// manifest.
///
/// Fails on a missing/invalid input, a missing packaged file, a record that
/// is absent from `objects_root` or disagrees with the packaged bytes, and
/// unsafe or duplicate paths.
pub fn build(package_dir: &Path, objects_root: &Path) -> Result<ReleaseManifest, PackageError> {
    check_file_path(package_dir, RELEASE_INPUT_FILE)?;
    let input_path = package_dir.join(RELEASE_INPUT_FILE);
    let text = std::fs::read_to_string(&input_path).map_err(|e| PackageError::Io {
        path: input_path.display().to_string(),
        source: e,
    })?;
    let input: ReleaseInput = toml::from_str(&text).map_err(|e| PackageError::Invalid {
        file: RELEASE_INPUT_FILE.into(),
        message: e.to_string(),
    })?;
    input.validate()?;

    let records = scan_asset_records(objects_root)?;

    let mut assets = Vec::with_capacity(input.assets.len());
    for asset in &input.assets {
        let record = records
            .get(&asset.id)
            .ok_or_else(|| PackageError::RecordNotFound {
                id: asset.id.clone(),
            })?;
        if record.content_type.trim().is_empty() || record.rights.trim().is_empty() {
            return Err(PackageError::Invalid {
                file: asset.id.clone(),
                message: "content type and rights must not be empty".into(),
            });
        }
        check_file_path(package_dir, &asset.path)?;
        let file = package_dir.join(&asset.path);
        if !file.is_file() {
            return Err(PackageError::MissingFile {
                context: format!("asset {}", asset.id),
                path: asset.path.clone(),
            });
        }
        let (digest, byte_count) = hash_file(&file)?;
        if digest != record.digest {
            return Err(PackageError::DigestMismatch {
                id: asset.id.clone(),
                path: asset.path.clone(),
                expected: record.digest.0.clone(),
                actual: digest.0,
            });
        }
        if byte_count != record.byte_count {
            return Err(PackageError::ByteCountMismatch {
                id: asset.id.clone(),
                path: asset.path.clone(),
                expected: record.byte_count,
                actual: byte_count,
            });
        }
        assets.push(IncludedAsset {
            id: asset.id.clone(),
            path: asset.path.clone(),
            content_type: record.content_type.clone(),
            digest,
            byte_count,
            rights: record.rights.clone(),
        });
    }

    check_file_path(package_dir, &input.entry_scene)?;
    let scene = package_dir.join(&input.entry_scene);
    if !scene.is_file() {
        return Err(PackageError::MissingFile {
            context: "entry scene".into(),
            path: input.entry_scene.clone(),
        });
    }

    let manifest = ReleaseManifest {
        name: input.name.clone(),
        version: input.version.clone(),
        engine: input.engine.clone(),
        format_version: input.format_version.clone(),
        entry_scene: input.entry_scene.clone(),
        guest_profile: input.guest_profile,
        assets,
    };
    manifest.write_to(package_dir)?;
    Ok(manifest)
}

/// Verify a built package: re-hash every included file and check the entry
/// scene, reporting mismatches, missing files and manifest problems as
/// issues ([`Report`]). A valid report means the package on disk still
/// matches its `release.json`.
///
/// Files in the package that the manifest does not mention (such as
/// `release.toml` itself) are not flagged.
pub fn verify(package_dir: &Path) -> Report {
    let mut report = Report::default();
    match ReleaseManifest::load(package_dir) {
        Ok(manifest) => return verify_manifest(package_dir, &manifest),
        Err(err) => report.push(Some(RELEASE_FILE), err.to_string()),
    }
    report
}

/// Verify the exact manifest a caller loaded, without reopening release.json.
pub fn verify_manifest(package_dir: &Path, manifest: &ReleaseManifest) -> Report {
    let mut report = Report::default();
    if manifest.name.trim().is_empty() {
        report.push(Some("name"), "name must not be empty");
    }
    if let Err(err) = validate_rel_path(&manifest.entry_scene)
        .and_then(|()| check_file_path(package_dir, &manifest.entry_scene))
    {
        report.push(Some("entry_scene"), err.to_string());
    } else if !package_dir.join(&manifest.entry_scene).is_file() {
        report.push(
            Some("entry_scene"),
            format!("missing file: {}", manifest.entry_scene),
        );
    }
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for (index, asset) in manifest.assets.iter().enumerate() {
        let location = format!("assets[{index}]");
        if asset.id.trim().is_empty() || !ids.insert(&asset.id) {
            report.push(Some(&location), "empty or duplicate asset id");
        }
        if asset.content_type.trim().is_empty() || asset.rights.trim().is_empty() {
            report.push(Some(&location), "empty content type or rights");
        }
        if !paths.insert(&asset.path) {
            report.push(Some(&location), "duplicate asset path");
            continue;
        }
        if let Err(err) =
            validate_rel_path(&asset.path).and_then(|()| check_file_path(package_dir, &asset.path))
        {
            report.push(Some(&location), err.to_string());
            continue;
        }
        let file = package_dir.join(&asset.path);
        match hash_file(&file) {
            Err(_) => report.push(Some(&location), format!("missing file: {}", asset.path)),
            Ok((digest, byte_count)) => {
                if digest != asset.digest {
                    report.push(
                        Some(&format!("{location}.digest")),
                        format!("digest mismatch: expected {}, got {}", asset.digest, digest),
                    );
                }
                if byte_count != asset.byte_count {
                    report.push(
                        Some(&format!("{location}.byte_count")),
                        format!(
                            "byte count mismatch: expected {}, got {}",
                            asset.byte_count, byte_count
                        ),
                    );
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_profile_serde_names() {
        assert_eq!(
            serde_json::to_string(&GuestProfile::Native).unwrap(),
            "\"native\""
        );
        assert_eq!(
            serde_json::to_string(&GuestProfile::MeteredWasm).unwrap(),
            "\"metered-wasm\""
        );
        assert_eq!(GuestProfile::default(), GuestProfile::Native);
    }

    #[test]
    fn invalid_paths_rejected() {
        assert!(validate_rel_path("scenes/main.scene.json").is_ok());
        assert!(validate_rel_path("/etc/passwd").is_err());
        assert!(validate_rel_path("../escape").is_err());
        assert!(validate_rel_path("a/../../b").is_err());
        assert!(validate_rel_path("./x").is_err());
        assert!(validate_rel_path("").is_err());
    }

    #[test]
    fn input_validate_catches_duplicates() {
        let mut input = ReleaseInput {
            name: "demo".into(),
            version: Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
            engine: Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
            format_version: Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
            entry_scene: "scenes/main.scene.json".into(),
            guest_profile: GuestProfile::Native,
            assets: vec![
                ReleaseAsset {
                    id: "a".into(),
                    path: "objects/x".into(),
                },
                ReleaseAsset {
                    id: "a".into(),
                    path: "objects/y".into(),
                },
            ],
        };
        assert!(matches!(
            input.validate(),
            Err(PackageError::DuplicateAsset(_))
        ));
        input.assets = vec![
            ReleaseAsset {
                id: "a".into(),
                path: "objects/x".into(),
            },
            ReleaseAsset {
                id: "b".into(),
                path: "objects/x".into(),
            },
        ];
        assert!(matches!(
            input.validate(),
            Err(PackageError::DuplicateAssetPath(_))
        ));
    }
}
