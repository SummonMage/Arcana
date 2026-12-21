//! Project manifest, scene data model, stable IDs and validation.
//!
//! This crate is the shared vocabulary for the whole workspace: every other
//! crate consumes `Manifest`, `ProjectId`, `Scene` and the validation report
//! defined here. It has no Bevy, editor or inference dependencies.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A project identifier: a stable, human-usable slug.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProjectId(pub String);

impl ProjectId {
    /// Validate that the slug is usable as a directory/project name.
    pub fn validate(&self) -> Result<(), ProjectError> {
        if self.0.is_empty() {
            return Err(ProjectError::EmptyId);
        }
        if !self
            .0
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(ProjectError::InvalidId(self.0.clone()));
        }
        Ok(())
    }
}

impl std::fmt::Display for ProjectId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Semver-ish version triple used for the project format and engine pin.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// `arcana.toml` project manifest.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Project identity.
    pub project: ProjectId,
    /// Project file format version.
    pub format: Version,
    /// Locked Arcana engine version.
    pub engine: Version,
    /// Entry scene relative to the project root.
    pub entry_scene: String,
    /// Bevy version the project targets (informational; workspace pins the build).
    #[serde(default)]
    pub bevy: Option<String>,
    /// Optional license note for the game content.
    #[serde(default)]
    pub license: Option<String>,
}

impl Manifest {
    /// Parse a manifest from TOML text.
    pub fn from_toml(text: &str) -> Result<Self, ProjectError> {
        toml::from_str(text).map_err(|e| ProjectError::Manifest(e.to_string()))
    }

    /// Serialize back to TOML text.
    pub fn to_toml(&self) -> Result<String, ProjectError> {
        toml::to_string_pretty(self).map_err(|e| ProjectError::Manifest(e.to_string()))
    }
}

/// Stable entity reference used by scenes and prefabs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntityId(pub String);

/// Stable asset reference; scenes refer to assets by ID, not path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AssetId(pub String);

/// A component value stored as JSON data.
pub type ComponentData = serde_json::Value;

/// One component attached to an entity in a scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Component {
    /// Component type name, e.g. `"Transform"`.
    pub kind: String,
    /// JSON payload validated against the component schema.
    pub data: ComponentData,
}

/// An entity within a scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub id: EntityId,
    /// Optional prefab this entity instantiates.
    #[serde(default)]
    pub prefab: Option<String>,
    pub components: Vec<Component>,
}

/// A scene: a collection of entities referencing stable asset IDs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub entities: Vec<Entity>,
}

impl Scene {
    /// Parse a scene from JSON text (the on-disk `*.scene.json` shape).
    pub fn from_json(text: &str) -> Result<Self, ProjectError> {
        serde_json::from_str(text).map_err(|e| ProjectError::Scene(e.to_string()))
    }

    /// Serialize the scene back to pretty JSON text.
    pub fn to_json(&self) -> Result<String, ProjectError> {
        serde_json::to_string_pretty(self).map_err(|e| ProjectError::Scene(e.to_string()))
    }
}

/// A race definition: the ordered checkpoints a racer must pass, an optional
/// time limit, and the behaviors the race supports.
///
/// Checkpoints are **stable references** to scene entities — the racer must pass
/// through them in order. Runtime entity handles stay out of saved files: the
/// race refers to entities by their stable [`EntityId`], so a saved race stays
/// valid across loads and edits.
///
/// A race is data, not code: it can be hand-authored, saved, loaded, edited and
/// undone, and no compiler or inference call is needed to play it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Race {
    /// The ordered checkpoints the racer must pass through, in order.
    ///
    /// Each entry is a stable reference to a scene entity marking that
    /// checkpoint's position. An empty list is a valid race with no checkpoints.
    #[serde(default)]
    pub checkpoints: Vec<EntityId>,
    /// The time limit in milliseconds, or `None` for no limit.
    #[serde(default)]
    pub time_limit_ms: Option<u64>,
    /// The names of the behaviors this race supports (e.g. `"traffic"`,
    /// `"lap-timing"`). An empty list is valid.
    #[serde(default)]
    pub behaviors: Vec<String>,
}

impl Race {
    /// Parse a race from JSON text (the on-disk `race.json` shape).
    pub fn from_json(text: &str) -> Result<Self, ProjectError> {
        serde_json::from_str(text).map_err(|e| ProjectError::Race(e.to_string()))
    }

    /// Serialize the race back to pretty JSON text.
    pub fn to_json(&self) -> Result<String, ProjectError> {
        serde_json::to_string_pretty(self).map_err(|e| ProjectError::Race(e.to_string()))
    }
}

/// A validation problem found in a manifest, scene or asset record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    /// Dotted path to the offending value, when known.
    pub path: Option<String>,
    pub message: String,
}

/// Result of validating a project.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub issues: Vec<Issue>,
}

impl Report {
    pub fn is_valid(&self) -> bool {
        self.issues.is_empty()
    }

    pub fn push(&mut self, path: Option<&str>, message: impl Into<String>) {
        self.issues.push(Issue {
            path: path.map(str::to_string),
            message: message.into(),
        });
    }
}

/// Errors produced while loading or validating a project.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("project id is empty")]
    EmptyId,
    #[error("invalid project id {0:?}: expected lowercase ascii, digits, '-' or '_'")]
    InvalidId(String),
    #[error("manifest error: {0}")]
    Manifest(String),
    #[error("scene error: {0}")]
    Scene(String),
    #[error("race error: {0}")]
    Race(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Validate a scene: unique entity IDs, non-empty names, components present.
pub fn validate_scene(scene: &Scene) -> Report {
    let mut report = Report::default();
    if scene.name.trim().is_empty() {
        report.push(None, "scene name must not be empty");
    }
    let mut seen = std::collections::HashSet::new();
    for (i, e) in scene.entities.iter().enumerate() {
        if e.id.0.trim().is_empty() {
            report.push(Some(&format!("entities[{i}].id")), "entity id is empty");
        }
        if e.prefab.as_ref().is_some_and(|id| id.trim().is_empty()) {
            report.push(Some(&format!("entities[{i}].prefab")), "prefab id is empty");
        }
        for (j, component) in e.components.iter().enumerate() {
            if component.kind.trim().is_empty() {
                report.push(
                    Some(&format!("entities[{i}].components[{j}].kind")),
                    "component kind is empty",
                );
            }
        }
        if !seen.insert(e.id.0.clone()) {
            report.push(
                Some(&format!("entities[{}].id", i)),
                format!("duplicate entity id {:?}", e.id.0),
            );
        }
        if e.components.is_empty() {
            report.push(
                Some(&format!("entities[{}]", i)),
                format!("entity {:?} has no components", e.id.0),
            );
        }
    }
    report
}

/// Validate a race against the scene it runs in.
///
/// Checks that every checkpoint reference resolves to a scene entity, that no
/// checkpoint is listed twice, that a time limit is positive when present, and
/// that behavior names are non-empty. An invalid checkpoint reference is a
/// reported issue — the caller decides whether to apply the race or keep the
/// previous one, which is what lets a bad edit leave the running race unchanged.
pub fn validate_race(race: &Race, scene: &Scene) -> Report {
    let mut report = Report::default();

    let entities: std::collections::HashSet<&str> =
        scene.entities.iter().map(|e| e.id.0.as_str()).collect();
    let mut seen = std::collections::HashSet::new();
    for (i, checkpoint) in race.checkpoints.iter().enumerate() {
        if !entities.contains(checkpoint.0.as_str()) {
            report.push(
                Some(&format!("checkpoints[{i}]")),
                format!(
                    "checkpoint {:?} does not match a scene entity",
                    checkpoint.0
                ),
            );
        }
        if !seen.insert(checkpoint.0.clone()) {
            report.push(
                Some(&format!("checkpoints[{i}]")),
                format!("duplicate checkpoint {:?}", checkpoint.0),
            );
        }
    }

    if let Some(limit) = race.time_limit_ms {
        if limit == 0 {
            report.push(Some("time_limit_ms"), "time limit must be positive");
        }
    }

    for (i, behavior) in race.behaviors.iter().enumerate() {
        if behavior.trim().is_empty() {
            report.push(
                Some(&format!("behaviors[{i}]")),
                "behavior name must not be empty".to_string(),
            );
        }
    }

    report
}

/// An undoable editor for a race running in a scene.
///
/// The editor holds the current race and an undo stack of the races it replaced.
/// Each edit is applied to a candidate race, validated against the scene with
/// [`validate_race`], and committed only if the candidate is valid. An edit that
/// leaves an invalid checkpoint reference — or any other issue — is reported and
/// the running race is left unchanged, with nothing pushed to the undo stack.
///
/// This is the editing half of a data-driven race: a hand-authored race can be
/// edited, undone and saved without a compiler or an inference call, and a bad
/// edit never disturbs the race that is running.
#[derive(Debug, Clone)]
pub struct RaceEditor {
    /// The scene the race's checkpoints are validated against.
    scene: Scene,
    /// The race the editor currently holds.
    current: Race,
    /// The races the current one replaced, most recent last, for undo.
    undo_stack: Vec<Race>,
}

impl RaceEditor {
    /// Create an editor for `race` running in `scene`.
    #[must_use]
    pub fn new(scene: Scene, race: Race) -> Self {
        Self {
            scene,
            current: race,
            undo_stack: Vec::new(),
        }
    }

    /// The race the editor currently holds.
    #[must_use]
    pub fn race(&self) -> &Race {
        &self.current
    }

    /// The scene the race runs in.
    #[must_use]
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Apply `edit` to the race, validate the result against the scene, and
    /// commit it if it is valid.
    ///
    /// The edit is applied to a candidate copy of the running race. If the
    /// candidate has issues, they are returned and the running race is left
    /// unchanged — the undo stack is untouched, so a rejected edit is invisible
    /// to undo. On success the race the edit replaced is pushed onto the undo
    /// stack and the candidate becomes the running race.
    pub fn apply(&mut self, edit: impl FnOnce(&mut Race)) -> Result<(), Vec<Issue>> {
        let mut candidate = self.current.clone();
        edit(&mut candidate);
        let report = validate_race(&candidate, &self.scene);
        if report.is_valid() {
            self.undo_stack
                .push(std::mem::replace(&mut self.current, candidate));
            Ok(())
        } else {
            Err(report.issues)
        }
    }

    /// Undo the last committed edit, returning the race the editor reverts to.
    ///
    /// Returns `None` when there is nothing to undo. The undone race is removed
    /// from the undo stack; redo is not tracked, so an undone edit is gone.
    pub fn undo(&mut self) -> Option<Race> {
        let previous = self.undo_stack.pop()?;
        self.current = previous.clone();
        Some(previous)
    }

    /// Whether there is a committed edit to undo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Serialize the running race, for saving to a project's `race.json`.
    pub fn save(&self) -> Result<String, ProjectError> {
        self.current.to_json()
    }
}

/// Whether an edit to a race preserves the racer's progress.
///
/// This is the explicit rule Phase 2 asks for: which changes let a running race
/// keep going, and which require a restart.
///
/// Progress is preserved when the new checkpoint sequence has the old one as a
/// **prefix** — the checkpoints the racer has already passed, and the ones it
/// must still pass, are unchanged, and only *trailing* checkpoints may be added.
/// Changing the time limit or the supported behaviors always preserves progress,
/// because they do not touch the checkpoint geometry.
///
/// An edit that reorders checkpoints, inserts one into the middle, removes one,
/// or replaces one **requires a restart**: the racer's position in the sequence
/// is invalidated, so the race starts over from the beginning.
///
/// ```
/// use arcana_project::{edit_preserves_progress, EntityId, Race};
///
/// let before = Race {
///     checkpoints: vec![EntityId("gate-0".into()), EntityId("gate-1".into())],
///     ..Default::default()
/// };
///
/// // Appending a trailing checkpoint preserves progress.
/// let mut after = before.clone();
/// after.checkpoints.push(EntityId("gate-2".into()));
/// assert!(edit_preserves_progress(&before, &after));
///
/// // Reordering the checkpoints requires a restart.
/// let mut reordered = before.clone();
/// reordered.checkpoints.reverse();
/// assert!(!edit_preserves_progress(&before, &reordered));
/// ```
#[must_use]
pub fn edit_preserves_progress(before: &Race, after: &Race) -> bool {
    // The new sequence must be at least as long as the old one, and agree with
    // it on every position the old sequence occupied: the old sequence is a
    // prefix of the new one. Time-limit and behavior changes leave the
    // checkpoints equal, so they are a prefix of themselves and preserve
    // progress.
    after.checkpoints.len() >= before.checkpoints.len()
        && after
            .checkpoints
            .iter()
            .zip(&before.checkpoints)
            .all(|(after, before)| after == before)
}

/// Canonical project-relative paths, shared by the loader and tooling.
///
/// A project directory always contains an `arcana.toml` manifest; the entry
/// scene lives at `scenes/main.scene.json` unless the manifest overrides
/// `entry_scene`.
pub const PROJECT_MANIFEST: &str = "arcana.toml";
pub const MAIN_SCENE: &str = "scenes/main.scene.json";
/// The optional project-relative race definition, loaded when present.
pub const RACE_FILE: &str = "race.json";

/// The default entry-scene path for a project directory.
///
/// This is `project_dir/scenes/main.scene.json`; the manifest's `entry_scene`
/// may point elsewhere, in which case [`load_project`] follows the manifest.
pub fn default_scene_path(project_dir: &Path) -> PathBuf {
    project_dir.join(MAIN_SCENE)
}

/// A project loaded from disk: its manifest, entry scene, resolved scene path,
/// and any validation issues.
///
/// [`load_project`] parses the manifest and entry scene — a missing or
/// unparsable file is a hard [`ProjectError`] — and records schema validation
/// issues in [`LoadedProject::errors`] rather than raising them, so a headless
/// runner can boot, report the problems and keep ticking. [`LoadedProject`] also
/// implements [`Default`], yielding an empty project: that is what a tolerant
/// loader falls back to when the files cannot be read.
#[derive(Debug, Clone, Default)]
pub struct LoadedProject {
    /// The project root this was loaded from.
    pub project_dir: PathBuf,
    /// The parsed manifest.
    pub manifest: Manifest,
    /// The parsed entry scene.
    pub scene: Scene,
    /// The resolved entry-scene path (the manifest's `entry_scene`, or the
    /// default [`MAIN_SCENE`]).
    pub scene_path: PathBuf,
    /// The parsed race definition, when the project has one ([`RACE_FILE`]).
    pub race: Option<Race>,
    /// Schema validation issues (empty on a clean project).
    pub errors: Vec<String>,
}

/// `LoadedProject` doubles as a Bevy `Resource` when the `bevy` feature is on,
/// so the runtime can insert it into a `World` and read it back with
/// `World::get_resource`. The impl is manual rather than `#[derive(Resource)]`
/// to keep this data crate's Bevy coupling to a single marker trait.
#[cfg(feature = "bevy")]
impl bevy_ecs::system::Resource for LoadedProject {}

/// Resolve a project-relative path without following symlinks. Missing files
/// are left to the caller since some project inputs are optional.
pub fn project_file(root: &Path, relative: &str) -> Result<PathBuf, ProjectError> {
    let invalid = || ProjectError::Manifest(format!("unsafe project path: {relative:?}"));
    if relative.contains(['\\', ':', '\0']) {
        return Err(invalid());
    }
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        if matches!(part, "" | "." | "..") {
            return Err(invalid());
        }
        path.push(part);
        match path.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return Err(invalid()),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(path)
}

/// Load and validate the project rooted at `project_dir`.
///
/// Returns `Err` when the manifest ([`PROJECT_MANIFEST`]) or entry scene is
/// missing or unparsable. Schema validation issues are *not* errors: they are
/// returned in [`LoadedProject::errors`] on `Ok`, so callers can surface them
/// without failing the load. The entry scene is `manifest.entry_scene` when set,
/// otherwise [`default_scene_path`].
pub fn load_project(project_dir: &Path) -> Result<LoadedProject, ProjectError> {
    let manifest_path = project_file(project_dir, PROJECT_MANIFEST)?;
    let manifest_text = std::fs::read_to_string(&manifest_path).map_err(|_| {
        ProjectError::Manifest(format!(
            "missing project manifest: {}",
            manifest_path.display()
        ))
    })?;
    let manifest = Manifest::from_toml(&manifest_text)?;

    let scene_rel = if manifest.entry_scene.trim().is_empty() {
        MAIN_SCENE
    } else {
        manifest.entry_scene.as_str()
    };
    let scene_path = project_file(project_dir, scene_rel)?;
    let scene_text = std::fs::read_to_string(&scene_path).map_err(|_| {
        ProjectError::Scene(format!("missing scene file: {}", scene_path.display()))
    })?;
    let scene = Scene::from_json(&scene_text)?;

    let mut errors = validate_scene(&scene)
        .issues
        .into_iter()
        .map(|issue| issue.message)
        .collect::<Vec<_>>();

    // The race is optional: a project without a `race.json` simply has no race.
    // When present it is parsed (a hard error if unparsable) and validated
    // against the scene, with issues recorded alongside the scene's.
    let race_path = project_file(project_dir, RACE_FILE)?;
    let race = match std::fs::read_to_string(&race_path) {
        Ok(race_text) => {
            let race = Race::from_json(&race_text)
                .map_err(|e| ProjectError::Race(format!("{}: {e}", race_path.display())))?;
            errors.extend(
                validate_race(&race, &scene)
                    .issues
                    .into_iter()
                    .map(|issue| issue.message),
            );
            Some(race)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };

    Ok(LoadedProject {
        project_dir: project_dir.to_path_buf(),
        manifest,
        scene,
        scene_path,
        race,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip() {
        let m = Manifest {
            project: ProjectId("driving-demo".into()),
            format: Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
            engine: Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
            entry_scene: "scenes/main.scene.json".into(),
            bevy: Some("0.15.3".into()),
            license: Some("MIT".into()),
        };
        let text = m.to_toml().unwrap();
        let back = Manifest::from_toml(&text).unwrap();
        assert_eq!(m, back);
    }

    #[test]
    fn id_validation() {
        assert!(ProjectId("ok-name_1".into()).validate().is_ok());
        assert!(ProjectId("Has Caps".into()).validate().is_err());
        assert!(ProjectId("".into()).validate().is_err());
    }

    #[test]
    fn scene_validation_rejects_empty_identifiers() {
        let scene = Scene {
            name: "main".into(),
            entities: vec![Entity {
                id: EntityId(String::new()),
                prefab: Some(String::new()),
                components: vec![Component {
                    kind: String::new(),
                    data: serde_json::json!({}),
                }],
            }],
        };
        let report = validate_scene(&scene);
        assert_eq!(report.issues[0].path.as_deref(), Some("entities[0].id"));
        assert_eq!(report.issues[1].path.as_deref(), Some("entities[0].prefab"));
        assert_eq!(
            report.issues[2].path.as_deref(),
            Some("entities[0].components[0].kind")
        );
    }

    #[test]
    fn scene_validation_flags_duplicates() {
        let scene = Scene {
            name: "main".into(),
            entities: vec![
                Entity {
                    id: EntityId("a".into()),
                    prefab: None,
                    components: vec![Component {
                        kind: "Transform".into(),
                        data: serde_json::json!({}),
                    }],
                },
                Entity {
                    id: EntityId("a".into()),
                    prefab: None,
                    components: vec![],
                },
            ],
        };
        let report = validate_scene(&scene);
        assert!(!report.is_valid());
        assert_eq!(report.issues.len(), 2);
    }

    /// A scene with two checkpoint entities, for the race tests.
    fn checkpoint_scene() -> Scene {
        Scene {
            name: "race".into(),
            entities: vec![
                Entity {
                    id: EntityId("start".into()),
                    prefab: None,
                    components: vec![Component {
                        kind: "Transform".into(),
                        data: serde_json::json!({}),
                    }],
                },
                Entity {
                    id: EntityId("gate-1".into()),
                    prefab: None,
                    components: vec![Component {
                        kind: "Transform".into(),
                        data: serde_json::json!({}),
                    }],
                },
                Entity {
                    id: EntityId("gate-2".into()),
                    prefab: None,
                    components: vec![Component {
                        kind: "Transform".into(),
                        data: serde_json::json!({}),
                    }],
                },
            ],
        }
    }

    #[test]
    fn race_roundtrip() {
        let race = Race {
            checkpoints: vec![EntityId("gate-1".into()), EntityId("gate-2".into())],
            time_limit_ms: Some(180_000),
            behaviors: vec!["traffic".into(), "lap-timing".into()],
        };
        let text = race.to_json().unwrap();
        let back = Race::from_json(&text).unwrap();
        assert_eq!(race, back);
    }

    #[test]
    fn race_fields_default_when_omitted() {
        // A race.json that only names checkpoints leaves the time limit and
        // behaviors at their defaults rather than failing to parse.
        let race = Race::from_json(r#"{ "checkpoints": ["gate-1"] }"#).unwrap();
        assert_eq!(race.checkpoints, vec![EntityId("gate-1".into())]);
        assert_eq!(race.time_limit_ms, None);
        assert!(race.behaviors.is_empty());
    }

    #[test]
    fn validate_race_accepts_a_valid_race() {
        let scene = checkpoint_scene();
        let race = Race {
            checkpoints: vec![EntityId("gate-1".into()), EntityId("gate-2".into())],
            time_limit_ms: Some(180_000),
            behaviors: vec!["traffic".into()],
        };
        let report = validate_race(&race, &scene);
        assert!(report.is_valid(), "unexpected issues: {:?}", report.issues);
    }

    #[test]
    fn validate_race_rejects_an_unknown_checkpoint() {
        let scene = checkpoint_scene();
        let race = Race {
            checkpoints: vec![EntityId("gate-1".into()), EntityId("nowhere".into())],
            ..Default::default()
        };
        let report = validate_race(&race, &scene);
        assert!(!report.is_valid());
        assert_eq!(
            report.issues.len(),
            1,
            "only the unknown checkpoint is flagged"
        );
        assert!(report.issues[0].message.contains("nowhere"));
    }

    #[test]
    fn validate_race_rejects_a_duplicate_checkpoint() {
        let scene = checkpoint_scene();
        let race = Race {
            checkpoints: vec![EntityId("gate-1".into()), EntityId("gate-1".into())],
            ..Default::default()
        };
        let report = validate_race(&race, &scene);
        assert!(!report.is_valid());
        assert!(report
            .issues
            .iter()
            .any(|i| i.message.contains("duplicate")));
    }

    #[test]
    fn validate_race_rejects_a_nonpositive_time_limit() {
        let scene = checkpoint_scene();
        let race = Race {
            time_limit_ms: Some(0),
            ..Default::default()
        };
        let report = validate_race(&race, &scene);
        assert!(!report.is_valid());
        assert!(report
            .issues
            .iter()
            .any(|i| i.path.as_deref() == Some("time_limit_ms")));
    }

    #[test]
    fn validate_race_rejects_an_empty_behavior_name() {
        let scene = checkpoint_scene();
        let race = Race {
            behaviors: vec!["".into()],
            ..Default::default()
        };
        let report = validate_race(&race, &scene);
        assert!(!report.is_valid());
        assert!(report.issues.iter().any(|i| i.message.contains("behavior")));
    }

    #[test]
    fn race_editor_applies_and_undoes_an_edit() {
        let scene = checkpoint_scene();
        let original = Race::default();
        let mut editor = RaceEditor::new(scene, original.clone());
        assert!(!editor.can_undo(), "a fresh editor has nothing to undo");

        // Add a valid checkpoint: the edit commits.
        editor
            .apply(|race| race.checkpoints.push(EntityId("gate-1".into())))
            .expect("a valid checkpoint is accepted");
        assert_eq!(editor.race().checkpoints, vec![EntityId("gate-1".into())]);
        assert!(editor.can_undo(), "a committed edit is undoable");

        // Undo reverts to the original race.
        let reverted = editor.undo().expect("there is an edit to undo");
        assert_eq!(reverted, original, "undo returns the race it reverts to");
        assert_eq!(
            editor.race(),
            &original,
            "the editor holds the original race again"
        );
        assert!(!editor.can_undo());
    }

    #[test]
    fn an_invalid_checkpoint_reference_leaves_the_race_unchanged() {
        let scene = checkpoint_scene();
        let original = Race::default();
        let mut editor = RaceEditor::new(scene, original.clone());

        // Reference a checkpoint that is not a scene entity: the edit is rejected.
        let issues = editor
            .apply(|race| race.checkpoints.push(EntityId("nowhere".into())))
            .expect_err("an unknown checkpoint is rejected");
        assert_eq!(issues.len(), 1, "only the unknown checkpoint is flagged");
        assert!(issues[0].message.contains("nowhere"));

        // The running race is unchanged, and the rejected edit is invisible to undo.
        assert_eq!(editor.race(), &original);
        assert!(!editor.can_undo());
        assert!(
            editor.undo().is_none(),
            "a rejected edit leaves nothing to undo"
        );
    }

    #[test]
    fn race_editor_undo_reverts_edits_in_reverse_order() {
        let scene = checkpoint_scene();
        let mut editor = RaceEditor::new(scene, Race::default());

        editor
            .apply(|race| race.time_limit_ms = Some(1000))
            .unwrap();
        editor
            .apply(|race| race.behaviors.push("traffic".into()))
            .unwrap();
        editor
            .apply(|race| race.checkpoints.push(EntityId("gate-1".into())))
            .unwrap();
        assert_eq!(editor.race().time_limit_ms, Some(1000));

        // Undo reverts in reverse order: the checkpoint edit first, then the
        // behavior edit, then the time-limit edit.
        editor.undo();
        assert!(
            editor.race().checkpoints.is_empty(),
            "the checkpoint edit is undone first"
        );
        assert_eq!(editor.race().time_limit_ms, Some(1000));
        editor.undo();
        assert!(
            editor.race().behaviors.is_empty(),
            "the behavior edit is undone next"
        );
        assert_eq!(editor.race().time_limit_ms, Some(1000));
        editor.undo();
        assert_eq!(
            editor.race().time_limit_ms,
            None,
            "the time-limit edit is undone last"
        );
        assert!(!editor.can_undo());
    }

    #[test]
    fn race_editor_save_roundtrips() {
        let scene = checkpoint_scene();
        let race = Race {
            checkpoints: vec![EntityId("gate-1".into()), EntityId("gate-2".into())],
            time_limit_ms: Some(180_000),
            behaviors: vec!["traffic".into()],
        };
        let editor = RaceEditor::new(scene, race.clone());
        let saved = editor.save().expect("the race serializes");
        let back = Race::from_json(&saved).expect("the saved race parses");
        assert_eq!(back, race, "a saved race round-trips to the same race");
    }

    #[test]
    fn a_time_limit_or_behavior_change_preserves_progress() {
        let race = Race {
            checkpoints: vec![EntityId("gate-0".into()), EntityId("gate-1".into())],
            time_limit_ms: Some(1_000),
            ..Default::default()
        };
        // Changing the time limit or the behaviors does not touch the checkpoints,
        // so progress is preserved.
        let mut retimed = race.clone();
        retimed.time_limit_ms = Some(2_000);
        assert!(edit_preserves_progress(&race, &retimed));

        let mut rebehaviored = race.clone();
        rebehaviored.behaviors.push("traffic".into());
        assert!(edit_preserves_progress(&race, &rebehaviored));
    }

    #[test]
    fn appending_a_trailing_checkpoint_preserves_progress() {
        let race = Race {
            checkpoints: vec![EntityId("gate-0".into()), EntityId("gate-1".into())],
            ..Default::default()
        };
        let mut extended = race.clone();
        extended.checkpoints.push(EntityId("gate-2".into()));
        assert!(
            edit_preserves_progress(&race, &extended),
            "appending preserves progress"
        );
    }

    #[test]
    fn reordering_removing_or_replacing_a_checkpoint_requires_a_restart() {
        let race = Race {
            checkpoints: vec![EntityId("gate-0".into()), EntityId("gate-1".into())],
            ..Default::default()
        };

        // Reordering.
        let mut reordered = race.clone();
        reordered.checkpoints.reverse();
        assert!(
            !edit_preserves_progress(&race, &reordered),
            "reordering restarts"
        );

        // Removing.
        let mut shortened = race.clone();
        shortened.checkpoints.pop();
        assert!(
            !edit_preserves_progress(&race, &shortened),
            "removing restarts"
        );

        // Replacing a checkpoint.
        let mut replaced = race.clone();
        replaced.checkpoints[1] = EntityId("gate-9".into());
        assert!(
            !edit_preserves_progress(&race, &replaced),
            "replacing restarts"
        );
    }
}
