//! Tiny driving example built on Arcana.
//!
//! Loads the example project bundled with this crate (`project/`), spawns its
//! scene and runs a short headless simulation, printing the result. The scene
//! holds a `ground` entity and a `car` entity whose `Velocity` is
//! `(0, 0, -5)`; the simulation steps the car along `-Z` for 300 fixed ticks.
//!
//! The project data lives next to this binary in `project/`
//! (`arcana.toml` + `scenes/main.scene.json`), resolved here relative to the
//! crate manifest so the example runs from any working directory.

use std::path::PathBuf;

use arcana::HeadlessRunner;

/// Number of fixed simulation steps to run.
const TICKS: usize = 300;

fn main() {
    let project_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("project");

    println!(
        "driving example: loading project from {}",
        project_dir.display()
    );

    let report = HeadlessRunner::run(&project_dir, TICKS);
    println!("{}", report.render());

    assert!(
        report.load_errors.is_empty(),
        "project failed to load: {:?}",
        report.load_errors
    );
    assert_eq!(report.entities_spawned, 2, "ground + car spawn");
    assert_eq!(report.ticks_simulated, TICKS, "ran the full simulation");
}
