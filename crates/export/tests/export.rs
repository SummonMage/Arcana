//! Export pipeline tests: independent export creates the expected release
//! package files; the Cosmos stub creates the manifest with correct digests.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use arcana_export::{
    default_release_version, export_commercial_sample, export_cosmos, export_cosmos_stub,
    export_independent, CosmosManifest, COSMOS_MANIFEST_FILE, COSMOS_MANIFEST_KIND,
    PROJECT_MANIFEST_FILE,
};
use arcana_package::{GuestProfile, ReleaseManifest};
use arcana_project::{Manifest, ProjectId, Version};
use arcana_storage::{AssetRecord, Digest, RightsScope};

const CAR_BYTES: &[u8] = b"driving car glb";

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "arcana-export-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

fn cleanup(path: &Path) {
    let _ = fs::remove_dir_all(path);
}

/// Fixture: a project directory with `arcana.toml`, an entry scene, a car
/// asset record and its content-addressed original bytes.
fn project_fixture() -> PathBuf {
    let base = temp_dir("project");
    let project_dir = base.join("project");
    fs::create_dir_all(project_dir.join("scenes")).expect("scenes dir");
    fs::create_dir_all(project_dir.join("assets/vehicles")).expect("assets dir");
    fs::create_dir_all(project_dir.join("objects/sha256")).expect("objects dir");

    let manifest = Manifest {
        project: ProjectId("driving-demo".into()),
        format: Version {
            major: 0,
            minor: 1,
            patch: 0,
        },
        engine: Version {
            major: 0,
            minor: 1,
            patch: 0,
        },
        entry_scene: "scenes/main.scene.json".into(),
        bevy: Some("0.15.3".into()),
        license: Some("MIT".into()),
    };
    fs::write(
        project_dir.join(PROJECT_MANIFEST_FILE),
        manifest.to_toml().expect("manifest toml"),
    )
    .expect("write arcana.toml");

    fs::write(
        project_dir.join("scenes/main.scene.json"),
        r#"{"name":"main","entities":[]}"#,
    )
    .expect("write scene");

    let digest = Digest::of(CAR_BYTES);
    fs::write(
        project_dir.join("objects/sha256").join(&digest.0),
        CAR_BYTES,
    )
    .expect("write object bytes");

    let record = AssetRecord {
        id: "vehicles/car".into(),
        record_path: "assets/vehicles/car.asset.json".into(),
        content_type: "model/gltf-binary".into(),
        digest,
        byte_count: CAR_BYTES.len() as u64,
        rights: "CC0-1.0".into(),
        source_scope: Default::default(),
        import: serde_json::Map::new(),
        dependencies: vec![],
    };
    fs::write(
        project_dir.join("assets/vehicles/car.asset.json"),
        serde_json::to_string_pretty(&record).expect("record json"),
    )
    .expect("write record");

    project_dir
}

#[test]
fn player_exports_copy_only_the_referenced_terrain() {
    const TERRAIN: &str = "assets/terrain/track.arcterrain";
    const UNUSED: &str = "assets/terrain/unused.arcterrain";
    const TERRAIN_BYTES: &[u8] = b"baked terrain fixture";

    let project = project_fixture();
    let mut scene =
        arcana_project::Scene::from_json(r#"{"name":"main","entities":[]}"#).expect("load scene");
    scene
        .set_terrain(Some(arcana_project::terrain::TerrainRef {
            path: TERRAIN.into(),
            origin: [0.0; 3],
        }))
        .expect("set terrain");
    fs::write(
        project.join("scenes/main.scene.json"),
        serde_json::to_vec(&scene).expect("serialize scene"),
    )
    .expect("write scene");
    fs::create_dir_all(project.join("assets/terrain")).expect("create terrain directory");
    fs::write(project.join(TERRAIN), TERRAIN_BYTES).expect("write referenced terrain");
    fs::write(project.join(UNUSED), b"unreferenced").expect("write unreferenced terrain");

    let native_dir = temp_dir("terrain-native");
    let cosmos_dir = temp_dir("terrain-cosmos");
    let stub_dir = temp_dir("terrain-stub");
    let native = export_independent(&project, &native_dir).expect("export native");
    let cosmos = export_cosmos(&project, &cosmos_dir).expect("export metered Cosmos");
    export_cosmos_stub(&project, &stub_dir).expect("export legacy Cosmos stub");

    for dir in [&native_dir, &cosmos_dir, &stub_dir] {
        assert_eq!(
            fs::read(dir.join(TERRAIN)).expect("copied terrain"),
            TERRAIN_BYTES
        );
        assert!(!dir.join(UNUSED).exists());
    }
    for manifest in [native, cosmos] {
        let terrain = manifest
            .project_files
            .iter()
            .find(|file| file.path == TERRAIN)
            .expect("indexed terrain");
        assert_eq!(terrain.digest, Digest::of(TERRAIN_BYTES));
        assert_eq!(terrain.byte_count, TERRAIN_BYTES.len() as u64);
    }

    let native_report = arcana_package::verify(&native_dir);
    assert!(
        native_report.is_valid(),
        "issues: {:?}",
        native_report.issues
    );
    let metered = ReleaseManifest::load(&cosmos_dir).expect("load metered release");
    let strict_report = arcana_package::verify_cosmos_manifest(&cosmos_dir, &metered);
    assert!(
        strict_report.is_valid(),
        "issues: {:?}",
        strict_report.issues
    );
    let mut tampered = TERRAIN_BYTES.to_vec();
    tampered[0] ^= 1;
    fs::write(cosmos_dir.join(TERRAIN), tampered).expect("alter copied terrain");
    let strict_report = arcana_package::verify_cosmos_manifest(&cosmos_dir, &metered);
    assert!(
        strict_report
            .issues
            .iter()
            .any(|issue| issue.path.as_deref() == Some(TERRAIN) && issue.message.contains("digest")),
        "issues: {:?}",
        strict_report.issues
    );

    for dir in [&project, &native_dir, &cosmos_dir, &stub_dir] {
        cleanup(dir);
    }
}

#[test]
fn independent_export_creates_expected_files() {
    let project_dir = project_fixture();
    let out_dir = temp_dir("independent-out");

    let manifest = export_independent(&project_dir, &out_dir).expect("export");
    assert_eq!(manifest.name, "driving-demo");
    assert_eq!(
        manifest.engine,
        Version {
            major: 0,
            minor: 1,
            patch: 0
        }
    );
    assert_eq!(
        manifest.format_version,
        Version {
            major: 0,
            minor: 1,
            patch: 0
        }
    );
    assert_eq!(manifest.version, default_release_version());
    assert_eq!(manifest.entry_scene, "scenes/main.scene.json");
    assert_eq!(manifest.guest_profile, GuestProfile::Native);
    assert_eq!(manifest.assets.len(), 1);
    assert_eq!(manifest.assets[0].id, "vehicles/car");
    assert_eq!(manifest.assets[0].digest, Digest::of(CAR_BYTES));
    assert_eq!(manifest.assets[0].byte_count, CAR_BYTES.len() as u64);

    // Expected package files exist.
    assert!(out_dir.join("release.json").is_file(), "release.json");
    assert!(out_dir.join("release.toml").is_file(), "release.toml");
    assert!(out_dir.join("scenes/main.scene.json").is_file(), "scene");
    let object_path = out_dir.join(format!("objects/sha256/{}", Digest::of(CAR_BYTES).0));
    assert!(object_path.is_file(), "object bytes");
    assert_eq!(fs::read(&object_path).expect("read object"), CAR_BYTES);

    // release.json parses back to the returned manifest and verifies.
    let reloaded = ReleaseManifest::load(&out_dir).expect("load release.json");
    assert_eq!(reloaded, manifest);
    let report = arcana_package::verify(&out_dir);
    assert!(report.is_valid(), "issues: {:?}", report.issues);

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn cosmos_stub_creates_manifest_with_correct_digests() {
    let project_dir = project_fixture();
    let out_dir = temp_dir("cosmos-out");

    let result = export_cosmos_stub(&project_dir, &out_dir).expect("cosmos stub");

    // The placeholder manifest exists on disk and matches the returned one.
    assert!(result.manifest_path.is_file());
    let on_disk: CosmosManifest =
        serde_json::from_str(&fs::read_to_string(&result.manifest_path).expect("read cosmos.json"))
            .expect("parse cosmos.json");
    assert_eq!(on_disk, result.manifest);
    assert_eq!(on_disk.kind, COSMOS_MANIFEST_KIND);
    assert_eq!(on_disk.project, "driving-demo");
    assert!(on_disk.placeholder);
    assert_eq!(on_disk.guest_profile, GuestProfile::MeteredWasm);
    assert_eq!(on_disk.assets, vec!["vehicles/car".to_string()]);
    assert_eq!(on_disk.objects, vec![Digest::of(CAR_BYTES)]);

    // Asset record JSON was published with the right digest.
    let record_path = out_dir.join("assets/vehicles/car.asset.json");
    assert!(record_path.is_file(), "asset record");
    let record: AssetRecord =
        serde_json::from_str(&fs::read_to_string(&record_path).expect("read record"))
            .expect("parse record");
    assert_eq!(record, result.assets[0]);
    assert_eq!(record.digest, Digest::of(CAR_BYTES));

    // Object bytes were copied and the manifest digests match them.
    let object_path = out_dir.join(format!("objects/sha256/{}", record.digest.0));
    let bytes = fs::read(&object_path).expect("read object");
    assert_eq!(bytes, CAR_BYTES);
    assert_eq!(on_disk.objects, vec![Digest::of(&bytes)]);

    // The default cosmos.json name was used.
    assert_eq!(
        result.manifest_path.file_name().unwrap(),
        COSMOS_MANIFEST_FILE
    );

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn corrupt_objects_are_not_published() {
    let project_dir = project_fixture();
    let out_dir = temp_dir("corrupt-object");
    let object = project_dir
        .join("objects/sha256")
        .join(Digest::of(CAR_BYTES).0);
    fs::write(object, b"corrupt").unwrap();
    assert!(export_cosmos_stub(&project_dir, &out_dir).is_err());
    assert!(export_independent(&project_dir, &out_dir.join("independent")).is_err());
    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn exports_do_not_overlay_stale_content() {
    let project = project_fixture();
    let out = temp_dir("stale");
    fs::write(out.join("private"), "private").unwrap();
    assert!(export_cosmos_stub(&project, &out).is_err());
    assert!(export_independent(&project, &out).is_err());
    assert!(export_commercial_sample(&project, &out).is_err());
    assert_eq!(fs::read_to_string(out.join("private")).unwrap(), "private");
    cleanup(&project);
    cleanup(&out);
}

#[cfg(unix)]
#[test]
fn exports_reject_linked_inputs() {
    let project = project_fixture();
    let out = temp_dir("link");
    std::os::unix::fs::symlink(&project, project.join("assets/loop")).unwrap();
    assert!(export_cosmos_stub(&project, &out).is_err());
    assert!(export_independent(&project, &out).is_err());
    cleanup(&project);
    cleanup(&out);
}

#[test]
fn independent_export_rejects_missing_scene() {
    let project_dir = project_fixture();
    fs::remove_file(project_dir.join("scenes/main.scene.json")).expect("remove scene");
    let out_dir = temp_dir("missing-scene-out");

    let err = export_independent(&project_dir, &out_dir).expect_err("export should fail");
    assert!(
        matches!(err, arcana_export::ExportError::MissingEntryScene(_)),
        "unexpected error: {err:?}"
    );

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn independent_export_rejects_missing_project() {
    let base = temp_dir("no-project");
    let out_dir = base.join("out");
    let err = export_independent(&base, &out_dir).expect_err("export should fail");
    assert!(
        matches!(err, arcana_export::ExportError::MissingManifest(_)),
        "unexpected error: {err:?}"
    );
    cleanup(&base);
}

// ---------------------------------------------------------------------------
// Phase 4a: native-only content, notices/save schema, save upgrades and
// replay equivalence.
// ---------------------------------------------------------------------------

use arcana_export::{
    native_only_items, upgrade_save, ExportError, Progress, SaveFile, NATIVE_PLUGIN_SOURCE_DIR,
    SAVE_FILE, SAVE_SCHEMA_VERSION,
};

const PLUGIN_BYTES: &[u8] = b"\x7fELF fake native plugin bytes";

/// Fixture helper: add a native plugin asset (content type
/// `application/x-native-plugin`) to a project fixture.
fn add_native_plugin_asset(project_dir: &Path, id: &str) {
    let digest = Digest::of(PLUGIN_BYTES);
    fs::write(
        project_dir.join("objects/sha256").join(&digest.0),
        PLUGIN_BYTES,
    )
    .expect("write plugin bytes");
    let record = AssetRecord {
        id: id.into(),
        record_path: format!("assets/{id}.asset.json"),
        content_type: "application/x-native-plugin".into(),
        digest,
        byte_count: PLUGIN_BYTES.len() as u64,
        rights: "original".into(),
        source_scope: Default::default(),
        import: serde_json::Map::new(),
        dependencies: vec![],
    };
    let record_file = project_dir.join(format!("assets/{id}.asset.json"));
    fs::create_dir_all(record_file.parent().expect("record parent")).expect("record dir");
    fs::write(
        record_file,
        serde_json::to_string_pretty(&record).expect("record json"),
    )
    .expect("write plugin record");
}

/// Add an asset whose editable source is redistribution-only: the shipped
/// bytes stay in the repo (`RightsScope::SourceOnly`), so a commercial sample
/// export excludes it as a restricted asset.
fn add_restricted_asset(project_dir: &Path, id: &str) {
    let digest = Digest::of(CAR_BYTES);
    fs::write(
        project_dir.join("objects/sha256").join(&digest.0),
        CAR_BYTES,
    )
    .expect("write restricted bytes");
    let record = AssetRecord {
        id: id.into(),
        record_path: format!("assets/{id}.asset.json"),
        content_type: "model/gltf-binary".into(),
        digest,
        byte_count: CAR_BYTES.len() as u64,
        rights: "original".into(),
        source_scope: RightsScope::SourceOnly,
        import: serde_json::Map::new(),
        dependencies: vec![],
    };
    let record_file = project_dir.join(format!("assets/{id}.asset.json"));
    fs::create_dir_all(record_file.parent().expect("record parent")).expect("record dir");
    fs::write(
        record_file,
        serde_json::to_string_pretty(&record).expect("record json"),
    )
    .expect("write restricted record");
}

#[test]
fn cosmos_export_rejects_native_plugin_asset_with_actionable_diagnostic() {
    let project_dir = project_fixture();
    add_native_plugin_asset(&project_dir, "plugins/score-board");
    let out_dir = temp_dir("native-plugin-out");

    let err = export_cosmos_stub(&project_dir, &out_dir).expect_err("native plugin must block");
    let ExportError::NativeOnlyContent { items } = &err else {
        panic!("expected NativeOnlyContent, got {err:?}");
    };
    assert!(
        items.iter().any(|item| item == "plugins/score-board"),
        "diagnostic must name the offending asset: {items:?}"
    );
    // The message is actionable: it names the item and the way out.
    let message = err.to_string();
    assert!(
        message.contains("plugins/score-board"),
        "message: {message}"
    );
    assert!(
        message.contains("export independently"),
        "message: {message}"
    );
    // A failed export leaves no partial Cosmos layout behind (the dir is
    // pre-created by the test helper, so check it is empty).
    assert!(
        fs::read_dir(&out_dir)
            .expect("read out dir")
            .next()
            .is_none(),
        "no partial layout on rejection"
    );

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn native_only_import_flag_blocks_cosmos_export() {
    // A build-script-backed feature: an asset flagged "native_only": true
    // in its import metadata is native-only content.
    let project_dir = project_fixture();
    let bytes = b"build-script backed texture pack";
    let digest = Digest::of(bytes);
    fs::write(project_dir.join("objects/sha256").join(&digest.0), bytes)
        .expect("write flagged bytes");
    let mut import = serde_json::Map::new();
    import.insert("native_only".into(), serde_json::Value::Bool(true));
    let record = AssetRecord {
        id: "tools/baked-navmesh".into(),
        record_path: "assets/tools/baked-navmesh.asset.json".into(),
        content_type: "application/octet-stream".into(),
        digest,
        byte_count: bytes.len() as u64,
        rights: "original".into(),
        source_scope: Default::default(),
        dependencies: Vec::new(),
        import,
    };
    let record_file = project_dir.join("assets/tools/baked-navmesh.asset.json");
    fs::create_dir_all(record_file.parent().expect("record parent")).expect("record dir");
    fs::write(
        record_file,
        serde_json::to_string_pretty(&record).expect("record json"),
    )
    .expect("write flagged record");
    let out_dir = temp_dir("flagged-out");

    let err = export_cosmos_stub(&project_dir, &out_dir).expect_err("flag must block");
    let ExportError::NativeOnlyContent { items } = &err else {
        panic!("expected NativeOnlyContent, got {err:?}");
    };
    assert!(items.iter().any(|item| item == "tools/baked-navmesh"));

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn native_plugin_source_dir_blocks_cosmos_export() {
    // A non-empty plugins/native/ source directory marks the project
    // native-only even without a flagged asset record.
    let project_dir = project_fixture();
    fs::create_dir_all(project_dir.join(NATIVE_PLUGIN_SOURCE_DIR)).expect("plugin src dir");
    fs::write(
        project_dir
            .join(NATIVE_PLUGIN_SOURCE_DIR)
            .join("score_board.c"),
        "int score(void) { return 0; }",
    )
    .expect("write plugin source");
    let out_dir = temp_dir("plugin-src-out");

    let err = export_cosmos_stub(&project_dir, &out_dir).expect_err("plugin src must block");
    let ExportError::NativeOnlyContent { items } = &err else {
        panic!("expected NativeOnlyContent, got {err:?}");
    };
    assert!(
        items.iter().any(|item| item.starts_with("plugins/native")),
        "diagnostic must name the source dir: {items:?}"
    );
    // An empty plugins/native/ directory does not block.
    fs::remove_dir_all(project_dir.join(NATIVE_PLUGIN_SOURCE_DIR)).expect("remove src");
    fs::create_dir_all(project_dir.join(NATIVE_PLUGIN_SOURCE_DIR)).expect("recreate src");
    let ok = export_cosmos_stub(&project_dir, &out_dir).expect("empty dir must not block");
    assert_eq!(ok.manifest.guest_profile, GuestProfile::MeteredWasm);

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn native_only_content_blocks_cosmos_but_not_independent() {
    // Exit criterion: native-only content blocks Cosmos export without
    // blocking independent export of the SAME project.
    let project_dir = project_fixture();
    add_native_plugin_asset(&project_dir, "plugins/score-board");
    let cosmos_out = temp_dir("native-cosmos-out");
    let independent_out = temp_dir("native-independent-out");

    let err = export_cosmos_stub(&project_dir, &cosmos_out).expect_err("cosmos must block");
    assert!(
        matches!(err, ExportError::NativeOnlyContent { .. }),
        "unexpected error: {err:?}"
    );

    let release =
        export_independent(&project_dir, &independent_out).expect("independent must work");
    assert_eq!(release.guest_profile, GuestProfile::Native);
    assert_eq!(release.assets.len(), 2, "both assets ship independently");
    assert!(release.assets.iter().any(|a| a.id == "plugins/score-board"));
    assert!(independent_out.join("release.json").is_file());

    // native_only_items reports every offending item deterministically.
    let records = vec![
        AssetRecord {
            id: "vehicles/car".into(),
            record_path: "assets/vehicles/car.asset.json".into(),
            content_type: "model/gltf-binary".into(),
            digest: Digest::of(CAR_BYTES),
            byte_count: CAR_BYTES.len() as u64,
            rights: "CC0-1.0".into(),
            source_scope: Default::default(),
            import: serde_json::Map::new(),
            dependencies: vec![],
        },
        AssetRecord {
            id: "plugins/score-board".into(),
            record_path: "assets/plugins/score-board.asset.json".into(),
            content_type: "application/x-native-plugin".into(),
            digest: Digest::of(PLUGIN_BYTES),
            byte_count: PLUGIN_BYTES.len() as u64,
            rights: "original".into(),
            source_scope: Default::default(),
            import: serde_json::Map::new(),
            dependencies: vec![],
        },
    ];
    let items = native_only_items(&project_dir, &records);
    assert_eq!(items, vec!["plugins/score-board".to_string()]);

    cleanup(&project_dir);
    cleanup(&cosmos_out);
    cleanup(&independent_out);
}

#[test]
fn cosmos_manifest_carries_notices_and_save_schema_version() {
    let project_dir = project_fixture();
    let out_dir = temp_dir("notices-out");

    let result = export_cosmos_stub(&project_dir, &out_dir).expect("cosmos stub");

    // Engine + format versions and asset hashes stay on the manifest.
    assert_eq!(result.manifest.engine, default_release_version());
    assert_eq!(
        result.manifest.objects,
        vec![Digest::of(CAR_BYTES)],
        "asset hashes"
    );

    // Notices: project license plus one rights notice per asset.
    assert_eq!(
        result.manifest.notices,
        vec![
            "project license: MIT".to_string(),
            "asset vehicles/car: CC0-1.0".to_string(),
        ]
    );

    // Save schema version is stamped and round-trips through cosmos.json.
    assert_eq!(result.manifest.save_schema_version, SAVE_SCHEMA_VERSION);
    let on_disk: CosmosManifest =
        serde_json::from_str(&fs::read_to_string(&result.manifest_path).expect("read cosmos.json"))
            .expect("parse cosmos.json");
    assert_eq!(on_disk.notices, result.manifest.notices);
    assert_eq!(on_disk.save_schema_version, SAVE_SCHEMA_VERSION);

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn upgrade_save_writes_new_copy_and_leaves_original_untouched() {
    let base = temp_dir("save-upgrade");
    let saves_dir = base.join("saves");
    fs::create_dir_all(&saves_dir).expect("saves dir");

    // An old-schema save: version 0, no progress fields at all.
    let original_path = saves_dir.join(SAVE_FILE);
    let original_json = r#"{"save_schema_version": 0, "project": "driving-demo"}"#;
    fs::write(&original_path, original_json).expect("write old save");
    assert!(upgrade_save(&original_path, &original_path).is_err());

    let upgraded_path = saves_dir.join("save-v1.json");
    let upgraded = upgrade_save(&original_path, &upgraded_path).expect("upgrade save");
    assert!(upgrade_save(&original_path, &upgraded_path).is_err());
    let future = saves_dir.join("future.json");
    fs::write(
        &future,
        r#"{"project":"driving-demo","save_schema_version":999}"#,
    )
    .unwrap();
    assert!(upgrade_save(&future, &saves_dir.join("downgrade.json")).is_err());

    // The upgraded save is stamped with the current schema version and
    // keeps the project; missing progress fields take defaults.
    assert_eq!(upgraded.save_schema_version, SAVE_SCHEMA_VERSION);
    assert_eq!(upgraded.project, "driving-demo");
    assert_eq!(upgraded.progress, Progress::default());

    // The copy on disk parses back to the same value.
    let on_disk: SaveFile =
        serde_json::from_str(&fs::read_to_string(&upgraded_path).expect("read upgraded save"))
            .expect("parse upgraded save");
    assert_eq!(on_disk, upgraded);

    // The original file is untouched — upgrades happen on copies.
    assert_eq!(
        fs::read_to_string(&original_path).expect("read original"),
        original_json
    );

    // Upgrading an already-current save is a version no-op.
    let again = upgrade_save(&upgraded_path, &saves_dir.join("save-v2.json")).expect("re-upgrade");
    assert_eq!(again, upgraded);

    cleanup(&base);
}

#[test]
fn both_builds_package_identical_content_for_trace_replay() {
    // Full input-trace replay (same events, scores and finish ticks in both
    // builds) is exercised by arcana-runtime; export's contract is that
    // both builds of the same project carry byte-identical content, so a
    // replayed trace sees the same inputs in either build.
    let project_dir = project_fixture();
    let independent_out = temp_dir("replay-independent-out");
    let cosmos_out = temp_dir("replay-cosmos-out");
    fs::write(project_dir.join("race.json"), "{}").unwrap();

    let release = export_independent(&project_dir, &independent_out).expect("independent export");
    let cosmos = export_cosmos_stub(&project_dir, &cosmos_out).expect("cosmos export");
    for path in ["arcana.toml", "scenes/main.scene.json", "race.json"] {
        let original = fs::read(project_dir.join(path)).unwrap();
        for output in [&independent_out, &cosmos_out] {
            assert_eq!(fs::read(output.join(path)).unwrap(), original);
        }
    }

    // Same asset set and same digests in both manifests.
    let independent_assets: std::collections::BTreeMap<String, String> = release
        .assets
        .iter()
        .map(|a| (a.id.clone(), a.digest.0.clone()))
        .collect();
    let cosmos_objects: std::collections::BTreeMap<String, String> = cosmos
        .manifest
        .objects
        .iter()
        .enumerate()
        .map(|(i, d)| (cosmos.manifest.assets[i].clone(), d.0.clone()))
        .collect();
    assert!(!independent_assets.is_empty());
    assert_eq!(independent_assets, cosmos_objects);

    // Object bytes are byte-identical in both packages.
    for (id, hex) in &independent_assets {
        let a = fs::read(independent_out.join("objects/sha256").join(hex))
            .unwrap_or_else(|e| panic!("independent object {id}: {e}"));
        let b = fs::read(cosmos_out.join("objects/sha256").join(hex))
            .unwrap_or_else(|e| panic!("cosmos object {id}: {e}"));
        assert_eq!(a, b, "object {id} differs between builds");
    }

    // Both builds pin the same engine and format versions.
    assert_eq!(cosmos.manifest.engine, release.engine);
    assert_eq!(cosmos.manifest.format, release.format_version);

    cleanup(&project_dir);
    cleanup(&independent_out);
    cleanup(&cosmos_out);
}

#[test]
fn production_cosmos_export_loads_the_same_project_and_race() {
    use arcana_export::export_cosmos;
    use arcana_project::load_project;

    let project = project_fixture();
    fs::write(project.join("race.json"), r#"{"checkpoints":[]}"#).unwrap();
    let original = load_project(&project).unwrap();
    assert!(original.errors.is_empty(), "{:?}", original.errors);
    let output = temp_dir("portable-cosmos");
    let release = export_cosmos(&project, &output).unwrap();
    assert_eq!(
        release.guest_profile,
        arcana_package::GuestProfile::MeteredWasm
    );
    let verified = arcana_package::verify_manifest(&output, &release);
    assert!(verified.is_valid(), "{verified:?}");
    let installed = load_project(&output).unwrap();
    assert!(installed.errors.is_empty());
    assert_eq!(installed.scene, original.scene);
    assert_eq!(installed.race, original.race);

    fs::write(project.join("race.json"), r#"{"checkpoints":["missing"]}"#).unwrap();
    assert!(matches!(
        export_cosmos(&project, &output),
        Err(ExportError::InvalidManifest(_))
    ));
    cleanup(&project);
    cleanup(&output);
}

#[test]
fn independent_export_writes_third_party_notices() {
    // PLAN.md box 84: every export bundle carries third-party notices.
    let project_dir = project_fixture();
    let out_dir = temp_dir("notices-independent");

    export_independent(&project_dir, &out_dir).expect("export");

    let notices = out_dir.join("THIRD-PARTY-NOTICES");
    assert!(
        notices.is_file(),
        "independent export must write THIRD-PARTY-NOTICES"
    );
    let text = fs::read_to_string(&notices).expect("read notices");
    assert!(
        text.contains("MIT OR Apache-2.0"),
        "Bevy dual term recorded"
    );
    assert!(
        text.contains("Apache-2.0 selected"),
        "Bevy election recorded"
    );
    assert!(text.contains("MAGE"), "MAGE MIT notice preserved");

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn cosmos_stub_export_writes_third_party_notices() {
    // PLAN.md box 84: the Cosmos export path carries notices too.
    let project_dir = project_fixture();
    let out_dir = temp_dir("notices-cosmos");

    let export = export_cosmos_stub(&project_dir, &out_dir).expect("export");

    assert!(
        export.notices_path.is_file(),
        "cosmos export must write THIRD-PARTY-NOTICES"
    );
    let text = fs::read_to_string(&export.notices_path).expect("read notices");
    assert!(text.contains("MIT OR Apache-2.0"));
    assert!(text.contains("Apache-2.0 selected"));

    cleanup(&project_dir);
    cleanup(&out_dir);
}

#[test]
fn commercial_sample_includes_notices_and_excludes_private_and_restricted() {
    // PLAN.md box 90: the commercial-sample export includes required notices
    // and excludes private code and restricted assets.
    let project_dir = project_fixture();
    // A native-only asset is private code; a SourceOnly asset is restricted.
    add_native_plugin_asset(&project_dir, "plugins/score-board");
    add_restricted_asset(&project_dir, "sources/car-editable");
    let out_dir = temp_dir("commercial-sample");

    let export = export_commercial_sample(&project_dir, &out_dir).expect("commercial sample");

    // Required notices present.
    assert!(export.notices_path.is_file());
    let text = fs::read_to_string(&export.notices_path).expect("read notices");
    assert!(text.contains("MIT OR Apache-2.0"));
    assert!(text.contains("Apache-2.0 selected"));

    // The public asset ships; private code and the restricted source are excluded.
    assert!(
        export.shipped_assets.iter().any(|id| id == "vehicles/car"),
        "public asset must ship: {:?}",
        export.shipped_assets
    );
    assert!(
        export
            .excluded_private
            .iter()
            .any(|id| id == "plugins/score-board"),
        "native plugin must be excluded as private code: {:?}",
        export.excluded_private
    );
    assert!(
        export
            .excluded_restricted
            .iter()
            .any(|id| id == "sources/car-editable"),
        "SourceOnly asset must be excluded as restricted: {:?}",
        export.excluded_restricted
    );

    cleanup(&project_dir);
    cleanup(&out_dir);
}
