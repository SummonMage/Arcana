//! Arcana player: loads and plays a project.
//!
//! # Usage
//!
//! ```text
//! arcana-player <PROJECT_DIR> [--ticks <N>] [--window]
//! ```
//!
//! By default the project runs **headlessly**: the project's package is
//! revalidated first (PLAN.md box 746 — see [`revalidate_package`]), then the
//! manifest and entry scene are loaded, the scene entities are spawned,
//! `--ticks` fixed simulation steps are run (default 300) and a short report is
//! printed. The process exits with a non-zero status if revalidation found
//! issues or the project failed to load.
//!
//! Pass `--window` to open a Bevy window instead. (Phase 1 scenes carry no
//! renderable components, so the window will be empty — it exists to prove the
//! windowed path boots.)

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use arcana::{HeadlessRunner, ProjectPlugin};
use arcana_input::camera::SceneCameraPlugin;
use arcana_player::revalidate_package;
use bevy::prelude::{App, DefaultPlugins};

/// Default number of fixed simulation steps for a headless run.
const DEFAULT_TICKS: usize = 300;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut project_dir: Option<PathBuf> = None;
    let mut ticks: usize = DEFAULT_TICKS;
    let mut window = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ticks" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse().ok()) {
                    Some(n) => ticks = n,
                    None => {
                        eprintln!("error: --ticks requires a number");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--window" => window = true,
            "-h" | "--help" => {
                print_usage();
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("error: unknown option `{other}`");
                print_usage();
                return ExitCode::FAILURE;
            }
            _ => {
                if project_dir.is_some() {
                    eprintln!("error: unexpected argument `{}`", args[i]);
                    print_usage();
                    return ExitCode::FAILURE;
                }
                project_dir = Some(PathBuf::from(&args[i]));
            }
        }
        i += 1;
    }

    let project_dir = match project_dir {
        Some(dir) => dir,
        None => {
            eprintln!("error: missing <PROJECT_DIR>");
            print_usage();
            return ExitCode::FAILURE;
        }
    };

    if window {
        run_windowed(&project_dir);
        ExitCode::SUCCESS
    } else {
        run_headless(&project_dir, ticks)
    }
}

/// Revalidate the project's package, then load and simulate it headlessly,
/// printing the revalidation result and a [`SimulationReport`].
///
/// Revalidation issues (and hard revalidation errors) fail the run without
/// simulating, so a corrupt package is never silently played.
///
/// [`SimulationReport`]: arcana::SimulationReport
fn run_headless(project_dir: &Path, ticks: usize) -> ExitCode {
    match revalidate_package(project_dir) {
        Err(err) => {
            eprintln!("package revalidation failed: {err}");
            ExitCode::FAILURE
        }
        Ok(report) if !report.is_valid() => {
            eprintln!(
                "package revalidation found {} issue(s):",
                report.issues.len()
            );
            for issue in &report.issues {
                match &issue.path {
                    Some(path) => eprintln!("  {path}: {}", issue.message),
                    None => eprintln!("  {}", issue.message),
                }
            }
            ExitCode::FAILURE
        }
        Ok(_) => {
            println!("package revalidation: ok");
            let report = HeadlessRunner::run(project_dir, ticks);
            println!("{}", report.render());
            if report.load_errors.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

/// Open a Bevy window with the project's scene spawned into it.
fn run_windowed(project_dir: &Path) {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins);
    app.add_plugins(ProjectPlugin {
        project_dir: project_dir.to_path_buf(),
    });
    // Shared scene camera + keyboard/mouse/gamepad input, the same logic the
    // Studio editor viewport uses (PLAN.md boxes 677/680).
    app.add_plugins(SceneCameraPlugin);
    app.run();
}

fn print_usage() {
    eprintln!("usage: arcana-player <PROJECT_DIR> [--ticks <N>] [--window]");
}
