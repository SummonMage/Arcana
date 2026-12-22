//! Object storage interface for projects and assets.
//!
//! Content-addressed by SHA-256, matching the plan's durable object store
//! (`<data>/arcana/projects/<id>/objects/sha256/`). Adapters (local disk,
//! S3-compatible, Cosmos) implement [`ObjectStore`]; the rest of the
//! workspace only sees this trait plus [`ArcanaStorage`] helpers.

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

pub mod project_storage;
pub mod sync;

pub use sync::{
    pull_missing, pull_records, push_missing, push_records, RemoteStore, SyncError, SyncFailure,
    SyncReport, SyncStage,
};

/// SHA-256 digest of an object's bytes, lowercase hex.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Digest(pub String);

impl Digest {
    /// Compute the digest of `bytes`.
    pub fn of(bytes: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let out = hasher.finalize();
        let mut hex = String::with_capacity(64);
        for b in out.iter() {
            use std::fmt::Write;
            let _ = write!(hex, "{b:02x}");
        }
        Self(hex)
    }

    /// Validate that a string is a 64-char lowercase hex SHA-256.
    pub fn is_valid_hex(s: &str) -> bool {
        s.len() == 64
            && s.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    }
}

impl std::fmt::Display for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Errors from storage operations.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("object not found: {0}")]
    NotFound(String),
    #[error("digest mismatch for {path}: expected {expected}, got {actual}")]
    DigestMismatch {
        path: String,
        expected: String,
        actual: String,
    },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid asset record: {0}")]
    InvalidAssetRecord(String),
}

/// Metadata recorded per stored object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectMeta {
    pub digest: Digest,
    pub byte_count: u64,
    pub content_type: Option<String>,
}

/// Content-addressed object storage.
///
/// Objects are immutable: `put` never overwrites a different byte string for
/// the same digest. `get` verifies the digest before returning bytes.
pub trait ObjectStore: Send + Sync {
    /// Store bytes; returns the digest. Idempotent for identical content.
    fn put(&self, bytes: &[u8], content_type: Option<&str>) -> Result<Digest, StorageError>;

    /// Fetch bytes by digest, verifying content.
    fn get(&self, digest: &Digest) -> Result<Vec<u8>, StorageError>;

    /// Whether an object exists locally without reading it.
    fn contains(&self, digest: &Digest) -> bool;

    /// Metadata for an object.
    fn meta(&self, digest: &Digest) -> Result<ObjectMeta, StorageError>;
}

/// Rights scope separating the **shipped bytes** of an asset from the
/// redistribution of its **editable source** (PLAN "Release requirements"
/// box 87: "Distinguish shipping an asset inside a game from redistributing
/// its editable source").
///
/// This lives on [`AssetRecord`] rather than on `publish::PermissionRecord`
/// because the distinction is a property of the asset's own bytes and their
/// terms: the record already carries the `rights` grant text, the digest and
/// the import settings, and the export/publish layers consult the record
/// directly when deciding what may ship. `PermissionRecord` tracks per-kind
/// grants (model weights, provider terms, fonts, ...), which is a different
/// axis — one kind of grant can cover many assets whose byte/source scopes
/// differ.
///
/// A `.blend` whose vendor terms forbid sharing the project file is
/// [`RightsScope::ShipOnly`] (the exported bytes ship, the source stays in
/// the repo); a font whose file may be shared but whose embedding needs a
/// separate grant is [`RightsScope::SourceOnly`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RightsScope {
    /// The record's bytes may ship inside a game, and any tracked editable
    /// source may be redistributed alongside them.
    #[default]
    ShipAndSource,
    /// The record's bytes may ship, but the editable source may not be
    /// redistributed (it stays in the repo).
    ShipOnly,
    /// The editable source may be redistributed, but the record's shipped
    /// bytes are restricted (they stay in the repo).
    SourceOnly,
}

impl RightsScope {
    /// Whether the bytes described by this scope may ship in a package.
    pub fn ships_bytes(&self) -> bool {
        !matches!(self, RightsScope::SourceOnly)
    }

    /// Whether an editable source tracked for this scope may be redistributed.
    ///
    /// True for [`RightsScope::ShipAndSource`] and [`RightsScope::SourceOnly`]
    /// (the source is shareable); false only for [`RightsScope::ShipOnly`],
    /// where the source stays in the repo.
    pub fn redistributes_source(&self) -> bool {
        !matches!(self, RightsScope::ShipOnly)
    }

    /// `true` for [`RightsScope::ShipAndSource`], used as the serde default
    /// so records written before this field existed keep deserializing.
    pub fn is_default(&self) -> bool {
        matches!(self, RightsScope::ShipAndSource)
    }
}

/// A tracked asset record: stable ID, logical path, digest and rights metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetRecord {
    /// Stable project-unique asset ID, e.g. `vehicles/car`.
    pub id: String,
    /// Logical path within the project, e.g. `assets/vehicles/car.asset.json`.
    pub record_path: String,
    /// Content type of the original bytes, e.g. `model/gltf-binary`.
    pub content_type: String,
    /// SHA-256 of the original bytes.
    pub digest: Digest,
    pub byte_count: u64,
    /// Rights/licensing metadata, e.g. `CC0-1.0` or `original`.
    pub rights: String,
    /// Rights scope separating shipped bytes from editable-source
    /// redistribution (PLAN box 87). Defaults to [`RightsScope::ShipAndSource`]
    /// so records written before this field existed keep deserializing.
    #[serde(default, skip_serializing_if = "RightsScope::is_default")]
    pub source_scope: RightsScope,
    /// Free-form import settings.
    #[serde(default)]
    pub import: serde_json::Map<String, serde_json::Value>,
    /// Stable IDs of other original assets needed to import this asset.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<String>,
}

/// Creator-provided metadata for importing an original asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetImport {
    pub id: String,
    pub content_type: String,
    pub rights: String,
    #[serde(default)]
    pub source_scope: RightsScope,
    #[serde(default)]
    pub import: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub dependencies: Vec<String>,
}

/// Validate a complete inventory before fetching its originals.
pub fn validate_asset_inventory(records: &[AssetRecord]) -> Result<(), StorageError> {
    let mut by_id = std::collections::HashSet::new();
    for record in records {
        if record.id.is_empty() || !by_id.insert(record.id.as_str()) {
            return Err(StorageError::InvalidAssetRecord(format!(
                "empty or duplicate asset ID {:?}",
                record.id
            )));
        }
        if !Digest::is_valid_hex(&record.digest.0) {
            return Err(StorageError::InvalidAssetRecord(format!(
                "{} has an invalid SHA-256 digest",
                record.id
            )));
        }
    }
    for record in records {
        let mut unique = std::collections::HashSet::new();
        for dependency in &record.dependencies {
            if dependency == &record.id
                || !by_id.contains(dependency.as_str())
                || !unique.insert(dependency.as_str())
            {
                return Err(StorageError::InvalidAssetRecord(format!(
                    "{} has an invalid, missing, or repeated dependency {:?}",
                    record.id, dependency
                )));
            }
        }
    }
    Ok(())
}

impl AssetRecord {
    /// Verify a record against bytes in a store.
    pub fn verify(&self, store: &dyn ObjectStore) -> Result<(), StorageError> {
        let bytes = store.get(&self.digest)?;
        let actual = Digest::of(&bytes);
        if actual != self.digest {
            return Err(StorageError::DigestMismatch {
                path: self.record_path.clone(),
                expected: self.digest.to_string(),
                actual: actual.to_string(),
            });
        }
        if bytes.len() as u64 != self.byte_count {
            return Err(StorageError::DigestMismatch {
                path: self.record_path.clone(),
                expected: self.byte_count.to_string(),
                actual: bytes.len().to_string(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_deterministic() {
        let a = Digest::of(b"hello");
        let b = Digest::of(b"hello");
        assert_eq!(a, b);
        assert!(Digest::is_valid_hex(&a.0));
        assert!(!Digest::is_valid_hex(&a.0.to_uppercase()));
    }

    #[test]
    fn rights_scope_separates_shipped_bytes_from_editable_source() {
        // ShipOnly: the bytes ship, the editable source does not redistribute.
        let ship_only = RightsScope::ShipOnly;
        assert!(ship_only.ships_bytes());
        assert!(!ship_only.redistributes_source());

        // SourceOnly: the editable source redistributes, the shipped bytes do not.
        let source_only = RightsScope::SourceOnly;
        assert!(!source_only.ships_bytes());
        assert!(source_only.redistributes_source());

        // ShipAndSource: both ship and source redistribute.
        let both = RightsScope::ShipAndSource;
        assert!(both.ships_bytes());
        assert!(both.redistributes_source());

        // The default scope ships both, and is reported as default.
        assert_eq!(RightsScope::default(), RightsScope::ShipAndSource);
        assert!(RightsScope::ShipAndSource.is_default());
        assert!(!RightsScope::ShipOnly.is_default());
        assert!(!RightsScope::SourceOnly.is_default());
    }

    #[test]
    fn asset_record_source_scope_defaults_and_round_trips() {
        // An asset can be shippable while its editable source is NOT
        // redistributable (ShipOnly), and vice versa (SourceOnly).
        let ship_only = RightsScope::ShipOnly;
        assert!(ship_only.ships_bytes());
        assert!(!ship_only.redistributes_source());

        let source_only = RightsScope::SourceOnly;
        assert!(!source_only.ships_bytes());
        assert!(source_only.redistributes_source());

        // A record omitting `source_scope` deserializes to the default scope.
        let json = serde_json::json!({
            "id": "vehicles/car",
            "record_path": "assets/vehicles/car.asset.json",
            "content_type": "model/gltf-binary",
            "digest": Digest::of(b"car").to_string(),
            "byte_count": 3u64,
            "rights": "CC0-1.0",
            "import": {},
        });
        let record: AssetRecord = serde_json::from_value(json).expect("deserialize");
        assert_eq!(record.source_scope, RightsScope::ShipAndSource);

        // The default scope is skipped on serialization (no noise in records).
        let serialized = serde_json::to_value(&record).expect("serialize");
        assert!(serialized.get("source_scope").is_none());

        // A non-default scope is persisted and round-trips.
        let mut restricted = record.clone();
        restricted.source_scope = RightsScope::ShipOnly;
        let serialized = serde_json::to_value(&restricted).expect("serialize");
        assert_eq!(
            serialized.get("source_scope").and_then(|v| v.as_str()),
            Some("ShipOnly")
        );
        let back: AssetRecord = serde_json::from_value(serialized).expect("round trip");
        assert_eq!(back.source_scope, RightsScope::ShipOnly);
    }
}
