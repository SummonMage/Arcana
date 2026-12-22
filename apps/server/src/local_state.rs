//! Single-process local state; never point two servers at the same directory.

use crate::scoring::ScoringService;
use arcana_publish::PublishingService;
use serde::{Deserialize, Serialize};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};

const SCHEMA: u32 = 1;
const SNAPSHOT: &str = "state.json";
const TEMP: &str = "state.json.tmp";
const LOCK: &str = "state.lock";

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Registries {
    pub publishing: PublishingService,
    pub scoring: ScoringService,
}

impl Registries {
    pub fn snapshot(&self) -> Self {
        Self {
            publishing: self.publishing.clone(),
            scoring: self.scoring.snapshot(),
        }
    }
}

#[derive(Deserialize)]
struct Snapshot {
    schema: u32,
    registries: Registries,
}

#[derive(Serialize)]
struct SnapshotRef<'a> {
    schema: u32,
    registries: &'a Registries,
}

pub(crate) struct StateFile {
    directory: PathBuf,
    #[cfg(unix)]
    dir_handle: File,
    // Held for the life of AppState; do not unlink this file on shutdown.
    _lock: File,
}

impl StateFile {
    pub fn open(directory: &Path) -> io::Result<(Self, Registries)> {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(directory)?;
        let metadata = fs::symlink_metadata(directory)?;
        if !metadata.is_dir() {
            return Err(io::Error::other("state directory must not be a symlink"));
        }
        check_private(&metadata)?;
        let directory = directory.canonicalize()?;
        #[cfg(unix)]
        let dir_handle = File::open(&directory)?;

        let lock_path = directory.join(LOCK);
        let lock = match open_existing(&lock_path)? {
            Some(file) => file,
            None => private_file(&lock_path)?,
        };
        lock.try_lock()?;

        // A previous process may have been killed before renaming its staged
        // snapshot. Do not recover uncommitted data from this file.
        remove_temp(&directory.join(TEMP))?;
        let registries = match open_existing(&directory.join(SNAPSHOT))? {
            Some(file) => {
                let snapshot: Snapshot = serde_json::from_reader(BufReader::new(file))?;
                if snapshot.schema != SCHEMA {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        format!("unsupported local state schema {}", snapshot.schema),
                    ));
                }
                snapshot.registries
            }
            None => Registries::default(),
        };
        // Persist the state directory's own entry before accepting mutations.
        #[cfg(unix)]
        for parent in directory.ancestors().skip(1) {
            File::open(parent)?.sync_all()?;
        }
        Ok((
            Self {
                directory,
                #[cfg(unix)]
                dir_handle,
                _lock: lock,
            },
            registries,
        ))
    }

    /// Replace the snapshot atomically. On ordinary write errors the old
    /// snapshot survives. A sync error *after* rename is indeterminate, so
    /// the caller must stop serving state until restart.
    pub fn commit(&self, registries: &Registries) -> Result<(), CommitError> {
        let temp = self.directory.join(TEMP);
        let mut file = private_file(&temp).map_err(CommitError::Unchanged)?;
        let result = (|| -> io::Result<()> {
            serde_json::to_writer(
                &mut file,
                &SnapshotRef {
                    schema: SCHEMA,
                    registries,
                },
            )?;
            file.flush()?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, self.directory.join(SNAPSHOT))
        })();
        if let Err(err) = result {
            let _ = fs::remove_file(&temp);
            return Err(CommitError::Unchanged(err));
        }
        #[cfg(unix)]
        self.dir_handle
            .sync_all()
            .map_err(CommitError::Indeterminate)?;
        Ok(())
    }
}

pub(crate) enum CommitError {
    Unchanged(io::Error),
    #[cfg(unix)]
    Indeterminate(io::Error),
}

fn open_existing(path: &Path) -> io::Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            check_private(&metadata)?;
            Ok(Some(OpenOptions::new().read(true).write(true).open(path)?))
        }
        Ok(_) => Err(io::Error::other("state path must be a regular file")),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn check_private(_metadata: &fs::Metadata) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if _metadata.mode() & 0o077 != 0 {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "state directory and files must not grant group or other access",
            ));
        }
    }
    Ok(())
}

fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn remove_temp(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}
