//! Portable gameplay SDK shared by native and WASM builds.
//!
//! Per the plan: "Read one bounded snapshot, process events and return one
//! command batch per tick. Keep simulation and validation in the host."
//! This crate must not require Bevy or either execution host — only serde.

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
    Score {
        rule: String,
        points: i64,
    },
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
}

impl Default for GuestLimits {
    fn default() -> Self {
        Self {
            max_commands_per_tick: 1024,
            max_snapshot_entities: 4096,
        }
    }
}

/// Validate a command batch against host limits. Returns Err when the batch
/// exceeds a limit; the host drops the batch and records a budget miss.
pub fn validate_batch(batch: &[Command], limits: &GuestLimits) -> Result<(), String> {
    if batch.len() as u32 > limits.max_commands_per_tick {
        return Err(format!(
            "command batch of {} exceeds limit {}",
            batch.len(),
            limits.max_commands_per_tick
        ));
    }
    Ok(())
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
        let events = vec![Event::Spawned {
            key: "npc".into(),
        }];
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
}