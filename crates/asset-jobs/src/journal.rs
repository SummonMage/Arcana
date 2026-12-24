use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{Error, JobId, Record, MAX_RESULT_BYTES};

const MAX_RECORD_BYTES: u64 = 32 * 1024;

pub(super) struct Journal(PathBuf);

impl Journal {
    pub(super) fn open(project_root: &Path, state_root: &Path) -> io::Result<Self> {
        let project_root = project_root.canonicalize()?;
        let state_root = state_root.canonicalize()?;
        if !project_root.is_dir()
            || state_root.starts_with(&project_root)
            || project_root.starts_with(&state_root)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "asset job state must be disjoint from the checkout",
            ));
        }
        private_directory(&fs::symlink_metadata(&state_root)?)?;

        let scope = Sha256::digest(project_root.as_os_str().as_encoded_bytes());
        let dir = state_root.join(format!("asset-jobs-v1-{scope:x}"));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => sync_directory(&state_root)?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        private_directory(&fs::symlink_metadata(&dir)?)?;
        Ok(Self(dir))
    }

    pub(super) fn lock(&self) -> io::Result<File> {
        let path = self.0.join("journal.lock");
        let mut opts = options();
        let file = match opts.read(true).write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                private_file(&fs::symlink_metadata(&path)?)?;
                options().read(true).write(true).open(path)?
            }
            Err(error) => return Err(error),
        };
        file.lock()?;
        Ok(file)
    }

    pub(super) fn read(&self, id: JobId) -> Result<Record, Error> {
        let path = self.0.join(format!("{id}.json"));
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(Error::Missing),
            Err(error) => return Err(error.into()),
        };
        private_file(&metadata)?;
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_RECORD_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return Err(
                io::Error::new(io::ErrorKind::InvalidData, "asset job record too large").into(),
            );
        }
        // Never return deserializer messages, which can embed part of a record.
        let job: Record = serde_json::from_slice(&bytes).map_err(|_| invalid_record())?;
        if job.review.id != id
            || job.provider_key.is_nil()
            || job.review.request.validate().is_err()
            || !(1..=MAX_RESULT_BYTES).contains(&job.review.estimate.max_result_bytes)
        {
            return Err(invalid_record().into());
        }
        Ok(job)
    }

    pub(super) fn save(&self, job: &Record) -> io::Result<()> {
        let path = self.0.join(format!("{}.json", job.review.id));
        let temp = self.0.join(format!(".{}.tmp", JobId::new_v4()));
        let bytes = serde_json::to_vec(job).map_err(|_| invalid_record())?;
        let mut file = options().write(true).create_new(true).open(&temp)?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)?;
            sync_directory(&self.0)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
}

fn invalid_record() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid asset job record")
}

fn private_directory(metadata: &fs::Metadata) -> io::Result<()> {
    if !metadata.is_dir() || !private_mode(metadata) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "asset job state requires a private directory",
        ));
    }
    Ok(())
}

fn private_file(metadata: &fs::Metadata) -> io::Result<()> {
    if !metadata.is_file() || !private_mode(metadata) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "asset job journal requires a private regular file",
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn private_mode(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o077 == 0
}

#[cfg(not(unix))]
fn private_mode(_: &fs::Metadata) -> bool {
    // The host is responsible for supplying a state root with private ACLs.
    true
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
