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
//! Pass `--window` to open a Bevy window instead. A scene-authored controller
//! drives a visible cube; platform-only scenes use a first-person camera.
//! Set `ARCANA_WALK_SAVE` to a writable file outside the project to enable
//! F5/F9 save and load of walking physics and ordered race progress.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod cursor;
mod walking;
mod walking_customization;

use arcana::runtime::{ControlledCube, PlatformCollider};
use arcana::{HeadlessRunner, ProjectPlugin};
use arcana_input::camera::SceneCameraPlugin;
use arcana_player::revalidate_package;
use arcana_project::SkyEnvironment;
use arcana_runtime::sky::{self, ActiveSky};
use arcana_runtime::terrain::TerrainGround;
use bevy::prelude::{
    App, Camera3d, Commands, DefaultPlugins, Entity, IntoScheduleConfigs, PostStartup, PostUpdate,
    PreStartup, PreUpdate, Query, Res, Resource, Update, With,
};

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

    run_player(&project_dir, ticks, window)
}

/// Revalidate before starting either the window or the headless simulation.
///
/// Revalidation issues (and hard revalidation errors) fail the run without
/// simulating, so a corrupt package is never silently played.
fn run_player(project_dir: &Path, ticks: usize, window: bool) -> ExitCode {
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
            if window {
                return run_windowed(project_dir);
            }
            let report = HeadlessRunner::run_with_setup(project_dir, ticks, |app| {
                if app.world().contains_resource::<TerrainGround>() {
                    app.add_systems(bevy::prelude::Startup, walking::setup_headless)
                        .add_systems(bevy::prelude::FixedUpdate, walking::walk_headless);
                }
            });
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
mod content_models;

// Opt-in screenshot clock: keep rendering and processing input while paused.
// Each byte in the private clock file requests one quarter-second step.
#[derive(Resource)]
struct ScreenshotClock(PathBuf);

fn step_screenshot_clock(
    path: Res<ScreenshotClock>,
    time: Res<bevy::prelude::Time>,
    mut clock: bevy::prelude::ResMut<bevy::time::TimeUpdateStrategy>,
) {
    let millis = std::fs::metadata(&path.0).map_or(0, |m| m.len().min(2) * 250);
    let target = std::time::Duration::from_millis(millis);
    *clock = bevy::time::TimeUpdateStrategy::ManualDuration(target.saturating_sub(time.elapsed()));
}

fn run_windowed(project_dir: &Path) -> ExitCode {
    use bevy::app::PluginGroup;
    let mut app = App::new();
    use arcana_runtime::{fog, materials, sun_shafts};
    app.add_plugins(content_models::ModelSource::new(project_dir))
        .add_plugins(DefaultPlugins.set(arcana_runtime::bevy_lab::gltf_plugin()))
        .add_plugins((
            sky::SkyRenderPlugin,
            materials::SceneMaterialPlugin,
            sun_shafts::SunShaftsRenderPlugin,
            fog::FogPlugin,
        ));
    if let Some(clock_path) = std::env::var_os("ARCANA_SCREENSHOT_CLOCK") {
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
            std::time::Duration::ZERO,
        ))
        .insert_resource(ScreenshotClock(clock_path.into()))
        .add_systems(Update, step_screenshot_clock);
    }
    app.add_plugins(ProjectPlugin {
        project_dir: project_dir.to_path_buf(),
    });
    let loaded = app.world().resource::<arcana_project::LoadedProject>();
    if !loaded.errors.is_empty() {
        eprintln!("could not load project: {}", loaded.errors.join("; "));
        return ExitCode::FAILURE;
    }
    let race = loaded
        .race
        .as_ref()
        .and_then(|race| walking::WalkingRace::from_scene(race, &loaded.scene));
    let active_sky = ActiveSky(SkyEnvironment::from_scene(&loaded.scene));
    let slot = std::env::var_os("ARCANA_WALK_SAVE").map(|path| walking::SaveSlot {
        path: path.into(),
        scene: format!("{}:{}", loaded.manifest.project.0, loaded.scene.name),
    });
    let active_materials = materials::ActiveSceneMaterials::from_scene(&loaded.scene);
    let active_sun_shafts =
        sun_shafts::ActiveSunShafts(arcana_project::SunShafts::from_scene(&loaded.scene));
    let active_fog = fog::ActiveFog(arcana_project::Fog::from_scene(&loaded.scene));
    if let Some(slot) = slot {
        app.insert_resource(slot);
    }
    arcana_runtime::bevy_camera::install_player(&mut app);
    arcana_runtime::bevy_hud::install_player(&mut app);
    app.add_plugins((
        arcana_runtime::bevy_gizmo::BevyGizmoPlugin,
        arcana_runtime::bevy_sprite::plugin,
        arcana_runtime::bevy_flat::plugin,
        arcana_runtime::bevy_controls::plugin,
        arcana_runtime::bevy_playback::plugin,
        arcana_runtime::bevy_lab::plugin,
    ))
    .add_systems(PreStartup, arcana_runtime::bevy_mesh::materialize)
    .add_systems(PreUpdate, arcana_runtime::bevy_mesh::materialize)
    .add_systems(
        Update,
        (
            arcana_runtime::bevy_motion::animate,
            arcana_runtime::bevy_controls::update,
        )
            .chain(),
    )
    .add_systems(PostStartup, (spawn_sprites, cursor::prepare))
    .add_systems(Update, (cursor::install, cursor::animate).chain());
    app.insert_resource(active_sky)
        .insert_resource(active_materials)
        .insert_resource(active_sun_shafts)
        .insert_resource(active_fog)
        .add_systems(PostUpdate, materials::sync)
        .add_systems(PostUpdate, sky::sync);
    if app.world().contains_resource::<TerrainGround>()
        || app
            .world_mut()
            .query::<&PlatformCollider>()
            .iter(app.world())
            .next()
            .is_some()
        || app
            .world_mut()
            .query::<&ControlledCube>()
            .iter(app.world())
            .next()
            .is_some()
    {
        if let Some(race) = race {
            app.insert_resource(race);
        }
        use bevy::prelude::IntoScheduleConfigs;
        app.add_systems(bevy::prelude::Startup, walking::setup);
        app.add_systems(
            bevy::prelude::Update,
            (
                walking::walk,
                walking::draw_grid,
                walking_customization::cycle,
                walking::update_race_hud.after(walking::walk),
                walking::draw_route.after(walking::walk),
            ),
        );
    } else {
        app.add_plugins(SceneCameraPlugin);
    }
    app.run();
    ExitCode::SUCCESS
}

fn spawn_sprites(
    mut commands: Commands,
    cameras: Query<Entity, With<Camera3d>>,
    project: Res<arcana_project::LoadedProject>,
) {
    if let Ok(camera) = cameras.single() {
        arcana_runtime::bevy_sprite::spawn(&mut commands, camera, &project.scene);
        arcana_runtime::bevy_flat::spawn(&mut commands, camera, &project.scene);
    }
}

fn print_usage() {
    eprintln!("usage: arcana-player <PROJECT_DIR> [--ticks <N>] [--window]");
}
