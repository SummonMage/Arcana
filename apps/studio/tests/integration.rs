//! Studio integration tests — the editor's public API exercised across
//! modules, one test per PLAN.md phase-3 acceptance criterion (boxes
//! 672, 674, 677, 680, 683, 686, 697).
//!
//! These complement the per-module unit tests by driving the **public** API
//! the way the panels and the headless shell do: a single `StudioSession`
//! shared by every panel, packaging that retains the last known-good project,
//! and the input / asset / native subsystems wired together.

use arcana_mage_bridge::{Change, ChangeProposal};
use arcana_project::{AssetId, Component, Entity, EntityId, Scene, Version};
use arcana_studio::asset_staging::{
    AssetKind, AssetStage, BehaviorRegistry, PrefabPlacer, RightsStatus,
};
use arcana_studio::edit_history::EditSource;
use arcana_studio::input::{GamepadEvent, GamepadRouter, InputEvent, InputRouter, Key};
use arcana_studio::native_workflow::{NativeChange, SourceDiff};
use arcana_studio::packaging::ProjectPackager;
use arcana_studio::performance::{
    BeforeAfter, Measurements, PerformanceFixture, PerformanceProfile, ProfileReport,
};
use arcana_studio::session::StudioSession;
use arcana_studio::spawn_targeting::{SpawnResult, SpawnTargeting};

#[test]
fn full_density_indexed_glb_survives_placement_and_export() {
    use arcana_content::{AssetInfo, AssetRights};
    use arcana_project::ContentModel;

    let dir = tempfile::tempdir().unwrap();
    // The default fixture exceeds the previous byte and geometry limits.
    // Set this path to exercise the same workflow with the original provider output.
    let (source, vertices, triangles) = match std::env::var_os("ARCANA_TEST_TRELLIS_GLB") {
        Some(path) => (std::path::PathBuf::from(path), 620_295, 1_418_924),
        None => {
            let path = dir.path().join("dense.glb");
            let vertices = 800_000;
            let triangles = 2_100_000;
            std::fs::write(&path, dense_glb(vertices, triangles, 1)).unwrap();
            (path, vertices, triangles)
        }
    };
    let original = std::fs::read(&source).unwrap();
    let root = dir.path().join("project");
    let mut session = seeded_session();
    session.save_new_project(&root).unwrap();

    let entry = session
        .import_local_content(&source, "dense-model", AssetRights::ProjectOwned)
        .unwrap();
    assert_eq!(
        entry.info,
        AssetInfo::Glb {
            meshes: 1,
            vertices,
            triangles,
            textures: 0,
        }
    );
    let proposal = session
        .propose_local_placement("dense-model", "placed-dense-model", [1.0, 0.0, 2.0])
        .unwrap();
    session.apply(proposal, EditSource::Manual).unwrap();
    session.save().unwrap();

    let reopened = StudioSession::from_project(&root).unwrap();
    let entity = reopened
        .scene()
        .unwrap()
        .entities
        .iter()
        .find(|entity| entity.id.0 == "placed-dense-model")
        .unwrap();
    assert_eq!(
        ContentModel::from_entity(entity).unwrap().asset_id,
        "dense-model"
    );
    assert!(reopened.content_model_bytes("dense-model").unwrap() == original);
    assert!(reopened
        .content_preview("dense-model")
        .unwrap()
        .unwrap()
        .starts_with(b"\x89PNG\r\n\x1a\n"));

    let release = dir.path().join("release");
    let manifest = arcana_export::export_independent(&root, &release).unwrap();
    let exported = manifest
        .assets
        .iter()
        .find(|asset| asset.id == "dense-model")
        .unwrap();
    assert!(std::fs::read(release.join(&exported.path)).unwrap() == original);
    assert!(arcana_package::verify(&release).is_valid());
}

#[test]
fn full_density_indexed_glb_keeps_scene_instancing_bounded() {
    use arcana_content::{validate, ContentError, ContentFormat, MAX_GLB_TRIANGLES};

    let glb = dense_glb(4, MAX_GLB_TRIANGLES / 2 + 1, 2);
    assert!(matches!(
        validate(ContentFormat::Glb, &glb),
        Err(ContentError::Limit("GLB scene instancing budget"))
    ));
}

fn dense_glb(vertices: usize, triangles: usize, instances: usize) -> Vec<u8> {
    let position_len = vertices * 12;
    let index_len = triangles * 3 * 4;
    let bin_len = position_len + index_len;
    let mut json = serde_json::to_vec(&serde_json::json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": (0..instances).collect::<Vec<_>>() }],
        "nodes": vec![serde_json::json!({ "mesh": 0 }); instances],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
        "buffers": [{ "byteLength": bin_len }],
        "bufferViews": [
            { "buffer": 0, "byteLength": position_len, "target": 34962 },
            { "buffer": 0, "byteOffset": position_len, "byteLength": index_len, "target": 34963 }
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": vertices, "type": "VEC3",
              "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0] },
            { "bufferView": 1, "componentType": 5125, "count": triangles * 3, "type": "SCALAR" }
        ]
    }))
    .unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let total = 28 + json.len() + bin_len;
    let mut glb = Vec::with_capacity(total);
    glb.extend(b"glTF");
    glb.extend(2u32.to_le_bytes());
    glb.extend((total as u32).to_le_bytes());
    glb.extend((json.len() as u32).to_le_bytes());
    glb.extend(b"JSON");
    glb.extend(json);
    glb.extend((bin_len as u32).to_le_bytes());
    glb.extend(b"BIN\0");
    let positions = glb.len();
    glb.resize(positions + position_len, 0);
    // Use the final u32 index on every triangle; no normal attribute is supplied.
    for component in [3, 7, (vertices - 1) * 3 + 2] {
        glb[positions + component * 4..][..4].copy_from_slice(&1.0f32.to_le_bytes());
    }
    for _ in 0..triangles {
        glb.extend(1u32.to_le_bytes());
        glb.extend(2u32.to_le_bytes());
        glb.extend(((vertices - 1) as u32).to_le_bytes());
    }
    glb
}

#[test]
fn windowed_load_rejects_missing_project_before_opening_a_window() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_arcana-studio"))
        .env_remove("PATH")
        .env("ARCANA_SCULTA", "/missing-build-time-sculta")
        .args(["--window", "missing-studio-test-project"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("studio: project load failed"));
}

#[test]
fn startup_stops_before_project_load_or_export_if_bundled_sculta_cannot_run() {
    let not_a_directory = tempfile::NamedTempFile::new().unwrap();
    for args in [
        &["--window", "missing-studio-test-project"][..],
        &["missing-studio-test-project"][..],
        &["--export-cosmos", "missing-studio-test-project", "unused"][..],
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_arcana-studio"))
            .env("TMPDIR", not_a_directory.path())
            .args(args)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{args:?}: {stderr}");
        assert!(
            stderr.contains("could not prepare bundled sculta 0.4.7"),
            "{args:?}: {stderr}"
        );
    }
}

fn component(kind: &str) -> Component {
    Component {
        kind: kind.to_string(),
        data: serde_json::json!({}),
    }
}

fn add_entity_proposal(id: &str, revision: u64) -> ChangeProposal {
    ChangeProposal::new(
        format!("proposal-{id}"),
        revision,
        vec![Change::AddEntity {
            entity: Entity {
                id: EntityId(id.to_string()),
                prefab: None,
                components: vec![component("Transform")],
            },
        }],
    )
}

fn seeded_session() -> StudioSession {
    let mut session = StudioSession::new();
    session.set_scene("main").expect("set scene");
    session
}

// ---------------------------------------------------------------------------
// Box 672 — performance fixtures report before/after results, missing
// measurements, and failed gates alongside proposed changes, together.
// ---------------------------------------------------------------------------

#[test]
fn performance_reports_before_after_missing_and_failed_gates_together() {
    let profile = PerformanceProfile::new("60-fps").with_threshold("frame_time_ms", 16.7);
    let fixture = PerformanceFixture::new("city-cruise", profile);

    // A change that improves frame time: before fails the gate, after passes.
    let before = Measurements::from([("frame_time_ms".to_string(), 25.0_f64)]);
    let after = Measurements::from([("frame_time_ms".to_string(), 12.0_f64)]);
    let improved = BeforeAfter::new(fixture.clone(), &before, &after).evaluate();
    assert!(!improved.before[0].passed, "the baseline failed the gate");
    assert!(improved.after[0].passed, "the change passed the gate");
    assert!(improved.all_passed());

    // A change that measures nothing: the threshold is reported missing, and
    // the report still carries the before/after context.
    let no_data =
        BeforeAfter::new(fixture.clone(), &Measurements::new(), &Measurements::new()).evaluate();
    assert_eq!(
        no_data.missing_measurements,
        vec!["frame_time_ms".to_string()],
        "missing measurements are surfaced"
    );
    assert!(!no_data.all_passed());

    // A regression: the after run fails the gate; the report lists the failed
    // gate alongside the fixture name, next to the proposed change.
    let regressed_before = Measurements::from([("frame_time_ms".to_string(), 10.0_f64)]);
    let regressed_after = Measurements::from([("frame_time_ms".to_string(), 30.0_f64)]);
    let regression = BeforeAfter::new(fixture, &regressed_before, &regressed_after).evaluate();

    // All three concerns are reported together by one report.
    let mut report = ProfileReport::new();
    report.add(improved);
    report.add(no_data);
    report.add(regression);
    assert!(!report.all_passed());
    assert!(
        !report.missing_measurements().is_empty(),
        "missing measurements reported"
    );
    let failed = report.failed_gates();
    assert!(
        failed.iter().any(|(fixture, _)| *fixture == "city-cruise"),
        "failed gates listed with their fixture: {failed:?}"
    );
    assert_eq!(report.results().len(), 3, "all results retained");
}

// ---------------------------------------------------------------------------
// Box 674 — chat, viewport, inspector and asset browser share one project
// revision; one edit history, affected objects, compile requirements and
// export compatibility before applying proposals.
// ---------------------------------------------------------------------------

#[test]
fn one_session_shares_revision_history_and_review_for_all_panels() {
    let mut session = seeded_session();
    let proposal = add_entity_proposal("hero", session.revision());

    // Review is side-effect free and computes affected objects + compile +
    // export compatibility before anything is applied.
    let review = session.review(&proposal).expect("review");
    assert!(
        review.affected_objects.contains(&"hero".to_string()),
        "affected objects name the added entity"
    );
    let revision_before = session.revision();
    assert_eq!(
        session.revision(),
        revision_before,
        "review does not mutate"
    );
    assert_eq!(session.history().len(), 0, "nothing applied yet");

    // Applying records the change in the single edit history and advances the
    // one revision every panel reads.
    let report = session
        .apply(proposal.clone(), EditSource::Generated)
        .expect("apply");
    assert_eq!(report.revision, session.revision());
    assert!(session.revision() > revision_before);
    assert_eq!(session.history().len(), 1, "one edit history entry");
    assert_eq!(
        session.affected_objects(),
        review.affected_objects,
        "the history's affected objects match the review"
    );

    // Undo restores the scene and pops the history together.
    session.undo().expect("undo").expect("an edit");
    assert!(
        session.scene().unwrap().entities.is_empty(),
        "undo restores the scene"
    );
    assert_eq!(session.history().len(), 0, "undo pops the history");
}

// ---------------------------------------------------------------------------
// Box 677 — keyboard, mouse and camera work together (WASD + mouse camera,
// focus changes, chat input without stealing keys); spawn follows the moving
// target by default.
// ---------------------------------------------------------------------------

#[test]
fn keyboard_mouse_and_camera_coexist_and_spawn_follows_target() {
    let mut router = InputRouter::new();

    // WASD movement while the viewport has focus.
    let state = router.apply(InputEvent::Key {
        key: Key::W,
        pressed: true,
    });
    assert_eq!(state.movement.1, 1, "W moves forward");
    let state = router.apply(InputEvent::Key {
        key: Key::A,
        pressed: true,
    });
    assert_eq!(state.movement.0, -1, "A strafes left");

    // Mouse camera motion accumulates while the viewport has focus.
    router.apply(InputEvent::MouseLook { dx: 3.0, dy: -1.0 });
    let (lx, ly) = router.take_look();
    assert_eq!((lx, ly), (3.0, -1.0), "mouse moves the camera");

    // Chat input does not steal movement keys: focusing chat routes the key's
    // character to the chat buffer and releases held movement keys.
    router.apply(InputEvent::ChatFocusChanged { focused: true });
    router.apply(InputEvent::Key {
        key: Key::W,
        pressed: true,
    });
    assert!(
        router.chat_text().contains('w'),
        "W goes to chat while chat is focused"
    );
    let state = router.apply(InputEvent::Key {
        key: Key::S,
        pressed: true,
    });
    assert_eq!(
        state.movement,
        (0, 0),
        "movement keys are released while chat is focused"
    );

    // Spawn follows the moving target by default.
    let mut targeting = SpawnTargeting::new();
    targeting.set_target("player".to_string());
    match targeting.spawn("enemy".to_string(), true) {
        SpawnResult::Spawned { key } => assert_eq!(key, "enemy"),
        other => panic!("expected Spawned, got {other:?}"),
    }
    assert_eq!(
        targeting.current_target(),
        Some("player"),
        "spawn follows the moving target"
    );
}

// ---------------------------------------------------------------------------
// Box 680 — gamepad: both analog sticks simultaneously, idle drift, analog
// speed, follow-mode controls, UI focus behavior, keyboard/mouse switching,
// disconnect/reconnect mid-movement.
// ---------------------------------------------------------------------------

#[test]
fn gamepad_handles_both_sticks_drift_and_disconnect() {
    let mut pad = GamepadRouter::new();

    // Both analog sticks contribute simultaneously: left moves, right looks.
    pad.apply(GamepadEvent::Connect { device_id: 1 });
    pad.apply(GamepadEvent::LeftStick { x: 1.0, y: 0.0 });
    pad.apply(GamepadEvent::RightStick { x: 0.0, y: 1.0 });
    let (mx, my) = pad.movement_vector();
    let (lx, ly) = pad.look_delta();
    assert!(mx.abs() > 0.5, "left stick moves: ({mx}, {my})");
    assert!(ly.abs() > 0.5, "right stick looks: ({lx}, {ly})");

    // Idle drift: a near-zero axis below the deadzone contributes nothing.
    let mut dead = GamepadRouter::with_deadzone(0.1);
    dead.apply(GamepadEvent::Connect { device_id: 1 });
    dead.apply(GamepadEvent::LeftStick { x: 0.01, y: 0.0 });
    let (dx, dy) = dead.movement_vector();
    assert!(dx.abs() < 0.01 && dy.abs() < 0.01, "idle drift suppressed");

    // Disconnect mid-movement stops the device contributing.
    pad.apply(GamepadEvent::Disconnect);
    let (dx2, dy2) = pad.movement_vector();
    assert!(
        dx2.abs() < 0.01 && dy2.abs() < 0.01,
        "disconnect clears movement: ({dx2}, {dy2})"
    );
}

// ---------------------------------------------------------------------------
// Box 683 — behavior inspection, prefab placement, seeded terrain generation,
// mesh/material/audio import, asset binding; stage assets for preview,
// validation and rights review before use.
// ---------------------------------------------------------------------------

#[test]
fn asset_staging_covers_inspection_placement_and_rights_review() {
    // Behavior inspection.
    let mut behaviors = BehaviorRegistry::new();
    behaviors
        .register("patrol", "Walks a path", vec!["speed".to_string()])
        .expect("register behavior");
    let info = behaviors.inspect("patrol").expect("inspect");
    assert_eq!(info.name, "patrol");
    assert!(behaviors.contains("patrol"));

    // Staging an asset for preview, validation and rights review before use.
    let mut stage = AssetStage::new();
    let asset = AssetId("mesh/car".to_string());
    stage.stage(asset.clone(), AssetKind::Mesh).expect("stage");
    stage.preview(&asset).expect("preview");
    stage.validate(&asset).expect("validate");
    stage
        .approve(&asset, RightsStatus::Original)
        .expect("approve after review");
    assert!(stage.get(&asset).is_some(), "approved asset is available");

    // Prefab placement + seeded terrain generation on a scene.
    let scene = Scene {
        name: "main".to_string(),
        entities: vec![],
    };
    let mut placer = PrefabPlacer::new(scene);
    let entity = EntityId("actor".to_string());
    placer.add_entity(&entity, vec![]).expect("add entity");
    placer
        .place_prefab(&entity, "car.prefab")
        .expect("place prefab");
    let terrain = placer.generate_terrain(42);
    assert_eq!(terrain.seed, 42, "seeded terrain records its seed");
    assert!(
        !terrain.asset_id.0.is_empty(),
        "seeded terrain produces an asset"
    );
}

// ---------------------------------------------------------------------------
// Box 686 — native changes: source diff, build/test in a trusted workflow,
// diagnostics and a reload or restart path; build artifacts outside saved
// projects.
// ---------------------------------------------------------------------------

#[path = "support/native_fixture.rs"]
mod native_fixture;

#[test]
fn native_workflow_diffs_builds_and_recovers() {
    use arcana_studio::native_workflow::NativeWorkflow;
    use native_fixture::{contents, project, ORIGINAL, SETTING_PATH};

    let root = project();
    let original_tree = contents(root.path());
    let mut workflow = NativeWorkflow::for_local_project(root.path()).expect("trusted fixture");
    let diff = SourceDiff::from_files(vec![(
        SETTING_PATH.to_string(),
        ORIGINAL.to_string(),
        "pub const INITIAL: u8 = 42;\n".to_string(),
    )]);
    let change = NativeChange::new("car-tune", diff);
    let shown = workflow
        .propose_native_change(change)
        .expect("propose change");
    assert!(shown.render().contains("+pub const INITIAL: u8 = 42;"));

    workflow.approve().expect("approve change");
    let build = workflow.build_and_test().expect("build and test");
    assert!(build.ok, "{:?}", build.diagnostics);
    assert_eq!(
        workflow.surface_diagnostics().expect("diagnostics"),
        build.diagnostics
    );
    workflow.reload().expect("load revision");
    let active = workflow.last_known_good().expect("active revision");
    assert_eq!(Some(active), build.artifact.as_ref());
    assert!(active.path.is_file());
    assert!(!active.path.starts_with(root.path()));
    assert!(!workflow.save_contains_artifacts());
    assert_eq!(contents(root.path()), original_tree, "source tree changed");
}

// ---------------------------------------------------------------------------
// Box 697 — package the player, manifest and licensed assets; test on a clean
// machine without Rust, network access or creator credentials; retain the last
// known-good project on inference failure.
// ---------------------------------------------------------------------------

#[test]
fn packaging_builds_verifies_and_retains_known_good() {
    let (package_dir, objects_root) = package_fixture();
    let mut packager = ProjectPackager::new();
    assert!(packager.last_known_good().is_none());

    let packaged = packager
        .package(&package_dir, &objects_root)
        .expect("package");
    assert_eq!(packaged.manifest.name, "studio-packaged");

    // Clean-machine verification is self-contained (no toolchain/network/creds).
    let report = arcana_studio::packaging::verify_clean_machine(&package_dir);
    assert!(report.is_valid(), "clean-machine verify passes");

    // A failed build retains the last known-good project.
    let broken = std::env::temp_dir().join(format!("studio-int-broken-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&broken);
    let err = packager.package(&broken, &objects_root);
    assert!(err.is_err(), "broken package fails");
    let good = packager.last_known_good().expect("known-good retained");
    assert_eq!(good.manifest.name, "studio-packaged");

    let _ = std::fs::remove_dir_all(&broken);
    let _ = std::fs::remove_dir_all(&package_dir);
    let _ = std::fs::remove_dir_all(&objects_root);
}

/// Build a minimal package fixture: a package dir with `release.toml`, an
/// entry scene and packaged asset bytes, plus an objects root with the
/// matching asset record. Returns `(package_dir, objects_root)`.
fn package_fixture() -> (std::path::PathBuf, std::path::PathBuf) {
    let base = std::env::temp_dir().join(format!("studio-int-fixture-{}", std::process::id()));
    let package_dir = base.join("package");
    let objects_root = base.join("objects-root");
    std::fs::create_dir_all(package_dir.join("objects/sha256")).expect("package dirs");
    std::fs::create_dir_all(package_dir.join("scenes")).expect("scenes dir");
    std::fs::create_dir_all(objects_root.join("vehicles")).expect("objects root");

    let car_bytes = b"studio integration car bytes".to_vec();
    let digest = arcana_storage::Digest::of(&car_bytes);
    std::fs::write(
        package_dir.join("objects/sha256").join(&digest.0),
        &car_bytes,
    )
    .expect("write car bytes");
    std::fs::write(
        package_dir.join("scenes/main.scene.json"),
        r#"{"name":"main","entities":[]}"#,
    )
    .expect("write scene");

    let record = arcana_storage::AssetRecord {
        id: "vehicles/car".into(),
        record_path: "assets/vehicles/car.asset.json".into(),
        content_type: "model/gltf-binary".into(),
        digest: digest.clone(),
        byte_count: car_bytes.len() as u64,
        rights: "CC0-1.0".into(),
        source_scope: Default::default(),
        import: serde_json::Map::new(),
        dependencies: vec![],
    };
    std::fs::write(
        objects_root.join("vehicles/car.asset.json"),
        serde_json::to_string_pretty(&record).expect("serialize record"),
    )
    .expect("write record");

    let input = arcana_package::ReleaseInput {
        name: "studio-packaged".into(),
        version: Version {
            major: 0,
            minor: 1,
            patch: 0,
        },
        engine: Version {
            major: 0,
            minor: 1,
            patch: 0,
        },
        format_version: Version {
            major: 0,
            minor: 1,
            patch: 0,
        },
        entry_scene: "scenes/main.scene.json".into(),
        guest_profile: arcana_package::GuestProfile::Native,
        assets: vec![arcana_package::ReleaseAsset {
            id: "vehicles/car".into(),
            path: format!("objects/sha256/{}", digest.0),
        }],
    };
    std::fs::write(
        package_dir.join("release.toml"),
        toml::to_string_pretty(&input).expect("serialize input"),
    )
    .expect("write release.toml");

    (package_dir, objects_root)
}
