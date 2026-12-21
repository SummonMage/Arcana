//! Export pipelines for independent and Cosmos targets.
//!
//! [`export_independent`] assembles a self-contained release package (see
//! [`arcana_package`]) from a project directory. [`export_cosmos_stub`]
//! writes the Cosmos-side layout the plan describes — asset record JSON,
//! content-addressed object bytes and a placeholder Cosmos manifest — which
//! a future live sync (the [`CosmosBridge`] trait) will maintain against
//! hosted Cosmos services.
//!
//! # Project layout expected on disk
//!
//! ```text
//! <project_dir>/
//!   arcana.toml                     # [`Manifest`] (arcana-project)
//!   <entry_scene>                   # e.g. scenes/main.scene.json
//!   assets/**.asset.json            # [`AssetRecord`] files (any depth)
//!   objects/sha256/<digest>         # original bytes, content-addressed
//! ```
//!
//! # Exported layouts
//!
//! ```text
//! <out_dir>/                        # independent release package
//!   release.toml                    # build input for arcana_package::build
//!   release.json                    # [`arcana_package::ReleaseManifest`]
//!   scenes/main.scene.json          # copied entry scene
//!   objects/sha256/<digest>         # copied asset bytes
//! ```
//!
//! ```text
//! <out_dir>/                        # Cosmos-side layout
//!   cosmos.json                     # [`CosmosManifest`] placeholder
//!   assets/<id>.asset.json          # one [`AssetRecord`] JSON per asset
//!   objects/sha256/<digest>         # distributable object bytes
//! ```

use std::path::{Path, PathBuf};

use arcana_package::{build, GuestProfile, ReleaseAsset, ReleaseInput, ReleaseManifest};
use arcana_project::{Manifest, Version};
use arcana_storage::{AssetRecord, Digest};
use serde::{Deserialize, Serialize};

/// File name of the project manifest inside a project directory.
pub const PROJECT_MANIFEST_FILE: &str = "arcana.toml";
/// File name of the Cosmos-side placeholder manifest.
pub const COSMOS_MANIFEST_FILE: &str = "cosmos.json";
/// Discriminator value of [`CosmosManifest::kind`].
pub const COSMOS_MANIFEST_KIND: &str = "arcana.cosmos.manifest";

/// Release version used by exports until projects carry their own release
/// version (the project [`Manifest`] pins format and engine only).
pub fn default_release_version() -> Version {
    Version {
        major: 0,
        minor: 1,
        patch: 0,
    }
}

/// Errors from export pipelines.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("io error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("missing project manifest {0}")]
    MissingManifest(String),
    #[error("invalid project manifest: {0}")]
    InvalidManifest(String),
    #[error("invalid project id {0:?}")]
    InvalidProject(String),
    #[error("missing entry scene {0}")]
    MissingEntryScene(String),
    #[error("asset {id:?}: original bytes missing at objects/sha256/{digest}")]
    MissingObject { id: String, digest: String },
    #[error("invalid asset record {0}: {1}")]
    InvalidRecord(String, String),
    #[error("duplicate asset id {0:?}")]
    DuplicateAsset(String),
    #[error("invalid release input: {0}")]
    InvalidReleaseInput(String),
    #[error("package error: {0}")]
    Package(#[from] arcana_package::PackageError),
}

/// Export `project_dir` as a self-contained independent release package in
/// `out_dir`, returning the built [`ReleaseManifest`].
///
/// Steps: read `arcana.toml`; copy the entry scene; copy each asset's
/// original bytes (from `objects/sha256/<digest>`) into the package under
/// the same content-addressed path; write `release.toml`; then build the
/// release (SHA-256 hashing, record cross-checks, `release.json`) via
/// [`arcana_package::build`].
///
/// The release version defaults to [`default_release_version`]; the guest
/// profile is [`GuestProfile::Native`] (independent target).
pub fn export_independent(
    project_dir: &Path,
    out_dir: &Path,
) -> Result<ReleaseManifest, ExportError> {
    let project = read_project_manifest(project_dir)?;
    let records = scan_asset_records(project_dir)?;
    make_dir_all(out_dir)?;

    // Entry scene.
    let scene_src = project_dir.join(&project.entry_scene);
    if !scene_src.is_file() {
        return Err(ExportError::MissingEntryScene(project.entry_scene.clone()));
    }
    copy_file(&scene_src, &out_dir.join(&project.entry_scene))?;

    // Assets: copy original bytes into the package, content-addressed.
    let mut assets = Vec::with_capacity(records.len());
    for record in &records {
        let rel = object_rel_path(&record.digest);
        copy_file(
            &original_object_path(project_dir, record)?,
            &out_dir.join(&rel),
        )?;
        assets.push(ReleaseAsset {
            id: record.id.clone(),
            path: rel,
        });
    }

    // Build input, then build (hashing + cross-checks + release.json).
    let input = ReleaseInput {
        name: project.project.0.clone(),
        version: default_release_version(),
        engine: project.engine.clone(),
        format_version: project.format.clone(),
        entry_scene: project.entry_scene.clone(),
        guest_profile: GuestProfile::Native,
        assets,
    };
    let toml_text = toml::to_string_pretty(&input)
        .map_err(|e| ExportError::InvalidReleaseInput(e.to_string()))?;
    write_file(&out_dir.join(arcana_package::RELEASE_INPUT_FILE), toml_text)?;

    build(out_dir, &project_dir.join("assets")).map_err(ExportError::Package)
}

/// Result of [`export_cosmos_stub`].
#[derive(Debug, Clone, PartialEq)]
pub struct CosmosStubExport {
    /// Path of the written placeholder manifest.
    pub manifest_path: PathBuf,
    /// The placeholder manifest content.
    pub manifest: CosmosManifest,
    /// Asset records published to Cosmos (also written under `assets/`).
    pub assets: Vec<AssetRecord>,
}

/// Placeholder Cosmos manifest (`cosmos.json`).
///
/// `placeholder` is `true` until a live [`CosmosBridge`] sync fills in
/// remote state (immutable version, quotas, rollback per PLAN.md).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CosmosManifest {
    /// Discriminator, always [`COSMOS_MANIFEST_KIND`] for this stub.
    pub kind: String,
    /// Project ID the manifest was exported for.
    pub project: String,
    /// Pinned Arcana engine version.
    pub engine: Version,
    /// Project file format version.
    pub format: Version,
    /// Guest profile Cosmos runs: metered WASM (untrusted guests use
    /// metered capabilities, PLAN.md).
    pub guest_profile: GuestProfile,
    /// Stable IDs of published assets; full records live next to the
    /// manifest as `assets/<id>.asset.json`.
    pub assets: Vec<String>,
    /// SHA-256 digests of the published objects.
    pub objects: Vec<Digest>,
    /// `true` until a live [`CosmosBridge`] sync fills this in.
    pub placeholder: bool,
}

/// Export `project_dir` in the Cosmos-side layout into `out_dir`.
///
/// Writes `cosmos.json` (a [`CosmosManifest`] placeholder), one
/// `assets/<id>.asset.json` [`AssetRecord`] per asset and the
/// content-addressed object bytes under `objects/sha256/<digest>`. This is
/// the layout a live [`CosmosBridge`] will maintain; the stub writes it
/// locally and marks the manifest as a placeholder. Only distributable
/// runtime assets are published (PLAN.md, Cosmos Bridge).
pub fn export_cosmos_stub(
    project_dir: &Path,
    out_dir: &Path,
) -> Result<CosmosStubExport, ExportError> {
    let project = read_project_manifest(project_dir)?;
    let records = scan_asset_records(project_dir)?;
    make_dir_all(out_dir)?;

    let mut asset_ids = Vec::with_capacity(records.len());
    let mut object_digests = Vec::with_capacity(records.len());
    for record in &records {
        // Asset IDs become paths; keep them safe relative slugs.
        let id_path = Path::new(&record.id);
        let id_is_safe = !record.id.is_empty()
            && !id_path.is_absolute()
            && id_path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !id_is_safe {
            return Err(ExportError::InvalidRecord(
                record.id.clone(),
                "id is not a safe relative path".into(),
            ));
        }

        let rel = object_rel_path(&record.digest);
        copy_file(
            &original_object_path(project_dir, record)?,
            &out_dir.join(&rel),
        )?;
        object_digests.push(record.digest.clone());
        asset_ids.push(record.id.clone());

        let json = serde_json::to_string_pretty(record)
            .map_err(|e| ExportError::InvalidRecord(record.id.clone(), e.to_string()))?;
        let record_path = out_dir
            .join("assets")
            .join(format!("{}.asset.json", record.id));
        write_file(&record_path, format!("{json}\n"))?;
    }

    let manifest = CosmosManifest {
        kind: COSMOS_MANIFEST_KIND.into(),
        project: project.project.0.clone(),
        engine: project.engine.clone(),
        format: project.format.clone(),
        guest_profile: GuestProfile::MeteredWasm,
        assets: asset_ids,
        objects: object_digests,
        placeholder: true,
    };
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| ExportError::InvalidReleaseInput(e.to_string()))?;
    let manifest_path = out_dir.join(COSMOS_MANIFEST_FILE);
    write_file(&manifest_path, format!("{json}\n"))?;

    Ok(CosmosStubExport {
        manifest_path,
        manifest,
        assets: records,
    })
}

/// Live sync bridge to hosted Cosmos services.
///
/// [`export_cosmos_stub`] writes the Cosmos-side layout to a local
/// directory and marks the manifest as a placeholder. A future
/// implementation of this trait will publish and fetch that same layout
/// against Cosmos — immutable versions, quotas and rollback per PLAN.md —
/// without changing the on-disk format. No implementation exists yet.
pub trait CosmosBridge {
    /// Publish an asset record together with its original bytes.
    /// Idempotent for identical content (objects are content-addressed).
    fn publish_asset(&mut self, record: &AssetRecord, bytes: &[u8]) -> Result<(), ExportError>;

    /// Fetch an object's original bytes by digest.
    fn fetch_object(&self, digest: &Digest) -> Result<Vec<u8>, ExportError>;

    /// Whether Cosmos already holds an object with this digest.
    fn contains(&self, digest: &Digest) -> bool;

    /// Publish (or refresh) the project's Cosmos manifest.
    fn publish_manifest(&mut self, manifest: &CosmosManifest) -> Result<(), ExportError>;
}

/// Read `<project_dir>/arcana.toml` as a [`Manifest`].
fn read_project_manifest(project_dir: &Path) -> Result<Manifest, ExportError> {
    let path = project_dir.join(PROJECT_MANIFEST_FILE);
    if !path.is_file() {
        return Err(ExportError::MissingManifest(path.display().to_string()));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| ExportError::Io {
        path: path.display().to_string(),
        source: e,
    })?;
    let manifest =
        Manifest::from_toml(&text).map_err(|e| ExportError::InvalidManifest(e.to_string()))?;
    manifest
        .project
        .validate()
        .map_err(|_| ExportError::InvalidProject(manifest.project.0.clone()))?;
    Ok(manifest)
}

/// Path of an asset's original bytes inside the project.
fn original_object_path(project_dir: &Path, record: &AssetRecord) -> Result<PathBuf, ExportError> {
    let path = project_dir
        .join("objects")
        .join("sha256")
        .join(&record.digest.0);
    if !path.is_file() {
        return Err(ExportError::MissingObject {
            id: record.id.clone(),
            digest: record.digest.0.clone(),
        });
    }
    Ok(path)
}

/// Package-relative path of a content-addressed object.
fn object_rel_path(digest: &Digest) -> String {
    format!("objects/sha256/{}", digest.0)
}

/// Recursively scan `<project_dir>/assets` for `*.asset.json` records,
/// returned sorted by asset ID for deterministic output.
fn scan_asset_records(project_dir: &Path) -> Result<Vec<AssetRecord>, ExportError> {
    let root = project_dir.join("assets");
    let mut records = Vec::new();
    if root.is_dir() {
        let mut files = Vec::new();
        collect_record_files(&root, &mut files)?;
        files.sort();
        for path in files {
            let text = std::fs::read_to_string(&path).map_err(|e| ExportError::Io {
                path: path.display().to_string(),
                source: e,
            })?;
            let record: AssetRecord = serde_json::from_str(&text).map_err(|e| {
                ExportError::InvalidRecord(path.display().to_string(), e.to_string())
            })?;
            records.push(record);
        }
    }
    records.sort_by(|a, b| a.id.cmp(&b.id));
    // Duplicate IDs would collide in the Cosmos layout; reject them.
    for pair in records.windows(2) {
        if pair[0].id == pair[1].id {
            return Err(ExportError::DuplicateAsset(pair[0].id.clone()));
        }
    }
    Ok(records)
}

/// Recursively collect `*.asset.json` file paths under `root`.
fn collect_record_files(root: &Path, out: &mut Vec<PathBuf>) -> Result<(), ExportError> {
    let entries = std::fs::read_dir(root).map_err(|e| ExportError::Io {
        path: root.display().to_string(),
        source: e,
    })?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| ExportError::Io {
            path: root.display().to_string(),
            source: e,
        })?;
        paths.push(entry.path());
    }
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_record_files(&path, out)?;
        } else if path
            .file_name()
            .map(|name| {
                name.to_string_lossy()
                    .ends_with(arcana_package::ASSET_RECORD_SUFFIX)
            })
            .unwrap_or(false)
        {
            out.push(path);
        }
    }
    Ok(())
}

fn make_dir_all(path: &Path) -> Result<(), ExportError> {
    std::fs::create_dir_all(path).map_err(|e| ExportError::Io {
        path: path.display().to_string(),
        source: e,
    })
}

fn write_file(path: &Path, text: String) -> Result<(), ExportError> {
    if let Some(parent) = path.parent() {
        make_dir_all(parent)?;
    }
    std::fs::write(path, text).map_err(|e| ExportError::Io {
        path: path.display().to_string(),
        source: e,
    })
}

fn copy_file(src: &Path, dst: &Path) -> Result<(), ExportError> {
    if let Some(parent) = dst.parent() {
        make_dir_all(parent)?;
    }
    std::fs::copy(src, dst).map_err(|e| ExportError::Io {
        path: dst.display().to_string(),
        source: e,
    })?;
    Ok(())
}
