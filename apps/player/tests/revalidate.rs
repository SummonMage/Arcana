//! Tests for the player's package revalidation (PLAN.md box 746: "Revalidate
//! packages in the player.").

use std::path::{Path, PathBuf};

use arcana_package::{GuestProfile, IncludedAsset, PackageError, ReleaseManifest};
use arcana_player::revalidate_package;
use arcana_project::Version;
use arcana_storage::Digest;

/// A temporary fixture directory, removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    /// Create a clean fixture project: a valid `arcana.toml` and a valid entry
    /// scene, no assets.
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "arcana-player-revalidate-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scenes")).unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        write(
            &dir.join("arcana.toml"),
            r#"project = "revalidate-fixture"
entry_scene = "scenes/main.scene.json"

[format]
major = 0
minor = 0
patch = 0

[engine]
major = 0
minor = 0
patch = 0
"#,
        );
        write(
            &dir.join("scenes/main.scene.json"),
            r#"{
  "name": "fixture",
  "entities": [
    {
      "id": "root",
      "prefab": null,
      "components": [
        { "kind": "Transform", "data": { "translation": [0.0, 0.0, 0.0] } }
      ]
    }
  ]
}
"#,
        );
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

fn record_json(id: &str, digest: &str, byte_count: u64) -> String {
    format!(
        r#"{{
  "id": "{id}",
  "record_path": "assets/car.asset.json",
  "content_type": "model/gltf-binary",
  "digest": "{digest}",
  "byte_count": {byte_count},
  "rights": "original"
}}"#
    )
}

#[test]
fn clean_project_revalidates_cleanly() {
    let dir = TempDir::new("clean");
    let report = revalidate_package(dir.path()).expect("clean project should revalidate");
    assert!(report.is_valid(), "unexpected issues: {:?}", report.issues);
}

#[test]
fn cosmos_export_is_admitted_and_playable_until_project_files_change() {
    let project = TempDir::new("cosmos-source");
    let scratch = TempDir::new("cosmos-output");
    let output = scratch.path().join("release");
    let scene = "scenes/main.scene.json";
    let release = arcana_export::export_cosmos(project.path(), &output).unwrap();
    assert_eq!(release.guest_profile, GuestProfile::MeteredWasm);
    let request = || arcana_publish::PublishRequest {
        package_dir: output.clone(),
        permissions: vec![arcana_publish::PermissionRecord {
            kind: arcana_publish::PermissionKind::ProviderTerms,
            source: "test-provider/terms".into(),
        }],
        compatible_range: None,
    };
    arcana_publish::PublishingService::new()
        .publish_cosmos(request())
        .unwrap();
    assert!(revalidate_package(&output).unwrap().is_valid());

    let player = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_arcana-player"))
            .arg(&output)
            .args(["--ticks", "1"])
            .output()
            .unwrap()
    };
    let run = player();
    assert!(run.status.success(), "{run:?}");

    for path in ["arcana.toml", scene] {
        let path = output.join(path);
        let original = std::fs::read(&path).unwrap();
        let mut changed = original.clone();
        changed.push(b'\n');
        std::fs::write(&path, changed).unwrap();
        assert!(!revalidate_package(&output).unwrap().is_valid());
        assert!(arcana_publish::PublishingService::new()
            .publish_cosmos(request())
            .is_err());
        assert!(!player().status.success());
        std::fs::write(path, original).unwrap();
    }

    // The player shouldn't consume a file added after export, either.
    std::fs::write(output.join("race.json"), r#"{"checkpoints":[]}"#).unwrap();
    assert!(!revalidate_package(&output).unwrap().is_valid());
    assert!(arcana_publish::PublishingService::new()
        .publish_cosmos(request())
        .is_err());
    assert!(!player().status.success());
}

#[test]
fn driving_example_revalidates_cleanly() {
    let project_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/driving/project");
    let report = revalidate_package(&project_dir).expect("driving example should revalidate");
    assert!(report.is_valid(), "unexpected issues: {:?}", report.issues);
}

#[test]
fn missing_manifest_fails_revalidation() {
    let dir = TempDir::new("no-manifest");
    std::fs::remove_file(dir.path().join("arcana.toml")).unwrap();
    let err = revalidate_package(dir.path()).expect_err("missing manifest should fail");
    assert!(
        matches!(err, PackageError::Invalid { .. }),
        "unexpected error: {err}"
    );
    assert!(err.to_string().contains("arcana.toml"), "{err}");
}

#[test]
fn missing_object_bytes_are_reported() {
    let dir = TempDir::new("missing-object");
    let digest = Digest::of(b"data");
    write(
        &dir.path().join("assets/car.asset.json"),
        &record_json("vehicles/car", &digest.0, 4),
    );
    let report = revalidate_package(dir.path()).expect("revalidation should not hard-fail");
    assert!(!report.is_valid());
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains(&format!("objects/sha256/{digest}"))),
        "unexpected issues: {:?}",
        report.issues
    );
}

#[test]
fn invalid_object_paths_are_reported_before_reading() {
    let dir = TempDir::new("invalid-object");
    write(
        &dir.path().join("assets/car.asset.json"),
        &record_json("vehicles/car", "../../arcana.toml", 4),
    );
    let report = revalidate_package(dir.path()).unwrap();
    assert!(report
        .issues
        .iter()
        .any(|issue| issue.message.contains("invalid SHA-256")));
}

#[test]
fn both_player_modes_reject_invalid_packages_before_startup() {
    let dir = TempDir::new("invalid-package");
    write(&dir.path().join("release.json"), "{ broken }");
    for args in [&[][..], &["--window"][..]] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_arcana-player"))
            .arg(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("package revalidation"));
    }
}

#[test]
fn corrupt_object_bytes_are_reported() {
    let dir = TempDir::new("corrupt-bytes");
    let bytes = b"real asset bytes";
    let digest = Digest::of(bytes);
    write(
        &dir.path().join("assets/car.asset.json"),
        &record_json("vehicles/car", &digest.0, bytes.len() as u64),
    );
    std::fs::create_dir_all(dir.path().join("objects/sha256")).unwrap();
    write(
        &dir.path().join("objects/sha256").join(digest.0.as_str()),
        "corrupted bytes",
    );
    let report = revalidate_package(dir.path()).expect("revalidation should not hard-fail");
    assert!(!report.is_valid());
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("digest mismatch")),
        "unexpected issues: {:?}",
        report.issues
    );
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("byte count mismatch")),
        "unexpected issues: {:?}",
        report.issues
    );
}

#[test]
fn unparsable_asset_record_is_reported() {
    let dir = TempDir::new("bad-record");
    write(&dir.path().join("assets/broken.asset.json"), "{ not json");
    let report = revalidate_package(dir.path()).expect("revalidation should not hard-fail");
    assert!(!report.is_valid());
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("invalid asset record")),
        "unexpected issues: {:?}",
        report.issues
    );
}

#[test]
fn built_package_is_revalidated() {
    let dir = TempDir::new("built-package");
    let scene = dir.path().join("scenes/main.scene.json");
    let scene_bytes = std::fs::read(&scene).unwrap();
    let manifest = ReleaseManifest {
        name: "fixture".into(),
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
        guest_profile: GuestProfile::Native,
        project_files: vec![],
        assets: vec![IncludedAsset {
            id: "entry-scene".into(),
            path: "scenes/main.scene.json".into(),
            content_type: "application/json".into(),
            digest: Digest::of(&scene_bytes),
            byte_count: scene_bytes.len() as u64,
            rights: "original".into(),
        }],
    };
    manifest.write_to(dir.path()).unwrap();
    let report = revalidate_package(dir.path()).expect("built package should revalidate");
    assert!(report.is_valid(), "unexpected issues: {:?}", report.issues);

    let project = dir.path().join("arcana.toml");
    let original = std::fs::read_to_string(&project).unwrap();
    std::fs::copy(&scene, dir.path().join("scenes/other.scene.json")).unwrap();
    write(&project, &original.replace("main.scene", "other.scene"));
    assert!(!revalidate_package(dir.path()).unwrap().is_valid());
    write(
        &project,
        &original.replace("scenes/main.scene", "../main.scene"),
    );
    assert!(revalidate_package(dir.path()).is_err());
    write(&project, &original);

    // Corrupt the packaged bytes: revalidation must flag the digest mismatch.
    write(&scene, "{ corrupted }");
    let report = revalidate_package(dir.path()).expect("revalidation should not hard-fail");
    assert!(!report.is_valid());
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("digest mismatch")),
        "unexpected issues: {:?}",
        report.issues
    );
}
