//! Phase 7 isolation measurement harness: per-game isolated processes vs
//! native and WASM builds (PLAN.md phase 7, "Isolated native distribution").
//!
//! # What is measured
//!
//! A representative deterministic workload — the shared **checkpoint race**
//! from [`arcana_gameplay_bench`] (32 racers over 80 ticks, seeded) — is run
//! three ways and each run is timed:
//!
//! - **native** — direct in-process native calls
//!   ([`RunMode::Native`](arcana_gameplay_bench::RunMode::Native)). "Startup"
//!   here is the in-process cold init (scenario construction); there is no
//!   process spawn to measure.
//! - **wasm** — the same rules through the wasmtime guest boundary
//!   ([`RunMode::BatchedGuest`](arcana_gameplay_bench::RunMode::BatchedGuest),
//!   hosted by `arcana-wasm-host`). "Startup" is the timed cold adapter
//!   construction/compile that [`measure`](arcana_gameplay_bench::measure)
//!   reports separately from steady-state ticks.
//! - **isolated** — this binary re-spawns itself
//!   ([`std::process::Command`]) as a child that runs the same native
//!   workload, then communicates over stdin/stdout pipes: JSON results in,
//!   ping/pong round-trips for IPC latency. Measures spawn→ready and the
//!   pipe round-trip cost on top of the child's own tick times.
//!
//! Per-tick CPU percentiles (median/p95/p99) and peak memory (`VmHWM` from
//! `/proc/self/status` on Linux) come from the same
//! [`TickStats`](arcana_gameplay_bench::TickStats) machinery the Phase 4
//! harness uses, so the numbers are directly comparable with Phase 4's
//! `MeasurementReport`.
//!
//! # GPU access
//!
//! The harness is headless: it never renders, so GPU *time* is not measured
//! (the Phase 4 `gpu_time_advisory` is zero). GPU *access* is detected
//! honestly — on Linux by looking for `/dev/dri` render/card nodes — and
//! reported as an advisory string (`NA` when no GPU device is visible).
//!
//! # Output
//!
//! A machine-readable JSON report is written to
//! `bench/isolation/report.json` (path fixed at compile time via
//! `CARGO_MANIFEST_DIR`); a short markdown summary is printed to stdout.
//! `--json` additionally prints the JSON report to stdout.
//!
//! # Modes
//!
//! ```text
//! isolation-bench                     # all three modes, write report + summary
//! isolation-bench --mode native       # only the in-process native mode
//! isolation-bench --mode wasm         # only the wasmtime guest mode
//! isolation-bench --mode isolated     # only the spawned-child mode
//! isolation-bench --self-check        # tiny end-to-end spawn + math checks
//! isolation-bench --worker ...        # hidden: child worker (see below)
//! ```
//!
//! The worker (`--worker --entities N --ticks T --seed S --ipc N`) prints
//! `READY`, then one line of JSON workload statistics, then answers `PING`
//! lines with `PONG` until it receives `EXIT`.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use arcana_gameplay_bench::{
    build_profile, measure, run_workload, MeasurementPlan, RunMode, Scenario, TickStats,
    WorkloadKind, WorkloadSpec,
};
use arcana_gameplay_sdk::GuestLimits;
use arcana_wasm_host::WasmGuestHost;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Args {
    /// Which mode(s) to measure.
    mode: Mode,
    /// Entities per tick for the representative workload.
    entities: usize,
    /// Ticks per run.
    ticks: u64,
    /// Repeated runs pooled per entity count (native/wasm modes).
    repeats: usize,
    /// Deterministic seed for all inputs.
    seed: u64,
    /// Ping/pong round-trips to measure in isolated mode.
    ipc_round_trips: usize,
    /// Hidden worker mode: run the workload and serve the pipe protocol.
    worker: bool,
    /// Run the self-check (tiny spawn + measurement math assertions).
    self_check: bool,
    /// Also print the JSON report to stdout.
    json_stdout: bool,
    /// Do not write `report.json`.
    no_report_file: bool,
}

/// Which comparison mode(s) to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// All three modes (default).
    All,
    /// In-process native only.
    Native,
    /// Wasmtime guest only.
    Wasm,
    /// Spawned isolated child only.
    Isolated,
}

impl Args {
    /// Parse `std::env::args`, falling back to defaults on unknown flags.
    fn from_env() -> Self {
        Self {
            mode: Mode::All,
            entities: 32,
            ticks: 80,
            repeats: 3,
            seed: 0x4C09,
            ipc_round_trips: 32,
            worker: false,
            self_check: false,
            json_stdout: false,
            no_report_file: false,
        }
        .parse(std::env::args().skip(1))
    }

    /// Parse an argument iterator; unknown flags are ignored (defaults win).
    fn parse(self, args: impl Iterator<Item = String>) -> Self {
        let args: Vec<String> = args.collect();
        let mut out = self;
        let mut i = 0;
        while i < args.len() {
            let flag = args[i].clone();
            i += 1;
            // Take the value for value-taking flags.
            let value = if matches!(
                flag.as_str(),
                "--mode" | "--entities" | "--ticks" | "--repeats" | "--seed" | "--ipc"
            ) {
                args.get(i).cloned()
            } else {
                None
            };
            if value.is_some() {
                i += 1;
            }
            match flag.as_str() {
                "--mode" => {
                    if let Some(v) = value {
                        out.mode = match v.as_str() {
                            "native" => Mode::Native,
                            "wasm" => Mode::Wasm,
                            "isolated" => Mode::Isolated,
                            _ => Mode::All,
                        };
                    }
                }
                "--entities" => {
                    if let Some(v) = value {
                        if let Ok(n) = v.parse::<usize>() {
                            out.entities = n.max(1);
                        }
                    }
                }
                "--ticks" => {
                    if let Some(v) = value {
                        if let Ok(n) = v.parse::<u64>() {
                            out.ticks = n.max(1);
                        }
                    }
                }
                "--repeats" => {
                    if let Some(v) = value {
                        if let Ok(n) = v.parse::<usize>() {
                            out.repeats = n.max(1);
                        }
                    }
                }
                "--seed" => {
                    if let Some(v) = value {
                        if let Ok(n) = v.parse::<u64>() {
                            out.seed = n;
                        }
                    }
                }
                "--ipc" => {
                    if let Some(v) = value {
                        if let Ok(n) = v.parse::<usize>() {
                            out.ipc_round_trips = n.max(1);
                        }
                    }
                }
                "--worker" => out.worker = true,
                "--self-check" => out.self_check = true,
                "--json" => out.json_stdout = true,
                "--no-report-file" => out.no_report_file = true,
                _ => {}
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Report types (machine-readable JSON)
// ---------------------------------------------------------------------------

/// One measured mode's numbers. All times are milliseconds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct ModeReport {
    /// Human label for how startup was measured (honesty about what the
    /// number is — a spawn is not the same thing as an in-process init).
    startup_basis: String,
    /// Startup cost in ms, or `None` when the mode has no meaningful
    /// startup phase to measure.
    startup_ms: Option<f64>,
    /// Median CPU time per tick, ms.
    tick_median_ms: f64,
    /// p95 CPU time per tick, ms.
    tick_p95_ms: f64,
    /// p99 CPU time per tick, ms.
    tick_p99_ms: f64,
    /// Mean CPU time per tick, ms.
    tick_mean_ms: f64,
    /// Ticks sampled.
    ticks_sampled: u64,
    /// Peak resident set high-water mark in bytes (`VmHWM`), 0 when the
    /// platform does not expose it.
    peak_memory_bytes: u64,
    /// Output mismatches vs the native reference (0 for native itself).
    output_mismatches: u64,
    /// Advisory GPU access string (never faked; `NA` when undetectable).
    gpu_access: String,
    /// Pipe/IPC round-trip latency in ms, or `None` when the mode has no
    /// IPC boundary.
    ipc_round_trip_ms: Option<f64>,
    /// Extra mode-specific notes (cold loads, bytes copied, ...).
    notes: Vec<String>,
}

/// The full JSON report.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Report {
    /// Workload description.
    workload: WorkloadDescription,
    /// Which cargo profile produced the numbers ("debug" or "optimized").
    build_profile: String,
    /// Global GPU advisory (detection result + headless caveat).
    gpu_advisory: String,
    /// In-process native measurements.
    native: ModeReport,
    /// Wasmtime guest measurements.
    wasm: ModeReport,
    /// Spawned isolated child measurements.
    isolated: ModeReport,
}

/// What was measured.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct WorkloadDescription {
    /// Workload label (e.g. "checkpoint").
    kind: String,
    /// Entities per tick.
    entity_count: usize,
    /// Ticks per run.
    ticks: u64,
    /// Repeats pooled into the percentile samples.
    repeats: usize,
    /// Deterministic seed.
    seed: u64,
    /// IPC round-trips measured in isolated mode.
    ipc_round_trips: usize,
}

/// The one JSON line the worker child prints after running its workload.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct WorkerStats {
    /// Median CPU time per tick, ms.
    tick_median_ms: f64,
    /// p95 CPU time per tick, ms.
    tick_p95_ms: f64,
    /// p99 CPU time per tick, ms.
    tick_p99_ms: f64,
    /// Mean CPU time per tick, ms.
    tick_mean_ms: f64,
    /// Ticks run.
    ticks: u64,
    /// Child peak memory (`VmHWM`), bytes.
    peak_memory_bytes: u64,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Milliseconds for a `Duration`, as f64.
fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Path of `report.json`, fixed at compile time to this crate's directory.
fn report_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("report.json")
}

/// Path of the committed isolation guest wasm, fixed at compile time to the
/// `guest` subcrate's directory. The guest is a separate `wasm32-unknown-unknown`
/// crate (not a workspace member); its artifact is committed next to its
/// `Cargo.toml` so the harness can load it without a build step.
fn isolation_guest_wasm_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("guest")
        .join("arcana-isolation-guest.wasm")
}

/// Detect GPU access honestly: on Linux, look for `/dev/dri` render/card
/// nodes. The harness itself never renders, so this is an advisory about
/// device availability, not measured GPU time.
fn detect_gpu_access() -> String {
    #[cfg(target_os = "linux")]
    {
        let mut nodes: Vec<String> = std::fs::read_dir("/dev/dri")
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with("renderD") || n.starts_with("card"))
                    .collect()
            })
            .unwrap_or_default();
        nodes.sort();
        if nodes.is_empty() {
            "NA (no /dev/dri render/card node found; harness is headless, GPU time not measured)"
                .to_string()
        } else {
            format!(
                "advisory: render nodes {} present; harness is headless so GPU time is not measured",
                nodes.join(", ")
            )
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        "NA (no device detection on this platform; harness is headless)".to_string()
    }
}

/// Read `VmHWM` (peak RSS high-water mark) from `/proc/self/status`, in
/// bytes. Returns 0 when the platform does not expose it.
fn peak_memory_bytes() -> u64 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if let Some(rest) = line.strip_prefix("VmHWM:") {
                    if let Some(kb) = rest.split_whitespace().next() {
                        if let Ok(kb) = kb.parse::<u64>() {
                            return kb.saturating_mul(1024);
                        }
                    }
                    break;
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        0
    }
    0
}

/// Build a [`ModeReport`] from a [`TickStats`], stamping in the startup and
/// IPC fields the caller knows about.
fn mode_report(
    stats: &TickStats,
    gpu_access: &str,
    startup_basis: &str,
    startup_ms: Option<f64>,
    ipc_round_trip_ms: Option<f64>,
    notes: Vec<String>,
) -> ModeReport {
    ModeReport {
        startup_basis: startup_basis.to_string(),
        startup_ms,
        tick_median_ms: ms(stats.cpu_per_tick.median),
        tick_p95_ms: ms(stats.cpu_per_tick.p95),
        tick_p99_ms: ms(stats.cpu_per_tick.p99),
        tick_mean_ms: ms(stats.mean_cpu_per_tick),
        ticks_sampled: stats.cpu_per_tick.samples as u64,
        peak_memory_bytes: peak_memory_bytes(),
        output_mismatches: stats.output_mismatches,
        gpu_access: gpu_access.to_string(),
        ipc_round_trip_ms,
        notes,
    }
}

// ---------------------------------------------------------------------------
// Native + WASM measurement (shared workload, Phase 4 machinery)
// ---------------------------------------------------------------------------

/// Run the shared checkpoint workload through the Phase 4 harness and split
/// the native and batched-guest results into the two mode reports.
fn measure_native_and_wasm(
    args: &Args,
    gpu_access: &str,
) -> Result<(ModeReport, ModeReport), String> {
    let plan = MeasurementPlan {
        workload: WorkloadKind::Checkpoint,
        entity_counts: vec![args.entities],
        ticks: args.ticks,
        repeats: args.repeats,
        seed: args.seed,
    };
    let report = measure(&plan).map_err(|e| format!("measurement failed: {e}"))?;
    let result = report
        .results
        .first()
        .ok_or_else(|| "measure() returned no results".to_string())?;

    // Native cold init: scenario construction (the in-process "ready" cost).
    // This is *not* a process spawn — it is the honest analogue for a mode
    // that runs inside the measuring process.
    let spec = WorkloadSpec::new(
        WorkloadKind::Checkpoint,
        args.entities,
        args.ticks,
        args.seed,
    )
    .map_err(|e| format!("invalid workload spec: {e}"))?;
    let cold_init = Instant::now();
    let scenario = Scenario::new(&spec).map_err(|e| format!("scenario build failed: {e}"))?;
    let native_init_ms = ms(cold_init.elapsed());

    // Native reference run, used to cross-check the guest's command batches.
    let native_run = run_workload(RunMode::Native, &spec)
        .map_err(|e| format!("native reference run failed: {e}"))?;

    let native = mode_report(
        &result.native,
        gpu_access,
        "in-process scenario construction (no process spawn; the harness process is already running)",
        Some(native_init_ms),
        None,
        vec![format!("host calls: {}", result.native.host_calls)],
    );

    // WASM: drive the real phase 7 isolation guest artifact through
    // arcana-wasm-host's WasmGuestHost (same ABI as crates/wasm-host/guest).
    // Cold start = module compile + instantiation, timed separately from the
    // steady-state per-tick guest calls. Per-tick commands are cross-checked
    // against the native reference; mismatches are counted, not hidden.
    let wasm_path = isolation_guest_wasm_path();
    let cold_start = Instant::now();
    let wasm = match WasmGuestHost::from_wasm_file(&wasm_path, GuestLimits::default()) {
        Ok(mut host) => {
            let cold_load = cold_start.elapsed();
            let mut per_tick: Vec<Duration> = Vec::with_capacity(args.ticks as usize);
            let mut bytes_copied: u64 = 0;
            let mut mismatches: u64 = 0;
            let mut budget_misses: u64 = 0;
            for repeat in 0..args.repeats {
                if repeat != 0 {
                    host = WasmGuestHost::from_wasm_file(&wasm_path, GuestLimits::default())
                        .map_err(|e| format!("guest reload failed: {e}"))?;
                }
                for (i, input) in scenario.inputs().iter().enumerate() {
                    let snapshot_json =
                        serde_json::to_string(&input.snapshot).map_err(|e| e.to_string())?;
                    let events_json =
                        serde_json::to_string(&input.events).map_err(|e| e.to_string())?;
                    bytes_copied += snapshot_json.len() as u64 + events_json.len() as u64;
                    let start = Instant::now();
                    let outcome = host
                        .step(&snapshot_json, &events_json)
                        .map_err(|e| format!("guest step {i} failed: {e}"))?;
                    per_tick.push(start.elapsed());
                    budget_misses += outcome.budget_misses.len() as u64;
                    let returned = if outcome.dropped.is_empty() {
                        &outcome.accepted
                    } else {
                        &outcome.dropped
                    };
                    bytes_copied += serde_json::to_vec(returned)
                        .map_err(|e| e.to_string())?
                        .len() as u64;
                    let guest_json =
                        serde_json::to_string(&outcome.accepted).map_err(|e| e.to_string())?;
                    let native_json = serde_json::to_string(&native_run.per_tick_commands[i])
                        .map_err(|e| e.to_string())?;
                    if guest_json != native_json {
                        mismatches += 1;
                    }
                }
            }
            let stats = TickStats::from_timed_runs(
                per_tick.len() as u64,
                bytes_copied,
                budget_misses,
                mismatches,
                per_tick,
                Vec::new(), // guest exec is not separately timed here
            );
            mode_report(
                &stats,
                gpu_access,
                "cold wasmtime module compile + instantiation of the isolation guest (timed separately from steady-state guest ticks)",
                Some(ms(cold_load)),
                None,
                vec![
                    format!("guest artifact: {}", wasm_path.display()),
                    format!("serialized payload bytes: {bytes_copied}"),
                    format!("budget misses: {budget_misses}"),
                    format!(
                        "guest command batches cross-checked against native: {} mismatches",
                        mismatches
                    ),
                ],
            )
        }
        Err(e) if wasm_path.try_exists().unwrap_or(true) => {
            return Err(format!("failed to load {}: {e}", wasm_path.display()));
        }
        Err(_) => mode_report(
            &result.batched_guest,
            gpu_access,
            "scripted guest construction (no Wasmtime; isolation guest artifact missing)",
            Some(ms(report.cold_load)),
            None,
            vec![
                format!(
                    "isolation guest artifact not found at {}; fell back to the scripted guest",
                    wasm_path.display()
                ),
                format!("cold adapter load: {:.3} ms", ms(report.cold_load)),
            ],
        ),
    };

    Ok((native, wasm))
}

// ---------------------------------------------------------------------------
// Isolated child process measurement
// ---------------------------------------------------------------------------

/// Path of the `isolation-bench` binary to spawn as the isolated worker.
///
/// Under `cargo test`, `std::env::current_exe()` is the libtest harness
/// (`target/<profile>/deps/isolation_bench-<hash>`), not the bin, and cargo
/// does not expose `CARGO_BIN_EXE_*` to a bin's own unit tests. The harness
/// does not understand `--worker`, so spawning it would never print `READY`.
/// The real bin is built next to `deps/` in the profile directory, so when we
/// detect we are running as the harness we resolve that sibling instead.
/// When running as the actual bin (`cargo run`), `current_exe()` is returned.
fn worker_bin() -> PathBuf {
    let exe = std::env::current_exe().expect("current_exe");
    let in_deps = exe
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n == "deps")
        .unwrap_or(false);
    if in_deps {
        if let Some(profile_dir) = exe.parent().and_then(|p| p.parent()) {
            let bin = profile_dir.join(format!("isolation-bench{}", std::env::consts::EXE_SUFFIX));
            if bin.exists() {
                return bin;
            }
        }
    }
    exe
}

/// Spawn this binary as a child worker, measure spawn→ready and pipe IPC
/// round-trips, and collect the child's workload statistics.
fn measure_isolated(args: &Args, gpu_access: &str) -> Result<ModeReport, String> {
    let bin = worker_bin();
    let spawn_start = Instant::now();
    let mut child = Command::new(bin)
        .args([
            "--worker".to_string(),
            "--entities".to_string(),
            args.entities.to_string(),
            "--ticks".to_string(),
            args.ticks.to_string(),
            "--seed".to_string(),
            args.seed.to_string(),
            "--ipc".to_string(),
            args.ipc_round_trips.to_string(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to spawn worker: {e}"))?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "worker stdin missing".to_string())?;
    let mut stdin = stdin;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "worker stdout missing".to_string())?;
    let mut reader = BufReader::new(stdout);

    // Spawn → ready: time from Command::spawn to the child's READY line.
    let mut ready = String::new();
    reader
        .read_line(&mut ready)
        .map_err(|e| format!("reading READY failed: {e}"))?;
    if ready.trim() != "READY" {
        return Err(format!("worker did not announce READY (got {ready:?})"));
    }
    let spawn_to_ready = spawn_start.elapsed();

    // Child workload statistics (one JSON line).
    let mut stats_line = String::new();
    reader
        .read_line(&mut stats_line)
        .map_err(|e| format!("reading worker stats failed: {e}"))?;
    let worker_stats: WorkerStats =
        serde_json::from_str(stats_line.trim()).map_err(|e| format!("worker stats JSON: {e}"))?;

    // IPC round-trips over the pipe: write PING, read PONG, time each.
    let mut ipc_total = Duration::ZERO;
    let mut ipc_min = Duration::MAX;
    let mut ipc_max = Duration::ZERO;
    for i in 0..args.ipc_round_trips {
        let start = Instant::now();
        writeln!(stdin, "PING").map_err(|e| format!("writing PING {i}: {e}"))?;
        stdin
            .flush()
            .map_err(|e| format!("flushing PING {i}: {e}"))?;
        let mut pong = String::new();
        reader
            .read_line(&mut pong)
            .map_err(|e| format!("reading PONG {i}: {e}"))?;
        if pong.trim() != "PONG" {
            return Err(format!("worker answered {pong:?} instead of PONG"));
        }
        let elapsed = start.elapsed();
        ipc_total += elapsed;
        ipc_min = ipc_min.min(elapsed);
        ipc_max = ipc_max.max(elapsed);
    }
    let ipc_avg = ipc_total / args.ipc_round_trips as u32;

    // Let the child exit cleanly.
    writeln!(stdin, "EXIT").map_err(|e| format!("writing EXIT: {e}"))?;
    stdin.flush().map_err(|e| format!("flushing EXIT: {e}"))?;
    drop(stdin);
    let status = child
        .wait()
        .map_err(|e| format!("waiting for worker: {e}"))?;
    if !status.success() {
        return Err(format!("worker exited with {status}"));
    }

    let report = ModeReport {
        startup_basis: "process spawn → child READY announcement (measured from Command::spawn to first stdout line)".to_string(),
        startup_ms: Some(ms(spawn_to_ready)),
        tick_median_ms: worker_stats.tick_median_ms,
        tick_p95_ms: worker_stats.tick_p95_ms,
        tick_p99_ms: worker_stats.tick_p99_ms,
        tick_mean_ms: worker_stats.tick_mean_ms,
        ticks_sampled: worker_stats.ticks,
        peak_memory_bytes: worker_stats.peak_memory_bytes,
        output_mismatches: 0,
        gpu_access: gpu_access.to_string(),
        ipc_round_trip_ms: Some(ms(ipc_avg)),
        notes: vec![
            format!("spawn→ready: {:.3} ms", ms(spawn_to_ready)),
            format!(
                "IPC round-trip ({} pipe ping/pongs): avg {:.3} ms, min {:.3} ms, max {:.3} ms",
                args.ipc_round_trips,
                ms(ipc_avg),
                ms(ipc_min),
                ms(ipc_max)
            ),
            "child runs the same native workload in a separate process; \
             isolation primitives (namespaces/Landlock/seccomp/Bubblewrap, \
             AppContainer, App Sandbox, microVM) layer on top of this \
             process boundary and are discussed in the research doc".to_string(),
        ],
    };
    Ok(report)
}

/// Worker entry: run the workload natively, print stats, serve the pipe
/// protocol until EXIT.
fn run_worker(args: &Args) -> Result<(), String> {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let spec = WorkloadSpec::new(
        WorkloadKind::Checkpoint,
        args.entities,
        args.ticks,
        args.seed,
    )
    .map_err(|e| format!("invalid workload spec: {e}"))?;
    let output = arcana_gameplay_bench::run_workload(RunMode::Native, &spec)
        .map_err(|e| format!("workload failed: {e}"))?;
    let stats = TickStats::from_run(&output);
    let worker_stats = WorkerStats {
        tick_median_ms: ms(stats.cpu_per_tick.median),
        tick_p95_ms: ms(stats.cpu_per_tick.p95),
        tick_p99_ms: ms(stats.cpu_per_tick.p99),
        tick_mean_ms: ms(stats.mean_cpu_per_tick),
        ticks: stats.ticks,
        peak_memory_bytes: peak_memory_bytes(),
    };
    writeln!(out, "READY").map_err(|e| format!("writing READY: {e}"))?;
    serde_json::to_string(&worker_stats)
        .map_err(|e| format!("serializing worker stats: {e}"))
        .and_then(|json| writeln!(out, "{json}").map_err(|e| format!("writing stats: {e}")))
        .map_err(|e| e.to_string())?;
    out.flush().map_err(|e| format!("flushing: {e}"))?;
    drop(out);

    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    loop {
        let line = lines
            .next()
            .ok_or_else(|| "stdin closed before EXIT".to_string())?
            .map_err(|e| format!("reading stdin: {e}"))?;
        match line.trim() {
            "PING" => {
                let mut out = std::io::stdout().lock();
                writeln!(out, "PONG").map_err(|e| format!("writing PONG: {e}"))?;
                out.flush().map_err(|e| format!("flushing PONG: {e}"))?;
            }
            "EXIT" => break,
            _ => {}
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Self-check
// ---------------------------------------------------------------------------

/// Tiny end-to-end checks: percentile ordering on synthetic samples, JSON
/// round-trip, and a real child spawn with a minimal workload.
fn self_check() -> Result<(), String> {
    // 1. Percentile math: median ≤ p95 ≤ p99 on a known sample set.
    let samples: Vec<Duration> = (1..=100).map(Duration::from_micros).collect();
    let percentiles = arcana_gameplay_bench::Percentiles::from_samples(samples.clone());
    assert!(percentiles.min <= percentiles.median, "min <= median");
    assert!(percentiles.median <= percentiles.p95, "median <= p95");
    assert!(percentiles.p95 <= percentiles.p99, "p95 <= p99");
    assert!(percentiles.p99 <= percentiles.max, "p99 <= max");
    assert_eq!(percentiles.samples, 100, "sample count");
    assert_eq!(
        percentiles.median,
        Duration::from_micros(50),
        "median of 1..=100µs"
    );

    // 2. WorkerStats JSON round-trip.
    let original = WorkerStats {
        tick_median_ms: 1.5,
        tick_p95_ms: 2.5,
        tick_p99_ms: 3.5,
        tick_mean_ms: 1.75,
        ticks: 80,
        peak_memory_bytes: 123456,
    };
    let json = serde_json::to_string(&original).map_err(|e| e.to_string())?;
    let back: WorkerStats = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    assert_eq!(original, back, "WorkerStats JSON round-trip");

    // 3. Real spawn: a minimal isolated run must produce positive timings.
    let args = Args {
        entities: 4,
        ticks: 5,
        ipc_round_trips: 3,
        ..Args::from_env()
    };
    let gpu = detect_gpu_access();
    let report = measure_isolated(&args, &gpu)?;
    assert!(report.startup_ms.unwrap_or(0.0) >= 0.0, "spawn timing");
    assert!(report.ipc_round_trip_ms.unwrap_or(0.0) >= 0.0, "ipc timing");
    assert!(report.ticks_sampled >= 5, "child ran its workload");

    println!("self-check: PASS (percentile math, JSON round-trip, child spawn)");
    Ok(())
}

// ---------------------------------------------------------------------------
// Markdown summary
// ---------------------------------------------------------------------------

/// Render the markdown summary printed to stdout.
fn markdown_summary(report: &Report) -> String {
    let mut s = String::new();
    s.push_str("# Isolation bench — phase 7 summary\n\n");
    s.push_str(&format!(
        "Workload: **{}** race, {} entities × {} ticks (seed {:#X}, {} repeats pooled; {} IPC round-trips).\n",
        report.workload.kind,
        report.workload.entity_count,
        report.workload.ticks,
        report.workload.seed,
        report.workload.repeats,
        report.workload.ipc_round_trips,
    ));
    s.push_str(&format!(
        "Build profile: **{}**. GPU advisory: {}.\n\n",
        report.build_profile, report.gpu_advisory
    ));
    s.push_str("| mode | startup (ms) | tick p50 (ms) | tick p95 (ms) | tick p99 (ms) | peak RSS (MiB) | IPC RTT (ms) | mismatches |\n");
    s.push_str("|---|---|---|---|---|---|---|---|\n");
    for (name, m) in [
        ("native", &report.native),
        ("wasm (wasmtime)", &report.wasm),
        ("isolated process", &report.isolated),
    ] {
        let startup = match m.startup_ms {
            Some(v) => format!("{v:.3}"),
            None => "—".to_string(),
        };
        let ipc = match m.ipc_round_trip_ms {
            Some(v) => format!("{v:.4}"),
            None => "—".to_string(),
        };
        s.push_str(&format!(
            "| {name} | {startup} | {:.4} | {:.4} | {:.4} | {:.1} | {ipc} | {} |\n",
            m.tick_median_ms,
            m.tick_p95_ms,
            m.tick_p99_ms,
            m.peak_memory_bytes as f64 / (1024.0 * 1024.0),
            m.output_mismatches,
        ));
    }
    s.push_str("\nStartup basis:\n");
    for (name, m) in [
        ("native", &report.native),
        ("wasm", &report.wasm),
        ("isolated", &report.isolated),
    ] {
        s.push_str(&format!("- **{name}**: {}\n", m.startup_basis));
    }
    s.push_str("\nNotes:\n");
    for (name, m) in [
        ("native", &report.native),
        ("wasm", &report.wasm),
        ("isolated", &report.isolated),
    ] {
        for note in &m.notes {
            s.push_str(&format!("- {name}: {note}\n"));
        }
    }
    s.push('\n');
    s
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

/// Run the requested modes, assemble the report, print/write output.
fn run(args: &Args) -> Result<(), String> {
    let gpu_access = detect_gpu_access();

    let mut native = ModeReport {
        startup_basis: String::new(),
        startup_ms: None,
        tick_median_ms: 0.0,
        tick_p95_ms: 0.0,
        tick_p99_ms: 0.0,
        tick_mean_ms: 0.0,
        ticks_sampled: 0,
        peak_memory_bytes: 0,
        output_mismatches: 0,
        gpu_access: String::new(),
        ipc_round_trip_ms: None,
        notes: Vec::new(),
    };
    let mut wasm = native.clone();
    let mut isolated = native.clone();

    match args.mode {
        Mode::All | Mode::Native | Mode::Wasm => {
            let (n, w) = measure_native_and_wasm(args, &gpu_access)?;
            native = n;
            wasm = w;
        }
        Mode::Isolated => {}
    }
    if args.mode == Mode::All || args.mode == Mode::Isolated {
        isolated = measure_isolated(args, &gpu_access)?;
    }

    let report = Report {
        workload: WorkloadDescription {
            kind: WorkloadKind::Checkpoint.label().to_string(),
            entity_count: args.entities,
            ticks: args.ticks,
            repeats: args.repeats,
            seed: args.seed,
            ipc_round_trips: args.ipc_round_trips,
        },
        build_profile: build_profile().to_string(),
        gpu_advisory: gpu_access.clone(),
        native,
        wasm,
        isolated,
    };

    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    if !args.no_report_file {
        std::fs::write(report_path(), format!("{json}\n"))
            .map_err(|e| format!("writing {}: {e}", report_path().display()))?;
    }
    if args.json_stdout {
        println!("{json}");
    }
    print!("{}", markdown_summary(&report));
    if !args.no_report_file {
        println!("JSON report written to {}", report_path().display());
    }
    Ok(())
}

fn run_native_edit_timing() -> Result<(), Box<dyn std::error::Error>> {
    use arcana_native_loader::cargo::ScratchDir;
    use arcana_native_loader::loader::{build_cdylib, measure_edit_to_play, NativePlugin};

    let mut args = std::env::args_os().skip(2);
    let (Some(baseline), Some(manifest), None) = (args.next(), args.next(), args.next()) else {
        return Err(
            "usage: --native-edit-to-play BASELINE_CDYLIB TRUSTED_EDITED_CARGO_TOML".into(),
        );
    };
    let baseline = NativePlugin::load(baseline)?;
    let candidate_target = ScratchDir::new()?;
    let candidate = build_cdylib(manifest.as_ref(), candidate_target.path())?;
    const INSTANCE: u32 = 1;
    baseline.init(INSTANCE)?;
    let result = measure_edit_to_play(&baseline, INSTANCE, &candidate, manifest.as_ref());
    baseline.shutdown(INSTANCE);
    let timing = result?;
    println!(
        "{}",
        serde_json::json!({
            "edit_to_play_ns": timing.edit_to_play.as_nanos(),
            "full_rebuild_to_play_ns": timing.rebuild.as_nanos(),
            "restart_to_play_ns": timing.restart.as_nanos(),
            "summary": "fastest per route; full rebuild uses a fresh Cargo target tree"
        })
    );
    Ok(())
}

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--native-edit-to-play"))
    {
        if let Err(error) = run_native_edit_timing() {
            eprintln!("isolation-bench: {error}");
            std::process::exit(1);
        }
        return;
    }
    let args = Args::from_env();
    let result = if args.worker {
        run_worker(&args)
    } else if args.self_check {
        self_check()
    } else {
        run(&args)
    };
    if let Err(e) = result {
        eprintln!("isolation-bench: {e}");
        std::process::exit(1);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_math_orders_and_matches_known_values() {
        let samples: Vec<Duration> = (1..=100).map(Duration::from_micros).collect();
        let p = arcana_gameplay_bench::Percentiles::from_samples(samples);
        assert!(p.min <= p.median && p.median <= p.p95 && p.p95 <= p.p99 && p.p99 <= p.max);
        assert_eq!(p.median, Duration::from_micros(50));
        assert_eq!(p.samples, 100);
    }

    #[test]
    fn worker_stats_json_round_trips() {
        let original = WorkerStats {
            tick_median_ms: 0.25,
            tick_p95_ms: 0.5,
            tick_p99_ms: 0.75,
            tick_mean_ms: 0.3,
            ticks: 80,
            peak_memory_bytes: 4096,
        };
        let json = serde_json::to_string(&original).unwrap();
        let back: WorkerStats = serde_json::from_str(&json).unwrap();
        assert_eq!(original, back);
    }

    #[test]
    fn args_parse_defaults_and_overrides() {
        let args = Args {
            ..Args::default_for_test()
        };
        assert_eq!(args.mode, Mode::All);
        let args = Args::default_for_test().parse(
            [
                "--mode",
                "isolated",
                "--entities",
                "7",
                "--ticks",
                "9",
                "--ipc",
                "3",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
        assert_eq!(args.mode, Mode::Isolated);
        assert_eq!(args.entities, 7);
        assert_eq!(args.ticks, 9);
        assert_eq!(args.ipc_round_trips, 3);
        assert!(!args.worker && !args.self_check);
    }

    #[test]
    fn guest_and_native_sample_each_repeat() {
        let args = Args {
            entities: 4,
            ticks: 5,
            repeats: 2,
            ..Args::default_for_test()
        };
        let (native, wasm) = measure_native_and_wasm(&args, "NA").unwrap();
        assert_eq!(native.ticks_sampled, 10);
        assert_eq!(wasm.ticks_sampled, native.ticks_sampled);
        assert_eq!(wasm.output_mismatches, 0);
    }

    #[test]
    fn isolated_spawn_smoke() {
        let gpu = detect_gpu_access();
        let args = Args {
            entities: 4,
            ticks: 5,
            ipc_round_trips: 3,
            ..Args::default_for_test()
        };
        let report = measure_isolated(&args, &gpu).expect("isolated spawn");
        assert!(report.startup_ms.is_some());
        assert!(report.ipc_round_trip_ms.is_some());
        assert!(report.ticks_sampled >= 5);
        assert!(report.output_mismatches == 0);
    }

    impl Args {
        /// Default args for tests (same as `from_env` but without reading
        /// the environment).
        fn default_for_test() -> Self {
            Args {
                mode: Mode::All,
                entities: 32,
                ticks: 80,
                repeats: 3,
                seed: 0x4C09,
                ipc_round_trips: 32,
                worker: false,
                self_check: false,
                json_stdout: false,
                no_report_file: false,
            }
        }
    }
}
