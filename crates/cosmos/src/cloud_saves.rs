//! Phase 6 slice — *Cloud Saves & Sync*.
//!
//! Cloud save points are versioned: every sync records an immutable
//! [`SaveRevision`], and an offline edit declares the revision it was based
//! on. When the head has moved on (another device synced in the meantime),
//! the edit becomes a recoverable [`Conflict`] that retains base, local and
//! remote — nothing is silently dropped. A resolution API then picks or
//! merges, producing a new head revision.
//!
//! Acceptance criterion (PLAN.md, phase 6): *two offline edits produce a
//! recoverable conflict rather than silent loss*.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// An immutable saved revision of one save point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveRevision {
    /// Monotonic revision number assigned by the store, starting at 1.
    pub revision: u64,
    /// Which device/agent wrote this revision.
    pub origin: String,
    /// The serialized save payload.
    pub data: serde_json::Value,
}

/// A conflict between an offline edit and a head that moved on. All three
/// revisions are retained in the store's history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conflict {
    /// The revision the local edit was based on.
    pub base: SaveRevision,
    /// The offline edit submitted by the device (recorded as a revision).
    pub local: SaveRevision,
    /// The revision the head had moved to (recorded as a revision).
    pub remote: SaveRevision,
}

/// How to resolve a pending [`Conflict`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Resolution {
    /// Take the local edit's payload.
    KeepLocal,
    /// Keep the server head's payload.
    KeepRemote,
    /// Take an explicitly merged payload (e.g. a field-wise merge computed
    /// client-side from base/local/remote).
    Merge(serde_json::Value),
}

/// What [`SaveStore::sync_offline_edit`] did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SyncOutcome {
    /// The edit applied on top of the head as revision `revision`
    /// (fast-forward).
    Applied {
        /// The revision number the edit became.
        revision: u64,
    },
    /// The edit was based on a superseded revision: base, local and remote
    /// are all recorded as a [`Conflict`]; nothing is lost.
    Conflict {
        /// The recorded conflict.
        conflict: Box<Conflict>,
    },
}

/// Errors from the save store.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SaveError {
    /// The base revision named by the edit does not exist.
    #[error("unknown base revision {0}")]
    UnknownBase(u64),
    /// A resolution was requested but no conflict is pending.
    #[error("no conflict is pending")]
    NoConflict,
}

/// A cloud save point: the full revision history of one save, with
/// offline-edit conflict detection.
///
/// Every sync records a revision; an edit based on a superseded revision
/// becomes a recoverable [`Conflict`] instead of silently overwriting the
/// head. History is never trimmed here — revisions are immutable records.
#[derive(Debug, Default)]
pub struct SaveStore {
    /// All revisions ever recorded, keyed by revision number.
    revisions: BTreeMap<u64, SaveRevision>,
    /// The current head revision number; `0` means "no history yet".
    head: u64,
    /// The pending conflict, if a sync produced one.
    conflict: Option<Conflict>,
}

impl SaveStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// The current head revision, if the store has any history.
    pub fn head(&self) -> Option<&SaveRevision> {
        if self.head == 0 {
            None
        } else {
            self.revisions.get(&self.head)
        }
    }

    /// The full revision history, oldest first. Nothing is ever dropped.
    pub fn history(&self) -> impl Iterator<Item = &SaveRevision> {
        self.revisions.values()
    }

    /// The pending conflict, if a sync produced one.
    pub fn conflict(&self) -> Option<&Conflict> {
        self.conflict.as_ref()
    }

    /// Sync an offline edit.
    ///
    /// The edit declares the `base_revision` it was made from:
    ///
    /// - empty store: `base_revision` must be `0`; the edit becomes revision
    ///   1 ([`SyncOutcome::Applied`]);
    /// - the base *is* the head: the edit applies on top (fast-forward);
    /// - the base is an older revision (the head moved on): the edit is
    ///   recorded and a [`Conflict`] is raised, retaining base, local and
    ///   remote;
    /// - the base does not exist: [`SaveError::UnknownBase`].
    pub fn sync_offline_edit(
        &mut self,
        base_revision: u64,
        data: serde_json::Value,
        origin: impl Into<String>,
    ) -> Result<SyncOutcome, SaveError> {
        if self.revisions.is_empty() {
            if base_revision != 0 {
                return Err(SaveError::UnknownBase(base_revision));
            }
            self.insert_revision(1, data, origin.into());
            self.head = 1;
            return Ok(SyncOutcome::Applied { revision: 1 });
        }

        let base = self
            .revisions
            .get(&base_revision)
            .cloned()
            .ok_or(SaveError::UnknownBase(base_revision))?;

        if base_revision == self.head {
            let revision = self.head + 1;
            self.insert_revision(revision, data, origin.into());
            self.head = revision;
            Ok(SyncOutcome::Applied { revision })
        } else {
            let remote = self
                .revisions
                .get(&self.head)
                .cloned()
                .expect("head revision always exists once history exists");
            let local_revision = self.next_revision();
            let local = self
                .insert_revision(local_revision, data, origin.into())
                .clone();
            self.conflict = Some(Conflict {
                base,
                local,
                remote,
            });
            Ok(SyncOutcome::Conflict {
                conflict: Box::new(self.conflict.clone().expect("conflict was just recorded")),
            })
        }
    }

    /// Resolve the pending [`Conflict`]: the chosen payload becomes a new
    /// head revision. Base, local and remote all stay in the history.
    ///
    /// Fails with [`SaveError::NoConflict`] when no conflict is pending.
    pub fn resolve(&mut self, resolution: Resolution) -> Result<&SaveRevision, SaveError> {
        let conflict = self.conflict.take().ok_or(SaveError::NoConflict)?;
        let data = match resolution {
            Resolution::KeepLocal => conflict.local.data,
            Resolution::KeepRemote => conflict.remote.data,
            Resolution::Merge(merged) => merged,
        };
        let revision = self.next_revision();
        self.insert_revision(revision, data, "resolved");
        self.head = revision;
        Ok(self
            .revisions
            .get(&revision)
            .expect("resolution revision was just recorded"))
    }

    /// The next free revision number.
    fn next_revision(&self) -> u64 {
        self.revisions.keys().next_back().map_or(1, |key| key + 1)
    }

    /// Record a revision without moving the head (the caller decides).
    fn insert_revision(
        &mut self,
        revision: u64,
        data: serde_json::Value,
        origin: impl Into<String>,
    ) -> &SaveRevision {
        self.revisions.insert(
            revision,
            SaveRevision {
                revision,
                origin: origin.into(),
                data,
            },
        );
        self.revisions
            .get(&revision)
            .expect("revision was just inserted")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Acceptance criterion: *two offline edits produce a recoverable
    /// conflict rather than silent loss* — sync detects the conflict and
    /// records both versions plus the base; resolution picks/merges; nothing
    /// is silently dropped.
    #[test]
    fn two_offline_edits_produce_a_recoverable_conflict() {
        let mut store = SaveStore::new();

        // Establish the base save (revision 1).
        let outcome = store
            .sync_offline_edit(0, json!({ "coins": 5 }), "server")
            .unwrap();
        assert_eq!(outcome, SyncOutcome::Applied { revision: 1 });

        // Device A takes an offline edit based on revision 1...
        let a_edit = json!({ "coins": 10 });
        // ...while device B's sync (based on the same revision 1) lands
        // first and moves the head to revision 2.
        let b_outcome = store
            .sync_offline_edit(1, json!({ "coins": 5, "level": 2 }), "device-b")
            .unwrap();
        assert_eq!(b_outcome, SyncOutcome::Applied { revision: 2 });

        // Now device A syncs its edit, still based on revision 1: conflict.
        let outcome = store.sync_offline_edit(1, a_edit, "device-a").unwrap();
        let SyncOutcome::Conflict { conflict } = outcome else {
            panic!("expected a conflict, got {outcome:?}");
        };
        assert_eq!(conflict.base.revision, 1);
        assert_eq!(conflict.remote.revision, 2);
        assert_eq!(conflict.local.revision, 3);
        assert_eq!(conflict.base.data, json!({ "coins": 5 }));
        assert_eq!(conflict.remote.data, json!({ "coins": 5, "level": 2 }));
        assert_eq!(conflict.local.data, json!({ "coins": 10 }));

        // The conflict is pending and the head has NOT moved.
        assert_eq!(store.conflict(), Some(&*conflict));
        assert_eq!(store.head().map(|h| h.revision), Some(2));

        // Resolve by merge: the merged payload becomes a new head revision,
        // and base/local/remote all stay in the history.
        let resolved = store
            .resolve(Resolution::Merge(json!({ "coins": 10, "level": 2 })))
            .unwrap();
        assert_eq!(resolved.revision, 4);
        assert_eq!(resolved.data, json!({ "coins": 10, "level": 2 }));
        assert_eq!(resolved.origin, "resolved");
        assert_eq!(store.head().map(|h| h.revision), Some(4));
        assert!(store.conflict().is_none());

        // Nothing was silently dropped: all four revisions are retained.
        let history: Vec<u64> = store.history().map(|r| r.revision).collect();
        assert_eq!(history, vec![1, 2, 3, 4]);
    }

    /// Syncing on top of the current head fast-forwards; the conflict path
    /// is only for superseded bases.
    #[test]
    fn sync_on_head_fast_forwards() {
        let mut store = SaveStore::new();
        store
            .sync_offline_edit(0, json!({ "coins": 1 }), "a")
            .unwrap();
        let outcome = store
            .sync_offline_edit(1, json!({ "coins": 2 }), "a")
            .unwrap();
        assert_eq!(outcome, SyncOutcome::Applied { revision: 2 });
        assert!(store.conflict().is_none());
        assert_eq!(store.head().unwrap().data, json!({ "coins": 2 }));
    }

    /// KeepLocal / KeepRemote resolutions take the chosen payload; the
    /// rejected side stays in history.
    #[test]
    fn keep_local_and_keep_remote_resolutions() {
        let mut store = SaveStore::new();
        store
            .sync_offline_edit(0, json!({ "v": "base" }), "base")
            .unwrap();
        store
            .sync_offline_edit(1, json!({ "v": "remote" }), "remote")
            .unwrap();
        store
            .sync_offline_edit(1, json!({ "v": "local" }), "local")
            .unwrap();

        let resolved = store.resolve(Resolution::KeepLocal).unwrap();
        assert_eq!(resolved.data, json!({ "v": "local" }));
        assert_eq!(resolved.origin, "resolved");

        // Same setup again, but keep the remote side this time.
        let mut store = SaveStore::new();
        store
            .sync_offline_edit(0, json!({ "v": "base" }), "base")
            .unwrap();
        store
            .sync_offline_edit(1, json!({ "v": "remote" }), "remote")
            .unwrap();
        store
            .sync_offline_edit(1, json!({ "v": "local" }), "local")
            .unwrap();
        let resolved = store.resolve(Resolution::KeepRemote).unwrap();
        assert_eq!(resolved.data, json!({ "v": "remote" }));

        // All three original revisions are still in the history.
        let history: Vec<&str> = store.history().map(|r| r.origin.as_str()).collect();
        assert_eq!(history, vec!["base", "remote", "local", "resolved"]);
    }

    /// Edge cases: unknown bases, resolving without a conflict.
    #[test]
    fn unknown_base_and_resolution_without_conflict() {
        let mut store = SaveStore::new();
        assert_eq!(
            store.sync_offline_edit(7, json!(null), "a"),
            Err(SaveError::UnknownBase(7))
        );
        assert_eq!(
            store.resolve(Resolution::KeepLocal),
            Err(SaveError::NoConflict)
        );

        store.sync_offline_edit(0, json!({}), "a").unwrap();
        assert_eq!(
            store.sync_offline_edit(2, json!(null), "a"),
            Err(SaveError::UnknownBase(2))
        );
    }
}
