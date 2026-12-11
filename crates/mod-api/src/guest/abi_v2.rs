//! The guest side of ABI v2 (`crate::abi`): one crossing per call and no allocation in the steady state.
//!
//! The host reads [`inbox`] once after `mod_register` and writes each event into it; `mod_call2(hook, length)` runs
//! the hook on the first `length` bytes and answers the encoded result from the outbox, a buffer kept across calls.
//! The answer is borrowed: it stays valid until the next call into the guest, and the host never frees it. An event
//! larger than the inbox goes through `mod_call` (v1), which a v2 guest keeps exporting.
//!
//! The inbox lives in a thread-local: on `wasm32` without threads that is a plain static, so its address is fixed
//! for the life of the instance; natively (this crate's unit tests) every test thread gets its own.

use std::cell::{RefCell, UnsafeCell};

use super::{GuestSimHost, dispatch, log_line, with_hooks};
use crate::abi::{ABI_FLAG_BATCHED_NOTICES, ABI_V2, BATCH_HOOK, INBOX_BYTES, deliver_batch, pack};

/// The inbox's size in bytes.
const INBOX_LEN: usize = INBOX_BYTES as usize;

thread_local! {
    /// What the host writes each event into.
    static INBOX: UnsafeCell<[u8; INBOX_LEN]> = const { UnsafeCell::new([0; INBOX_LEN]) };
    /// The answer of the last call, borrowed by the host until the next one; cleared and reused.
    static OUTBOX: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// `mod_abi`: revision 2, taking batched notices.
#[must_use]
pub fn abi() -> u32 {
    ABI_V2 | ABI_FLAG_BATCHED_NOTICES
}

/// A pointer as a wasm32 address (natively, in the tests, one past 4 GiB reads as `u32::MAX`).
fn address(pointer: *const u8) -> u32 {
    u32::try_from(pointer.addr()).unwrap_or(u32::MAX)
}

/// The inbox's address in this module's memory.
fn inbox_pointer() -> u32 {
    INBOX.with(|inbox| address(inbox.get().cast::<u8>()))
}

/// `mod_inbox`: `pack(pointer, capacity)` of the inbox.
#[must_use]
pub fn inbox() -> u64 {
    pack(inbox_pointer(), INBOX_BYTES)
}

/// `mod_call2(hook, length)`: runs `hook` on the first `length` bytes of the inbox (all of it when `length` is
/// larger) and answers `pack(pointer, length)` of the outbox, or 0 for no answer. [`BATCH_HOOK`] delivers a batch of
/// notices ([`deliver_batch`]); a batch that does not decode is logged after the events before the bad record ran.
pub fn call2(hook: u32, length: u32) -> u64 {
    let length = (length as usize).min(INBOX_LEN);
    INBOX.with(|inbox| {
        // SAFETY: the guest is single-threaded and only the host writes the inbox, between calls; nothing else holds
        // a reference into it while this one lives.
        let input = unsafe { &(&*inbox.get())[..length] };
        OUTBOX.with(|outbox| {
            let mut out = outbox.borrow_mut();
            if hook == BATCH_HOOK {
                out.clear();
                if let Some(Err(error)) = with_hooks(|hooks| deliver_batch(hooks, &mut GuestSimHost, input)) {
                    log_line(&error.to_string());
                }
                return 0;
            }
            if !dispatch(hook, input, &mut out) || out.is_empty() {
                return 0;
            }
            pack(address(out.as_ptr()), u32::try_from(out.len()).unwrap_or(u32::MAX))
        })
    })
}

/// Copies `bytes` to the front of the inbox, as the host does; for the native tests.
#[cfg(test)]
pub(super) fn write_inbox(bytes: &[u8]) {
    // SAFETY: the test thread is the only one using its inbox, and no reference into it is alive.
    INBOX.with(|inbox| unsafe { (&mut *inbox.get())[..bytes.len()].copy_from_slice(bytes) });
}

/// The answer the last call left; for the native tests.
#[cfg(test)]
pub(super) fn outbox() -> Vec<u8> {
    OUTBOX.with(|outbox| outbox.borrow().clone())
}

/// The outbox's address and capacity; for the native tests.
#[cfg(test)]
pub(super) fn outbox_buffer() -> (usize, usize) {
    OUTBOX.with(|outbox| {
        let out = outbox.borrow();
        (out.as_ptr().addr(), out.capacity())
    })
}

/// The low 32 bits of the inbox's address; for the native tests.
#[cfg(test)]
pub(super) fn inbox_address() -> u32 {
    inbox_pointer()
}
