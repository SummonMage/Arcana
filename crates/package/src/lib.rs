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

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use arcana_project::{
    Manifest, Race, Report, Scene, Version, MAIN_SCENE, PROJECT_MANIFEST, RACE_FILE,
};
use arcana_storage::{AssetRecord, Digest};
use serde::{Deserialize, Serialize};

/// File name of the release manifest inside a package directory.
pub const RELEASE_FILE: &str = "release.json";
/// File name of the build input inside a package directory.
pub const RELEASE_INPUT_FILE: &str = "release.toml";
/// File suffix identifying asset record JSON files in an objects root.
pub const ASSET_RECORD_SUFFIX: &str = ".asset.json";
/// Notice file allowed alongside release metadata (not consumed by the player).
pub const THIRD_PARTY_NOTICES_FILE: &str = "THIRD-PARTY-NOTICES";
/// Asset content types that explicitly describe a native executable artifact.
pub const NATIVE_ONLY_CONTENT_TYPES: &[&str] =
    &["application/x-native-plugin", "application/x-sharedlib"];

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
    /// Integrity index for playable project data. Native releases index
    /// referenced terrain; metered releases index all their project files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_files: Vec<ProjectFile>,
    /// Included assets, with digests of the packaged bytes.
    pub assets: Vec<IncludedAsset>,
}

/// A package-relative project file and the integrity of its packaged bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFile {
    /// Path relative to the package root.
    pub path: String,
    /// SHA-256 digest of the packaged bytes.
    pub digest: Digest,
    /// Byte length of the packaged file.
    pub byte_count: u64,
}

impl ProjectFile {
    /// Index a regular file beneath a package root without following symlinks.
    pub fn read(root: &Path, path: &str) -> Result<Self, PackageError> {
        validate_rel_path(path)?;
        check_file_path(root, path)?;
        let (digest, byte_count) = hash_file(&root.join(path))?;
        Ok(Self {
            path: path.into(),
            digest,
            byte_count,
        })
    }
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
        project_files: index_project_files(package_dir, &input.entry_scene, input.guest_profile)?,
        assets,
    };
    if manifest.guest_profile == GuestProfile::MeteredWasm {
        let report = verify_cosmos_manifest(package_dir, &manifest);
        if !report.is_valid() {
            return Err(PackageError::Invalid {
                file: RELEASE_FILE.into(),
                message: report
                    .issues
                    .iter()
                    .map(|issue| match &issue.path {
                        Some(path) => format!("{path}: {}", issue.message),
                        None => issue.message.clone(),
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            });
        }
    }
    manifest.write_to(package_dir)?;
    Ok(manifest)
}

/// Find a scene's baked terrain and validate both project-relative paths.
pub fn scene_terrain_path(root: &Path, entry_scene: &str) -> Result<Option<String>, PackageError> {
    validate_rel_path(entry_scene)?;
    check_file_path(root, entry_scene)?;
    let path = root.join(entry_scene);
    let text = std::fs::read_to_string(&path).map_err(|source| PackageError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let terrain = Scene::from_json(&text)
        .and_then(|scene| scene.terrain())
        .map_err(|error| PackageError::Invalid {
            file: path.display().to_string(),
            message: error.to_string(),
        })?;
    if let Some(terrain) = terrain {
        validate_rel_path(&terrain.path)?;
        check_file_path(root, &terrain.path)?;
        Ok(Some(terrain.path))
    } else {
        Ok(None)
    }
}

fn index_project_files(
    package_dir: &Path,
    entry_scene: &str,
    profile: GuestProfile,
) -> Result<Vec<ProjectFile>, PackageError> {
    let terrain = scene_terrain_path(package_dir, entry_scene)?;
    let mut paths = Vec::new();
    if profile == GuestProfile::MeteredWasm {
        paths.extend([PROJECT_MANIFEST, entry_scene]);
        check_file_path(package_dir, RACE_FILE)?;
        if package_dir.join(RACE_FILE).is_file() {
            paths.push(RACE_FILE);
        }
    }
    paths.extend(terrain.as_deref());
    paths
        .into_iter()
        .map(|path| ProjectFile::read(package_dir, path))
        .collect()
}

/// Verify a built package: re-hash every included file and check the entry
/// scene, reporting mismatches, missing files and manifest problems as
/// issues ([`Report`]). A valid report means the package on disk still
/// matches its `release.json`.
///
/// Native verification ignores unlisted files. Metered packages must also
/// pass the closed-set, data-only Cosmos verification.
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
    match manifest.guest_profile {
        GuestProfile::Native => {
            let mut report = verify_assets(package_dir, manifest);
            verify_native_project_files(package_dir, manifest, &mut report);
            report
        }
        GuestProfile::MeteredWasm => verify_cosmos_manifest(package_dir, manifest),
    }
}

fn verify_native_project_files(root: &Path, manifest: &ReleaseManifest, report: &mut Report) {
    match scene_terrain_path(root, &manifest.entry_scene) {
        Ok(Some(path)) if !manifest.project_files.iter().any(|file| file.path == path) => {
            report.push(
                Some(&path),
                "required terrain missing from project file index",
            );
        }
        Err(err) => report.push(Some(&manifest.entry_scene), err.to_string()),
        _ => {}
    }

    let mut paths = HashSet::new();
    for file in &manifest.project_files {
        let path = file.path.as_str();
        if !paths.insert(path) {
            report.push(Some(path), "duplicate project file path");
            continue;
        }
        match ProjectFile::read(root, path) {
            Ok(actual) if actual == *file => {}
            Ok(_) => report.push(Some(path), "project file digest or byte count mismatch"),
            Err(err) => report.push(Some(path), err.to_string()),
        }
    }
}

fn verify_assets(package_dir: &Path, manifest: &ReleaseManifest) -> Report {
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

/// Verify a data-only Cosmos package before it is admitted or played. Release
/// metadata itself is not an authenticity proof: this verifies the indexed
/// contents against the supplied manifest, not who produced the manifest.
pub fn verify_cosmos_manifest(package_dir: &Path, manifest: &ReleaseManifest) -> Report {
    if manifest.guest_profile != GuestProfile::MeteredWasm {
        let mut report = Report::default();
        report.push(
            Some("guest_profile"),
            "Cosmos requires the metered WASM guest profile",
        );
        return report;
    }

    let mut report = verify_assets(package_dir, manifest);
    // The build input and notice are metadata, never loaded into the game.
    let mut allowed = BTreeSet::from([RELEASE_FILE, RELEASE_INPUT_FILE, THIRD_PARTY_NOTICES_FILE]);
    for asset in &manifest.assets {
        let media_type = asset
            .content_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        let native_extension = asset.path.rsplit_once('.').is_some_and(|(_, suffix)| {
            matches!(
                suffix.to_ascii_lowercase().as_str(),
                "dll" | "dylib" | "so" | "exe"
            )
        });
        if native_extension
            || NATIVE_ONLY_CONTENT_TYPES
                .iter()
                .any(|ty| ty.eq_ignore_ascii_case(media_type))
        {
            report.push(Some(&asset.path), "Cosmos does not accept native assets");
        }
        if asset.path != format!("objects/sha256/{}", asset.digest.0) {
            report.push(
                Some(&asset.path),
                "Cosmos asset path must be content-addressed",
            );
        } else {
            allowed.insert(asset.path.as_str());
        }
    }

    let mut verified = BTreeMap::new();
    let mut terrain_entries = BTreeSet::new();
    for file in &manifest.project_files {
        let path = file.path.as_str();
        let is_terrain = path.starts_with("assets/terrain/") && path.ends_with(".arcterrain");
        if !is_terrain
            && !matches!(path, PROJECT_MANIFEST | RACE_FILE)
            && path != manifest.entry_scene
        {
            report.push(Some(path), "unexpected project file in Cosmos index");
            continue;
        }
        if !allowed.insert(path) {
            report.push(Some(path), "duplicate Cosmos file path");
            continue;
        }
        if let Err(err) = validate_rel_path(path).and_then(|()| check_file_path(package_dir, path))
        {
            report.push(Some(path), err.to_string());
            continue;
        }
        match std::fs::read(package_dir.join(path)) {
            Ok(bytes)
                if Digest::of(&bytes) == file.digest && bytes.len() as u64 == file.byte_count =>
            {
                if is_terrain && path != manifest.entry_scene {
                    terrain_entries.insert(path);
                } else {
                    verified.insert(path, bytes);
                }
            }
            Ok(_) => report.push(Some(path), "project file digest or byte count mismatch"),
            Err(err) => report.push(Some(path), err.to_string()),
        }
    }
    for path in [PROJECT_MANIFEST, manifest.entry_scene.as_str()] {
        if !manifest.project_files.iter().any(|file| file.path == path) {
            report.push(
                Some(path),
                "required project file missing from Cosmos index",
            );
        }
    }
    if matches!(manifest.entry_scene.as_str(), PROJECT_MANIFEST | RACE_FILE) {
        report.push(
            Some("entry_scene"),
            "entry scene overlaps other project data",
        );
    }
    verify_cosmos_layout(package_dir, &allowed, &mut report);
    if !report.is_valid() {
        return report;
    }

    let manifest_bytes = &verified[PROJECT_MANIFEST];
    let project = std::str::from_utf8(manifest_bytes)
        .map_err(|err| err.to_string())
        .and_then(|text| Manifest::from_toml(text).map_err(|err| err.to_string()));
    match project {
        Ok(project) => {
            let entry_scene = if project.entry_scene.trim().is_empty() {
                MAIN_SCENE
            } else {
                &project.entry_scene
            };
            if entry_scene != manifest.entry_scene {
                report.push(Some(PROJECT_MANIFEST), "entry scene differs from release");
            }
            if project.engine != manifest.engine || project.format != manifest.format_version {
                report.push(
                    Some(PROJECT_MANIFEST),
                    "engine or format version differs from release",
                );
            }
        }
        Err(err) => report.push(Some(PROJECT_MANIFEST), err),
    }
    let scene_path = manifest.entry_scene.as_str();
    let scene = std::str::from_utf8(&verified[scene_path])
        .map_err(|err| err.to_string())
        .and_then(|text| Scene::from_json(text).map_err(|err| err.to_string()));
    match scene {
        Ok(scene) => {
            for issue in arcana_project::validate_scene(&scene).issues {
                report.push(Some(scene_path), issue.message);
            }
            match scene.terrain() {
                Ok(terrain) => {
                    let terrain = terrain.as_ref().map(|reference| reference.path.as_str());
                    if let Some(path) = terrain {
                        if !terrain_entries.contains(path) {
                            report.push(Some(path), "required terrain missing from Cosmos index");
                        }
                    }
                    for path in terrain_entries {
                        if Some(path) != terrain {
                            report.push(Some(path), "unreferenced terrain in Cosmos index");
                        }
                    }
                }
                Err(err) => report.push(Some(scene_path), err.to_string()),
            }
            if let Some(bytes) = verified.get(RACE_FILE) {
                let race = std::str::from_utf8(bytes)
                    .map_err(|err| err.to_string())
                    .and_then(|text| Race::from_json(text).map_err(|err| err.to_string()));
                match race {
                    Ok(race) => {
                        for issue in arcana_project::validate_race(&race, &scene).issues {
                            report.push(Some(RACE_FILE), issue.message);
                        }
                    }
                    Err(err) => report.push(Some(RACE_FILE), err),
                }
            }
        }
        Err(err) => report.push(Some(scene_path), err),
    }
    report
}

fn verify_cosmos_layout(package_dir: &Path, allowed: &BTreeSet<&str>, report: &mut Report) {
    let mut directories = BTreeSet::new();
    for path in allowed {
        let mut path = *path;
        while let Some((parent, _)) = path.rsplit_once('/') {
            directories.insert(parent);
            path = parent;
        }
    }
    let mut pending = vec![(package_dir.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        let result = std::fs::read_dir(&dir).and_then(|entries| {
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name();
                let path = format!("{prefix}{}", name.to_string_lossy());
                let ty = entry.file_type()?;
                if ty.is_dir() && directories.contains(path.as_str()) {
                    pending.push((entry.path(), format!("{path}/")));
                } else if !ty.is_file()
                    || name.to_str().is_none()
                    || !allowed.contains(path.as_str())
                {
                    report.push(
                        Some(&path),
                        "unexpected file or directory in Cosmos package",
                    );
                }
            }
            Ok(())
        });
        if let Err(err) = result {
            report.push(Some(&prefix), err.to_string());
        }
    }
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
