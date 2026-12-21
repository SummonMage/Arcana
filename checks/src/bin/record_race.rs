//! Record the Foundry Mile race fixture committed to `checks/fixtures`.
//!
//! Run after intentionally changing the recorded revision or the drive
//! parameters; the fixture replay test then pins the new baseline. The binary
//! captures the environment the drive ran in — toolchain, hardware, lockfile
//! hash and tick rate — alongside the race, so the committed baseline is
//! self-describing.

use std::path::{Path, PathBuf};

use arcana_checks::{Baseline, BaselineMeta, FrameRecorder, RACE_TICK_MS};

fn main() {
    let race = arcana_checks::record_race(RACE_TICK_MS, 7_000);
    let meta = BaselineMeta {
        tick_ms: RACE_TICK_MS,
        // The drive is deterministic: the autopilot and the traffic workload are
        // pure functions of the tick, so there is no seed to record.
        seed: None,
        toolchain: rustc_version().unwrap_or_else(|| "unknown".to_string()),
        hardware: hardware(),
        lockfile: lockfile_hash(),
        // The headless drive renders nothing, so there are no rendering settings.
        rendering: None,
    };
    // Record the run's frame-time and memory profile alongside the race. A
    // headless run renders no frames, so no frame times are captured — but the
    // peak memory is real and worth pinning. A desktop run records frame times
    // here too, via the same [`FrameRecorder`].
    let mut recorder = FrameRecorder::new();
    recorder.note_memory(peak_memory_bytes());
    let frame_profile = recorder.finish();
    let baseline = Baseline {
        meta,
        race,
        frame_profile: Some(frame_profile),
    };

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    std::fs::create_dir_all(&dir).expect("the fixture directory exists");
    let json = serde_json::to_string_pretty(&baseline).expect("the baseline serializes");
    std::fs::write(dir.join("race.json"), json).expect("the fixture writes");

    println!(
        "recorded race: {} inputs, {} checkpoints, finish tick {:?}, best {} ms",
        baseline.race.inputs.len(),
        baseline.race.checkpoints.len(),
        baseline.race.finish_tick,
        baseline.race.final_state.best_ms
    );
    println!("baseline environment: {}", baseline.meta.toolchain);
    println!("hardware: {}", baseline.meta.hardware);
    println!("lockfile: {}", baseline.meta.lockfile);
}

/// The Rust toolchain, from `rustc --version`, or `None` when unavailable.
fn rustc_version() -> Option<String> {
    let output = std::process::Command::new("rustc")
        .arg("--version")
        .output()
        .ok()?;
    String::from_utf8(output.stdout)
        .ok()
        .map(|version| version.trim().to_string())
}

/// The hardware the baseline ran on: the CPU model on Linux, else the target
/// architecture.
fn hardware() -> String {
    if let Ok(cpuinfo) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in cpuinfo.lines() {
            if line.starts_with("model name") {
                if let Some((_, model)) = line.split_once(':') {
                    return format!("{} ({})", model.trim(), std::env::consts::ARCH);
                }
            }
        }
    }
    std::env::consts::ARCH.to_string()
}

/// A stable FNV-1a hash of the workspace lockfile, or a placeholder when the
/// lockfile cannot be read.
fn lockfile_hash() -> String {
    match workspace_lockfile().and_then(|path| std::fs::read(path).ok()) {
        Some(bytes) => format!("fnv1a64:{:016x}", fnv1a64(&bytes)),
        None => "fnv1a64:unavailable".to_string(),
    }
}

/// Walk up from the crate directory to the workspace lockfile.
fn workspace_lockfile() -> Option<PathBuf> {
    let mut dir = Some(Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf());
    while let Some(current) = dir {
        let candidate = current.join("Cargo.lock");
        if candidate.is_file() {
            return Some(candidate);
        }
        dir = current.parent().map(Path::to_path_buf);
    }
    None
}

/// FNV-1a, 64-bit: stable across toolchains, so re-recording the same lockfile
/// yields the same hash.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The process's peak resident set size in bytes, from `/proc/self/status` on
/// Linux, else `0`. The value is advisory: a run without a readable proc
/// filesystem simply records a zero peak.
fn peak_memory_bytes() -> u64 {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            if let Ok(kb) = rest.trim().trim_end_matches(" kB").trim().parse::<u64>() {
                return kb * 1024;
            }
        }
    }
    0
}
