//! A fixture plugin built against a foreign ABI version.
//!
//! This crate exists so the loader's compatibility gate is tested against a real
//! dynamic library, not only a hand-built entry table: the host resolves its
//! entry symbol, reads the table, and rejects it before any plugin logic runs
//! because the reported [`ABI_VERSION`](arcana_native_loader::ABI_VERSION)
//! differs from the one the host supports. It carries no behaviour — the
//! callbacks are never reached.

// Exporting the entry symbol with `#[no_mangle]` trips the declaration lint the
// workspace's `unsafe_code = "warn"` setting enables. This fixture is otherwise
// free of `unsafe`.
#![allow(unsafe_code)]

use arcana_native_loader::abi::ArcanaPluginEntry;

/// The foreign ABI version this fixture claims.
///
/// The host supports [`arcana_native_loader::ABI_VERSION`], so a table stamped
/// with this version is rejected on load.
const FOREIGN_ABI_VERSION: u32 = 999;

/// The fixture's entry table, stamped with the foreign ABI version and the real
/// layout size, so only the version check trips.
static ENTRY: ArcanaPluginEntry = ArcanaPluginEntry {
    abi_version: FOREIGN_ABI_VERSION,
    struct_size: std::mem::size_of::<ArcanaPluginEntry>() as u32,
    init: None,
    tick: None,
    snapshot: None,
    restore: None,
    shutdown: None,
};

/// The symbol the host resolves to load this plugin.
#[no_mangle]
pub extern "C" fn arcana_plugin_entry() -> *const ArcanaPluginEntry {
    &ENTRY
}
