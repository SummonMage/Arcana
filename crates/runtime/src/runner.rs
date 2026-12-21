//! One-call headless simulation API.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use bevy::app::App;

use crate::plugin::{ArcanaPlugins, HeadlessTicker, DEFAULT_TIMESTEP};
use crate::scene::SceneSpawnStats;
use arcana_project::LoadedProject;

/// Result of a headless simulation run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SimulationReport {
    /// Fixed ticks actually simulated.
    pub ticks_simulated: usize,
    /// Entities spawned from the project scene.
    pub entities_spawned: usize,
    /// Components skipped because their kind was unknown or data malformed.
    pub skipped_components: usize,
    /// Skipped component count grouped by `kind`.
    pub skipped_kinds: BTreeMap<String, usize>,
    /// Errors recorded while loading the project (empty on success).
    pub load_errors: Vec<String>,
}

impl SimulationReport {
    /// A short multi-line human-readable summary.
    pub fn render(&self) -> String {
        let mut out = format!(
            "ticks simulated: {}\nentities spawned: {}\nskipped components: {}",
            self.ticks_simulated, self.entities_spawned, self.skipped_components
        );
        if !self.skipped_kinds.is_empty() {
            let kinds: Vec<String> = self
                .skipped_kinds
                .iter()
                .map(|(kind, count)| format!("{kind} ({count})"))
                .collect();
            let _ = writeln!(out);
            let _ = write!(out, "skipped kinds: {}", kinds.join(", "));
        }
        if !self.load_errors.is_empty() {
            let _ = writeln!(out);
            let _ = write!(out, "load errors: {}", self.load_errors.join("; "));
        }
        out
    }
}

/// Runs headless simulations without a window or renderer.
pub struct HeadlessRunner;

impl HeadlessRunner {
    /// Load the project at `project_dir`, spawn its scene, run `ticks` fixed
    /// ticks, and return a [`SimulationReport`].
    pub fn run(project_dir: &Path, ticks: usize) -> SimulationReport {
        Self::run_with_setup(project_dir, ticks, |_| {})
    }

    /// Same as [`HeadlessRunner::run`], but `setup` is called after the
    /// plugins are added and before the simulation loop starts (e.g. to
    /// register gameplay systems on the [`App`]).
    pub fn run_with_setup(
        project_dir: &Path,
        ticks: usize,
        setup: impl FnOnce(&mut App),
    ) -> SimulationReport {
        let mut app = App::new();
        app.add_plugins(ArcanaPlugins {
            project_dir: project_dir.to_path_buf(),
            ticks,
            timestep: DEFAULT_TIMESTEP,
        });
        setup(&mut app);

        // Drive frames manually; HeadlessPlugin exits after `ticks` frames.
        // The bound guards against a plugin that never exits.
        let mut frames = 0usize;
        while app.should_exit().is_none() && frames <= ticks {
            app.update();
            frames += 1;
        }
        app.finish();
        app.cleanup();

        let stats = app
            .world()
            .get_resource::<SceneSpawnStats>()
            .cloned()
            .unwrap_or_default();
        let ticker = app
            .world()
            .get_resource::<HeadlessTicker>()
            .copied()
            .unwrap_or(HeadlessTicker {
                remaining: 0,
                total: ticks,
            });
        let loaded = app.world().get_resource::<LoadedProject>();
        SimulationReport {
            ticks_simulated: ticker.total.saturating_sub(ticker.remaining),
            entities_spawned: stats.entities_spawned,
            skipped_components: stats.skipped_components,
            skipped_kinds: stats.skipped_kinds,
            load_errors: loaded
                .map(|loaded| loaded.errors.clone())
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::Velocity;
    use bevy::app::FixedUpdate;
    use bevy::math::Vec3;
    use bevy::prelude::ResMut;
    use bevy::transform::components::Transform;

    fn driving_project() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/driving/project")
            .canonicalize()
            .expect("driving example project should exist")
    }

    #[test]
    fn runs_driving_project_headless() {
        let report = HeadlessRunner::run(&driving_project(), 300);
        assert_eq!(report.ticks_simulated, 300);
        assert!(report.entities_spawned >= 2, "ground + car");
        assert!(report.load_errors.is_empty(), "{:?}", report.load_errors);
        assert_eq!(report.skipped_components, 0);
    }

    #[test]
    fn spawned_car_moves_with_velocity() {
        use std::sync::{Arc, Mutex};

        #[derive(bevy::prelude::Resource, Clone)]
        struct TrackedPosition(Arc<Mutex<Vec3>>);

        fn drive_and_track(
            mut transforms: bevy::prelude::Query<(&mut Transform, &Velocity)>,
            tracked: ResMut<TrackedPosition>,
        ) {
            for (mut transform, velocity) in transforms.iter_mut() {
                transform.translation += velocity.linear;
                *tracked.0.lock().unwrap() = transform.translation;
            }
        }

        let tracked = Arc::new(Mutex::new(Vec3::ZERO));
        let report = HeadlessRunner::run_with_setup(&driving_project(), 300, |app| {
            app.insert_resource(TrackedPosition(Arc::clone(&tracked)));
            app.add_systems(FixedUpdate, drive_and_track);
        });
        assert_eq!(report.ticks_simulated, 300);
        // The car has velocity (0, 0, -5) per tick and 300 ticks.
        assert_eq!(*tracked.lock().unwrap(), Vec3::new(0.0, 0.0, -1500.0));
    }

    #[test]
    fn zero_ticks_still_spawns() {
        let report = HeadlessRunner::run(&driving_project(), 0);
        assert_eq!(report.ticks_simulated, 0);
        assert!(report.entities_spawned >= 2);
    }

    #[test]
    fn missing_project_reports_error_without_panicking() {
        let report = HeadlessRunner::run(Path::new("does/not/exist"), 5);
        assert_eq!(report.ticks_simulated, 5);
        assert_eq!(report.entities_spawned, 0);
        assert!(!report.load_errors.is_empty());
    }

    #[test]
    fn report_renders_summary() {
        let report = SimulationReport {
            ticks_simulated: 7,
            entities_spawned: 2,
            skipped_components: 1,
            skipped_kinds: BTreeMap::from([("Mesh".to_string(), 1usize)]),
            load_errors: vec!["boom".to_string()],
        };
        let text = report.render();
        assert!(text.contains("ticks simulated: 7"));
        assert!(text.contains("entities spawned: 2"));
        assert!(text.contains("skipped components: 1"));
        assert!(text.contains("Mesh (1)"));
        assert!(text.contains("boom"));
    }

    #[test]
    fn velocity_vec3_works() {
        let velocity = Velocity::new(Vec3::X * 2.0);
        assert_eq!(velocity.linear, Vec3::new(2.0, 0.0, 0.0));
    }
}
