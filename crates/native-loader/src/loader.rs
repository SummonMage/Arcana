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

        // SAFETY: the symbol returns a pointer to a static entry table that
        // lives as long as the library; dereferencing it once to copy the
        // table is safe.
        let entry = unsafe { &*entry_fn() };
        check_entry(entry)?;

        Ok(Self {
            library,
            entry: *entry,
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
        if written < 0 {
            return Err(PluginError::NegativeLength(written));
        }
        output.truncate(written as usize);
        Ok(output)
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
        if written < 0 {
            return Err(PluginError::NegativeLength(written));
        }
        output.truncate(written as usize);
        Ok(output)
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
        new_plugin.restore(instance, &state)?;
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
fn check_entry(entry: &ArcanaPluginEntry) -> Result<(), PluginError> {
    if entry.abi_version != ABI_VERSION {
        return Err(PluginError::AbiVersion {
            found: entry.abi_version,
            expected: ABI_VERSION,
        });
    }
    if entry.struct_size != std::mem::size_of::<ArcanaPluginEntry>() as u32 {
        return Err(PluginError::Layout {
            found: entry.struct_size,
            expected: std::mem::size_of::<ArcanaPluginEntry>() as u32,
        });
    }
    Ok(())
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Path to a plugin's dynamic library.
    ///
    /// Cargo builds each plugin cdylib — a dev-dependency of this crate — into
    /// the `deps` directory of the target directory, the same directory the test
    /// binary itself lives in. Stepping up one level from the running test
    /// binary finds the freshly built library wherever the target directory
    /// lives, rather than a stale copy elsewhere in the target tree.
    fn target_dir_plugin_path(stem: &str) -> PathBuf {
        let file_name = format!("{stem}.{}", std::env::consts::DLL_EXTENSION);
        let prefixed = if cfg!(windows) {
            file_name
        } else {
            format!("lib{file_name}")
        };
        let mut path = std::env::current_exe().expect("the test binary has a path");
        path.pop(); // the deps directory the test binary and the plugin both live in
        path.push(prefixed);
        path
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
            check_entry(&entry).is_ok(),
            "a current-ABI table is accepted"
        );
    }

    #[test]
    fn a_foreign_abi_version_is_rejected() {
        let mut entry = ArcanaPluginEntry::new(None, None, None, None, None);
        entry.abi_version = ABI_VERSION + 1;
        match check_entry(&entry) {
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
        match check_entry(&entry) {
            Err(PluginError::Layout { .. }) => {}
            other => panic!("expected a layout mismatch, got {other:?}"),
        }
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
}
