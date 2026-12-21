//! The versioned, C-compatible entry table a native plugin exports.
//!
//! A plugin is a dynamic library that exports one symbol,
//! [`arcana_plugin_entry`][crate::loader], returning a pointer to an
//! [`ArcanaPluginEntry`]. The host reads the table's `abi_version` and
//! `struct_size` **before** calling any plugin logic and rejects a table it
//! does not understand, so a plugin built against a different ABI never runs
//! against a mismatched host.
//!
//! Every value crosses the boundary as a host-owned byte buffer with an
//! explicit length. The table exchanges no Rust trait objects and no Bevy
//! world pointers — only `u32`/`i32`/`i64` scalars, raw byte pointers and
//! lengths, and C function pointers — so the boundary is plain C ABI.

/// The ABI version of the native plugin entry table.
///
/// The host rejects any plugin whose `abi_version` differs, before calling
/// plugin logic. Bump this whenever the table's layout or calling convention
/// changes in a way a host cannot migrate automatically.
pub const ABI_VERSION: u32 = 1;

/// Initialize a plugin instance.
///
/// Returns `0` on success and a non-zero code on failure. `plugin_id` is an
/// opaque instance handle chosen by the host.
pub type InitFn = extern "C" fn(plugin_id: u32) -> i32;

/// Run one tick of a plugin instance.
///
/// The host owns both buffers: `input` holds `input_len` bytes to read, and
/// `output` has room for `output_cap` bytes to write. The plugin returns the
/// number of bytes it wrote, or `-1` on failure.
pub type TickFn = extern "C" fn(
    plugin_id: u32,
    input: *const u8,
    input_len: usize,
    output: *mut u8,
    output_cap: usize,
) -> i64;

/// Serialize a plugin instance's state into a host-owned buffer.
///
/// Returns the number of bytes written, or `-1` if the state does not fit in
/// `output_cap` bytes. Used to transfer state across a hot reload.
pub type SnapshotFn = extern "C" fn(plugin_id: u32, output: *mut u8, output_cap: usize) -> i64;

/// Restore a plugin instance's state from a host-owned buffer.
///
/// Returns `0` on success and a non-zero code on failure. Used to migrate
/// state into a freshly loaded plugin version.
pub type RestoreFn = extern "C" fn(plugin_id: u32, data: *const u8, data_len: usize) -> i32;

/// Shut a plugin instance down.
pub type ShutdownFn = extern "C" fn(plugin_id: u32);

/// A versioned, C-compatible entry table that a native plugin exports.
///
/// The host validates [`abi_version`](Self::abi_version) and
/// [`struct_size`](Self::struct_size) before calling any callback, so a
/// plugin built against a different ABI is rejected up front. Callbacks left
/// as `None` are simply unavailable: a plugin that needs no initialization or
/// cleanup omits those entries, and a stateless plugin omits
/// [`snapshot`](Self::snapshot)/[`restore`](Self::restore).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ArcanaPluginEntry {
    /// The ABI version of this table; must match
    /// [`ABI_VERSION`](crate::abi::ABI_VERSION).
    pub abi_version: u32,
    /// The size of this table in bytes, so a host can detect a layout change
    /// even when the version happens to match.
    pub struct_size: u32,
    /// Initialize an instance, or `None` when the plugin needs no setup.
    pub init: Option<InitFn>,
    /// Run one tick, or `None` when the plugin does no per-tick work.
    pub tick: Option<TickFn>,
    /// Serialize instance state for transfer, or `None` when stateless.
    pub snapshot: Option<SnapshotFn>,
    /// Restore instance state from a transfer, or `None` when stateless.
    pub restore: Option<RestoreFn>,
    /// Shut an instance down, or `None` when the plugin needs no cleanup.
    pub shutdown: Option<ShutdownFn>,
}

impl ArcanaPluginEntry {
    /// Build an entry table stamped with the current [`ABI_VERSION`] and the
    /// table's layout size.
    ///
    /// Plugins use this so `abi_version` and `struct_size` always describe the
    /// table the host is compiling against, rather than being hand-written and
    /// left to drift.
    #[must_use]
    pub const fn new(
        init: Option<InitFn>,
        tick: Option<TickFn>,
        snapshot: Option<SnapshotFn>,
        restore: Option<RestoreFn>,
        shutdown: Option<ShutdownFn>,
    ) -> Self {
        Self {
            abi_version: ABI_VERSION,
            struct_size: std::mem::size_of::<ArcanaPluginEntry>() as u32,
            init,
            tick,
            snapshot,
            restore,
            shutdown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_table_is_c_layout() {
        // The table must be a plain C aggregate: two u32s followed by five
        // optional C function pointers, with no padding surprises beyond the
        // pointer alignment the C compiler applies.
        assert_eq!(
            std::mem::size_of::<ArcanaPluginEntry>() % std::mem::align_of::<usize>(),
            0
        );
        let entry = ArcanaPluginEntry::new(None, None, None, None, None);
        assert_eq!(entry.abi_version, ABI_VERSION);
        assert_eq!(
            entry.struct_size,
            std::mem::size_of::<ArcanaPluginEntry>() as u32
        );
    }

    #[test]
    fn abi_version_is_a_stable_constant() {
        // The compatibility gate keys on this; changing it is a deliberate ABI
        // break that hosts must acknowledge.
        assert_eq!(ABI_VERSION, 1);
    }
}
