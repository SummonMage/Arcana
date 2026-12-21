//! Native workflow — the trusted build/test/reload pipeline for native changes.
//!
//! Phase 3 asks that, *for approved native changes, Studio show the source
//! diff, build and test in the trusted workflow, surface diagnostics, then
//! reload or restart*, and that *build artifacts stay out of saves*.
//!
//! This module is the Bevy-free logic core for that pipeline:
//!
//! * [`NativeChange`] — a proposed change to native code, carrying a
//!   [`SourceDiff`] (the `(path, before, after)` triples shown for review) and
//!   an approval flag. Only **approved** changes proceed; an unapproved change
//!   is rejected.
//! * [`NativeWorkflow`] — the state machine:
//!   [`propose_native_change`](NativeWorkflow::propose_native_change) →
//!   [`approve`](NativeWorkflow::approve) →
//!   [`build_and_test`](NativeWorkflow::build_and_test) →
//!   [`surface_diagnostics`](NativeWorkflow::surface_diagnostics) →
//!   [`reload`](NativeWorkflow::reload) / [`restart`](NativeWorkflow::restart).
//! * [`BuildResult`] / [`Diagnostic`] — the trusted build's pass/fail outcome
//!   and the diagnostics Studio surfaces.
//! * [`SaveSchema`] — what a project save includes. Build artifacts stay **out**
//!   of saves: [`NativeWorkflow::save_contains_artifacts`] is always `false`
//!   for the standard schema.
//!
//! The build itself is a local, trusted simulation of the compiled change: it
//! is deterministic and needs no compiler, so the workflow is headless-testable.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// Errors produced by the native-change workflow.
#[derive(Debug, thiserror::Error)]
pub enum WorkflowError {
    /// No native change is proposed.
    #[error("no native change is proposed")]
    NoChange,
    /// The proposed change is not approved yet.
    #[error("the change is not approved yet")]
    NotApproved,
    /// The proposed change is already approved.
    #[error("the change is already approved")]
    AlreadyApproved,
    /// The source diff touches no files.
    #[error("the source diff touches no files")]
    EmptyDiff,
    /// The change has not been built and tested yet.
    #[error("the change has not been built and tested yet")]
    NotBuilt,
    /// Diagnostics have not been surfaced in Studio yet.
    #[error("diagnostics have not been surfaced in Studio yet")]
    NotSurfaced,
}

/// A diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    /// Something that fails the build.
    Error,
    /// Something worth flagging but not failing.
    Warning,
    /// Informational output.
    Info,
}

/// A diagnostic produced by the build or test run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Where the diagnostic points (file, span), when known.
    pub location: Option<String>,
    /// A human-readable message.
    pub message: String,
    /// How severe the diagnostic is.
    pub severity: Severity,
}

/// A file's change in a source diff.
///
/// A diff entry is a `(path, before, after)` triple: the file's path and its
/// content before and after the change. An empty `before` marks an addition,
/// an empty `after` marks a removal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    /// The changed file's path.
    pub path: String,
    /// The file's content before the change (empty for an addition).
    pub before: String,
    /// The file's content after the change (empty for a removal).
    pub after: String,
}

impl FileDiff {
    /// Whether this diff adds a new file (no `before`, some `after`).
    #[must_use]
    pub fn is_addition(&self) -> bool {
        self.before.is_empty() && !self.after.is_empty()
    }

    /// Whether this diff removes a file (some `before`, no `after`).
    #[must_use]
    pub fn is_removal(&self) -> bool {
        !self.before.is_empty() && self.after.is_empty()
    }

    /// Whether this diff modifies an existing file (both sides non-empty).
    #[must_use]
    pub fn is_modification(&self) -> bool {
        !self.before.is_empty() && !self.after.is_empty()
    }
}

/// The source diff of a proposed native change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceDiff {
    /// The changed files, in diff order.
    pub files: Vec<FileDiff>,
}

impl SourceDiff {
    /// Build a diff from `(path, before, after)` triples.
    #[must_use]
    pub fn from_files(files: Vec<(String, String, String)>) -> Self {
        Self {
            files: files
                .into_iter()
                .map(|(path, before, after)| FileDiff {
                    path,
                    before,
                    after,
                })
                .collect(),
        }
    }

    /// Whether the diff touches no files.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Render the diff as human-readable lines for Studio to show.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        for file in &self.files {
            out.push_str(&format!("--- a/{}\n", file.path));
            out.push_str(&format!("+++ b/{}\n", file.path));
            for line in file.before.lines() {
                out.push_str(&format!("-{line}\n"));
            }
            for line in file.after.lines() {
                out.push_str(&format!("+{line}\n"));
            }
        }
        out
    }
}

/// A proposed change to native (trusted, compiled) code.
///
/// Only **approved** changes proceed through the workflow: an unapproved change
/// is rejected at build time. A change starts unapproved; the reviewer approves
/// it (via [`approve`](Self::approve) on the change, or
/// [`NativeWorkflow::approve`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeChange {
    /// A stable id for the change.
    pub id: String,
    /// The source diff the change applies.
    pub diff: SourceDiff,
    /// Whether the change has been approved to proceed.
    pub approved: bool,
}

impl NativeChange {
    /// A new, **unapproved** change.
    #[must_use]
    pub fn new(id: impl Into<String>, diff: SourceDiff) -> Self {
        Self {
            id: id.into(),
            diff,
            approved: false,
        }
    }

    /// Approve the change so it may proceed.
    pub fn approve(&mut self) {
        self.approved = true;
    }

    /// Whether the change is approved.
    #[must_use]
    pub fn is_approved(&self) -> bool {
        self.approved
    }
}

/// The steps of the trusted native-change workflow.
///
/// The variants are ordered: a later step implies the earlier ones have been
/// done. The flow is `Idle → Proposed → Approved → Built → Surfaced →
/// Reloaded | Restarted`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkflowStep {
    /// Nothing proposed yet.
    Idle,
    /// A change is proposed and awaiting approval.
    Proposed,
    /// The change is approved; it may build and test.
    Approved,
    /// The change has been built and tested.
    Built,
    /// Build diagnostics have been surfaced in Studio.
    Surfaced,
    /// The editor has reloaded with the change.
    Reloaded,
    /// The editor has restarted with the change.
    Restarted,
}

/// The outcome of building and testing an approved native change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildResult {
    /// Whether the build and test run passed.
    pub ok: bool,
    /// Diagnostics the build produced (visible in Studio once surfaced).
    pub diagnostics: Vec<Diagnostic>,
}

/// Paths whose prefix marks a build artifact.
const ARTIFACT_PREFIXES: [&str; 4] = ["target/", "build/", ".bevy/", "out/"];

/// File suffixes that mark a build artifact.
const ARTIFACT_SUFFIXES: [&str; 6] = [".so", ".dll", ".dylib", ".exe", ".o", ".rlib"];

/// The files a project save includes — the save schema.
///
/// Build artifacts stay **out** of saves: the schema lists only source and data
/// files, never `target/` output or shared libraries.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SaveSchema {
    /// The saved files, e.g. `arcana.toml`, `scenes/main.scene.json`.
    pub saved_files: Vec<String>,
}

impl SaveSchema {
    /// The standard save: manifest, entry scene and race — no artifacts.
    #[must_use]
    pub fn standard() -> Self {
        Self {
            saved_files: vec![
                "arcana.toml".to_string(),
                "scenes/main.scene.json".to_string(),
                "race.json".to_string(),
            ],
        }
    }

    /// Whether `path` looks like a build artifact.
    #[must_use]
    pub fn is_artifact(path: &str) -> bool {
        ARTIFACT_PREFIXES
            .iter()
            .any(|prefix| path.starts_with(prefix))
            || ARTIFACT_SUFFIXES
                .iter()
                .any(|suffix| path.ends_with(suffix))
    }

    /// Whether the save would include any build artifact.
    #[must_use]
    pub fn contains_artifacts(&self) -> bool {
        self.saved_files.iter().any(|path| Self::is_artifact(path))
    }
}

/// The trusted workflow for native (compiled) changes.
///
/// The flow is: **propose** a change (its source diff is shown for review),
/// **approve** it, **build and test** it, **surface** the diagnostics in
/// Studio, then **reload** or **restart**. Only approved changes proceed; an
/// unapproved change is rejected. Build artifacts stay out of saves.
///
/// The build is a local, trusted simulation of the compiled change: it is
/// deterministic and needs no compiler, so the workflow is headless-testable.
#[derive(Debug, Clone)]
pub struct NativeWorkflow {
    step: WorkflowStep,
    change: Option<NativeChange>,
    build: Option<BuildResult>,
    surfaced: Vec<Diagnostic>,
    save: SaveSchema,
    reload_count: u32,
    restart_count: u32,
}

impl Default for NativeWorkflow {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeWorkflow {
    /// A workflow with nothing proposed.
    #[must_use]
    pub fn new() -> Self {
        Self {
            step: WorkflowStep::Idle,
            change: None,
            build: None,
            surfaced: Vec::new(),
            save: SaveSchema::standard(),
            reload_count: 0,
            restart_count: 0,
        }
    }

    /// Where the workflow currently is.
    #[must_use]
    pub fn step(&self) -> WorkflowStep {
        self.step
    }

    /// The change currently proposed, when there is one.
    #[must_use]
    pub fn change(&self) -> Option<&NativeChange> {
        self.change.as_ref()
    }

    /// The build result, once the change has been built and tested.
    #[must_use]
    pub fn build_result(&self) -> Option<&BuildResult> {
        self.build.as_ref()
    }

    /// The diagnostics surfaced in Studio, once surfaced.
    #[must_use]
    pub fn surfaced_diagnostics(&self) -> &[Diagnostic] {
        &self.surfaced
    }

    /// The save schema build artifacts must stay out of.
    #[must_use]
    pub fn save_schema(&self) -> &SaveSchema {
        &self.save
    }

    /// Whether the save would include build artifacts (it never does).
    #[must_use]
    pub fn save_contains_artifacts(&self) -> bool {
        self.save.contains_artifacts()
    }

    /// How many times the editor has been reloaded with a change.
    #[must_use]
    pub fn reload_count(&self) -> u32 {
        self.reload_count
    }

    /// How many times the editor has been restarted with a change.
    #[must_use]
    pub fn restart_count(&self) -> u32 {
        self.restart_count
    }

    /// Propose a native change; returns the source diff shown for review.
    ///
    /// Proposing replaces any previous proposal and resets the workflow to the
    /// start. The change starts **unapproved** unless it was approved before
    /// being proposed; an approved proposal skips straight to the `Approved`
    /// step.
    ///
    /// # Errors
    ///
    /// Returns [`WorkflowError::EmptyDiff`] when the diff touches no files.
    pub fn propose_native_change(
        &mut self,
        change: NativeChange,
    ) -> Result<SourceDiff, WorkflowError> {
        if change.diff.is_empty() {
            return Err(WorkflowError::EmptyDiff);
        }
        let diff = change.diff.clone();
        self.step = if change.is_approved() {
            WorkflowStep::Approved
        } else {
            WorkflowStep::Proposed
        };
        self.change = Some(change);
        self.build = None;
        self.surfaced.clear();
        Ok(diff)
    }

    /// Approve the proposed change so it may proceed.
    ///
    /// # Errors
    ///
    /// Returns [`WorkflowError::NoChange`] when nothing is proposed, and
    /// [`WorkflowError::AlreadyApproved`] when it is already approved.
    pub fn approve(&mut self) -> Result<(), WorkflowError> {
        match self.change.as_mut() {
            None => Err(WorkflowError::NoChange),
            Some(change) if change.is_approved() => Err(WorkflowError::AlreadyApproved),
            Some(change) => {
                change.approve();
                self.step = WorkflowStep::Approved;
                Ok(())
            }
        }
    }

    /// Build and test the approved change in the trusted workflow.
    ///
    /// The build is a local, trusted simulation of the compiled change: each
    /// file the diff touches is reported as rebuilt (or removed, for a
    /// removal), a file with an empty path or a duplicated path fails the
    /// build, and the result is `ok` only when no error diagnostic was
    /// produced.
    ///
    /// # Errors
    ///
    /// Returns [`WorkflowError::NoChange`] when nothing is proposed, and
    /// [`WorkflowError::NotApproved`] when the change is not approved.
    pub fn build_and_test(&mut self) -> Result<BuildResult, WorkflowError> {
        let change = self.change.as_ref().ok_or(WorkflowError::NoChange)?;
        if !change.is_approved() {
            return Err(WorkflowError::NotApproved);
        }

        let mut diagnostics = Vec::new();
        let mut ok = true;
        let mut seen = HashSet::new();
        for file in &change.diff.files {
            if file.path.trim().is_empty() {
                ok = false;
                diagnostics.push(Diagnostic {
                    location: None,
                    message: "diff entry has an empty path".to_string(),
                    severity: Severity::Error,
                });
                continue;
            }
            if !seen.insert(file.path.clone()) {
                ok = false;
                diagnostics.push(Diagnostic {
                    location: Some(file.path.clone()),
                    message: "duplicate file in diff".to_string(),
                    severity: Severity::Error,
                });
                continue;
            }
            if file.is_removal() {
                diagnostics.push(Diagnostic {
                    location: Some(file.path.clone()),
                    message: format!("removed {}", file.path),
                    severity: Severity::Warning,
                });
            } else {
                diagnostics.push(Diagnostic {
                    location: Some(file.path.clone()),
                    message: format!("rebuilt {}", file.path),
                    severity: Severity::Info,
                });
            }
        }

        let result = BuildResult { ok, diagnostics };
        self.build = Some(result.clone());
        self.step = WorkflowStep::Built;
        Ok(result)
    }

    /// Surface the build diagnostics in Studio.
    ///
    /// Returns the diagnostics that are now visible in Studio.
    ///
    /// # Errors
    ///
    /// Returns [`WorkflowError::NoChange`] when nothing is proposed, and
    /// [`WorkflowError::NotBuilt`] when the change has not been built and
    /// tested.
    pub fn surface_diagnostics(&mut self) -> Result<&[Diagnostic], WorkflowError> {
        let diagnostics = match self.build.as_ref() {
            Some(build) => build.diagnostics.clone(),
            None => {
                return Err(if self.change.is_none() {
                    WorkflowError::NoChange
                } else {
                    WorkflowError::NotBuilt
                })
            }
        };
        self.surfaced = diagnostics;
        self.step = WorkflowStep::Surfaced;
        Ok(&self.surfaced)
    }

    /// Reload the running editor with the built change.
    ///
    /// # Errors
    ///
    /// Returns [`WorkflowError::NoChange`] / [`WorkflowError::NotBuilt`] when
    /// the change has not been built, and [`WorkflowError::NotSurfaced`] when
    /// diagnostics have not been surfaced.
    pub fn reload(&mut self) -> Result<(), WorkflowError> {
        self.require_surfaced()?;
        self.step = WorkflowStep::Reloaded;
        self.reload_count += 1;
        Ok(())
    }

    /// Restart the editor with the built change.
    ///
    /// # Errors
    ///
    /// Returns [`WorkflowError::NoChange`] / [`WorkflowError::NotBuilt`] when
    /// the change has not been built, and [`WorkflowError::NotSurfaced`] when
    /// diagnostics have not been surfaced.
    pub fn restart(&mut self) -> Result<(), WorkflowError> {
        self.require_surfaced()?;
        self.step = WorkflowStep::Restarted;
        self.restart_count += 1;
        Ok(())
    }

    /// Check that the change has been built and its diagnostics surfaced.
    fn require_surfaced(&self) -> Result<(), WorkflowError> {
        if self.change.is_none() {
            return Err(WorkflowError::NoChange);
        }
        if self.build.is_none() {
            return Err(WorkflowError::NotBuilt);
        }
        if self.step < WorkflowStep::Surfaced {
            return Err(WorkflowError::NotSurfaced);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-file modification diff.
    fn diff() -> SourceDiff {
        SourceDiff::from_files(vec![(
            "src/main.rs".to_string(),
            "fn main() {}".to_string(),
            "fn main() { run(); }".to_string(),
        )])
    }

    #[test]
    fn approved_change_builds_and_tests() {
        // Path 1: approve through the workflow, then build and test.
        let mut workflow = NativeWorkflow::new();
        let change = NativeChange::new("fix-physics", diff());
        let shown = workflow
            .propose_native_change(change)
            .expect("diff shown for review");
        assert!(!shown.files.is_empty());
        assert_eq!(workflow.step(), WorkflowStep::Proposed);

        workflow.approve().expect("approval");
        assert_eq!(workflow.step(), WorkflowStep::Approved);

        let result = workflow.build_and_test().expect("approved change builds");
        assert!(result.ok);
        assert!(!result.diagnostics.is_empty());
        assert_eq!(workflow.step(), WorkflowStep::Built);

        workflow.surface_diagnostics().expect("surface");
        workflow.reload().expect("reload");
        assert_eq!(workflow.step(), WorkflowStep::Reloaded);
        assert_eq!(workflow.reload_count(), 1);

        // Path 2: a change approved before proposal skips the approval step.
        let mut workflow2 = NativeWorkflow::new();
        let mut change2 = NativeChange::new("tune-input", diff());
        change2.approve();
        workflow2
            .propose_native_change(change2)
            .expect("proposal accepted");
        assert_eq!(workflow2.step(), WorkflowStep::Approved);
        let result2 = workflow2.build_and_test().expect("builds");
        assert!(result2.ok);
    }

    #[test]
    fn unapproved_change_rejected() {
        let mut workflow = NativeWorkflow::new();
        workflow
            .propose_native_change(NativeChange::new("wip", diff()))
            .expect("proposal");
        // Unapproved: build is rejected.
        assert!(matches!(
            workflow.build_and_test(),
            Err(WorkflowError::NotApproved)
        ));
        // Surfacing before build is rejected too.
        assert!(matches!(
            workflow.surface_diagnostics(),
            Err(WorkflowError::NotBuilt)
        ));

        // Approving twice is an error.
        workflow.approve().expect("approve");
        assert!(matches!(
            workflow.approve(),
            Err(WorkflowError::AlreadyApproved)
        ));

        // After building, reload/restart still require surfaced diagnostics.
        workflow.build_and_test().expect("build");
        assert!(matches!(workflow.reload(), Err(WorkflowError::NotSurfaced)));
        assert!(matches!(
            workflow.restart(),
            Err(WorkflowError::NotSurfaced)
        ));

        // No change proposed at all.
        let mut empty = NativeWorkflow::new();
        assert!(matches!(
            empty.build_and_test(),
            Err(WorkflowError::NoChange)
        ));
        assert!(matches!(empty.approve(), Err(WorkflowError::NoChange)));
        // Empty diff is rejected at proposal.
        assert!(matches!(
            empty.propose_native_change(NativeChange::new("nothing", SourceDiff::default())),
            Err(WorkflowError::EmptyDiff)
        ));
    }

    #[test]
    fn source_diff_shown() {
        let mut workflow = NativeWorkflow::new();
        let change = NativeChange::new(
            "add-gate",
            SourceDiff::from_files(vec![
                (
                    "scenes/main.scene.json".to_string(),
                    "{}".to_string(),
                    "{\"entities\":[]}".to_string(),
                ),
                (
                    "src/gate.rs".to_string(),
                    String::new(),
                    "pub fn gate() {}".to_string(),
                ),
            ]),
        );
        let shown = workflow.propose_native_change(change).expect("proposal");
        // The diff is returned for review and kept for inspection.
        assert_eq!(shown.files.len(), 2);
        assert_eq!(workflow.change().expect("change").diff, shown);
        // The diff renders for Studio.
        let rendered = shown.render();
        assert!(rendered.contains("scenes/main.scene.json"));
        assert!(rendered.contains("src/gate.rs"));
        // Additions/removals/modifications are classified.
        assert!(shown.files[0].is_modification());
        assert!(shown.files[1].is_addition());
    }

    #[test]
    fn build_artifacts_out_of_saves() {
        let mut workflow = NativeWorkflow::new();
        workflow
            .propose_native_change(NativeChange::new("ship", diff()))
            .expect("proposal");
        workflow.approve().expect("approve");
        workflow.build_and_test().expect("build");
        workflow.surface_diagnostics().expect("surface");
        workflow.restart().expect("restart");

        // The save never includes build artifacts.
        assert!(!workflow.save_contains_artifacts());
        assert!(!SaveSchema::standard().contains_artifacts());
        // The artifact check is real, not trivially false: a save listing a
        // target/ output does contain artifacts.
        let with_artifact = SaveSchema {
            saved_files: vec!["target/debug/arcana".to_string()],
        };
        assert!(with_artifact.contains_artifacts());
        assert!(SaveSchema::is_artifact("target/debug/arcana"));
        assert!(SaveSchema::is_artifact("libgame.so"));
        assert!(!SaveSchema::is_artifact("scenes/main.scene.json"));
    }

    #[test]
    fn diagnostics_surfaced() {
        let mut workflow = NativeWorkflow::new();
        workflow
            .propose_native_change(NativeChange::new("diag", diff()))
            .expect("proposal");
        workflow.approve().expect("approve");
        let build = workflow.build_and_test().expect("build");

        // Diagnostics are only visible in Studio once surfaced.
        assert!(workflow.surfaced_diagnostics().is_empty());
        let surfaced = workflow.surface_diagnostics().expect("surface");
        assert_eq!(surfaced, build.diagnostics.as_slice());
        assert!(!surfaced.is_empty());
        assert_eq!(workflow.step(), WorkflowStep::Surfaced);
    }
}
