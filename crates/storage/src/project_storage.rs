//! Machine-local Studio storage configuration and inventory sync.
//!
//! Local, NFS and SMB targets use an existing filesystem directory (mount the
//! share before syncing). Cloud targets use an existing named `rclone config`
//! remote. Arcana never reads the rclone configuration or stores credentials.
//! Only inventory-listed originals are transferred; no scenes, inventory
//! records or other project files are copied or deleted. Use a distinct prefix
//! per project to keep remote originals separate.

use std::{
    env, fs, io,
    path::{Component, Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

use crate::{
    pull_records, push_records, validate_asset_inventory, AssetRecord, Digest, ObjectMeta,
    ObjectStore, RemoteStore, StorageError, SyncError, SyncReport,
};

const OBJECTS: &str = "objects/sha256";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStorageBackend {
    Local,
    Nfs,
    Smb,
    S3,
    R2,
    Aws,
    Dropbox,
    Rclone,
}

impl ProjectStorageBackend {
    fn is_filesystem(self) -> bool {
        matches!(self, Self::Local | Self::Nfs | Self::Smb)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectStorageSettings {
    pub backend: ProjectStorageBackend,
    /// An absolute directory for filesystem targets; an rclone remote name
    /// (without its trailing colon) for cloud targets.
    pub location: String,
    /// Slash-separated relative folders. S3/R2/AWS require a bucket as the
    /// first component; all other backends allow an empty prefix.
    #[serde(default)]
    pub prefix: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectStorageError {
    #[error("invalid project storage settings: {0}")]
    Invalid(&'static str),
    #[error("cannot access project storage: {0}")]
    Io(#[from] io::Error),
    #[error("cannot decode project storage settings: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Inventory(#[from] StorageError),
}

impl ProjectStorageSettings {
    /// Check non-secret configuration syntax without connecting to the target.
    pub fn validate(&self) -> Result<(), ProjectStorageError> {
        if self.backend.is_filesystem() {
            let path = Path::new(&self.location);
            if !path.is_absolute()
                || self.location.chars().any(char::is_control)
                || path.components().any(|part| part == Component::ParentDir)
            {
                return Err(ProjectStorageError::Invalid(
                    "location must be an absolute directory path without parent traversal",
                ));
            }
        } else if self.location.is_empty()
            || self.location.len() > 128
            || !self.location.as_bytes()[0].is_ascii_alphanumeric()
            || !self
                .location
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b' '))
            || self.location.ends_with(' ')
        {
            return Err(ProjectStorageError::Invalid(
                "location must be a configured rclone remote name, not a URL or credentials",
            ));
        }

        let bucket_required = matches!(
            self.backend,
            ProjectStorageBackend::S3 | ProjectStorageBackend::R2 | ProjectStorageBackend::Aws
        );
        if (bucket_required && self.prefix.is_empty())
            || (!self.prefix.is_empty() && !self.prefix.split('/').all(valid_component))
            || self.prefix.len() > 1024
        {
            return Err(ProjectStorageError::Invalid(if bucket_required {
                "prefix must be bucket or bucket/folder with safe relative path components"
            } else {
                "prefix must contain only safe relative path components"
            }));
        }
        Ok(())
    }
}

fn valid_component(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 255
        && part != "."
        && part != ".."
        && !part.starts_with(' ')
        && !part.ends_with([' ', '.'])
        && part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b' '))
        && !matches!(
            part.split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase()
                .as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

/// Load a project's settings from the user's machine-local configuration.
pub fn load(project_root: &Path) -> Result<Option<ProjectStorageSettings>, ProjectStorageError> {
    load_at(project_root, &config_home()?)
}

/// Save settings keyed by the project's canonical path, outside the project.
pub fn save(
    project_root: &Path,
    settings: &ProjectStorageSettings,
) -> Result<(), ProjectStorageError> {
    save_at(project_root, &config_home()?, settings)
}

fn load_at(
    project_root: &Path,
    config_home: &Path,
) -> Result<Option<ProjectStorageSettings>, ProjectStorageError> {
    let path = settings_path(project_root, config_home)?;
    match file_exists(&path)? {
        true => {
            let settings: ProjectStorageSettings = serde_json::from_slice(&fs::read(path)?)?;
            settings.validate()?;
            Ok(Some(settings))
        }
        false => Ok(None),
    }
}

fn save_at(
    project_root: &Path,
    config_home: &Path,
    settings: &ProjectStorageSettings,
) -> Result<(), ProjectStorageError> {
    settings.validate()?;
    let path = settings_path(project_root, config_home)?;
    let parent = path.parent().expect("settings filename has a parent");
    file_exists(&path)?;
    fs::create_dir_all(parent)?;
    let temp = Scratch::new(parent)?;
    let staged = temp.0.join("settings.json");
    fs::write(&staged, serde_json::to_vec_pretty(settings)?)?;
    fs::rename(staged, path)?;
    Ok(())
}

fn config_home() -> Result<PathBuf, ProjectStorageError> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    #[cfg(windows)]
    let home = absolute("APPDATA").or_else(|| absolute("USERPROFILE").map(|p| p.join(".config")));
    #[cfg(not(windows))]
    let home = absolute("XDG_CONFIG_HOME").or_else(|| absolute("HOME").map(|p| p.join(".config")));
    home.ok_or(ProjectStorageError::Invalid(
        "no user configuration directory",
    ))
}

fn settings_path(project_root: &Path, config_home: &Path) -> Result<PathBuf, ProjectStorageError> {
    let project = root_dir(project_root)?;
    // Resolve existing ancestors before creating anything, even if the
    // configured home points through a symlink or does not exist yet.
    let mut ancestor = config_home;
    let mut missing = Vec::new();
    let mut home = loop {
        match fs::canonicalize(ancestor) {
            Ok(path) => break root_dir(&path)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                missing.push(ancestor.file_name().ok_or(err)?);
                ancestor = ancestor.parent().expect("a filename has a parent");
            }
            Err(err) => return Err(err.into()),
        }
    };
    for part in missing.into_iter().rev() {
        home.push(part);
    }
    let directory = safe_path(&home, Path::new("arcana/studio/project-storage"), false)?;
    if directory.starts_with(&project) {
        return Err(ProjectStorageError::Invalid(
            "the user settings directory is inside this project",
        ));
    }
    let key = Digest::of(project.as_os_str().as_encoded_bytes());
    Ok(directory.join(format!("{key}.json")))
}

/// Upload verified asset originals declared in the inventory. Blocks on I/O.
pub fn push(
    project_root: &Path,
    settings: &ProjectStorageSettings,
    records: &[AssetRecord],
) -> Result<SyncReport, ProjectStorageError> {
    transfer(project_root, settings, records, true, Path::new("rclone"))
}

/// Download and verify missing originals into the project. Blocks on I/O.
pub fn pull(
    project_root: &Path,
    settings: &ProjectStorageSettings,
    records: &[AssetRecord],
) -> Result<SyncReport, ProjectStorageError> {
    transfer(project_root, settings, records, false, Path::new("rclone"))
}

/// Upload from an original store managed by the caller rather than the
/// project's `objects/sha256` directory.
pub fn push_from(
    local: &dyn ObjectStore,
    settings: &ProjectStorageSettings,
    records: &[AssetRecord],
) -> Result<SyncReport, ProjectStorageError> {
    let remote = remote_store(settings, None, Path::new("rclone"))?;
    validate_asset_inventory(records)?;
    Ok(push_records(local, remote.as_ref(), records))
}

/// Download to an original store managed by the caller rather than the
/// project's `objects/sha256` directory.
pub fn pull_into(
    local: &dyn ObjectStore,
    settings: &ProjectStorageSettings,
    records: &[AssetRecord],
) -> Result<SyncReport, ProjectStorageError> {
    let remote = remote_store(settings, None, Path::new("rclone"))?;
    validate_asset_inventory(records)?;
    Ok(pull_records(local, remote.as_ref(), records))
}

fn transfer(
    project_root: &Path,
    settings: &ProjectStorageSettings,
    records: &[AssetRecord],
    upload: bool,
    rclone_program: &Path,
) -> Result<SyncReport, ProjectStorageError> {
    validate_asset_inventory(records)?;
    let local = DirectoryStore {
        root: root_dir(project_root)?,
        prefix: PathBuf::new(),
        flat_compatibility: true,
    };
    let remote = remote_store(settings, Some(&local.root), rclone_program)?;
    Ok(if upload {
        push_records(&local, remote.as_ref(), records)
    } else {
        pull_records(&local, remote.as_ref(), records)
    })
}

fn remote_store(
    settings: &ProjectStorageSettings,
    project_root: Option<&Path>,
    rclone_program: &Path,
) -> Result<Box<dyn RemoteStore>, ProjectStorageError> {
    settings.validate()?;
    if settings.backend.is_filesystem() {
        let root = root_dir(Path::new(&settings.location))?;
        let prefix = PathBuf::from(&settings.prefix);
        let target = safe_path(&root, &prefix, false)?.join(OBJECTS);
        if project_root.is_some_and(|project_root| {
            let source = project_root.join(OBJECTS);
            target.starts_with(&source) || source.starts_with(&target)
        }) {
            return Err(ProjectStorageError::Invalid(
                "the destination object store overlaps the project object store",
            ));
        }
        Ok(Box::new(DirectoryStore {
            root,
            prefix,
            flat_compatibility: false,
        }))
    } else {
        Ok(Box::new(RcloneStore {
            program: rclone_program.to_path_buf(),
            base: if settings.prefix.is_empty() {
                format!("{}:", settings.location)
            } else {
                format!("{}:{}/", settings.location, settings.prefix)
            },
        }))
    }
}

fn root_dir(path: &Path) -> io::Result<PathBuf> {
    let root = fs::canonicalize(path)?;
    if !root.is_dir() {
        return Err(io::Error::other("storage root is not a directory"));
    }
    Ok(root)
}

/// Refuse links and special files under the selected root. Paths consist of
/// validated components, but the check here also covers filesystem aliases
/// through preexisting directory entries.
fn safe_path(root: &Path, relative: &Path, file: bool) -> io::Result<PathBuf> {
    let mut path = root.to_path_buf();
    let mut parts = relative.components().peekable();
    while let Some(Component::Normal(part)) = parts.peek().copied() {
        parts.next();
        path.push(part);
        if file && parts.peek().is_none() {
            file_exists(&path)?;
        } else {
            match fs::symlink_metadata(&path) {
                Ok(meta) if !meta.is_dir() => {
                    return Err(io::Error::other("storage path is not a real directory"));
                }
                Ok(_) => (),
                Err(err) if err.kind() == io::ErrorKind::NotFound => (),
                Err(err) => return Err(err),
            }
        }
    }
    if parts.next().is_some() {
        return Err(io::Error::other(
            "storage path contains an unsafe component",
        ));
    }
    Ok(path)
}

fn file_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(io::Error::other("storage path is not a regular file")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn object_path(digest: &Digest, sharded: bool) -> Result<String, StorageError> {
    if !Digest::is_valid_hex(&digest.0) {
        return Err(StorageError::InvalidAssetRecord(
            "invalid object digest".into(),
        ));
    }
    Ok(if sharded {
        format!("{OBJECTS}/{}/{digest}", &digest.0[..2])
    } else {
        format!("{OBJECTS}/{digest}")
    })
}

struct DirectoryStore {
    root: PathBuf,
    prefix: PathBuf,
    flat_compatibility: bool,
}

impl DirectoryStore {
    fn path(&self, digest: &Digest) -> Result<PathBuf, StorageError> {
        // Walk the prefix as well, on every operation. A previously missing
        // target prefix may have been created since configuration.
        let rel = self.prefix.join(object_path(digest, true)?);
        let path = safe_path(&self.root, &rel, true)?;
        if self.flat_compatibility && !file_exists(&path)? {
            let fallback = safe_path(&self.root, Path::new(&object_path(digest, false)?), true)?;
            if file_exists(&fallback)? {
                return Ok(fallback);
            }
        }
        Ok(path)
    }

    fn read(&self, digest: &Digest) -> Result<Vec<u8>, StorageError> {
        let path = self.path(digest)?;
        let bytes = fs::read(&path).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                StorageError::NotFound(digest.to_string())
            } else {
                err.into()
            }
        })?;
        let actual = Digest::of(&bytes);
        if actual != *digest {
            return Err(StorageError::DigestMismatch {
                path: path.display().to_string(),
                expected: digest.to_string(),
                actual: actual.to_string(),
            });
        }
        Ok(bytes)
    }

    fn write(&self, digest: &Digest, bytes: &[u8]) -> Result<(), StorageError> {
        let path = self.path(digest)?;
        if file_exists(&path)? {
            self.read(digest)?;
            return Ok(());
        }
        let parent = path.parent().expect("object path has a parent");
        fs::create_dir_all(parent)?;
        let temp = Scratch::new(parent)?;
        let staged = temp.0.join("object");
        fs::write(&staged, bytes)?;
        if file_exists(&path)? {
            self.read(digest)?;
            return Ok(());
        }
        // Another Arcana process publishing this key can only have staged
        // identical bytes. Rename works on mounted filesystems that do not
        // support Unix hard links.
        fs::rename(staged, path)?;
        Ok(())
    }
}

impl ObjectStore for DirectoryStore {
    fn put(&self, bytes: &[u8], _content_type: Option<&str>) -> Result<Digest, StorageError> {
        let digest = Digest::of(bytes);
        self.write(&digest, bytes)?;
        Ok(digest)
    }

    fn get(&self, digest: &Digest) -> Result<Vec<u8>, StorageError> {
        self.read(digest)
    }

    fn contains(&self, digest: &Digest) -> bool {
        // On I/O failure, route through get so sync reports the real error
        // rather than attempting a replacement download.
        self.path(digest)
            .and_then(|path| Ok(file_exists(&path)?))
            .unwrap_or(true)
    }

    fn meta(&self, digest: &Digest) -> Result<ObjectMeta, StorageError> {
        let bytes = self.read(digest)?;
        Ok(ObjectMeta {
            digest: digest.clone(),
            byte_count: bytes.len() as u64,
            content_type: None,
        })
    }
}

impl RemoteStore for DirectoryStore {
    fn put(&self, digest: &Digest, bytes: &[u8]) -> Result<(), SyncError> {
        self.write(digest, bytes).map_err(Into::into)
    }

    fn get(&self, digest: &Digest) -> Result<Vec<u8>, SyncError> {
        self.read(digest).map_err(Into::into)
    }

    fn contains(&self, digest: &Digest) -> bool {
        self.probe(digest).unwrap_or(false)
    }

    fn probe(&self, digest: &Digest) -> Result<bool, SyncError> {
        Ok(file_exists(&self.path(digest)?).map_err(StorageError::from)?)
    }
}

struct RcloneStore {
    program: PathBuf,
    base: String,
}

impl RcloneStore {
    fn key(&self, digest: &Digest) -> Result<String, SyncError> {
        Ok(format!("{}{}", self.base, object_path(digest, true)?))
    }

    fn command(&self, verb: &str) -> Command {
        let mut command = Command::new(&self.program);
        command.args([verb, "--contimeout", "10s", "--timeout", "30s"]);
        // Provider errors can include signed URLs or other secrets. Never
        // propagate raw subprocess diagnostics to Studio or project logs.
        command.stdin(Stdio::null()).stderr(Stdio::null());
        command
    }

    fn output(mut command: Command) -> Result<Output, SyncError> {
        command.output().map_err(|err| {
            SyncError::Transport(if err.kind() == io::ErrorKind::NotFound {
                "rclone executable was not found on PATH".into()
            } else {
                format!("could not launch rclone: {err}")
            })
        })
    }

    fn checked(output: Output, digest: &Digest) -> Result<Vec<u8>, SyncError> {
        match output.status.code() {
            Some(0) => Ok(output.stdout),
            Some(3 | 4) => Err(SyncError::NotFound(digest.to_string())),
            _ => Err(SyncError::Transport(format!(
                "rclone transfer failed ({}); check your named remote and permissions",
                output.status
            ))),
        }
    }

    fn stat(&self, digest: &Digest) -> Result<Option<u64>, SyncError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Entry {
            is_dir: bool,
            size: i64,
        }
        let mut command = self.command("lsjson");
        command.args(["--stat", "--", &self.key(digest)?]);
        match Self::checked(Self::output(command)?, digest) {
            Ok(bytes) => {
                let entry: Option<Entry> = serde_json::from_slice(&bytes)
                    .map_err(|_| SyncError::Transport("invalid rclone stat response".into()))?;
                // Bucket backends can present missing keys as empty directories.
                match entry {
                    Some(entry) if !entry.is_dir => u64::try_from(entry.size)
                        .map(Some)
                        .map_err(|_| SyncError::Transport("invalid rclone object size".into())),
                    _ => Ok(None),
                }
            }
            Err(SyncError::NotFound(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }
}

impl RemoteStore for RcloneStore {
    fn put(&self, digest: &Digest, bytes: &[u8]) -> Result<(), SyncError> {
        let temp = Scratch::new(&env::temp_dir()).map_err(StorageError::from)?;
        let staged = temp.0.join("object");
        fs::write(&staged, bytes).map_err(StorageError::from)?;
        let mut command = self.command("copyto");
        command
            .args(["--immutable", "--checksum", "--"])
            .arg(staged)
            .arg(self.key(digest)?);
        Self::checked(Self::output(command)?, digest)?;
        Ok(())
    }

    fn get(&self, digest: &Digest) -> Result<Vec<u8>, SyncError> {
        let size = self
            .stat(digest)?
            .ok_or_else(|| SyncError::NotFound(digest.to_string()))?;
        self.get_sized(digest, size)
    }

    fn contains(&self, digest: &Digest) -> bool {
        self.probe(digest).unwrap_or(false)
    }

    fn probe(&self, digest: &Digest) -> Result<bool, SyncError> {
        self.stat(digest).map(|size| size.is_some())
    }

    fn get_sized(&self, digest: &Digest, byte_count: u64) -> Result<Vec<u8>, SyncError> {
        let size = self
            .stat(digest)?
            .ok_or_else(|| SyncError::NotFound(digest.to_string()))?;
        if size != byte_count {
            return Err(SyncError::Transport(format!(
                "byte count mismatch: expected {byte_count}, got {size}"
            )));
        }
        // An extra byte detects a file which grew since stat rather than
        // silently accepting a valid prefix of a larger object.
        let limit = i64::try_from(size)
            .ok()
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| SyncError::Transport("remote object is too large".into()))?;
        let mut command = self.command("cat");
        command.args(["--count", &limit.to_string(), "--", &self.key(digest)?]);
        Self::checked(Self::output(command)?, digest)
    }
}

/// A private staging directory on the same filesystem as its destination.
struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        for _ in 0..100 {
            let next = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".arcana-storage-{}-{next}", std::process::id()));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::other(
            "could not allocate storage staging directory",
        ))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("object"));
        let _ = fs::remove_file(self.0.join("settings.json"));
        let _ = fs::remove_dir(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(root: &Path, name: &str) -> PathBuf {
        let path = root.join(name);
        fs::create_dir(&path).unwrap();
        path
    }

    fn settings(backend: ProjectStorageBackend, location: &Path) -> ProjectStorageSettings {
        ProjectStorageSettings {
            backend,
            location: location.to_str().unwrap().into(),
            prefix: "test/project 1".into(),
        }
    }

    fn record(bytes: &[u8]) -> AssetRecord {
        AssetRecord {
            id: "prop.model".into(),
            record_path: "assets/prop.model.asset.json".into(),
            digest: Digest::of(bytes),
            content_type: "model/gltf-binary".into(),
            byte_count: bytes.len() as u64,
            rights: "original".into(),
            source_scope: Default::default(),
            import: Default::default(),
            dependencies: Vec::new(),
        }
    }

    fn seed(project: &Path, record: &AssetRecord, bytes: &[u8], sharded: bool) -> PathBuf {
        let file = project.join(object_path(&record.digest, sharded).unwrap());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, bytes).unwrap();
        file
    }

    #[test]
    fn settings_are_machine_local_and_project_keyed() {
        let temp = Scratch::new(&env::temp_dir()).unwrap();
        let config = temp.0.join("new/config");
        let a = dir(&temp.0, "project-a");
        let b = dir(&temp.0, "project-b");
        let storage = settings(ProjectStorageBackend::Dropbox, Path::new("my remote"));

        assert_eq!(load_at(&a, &config).unwrap(), None);
        save_at(&a, &config, &storage).unwrap();
        assert_eq!(load_at(&a, &config).unwrap(), Some(storage.clone()));
        assert_eq!(load_at(&b, &config).unwrap(), None);
        assert!(fs::read_dir(&a).unwrap().next().is_none());
        assert!(save_at(&a, &a.join("not-created"), &storage).is_err());
        assert!(!a.join("not-created").exists());

        let changed = ProjectStorageSettings {
            prefix: String::new(),
            ..storage
        };
        save_at(&a, &config, &changed).unwrap();
        assert_eq!(load_at(&a, &config).unwrap(), Some(changed));
    }

    #[test]
    fn rejects_invalid_settings_without_connecting() {
        let local = settings(ProjectStorageBackend::Smb, Path::new("relative"));
        assert!(local.validate().is_err());
        let cloud = settings(ProjectStorageBackend::S3, Path::new("provider"));
        assert!(cloud.validate().is_ok());
        for bad in ["", ".", "..", "a/../b", "/a", "a//b", "a\\b", "a:b", "a,N"] {
            assert!(
                ProjectStorageSettings {
                    prefix: bad.into(),
                    ..cloud.clone()
                }
                .validate()
                .is_err(),
                "{bad}"
            );
        }
        for bad in [
            "https://example.test",
            "s3:my-remote",
            ":s3",
            "name,token=x",
            "--config",
        ] {
            assert!(
                ProjectStorageSettings {
                    location: bad.into(),
                    ..cloud.clone()
                }
                .validate()
                .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn filesystem_backends_upload_verify_and_pull_inventory_only() {
        let temp = Scratch::new(&env::temp_dir()).unwrap();
        let source = dir(&temp.0, "source");
        let dest = dir(&temp.0, "destination");
        let bytes = b"tracked asset";
        let record = record(bytes);
        let records = std::slice::from_ref(&record);
        let original = seed(&source, &record, bytes, false);
        fs::write(source.join("scene.json"), b"not an original").unwrap();

        for (backend, name) in [
            (ProjectStorageBackend::Local, "local"),
            (ProjectStorageBackend::Nfs, "nfs"),
            (ProjectStorageBackend::Smb, "smb"),
        ] {
            let root = dir(&temp.0, name);
            let config = settings(backend, &root);
            let key = object_path(&record.digest, true).unwrap();
            let remote = root.join(&config.prefix).join(&key);
            let report = push(&source, &config, records).unwrap();
            assert!(report.success(), "{report:?}");
            assert_eq!(report.uploaded, [record.digest.clone()]);
            assert!(!root.join(&config.prefix).join("scene.json").exists());
            assert_eq!(fs::read(&remote).unwrap(), bytes);
            assert_eq!(
                push(&source, &config, records).unwrap().verified,
                [record.digest.clone()]
            );
            assert_eq!(
                pull(&dest, &config, records).unwrap().downloaded,
                [record.digest.clone()]
            );
            assert_eq!(fs::read(dest.join(&key)).unwrap(), bytes);
            fs::remove_file(dest.join(key)).unwrap();

            fs::write(&remote, b"corrupted").unwrap();
            let report = pull(&dest, &config, records).unwrap();
            assert!(!report.success(), "{report:?}");
            assert!(report.downloaded.is_empty());
            assert_eq!(fs::read(&original).unwrap(), bytes);
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_filesystem_aliases_and_tampered_originals() {
        use std::os::unix::fs::symlink;

        let temp = Scratch::new(&env::temp_dir()).unwrap();
        let project = dir(&temp.0, "project");
        let target = dir(&temp.0, "target");
        let outside = dir(&temp.0, "outside");
        let bytes = b"original";
        let record = record(bytes);
        let records = std::slice::from_ref(&record);
        let source = seed(&project, &record, b"not original", true);
        let config = settings(ProjectStorageBackend::Local, &target);
        assert!(!push(&project, &config, records).unwrap().success());
        assert!(fs::read_dir(&target).unwrap().next().is_none());
        fs::write(source, bytes).unwrap();

        symlink(&outside, target.join("test")).unwrap();
        assert!(push(&project, &config, records).is_err());
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        symlink(&project, temp.0.join("config-link")).unwrap();
        assert!(save_at(&project, &temp.0.join("config-link"), &config).is_err());
        assert!(!project.join("arcana").exists());

        let overlap = ProjectStorageSettings {
            prefix: String::new(),
            ..settings(ProjectStorageBackend::Local, &project)
        };
        assert!(push(&project, &overlap, records).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rclone_protocol_roundtrips_offline_and_redacts_failures() {
        use std::os::unix::fs::PermissionsExt;

        let temp = Scratch::new(&env::temp_dir()).unwrap();
        let source = dir(&temp.0, "source");
        let dest = dir(&temp.0, "destination");
        let program = temp.0.join("rclone");
        fs::write(
            &program,
            r#"#!/bin/sh
set -eu
root="${0%/*}"
verb="$1"
[ "$2 $3 $4 $5" = '--contimeout 10s --timeout 30s' ]
shift 5
case "$verb" in
  lsjson) [ "$1" = --stat ]; shift ;;
  copyto) [ "$1 $2" = '--immutable --checksum' ]; shift 2 ;;
  cat) [ "$1" = --count ]; count="$2"; shift 2 ;;
  *) exit 1 ;;
esac
[ "$1" = -- ]
shift
case "$verb" in
  copyto) input="$1"; key="$2" ;;
  *) key="$1" ;;
esac
case "$key" in
  'my remote:bucket/test project/objects/sha256/'*) ;;
  *) exit 1 ;;
esac
object="$root/cloud/${key#*:}"
if [ -e "$root/fail" ]; then
  echo "secret-signed-url" >&2
  exit 1
fi
case "$verb" in
  lsjson)
    [ -f "$object" ] || exit 4
    printf '{"IsDir":false,"Size":%s}\n' "$(wc -c < "$object")"
    ;;
  copyto)
    mkdir -p "${object%/*}"
    cp "$input" "$object"
    ;;
  cat)
    head -c "$count" "$object"
    ;;
esac
"#,
        )
        .unwrap();
        let mut permissions = fs::metadata(&program).unwrap().permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&program, permissions).unwrap();

        let bytes = b"rclone asset original";
        let record = record(bytes);
        let records = std::slice::from_ref(&record);
        seed(&source, &record, bytes, true);
        let config = ProjectStorageSettings {
            backend: ProjectStorageBackend::R2,
            location: "my remote".into(),
            prefix: "bucket/test project".into(),
        };
        let report = transfer(&source, &config, records, true, &program).unwrap();
        assert!(report.success(), "{report:?}");
        assert_eq!(report.uploaded, [record.digest.clone()]);
        let report = transfer(&source, &config, records, true, &program).unwrap();
        assert_eq!(report.verified, [record.digest.clone()]);
        let report = transfer(&dest, &config, records, false, &program).unwrap();
        assert_eq!(report.downloaded, [record.digest.clone()]);
        let object = dest.join(object_path(&record.digest, true).unwrap());
        assert_eq!(fs::read(&object).unwrap(), bytes);

        fs::remove_file(&object).unwrap();
        fs::write(temp.0.join("fail"), b"fail").unwrap();
        let report = transfer(&dest, &config, records, false, &program).unwrap();
        assert!(!report.success());
        assert!(!report.failures[0].message.contains("secret-signed-url"));
        assert!(!object.exists());
        // Scratch normally cleans Arcana files only; remove test fixture files
        // regardless of which transfer verb last ran.
        fs::remove_dir_all(&temp.0).unwrap();
    }
}
