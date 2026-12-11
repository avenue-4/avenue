//! The audio engine instance ([`Snd`]: the address space plus the little state that is not bytes in it) and the recursive lock that guards it between the game thread, the driver timer thread and the output callback.
//! Locking: [`SndLock`] is a recursive mutex, created when the engine allocates its lock. The lock and unlock routines take it only while that mutex exists. [`SndCell::with`] is how a thread reaches the process-wide instance: it takes the same lock (so a nested critical section only deepens it) and hands out `&mut Snd` once per thread.
//! Every access to the engine state holds the lock through `with`, for memory safety.

use std::cell::UnsafeCell;
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use crate::globals;
use crate::mem::{Mem, SndPtr};

/// The calling thread as the lock knows its owner. Not
/// `std::thread::current()`: the engine's exit handler (registered with
/// `atexit` when the driver is created) takes the lock after the main thread's Rust thread-locals
/// are gone, where `thread::current()` panics and aborts the process (`framework::os`:
/// `GetCurrentThreadId` on Windows).
fn owner_id() -> usize {
    framework::os::current_thread_id()
}

/// A recursive mutex (owner + depth), owned by one thread at a time.
#[derive(Default)]
pub struct SndLock {
    state: Mutex<(Option<usize>, u32)>,
    cv: Condvar,
}

impl SndLock {
    pub const fn new() -> Self {
        SndLock { state: Mutex::new((None, 0)), cv: Condvar::new() }
    }

    /// Locks the recursive mutex: re-entry on the owning thread deepens it.
    pub fn lock(&self) {
        let me = owner_id();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match st.0 {
                None => {
                    *st = (Some(me), 1);
                    return;
                }
                Some(t) if t == me => {
                    st.1 += 1;
                    return;
                }
                Some(_) => st = self.cv.wait(st).unwrap_or_else(|e| e.into_inner()),
            }
        }
    }

    /// Tries to lock: like [`SndLock::lock`] but false instead of waiting for another
    /// owner.
    pub fn try_lock(&self) -> bool {
        let me = owner_id();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match st.0 {
            None => {
                *st = (Some(me), 1);
                true
            }
            Some(t) if t == me => {
                st.1 += 1;
                true
            }
            Some(_) => false,
        }
    }

    /// Unlocks the mutex. Unlocking a mutex this thread does not own is a no-op.
    pub fn unlock(&self) {
        let me = owner_id();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.0 != Some(me) {
            return;
        }
        st.1 -= 1;
        if st.1 == 0 {
            st.0 = None;
            self.cv.notify_one();
        }
    }

    /// The current owner's depth (0 when unlocked or owned by another thread).
    pub fn depth_here(&self) -> u32 {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.0 == Some(owner_id()) { st.1 } else { 0 }
    }
}

/// The process-wide lock (guards the engine instance).
pub static SNDLOCK: SndLock = SndLock::new();

/// The library instance: the address space with the globals mapped, plus the region tree.
#[derive(Clone, Debug)]
pub struct Snd {
    pub mem: Mem,
    /// Maps each virtual-allocation block to its size. A `BTreeMap` gives the same ordered lookup. The tree nodes are not stored in `mem`, since nothing reads them except through the map operations themselves.
    pub va_region_map: BTreeMap<SndPtr, i32>,
    /// The Mac shim's `AudioQueues` (the stand-in of `mac::audio_queue`; not bytes in `mem`).
    pub aq: crate::mac::audio_queue::AudioQueues,
    /// Offline mode for the `DirectSound` driver: no timer thread and no atexit registration. The caller drives the driver server itself. Test plumbing for offline rendering sessions, not a gameplay path.
    pub drv_offline: bool,
    /// Bookkeeping for swapped enumeration lists, component links and connection lists, each keyed by pointer with a bool flag. See [`crate::mac::enum_list_swap`].
    pub swapped_enum_lists: BTreeMap<SndPtr, bool>,
    pub swapped_comp_links: BTreeMap<SndPtr, bool>,
    pub swapped_connection_lists: BTreeMap<SndPtr, bool>,
    /// The external regions over caller-owned AEMS data (the memory model of `cmn::saems`):
    /// the system resource mapped by `sndaems_addsystem_bytes` and each module bank mapped by
    /// `sndaems_addmodulebank_bytes`, by owner (`None` the system, `Some(slot)` a bank), released
    /// when the system or the module bank is removed.
    pub aems_external: BTreeMap<Option<i32>, SndPtr>,
}

impl Snd {
    /// A fresh instance: the globals are mapped and the static initializers have run.
    pub fn new() -> Self {
        let mut mem = Mem::new();
        globals::map_globals(&mut mem);
        let mut s = Snd {
            mem,
            va_region_map: BTreeMap::new(),
            aq: crate::mac::audio_queue::AudioQueues::default(),
            drv_offline: false,
            swapped_enum_lists: BTreeMap::new(),
            swapped_comp_links: BTreeMap::new(),
            swapped_connection_lists: BTreeMap::new(),
            aems_external: BTreeMap::new(),
        };
        crate::mix::register();
        crate::coda::register();
        crate::win::register();
        crate::cmn::register();
        crate::cmn::smemman::global_sub_i_smemman(&mut s);
        crate::mac::enum_list_swap::global_sub_i_enum_list_swap(&mut s);
        s
    }
}

impl Default for Snd {
    fn default() -> Self {
        Self::new()
    }
}

impl Deref for Snd {
    type Target = Mem;
    fn deref(&self) -> &Mem {
        &self.mem
    }
}

impl DerefMut for Snd {
    fn deref_mut(&mut self) -> &mut Mem {
        &mut self.mem
    }
}

/// The process-wide instance behind [`SNDLOCK`].
pub struct SndCell {
    snd: OnceLock<UnsafeCell<Snd>>,
    borrowed: AtomicBool,
}

// SAFETY: the inner `Snd` is only reached through `with`, which holds SNDLOCK (one thread at a
// time) and refuses a nested borrow on the owning thread.
unsafe impl Sync for SndCell {}

impl SndCell {
    pub const fn new() -> Self {
        SndCell { snd: OnceLock::new(), borrowed: AtomicBool::new(false) }
    }

    /// Runs `f` with the instance, holding the engine lock. Code inside receives `&mut Snd` as an
    /// argument; calling `with` again from inside panics (that would alias it).
    pub fn with<R>(&self, f: impl FnOnce(&mut Snd) -> R) -> R {
        let cell = self.snd.get_or_init(|| UnsafeCell::new(Snd::new()));
        SNDLOCK.lock();
        struct Release<'a>(&'a AtomicBool);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
                SNDLOCK.unlock();
            }
        }
        if self.borrowed.swap(true, Ordering::Acquire) {
            SNDLOCK.unlock();
            panic!("av-sndcodec: nested SndCell::with on one thread (pass the &mut Snd down instead)");
        }
        let _r = Release(&self.borrowed);
        // SAFETY: SNDLOCK is held and `borrowed` was false: this is the only live reference.
        f(unsafe { &mut *cell.get() })
    }

    /// [`SndCell::with`] without waiting: None when another thread holds the engine lock (the
    /// driver timer thread uses it so it never blocks a thread that waits for it to end).
    pub fn try_with<R>(&self, f: impl FnOnce(&mut Snd) -> R) -> Option<R> {
        if !SNDLOCK.try_lock() {
            return None;
        }
        // Released on drop, so a panic inside `f` never leaves the lock held.
        let _guard = UnlockOnDrop;
        Some(self.with(f))
    }
}

/// Releases one level of [`SNDLOCK`] when dropped (also while unwinding).
struct UnlockOnDrop;

impl Drop for UnlockOnDrop {
    fn drop(&mut self) {
        SNDLOCK.unlock();
    }
}

impl Default for SndCell {
    fn default() -> Self {
        Self::new()
    }
}

/// The engine's single instance.
pub static SND: SndCell = SndCell::new();

#[cfg(test)]
mod tests;
