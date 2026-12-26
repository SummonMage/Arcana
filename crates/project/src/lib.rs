//! Project manifest, scene data model, stable IDs and validation.
//!
//! This crate is the shared vocabulary for the whole workspace: every other
//! crate consumes `Manifest`, `ProjectId`, `Scene` and the validation report
//! defined here. It has no Bevy, editor or inference dependencies.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub mod bevy_camera;
pub mod bevy_controls;
pub mod bevy_gizmo;
pub mod bevy_hud;
pub mod bevy_lab;
pub mod bevy_light;
pub mod bevy_flat;
pub mod bevy_mesh;
pub mod bevy_motion;
pub mod bevy_playback;
pub mod bevy_sprite;
pub mod terrain;

/// A data-only scene plugin that replaces its host entity's marker with a
/// horizontal platform. `top` is the walkable surface, not the mesh center.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalkablePlatform {
    pub top: [f32; 3],
    pub size: [f32; 2],
}

impl WalkablePlatform {
    pub const KIND: &'static str = "WalkablePlatform";
    pub const THICKNESS: f32 = 0.2;
    pub const GRID_SIZE: f32 = 40.0;

    pub fn from_data(data: &serde_json::Value) -> Option<Self> {
        let platform: Self = serde_json::from_value(data.clone()).ok()?;
        platform.is_valid().then_some(platform)
    }

    pub fn is_valid(self) -> bool {
        self.top
            .iter()
            .all(|coordinate| coordinate.abs() <= 10_000.0)
            && self.size.iter().all(|size| (0.1..=1_000.0).contains(size))
    }

    pub fn from_entity(entity: &Entity) -> Option<Self> {
        Self::from_data(
            &entity
                .components
                .iter()
                .find(|c| c.kind == Self::KIND)?
                .data,
        )
    }

    pub fn center(self) -> [f32; 3] {
        [
            self.top[0],
            self.top[1] - Self::THICKNESS / 2.0,
            self.top[2],
        ]
    }

    pub fn dimensions(self) -> [f32; 3] {
        [self.size[0], Self::THICKNESS, self.size[1]]
    }

    pub fn contains(self, x: f32, z: f32) -> bool {
        (x - self.top[0]).abs() <= self.size[0] / 2.0
            && (z - self.top[2]).abs() <= self.size[1] / 2.0
    }
}

mod player_customization;
pub use player_customization::{PlayerCustomization, PlayerCustomizationPreset};
mod player_visual;
pub use player_visual::{PlayerVisual, PlayerVisualPart, PlayerVisualPreset, PlayerVisualShape};

/// WASD walking controller. `spawn` is the bottom center of the player.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerController {
    pub spawn: [f32; 3],
    pub size: f32,
    pub speed: f32,
}

impl PlayerController {
    pub const KIND: &str = "PlayerController";

    pub fn from_data(data: &serde_json::Value) -> Option<Self> {
        let player: Self = serde_json::from_value(data.clone()).ok()?;
        player.is_valid().then_some(player)
    }

    pub fn is_valid(self) -> bool {
        self.spawn.iter().all(|value| value.abs() <= 10_000.0)
            && (0.1..=10.0).contains(&self.size)
            && (0.1..=30.0).contains(&self.speed)
    }

    pub fn from_entity(entity: &Entity) -> Option<Self> {
        Self::from_data(
            &entity
                .components
                .iter()
                .find(|c| c.kind == Self::KIND)?
                .data,
        )
    }

    pub fn center(self) -> [f32; 3] {
        let [x, y, z] = self.spawn;
        [x, y + self.size / 2.0, z]
    }
}

/// A scene-wide procedural sky, independent of the entity's transform.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkyEnvironment {
    /// sRGB sky color, with each channel in the range 0–1.
    pub color: [f32; 3],
    #[serde(default)]
    pub clouds: SkyClouds,
}

/// Legacy scenes can use a boolean; new scenes can store authored parameters
/// (even while clouds are disabled).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SkyClouds {
    Legacy(bool),
    Settings(CloudSettings),
}

impl Default for SkyClouds {
    fn default() -> Self {
        Self::Legacy(false)
    }
}

impl SkyClouds {
    pub fn settings(self) -> Option<CloudSettings> {
        match self {
            Self::Legacy(false) => None,
            Self::Legacy(true) => Some(CloudSettings::default()),
            Self::Settings(settings) => settings.enabled.then_some(settings),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudMode {
    #[default]
    Layered,
    Volumetric,
}

/// Named starting shapes; every parameter can be overridden independently.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudPreset {
    #[default]
    Classic,
    Cumulus,
    Stratus,
    Cirrus,
    Storm,
}

/// Controls for the procedural cloud layer. All parameters are optional in JSON.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "CloudOverrides")]
pub struct CloudSettings {
    pub enabled: bool,
    pub mode: CloudMode,
    pub preset: CloudPreset,
    /// Fraction of sky covered, with 0 removing clouds and 1 overcasting it.
    pub coverage: f32,
    /// Opacity at the densest points, in 0–1.
    pub density: f32,
    /// Relative cloud feature size, in 0.25–8.
    pub scale: f32,
    /// Relative cloud-layer height, in 0.25–4.
    pub altitude: f32,
    /// Edge softness in 0–1.
    pub softness: f32,
    /// Volumetric layer depth, in 0.1–4.
    pub thickness: f32,
    /// Horizontal elongation along either shape axis, in −1–1, with 0 isotropic.
    pub stretch: f32,
    /// Horizontal shape rotation in degrees, in −180–180.
    pub rotation: f32,
    /// Strength of smaller-scale structure, in 0–1.
    pub detail: f32,
    /// Rounded, broken-up cloud structure versus smoother sheets, in 0–1.
    pub billow: f32,
    /// Volumetric interior shading, in 0–1.
    pub shadow: f32,
    /// Alternate deterministic noise layout, in 0–255.
    pub seed: u8,
    /// sRGB cloud tint, with each channel in 0–1.
    pub color: [f32; 3],
    pub animated: bool,
    /// Signed horizontal wind along world X and Z, in −1–1.
    pub wind: [f32; 2],
    /// Rate of shape changes independent of wind, in 0–1.
    pub evolution: f32,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: CloudMode::Layered,
            preset: CloudPreset::Classic,
            coverage: 0.52,
            density: 0.82,
            scale: 1.0,
            altitude: 1.0,
            softness: 0.45,
            thickness: 0.8,
            stretch: 0.0,
            rotation: 0.0,
            detail: 0.5,
            billow: 0.5,
            shadow: 0.55,
            seed: 0,
            color: [1.0, 0.98, 0.95],
            animated: true,
            wind: [0.24, 0.09],
            evolution: 0.2,
        }
    }
}

// Deserialize explicit values over the chosen starting shape. The defaulted wrapper
// also accepts old settings objects, while unknown fields still fail validation.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CloudOverrides {
    preset: CloudPreset,
    enabled: CloudOverride<bool>,
    mode: CloudOverride<CloudMode>,
    coverage: CloudOverride<f32>,
    density: CloudOverride<f32>,
    scale: CloudOverride<f32>,
    altitude: CloudOverride<f32>,
    softness: CloudOverride<f32>,
    thickness: CloudOverride<f32>,
    stretch: CloudOverride<f32>,
    rotation: CloudOverride<f32>,
    detail: CloudOverride<f32>,
    billow: CloudOverride<f32>,
    shadow: CloudOverride<f32>,
    seed: CloudOverride<u8>,
    color: CloudOverride<[f32; 3]>,
    animated: CloudOverride<bool>,
    wind: CloudOverride<[f32; 2]>,
    evolution: CloudOverride<f32>,
}

// Missing fields select preset defaults; explicit null is still a type error.
struct CloudOverride<T>(Option<T>);

impl<T> Default for CloudOverride<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for CloudOverride<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(|value| Self(Some(value)))
    }
}

impl From<CloudOverrides> for CloudSettings {
    fn from(overrides: CloudOverrides) -> Self {
        let mut settings = Self::default();
        settings.apply_preset(overrides.preset);
        macro_rules! apply {
            ($($field:ident),+ $(,)?) => {
                $(if let Some(value) = overrides.$field.0 {
                    settings.$field = value;
                })+
            };
        }
        apply!(
            enabled, mode, coverage, density, scale, altitude, softness, thickness, stretch,
            rotation, detail, billow, shadow, seed, color, animated, wind, evolution,
        );
        settings
    }
}

impl CloudSettings {
    /// The authored 3D cloud look used for first-time cloud creation in Studio.
    pub fn studio_volumetric_baseline() -> Self {
        Self {
            mode: CloudMode::Volumetric,
            preset: CloudPreset::Cumulus,
            coverage: 0.12,
            density: 0.82,
            scale: 2.2,
            softness: 0.7,
            thickness: 0.8,
            detail: 0.5,
            billow: 0.85,
            shadow: 0.12,
            wind: [0.12, 0.04],
            ..Self::default()
        }
    }

    /// Replace only the shape controls, preserving render mode, lighting, tint and motion.
    pub fn apply_preset(&mut self, preset: CloudPreset) {
        let (coverage, scale, altitude, softness, thickness, stretch, rotation, detail, billow) =
            match preset {
                CloudPreset::Classic => (0.52, 1.0, 1.0, 0.45, 0.8, 0.0, 0.0, 0.5, 0.5),
                CloudPreset::Cumulus => (0.51, 1.1, 1.0, 0.25, 1.4, 0.0, 0.0, 0.76, 0.88),
                CloudPreset::Stratus => (0.73, 1.7, 0.65, 0.76, 0.25, 0.28, 0.0, 0.25, 0.12),
                CloudPreset::Cirrus => (0.46, 0.95, 2.8, 0.64, 0.22, 0.92, 24.0, 0.65, 0.32),
                CloudPreset::Storm => (0.69, 1.8, 0.85, 0.30, 3.4, 0.10, 0.0, 0.84, 0.93),
            };
        self.preset = preset;
        self.coverage = coverage;
        self.scale = scale;
        self.altitude = altitude;
        self.softness = softness;
        self.thickness = thickness;
        self.stretch = stretch;
        self.rotation = rotation;
        self.detail = detail;
        self.billow = billow;
    }

    pub fn is_valid(self) -> bool {
        [
            self.coverage,
            self.density,
            self.softness,
            self.evolution,
            self.detail,
            self.billow,
            self.shadow,
        ]
        .iter()
        .chain(&self.color)
        .all(|value| (0.0..=1.0).contains(value))
            && (0.25..=8.0).contains(&self.scale)
            && (0.25..=4.0).contains(&self.altitude)
            && (0.1..=4.0).contains(&self.thickness)
            && (-1.0..=1.0).contains(&self.stretch)
            && (-180.0..=180.0).contains(&self.rotation)
            && self.wind.iter().all(|value| (-1.0..=1.0).contains(value))
    }
}

impl SkyEnvironment {
    pub const KIND: &str = "SkyEnvironment";

    pub fn from_data(data: &serde_json::Value) -> Option<Self> {
        let sky: Self = serde_json::from_value(data.clone()).ok()?;
        let valid_color = sky
            .color
            .iter()
            .all(|channel| (0.0..=1.0).contains(channel));
        let valid_clouds = match sky.clouds {
            SkyClouds::Legacy(_) => true,
            SkyClouds::Settings(settings) => settings.is_valid(),
        };
        (valid_color && valid_clouds).then_some(sky)
    }

    pub fn from_scene(scene: &Scene) -> Option<Self> {
        scene
            .entities
            .iter()
            .flat_map(|entity| &entity.components)
            .find(|component| component.kind == Self::KIND)
            .and_then(|component| Self::from_data(&component.data))
    }
}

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

/// A placed, project-owned GLB referenced by its inventory ID.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentModel {
    pub asset_id: String,
}

impl ContentModel {
    pub const KIND: &'static str = "ContentModel";

    pub fn from_entity(entity: &Entity) -> Option<Self> {
        let component = entity.components.iter().find(|c| c.kind == Self::KIND)?;
        let model: Self = serde_json::from_value(component.data.clone()).ok()?;
        (!model.asset_id.trim().is_empty()).then_some(model)
    }
}

/// Stable address for a validated bake recipe and its immutable input IDs.
pub fn terrain_path(
    layout: terrain::TerrainLayout,
    recipe: &terrain::TerrainEditRecipe,
) -> Result<String, ProjectError> {
    use sha2::{Digest, Sha256};

    recipe
        .validate(layout)
        .map_err(|e| ProjectError::Scene(e.to_string()))?;
    let inputs =
        serde_json::to_vec(&(layout, recipe)).map_err(|e| ProjectError::Scene(e.to_string()))?;
    Ok(format!(
        "assets/terrain/{:x}.arcterrain",
        Sha256::digest(inputs)
    ))
}

mod materials;
pub use materials::{MaterialId, MaterialKind, ParticleEffect, ParticleEmitter, WaterSurface};

mod fog;
pub use fog::Fog;

mod sun_shafts;
pub use sun_shafts::SunShafts;

/// A scene: a collection of entities referencing stable asset IDs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub entities: Vec<Entity>,
}

impl Scene {
    /// Read the singleton terrain authored with this scene.
    pub fn terrain(&self) -> Result<Option<terrain::TerrainRef>, ProjectError> {
        let mut terrain = self
            .entities
            .iter()
            .flat_map(|e| &e.components)
            .filter(|c| c.kind == "Terrain");
        let Some(component) = terrain.next() else {
            return Ok(None);
        };
        if terrain.next().is_some() {
            return Err(ProjectError::Scene("multiple Terrain components".into()));
        }
        let reference: terrain::TerrainRef = serde_json::from_value(component.data.clone())
            .map_err(|e| ProjectError::Scene(format!("Terrain: {e}")))?;
        reference.validate()?;
        Ok(Some(reference))
    }

    /// Replace the singleton terrain without altering unrelated components.
    pub fn set_terrain(
        &mut self,
        reference: Option<terrain::TerrainRef>,
    ) -> Result<(), ProjectError> {
        const ID: &str = "arcana-terrain";
        let component = reference
            .map(|reference| -> Result<Component, ProjectError> {
                reference.validate()?;
                Ok(Component {
                    kind: "Terrain".into(),
                    data: serde_json::to_value(reference)
                        .map_err(|e| ProjectError::Scene(e.to_string()))?,
                })
            })
            .transpose()?;
        if self.entities.iter().any(|entity| {
            entity.id.0 == ID
                && (entity.components.len() != 1 || entity.components[0].kind != "Terrain")
        }) {
            return Err(ProjectError::Scene(format!(
                "entity ID {ID} is reserved for terrain"
            )));
        }
        self.entities.retain_mut(|entity| {
            let was_terrain = entity
                .components
                .iter()
                .any(|component| component.kind == "Terrain");
            entity
                .components
                .retain(|component| component.kind != "Terrain");
            !was_terrain || !entity.components.is_empty()
        });
        if let Some(component) = component {
            self.entities.push(Entity {
                id: EntityId(ID.into()),
                prefab: None,
                components: vec![component],
            });
        }
        Ok(())
    }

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
    if let Err(error) = scene.terrain() {
        report.push(None, error.to_string());
    }
    if scene.name.trim().is_empty() {
        report.push(None, "scene name must not be empty");
    }
    let mut seen = std::collections::HashSet::new();
    let mut player_seen = false;
    let mut light_count = 0;
    let mut camera_count = 0;
    let mut hud_count = 0;
    let mut lab_count = 0;
    let mut has_cursor = false;
    let mut sky_seen = false;
    let mut sun_shafts_seen = false;
    // Only allow backward mesh edges: no dangling references or cycles.
    let mut earlier_meshes = std::collections::HashSet::new();
    let mut follow_targets = std::collections::HashSet::new();
    for (i, e) in scene.entities.iter().enumerate() {
        if e.id.0.trim().is_empty() {
            report.push(Some(&format!("entities[{i}].id")), "entity id is empty");
        }
        if e.prefab.as_ref().is_some_and(|id| id.trim().is_empty()) {
            report.push(Some(&format!("entities[{i}].prefab")), "prefab id is empty");
        }
        let mut water_seen = false;
        let mut particles_seen = false;
        let mut player_visual_seen = false;
        let mut player_customization_seen = false;
        let mut native_kinds = std::collections::HashSet::new();
        for (j, component) in e.components.iter().enumerate() {
            let native_valid = match component.kind.as_str() {
                bevy_light::KIND => {
                    light_count += 1;
                    Some(
                        light_count <= bevy_light::MAX_LIGHTS && bevy_light::valid(&component.data),
                    )
                }
                bevy_flat::KIND => Some(bevy_flat::valid(&component.data)),
                bevy_mesh::KIND => Some(bevy_mesh::valid(&component.data)),
                bevy_mesh::PARENT => Some(
                    e.components.iter().any(|c| c.kind == bevy_mesh::KIND)
                        && bevy_mesh::parent_id(&component.data)
                            .is_some_and(|id| earlier_meshes.contains(id)),
                ),
                bevy_motion::KIND => Some(bevy_motion::valid(&component.data)),
                bevy_playback::KIND => Some(
                    e.components.iter().any(|c| c.kind == bevy_mesh::KIND)
                        && !e.components.iter().any(|c| {
                            matches!(c.kind.as_str(), bevy_mesh::PARENT | bevy_motion::KIND | bevy_controls::KIND)
                        })
                        && e.components.iter().filter(|c| c.kind == bevy_playback::KIND).count() == 1
                        && bevy_playback::parse(&component.data).is_some_and(|track| {
                            track.target().is_none_or(|id| follow_targets.contains(id))
                        }),
                ),
                bevy_controls::KIND => Some(
                    bevy_controls::valid(&component.data)
                        && e.components.iter().any(|c| c.kind == bevy_mesh::KIND)
                        && !(bevy_controls::conflicts_with_motion(&component.data)
                            && e.components.iter().any(|c| c.kind == bevy_motion::KIND)),
                ),
                bevy_gizmo::KIND => Some(bevy_gizmo::valid(&component.data)),
                bevy_sprite::KIND => Some(bevy_sprite::parse(&component.data).is_some_and(|s| {
                    s.cursor_grid.is_none() || !std::mem::replace(&mut has_cursor, true)
                })),
                bevy_camera::KIND => {
                    camera_count += 1;
                    Some(camera_count == 1 && bevy_camera::Settings::from_data(&component.data)
                        .is_some_and(|s| s.rig != Some(bevy_camera::Rig::LookAtOrigin)
                            || bevy_camera::eye(e).is_some()))
                }
                bevy_lab::KIND => {
                    lab_count += 1;
                    Some(lab_count == 1 && bevy_lab::valid(&component.data))
                }
                bevy_hud::KIND => {
                    hud_count += 1;
                    Some(hud_count == 1 && bevy_hud::valid(&component.data))
                }
                _ => None,
            };
            if let Some(valid) = native_valid {
                let problem = if !native_kinds.insert(&component.kind) {
                    Some("duplicate")
                } else if !valid {
                    Some("invalid or over-limit")
                } else {
                    None
                };
                if let Some(problem) = problem {
                    report.push(
                        Some(&format!("entities[{i}].components[{j}]")),
                        format!("{problem} {} component", component.kind),
                    );
                }
            }
            if component.kind.trim().is_empty() {
                report.push(
                    Some(&format!("entities[{i}].components[{j}].kind")),
                    "component kind is empty",
                );
            }
            if component.kind == PlayerController::KIND {
                if player_seen || PlayerController::from_data(&component.data).is_none() {
                    report.push(
                        Some(&format!("entities[{i}].components[{j}]")),
                        "invalid player controller or more than one player controller in the scene",
                    );
                }
                if e.components
                    .iter()
                    .any(|c| c.kind == WalkablePlatform::KIND)
                {
                    report.push(
                        Some(&format!("entities[{i}].components[{j}]")),
                        "a player controller cannot also be a walkable platform",
                    );
                }
                player_seen = true;
            }
            if component.kind == PlayerVisual::KIND {
                if player_visual_seen
                    || PlayerVisual::from_data(&component.data).is_none()
                    || PlayerController::from_entity(e).is_none()
                {
                    report.push(
                        Some(&format!("entities[{i}].components[{j}]")),
                        "expected one valid player visual on the player controller entity",
                    );
                }
                player_visual_seen = true;
            }
            if component.kind == PlayerCustomization::KIND {
                if player_customization_seen
                    || PlayerCustomization::from_data(&component.data).is_none()
                    || PlayerController::from_entity(e).is_none()
                {
                    report.push(
                        Some(&format!("entities[{i}].components[{j}]")),
                        "expected one valid player customization on the player controller entity",
                    );
                }
                player_customization_seen = true;
            }
            if component.kind == SkyEnvironment::KIND {
                if sky_seen || SkyEnvironment::from_data(&component.data).is_none() {
                    report.push(
                        Some(&format!("entities[{i}].components[{j}]")),
                        "expected one sky environment with sRGB color channels in 0–1 and valid optional cloud settings",
                    );
                }
                sky_seen = true;
            }
            let material_error = match component.kind.as_str() {
                WaterSurface::KIND => {
                    let invalid = water_seen || WaterSurface::from_data(&component.data).is_none();
                    water_seen = true;
                    invalid.then_some("invalid or duplicate water surface on this entity")
                }
                ParticleEmitter::KIND => {
                    let invalid =
                        particles_seen || ParticleEmitter::from_data(&component.data).is_none();
                    particles_seen = true;
                    invalid.then_some("invalid or duplicate particle emitter on this entity")
                }
                SunShafts::KIND => {
                    let invalid =
                        sun_shafts_seen || SunShafts::from_data(&component.data).is_none();
                    sun_shafts_seen = true;
                    invalid.then_some("invalid or duplicate sun shafts component in the scene")
                }
                _ => None,
            };
            if let Some(error) = material_error {
                report.push(Some(&format!("entities[{i}].components[{j}]")), error);
            }
        }
        if e.components.iter().any(|c| c.kind == bevy_mesh::KIND) {
            earlier_meshes.insert(e.id.0.as_str());
            if !e.components.iter().any(|c| {
                c.kind == bevy_mesh::PARENT
                    || (c.kind == bevy_playback::KIND
                        && bevy_playback::parse(&c.data).is_some_and(|t| t.target().is_some()))
            }) {
                follow_targets.insert(e.id.0.as_str());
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
        let platforms: Vec<_> = e
            .components
            .iter()
            .filter(|component| component.kind == WalkablePlatform::KIND)
            .collect();
        if platforms.len() > 1
            || platforms
                .first()
                .is_some_and(|component| WalkablePlatform::from_data(&component.data).is_none())
        {
            report.push(
                Some(&format!("entities[{i}].components")),
                "invalid or duplicate walkable platform plugin",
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
#[cfg_attr(feature = "bevy", derive(bevy_ecs::prelude::Resource))]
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
    fn one_window_cursor_can_coexist_with_ordinary_sprites() {
        let cursor = serde_json::json!({"kind":"BevySprite","data":{
            "texture":"crosshairs.png",
            "cursor_grid":{"columns":20,"rows":10,"gap":5,"tile":64,"fps":4}
        }});
        let mut scene: Scene = serde_json::from_value(serde_json::json!({
            "name":"main","entities":[
                {"id":"cursor","components":[cursor]},
                {"id":"sprite","components":[{"kind":"BevySprite","data":{"texture":"bird.png"}}]}
            ]
        })).unwrap();
        assert!(validate_scene(&scene).issues.is_empty());
        scene.entities[1].components[0] = serde_json::from_value(cursor).unwrap();
        let report = validate_scene(&scene);
        assert_eq!(report.issues.len(), 1);
        assert!(report.issues[0].path.as_deref().unwrap().starts_with("entities[1]"));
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

    #[test]
    fn sky_environment_validates_and_round_trips() {
        let mut scene = Scene::from_json(
            r#"{"name":"main","entities":[{"id":"sky","components":[
                {"kind":"SkyEnvironment","data":{"color":[0.2,0.5,1.0]}}
            ]}]}"#,
        )
        .unwrap();
        assert!(validate_scene(&scene).is_valid());
        assert_eq!(
            SkyEnvironment::from_scene(&scene),
            Some(SkyEnvironment {
                color: [0.2, 0.5, 1.0],
                clouds: SkyClouds::Legacy(false),
            })
        );
        scene.entities[0].components[0].data["clouds"] = true.into();
        let saved = serde_json::to_string(&scene).unwrap();
        let mut scene = Scene::from_json(&saved).unwrap();
        let sky = SkyEnvironment::from_scene(&scene).unwrap();
        assert_eq!(sky.clouds, SkyClouds::Legacy(true));
        assert_eq!(sky.clouds.settings(), Some(CloudSettings::default()));
        let mut duplicate = scene.entities[0].clone();
        duplicate.id = EntityId("another-sky".into());
        scene.entities.push(duplicate);
        assert_eq!(validate_scene(&scene).issues.len(), 1);
        scene.entities.pop();
        scene.entities[0].components[0].data["color"][1] = 1.1.into();
        assert!(!validate_scene(&scene).is_valid());
        assert!(SkyEnvironment::from_scene(&scene).is_none());
    }

    #[test]
    fn cloud_objects_default_and_round_trip_when_disabled() {
        let sky = SkyEnvironment::from_data(&serde_json::json!({
            "color": [0.2, 0.5, 1.0],
            "clouds": { "enabled": false, "animated": false, "wind": [-1, 0.5] },
        }))
        .unwrap();
        assert_eq!(
            sky.clouds,
            SkyClouds::Settings(CloudSettings {
                enabled: false,
                animated: false,
                wind: [-1.0, 0.5],
                ..CloudSettings::default()
            })
        );
        assert_eq!(sky.clouds.settings(), None);
        assert_eq!(
            SkyEnvironment::from_data(&serde_json::to_value(sky).unwrap()),
            Some(sky)
        );
        let defaults = SkyEnvironment::from_data(&serde_json::json!({
            "color": [0.2, 0.5, 1.0], "clouds": {},
        }))
        .unwrap();
        assert_eq!(defaults.clouds.settings(), Some(CloudSettings::default()));
    }

    #[test]
    fn cloud_validation_rejects_unknown_and_out_of_range_values_even_when_disabled() {
        for (key, value) in [
            ("coverage", serde_json::json!(1.1)),
            ("density", serde_json::json!(-0.1)),
            ("scale", serde_json::json!(0.0)),
            ("altitude", serde_json::json!(4.1)),
            ("softness", serde_json::json!(1.1)),
            ("color", serde_json::json!([-0.1, 0.5, 1])),
            ("wind", serde_json::json!([0, 1.1])),
            ("evolution", serde_json::json!(-0.1)),
            ("density", serde_json::Value::Null),
            ("mode", serde_json::json!("unknown")),
            ("preset", serde_json::json!("unknown")),
            ("thickness", serde_json::json!(0.0)),
            ("stretch", serde_json::json!(-1.1)),
            ("rotation", serde_json::json!(181)),
            ("detail", serde_json::json!(1.1)),
            ("billow", serde_json::json!(-0.1)),
            ("shadow", serde_json::json!(1.1)),
            ("seed", serde_json::json!(256)),
            ("unknown", serde_json::json!(0.5)),
        ] {
            let mut data = serde_json::json!({
                "color": [0.2, 0.5, 1.0], "clouds": { "enabled": false },
            });
            data["clouds"][key] = value;
            assert!(SkyEnvironment::from_data(&data).is_none(), "{key}");
        }
    }

    #[test]
    fn cloud_presets_supply_defaults_without_losing_authored_overrides() {
        let value = serde_json::json!({
            "color": [0.2, 0.5, 1.0],
            "clouds": {
                "mode": "volumetric", "preset": "cirrus", "thickness": 0.35,
                "seed": 42, "rotation": -20, "density": 0.2, "animated": false,
            },
        });
        let sky = SkyEnvironment::from_data(&value).unwrap();
        let clouds = sky.clouds.settings().unwrap();
        assert_eq!(clouds.mode, CloudMode::Volumetric);
        assert_eq!(clouds.preset, CloudPreset::Cirrus);
        assert_eq!(clouds.stretch, 0.92);
        assert_eq!(clouds.thickness, 0.35);
        assert_eq!(clouds.rotation, -20.0);
        assert_eq!(clouds.seed, 42);
        assert_eq!(
            SkyEnvironment::from_data(&serde_json::to_value(sky).unwrap()),
            Some(sky)
        );
        let mut clouds = clouds;
        clouds.apply_preset(CloudPreset::Storm);
        assert_eq!(clouds.thickness, 3.4);
        assert_eq!(clouds.mode, CloudMode::Volumetric);
        assert_eq!(clouds.density, 0.2);
        assert_eq!(clouds.seed, 42);
        assert!(!clouds.animated);
    }

    #[test]
    fn native_visual_limits_survive_round_trip_and_leave_extensions_alone() {
        use serde_json::Value;

        let scene_with = |kind: &str, data: Value, count| Scene {
            name: "Studio".into(),
            entities: (0..count)
                .map(|i| Entity {
                    id: EntityId(format!("subject-{i}")),
                    prefab: None,
                    components: vec![Component {
                        kind: kind.into(),
                        data: data.clone(),
                    }],
                })
                .collect(),
        };
        for (kind, data, cap) in [
            (
                bevy_light::KIND,
                serde_json::json!({"kind":"point"}),
                bevy_light::MAX_LIGHTS,
            ),
            (bevy_camera::KIND, serde_json::json!({"fov_degrees":60}), 1),
            (
                bevy_hud::KIND,
                serde_json::json!({"items":[{"text":"Hi"}]}),
                1,
            ),
        ] {
            let scene = scene_with(kind, data, cap + 1);
            let mut decoded: Scene =
                serde_json::from_slice(&serde_json::to_vec(&scene).unwrap()).unwrap();
            assert!(!validate_scene(&decoded).is_valid(), "{kind} limit");
            decoded.entities.pop();
            assert!(validate_scene(&decoded).is_valid(), "{kind} at capacity");
        }
        for (kind, data) in [
            (bevy_mesh::KIND, serde_json::json!({"shape":"sphere"})),
            (
                bevy_motion::KIND,
                serde_json::json!({"spin":{"degrees_per_second":45}}),
            ),
        ] {
            let mut scene = scene_with(kind, data, 1);
            assert!(validate_scene(&scene).is_valid(), "{kind}");
            let components = &mut scene.entities[0].components;
            components.push(components[0].clone());
            assert!(!validate_scene(&scene).is_valid(), "duplicate {kind}");
        }
        assert!(validate_scene(&scene_with("Extension", Value::Null, 1)).is_valid());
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
