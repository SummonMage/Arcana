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

/// Canonical project-relative paths, shared by the loader and tooling.
///
/// A project directory always contains an `arcana.toml` manifest; the entry
/// scene lives at `scenes/main.scene.json` unless the manifest overrides
/// `entry_scene`.
pub const PROJECT_MANIFEST: &str = "arcana.toml";
pub const MAIN_SCENE: &str = "scenes/main.scene.json";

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
    /// Schema validation issues (empty on a clean project).
    pub errors: Vec<String>,
}

/// `LoadedProject` doubles as a Bevy `Resource` when the `bevy` feature is on,
/// so the runtime can insert it into a `World` and read it back with
/// `World::get_resource`. The impl is manual rather than `#[derive(Resource)]`
/// to keep this data crate's Bevy coupling to a single marker trait.
#[cfg(feature = "bevy")]
impl bevy_ecs::system::Resource for LoadedProject {}

/// Load and validate the project rooted at `project_dir`.
///
/// Returns `Err` when the manifest ([`PROJECT_MANIFEST`]) or entry scene is
/// missing or unparsable. Schema validation issues are *not* errors: they are
/// returned in [`LoadedProject::errors`] on `Ok`, so callers can surface them
/// without failing the load. The entry scene is `manifest.entry_scene` when set,
/// otherwise [`default_scene_path`].
pub fn load_project(project_dir: &Path) -> Result<LoadedProject, ProjectError> {
    let manifest_path = project_dir.join(PROJECT_MANIFEST);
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
    let scene_path = project_dir.join(scene_rel);
    let scene_text = std::fs::read_to_string(&scene_path).map_err(|_| {
        ProjectError::Scene(format!("missing scene file: {}", scene_path.display()))
    })?;
    let scene = Scene::from_json(&scene_text)?;

    let errors = validate_scene(&scene)
        .issues
        .into_iter()
        .map(|issue| issue.message)
        .collect();

    Ok(LoadedProject {
        project_dir: project_dir.to_path_buf(),
        manifest,
        scene,
        scene_path,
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
            format: Version { major: 0, minor: 1, patch: 0 },
            engine: Version { major: 0, minor: 1, patch: 0 },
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
    fn scene_validation_flags_duplicates() {
        let scene = Scene {
            name: "main".into(),
            entities: vec![
                Entity {
                    id: EntityId("a".into()),
                    prefab: None,
                    components: vec![Component { kind: "Transform".into(), data: serde_json::json!({}) }],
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
}