//! Phase 6 slice — *Publish and Play*.
//!
//! A creator publishes immutable release versions of a game; another player
//! discovers releases their client can run and launches one. The
//! compatibility gate (guest profile, engine pin, project format) runs on
//! discovery *and* again at launch, so a stale listing can never start an
//! incompatible build.
//!
//! Acceptance criterion (PLAN.md, phase 6): *another player discovers and
//! launches a compatible release* — discovery filters by player/engine
//! compatibility; launching fails with a concrete reason for incompatible
//! releases.

use std::collections::BTreeMap;

use arcana_package::{GuestProfile, ReleaseManifest};
use arcana_project::Version;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Identifier of a published game (a creator page).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GameId(pub String);

impl GameId {
    /// Wrap a raw string as a [`GameId`].
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// The raw game name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for GameId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// What a player's client can run: its engine pin, the project file format
/// it supports and the guest execution profile it hosts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerProfile {
    /// Arcana engine version this player's client is built with.
    pub engine: Version,
    /// Project file format version this player's client supports.
    pub format_version: Version,
    /// Guest execution profile this player runs.
    pub guest_profile: GuestProfile,
}

/// Why a release cannot run on a player. Carries the concrete versions so
/// discovery and launch can report an honest reason.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
pub enum Incompatibility {
    /// The player's engine is from a different major version, or older than
    /// the release's engine pin.
    #[error("engine mismatch: release requires engine {release}, player runs {player}")]
    EngineMismatch {
        /// Engine version the release is pinned to.
        release: Version,
        /// Engine version the player runs.
        player: Version,
    },
    /// The release uses a project format major version the player does not
    /// support.
    #[error("format mismatch: release uses format {release}, player supports {player}")]
    FormatMismatch {
        /// Format version the release uses.
        release: Version,
        /// Format version the player supports.
        player: Version,
    },
    /// The release targets a guest profile the player does not host.
    #[error("guest profile mismatch: release targets {release:?}, player runs {player:?}")]
    GuestProfileMismatch {
        /// Guest profile the release targets.
        release: GuestProfile,
        /// Guest profile the player runs.
        player: GuestProfile,
    },
}

/// Whether `player` is at least `required` (same or newer major.minor.patch
/// triple; majors must match, checked by the caller for engines).
fn satisfies(player: &Version, required: &Version) -> bool {
    (player.major, player.minor, player.patch) >= (required.major, required.minor, required.patch)
}

/// Sort key for [`Version`], which does not implement [`Ord`] itself.
fn version_key(v: &Version) -> (u32, u32, u32) {
    (v.major, v.minor, v.patch)
}

/// The compatibility gate: a release runs on a player only if
///
/// - the guest profiles match,
/// - the player's engine is from the release's engine major and is at least
///   the pinned engine version (newer minors/patches within the major are
///   fine), and
/// - the project format majors agree.
pub fn check_compatibility(
    release: &ReleaseManifest,
    player: &PlayerProfile,
) -> Result<(), Incompatibility> {
    if release.guest_profile != player.guest_profile {
        return Err(Incompatibility::GuestProfileMismatch {
            release: release.guest_profile,
            player: player.guest_profile,
        });
    }
    if release.engine.major != player.engine.major || !satisfies(&player.engine, &release.engine) {
        return Err(Incompatibility::EngineMismatch {
            release: release.engine.clone(),
            player: player.engine.clone(),
        });
    }
    if release.format_version.major != player.format_version.major {
        return Err(Incompatibility::FormatMismatch {
            release: release.format_version.clone(),
            player: player.format_version.clone(),
        });
    }
    Ok(())
}

/// Errors from publishing.
#[derive(Debug, Clone, PartialEq, Error, Serialize, Deserialize)]
pub enum PublishError {
    /// A release with this exact version already exists; versions are
    /// immutable.
    #[error("release {game} {version} is already published")]
    DuplicateVersion {
        /// The game the version belongs to.
        game: GameId,
        /// The duplicated version.
        version: Version,
    },
    /// The manifest carries no name.
    #[error("release manifest must carry a name")]
    MissingName,
}

/// Errors from launching.
#[derive(Debug, Clone, PartialEq, Error, Serialize, Deserialize)]
pub enum LaunchError {
    /// No release with that version exists for the game.
    #[error("no release {game} {version}")]
    NotFound {
        /// The game that was asked for.
        game: GameId,
        /// The version that was asked for.
        version: Version,
    },
    /// The release exists but the player cannot run it.
    #[error(transparent)]
    Incompatible(#[from] Incompatibility),
}

/// A launch receipt handed to the player client after the compatibility gate
/// passes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchReceipt {
    /// The game being launched.
    pub game: GameId,
    /// The exact release version launched.
    pub version: Version,
    /// The entry scene to load, taken from the release manifest.
    pub entry_scene: String,
}

/// One discovery hit: a published release the player can run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryHit {
    /// The game the release belongs to.
    pub game: GameId,
    /// The release name.
    pub name: String,
    /// The release version.
    pub version: Version,
}

/// The publish service: immutable release versions per game, discovery
/// filtered by player compatibility, and a launch gate that re-checks
/// compatibility before handing out a [`LaunchReceipt`].
#[derive(Debug, Default)]
pub struct PublishService {
    /// Published releases per game, kept sorted oldest version first.
    releases: BTreeMap<GameId, Vec<ReleaseManifest>>,
}

impl PublishService {
    /// Create an empty publish service.
    pub fn new() -> Self {
        Self::default()
    }

    /// Publish `manifest` under `game`. Versions are immutable: publishing
    /// the same (game, version) twice is an error, and a manifest without a
    /// name is rejected.
    pub fn publish(&mut self, game: GameId, manifest: ReleaseManifest) -> Result<(), PublishError> {
        if manifest.name.trim().is_empty() {
            return Err(PublishError::MissingName);
        }
        let slot = self.releases.entry(game.clone()).or_default();
        if slot
            .iter()
            .any(|existing| existing.version == manifest.version)
        {
            return Err(PublishError::DuplicateVersion {
                game,
                version: manifest.version,
            });
        }
        slot.push(manifest);
        slot.sort_by_key(|a| version_key(&a.version));
        Ok(())
    }

    /// All published releases of `game`, oldest version first.
    pub fn releases(&self, game: &GameId) -> Vec<&ReleaseManifest> {
        self.releases
            .get(game)
            .map(|slot| slot.iter().collect())
            .unwrap_or_default()
    }

    /// The newest published version of `game`, if any.
    pub fn latest(&self, game: &GameId) -> Option<&ReleaseManifest> {
        self.releases.get(game)?.last()
    }

    /// Discover every published release the player can run, ordered by game
    /// then version. Incompatible releases are filtered out.
    pub fn discover(&self, player: &PlayerProfile) -> Vec<DiscoveryHit> {
        let mut hits = Vec::new();
        for (game, slot) in &self.releases {
            for manifest in slot {
                if check_compatibility(manifest, player).is_ok() {
                    hits.push(DiscoveryHit {
                        game: game.clone(),
                        name: manifest.name.clone(),
                        version: manifest.version.clone(),
                    });
                }
            }
        }
        hits
    }

    /// Launch `version` of `game` on `player`. Runs the compatibility gate
    /// again — discovery listings can go stale — and returns a
    /// [`LaunchReceipt`] on success, or the concrete [`Incompatibility`]
    /// reason on failure.
    pub fn launch(
        &self,
        player: &PlayerProfile,
        game: &GameId,
        version: &Version,
    ) -> Result<LaunchReceipt, LaunchError> {
        let manifest = self
            .releases
            .get(game)
            .and_then(|slot| slot.iter().find(|m| &m.version == version))
            .ok_or_else(|| LaunchError::NotFound {
                game: game.clone(),
                version: version.clone(),
            })?;
        check_compatibility(manifest, player).map_err(LaunchError::Incompatible)?;
        Ok(LaunchReceipt {
            game: game.clone(),
            version: version.clone(),
            entry_scene: manifest.entry_scene.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(major: u32, minor: u32, patch: u32) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    fn manifest(name: &str, release_version: Version, engine: Version) -> ReleaseManifest {
        ReleaseManifest {
            name: name.to_string(),
            version: release_version,
            engine,
            format_version: version(0, 1, 0),
            entry_scene: "scenes/main.scene.json".to_string(),
            guest_profile: GuestProfile::Native,
            assets: vec![],
        }
    }

    fn player(engine: Version) -> PlayerProfile {
        PlayerProfile {
            engine,
            format_version: version(0, 1, 0),
            guest_profile: GuestProfile::Native,
        }
    }

    /// Acceptance criterion: another player *discovers and launches a
    /// compatible release*.
    #[test]
    fn discovers_and_launches_a_compatible_release() {
        let game = GameId::new("driving-demo");
        let mut service = PublishService::new();
        service
            .publish(
                game.clone(),
                manifest("driving-demo", version(0, 1, 0), version(0, 3, 0)),
            )
            .unwrap();

        // A player on the same engine (or a newer minor) discovers the
        // release...
        let contemporary = player(version(0, 3, 0));
        let hits = service.discover(&contemporary);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].game, game);
        assert_eq!(hits[0].version, version(0, 1, 0));

        let newer = player(version(0, 4, 1));
        assert_eq!(service.discover(&newer).len(), 1);

        // ...and launches it: the gate passes and yields a receipt.
        let receipt = service
            .launch(&contemporary, &game, &version(0, 1, 0))
            .unwrap();
        assert_eq!(receipt.game, game);
        assert_eq!(receipt.version, version(0, 1, 0));
        assert_eq!(receipt.entry_scene, "scenes/main.scene.json");
    }

    /// An incompatible release is filtered from discovery, and launching it
    /// fails with a concrete reason.
    #[test]
    fn incompatible_release_is_filtered_and_rejected_with_a_reason() {
        let game = GameId::new("driving-demo");
        let mut service = PublishService::new();
        service
            .publish(
                game.clone(),
                manifest("driving-demo", version(0, 1, 0), version(0, 3, 0)),
            )
            .unwrap();

        // A player on an older engine cannot run the release.
        let stale = player(version(0, 2, 0));
        assert!(service.discover(&stale).is_empty());

        let err = service
            .launch(&stale, &game, &version(0, 1, 0))
            .unwrap_err();
        assert_eq!(
            err,
            LaunchError::Incompatible(Incompatibility::EngineMismatch {
                release: version(0, 3, 0),
                player: version(0, 2, 0),
            })
        );
        // The reason mentions both versions.
        assert!(err
            .to_string()
            .contains("release requires engine 0.3.0, player runs 0.2.0"));

        // A player from a different engine major is rejected too.
        let other_major = player(version(1, 0, 0));
        assert!(service.discover(&other_major).is_empty());
    }

    /// Format and guest-profile mismatches report their own reasons.
    #[test]
    fn format_and_guest_profile_mismatches_report_reasons() {
        let game = GameId::new("demo");
        let mut service = PublishService::new();
        let mut release = manifest("demo", version(0, 1, 0), version(0, 3, 0));
        release.format_version = version(1, 0, 0);
        service.publish(game.clone(), release).unwrap();

        let mut mismatched_player = player(version(0, 3, 0));
        mismatched_player.format_version = version(0, 1, 0);
        assert_eq!(
            service
                .launch(&mismatched_player, &game, &version(0, 1, 0))
                .unwrap_err(),
            LaunchError::Incompatible(Incompatibility::FormatMismatch {
                release: version(1, 0, 0),
                player: version(0, 1, 0),
            })
        );

        let mut wasm_player = player(version(0, 3, 0));
        wasm_player.format_version = version(0, 1, 0);
        wasm_player.guest_profile = GuestProfile::MeteredWasm;
        assert_eq!(
            service
                .launch(&wasm_player, &game, &version(0, 1, 0))
                .unwrap_err(),
            LaunchError::Incompatible(Incompatibility::GuestProfileMismatch {
                release: GuestProfile::Native,
                player: GuestProfile::MeteredWasm,
            })
        );
    }

    /// Edge cases: duplicate versions are immutable, unknown versions and
    /// unnamed manifests are rejected, and `latest` tracks the newest
    /// version.
    #[test]
    fn duplicate_versions_unknown_launches_and_latest() {
        let game = GameId::new("demo");
        let mut service = PublishService::new();
        service
            .publish(
                game.clone(),
                manifest("demo", version(0, 1, 0), version(0, 3, 0)),
            )
            .unwrap();

        // Immutable versions: republishing 0.1.0 fails.
        let err = service
            .publish(
                game.clone(),
                manifest("demo", version(0, 1, 0), version(0, 3, 0)),
            )
            .unwrap_err();
        assert_eq!(
            err,
            PublishError::DuplicateVersion {
                game: game.clone(),
                version: version(0, 1, 0),
            }
        );

        // A later version is accepted and becomes `latest`; releases stay
        // sorted oldest first.
        service
            .publish(
                game.clone(),
                manifest("demo", version(0, 2, 0), version(0, 3, 0)),
            )
            .unwrap();
        service
            .publish(
                game.clone(),
                manifest("demo", version(0, 10, 0), version(0, 3, 0)),
            )
            .unwrap();
        let releases = service.releases(&game);
        assert_eq!(releases.len(), 3);
        assert_eq!(releases[0].version, version(0, 1, 0));
        assert_eq!(releases[1].version, version(0, 2, 0));
        assert_eq!(releases[2].version, version(0, 10, 0));
        assert_eq!(
            service.latest(&game).map(|m| &m.version),
            Some(&version(0, 10, 0))
        );

        // Unnamed manifests are rejected.
        let unnamed = manifest("  ", version(0, 3, 0), version(0, 3, 0));
        assert_eq!(
            service.publish(GameId::new("other"), unnamed),
            Err(PublishError::MissingName)
        );

        // Launching an unknown version fails with NotFound.
        assert_eq!(
            service.launch(&player(version(0, 3, 0)), &game, &version(9, 9, 9)),
            Err(LaunchError::NotFound {
                game,
                version: version(9, 9, 9),
            })
        );
    }
}
