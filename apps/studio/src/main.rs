//! Arcana Studio: the desktop editor, viewport, inspector and MAGE chat.
//!
//! # Usage
//!
//! ```text
//! arcana-studio
//! arcana-studio <PROJECT_DIR> [--window]
//! arcana-studio --export-cosmos <PROJECT_DIR> <OUTPUT_DIR>
//! arcana-studio --install-model-embeddings
//! ```
//!
//! With no arguments the editor opens an untitled project. With only a project
//! path, it loads the project **headlessly** into a [`StudioSession`]:
//! the project is validated and its scene and revision are reported without
//! editing it. The process exits non-zero if the project fails to load.
//!
//! Pass `--window` to open the editor on the loaded project. Export reads the
//! saved project on disk, not any unsaved edits in a running window.

mod hunyuan_model;
mod hunyuan_pipeline;
mod modeling_embedding_model;
mod windowed;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use arcana_studio::session::StudioSession;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.as_slice(), [arg] if arg == "-h" || arg == "--help") {
        print_usage();
        return ExitCode::SUCCESS;
    }
    if matches!(args.as_slice(), [arg] if arg == "--install-model-embeddings") {
        return match modeling_embedding_model::install() {
            Ok(path) => {
                println!("Installed model embeddings in {}", path.display());
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("studio: could not install model embeddings: {error:#}");
                ExitCode::FAILURE
            }
        };
    }
    if let Err(err) = StudioSession::require_sculta() {
        eprintln!("studio: {err}");
        return ExitCode::FAILURE;
    }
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
    let mut window = args.is_empty();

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

    #[cfg(target_os = "linux")]
    if window {
        prefer_file_drop_backend();
    }

    let session = match project_dir {
        Some(dir) => StudioSession::from_project(&dir).map_err(|err| err.to_string()),
        None if window => Ok(windowed::untitled()),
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

// Winit 0.30 exposes file drops on X11 but not native Wayland. Only switch
// Studio, only when the local XWayland server accepts a connection.
#[cfg(target_os = "linux")]
fn prefer_file_drop_backend() {
    use std::os::unix::process::CommandExt;

    if std::env::var_os("ARCANA_STUDIO_NATIVE_WAYLAND").as_deref() == Some("1".as_ref())
        || (std::env::var_os("WAYLAND_DISPLAY").is_none()
            && std::env::var_os("WAYLAND_SOCKET").is_none())
        || !std::env::var("DISPLAY").is_ok_and(|display| display.starts_with(':'))
        || x11rb::connect(None).is_err()
    {
        return;
    }
    let Ok(executable) = std::env::current_exe() else {
        return;
    };
    let error = std::process::Command::new(executable)
        .args(std::env::args_os().skip(1))
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .exec();
    eprintln!("studio: could not switch to XWayland for file drops: {error}");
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
    eprintln!("usage: arcana-studio  # open the untitled starter scene");
    eprintln!("       arcana-studio <PROJECT_DIR> [--window]");
    eprintln!("       arcana-studio --export-cosmos <PROJECT_DIR> <OUTPUT_DIR>");
    eprintln!("       arcana-studio --install-model-embeddings");
}
