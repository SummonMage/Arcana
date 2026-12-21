//! A [`Guest`] backed by a wasmtime guest module speaking the `arcana_step`
//! ABI (see `crates/wasm-host/README.md` for the full contract).

use std::path::Path;
use wasmtime::{Caller, Engine, Func, Linker, Memory, Module, Store, Val};

use arcana_gameplay_sdk::Command;

use crate::guest::{Guest, GuestError};

/// Byte offset into guest linear memory where the host writes the step input
/// JSON. The guest must keep its static data and heap below this offset; the
/// example guest reserves a small static output buffer and stays far below.
pub const INPUT_BASE: usize = 1024 * 1024; // 1 MiB

/// Name of the required guest export: the step entry point.
pub const STEP_EXPORT: &str = "arcana_step";
/// Name of the required guest export: the linear memory.
pub const MEMORY_EXPORT: &str = "memory";
/// Import module the guest uses for host-provided hooks.
pub const HOST_MODULE: &str = "arcana";
/// Name of the optional host-provided logging hook the guest may import.
pub const LOG_EXPORT: &str = "arcana_log";

/// A wasm memory page is 64 KiB.
const PAGE_SIZE: u64 = 65536;

/// Per-instance host state carried in the wasmtime [`Store`].
struct GuestState {
    log: Vec<String>,
}

/// A guest loaded from a compiled wasm module.
///
/// The module must export:
///
/// - `memory` — the guest linear memory;
/// - `arcana_step(input_ptr: i64, input_len: i64) -> i64` — the step entry
///   point described in the crate docs.
///
/// It may import `arcana_log(ptr: i64, len: i64)` from the `"arcana"` module
/// to emit log lines, which [`Guest::drain_log`] surfaces.
pub struct WasmGuest {
    store: Store<GuestState>,
    memory: Memory,
    step: Func,
}

impl WasmGuest {
    /// Load and instantiate a guest from a `.wasm` file on disk.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, GuestError> {
        let engine = Engine::default();
        let module = Module::from_file(&engine, path.as_ref())
            .map_err(|e| GuestError::ModuleLoad(e.to_string()))?;
        Self::from_module(&engine, &module)
    }

    /// Load and instantiate a guest from in-memory wasm bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, GuestError> {
        let engine = Engine::default();
        let module =
            Module::new(&engine, bytes).map_err(|e| GuestError::ModuleLoad(e.to_string()))?;
        Self::from_module(&engine, &module)
    }

    fn from_module(engine: &Engine, module: &Module) -> Result<Self, GuestError> {
        let mut linker: Linker<GuestState> = Linker::new(engine);
        linker
            .func_wrap(
                HOST_MODULE,
                LOG_EXPORT,
                |mut caller: Caller<'_, GuestState>, ptr: i64, len: i64| {
                    // Read the log line the guest pointed at, then record it.
                    let mut buf = vec![0u8; len.max(0) as usize];
                    if let Some(memory) = caller
                        .get_export(MEMORY_EXPORT)
                        .and_then(|e| e.into_memory())
                    {
                        let _ = memory.read(&caller, ptr.max(0) as usize, &mut buf);
                    }
                    caller
                        .data_mut()
                        .log
                        .push(String::from_utf8_lossy(&buf).into_owned());
                },
            )
            .map_err(|e| GuestError::Instantiation(e.to_string()))?;

        let mut store = Store::new(engine, GuestState { log: Vec::new() });
        let instance = linker
            .instantiate(&mut store, module)
            .map_err(|e| GuestError::Instantiation(e.to_string()))?;
        let memory = instance
            .get_memory(&mut store, MEMORY_EXPORT)
            .ok_or(GuestError::MissingExport(MEMORY_EXPORT))?;
        let step = instance
            .get_func(&mut store, STEP_EXPORT)
            .ok_or(GuestError::MissingExport(STEP_EXPORT))?;
        Ok(Self {
            store,
            memory,
            step,
        })
    }

    /// Ensure guest linear memory is at least `needed` bytes, growing it if
    /// necessary.
    fn ensure_memory(&mut self, needed: usize) -> Result<(), GuestError> {
        let current_pages = self.memory.size(&self.store);
        let needed_pages = (needed as u64).div_ceil(PAGE_SIZE);
        if current_pages < needed_pages {
            self.memory
                .grow(&mut self.store, needed_pages - current_pages)
                .map_err(|e| GuestError::MemoryAccess(e.to_string()))?;
        }
        Ok(())
    }

    /// Log messages the guest emitted via `arcana_log` since the last drain.
    pub fn drain_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.store.data_mut().log)
    }
}

impl Guest for WasmGuest {
    fn step(&mut self, snapshot_json: &str, events_json: &str) -> Result<Vec<Command>, GuestError> {
        // Build the step input wrapper the guest expects:
        //   {"snapshot": <Snapshot json>, "events": [<Event json>, ...]}
        // Both inputs are already serialized JSON, so splicing them in is
        // valid without re-parsing.
        let input = format!(
            r#"{{"snapshot":{},"events":{}}}"#,
            snapshot_json, events_json
        );
        let input_bytes = input.as_bytes();

        self.ensure_memory(INPUT_BASE + input_bytes.len())?;
        self.memory
            .write(&mut self.store, INPUT_BASE, input_bytes)
            .map_err(|e| GuestError::MemoryAccess(e.to_string()))?;

        let mut results = [Val::I64(0)];
        self.step
            .call(
                &mut self.store,
                &[
                    Val::I64(INPUT_BASE as i64),
                    Val::I64(input_bytes.len() as i64),
                ],
                &mut results,
            )
            .map_err(|e| GuestError::Trap(e.to_string()))?;

        let packed = match results[0] {
            Val::I64(v) => v,
            other => {
                return Err(GuestError::BadOutput(format!(
                    "arcana_step returned {:?}, expected i64",
                    other
                )))
            }
        };
        if packed == 0 {
            return Ok(Vec::new());
        }
        let ptr = (packed >> 32) as usize;
        let len = (packed & 0xFFFF_FFFF) as usize;
        if ptr == 0 || len == 0 {
            return Ok(Vec::new());
        }
        let mut buf = vec![0u8; len];
        self.memory
            .read(&self.store, ptr, &mut buf)
            .map_err(|e| GuestError::MemoryAccess(e.to_string()))?;
        let commands: Vec<Command> =
            serde_json::from_slice(&buf).map_err(|e| GuestError::BadJson(e.to_string()))?;
        Ok(commands)
    }

    fn drain_log(&mut self) -> Vec<String> {
        self.drain_log()
    }
}
