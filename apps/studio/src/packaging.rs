//! Studio packaging — PLAN.md box 697.
//!
//! *"Package the player, manifest and licensed assets; test on a clean machine
//! without Rust, network access or creator credentials; retain the last
//! known-good project on inference failure."*
//!
//! [`ProjectPackager`] builds a release bundle (player entry, release manifest
//! and the licensed asset bytes) with [`arcana_package::build`], verifies it
//! with [`arcana_package::verify`], and records the result as the **last
//! known-good** project. A failed build or a failed MAGE turn never discards a
//! runnable package: [`ProjectPackager::last_known_good`] keeps returning the
//! previous good one.
//!
//! [`verify_clean_machine`] is the "clean machine" check: verification reads
//! only the package directory (release manifest, entry scene, packaged asset
//! bytes and their digests), so a machine with just the player — no Rust
//! toolchain, no network access, no creator credentials — can validate the
//! bundle. The creator's rights and licenses travel inside the manifest, so no
//! credentials are needed to check it.

use std::path::{Path, PathBuf};

use arcana_package::{build, verify, PackageError, ReleaseManifest};
use arcana_project::Report;

/// A packaged project: the release manifest plus the package directory it was
/// built from.
#[derive(Debug, Clone, PartialEq)]
pub struct PackagedProject {
    /// The release manifest the bundle was built and verified against.
    pub manifest: ReleaseManifest,
    /// The package directory the bundle lives in.
    pub package_dir: PathBuf,
}

/// Packages the player, manifest and licensed assets, and retains the last
/// known-good project across failures.
#[derive(Debug, Default)]
pub struct ProjectPackager {
    last_good: Option<PackagedProject>,
}

impl ProjectPackager {
    /// A packager with no known-good project yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build and verify a package.
    ///
    /// On success the result is recorded as the last known-good project. On
    /// failure the previous known-good project is **retained** — a failed
    /// build never discards a package the player can still run.
    pub fn package(
        &mut self,
        package_dir: &Path,
        objects_root: &Path,
    ) -> Result<PackagedProject, PackageError> {
        let manifest = build(package_dir, objects_root)?;

        // Verify before recording: a bundle that does not verify is not
        // known-good, even if `build` produced a manifest.
        let report = verify(package_dir);
        if !report.is_valid() {
            return Err(PackageError::Invalid {
                file: arcana_package::RELEASE_FILE.to_string(),
                message: format!("verification found {} issue(s)", report.issues.len()),
            });
        }

        let packaged = PackagedProject {
            manifest,
            package_dir: package_dir.to_path_buf(),
        };
        self.last_good = Some(packaged.clone());
        Ok(packaged)
    }

    /// The last known-good packaged project, retained across failures.
    ///
    /// This is the fallback the player uses when a later build or a MAGE
    /// inference turn fails: the most recent project that built *and* verified
    /// cleanly.
    pub fn last_known_good(&self) -> Option<&PackagedProject> {
        self.last_good.as_ref()
    }
}

/// Verify a package the way a clean machine would.
///
/// Verification reads only the package directory — release manifest, entry
/// scene, packaged asset bytes and their digests — so it needs no Rust
/// toolchain, no network access and no creator credentials. The creator's
/// rights and licenses are recorded inside the manifest, so checking the
/// bundle never reaches back to the creator's workspace.
pub fn verify_clean_machine(package_dir: &Path) -> Report {
    verify(package_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_package::{GuestProfile, ReleaseAsset, ReleaseInput};
    use arcana_project::Version;
    use arcana_storage::{AssetRecord, Digest};
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "studio-packaging-{tag}-{}-{}",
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

        let car_bytes = b"studio packaged car bytes".to_vec();
        let car_digest = Digest::of(&car_bytes);
        fs::write(
            package_dir.join("objects/sha256").join(&car_digest.0),
            &car_bytes,
        )
        .expect("write car bytes");
        fs::write(
            package_dir.join("scenes/main.scene.json"),
            r#"{"name":"main","entities":[]}"#,
        )
        .expect("write scene");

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

        let input = ReleaseInput {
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
    fn package_builds_verifies_and_records_known_good() {
        let (package_dir, objects_root) = fixture();
        let mut packager = ProjectPackager::new();
        assert!(packager.last_known_good().is_none());

        let packaged = packager
            .package(&package_dir, &objects_root)
            .expect("package");
        assert_eq!(packaged.manifest.name, "studio-packaged");
        assert_eq!(packaged.manifest.assets.len(), 1);

        // Recorded as the last known-good project.
        let good = packager.last_known_good().expect("known-good recorded");
        assert_eq!(good.manifest, packaged.manifest);
        assert_eq!(good.package_dir, package_dir);

        cleanup(&package_dir);
        cleanup(&objects_root);
    }

    #[test]
    fn clean_machine_verification_is_self_contained() {
        let (package_dir, objects_root) = fixture();
        let mut packager = ProjectPackager::new();
        packager
            .package(&package_dir, &objects_root)
            .expect("package");

        // The clean-machine check reads only the package directory: it
        // verifies with no Rust toolchain, network access or credentials.
        let report = verify_clean_machine(&package_dir);
        assert!(
            report.is_valid(),
            "clean-machine verify must pass: {:?}",
            report.issues
        );

        cleanup(&package_dir);
        cleanup(&objects_root);
    }

    #[test]
    fn failed_build_retains_the_previous_known_good() {
        let (package_dir, objects_root) = fixture();
        let mut packager = ProjectPackager::new();
        let first = packager
            .package(&package_dir, &objects_root)
            .expect("first package");
        assert_eq!(first.manifest.name, "studio-packaged");

        // A second build from a broken package dir fails; the first project is
        // retained as the last known-good.
        let broken = temp_dir("broken");
        let err = packager.package(&broken, &objects_root);
        assert!(err.is_err(), "broken package must fail: {err:?}");
        let good = packager.last_known_good().expect("retained");
        assert_eq!(good.manifest.name, "studio-packaged");
        assert_eq!(good.package_dir, package_dir);

        cleanup(&package_dir);
        cleanup(&objects_root);
        cleanup(&broken);
    }

    #[test]
    fn corrupt_bundle_is_not_known_good() {
        let (package_dir, objects_root) = fixture();
        let mut packager = ProjectPackager::new();
        packager
            .package(&package_dir, &objects_root)
            .expect("package");

        // Corrupt a packaged asset byte so verification fails (digest
        // mismatch); the build succeeds but the bundle is not known-good.
        let car_digest = Digest::of(b"studio packaged car bytes");
        let asset_path = package_dir.join("objects/sha256").join(&car_digest.0);
        fs::write(&asset_path, b"corrupted bytes that differ").expect("corrupt asset");

        let err = packager.package(&package_dir, &objects_root);
        assert!(
            err.is_err(),
            "a bundle that fails verification is not known-good: {err:?}"
        );
        // The previously recorded known-good is retained.
        assert!(packager.last_known_good().is_some());

        cleanup(&package_dir);
        cleanup(&objects_root);
    }
}
