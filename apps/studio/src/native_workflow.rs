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
//! Cargo executes only after explicitly selecting a trusted local project and
//! approving a source diff. A failed candidate never replaces the active library.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use arcana_native_loader::cargo::{self, ScratchDir};
use arcana_native_loader::loader::NativePlugin;
use sha2::{Digest, Sha256};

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
    /// Build execution requires an explicitly selected trusted Cargo project.
    #[error("no trusted local Cargo project selected")]
    NoTrustedProject,
    /// The supplied directory is not a usable native Cargo project.
    #[error("invalid trusted Cargo project: {0}")]
    InvalidProject(String),
    /// Starting or migrating a built artifact failed.
    #[error("native artifact activation failed: {0}")]
    Activation(String),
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
    /// Only present when compilation, tests and ABI validation succeeded.
    pub artifact: Option<NativeArtifact>,
}

/// A successfully built and tested native revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeArtifact {
    /// The actual Cargo cdylib output, retained while pending or active.
    pub path: PathBuf,
    /// The digest of this exact dynamic library.
    pub revision: String,
    /// Relative staged project inputs and their content digests (including
    /// local dependency files and the resolved Cargo lockfile).
    pub inputs: BTreeMap<String, String>,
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
/// Explicitly configured projects are staged and built with local Cargo.
/// Build scripts, tests and the resulting library run with Studio's
/// permissions. The original tree is not edited.
#[derive(Debug)]
pub struct NativeWorkflow {
    step: WorkflowStep,
    change: Option<NativeChange>,
    build: Option<BuildResult>,
    surfaced: Vec<Diagnostic>,
    save: SaveSchema,
    reload_count: u32,
    restart_count: u32,
    project_root: Option<PathBuf>,
    pending: Option<ScratchDir>,
    active: Option<ActiveRevision>,
}

const INSTANCE: u32 = 1;

#[derive(Debug)]
struct ActiveRevision {
    plugin: NativePlugin,
    artifact: NativeArtifact,
    _directory: ScratchDir,
}

impl Drop for ActiveRevision {
    fn drop(&mut self) {
        self.plugin.shutdown(INSTANCE);
    }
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
            project_root: None,
            pending: None,
            active: None,
        }
    }

    /// Opt into running Cargo and native code from this local project tree.
    /// Select the root Cargo package, not a workspace-only manifest.
    ///
    /// # Errors
    ///
    /// The root must exist and contain a regular `Cargo.toml`.
    pub fn for_local_project(project_root: impl AsRef<Path>) -> Result<Self, WorkflowError> {
        let project_root = project_root
            .as_ref()
            .canonicalize()
            .map_err(|error| WorkflowError::InvalidProject(error.to_string()))?;
        let manifest = project_root.join("Cargo.toml");
        if !fs::symlink_metadata(&manifest).is_ok_and(|metadata| metadata.is_file()) {
            return Err(WorkflowError::InvalidProject(format!(
                "{} is not a regular Cargo manifest",
                manifest.display()
            )));
        }
        Ok(Self {
            project_root: Some(project_root),
            ..Self::new()
        })
    }

    /// The active library, unchanged if a proposed revision fails.
    #[must_use]
    pub fn last_known_good(&self) -> Option<&NativeArtifact> {
        self.active.as_ref().map(|active| &active.artifact)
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
        self.pending = None;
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
    /// Apply exact reviewed before/after images in a fresh snapshot, build
    /// its cdylib, run its Cargo tests and validate its native ABI.
    ///
    /// # Errors
    ///
    /// Returns [`WorkflowError::NoChange`] when nothing is proposed, and
    /// [`WorkflowError::NotApproved`] when the change is not approved, or
    /// [`WorkflowError::NoTrustedProject`] without a trusted project root.
    pub fn build_and_test(&mut self) -> Result<BuildResult, WorkflowError> {
        let change = self.change.as_ref().ok_or(WorkflowError::NoChange)?;
        if !change.is_approved() {
            return Err(WorkflowError::NotApproved);
        }

        let root = self
            .project_root
            .as_deref()
            .ok_or(WorkflowError::NoTrustedProject)?;
        let mut diagnostics = Vec::new();
        self.pending = None;
        self.surfaced.clear();
        let artifact = match compile_candidate(root, &change.diff, &mut diagnostics) {
            Ok((artifact, directory)) => {
                self.pending = Some(directory);
                Some(artifact)
            }
            Err(error) => {
                diagnostics.push(error);
                None
            }
        };
        let result = BuildResult {
            ok: artifact.is_some(),
            diagnostics,
            artifact,
        };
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
        self.activate(true)?;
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
        self.activate(false)?;
        self.step = WorkflowStep::Restarted;
        self.restart_count += 1;
        Ok(())
    }

    /// The previous plugin remains running until the candidate initializes
    /// and, for reload, restores its state successfully.
    fn activate(&mut self, preserve_state: bool) -> Result<(), WorkflowError> {
        if self.change.is_none() {
            return Err(WorkflowError::NoChange);
        }
        if self.build.is_none() {
            return Err(WorkflowError::NotBuilt);
        }
        if self.step < WorkflowStep::Surfaced {
            return Err(WorkflowError::NotSurfaced);
        }
        let artifact = self
            .build
            .as_ref()
            .and_then(|build| build.artifact.as_ref())
            .ok_or(WorkflowError::NotBuilt)?;
        if self.pending.is_none() {
            return Err(WorkflowError::NotBuilt);
        }
        let activate = || {
            let bytes = fs::read(&artifact.path).map_err(|error| error.to_string())?;
            if digest(&bytes) != artifact.revision {
                return Err("built library changed after validation".into());
            }
            if let Some(active) = self.active.as_ref().filter(|_| preserve_state) {
                active
                    .plugin
                    .hot_reload(INSTANCE, &artifact.path)
                    .map_err(|error| error.to_string())
            } else {
                let plugin =
                    NativePlugin::load(&artifact.path).map_err(|error| error.to_string())?;
                plugin.init(INSTANCE).map_err(|error| error.to_string())?;
                Ok(plugin)
            }
        };
        let plugin = match activate() {
            Ok(plugin) => plugin,
            Err(message) => {
                self.surfaced.push(Diagnostic::error(None, &message));
                return Err(WorkflowError::Activation(message));
            }
        };
        self.active = Some(ActiveRevision {
            plugin,
            artifact: artifact.clone(),
            _directory: self.pending.take().expect("checked pending directory"),
        });
        Ok(())
    }
}

impl Diagnostic {
    fn error(location: Option<String>, message: &str) -> Self {
        Self {
            location,
            message: message.into(),
            severity: Severity::Error,
        }
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn ignored(name: &std::ffi::OsStr) -> bool {
    [".git", "target", "build", ".bevy", "out"]
        .iter()
        .any(|entry| name == *entry)
}

fn project_tree(
    root: &Path,
    dir: &Path,
    destination: Option<&Path>,
    inputs: &mut BTreeMap<String, String>,
) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let filename = entry.file_name();
        if ignored(&filename) || filename.to_str().is_some_and(SaveSchema::is_artifact) {
            continue;
        }
        let path = entry.path();
        let relative = path.strip_prefix(root).expect("project descendant");
        let name = relative
            .to_str()
            .ok_or_else(|| std::io::Error::other("non-UTF-8 project path"))?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if let Some(destination) = destination {
                fs::create_dir(destination.join(relative))?;
            }
            project_tree(root, &path, destination, inputs)?;
        } else if kind.is_file() {
            let bytes = fs::read(&path)?;
            if let Some(destination) = destination {
                let staged = destination.join(relative);
                fs::write(&staged, &bytes)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = entry.metadata()?.permissions().mode();
                    fs::set_permissions(
                        staged,
                        fs::Permissions::from_mode(0o600 | (mode & 0o100)),
                    )?;
                }
            }
            inputs.insert(name.replace(std::path::MAIN_SEPARATOR, "/"), digest(&bytes));
        } else {
            return Err(std::io::Error::other(format!(
                "unsupported project file: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

fn apply_reviewed_diff(root: &Path, diff: &SourceDiff) -> Result<(), Diagnostic> {
    let mut seen = HashSet::new();
    for file in &diff.files {
        let error = |message: &str| Diagnostic::error(Some(file.path.clone()), message);
        // Normalized, relative filenames only. Lexical validation plus a
        // symlink-free snapshot keeps changes inside the staged tree.
        if file.path.trim().is_empty()
            || file.path.contains('\\')
            || file
                .path
                .split('/')
                .any(|part| part.is_empty() || ignored(part.as_ref()) || matches!(part, "." | ".."))
            || !Path::new(&file.path)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            || SaveSchema::is_artifact(&file.path)
        {
            return Err(error("diff path must be a normalized project source path"));
        }
        if !seen.insert(&file.path) {
            return Err(error("duplicate file in diff"));
        }
        let staged = root.join(&file.path);
        let actual = match fs::read(&staged) {
            Ok(bytes) => Some(bytes),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(error(&err.to_string())),
        };
        let expected = (!file.before.is_empty()).then_some(file.before.as_bytes());
        if actual.as_deref() != expected {
            return Err(error(
                "reviewed before-image does not match the project source",
            ));
        }
        if file.after.is_empty() && file.before.is_empty() {
            return Err(error("diff entry has no before or after content"));
        }
        if !file.after.is_empty() {
            fs::create_dir_all(staged.parent().expect("relative file has parent"))
                .and_then(|()| fs::write(&staged, &file.after))
                .map_err(|err| error(&err.to_string()))?;
        } else {
            fs::remove_file(&staged).map_err(|err| error(&err.to_string()))?;
        }
    }
    Ok(())
}

fn compile_candidate(
    root: &Path,
    diff: &SourceDiff,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(NativeArtifact, ScratchDir), Diagnostic> {
    fn io_error(error: std::io::Error) -> Diagnostic {
        Diagnostic::error(None, &error.to_string())
    }
    let directory = ScratchDir::new().map_err(io_error)?;
    let staged = directory.path().join("project");
    let target = directory.path().join("target");
    if staged.starts_with(root) {
        return Err(Diagnostic::error(
            None,
            "scratch directory would be inside the project tree",
        ));
    }
    fs::create_dir(&staged).map_err(io_error)?;
    project_tree(root, root, Some(&staged), &mut BTreeMap::new()).map_err(io_error)?;
    apply_reviewed_diff(&staged, diff)?;
    let manifest = staged.join("Cargo.toml");

    let metadata = cargo::command("metadata", &manifest)
        .arg("--format-version=1")
        .output()
        .map_err(io_error)?;
    if !metadata.status.success() {
        return Err(Diagnostic::error(
            None,
            &String::from_utf8_lossy(&metadata.stderr),
        ));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout)
        .map_err(|error| Diagnostic::error(None, &error.to_string()))?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or_else(|| Diagnostic::error(None, "Cargo metadata omitted packages"))?;
    if !packages
        .iter()
        .any(|package| package["manifest_path"].as_str() == manifest.to_str())
    {
        return Err(Diagnostic::error(
            None,
            "project root must be a Cargo package, not a virtual workspace",
        ));
    }
    for package in packages.iter().filter(|pkg| pkg["source"].is_null()) {
        let dependency = package["manifest_path"].as_str().unwrap_or_default();
        if !Path::new(dependency)
            .canonicalize()
            .is_ok_and(|path| path.starts_with(&staged))
        {
            return Err(Diagnostic::error(
                None,
                &format!("local Cargo dependency is outside the project: {dependency}"),
            ));
        }
    }
    let mut inputs = BTreeMap::new();
    project_tree(&staged, &staged, None, &mut inputs).map_err(io_error)?;

    let build = run_cargo("build", &manifest, &target, diagnostics)?;
    let path = cargo::cdylib(&build.messages, &manifest).ok_or_else(|| {
        Diagnostic::error(
            None,
            "Cargo did not produce a host cdylib for the selected package",
        )
    })?;
    let revision = digest(&fs::read(&path).map_err(io_error)?);
    run_cargo("test", &manifest, &target, diagnostics)?;
    let mut tested_inputs = BTreeMap::new();
    project_tree(&staged, &staged, None, &mut tested_inputs).map_err(io_error)?;
    if tested_inputs != inputs || digest(&fs::read(&path).map_err(io_error)?) != revision {
        return Err(Diagnostic::error(
            None,
            "Cargo build or tests changed the inputs or artifact",
        ));
    }
    NativePlugin::load(&path).map_err(|error| Diagnostic::error(None, &error.to_string()))?;
    Ok((
        NativeArtifact {
            path,
            revision,
            inputs,
        },
        directory,
    ))
}

fn run_cargo(
    step: &str,
    manifest: &Path,
    target: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<cargo::Output, Diagnostic> {
    let mut command = cargo::command(step, manifest);
    command.arg("--locked");
    if step == "build" {
        command.arg("--lib");
    }
    let output = cargo::run(command, target).map_err(|error| {
        Diagnostic::error(None, &format!("could not run cargo {step}: {error}"))
    })?;
    for message in &output.messages {
        if message["reason"] != "compiler-message" {
            continue;
        }
        let message = &message["message"];
        let severity = match message["level"].as_str() {
            Some("error" | "failure-note") => Severity::Error,
            Some("warning") => Severity::Warning,
            _ => Severity::Info,
        };
        let location = message["spans"]
            .as_array()
            .and_then(|spans| spans.iter().find(|span| span["is_primary"] == true))
            .and_then(|span| {
                Some(format!(
                    "{}:{}:{}",
                    span["file_name"].as_str()?,
                    span["line_start"],
                    span["column_start"]
                ))
            });
        let text = message["rendered"]
            .as_str()
            .or_else(|| message["message"].as_str())
            .unwrap_or("rustc diagnostic");
        let diagnostic = Diagnostic {
            location,
            severity,
            message: text.into(),
        };
        if !diagnostics.contains(&diagnostic) {
            diagnostics.push(diagnostic);
        }
    }
    if !output.success {
        return Err(Diagnostic::error(
            None,
            &format!("cargo {step} failed:\n{}", output.text.trim()),
        ));
    }
    diagnostics.push(Diagnostic {
        location: None,
        severity: Severity::Info,
        message: format!("cargo {step} succeeded"),
    });
    Ok(output)
}

#[cfg(test)]
#[path = "../tests/support/native_fixture.rs"]
mod native_fixture;

#[cfg(test)]
mod tests {
    use super::*;
    use native_fixture::{contents, project, ORIGINAL, SETTING_PATH};

    fn diff(replacement: &str) -> SourceDiff {
        SourceDiff::from_files(vec![(
            SETTING_PATH.to_string(),
            ORIGINAL.to_string(),
            replacement.to_string(),
        )])
    }

    #[test]
    fn approved_changes_load_migrate_and_restart() {
        let root = project();
        let mut workflow = NativeWorkflow::for_local_project(root.path()).expect("trusted fixture");
        let change = NativeChange::new("fix-physics", diff("pub const INITIAL: u8 = 7;\n"));
        let shown = workflow
            .propose_native_change(change)
            .expect("diff shown for review");
        assert!(!shown.files.is_empty());
        assert_eq!(workflow.step(), WorkflowStep::Proposed);

        workflow.approve().expect("approval");
        assert_eq!(workflow.step(), WorkflowStep::Approved);

        let result = workflow.build_and_test().expect("approved change builds");
        assert!(result.ok, "{:?}", result.diagnostics);
        assert!(result
            .diagnostics
            .iter()
            .any(|d| d.message == "cargo test succeeded"));
        assert_eq!(workflow.step(), WorkflowStep::Built);
        assert!(workflow.surfaced_diagnostics().is_empty());
        assert_eq!(
            workflow.surface_diagnostics().expect("surface"),
            result.diagnostics
        );
        assert_eq!(workflow.step(), WorkflowStep::Surfaced);

        workflow.restart().expect("start first revision");
        assert_eq!(workflow.step(), WorkflowStep::Restarted);
        assert_eq!(workflow.restart_count(), 1);
        let initial = workflow
            .last_known_good()
            .expect("running baseline")
            .clone();
        let state = |workflow: &NativeWorkflow| {
            workflow
                .active
                .as_ref()
                .unwrap()
                .plugin
                .snapshot(INSTANCE)
                .unwrap()
        };
        assert_eq!(state(&workflow), [7]);

        let mut next = NativeChange::new("tune-input", diff("pub const INITIAL: u8 = 19;\n"));
        next.approve();
        workflow
            .propose_native_change(next.clone())
            .expect("preapproved proposal");
        assert_eq!(workflow.step(), WorkflowStep::Approved);
        let result = workflow.build_and_test().expect("build next revision");
        assert!(result.ok, "{:?}", result.diagnostics);
        workflow.surface_diagnostics().expect("surface");
        workflow.reload().expect("hot reload");
        assert_eq!(workflow.step(), WorkflowStep::Reloaded);
        assert_eq!(workflow.reload_count(), 1);
        assert_ne!(
            workflow.last_known_good().unwrap().revision,
            initial.revision
        );
        assert_eq!(
            state(&workflow),
            [7],
            "reload must restore the original state"
        );

        workflow
            .propose_native_change(next)
            .expect("restart proposal");
        let result = workflow.build_and_test().expect("build restart revision");
        assert!(result.ok, "{:?}", result.diagnostics);
        workflow.surface_diagnostics().expect("surface");
        workflow.restart().expect("restart without migration");
        assert_eq!(workflow.restart_count(), 2);
        assert_eq!(
            state(&workflow),
            [19],
            "restart must initialize fresh state"
        );
    }

    #[test]
    fn unapproved_change_rejected() {
        let root = project();
        let mut workflow = NativeWorkflow::for_local_project(root.path()).expect("trusted fixture");
        workflow
            .propose_native_change(NativeChange::new(
                "wip",
                diff("pub const INITIAL: u8 = 2;\n"),
            ))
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
        let build = workflow.build_and_test().expect("build");
        assert!(build.ok, "{:?}", build.diagnostics);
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
        empty
            .propose_native_change(NativeChange::new(
                "untrusted",
                diff("pub const INITIAL: u8 = 2;\n"),
            ))
            .unwrap();
        empty.approve().unwrap();
        assert!(matches!(
            empty.build_and_test(),
            Err(WorkflowError::NoTrustedProject)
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
        let root = project();
        let fixture_output = root.path().join("target");
        fs::create_dir(&fixture_output).unwrap();
        fs::write(fixture_output.join("stale-output"), "artifact").unwrap();
        fs::write(root.path().join("old.so"), "artifact").unwrap();
        let mut workflow = NativeWorkflow::for_local_project(root.path()).expect("trusted fixture");
        workflow
            .propose_native_change(NativeChange::new(
                "ship",
                diff("pub const INITIAL: u8 = 2;\n"),
            ))
            .expect("proposal");
        workflow.approve().expect("approve");
        let build = workflow.build_and_test().expect("build");
        assert!(build.ok, "{:?}", build.diagnostics);
        let artifact = build.artifact.expect("Cargo cdylib");
        assert!(artifact.path.is_file());
        assert!(!artifact.path.starts_with(root.path()));
        assert_eq!(
            artifact
                .inputs
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "Cargo.lock",
                "Cargo.toml",
                "src/abi.rs",
                "src/lib.rs",
                SETTING_PATH
            ]
        );
        workflow.surface_diagnostics().expect("surface");
        workflow.restart().expect("restart");
        assert_eq!(fs::read_dir(&fixture_output).unwrap().count(), 1);
        assert_eq!(
            fs::read_to_string(fixture_output.join("stale-output")).unwrap(),
            "artifact"
        );
        assert_eq!(
            fs::read_to_string(root.path().join("old.so")).unwrap(),
            "artifact"
        );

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
    fn failed_compile_and_failed_test_keep_last_known_good() {
        let root = project();
        let original_tree = contents(root.path());
        let mut workflow = NativeWorkflow::for_local_project(root.path()).expect("trusted fixture");
        workflow
            .propose_native_change(NativeChange::new(
                "diag",
                diff("pub const INITIAL: u8 = 3;\n"),
            ))
            .expect("proposal");
        workflow.approve().expect("approve");
        let build = workflow.build_and_test().expect("build");
        assert!(build.ok, "{:?}", build.diagnostics);
        workflow
            .surface_diagnostics()
            .expect("surface good diagnostics");
        workflow.reload().expect("load initial revision");
        let good = workflow.last_known_good().unwrap().clone();

        for (replacement, phase) in [
            ("pub const INITIAL: u8 = \"bad\";\n", "build"),
            ("pub const INITIAL: u8 = 0;\n", "test"),
        ] {
            workflow
                .propose_native_change(NativeChange::new("broken", diff(replacement)))
                .unwrap();
            workflow.approve().unwrap();
            let failed = workflow.build_and_test().expect("return diagnostics");
            assert!(!failed.ok);
            assert!(failed.artifact.is_none());
            assert!(workflow.surfaced_diagnostics().is_empty());
            let surfaced = workflow.surface_diagnostics().expect("surface failure");
            assert_eq!(surfaced, failed.diagnostics.as_slice());
            assert!(surfaced
                .iter()
                .any(|d| d.message.starts_with(&format!("cargo {phase} failed:"))));
            if phase == "build" {
                assert!(surfaced.iter().any(|d| {
                    d.severity == Severity::Error
                        && d.location
                            .as_deref()
                            .is_some_and(|location| location.starts_with(SETTING_PATH))
                }));
            } else {
                assert!(surfaced
                    .iter()
                    .any(|d| d.message.contains("initial_state_must_be_positive")));
            }
            assert!(matches!(workflow.reload(), Err(WorkflowError::NotBuilt)));
            assert!(matches!(workflow.restart(), Err(WorkflowError::NotBuilt)));
            assert_eq!(workflow.last_known_good(), Some(&good));
            assert!(good.path.is_file());
            assert_eq!(
                workflow
                    .active
                    .as_ref()
                    .unwrap()
                    .plugin
                    .snapshot(INSTANCE)
                    .unwrap(),
                [3]
            );
            assert_eq!(contents(root.path()), original_tree, "source tree changed");
        }
    }
}
