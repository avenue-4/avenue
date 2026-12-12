//! Reading the settings schema a wasm module declares, without trusting the module.
//!
//! The registry reads it from packages nobody has reviewed yet, on its own server, so the module runs in a sandbox
//! that gives it nothing:
//!
//! - no host function: every function the module imports is linked to a stub that traps when called, and a
//!   module that imports anything else (a memory, a table, a global) is refused before it is instantiated;
//! - [`DESCRIBE_FUEL`] units of fuel for instantiation and the call together, so a loop ends at once;
//! - [`DESCRIBE_MEMORY_BYTES`] of linear memory, one memory, one instance, [`DESCRIBE_TABLES`] tables of at most
//!   [`DESCRIBE_TABLE_ELEMENTS`] elements; growing past them traps;
//! - an answer of at most [`MAX_SCHEMA_JSON_BYTES`], read only after its `(pointer, length)` is checked against the
//!   memory, then held to every bound of [`validate_settings_schema`](crate::validate_settings_schema).
//!
//! A module without the `avenue_describe_settings` export is never instantiated. Native code is never run here:
//! this reads wasm only.

use std::sync::OnceLock;

use avenue_mod_api::{DESCRIBE_SETTINGS_EXPORT, SettingDef};
use wasmtime::{
    Config, Engine, ExternType, Linker, ResourceLimiter, Store, StoreLimits, StoreLimitsBuilder, Trap, ValType,
};

use crate::names::EXPORT_MEMORY;
use crate::narrow::truncate_u32;
use crate::runtime::limits::{DESCRIBE_DEADLINE_TICKS, DESCRIBE_DEADLINE_US};
use crate::settings::declared::{MAX_SCHEMA_JSON_BYTES, SettingsSchemaError, parse_settings_schema};

/// The fuel instantiation and the call share. A Rust guest built with `export!` spends about 32 000 units per
/// setting translated into six languages (2.04 million for the 64 settings [`validate_settings_schema`] allows), so
/// this leaves room for the largest schema the rules accept; an endless loop still ends within a few milliseconds.
///
/// [`validate_settings_schema`]: crate::validate_settings_schema
pub const DESCRIBE_FUEL: u64 = 5_000_000;
/// The largest linear memory, in bytes.
pub const DESCRIBE_MEMORY_BYTES: usize = 4 * 1024 * 1024;
/// The most elements of one table.
pub const DESCRIBE_TABLE_ELEMENTS: usize = 1024;
/// The most tables.
pub const DESCRIBE_TABLES: usize = 2;
/// The deepest wasm stack, in bytes: deep recursion traps early.
const DESCRIBE_STACK_BYTES: usize = 256 * 1024;
/// The epoch deadline when the engine counts both fuel and epochs: out of reach, since fuel ends the call first.
const NO_DEADLINE: u64 = u64::MAX / 2;

/// Why the settings of a module could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsExtractError {
    #[error("the module does not compile: {0}")]
    Compile(String),
    #[error("`{DESCRIBE_SETTINGS_EXPORT}` must be a function of no argument returning i64, and `memory` a memory")]
    BadExport,
    #[error("the module imports the {kind} `{module}.{name}`: only functions may be imported, and none is given")]
    ForbiddenImport { module: String, name: String, kind: &'static str },
    #[error("the module called the host function `{module}.{name}` while describing its settings")]
    HostCall { module: String, name: String },
    #[error("the module ran out of its {DESCRIBE_FUEL} units of fuel")]
    OutOfFuel,
    #[error("the module ran past its deadline of {DESCRIBE_DEADLINE_US} microseconds")]
    OutOfTime,
    #[error("the module asked for more memory or table space than the {DESCRIBE_MEMORY_BYTES} bytes allowed")]
    OverLimit,
    #[error("the module trapped: {0}")]
    Trap(String),
    #[error("the answer ({length} bytes at {pointer}) is outside the module's memory")]
    OutOfBounds { pointer: u32, length: u32 },
    #[error("the answer is {length} bytes, over the {MAX_SCHEMA_JSON_BYTES} allowed")]
    TooLarge { length: u32 },
    #[error(transparent)]
    Schema(#[from] SettingsSchemaError),
}

/// What reading a module's settings found.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsExtract {
    /// The checked settings, in page order; empty when the module declares none.
    pub settings: Vec<SettingDef>,
    /// Whether the module has the export, so code of it ran (in the sandbox).
    pub executed: bool,
    /// The fuel instantiation and the call used.
    pub fuel_used: u64,
}

/// The settings a wasm module declares, read in the sandbox; empty when it has no `avenue_describe_settings` export
/// or declares nothing.
pub fn extract_wasm_settings(wasm_bytes: &[u8]) -> Result<Vec<SettingDef>, SettingsExtractError> {
    describe_wasm_settings(wasm_bytes).map(|extract| extract.settings)
}

/// [`extract_wasm_settings`], also saying whether code ran and how much fuel it used.
pub fn describe_wasm_settings(wasm_bytes: &[u8]) -> Result<SettingsExtract, SettingsExtractError> {
    let engine = sandbox_engine()?;
    let module =
        wasmtime::Module::from_binary(engine, wasm_bytes).map_err(|e| SettingsExtractError::Compile(e.to_string()))?;
    describe_module(engine, &module)
}

/// The engine of [`describe_wasm_settings`]: fuel on, no epoch, the proposals the game's engine turns off turned
/// off, a small stack. Made once per process.
pub(super) fn sandbox_engine() -> Result<&'static Engine, SettingsExtractError> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config.consume_fuel(true);
            config.cranelift_nan_canonicalization(true);
            config.wasm_relaxed_simd(false);
            config.wasm_shared_everything_threads(false);
            config.max_wasm_stack(DESCRIBE_STACK_BYTES);
            Engine::new(&config).map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|error| SettingsExtractError::Compile(error.clone()))
}

/// The store's data: the limits, and whether they refused a growth (to name the error).
struct Sandbox {
    limits: StoreLimits,
    over_limit: bool,
}

impl ResourceLimiter for Sandbox {
    fn memory_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> wasmtime::Result<bool> {
        let allowed = self.limits.memory_growing(current, desired, maximum);
        self.over_limit |= !matches!(allowed, Ok(true));
        allowed
    }

    fn table_growing(&mut self, current: usize, desired: usize, maximum: Option<usize>) -> wasmtime::Result<bool> {
        let allowed = self.limits.table_growing(current, desired, maximum);
        self.over_limit |= !matches!(allowed, Ok(true));
        allowed
    }

    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.over_limit = true;
        self.limits.memory_grow_failed(error)
    }

    fn table_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.over_limit = true;
        self.limits.table_grow_failed(error)
    }

    fn instances(&self) -> usize {
        self.limits.instances()
    }

    fn tables(&self) -> usize {
        self.limits.tables()
    }

    fn memories(&self) -> usize {
        self.limits.memories()
    }
}

/// The error a stub returns when the module calls one of its imports.
#[derive(Debug)]
struct HostCallRefused {
    module: String,
    name: String,
}

impl std::fmt::Display for HostCallRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "host call `{}.{}` refused", self.module, self.name)
    }
}

impl std::error::Error for HostCallRefused {}

/// Reads the settings of a compiled module in the sandbox. On an engine that counts fuel, [`DESCRIBE_FUEL`] bounds
/// instantiation and the call, and an epoch deadline (if the engine counts epochs) is set out of reach. On one that
/// does not (a play engine whose hang guard is the epoch), the epoch deadline [`DESCRIBE_DEADLINE_TICKS`] bounds them
/// instead, and the engine's ticker must be running.
pub(crate) fn describe_module(
    engine: &Engine,
    module: &wasmtime::Module,
) -> Result<SettingsExtract, SettingsExtractError> {
    let Some(export) = module.get_export(DESCRIBE_SETTINGS_EXPORT) else {
        return Ok(SettingsExtract { settings: Vec::new(), executed: false, fuel_used: 0 });
    };
    let answers_i64 = |ty: &ExternType| match ty {
        ExternType::Func(func) => {
            let results: Vec<ValType> = func.results().collect();
            func.params().len() == 0 && results.len() == 1 && matches!(results[0], ValType::I64)
        }
        _ => false,
    };
    if !answers_i64(&export) || !matches!(module.get_export(EXPORT_MEMORY), Some(ExternType::Memory(_))) {
        return Err(SettingsExtractError::BadExport);
    }

    let mut linker = Linker::<Sandbox>::new(engine);
    for import in module.imports() {
        let (module_name, name) = (import.module().to_owned(), import.name().to_owned());
        let ExternType::Func(func) = import.ty() else {
            let kind = match import.ty() {
                ExternType::Memory(_) => "memory",
                ExternType::Table(_) => "table",
                ExternType::Global(_) => "global",
                _ => "item",
            };
            return Err(SettingsExtractError::ForbiddenImport { module: module_name, name, kind });
        };
        linker
            .func_new(&module_name.clone(), &name.clone(), func, move |_, _, _| {
                Err(wasmtime::Error::new(HostCallRefused { module: module_name.clone(), name: name.clone() }))
            })
            .map_err(|e| SettingsExtractError::Compile(e.to_string()))?;
    }

    let limits = StoreLimitsBuilder::new()
        .memory_size(DESCRIBE_MEMORY_BYTES)
        .table_elements(DESCRIBE_TABLE_ELEMENTS)
        .instances(1)
        .tables(DESCRIBE_TABLES)
        .memories(1)
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(engine, Sandbox { limits, over_limit: false });
    store.limiter(|sandbox| sandbox);
    // wasmtime refuses fuel on an engine that does not count it: the epoch bounds the call there.
    let metered = store.set_fuel(DESCRIBE_FUEL).is_ok();
    if metered {
        store.set_epoch_deadline(NO_DEADLINE);
    } else {
        let ends = std::time::Instant::now() + std::time::Duration::from_micros(DESCRIBE_DEADLINE_US);
        store.epoch_deadline_callback(move |_| Ok(super::engine::wall_clock_guard(Some(ends))));
        store.set_epoch_deadline(DESCRIBE_DEADLINE_TICKS);
    }

    let answer = (|| {
        let instance = linker.instantiate(&mut store, module)?;
        let describe = instance.get_typed_func::<(), u64>(&mut store, DESCRIBE_SETTINGS_EXPORT)?;
        let packed = describe.call(&mut store, ())?;
        Ok::<_, wasmtime::Error>((instance, packed))
    })();
    let fuel_used = if metered { DESCRIBE_FUEL.saturating_sub(store.get_fuel().unwrap_or(0)) } else { 0 };
    let (instance, packed) = answer.map_err(|error| fault(&error, store.data()))?;
    if packed == 0 {
        return Ok(SettingsExtract { settings: Vec::new(), executed: true, fuel_used });
    }
    // The pointer is the high half and the length the low half: both truncations are the packing.
    let (pointer, length) = (truncate_u32(packed >> 32), truncate_u32(packed)); // lossy on purpose
    if usize::try_from(length).map_or(true, |length| length > MAX_SCHEMA_JSON_BYTES) {
        return Err(SettingsExtractError::TooLarge { length });
    }
    let memory = instance.get_memory(&mut store, EXPORT_MEMORY).ok_or(SettingsExtractError::BadExport)?;
    let bytes = usize::try_from(pointer)
        .ok()
        .zip(usize::try_from(length).ok())
        .and_then(|(from, length)| Some(from..from.checked_add(length)?))
        .and_then(|range| memory.data(&store).get(range))
        .ok_or(SettingsExtractError::OutOfBounds { pointer, length })?;
    let settings = parse_settings_schema(bytes)?;
    Ok(SettingsExtract { settings, executed: true, fuel_used })
}

/// Names a failure of instantiation or of the call.
fn fault(error: &wasmtime::Error, sandbox: &Sandbox) -> SettingsExtractError {
    if let Some(refused) = error.downcast_ref::<HostCallRefused>() {
        return SettingsExtractError::HostCall { module: refused.module.clone(), name: refused.name.clone() };
    }
    match error.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => SettingsExtractError::OutOfFuel,
        Some(Trap::Interrupt) => SettingsExtractError::OutOfTime,
        _ if sandbox.over_limit => SettingsExtractError::OverLimit,
        _ => SettingsExtractError::Trap(error.to_string()),
    }
}
