//! Round-trip tests: `build` a package from `release.toml` + asset records,
//! then `verify` it; corrupt files must be detected.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use arcana_package::{build, verify, GuestProfile, ReleaseAsset, ReleaseInput, ReleaseManifest};
use arcana_project::Version;
use arcana_storage::{AssetRecord, Digest};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "arcana-package-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

fn cleanup(path: &Path) {
    let _ = fs::remove_dir_all(path);
}

/// Fixture: a package dir with `release.toml`, an entry scene and the
/// packaged car bytes, plus an objects root holding the matching asset
/// record. Returns `(package_dir, objects_root)`.
fn fixture() -> (PathBuf, PathBuf) {
    let base = temp_dir("fixture");
    let package_dir = base.join("package");
    let objects_root = base.join("objects-root");
    fs::create_dir_all(package_dir.join("objects/sha256")).expect("package dirs");
    fs::create_dir_all(package_dir.join("scenes")).expect("scenes dir");
    fs::create_dir_all(objects_root.join("vehicles")).expect("objects root");

    // Packaged bytes for the car asset.
    let car_bytes = b"glTF-binary car bytes".to_vec();
    let car_digest = Digest::of(&car_bytes);
    fs::write(
        package_dir.join("objects/sha256").join(&car_digest.0),
        &car_bytes,
    )
    .expect("write car bytes");

    // Entry scene.
    fs::write(
        package_dir.join("scenes/main.scene.json"),
        r#"{"name":"main","entities":[]}"#,
    )
    .expect("write scene");

    // Asset record in the objects root.
    let record = AssetRecord {
        id: "vehicles/car".into(),
        record_path: "assets/vehicles/car.asset.json".into(),
        content_type: "model/gltf-binary".into(),
        digest: car_digest.clone(),
        byte_count: car_bytes.len() as u64,
        rights: "CC0-1.0".into(),
        source_scope: Default::default(),
        import: serde_json::Map::new(),
        dependencies: vec![],
    };
    fs::write(
        objects_root.join("vehicles/car.asset.json"),
        serde_json::to_string_pretty(&record).expect("serialize record"),
    )
    .expect("write record");

    // Build input.
    let input = ReleaseInput {
        name: "driving-demo".into(),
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
        assets: vec![ReleaseAsset {
            id: "vehicles/car".into(),
            path: format!("objects/sha256/{}", car_digest.0),
        }],
    };
    fs::write(
        package_dir.join("release.toml"),
        toml::to_string_pretty(&input).expect("serialize input"),
    )
    .expect("write release.toml");

    (package_dir, objects_root)
}

#[test]
fn build_then_verify_round_trip() {
    let (package_dir, objects_root) = fixture();

    let manifest = build(&package_dir, &objects_root).expect("build");
    assert_eq!(manifest.name, "driving-demo");
    assert_eq!(manifest.guest_profile, GuestProfile::Native);
    assert_eq!(manifest.assets.len(), 1);
    let asset = &manifest.assets[0];
    assert_eq!(asset.id, "vehicles/car");
    assert_eq!(asset.digest, Digest::of(b"glTF-binary car bytes"));
    assert_eq!(asset.byte_count, b"glTF-binary car bytes".len() as u64);
    assert_eq!(asset.content_type, "model/gltf-binary");
    assert_eq!(asset.rights, "CC0-1.0");

    // release.json was written and parses back to the same manifest.
    let json = fs::read_to_string(package_dir.join("release.json")).expect("release.json");
    let reloaded = ReleaseManifest::from_json(&json).expect("parse release.json");
    assert_eq!(reloaded, manifest);
    let loaded = ReleaseManifest::load(&package_dir).expect("load");
    assert_eq!(loaded, manifest);

    // Verify reports no issues.
    let report = verify(&package_dir);
    assert!(report.is_valid(), "issues: {:?}", report.issues);

    cleanup(&package_dir);
    cleanup(&objects_root);
}

#[test]
fn verification_rechecks_untrusted_manifest_fields() {
    let (dir, objects) = fixture();
    let mut manifest = build(&dir, &objects).expect("build");
    fs::write(dir.join("../outside"), "outside").expect("outside file");
    for path in [
        "../outside",
        "scenes/./main.scene.json",
        "scenes//main.scene.json",
        "release.json",
    ] {
        manifest.entry_scene = path.into();
        manifest.write_to(&dir).unwrap();
        assert!(!verify(&dir).is_valid(), "accepted {path}");
    }
    manifest.entry_scene = "scenes/main.scene.json".into();
    manifest.assets.push(manifest.assets[0].clone());
    manifest.write_to(&dir).unwrap();
    assert_eq!(verify(&dir).issues.len(), 2);
    manifest.assets.pop();
    manifest.name.clear();
    manifest.assets[0].rights = "  ".into();
    manifest.write_to(&dir).unwrap();
    assert_eq!(verify(&dir).issues.len(), 2);
    cleanup(dir.parent().unwrap());
}

#[cfg(unix)]
#[test]
fn rejects_symlinked_directories_and_manifest_output() {
    use std::os::unix::fs::symlink;

    let (dir, objects) = fixture();
    build(&dir, &objects).unwrap();
    let outside = objects.join("external");
    fs::rename(dir.join("scenes"), &outside).unwrap();
    symlink(&outside, dir.join("scenes")).unwrap();
    assert!(!verify(&dir).is_valid());
    assert!(build(&dir, &objects).is_err());

    fs::remove_file(dir.join("scenes")).unwrap();
    fs::rename(&outside, dir.join("scenes")).unwrap();
    let release = dir.join("release.json");
    fs::rename(&release, &outside).unwrap();
    symlink(&outside, &release).unwrap();
    assert!(!verify(&dir).is_valid());
    assert!(build(&dir, &objects).is_err());
    cleanup(dir.parent().unwrap());
}

#[test]
fn corrupted_file_detected() {
    let (package_dir, objects_root) = fixture();
    let manifest = build(&package_dir, &objects_root).expect("build");
    let asset_path = package_dir.join(&manifest.assets[0].path);

    // Append bytes: digest and byte count no longer match the manifest.
    let mut bytes = fs::read(&asset_path).expect("read asset");
    bytes.extend_from_slice(b"corruption");
    fs::write(&asset_path, bytes).expect("corrupt asset");

    let report = verify(&package_dir);
    assert!(!report.is_valid());
    let messages: Vec<&str> = report.issues.iter().map(|i| i.message.as_str()).collect();
    assert!(
        messages.iter().any(|m| m.contains("digest mismatch")),
        "digest mismatch missing in {messages:?}"
    );
    assert!(
        messages.iter().any(|m| m.contains("byte count mismatch")),
        "byte count mismatch missing in {messages:?}"
    );

    // Deleting a file is reported as missing.
    fs::remove_file(&asset_path).expect("remove asset");
    let report = verify(&package_dir);
    assert!(!report.is_valid());
    assert!(
        report
            .issues
            .iter()
            .any(|i| i.message.contains("missing file")),
        "missing file not reported: {:?}",
        report.issues
    );

    cleanup(&package_dir);
    cleanup(&objects_root);
}

#[test]
fn build_rejects_digest_mismatch() {
    let (package_dir, objects_root) = fixture();
    let entry_path = package_dir
        .join("objects/sha256")
        .join(Digest::of(b"glTF-binary car bytes").0);
    fs::write(&entry_path, b"wrong bytes entirely").expect("overwrite");

    let err = build(&package_dir, &objects_root).expect_err("build should fail");
    assert!(
        matches!(err, arcana_package::PackageError::DigestMismatch { .. }),
        "unexpected error: {err:?}"
    );

    cleanup(&package_dir);
    cleanup(&objects_root);
}

#[test]
fn build_rejects_unknown_record() {
    let (package_dir, objects_root) = fixture();
    let mut input: ReleaseInput =
        toml::from_str(&fs::read_to_string(package_dir.join("release.toml")).expect("read input"))
            .expect("parse input");
    input.assets[0].id = "vehicles/unknown".into();
    fs::write(
        package_dir.join("release.toml"),
        toml::to_string_pretty(&input).expect("serialize"),
    )
    .expect("write input");

    let err = build(&package_dir, &objects_root).expect_err("build should fail");
    assert!(
        matches!(err, arcana_package::PackageError::RecordNotFound { .. }),
        "unexpected error: {err:?}"
    );

    cleanup(&package_dir);
    cleanup(&objects_root);
}

#[test]
fn verify_reports_broken_manifest() {
    let base = temp_dir("broken");
    let package_dir = base.join("package");
    fs::create_dir_all(&package_dir).expect("package dir");
    fs::write(package_dir.join("release.json"), "{ not json").expect("broken manifest");

    let report = verify(&package_dir);
    assert!(!report.is_valid());
    assert_eq!(report.issues.len(), 1);
    assert_eq!(report.issues[0].path.as_deref(), Some("release.json"));

    cleanup(&base);
}
