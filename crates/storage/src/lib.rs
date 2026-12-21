//! Object storage interface for projects and assets.
//!
//! Content-addressed by SHA-256, matching the plan's durable object store
//! (`<data>/arcana/projects/<id>/objects/sha256/`). Adapters (local disk,
//! S3-compatible, Cosmos) implement [`ObjectStore`]; the rest of the
//! workspace only sees this trait plus [`ArcanaStorage`] helpers.

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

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
    /// Free-form import settings.
    #[serde(default)]
    pub import: serde_json::Map<String, serde_json::Value>,
}

impl AssetRecord {
    /// Verify a record against bytes in a store.
    pub fn verify(&self, store: &dyn ObjectStore) -> Result<(), StorageError> {
        let bytes = store.get(&self.digest)?;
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
}
