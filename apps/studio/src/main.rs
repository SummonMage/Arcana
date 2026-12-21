//! Arcana Studio: the desktop editor, viewport, inspector and MAGE chat.
//!
//! # Usage
//!
//! ```text
//! arcana-studio <PROJECT_DIR> [--window]
//! ```
//!
//! By default the project is loaded **headlessly** into a [`StudioSession`]:
//! the scene is seeded from the project, the session's revision / scene /
//! edit-history state is reported, and a review-before-apply round trip
//! (apply → undo) is exercised so the integration layer is proven outside a
//! window. The process exits non-zero if the project fails to load.
//!
//! Pass `--window` to open a Bevy window with the editor panels (chat,
//! viewport, inspector, asset browser) wired through [`StudioPlugin`]. The
//! panels are placeholders here — they prove the windowed path boots and that
//! the session is available as a resource; the full editor UI is a later step.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use arcana_mage_bridge::{Change, ChangeProposal};
use arcana_project::{Component, Entity, EntityId};
use arcana_studio::edit_history::EditSource;
use arcana_studio::input::camera::SceneCameraPlugin;
use arcana_studio::plugin::StudioPlugin;
use arcana_studio::session::StudioSession;
use bevy::prelude::*;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
        run_headless(&project_dir)
    }
}

/// Load the project into a [`StudioSession`], report its state, and exercise
/// the review-before-apply / undo flow so the integration layer is proven.
fn run_headless(project_dir: &Path) -> ExitCode {
    let mut session = match StudioSession::from_project(project_dir) {
        Ok(session) => session,
        Err(err) => {
            eprintln!("studio: project load failed: {err}");
            return ExitCode::FAILURE;
        }
    };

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

    // Review-before-apply round trip (PLAN.md box 674): review a proposal,
    // apply it, then undo it — all through the one session.
    let proposal = ChangeProposal::new(
        "studio-shell-demo",
        session.revision(),
        vec![Change::AddEntity {
            entity: Entity {
                id: EntityId("studio-shell-demo".to_string()),
                prefab: None,
                components: vec![Component {
                    kind: "Transform".to_string(),
                    data: serde_json::json!({}),
                }],
            },
        }],
    );

    match session.review(&proposal) {
        Ok(review) => {
            println!("  review affected objects: {:?}", review.affected_objects);
        }
        Err(err) => {
            eprintln!("  review failed: {err}");
            return ExitCode::FAILURE;
        }
    }

    match session.apply(proposal, EditSource::Generated) {
        Ok(report) => {
            println!("  applied at revision {}", report.revision);
            println!("  edit history: {} entries", session.history().len());
        }
        Err(err) => {
            eprintln!("  apply failed: {err}");
            return ExitCode::FAILURE;
        }
    }

    match session.undo() {
        Ok(Some(_)) => {
            println!(
                "  undone; edit history: {} entries",
                session.history().len()
            );
        }
        Ok(None) => {
            eprintln!("  nothing to undo");
            return ExitCode::FAILURE;
        }
        Err(err) => {
            eprintln!("  undo failed: {err}");
            return ExitCode::FAILURE;
        }
    }

    ExitCode::SUCCESS
}

/// Resource carrying the project directory the windowed editor loads.
#[derive(Resource)]
struct StudioProjectDir(PathBuf);

/// Open a Bevy window with the editor panels wired through [`StudioPlugin`].
fn run_windowed(project_dir: &Path) {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins);
    app.add_plugins(StudioPlugin);
    app.insert_resource(StudioProjectDir(project_dir.to_path_buf()));
    // Shared scene camera + keyboard/mouse/gamepad input, the same logic the
    // exported game uses (PLAN.md boxes 677/680).
    app.add_plugins(SceneCameraPlugin);
    app.add_systems(Startup, load_project_and_build_ui);
    app.run();
}

/// Load the project into the session resource and spawn placeholder editor
/// panels. The panels are labeled placeholders (chat, viewport, inspector,
/// asset browser); they prove the windowed path boots and the session is
/// available as a resource.
fn load_project_and_build_ui(
    dir: Res<StudioProjectDir>,
    mut session: ResMut<StudioSession>,
    mut commands: Commands,
) {
    match StudioSession::from_project(&dir.0) {
        Ok(loaded) => *session = loaded,
        Err(err) => eprintln!("studio: project load failed: {err}"),
    }

    let panels = [
        ("Chat", Color::srgb(0.20, 0.25, 0.35)),
        ("Viewport", Color::srgb(0.15, 0.20, 0.15)),
        ("Inspector", Color::srgb(0.30, 0.25, 0.20)),
        ("Assets", Color::srgb(0.25, 0.20, 0.30)),
    ];
    for (index, (label, color)) in panels.into_iter().enumerate() {
        let left = Val::Px(10.0 + index as f32 * 210.0);
        // Panel background.
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left,
                top: Val::Px(10.0),
                width: Val::Px(200.0),
                height: Val::Px(80.0),
                ..default()
            },
            BackgroundColor(color),
        ));
        // Overlapping text label (no hierarchy needed).
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left,
                top: Val::Px(38.0),
                width: Val::Px(200.0),
                ..default()
            },
            Text::new(label),
            TextFont {
                font_size: 20.0,
                ..default()
            },
            TextColor(Color::WHITE),
        ));
    }
}

fn print_usage() {
    eprintln!("usage: arcana-studio <PROJECT_DIR> [--window]");
}
