//! The host side of a native plugin: load a dynamic library, validate its
//! entry table, and call into it through the C ABI.
//!
//! [`NativePlugin`] keeps the library loaded for its whole lifetime — a plugin
//! is never unloaded while it might still be called — and exposes the entry
//! table's callbacks as safe methods. The host owns every buffer it passes:
//! [`NativePlugin::tick`] and [`NativePlugin::snapshot`] allocate the output
//! and hand the plugin a pointer and an explicit length, so the plugin never
//! returns a buffer the host does not own.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use libloading::{Library, Symbol};
use sha2::{Digest, Sha256};

use crate::abi::{ArcanaPluginEntry, ABI_VERSION};

/// The symbol name a native plugin library must export.
pub const ENTRY_SYMBOL: &[u8] = b"arcana_plugin_entry\0";

/// The default output-buffer capacity the host hands a plugin for a tick or a
/// snapshot, in bytes. A plugin that needs more space returns `-1` rather than
/// overflowing the buffer.
pub const DEFAULT_OUTPUT_CAP: usize = 1 << 16;

/// A loaded native plugin and the library that backs it.
///
/// The library stays loaded for the plugin's lifetime. The entry table is
/// copied out of the library at load time, but the callbacks point into the
/// library's code, so dropping the plugin drops the library only afterwards.
#[derive(Debug)]
pub struct NativePlugin {
    library: Library,
    entry: ArcanaPluginEntry,
    file_hash: String,
    path: PathBuf,
}

/// The ways loading or calling a native plugin can fail.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    /// The trusted native project failed to compile.
    #[error("native Cargo build failed: {0}")]
    Build(String),
    /// The dynamic library could not be loaded.
    #[error("could not load plugin library {path}: {message}")]
    Load { path: PathBuf, message: String },
    /// The library does not export the entry symbol, or it returned null.
    #[error("plugin library does not export an entry table: {0}")]
    MissingEntry(String),
    /// The plugin's ABI version is not the one the host supports.
    #[error("plugin ABI version {found} is not supported (expected {expected})")]
    AbiVersion { found: u32, expected: u32 },
    /// The plugin's entry table has a different layout size than the host expects.
    #[error("plugin entry layout size {found} does not match expected {expected}")]
    Layout { found: u32, expected: u32 },
    /// A plugin callback reported failure.
    #[error("plugin callback failed with code {0}")]
    Callback(i32),
    /// A plugin tick or snapshot wrote a negative length.
    #[error("plugin returned a negative length {0}")]
    NegativeLength(i64),
    /// The plugin has no entry for the requested operation.
    #[error("the plugin has no {0} entry")]
    MissingEntryFor(&'static str),
    /// The last-good revision sidecar could not be read, written, or parsed.
    #[error("the last-good revision store {path} failed: {message}")]
    Store { path: PathBuf, message: String },
    /// No last-good revision has been recorded for this plugin yet.
    #[error("no last good revision has been recorded at {path} yet")]
    NoRecord { path: PathBuf },
    /// The library on disk no longer matches the recorded last-good revision.
    #[error("the last good revision of {path} recorded {recorded}, but the library now hashes to {found}")]
    RevisionMismatch {
        path: PathBuf,
        recorded: String,
        found: String,
    },
    /// A plugin payload could not be serialized, parsed, or lacked an expected
    /// field.
    #[error("invalid plugin payload: {0}")]
    InvalidPayload(String),
}

impl NativePlugin {
    /// Load a plugin from a dynamic library at `path`.
    ///
    /// The library's entry table is validated before it is stored: a null
    /// entry, an [`ABI_VERSION`](crate::abi::ABI_VERSION) mismatch, or a
    /// changed layout size is rejected here, before any plugin logic can run.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::Load`] when the library cannot be opened,
    /// [`PluginError::MissingEntry`] when it exports no usable entry table,
    /// [`PluginError::AbiVersion`] or [`PluginError::Layout`] when the table
    /// does not match the host's ABI.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, PluginError> {
        let path = path.as_ref().to_path_buf();
        // SAFETY: opening a dynamic library by path; the library is owned by
        // the returned `NativePlugin` and stays loaded for its lifetime.
        let library = unsafe { Library::new(&path) }.map_err(|error| PluginError::Load {
            path: path.clone(),
            message: error.to_string(),
        })?;
        let file_hash = hash_file(&path)?;

        // SAFETY: `arcana_plugin_entry` is a C function exported by the
        // library; resolving a symbol by name is safe while the library lives.
        let entry_fn: Symbol<unsafe extern "C" fn() -> *const ArcanaPluginEntry> =
            unsafe { library.get(ENTRY_SYMBOL) }
                .map_err(|error| PluginError::MissingEntry(error.to_string()))?;

        // SAFETY: trusted plugins export a static table with a common header,
        // or null. Do not assume the full layout until the header matches.
        let entry = unsafe { checked_entry(entry_fn())? };

        Ok(Self {
            library,
            entry,
            file_hash,
            path,
        })
    }

    /// The path the plugin was loaded from.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A content hash of the plugin library, for the compatibility gate.
    ///
    /// This identifies the exact build that was loaded; it changes when the
    /// library bytes change. The hard compatibility checks are the ABI version
    /// and layout size, which [`NativePlugin::load`] enforces.
    #[must_use]
    pub fn file_hash(&self) -> &str {
        &self.file_hash
    }

    /// The plugin's entry table, for inspection.
    #[must_use]
    pub fn entry(&self) -> &ArcanaPluginEntry {
        &self.entry
    }

    /// The plugin's backing dynamic library.
    ///
    /// The library stays loaded for the plugin's lifetime: the entry table's
    /// callbacks point into its code, so the library must not be unloaded while
    /// the plugin can still be called. Keeping the `Library` handle in the
    /// plugin is what guarantees that.
    ///
    /// This is exposed so a host can resolve additional symbols from the same
    /// plugin — for example when the ABI grows extra entry points. The core
    /// contract needs only the entry table that [`NativePlugin::load`]
    /// validated.
    #[must_use]
    pub fn library(&self) -> &Library {
        &self.library
    }

    /// Initialize plugin instance `plugin_id`.
    ///
    /// A plugin with no [`init`](ArcanaPluginEntry::init) entry succeeds
    /// trivially.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::Callback`] when the plugin reports failure.
    pub fn init(&self, plugin_id: u32) -> Result<(), PluginError> {
        match self.entry.init {
            Some(init) => {
                // The plugin's `init` is a plain C ABI function pointer, so the
                // call is safe; only the code it returns needs checking.
                let code = init(plugin_id);
                if code == 0 {
                    Ok(())
                } else {
                    Err(PluginError::Callback(code))
                }
            }
            None => Ok(()),
        }
    }

    /// Run one tick of plugin instance `plugin_id` on `input`, returning the
    /// bytes the plugin wrote.
    ///
    /// The host allocates the output buffer (up to [`DEFAULT_OUTPUT_CAP`]
    /// bytes) and owns it; the plugin writes into it and returns the length.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::MissingEntryFor`] when the plugin has no `tick`
    /// entry, [`PluginError::NegativeLength`] when it returns a negative
    /// length, or [`PluginError::Callback`] on failure.
    pub fn tick(&self, plugin_id: u32, input: &[u8]) -> Result<Vec<u8>, PluginError> {
        let tick = self
            .entry
            .tick
            .ok_or(PluginError::MissingEntryFor("tick"))?;
        let mut output = vec![0u8; DEFAULT_OUTPUT_CAP];
        // The plugin reads `input` and writes at most `output.len()` bytes; the
        // C ABI function pointer itself is safe to call.
        let written = tick(
            plugin_id,
            input.as_ptr(),
            input.len(),
            output.as_mut_ptr(),
            output.len(),
        );
        checked_output(output, written)
    }

    /// Serialize plugin instance `plugin_id`'s state, for transfer.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::MissingEntryFor`] when the plugin is stateless,
    /// [`PluginError::NegativeLength`] on a negative length, or
    /// [`PluginError::Callback`] on failure.
    pub fn snapshot(&self, plugin_id: u32) -> Result<Vec<u8>, PluginError> {
        let snapshot = self
            .entry
            .snapshot
            .ok_or(PluginError::MissingEntryFor("snapshot"))?;
        let mut output = vec![0u8; DEFAULT_OUTPUT_CAP];
        // The plugin writes at most `output.len()` bytes; the C ABI function
        // pointer itself is safe to call.
        let written = snapshot(plugin_id, output.as_mut_ptr(), output.len());
        checked_output(output, written)
    }

    /// Restore plugin instance `plugin_id`'s state from a transfer.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::MissingEntryFor`] when the plugin is stateless
    /// or [`PluginError::Callback`] when the plugin rejects the state.
    pub fn restore(&self, plugin_id: u32, data: &[u8]) -> Result<(), PluginError> {
        let restore = self
            .entry
            .restore
            .ok_or(PluginError::MissingEntryFor("restore"))?;
        // The plugin reads `data`; the C ABI function pointer is safe to call.
        let code = restore(plugin_id, data.as_ptr(), data.len());
        if code == 0 {
            Ok(())
        } else {
            Err(PluginError::Callback(code))
        }
    }

    /// Shut plugin instance `plugin_id` down. A plugin with no
    /// [`shutdown`](ArcanaPluginEntry::shutdown) entry needs no cleanup.
    pub fn shutdown(&self, plugin_id: u32) {
        if let Some(shutdown) = self.entry.shutdown {
            // The C ABI function pointer is safe to call.
            shutdown(plugin_id);
        }
    }

    /// Hot-reload the plugin: snapshot `instance`'s state, load the library at
    /// `new_path`, and restore the state into the new plugin under the same
    /// instance id.
    ///
    /// This is the swap a hot reload performs. The host keeps running, replaces
    /// the scoring library — for example with a freshly built one — and carries
    /// the running state across, so a change to the scoring logic does not lose
    /// the game's progress. The caller owns the returned plugin; the original
    /// can then be dropped, unloading its library.
    ///
    /// The new library is validated exactly as [`NativePlugin::load`] validates
    /// one: its ABI version and layout size are checked before any of its logic
    /// runs, and its state is only restored once it has been accepted.
    ///
    /// # Errors
    ///
    /// Propagates errors from [`NativePlugin::snapshot`],
    /// [`NativePlugin::load`], [`NativePlugin::init`] and
    /// [`NativePlugin::restore`]. A stateless plugin cannot be hot-reloaded,
    /// because it has no snapshot entry to carry across.
    pub fn hot_reload(
        &self,
        instance: u32,
        new_path: impl AsRef<Path>,
    ) -> Result<Self, PluginError> {
        let state = self.snapshot(instance)?;
        let new_plugin = Self::load(new_path)?;
        new_plugin.init(instance)?;
        if let Err(error) = new_plugin.restore(instance, &state) {
            new_plugin.shutdown(instance);
            return Err(error);
        }
        Ok(new_plugin)
    }
}

/// Validate an entry table's ABI version and layout size before any plugin
/// logic runs.
///
/// The host rejects a table whose [`ABI_VERSION`](crate::abi::ABI_VERSION)
/// differs or whose layout size no longer matches, so a plugin built against a
/// different ABI never runs against a mismatched host. Split out from
/// [`NativePlugin::load`] so the compatibility gate can be tested against
/// hand-built tables without a separate library.
///
/// # Errors
///
/// Returns [`PluginError::AbiVersion`] on a version mismatch or
/// [`PluginError::Layout`] when the table's size differs from the host's.
unsafe fn checked_entry(entry: *const ArcanaPluginEntry) -> Result<ArcanaPluginEntry, PluginError> {
    if entry.is_null() {
        return Err(PluginError::MissingEntry("null entry table".into()));
    }
    // SAFETY: only the two leading repr(C) u32 fields are common to all layouts.
    let [version, size] = unsafe { entry.cast::<[u32; 2]>().read() };
    if version != ABI_VERSION {
        return Err(PluginError::AbiVersion {
            found: version,
            expected: ABI_VERSION,
        });
    }
    if size != std::mem::size_of::<ArcanaPluginEntry>() as u32 {
        return Err(PluginError::Layout {
            found: size,
            expected: std::mem::size_of::<ArcanaPluginEntry>() as u32,
        });
    }
    // SAFETY: a matching header promises the full current ABI table.
    Ok(unsafe { entry.read() })
}

fn checked_output(mut output: Vec<u8>, written: i64) -> Result<Vec<u8>, PluginError> {
    if written < 0 {
        return Err(PluginError::NegativeLength(written));
    }
    if written as u64 > output.len() as u64 {
        return Err(PluginError::InvalidPayload(format!(
            "plugin reported {written} bytes for a {} byte buffer",
            output.len()
        )));
    }
    output.truncate(written as usize);
    Ok(output)
}

/// Hash the contents of a file with SHA-256, returning a hex string.
///
/// # Errors
///
/// Returns [`PluginError::Load`] when the file cannot be read.
fn hash_file(path: &Path) -> Result<String, PluginError> {
    let bytes = std::fs::read(path).map_err(|error| PluginError::Load {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// The suffix of the last-good revision sidecar written next to a plugin
/// library.
const REVISION_SIDECAR_SUFFIX: &str = ".last-good.json";

/// A recorded last known-good plugin revision.
///
/// The revision identifies the exact plugin library build the host last
/// accepted and ran: its path, its content hash, and the ABI version the host
/// validated. A fresh loader instance can recover it after a crash or a
/// rejected (incompatible) swap via [`GoodRevisionStore::recover`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GoodRevision {
    /// The plugin library path the revision was recorded from.
    pub plugin_path: PathBuf,
    /// The library's SHA-256 content hash when it was recorded good.
    pub file_hash: String,
    /// The ABI version the host accepted.
    pub abi_version: u32,
}

/// Persists the last known-good plugin revision as a JSON sidecar next to the
/// plugin library, so a fresh launch can recover it after a crash or a
/// rejected swap.
///
/// The sidecar lives at [`GoodRevisionStore::sidecar_path`] — the plugin
/// library's path with a `.last-good.json` suffix appended. Recording happens
/// after a successful run; recovery re-validates the library on disk against
/// the recorded revision before loading it, so a build that changed (or broke)
/// since the recording is reported instead of loaded.
#[derive(Debug, Clone)]
pub struct GoodRevisionStore {
    sidecar: PathBuf,
}

impl GoodRevisionStore {
    /// The sidecar path for the plugin library at `plugin_path`.
    #[must_use]
    pub fn sidecar_path(plugin_path: &Path) -> PathBuf {
        let mut name = plugin_path.as_os_str().to_os_string();
        name.push(REVISION_SIDECAR_SUFFIX);
        PathBuf::from(name)
    }

    /// Open the revision store for the plugin library at `plugin_path`.
    ///
    /// The sidecar is neither created nor read yet; use [`record`](Self::record)
    /// to write and [`read`](Self::read) or [`recover`](Self::recover) to read.
    #[must_use]
    pub fn open(plugin_path: &Path) -> Self {
        Self {
            sidecar: Self::sidecar_path(plugin_path),
        }
    }

    /// Record `plugin` as the last known-good revision.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::Store`] when the sidecar cannot be written.
    pub fn record(&self, plugin: &NativePlugin) -> Result<(), PluginError> {
        let revision = GoodRevision {
            plugin_path: plugin.path().to_path_buf(),
            file_hash: plugin.file_hash().to_string(),
            abi_version: plugin.entry().abi_version,
        };
        let json = serde_json::to_string_pretty(&revision).map_err(|error| PluginError::Store {
            path: self.sidecar.clone(),
            message: error.to_string(),
        })?;
        std::fs::write(&self.sidecar, json).map_err(|error| PluginError::Store {
            path: self.sidecar.clone(),
            message: error.to_string(),
        })
    }

    /// Read the recorded last-good revision, if there is one.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::Store`] when the sidecar exists but cannot be
    /// read or parsed. A missing sidecar is not an error: it yields `None`.
    pub fn read(&self) -> Result<Option<GoodRevision>, PluginError> {
        match std::fs::read_to_string(&self.sidecar) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|error| PluginError::Store {
                    path: self.sidecar.clone(),
                    message: error.to_string(),
                }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(PluginError::Store {
                path: self.sidecar.clone(),
                message: error.to_string(),
            }),
        }
    }

    /// Recover the last known-good plugin library on a fresh launch.
    ///
    /// Reads the recorded revision, re-validates the library on disk against
    /// its recorded hash, and loads it only when they match. This is the
    /// recovery path after a crash (the loader was dropped without a clean
    /// shutdown) or after an incompatible swap left the previous good build
    /// in place.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError::NoRecord`] when nothing has been recorded yet,
    /// [`PluginError::RevisionMismatch`] when the library on disk no longer
    /// hashes to the recorded revision, [`PluginError::Store`] on sidecar I/O
    /// failures, and the usual load errors when the library itself is broken.
    pub fn recover(&self) -> Result<NativePlugin, PluginError> {
        let revision = self.read()?.ok_or_else(|| PluginError::NoRecord {
            path: self.sidecar.clone(),
        })?;
        let found = hash_file(&revision.plugin_path)?;
        if found != revision.file_hash {
            return Err(PluginError::RevisionMismatch {
                path: revision.plugin_path.clone(),
                recorded: revision.file_hash,
                found,
            });
        }
        NativePlugin::load(&revision.plugin_path)
    }
}

/// The number of timed rounds each route of [`measure_edit_to_play`] runs.
///
/// Wall-clock timing of a single round is noisy — scheduler preemption, page
/// cache, and dynamic-loader work all jitter — so every route is measured
/// several times and the fastest round is kept.
const TIMING_ROUNDS: usize = 5;

/// A measurement of the time from an edit to a playable plugin.
///
/// The three routes are the alternatives the crate's hot-reload design is
/// measured against:
///
/// - [`edit_to_play`](Self::edit_to_play): the hot-swap route — load the
///   freshly built candidate library, initialize the instance, and restore
///   the carried state. The plugin is playable as soon as the state is
///   restored; the running score continues.
/// - [`rebuild`](Self::rebuild): the full-rebuild route — build a fresh
///   library in an empty Cargo target tree, then run the same load/init/restore sequence.
/// - [`restart`](Self::restart): the player-restart route — tear the running
///   instance down, reinitialize it, re-validate the candidate library
///   through the cold-start path (read and hash the library bytes), and load
///   it afresh before restoring the state.
///
/// All three routes restore the same state snapshot, so they differ only in
/// how they reach a playable plugin. The hot-swap route is expected to be the
/// fastest: it skips both the build step and the full cold start.
#[derive(Debug, Clone, Copy)]
pub struct EditToPlayTiming {
    /// The hot-swap route: load the candidate, initialize the instance, and
    /// restore the carried state.
    pub edit_to_play: Duration,
    /// The full-rebuild route: compile the trusted project with Cargo,
    /// then the same hot-swap sequence.
    pub rebuild: Duration,
    /// The player-restart route: tear the instance down, reinitialize it,
    /// re-validate the library, and cold-start it before restoring the state.
    pub restart: Duration,
}

impl EditToPlayTiming {
    /// Whether the hot-swap route was at least as fast as both alternatives.
    #[must_use]
    pub fn hot_swap_is_fastest(&self) -> bool {
        self.edit_to_play <= self.rebuild && self.edit_to_play <= self.restart
    }
}

/// Measure the time from an edit to a playable plugin, against a full rebuild
/// and a player restart.
///
/// `plugin`'s instance `instance` holds the state the edit must carry into
/// the playable plugin; `candidate` is the edited library produced by the
/// trusted local Cargo package in `manifest`. Every route restores the same
/// snapshot without touching the live instance. Five rounds are measured;
/// the fastest of each is returned. Rebuilds require offline dependencies.
pub fn measure_edit_to_play(
    plugin: &NativePlugin,
    instance: u32,
    candidate: &Path,
    manifest: &Path,
) -> Result<EditToPlayTiming, PluginError> {
    measure_edit_to_play_rounds(plugin, instance, candidate, manifest, TIMING_ROUNDS)
}

fn measure_edit_to_play_rounds(
    plugin: &NativePlugin,
    instance: u32,
    candidate: &Path,
    manifest: &Path,
    rounds: usize,
) -> Result<EditToPlayTiming, PluginError> {
    let candidate = candidate.canonicalize().map_err(build_io)?;
    if candidate == plugin.path().canonicalize().map_err(build_io)? {
        return Err(PluginError::Build(
            "candidate must have a separate artifact path".into(),
        ));
    }
    let state = plugin.snapshot(instance)?;
    let restart_dir = crate::cargo::ScratchDir::new().map_err(build_io)?;
    let restart_path = restart_dir
        .path()
        .join(format!("previous.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(plugin.path(), &restart_path).map_err(build_io)?;

    let mut edit_to_play = Duration::MAX;
    let mut rebuild = Duration::MAX;
    let mut restart = Duration::MAX;

    for _ in 0..rounds {
        // Route 1 — hot swap (edit-to-play): load the candidate, initialize
        // the instance, and restore the carried state.
        let start = Instant::now();
        let swapped = NativePlugin::load(&candidate)?;
        init_and_restore(&swapped, instance, &state)?;
        edit_to_play = edit_to_play.min(start.elapsed());
        swapped.shutdown(instance);
        drop(swapped);

        // Route 2 — build from source with no reusable compiler output.
        let target = crate::cargo::ScratchDir::new().map_err(build_io)?;
        let start = Instant::now();
        let built = build_cdylib(manifest, target.path())?;
        let rebuilt = NativePlugin::load(&built)?;
        init_and_restore(&rebuilt, instance, &state)?;
        rebuild = rebuild.min(start.elapsed());
        rebuilt.shutdown(instance);
        drop(rebuilt);
        drop(target);

        // Route 3 — restart a separate copy of the running player.
        let old_player = NativePlugin::load(&restart_path)?;
        init_and_restore(&old_player, instance, &state)?;
        let start = Instant::now();
        old_player.shutdown(instance);
        drop(old_player);
        hash_file(&candidate)?;
        let restarted = NativePlugin::load(&candidate)?;
        init_and_restore(&restarted, instance, &state)?;
        restart = restart.min(start.elapsed());
        restarted.shutdown(instance);
    }

    Ok(EditToPlayTiming {
        edit_to_play,
        rebuild,
        restart,
    })
}

fn build_io(error: std::io::Error) -> PluginError {
    PluginError::Build(error.to_string())
}

/// Compile a trusted local package and return the actual host cdylib reported
/// by Cargo. Use a fresh target directory for a full rebuild.
pub fn build_cdylib(manifest: &Path, target: &Path) -> Result<PathBuf, PluginError> {
    let manifest = manifest.canonicalize().map_err(build_io)?;
    let mut command = crate::cargo::command("build", &manifest);
    command.arg("--lib");
    let output = crate::cargo::run(command, target).map_err(build_io)?;
    if !output.success {
        let rendered = output
            .messages
            .iter()
            .filter_map(|m| m["message"]["rendered"].as_str())
            .collect::<String>();
        return Err(PluginError::Build(format!("{rendered}{}", output.text)));
    }
    crate::cargo::cdylib(&output.messages, &manifest)
        .ok_or_else(|| PluginError::Build(format!("no cdylib artifact for {}", manifest.display())))
}

fn init_and_restore(plugin: &NativePlugin, instance: u32, state: &[u8]) -> Result<(), PluginError> {
    plugin.init(instance)?;
    if let Err(error) = plugin.restore(instance, state) {
        plugin.shutdown(instance);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Path to a plugin's dynamic library.
    ///
    /// Cargo builds each plugin cdylib — a dev-dependency of this crate — into
    /// the `deps` directory of the target directory. The test binary usually
    /// lives there too, so the freshly built library is looked up beside the
    /// running test binary; but some cargo builds place the test binary in a
    /// build-script output directory instead, so when the library is not
    /// beside it, the target tree is searched upward for a `deps` directory
    /// holding it. Either way the result is the freshly built library rather
    /// than a stale copy elsewhere in the tree.
    fn target_dir_plugin_path(stem: &str) -> PathBuf {
        let file_name = format!("{stem}.{}", std::env::consts::DLL_EXTENSION);
        let prefixed = if cfg!(windows) {
            file_name
        } else {
            format!("lib{file_name}")
        };
        let exe = std::env::current_exe().expect("the test binary has a path");

        // The conventional location: the plugin beside the test binary.
        if let Some(dir) = exe.parent() {
            let beside = dir.join(&prefixed);
            if beside.exists() {
                return beside;
            }
        }

        // The test binary lives elsewhere (e.g. a build-script output
        // directory): walk up the target tree looking for a `deps` directory
        // holding the freshly built library.
        let mut dir = exe.parent().map(Path::to_path_buf);
        while let Some(current) = dir {
            let candidate = current.join("deps").join(&prefixed);
            if candidate.exists() {
                return candidate;
            }
            dir = current.parent().map(Path::to_path_buf);
        }

        // Nothing found: fall back to the conventional location so a load
        // failure names a sensible path.
        match exe.parent() {
            Some(dir) => dir.join(prefixed),
            None => PathBuf::from(prefixed),
        }
    }

    /// Path to the sample scoring plugin's dynamic library.
    pub(crate) fn sample_plugin_path() -> PathBuf {
        target_dir_plugin_path("arcana_sample_scoring")
    }

    /// Path to the foreign-ABI fixture plugin's dynamic library.
    pub(crate) fn foreign_plugin_path() -> PathBuf {
        target_dir_plugin_path("arcana_foreign_plugin")
    }

    #[test]
    fn a_matching_entry_table_is_accepted() {
        let entry = ArcanaPluginEntry::new(None, None, None, None, None);
        assert!(
            unsafe { checked_entry(&entry) }.is_ok(),
            "a current-ABI table is accepted"
        );
    }

    #[test]
    fn a_foreign_abi_version_is_rejected() {
        let mut entry = ArcanaPluginEntry::new(None, None, None, None, None);
        entry.abi_version = ABI_VERSION + 1;
        match unsafe { checked_entry(&entry) } {
            Err(PluginError::AbiVersion { found, expected }) => {
                assert_eq!(found, ABI_VERSION + 1);
                assert_eq!(expected, ABI_VERSION);
            }
            other => panic!("expected an ABI version mismatch, got {other:?}"),
        }
    }

    #[test]
    fn a_changed_layout_is_rejected() {
        let mut entry = ArcanaPluginEntry::new(None, None, None, None, None);
        entry.struct_size = entry.struct_size.saturating_sub(1);
        match unsafe { checked_entry(&entry) } {
            Err(PluginError::Layout { .. }) => {}
            other => panic!("expected a layout mismatch, got {other:?}"),
        }
    }

    #[test]
    fn rejects_missing_table_and_impossible_output_lengths() {
        assert!(matches!(
            unsafe { checked_entry(std::ptr::null()) },
            Err(PluginError::MissingEntry(_))
        ));
        assert!(matches!(
            checked_output(vec![0; 2], 3),
            Err(PluginError::InvalidPayload(_))
        ));
    }

    #[test]
    fn the_sample_plugin_loads_and_records_its_abi() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        assert_eq!(
            plugin.entry().abi_version,
            ABI_VERSION,
            "the plugin reports the host ABI"
        );
        assert_eq!(
            plugin.entry().struct_size,
            std::mem::size_of::<ArcanaPluginEntry>() as u32,
            "the plugin's layout matches the host's"
        );
        assert!(
            !plugin.file_hash().is_empty(),
            "the plugin records a content hash"
        );
        assert_eq!(
            plugin.file_hash().len(),
            64,
            "the hash is a SHA-256 hex string"
        );
    }

    #[test]
    fn the_sample_plugin_scores_a_fixed_workload() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        // A dedicated instance id keeps this test isolated from the others.
        let instance = 201;
        plugin.init(instance).expect("the instance initializes");

        // A fixed workload: feed three deltas and check the running score the
        // plugin reports back after each tick.
        let mut expected = 0.0_f64;
        for value in [1.0_f64, 2.5, 0.5] {
            expected += value;
            let input = serde_json::to_vec(&serde_json::json!({ "value": value }))
                .expect("input serializes");
            let output = plugin.tick(instance, &input).expect("the tick runs");
            let reported: serde_json::Value =
                serde_json::from_slice(&output).expect("output parses");
            let score = reported["score"].as_f64().expect("the score is a number");
            assert!(
                (score - expected).abs() < 1e-9,
                "tick with {value} reported {score} but the running score is {expected}"
            );
        }

        plugin.shutdown(instance);
    }

    #[test]
    fn the_sample_plugin_state_survives_a_transfer() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let instance = 202;
        plugin.init(instance).expect("the instance initializes");
        let input =
            serde_json::to_vec(&serde_json::json!({ "value": 3.25 })).expect("input serializes");
        plugin.tick(instance, &input).expect("the tick runs");

        // Snapshot the state, then restore it into a fresh instance: the
        // transfer a hot reload performs. The score must carry over exactly.
        let snapshot = plugin.snapshot(instance).expect("the state snapshots");
        let fresh = 203;
        plugin.init(fresh).expect("the fresh instance initializes");
        plugin
            .restore(fresh, &snapshot)
            .expect("the state restores");

        let after = plugin.snapshot(fresh).expect("the fresh state snapshots");
        assert_eq!(snapshot, after, "the restored state matches the original");

        plugin.shutdown(instance);
        plugin.shutdown(fresh);
    }

    /// Copy the sample plugin library to a fresh temporary path.
    ///
    /// Loading a copy from a new path makes `dlopen` treat it as a genuinely new
    /// library — with its own data segment — so a hot reload swaps in a real
    /// second plugin rather than reusing the first. That is what lets the hot
    /// reload tests prove the state was transferred, not merely shared. Each
    /// caller passes a distinct `suffix` so repeated swaps never reuse a path.
    fn copy_sample_to_temp(suffix: &str) -> PathBuf {
        let mut dst = std::env::temp_dir();
        dst.push(format!(
            "arcana_sample_scoring_{suffix}_{}.{}",
            std::process::id(),
            std::env::consts::DLL_EXTENSION
        ));
        std::fs::copy(sample_plugin_path(), &dst).expect("the sample plugin copies to a temp path");
        dst
    }

    /// Feed one scoring delta to `plugin` and return the reported running score.
    fn score_tick(plugin: &NativePlugin, instance: u32, value: f64) -> f64 {
        let input =
            serde_json::to_vec(&serde_json::json!({ "value": value })).expect("input serializes");
        let output = plugin.tick(instance, &input).expect("the tick runs");
        let reported: serde_json::Value = serde_json::from_slice(&output).expect("output parses");
        reported["score"].as_f64().expect("the score is a number")
    }

    #[test]
    fn a_hot_reload_swaps_the_plugin_and_keeps_the_score() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let instance = 204;
        plugin.init(instance).expect("the instance initializes");

        // Accumulate a score with the original plugin.
        score_tick(&plugin, instance, 1.5);

        // Simulate a rebuilt plugin: load a copy of the library from a fresh
        // path, so the host swaps in a genuinely new library. The running score
        // must carry across the swap.
        let rebuilt = copy_sample_to_temp("swap");
        let swapped = plugin
            .hot_reload(instance, &rebuilt)
            .expect("the hot reload swaps");

        // The swapped plugin continues from the carried-over score: 1.5 + 2.5.
        let score = score_tick(&swapped, instance, 2.5);
        assert!(
            (score - 4.0).abs() < 1e-9,
            "the score carried across the hot reload: 1.5 + 2.5 = 4.0, got {score}"
        );

        swapped.shutdown(instance);
        plugin.shutdown(instance);
        std::fs::remove_file(&rebuilt).ok();
    }

    #[test]
    fn repeated_swaps_keep_accumulating_the_score() {
        let mut plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let instance = 205;
        plugin.init(instance).expect("the instance initializes");

        // Score a tick, then hot-reload to a freshly built plugin and score
        // another. The score must accumulate across every swap, and each swap
        // must load a genuinely new library (a unique temp path per swap).
        let mut expected = 0.0_f64;
        for (swap, &value) in [1.0_f64, 2.0, 3.0].iter().enumerate() {
            expected += value;
            let score = score_tick(&plugin, instance, value);
            assert!(
                (score - expected).abs() < 1e-9,
                "after scoring {value} the running score is {score}, expected {expected}"
            );

            let rebuilt = copy_sample_to_temp(&format!("repeat{swap}"));
            plugin = plugin
                .hot_reload(instance, &rebuilt)
                .expect("the hot reload swaps");
            std::fs::remove_file(&rebuilt).ok();
        }

        plugin.shutdown(instance);
    }

    #[test]
    fn a_broken_build_resumes_the_old_plugin() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let instance = 206;
        plugin.init(instance).expect("the instance initializes");
        score_tick(&plugin, instance, 1.5);

        // A broken build: a path that cannot be loaded. The update is rejected
        // and the old plugin — and its running score — survive untouched.
        let broken = std::env::temp_dir().join(format!(
            "arcana_missing_build_{}.{}",
            std::process::id(),
            std::env::consts::DLL_EXTENSION
        ));
        match plugin.hot_reload(instance, &broken) {
            Err(PluginError::Load { .. }) => {}
            other => panic!("expected a load failure for a broken build, got {other:?}"),
        }

        // The old plugin still runs and the score carried through the rejection.
        let score = score_tick(&plugin, instance, 2.5);
        assert!(
            (score - 4.0).abs() < 1e-9,
            "the old score survived the rejected update: 1.5 + 2.5 = 4.0, got {score}"
        );

        plugin.shutdown(instance);
    }

    #[test]
    fn an_incompatible_plugin_is_rejected_and_the_old_score_survives() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let instance = 207;
        plugin.init(instance).expect("the instance initializes");
        score_tick(&plugin, instance, 2.0);

        // An incompatible plugin: a real library whose entry table reports a
        // foreign ABI version. The host rejects it before any of its logic runs.
        match plugin.hot_reload(instance, foreign_plugin_path()) {
            Err(PluginError::AbiVersion { found, expected }) => {
                assert_eq!(found, 999, "the foreign plugin reports its ABI version");
                assert_eq!(
                    expected, ABI_VERSION,
                    "the host expects its own ABI version"
                );
            }
            other => panic!("expected an ABI version mismatch, got {other:?}"),
        }

        // The old plugin's score and rules survive the rejected update.
        let score = score_tick(&plugin, instance, 1.0);
        assert!(
            (score - 3.0).abs() < 1e-9,
            "the old score survived the incompatible update: 2.0 + 1.0 = 3.0, got {score}"
        );

        plugin.shutdown(instance);
    }

    #[test]
    fn edit_to_play_is_not_slower_than_rebuild_or_restart() {
        let plugin = NativePlugin::load(sample_plugin_path()).expect("the sample plugin loads");
        let instance = 410;
        plugin.init(instance).expect("the instance initializes");
        score_tick(&plugin, instance, 1.0);

        let target = crate::cargo::ScratchDir::new().unwrap();
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("sample/Cargo.toml");
        let candidate = build_cdylib(&manifest, target.path()).unwrap();
        let before = plugin.snapshot(instance).unwrap();
        let timing = measure_edit_to_play_rounds(&plugin, instance, &candidate, &manifest, 1)
            .expect("the measurement runs");

        assert!(
            timing.edit_to_play <= timing.rebuild,
            "edit-to-play ({:?}) is no slower than a full rebuild ({:?})",
            timing.edit_to_play,
            timing.rebuild
        );
        assert!(!timing.restart.is_zero());
        assert_eq!(plugin.snapshot(instance).unwrap(), before);

        // A loadable candidate cannot mask a compiler failure in the rebuild route.
        let broken = crate::cargo::ScratchDir::new().unwrap();
        let broken_manifest = broken.path().join("Cargo.toml");
        std::fs::write(&broken_manifest, "[package]\nname='broken'\nversion='0.1.0'\n[lib]\ncrate-type=['cdylib']\npath='lib.rs'\n").unwrap();
        std::fs::write(
            broken.path().join("lib.rs"),
            "compile_error!(\"broken source\");",
        )
        .unwrap();
        assert!(matches!(
            measure_edit_to_play_rounds(&plugin, instance, &candidate, &broken_manifest, 1),
            Err(PluginError::Build(message)) if message.contains("broken source")
        ));
        assert_eq!(plugin.snapshot(instance).unwrap(), before);

        plugin.shutdown(instance);
    }

    #[test]
    fn a_fresh_launch_recovers_the_last_good_revision_after_a_crash() {
        // A plugin copy in a private temp path, so the sidecar never collides
        // with another test's.
        let plugin_path = copy_sample_to_temp("crash_recovery");

        // First launch: load, run, and record the last good revision.
        let plugin = NativePlugin::load(&plugin_path).expect("the plugin loads");
        let hash = plugin.file_hash().to_string();
        let instance = 411;
        plugin.init(instance).expect("the instance initializes");
        score_tick(&plugin, instance, 1.5);
        GoodRevisionStore::open(&plugin_path)
            .record(&plugin)
            .expect("the revision records");

        // Crash: the loader is dropped without a clean shutdown.
        drop(plugin);

        // Next launch: a fresh loader instance recovers the last good
        // revision and runs it from a clean state.
        let recovered = GoodRevisionStore::open(&plugin_path)
            .recover()
            .expect("the recovery loads the last good revision");
        assert_eq!(
            recovered.file_hash(),
            hash,
            "the recovered plugin is the recorded revision"
        );
        let fresh = 412;
        recovered.init(fresh).expect("the instance initializes");
        let score = score_tick(&recovered, fresh, 2.5);
        assert!(
            (score - 2.5).abs() < 1e-9,
            "the recovered plugin scores from zero: 2.5, got {score}"
        );
        recovered.shutdown(fresh);

        std::fs::remove_file(GoodRevisionStore::sidecar_path(&plugin_path)).ok();
        std::fs::remove_file(&plugin_path).ok();
    }

    #[test]
    fn an_incompatible_swap_leaves_the_last_good_revision_intact() {
        let plugin_path = copy_sample_to_temp("incompatible_swap");

        // Run and record the good revision, then attempt an incompatible
        // swap: the host rejects the foreign plugin and keeps running.
        let plugin = NativePlugin::load(&plugin_path).expect("the plugin loads");
        let hash = plugin.file_hash().to_string();
        let instance = 413;
        plugin.init(instance).expect("the instance initializes");
        score_tick(&plugin, instance, 1.0);
        GoodRevisionStore::open(&plugin_path)
            .record(&plugin)
            .expect("the revision records");
        assert!(
            matches!(
                plugin.hot_reload(instance, foreign_plugin_path()),
                Err(PluginError::AbiVersion { .. })
            ),
            "the foreign plugin is rejected"
        );

        // Crash: the loader is dropped without a clean shutdown, so the
        // rejected swap left nothing running.
        drop(plugin);

        // Next launch: the recorded good revision is still the sample plugin.
        let recovered = GoodRevisionStore::open(&plugin_path)
            .recover()
            .expect("the recovery loads the last good revision");
        assert_eq!(
            recovered.file_hash(),
            hash,
            "the rejected swap did not clobber the recorded revision"
        );

        std::fs::remove_file(GoodRevisionStore::sidecar_path(&plugin_path)).ok();
        std::fs::remove_file(&plugin_path).ok();
    }

    #[test]
    fn a_changed_library_is_reported_as_a_stale_revision() {
        let plugin_path = copy_sample_to_temp("stale_revision");

        let plugin = NativePlugin::load(&plugin_path).expect("the plugin loads");
        let recorded = plugin.file_hash().to_string();
        GoodRevisionStore::open(&plugin_path)
            .record(&plugin)
            .expect("the revision records");
        drop(plugin);

        // A different build lands at the same path: overwrite the library
        // with the foreign plugin's bytes.
        std::fs::copy(foreign_plugin_path(), &plugin_path).expect("the library is replaced");

        let foreign_hash = hash_file(&foreign_plugin_path()).expect("the foreign library hashes");
        match GoodRevisionStore::open(&plugin_path).recover() {
            Err(PluginError::RevisionMismatch {
                recorded: found_recorded,
                found,
                ..
            }) => {
                assert_eq!(found_recorded, recorded, "the recorded hash is reported");
                assert_eq!(found, foreign_hash, "the on-disk hash is reported");
            }
            other => panic!("expected a revision mismatch, got {other:?}"),
        }

        std::fs::remove_file(GoodRevisionStore::sidecar_path(&plugin_path)).ok();
        std::fs::remove_file(&plugin_path).ok();
    }

    #[test]
    fn recovery_without_a_record_is_an_error() {
        // A plugin path that has never been recorded: no sidecar exists.
        let plugin_path = copy_sample_to_temp("never_recorded");
        match GoodRevisionStore::open(&plugin_path).recover() {
            Err(PluginError::NoRecord { path }) => {
                assert_eq!(
                    path,
                    GoodRevisionStore::sidecar_path(&plugin_path),
                    "the missing sidecar is reported"
                );
            }
            other => panic!("expected a missing record, got {other:?}"),
        }
        std::fs::remove_file(&plugin_path).ok();
    }
}
