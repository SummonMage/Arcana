//! Arcana engine runtime.
//!
//! This crate wires the Arcana project format ([`arcana_project`]) into a
//! [Bevy](https://bevyengine.org) [`App`]:
//!
//! - [`ProjectPlugin`] loads a project manifest + scene from a directory and
//!   spawns the scene entities into the world.
//! - [`HeadlessPlugin`] runs a MinimalPlugins-style loop: no renderer, no
//!   window, a fixed timestep, and it exits after a configurable number of
//!   ticks via [`bevy::app::AppExit`].
//! - [`ArcanaPlugins`] wires both plugins together.
//! - [`HeadlessRunner`] offers a one-call `run(project_dir, ticks)` API that
//!   returns a [`SimulationReport`] without ever creating a window.
//!
//! Scene `Component { kind, data }` entries are mapped to Bevy components:
//! `Transform` becomes a Bevy `Transform`, `Velocity` becomes
//! [`Velocity`], and unknown kinds are logged and skipped (counted in
//! [`SceneSpawnStats`]).
//!
//! ```
//! use std::path::Path;
//! use arcana_runtime::{HeadlessRunner, Velocity};
//!
//! let report = HeadlessRunner::run(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/driving/project"), 10);
//! assert!(report.entities_spawned >= 2);
//! assert_eq!(report.ticks_simulated, 10);
//! assert!(report.load_errors.is_empty());
//! let _ = Velocity::default();
//! ```

pub mod bevy_camera;
pub mod bevy_controls;
pub mod bevy_extra_mesh;
pub mod bevy_flat;
pub mod bevy_gizmo;
pub mod bevy_hud;
pub mod bevy_lab;
pub mod bevy_light;
pub mod bevy_mesh;
pub mod bevy_motion;
pub mod bevy_playback;
pub mod bevy_sprite;
pub mod components;
#[cfg(feature = "sky")]
mod depth_effect;
#[cfg(feature = "sky")]
pub mod fog;
#[cfg(feature = "sky")]
pub mod materials;
pub mod player_visual;
pub mod plugin;
pub mod race;
pub mod runner;
pub mod scene;
#[cfg(feature = "sky")]
pub mod sky;
#[cfg(feature = "sky")]
pub mod sun_shafts;
pub mod terrain;
pub mod walking;

pub use arcana_project::{
    default_scene_path, load_project, AssetId, Component, Entity, EntityId, LoadedProject,
    Manifest, ProjectError, ProjectId, Race, Scene, Version, MAIN_SCENE, PROJECT_MANIFEST,
};
pub use components::Velocity;
pub use plugin::{
    load_project_tolerant, ArcanaPlugins, HeadlessPlugin, HeadlessTicker, ProjectPlugin,
    DEFAULT_TIMESTEP,
};
pub use race::{
    detect_checkpoints, replay_race, replay_race_with_timestep, resolve_checkpoint_positions,
    CheckpointHit, RaceTiming, DEFAULT_PASSAGE_RADIUS,
};
pub use runner::{HeadlessRunner, SimulationReport};
pub use scene::{
    parse_transform, parse_velocity, spawn_loaded_project, spawn_scene, ControlledCube,
    PlatformCollider, SceneSpawnStats,
};
