//! Native scene components must survive both delivery paths and boot in the real player.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use arcana_export::{export_cosmos, export_independent};
use arcana_package::{GuestProfile, ReleaseManifest};
use arcana_project::{load_project, Entity, Scene, PROJECT_MANIFEST};
use arcana_publish::{PermissionKind, PermissionRecord, PublishRequest, PublishingService};
use arcana_runtime::HeadlessRunner;
use serde_json::json;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn gameplay(scene: &Scene) -> serde_json::Value {
    let spinner = scene.entities.iter().find(|e| e.id.0 == "spinner").unwrap();
    let motion = arcana_runtime::bevy_motion::motion_for(spinner).unwrap();
    let poses = [0.0, 1.0, 2.0, 10.0, 60.0].map(|seconds| {
        let sample = arcana_runtime::bevy_motion::sample(Default::default(), &motion, seconds);
        sample.rotation.to_array()
    });
    assert_ne!(poses[0], poses[1]);
    let materials = arcana_runtime::materials::ActiveSceneMaterials::from_scene(scene);
    assert!(materials.ids().any(|id| id.entity.0 == "sparks"
        && id.kind == arcana_project::MaterialKind::Fire));
    let request = serde_json::from_value(json!({
        "inputs":[
            {"keys":"d","ticks":6},
            {"keys":"w","ticks":6},
            {"keys":"","ticks":1079},
            {"keys":"r","ticks":1},
            {"keys":"a","ticks":8},
            {"keys":"","ticks":100}
        ],
        "expect":{"grounded":true,"moved":true,"resets":1}
    })).unwrap();
    let result = arcana_runtime::walking::replay(scene, None, request).unwrap();
    assert_eq!(result["passed"], true, "{result}");
    let segments = &result["segments"];
    assert_ne!(segments[0]["state"]["feet"], result["initial"]["feet"]);
    assert_ne!(segments[0]["state"]["feet"], segments[1]["state"]["feet"]);
    assert_eq!(segments[2]["state"]["feet"], segments[1]["state"]["feet"]);
    assert_eq!(segments[3]["state"], result["initial"]);
    assert_eq!(result["final"]["feet"], json!([-4.0,0.0,0.0]));
    json!({"poses":poses, "gameplay": result})
}

fn native_project(root: &Path, with_player: bool) -> Scene {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/driving/project");
    let mut project = load_project(&fixture).unwrap();
    let mut native: Vec<Entity> = serde_json::from_value(json!([
        {"id":"spinner","components":[
            {"kind":"Transform","data":{"translation":[0,1,0]}},
            {"kind":"BevyMesh","data":{"shape":"cuboid","color":[0.2,0.5,1],
                "metallic":0.6,"roughness":0.35}},
            {"kind":"BevyMotion","data":{"spin":{"axis":[0,1,0],"degrees_per_second":45}}},
            {"kind":"BevyGizmo","data":{"kind":"sphere","radius":1,"color":[1,0,0]}},
            {"kind":"BevyControls","data":{"bindings":[{"key":"Space","toggle_visibility":true}]}}
        ]},
        {"id":"sparks","components":[
            {"kind":"Transform","data":{"translation":[2,0,0]}},
            {"kind":"ParticleEmitter","data":{"effect":"fire","rate":12,"lifetime":1.5,"size":0.3,"speed":2}}
        ]},
        {"id":"floor","components":[
            {"kind":"WalkablePlatform","data":{"top":[0,0,0],"size":[20,20]}}
        ]},
        {"id":"player","components":[
            {"kind":"PlayerController","data":{"spawn":[0,0,0],"size":1,"speed":10}}
        ]},
        {"id":"lamp","components":[
            {"kind":"Transform","data":{"translation":[2,4,3]}},
            {"kind":"BevyLight","data":{"kind":"point","intensity":120000,"range":12}}
        ]},
        {"id":"view","components":[
            {"kind":"BevyCamera","data":{"fov_degrees":60,"tonemapping":"agx"}}
        ]},
        {"id":"overlay","components":[
            {"kind":"BevyHud","data":{"items":[{"text":"Space: toggle visibility"}]}}
        ]},
        {"id":"marker","components":[
            {"kind":"BevySprite","data":{"shape":"rectangle","size":[96,64],
                "color":[1,0,0,1],"velocity":[140,90],"bounce":true}}
        ]}
    ]))
    .unwrap();
    if !with_player {
        // Use the free camera and keep the moving sprite, spinning mesh and
        // fire emitter in separate regions of the captured window.
        native.retain(|entity| !matches!(entity.id.0.as_str(), "player" | "floor"));
        for entity in &mut native {
            for component in &mut entity.components {
                if component.kind == "BevySprite" {
                    component.data["position"] = json!([-300, 80]);
                }
            }
        }
    }
    project.scene.entities.extend(native);

    let scene_path = root.join(&project.manifest.entry_scene);
    fs::create_dir_all(scene_path.parent().unwrap()).unwrap();
    fs::copy(fixture.join(PROJECT_MANIFEST), root.join(PROJECT_MANIFEST)).unwrap();
    fs::write(scene_path, project.scene.to_json().unwrap()).unwrap();
    let source = load_project(root).unwrap();
    assert!(source.errors.is_empty(), "{:?}", source.errors);
    assert_eq!(source.scene, project.scene);
    if with_player {
        assert_eq!(gameplay(&source.scene), gameplay(&project.scene));
    }
    source.scene
}

fn resume_exported_game(source: &Scene, exported: &Scene, slot: &Path) {
    use arcana_project::{PlayerController, WalkablePlatform};
    use arcana_runtime::{walking::Walker, PlatformCollider};
    use bevy::prelude::Vec3;
    use std::time::Duration;
    let spawn = |scene: &Scene| {
        let p = scene.entities.iter().find_map(PlayerController::from_entity).unwrap();
        let course = scene.entities.iter().filter_map(WalkablePlatform::from_entity)
            .map(PlatformCollider).collect::<Vec<_>>();
        (Walker::new(Vec3::from_array(p.spawn), p.speed), course)
    };
    let (mut live, source_course) = spawn(source);
    let (mut resumed, export_course) = spawn(exported);
    let frame = Duration::from_millis(16);
    for _ in 0..25 {
        live.advance(Vec3::X, frame, source_course.iter(), None);
    }
    assert_ne!(live.feet(), resumed.feet());
    fs::write(slot, live.save_walk(&source.name, None).unwrap()).unwrap();
    let saved = fs::read(slot).unwrap();
    assert!(resumed.load_walk("wrong scene", None, &saved).is_err());
    resumed.load_walk(&exported.name, None, &saved).unwrap();
    assert_eq!(live.feet(), resumed.feet());
    for tick in 0..3600 {
        let input = [Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z, Vec3::X][(tick / 20) % 4];
        live.advance(input, frame, source_course.iter(), None);
        resumed.advance(input, frame, export_course.iter(), None);
        assert_eq!(live.feet(), resumed.feet(), "resumed tick {tick}");
        assert_eq!(live.feet().y, 0.0, "lost floor at tick {tick}");
    }
}

fn check_bundle(bundle: &Path, manifest: &ReleaseManifest, expected: &Scene) {
    let request = PublishRequest {
        package_dir: bundle.to_path_buf(),
        permissions: vec![PermissionRecord {
            kind: PermissionKind::ProviderTerms,
            source: "test-provider/terms".into(),
        }],
        compatible_range: None,
    };
    let mut service = PublishingService::new();
    let published = match manifest.guest_profile {
        GuestProfile::Native => service.publish(request),
        GuestProfile::MeteredWasm => service.publish_cosmos(request),
    }
    .unwrap();
    assert_eq!(&published.manifest, manifest);
    assert_eq!(&ReleaseManifest::load(bundle).unwrap(), manifest);
    let loaded = load_project(bundle).unwrap();
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    assert_eq!(loaded.manifest.entry_scene, manifest.entry_scene);
    assert_eq!(&loaded.scene, expected);
    assert_eq!(gameplay(&loaded.scene), gameplay(expected));
    resume_exported_game(expected, &loaded.scene, &bundle.with_extension("walk-save"));

    let ticks = 1200;
    let report = HeadlessRunner::run(bundle, ticks);
    assert!(report.load_errors.is_empty(), "{}", report.render());
    assert_eq!(report.ticks_simulated, ticks);
    assert_eq!(report.entities_spawned, expected.entities.len());
    assert_eq!(report.skipped_components, 0, "{}", report.render());

    let output = Command::new(env!("CARGO_BIN_EXE_arcana-player"))
        .arg(bundle)
        .arg("--ticks")
        .arg(ticks.to_string())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.trim_end().ends_with(&report.render()), "{stdout}");
}

#[test]
fn native_scene_survives_export_publication_and_headless_playback() {
    let root = std::env::temp_dir().join(format!("arcana-native-scene-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let scratch = Scratch(root);
    let project = scratch.0.join("project");
    let independent = scratch.0.join("independent");
    let cosmos = scratch.0.join("cosmos");
    let scene = native_project(&project, true);

    let exported = export_independent(&project, &independent).unwrap();
    assert_eq!(exported.guest_profile, GuestProfile::Native);
    check_bundle(&independent, &exported, &scene);

    let packaged = export_cosmos(&project, &cosmos).unwrap();
    assert_eq!(packaged.guest_profile, GuestProfile::MeteredWasm);
    check_bundle(&cosmos, &packaged, &scene);
}

#[cfg(target_os = "linux")]
#[path = "native_scene/visual.rs"]
mod visual;
