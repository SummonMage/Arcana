//! Local durable object storage adapter backed by a directory tree.
//!
//! [`LocalStore`] implements [`ObjectStore`] from `arcana-storage` with the
//! plan's content-addressed layout:
//!
//! ```text
//! <root>/objects/sha256/<first2>/<digest>
//! ```
//!
//! where `<first2>` is the first two hex characters of the digest, keeping
//! directories small. Writes are atomic (temp file in the target directory
//! plus `rename`), and `put` is idempotent: an object that already exists is
//! never rewritten. Content type is recorded in a sibling sidecar file
//! `<digest>.meta.json`; [`LocalStore::meta`] falls back to facts derived
//! from the object itself when the sidecar is missing.
//!
//! [`ProjectLayout`] maps a project checkout root and a platform data root to
//! the paths the plan describes (see the "Creator-owned game repository" and
//! "Local data outside the checkout" sections of `PLAN.md`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use arcana_storage::{AssetImport, AssetRecord, Digest, ObjectMeta, ObjectStore, StorageError};

pub mod archive;
pub mod backup;
pub mod git;
pub mod s3;

pub use arcana_storage::sync::{RemoteStore, SyncError, SyncFailure, SyncReport, SyncStage};

/// A content-addressed object store backed by a local directory.
///
/// Objects are immutable: `put` never overwrites an existing object. `get`
/// recomputes the SHA-256 of the stored bytes and reports
/// [`StorageError::DigestMismatch`] when they disagree with the digest.
#[derive(Debug, Clone)]
pub struct LocalStore {
    root: PathBuf,
}

impl LocalStore {
    /// Create a store rooted at `root`.
    ///
    /// The directory (and shard directories) are created lazily on first
    /// write; [`LocalStore::new`] never touches the filesystem.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The root directory of this store.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The object file path for `digest`:
    /// `<root>/objects/sha256/<first2>/<digest>`.
    ///
    /// Digests that are not 64-char lowercase hex are placed directly under
    /// `<root>/objects/sha256/` (they simply never exist there).
    pub fn object_path(&self, digest: &Digest) -> PathBuf {
        let base = self.store_dir();
        if Digest::is_valid_hex(&digest.0) {
            base.join(&digest.0[..2]).join(&digest.0)
        } else {
            base.join(&digest.0)
        }
    }

    /// The sidecar metadata file path for `digest`: the object path with the
    /// file name replaced by `<digest>.meta.json`.
    pub fn meta_path(&self, digest: &Digest) -> PathBuf {
        let mut path = self.object_path(digest);
        path.set_file_name(format!("{}.meta.json", digest.0));
        path
    }

    /// `<root>/objects/sha256/`.
    fn store_dir(&self) -> PathBuf {
        self.root.join("objects").join("sha256")
    }

    /// The object path for a syntactically valid digest, or `None` otherwise.
    fn validated_path(&self, digest: &Digest) -> Option<PathBuf> {
        if Digest::is_valid_hex(&digest.0) {
            Some(self.object_path(digest))
        } else {
            None
        }
    }
}

impl ObjectStore for LocalStore {
    fn put(&self, bytes: &[u8], content_type: Option<&str>) -> Result<Digest, StorageError> {
        let digest = Digest::of(bytes);

        // Idempotent: never rewrite an object that is already present.
        let object = self.object_path(&digest);
        if let Some(parent) = object.parent() {
            if object.is_file() {
                // Presence alone cannot prove an earlier write is still intact.
                self.get(&digest)?;
            } else {
                write_atomic(parent, &digest.0, bytes)?;
            }
        }

        // Record content type in the sidecar; never overwrite an existing one.
        let meta_file = self.meta_path(&digest);
        if let Some(parent) = meta_file.parent() {
            if !meta_file.is_file() {
                let meta = ObjectMeta {
                    digest: digest.clone(),
                    byte_count: bytes.len() as u64,
                    content_type: content_type.map(str::to_owned),
                };
                let sidecar_name = format!("{}.meta.json", digest.0);
                write_atomic(parent, &sidecar_name, &serde_json::to_vec_pretty(&meta)?)?;
            }
        }

        Ok(digest)
    }

    fn get(&self, digest: &Digest) -> Result<Vec<u8>, StorageError> {
        let path = self
            .validated_path(digest)
            .filter(|p| p.is_file())
            .ok_or_else(|| StorageError::NotFound(digest.0.clone()))?;
        let bytes = fs::read(&path)?;
        let actual = Digest::of(&bytes);
        if &actual != digest {
            return Err(StorageError::DigestMismatch {
                path: path.display().to_string(),
                expected: digest.0.clone(),
                actual: actual.0,
            });
        }
        Ok(bytes)
    }

    fn contains(&self, digest: &Digest) -> bool {
        self.validated_path(digest).is_some_and(|p| p.is_file())
    }

    fn meta(&self, digest: &Digest) -> Result<ObjectMeta, StorageError> {
        let path = self
            .validated_path(digest)
            .filter(|p| p.is_file())
            .ok_or_else(|| StorageError::NotFound(digest.0.clone()))?;

        let meta_file = self.meta_path(digest);
        if meta_file.is_file() {
            if let Ok(raw) = fs::read(&meta_file) {
                if let Ok(meta) = serde_json::from_slice::<ObjectMeta>(&raw) {
                    if meta.digest == *digest {
                        return Ok(meta);
                    }
                }
            }
        }

        // Fallback: derive metadata from the object itself.
        Ok(ObjectMeta {
            digest: digest.clone(),
            byte_count: fs::metadata(&path)?.len(),
            content_type: None,
        })
    }
}

/// Write `bytes` to `dir/file_name` atomically via a temp file plus rename.
///
/// The temp file is created in the same directory (so the rename stays on one
/// filesystem), removed if the rename fails, and unique per process to avoid
/// collisions between concurrent writers.
fn write_atomic(dir: &Path, file_name: &str, bytes: &[u8]) -> Result<(), StorageError> {
    fs::create_dir_all(dir)?;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp_name = format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let tmp = dir.join(tmp_name);
    fs::write(&tmp, bytes)?;
    match fs::rename(&tmp, dir.join(file_name)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(StorageError::Io(e))
        }
    }
}

/// Maps a project checkout root and a platform data root to the paths the
/// plan describes.
///
/// ```text
/// <project root>/arcana.toml
/// <project root>/scenes/
/// <project root>/prefabs/
/// <project root>/assets/
/// <project root>/generated/
/// <project root>/metadata/objects.json
/// <project root>/metadata/asset_records.json
/// <project root>/metadata/inference/
/// <data root>/arcana/projects/<id>/objects/sha256/
/// ```
///
/// The roots describe roles, not literal paths (see "Local data outside the
/// checkout" in `PLAN.md`); callers pass platform-specific directories.
#[derive(Debug, Clone)]
pub struct ProjectLayout {
    project_root: PathBuf,
    data_root: PathBuf,
    project_id: String,
}

impl ProjectLayout {
    /// Create a layout for the project with ID `project_id`, checked out at
    /// `project_root`, with durable data under `data_root`.
    pub fn new(
        project_root: impl Into<PathBuf>,
        data_root: impl Into<PathBuf>,
        project_id: impl Into<String>,
    ) -> Self {
        Self {
            project_root: project_root.into(),
            data_root: data_root.into(),
            project_id: project_id.into(),
        }
    }

    /// The project checkout root.
    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    /// The platform data root (`<data>` in the plan).
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    /// The project ID used in data paths.
    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    /// `<project root>/arcana.toml` — project ID, format and engine versions, entry scene.
    pub fn arcana_toml(&self) -> PathBuf {
        self.project_root.join("arcana.toml")
    }

    /// `<project root>/scenes/` — editable worlds referencing stable asset IDs.
    pub fn scenes_dir(&self) -> PathBuf {
        self.project_root.join("scenes")
    }

    /// `<project root>/prefabs/` — reusable entity and component definitions.
    pub fn prefabs_dir(&self) -> PathBuf {
        self.project_root.join("prefabs")
    }

    /// `<project root>/assets/` — tracked asset records, e.g. `vehicles/car.asset.json`.
    pub fn assets_dir(&self) -> PathBuf {
        self.project_root.join("assets")
    }

    /// `<project root>/generated/` — generated project state.
    pub fn generated_dir(&self) -> PathBuf {
        self.project_root.join("generated")
    }

    /// `<project root>/metadata/objects.json` — the object index.
    pub fn objects_json(&self) -> PathBuf {
        self.project_root.join("metadata").join("objects.json")
    }

    /// `<project root>/metadata/asset_records.json` — tracked asset records.
    pub fn asset_records_json(&self) -> PathBuf {
        self.project_root
            .join("metadata")
            .join("asset_records.json")
    }

    /// `<project root>/metadata/inference/` — inference task state.
    pub fn inference_dir(&self) -> PathBuf {
        self.project_root.join("metadata").join("inference")
    }

    /// `<data root>/arcana/projects/<id>/objects/sha256/` — durable originals
    /// and accepted AI outputs.
    pub fn object_store_dir(&self) -> PathBuf {
        self.data_root
            .join("arcana")
            .join("projects")
            .join(&self.project_id)
            .join("objects")
            .join("sha256")
    }

    /// A [`LocalStore`] whose objects land in [`Self::object_store_dir`].
    pub fn local_store(&self) -> LocalStore {
        LocalStore::new(self.object_store_dir())
    }

    /// Store original bytes outside the checkout and atomically write the
    /// tracked `assets/<id>.asset.json` record. Reimporting the same ID
    /// replaces its record, retaining older objects for historical revisions.
    pub fn import_asset(
        &self,
        input: AssetImport,
        bytes: &[u8],
    ) -> Result<AssetRecord, StorageError> {
        if !is_asset_id(&input.id)
            || input.content_type.trim().is_empty()
            || input.rights.trim().is_empty()
        {
            return Err(StorageError::InvalidAssetRecord(
                "a safe asset ID, content type, and rights are required".into(),
            ));
        }
        let mut unique = std::collections::HashSet::new();
        for dependency in &input.dependencies {
            if !is_asset_id(dependency) || dependency == &input.id || !unique.insert(dependency) {
                return Err(StorageError::InvalidAssetRecord(format!(
                    "invalid or repeated dependency {dependency:?}"
                )));
            }
        }
        let record_path = format!("assets/{}.asset.json", input.id);
        let path = self.project_root.join(&record_path);
        let parent = path.parent().expect("asset path has a parent");
        let mut directory = self.project_root.clone();
        for component in Path::new(&record_path)
            .parent()
            .expect("relative asset path has a parent")
            .components()
        {
            directory.push(component);
            reject_symlink(&directory)?;
        }
        reject_symlink(&path)?;
        let digest = self.local_store().put(bytes, Some(&input.content_type))?;
        let record = AssetRecord {
            id: input.id,
            record_path,
            content_type: input.content_type,
            digest,
            byte_count: bytes.len() as u64,
            rights: input.rights,
            source_scope: input.source_scope,
            import: input.import,
            dependencies: input.dependencies,
        };
        let mut json = serde_json::to_vec_pretty(&record)?;
        json.push(b'\n');
        write_atomic(
            parent,
            path.file_name()
                .and_then(|name| name.to_str())
                .expect("asset filename is UTF-8"),
            &json,
        )?;
        Ok(record)
    }

    /// Create the project-side directories and the durable object store
    /// directory. Missing parents are created as needed.
    pub fn ensure_dirs(&self) -> Result<(), StorageError> {
        for dir in [
            self.scenes_dir(),
            self.prefabs_dir(),
            self.assets_dir(),
            self.generated_dir(),
            self.inference_dir(),
            self.object_store_dir(),
        ] {
            fs::create_dir_all(&dir)?;
        }
        Ok(())
    }
}

fn is_asset_id(id: &str) -> bool {
    id.split('/').all(|segment| {
        !segment.is_empty()
            && !matches!(segment, "." | "..")
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    })
}

fn reject_symlink(path: &Path) -> Result<(), StorageError> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_symlink() => Err(StorageError::InvalidAssetRecord(format!(
            "asset path must not traverse a symbolic link: {}",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_path_shards_by_first_two_hex_chars() {
        let store = LocalStore::new("/data");
        let digest = Digest::of(b"payload");
        assert!(Digest::is_valid_hex(&digest.0));

        let expected = PathBuf::from("/data/objects/sha256")
            .join(&digest.0[..2])
            .join(&digest.0);
        assert_eq!(store.object_path(&digest), expected);
        assert_eq!(
            store.meta_path(&digest).file_name().unwrap(),
            Path::new(&format!("{}.meta.json", digest.0))
        );
        assert_eq!(
            store.meta_path(&digest).parent().unwrap(),
            expected.parent().unwrap()
        );

        // Invalid digests never shard; they simply land somewhere nonexistent.
        let bogus = Digest("zz".to_string());
        assert_eq!(
            store.object_path(&bogus),
            PathBuf::from("/data/objects/sha256/zz")
        );
    }

    #[test]
    fn write_atomic_creates_dirs_and_leaves_no_temp_files() {
        let dir = std::env::temp_dir().join(format!(
            "arcana-write-atomic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let nested = dir.join("a").join("b");
        write_atomic(&nested, "file.bin", b"hello").unwrap();
        assert_eq!(fs::read(nested.join("file.bin")).unwrap(), b"hello");
        let entries: Vec<_> = fs::read_dir(&nested).unwrap().collect();
        assert_eq!(entries.len(), 1, "temp file must be renamed away");
        fs::remove_dir_all(&dir).ok();
    }
}
