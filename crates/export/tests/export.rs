//! Export pipeline tests: independent export creates the expected release
//! package files; the Cosmos stub creates the manifest with correct digests.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use arcana_export::{
    default_release_version, export_cosmos_stub, export_independent, CosmosManifest,
    COSMOS_MANIFEST_FILE, COSMOS_MANIFEST_KIND, PROJECT_MANIFEST_FILE,
};
use arcana_package::{GuestProfile, ReleaseManifest};
use arcana_project::{Manifest, ProjectId, Version};
use arcana_storage::{AssetRecord, Digest};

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
        import: serde_json::Map::new(),
    };
    fs::write(
        project_dir.join("assets/vehicles/car.asset.json"),
        serde_json::to_string_pretty(&record).expect("record json"),
    )
    .expect("write record");

    project_dir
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
