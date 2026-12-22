//! `spawn_targeting` — where MAGE's spawns go.
//!
//! This module models MAGE spawn targeting as a pure state machine, without
//! Bevy or a scene:
//!
//! * MAGE spawns **follow the intended moving target by default**
//!   ([`SpawnTargeting::set_target`]).
//! * An **explicit camera instruction** ([`SpawnTargeting::set_camera`])
//!   overrides the default until it is cleared.
//! * **Rejected spawns** (e.g. an invalid position, or no target at all) are
//!   recorded in the history and never change the target.
//! * A **manual release** ([`SpawnTargeting::release`]) clears the target.
//! * **Target removal** ([`SpawnTargeting::remove_target`]) clears the target
//!   when the removed entity was it, and makes a camera instruction fall back
//!   to the moving target when the removed entity was the instructed anchor.

/// Why a spawn was rejected.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpawnRejection {
    /// The spawn position was not valid.
    #[error("invalid spawn position for `{key}`")]
    InvalidPosition {
        /// The object that could not be spawned.
        key: String,
    },
    /// No target (moving target or camera instruction) was set to spawn
    /// against.
    #[error("no spawn target is set")]
    NoTarget,
}

/// The outcome of a [`SpawnTargeting::spawn`] attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpawnResult {
    /// The object was spawned at the current target.
    Spawned {
        /// The spawned object's key.
        key: String,
    },
    /// The spawn was rejected; the target was **not** changed.
    Rejected {
        /// The object that was attempted.
        key: String,
        /// Why it was rejected.
        reason: SpawnRejection,
    },
}

/// A record of one spawn attempt, kept in [`SpawnTargeting::history`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnRecord {
    /// The object that was spawned (or attempted).
    pub key: String,
    /// The attempt's outcome.
    pub result: SpawnResult,
}

/// Tracks the intended moving target MAGE spawns follow.
///
/// The state machine keeps two anchors:
///
/// * `target` — the intended **moving target**, the default anchor for every
///   spawn; and
/// * `camera_override` — an **explicit camera instruction**, which overrides
///   the moving target while set.
///
/// [`SpawnTargeting::current_target`] reports the effective anchor
/// (camera instruction first, moving target otherwise). Spawn attempts are
/// always recorded in the history, including rejections.
#[derive(Clone, Debug, Default, bevy::prelude::Resource)]
pub struct SpawnTargeting {
    target: Option<String>,
    camera_override: Option<String>,
    history: Vec<SpawnRecord>,
}

impl SpawnTargeting {
    /// Create a targeting state with no target and an empty history.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a targeting state with an initial intended moving target.
    pub fn with_target(target: impl Into<String>) -> Self {
        Self {
            target: Some(target.into()),
            camera_override: None,
            history: Vec::new(),
        }
    }

    /// Set the intended moving target — the default anchor for spawns.
    pub fn set_target(&mut self, key: impl Into<String>) {
        self.target = Some(key.into());
    }

    /// Spawn `key` at the current target.
    ///
    /// * With no target set (neither moving target nor camera instruction)
    ///   the spawn is rejected with [`SpawnRejection::NoTarget`].
    /// * If `position_ok` is `false` the spawn is rejected with
    ///   [`SpawnRejection::InvalidPosition`].
    ///
    /// Every attempt — spawned or rejected — is recorded in
    /// [`SpawnTargeting::history`]. No spawn attempt changes the target: the
    /// object is placed *at* the current target, and rejections leave it
    /// untouched.
    pub fn spawn(&mut self, key: impl Into<String>, position_ok: bool) -> SpawnResult {
        let key = key.into();
        let result = if self.current_target().is_none() {
            SpawnResult::Rejected {
                key: key.clone(),
                reason: SpawnRejection::NoTarget,
            }
        } else if position_ok {
            SpawnResult::Spawned { key: key.clone() }
        } else {
            SpawnResult::Rejected {
                key: key.clone(),
                reason: SpawnRejection::InvalidPosition { key: key.clone() },
            }
        };
        self.history.push(SpawnRecord {
            key,
            result: result.clone(),
        });
        result
    }

    /// Issue an explicit camera instruction: spawns follow `key` instead of
    /// the default moving target until the instruction is cleared
    /// ([`SpawnTargeting::clear_camera`]) or replaced.
    pub fn set_camera(&mut self, key: impl Into<String>) {
        self.camera_override = Some(key.into());
    }

    /// Clear an explicit camera instruction, falling back to the moving
    /// target.
    pub fn clear_camera(&mut self) {
        self.camera_override = None;
    }

    /// Manually release MAGE from its target: both the moving target and any
    /// camera instruction are cleared.
    pub fn release(&mut self) {
        self.target = None;
        self.camera_override = None;
    }

    /// Remove an entity from the scene.
    ///
    /// If the removed entity was the moving target, the target is cleared. If
    /// it was the camera-instructed anchor, the instruction is dropped and
    /// spawns fall back to the moving target.
    pub fn remove_target(&mut self, key: &str) {
        if self.target.as_deref() == Some(key) {
            self.target = None;
        }
        if self.camera_override.as_deref() == Some(key) {
            self.camera_override = None;
        }
    }

    /// The target spawns currently follow: the explicit camera instruction if
    /// one is set, otherwise the intended moving target, or `None` when
    /// neither is set.
    pub fn current_target(&self) -> Option<&str> {
        self.camera_override.as_deref().or(self.target.as_deref())
    }

    /// Every spawn attempt so far, oldest first.
    pub fn history(&self) -> &[SpawnRecord] {
        &self.history
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawns_follow_moving_target_by_default() {
        let mut targeting = SpawnTargeting::with_target("hero");

        // Spawns are placed at the intended moving target by default.
        let r = targeting.spawn("tree", true);
        assert_eq!(
            r,
            SpawnResult::Spawned {
                key: "tree".to_string()
            }
        );
        assert_eq!(targeting.current_target(), Some("hero"));

        // Further spawns still follow the same moving target.
        let r = targeting.spawn("rock", true);
        assert_eq!(
            r,
            SpawnResult::Spawned {
                key: "rock".to_string()
            }
        );
        assert_eq!(targeting.current_target(), Some("hero"));

        // Both attempts are recorded.
        assert_eq!(targeting.history().len(), 2);
        assert_eq!(targeting.history()[0].key, "tree");
        assert_eq!(targeting.history()[1].key, "rock");
    }

    #[test]
    fn explicit_camera_instruction_overrides() {
        let mut targeting = SpawnTargeting::with_target("hero");

        // An explicit camera instruction overrides the moving target.
        targeting.set_camera("cam_anchor");
        assert_eq!(targeting.current_target(), Some("cam_anchor"));

        let r = targeting.spawn("tree", true);
        assert_eq!(
            r,
            SpawnResult::Spawned {
                key: "tree".to_string()
            }
        );
        assert_eq!(targeting.current_target(), Some("cam_anchor"));

        // Removing the moving target does not drop the camera instruction.
        targeting.remove_target("hero");
        assert_eq!(targeting.current_target(), Some("cam_anchor"));

        // Clearing the instruction falls back to the (now removed) target:
        // nothing is left to follow.
        targeting.clear_camera();
        assert_eq!(targeting.current_target(), None);
    }

    #[test]
    fn rejected_spawn_does_not_change_target() {
        let mut targeting = SpawnTargeting::with_target("hero");

        // Invalid position: rejected, recorded, target untouched.
        let r = targeting.spawn("tree", false);
        assert_eq!(
            r,
            SpawnResult::Rejected {
                key: "tree".to_string(),
                reason: SpawnRejection::InvalidPosition {
                    key: "tree".to_string()
                },
            }
        );
        assert_eq!(targeting.current_target(), Some("hero"));
        assert_eq!(targeting.history().len(), 1, "rejection is recorded");

        // A later valid spawn still works against the same target.
        let r = targeting.spawn("tree", true);
        assert_eq!(
            r,
            SpawnResult::Spawned {
                key: "tree".to_string()
            }
        );
        assert_eq!(targeting.current_target(), Some("hero"));

        // With no target at all, spawns are rejected with NoTarget.
        let mut fresh = SpawnTargeting::new();
        let r = fresh.spawn("tree", true);
        assert_eq!(
            r,
            SpawnResult::Rejected {
                key: "tree".to_string(),
                reason: SpawnRejection::NoTarget,
            }
        );
        assert_eq!(fresh.current_target(), None);
    }

    #[test]
    fn manual_release_clears() {
        let mut targeting = SpawnTargeting::with_target("hero");
        targeting.set_camera("cam_anchor");

        // Manual release clears both the moving target and the instruction.
        targeting.release();
        assert_eq!(targeting.current_target(), None);

        // Without a target, spawns are rejected.
        let r = targeting.spawn("tree", true);
        assert_eq!(
            r,
            SpawnResult::Rejected {
                key: "tree".to_string(),
                reason: SpawnRejection::NoTarget,
            }
        );

        // A new target can be set after release.
        targeting.set_target("heroine");
        assert_eq!(targeting.current_target(), Some("heroine"));
        let r = targeting.spawn("tree", true);
        assert_eq!(
            r,
            SpawnResult::Spawned {
                key: "tree".to_string()
            }
        );
    }

    #[test]
    fn target_removal_clears() {
        // Removing the moving target clears it.
        let mut targeting = SpawnTargeting::with_target("hero");
        targeting.remove_target("hero");
        assert_eq!(targeting.current_target(), None);

        // Removing a different entity leaves the target alone.
        let mut targeting = SpawnTargeting::with_target("hero");
        targeting.remove_target("other");
        assert_eq!(targeting.current_target(), Some("hero"));

        // Removing the camera-instructed anchor makes spawns fall back to the
        // moving target.
        let mut targeting = SpawnTargeting::with_target("hero");
        targeting.set_camera("cam_anchor");
        assert_eq!(targeting.current_target(), Some("cam_anchor"));
        targeting.remove_target("cam_anchor");
        assert_eq!(targeting.current_target(), Some("hero"));
    }
}
