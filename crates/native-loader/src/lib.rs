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
pub mod loader;
pub mod scoring;

pub use abi::{ArcanaPluginEntry, ABI_VERSION};
pub use loader::{NativePlugin, PluginError, DEFAULT_OUTPUT_CAP, ENTRY_SYMBOL};
pub use scoring::{run_scoring, run_scoring_with, ScoringBaseline, SCORING_WORKLOAD};