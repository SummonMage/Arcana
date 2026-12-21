//! Tiny driving example built on Arcana.
//!
//! Loads the example project bundled with this crate (`project/`), spawns its
//! scene, and runs a headless simulation, printing the result. The scene holds a
//! `ground` entity, a `car` entity whose `Velocity` is `(0, 0, -5)`, and three
//! checkpoint entities along the car's path. The simulation steps the car along
//! `-Z` for a fixed number of ticks.
//!
//! The project also carries a `race.json` — a data-driven race naming those
//! checkpoints in order. This example loads that race, drives the car, records
//! its trajectory, and replays the race against the recorded trajectory: a
//! hand-authored race can be edited, saved and replayed without a compiler or an
//! inference call.
//!
//! The project data lives next to this binary in `project/`
//! (`arcana.toml` + `scenes/main.scene.json` + `race.json`), resolved here
//! relative to the crate manifest so the example runs from any working
//! directory.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arcana::{
    load_project, parse_transform, replay_race, HeadlessRunner, Velocity, DEFAULT_TIMESTEP,
};
use bevy::prelude::*;

/// Number of fixed simulation steps to run.
///
/// The car moves at 5 units per tick along `-Z`; the checkpoints sit at
/// `z = -50, -100, -150`, so 40 ticks is comfortably enough to reach all of them.
const TICKS: usize = 40;

/// Shared buffer recording the car's position once per fixed tick.
#[derive(Resource, Clone)]
struct Trajectory(Arc<Mutex<Vec<Vec3>>>);

/// Drive the car and record its position after it has moved this tick.
///
/// The car is the scene's only `Velocity` entity, so the query matches exactly
/// one. Moving and recording together keeps the recorded position aligned with
/// the tick that produced it.
fn drive_and_record(mut query: Query<(&Velocity, &mut Transform)>, trajectory: Res<Trajectory>) {
    for (velocity, mut transform) in &mut query {
        transform.translation += velocity.linear;
        if let Ok(mut positions) = trajectory.0.lock() {
            positions.push(transform.translation);
        }
    }
}

fn main() {
    let project_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("project");

    println!(
        "driving example: loading project from {}",
        project_dir.display()
    );

    // Load the project and its race. The race is data, not code: it names the
    // checkpoints to pass, in order, with a time limit and supported behaviors.
    let loaded = load_project(&project_dir).expect("the driving project loads");
    let race = loaded
        .race
        .clone()
        .expect("the driving project carries a race");
    println!(
        "race: {} checkpoints {:?}, time limit {:?} ms, behaviors {:?}",
        race.checkpoints.len(),
        race.checkpoints,
        race.time_limit_ms,
        race.behaviors
    );

    // Run the simulation, driving the car and recording its trajectory. The
    // initial position is prepended so the recorded trajectory starts at tick 0.
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let buffer = recorded.clone();
    let report = HeadlessRunner::run_with_setup(&project_dir, TICKS, move |app| {
        app.insert_resource(Trajectory(buffer));
        app.add_systems(FixedUpdate, drive_and_record);
    });
    println!("{}", report.render());

    let mut trajectory = vec![car_start(&loaded)];
    trajectory.extend(recorded.lock().expect("the trajectory lock").clone());

    // Replay the race against the recorded trajectory. No compiler or inference
    // call is needed: the race and the car's movement are data.
    let timestep_ms = u64::try_from(DEFAULT_TIMESTEP.as_millis()).unwrap_or(1);
    let timing = replay_race(&race, &loaded.scene, &trajectory, 1.0, timestep_ms);

    println!("replay:");
    for hit in &timing.hits {
        println!(
            "  passed {:?} at tick {} ({} ms)",
            hit.checkpoint, hit.tick, hit.time_ms
        );
    }
    println!(
        "  completed: {}{}",
        timing.completed,
        timing
            .finish_tick
            .map(|tick| format!(", finish tick {tick}"))
            .unwrap_or_default()
    );

    assert!(
        report.load_errors.is_empty(),
        "project failed to load: {:?}",
        report.load_errors
    );
    assert!(report.entities_spawned >= 2, "ground + car spawn");
    assert_eq!(report.ticks_simulated, TICKS, "ran the full simulation");
    assert!(timing.completed, "the car passed every checkpoint in order");
    assert_eq!(
        timing.hits.len(),
        race.checkpoints.len(),
        "every checkpoint was recorded once"
    );
}

/// The car entity's starting position, read from the loaded scene.
fn car_start(loaded: &arcana::LoadedProject) -> Vec3 {
    loaded
        .scene
        .entities
        .iter()
        .find(|entity| entity.id.0 == "car")
        .and_then(|entity| {
            entity
                .components
                .iter()
                .find(|component| component.kind == "Transform")
        })
        .and_then(|component| parse_transform(&component.data))
        .map(|transform| transform.translation)
        .unwrap_or_default()
}
