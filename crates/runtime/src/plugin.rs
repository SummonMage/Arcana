//! Bevy plugins: project loading/spawning and the headless fixed-step loop.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bevy::app::{App, AppExit, Plugin, Update};
use bevy::log::warn;
use bevy::prelude::{MessageWriter, ResMut, Resource};
use bevy::time::{Fixed, Real, Time, TimeUpdateStrategy};
use bevy::MinimalPlugins;

use arcana_project::{LoadedProject, Manifest, Scene};

use crate::scene::spawn_loaded_project;
use crate::terrain::TerrainGround;

/// Default fixed timestep for headless runs: ~1/60 s, expressed exactly as
/// nanoseconds so it can be a `const`.
pub const DEFAULT_TIMESTEP: Duration = Duration::from_nanos(16_666_667);

/// Load the project at `project_dir`, falling back to an empty project on
/// error.
///
/// Unlike [`arcana_project::load_project`], a missing or invalid manifest does
/// not fail the load: the error is recorded in [`LoadedProject::errors`] and
/// an empty project is returned, so a broken project directory still spawns
/// zero entities instead of aborting the run.
pub fn load_project_tolerant(project_dir: &Path) -> LoadedProject {
    match arcana_project::load_project(project_dir) {
        Ok(loaded) => loaded,
        Err(err) => {
            warn!("project: failed to load {project_dir:?}: {err}");
            LoadedProject {
                project_dir: project_dir.to_path_buf(),
                manifest: Manifest::default(),
                scene: Scene::default(),
                scene_path: arcana_project::default_scene_path(project_dir),
                // A failed load has no race: the manifest itself was unusable.
                race: None,
                errors: vec![err.to_string()],
            }
        }
    }
}

/// Loads a project (manifest + scene) from a directory and spawns the scene
/// entities into the Bevy world.
///
/// Stores the [`LoadedProject`] and the resulting
/// [`SceneSpawnStats`](crate::scene::SceneSpawnStats) as resources.
pub struct ProjectPlugin {
    /// Directory containing `arcana.toml` and `scenes/*.scene.json`.
    pub project_dir: PathBuf,
}

impl Plugin for ProjectPlugin {
    fn build(&self, app: &mut App) {
        let mut loaded = load_project_tolerant(&self.project_dir);
        match loaded.scene.terrain().and_then(|reference| {
            reference
                .as_ref()
                .map(|reference| TerrainGround::load(&loaded.project_dir, reference))
                .transpose()
        }) {
            Ok(Some(ground)) => {
                app.insert_resource(ground);
            }
            Ok(None) => {}
            Err(error) => {
                warn!("project: terrain failed to load: {error}");
                loaded.errors.push(error.to_string());
            }
        }
        let stats = spawn_loaded_project(app.world_mut(), &loaded);
        app.insert_resource(loaded);
        app.insert_resource(stats);
    }
}

/// A MinimalPlugins-style headless loop: no renderer, no window, a fixed
/// timestep, and the app exits after `ticks` fixed ticks via
/// [`AppExit::Success`].
///
/// The tick counter is a [`HeadlessTicker`] resource; each frame runs exactly
/// one fixed tick because the virtual time is driven by
/// [`TimeUpdateStrategy::ManualDuration`] equal to the fixed timestep.
pub struct HeadlessPlugin {
    /// Number of fixed ticks to simulate before exiting.
    pub ticks: usize,
    /// Fixed timestep; zero falls back to [`DEFAULT_TIMESTEP`].
    pub timestep: Duration,
}

impl Default for HeadlessPlugin {
    fn default() -> Self {
        Self {
            ticks: 300,
            timestep: DEFAULT_TIMESTEP,
        }
    }
}

impl Plugin for HeadlessPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(MinimalPlugins);

        let timestep = if self.timestep.is_zero() {
            DEFAULT_TIMESTEP
        } else {
            self.timestep
        };
        app.insert_resource(Time::<Fixed>::from_duration(timestep));
        // Drive virtual time deterministically: each app frame advances the
        // fixed loop by exactly one timestep, so each frame runs exactly one
        // fixed tick regardless of wall-clock time.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(timestep));

        // Bevy's first `Time::update_with_instant` call only records the clock
        // baseline and does not advance it, so the first main-loop frame would
        // observe a zero delta and skip its fixed tick. Prime the real clock
        // now so every frame — the first one included — advances by exactly one
        // timestep and runs exactly one fixed tick.
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .update_with_duration(timestep);

        app.insert_resource(HeadlessTicker {
            remaining: self.ticks,
            total: self.ticks,
        });
        app.add_systems(Update, headless_tick_system);
    }
}

/// Remaining/total fixed ticks of a headless run.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadlessTicker {
    /// Ticks left before the app exits.
    pub remaining: usize,
    /// Total ticks the run was configured for.
    pub total: usize,
}

fn headless_tick_system(mut ticker: ResMut<HeadlessTicker>, mut exit: MessageWriter<AppExit>) {
    ticker.remaining = ticker.remaining.saturating_sub(1);
    if ticker.remaining == 0 {
        exit.write(AppExit::Success);
    }
}

/// Wires the Arcana engine plugins: [`HeadlessPlugin`] (fixed-step headless
/// loop, added first so logging is live while the project spawns) followed by
/// [`ProjectPlugin`] (loads and spawns the project).
pub struct ArcanaPlugins {
    /// Project directory passed to [`ProjectPlugin`].
    pub project_dir: PathBuf,
    /// Tick count passed to [`HeadlessPlugin`].
    pub ticks: usize,
    /// Fixed timestep; zero falls back to [`DEFAULT_TIMESTEP`].
    pub timestep: Duration,
}

impl ArcanaPlugins {
    /// Headless plugins for `project_dir`, running `ticks` fixed ticks at the
    /// default timestep.
    pub fn new(project_dir: impl Into<PathBuf>, ticks: usize) -> Self {
        Self {
            project_dir: project_dir.into(),
            ticks,
            timestep: DEFAULT_TIMESTEP,
        }
    }
}

impl Plugin for ArcanaPlugins {
    fn build(&self, app: &mut App) {
        app.add_plugins(HeadlessPlugin {
            ticks: self.ticks,
            timestep: self.timestep,
        });
        app.add_plugins(ProjectPlugin {
            project_dir: self.project_dir.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::FixedUpdate;
    use bevy::prelude::Messages;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Resource)]
    struct TickCounter(AtomicUsize);

    fn count_tick(counter: ResMut<TickCounter>) {
        counter.0.fetch_add(1, Ordering::Relaxed);
    }

    #[test]
    fn headless_plugin_runs_exactly_n_ticks_and_exits() {
        let mut app = App::new();
        app.add_plugins(HeadlessPlugin {
            ticks: 5,
            timestep: DEFAULT_TIMESTEP,
        });
        app.insert_resource(TickCounter(AtomicUsize::new(0)));
        app.add_systems(FixedUpdate, count_tick);

        let mut frames = 0;
        while app.should_exit().is_none() && frames < 100 {
            app.update();
            frames += 1;
        }

        assert_eq!(frames, 5, "one frame per fixed tick");
        assert!(app.should_exit().is_some(), "app exited");
        let counter = app
            .world()
            .resource::<TickCounter>()
            .0
            .load(Ordering::Relaxed);
        assert_eq!(counter, 5, "fixed systems ran per tick");
    }

    #[test]
    fn manual_duration_matches_fixed_timestep() {
        let mut app = App::new();
        app.add_plugins(HeadlessPlugin::default());
        let strategy = app.world().resource::<TimeUpdateStrategy>();
        match strategy {
            TimeUpdateStrategy::ManualDuration(duration) => {
                assert_eq!(*duration, DEFAULT_TIMESTEP);
            }
            other => {
                let _ = other;
                panic!("expected ManualDuration");
            }
        }
        let fixed = app.world().resource::<Time<Fixed>>();
        assert_eq!(fixed.timestep(), DEFAULT_TIMESTEP);
    }

    #[test]
    fn zero_timestep_falls_back_to_default() {
        let mut app = App::new();
        app.add_plugins(HeadlessPlugin {
            ticks: 1,
            timestep: Duration::ZERO,
        });
        let fixed = app.world().resource::<Time<Fixed>>();
        assert_eq!(fixed.timestep(), DEFAULT_TIMESTEP);
    }

    #[test]
    fn app_exit_event_is_emitted() {
        let mut app = App::new();
        app.add_plugins(HeadlessPlugin {
            ticks: 1,
            timestep: DEFAULT_TIMESTEP,
        });
        // Drive frames until the app exits: headless_tick_system sends
        // AppExit::Success once the ticker reaches zero.
        let mut frames = 0;
        while app.should_exit().is_none() && frames < 10 {
            app.update();
            frames += 1;
        }
        assert!(app.should_exit().is_some(), "app exited");
        let events = app.world().resource::<Messages<AppExit>>();
        assert!(!events.is_empty(), "AppExit event was emitted");
    }
}
