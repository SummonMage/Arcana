//! Sync between a local object store and a remote endpoint.
//!
//! The plan keeps the sync interface here ("Object store interface,
//! verification and sync") so every remote — S3-compatible, NAS mirror,
//! Cosmos or a test fake — implements the same small trait and the same
//! report types describe the outcome. Adapters provide the transport; the
//! algorithms in this module stay independent of it.

use std::collections::{BTreeMap, HashSet};

use crate::{AssetRecord, Digest, ObjectStore, StorageError};

/// A remote object endpoint addressed by digest.
///
/// Implementations must be safe to share across threads. Digests are the
/// only addressing scheme: a remote never sees project paths.
pub trait RemoteStore: Send + Sync {
    /// Upload `bytes` under `digest`. Implementations may be resumable, but
    /// a partial upload must never be reported as [`SyncOk`].
    ///
    /// [`SyncOk`]: SyncStage::Sync
    fn put(&self, digest: &Digest, bytes: &[u8]) -> Result<(), SyncError>;

    /// Download the object stored under `digest`.
    fn get(&self, digest: &Digest) -> Result<Vec<u8>, SyncError>;

    /// Whether the remote already holds an object for `digest`.
    fn contains(&self, digest: &Digest) -> bool;

    /// Like [`Self::contains`], but distinguish a failed probe from a miss.
    fn probe(&self, digest: &Digest) -> Result<bool, SyncError> {
        Ok(self.contains(digest))
    }

    /// Fetch an object of known size. A remote can use the size for ranged,
    /// resumable downloads. Callers still verify the content and the size.
    fn get_sized(&self, digest: &Digest, _byte_count: u64) -> Result<Vec<u8>, SyncError> {
        self.get(digest)
    }
}

/// What a sync step failed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncStage {
    /// Uploading a local object to the remote failed.
    Upload,
    /// Downloading a remote object failed.
    Download,
}

/// Why a single object transfer failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    /// The remote does not hold the object.
    #[error("object not found: {0}")]
    NotFound(String),
    /// The bytes disagree with the digest they were fetched (or stored) as.
    #[error("digest mismatch: expected {expected}, got {actual}")]
    DigestMismatch {
        /// The digest the bytes were expected to have.
        expected: String,
        /// The digest the bytes actually have.
        actual: String,
    },
    /// The transport itself failed (connection, interruption, auth, ...).
    #[error("transport error: {0}")]
    Transport(String),
}

impl From<StorageError> for SyncError {
    fn from(value: StorageError) -> Self {
        match value {
            StorageError::NotFound(digest) => SyncError::NotFound(digest),
            StorageError::DigestMismatch {
                expected, actual, ..
            } => SyncError::DigestMismatch { expected, actual },
            other => SyncError::Transport(other.to_string()),
        }
    }
}

/// One failed object transfer inside a [`SyncReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncFailure {
    /// The object the transfer was about.
    pub digest: Digest,
    /// Which direction the transfer was working in.
    pub stage: SyncStage,
    /// Human-readable reason.
    pub message: String,
}

/// The outcome of syncing a set of objects between a local store and a
/// remote. A sync only counts as successful when every requested object
/// transferred without failure — a failed transfer never yields success.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Objects that were uploaded to the remote during this sync.
    pub uploaded: Vec<Digest>,
    /// Objects that were downloaded from the remote during this sync.
    pub downloaded: Vec<Digest>,
    /// Objects that were already present on both sides and verified.
    pub verified: Vec<Digest>,
    /// Objects whose transfer failed.
    pub failures: Vec<SyncFailure>,
    /// Unique logical bytes still unverified when the run ended. Includes
    /// the full size of partially transferred objects, not just wire bytes.
    pub pending_bytes: u64,
    /// Failed objects for which the caller did not supply a size and the
    /// local store could not determine one.
    pub pending_unknown: usize,
}

impl SyncReport {
    /// True only when no object failed to transfer.
    pub fn success(&self) -> bool {
        self.failures.is_empty()
    }

    /// Record a failure.
    pub fn fail(&mut self, digest: Digest, stage: SyncStage, message: impl Into<String>) {
        self.fail_sized(digest, stage, message, None);
    }

    fn fail_sized(
        &mut self,
        digest: Digest,
        stage: SyncStage,
        message: impl Into<String>,
        size: Option<u64>,
    ) {
        if let Some(size) = size {
            self.pending_bytes = self.pending_bytes.saturating_add(size);
        } else {
            self.pending_unknown += 1;
        }
        self.failures.push(SyncFailure {
            digest,
            stage,
            message: message.into(),
        });
    }
}

/// Push every local object the remote is missing.
///
/// Objects the remote already holds are verified by digest and recorded in
/// [`SyncReport::verified`] instead of being re-uploaded. A failing upload
/// is recorded and the sync continues with the remaining objects; the report
/// as a whole then reports [`SyncReport::success`] `== false`.
pub fn push_missing(
    local: &dyn ObjectStore,
    remote: &dyn RemoteStore,
    digests: &[Digest],
) -> SyncReport {
    sync(
        local,
        remote,
        digests.iter().map(|digest| (digest, None)),
        SyncStage::Upload,
    )
}

/// Pull every remote object the local store is missing, verifying digests.
///
/// A download whose bytes disagree with the requested digest is recorded as
/// a failure and never written to the local store.
pub fn pull_missing(
    local: &dyn ObjectStore,
    remote: &dyn RemoteStore,
    digests: &[Digest],
) -> SyncReport {
    sync(
        local,
        remote,
        digests.iter().map(|digest| (digest, None)),
        SyncStage::Download,
    )
}

/// Push a revision's asset inventory, reporting pending bytes from its
/// tracked records even if the local originals are missing.
pub fn push_records(
    local: &dyn ObjectStore,
    remote: &dyn RemoteStore,
    records: &[AssetRecord],
) -> SyncReport {
    sync_records(local, remote, records, SyncStage::Upload)
}

/// Fetch a revision's asset inventory using tracked sizes for resume and
/// pending byte accounting. Records should cover the desired dependencies.
pub fn pull_records(
    local: &dyn ObjectStore,
    remote: &dyn RemoteStore,
    records: &[AssetRecord],
) -> SyncReport {
    sync_records(local, remote, records, SyncStage::Download)
}

fn sync_records(
    local: &dyn ObjectStore,
    remote: &dyn RemoteStore,
    records: &[AssetRecord],
    stage: SyncStage,
) -> SyncReport {
    let mut sizes = BTreeMap::new();
    for record in records {
        sizes
            .entry(&record.digest)
            .and_modify(|size: &mut Option<u64>| {
                if *size != Some(record.byte_count) {
                    *size = None;
                }
            })
            .or_insert(Some(record.byte_count));
    }
    let mut report = sync(
        local,
        remote,
        records.iter().filter_map(|record| {
            let size = sizes[&record.digest]?;
            Some((&record.digest, Some(size)))
        }),
        stage,
    );
    for (digest, size) in sizes {
        if size.is_none() {
            report.fail(digest.clone(), stage, "conflicting asset record sizes");
        }
    }
    report
}

fn check_bytes(bytes: &[u8], digest: &Digest, size: Option<u64>) -> Result<(), SyncError> {
    let actual = Digest::of(bytes);
    if &actual != digest {
        return Err(SyncError::DigestMismatch {
            expected: digest.to_string(),
            actual: actual.to_string(),
        });
    }
    if let Some(size) = size {
        if size != bytes.len() as u64 {
            return Err(SyncError::Transport(format!(
                "byte count mismatch: expected {size}, got {}",
                bytes.len()
            )));
        }
    }
    Ok(())
}

fn sync<'a>(
    local: &dyn ObjectStore,
    remote: &dyn RemoteStore,
    objects: impl Iterator<Item = (&'a Digest, Option<u64>)>,
    stage: SyncStage,
) -> SyncReport {
    let mut report = SyncReport::default();
    let mut seen = HashSet::new();
    for (digest, size) in objects {
        if !seen.insert(digest) {
            continue;
        }
        let mut pending = size;
        let result = (|| -> Result<(), SyncError> {
            match stage {
                SyncStage::Upload => {
                    let bytes = local.get(digest)?;
                    pending = Some(size.unwrap_or(bytes.len() as u64));
                    check_bytes(&bytes, digest, size)?;
                    if remote.probe(digest)? {
                        check_bytes(&remote.get_sized(digest, bytes.len() as u64)?, digest, size)?;
                        report.verified.push(digest.clone());
                    } else {
                        remote.put(digest, &bytes)?;
                        report.uploaded.push(digest.clone());
                    }
                }
                SyncStage::Download => {
                    if local.contains(digest) {
                        let bytes = local.get(digest)?;
                        pending = Some(size.unwrap_or(bytes.len() as u64));
                        check_bytes(&bytes, digest, size)?;
                        report.verified.push(digest.clone());
                    } else {
                        let bytes = match size {
                            Some(size) => remote.get_sized(digest, size)?,
                            None => remote.get(digest)?,
                        };
                        pending = Some(size.unwrap_or(bytes.len() as u64));
                        check_bytes(&bytes, digest, size)?;
                        let stored = local.put(&bytes, None)?;
                        if &stored != digest {
                            return Err(SyncError::DigestMismatch {
                                expected: digest.to_string(),
                                actual: stored.to_string(),
                            });
                        }
                        report.downloaded.push(digest.clone());
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            report.fail_sized(digest.clone(), stage, error.to_string(), pending);
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ObjectMeta;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// An in-memory [`ObjectStore`] so the core crate stays dependency-free.
    struct MemoryStore {
        objects: Mutex<HashMap<String, Vec<u8>>>,
    }

    impl MemoryStore {
        fn new() -> Self {
            Self {
                objects: Mutex::new(HashMap::new()),
            }
        }
    }

    impl ObjectStore for MemoryStore {
        fn put(&self, bytes: &[u8], _content_type: Option<&str>) -> Result<Digest, StorageError> {
            let digest = Digest::of(bytes);
            self.objects
                .lock()
                .unwrap()
                .insert(digest.to_string(), bytes.to_vec());
            Ok(digest)
        }
        fn get(&self, digest: &Digest) -> Result<Vec<u8>, StorageError> {
            self.objects
                .lock()
                .unwrap()
                .get(&digest.to_string())
                .cloned()
                .ok_or_else(|| StorageError::NotFound(digest.to_string()))
        }
        fn contains(&self, digest: &Digest) -> bool {
            self.objects
                .lock()
                .unwrap()
                .contains_key(&digest.to_string())
        }
        fn meta(&self, digest: &Digest) -> Result<ObjectMeta, StorageError> {
            let bytes = self.get(digest)?;
            Ok(ObjectMeta {
                digest: digest.clone(),
                byte_count: bytes.len() as u64,
                content_type: None,
            })
        }
    }

    /// A remote fake that can be told to fail specific objects.
    struct FakeRemote {
        objects: Mutex<HashMap<String, Vec<u8>>>,
        fail_puts: Mutex<Vec<String>>,
        corrupt_gets: Mutex<Vec<String>>,
    }

    impl FakeRemote {
        fn new() -> Self {
            Self {
                objects: Mutex::new(HashMap::new()),
                fail_puts: Mutex::new(Vec::new()),
                corrupt_gets: Mutex::new(Vec::new()),
            }
        }
        fn seed(&self, digest: &Digest, bytes: &[u8]) {
            self.objects
                .lock()
                .unwrap()
                .insert(digest.to_string(), bytes.to_vec());
        }
        fn fail_put(&self, digest: &Digest) {
            self.fail_puts.lock().unwrap().push(digest.to_string());
        }
        fn corrupt_get(&self, digest: &Digest) {
            self.corrupt_gets.lock().unwrap().push(digest.to_string());
        }
    }

    impl RemoteStore for FakeRemote {
        fn put(&self, digest: &Digest, bytes: &[u8]) -> Result<(), SyncError> {
            if self.fail_puts.lock().unwrap().contains(&digest.to_string()) {
                return Err(SyncError::Transport("interrupted".into()));
            }
            self.objects
                .lock()
                .unwrap()
                .insert(digest.to_string(), bytes.to_vec());
            Ok(())
        }
        fn get(&self, digest: &Digest) -> Result<Vec<u8>, SyncError> {
            let objects = self.objects.lock().unwrap();
            match objects.get(&digest.to_string()) {
                Some(bytes) => {
                    if self
                        .corrupt_gets
                        .lock()
                        .unwrap()
                        .contains(&digest.to_string())
                    {
                        return Ok(b"corrupted".to_vec());
                    }
                    Ok(bytes.clone())
                }
                None => Err(SyncError::NotFound(digest.to_string())),
            }
        }
        fn contains(&self, digest: &Digest) -> bool {
            self.objects
                .lock()
                .unwrap()
                .contains_key(&digest.to_string())
        }
    }

    #[test]
    fn push_then_pull_roundtrips() {
        let local = MemoryStore::new();
        let bytes = b"car model v2".to_vec();
        let digest = local.put(&bytes, None).unwrap();

        let remote = FakeRemote::new();
        let report = push_missing(&local, &remote, std::slice::from_ref(&digest));
        assert!(report.success());
        assert_eq!(report.uploaded, vec![digest.clone()]);

        let clean_store = MemoryStore::new();
        let report = pull_missing(&clean_store, &remote, std::slice::from_ref(&digest));
        assert!(report.success());
        assert_eq!(report.downloaded, vec![digest.clone()]);
        assert_eq!(clean_store.get(&digest).unwrap(), bytes);
    }

    #[test]
    fn failed_upload_is_never_success() {
        let local = MemoryStore::new();
        let digest = local.put(b"x", None).unwrap();

        let remote = FakeRemote::new();
        remote.fail_put(&digest);
        let report = push_missing(&local, &remote, std::slice::from_ref(&digest));
        assert!(!report.success());
        assert!(report.uploaded.is_empty());
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].stage, SyncStage::Upload);
    }

    #[test]
    fn corrupt_existing_objects_are_not_verified() {
        let local = MemoryStore::new();
        let digest = local.put(b"original", None).unwrap();
        let remote = FakeRemote::new();
        remote.seed(&digest, b"wrong");
        let push = push_missing(&local, &remote, std::slice::from_ref(&digest));
        assert!(!push.success());
        assert!(push.verified.is_empty());

        remote.seed(&digest, b"original");
        local
            .objects
            .lock()
            .unwrap()
            .insert(digest.to_string(), b"wrong".to_vec());
        let pull = pull_missing(&local, &remote, &[digest]);
        assert!(!pull.success());
        assert!(pull.verified.is_empty());
    }

    #[test]
    fn corrupt_download_fails_without_writing() {
        let bytes = b"clean machine copy".to_vec();
        let digest = Digest::of(&bytes);

        let remote = FakeRemote::new();
        remote.seed(&digest, &bytes);
        remote.corrupt_get(&digest);

        // A fresh local store that does not yet hold the object, so the pull
        // must download (and then reject the corrupted bytes).
        let local = MemoryStore::new();
        let report = pull_missing(&local, &remote, std::slice::from_ref(&digest));
        assert!(!report.success());
        assert!(report.downloaded.is_empty());
        assert!(!local.contains(&digest));
    }

    #[test]
    fn missing_object_reports_not_found() {
        let local = MemoryStore::new();
        let digest = Digest::of(b"never uploaded");
        let remote = FakeRemote::new();
        let report = pull_missing(&local, &remote, std::slice::from_ref(&digest));
        assert!(!report.success());
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].stage, SyncStage::Download);
    }
}
