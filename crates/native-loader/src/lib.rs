//! Trusted native plugin loading for Arcana.
//!
//! A native plugin is a dynamic library written in Rust (or any language that
//! can export C ABI) that Arcana loads at runtime and calls into every tick.
//! This crate is the host half: it defines the [versioned, C-compatible entry
//! table](abi) a plugin exports, and the [`NativePlugin`] loader that
//! validates and calls it. The sample scoring plugin in `sample/` is the
//! reference implementation; MAGE generates the same kind of plugin later.
//!
//! # The contract
//!
//! A plugin library exports one symbol, `arcana_plugin_entry`, returning a
//! pointer to an [`ArcanaPluginEntry`]. The host reads the table's
//! `abi_version` and `struct_size` **before** calling any plugin logic and
//! rejects a table it does not understand, so a plugin built against a
//! different ABI never runs against a mismatched host.
//!
//! Every value crosses the boundary as a host-owned byte buffer with an
//! explicit length. The table exchanges no Rust trait objects and no Bevy
//! world pointers — only scalars, raw byte pointers and lengths, and C
//! function pointers.
//!
//! # Trust
//!
//! Native plugins are trusted: they run in-process with the host and a crash
//! can take down the process. This is not a sandbox for downloaded games; the
//! loader's job is to make plugin iteration cheap and to record the hash and
//! ABI of what ran, so a compatible swap can replace scoring during play.
//!
//! # Platform support
//!
//! Loading goes through `libloading`, so a plugin is a platform dynamic
//! library — `.so` on Linux, `.dll` on Windows, `.dylib` on macOS — and the
//! host resolves the right extension for the target it runs on. The supported
//! targets are the ones the workspace builds for:
//!
//! | Target | Plugin file |
//! | --- | --- |
//! | `x86_64-unknown-linux-gnu` | `lib<name>.so` |
//! | `aarch64-unknown-linux-gnu` | `lib<name>.so` |
//! | `x86_64-pc-windows-msvc` | `<name>.dll` |
//! | `aarch64-pc-windows-msvc` | `<name>.dll` |
//! | `x86_64-apple-darwin` | `lib<name>.dylib` |
//! | `aarch64-apple-darwin` | `lib<name>.dylib` |
//!
//! The entry table and the calling convention are plain C ABI, so a plugin
//! written in another language that exports `arcana_plugin_entry` loads the
//! same way. The ABI is only verified on the target the host runs on; the other
//! targets share the same table layout.
//!
//! # Hot reload and restart-only cases
//!
//! [`NativePlugin::hot_reload`] swaps a running plugin for a freshly built one
//! at a tick boundary: it snapshots the instance state, loads the candidate —
//! which is validated against the ABI before any of its logic runs — and
//! restores the state. The world keeps running, so scoring can change during
//! play without a reset.
//!
//! A swap is **restart-only** when the candidate cannot take the state, or when
//! the change is not an in-place swap at all. In each case the host falls back
//! to a restart, and the last good revision is recorded (by
//! [`NativePlugin::file_hash`]) so the next launch can recover from it:
//!
//! - The plugin's [`ABI_VERSION`](abi::ABI_VERSION) differs from the host's, or
//!   its entry layout size no longer matches — an incompatible plugin, rejected
//!   before any of its logic runs.
//! - The candidate library cannot be loaded — a broken build. The old plugin
//!   resumes on this recoverable failure.
//! - The instance state cannot be migrated — a stateless plugin has no
//!   snapshot to carry, or the stored state no longer parses into the new
//!   plugin's state format.
//! - Adding or removing a plugin, rather than replacing one instance's
//!   library. Only a like-for-like swap of the same instance is hot-reloadable.
//!
//! A native crash can take down the process, which is why restart stays the
//! fallback: persistence of the last good revision is what makes recovery on
//! the next launch possible. [`GoodRevisionStore`] records the last good
//! revision as a JSON sidecar next to the plugin library, and a fresh loader
//! instance recovers it with [`GoodRevisionStore::recover`] — after a crash or
//! a rejected swap.
//!
//! The cost of this design is measurable: [`measure_edit_to_play`] times the
//! edit-to-play hot-swap route against a full rebuild and a player restart,
//! keeping the fastest of several rounds so the comparison is stable. The hot
//! swap is expected to be the fastest route — it skips both the build step and
//! the full cold start.
//!
//! # Quick start
//!
//! ```no_run
//! use arcana_native_loader::NativePlugin;
//!
//! # fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let plugin = NativePlugin::load("libarcana_sample_scoring.so")?;
//! plugin.init(0)?;
//! // Each tick the plugin reads a host-owned buffer and writes one back.
//! let output = plugin.tick(0, br#"{"value": 1.5}"#)?;
//! plugin.shutdown(0);
//! # Ok(())
//! # }
//! ```

// The C ABI boundary — resolving the entry symbol and dereferencing the table
// it returns — inherently needs `unsafe`. The safe surface is the `NativePlugin`
// methods; the raw pointers never escape them.
#![allow(unsafe_code)]

pub mod abi;
pub mod cargo;
pub mod loader;
pub mod scoring;

pub use abi::{ArcanaPluginEntry, ABI_VERSION};
pub use loader::{
    measure_edit_to_play, EditToPlayTiming, GoodRevision, GoodRevisionStore, NativePlugin,
    PluginError, DEFAULT_OUTPUT_CAP, ENTRY_SYMBOL,
};
pub use scoring::{run_scoring, run_scoring_with, ScoringBaseline, SCORING_WORKLOAD};
