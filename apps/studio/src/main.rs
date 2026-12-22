//! Arcana Studio: the desktop editor, viewport, inspector and MAGE chat.
//!
//! # Usage
//!
//! ```text
//! arcana-studio <PROJECT_DIR> [--window]
//! arcana-studio --export-cosmos <PROJECT_DIR> <OUTPUT_DIR>
//! ```
//!
//! By default the project is loaded **headlessly** into a [`StudioSession`]:
//! the project is validated and its scene and revision are reported without
//! editing it. The process exits non-zero if the project fails to load.
//!
//! Pass `--window` to open the editor on the loaded project. Export reads the
//! saved project on disk, not any unsaved edits in a running window.

mod windowed;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use arcana_studio::session::StudioSession;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some([command, source, destination]) = args.get(..3) {
        if command == "--export-cosmos" && args.len() == 3 {
            return match arcana_export::export_cosmos(Path::new(source), Path::new(destination)) {
                Ok(release) => {
                    println!("Exported {} {}", release.name, release.version);
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("error: {error}");
                    ExitCode::FAILURE
                }
            };
        }
    }
    let mut project_dir: Option<PathBuf> = None;
    let mut window = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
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

    let session = match project_dir {
        Some(dir) => StudioSession::from_project(&dir).map_err(|err| err.to_string()),
        None if window => arcana_project::Scene::from_json(include_str!(
            "../../../examples/scene-plugin/project/scenes/main.scene.json"
        ))
        .map_err(|err| err.to_string())
        .and_then(|scene| StudioSession::from_scene(&scene).map_err(|err| err.to_string())),
        None => {
            eprintln!("error: missing <PROJECT_DIR>");
            print_usage();
            return ExitCode::FAILURE;
        }
    };

    let session = match session {
        Ok(session) => session,
        Err(err) => {
            eprintln!("studio: project load failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    if window {
        windowed::run(session)
    } else {
        run_headless(session)
    }
}

/// Report the validated project state without proposing or applying edits.
fn run_headless(session: StudioSession) -> ExitCode {
    let scene_name = session
        .scene()
        .map(|scene| scene.name.clone())
        .unwrap_or_else(|| "<none>".to_string());
    let entity_count = session
        .scene()
        .map(|scene| scene.entities.len())
        .unwrap_or(0);
    println!("studio: loaded project into session");
    println!("  scene: {scene_name}");
    println!("  entities: {entity_count}");
    println!("  revision: {}", session.revision());
    println!("  edit history: {} entries", session.history().len());

    ExitCode::SUCCESS
}

fn print_usage() {
    eprintln!("usage: arcana-studio <PROJECT_DIR> [--window]");
    eprintln!("       arcana-studio --window  # open the untitled starter scene");
    eprintln!("       arcana-studio --export-cosmos <PROJECT_DIR> <OUTPUT_DIR>");
}
