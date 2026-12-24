//! Arcana public engine facade.
//!
//! This crate is the single import point for downstream applications (the
//! player, examples) that want to build on the Arcana engine. It re-exports
//! the core engine crates — the project data model ([`arcana_project`]) and
//! the Bevy runtime ([`arcana_runtime`]) — so consumers depend on one crate
//! rather than reaching into the individual engine crates.
//!
//! Per `PLAN.md`, Studio, MAGE and inference dependencies are deliberately
//! kept out of the core; they live at the editor/tooling edge.
//!
//! # Examples
//!
//! Run a project headlessly and inspect the result:
//!
//! ```no_run
//! use std::path::Path;
//! use arcana::HeadlessRunner;
//!
//! # fn demo(project_dir: &Path) {
//! let report = HeadlessRunner::run(project_dir, 300);
//! assert!(report.load_errors.is_empty());
//! println!("{}", report.render());
//! # }
//! ```

// The underlying engine crates, for callers that want to reach into them
// directly (e.g. the `scene`, `plugin` or `runner` modules).
pub use arcana_project as project;
pub use arcana_runtime as runtime;

// Optional headless authoring API, without bundled providers.
#[cfg(feature = "asset-jobs")]
pub use arcana_asset_jobs as asset_jobs;

// Project data model (canonical source: `arcana_project`).
pub use arcana_project::{
    default_scene_path, edit_preserves_progress, load_project, validate_race, validate_scene,
    AssetId, Component, ComponentData, Entity, EntityId, Issue, LoadedProject, Manifest,
    ProjectError, ProjectId, Race, RaceEditor, Report, Scene, Version, MAIN_SCENE,
    PROJECT_MANIFEST, RACE_FILE,
};

// Bevy runtime (canonical source: `arcana_runtime`).
pub use arcana_runtime::{
    detect_checkpoints, load_project_tolerant, parse_transform, parse_velocity, replay_race,
    replay_race_with_timestep, resolve_checkpoint_positions, spawn_loaded_project, spawn_scene,
    ArcanaPlugins, CheckpointHit, HeadlessPlugin, HeadlessRunner, HeadlessTicker, ProjectPlugin,
    RaceTiming, SceneSpawnStats, SimulationReport, Velocity, DEFAULT_PASSAGE_RADIUS,
    DEFAULT_TIMESTEP,
};
