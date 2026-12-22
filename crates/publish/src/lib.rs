//! Opt-in publishing service (PLAN.md phase 5, box 746 + box 87).
//!
//! Box 746: "Add an opt-in publishing service with immutable versions,
//! compatibility checks, rollback, reporting and revocation. Re-validate
//! packages in the player. Competitive results use authoritative server
//! state rather than trusting client-reported scores."
//!
//! Box 87: "Record model weights, provider terms, fonts/music/art/marketplace
//! purchases. Block publishing when required permissions are missing."
//!
//! [`PublishingService`] is the pure, in-memory half of that: a version can
//! be published once and never mutated; packages are re-validated (via
//! [`arcana_package::verify`]) before a release is accepted; publishing is
//! blocked when a required rights record is missing; releases declare a
//! compatible player-version range; the active version can be rolled back;
//! usage counters are reported per release; and revocation blocks new
//! installs while existing installs keep working.
//!
//! The local server (`apps/server`) hosts this service over HTTP and adds
//! the authoritative scoring half of box 746.

use arcana_package::{PackageError, ReleaseManifest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The semver-ish version triple used for package and player versions.
///
/// Re-exported for convenience so consumers only need `arcana-publish`.
pub use arcana_project::Version;

// ---------------------------------------------------------------------------
// Rights (box 87)
// ---------------------------------------------------------------------------

/// The permission kinds a release must account for (box 87).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    /// Model weights shipped with the release.
    ModelWeights,
    /// The provider terms the release is distributed under.
    ProviderTerms,
    /// Font permissions.
    Font,
    /// Music/audio permissions.
    Music,
    /// Art/image permissions.
    Art,
    /// A marketplace purchase covering the remaining assets.
    MarketplacePurchase,
}

impl PermissionKind {
    /// The permission kind an asset with `content_type` falls under.
    pub fn for_content_type(content_type: &str) -> Self {
        let content_type = content_type.trim().to_ascii_lowercase();
        if content_type.starts_with("model/") {
            PermissionKind::ModelWeights
        } else if content_type.starts_with("font/") {
            PermissionKind::Font
        } else if content_type.starts_with("audio/") {
            PermissionKind::Music
        } else if content_type.starts_with("image/") {
            PermissionKind::Art
        } else {
            PermissionKind::MarketplacePurchase
        }
    }
}

impl std::fmt::Display for PermissionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            PermissionKind::ModelWeights => "model_weights",
            PermissionKind::ProviderTerms => "provider_terms",
            PermissionKind::Font => "font",
            PermissionKind::Music => "music",
            PermissionKind::Art => "art",
            PermissionKind::MarketplacePurchase => "marketplace_purchase",
        };
        f.write_str(name)
    }
}

/// One rights record recorded for a release.
///
/// `source` says where the permission comes from, e.g. `CC0-1.0`,
/// `original`, `provider:acme/terms-v2` or `marketplace:order-42`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRecord {
    pub kind: PermissionKind,
    pub source: String,
}

// ---------------------------------------------------------------------------
// Compatibility
// ---------------------------------------------------------------------------

/// An inclusive compatible player-version range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatRange {
    /// Oldest compatible player version (inclusive).
    pub min: Version,
    /// Newest compatible player version (inclusive).
    pub max: Version,
}

impl CompatRange {
    /// The widest possible range: every player version.
    pub fn any() -> Self {
        Self {
            min: Version {
                major: 0,
                minor: 0,
                patch: 0,
            },
            max: Version {
                major: u32::MAX,
                minor: u32::MAX,
                patch: u32::MAX,
            },
        }
    }

    /// Whether `player` lies inside the inclusive range.
    pub fn contains(&self, player: &Version) -> bool {
        let key = |version: &Version| (version.major, version.minor, version.patch);
        key(&self.min) <= key(player) && key(player) <= key(&self.max)
    }
}

/// The result of a compatibility check: a verdict plus a clear reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatReport {
    pub compatible: bool,
    /// Why the check failed; `None` when compatible.
    pub reason: Option<String>,
}

// ---------------------------------------------------------------------------
// Publishing
// ---------------------------------------------------------------------------

/// Input for [`PublishingService::publish`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishRequest {
    /// Directory of the built release package (contains `release.json`).
    pub package_dir: PathBuf,
    /// Rights records recorded for this release (box 87).
    pub permissions: Vec<PermissionRecord>,
    /// Compatible player-version range; defaults to every version.
    #[serde(default)]
    pub compatible_range: Option<CompatRange>,
}

/// Per-release usage counters (reporting).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    pub downloads: u64,
    pub installs: u64,
    pub launches: u64,
}

/// A published, immutable release.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseRecord {
    /// The package manifest (name, version, engine pin, assets, ...).
    pub manifest: ReleaseManifest,
    /// Rights records accepted at publish time (box 87).
    pub permissions: Vec<PermissionRecord>,
    /// Compatible player-version range declared at publish time.
    pub compatible_range: CompatRange,
    /// Usage/download/install/launch counters (reporting).
    pub counters: Counters,
    /// Whether the release has been revoked.
    pub revoked: bool,
    /// Why the release was revoked, when revoked.
    pub revoked_reason: Option<String>,
}

/// Errors produced by [`PublishingService`].
#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    /// A version number can only be published once.
    #[error("version {0} is already published; versions are immutable")]
    VersionExists(String),
    #[error("release {0} is not published")]
    NotFound(String),
    /// Required rights records are missing (box 87).
    #[error("missing required permissions: {0}")]
    MissingPermissions(String),
    /// The package failed re-validation before it could be accepted.
    #[error("package re-validation failed: {0}")]
    InvalidPackage(String),
    #[error("package error: {0}")]
    Package(#[from] PackageError),
    /// The release is revoked; new installs and rollback are blocked.
    #[error("release {version} is revoked: {reason}")]
    Revoked { version: String, reason: String },
}

// ---------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------

/// The opt-in publishing service.
///
/// Pure, in-memory logic: immutable versions, compatibility checks,
/// rollback, reporting and revocation. The local server (`apps/server`)
/// hosts it over HTTP; tests and tools can drive it directly.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct PublishingService {
    /// Published releases keyed by their (immutable) version string.
    ///
    /// [`Self::list`] therefore iterates in version-string order.
    releases: BTreeMap<String, ReleaseRecord>,
    /// The version new installs get; `None` until the first publish.
    active: Option<String>,
}

impl PublishingService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Publish a release.
    ///
    /// The package is re-validated first ([`ReleaseManifest::load`] plus
    /// [`arcana_package::verify_manifest`]) so a corrupt bundle is rejected, then the
    /// rights records are checked (box 87), then immutability is enforced:
    /// a version number can be published once and never mutated. The first
    /// published release becomes the active version; later publishes do not
    /// change it (use [`Self::rollback`] to move the active version).
    pub fn publish(&mut self, request: PublishRequest) -> Result<&ReleaseRecord, PublishError> {
        let manifest = ReleaseManifest::load(&request.package_dir)?;
        self.publish_checked(request, manifest, arcana_package::verify_manifest)
    }

    /// Admit a release to the Cosmos publishing path, which does not run native guests.
    pub fn publish_cosmos(
        &mut self,
        request: PublishRequest,
    ) -> Result<&ReleaseRecord, PublishError> {
        let manifest = ReleaseManifest::load(&request.package_dir)?;
        self.publish_checked(request, manifest, arcana_package::verify_cosmos_manifest)
    }

    fn publish_checked(
        &mut self,
        request: PublishRequest,
        manifest: ReleaseManifest,
        verify: fn(&std::path::Path, &ReleaseManifest) -> arcana_project::Report,
    ) -> Result<&ReleaseRecord, PublishError> {
        let report = verify(&request.package_dir, &manifest);
        if !report.is_valid() {
            let details = report
                .issues
                .iter()
                .map(|issue| match &issue.path {
                    Some(path) => format!("{path}: {}", issue.message),
                    None => issue.message.clone(),
                })
                .collect::<Vec<_>>()
                .join("; ");
            return Err(PublishError::InvalidPackage(details));
        }

        // Rights gating (box 87): block when required permissions are missing.
        let missing = missing_permissions(&manifest, &request.permissions);
        if !missing.is_empty() {
            return Err(PublishError::MissingPermissions(missing.join(", ")));
        }

        // Immutability: a version is published once and never mutated.
        let key = manifest.version.to_string();
        if self.releases.contains_key(&key) {
            return Err(PublishError::VersionExists(key));
        }

        let compatible_range = request.compatible_range.unwrap_or_else(CompatRange::any);
        if !compatible_range.contains(&compatible_range.min) {
            return Err(PublishError::InvalidPackage(
                "minimum compatible player version exceeds maximum".into(),
            ));
        }
        self.releases.insert(
            key.clone(),
            ReleaseRecord {
                manifest,
                permissions: request.permissions,
                compatible_range,
                counters: Counters::default(),
                revoked: false,
                revoked_reason: None,
            },
        );
        if self.active.is_none() {
            self.active = Some(key.clone());
        }
        Ok(self.releases.get(&key).expect("release was just inserted"))
    }

    /// The currently active version, if anything is published.
    pub fn active_version(&self) -> Option<&str> {
        self.active.as_deref()
    }

    /// The active release record, if anything is published.
    pub fn active(&self) -> Option<&ReleaseRecord> {
        self.releases.get(self.active.as_deref()?)
    }

    /// List published releases, ordered by version string.
    pub fn list(&self) -> impl Iterator<Item = &ReleaseRecord> {
        self.releases.values()
    }

    /// Look up a release by version string.
    pub fn get(&self, version: &str) -> Option<&ReleaseRecord> {
        self.releases.get(version)
    }

    /// Check a release's compatibility with an installed player version.
    ///
    /// Fails (with a clear reason) when the release is unknown or revoked,
    /// or when the player version lies outside the declared range.
    pub fn check_compatibility(&self, version: &str, player: &Version) -> CompatReport {
        match self.releases.get(version) {
            None => CompatReport {
                compatible: false,
                reason: Some(format!("release {version} is not published")),
            },
            Some(record) if record.revoked => CompatReport {
                compatible: false,
                reason: Some(revoked_reason(version, record)),
            },
            Some(record) if record.compatible_range.contains(player) => CompatReport {
                compatible: true,
                reason: None,
            },
            Some(record) => CompatReport {
                compatible: false,
                reason: Some(format!(
                    "player version {player} is outside the compatible range {}..={}",
                    record.compatible_range.min, record.compatible_range.max
                )),
            },
        }
    }

    /// Launch check for a NEW install: fails when the release is unknown or
    /// revoked. Existing installs keep working via [`Self::launch`].
    pub fn check_launch(&self, version: &str) -> Result<(), PublishError> {
        let record = self
            .releases
            .get(version)
            .ok_or_else(|| PublishError::NotFound(version.to_string()))?;
        if record.revoked {
            return Err(PublishError::Revoked {
                version: version.to_string(),
                reason: revoked_reason(version, record),
            });
        }
        Ok(())
    }

    /// Record a launch. Existing installs keep working even after
    /// revocation, so a revoked version still counts launches.
    pub fn launch(&mut self, version: &str) -> Result<(), PublishError> {
        let record = self
            .releases
            .get_mut(version)
            .ok_or_else(|| PublishError::NotFound(version.to_string()))?;
        record.counters.launches += 1;
        Ok(())
    }

    /// Record a download (new-install path): revoked releases fail.
    pub fn download(&mut self, version: &str) -> Result<(), PublishError> {
        let record = self
            .releases
            .get_mut(version)
            .ok_or_else(|| PublishError::NotFound(version.to_string()))?;
        if record.revoked {
            return Err(revoked_error(version, record));
        }
        record.counters.downloads += 1;
        Ok(())
    }

    /// Record a new install: revoked releases fail for NEW installs.
    pub fn install(&mut self, version: &str) -> Result<(), PublishError> {
        let record = self
            .releases
            .get_mut(version)
            .ok_or_else(|| PublishError::NotFound(version.to_string()))?;
        if record.revoked {
            return Err(revoked_error(version, record));
        }
        record.counters.installs += 1;
        Ok(())
    }

    /// Roll back the active version to a previously published version.
    ///
    /// Fails when the version is unknown or revoked (a revoked release must
    /// not become the version new installs get).
    pub fn rollback(&mut self, version: &str) -> Result<&ReleaseRecord, PublishError> {
        let record = self
            .releases
            .get(version)
            .ok_or_else(|| PublishError::NotFound(version.to_string()))?;
        if record.revoked {
            return Err(revoked_error(version, record));
        }
        self.active = Some(version.to_string());
        Ok(record)
    }

    /// Revoke a release. Existing installs keep working (launches still
    /// count); compatibility, launch, install and rollback checks fail for
    /// new installs from now on. The active version is not changed.
    pub fn revoke(
        &mut self,
        version: &str,
        reason: impl Into<String>,
    ) -> Result<&ReleaseRecord, PublishError> {
        let record = self
            .releases
            .get_mut(version)
            .ok_or_else(|| PublishError::NotFound(version.to_string()))?;
        record.revoked = true;
        record.revoked_reason = Some(reason.into());
        Ok(record)
    }

    /// Reporting: the release record with its counters and status.
    pub fn report(&self, version: &str) -> Result<&ReleaseRecord, PublishError> {
        self.releases
            .get(version)
            .ok_or_else(|| PublishError::NotFound(version.to_string()))
    }
}

fn revoked_reason(version: &str, record: &ReleaseRecord) -> String {
    match &record.revoked_reason {
        Some(reason) => format!("release {version} is revoked: {reason}"),
        None => format!("release {version} is revoked"),
    }
}

fn revoked_error(version: &str, record: &ReleaseRecord) -> PublishError {
    PublishError::Revoked {
        version: version.to_string(),
        reason: revoked_reason(version, record),
    }
}

/// Rights records required by `manifest` but missing from `records`
/// (box 87), as human-readable descriptions.
///
/// Provider terms are always required. Every shipped asset whose `rights`
/// are not `original` requires a record of the permission kind its content
/// type implies (`model/*` -> model weights, `font/*` -> font, `audio/*` ->
/// music, `image/*` -> art, anything else -> marketplace purchase).
fn missing_permissions(manifest: &ReleaseManifest, records: &[PermissionRecord]) -> Vec<String> {
    let mut required: BTreeMap<PermissionKind, Option<String>> = BTreeMap::new();
    required.insert(PermissionKind::ProviderTerms, None);
    for asset in &manifest.assets {
        if asset.rights == "original" {
            continue;
        }
        let kind = PermissionKind::for_content_type(&asset.content_type);
        required.entry(kind).or_insert(Some(asset.id.clone()));
    }
    let mut missing = Vec::new();
    for (kind, asset_id) in required {
        let present = records
            .iter()
            .any(|record| record.kind == kind && !record.source.trim().is_empty());
        if !present {
            match asset_id {
                Some(id) => missing.push(format!("{kind} (asset {id:?})")),
                None => missing.push(kind.to_string()),
            }
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcana_package::{GuestProfile, IncludedAsset};
    use arcana_storage::Digest;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn version(major: u32, minor: u32, patch: u32) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    fn unique_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "arcana-publish-test-{name}-{}-{count}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    /// Write a valid package: `release.json` plus the entry scene and any
    /// asset files (so [`arcana_package::verify`] passes).
    fn write_package(
        dir: &Path,
        manifest_version: Version,
        assets: &[(&str, &str, &str, &[u8])],
    ) -> ReleaseManifest {
        let mut records = Vec::new();
        for (id, path, content_type, bytes) in assets {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().expect("asset parent")).expect("asset dir");
            std::fs::write(&file, bytes).expect("asset file");
            records.push(IncludedAsset {
                id: (*id).to_string(),
                path: (*path).to_string(),
                content_type: (*content_type).to_string(),
                digest: Digest::of(bytes),
                byte_count: bytes.len() as u64,
                rights: "CC0-1.0".to_string(),
            });
        }
        let manifest = ReleaseManifest {
            name: "demo".to_string(),
            version: manifest_version,
            engine: version(0, 1, 0),
            format_version: version(0, 1, 0),
            entry_scene: "scenes/main.scene.json".to_string(),
            guest_profile: GuestProfile::Native,
            project_files: vec![],
            assets: records,
        };
        let scene = dir.join(&manifest.entry_scene);
        std::fs::create_dir_all(scene.parent().expect("scene parent")).expect("scene dir");
        std::fs::write(&scene, b"{}").expect("scene file");
        manifest.write_to(dir).expect("write manifest");
        manifest
    }

    fn provider_terms() -> PermissionRecord {
        PermissionRecord {
            kind: PermissionKind::ProviderTerms,
            source: "provider:acme/terms-v2".to_string(),
        }
    }

    fn request(dir: &Path, _manifest_version: Version) -> PublishRequest {
        PublishRequest {
            package_dir: dir.to_path_buf(),
            permissions: vec![provider_terms()],
            compatible_range: Some(CompatRange {
                min: version(1, 0, 0),
                max: version(2, 0, 0),
            }),
        }
    }

    #[test]
    fn cosmos_admission_rejects_native_packages_without_creating_a_release() {
        let dir = unique_dir("cosmos-native");
        let v = version(1, 0, 0);
        write_package(&dir, v.clone(), &[]);
        let mut service = PublishingService::new();
        assert!(matches!(
            service.publish_cosmos(request(&dir, v)),
            Err(PublishError::InvalidPackage(ref details)) if details.contains("metered WASM")
        ));
        assert_eq!(service.list().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_blank_evidence_and_inverted_compatibility_before_publishing() {
        let dir = unique_dir("invalid-request");
        write_package(&dir, version(1, 0, 0), &[]);
        let mut service = PublishingService::new();
        let mut blank = request(&dir, version(1, 0, 0));
        blank.permissions[0].source = "  ".into();
        assert!(matches!(
            service.publish(blank),
            Err(PublishError::MissingPermissions(_))
        ));
        let mut inverted = request(&dir, version(1, 0, 0));
        inverted.compatible_range = Some(CompatRange {
            min: version(2, 0, 0),
            max: version(1, 0, 0),
        });
        assert!(matches!(
            service.publish(inverted),
            Err(PublishError::InvalidPackage(_))
        ));
        assert!(service.active().is_none());
        assert_eq!(service.list().count(), 0);
    }

    #[test]
    fn permission_kind_ignores_mime_case_and_whitespace() {
        assert_eq!(
            PermissionKind::for_content_type(" Audio/ogg; codecs=opus"),
            PermissionKind::Music
        );
    }

    #[test]
    fn versions_are_immutable() {
        let mut service = PublishingService::new();
        let dir = unique_dir("immutable");
        write_package(&dir, version(1, 0, 0), &[]);

        let record = service
            .publish(request(&dir, version(1, 0, 0)))
            .expect("publish");
        assert_eq!(record.manifest.version, version(1, 0, 0));

        // Re-publishing the same version is an error, and the original
        // record is untouched.
        let error = service
            .publish(request(&dir, version(1, 0, 0)))
            .expect_err("duplicate version");
        assert!(matches!(error, PublishError::VersionExists(ref v) if v == "1.0.0"));
        assert_eq!(service.list().count(), 1);

        // A different version publishes fine.
        write_package(&dir, version(1, 1, 0), &[]);
        service
            .publish(request(&dir, version(1, 1, 0)))
            .expect("publish second version");
        assert_eq!(service.list().count(), 2);
    }

    #[test]
    fn first_publish_becomes_active_later_publishes_do_not() {
        let mut service = PublishingService::new();
        assert_eq!(service.active_version(), None);
        assert!(service.active().is_none());

        let dir = unique_dir("active");
        write_package(&dir, version(1, 0, 0), &[]);
        service
            .publish(request(&dir, version(1, 0, 0)))
            .expect("publish");
        assert_eq!(service.active_version(), Some("1.0.0"));

        write_package(&dir, version(1, 1, 0), &[]);
        service
            .publish(request(&dir, version(1, 1, 0)))
            .expect("publish");
        assert_eq!(service.active_version(), Some("1.0.0"));
    }

    #[test]
    fn compatibility_checks_pass_and_fail_with_reasons() {
        let mut service = PublishingService::new();
        let dir = unique_dir("compat");
        write_package(&dir, version(1, 0, 0), &[]);
        service
            .publish(request(&dir, version(1, 0, 0)))
            .expect("publish");

        // Inside the declared range: passes.
        let report = service.check_compatibility("1.0.0", &version(1, 5, 3));
        assert!(report.compatible);
        assert_eq!(report.reason, None);

        // Outside the range: fails with a clear reason.
        let report = service.check_compatibility("1.0.0", &version(2, 5, 0));
        assert!(!report.compatible);
        let reason = report.reason.expect("reason");
        assert!(reason.contains("outside the compatible range"), "{reason}");
        assert!(reason.contains("1.0.0..=2.0.0"), "{reason}");

        // Unknown release: fails.
        let report = service.check_compatibility("9.9.9", &version(1, 0, 0));
        assert!(!report.compatible);
        assert!(report.reason.expect("reason").contains("not published"));
    }

    #[test]
    fn compat_range_boundaries_are_inclusive() {
        let range = CompatRange {
            min: version(1, 0, 0),
            max: version(2, 0, 0),
        };
        assert!(range.contains(&version(1, 0, 0)));
        assert!(range.contains(&version(2, 0, 0)));
        assert!(range.contains(&version(1, 10, 0)));
        assert!(!range.contains(&version(0, 99, 99)));
        assert!(!range.contains(&version(2, 0, 1)));
        assert!(CompatRange::any().contains(&version(999, 999, 999)));
    }

    #[test]
    fn rollback_reverts_the_active_version() {
        let mut service = PublishingService::new();
        let dir = unique_dir("rollback");
        write_package(&dir, version(1, 0, 0), &[]);
        service
            .publish(request(&dir, version(1, 0, 0)))
            .expect("publish 1.0.0");
        write_package(&dir, version(1, 1, 0), &[]);
        service
            .publish(request(&dir, version(1, 1, 0)))
            .expect("publish 1.1.0");
        assert_eq!(service.active_version(), Some("1.0.0"));

        // Roll forward to the previously published version.
        service.rollback("1.1.0").expect("rollback");
        assert_eq!(service.active_version(), Some("1.1.0"));

        // And back again.
        service.rollback("1.0.0").expect("rollback");
        assert_eq!(service.active_version(), Some("1.0.0"));

        // Unknown version: error.
        let error = service.rollback("2.0.0").expect_err("unknown");
        assert!(matches!(error, PublishError::NotFound(ref v) if v == "2.0.0"));
    }

    #[test]
    fn revocation_blocks_new_installs_but_existing_keeps_working() {
        let mut service = PublishingService::new();
        let dir = unique_dir("revoke");
        write_package(&dir, version(1, 0, 0), &[]);
        service
            .publish(request(&dir, version(1, 0, 0)))
            .expect("publish");

        service.revoke("1.0.0", "bad asset rights").expect("revoke");
        let record = service.get("1.0.0").expect("record");
        assert!(record.revoked);
        assert_eq!(record.revoked_reason.as_deref(), Some("bad asset rights"));

        // Compatibility fails for new installs.
        let report = service.check_compatibility("1.0.0", &version(1, 0, 0));
        assert!(!report.compatible);
        assert!(report.reason.expect("reason").contains("revoked"));

        // New-install checks fail ...
        assert!(matches!(
            service.check_launch("1.0.0"),
            Err(PublishError::Revoked { .. })
        ));
        assert!(matches!(
            service.install("1.0.0"),
            Err(PublishError::Revoked { .. })
        ));
        assert!(matches!(
            service.download("1.0.0"),
            Err(PublishError::Revoked { .. })
        ));
        assert!(matches!(
            service.rollback("1.0.0"),
            Err(PublishError::Revoked { .. })
        ));

        // ... but existing installs keep working: launches still count.
        service.launch("1.0.0").expect("launch");
        service.launch("1.0.0").expect("launch");
        let record = service.report("1.0.0").expect("report");
        assert_eq!(record.counters.launches, 2);
        assert_eq!(record.counters.installs, 0);
    }

    #[test]
    fn reporting_counters_per_release() {
        let mut service = PublishingService::new();
        let dir = unique_dir("reporting");
        write_package(&dir, version(1, 0, 0), &[]);
        service
            .publish(request(&dir, version(1, 0, 0)))
            .expect("publish");

        service.download("1.0.0").expect("download");
        service.download("1.0.0").expect("download");
        service.install("1.0.0").expect("install");
        service.launch("1.0.0").expect("launch");

        let record = service.report("1.0.0").expect("report");
        assert_eq!(
            record.counters,
            Counters {
                downloads: 2,
                installs: 1,
                launches: 1,
            }
        );
        assert!(!record.revoked);
        assert_eq!(record.permissions, vec![provider_terms()]);
        assert_eq!(
            record.compatible_range,
            CompatRange {
                min: version(1, 0, 0),
                max: version(2, 0, 0),
            }
        );

        // Unknown release: error.
        assert!(matches!(
            service.report("2.0.0"),
            Err(PublishError::NotFound(_))
        ));

        // List exposes every published release.
        let versions: Vec<String> = service
            .list()
            .map(|record| record.manifest.version.to_string())
            .collect();
        assert_eq!(versions, vec!["1.0.0"]);
    }

    #[test]
    fn rights_gating_blocks_missing_permissions() {
        let mut service = PublishingService::new();
        let dir = unique_dir("rights");
        write_package(
            &dir,
            version(1, 0, 0),
            &[(
                "car-model",
                "assets/car.model",
                "model/gltf-binary",
                b"car-bytes",
            )],
        );

        // No records at all: provider terms are missing.
        let error = service
            .publish(PublishRequest {
                package_dir: dir.clone(),
                permissions: vec![],
                compatible_range: None,
            })
            .expect_err("missing provider terms");
        match error {
            PublishError::MissingPermissions(details) => {
                assert!(details.contains("provider_terms"), "{details}");
            }
            other => panic!("unexpected error: {other}"),
        }

        // Provider terms only: the model asset's weights are missing.
        let error = service
            .publish(PublishRequest {
                package_dir: dir.clone(),
                permissions: vec![provider_terms()],
                compatible_range: None,
            })
            .expect_err("missing model weights");
        match error {
            PublishError::MissingPermissions(details) => {
                assert!(details.contains("model_weights"), "{details}");
                assert!(details.contains("car-model"), "{details}");
            }
            other => panic!("unexpected error: {other}"),
        }

        // With both records the release is accepted.
        let record = service
            .publish(PublishRequest {
                package_dir: dir.clone(),
                permissions: vec![
                    provider_terms(),
                    PermissionRecord {
                        kind: PermissionKind::ModelWeights,
                        source: "CC0-1.0".to_string(),
                    },
                ],
                compatible_range: None,
            })
            .expect("publish with rights");
        assert_eq!(record.permissions.len(), 2);
        // No range declared: every player version is compatible.
        assert!(
            service
                .check_compatibility("1.0.0", &version(9, 9, 9))
                .compatible
        );
    }

    #[test]
    fn original_assets_need_no_permission_record() {
        let mut service = PublishingService::new();
        let dir = unique_dir("original");
        let mut manifest = write_package(
            &dir,
            version(1, 0, 0),
            &[("art", "assets/art.png", "image/png", b"png-bytes")],
        );
        // The project's own art needs no record beyond provider terms.
        for asset in &mut manifest.assets {
            asset.rights = "original".to_string();
        }
        manifest.write_to(&dir).expect("rewrite manifest");

        service
            .publish(PublishRequest {
                package_dir: dir.clone(),
                permissions: vec![provider_terms()],
                compatible_range: None,
            })
            .expect("original assets need no record");
    }

    #[test]
    fn revalidation_rejects_missing_or_corrupt_packages() {
        let mut service = PublishingService::new();

        // Missing package entirely.
        let missing = unique_dir("missing-package");
        let error = service
            .publish(PublishRequest {
                package_dir: missing,
                permissions: vec![provider_terms()],
                compatible_range: None,
            })
            .expect_err("missing package");
        assert!(matches!(
            error,
            PublishError::Package(PackageError::Io { .. })
        ));

        // Corrupt manifest JSON.
        let corrupt = unique_dir("corrupt");
        std::fs::write(corrupt.join("release.json"), b"{not json").expect("write corrupt");
        let error = service
            .publish(PublishRequest {
                package_dir: corrupt,
                permissions: vec![provider_terms()],
                compatible_range: None,
            })
            .expect_err("corrupt manifest");
        assert!(matches!(
            error,
            PublishError::Package(PackageError::Invalid { .. })
        ));

        // Valid manifest but the entry scene file is missing.
        let no_scene = unique_dir("no-scene");
        let manifest = ReleaseManifest {
            name: "demo".to_string(),
            version: version(1, 0, 0),
            engine: version(0, 1, 0),
            format_version: version(0, 1, 0),
            entry_scene: "scenes/main.scene.json".to_string(),
            guest_profile: GuestProfile::Native,
            project_files: vec![],
            assets: vec![],
        };
        manifest.write_to(&no_scene).expect("write manifest");
        let error = service
            .publish(PublishRequest {
                package_dir: no_scene,
                permissions: vec![provider_terms()],
                compatible_range: None,
            })
            .expect_err("missing entry scene");
        match error {
            PublishError::InvalidPackage(details) => {
                assert!(details.contains("entry_scene"), "{details}");
            }
            other => panic!("unexpected error: {other}"),
        }

        // Tampered asset bytes: digest mismatch is caught by re-validation.
        let tampered = unique_dir("tampered");
        write_package(
            &tampered,
            version(1, 0, 0),
            &[("art", "assets/art.png", "image/png", b"png-bytes")],
        );
        std::fs::write(tampered.join("assets/art.png"), b"different bytes").expect("tamper");
        let error = service
            .publish(PublishRequest {
                package_dir: tampered,
                permissions: vec![provider_terms()],
                compatible_range: None,
            })
            .expect_err("tampered asset");
        match error {
            PublishError::InvalidPackage(details) => {
                assert!(details.contains("digest mismatch"), "{details}");
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn serde_round_trip_for_requests_and_records() {
        let request = PublishRequest {
            package_dir: PathBuf::from("packages/demo"),
            permissions: vec![provider_terms()],
            compatible_range: Some(CompatRange {
                min: version(1, 0, 0),
                max: version(2, 0, 0),
            }),
        };
        let text = serde_json::to_string(&request).expect("serialize");
        let decoded: PublishRequest = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(decoded.package_dir, request.package_dir);
        assert_eq!(decoded.permissions, request.permissions);
        assert_eq!(decoded.compatible_range, request.compatible_range);

        // A request without a range deserializes with `None`.
        let minimal: PublishRequest =
            serde_json::from_str(r#"{ "package_dir": "p", "permissions": [] }"#)
                .expect("minimal request");
        assert_eq!(minimal.compatible_range, None);

        // Permission kinds use snake_case names on the wire.
        let kind_text = serde_json::to_string(&PermissionKind::ModelWeights).expect("serialize");
        assert_eq!(kind_text, "\"model_weights\"");
        let kind: PermissionKind = serde_json::from_str("\"provider_terms\"").expect("deserialize");
        assert_eq!(kind, PermissionKind::ProviderTerms);
    }
}
