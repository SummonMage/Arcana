//! Record the Foundry Mile race fixture committed to `checks/fixtures`.
//!
//! Run after intentionally changing the recorded revision or the drive
//! parameters; the fixture replay test then pins the new baseline.

fn main() {
    let record = arcana_checks::record_race(arcana_checks::RACE_TICK_MS, 7_000);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    std::fs::create_dir_all(&dir).expect("the fixture directory exists");
    let json = serde_json::to_string_pretty(&record).expect("the record serializes");
    std::fs::write(dir.join("race.json"), json).expect("the fixture writes");
    println!(
        "recorded race: {} inputs, {} checkpoints, finish tick {:?}, best {} ms",
        record.inputs.len(),
        record.checkpoints.len(),
        record.finish_tick,
        record.final_state.best_ms
    );
}