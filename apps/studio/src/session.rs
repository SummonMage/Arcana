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
//! Undo/redo drive the bridge's scene snapshots and the edit history together,
//! and a redo re-applies the stored change at the current revision.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use arcana_mage_bridge::{
    BridgeError, BridgeSession, ChangeProposal, ProposalPreview, ToolRequest, TOOL_ADD_ENTITY,
    TOOL_SET_SCENE,
};
use arcana_project::{
    load_project, project_file, validate_race, validate_scene, ProjectError, Race, Scene,
    MAIN_SCENE,
};
use serde_json::{json, Value};

use crate::edit_history::{Edit, EditHistory, EditSource};
use crate::proposals::ProposalReview;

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
    /// A candidate scene fails project validation.
    #[error("invalid scene: {0}")]
    Validation(String),
    /// The session is not attached to a project on disk.
    #[error("no project path; open a project before saving")]
    NoProject,
    /// The scene on disk no longer matches the one opened or last saved.
    #[error("scene changed on disk; reopen the project before saving")]
    DiskConflict,
    /// Writing the project reached an operating system error.
    #[error("scene I/O failed: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug)]
struct ProjectScene {
    root: PathBuf,
    relative_path: String,
    disk_contents: String,
    race: Option<Race>,
}

/// A change recorded by [`StudioSession::apply`], kept so a redo can re-apply
/// it at the current revision.
#[derive(Debug)]
struct AppliedChange {
    proposal: ChangeProposal,
    source: EditSource,
    summary: String,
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
#[derive(Debug, Default)]
pub struct StudioSession {
    bridge: BridgeSession,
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
        let disk_contents = fs::read_to_string(&project.scene_path)?;
        if Scene::from_json(&disk_contents)? != project.scene {
            return Err(StudioError::DiskConflict);
        }
        let mut session = Self::new();
        session.set_scene(&project.scene.name)?;
        for entity in &project.scene.entities {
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
        let relative_path = if project.manifest.entry_scene.trim().is_empty() {
            MAIN_SCENE.to_string()
        } else {
            project.manifest.entry_scene
        };
        session.project = Some(ProjectScene {
            root,
            relative_path,
            disk_contents,
            race: project.race,
        });
        Ok(session)
    }

    /// Create an empty scene with the given name (bridge tool, no undo
    /// snapshot), replacing any current scene and discarding its edit history.
    pub fn set_scene(&mut self, name: &str) -> Result<u64, StudioError> {
        self.bridge
            .try_apply(&ToolRequest::new(TOOL_SET_SCENE, json!({ "name": name })))?;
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
        Ok(ProposalReview::preview(proposal, scene))
    }

    /// Return the typed pre-commit diff and validate the resulting project scene.
    pub fn preview(&self, proposal: ChangeProposal) -> Result<ProposalPreview, StudioError> {
        self.validate_candidate(&self.bridge.candidate_scene(&proposal)?)?;
        Ok(self.bridge.propose_change(proposal)?)
    }

    fn validate_candidate(&self, scene: &Scene) -> Result<(), StudioError> {
        validate_candidate(scene, self.project.as_ref().and_then(|p| p.race.as_ref()))
    }

    /// Save the validated entry scene using a synced, same-directory replacement.
    /// Refuse to overwrite an external edit to the entry scene.
    pub fn save(&mut self) -> Result<(), StudioError> {
        let project = self.project.as_mut().ok_or(StudioError::NoProject)?;
        let scene = self.bridge.scene().ok_or(StudioError::NoScene)?;
        let path = project_file(&project.root, &project.relative_path)?;
        if fs::read_to_string(&path)? != project.disk_contents {
            return Err(StudioError::DiskConflict);
        }
        let latest = load_project(&project.root)?;
        if latest.scene_path != path {
            return Err(StudioError::DiskConflict);
        }
        validate_candidate(scene, latest.race.as_ref())?;
        let contents = scene.to_json()? + "\n";
        if contents != project.disk_contents {
            write_scene(&path, &project.disk_contents, &contents)?;
            project.disk_contents = contents;
        }
        project.race = latest.race;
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
        let scene = self.bridge.scene().ok_or(StudioError::NoScene)?;

        // Review before applying (box 674): affected objects, compile
        // requirements and export compatibility, all before the scene moves.
        let review = ProposalReview::preview(&proposal, scene);

        // Validate, mutate, bump the revision, push the undo snapshot.
        self.validate_candidate(&self.bridge.candidate_scene(&proposal)?)?;
        let preview = self.bridge.apply_proposal(proposal.clone())?;

        // Record in the single edit history.
        let edit = self.history.push(
            source,
            preview.summary.clone(),
            review.affected_objects.clone(),
        );

        let revision = self.bridge.revision();
        self.applied.push(AppliedChange {
            proposal,
            source,
            summary: preview.summary,
        });
        self.redoable.clear();

        Ok(ApplyReport {
            review,
            edit,
            revision,
        })
    }

    /// Undo the most recent applied change: restores the scene snapshot and
    /// pops the edit history together. Returns `None` when nothing was
    /// applied.
    pub fn undo(&mut self) -> Result<Option<Edit>, StudioError> {
        if self.applied.is_empty() {
            return Ok(None);
        }
        // Restore the scene first; if the bridge has nothing to undo the logs
        // are already empty, so this cannot desync them.
        self.bridge.undo_last()?;
        let change = self.applied.pop().expect("checked non-empty");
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
        self.validate_candidate(&self.bridge.candidate_scene(&proposal)?)?;
        self.bridge.apply_proposal(proposal.clone())?;
        let change = self.redoable.pop().expect("checked non-empty");
        let edit = self.history.redo();
        self.applied.push(AppliedChange {
            proposal,
            source: change.source,
            summary: change.summary,
        });
        Ok(edit)
    }
}

fn validate_candidate(scene: &Scene, race: Option<&Race>) -> Result<(), StudioError> {
    let mut issues = validate_scene(scene).issues;
    if let Some(race) = race {
        issues.extend(validate_race(race, scene).issues);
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

fn write_scene(path: &Path, original: &str, contents: &str) -> Result<(), StudioError> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().expect("project_file returned a child path");
    let permissions = fs::metadata(path)?.permissions();
    let (mut file, temp) = loop {
        let nonce = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".arcana-scene-{}-{nonce}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break (file, temp),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    };
    let result = (|| {
        file.set_permissions(permissions)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if fs::symlink_metadata(path)?.is_symlink() || fs::read_to_string(path)? != original {
            return Err(StudioError::DiskConflict);
        }
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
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
