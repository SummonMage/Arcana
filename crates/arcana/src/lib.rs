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

// Project data model (canonical source: `arcana_project`).
pub use arcana_project::{
    load_project, default_scene_path, validate_scene, AssetId, Component, Entity, EntityId,
    Issue, LoadedProject, Manifest, ProjectError, ProjectId, Report, Scene, Version, MAIN_SCENE,
    PROJECT_MANIFEST,
};

// Bevy runtime (canonical source: `arcana_runtime`).
pub use arcana_runtime::{
    load_project_tolerant, parse_transform, parse_velocity, spawn_loaded_project, spawn_scene,
    ArcanaPlugins, DEFAULT_TIMESTEP, HeadlessPlugin, HeadlessRunner, HeadlessTicker, ProjectPlugin,
    SceneSpawnStats, SimulationReport, Velocity,
};
