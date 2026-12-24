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
//!   arcana.toml, race.json          # player input (race optional)
//!   release.toml                    # build input for arcana_package::build
//!   release.json                    # [`arcana_package::ReleaseManifest`]
//!   scenes/main.scene.json          # copied entry scene
//!   objects/sha256/<digest>         # copied asset bytes
//! ```
//!
//! ```text
//! <out_dir>/                        # Cosmos-side layout
//!   arcana.toml, race.json          # player input (race optional)
//!   <entry_scene>                   # copied entry scene
//!   cosmos.json                     # [`CosmosManifest`] placeholder
//!   assets/<id>.asset.json          # one [`AssetRecord`] JSON per asset
//!   objects/sha256/<digest>         # distributable object bytes
//! ```
//!
//! # Native-only content
//!
//! Cosmos runs metered WASM guests only, so native-only content — a native
//! plugin asset (`.so`-style, content type [`NATIVE_ONLY_CONTENT_TYPES`]) or
//! an asset flagged `"native_only": true` in its import metadata — plus a
//! non-empty `plugins/native/` source directory blocks Cosmos export with
//! [`ExportError::NativeOnlyContent`] naming every offending item. The same
//! project still exports independently via [`export_independent`] (native
//! guest profile). Build scripts and unsupported features are rejected the
//! same way. Downloaded WASM bytecode is never converted to a trusted
//! native plugin: [`export_cosmos_stub`] always writes
//! [`GuestProfile::MeteredWasm`].
//!
//! # Notices, save schema and progress
//!
//! The Cosmos manifest carries engine and format versions, asset hashes,
//! [`CosmosManifest::notices`] (rights notices) and a
//! [`CosmosManifest::save_schema_version`]. Player progress is kept
//! separate from editable project revisions: it lives in [`SaveFile`]
//! documents (default name [`SAVE_FILE`]), not in the manifest. Saves are
//! upgraded on copies via [`upgrade_save`], never in place.
//!
//! Full input-trace replay (same events, scores and finish ticks in both
//! builds) is exercised by `arcana-runtime`; export's contract is that both
//! builds package byte-identical content for the same project, which
//! `both_builds_package_identical_content` in the tests pins down.
//!
//! # Third-party notices and commercial samples
//!
//! Every export bundle — [`export_independent`], [`export_cosmos_stub`] and
//! [`export_commercial_sample`] — carries a `THIRD-PARTY-NOTICES` file (see
//! the [`notices`] module): MAGE's preserved MIT notice, Bevy's recorded
//! `MIT OR Apache-2.0` election (Apache-2.0 selected), per-dependency
//! attribution derived from the workspace `[workspace.dependencies]` table,
//! the full MIT and Apache-2.0 license texts and a review pass for
//! dependencies with unknown or conflicting terms.

pub mod notices;

use std::path::{Path, PathBuf};

use arcana_package::{build, GuestProfile, ReleaseAsset, ReleaseInput, ReleaseManifest};
use arcana_project::{Manifest, Version, MAIN_SCENE, RACE_FILE};
use arcana_storage::{AssetRecord, Digest};
use serde::{Deserialize, Serialize};

/// File name of the project manifest inside a project directory.
pub const PROJECT_MANIFEST_FILE: &str = "arcana.toml";
/// File name of the Cosmos-side placeholder manifest.
pub const COSMOS_MANIFEST_FILE: &str = "cosmos.json";
/// Discriminator value of [`CosmosManifest::kind`].
pub const COSMOS_MANIFEST_KIND: &str = "arcana.cosmos.manifest";
/// Default file name of a save document inside a save directory.
pub const SAVE_FILE: &str = "save.json";
/// Project directory (relative to the project root) holding native plugin
/// source. A non-empty directory there marks the project native-only.
pub const NATIVE_PLUGIN_SOURCE_DIR: &str = "plugins/native";
/// Import-metadata flag on an [`AssetRecord`] marking it native-only.
pub const NATIVE_ONLY_IMPORT_FLAG: &str = "native_only";
/// Import-metadata flag on an [`AssetRecord`] marking private
/// (internal-only) code. Private records belong to the repository but are
/// withheld from the commercial-sample export (see [`export_commercial_sample`]).
pub const PRIVATE_IMPORT_FLAG: &str = "private";
pub use arcana_package::NATIVE_ONLY_CONTENT_TYPES;
/// Current save schema version written by [`export_cosmos_stub`] and
/// stamped by [`upgrade_save`].
pub const SAVE_SCHEMA_VERSION: u32 = 1;
/// File name of the commercial-sample manifest written by
/// [`export_commercial_sample`] (PLAN.md box 90).
pub const COMMERCIAL_SAMPLE_MANIFEST_FILE: &str = "commercial-sample.json";
/// Discriminator value of the commercial-sample manifest `kind` field.
pub const COMMERCIAL_SAMPLE_MANIFEST_KIND: &str = "arcana.commercial.sample";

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
    #[error(
        "cosmos export cannot package native-only content [{}]: Cosmos runs metered WASM \
         guests only — replace these with WASM-compatible assets, drop the native plugin \
         source, or export independently for a native build",
        items.join(", ")
    )]
    NativeOnlyContent { items: Vec<String> },
    #[error("invalid save file {path}: {message}")]
    InvalidSave { path: String, message: String },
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
    export_release(project_dir, out_dir, GuestProfile::Native)
}

/// Export a local, data-only Cosmos release with a metered profile and an
/// integrity index. This neither uploads the package nor runs guest code.
pub fn export_cosmos(project_dir: &Path, out_dir: &Path) -> Result<ReleaseManifest, ExportError> {
    export_release(project_dir, out_dir, GuestProfile::MeteredWasm)
}

fn export_release(
    project_dir: &Path,
    out_dir: &Path,
    profile: GuestProfile,
) -> Result<ReleaseManifest, ExportError> {
    let project = read_project_manifest(project_dir)?;
    let records = scan_asset_records(project_dir)?;
    validate_content_dependencies(project_dir, &project, &records)?;
    if profile == GuestProfile::MeteredWasm {
        let items = native_only_items(project_dir, &records);
        if !items.is_empty() {
            return Err(ExportError::NativeOnlyContent { items });
        }
        let loaded = arcana_project::load_project(project_dir)
            .map_err(|error| ExportError::InvalidManifest(error.to_string()))?;
        if !loaded.errors.is_empty() {
            return Err(ExportError::InvalidManifest(loaded.errors.join("; ")));
        }
    }
    copy_player_files(project_dir, out_dir, &project)?;

    // Assets: copy original bytes into the package, content-addressed.
    let mut assets = Vec::with_capacity(records.len());
    for record in &records {
        if record.import.contains_key("arcana_content") && !record.source_scope.ships_bytes() {
            continue;
        }
        let rel = object_rel_path(&record.digest);
        copy_object(project_dir, record, &out_dir.join(&rel))?;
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
        guest_profile: profile,
        assets,
    };
    let toml_text = toml::to_string_pretty(&input)
        .map_err(|e| ExportError::InvalidReleaseInput(e.to_string()))?;
    write_file(&out_dir.join(arcana_package::RELEASE_INPUT_FILE), toml_text)?;

    let manifest = build(out_dir, &project_dir.join("assets")).map_err(ExportError::Package)?;
    // PLAN.md box 84: every export bundle carries third-party notices.
    write_third_party_notices(out_dir)?;
    Ok(manifest)
}

fn validate_content_dependencies(
    root: &Path,
    project: &Manifest,
    records: &[AssetRecord],
) -> Result<(), ExportError> {
    use std::io::Read as _;

    let path = project_input(root, &project.entry_scene)?;
    if !path.is_file() {
        return Err(ExportError::MissingEntryScene(project.entry_scene.clone()));
    }
    let read = |path: &Path| {
        std::fs::File::open(path).map_err(|source| ExportError::Io {
            path: path.display().to_string(),
            source,
        })
    };
    let scene: arcana_project::Scene = serde_json::from_reader(read(&path)?)
        .map_err(|e| ExportError::InvalidManifest(e.to_string()))?;
    let mut required = std::collections::BTreeSet::new();
    for entity in &scene.entities {
        if let Some(model) = arcana_project::ContentModel::from_entity(entity) {
            required.insert(model.asset_id);
        }
    }
    if let Some(terrain) = scene
        .terrain()
        .map_err(|e| ExportError::InvalidManifest(e.to_string()))?
    {
        let mut bytes = Vec::new();
        let limit = arcana_terrain::MAX_TERRAIN_VISUAL_BYTES as u64;
        let path = project_input(root, &terrain.path)?;
        read(&path)?
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|source| ExportError::Io {
                path: path.display().to_string(),
                source,
            })?;
        // Only the extended format can reference assets. The native player
        // validates legacy heightfield bytes when loading the level.
        if bytes.starts_with(b"ARTV") {
            let bake = arcana_terrain::TerrainVisualBake::from_bytes(&bytes)
                .map_err(|e| ExportError::InvalidManifest(e.to_string()))?;
            required.extend(bake.scatter.into_iter().map(|placement| placement.asset.0));
        }
    }
    for id in required {
        let valid = records.iter().any(|record| {
            record.id == id
                && record.content_type == "model/gltf-binary"
                && record.source_scope.ships_bytes()
        });
        if !valid {
            return Err(ExportError::InvalidRecord(
                id,
                "placed GLB is missing or not licensed for redistribution".into(),
            ));
        }
    }
    Ok(())
}

/// Result of [`export_cosmos_stub`].
#[derive(Debug, Clone, PartialEq)]
pub struct CosmosStubExport {
    /// Path of the written placeholder manifest.
    pub manifest_path: PathBuf,
    /// Path of the written `THIRD-PARTY-NOTICES` file (PLAN.md box 84).
    pub notices_path: PathBuf,
    /// The placeholder manifest content.
    pub manifest: CosmosManifest,
    /// Asset records published to Cosmos (also written under `assets/`).
    pub assets: Vec<AssetRecord>,
}

/// The commercial-sample manifest written by [`export_commercial_sample`]
/// (PLAN.md box 90).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommercialSampleManifest {
    /// Discriminator, always [`COMMERCIAL_SAMPLE_MANIFEST_KIND`].
    pub kind: String,
    /// Project ID the sample was exported for.
    pub project: String,
    /// Number of shipped assets.
    pub asset_count: usize,
    /// Asset IDs shipped in the sample (public, unrestricted content).
    pub shipped_assets: Vec<String>,
    /// Asset IDs excluded as private code (see [`is_private_code`]).
    pub excluded_private: Vec<String>,
    /// Asset IDs excluded as restricted assets (see [`is_restricted_record`]).
    pub excluded_restricted: Vec<String>,
}

/// Result of [`export_commercial_sample`] (PLAN.md box 90).
#[derive(Debug, Clone, PartialEq)]
pub struct CommercialSampleExport {
    /// Path of the written commercial-sample manifest.
    pub manifest_path: PathBuf,
    /// Path of the written `THIRD-PARTY-NOTICES` file (PLAN.md box 84).
    pub notices_path: PathBuf,
    /// Asset IDs shipped in the sample (public, unrestricted content).
    pub shipped_assets: Vec<String>,
    /// Asset IDs excluded as private code (see [`is_private_code`]).
    pub excluded_private: Vec<String>,
    /// Asset IDs excluded as restricted assets (see [`is_restricted_record`]).
    pub excluded_restricted: Vec<String>,
}

/// Placeholder Cosmos manifest (`cosmos.json`).
///
/// `placeholder` is `true` until a live [`CosmosBridge`] sync fills in
/// remote state (immutable version, quotas, rollback per PLAN.md).
///
/// Player progress is deliberately *not* part of this manifest: progress
/// documents ([`SaveFile`]) stay separate from the editable project
/// revisions this manifest describes, and are upgraded on copies via
/// [`upgrade_save`].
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
    /// metered capabilities, PLAN.md). Downloaded bytecode is never
    /// converted to a trusted native plugin.
    pub guest_profile: GuestProfile,
    /// Stable IDs of published assets; full records live next to the
    /// manifest as `assets/<id>.asset.json`.
    pub assets: Vec<String>,
    /// SHA-256 digests of the published objects.
    pub objects: Vec<Digest>,
    /// Rights notices generated at export time (project license plus one
    /// notice per asset record).
    #[serde(default)]
    pub notices: Vec<String>,
    /// Save schema version saves of this project are written with; older
    /// saves are migrated on copies by [`upgrade_save`].
    #[serde(default = "default_save_schema_version")]
    pub save_schema_version: u32,
    /// `true` until a live [`CosmosBridge`] sync fills this in.
    pub placeholder: bool,
}

/// The current [`SAVE_SCHEMA_VERSION`], for serde defaults.
fn default_save_schema_version() -> u32 {
    SAVE_SCHEMA_VERSION
}

/// Export `project_dir` in the Cosmos-side layout into `out_dir`.
///
/// Writes `cosmos.json` (a [`CosmosManifest`] placeholder carrying engine
/// and format versions, asset hashes, [`CosmosManifest::notices`] and the
/// current [`SAVE_SCHEMA_VERSION`]), one `assets/<id>.asset.json`
/// [`AssetRecord`] per asset and the content-addressed object bytes under
/// `objects/sha256/<digest>`. This is the layout a live [`CosmosBridge`]
/// will maintain; the stub writes it locally and marks the manifest as a
/// placeholder. Only distributable runtime assets are published (PLAN.md,
/// Cosmos Bridge).
///
/// # Rejections
///
/// Native-only content — native plugin / shared-library assets (see
/// [`NATIVE_ONLY_CONTENT_TYPES`]), assets flagged
/// [`NATIVE_ONLY_IMPORT_FLAG`] in their import metadata, and a non-empty
/// [`NATIVE_PLUGIN_SOURCE_DIR`] — fails the export with
/// [`ExportError::NativeOnlyContent`] listing every offending item, before
/// anything is written. The same project still exports via
/// [`export_independent`].
pub fn export_cosmos_stub(
    project_dir: &Path,
    out_dir: &Path,
) -> Result<CosmosStubExport, ExportError> {
    let project = read_project_manifest(project_dir)?;
    let records = scan_asset_records(project_dir)?;

    // Native-only content blocks Cosmos export (metered WASM guests only).
    // Checked before anything is written so a failed export leaves no
    // partial layout behind.
    let native_items = native_only_items(project_dir, &records);
    if !native_items.is_empty() {
        return Err(ExportError::NativeOnlyContent {
            items: native_items,
        });
    }

    copy_player_files(project_dir, out_dir, &project)?;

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
        copy_object(project_dir, record, &out_dir.join(&rel))?;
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
        notices: export_notices(&project, &records),
        save_schema_version: SAVE_SCHEMA_VERSION,
        placeholder: true,
    };
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| ExportError::InvalidReleaseInput(e.to_string()))?;
    let manifest_path = out_dir.join(COSMOS_MANIFEST_FILE);
    write_file(&manifest_path, format!("{json}\n"))?;
    // PLAN.md box 84: every export bundle carries third-party notices.
    let notices_path = write_third_party_notices(out_dir)?;

    Ok(CosmosStubExport {
        manifest_path,
        notices_path,
        manifest,
        assets: records,
    })
}

/// Export a commercial sample of a project (PLAN.md box 90).
///
/// The commercial sample ships only **public, unrestricted** content: private
/// code and restricted assets are excluded, and the bundle carries the
/// `THIRD-PARTY-NOTICES` file (PLAN.md box 84) so the export includes the
/// required notices.
///
/// # Private code and restricted assets (mapping)
///
/// The export crate already models both concepts; this function is the minimal
/// consumer of them:
///
/// * **private code** — excluded via [`is_private_code`]: an asset is private
///   code when it is marked private with [`PRIVATE_IMPORT_FLAG`] (see
///   [`is_private_record`]) or is native-only content (see
///   [`is_native_only_record`]); both are repository-internal. The only new
///   marker needed is the [`PRIVATE_IMPORT_FLAG`] flag (and [`is_private_record`])
///   so non-native assets can be marked private too — it lives in the existing
///   free-form `import` map, so no [`AssetRecord`] field change is required.
/// * **restricted assets** — excluded via [`is_restricted_record`]: an asset is
///   restricted when its [`AssetRecord::source_scope`] is
///   [`arcana_storage::RightsScope::SourceOnly`], so its bytes stay in the repo.
///
/// Everything else ships (its bytes are copied content-addressed, like
/// [`export_independent`]). The returned [`CommercialSampleExport`] and the
/// written [`CommercialSampleManifest`] record exactly which asset IDs shipped
/// and which were excluded (and why), so the export can be checked against the
/// project's private/restricted content.
pub fn export_commercial_sample(
    project_dir: &Path,
    out_dir: &Path,
) -> Result<CommercialSampleExport, ExportError> {
    let project = read_project_manifest(project_dir)?;
    let records = scan_asset_records(project_dir)?;
    check_destination(out_dir)?;
    make_dir_all(out_dir)?;

    let mut shipped_assets = Vec::new();
    let mut excluded_private = Vec::new();
    let mut excluded_restricted = Vec::new();
    for record in &records {
        if is_private_code(record) {
            excluded_private.push(record.id.clone());
            continue;
        }
        if is_restricted_record(record) {
            excluded_restricted.push(record.id.clone());
            continue;
        }
        // Public, unrestricted content ships, content-addressed.
        let rel = object_rel_path(&record.digest);
        copy_object(project_dir, record, &out_dir.join(&rel))?;
        shipped_assets.push(record.id.clone());
    }

    let manifest = CommercialSampleManifest {
        kind: COMMERCIAL_SAMPLE_MANIFEST_KIND.into(),
        project: project.project.0.clone(),
        asset_count: shipped_assets.len(),
        shipped_assets: shipped_assets.clone(),
        excluded_private: excluded_private.clone(),
        excluded_restricted: excluded_restricted.clone(),
    };
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| ExportError::InvalidReleaseInput(e.to_string()))?;
    let manifest_path = out_dir.join(COMMERCIAL_SAMPLE_MANIFEST_FILE);
    write_file(&manifest_path, format!("{json}\n"))?;

    // PLAN.md box 84: every export bundle carries third-party notices.
    let notices_path = write_third_party_notices(out_dir)?;

    Ok(CommercialSampleExport {
        manifest_path,
        notices_path,
        shipped_assets,
        excluded_private,
        excluded_restricted,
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

/// Whether an asset record describes native-only content.
///
/// An asset is native-only when its `content_type` is one of
/// [`NATIVE_ONLY_CONTENT_TYPES`] (a native plugin / shared library) or its
/// import metadata carries [`NATIVE_ONLY_IMPORT_FLAG`] set to `true` (e.g.
/// a build-script-backed feature). Cosmos cannot run such content; use
/// [`native_only_items`] for the project-level check.
pub fn is_native_only_record(record: &AssetRecord) -> bool {
    let mime = record.content_type.split(';').next().unwrap_or("").trim();
    if NATIVE_ONLY_CONTENT_TYPES
        .iter()
        .any(|kind| kind.eq_ignore_ascii_case(mime))
    {
        return true;
    }
    record.import.get(NATIVE_ONLY_IMPORT_FLAG).and_then(|v| {
        if let serde_json::Value::Bool(b) = v {
            Some(*b)
        } else {
            None
        }
    }) == Some(true)
}

/// Whether an asset record is marked private (internal-only) code.
///
/// An asset is private when its import metadata carries [`PRIVATE_IMPORT_FLAG`]
/// set to `true`. Private code is part of the repository but is not shipped in
/// a commercial sample (see [`export_commercial_sample`]). This is the minimal
/// private marker on assets: a flag in the existing free-form `import` map, so
/// no [`AssetRecord`] field change is needed.
pub fn is_private_record(record: &AssetRecord) -> bool {
    record.import.get(PRIVATE_IMPORT_FLAG).and_then(|v| {
        if let serde_json::Value::Bool(b) = v {
            Some(*b)
        } else {
            None
        }
    }) == Some(true)
}

/// Whether an asset record counts as private code for a commercial sample.
///
/// Private code is either explicitly marked private via [`PRIVATE_IMPORT_FLAG`]
/// (see [`is_private_record`]) or is native-only content (see
/// [`is_native_only_record`]): native plugin / shared-library artifacts are
/// repository-internal and are not part of a shipped commercial sample. This
/// mirrors the Cosmos gate, which also withholds native-only content.
pub fn is_private_code(record: &AssetRecord) -> bool {
    is_private_record(record) || is_native_only_record(record)
}

/// Whether an asset record is restricted for shipping.
///
/// A record is restricted when its [`AssetRecord::source_scope`] does not allow
/// the bytes to ship — i.e. [`arcana_storage::RightsScope::SourceOnly`], where
/// the shipped bytes stay in the repo. [`arcana_storage::RightsScope::ShipOnly`]
/// and [`arcana_storage::RightsScope::ShipAndSource`] both allow shipping.
pub fn is_restricted_record(record: &AssetRecord) -> bool {
    !record.source_scope.ships_bytes()
}

/// List the native-only content in a project, for the Cosmos gate.
///
/// Returns a deterministic list naming every offending item: each
/// native-only asset's ID (see [`is_native_only_record`]), plus
/// `plugins/native/` when [`NATIVE_PLUGIN_SOURCE_DIR`] exists and is
/// non-empty. An empty list means the project exports to Cosmos; a
/// non-empty list is reported verbatim by
/// [`ExportError::NativeOnlyContent`].
pub fn native_only_items(project_dir: &Path, records: &[AssetRecord]) -> Vec<String> {
    let mut items: Vec<String> = records
        .iter()
        .filter(|record| is_native_only_record(record))
        .map(|record| record.id.clone())
        .collect();
    let plugin_src = project_dir.join(NATIVE_PLUGIN_SOURCE_DIR);
    if dir_has_entries(&plugin_src) {
        items.push(format!(
            "{NATIVE_PLUGIN_SOURCE_DIR}/ (native plugin source)"
        ));
    }
    items
}

/// Player progress for one run of a project.
///
/// Progress is kept separate from the editable project revisions: project
/// content is described by the manifest and asset records, progress by a
/// [`SaveFile`]. Fields use serde defaults so older saves (which may lack
/// them) deserialize and migrate cleanly.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    /// Ticks elapsed in the current run.
    #[serde(default)]
    pub elapsed_ticks: u64,
    /// Score achieved so far.
    #[serde(default)]
    pub score: u64,
    /// IDs of checkpoints passed.
    #[serde(default)]
    pub checkpoints_passed: Vec<String>,
    /// Whether the run finished.
    #[serde(default)]
    pub finished: bool,
}

/// A save document: player progress for one project.
///
/// Saves are separate from the project revisions and are upgraded on
/// copies via [`upgrade_save`], never in place (PLAN.md: "test upgrades on
/// copies of saves").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveFile {
    /// Schema version the save was written with; [`upgrade_save`] stamps
    /// the current [`SAVE_SCHEMA_VERSION`].
    #[serde(default)]
    pub save_schema_version: u32,
    /// Project ID this save belongs to.
    #[serde(default)]
    pub project: String,
    /// Player progress; defaults for saves that predate progress fields.
    #[serde(default)]
    pub progress: Progress,
}

/// Upgrade a save from `in_path` to `out_path`, returning the upgraded
/// [`SaveFile`] (as written to `out_path`).
///
/// Reads the old save, migrates it to the current schema (missing fields
/// take serde defaults; the version is stamped with
/// [`SAVE_SCHEMA_VERSION`]) and writes the result to `out_path`. The
/// original file at `in_path` is never modified — upgrades are tested on
/// copies, so callers keep the old save around for comparison. The destination
/// must not exist. Saves from newer schemas are rejected, not downgraded.
pub fn upgrade_save(in_path: &Path, out_path: &Path) -> Result<SaveFile, ExportError> {
    let text = std::fs::read_to_string(in_path).map_err(|e| ExportError::Io {
        path: in_path.display().to_string(),
        source: e,
    })?;
    let mut save: SaveFile = serde_json::from_str(&text).map_err(|e| ExportError::InvalidSave {
        path: in_path.display().to_string(),
        message: e.to_string(),
    })?;
    if save.save_schema_version > SAVE_SCHEMA_VERSION {
        return Err(ExportError::InvalidSave {
            path: in_path.display().to_string(),
            message: format!("unsupported save schema {}", save.save_schema_version),
        });
    }
    migrate_save(&mut save);
    let json = serde_json::to_string_pretty(&save).map_err(|e| ExportError::InvalidSave {
        path: in_path.display().to_string(),
        message: e.to_string(),
    })?;
    if let Some(parent) = out_path.parent() {
        make_dir_all(parent)?;
    }
    // Exclusive creation protects the original even through filesystem aliases.
    use std::io::Write;
    std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(out_path)
        .and_then(|mut file| writeln!(file, "{json}"))
        .map_err(|source| ExportError::Io {
            path: out_path.display().to_string(),
            source,
        })?;
    Ok(save)
}

/// Read `<project_dir>/arcana.toml` as a [`Manifest`].
fn project_input(root: &Path, relative: &str) -> Result<PathBuf, ExportError> {
    arcana_project::project_file(root, relative)
        .map_err(|e| ExportError::InvalidManifest(e.to_string()))
}

fn read_project_manifest(project_dir: &Path) -> Result<Manifest, ExportError> {
    let path = project_input(project_dir, PROJECT_MANIFEST_FILE)?;
    if !path.is_file() {
        return Err(ExportError::MissingManifest(path.display().to_string()));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| ExportError::Io {
        path: path.display().to_string(),
        source: e,
    })?;
    let mut manifest =
        Manifest::from_toml(&text).map_err(|e| ExportError::InvalidManifest(e.to_string()))?;
    if manifest.entry_scene.trim().is_empty() {
        manifest.entry_scene = MAIN_SCENE.into();
    }
    project_input(project_dir, &manifest.entry_scene)?;
    manifest
        .project
        .validate()
        .map_err(|_| ExportError::InvalidProject(manifest.project.0.clone()))?;
    Ok(manifest)
}

fn check_destination(out_dir: &Path) -> Result<(), ExportError> {
    // Never overlay another release: it may contain stale private assets,
    // native binaries or links to files outside the output directory.
    if out_dir.is_symlink()
        || (out_dir.is_dir()
            && std::fs::read_dir(out_dir)
                .map_err(|source| ExportError::Io {
                    path: out_dir.display().to_string(),
                    source,
                })?
                .next()
                .is_some())
    {
        return Err(ExportError::InvalidManifest(
            "export destination must be empty and not a symlink".into(),
        ));
    }
    Ok(())
}

/// Both targets must be loadable without access to the author's project.
fn copy_player_files(
    project_dir: &Path,
    out_dir: &Path,
    project: &Manifest,
) -> Result<(), ExportError> {
    check_destination(out_dir)?;
    let scene = project_dir.join(&project.entry_scene);
    if !scene.is_file() {
        return Err(ExportError::MissingEntryScene(project.entry_scene.clone()));
    }
    let terrain = arcana_package::scene_terrain_path(project_dir, &project.entry_scene)
        .map_err(ExportError::Package)?;
    copy_file(&scene, &out_dir.join(&project.entry_scene))?;
    if let Some(path) = terrain {
        copy_file(&project_dir.join(&path), &out_dir.join(&path))?;
    }
    copy_file(
        &project_dir.join(PROJECT_MANIFEST_FILE),
        &out_dir.join(PROJECT_MANIFEST_FILE),
    )?;
    let race = project_input(project_dir, RACE_FILE)?;
    if race.is_file() {
        copy_file(&race, &out_dir.join(RACE_FILE))?;
    }
    Ok(())
}

/// Copy only bytes that match the original asset record.
fn copy_object(project_dir: &Path, record: &AssetRecord, dst: &Path) -> Result<(), ExportError> {
    if !Digest::is_valid_hex(&record.digest.0) {
        return Err(ExportError::InvalidRecord(
            record.id.clone(),
            "invalid SHA-256 digest".into(),
        ));
    }
    let path = project_input(project_dir, &object_rel_path(&record.digest))?;
    if !path.is_file() {
        return Err(ExportError::MissingObject {
            id: record.id.clone(),
            digest: record.digest.0.clone(),
        });
    }
    let bytes = std::fs::read(&path).map_err(|source| ExportError::Io {
        path: path.display().to_string(),
        source,
    })?;
    if Digest::of(&bytes) != record.digest || bytes.len() as u64 != record.byte_count {
        return Err(ExportError::InvalidRecord(
            record.id.clone(),
            "object digest or byte count mismatch".into(),
        ));
    }
    write_file(dst, bytes)
}

/// Package-relative path of a content-addressed object.
fn object_rel_path(digest: &Digest) -> String {
    format!("objects/sha256/{}", digest.0)
}

/// Recursively scan `<project_dir>/assets` for `*.asset.json` records,
/// returned sorted by asset ID for deterministic output.
fn scan_asset_records(project_dir: &Path) -> Result<Vec<AssetRecord>, ExportError> {
    let root = project_input(project_dir, "assets")?;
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
    arcana_storage::validate_asset_inventory(&records).map_err(|error| {
        ExportError::InvalidRecord(root.display().to_string(), error.to_string())
    })?;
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
        if path.is_symlink() {
            return Err(ExportError::InvalidRecord(
                path.display().to_string(),
                "symlink in assets".into(),
            ));
        } else if path.is_dir() {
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

fn write_file(path: &Path, text: impl AsRef<[u8]>) -> Result<(), ExportError> {
    if let Some(parent) = path.parent() {
        make_dir_all(parent)?;
    }
    std::fs::write(path, text).map_err(|e| ExportError::Io {
        path: path.display().to_string(),
        source: e,
    })
}

/// Write the `THIRD-PARTY-NOTICES` file into `out_dir` and return its path.
///
/// Every export bundle carries this file (PLAN.md box 84); see the [`notices`]
/// module for the content it generates: MAGE's preserved MIT notice, Bevy's
/// `MIT OR Apache-2.0` election (Apache-2.0 selected), per-dependency
/// attribution derived from the workspace `[workspace.dependencies]` table,
/// the full MIT and Apache-2.0 license texts and a review pass for
/// dependencies with unknown or conflicting terms.
pub fn write_third_party_notices(out_dir: &Path) -> Result<PathBuf, ExportError> {
    let path = out_dir.join(notices::THIRD_PARTY_NOTICES_FILE);
    write_file(&path, notices::third_party_notices_text())?;
    Ok(path)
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

/// Rights notices for the Cosmos manifest: the project license (when
/// pinned) plus one notice per asset record.
fn export_notices(project: &Manifest, records: &[AssetRecord]) -> Vec<String> {
    let mut notices = Vec::with_capacity(records.len() + 1);
    if let Some(license) = project.license.as_deref().filter(|s| !s.trim().is_empty()) {
        notices.push(format!("project license: {license}"));
    }
    for record in records {
        notices.push(format!("asset {}: {}", record.id, record.rights));
    }
    notices
}

/// Migrate a save in place to the current schema.
///
/// Schema 1 fills missing fields with serde defaults during deserialization
/// (see [`SaveFile`]/[`Progress`]), so migration only stamps the version.
/// Future migrations hook in here.
fn migrate_save(save: &mut SaveFile) {
    if save.save_schema_version < SAVE_SCHEMA_VERSION {
        save.save_schema_version = SAVE_SCHEMA_VERSION;
    }
}

/// Whether a directory exists and holds at least one entry. Read errors
/// (including "not a directory") count as no entries.
fn dir_has_entries(path: &Path) -> bool {
    match std::fs::read_dir(path) {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => false,
    }
}
