//! Phase 6 slice — *Community*.
//!
//! Discovery listings by compatibility and tags, plus moderation: revoking
//! a release removes it from discovery and blocks *new* installs, while
//! existing installs keep working (the installed copy is a stable id the
//! player keeps).
//!
//! Acceptance criterion (PLAN.md, phase 6): *revoked releases stop appearing
//! in discovery and new installs*.

use std::collections::BTreeMap;

use arcana_package::ReleaseManifest;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::publish_play::{check_compatibility, PlayerProfile};

/// A release as it appears in the community index: the manifest discovery
/// shows, plus tags and moderation state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommunityRelease {
    /// Unique listing id.
    pub id: String,
    /// The release manifest (engine pin, format version, guest profile, ...).
    pub release: ReleaseManifest,
    /// Discovery tags, e.g. `["racing", "single-player"]`.
    pub tags: Vec<String>,
}

/// Why a release was revoked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revocation {
    /// Moderation reason shown to players.
    pub reason: String,
}

/// A player's install of a community release. The install id is stable: it
/// keeps working even if the release is later revoked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Install {
    /// Install id, unique per install action.
    pub id: u64,
    /// The release this install points at.
    pub release_id: String,
}

/// Errors from the community index.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum IndexError {
    /// A listing with this id already exists.
    #[error("release {0:?} is already listed")]
    DuplicateListing(String),
    /// No release with this id is listed.
    #[error("unknown release {0:?}")]
    UnknownListing(String),
    /// The release is revoked and no longer accepts new installs.
    #[error("release {0:?} is revoked: {1}")]
    Revoked(String, String),
    /// The release was already revoked.
    #[error("release {0:?} is already revoked")]
    AlreadyRevoked(String),
    /// No install with this id.
    #[error("unknown install {0}")]
    UnknownInstall(u64),
}

/// The community index: discovery listings by compatibility and tags,
/// moderation (revocation) and installs.
///
/// Revoking a release removes it from discovery and refuses new installs;
/// existing installs keep working — [`CommunityIndex::launch`] still
/// resolves the installed release's manifest.
#[derive(Debug, Default)]
pub struct CommunityIndex {
    /// Listed releases, keyed by id (iteration order is deterministic).
    listings: BTreeMap<String, CommunityRelease>,
    /// Revocations, keyed by listing id.
    revocations: BTreeMap<String, Revocation>,
    /// Installs, keyed by install id.
    installs: BTreeMap<u64, Install>,
    /// Counter for the next install id.
    next_install: u64,
}

impl CommunityIndex {
    /// Create an empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// List `release` for discovery. Fails on duplicate ids.
    pub fn list(&mut self, release: CommunityRelease) -> Result<(), IndexError> {
        if self.listings.contains_key(&release.id) {
            return Err(IndexError::DuplicateListing(release.id));
        }
        self.listings.insert(release.id.clone(), release);
        Ok(())
    }

    /// The listed release with `id`, if any.
    pub fn release(&self, id: &str) -> Option<&CommunityRelease> {
        self.listings.get(id)
    }

    /// Every listed release, ordered by id. Backs the "catalog" listing.
    pub fn listings(&self) -> Vec<&CommunityRelease> {
        self.listings.values().collect()
    }

    /// Discovery: listed, non-revoked releases compatible with `player` and
    /// carrying at least one of `tags` (an empty tag filter matches all).
    /// Ordered by listing id.
    pub fn discover(&self, player: &PlayerProfile, tags: &[&str]) -> Vec<String> {
        self.listings
            .iter()
            .filter(|(id, _)| !self.revocations.contains_key(*id))
            .filter(|(_, entry)| {
                tags.is_empty() || tags.iter().any(|tag| entry.tags.iter().any(|e| e == tag))
            })
            .filter(|(_, entry)| check_compatibility(&entry.release, player).is_ok())
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Revoke `id` (moderation): it leaves discovery and refuses new
    /// installs. Fails on unknown or already-revoked ids.
    pub fn revoke(&mut self, id: &str, reason: &str) -> Result<Revocation, IndexError> {
        if !self.listings.contains_key(id) {
            return Err(IndexError::UnknownListing(id.to_string()));
        }
        if self.revocations.contains_key(id) {
            return Err(IndexError::AlreadyRevoked(id.to_string()));
        }
        let revocation = Revocation {
            reason: reason.to_string(),
        };
        self.revocations.insert(id.to_string(), revocation.clone());
        Ok(revocation)
    }

    /// The revocation record for `id`, if revoked.
    pub fn revocation(&self, id: &str) -> Option<&Revocation> {
        self.revocations.get(id)
    }

    /// Install `id`. Fails when unknown or revoked. An install is a stable
    /// id the player keeps even if the release is later revoked.
    pub fn install(&mut self, id: &str) -> Result<Install, IndexError> {
        if !self.listings.contains_key(id) {
            return Err(IndexError::UnknownListing(id.to_string()));
        }
        if let Some(revocation) = self.revocations.get(id) {
            return Err(IndexError::Revoked(
                id.to_string(),
                revocation.reason.clone(),
            ));
        }
        self.next_install += 1;
        let install = Install {
            id: self.next_install,
            release_id: id.to_string(),
        };
        self.installs.insert(install.id, install.clone());
        Ok(install)
    }

    /// The player's install with `install_id`, if any.
    pub fn install_record(&self, install_id: u64) -> Option<&Install> {
        self.installs.get(&install_id)
    }

    /// Launch an existing install. Works even after the release was
    /// revoked: installed copies keep running.
    pub fn launch(&self, install_id: u64) -> Result<&ReleaseManifest, IndexError> {
        let install = self
            .installs
            .get(&install_id)
            .ok_or(IndexError::UnknownInstall(install_id))?;
        self.listings
            .get(&install.release_id)
            .map(|entry| &entry.release)
            .ok_or_else(|| IndexError::UnknownListing(install.release_id.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publish_play::PlayerProfile;
    use arcana_project::Version;

    fn version(major: u32, minor: u32, patch: u32) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    fn release(id: &str, engine: Version, tags: &[&str]) -> CommunityRelease {
        CommunityRelease {
            id: id.to_string(),
            release: ReleaseManifest {
                name: id.to_string(),
                version: version(0, 1, 0),
                engine,
                format_version: version(0, 1, 0),
                entry_scene: "scenes/main.scene.json".to_string(),
                guest_profile: arcana_package::GuestProfile::Native,
                assets: vec![],
            },
            tags: tags.iter().map(|t| t.to_string()).collect(),
        }
    }

    fn compatible_player() -> PlayerProfile {
        PlayerProfile {
            engine: version(0, 3, 0),
            format_version: version(0, 1, 0),
            guest_profile: arcana_package::GuestProfile::Native,
        }
    }

    /// Acceptance criterion: *revoked releases stop appearing in discovery
    /// and new installs* — while existing installs keep working.
    #[test]
    fn revoked_releases_leave_discovery_and_block_new_installs() {
        let mut index = CommunityIndex::new();
        index
            .list(release(
                "kart-racer",
                version(0, 3, 0),
                &["racing", "single-player"],
            ))
            .unwrap();
        index
            .list(release("stale-demo", version(0, 9, 0), &["racing"]))
            .unwrap(); // pinned to a future engine: incompatible

        let player = compatible_player();

        // Discovery by compatibility and tags: only the compatible racing
        // release appears — stale-demo is pinned to a future engine, so the
        // compatibility filter drops it.
        assert_eq!(index.discover(&player, &["racing"]), vec!["kart-racer"]);
        // And untagged discovery lists everything compatible.
        assert_eq!(index.discover(&player, &[]), vec!["kart-racer"]);

        // Install before revocation works.
        let install = index.install("kart-racer").unwrap();
        assert_eq!(install.release_id, "kart-racer");

        // Revoke: discovery drops it...
        let revocation = index.revoke("kart-racer", "broken asset license").unwrap();
        assert_eq!(revocation.reason, "broken asset license");
        assert!(index.discover(&player, &[]).is_empty());
        assert!(index.discover(&player, &["racing"]).is_empty());

        // ...new installs are blocked with the moderation reason...
        assert_eq!(
            index.install("kart-racer"),
            Err(IndexError::Revoked(
                "kart-racer".to_string(),
                "broken asset license".to_string()
            ))
        );

        // ...but the existing install keeps working.
        let manifest = index.launch(install.id).unwrap();
        assert_eq!(manifest.name, "kart-racer");
        assert_eq!(
            index
                .install_record(install.id)
                .map(|i| i.release_id.clone()),
            Some("kart-racer".to_string())
        );
    }

    /// Discovery filters by compatibility and by tags; an empty tag filter
    /// matches all compatible, non-revoked releases.
    #[test]
    fn discovery_filters_by_compatibility_and_tags() {
        let mut index = CommunityIndex::new();
        index
            .list(release("a", version(0, 3, 0), &["puzzle"]))
            .unwrap();
        index
            .list(release("b", version(0, 3, 0), &["racing"]))
            .unwrap();
        index
            .list(release("c", version(0, 9, 0), &["puzzle"]))
            .unwrap(); // engine-incompatible for the player below

        let player = compatible_player();
        assert_eq!(index.discover(&player, &["puzzle"]), vec!["a"]);
        assert_eq!(index.discover(&player, &["racing"]), vec!["b"]);
        assert_eq!(index.discover(&player, &["none"]), Vec::<String>::new());
        // Sorted by listing id, deterministic.
        assert_eq!(index.discover(&player, &[]), vec!["a", "b"]);
    }

    /// Edge cases: duplicate/unknown listings, double revocation, unknown
    /// installs.
    #[test]
    fn index_edge_cases() {
        let mut index = CommunityIndex::new();
        let listing = release("x", version(0, 3, 0), &["t"]);
        index.list(listing.clone()).unwrap();
        assert_eq!(
            index.list(listing),
            Err(IndexError::DuplicateListing("x".to_string()))
        );

        assert_eq!(
            index.revoke("missing", "why"),
            Err(IndexError::UnknownListing("missing".to_string()))
        );
        index.revoke("x", "why").unwrap();
        assert_eq!(
            index.revoke("x", "again"),
            Err(IndexError::AlreadyRevoked("x".to_string()))
        );

        assert_eq!(
            index.install("missing"),
            Err(IndexError::UnknownListing("missing".to_string()))
        );
        assert_eq!(index.launch(99), Err(IndexError::UnknownInstall(99)));
        assert!(index.release("x").is_some());
        assert!(index.release("nope").is_none());
    }
}
