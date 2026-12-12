//! Running a mod compiled to WebAssembly: the engine and its limits, the instance a hook is called on, the
//! functions the guest imports, the decoding of its declarations, the slot that lends it the game's hosts, and the
//! sandbox its settings schema is read in.

mod aot;
mod declare;
pub(crate) mod describe;
mod engine;
mod imports;
mod instance;
mod lend;

pub(crate) use aot::AotCache;
#[cfg(test)]
pub(crate) use aot::{cached_loads, jit_compiles};
pub use describe::{
    DESCRIBE_FUEL, DESCRIBE_MEMORY_BYTES, DESCRIBE_TABLE_ELEMENTS, DESCRIBE_TABLES, SettingsExtract,
    SettingsExtractError, describe_wasm_settings, extract_wasm_settings,
};
pub(crate) use engine::{Engine, Precompiler};
pub(crate) use instance::{Cut, CutCause, Module, WasmInstance, run_job, run_job_within};
pub(crate) use lend::Lend;

#[cfg(test)]
mod abi_tests;
#[cfg(test)]
mod aot_tests;
#[cfg(test)]
mod describe_tests;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod security_tests;
