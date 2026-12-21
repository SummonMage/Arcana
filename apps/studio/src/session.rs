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

use std::path::Path;

use arcana_mage_bridge::{
    BridgeError, BridgeSession, ChangeProposal, ToolRequest, TOOL_ADD_ENTITY, TOOL_SET_SCENE,
};
use arcana_project::{load_project, ProjectError, Scene};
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
        let project = load_project(project_dir)?;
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
        let Some(change) = self.redoable.pop() else {
            return Ok(None);
        };
        let proposal = ChangeProposal::new(
            change.proposal.id.clone(),
            self.bridge.revision(),
            change.proposal.changes.clone(),
        );
        self.bridge.apply_proposal(proposal.clone())?;
        let edit = self.history.redo();
        self.applied.push(AppliedChange {
            proposal,
            source: change.source,
            summary: change.summary,
        });
        Ok(edit)
    }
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
