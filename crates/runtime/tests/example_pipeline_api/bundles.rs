//! Exercise persisted Studio chat scenes, not a hand-written second set of fixtures.
use super::{headless_with, read_frame};
use arcana_runtime::{
    bevy_camera, bevy_controls, bevy_flat, bevy_gizmo, bevy_hud, bevy_mesh, bevy_motion,
    bevy_playback, bevy_sprite, load_project_tolerant, scene, LoadedProject,
};
use bevy::{
    camera::RenderTarget,
    prelude::*,
    render::{error_handler::RenderErrorHandler, render_resource::TextureFormat},
    time::TimeUpdateStrategy,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) const TARGETS: [&str; 3] = ["project", "Independent", "Cosmos"];

pub(super) fn queue() -> impl Iterator<Item = String> {
    include_str!("../../../../checks/bevy-examples/queue.jsonl").lines().map(|row| {
        let row: serde_json::Value = serde_json::from_str(row).unwrap();
        row["id"].as_str().unwrap().to_owned()
    })
}

pub(super) fn load(root: &Path, index: usize, name: &str) -> LoadedProject {
    let path = root.join(index.to_string()).join(name);
    let loaded = load_project_tolerant(&path);
    assert!(loaded.errors.is_empty(), "{}: {:?}", path.display(), loaded.errors);
    loaded
}

pub(super) fn report_difference(id: &str, name: &str, source: &Image, other: &Image) {
    let a = source.data.as_ref().unwrap();
    let b = other.data.as_ref().unwrap();
    let mut pixels = 0;
    let mut max_delta = 0;
    for (src, dst) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        if src != dst {
            pixels += 1;
            for (x, y) in src.iter().zip(dst) {
                max_delta = max_delta.max(x.abs_diff(*y));
            }
        }
    }
    eprintln!("difference {id} {name}: {pixels} pixels, max channel delta {max_delta}");
    if let Some(dir) = std::env::var_os("ARCANA_TEST_IMAGES") {
        let dir = PathBuf::from(dir);
        for (key, image) in [("project", source), (name, other)] {
            image.clone().try_into_dynamic().unwrap()
                .save(dir.join(format!("{}-{key}.png", id.replace(':', "_")))).unwrap();
        }
    }
}

#[test]
#[ignore = "Requires a private retained corpus; run compare-catalogue.sh"]
fn compare_editable_bundles() {
    let Some(root) = std::env::var_os("ARCANA_TEST_BUNDLES").map(PathBuf::from) else {
        panic!("run checks/bevy-examples/compare-catalogue.sh to supply saved projects");
    };
    let mut app = headless_with(|app| {
        app.add_plugins((
            bevy_flat::plugin, bevy_sprite::plugin, bevy_controls::plugin,
            bevy_playback::plugin, bevy_gizmo::BevyGizmoPlugin,
            bevy_camera::install_player, bevy_hud::install_player,
        ));
        app.add_systems(Update, (bevy_mesh::materialize, bevy_motion::animate));
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        app.insert_resource(RenderErrorHandler(|error, _, _| panic!("render error: {error:?}")));
    });
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(Image::new_target_texture(
        320, 240, TextureFormat::Rgba8Unorm, Some(TextureFormat::Rgba8UnormSrgb),
    ));
    let mut checked = 0;
    for (index, entry) in queue().enumerate() {
        let id = entry.as_str();
        if arcana_project::bevy_lab::IDS.contains(&id) { continue; }
        let mut source: Option<Image> = None;
        for name in TARGETS {
            let loaded = load(&root, index, name);
            let frame = render(&mut app, &target, loaded, id);
            if let Some(expected) = &source {
                if expected.data != frame.data {
                    report_difference(id, name, expected, &frame);
                    panic!("{id}: {name} frame differs from source");
                }
            } else {
                source = Some(frame);
            }
        }
        eprintln!("matched editable {id}");
        checked += 1;
    }
    assert_eq!(checked + arcana_project::bevy_lab::IDS.len(), queue().count());
}

fn render(app: &mut App, target: &Handle<Image>, loaded: LoadedProject, id: &str) -> Image {
    let world = app.world_mut();
    let before = world.query::<Entity>().iter(world).collect::<std::collections::HashSet<_>>();
    let stats = scene::spawn_scene(world, &loaded.scene);
    assert_eq!(stats.skipped_components, 0, "{id}: {stats:?}");
    let camera = world.spawn((
        Camera3d::default(), RenderTarget::Image(target.clone().into()),
        Transform::from_xyz(0., 1.5, 5.).looking_at(Vec3::ZERO, Vec3::Y),
    )).id();
    bevy_sprite::spawn(&mut world.commands(), camera, &loaded.scene);
    bevy_flat::spawn(&mut world.commands(), camera, &loaded.scene);
    world.insert_resource(loaded);
    world.flush();
    // Track just the scene, not entities that the render plugins create lazily
    // during update (pipelines, picking observers, screenshot requests, etc.).
    let spawned: Vec<_> = world.query_filtered::<Entity, (Without<ChildOf>, Without<bevy::ecs::resource::IsResource>)>()
        .iter(world).filter(|e| !before.contains(e)).collect();
    // Hold virtual time fixed for deterministic source vs. bundle comparisons.
    for _ in 0..5 { app.update(); }
    let frame = read_frame(app, target, id);
    let world = app.world_mut();
    for entity in spawned.into_iter().filter(|e| *e != camera) {
        if world.entities().contains(entity) { world.despawn(entity); }
    }
    let hud: Vec<_> = world.query_filtered::<Entity, With<bevy_hud::HudRoot>>().iter(world).collect();
    for entity in hud {
        world.despawn(entity);
    }
    world.despawn(camera);
    frame
}
