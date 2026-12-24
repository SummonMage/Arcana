//! The Studio session — the integration layer that ties the editor's panels
//! (chat, scene viewport, object inspector, asset browser) to **one project
//! revision**, **one edit history**, and a **review-before-apply** flow.
//!
//! PLAN.md box 674: *"Connect chat, the scene viewport, object inspector and
//! asset browser to the same project revision. All four panels show one edit
//! history, affected objects, compile requirements and export compatibility
//! before applying proposals."*
//!
//! The scene and its revision are owned by a [`BridgeSession`] (the same
//! source of truth the MAGE chat drives); the single edit history is an
//! [`EditHistory`]. [`StudioSession::review`] computes affected objects,
//! compilation needs and the export verdict *without* mutating the scene;
//! [`StudioSession::apply`] reviews, then applies, then records the edit.
//! Undo/redo drive the bridge's scene snapshots, optional race, and edit history
//! together, and a redo re-applies the stored change at the current revision.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use arcana_mage_bridge::{
    BridgeError, BridgeSession, ChangeProposal, ProposalPreview, ToolRequest, TOOL_ADD_ENTITY,
    TOOL_SET_SCENE,
};
use arcana_project::{
    load_project, project_file, validate_race, validate_scene, Entity, Manifest, PlayerController,
    ProjectError, Race, Scene, WalkablePlatform, MAIN_SCENE, PROJECT_MANIFEST, RACE_FILE,
};
use arcana_runtime::scene::parse_transform;
use arcana_storage::{validate_asset_inventory, AssetRecord};
use serde_json::{json, Value};

use crate::edit_history::{Edit, EditHistory, EditSource};

mod content;
mod sculta;
mod terrain;
use crate::proposals::ProposalReview;
pub use content::GeneratedModels;
pub use sculta::{create_model_mesh, refine_model_mesh, SeedMesh};

/// Validated candidate and its in-memory assets for the review viewport.
pub struct PreparedProposal {
    pub preview: ProposalPreview,
    pub scene: Scene,
    pub generated_models: GeneratedModels,
    /// Prepared visual bake for the final candidate's terrain reference, if
    /// the proposal generated it. Existing references still use project files.
    pub terrain_bytes: Option<Vec<u8>>,
}

/// Errors a [`StudioSession`] operation can return.
#[derive(Debug, thiserror::Error)]
pub enum StudioError {
    /// The project could not be loaded from disk.
    #[error("project load failed: {0}")]
    Project(#[from] ProjectError),
    /// The bridge rejected the operation (stale proposal, invalid change, …).
    #[error("bridge error: {0}")]
    Bridge(#[from] BridgeError),
    /// No scene has been set yet; seed one with [`StudioSession::from_project`]
    /// or [`StudioSession::set_scene`].
    #[error("no scene; set a scene before reviewing or applying proposals")]
    NoScene,
    /// A candidate scene and race fail project validation.
    #[error("invalid project: {0}")]
    Validation(String),
    #[error("Position and rotation are locked for {0}.")]
    PoseLocked(String),
    /// Tracked asset metadata could not be safely read or validated.
    #[error("invalid asset inventory: {0}")]
    Assets(String),
    /// The session is not attached to a project on disk.
    #[error("no project path; open a project before saving")]
    NoProject,
    /// The scene, race or entry-scene selection changed on disk.
    #[error("project changed on disk; reopen it before saving")]
    DiskConflict,
    /// Writing the project reached an operating system error.
    #[error("project I/O failed: {0}")]
    Io(#[from] io::Error),
    /// Both a save and its rollback failed; the original scene backup is retained.
    #[error("save failed ({write}); rollback failed ({rollback}); original scene: {backup}")]
    Rollback {
        write: io::Error,
        rollback: io::Error,
        backup: PathBuf,
    },
}

#[derive(Debug)]
struct ProjectScene {
    root: PathBuf,
    name: String,
    relative_path: String,
    disk_scene: String,
    disk_race: Option<String>,
    assets: Vec<AssetRecord>,
}

/// A change recorded by [`StudioSession::apply`], kept so a redo can re-apply
/// it at the current revision.
#[derive(Debug)]
struct AppliedChange {
    proposal: ChangeProposal,
    race_before: Option<Race>,
    race_after: Option<Race>,
}

/// The outcome of [`StudioSession::apply`]: the pre-apply review (affected
/// objects, compilation needs, export compatibility), the recorded edit, and
/// the revision the change landed on.
#[derive(Debug, Clone)]
pub struct ApplyReport {
    /// The review computed *before* the scene mutated.
    pub review: ProposalReview,
    /// The edit recorded in the single edit history.
    pub edit: Edit,
    /// The project revision after the change was applied.
    pub revision: u64,
}

/// One project revision, one edit history, review before apply.
///
/// Every panel reads [`StudioSession::revision`], [`StudioSession::scene`],
/// [`StudioSession::history`] and [`StudioSession::affected_objects`], so they
/// can never disagree about the current state.
#[derive(Debug, Default, bevy::prelude::Resource)]
pub struct StudioSession {
    bridge: BridgeSession,
    race: Option<Race>,
    history: EditHistory,
    project: Option<ProjectScene>,
    /// Applied changes, in order. The bridge's undo stack restores scene
    /// snapshots but cannot redo; this log lets a redo re-apply a change at
    /// the current revision. Kept in lockstep with the bridge undo stack and
    /// the edit history by construction.
    applied: Vec<AppliedChange>,
    /// Changes that have been undone and are available for redo.
    redoable: Vec<AppliedChange>,
}

impl StudioSession {
    pub fn require_sculta() -> Result<(), StudioError> {
        sculta::require()
    }
    /// An empty session with no scene. Seed one with [`Self::from_project`] or
    /// [`Self::set_scene`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Load a project from disk and seed the session's scene from it.
    ///
    /// Seeding uses the bridge's direct tools (which do not push undo
    /// snapshots), so the session starts clean: the project's entities are
    /// present, the edit history is empty, and there is nothing to undo.
    pub fn from_project(project_dir: &Path) -> Result<Self, StudioError> {
        let root = project_dir.canonicalize()?;
        let project = load_project(&root)?;
        if !project.errors.is_empty() {
            return Err(StudioError::Validation(project.errors.join("; ")));
        }
        let disk_scene = fs::read_to_string(&project.scene_path)?;
        let disk_race = read_optional_text(&project_file(&root, RACE_FILE)?)?;
        if Scene::from_json(&disk_scene)? != project.scene
            || disk_race.as_deref().map(Race::from_json).transpose()? != project.race
        {
            return Err(StudioError::DiskConflict);
        }
        let mut session = Self::from_scene(&project.scene)?;
        let relative_path = if project.manifest.entry_scene.trim().is_empty() {
            MAIN_SCENE.to_string()
        } else {
            project.manifest.entry_scene
        };
        let assets = read_asset_inventory(&root)?;
        session.race = project.race;
        session.project = Some(ProjectScene {
            root,
            name: project.manifest.project.0,
            relative_path,
            disk_scene,
            disk_race,
            assets,
        });
        Ok(session)
    }

    /// Seed an untitled session with a scene, without adding undo history.
    pub fn from_scene(scene: &Scene) -> Result<Self, StudioError> {
        validate_candidate(scene, None)?;
        let mut session = Self::new();
        session.set_scene(&scene.name)?;
        for entity in &scene.entities {
            let components: Vec<Value> = entity
                .components
                .iter()
                .map(|c| json!({ "kind": c.kind, "data": c.data }))
                .collect();
            let args = json!({
                "id": entity.id.0,
                "prefab": entity.prefab,
                "components": components,
            });
            session
                .bridge
                .try_apply(&ToolRequest::new(TOOL_ADD_ENTITY, args))?;
        }
        Ok(session)
    }

    /// Create an empty scene with the given name (bridge tool, no undo
    /// snapshot), replacing any current scene and clearing its race and history.
    pub fn set_scene(&mut self, name: &str) -> Result<u64, StudioError> {
        self.bridge
            .try_apply(&ToolRequest::new(TOOL_SET_SCENE, json!({ "name": name })))?;
        self.race = None;
        self.history.clear();
        self.applied.clear();
        self.redoable.clear();
        Ok(self.bridge.revision())
    }

    /// The single project revision every panel reads.
    pub fn revision(&self) -> u64 {
        self.bridge.revision()
    }

    /// The current scene, if one has been set.
    pub fn scene(&self) -> Option<&Scene> {
        self.bridge.scene()
    }

    /// The manifest's project name, or no name for an untitled scene.
    pub fn project_name(&self) -> Option<&str> {
        self.project.as_ref().map(|project| project.name.as_str())
    }

    /// The canonical root of the project, or `None` for an untitled scene.
    pub fn project_root(&self) -> Option<&Path> {
        self.project.as_ref().map(|project| project.root.as_path())
    }

    pub fn replace_project(&mut self, mut next: Self) {
        next.bridge.advance_past(self.revision());
        *self = next;
    }

    /// Attach an untitled scene to a new, empty project folder without
    /// resetting its revision or undo history.
    pub fn save_new_project(&mut self, root: &Path) -> Result<(), StudioError> {
        use arcana_project::{ProjectId, Version};

        if self.project.is_some() {
            return Err(StudioError::Validation(
                "project already has a folder".into(),
            ));
        }
        let scene = self.scene().ok_or(StudioError::NoScene)?;
        validate_candidate(scene, self.race.as_ref())?;
        let disk_scene = scene.to_json()?;
        let disk_race = self.race.as_ref().map(Race::to_json).transpose()?;
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        if root.read_dir()?.next().transpose()?.is_some() {
            return Err(StudioError::Validation(
                "choose a new or empty folder for the project".into(),
            ));
        }
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| StudioError::Validation("project folder needs a name".into()))?
            .to_owned();
        let manifest = Manifest {
            project: ProjectId(name.clone()),
            format: Version {
                major: 1,
                minor: 0,
                patch: 0,
            },
            engine: Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
            entry_scene: MAIN_SCENE.into(),
            bevy: Some("0.15".into()),
            license: None,
        };
        let manifest = manifest.to_toml()?;
        let scene_path = root.join(MAIN_SCENE);
        let race_path = root.join(RACE_FILE);
        let scene_dir = scene_path.parent().expect("main scene has a directory");
        fs::create_dir(scene_dir)?;
        let mut written = Vec::new();
        let mut write_new = |path: &Path, data: &str| -> io::Result<()> {
            let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
            written.push(path.to_owned());
            file.write_all(data.as_bytes())?;
            file.sync_all()
        };
        let result = (|| {
            write_new(&scene_path, &disk_scene)?;
            if let Some(race) = &disk_race {
                write_new(&race_path, race)?;
            }
            write_new(&root.join(PROJECT_MANIFEST), &manifest)
        })();
        if let Err(error) = result {
            for path in written.into_iter().rev() {
                let _ = fs::remove_file(path);
            }
            let _ = fs::remove_dir(scene_dir);
            return Err(error.into());
        }
        self.project = Some(ProjectScene {
            root,
            name,
            relative_path: MAIN_SCENE.into(),
            disk_scene,
            disk_race,
            assets: Vec::new(),
        });
        Ok(())
    }

    /// Absolute path of the open scene document, when backed by a project.
    pub fn scene_path(&self) -> Option<std::path::PathBuf> {
        self.project
            .as_ref()
            .map(|project| project.root.join(&project.relative_path))
    }

    /// The current race, including unsaved changes.
    pub fn race(&self) -> Option<&Race> {
        self.race.as_ref()
    }

    /// Read the scene a fresh proposal would produce, without applying it.
    pub fn candidate_scene(&self, proposal: &ChangeProposal) -> Result<Scene, StudioError> {
        let before = self.bridge.scene().ok_or(StudioError::NoScene)?;
        let candidate = self.bridge.candidate_scene(proposal)?;
        validate_locked_poses(before, &candidate)?;
        Ok(candidate)
    }

    fn validated_proposal_scene(
        &self,
        proposal: &ChangeProposal,
        race: Option<&Race>,
    ) -> Result<Scene, StudioError> {
        let candidate = self.candidate_scene(proposal)?;
        validate_candidate(&candidate, race)?;
        Ok(candidate)
    }

    /// Tracked asset metadata, ordered by stable asset ID.
    pub fn assets(&self) -> &[AssetRecord] {
        self.project.as_ref().map_or(&[], |project| &project.assets)
    }

    /// Refresh the browser after tracked records are imported or edited on disk.
    pub fn refresh_assets(&mut self) -> Result<(), StudioError> {
        let project = self.project.as_mut().ok_or(StudioError::NoProject)?;
        project.assets = read_asset_inventory(&project.root)?;
        Ok(())
    }

    /// The single edit history (manual and generated changes together).
    pub fn history(&self) -> &EditHistory {
        &self.history
    }

    /// The affected objects recorded in the edit history.
    pub fn affected_objects(&self) -> Vec<String> {
        self.history.affected_objects()
    }

    /// Review a proposal **without** applying it: affected objects,
    /// compilation needs and the export verdict, computed against the current
    /// scene. This is what the panels show before a proposal is applied.
    pub fn review(&self, proposal: &ChangeProposal) -> Result<ProposalReview, StudioError> {
        let scene = self.bridge.scene().ok_or(StudioError::NoScene)?;
        self.candidate_scene(proposal)?;
        Ok(ProposalReview::preview(proposal, scene))
    }

    /// Return the typed pre-commit diff and validate the resulting project scene.
    pub fn preview(&self, proposal: ChangeProposal) -> Result<ProposalPreview, StudioError> {
        self.preview_with_race(proposal, None)
    }

    /// Validate and preview both parts without changing memory or disk.
    /// An empty scene proposal is valid for race-only edits. Dropping the
    /// proposal and race update discards the preview without a session change.
    pub fn preview_with_race(
        &self,
        proposal: ChangeProposal,
        race_update: Option<Option<Race>>,
    ) -> Result<ProposalPreview, StudioError> {
        self.preview_with_assets(proposal, race_update)
            .map(|(preview, _)| preview)
    }

    pub fn preview_with_assets(
        &self,
        proposal: ChangeProposal,
        race_update: Option<Option<Race>>,
    ) -> Result<(ProposalPreview, GeneratedModels), StudioError> {
        let prepared = self.prepare_preview(proposal, race_update)?;
        Ok((prepared.preview, prepared.generated_models))
    }

    /// Prepare a candidate's visual assets without writing them to the project.
    pub fn prepare_preview(
        &self,
        proposal: ChangeProposal,
        race_update: Option<Option<Race>>,
    ) -> Result<PreparedProposal, StudioError> {
        self.candidate_scene(&proposal)?;
        let models = self.preview_generated_models(&proposal)?;
        self.prepare_preview_with_models(proposal, race_update, models)
    }

    /// Stage the exact Sculta bytes that were rendered and reviewed in chat.
    pub fn prepare_preview_with_models(
        &self,
        proposal: ChangeProposal,
        race_update: Option<Option<Race>>,
        models: GeneratedModels,
    ) -> Result<PreparedProposal, StudioError> {
        let race = race_update.as_ref().unwrap_or(&self.race);
        let scene = self.validated_proposal_scene(&proposal, race.as_ref())?;
        Self::validate_reviewed_models(&proposal, &models)?;
        self.validate_generated_model_ids(&models)?;
        let terrains = self.prepare_authored_changes(&proposal, false)?;
        let terrain_bytes = scene.terrain()?.and_then(|reference| {
            terrains
                .into_iter()
                .rev()
                .find(|prepared| prepared.path == reference.path)
                .map(|prepared| prepared.bytes)
        });
        self.validate_model_references(&models, &scene)?;
        let mut preview = self.bridge.propose_change(proposal)?;
        describe_race_change(&mut preview, &self.race, race);
        Ok(PreparedProposal {
            preview,
            scene,
            generated_models: models,
            terrain_bytes,
        })
    }

    /// Save the validated scene and race using synced, same-directory staging.
    /// Refuse external edits to either file or a different manifest entry scene.
    ///
    /// Each replacement is atomic, but the pair isn't a filesystem transaction:
    /// concurrent readers can see a mixed pair, and an interruption or crash
    /// between updates can leave a mixed pair or staging files. Conflict checks
    /// are optimistic; external writers aren't locked out after a check.
    pub fn save(&mut self) -> Result<(), StudioError> {
        let project = self.project.as_mut().ok_or(StudioError::NoProject)?;
        let scene = self.bridge.scene().ok_or(StudioError::NoScene)?;
        let (scene_path, race_path) = project.check_disk()?;
        validate_candidate(scene, self.race.as_ref())?;

        let scene_contents = if &Scene::from_json(&project.disk_scene)? == scene {
            None
        } else {
            Some(scene.to_json()? + "\n")
        };
        let disk_race = project
            .disk_race
            .as_deref()
            .map(Race::from_json)
            .transpose()?;
        let race_contents = if disk_race == self.race {
            None
        } else {
            Some(
                self.race
                    .as_ref()
                    .map(|race| race.to_json().map(|json| json + "\n"))
                    .transpose()?,
            )
        };

        let mut scene_write = scene_contents
            .as_deref()
            .map(|contents| StagedFile::new(&scene_path, Some(&project.disk_scene), contents))
            .transpose()?;
        let mut race_write = race_contents
            .as_ref()
            .map(|contents| {
                contents
                    .as_deref()
                    .map_or(Ok(RaceWrite::Remove), |contents| {
                        StagedFile::new(&race_path, project.disk_race.as_deref(), contents)
                            .map(RaceWrite::Replace)
                    })
            })
            .transpose()?;
        let mut scene_backup = if scene_write.is_some() && race_write.is_some() {
            Some(StagedFile::new(
                &scene_path,
                Some(&project.disk_scene),
                &project.disk_scene,
            )?)
        } else {
            None
        };

        // Stage both serialized files (and rollback) before affecting either live path.
        project.check_disk()?;
        commit_files(
            &scene_path,
            &race_path,
            scene_write.as_mut(),
            race_write.as_mut(),
            scene_backup.as_mut(),
        )?;
        if let Some(contents) = scene_contents {
            project.disk_scene = contents;
        }
        if let Some(contents) = race_contents {
            project.disk_race = contents;
        }
        Ok(())
    }

    /// Apply a proposal after reviewing it.
    ///
    /// The review (affected objects, compilation needs, export compatibility)
    /// is computed first; the change is then validated and applied through the
    /// bridge (which bumps the revision and pushes an undo snapshot); finally
    /// the edit is recorded in the single edit history. Any previous redo log
    /// is cleared, since the project state has moved on.
    pub fn apply(
        &mut self,
        proposal: ChangeProposal,
        source: EditSource,
    ) -> Result<ApplyReport, StudioError> {
        self.apply_with_race(proposal, source, None)
    }

    /// Apply a scene proposal and an optional race update as one edit.
    /// `None` leaves the race unchanged, `Some(None)` removes it and
    /// `Some(Some(race))` sets it.
    pub fn apply_with_race(
        &mut self,
        proposal: ChangeProposal,
        source: EditSource,
        race_update: Option<Option<Race>>,
    ) -> Result<ApplyReport, StudioError> {
        self.apply_inner(proposal, source, race_update, None)
    }

    /// Apply the exact Sculta bytes shown in the reviewed preview.
    pub fn apply_reviewed_models(
        &mut self,
        proposal: ChangeProposal,
        source: EditSource,
        race_update: Option<Option<Race>>,
        models: GeneratedModels,
    ) -> Result<ApplyReport, StudioError> {
        self.apply_inner(proposal, source, race_update, Some(models))
    }

    fn apply_inner(
        &mut self,
        proposal: ChangeProposal,
        source: EditSource,
        race_update: Option<Option<Race>>,
        reviewed: Option<GeneratedModels>,
    ) -> Result<ApplyReport, StudioError> {
        let scene = self.bridge.scene().ok_or(StudioError::NoScene)?;
        let mut review = ProposalReview::preview(&proposal, scene);
        let race_after = race_update.unwrap_or_else(|| self.race.clone());
        let candidate = self.validated_proposal_scene(&proposal, race_after.as_ref())?;
        let models = if let Some(reviewed) = reviewed {
            Self::validate_reviewed_models(&proposal, &reviewed)?;
            reviewed
        } else {
            self.preview_generated_models(&proposal)?
        };
        self.validate_model_references(&models, &candidate)?;
        self.prepare_authored_changes(&proposal, true)?;
        self.install_generated_models(models)?;
        if race_after != self.race {
            review.affected_objects.push(RACE_FILE.to_owned());
            review.affected_objects.sort();
            review.affected_objects.dedup();
        }
        let mut preview = self.bridge.apply_project_proposal(proposal.clone())?;
        describe_race_change(&mut preview, &self.race, &race_after);
        let race_before = std::mem::replace(&mut self.race, race_after.clone());

        // Record in the single edit history.
        let edit = self.history.push(
            source,
            preview.summary.clone(),
            review.affected_objects.clone(),
        );

        let revision = self.bridge.revision();
        self.applied.push(AppliedChange {
            proposal,
            race_before,
            race_after,
        });
        self.redoable.clear();

        Ok(ApplyReport {
            review,
            edit,
            revision,
        })
    }

    /// Undo the most recent applied change: restore the scene and race
    /// together, and pop the edit history. Returns `None` when nothing was applied.
    pub fn undo(&mut self) -> Result<Option<Edit>, StudioError> {
        if self.applied.is_empty() {
            return Ok(None);
        }
        // Restore the scene first; if the bridge has nothing to undo the logs
        // are already empty, so this cannot desync them.
        self.bridge.undo_last()?;
        let change = self.applied.pop().expect("checked non-empty");
        self.race = change.race_before.clone();
        let edit = self.history.undo();
        self.redoable.push(change);
        Ok(edit)
    }

    /// Redo the most recently undone change by re-applying it at the current
    /// revision (undo advanced the revision, so the stored proposal is
    /// re-authored to stay fresh). Returns `None` when nothing is redoable.
    pub fn redo(&mut self) -> Result<Option<Edit>, StudioError> {
        let Some(change) = self.redoable.last() else {
            return Ok(None);
        };
        let proposal = ChangeProposal::new(
            change.proposal.id.clone(),
            self.bridge.revision(),
            change.proposal.changes.clone(),
        );
        self.validated_proposal_scene(&proposal, change.race_after.as_ref())?;
        self.prepare_authored_changes(&proposal, true)?;
        self.bridge.apply_project_proposal(proposal.clone())?;
        let change = self.redoable.pop().expect("checked non-empty");
        self.race = change.race_after.clone();
        let edit = self.history.redo();
        self.applied.push(AppliedChange { proposal, ..change });
        Ok(edit)
    }
}

fn describe_race_change(
    preview: &mut ProposalPreview,
    before: &Option<Race>,
    after: &Option<Race>,
) {
    if before != after {
        let action = match (before, after) {
            (None, Some(_)) => "add",
            (Some(_), Some(_)) => "update",
            (Some(_), None) => "remove",
            (None, None) => unreachable!("checked for a difference"),
        };
        preview.summary.push_str(&format!("; {action} {RACE_FILE}"));
    }
}

fn read_asset_inventory(project_root: &Path) -> Result<Vec<AssetRecord>, StudioError> {
    let asset_root = project_root.join("assets");
    match fs::symlink_metadata(&asset_root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
        Ok(meta) if !meta.is_dir() => {
            return Err(StudioError::Assets(format!(
                "{} is not an asset directory",
                asset_root.display()
            )));
        }
        Ok(_) => {}
    }
    let mut directories = vec![asset_root];
    let mut assets: Vec<AssetRecord> = Vec::new();
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                directories.push(entry.path());
            } else if entry.file_name().to_string_lossy().ends_with(".asset.json") {
                let path = entry.path();
                if !kind.is_file() {
                    return Err(StudioError::Assets(format!(
                        "{} is not a regular file",
                        path.display()
                    )));
                }
                let contents = fs::read_to_string(&path)?;
                assets
                    .push(serde_json::from_str(&contents).map_err(|err| {
                        StudioError::Assets(format!("{}: {err}", path.display()))
                    })?);
            }
        }
    }
    assets.sort_by(|a, b| a.id.cmp(&b.id));
    validate_asset_inventory(&assets).map_err(|err| StudioError::Assets(err.to_string()))?;
    Ok(assets)
}

/// Compare authored anchors, rather than raw component JSON, so changes such as
/// scale and avatar appearance do not change the pose. Rotation quaternions q
/// and -q represent the same orientation.
pub fn validate_locked_poses(before: &Scene, after: &Scene) -> Result<(), StudioError> {
    fn transform_data(entity: &Entity) -> Option<&Value> {
        entity
            .components
            .iter()
            .find(|component| component.kind == "Transform")
            .map(|component| &component.data)
    }
    fn same_transform(before: &Entity, after: &Entity) -> bool {
        let (before, after) = (transform_data(before), transform_data(after));
        if before == after {
            return true;
        }
        // A missing Transform is an identity pose in the runtime.
        let parsed =
            |data: Option<&Value>| data.map_or_else(|| Some(Default::default()), parse_transform);
        match (parsed(before), parsed(after)) {
            (Some(before), Some(after)) => {
                before.translation == after.translation
                    && (before.rotation == after.rotation || before.rotation == -after.rotation)
            }
            _ => false,
        }
    }

    let previous: BTreeMap<&str, &Entity> = before
        .entities
        .iter()
        .map(|entity| (entity.id.0.as_str(), entity))
        .collect();
    for entity in &after.entities {
        if let Some(previous) = previous.get(entity.id.0.as_str()) {
            if !same_transform(previous, entity)
                || PlayerController::from_entity(previous).map(|controller| controller.spawn)
                    != PlayerController::from_entity(entity).map(|controller| controller.spawn)
                || WalkablePlatform::from_entity(previous).map(|platform| platform.top)
                    != WalkablePlatform::from_entity(entity).map(|platform| platform.top)
            {
                return Err(StudioError::PoseLocked(entity.id.0.clone()));
            }
        }
    }
    let player_spawn = |scene: &Scene| {
        scene
            .entities
            .iter()
            .find_map(PlayerController::from_entity)
            .map(|player| player.spawn)
    };
    if let (Some(before), Some(after)) = (player_spawn(before), player_spawn(after)) {
        if before != after {
            return Err(StudioError::PoseLocked("the player".into()));
        }
    }
    if let (Some(before), Some(after)) = (before.terrain()?, after.terrain()?) {
        if before.origin != after.origin {
            return Err(StudioError::PoseLocked("the terrain".into()));
        }
    }
    Ok(())
}

/// Validate an in-memory scene and race without modifying the project.
pub fn validate_candidate(scene: &Scene, race: Option<&Race>) -> Result<(), StudioError> {
    let mut issues = validate_scene(scene).issues;
    if let Some(race) = race {
        issues.extend(validate_race(race, scene).issues);
        if scene
            .entities
            .iter()
            .any(|entity| arcana_project::PlayerController::from_entity(entity).is_some())
            && arcana_runtime::race::resolve_checkpoint_positions(race, scene).len()
                != race.checkpoints.len()
        {
            return Err(StudioError::Validation(
                "Each walking race checkpoint needs a valid Transform".into(),
            ));
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(StudioError::Validation(
            issues
                .into_iter()
                .map(|issue| match issue.path {
                    Some(path) => format!("{path}: {}", issue.message),
                    None => issue.message,
                })
                .collect::<Vec<_>>()
                .join("; "),
        ))
    }
}

fn read_optional_text(path: &Path) -> Result<Option<String>, StudioError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(fs::read_to_string(path)?)),
        Ok(_) => Err(StudioError::DiskConflict),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl ProjectScene {
    fn check_disk(&self) -> Result<(PathBuf, PathBuf), StudioError> {
        let manifest = project_file(&self.root, PROJECT_MANIFEST)?;
        let manifest = Manifest::from_toml(&fs::read_to_string(manifest)?)?;
        let relative = if manifest.entry_scene.trim().is_empty() {
            MAIN_SCENE
        } else {
            &manifest.entry_scene
        };
        if relative != self.relative_path {
            return Err(StudioError::DiskConflict);
        }
        let scene = project_file(&self.root, relative)?;
        let race = project_file(&self.root, RACE_FILE)?;
        if scene == race
            || read_optional_text(&scene)?.as_deref() != Some(&self.disk_scene)
            || read_optional_text(&race)? != self.disk_race
        {
            return Err(StudioError::DiskConflict);
        }
        Ok((scene, race))
    }
}

struct StagedFile(Option<PathBuf>);

impl StagedFile {
    fn new(path: &Path, original: Option<&str>, contents: &str) -> Result<Self, StudioError> {
        Self::from_bytes(path, original.is_some(), contents.as_bytes())
    }

    fn from_bytes(
        path: &Path,
        preserve_permissions: bool,
        contents: &[u8],
    ) -> Result<Self, StudioError> {
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let parent = path.parent().expect("project_file returned a child path");
        let (mut file, staged) = loop {
            let nonce = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let temp = parent.join(format!(".arcana-edit-{}-{nonce}.tmp", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&temp) {
                Ok(file) => break (file, Self(Some(temp))),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        };
        let result = (|| -> io::Result<()> {
            if preserve_permissions {
                file.set_permissions(fs::metadata(path)?.permissions())?;
            }
            file.write_all(contents)?;
            file.sync_all()
        })();
        drop(file);
        result?;
        Ok(staged)
    }

    fn replace(&mut self, destination: &Path) -> io::Result<()> {
        fs::rename(
            self.0.as_ref().expect("staged file already used"),
            destination,
        )?;
        self.0 = None;
        Ok(())
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

enum RaceWrite {
    Remove,
    Replace(StagedFile),
}

fn commit_files(
    scene_path: &Path,
    race_path: &Path,
    scene: Option<&mut StagedFile>,
    race: Option<&mut RaceWrite>,
    backup: Option<&mut StagedFile>,
) -> Result<(), StudioError> {
    if let Some(scene) = scene {
        scene.replace(scene_path)?;
    }
    let outcome = match race {
        Some(RaceWrite::Remove) => fs::remove_file(race_path),
        Some(RaceWrite::Replace(staged)) => staged.replace(race_path),
        None => Ok(()),
    };
    if let Err(write) = outcome {
        if let Some(backup) = backup {
            if let Err(rollback) = backup.replace(scene_path) {
                return Err(StudioError::Rollback {
                    write,
                    rollback,
                    backup: backup.0.take().expect("failed replacement retains backup"),
                });
            }
        }
        return Err(write.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_mage_bridge::{Change, ChangeProposal};
    use arcana_project::{Entity, EntityId};

    use crate::proposals::component;

    fn seeded_session() -> StudioSession {
        let mut session = StudioSession::new();
        session.set_scene("main").expect("set scene");
        session
    }

    fn add_component_proposal(id: &str, revision: u64) -> ChangeProposal {
        ChangeProposal::new(
            format!("proposal-{id}"),
            revision,
            vec![Change::AddEntity {
                entity: Entity {
                    id: EntityId(id.to_string()),
                    prefab: None,
                    components: vec![component("Transform", json!({}))],
                },
            }],
        )
    }

    #[test]
    fn scene_replacement_invalidates_both_history_stacks_only_on_success() {
        let mut session = seeded_session();
        for id in ["first", "second"] {
            let proposal = add_component_proposal(id, session.revision());
            session.apply(proposal, EditSource::Generated).unwrap();
        }
        session.undo().unwrap();
        let revision = session.revision();
        assert!(session.set_scene(" ").is_err());
        assert_eq!(session.revision(), revision);
        assert_eq!(session.history().len(), 1);
        assert!(session.redo().unwrap().is_some());
        session.undo().unwrap();

        assert!(session.set_scene("next").unwrap() > revision);
        assert!(session.history().is_empty());
        assert!(session.undo().unwrap().is_none());
        assert!(session.redo().unwrap().is_none());
        assert_eq!(session.scene().unwrap().name, "next");
        assert!(session.scene().unwrap().entities.is_empty());
    }

    #[test]
    fn existing_pose_is_locked_in_review_preview_and_apply() {
        let mut session = seeded_session();
        let prop = EntityId("prop".into());
        let player = EntityId("player".into());
        let transform = component("Transform", json!({"translation":[1,2,3]}));
        let controller = component(
            "PlayerController",
            json!({"spawn":[4,0,6],"size":1,"speed":4}),
        );
        let seed = ChangeProposal::new(
            "initial placement",
            session.revision(),
            vec![
                Change::AddEntity {
                    entity: Entity {
                        id: prop.clone(),
                        prefab: None,
                        components: vec![transform],
                    },
                },
                Change::AddEntity {
                    entity: Entity {
                        id: player.clone(),
                        prefab: None,
                        components: vec![controller],
                    },
                },
            ],
        );
        session.apply(seed, EditSource::Manual).unwrap();
        let revision = session.revision();
        for change in [
            Change::SetComponent {
                entity: prop.clone(),
                component: component("Transform", json!({"translation":[9,2,3]})),
            },
            Change::SetComponent {
                entity: prop.clone(),
                component: component(
                    "Transform",
                    json!({"translation":[1,2,3],"rotation":[0,1,0,0]}),
                ),
            },
            Change::SetComponent {
                entity: player.clone(),
                component: component(
                    "PlayerController",
                    json!({"spawn":[4,0,9],"size":1,"speed":4}),
                ),
            },
        ] {
            let proposal = ChangeProposal::new("forbidden pose", revision, vec![change]);
            assert!(matches!(
                session.review(&proposal),
                Err(StudioError::PoseLocked(_))
            ));
            assert!(matches!(
                session.preview(proposal.clone()),
                Err(StudioError::PoseLocked(_))
            ));
            assert!(matches!(
                session.apply(proposal, EditSource::Generated),
                Err(StudioError::PoseLocked(_))
            ));
            assert_eq!(session.revision(), revision);
        }
        let resize = ChangeProposal::new(
            "resize",
            revision,
            vec![
                Change::SetComponent {
                    entity: prop,
                    component: component(
                        "Transform",
                        json!({"translation":[1,2,3],"rotation":[0,0,0,-1],"scale":[2,2,2]}),
                    ),
                },
                Change::SetComponent {
                    entity: player,
                    component: component(
                        "PlayerController",
                        json!({"spawn":[4,0,6],"size":2,"speed":4}),
                    ),
                },
            ],
        );
        session.apply(resize, EditSource::Manual).unwrap();
        session.undo().unwrap().unwrap();
        session.redo().unwrap().unwrap();
    }

    #[test]
    fn one_revision_shared_by_review_and_apply() {
        let mut session = seeded_session();
        let before = session.revision();
        let proposal = add_component_proposal("hero", before);
        let report = session
            .apply(proposal, EditSource::Generated)
            .expect("apply");
        assert_eq!(report.revision, session.revision());
        assert!(session.revision() > before, "apply advances the revision");
    }

    #[test]
    fn review_computes_affected_objects_before_applying() {
        let mut session = seeded_session();
        let proposal = add_component_proposal("hero", session.revision());
        // Review does not mutate.
        let review = session.review(&proposal).expect("review");
        assert!(
            review.affected_objects.contains(&"hero".to_string()),
            "affected objects must name the added entity: {:?}",
            review.affected_objects
        );
        let revision_before = session.revision();
        assert!(session.scene().unwrap().entities.is_empty());
        assert_eq!(
            session.revision(),
            revision_before,
            "review is side-effect free"
        );

        // Applying records the same affected objects in the single history.
        let report = session
            .apply(proposal, EditSource::Generated)
            .expect("apply");
        assert_eq!(report.review.affected_objects, review.affected_objects);
        assert_eq!(session.history().len(), 1);
        assert_eq!(session.affected_objects(), review.affected_objects);
    }

    #[test]
    fn apply_records_one_edit_history_entry() {
        let mut session = seeded_session();
        let p1 = add_component_proposal("a", session.revision());
        session.apply(p1, EditSource::Manual).expect("apply 1");
        let p2 = add_component_proposal("b", session.revision());
        session.apply(p2, EditSource::Generated).expect("apply 2");
        // One history, both edits, manual and generated together.
        assert_eq!(session.history().len(), 2);
        let entries: Vec<String> = session.history().affected_objects().into_iter().collect();
        assert!(entries.contains(&"a".to_string()));
        assert!(entries.contains(&"b".to_string()));
    }

    #[test]
    fn undo_restores_scene_and_pops_history() {
        let mut session = seeded_session();
        let proposal = add_component_proposal("hero", session.revision());
        session.apply(proposal, EditSource::Manual).expect("apply");
        assert_eq!(session.scene().unwrap().entities.len(), 1);

        let edit = session.undo().expect("undo ok").expect("an edit");
        assert!(edit.summary.contains("hero"), "edit names the change");
        assert!(
            session.scene().unwrap().entities.is_empty(),
            "undo restores the scene"
        );
        assert_eq!(session.history().len(), 0, "undo pops the history");
        assert!(session.undo().unwrap().is_none(), "nothing left to undo");
    }

    #[test]
    fn redo_reapplies_at_the_current_revision() {
        let mut session = seeded_session();
        let proposal = add_component_proposal("hero", session.revision());
        session.apply(proposal, EditSource::Manual).expect("apply");
        session.undo().expect("undo").expect("an edit");
        assert!(session.scene().unwrap().entities.is_empty());

        let edit = session.redo().expect("redo ok").expect("an edit");
        assert_eq!(
            session.scene().unwrap().entities.len(),
            1,
            "redo restores the entity"
        );
        assert_eq!(
            session.history().len(),
            1,
            "redo restores the history entry"
        );
        assert!(session.redo().unwrap().is_none(), "nothing left to redo");
        let _ = edit;
    }

    #[test]
    fn apply_clears_the_redo_log() {
        let mut session = seeded_session();
        let p1 = add_component_proposal("a", session.revision());
        session.apply(p1, EditSource::Manual).expect("apply 1");
        session.undo().expect("undo").expect("an edit");
        // A fresh apply after an undo clears the redo log.
        let p2 = add_component_proposal("b", session.revision());
        session.apply(p2, EditSource::Manual).expect("apply 2");
        assert!(
            session.redo().unwrap().is_none(),
            "redo log cleared by apply"
        );
    }

    #[test]
    fn review_without_a_scene_errors() {
        let session = StudioSession::new();
        let proposal = ChangeProposal::new("p", 0, vec![]);
        assert!(matches!(
            session.review(&proposal),
            Err(StudioError::NoScene)
        ));
    }

    #[test]
    fn from_project_seeds_clean() {
        let dir =
            std::env::temp_dir().join(format!("studio-session-fixture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_minimal_project(&dir);
        let mut session = StudioSession::from_project(&dir).expect("load project");
        assert!(session.scene().is_some(), "scene seeded");
        assert_eq!(session.history().len(), 0, "history starts empty");
        assert!(
            session.undo().unwrap().is_none(),
            "nothing to undo after seeding"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_persists_the_scene_and_refuses_external_changes() {
        let dir = std::env::temp_dir().join(format!("studio-session-save-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_minimal_project(&dir);
        let mut session = StudioSession::from_project(&dir).unwrap();
        let proposal = add_component_proposal("prop", session.revision());
        session.apply(proposal, EditSource::Generated).unwrap();
        session.save().unwrap();
        assert_eq!(&load_project(&dir).unwrap().scene, session.scene().unwrap());

        let scene_path = dir.join(MAIN_SCENE);
        let external = r#"{"name":"changed externally","entities":[]}"#;
        fs::write(&scene_path, external).unwrap();
        assert!(matches!(session.save(), Err(StudioError::DiskConflict)));
        assert_eq!(fs::read_to_string(scene_path).unwrap(), external);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn proposals_cannot_break_a_projects_race_references() {
        let dir = std::env::temp_dir().join(format!("studio-session-race-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_minimal_project(&dir);
        fs::write(
            dir.join(MAIN_SCENE),
            r#"{"name":"main","entities":[{"id":"finish","components":[{"kind":"Transform","data":{}}]}]}"#,
        )
        .unwrap();
        fs::write(
            dir.join(arcana_project::RACE_FILE),
            r#"{"checkpoints":["finish"]}"#,
        )
        .unwrap();
        let mut session = StudioSession::from_project(&dir).unwrap();
        let revision = session.revision();
        let remove = ChangeProposal::new(
            "remove-checkpoint",
            revision,
            vec![Change::RemoveEntity {
                entity: EntityId("finish".into()),
            }],
        );
        assert!(matches!(
            session.preview(remove.clone()),
            Err(StudioError::Validation(_))
        ));
        assert!(matches!(
            session.apply(remove, EditSource::Generated),
            Err(StudioError::Validation(_))
        ));
        assert_eq!(session.revision(), revision);
        assert!(session.history().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn scene_and_race_share_review_undo_redo_and_disk_conflict_checks() {
        let dir = std::env::temp_dir().join(format!(
            "studio-session-race-transaction-{}",
            std::process::id()
        ));
        write_minimal_project(&dir);
        let mut session = StudioSession::from_project(&dir).unwrap();
        let scene_path = dir.join(MAIN_SCENE);
        let race_path = dir.join(RACE_FILE);
        let original = fs::read_to_string(&scene_path).unwrap();
        let checkpoint = EntityId("finish".into());
        let draft = ChangeProposal::new(
            "new-race",
            session.revision(),
            vec![Change::AddEntity {
                entity: arcana_project::Entity {
                    id: checkpoint.clone(),
                    prefab: None,
                    components: vec![arcana_project::Component {
                        kind: "Transform".into(),
                        data: serde_json::json!({"translation": [0, 0, 0]}),
                    }],
                },
            }],
        );
        let race = Race {
            checkpoints: vec![checkpoint],
            time_limit_ms: Some(4000),
            behaviors: vec!["lap-timing".into()],
        };
        let update = Some(Some(race.clone()));
        session
            .preview_with_race(draft.clone(), update.clone())
            .unwrap();
        assert!(session.race().is_none() && !race_path.exists());
        assert_eq!(fs::read_to_string(&scene_path).unwrap(), original);
        session
            .apply_with_race(draft.clone(), EditSource::Generated, update.clone())
            .unwrap();
        assert_eq!(session.race(), Some(&race));
        assert!(session
            .apply_with_race(draft, EditSource::Generated, update)
            .is_err());
        session.undo().unwrap().unwrap();
        assert!(session.race().is_none());
        assert!(session.scene().unwrap().entities.is_empty());
        session.redo().unwrap().unwrap();
        assert_eq!(session.race(), Some(&race));
        assert_eq!(session.scene().unwrap().entities.len(), 1);
        fs::write(&race_path, "{\"checkpoints\":[\"external\"]}").unwrap();
        assert!(matches!(session.save(), Err(StudioError::DiskConflict)));
        assert_eq!(fs::read_to_string(&scene_path).unwrap(), original);
        fs::remove_file(&race_path).unwrap();
        session.save().unwrap();
        let reopened = StudioSession::from_project(&dir).unwrap();
        assert_eq!(reopened.race(), Some(&race));
        assert_eq!(reopened.scene(), session.scene());
        let clear = ChangeProposal::new("clear-race", session.revision(), vec![]);
        session
            .apply_with_race(clear, EditSource::Generated, Some(None))
            .unwrap();
        session.save().unwrap();
        assert!(!race_path.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn offline_terrain_and_content_round_trip_with_history() {
        use arcana_content::{GeometryRecipe, GeometryShape, PbrMaterial, CONTENT_VERSION};
        use arcana_project::terrain::{
            TerrainEditRecipe, TerrainLayout, TerrainRecipe, TerrainShape, TerrainSource,
            TERRAIN_EDIT_VERSION, TERRAIN_VERSION,
        };

        let temporary = tempfile::tempdir().unwrap();
        let dir = temporary.path().join("project");
        write_minimal_project(&dir);
        let mut session = StudioSession::from_project(&dir).unwrap();
        let layout = TerrainLayout {
            version: TERRAIN_VERSION,
            cells_x: 8,
            cells_z: 4,
            chunk_cells: 4,
            spacing_mm: 1000,
        };
        let recipe = TerrainEditRecipe {
            version: TERRAIN_EDIT_VERSION,
            source: TerrainSource::Generated {
                recipe: TerrainRecipe {
                    version: TERRAIN_VERSION,
                    seed: 11,
                    shape: TerrainShape::Flat,
                    base_mm: 1000,
                },
            },
            operations: vec![],
        };
        let terrain_path = arcana_project::terrain_path(layout, &recipe).unwrap();
        let candidate = session
            .preview_terrain(layout, &recipe)
            .unwrap()
            .heightfield
            .to_bytes();
        assert!(!dir.join(&terrain_path).exists());
        session
            .bake_terrain(layout, &recipe, [1.0, 2.0, 3.0])
            .unwrap();
        assert_eq!(fs::read(dir.join(&terrain_path)).unwrap(), candidate);
        session.undo().unwrap().unwrap();
        assert!(session.terrain_heightfield().unwrap().is_none());
        session.redo().unwrap().unwrap();
        assert_eq!(
            session.terrain_heightfield().unwrap().unwrap().1.to_bytes(),
            candidate
        );

        let local_glb = temporary.path().join("licensed-crate.glb");
        fs::write(
            &local_glb,
            arcana_content::generate(&GeometryRecipe {
                version: CONTENT_VERSION,
                shape: GeometryShape::Crate { size: [1.0; 3] },
                material: PbrMaterial::default(),
            })
            .unwrap()
            .bytes,
        )
        .unwrap();
        let entry = session
            .import_local_content(
                &local_glb,
                "offline-crate",
                arcana_content::AssetRights::ProjectOwned,
            )
            .unwrap();
        fs::write(
            &local_glb,
            arcana_content::generate(&GeometryRecipe {
                version: CONTENT_VERSION,
                shape: GeometryShape::Crate { size: [0.75; 3] },
                material: PbrMaterial::default(),
            })
            .unwrap()
            .bytes,
        )
        .unwrap();
        let licensed = session
            .import_local_content(
                &local_glb,
                "licensed-crate",
                arcana_content::AssetRights::Licensed {
                    license: "CC0-1.0".into(),
                    attribution: "Arcana offline fixture".into(),
                    redistribution: true,
                },
            )
            .unwrap();
        fs::remove_file(&local_glb).unwrap();
        let placement = session
            .propose_prefab_placement(
                &arcana_content::PrefabRecipe {
                    version: CONTENT_VERSION,
                    id: "crate-stack".into(),
                    parts: vec![
                        arcana_content::PrefabPart {
                            asset_id: entry.asset_id.clone(),
                            offset: [0.0; 3],
                        },
                        arcana_content::PrefabPart {
                            asset_id: licensed.asset_id.clone(),
                            offset: [0.0, 1.0, 0.0],
                        },
                    ],
                },
                &arcana_content::PlacementRecipe {
                    origin: [2.0, 3.0, 4.0],
                    yaw_degrees: 90.0,
                    snap: Some(1.0),
                },
                "crate-stack-one",
            )
            .unwrap();
        session.apply(placement, EditSource::Manual).unwrap();
        session.save().unwrap();
        let loaded = StudioSession::from_project(&dir).unwrap();
        assert_eq!(
            loaded.terrain_recipe().unwrap(),
            Some((layout, recipe.clone()))
        );
        assert_eq!(
            loaded.content_catalog().unwrap().get(&entry.asset_id),
            Some(&entry)
        );
        assert!(!loaded
            .content_model_bytes("offline-crate")
            .unwrap()
            .is_empty());
        assert!(loaded
            .scene()
            .unwrap()
            .entities
            .iter()
            .any(|entity| arcana_project::ContentModel::from_entity(entity).is_some()));
        let output = temporary.path().join("export");
        let manifest = arcana_export::export_independent(&dir, &output).unwrap();
        assert!(arcana_package::verify(&output).is_valid());
        assert!(manifest
            .assets
            .iter()
            .any(|asset| asset.id == "offline-crate"));
        assert!(manifest
            .assets
            .iter()
            .any(|asset| asset.id == "licensed-crate" && asset.rights.contains("CC0-1.0")));
        let reopened = StudioSession::from_project(&output).unwrap();
        let terrain =
            StudioSession::load_terrain_ground(reopened.project_root(), reopened.scene().unwrap())
                .unwrap()
                .unwrap();
        assert_eq!(terrain.height_at(4.9, 5.0), Some(3.0));
        assert_eq!(terrain.height_at(5.1, 5.0), Some(3.0));
        assert_eq!(terrain.render_chunks().count(), 2);
        let mut walker =
            arcana_runtime::walking::Walker::new(bevy::prelude::Vec3::new(4.0, 3.0, 5.0), 3.0);
        for _ in 0..45 {
            walker.advance_with_terrain(
                bevy::prelude::Vec3::X,
                std::time::Duration::from_secs_f32(1.0 / 60.0),
                std::iter::empty(),
                Some(&terrain),
                None,
            );
        }
        assert!(walker.feet().x > 5.0);
        assert_eq!(walker.feet().y, 3.0);

        use arcana_project::terrain::{
            TerrainBrush, TerrainFalloff, TerrainMaskSource, TerrainOperation, TerrainWaterBody,
        };
        let mut dressed = recipe.clone();
        dressed.operations = vec![
            TerrainOperation::Sculpt {
                brush: TerrainBrush {
                    center_mm: [4000, 2000],
                    radius_mm: 1600,
                    falloff: TerrainFalloff::Smooth,
                },
                delta_mm: -500,
            },
            TerrainOperation::Mask {
                name: "ground".into(),
                source: TerrainMaskSource::Height {
                    min_mm: 0,
                    max_mm: 1800,
                    invert: false,
                },
            },
            TerrainOperation::Paint {
                brush: TerrainBrush {
                    center_mm: [4000, 2000],
                    radius_mm: 3000,
                    falloff: TerrainFalloff::Smooth,
                },
                layer: "grass".into(),
                weight: 1000,
                mask: Some("ground".into()),
            },
            TerrainOperation::Scatter {
                assets: vec![entry.asset_id.clone()],
                seed: 90,
                spacing_mm: 2000,
                density: 1000,
                min_height_mm: 0,
                max_height_mm: 1800,
                max_slope_permille: 1000,
                mask: Some("ground".into()),
            },
            TerrainOperation::Biome {
                name: "basin".into(),
                mask: "ground".into(),
            },
            TerrainOperation::Water {
                body: TerrainWaterBody {
                    min_mm: [3300, 1300],
                    max_mm: [4700, 2700],
                    level_mm: 700,
                },
            },
        ];
        let preview = session.preview_terrain(layout, &dressed).unwrap();
        assert!(!preview.scatter.is_empty());
        assert_ne!(preview.heightfield.to_bytes(), candidate);
        let dressed_bytes = preview.to_visual_bytes().unwrap();
        session
            .bake_terrain(layout, &dressed, [1.0, 2.0, 3.0])
            .unwrap();
        session.save().unwrap();
        let rebuilt = StudioSession::from_project(&dir).unwrap();
        let (stored_layout, stored_recipe) = rebuilt.terrain_recipe().unwrap().unwrap();
        assert_eq!(
            rebuilt
                .preview_terrain(stored_layout, &stored_recipe)
                .unwrap()
                .to_visual_bytes()
                .unwrap(),
            dressed_bytes
        );
        let dressed_output = temporary.path().join("dressed-export");
        arcana_export::export_independent(&dir, &dressed_output).unwrap();
        assert!(arcana_package::verify(&dressed_output).is_valid());
        let dressed_scene = rebuilt.scene().unwrap();
        let dressed_ground =
            StudioSession::load_terrain_ground(Some(&dressed_output), dressed_scene)
                .unwrap()
                .unwrap();
        assert_eq!(
            dressed_ground.scatter_instances().count(),
            preview.scatter.len()
        );
        assert_eq!(dressed_ground.water_surfaces().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    /// Write a minimal loadable project (manifest + entry scene) so
    /// [`StudioSession::from_project`] has something to load.
    fn write_minimal_project(dir: &Path) {
        std::fs::create_dir_all(dir).expect("mkdir");
        std::fs::write(
            dir.join("arcana.toml"),
            r#"
project = "session-fixture"
entry_scene = "scenes/main.scene.json"

[format]
major = 0
minor = 1
patch = 0

[engine]
major = 0
minor = 1
patch = 0
"#,
        )
        .expect("write manifest");
        std::fs::create_dir_all(dir.join("scenes")).expect("mkdir scenes");
        std::fs::write(
            dir.join("scenes/main.scene.json"),
            r#"{"name":"main","entities":[]}"#,
        )
        .expect("write scene");
    }
}
