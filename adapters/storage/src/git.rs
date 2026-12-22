//! Git revision records for a project checkout (Phase 2a).
//!
//! The creator-owned game repository keeps its history in Git: scenes,
//! prefabs, rules and asset records are text and commit cleanly. This module
//! provides the revision records, restore-to-clean-directory and merge
//! conflict detection on top of `git2`.
//!
//! # Design
//!
//! [`GitRecords`] owns a [`git2::Repository`] for one checkout directory and
//! exposes exactly the operations Arcana needs for portable projects:
//!
//! * [`GitRecords::commit_all`] / [`GitRecords::commit_all_as`] stage every
//!   working-tree change (additions, modifications and deletions, honouring
//!   `.gitignore`) and record a commit whose parent is the current HEAD when
//!   one exists.
//! * [`GitRecords::history`] walks HEAD with a revwalk, newest first, and
//!   returns [`Revision`] records (oid, message, author time, author).
//! * [`GitRecords::restore`] materialises a revision's tree into a clean
//!   directory by a manual recursive tree walk, so a "clean machine" restore
//!   never depends on the checkout's own state.
//! * [`GitRecords::read_at`] reads a single blob at a revision without
//!   touching the working tree.
//! * [`GitRecords::merge`] detects conflicts since the merge base. It uses
//!   [`git2::Repository::merge_commits`], which is a *pure* computation: it
//!   returns the merged [`git2::Index`] without touching the repository's
//!   on-disk index or working tree, so later calls see a consistent state.
//!   `merge_commits` runs git's real merge algorithm, which also classifies
//!   binary files correctly (two different edits of the same binary path are
//!   a conflict, because git cannot auto-merge binary content). On a clean
//!   result the merge commit is recorded (with both sides as parents) and
//!   HEAD/index/worktree are reset to it; on a fast-forward the existing
//!   commit is returned instead of creating an empty merge commit.
//!
//! The default committer identity is `Arcana <arcana@localhost>`; tests and
//! Studio can supply their own via [`GitRecords::commit_all_as`].

use std::path::{Path, PathBuf};

use arcana_storage::{
    pull_records, validate_asset_inventory, AssetRecord, ObjectStore, RemoteStore, StorageError,
    SyncReport,
};
use git2::{ErrorCode, IndexAddOption, ObjectType, Oid, Repository, ResetType, Signature, Tree};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default committer/author name used by [`GitRecords::commit_all`].
pub const DEFAULT_IDENTITY_NAME: &str = "Arcana";

/// Default committer/author email used by [`GitRecords::commit_all`].
pub const DEFAULT_IDENTITY_EMAIL: &str = "arcana@localhost";

/// Errors produced by [`GitRecords`] operations.
#[derive(Debug, Error)]
pub enum GitError {
    /// An error propagated from `git2`/libgit2.
    #[error("git error: {0}")]
    Git(#[from] git2::Error),

    /// A filesystem error from the standard library.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// A revision carried an object id that is not valid hex.
    #[error("'{0}' is not a valid hexadecimal object id")]
    InvalidOid(String),

    /// [`GitRecords::restore`] was asked to write into an existing
    /// non-empty directory (the "clean machine" contract).
    #[error("restore destination {} already exists and is not empty", .0.display())]
    DestinationNotEmpty(PathBuf),

    /// [`GitRecords::read_at`] was asked for a path that is not a blob
    /// (e.g. a directory or submodule entry) at the given revision.
    #[error("{path} is not a blob at revision {oid}")]
    NotABlob {
        /// The requested path, as given by the caller.
        path: String,
        /// The revision that was queried.
        oid: String,
    },

    #[error("invalid asset record at {path}: {source}")]
    AssetRecord {
        path: String,
        source: serde_json::Error,
    },

    #[error(transparent)]
    Inventory(#[from] StorageError),
}

/// A serializable record of one commit in a project's history.
///
/// `Revision` is the currency Arcana passes between machines: it holds
/// enough information to display history and to address the commit again
/// through [`GitRecords::read_at`] and [`GitRecords::restore`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    /// Full commit object id, lowercase hex.
    pub oid: String,
    /// The commit message (first paragraph as recorded by git, lossily
    /// decoded if the message is not valid UTF-8).
    pub message: String,
    /// Author time as Unix seconds (UTC).
    pub time: i64,
    /// The author in `Name <email>` form.
    pub author: String,
}

/// The result of [`GitRecords::merge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// The merge succeeded. `oid` is the merge commit that was created, or
    /// the existing commit that results from a fast-forward / up-to-date
    /// merge.
    Clean {
        /// Hex object id of the resulting commit.
        oid: String,
    },
    /// Both sides changed the same path in different ways (including binary
    /// files, which git cannot auto-merge). The repository state is left
    /// untouched so the caller can resolve the edits.
    Conflicts {
        /// Conflicting paths, sorted, relative to the checkout root.
        paths: Vec<String>,
    },
}

/// Git revision records for one project checkout directory.
///
/// Construct with [`GitRecords::init`] (fresh repository) or
/// [`GitRecords::open`] (existing checkout). The repository is kept open for
/// the lifetime of the value; all operations are `&self`.
pub struct GitRecords {
    repo: Repository,
    checkout: PathBuf,
}

impl GitRecords {
    /// Initialise a new repository whose working tree is `checkout`.
    ///
    /// Creates `checkout` (and parents) if it does not exist yet.
    pub fn init(checkout: &Path) -> Result<Self, GitError> {
        std::fs::create_dir_all(checkout)?;
        let repo = Repository::init(checkout)?;
        Ok(Self {
            repo,
            checkout: checkout.to_path_buf(),
        })
    }

    /// Open the repository whose working tree is `checkout`.
    ///
    /// `checkout` must be the repository root (the directory containing
    /// `.git`).
    pub fn open(checkout: &Path) -> Result<Self, GitError> {
        let repo = Repository::open(checkout)?;
        Ok(Self {
            repo,
            checkout: checkout.to_path_buf(),
        })
    }

    /// The underlying git2 repository, for operations this module does not
    /// wrap (branch creation, remote setup, ...).
    pub fn repo(&self) -> &Repository {
        &self.repo
    }

    /// The checkout (working tree) directory this record set belongs to.
    pub fn checkout(&self) -> &Path {
        &self.checkout
    }

    /// Stage every working-tree change and record a commit with the default
    /// identity (`Arcana <arcana@localhost>`).
    ///
    /// See [`GitRecords::commit_all_as`] for the full semantics.
    pub fn commit_all(&self, message: &str) -> Result<Revision, GitError> {
        self.commit_all_as(message, DEFAULT_IDENTITY_NAME, DEFAULT_IDENTITY_EMAIL)
    }

    /// Stage every working-tree change (additions, modifications and
    /// deletions, honouring `.gitignore`) and record a commit.
    ///
    /// The current HEAD becomes the parent when one exists; the first commit
    /// in a fresh repository has no parent. HEAD is updated to the new
    /// commit. A commit is always created, even when nothing changed.
    ///
    /// `name` and `email` supply the author/committer identity, so tests and
    /// Studio can record commits under their own name.
    pub fn commit_all_as(
        &self,
        message: &str,
        name: &str,
        email: &str,
    ) -> Result<Revision, GitError> {
        let mut index = self.repo.index()?;
        index.add_all(["*"].iter(), IndexAddOption::DEFAULT, None)?;
        self.drop_deleted_entries(&mut index)?;
        index.write()?;
        let tree_id = index.write_tree_to(&self.repo)?;
        let tree = self.repo.find_tree(tree_id)?;

        let signature = Signature::now(name, email)?;
        let parent = self.head_commit()?;
        let oid = match &parent {
            Some(parent) => self.repo.commit(
                Some("HEAD"),
                &signature,
                &signature,
                message,
                &tree,
                &[parent],
            )?,
            None => self
                .repo
                .commit(Some("HEAD"), &signature, &signature, message, &tree, &[])?,
        };
        let commit = self.repo.find_commit(oid)?;
        self.revision_of(&commit)
    }

    /// The full history reachable from HEAD, newest first.
    ///
    /// Returns an empty vector when HEAD is unborn (a fresh repository with
    /// no commits yet).
    pub fn history(&self) -> Result<Vec<Revision>, GitError> {
        if self.head_commit()?.is_none() {
            return Ok(Vec::new());
        }
        let mut walk = self.repo.revwalk()?;
        walk.push_head()?;
        let mut revisions = Vec::new();
        for oid in walk {
            let commit = self.repo.find_commit(oid?)?;
            revisions.push(self.revision_of(&commit)?);
        }
        Ok(revisions)
    }

    /// Materialise `revision`'s tree into `dest`, a clean directory.
    ///
    /// The tree is walked recursively and blob contents written by hand, so
    /// the result does not depend on the checkout's own state. Parent
    /// directories are created as needed. Executable bits (git mode
    /// `100755`) are preserved on Unix; symlinks are recreated as symlinks;
    /// submodule entries (gitlinks) are skipped.
    ///
    /// Fails with [`GitError::DestinationNotEmpty`] when `dest` exists and
    /// is non-empty — the "clean machine" contract.
    pub fn restore(&self, revision: &Revision, dest: &Path) -> Result<(), GitError> {
        if dest.exists() {
            let mut entries = std::fs::read_dir(dest)?;
            if entries.next().is_some() {
                return Err(GitError::DestinationNotEmpty(dest.to_path_buf()));
            }
        } else {
            std::fs::create_dir_all(dest)?;
        }

        let oid = parse_oid(&revision.oid)?;
        let commit = self.repo.find_commit(oid)?;
        let tree = commit.tree()?;
        self.restore_tree(&tree, dest)
    }

    /// Read the bytes of the blob at `path` in `revision`'s tree.
    ///
    /// The working tree is not consulted. Fails with
    /// [`GitError::NotABlob`] when the path names a directory or submodule
    /// entry rather than a file.
    pub fn read_at(&self, revision: &Revision, path: &str) -> Result<Vec<u8>, GitError> {
        let oid = parse_oid(&revision.oid)?;
        let commit = self.repo.find_commit(oid)?;
        let tree = commit.tree()?;
        let entry = tree.get_path(Path::new(path))?;
        if entry.kind() == Some(ObjectType::Blob) {
            // Symlinks also report as blobs; their content is the target.
            let blob = self.repo.find_blob(entry.id())?;
            Ok(blob.content().to_vec())
        } else {
            Err(GitError::NotABlob {
                path: path.to_string(),
                oid: revision.oid.clone(),
            })
        }
    }

    /// Read and validate the tracked `assets/**/*.asset.json` inventory at
    /// a revision. Symlinks and the working tree are not consulted.
    pub fn asset_inventory(&self, revision: &Revision) -> Result<Vec<AssetRecord>, GitError> {
        let commit = self.repo.find_commit(parse_oid(&revision.oid)?)?;
        let root = commit.tree()?;
        let mut records = Vec::new();
        if let Some(assets) = root.get_name("assets") {
            let tree = self.repo.find_tree(assets.id())?;
            self.read_asset_tree(&tree, Path::new("assets"), &mut records)?;
        }
        records.sort_by(|left, right| left.id.cmp(&right.id));
        validate_asset_inventory(&records)?;
        Ok(records)
    }

    fn read_asset_tree(
        &self,
        tree: &Tree<'_>,
        prefix: &Path,
        records: &mut Vec<AssetRecord>,
    ) -> Result<(), GitError> {
        for entry in tree.iter() {
            let Ok(name) = entry.name() else { continue };
            let path = prefix.join(name);
            if entry.kind() == Some(ObjectType::Tree) {
                let subtree = self.repo.find_tree(entry.id())?;
                self.read_asset_tree(&subtree, &path, records)?;
            } else if matches!(entry.filemode(), 0o100644 | 0o100755)
                && name.ends_with(".asset.json")
            {
                let blob = self.repo.find_blob(entry.id())?;
                records.push(serde_json::from_slice(blob.content()).map_err(|source| {
                    GitError::AssetRecord {
                        path: path.display().to_string(),
                        source,
                    }
                })?);
            }
        }
        Ok(())
    }

    /// Recover originals from the revision's inventory, independently of
    /// checkout restore. The report identifies missing/corrupt data and
    /// remaining logical bytes; rerunning skips already verified objects.
    pub fn recover_assets(
        &self,
        revision: &Revision,
        local: &dyn ObjectStore,
        remote: &dyn RemoteStore,
    ) -> Result<SyncReport, GitError> {
        Ok(pull_records(
            local,
            remote,
            &self.asset_inventory(revision)?,
        ))
    }

    /// Merge `theirs` into `ours` and report the outcome.
    ///
    /// Conflict detection runs since the merge base of the two revisions.
    /// Both sides changing the *same* path differently — including binary
    /// files, which git cannot auto-merge — yields
    /// [`MergeOutcome::Conflicts`] listing those paths; one-sided or disjoint
    /// changes yield [`MergeOutcome::Clean`].
    ///
    /// Implementation: [`git2::Repository::merge_commits`] is a pure
    /// computation that returns the merged index without touching the
    /// repository's on-disk state, so the record set stays consistent for
    /// later calls no matter the outcome. When the merge is clean and the
    /// sides have genuinely diverged, a merge commit with both sides as
    /// parents is recorded and HEAD/index/worktree are reset to it, so the
    /// checkout reflects the merged state. When one side is an ancestor of
    /// the other, no empty merge commit is created: `Clean` carries the
    /// existing commit's oid (and HEAD is fast-forwarded when it sits at
    /// `ours`).
    ///
    /// `ours` is expected to be the commit HEAD currently points at; the
    /// merge commit is recorded on HEAD's branch.
    pub fn merge(&self, ours: &Revision, theirs: &Revision) -> Result<MergeOutcome, GitError> {
        let our_oid = parse_oid(&ours.oid)?;
        let their_oid = parse_oid(&theirs.oid)?;
        let our_commit = self.repo.find_commit(our_oid)?;
        let their_commit = self.repo.find_commit(their_oid)?;

        let base = self.repo.merge_base(our_oid, their_oid)?;

        // Up to date: `theirs` is already contained in `ours`.
        if base == their_oid {
            return Ok(MergeOutcome::Clean {
                oid: ours.oid.clone(),
            });
        }

        // Fast-forward: `ours` is an ancestor of `theirs`, so the merge
        // result is `theirs` itself. Move HEAD forward when it sits at
        // `ours` so later commits build on the merged state.
        if base == our_oid {
            if self.head_commit()?.as_ref().map(|c| c.id()) == Some(our_oid) {
                self.repo
                    .reset(their_commit.as_object(), ResetType::Hard, None)?;
            }
            return Ok(MergeOutcome::Clean {
                oid: theirs.oid.clone(),
            });
        }

        // Diverged: run git's merge algorithm purely, then inspect the
        // resulting index for conflicts.
        let mut index = self.repo.merge_commits(&our_commit, &their_commit, None)?;
        let mut paths = Vec::new();
        for conflict in index.conflicts()? {
            let conflict = conflict?;
            // Prefer "our" side, then "their", then the ancestor side: a
            // modify/delete conflict has one side absent.
            let entry = conflict
                .our
                .as_ref()
                .or(conflict.their.as_ref())
                .or(conflict.ancestor.as_ref());
            if let Some(entry) = entry {
                paths.push(String::from_utf8_lossy(&entry.path).into_owned());
            }
        }
        if !paths.is_empty() {
            paths.sort();
            return Ok(MergeOutcome::Conflicts { paths });
        }

        // Clean merge of diverged sides: record it as a merge commit with
        // both sides as parents, then move HEAD/index/worktree to it.
        let tree_id = index.write_tree_to(&self.repo)?;
        let tree = self.repo.find_tree(tree_id)?;
        let signature = Signature::now(DEFAULT_IDENTITY_NAME, DEFAULT_IDENTITY_EMAIL)?;
        let message = format!("Merge {} into {}", ours.oid, theirs.oid);
        let oid = self.repo.commit(
            None,
            &signature,
            &signature,
            &message,
            &tree,
            &[&our_commit, &their_commit],
        )?;
        let merge_commit = self.repo.find_commit(oid)?;
        self.repo
            .reset(merge_commit.as_object(), ResetType::Hard, None)?;
        Ok(MergeOutcome::Clean {
            oid: oid.to_string(),
        })
    }

    /// The commit HEAD points at, or `None` when HEAD is unborn (a fresh
    /// repository with no commits yet).
    fn head_commit(&self) -> Result<Option<git2::Commit<'_>>, GitError> {
        match self.repo.head() {
            Ok(head) => match head.target() {
                Some(oid) => Ok(Some(self.repo.find_commit(oid)?)),
                None => Ok(None),
            },
            Err(err) if err.code() == ErrorCode::UnbornBranch => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    /// Remove index entries whose file no longer exists in the checkout.
    ///
    /// `git2::Index::add_all` stages additions and modifications; this makes
    /// deletions stick, matching `git add -A` semantics.
    fn drop_deleted_entries(&self, index: &mut git2::Index) -> Result<(), GitError> {
        let missing: Vec<Vec<u8>> = index
            .iter()
            .filter(|entry| {
                std::fs::symlink_metadata(self.checkout.join(os_path(&entry.path))).is_err()
            })
            .map(|entry| entry.path.clone())
            .collect();
        for path in missing {
            index.remove_path(&os_path(&path))?;
        }
        Ok(())
    }

    /// Recursively write `tree` into `dest`.
    fn restore_tree(&self, tree: &Tree<'_>, dest: &Path) -> Result<(), GitError> {
        for entry in tree {
            let path = dest.join(os_path(entry.name_bytes()));
            match entry.kind() {
                Some(ObjectType::Tree) => {
                    let subtree = self.repo.find_tree(entry.id())?;
                    std::fs::create_dir_all(&path)?;
                    self.restore_tree(&subtree, &path)?;
                }
                Some(ObjectType::Commit) => {
                    // Submodule entry: the gitlink is recorded but there is
                    // no blob to materialise here.
                }
                _ => {
                    // Blob or symlink: git2 reports both as blobs; a symlink
                    // (mode 0o120000) carries its target as blob content.
                    let blob = self.repo.find_blob(entry.id())?;
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    if entry.filemode() & 0o170_000 == 0o120_000 {
                        #[cfg(unix)]
                        std::os::unix::fs::symlink(os_path(blob.content()), &path)?;
                        #[cfg(not(unix))]
                        std::fs::write(&path, blob.content())?;
                    } else {
                        std::fs::write(&path, blob.content())?;
                        #[cfg(unix)]
                        if entry.filemode() & 0o100_755 == 0o100_755 {
                            use std::os::unix::fs::PermissionsExt;
                            std::fs::set_permissions(
                                &path,
                                std::fs::Permissions::from_mode(0o755),
                            )?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Build a [`Revision`] record from a commit object.
    fn revision_of(&self, commit: &git2::Commit<'_>) -> Result<Revision, GitError> {
        let author = commit.author();
        Ok(Revision {
            oid: commit.id().to_string(),
            message: String::from_utf8_lossy(commit.message_bytes()).into_owned(),
            time: commit.time().seconds(),
            author: format!(
                "{} <{}>",
                String::from_utf8_lossy(author.name_bytes()),
                String::from_utf8_lossy(author.email_bytes())
            ),
        })
    }
}

/// Parse a hex object id from a [`Revision`]'s `oid` field.
fn parse_oid(hex: &str) -> Result<Oid, GitError> {
    Oid::from_str(hex).map_err(|_| GitError::InvalidOid(hex.to_string()))
}

/// Convert raw path bytes (as stored in git trees and indexes) to a path.
#[cfg(unix)]
fn os_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

/// Convert raw path bytes (as stored in git trees and indexes) to a path.
///
/// Non-UTF-8 bytes are lossily converted on platforms without a native
/// bytes-to-path mapping.
#[cfg(not(unix))]
fn os_path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const TEXT: &[u8] = b"hello arcana\n";
    /// Non-UTF-8 bytes, to prove binary files round-trip.
    const BINARY: &[u8] = &[0x00, 0xFF, 0xD8, 0x01, 0x80, 0x42];

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "arcana-git-{}-{}-{}",
            std::process::id(),
            nanos,
            tag
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &Path) {
        let _ = fs::remove_dir_all(dir);
    }

    /// Relative paths of every file under `root`, sorted (ignoring `.git`).
    fn list_files(root: &Path) -> Vec<String> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().unwrap() == ".git" {
                        continue;
                    }
                    walk(&path, root, out);
                } else {
                    out.push(
                        path.strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    #[test]
    fn commit_and_history_roundtrip() {
        let root = temp_dir("roundtrip");
        let checkout = root.join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(checkout.join("hello.txt"), TEXT).unwrap();
        fs::write(checkout.join("data.bin"), BINARY).unwrap();

        let records = GitRecords::init(&checkout).unwrap();
        let first = records.commit_all("first commit").unwrap();
        assert!(!first.oid.is_empty());
        assert_eq!(first.message, "first commit");
        assert_eq!(first.author, "Arcana <arcana@localhost>");
        assert!(first.time > 0);

        fs::write(checkout.join("hello.txt"), b"hello again\n").unwrap();
        fs::write(checkout.join("data.bin"), [9u8, 8, 7]).unwrap();
        let second = records.commit_all("second commit").unwrap();

        let history = records.history().unwrap();
        assert_eq!(history.len(), 2);
        // Newest first.
        assert_eq!(history[0].oid, second.oid);
        assert_eq!(history[0].message, "second commit");
        assert_eq!(history[1].oid, first.oid);
        assert_eq!(history[1].message, "first commit");
        assert!(history
            .iter()
            .all(|r| r.author == "Arcana <arcana@localhost>"));

        // A custom identity via commit_all_as.
        fs::write(checkout.join("note.txt"), b"note\n").unwrap();
        let third = records
            .commit_all_as("third commit", "Test User", "test@example.com")
            .unwrap();
        assert_eq!(third.author, "Test User <test@example.com>");
        let history = records.history().unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].message, "third commit");
        assert_eq!(history[0].author, "Test User <test@example.com>");

        cleanup(&root);
    }

    #[test]
    fn restore_recreates_checkout() {
        let root = temp_dir("restore");
        let checkout = root.join("checkout");
        fs::create_dir_all(checkout.join("sub")).unwrap();
        fs::write(checkout.join("top.txt"), TEXT).unwrap();
        fs::write(checkout.join("sub/nested.bin"), BINARY).unwrap();

        let records = GitRecords::init(&checkout).unwrap();
        let revision = records.commit_all("snapshot").unwrap();

        // Restore into a clean directory: every file's bytes must match.
        let dest = root.join("restored");
        records.restore(&revision, &dest).unwrap();
        assert_eq!(fs::read(dest.join("top.txt")).unwrap(), TEXT);
        assert_eq!(fs::read(dest.join("sub/nested.bin")).unwrap(), BINARY);
        assert_eq!(list_files(&dest), list_files(&checkout));

        // Restoring into a non-empty directory errors.
        let err = records.restore(&revision, &dest).unwrap_err();
        assert!(matches!(err, GitError::DestinationNotEmpty(_)));

        // Restoring into an existing but empty directory is fine.
        let dest2 = root.join("restored-empty");
        fs::create_dir_all(&dest2).unwrap();
        records.restore(&revision, &dest2).unwrap();
        assert_eq!(fs::read(dest2.join("top.txt")).unwrap(), TEXT);

        cleanup(&root);
    }

    #[test]
    fn conflicting_binary_edits_report_conflict() {
        let root = temp_dir("conflict");
        let checkout = root.join("checkout");
        fs::create_dir_all(checkout.join("assets")).unwrap();
        fs::write(checkout.join("assets/car.bin"), b"A").unwrap();

        let records = GitRecords::init(&checkout).unwrap();
        let base = records.commit_all("base").unwrap();

        let repo = records.repo();
        let base_commit = repo.find_commit(Oid::from_str(&base.oid).unwrap()).unwrap();
        repo.branch("base-branch", &base_commit, false).unwrap();
        repo.branch("theirs", &base_commit, false).unwrap();

        // "theirs" side: car.bin -> B
        repo.set_head("refs/heads/theirs").unwrap();
        fs::write(checkout.join("assets/car.bin"), b"B").unwrap();
        let theirs = records.commit_all("theirs edits car.bin").unwrap();

        // "ours" side: car.bin -> C
        repo.set_head("refs/heads/base-branch").unwrap();
        fs::write(checkout.join("assets/car.bin"), b"C").unwrap();
        let ours = records.commit_all("ours edits car.bin").unwrap();

        let outcome = records.merge(&ours, &theirs).unwrap();
        match outcome {
            MergeOutcome::Conflicts { paths } => {
                assert_eq!(paths, vec!["assets/car.bin".to_string()]);
            }
            other => panic!("expected conflicts, got {other:?}"),
        }

        cleanup(&root);
    }

    #[test]
    fn non_conflicting_merge_is_clean() {
        let root = temp_dir("clean-merge");
        let checkout = root.join("checkout");
        fs::create_dir_all(checkout.join("assets")).unwrap();
        fs::write(checkout.join("assets/car.bin"), b"A").unwrap();
        fs::write(checkout.join("notes.txt"), b"original notes\n").unwrap();

        let records = GitRecords::init(&checkout).unwrap();
        let base = records.commit_all("base").unwrap();

        let repo = records.repo();
        let base_commit = repo.find_commit(Oid::from_str(&base.oid).unwrap()).unwrap();
        repo.branch("base-branch", &base_commit, false).unwrap();
        repo.branch("theirs", &base_commit, false).unwrap();

        // "theirs" side: change car.bin only.
        repo.set_head("refs/heads/theirs").unwrap();
        fs::write(checkout.join("assets/car.bin"), b"B").unwrap();
        let theirs = records.commit_all("theirs edits car.bin").unwrap();

        // "ours" side: change notes.txt only (disjoint path).
        repo.set_head("refs/heads/base-branch").unwrap();
        fs::write(checkout.join("notes.txt"), b"changed notes\n").unwrap();
        let ours = records.commit_all("ours edits notes.txt").unwrap();

        let outcome = records.merge(&ours, &theirs).unwrap();
        let oid = match outcome {
            MergeOutcome::Clean { oid } => oid,
            other => panic!("expected clean merge, got {other:?}"),
        };

        // The merge commit exists with both sides as parents.
        let merge_commit = repo.find_commit(Oid::from_str(&oid).unwrap()).unwrap();
        let parents: Vec<String> = merge_commit.parents().map(|p| p.id().to_string()).collect();
        assert_eq!(parents, vec![ours.oid.clone(), theirs.oid.clone()]);

        // The merged tree carries both changes.
        let tree = merge_commit.tree().unwrap();
        let car = repo
            .find_blob(tree.get_path(Path::new("assets/car.bin")).unwrap().id())
            .unwrap();
        assert_eq!(car.content(), b"B");
        let notes = repo
            .find_blob(tree.get_path(Path::new("notes.txt")).unwrap().id())
            .unwrap();
        assert_eq!(notes.content(), b"changed notes\n");

        // HEAD and the working tree were moved to the merged state.
        assert_eq!(repo.head().unwrap().target(), Some(merge_commit.id()));
        assert_eq!(fs::read(checkout.join("assets/car.bin")).unwrap(), b"B");
        assert_eq!(
            fs::read(checkout.join("notes.txt")).unwrap(),
            b"changed notes\n"
        );

        // Merging a revision with itself is up to date: Clean, same oid.
        let outcome = records.merge(&ours, &ours).unwrap();
        assert_eq!(
            outcome,
            MergeOutcome::Clean {
                oid: ours.oid.clone()
            }
        );

        cleanup(&root);
    }

    #[test]
    fn read_at_returns_blob_bytes() {
        let root = temp_dir("read-at");
        let checkout = root.join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(checkout.join("hello.txt"), TEXT).unwrap();
        fs::write(checkout.join("data.bin"), BINARY).unwrap();

        let records = GitRecords::init(&checkout).unwrap();
        let revision = records.commit_all("snapshot").unwrap();

        assert_eq!(records.read_at(&revision, "hello.txt").unwrap(), TEXT);
        assert_eq!(records.read_at(&revision, "data.bin").unwrap(), BINARY);

        // A missing path errors.
        let err = records.read_at(&revision, "missing.txt").unwrap_err();
        assert!(matches!(err, GitError::Git(_)));

        // Older revisions still read their own bytes after a new commit.
        fs::write(checkout.join("hello.txt"), b"changed\n").unwrap();
        let next = records.commit_all("change").unwrap();
        assert_eq!(records.read_at(&revision, "hello.txt").unwrap(), TEXT);
        assert_eq!(records.read_at(&next, "hello.txt").unwrap(), b"changed\n");

        cleanup(&root);
    }
}
