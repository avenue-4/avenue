//! source/snd/dev/win/smutex.c: the library mutex. The `pthread_mutex_t` itself is
//! [`crate::state::SNDLOCK`] (recursive); `_sndmutex` holds the address of the 64-byte block
//! `SNDI_mutexalloc` mallocs for it, so the null checks read the same global as the original.

use crate::Snd;
use crate::globals::SNDMUTEX;
use crate::state::SNDLOCK;

/// Allocates the recursive mutex that guards the sound state: a 64-byte block is reserved, the mutex is initialised with the recursive type so the same thread can lock it repeatedly, and the handle is stored in `_sndmutex`.
pub fn sndi_mutexalloc(s: &mut Snd) {
    let b = s.alloc(64, "sndmutex");
    s.w64(SNDMUTEX, b);
}

/// Destroys the mutex, releases its memory, and clears `_sndmutex` to null.
pub fn sndi_mutexfree(s: &mut Snd) {
    let b = s.r64(SNDMUTEX);
    if b == 0 {
        return;
    }
    s.free(b);
    s.w64(SNDMUTEX, 0);
}

/// Locks the mutex, but only if it has been allocated.
pub fn sndi_mutexlock(s: &mut Snd) {
    if s.r64(SNDMUTEX) == 0 {
        return;
    }
    SNDLOCK.lock();
}

/// Unlocks the mutex, but only if it has been allocated.
pub fn sndi_mutexunlock(s: &mut Snd) {
    if s.r64(SNDMUTEX) == 0 {
        return;
    }
    SNDLOCK.unlock();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alloc_lock_free() {
        let mut s = Snd::new();
        sndi_mutexlock(&mut s);
        assert_eq!(SNDLOCK.depth_here(), 0, "no mutex: no-op");
        sndi_mutexfree(&mut s);
        sndi_mutexalloc(&mut s);
        let b = s.r64(SNDMUTEX);
        assert!(b != 0 && s.is_mapped(b, 64));
        sndi_mutexlock(&mut s);
        sndi_mutexlock(&mut s);
        assert_eq!(SNDLOCK.depth_here(), 2);
        sndi_mutexunlock(&mut s);
        sndi_mutexunlock(&mut s);
        assert_eq!(SNDLOCK.depth_here(), 0);
        sndi_mutexfree(&mut s);
        assert_eq!(s.r64(SNDMUTEX), 0);
        assert!(!s.is_mapped(b, 1));
    }
}
