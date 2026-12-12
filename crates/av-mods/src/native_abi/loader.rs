//! Opens a native library the launcher built and checks it before any of its mod code runs.
//!
//! The steps, in order:
//! 0. a native library never loads under a mods profile that refuses native code (`wasm-only`, [`crate::profile`]);
//! 1. a native library never loads in deterministic timing (scenario and benchmark runs stay bit-exact);
//! 2. the index entry is checked again right before loading: well formed, this native ABI, this target, an API
//!    line the engine serves, a plain file (not a link) whose SHA-256 is the recorded one;
//! 3. the library is opened (on Windows only its own folder and System32 are searched for its dependencies);
//! 4. `avenue_native_abi` must answer [`NATIVE_ABI`] and `mod_api` an API line the engine serves, before the
//!    other entry points (`mod_alloc`, `mod_free`, `mod_register`, `mod_call`) are resolved.

use std::path::Path;

use libloading::{Library, Symbol};

use super::index::{EntryProblem, IndexEntry, NATIVE_ABI, check_entry};
use super::instance::{AbiFn, AllocFn, ApiFn, CallFn, DylibMod, Exports, FreeFn, RegisterFn};
use crate::manifest::{ModKind, SERVED};
use crate::names::{EXPORT_ALLOC, EXPORT_API, EXPORT_CALL, EXPORT_FREE, EXPORT_REGISTER};
use crate::profile::{ModsProfile, current_profile};
use crate::runtime::Timing;

/// The export that answers the native ABI a library speaks.
pub const EXPORT_NATIVE_ABI: &str = "avenue_native_abi";

/// Why a native library was not loaded.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LoadError {
    #[error("native mods are not loaded in deterministic runs")]
    Deterministic,
    #[error("native mods are not loaded under the {} mods profile", .0.name())]
    Profile(ModsProfile),
    #[error("the index entry is refused: {0}")]
    Entry(#[from] EntryProblem),
    #[error("the library does not open: {0}")]
    Open(String),
    #[error("the library has no `{0}` export")]
    MissingExport(&'static str),
    #[error("the library speaks native ABI {found}, not {NATIVE_ABI}")]
    WrongAbi { found: u32 },
    #[error("the library was built for API {found}, which this game does not serve")]
    ApiNotServed { found: avenue_mod_api::ApiLine },
    #[error("the library says API {found}, but its index entry says {listed}")]
    ApiMismatch { found: avenue_mod_api::ApiLine, listed: String },
}

/// Opens the library at `path` the safest way the platform offers.
///
/// # Safety
/// Opening a library runs its initialisers. The caller has checked the file is the trusted build.
unsafe fn open(path: &Path) -> Result<Library, LoadError> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
        // SAFETY: forwarded from the caller.
        unsafe {
            libloading::os::windows::Library::load_with_flags(
                path,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map(Library::from)
        .map_err(|error| LoadError::Open(error.to_string()))
    }
    #[cfg(not(windows))]
    {
        // SAFETY: forwarded from the caller.
        unsafe { Library::new(path) }.map_err(|error| LoadError::Open(error.to_string()))
    }
}

/// The export `name` of `library` as a `T`.
///
/// # Safety
/// `T` must be the export's real signature.
unsafe fn export<T: Copy>(library: &Library, name: &'static str) -> Result<T, LoadError> {
    // SAFETY: forwarded from the caller; the symbol is copied out and only used while `library` stays loaded.
    let symbol: Symbol<'_, T> = unsafe { library.get(name.as_bytes()) }.map_err(|_| LoadError::MissingExport(name))?;
    Ok(*symbol)
}

/// Loads the native library of `entry`.
///
/// # Errors
/// [`LoadError`] for every refusal; nothing of the library has run except its initialisers when the refusal comes
/// from steps 3 or 4.
///
/// # Safety
/// A native mod is ordinary machine code with the game's rights: the caller loads only builds the player chose
/// to trust (the launcher builds them from signed source and lists their hashes in the index).
pub unsafe fn load(entry: &IndexEntry, timing: Timing) -> Result<DylibMod, LoadError> {
    let profile = current_profile();
    if !profile.admits(ModKind::Native) {
        return Err(LoadError::Profile(profile));
    }
    if timing == Timing::Deterministic {
        return Err(LoadError::Deterministic);
    }
    check_entry(entry)?;
    // SAFETY: the file is the hashed build the caller trusts (see this function's contract).
    let library = unsafe { open(&entry.dylib()) }?;
    // SAFETY: `avenue_native_abi` is `extern "C" fn() -> u32` in every native ABI.
    let abi_fn: AbiFn = unsafe { export(&library, EXPORT_NATIVE_ABI) }?;
    // SAFETY: the export was just resolved from the loaded library and takes no arguments.
    let abi = unsafe { abi_fn() };
    if abi != NATIVE_ABI {
        return Err(LoadError::WrongAbi { found: abi });
    }
    // SAFETY: native ABI 1 declares `mod_api` as `extern "C" fn() -> u32`.
    let api_fn: ApiFn = unsafe { export(&library, EXPORT_API) }?;
    // SAFETY: as above.
    let api = avenue_mod_api::ApiLine::from_packed(unsafe { api_fn() });
    if !SERVED.serves(api) {
        return Err(LoadError::ApiNotServed { found: api });
    }
    if entry.api() != Some(api) {
        return Err(LoadError::ApiMismatch { found: api, listed: entry.api_line.clone() });
    }
    // SAFETY: native ABI 1 declares these signatures for these exports.
    let alloc: AllocFn = unsafe { export(&library, EXPORT_ALLOC) }?;
    // SAFETY: as above.
    let free: FreeFn = unsafe { export(&library, EXPORT_FREE) }?;
    // SAFETY: as above.
    let register: RegisterFn = unsafe { export(&library, EXPORT_REGISTER) }?;
    // SAFETY: as above.
    let call: CallFn = unsafe { export(&library, EXPORT_CALL) }?;
    Ok(DylibMod::new(library, Exports { alloc, free, register, call }, abi, api))
}
