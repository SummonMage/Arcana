//! Safe offline archive of a project checkout (Phase 2a of `PLAN.md`).
//!
//! A project archive is a self-contained ZIP: every file under the checkout
//! directory is written into the archive at its relative path (forward
//! slashes, `.git` directories skipped), together with an
//! `arcana-manifest.json` entry recording the SHA-256 digest and byte count
//! of every file.
//!
//! An archive is verified by re-hashing every entry against the manifest
//! before anything is extracted, so a corrupt download (a flipped byte) is
//! detected instead of silently extracted. Archives open with no object
//! store, no Git and no network: everything needed lives inside the ZIP.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use arcana_storage::Digest;

/// The name of the manifest entry inside every archive.
pub const MANIFEST_NAME: &str = "arcana-manifest.json";

/// The manifest format version written by [`create_archive`].
pub const MANIFEST_VERSION: u32 = 1;

/// Errors produced while creating, opening, verifying or extracting an
/// archive.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    /// Underlying filesystem or ZIP I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// An entry failed its integrity check (corrupt download, bad CRC, ...).
    #[error("corrupt archive entry {entry}: {message}")]
    Corrupt { entry: String, message: String },
    /// The manifest is missing, has an unsupported version, or is malformed.
    #[error("invalid manifest: {0}")]
    ManifestInvalid(String),
    /// The requested entry is not present in the archive.
    #[error("missing archive entry: {0}")]
    EntryMissing(String),
    /// An entry path is absolute or escapes the archive root (`..`).
    #[error("unsafe archive entry path: {0}")]
    UnsafeEntry(String),
}

/// One file recorded in the [`Manifest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// SHA-256 of the file's bytes, lowercase hex.
    pub digest: Digest,
    /// Size of the file in bytes.
    pub byte_count: u64,
}

/// The `arcana-manifest.json` entry inside an archive: the format version
/// plus one [`ManifestEntry`] per archived file, keyed by relative path
/// (forward slashes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Manifest format version; only [`MANIFEST_VERSION`] is supported.
    pub version: u32,
    /// Every archived file, keyed by its relative path.
    pub files: BTreeMap<String, ManifestEntry>,
}

/// Counts produced by [`create_archive`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchiveSummary {
    /// Number of files archived.
    pub file_count: usize,
    /// Total size in bytes of all archived files.
    pub total_bytes: u64,
}

/// Map a `zip` result into an [`ArchiveError`].
fn map_zip<T>(result: zip::result::ZipResult<T>) -> Result<T, ArchiveError> {
    result.map_err(|err| ArchiveError::Io(std::io::Error::from(err)))
}

/// Collect every regular file under `dir`, skipping `.git` directories.
fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), ArchiveError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            if entry.file_name() == ".git" {
                continue;
            }
            collect_files(&path, out)?;
        } else if file_type.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// Render `path` relative to `root` with forward slashes as the separator.
fn relative_name(root: &Path, path: &Path) -> Result<String, ArchiveError> {
    let rel = path.strip_prefix(root).map_err(|_| {
        ArchiveError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} is not under {}", path.display(), root.display()),
        ))
    })?;
    let mut name = String::new();
    for (index, component) in rel.components().enumerate() {
        if index > 0 {
            name.push('/');
        }
        name.push_str(&component.as_os_str().to_string_lossy());
    }
    Ok(name)
}

/// Archive every file under `checkout` into the ZIP at `zip_path`.
///
/// `.git` directories are skipped. Each file is stored at its relative path
/// (forward slashes), deflated, and recorded in an `arcana-manifest.json`
/// entry inside the archive with its SHA-256 digest and byte count. The
/// returned [`ArchiveSummary`] reports how many files were archived and
/// their total size.
pub fn create_archive(checkout: &Path, zip_path: &Path) -> Result<ArchiveSummary, ArchiveError> {
    let mut files = Vec::new();
    collect_files(checkout, &mut files)?;
    files.sort();

    let file = File::create(zip_path)?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut manifest_files = BTreeMap::new();
    let mut summary = ArchiveSummary {
        file_count: 0,
        total_bytes: 0,
    };

    for path in files {
        let bytes = fs::read(&path)?;
        let name = relative_name(checkout, &path)?;
        map_zip(writer.start_file(&name, options))?;
        writer.write_all(&bytes)?;
        manifest_files.insert(
            name,
            ManifestEntry {
                digest: Digest::of(&bytes),
                byte_count: bytes.len() as u64,
            },
        );
        summary.file_count += 1;
        summary.total_bytes += bytes.len() as u64;
    }

    let manifest = Manifest {
        version: MANIFEST_VERSION,
        files: manifest_files,
    };
    let manifest_json = serde_json::to_vec_pretty(&manifest)
        .map_err(|err| ArchiveError::ManifestInvalid(err.to_string()))?;
    map_zip(writer.start_file(MANIFEST_NAME, options))?;
    writer.write_all(&manifest_json)?;
    map_zip(writer.finish())?;
    Ok(summary)
}

/// Open the ZIP at `zip_path` for reading.
fn open_zip(zip_path: &Path) -> Result<ZipArchive<File>, ArchiveError> {
    let file = File::open(zip_path)?;
    ZipArchive::new(file).map_err(|err| ArchiveError::Corrupt {
        entry: "<archive>".to_string(),
        message: err.to_string(),
    })
}

/// Read and validate the `arcana-manifest.json` entry of the archive at
/// `zip_path`.
fn read_manifest(zip_path: &Path) -> Result<Manifest, ArchiveError> {
    let mut archive = open_zip(zip_path)?;
    let mut file = match archive.by_name(MANIFEST_NAME) {
        Ok(file) => file,
        Err(ZipError::FileNotFound) => {
            return Err(ArchiveError::ManifestInvalid(format!(
                "archive has no {MANIFEST_NAME} entry"
            )));
        }
        Err(err) => return Err(ArchiveError::Io(std::io::Error::from(err))),
    };
    let mut json = Vec::new();
    file.read_to_end(&mut json)
        .map_err(|err| ArchiveError::Corrupt {
            entry: MANIFEST_NAME.to_string(),
            message: err.to_string(),
        })?;
    let manifest: Manifest = serde_json::from_slice(&json)
        .map_err(|err| ArchiveError::ManifestInvalid(err.to_string()))?;
    if manifest.version != MANIFEST_VERSION {
        return Err(ArchiveError::ManifestInvalid(format!(
            "unsupported manifest version {}",
            manifest.version
        )));
    }
    for (path, entry) in &manifest.files {
        if !Digest::is_valid_hex(&entry.digest.0) {
            return Err(ArchiveError::ManifestInvalid(format!(
                "entry {path}: digest is not 64-char lowercase hex"
            )));
        }
    }
    Ok(manifest)
}

/// Open the archive at `zip_path`: parse and validate its
/// `arcana-manifest.json` entry (version [`MANIFEST_VERSION`], hex
/// digests) and return it as an [`Archive`].
///
/// This needs no object store, no Git and no network.
pub fn open_archive(zip_path: &Path) -> Result<Archive, ArchiveError> {
    let manifest = read_manifest(zip_path)?;
    Ok(Archive {
        zip_path: zip_path.to_path_buf(),
        manifest,
    })
}

/// An opened project archive: a ZIP plus its parsed, validated manifest.
///
/// Self-contained: opening and using an archive needs no object store, no
/// Git and no network. The underlying file is re-opened per operation, so
/// an `Archive` value stays usable across operations.
#[derive(Debug, Clone)]
pub struct Archive {
    zip_path: PathBuf,
    manifest: Manifest,
}

impl Archive {
    /// The path of the ZIP file backing this archive.
    pub fn zip_path(&self) -> &Path {
        &self.zip_path
    }

    /// The parsed manifest of this archive.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Re-hash every entry listed in the manifest and compare it against
    /// the recorded digest and byte count.
    ///
    /// A flipped byte anywhere in a stored entry (a corrupt download) makes
    /// this fail with [`ArchiveError::Corrupt`] instead of passing silently.
    pub fn verify(&self) -> Result<(), ArchiveError> {
        let mut archive = open_zip(&self.zip_path)?;
        self.verify_zip(&mut archive)
    }

    fn verify_zip(&self, archive: &mut ZipArchive<File>) -> Result<(), ArchiveError> {
        for name in archive.file_names() {
            if !is_safe_entry_path(name) {
                return Err(ArchiveError::UnsafeEntry(name.to_string()));
            }
            if !name.ends_with('/')
                && name != MANIFEST_NAME
                && !self.manifest.files.contains_key(name)
            {
                return Err(ArchiveError::Corrupt {
                    entry: name.to_string(),
                    message: "not listed in the manifest".to_string(),
                });
            }
        }
        for (name, entry) in &self.manifest.files {
            let mut file = match archive.by_name(name) {
                Ok(file) => file,
                Err(ZipError::FileNotFound) => {
                    return Err(ArchiveError::Corrupt {
                        entry: name.clone(),
                        message: "listed in the manifest but missing from the archive".to_string(),
                    });
                }
                Err(err) => return Err(ArchiveError::Io(std::io::Error::from(err))),
            };
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|err| ArchiveError::Corrupt {
                    entry: name.clone(),
                    message: err.to_string(),
                })?;
            let actual = Digest::of(&bytes);
            if actual != entry.digest || bytes.len() as u64 != entry.byte_count {
                return Err(ArchiveError::Corrupt {
                    entry: name.clone(),
                    message: format!(
                        "digest mismatch: expected {} ({} bytes), got {} ({} bytes)",
                        entry.digest.0,
                        entry.byte_count,
                        actual.0,
                        bytes.len()
                    ),
                });
            }
        }
        Ok(())
    }

    /// Verify the archive, then write every entry into `dest`, creating
    /// parent directories as needed.
    ///
    /// Entries with absolute paths or `..` components are rejected with
    /// [`ArchiveError::UnsafeEntry`] before anything is written.
    pub fn extract(&self, dest: &Path) -> Result<(), ArchiveError> {
        let mut archive = open_zip(&self.zip_path)?;
        self.verify_zip(&mut archive)?;
        let names: Vec<String> = archive.file_names().map(str::to_owned).collect();
        for name in &names {
            let mut target = dest.to_path_buf();
            for component in Path::new(name).components() {
                target.push(component);
                if target.is_symlink() {
                    return Err(ArchiveError::UnsafeEntry(name.clone()));
                }
            }
        }
        for name in names {
            if name.ends_with('/') {
                let dir = dest.join(name.trim_end_matches('/'));
                fs::create_dir_all(&dir)?;
                continue;
            }
            let mut file = archive
                .by_name(&name)
                .map_err(|err| ArchiveError::Io(std::io::Error::from(err)))?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|err| ArchiveError::Corrupt {
                    entry: name.clone(),
                    message: err.to_string(),
                })?;
            let target = dest.join(&name);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&target, &bytes)?;
        }
        Ok(())
    }

    /// Read one entry by its relative path (forward slashes).
    ///
    /// Returns [`ArchiveError::EntryMissing`] when the archive has no such
    /// entry.
    pub fn read_file(&self, relpath: &str) -> Result<Vec<u8>, ArchiveError> {
        let mut archive = open_zip(&self.zip_path)?;
        let mut file = match archive.by_name(relpath) {
            Ok(file) => file,
            Err(ZipError::FileNotFound) => {
                return Err(ArchiveError::EntryMissing(relpath.to_string()));
            }
            Err(err) => return Err(ArchiveError::Io(std::io::Error::from(err))),
        };
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|err| ArchiveError::Corrupt {
                entry: relpath.to_string(),
                message: err.to_string(),
            })?;
        Ok(bytes)
    }
}

/// Whether an archive entry name is a safe relative path: non-empty, not
/// absolute, and free of `.`/`..` components.
fn is_safe_entry_path(name: &str) -> bool {
    let path = Path::new(name);
    !name.is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique temp directory for one test, created eagerly.
    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "arcana-archive-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn archive_roundtrip_preserves_bytes() {
        let base = temp_dir("roundtrip");
        let checkout = base.join("checkout");
        let nested = checkout.join("nested/deeper");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(checkout.join(".git/objects")).unwrap();
        let readme: &[u8] = b"# Arcana project\nHello, archive!\n";
        // Non-UTF8 binary content.
        let binary: &[u8] = &[0x00, 0xFF, 0xD8, 0x01, 0x7F, 0x80, 0x2A];
        fs::write(checkout.join("README.md"), readme).unwrap();
        fs::write(nested.join("data.bin"), binary).unwrap();
        fs::write(checkout.join(".git/objects/ignored"), b"git internals").unwrap();

        let zip_path = base.join("project.zip");
        let summary = create_archive(&checkout, &zip_path).unwrap();
        assert_eq!(summary.file_count, 2);
        assert_eq!(summary.total_bytes, (readme.len() + binary.len()) as u64);

        let archive = open_archive(&zip_path).unwrap();
        archive.verify().unwrap();
        assert_eq!(archive.read_file("nested/deeper/data.bin").unwrap(), binary);

        let extracted = base.join("extracted");
        archive.extract(&extracted).unwrap();
        assert_eq!(fs::read(extracted.join("README.md")).unwrap(), readme);
        assert_eq!(
            fs::read(extracted.join("nested/deeper/data.bin")).unwrap(),
            binary
        );
        assert!(!extracted.join(".git").exists());
        // The manifest itself is an archive entry and is extracted too.
        assert!(extracted.join(MANIFEST_NAME).is_file());

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn corrupt_archive_fails_verification() {
        let base = temp_dir("corrupt");
        let zip_path = base.join("corrupt.zip");
        let payload: &[u8] = b"corrupt-me-payload-0123456789";

        {
            let file = File::create(&zip_path).unwrap();
            let mut writer = ZipWriter::new(file);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            writer.start_file("payload.bin", options).unwrap();
            writer.write_all(payload).unwrap();
            let manifest = Manifest {
                version: MANIFEST_VERSION,
                files: BTreeMap::from([(
                    "payload.bin".to_string(),
                    ManifestEntry {
                        digest: Digest::of(payload),
                        byte_count: payload.len() as u64,
                    },
                )]),
            };
            writer.start_file(MANIFEST_NAME, options).unwrap();
            writer
                .write_all(&serde_json::to_vec(&manifest).unwrap())
                .unwrap();
            writer.finish().unwrap();
        }

        // Flip a byte inside the stored payload region of the zip.
        let mut bytes = fs::read(&zip_path).unwrap();
        let position = bytes
            .windows(payload.len())
            .position(|window| window == payload)
            .expect("stored payload bytes present verbatim");
        bytes[position + 7] ^= 0x40;
        fs::write(&zip_path, bytes).unwrap();

        let archive = open_archive(&zip_path).unwrap();
        assert!(matches!(
            archive.verify(),
            Err(ArchiveError::Corrupt { .. })
        ));

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn missing_entry_reports_error() {
        let base = temp_dir("missing");
        let checkout = base.join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(checkout.join("only.txt"), b"only file").unwrap();
        let zip_path = base.join("archive.zip");
        create_archive(&checkout, &zip_path).unwrap();

        let archive = open_archive(&zip_path).unwrap();
        match archive.read_file("absent.txt") {
            Err(ArchiveError::EntryMissing(name)) => assert_eq!(name, "absent.txt"),
            other => panic!("expected EntryMissing, got {other:?}"),
        }
        // Sanity: a present entry is readable.
        assert_eq!(archive.read_file("only.txt").unwrap(), b"only file");

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn path_traversal_rejected() {
        let base = temp_dir("traversal");
        let zip_path = base.join("evil.zip");
        {
            let file = File::create(&zip_path).unwrap();
            let mut writer = ZipWriter::new(file);
            writer
                .start_file("../evil.txt", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"escaped").unwrap();
            let manifest = Manifest {
                version: MANIFEST_VERSION,
                files: BTreeMap::new(),
            };
            writer
                .start_file(MANIFEST_NAME, SimpleFileOptions::default())
                .unwrap();
            writer
                .write_all(&serde_json::to_vec(&manifest).unwrap())
                .unwrap();
            writer.finish().unwrap();
        }

        let archive = open_archive(&zip_path).unwrap();
        assert!(matches!(
            archive.verify(),
            Err(ArchiveError::UnsafeEntry(_))
        ));
        match archive.extract(&base.join("out")) {
            Err(ArchiveError::UnsafeEntry(name)) => assert_eq!(name, "../evil.txt"),
            other => panic!("expected UnsafeEntry, got {other:?}"),
        }

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn extraction_checks_directories_and_unlisted_files_before_writing() {
        let base = temp_dir("preflight");
        let zip_path = base.join("test.zip");
        let out = base.join("out");
        for directory in [true, false] {
            let mut writer = ZipWriter::new(File::create(&zip_path).unwrap());
            let options = SimpleFileOptions::default();
            writer.start_file(MANIFEST_NAME, options).unwrap();
            let manifest = Manifest {
                version: MANIFEST_VERSION,
                files: BTreeMap::new(),
            };
            writer
                .write_all(&serde_json::to_vec(&manifest).unwrap())
                .unwrap();
            if directory {
                writer.add_directory("../outside/", options).unwrap();
            } else {
                writer.start_file("unknown", options).unwrap();
            }
            writer.finish().unwrap();
            let archive = open_archive(&zip_path).unwrap();
            let result = archive.extract(&out);
            if directory {
                assert!(matches!(result, Err(ArchiveError::UnsafeEntry(_))));
            } else {
                assert!(matches!(result, Err(ArchiveError::Corrupt { .. })));
            }
            assert!(!out.exists());
            assert!(!base.join("outside").exists());
        }
        fs::remove_dir_all(base).unwrap();
    }
}
