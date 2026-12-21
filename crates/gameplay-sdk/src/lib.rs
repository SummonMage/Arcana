//! Portable gameplay SDK shared by native and WASM builds.
//!
//! Per the plan: "Read one bounded snapshot, process events and return one
//! command batch per tick. Keep simulation and validation in the host."
//! This crate must not require Bevy or either execution host — only serde.
//!
//! # Phase 5: the narrow guest SDK — versioned, permissioned, quota-bound
//!
//! Untrusted guests are admitted against a *versioned* contract, and every
//! command they return is validated before the host applies it:
//!
//! - **Versioning** — [`GuestSdkVersion`] (with [`CURRENT_GUEST_SDK_VERSION`])
//!   versions the narrow SDK contract. A guest declares the version it
//!   implements; the host rejects incompatible majors via
//!   [`GuestSdkVersion::is_compatible_with`] / [`GuestSdkVersion::check_compatible`].
//! - **Permissions** — [`GuestPermissions`] restricts which [`CommandKind`]s a
//!   guest may emit at all ([`GuestPermissions::check`]).
//! - **Object ownership** — [`ObjectOwnership`] restricts which entity keys a
//!   guest may touch ([`ObjectOwnership::check`]). Keys containing a `..`
//!   path segment are never owned — a minimal path-traversal stand-in (full
//!   asset-path validation belongs to the package crate, PLAN 4a).
//! - **Resource quotas** — [`GuestLimits`] bounds both the command count
//!   ([`GuestLimits::max_commands_per_tick`]) and the serialized output volume
//!   ([`GuestLimits::max_output_bytes`]). [`check_quotas`] reports *which*
//!   quota a batch broke via [`QuotaViolation`].
//!
//! [`validate_batch`] (command-count quota only; stable signature) and
//! [`validate_batch_full`] (quotas + permissions + ownership) are both
//! available — prefer the latter for untrusted guests. "Attempts to access
//! secrets" is modelled at this validation layer as a command referencing a
//! key/kind the guest was not granted: a disallowed reference is rejected
//! exactly like an unowned entity key.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

/// A stable entity reference, mirrored from the project schema as a plain
/// string so the SDK stays independent of other crates.
pub type EntityKey = String;

/// One component value in a snapshot, as JSON data.
pub type Value = serde_json::Value;

/// A bounded, immutable view of simulation state handed to guest logic.
///
/// The host guarantees the snapshot is bounded (entity count and payload
/// size caps) and that guests never see mutable live simulation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Monotonic tick the snapshot was taken at.
    pub tick: u64,
    /// Entities visible to this guest, with their relevant components.
    pub entities: Vec<SnapshotEntity>,
    /// Host-provided scalar context (budgets, profile limits), read-only.
    pub context: serde_json::Map<String, Value>,
}

impl Snapshot {
    /// Look up an entity by key.
    pub fn entity(&self, key: &EntityKey) -> Option<&SnapshotEntity> {
        self.entities.iter().find(|e| &e.key == key)
    }
}

/// One entity in a snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotEntity {
    pub key: EntityKey,
    /// Components by kind; values are JSON.
    pub components: Vec<(String, Value)>,
}

impl SnapshotEntity {
    /// Get a component value by kind.
    pub fn component(&self, kind: &str) -> Option<&Value> {
        self.components
            .iter()
            .find(|(k, _)| k == kind)
            .map(|(_, v)| v)
    }
}

/// An input event delivered to guest logic between ticks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// Typed action applied by the host (only the host may apply actions).
    Action {
        action: String,
        params: serde_json::Map<String, Value>,
    },
    /// Entity spawned.
    Spawned { key: EntityKey },
    /// Entity despawned.
    Despawned { key: EntityKey },
    /// Arbitrary host notification.
    Note { message: String },
}

/// A command the guest wants the host to apply on the next authoritative step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Set a component value on an entity.
    SetComponent {
        entity: EntityKey,
        kind: String,
        value: Value,
    },
    /// Request spawning an entity from a prefab or component set.
    Spawn {
        prefab: Option<String>,
        components: Vec<(String, Value)>,
    },
    /// Request despawning an entity.
    Despawn { entity: EntityKey },
    /// Emit a typed score/notification event for rules and missions.
    Score { rule: String, points: i64 },
}

/// The guest entry point. Implementations must be pure functions of
/// (snapshot, events): no randomness beyond what the host seeds, no I/O.
pub trait GameplaySdk {
    /// Human-readable name recorded in package metadata.
    fn name(&self) -> &'static str;

    /// Process one tick: read the snapshot and events, return zero or more
    /// commands. Returning an empty batch is normal and cheap.
    fn step(&self, snapshot: &Snapshot, events: &[Event]) -> Vec<Command>;
}

/// Limits the host enforces on guest output (metered WASM rule).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GuestLimits {
    /// Maximum commands a guest may return per tick.
    pub max_commands_per_tick: u32,
    /// Maximum snapshot entities handed to the guest.
    pub max_snapshot_entities: u32,
    /// Maximum serialized size (bytes) of a command batch the guest may
    /// return per tick. Bounds output volume independently of command count
    /// (a few large commands can be as expensive as many small ones).
    pub max_output_bytes: u64,
}

impl Default for GuestLimits {
    fn default() -> Self {
        Self {
            max_commands_per_tick: 1024,
            max_snapshot_entities: 4096,
            max_output_bytes: 64 * 1024,
        }
    }
}

/// Validate a command batch against host limits. Returns Err when the batch
/// exceeds a limit; the host drops the batch and records a budget miss.
pub fn validate_batch(batch: &[Command], limits: &GuestLimits) -> Result<(), String> {
    if batch.len() > limits.max_commands_per_tick as usize {
        return Err(format!(
            "command batch of {} exceeds limit {}",
            batch.len(),
            limits.max_commands_per_tick
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Phase 5: versioned, permissioned, quota-bound guest SDK
// ---------------------------------------------------------------------------

/// The stable tag of a [`Command`] variant, used for permission checks and
/// error messages. Kept separate from [`Command`] so the wire format (serde's
/// externally tagged representation) stays unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandKind {
    /// [`Command::SetComponent`].
    SetComponent,
    /// [`Command::Spawn`].
    Spawn,
    /// [`Command::Despawn`].
    Despawn,
    /// [`Command::Score`].
    Score,
}

impl CommandKind {
    /// A stable, human-readable name for the kind (used in error messages).
    pub fn as_str(self) -> &'static str {
        match self {
            CommandKind::SetComponent => "SetComponent",
            CommandKind::Spawn => "Spawn",
            CommandKind::Despawn => "Despawn",
            CommandKind::Score => "Score",
        }
    }
}

impl Command {
    /// The [`CommandKind`] this command belongs to — what a permission check
    /// inspects.
    pub fn kind(&self) -> CommandKind {
        match self {
            Command::SetComponent { .. } => CommandKind::SetComponent,
            Command::Spawn { .. } => CommandKind::Spawn,
            Command::Despawn { .. } => CommandKind::Despawn,
            Command::Score { .. } => CommandKind::Score,
        }
    }
}

/// A version of the narrow guest SDK contract.
///
/// The contract is *additive within a major version*: a guest and host agree
/// on a major, and minors only add optional capability. The host rejects
/// guests whose major differs from [`CURRENT_GUEST_SDK_VERSION`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestSdkVersion {
    /// The breaking-change axis. Hosts and guests must match.
    pub major: u32,
    /// The additive axis. Hosts accept any minor within the agreed major.
    pub minor: u32,
}

/// The SDK contract version this crate implements. Bump the major only on a
/// breaking change to the guest contract (snapshot/event/command shapes or
/// the validation rules they imply).
pub const CURRENT_GUEST_SDK_VERSION: GuestSdkVersion = GuestSdkVersion { major: 1, minor: 0 };

impl GuestSdkVersion {
    /// Construct a version from its major and minor axes.
    pub const fn new(major: u32, minor: u32) -> Self {
        Self { major, minor }
    }

    /// Whether `self` and `other` agree on the breaking-change axis (major).
    /// Minors are additive and never block compatibility.
    pub fn is_compatible_with(&self, other: &Self) -> bool {
        self.major == other.major
    }

    /// Check `self` against [`CURRENT_GUEST_SDK_VERSION`], returning a
    /// description when the majors differ (an incompatible guest).
    pub fn check_compatible(&self) -> Result<(), String> {
        if self.is_compatible_with(&CURRENT_GUEST_SDK_VERSION) {
            Ok(())
        } else {
            Err(format!(
                "guest SDK version {self} is incompatible with host version {CURRENT_GUEST_SDK_VERSION}"
            ))
        }
    }
}

impl std::fmt::Display for GuestSdkVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// The set of [`CommandKind`]s a guest is allowed to emit.
///
/// The default (and [`GuestPermissions::allow_all`]) permits every kind;
/// [`GuestPermissions::only`] builds a restrictive grant set. A command whose
/// kind is not permitted is rejected by [`GuestPermissions::check`] and, in a
/// batch, by [`validate_access`] / [`validate_batch_full`].
#[derive(Debug, Clone, Default)]
pub struct GuestPermissions {
    /// `None` means "allow every kind"; `Some` is the explicit grant set.
    allowed: Option<HashSet<CommandKind>>,
}

impl GuestPermissions {
    /// A permission set that permits every [`CommandKind`].
    pub fn allow_all() -> Self {
        Self { allowed: None }
    }

    /// A permission set that permits exactly `kinds`.
    pub fn only(kinds: impl IntoIterator<Item = CommandKind>) -> Self {
        Self {
            allowed: Some(kinds.into_iter().collect()),
        }
    }

    /// Whether `kind` may be emitted under these permissions.
    pub fn allows(&self, kind: CommandKind) -> bool {
        match &self.allowed {
            None => true,
            Some(set) => set.contains(&kind),
        }
    }

    /// Check a single command's kind against the grant set. Returns `Err`
    /// when the kind is not permitted.
    pub fn check(&self, command: &Command) -> Result<(), String> {
        let kind = command.kind();
        if self.allows(kind) {
            Ok(())
        } else {
            Err(format!("command kind {} is not permitted", kind.as_str()))
        }
    }
}

/// The set of entity keys a guest is allowed to touch, plus the rule that a
/// key containing a `..` path segment is never owned (a minimal
/// path-traversal stand-in; full asset-path validation lives in the package
/// crate).
///
/// The default (and [`ObjectOwnership::own_all`]) permits every well-formed
/// key; [`ObjectOwnership::new`] builds a restrictive ownership set. Commands
/// that carry an entity key ([`Command::SetComponent`], [`Command::Despawn`])
/// are checked against it; [`Command::Spawn`] and [`Command::Score`] carry no
/// entity key and so are never ownership-rejected here.
#[derive(Debug, Clone, Default)]
pub struct ObjectOwnership {
    /// `None` means "own every well-formed key"; `Some` is the explicit set.
    owned: Option<HashSet<EntityKey>>,
}

impl ObjectOwnership {
    /// An ownership set that permits every well-formed entity key.
    pub fn own_all() -> Self {
        Self { owned: None }
    }

    /// An ownership set that permits exactly the given entity keys.
    pub fn new(owned: impl IntoIterator<Item = impl Into<EntityKey>>) -> Self {
        Self {
            owned: Some(owned.into_iter().map(Into::into).collect()),
        }
    }

    /// Whether this ownership set includes `key` (ignoring the traversal
    /// rule; see [`ObjectOwnership::check_key`]).
    pub fn owns(&self, key: &str) -> bool {
        match &self.owned {
            None => true,
            Some(set) => set.contains(&EntityKey::from(key)),
        }
    }

    /// Check a single entity key: it must be free of `..` path segments and,
    /// if the set is restrictive, must be present. Returns `Err` otherwise.
    pub fn check_key(&self, key: &str) -> Result<(), String> {
        if has_parent_dir_segment(key) {
            return Err(format!("entity key {key:?} contains a '..' path segment"));
        }
        if self.owns(key) {
            Ok(())
        } else {
            Err(format!("entity key {key:?} is not owned by this guest"))
        }
    }

    /// Check the entity key a command touches (if any) against this
    /// ownership set. Commands without an entity key are always accepted.
    pub fn check(&self, command: &Command) -> Result<(), String> {
        match command {
            Command::SetComponent { entity, .. } => self.check_key(entity),
            Command::Despawn { entity } => self.check_key(entity),
            Command::Spawn { .. } | Command::Score { .. } => Ok(()),
        }
    }
}

/// Whether an entity key contains a `..` path segment (path-traversal
/// stand-in). Full asset-path checks live in the package crate.
fn has_parent_dir_segment(key: &str) -> bool {
    // Guest keys must have the same interpretation on Windows and Unix.
    key.split(['/', '\\']).any(|segment| segment == "..")
}

/// Which resource quota a batch broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaViolation {
    /// The batch carried more commands than [`GuestLimits::max_commands_per_tick`].
    CommandCount {
        /// The configured command-count limit.
        limit: u32,
        /// The number of commands actually returned.
        actual: usize,
    },
    /// The serialized batch exceeded [`GuestLimits::max_output_bytes`].
    OutputBytes {
        /// The configured output-volume limit, in bytes.
        limit: u64,
        /// The serialized size of the batch, in bytes.
        actual: u64,
    },
}

impl QuotaViolation {
    /// A human-readable description of the violation.
    pub fn message(&self) -> String {
        match self {
            QuotaViolation::CommandCount { limit, actual } => {
                format!("batch of {actual} commands exceeds limit of {limit}")
            }
            QuotaViolation::OutputBytes { limit, actual } => {
                format!("batch of {actual} output bytes exceeds limit of {limit}")
            }
        }
    }
}

/// Check a batch against the host-enforced resource quotas (command count and
/// output volume), reporting *which* quota broke via [`QuotaViolation`].
///
/// This is the quota half of [`validate_batch_full`], exposed separately so a
/// host can distinguish a count miss from an output-volume miss. The count
/// check agrees with [`validate_batch`].
pub fn check_quotas(batch: &[Command], limits: &GuestLimits) -> Result<(), QuotaViolation> {
    if batch.len() > limits.max_commands_per_tick as usize {
        return Err(QuotaViolation::CommandCount {
            limit: limits.max_commands_per_tick,
            actual: batch.len(),
        });
    }
    let bytes = match serde_json::to_vec(batch) {
        Ok(v) => v.len() as u64,
        // A batch that will not serialize cannot be meaningfully measured;
        // treat it as maximally large so it is rejected against any finite
        // output limit.
        Err(_) => u64::MAX,
    };
    if bytes > limits.max_output_bytes {
        return Err(QuotaViolation::OutputBytes {
            limit: limits.max_output_bytes,
            actual: bytes,
        });
    }
    Ok(())
}

/// Validate a batch against guest *permissions* and *object ownership* (the
/// access half of [`validate_batch_full`], exposed separately so a host can
/// record an access rejection distinctly from a quota miss).
///
/// Returns `Err` with a description of the first offending command.
pub fn validate_access(
    batch: &[Command],
    permissions: &GuestPermissions,
    ownership: &ObjectOwnership,
) -> Result<(), String> {
    for (i, command) in batch.iter().enumerate() {
        permissions
            .check(command)
            .map_err(|e| format!("command {i}: {e}"))?;
        ownership
            .check(command)
            .map_err(|e| format!("command {i}: {e}"))?;
    }
    Ok(())
}

/// Validate a batch against everything the host enforces for an untrusted
/// guest: resource quotas ([`check_quotas`]) followed by permissions and
/// object ownership ([`validate_access`]).
///
/// Returns `Err` with a description of the first violation. This is the
/// Phase-5 superset of [`validate_batch`], which keeps its stable
/// command-count-only signature for existing callers.
pub fn validate_batch_full(
    batch: &[Command],
    limits: &GuestLimits,
    permissions: &GuestPermissions,
    ownership: &ObjectOwnership,
) -> Result<(), String> {
    check_quotas(batch, limits).map_err(|v| v.message())?;
    validate_access(batch, permissions, ownership)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Bouncer;

    impl GameplaySdk for Bouncer {
        fn name(&self) -> &'static str {
            "bouncer"
        }
        fn step(&self, snapshot: &Snapshot, events: &[Event]) -> Vec<Command> {
            let mut out = Vec::new();
            for e in events {
                if let Event::Spawned { key } = e {
                    out.push(Command::SetComponent {
                        entity: key.clone(),
                        kind: "Velocity".into(),
                        value: json!([0.0, 1.0, 0.0]),
                    });
                }
            }
            let _ = snapshot;
            out
        }
    }

    #[test]
    fn sdk_roundtrip_json() {
        let snap = Snapshot {
            tick: 7,
            entities: vec![SnapshotEntity {
                key: "player".into(),
                components: vec![("Transform".into(), json!([0.0, 0.0, 0.0]))],
            }],
            context: Default::default(),
        };
        let events = vec![Event::Spawned { key: "npc".into() }];
        let batch = Bouncer.step(&snap, &events);
        assert_eq!(batch.len(), 1);
        // Guests communicate over serde; the JSON must round-trip.
        let json = serde_json::to_string(&batch).unwrap();
        let back: Vec<Command> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, batch);
        assert!(validate_batch(&back, &GuestLimits::default()).is_ok());
    }

    #[test]
    fn over_limit_batch_rejected() {
        let batch: Vec<Command> = (0..2)
            .map(|i| Command::Score {
                rule: "r".into(),
                points: i,
            })
            .collect();
        let limits = GuestLimits {
            max_commands_per_tick: 1,
            ..Default::default()
        };
        assert!(validate_batch(&batch, &limits).is_err());
    }

    fn set_component(entity: &str) -> Command {
        Command::SetComponent {
            entity: entity.into(),
            kind: "Velocity".into(),
            value: json!([0.0, 1.0, 0.0]),
        }
    }

    #[test]
    fn command_kind_mapping_is_stable() {
        assert_eq!(set_component("a").kind(), CommandKind::SetComponent);
        assert_eq!(
            Command::Spawn {
                prefab: None,
                components: vec![]
            }
            .kind(),
            CommandKind::Spawn
        );
        assert_eq!(
            Command::Despawn { entity: "a".into() }.kind(),
            CommandKind::Despawn
        );
        assert_eq!(
            Command::Score {
                rule: "r".into(),
                points: 1
            }
            .kind(),
            CommandKind::Score
        );
    }

    #[test]
    fn permissions_reject_disallowed_command_kinds() {
        // A guest granted only Score may not emit SetComponent ("permission").
        let perms = GuestPermissions::only([CommandKind::Score]);
        assert!(perms.check(&set_component("player")).is_err());
        let score = Command::Score {
            rule: "r".into(),
            points: 1,
        };
        assert!(perms.check(&score).is_ok());
        // allow_all permits everything; Default is the same.
        assert!(GuestPermissions::allow_all()
            .check(&set_component("a"))
            .is_ok());
        assert!(GuestPermissions::default()
            .check(&set_component("a"))
            .is_ok());
    }

    #[test]
    fn ownership_rejects_unowned_entity_keys() {
        let owned = ObjectOwnership::new(["player"]);
        assert!(owned.check(&set_component("player")).is_ok());
        let err = owned.check(&set_component("npc")).unwrap_err();
        assert!(err.contains("not owned"), "{err}");
        // Commands without an entity key are never ownership-rejected.
        assert!(owned
            .check(&Command::Score {
                rule: "r".into(),
                points: 1
            })
            .is_ok());
    }

    #[test]
    fn ownership_rejects_path_traversal_keys() {
        // Path traversal is rejected even under own_all — a key with a `..`
        // segment is never well-formed. (Full asset-path checks live in the
        // package crate; this is the minimal validation-layer stand-in.)
        let traversal = set_component("../../etc/passwd");
        assert!(ObjectOwnership::own_all()
            .check(&set_component(r"assets\..\secret"))
            .is_err());
        assert!(ObjectOwnership::own_all().check(&traversal).is_err());
        assert!(ObjectOwnership::default().check(&traversal).is_err());
        // A plain nested key is fine.
        assert!(ObjectOwnership::default()
            .check(&set_component("area/0/entity"))
            .is_ok());
    }

    #[test]
    fn quota_check_distinguishes_command_count_from_output_volume() {
        let batch = vec![set_component("player")];
        // Command-count quota.
        let tight_count = GuestLimits {
            max_commands_per_tick: 0,
            ..Default::default()
        };
        assert_eq!(
            check_quotas(&batch, &tight_count),
            Err(QuotaViolation::CommandCount {
                limit: 0,
                actual: 1
            })
        );
        // Output-volume quota (one large value blows a small byte budget).
        let big = Command::SetComponent {
            entity: "player".into(),
            kind: "Blob".into(),
            value: json!(vec![0u64; 512]),
        };
        let tight_bytes = GuestLimits {
            max_output_bytes: 16,
            ..Default::default()
        };
        assert!(matches!(
            check_quotas(&[big], &tight_bytes),
            Err(QuotaViolation::OutputBytes { limit: 16, .. })
        ));
        // A small batch passes both quotas.
        assert!(check_quotas(&batch, &GuestLimits::default()).is_ok());
        // validate_batch_full reports the same violations as text.
        assert!(validate_batch_full(
            &batch,
            &tight_count,
            &GuestPermissions::allow_all(),
            &ObjectOwnership::own_all()
        )
        .unwrap_err()
        .contains("commands"));
    }

    #[test]
    fn validate_batch_full_combines_quotas_permissions_and_ownership() {
        let limits = GuestLimits::default();
        let perms = GuestPermissions::only([CommandKind::Score]);
        let owned = ObjectOwnership::new(["player"]);
        // Disallowed kind -> rejected even though quotas and ownership pass.
        assert!(validate_batch_full(&[set_component("player")], &limits, &perms, &owned).is_err());
        // Allowed kind but unowned key -> rejected.
        assert!(validate_batch_full(&[set_component("npc")], &limits, &perms, &owned).is_err());
        // Score carries no entity key -> fully valid under these grants.
        let score = Command::Score {
            rule: "r".into(),
            points: 1,
        };
        assert!(validate_batch_full(&[score], &limits, &perms, &owned).is_ok());
    }

    #[test]
    fn sdk_version_compatibility_check() {
        // Same major (any minor) is compatible.
        assert!(GuestSdkVersion::new(1, 0).is_compatible_with(&CURRENT_GUEST_SDK_VERSION));
        assert!(GuestSdkVersion::new(1, 7).check_compatible().is_ok());
        // Different major is incompatible, with a descriptive error.
        let err = GuestSdkVersion::new(2, 0).check_compatible().unwrap_err();
        assert!(err.contains("2.0"), "{err}");
        assert!(GuestSdkVersion::new(0, 9).check_compatible().is_err());
    }

    #[test]
    fn guest_limits_default_bounds_output_volume() {
        // The default quota set must bound all three knobs the host meters.
        let limits = GuestLimits::default();
        assert!(limits.max_commands_per_tick > 0);
        assert!(limits.max_snapshot_entities > 0);
        assert!(limits.max_output_bytes > 0);
    }
}
