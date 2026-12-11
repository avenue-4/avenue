//! A loaded native library and its calls.
//!
//! A native mod speaks the wasm guest's byte protocol through C functions: the host lends the input bytes, the
//! library answers in a buffer it allocated, and the host copies the answer out and hands the buffer back through
//! the library's `mod_free`. No allocator, `Box`, `String` or `Vec` crosses the boundary. One call runs at a time
//! per library.

use std::sync::Mutex;

use libloading::Library;

/// A buffer the library allocated and filled; the host frees it through the library's `mod_free`.
#[repr(C)]
#[derive(Debug)]
pub struct AvBuf {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl AvBuf {
    const EMPTY: AvBuf = AvBuf { ptr: std::ptr::null_mut(), len: 0, cap: 0 };
}

/// What an export returns.
pub mod status {
    pub const OK: i32 = 0;
    pub const ERR: i32 = -1;
    /// The library caught a panic inside the export.
    pub const PANIC: i32 = -2;
}

pub(crate) type AbiFn = unsafe extern "C" fn() -> u32;
pub(crate) type ApiFn = unsafe extern "C" fn() -> u32;
pub(crate) type AllocFn = unsafe extern "C" fn(usize) -> *mut u8;
pub(crate) type FreeFn = unsafe extern "C" fn(*mut u8, usize);
pub(crate) type RegisterFn = unsafe extern "C" fn(*const u8, usize, *mut AvBuf) -> i32;
pub(crate) type CallFn = unsafe extern "C" fn(u32, *const u8, usize, *mut AvBuf) -> i32;

/// The library's entry points, copied out of their symbols. Valid only while the library is loaded.
#[derive(Clone, Copy)]
pub(crate) struct Exports {
    pub alloc: AllocFn,
    pub free: FreeFn,
    pub register: RegisterFn,
    pub call: CallFn,
}

/// Why a call into the library failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NativeCallError {
    #[error("the native mod answered with status {0}")]
    Status(i32),
    #[error("the native mod panicked")]
    Panicked,
    #[error("the native mod returned a buffer that does not hold its length ({len} > {cap})")]
    BadBuffer { len: usize, cap: usize },
    #[error("a previous call panicked inside the host, so the mod is not called again")]
    Poisoned,
}

/// A loaded native mod.
///
/// The entry points are declared before the library so they are dropped first: no function pointer outlives the
/// code it points into.
pub struct DylibMod {
    exports: Exports,
    calls: Mutex<()>,
    abi: u32,
    api: avenue_mod_api::ApiLine,
    _library: Library,
}

impl std::fmt::Debug for DylibMod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DylibMod").field("abi", &self.abi).field("api", &self.api).finish_non_exhaustive()
    }
}

impl DylibMod {
    pub(crate) fn new(library: Library, exports: Exports, abi: u32, api: avenue_mod_api::ApiLine) -> DylibMod {
        DylibMod { exports, calls: Mutex::new(()), abi, api, _library: library }
    }

    /// The native ABI the library answered.
    pub fn abi(&self) -> u32 {
        self.abi
    }

    /// The mod API line the library was built against.
    pub fn api(&self) -> avenue_mod_api::ApiLine {
        self.api
    }

    /// The library's registration answer for `input`.
    ///
    /// # Errors
    /// [`NativeCallError`] when the library refuses, panics or answers a broken buffer.
    pub fn register(&self, input: &[u8]) -> Result<Vec<u8>, NativeCallError> {
        let register = self.exports.register;
        self.answer(|out| {
            // SAFETY: the loader resolved `mod_register` with this signature from `self.library`, which is still
            // loaded; `input` is valid for its length for the whole call and `out` is a valid, writable `AvBuf`.
            unsafe { register(input.as_ptr(), input.len(), out) }
        })
    }

    /// The library's answer to `hook` with the event `input`. `hook` is a wire id, or the batch hook.
    ///
    /// # Errors
    /// As [`DylibMod::register`].
    pub fn call(&self, hook: u32, input: &[u8]) -> Result<Vec<u8>, NativeCallError> {
        let call = self.exports.call;
        self.answer(|out| {
            // SAFETY: as in `register`, for `mod_call`.
            unsafe { call(hook, input.as_ptr(), input.len(), out) }
        })
    }

    /// A buffer of `len` bytes allocated by the library, freed again at once: whether its allocator answers.
    pub fn allocator_answers(&self, len: usize) -> bool {
        let _one = self.calls.lock();
        let (alloc, free) = (self.exports.alloc, self.exports.free);
        // SAFETY: `mod_alloc` was resolved with this signature from the loaded library.
        let ptr = unsafe { alloc(len) };
        if ptr.is_null() {
            return false;
        }
        // SAFETY: `ptr` came from this library's `mod_alloc` with capacity `len`, and is freed once.
        unsafe { free(ptr, len) };
        true
    }

    /// Runs one export that may fill an [`AvBuf`], copies the answer out and frees the library's buffer.
    fn answer(&self, export: impl FnOnce(*mut AvBuf) -> i32) -> Result<Vec<u8>, NativeCallError> {
        let _one = self.calls.lock().map_err(|_| NativeCallError::Poisoned)?;
        let mut out = AvBuf::EMPTY;
        let code = export(&raw mut out);
        let AvBuf { ptr, len, cap } = out;
        let bytes = if ptr.is_null() {
            Ok(Vec::new())
        } else if len > cap {
            Err(NativeCallError::BadBuffer { len, cap })
        } else {
            // SAFETY: the library filled `out` with a buffer it allocated holding `len <= cap` initialised bytes;
            // it stays valid until it is handed back to `mod_free` below.
            Ok(unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec())
        };
        if !ptr.is_null() {
            let free = self.exports.free;
            // SAFETY: `ptr`/`cap` is the buffer the library just returned; ownership comes back to it exactly once.
            unsafe { free(ptr, cap) };
        }
        match code {
            status::OK => bytes,
            status::PANIC => Err(NativeCallError::Panicked),
            other => Err(NativeCallError::Status(other)),
        }
    }
}
