//! A [`Guest`] backed by a wasmtime guest module speaking the `arcana_step`
//! ABI (see `crates/wasm-host/README.md` for the full contract).

use std::path::Path;
use wasmtime::{
    Caller, Config, Engine, Func, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder,
    Val,
};

use arcana_gameplay_sdk::Command;

use crate::guest::{Guest, GuestError};

/// Byte offset into guest linear memory where the host writes the step input
/// JSON. The guest must keep its static data and heap below this offset; the
/// example guest reserves a small static output buffer and stays far below.
pub const INPUT_BASE: usize = 1024 * 1024; // 1 MiB

/// Name of the required guest export: the step entry point.
pub const STEP_EXPORT: &str = "arcana_step";
/// Optional guest-managed storage for the next step's input.
pub const ALLOC_INPUT_EXPORT: &str = "arcana_alloc_input";
/// Name of the required guest export: the linear memory.
pub const MEMORY_EXPORT: &str = "memory";
/// Import module the guest uses for host-provided hooks.
pub const HOST_MODULE: &str = "arcana";
/// Name of the optional host-provided logging hook the guest may import.
pub const LOG_EXPORT: &str = "arcana_log";

/// A wasm memory page is 64 KiB.
const PAGE_SIZE: u64 = 65536;
const FUEL_PER_CALL: u64 = 10_000_000;
const MAX_LOG_BYTES: usize = 64 * 1024;
const MAX_RESULT_BYTES: usize = 1024 * 1024;

fn engine() -> Result<Engine, GuestError> {
    Engine::new(Config::new().consume_fuel(true)).map_err(|e| GuestError::ModuleLoad(e.to_string()))
}

/// Per-instance host state carried in the wasmtime [`Store`].
struct GuestState {
    log: Vec<String>,
    log_bytes: usize,
    limits: StoreLimits,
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
///
/// # Memory budget
///
/// A guest may be capped at a maximum linear-memory size with
/// [`WasmGuestBuilder::max_memory_bytes`]. When the guest (or the host's input
/// buffer) would need more memory than the cap, [`Guest::step`] returns
/// [`GuestError::MemoryLimitExceeded`] instead of growing further — the
/// "excessive allocation" half of the deny-ambient-resources box. The default
/// is 64 MiB. Store limits also apply during instantiation and guest growth.
pub struct WasmGuest {
    store: Store<GuestState>,
    memory: Memory,
    step: Func,
    alloc_input: Option<wasmtime::TypedFunc<i64, i64>>,
    max_memory_bytes: u64,
    fuel_per_call: u64,
}

/// Telemetry from a successful Wasm step, excluding guest compilation.
#[derive(Debug, Clone, Copy)]
pub struct WasmStepMetrics {
    /// Bytes written to guest memory, including the JSON envelope.
    pub input_bytes: usize,
    /// Bytes read directly from the guest's result buffer.
    pub output_bytes: usize,
    /// Wall time inside `arcana_step`, excluding host setup and result parsing.
    pub execution_wall: std::time::Duration,
}

/// A builder for [`WasmGuest`] that sets the per-guest memory budget.
///
/// ```ignore
/// let guest = WasmGuestBuilder::new()
///     .max_memory_bytes(8 * 1024 * 1024)
///     .load("guest.wasm")?;
/// ```
#[derive(Debug, Clone)]
pub struct WasmGuestBuilder {
    max_memory_bytes: u64,
    fuel_per_call: u64,
}

impl Default for WasmGuestBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl WasmGuestBuilder {
    /// A builder with a 64 MiB memory budget.
    pub fn new() -> Self {
        Self {
            max_memory_bytes: 64 * 1024 * 1024,
            fuel_per_call: FUEL_PER_CALL,
        }
    }

    /// Cap the guest's linear memory at `bytes`. Any step that would need more
    /// memory than this returns [`GuestError::MemoryLimitExceeded`].
    pub fn max_memory_bytes(mut self, bytes: u64) -> Self {
        self.max_memory_bytes = bytes;
        self
    }

    /// Set an explicit instruction budget per call for a known workload.
    pub fn fuel_per_call(mut self, fuel: u64) -> Self {
        self.fuel_per_call = fuel;
        self
    }

    /// Load and instantiate a guest from a `.wasm` file on disk.
    pub fn load(self, path: impl AsRef<Path>) -> Result<WasmGuest, GuestError> {
        let engine = engine()?;
        let module = Module::from_file(&engine, path.as_ref())
            .map_err(|e| GuestError::ModuleLoad(e.to_string()))?;
        WasmGuest::from_module(&engine, &module, self.max_memory_bytes, self.fuel_per_call)
    }

    /// Load and instantiate a guest from in-memory wasm bytes.
    pub fn from_bytes(self, bytes: &[u8]) -> Result<WasmGuest, GuestError> {
        let engine = engine()?;
        let module =
            Module::new(&engine, bytes).map_err(|e| GuestError::ModuleLoad(e.to_string()))?;
        WasmGuest::from_module(&engine, &module, self.max_memory_bytes, self.fuel_per_call)
    }
}

impl WasmGuest {
    /// Load a guest from disk with the default 64 MiB memory budget.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, GuestError> {
        WasmGuestBuilder::new().load(path)
    }

    /// Load a guest from bytes with the default 64 MiB memory budget.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, GuestError> {
        WasmGuestBuilder::new().from_bytes(bytes)
    }

    fn from_module(
        engine: &Engine,
        module: &Module,
        max_memory_bytes: u64,
        fuel_per_call: u64,
    ) -> Result<Self, GuestError> {
        let mut linker: Linker<GuestState> = Linker::new(engine);
        linker
            .func_wrap(
                HOST_MODULE,
                LOG_EXPORT,
                |mut caller: Caller<'_, GuestState>, ptr: i64, len: i64| -> wasmtime::Result<()> {
                    let ptr = usize::try_from(ptr)?;
                    let len = usize::try_from(len)?;
                    // Charge even empty lines, and validate before allocating.
                    if len >= MAX_LOG_BYTES - caller.data().log_bytes {
                        return Err(wasmtime::Error::msg("guest log budget exceeded"));
                    }
                    let memory = caller
                        .get_export(MEMORY_EXPORT)
                        .and_then(|e| e.into_memory())
                        .ok_or_else(|| wasmtime::Error::msg("missing log memory"))?;
                    let bytes = memory
                        .data(&caller)
                        .get(ptr..)
                        .and_then(|tail| tail.get(..len))
                        .ok_or_else(|| wasmtime::Error::msg("log outside guest memory"))?;
                    let line = String::from_utf8_lossy(bytes).into_owned();
                    caller.data_mut().log_bytes += len + 1;
                    caller.data_mut().log.push(line);
                    Ok(())
                },
            )
            .map_err(|e| GuestError::Instantiation(e.to_string()))?;

        let limits = StoreLimitsBuilder::new()
            .memory_size(usize::try_from(max_memory_bytes).unwrap_or(usize::MAX))
            .memories(1)
            .tables(1)
            .table_elements(100_000)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(
            engine,
            GuestState {
                log: Vec::new(),
                log_bytes: 0,
                limits,
            },
        );
        store.limiter(|state| &mut state.limits);
        store
            .set_fuel(fuel_per_call)
            .map_err(|e| GuestError::Instantiation(e.to_string()))?;
        let instance = linker
            .instantiate(&mut store, module)
            .map_err(|e| GuestError::Instantiation(e.to_string()))?;
        let memory = instance
            .get_memory(&mut store, MEMORY_EXPORT)
            .ok_or(GuestError::MissingExport(MEMORY_EXPORT))?;
        let step = instance
            .get_func(&mut store, STEP_EXPORT)
            .ok_or(GuestError::MissingExport(STEP_EXPORT))?;
        let alloc_input = if instance
            .get_export(&mut store, ALLOC_INPUT_EXPORT)
            .is_some()
        {
            Some(
                instance
                    .get_typed_func(&mut store, ALLOC_INPUT_EXPORT)
                    .map_err(|e| GuestError::Instantiation(e.to_string()))?,
            )
        } else {
            None
        };
        Ok(Self {
            store,
            memory,
            step,
            alloc_input,
            max_memory_bytes,
            fuel_per_call,
        })
    }

    /// The configured linear-memory budget in bytes (`u64::MAX` = unbounded).
    pub fn max_memory_bytes(&self) -> u64 {
        self.max_memory_bytes
    }

    /// Current logical linear-memory size, not process RSS or resident pages.
    /// Wasm memories never shrink, so this also gives their peak logical size.
    pub fn linear_memory_bytes(&self) -> u64 {
        self.memory.size(&self.store) * PAGE_SIZE
    }

    /// Ensure guest linear memory is at least `needed` bytes, growing it if
    /// necessary. Returns [`GuestError::MemoryLimitExceeded`] when `needed`
    /// exceeds the configured budget rather than growing past it.
    fn ensure_memory(&mut self, needed: usize) -> Result<(), GuestError> {
        let needed_u64 = needed as u64;
        if needed_u64 > self.max_memory_bytes {
            return Err(GuestError::MemoryLimitExceeded(format!(
                "host needs at least {needed_u64} bytes of guest memory to stage \
                 input, but the budget is {} bytes",
                self.max_memory_bytes
            )));
        }
        let current_pages = self.memory.size(&self.store);
        let needed_pages = (needed as u64).div_ceil(PAGE_SIZE);
        if current_pages < needed_pages {
            self.memory
                .grow(&mut self.store, needed_pages - current_pages)
                .map_err(|e| GuestError::MemoryAccess(e.to_string()))?;
        }
        Ok(())
    }

    /// Reject if the guest grew its linear memory past the configured budget
    /// during the most recent step — the "excessive allocation" guard.
    fn check_guest_allocation(&self) -> Result<(), GuestError> {
        let used_bytes = self.memory.size(&self.store).saturating_mul(PAGE_SIZE);
        if used_bytes > self.max_memory_bytes {
            return Err(GuestError::MemoryLimitExceeded(format!(
                "guest grew linear memory to {used_bytes} bytes, beyond the {} byte budget",
                self.max_memory_bytes
            )));
        }
        Ok(())
    }

    /// Log messages the guest emitted via `arcana_log` since the last drain.
    pub fn drain_log(&mut self) -> Vec<String> {
        self.store.data_mut().log_bytes = 0;
        std::mem::take(&mut self.store.data_mut().log)
    }
}

impl WasmGuest {
    /// Execute a step and measure the actual ABI payload and guest wall time.
    pub fn step_measured(
        &mut self,
        snapshot_json: &str,
        events_json: &str,
    ) -> Result<(Vec<Command>, WasmStepMetrics), GuestError> {
        // Build the step input wrapper the guest expects:
        //   {"snapshot": <Snapshot json>, "events": [<Event json>, ...]}
        // Both inputs are already serialized JSON, so splicing them in is
        // valid without re-parsing.
        let input = format!(
            r#"{{"snapshot":{},"events":{}}}"#,
            snapshot_json, events_json
        );
        let input_bytes = input.as_bytes();

        self.store
            .set_fuel(self.fuel_per_call)
            .map_err(|e| GuestError::Trap(e.to_string()))?;
        let input_ptr = if let Some(alloc) = &self.alloc_input {
            let ptr = alloc
                .call(&mut self.store, input_bytes.len() as i64)
                .map_err(|e| GuestError::Trap(e.to_string()))?;
            usize::try_from(ptr)
                .ok()
                .filter(|ptr| *ptr != 0)
                .ok_or_else(|| GuestError::MemoryAccess("guest input allocation failed".into()))?
        } else {
            self.ensure_memory(INPUT_BASE + input_bytes.len())?;
            INPUT_BASE
        };
        self.memory
            .write(&mut self.store, input_ptr, input_bytes)
            .map_err(|e| GuestError::MemoryAccess(e.to_string()))?;

        let mut results = [Val::I64(0)];
        let execution_start = std::time::Instant::now();
        self.step
            .call(
                &mut self.store,
                &[
                    Val::I64(input_ptr as i64),
                    Val::I64(input_bytes.len() as i64),
                ],
                &mut results,
            )
            .map_err(|e| GuestError::Trap(e.to_string()))?;
        let mut metrics = WasmStepMetrics {
            input_bytes: input_bytes.len(),
            output_bytes: 0,
            execution_wall: execution_start.elapsed(),
        };

        // The guest may have grown its own linear memory during the step; if
        // it grew past the budget, that is excessive allocation.
        self.check_guest_allocation()?;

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
            return Ok((Vec::new(), metrics));
        }
        let ptr = (packed >> 32) as usize;
        let len = (packed & 0xFFFF_FFFF) as usize;
        if ptr == 0 || len == 0 {
            return Ok((Vec::new(), metrics));
        }
        if len > MAX_RESULT_BYTES {
            return Err(GuestError::BadOutput("oversized guest result".into()));
        }
        let buf = self
            .memory
            .data(&self.store)
            .get(ptr..)
            .and_then(|tail| tail.get(..len))
            .ok_or_else(|| GuestError::MemoryAccess("result outside guest memory".into()))?;
        let commands: Vec<Command> =
            serde_json::from_slice(buf).map_err(|e| GuestError::BadJson(e.to_string()))?;
        metrics.output_bytes = buf.len();
        Ok((commands, metrics))
    }
}

impl Guest for WasmGuest {
    fn step(&mut self, snapshot_json: &str, events_json: &str) -> Result<Vec<Command>, GuestError> {
        self.step_measured(snapshot_json, events_json)
            .map(|(commands, _)| commands)
    }

    fn drain_log(&mut self) -> Vec<String> {
        self.drain_log()
    }
}
