//! Asset staging — MAGE's asset operations and the staging pipeline.
//!
//! Phase 3 asks that MAGE be able to *inspect registered behaviors, place
//! prefabs, generate terrain from a seed, import meshes, materials and audio,
//! and bind assets to entities*, that *local files work independently of
//! hosted generation*, and that *generated assets be staged for preview,
//! validation and rights review* before they join the project.
//!
//! This module is the Bevy-free logic core for all of that:
//!
//! * [`BehaviorRegistry`] — the behaviors registered in the project, which
//!   MAGE can [`list`](BehaviorRegistry::list) and [`inspect`](BehaviorRegistry::inspect).
//! * [`PrefabPlacer`] — the asset operations: [`place_prefab`](PrefabPlacer::place_prefab),
//!   [`generate_terrain`](PrefabPlacer::generate_terrain),
//!   [`import_asset`](PrefabPlacer::import_asset) /
//!   [`import_local`](PrefabPlacer::import_local) (local files, no hosted
//!   provider needed) / [`import_hosted`](PrefabPlacer::import_hosted), and
//!   [`bind_asset`](PrefabPlacer::bind_asset) onto scene entities.
//! * [`AssetStage`] — the staging area. Generated assets are **staged**
//!   (pending) and move through [`StagedState`]: `Staged → Previewed →
//!   Validated → Approved | Rejected`. A staged asset is **not** in the
//!   project until it is approved: only [`AssetStage::project_assets`] (the
//!   approved ones) ever join the project.
//!
//! Everything here is deterministic and headless: terrain generation is a
//! pure function of its seed, asset IDs are derived deterministically from
//! kind and source, and no network access is ever required for local files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use arcana_project::{AssetId, Component, Entity, EntityId, Scene};
use serde::{Deserialize, Serialize};

/// Errors produced by asset staging operations.
#[derive(Debug, thiserror::Error)]
pub enum StagingError {
    /// A behavior was registered with an empty name.
    #[error("behavior name must not be empty")]
    EmptyBehaviorName,
    /// The behavior name is already registered.
    #[error("behavior {0:?} is already registered")]
    DuplicateBehavior(String),
    /// No behavior with this name is registered.
    #[error("unknown behavior {0:?}")]
    UnknownBehavior(String),
    /// A prefab was placed with an empty name.
    #[error("prefab name must not be empty")]
    EmptyPrefab,
    /// The entity is already in the scene.
    #[error("entity {0:?} is already in the scene")]
    DuplicateEntity(String),
    /// The entity is not in the scene.
    #[error("entity {0:?} is not in the scene")]
    UnknownEntity(String),
    /// The asset was never imported or generated.
    #[error("asset {0:?} was not imported or generated")]
    UnknownAsset(String),
    /// The asset is already in the staging area.
    #[error("asset {0:?} is already staged")]
    AlreadyStaged(String),
    /// No hosted generation provider is configured.
    #[error("no hosted generation provider is configured")]
    NoHostedProvider,
    /// The file to import does not exist on local disk.
    #[error("file not found: {path}")]
    MissingFile {
        /// The path that could not be read.
        path: String,
    },
    /// The file extension does not map to an importable asset kind.
    #[error("cannot infer asset kind from extension: {path}")]
    UnrecognizedExtension {
        /// The path whose extension was not recognized.
        path: String,
    },
    /// A staged asset cannot make this transition.
    #[error("cannot go from {from:?} to {to:?}")]
    InvalidTransition {
        /// The state the asset is in.
        from: StagedState,
        /// The state the operation would move it to.
        to: StagedState,
    },
    /// Approval was attempted without a rights decision.
    #[error("rights review must record a decision before approval")]
    RightsNotReviewed,
    /// The kind is generated, not imported (e.g. terrain).
    #[error("{0:?} assets are generated, not imported")]
    NotImportable(AssetKind),
}

/// The kinds of asset MAGE can generate or import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AssetKind {
    /// A 3D mesh (glTF, OBJ, ...).
    Mesh,
    /// A material or texture.
    Material,
    /// A sound (music, sfx).
    Audio,
    /// Terrain generated from a seed.
    Terrain,
}

impl AssetKind {
    /// The importable kinds: meshes, materials and audio. Terrain is
    /// generated from a seed, not imported.
    pub const IMPORTABLE: [AssetKind; 3] = [AssetKind::Mesh, AssetKind::Material, AssetKind::Audio];

    /// Infer the asset kind from a file extension (case-insensitive).
    ///
    /// Returns `None` for extensions that do not map to an importable kind.
    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "glb" | "gltf" | "obj" | "fbx" | "blend" => Some(AssetKind::Mesh),
            "mat" | "mtl" | "png" | "jpg" | "jpeg" | "webp" | "ktx2" => Some(AssetKind::Material),
            "wav" | "ogg" | "mp3" | "flac" => Some(AssetKind::Audio),
            _ => None,
        }
    }

    /// Infer the asset kind from a path's extension.
    ///
    /// Returns `None` when the path has no extension or it does not map to an
    /// importable kind.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|ext| ext.to_str())
            .and_then(Self::from_extension)
    }

    /// A short slug used in derived asset IDs, e.g. `mesh`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            AssetKind::Mesh => "mesh",
            AssetKind::Material => "material",
            AssetKind::Audio => "audio",
            AssetKind::Terrain => "terrain",
        }
    }
}

/// Where an asset came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "kebab-case")]
pub enum AssetSource {
    /// A file on local disk; importing it needs no hosted service.
    Local {
        /// The local path the asset was imported from.
        path: PathBuf,
    },
    /// Generated locally from a seed (terrain).
    Generated {
        /// The seed the asset was generated from.
        seed: u64,
    },
    /// Generated by a hosted service from a prompt.
    Hosted {
        /// The hosted provider's name.
        provider: String,
        /// The prompt the provider generated from.
        prompt: String,
    },
}

/// An asset known to the workspace: generated or imported, with its source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetEntry {
    /// Stable asset ID; scenes refer to assets by this, not by path.
    pub asset_id: AssetId,
    /// What kind of asset this is.
    pub kind: AssetKind,
    /// Where the asset came from.
    pub source: AssetSource,
}

/// Terrain generated from a seed.
///
/// Generation is deterministic and local: the same seed always produces the
/// same terrain, identified by a fingerprint derived from the seed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainAsset {
    /// Stable asset ID of the generated terrain.
    pub asset_id: AssetId,
    /// The seed the terrain was generated from.
    pub seed: u64,
    /// Deterministic fingerprint of the generated terrain.
    pub fingerprint: u64,
}

/// A hosted generation service MAGE can request assets from.
///
/// Local file operations never need one; hosted generation does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedProvider {
    /// The provider's name, e.g. a model or service id.
    pub name: String,
}

/// A behavior MAGE can inspect: what it does and which parameters it takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BehaviorInfo {
    /// The behavior's unique name.
    pub name: String,
    /// A human-readable description of what the behavior does.
    pub description: String,
    /// The parameters the behavior accepts.
    pub parameters: Vec<String>,
}

/// The behaviors registered in the project, which MAGE can inspect.
///
/// Behaviors are registered by name; [`list`](Self::list) returns them in
/// name order and [`inspect`](Self::inspect) returns one behavior's details.
#[derive(Debug, Clone, Default)]
pub struct BehaviorRegistry {
    behaviors: BTreeMap<String, BehaviorInfo>,
}

impl BehaviorRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a behavior so MAGE can inspect it.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::EmptyBehaviorName`] for an empty name and
    /// [`StagingError::DuplicateBehavior`] when the name is already taken.
    pub fn register(
        &mut self,
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: Vec<String>,
    ) -> Result<(), StagingError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(StagingError::EmptyBehaviorName);
        }
        if self.behaviors.contains_key(&name) {
            return Err(StagingError::DuplicateBehavior(name));
        }
        self.behaviors.insert(
            name.clone(),
            BehaviorInfo {
                name,
                description: description.into(),
                parameters,
            },
        );
        Ok(())
    }

    /// Every registered behavior, sorted by name.
    #[must_use]
    pub fn list(&self) -> Vec<&BehaviorInfo> {
        self.behaviors.values().collect()
    }

    /// Inspect one registered behavior.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::UnknownBehavior`] when `name` is not registered.
    pub fn inspect(&self, name: &str) -> Result<&BehaviorInfo, StagingError> {
        self.behaviors
            .get(name)
            .ok_or_else(|| StagingError::UnknownBehavior(name.to_string()))
    }

    /// Whether `name` is registered.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.behaviors.contains_key(name)
    }
}

/// The lifecycle state of a staged asset.
///
/// The pipeline is `Staged → Previewed → Validated → Approved | Rejected`:
/// an asset must be previewed and validated before it can be approved, and
/// only approval puts it in the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StagedState {
    /// Imported or generated; awaiting preview.
    Staged,
    /// Shown in the Studio preview; awaiting validation.
    Previewed,
    /// Passed validation; awaiting rights review.
    Validated,
    /// Approved: now part of the project.
    Approved,
    /// Rejected during review; never joins the project.
    Rejected,
}

/// The outcome of a rights review for a staged asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RightsStatus {
    /// Not yet reviewed.
    #[default]
    Unreviewed,
    /// Original content created for this project.
    Original,
    /// Third-party content under a known license.
    Licensed,
    /// Public-domain content (e.g. CC0).
    PublicDomain,
}

/// A generated asset awaiting preview, validation and rights review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StagedAsset {
    /// The asset this staging record is for.
    pub asset_id: AssetId,
    /// What kind of asset this is.
    pub kind: AssetKind,
    /// Where the asset is in the staging pipeline.
    pub state: StagedState,
    /// The rights decision recorded at approval.
    pub rights: RightsStatus,
}

/// The staging area for generated assets.
///
/// Generated assets are staged here — pending preview, validation and rights
/// review — before they become part of the project. A staged asset is **not**
/// in the project until it is approved: [`AssetStage::project_assets`] and
/// [`AssetStage::is_in_project`] only ever report approved assets.
#[derive(Debug, Clone, Default)]
pub struct AssetStage {
    staged: BTreeMap<String, StagedAsset>,
}

impl AssetStage {
    /// An empty staging area.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stage an asset for preview, validation and rights review.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::AlreadyStaged`] when the asset is already
    /// staged.
    pub fn stage(&mut self, asset_id: AssetId, kind: AssetKind) -> Result<(), StagingError> {
        if self.staged.contains_key(&asset_id.0) {
            return Err(StagingError::AlreadyStaged(asset_id.0));
        }
        self.staged.insert(
            asset_id.0.clone(),
            StagedAsset {
                asset_id,
                kind,
                state: StagedState::Staged,
                rights: RightsStatus::Unreviewed,
            },
        );
        Ok(())
    }

    /// Show the asset in the Studio preview: `Staged → Previewed`.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::UnknownAsset`] when the asset is not staged,
    /// and [`StagingError::InvalidTransition`] when it is not in the
    /// `Staged` state.
    pub fn preview(&mut self, asset_id: &AssetId) -> Result<(), StagingError> {
        self.advance(asset_id, StagedState::Staged, StagedState::Previewed)
    }

    /// Validate the asset: `Previewed → Validated`.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::UnknownAsset`] when the asset is not staged,
    /// and [`StagingError::InvalidTransition`] when it has not been previewed.
    pub fn validate(&mut self, asset_id: &AssetId) -> Result<(), StagingError> {
        self.advance(asset_id, StagedState::Previewed, StagedState::Validated)
    }

    /// Approve the asset for the project: `Validated → Approved`, recording
    /// the rights decision.
    ///
    /// Approval is what puts a staged asset in the project; until then it is
    /// only pending review.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::RightsNotReviewed`] when `rights` is
    /// [`RightsStatus::Unreviewed`], [`StagingError::UnknownAsset`] when the
    /// asset is not staged, and [`StagingError::InvalidTransition`] when it
    /// has not been validated.
    pub fn approve(
        &mut self,
        asset_id: &AssetId,
        rights: RightsStatus,
    ) -> Result<(), StagingError> {
        if rights == RightsStatus::Unreviewed {
            return Err(StagingError::RightsNotReviewed);
        }
        self.advance(asset_id, StagedState::Validated, StagedState::Approved)?;
        if let Some(asset) = self.staged.get_mut(&asset_id.0) {
            asset.rights = rights;
        }
        Ok(())
    }

    /// Reject the asset: `Staged | Previewed | Validated → Rejected`.
    ///
    /// A rejected asset never joins the project.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::UnknownAsset`] when the asset is not staged,
    /// and [`StagingError::InvalidTransition`] when it is already approved
    /// or rejected.
    pub fn reject(&mut self, asset_id: &AssetId) -> Result<(), StagingError> {
        match self.staged.get(&asset_id.0) {
            None => return Err(StagingError::UnknownAsset(asset_id.0.clone())),
            Some(asset)
                if matches!(
                    asset.state,
                    StagedState::Staged | StagedState::Previewed | StagedState::Validated
                ) => {}
            Some(asset) => {
                return Err(StagingError::InvalidTransition {
                    from: asset.state,
                    to: StagedState::Rejected,
                })
            }
        }
        if let Some(asset) = self.staged.get_mut(&asset_id.0) {
            asset.state = StagedState::Rejected;
        }
        Ok(())
    }

    /// Move a staged asset from `expected` to `to`, or report why not.
    fn advance(
        &mut self,
        asset_id: &AssetId,
        expected: StagedState,
        to: StagedState,
    ) -> Result<(), StagingError> {
        match self.staged.get_mut(&asset_id.0) {
            None => Err(StagingError::UnknownAsset(asset_id.0.clone())),
            Some(asset) => {
                if asset.state != expected {
                    Err(StagingError::InvalidTransition {
                        from: asset.state,
                        to,
                    })
                } else {
                    asset.state = to;
                    Ok(())
                }
            }
        }
    }

    /// The staging record for an asset, when it is staged.
    #[must_use]
    pub fn get(&self, asset_id: &AssetId) -> Option<&StagedAsset> {
        self.staged.get(&asset_id.0)
    }

    /// Every staged asset, in asset-ID order.
    pub fn staged_assets(&self) -> impl Iterator<Item = &StagedAsset> {
        self.staged.values()
    }

    /// The assets that are part of the project: only **approved** ones.
    ///
    /// A staged asset is not in the project until it is approved.
    pub fn project_assets(&self) -> impl Iterator<Item = &StagedAsset> {
        self.staged
            .values()
            .filter(|asset| asset.state == StagedState::Approved)
    }

    /// Whether the asset is approved and therefore part of the project.
    #[must_use]
    pub fn is_in_project(&self, asset_id: &AssetId) -> bool {
        self.staged
            .get(&asset_id.0)
            .is_some_and(|asset| asset.state == StagedState::Approved)
    }
}

/// Places prefabs, generates terrain, imports assets and binds them to
/// entities in a working scene.
///
/// All operations are local: importing a file never needs a hosted service
/// (see [`PrefabPlacer::import_local`]), and hosted generation is optional
/// (see [`PrefabPlacer::import_hosted`]). Generated and imported assets are
/// recorded here; generated assets (terrain) are staged automatically for
/// preview, validation and rights review, and imported assets can be staged
/// with [`stage_asset`](Self::stage_asset). The staging area is reachable
/// through [`stage`](Self::stage).
#[derive(Debug, Clone)]
pub struct PrefabPlacer {
    scene: Scene,
    assets: BTreeMap<String, AssetEntry>,
    stage: AssetStage,
    hosted: Option<HostedProvider>,
}

impl PrefabPlacer {
    /// A placer working on `scene`, with no hosted provider configured.
    #[must_use]
    pub fn new(scene: Scene) -> Self {
        Self {
            scene,
            assets: BTreeMap::new(),
            stage: AssetStage::new(),
            hosted: None,
        }
    }

    /// The working scene.
    #[must_use]
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Every asset imported or generated so far, in asset-ID order.
    pub fn assets(&self) -> impl Iterator<Item = &AssetEntry> {
        self.assets.values()
    }

    /// The staging area for generated assets.
    #[must_use]
    pub fn stage(&self) -> &AssetStage {
        &self.stage
    }

    /// The configured hosted provider, when there is one.
    #[must_use]
    pub fn hosted_provider(&self) -> Option<&HostedProvider> {
        self.hosted.as_ref()
    }

    /// Configure a hosted generation provider.
    pub fn set_hosted_provider(&mut self, provider: HostedProvider) {
        self.hosted = Some(provider);
    }

    /// Add a new entity to the working scene.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::DuplicateEntity`] when the entity is already
    /// in the scene.
    pub fn add_entity(
        &mut self,
        entity: &EntityId,
        components: Vec<Component>,
    ) -> Result<(), StagingError> {
        if self.scene.entities.iter().any(|e| &e.id == entity) {
            return Err(StagingError::DuplicateEntity(entity.0.clone()));
        }
        self.scene.entities.push(Entity {
            id: entity.clone(),
            prefab: None,
            components,
        });
        Ok(())
    }

    /// Place `prefab` on `entity`, creating the entity when it does not exist
    /// yet.
    ///
    /// Placing a prefab on an existing entity only sets its prefab reference.
    /// A newly created entity gets a default `Transform` component so the
    /// scene stays valid.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::EmptyPrefab`] for an empty prefab name.
    pub fn place_prefab(&mut self, entity: &EntityId, prefab: &str) -> Result<(), StagingError> {
        if prefab.trim().is_empty() {
            return Err(StagingError::EmptyPrefab);
        }
        match self.scene.entities.iter_mut().find(|e| &e.id == entity) {
            Some(existing) => {
                existing.prefab = Some(prefab.to_string());
                Ok(())
            }
            None => {
                self.scene.entities.push(Entity {
                    id: entity.clone(),
                    prefab: Some(prefab.to_string()),
                    components: vec![Component {
                        kind: "Transform".to_string(),
                        data: serde_json::json!({ "position": [0.0, 0.0, 0.0] }),
                    }],
                });
                Ok(())
            }
        }
    }

    /// Generate terrain from `seed`.
    ///
    /// Generation is deterministic and local: the same seed always produces
    /// the same terrain. The generated terrain is recorded as a known asset
    /// and staged automatically for preview, validation and rights review.
    #[must_use = "generated terrain should be used or staged"]
    pub fn generate_terrain(&mut self, seed: u64) -> TerrainAsset {
        let fingerprint = fnv1a(&seed.to_le_bytes());
        let asset_id = AssetId(format!("terrain/{:016x}", fingerprint));
        let terrain = TerrainAsset {
            asset_id: asset_id.clone(),
            seed,
            fingerprint,
        };
        self.assets.insert(
            asset_id.0.clone(),
            AssetEntry {
                asset_id: asset_id.clone(),
                kind: AssetKind::Terrain,
                source: AssetSource::Generated { seed },
            },
        );
        // Generated assets are staged for preview, validation and rights
        // review. Regenerating the same seed yields the same asset id, so
        // staging is skipped when the asset is already staged.
        if self.stage.get(&asset_id).is_none() {
            let _ = self.stage.stage(asset_id, AssetKind::Terrain);
        }
        terrain
    }

    /// Import a local asset file of `kind`.
    ///
    /// The file must exist on local disk; importing never needs a hosted
    /// service. The same path always maps to the same asset ID.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::MissingFile`] when the file does not exist and
    /// [`StagingError::NotImportable`] for the terrain kind (terrain is
    /// generated, not imported).
    pub fn import_asset(&mut self, kind: AssetKind, path: &Path) -> Result<AssetId, StagingError> {
        if kind == AssetKind::Terrain {
            return Err(StagingError::NotImportable(AssetKind::Terrain));
        }
        if !path.exists() {
            return Err(StagingError::MissingFile {
                path: path.display().to_string(),
            });
        }
        let asset_id = AssetId(format!(
            "{}/{:016x}",
            kind.slug(),
            fnv1a(path.to_string_lossy().as_bytes())
        ));
        self.assets.insert(
            asset_id.0.clone(),
            AssetEntry {
                asset_id: asset_id.clone(),
                kind,
                source: AssetSource::Local {
                    path: path.to_path_buf(),
                },
            },
        );
        Ok(asset_id)
    }

    /// Import a local file, inferring the asset kind from its extension.
    ///
    /// This works with **no hosted provider configured**: local files are
    /// independent of hosted generation.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::UnrecognizedExtension`] when the extension does
    /// not map to an importable kind, and
    /// [`StagingError::MissingFile`] when the file does not exist.
    pub fn import_local(&mut self, path: &Path) -> Result<AssetId, StagingError> {
        let kind =
            AssetKind::from_path(path).ok_or_else(|| StagingError::UnrecognizedExtension {
                path: path.display().to_string(),
            })?;
        self.import_asset(kind, path)
    }

    /// Request generation of an asset from the hosted provider.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::NoHostedProvider`] when no provider is
    /// configured.
    pub fn import_hosted(
        &mut self,
        kind: AssetKind,
        prompt: &str,
    ) -> Result<AssetId, StagingError> {
        let provider = self.hosted.clone().ok_or(StagingError::NoHostedProvider)?;
        let asset_id = AssetId(format!(
            "{}/{:016x}",
            kind.slug(),
            fnv1a(format!("{}/{}", provider.name, prompt).as_bytes())
        ));
        self.assets.insert(
            asset_id.0.clone(),
            AssetEntry {
                asset_id: asset_id.clone(),
                kind,
                source: AssetSource::Hosted {
                    provider: provider.name,
                    prompt: prompt.to_string(),
                },
            },
        );
        Ok(asset_id)
    }

    /// Bind `asset` to `entity` by adding an `AssetBinding` component.
    ///
    /// The asset must have been imported or generated first; the entity must
    /// exist in the scene. An existing binding on the entity is replaced.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::UnknownAsset`] when the asset is unknown and
    /// [`StagingError::UnknownEntity`] when the entity is not in the scene.
    pub fn bind_asset(&mut self, entity: &EntityId, asset: &AssetId) -> Result<(), StagingError> {
        if !self.assets.contains_key(&asset.0) {
            return Err(StagingError::UnknownAsset(asset.0.clone()));
        }
        let entity_entry = self
            .scene
            .entities
            .iter_mut()
            .find(|e| &e.id == entity)
            .ok_or_else(|| StagingError::UnknownEntity(entity.0.clone()))?;
        entity_entry.components.retain(|c| c.kind != "AssetBinding");
        entity_entry.components.push(Component {
            kind: "AssetBinding".to_string(),
            data: serde_json::json!({ "asset": asset.0 }),
        });
        Ok(())
    }

    /// Stage a known asset for preview, validation and rights review.
    ///
    /// # Errors
    ///
    /// Returns [`StagingError::UnknownAsset`] when the asset was never
    /// imported or generated, and [`StagingError::AlreadyStaged`] when it is
    /// already staged.
    pub fn stage_asset(&mut self, asset: &AssetId) -> Result<(), StagingError> {
        let entry = self
            .assets
            .get(&asset.0)
            .ok_or_else(|| StagingError::UnknownAsset(asset.0.clone()))?;
        self.stage.stage(asset.clone(), entry.kind)
    }
}

/// A small deterministic FNV-1a hash used for stable asset IDs and terrain
/// fingerprints.
///
/// `std`'s default hasher is not guaranteed to be stable across Rust
/// versions, so asset IDs derived from it would not be reproducible; this
/// hash is.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_project::validate_scene;
    use std::path::PathBuf;

    /// A unique temp file to import, created under the process temp dir.
    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arcana-asset-staging-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join(name);
        std::fs::write(&path, b"asset bytes").expect("temp file");
        path
    }

    /// An empty scene named `main`.
    fn empty_scene() -> Scene {
        Scene {
            name: "main".to_string(),
            entities: Vec::new(),
        }
    }

    #[test]
    fn behavior_registry_inspect() {
        let mut registry = BehaviorRegistry::new();
        registry
            .register(
                "traffic",
                "Spawns and drives traffic.",
                vec!["density".to_string()],
            )
            .expect("register");
        assert!(registry.contains("traffic"));

        let listed = registry.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "traffic");

        let info = registry.inspect("traffic").expect("inspect");
        assert_eq!(info.description, "Spawns and drives traffic.");
        assert_eq!(info.parameters, vec!["density"]);

        assert!(matches!(
            registry.inspect("nope"),
            Err(StagingError::UnknownBehavior(_))
        ));
        assert!(matches!(
            registry.register("traffic", "again", vec![]),
            Err(StagingError::DuplicateBehavior(_))
        ));
        assert!(matches!(
            registry.register("", "empty", vec![]),
            Err(StagingError::EmptyBehaviorName)
        ));
    }

    #[test]
    fn place_prefab_and_bind_asset() {
        let mut placer = PrefabPlacer::new(empty_scene());
        let entity = EntityId("player".to_string());
        placer
            .place_prefab(&entity, "prefabs/player")
            .expect("place prefab");

        let path = temp_file("player.glb");
        let asset = placer.import_local(&path).expect("import local");
        assert_eq!(
            asset.0,
            format!("mesh/{:016x}", fnv1a(path.to_string_lossy().as_bytes()))
        );

        placer.bind_asset(&entity, &asset).expect("bind asset");

        let scene = placer.scene();
        let placed = scene
            .entities
            .iter()
            .find(|e| e.id == entity)
            .expect("entity placed");
        assert_eq!(placed.prefab.as_deref(), Some("prefabs/player"));
        let binding = placed
            .components
            .iter()
            .find(|c| c.kind == "AssetBinding")
            .expect("binding");
        assert_eq!(binding.data["asset"], serde_json::json!(asset.0));

        // The scene stays valid after placing and binding.
        assert!(validate_scene(scene).is_valid());

        // Binding an unknown asset or unknown entity is an error.
        assert!(matches!(
            placer.bind_asset(&entity, &AssetId("nope".to_string())),
            Err(StagingError::UnknownAsset(_))
        ));
        assert!(matches!(
            placer.bind_asset(&EntityId("ghost".to_string()), &asset),
            Err(StagingError::UnknownEntity(_))
        ));
    }

    #[test]
    fn generate_terrain_from_seed() {
        let mut placer = PrefabPlacer::new(empty_scene());
        let first = placer.generate_terrain(1234);
        let again = placer.generate_terrain(1234);
        assert_eq!(first, again, "same seed must produce the same terrain");
        assert_eq!(first.seed, 1234);

        let other = placer.generate_terrain(5678);
        assert_ne!(
            first, other,
            "different seeds must produce different terrain"
        );

        // Generated terrain is a known, staged asset.
        assert!(placer
            .assets()
            .any(|a| a.asset_id == first.asset_id && a.kind == AssetKind::Terrain));
        assert!(placer.stage().get(&first.asset_id).is_some());

        // The terrain can be bound to an entity.
        let entity = EntityId("ground".to_string());
        placer
            .place_prefab(&entity, "prefabs/terrain")
            .expect("place prefab");
        placer
            .bind_asset(&entity, &first.asset_id)
            .expect("bind terrain");
    }

    #[test]
    fn import_local_without_hosted_provider() {
        let mut placer = PrefabPlacer::new(empty_scene());
        assert!(placer.hosted_provider().is_none());

        let path = temp_file("hum.ogg");
        let asset = placer.import_local(&path).expect("import local");
        assert!(placer
            .assets()
            .any(|a| a.asset_id == asset && a.kind == AssetKind::Audio));

        // Hosted generation still needs a provider.
        assert!(matches!(
            placer.import_hosted(AssetKind::Audio, "hum"),
            Err(StagingError::NoHostedProvider)
        ));

        // With a provider configured, hosted generation works.
        placer.set_hosted_provider(HostedProvider {
            name: "mage-hosted".to_string(),
        });
        let hosted = placer
            .import_hosted(AssetKind::Material, "rust metal")
            .expect("import hosted");
        assert!(placer.assets().any(|a| a.asset_id == hosted
            && a.source
                == AssetSource::Hosted {
                    provider: "mage-hosted".to_string(),
                    prompt: "rust metal".to_string(),
                }));

        // Unknown extensions are rejected.
        let weird = temp_file("data.xyz");
        assert!(matches!(
            placer.import_local(&weird),
            Err(StagingError::UnrecognizedExtension { .. })
        ));
    }

    #[test]
    fn staged_asset_requires_approval_before_project() {
        let mut stage = AssetStage::new();
        let asset = AssetId("mesh/car".to_string());
        stage.stage(asset.clone(), AssetKind::Mesh).expect("stage");

        // Preview and validation move it through the pipeline...
        stage.preview(&asset).expect("preview");
        stage.validate(&asset).expect("validate");

        // ...but it is NOT in the project until approved.
        assert!(!stage.is_in_project(&asset));
        assert_eq!(stage.project_assets().count(), 0);

        // Approving without a rights decision is an error.
        assert!(matches!(
            stage.approve(&asset, RightsStatus::Unreviewed),
            Err(StagingError::RightsNotReviewed)
        ));

        // Approval with a rights decision puts it in the project.
        stage
            .approve(&asset, RightsStatus::PublicDomain)
            .expect("approve");
        assert!(stage.is_in_project(&asset));
        assert_eq!(stage.project_assets().count(), 1);
        assert_eq!(
            stage.get(&asset).expect("staged").rights,
            RightsStatus::PublicDomain
        );

        // Rejected assets never join the project.
        let rejected = AssetId("audio/hum".to_string());
        stage
            .stage(rejected.clone(), AssetKind::Audio)
            .expect("stage");
        stage.reject(&rejected).expect("reject");
        assert!(!stage.is_in_project(&rejected));

        // Out-of-order transitions are errors.
        assert!(matches!(
            stage.preview(&rejected),
            Err(StagingError::InvalidTransition { .. })
        ));
        assert!(matches!(
            stage.approve(&asset, RightsStatus::Original),
            Err(StagingError::InvalidTransition { .. })
        ));
    }
}
