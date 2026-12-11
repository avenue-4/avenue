//! The library's options, initialisation and restore.

use crate::cmn::satospkr::sndi_precalcaztospkrvol;
use crate::cmn::seffect::snd_fxinitbus;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free, sndmemi_init, sndmemi_restore};
use crate::cmn::srandom::sndi_randomseed;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::cmn::sstopall::snd_stopall;
use crate::dispatch::{BANK_REMOVE, RESTORE_HOOK};
use crate::globals::{GETOPTS_GOTCAPS, GETOPTS_RET, SNDGS, SNDLIBAUTHOR, sndgs, voice};
use crate::win::sdirectx::{sndplatform_init, sndplatform_restore};
use crate::win::sdriver::{sndplatform_outputcaps, sndplatform_outputset};
use crate::win::smutex::{sndi_mutexalloc, sndi_mutexfree};
use crate::{Snd, SndPtr};
use framework::cast::*;

/// On the first call, reads the output capabilities (cached in the statics `gotcaps` and `ret`) and sets the defaults: 16 banks, 90, and 1, then saves the option fields to the saved copy.
/// Every call copies the first 0x100 bytes of `SNDGS` into `opts` and returns the capabilities result.
pub fn sndsys_getopts(s: &mut Snd, opts: SndPtr) -> i32 {
    let r;
    if s.r8(GETOPTS_GOTCAPS) == 1 {
        r = s.ri32(GETOPTS_RET);
    } else {
        r = sndplatform_outputcaps(s);
        s.wi32(GETOPTS_RET, r);
        s.w8(GETOPTS_GOTCAPS, 1);
        s.w16(SNDGS + sndgs::NBANKS, 16);
        s.w8(SNDGS + sndgs::F4C, 0x5a);
        s.w8(SNDGS + sndgs::F3C, 1);
        s.memcpy(SNDGS + sndgs::OPTS_SAVED, SNDGS + sndgs::OPTS_SET, sndgs::OPTS_SET_SIZE.wrap::<usize>());
    }
    s.memcpy(opts, SNDGS, sndgs::OPTS_SIZE.wrap::<usize>());
    r
}

/// Copies the option fields of `opts` into `SNDGS` in two parts: 0xb0 bytes, then the 0x30-byte tail in six quadwords.
/// Applies the new options through the platform output setter, ignoring its result, then saves the option fields to the saved copy.
/// Returns 0.
pub fn sndsys_setopts(s: &mut Snd, opts: SndPtr) -> i32 {
    s.memcpy(SNDGS + sndgs::OPTS_SET, opts + sndgs::OPTS_SET, sndgs::OPTS_SET_SIZE.wrap::<usize>());
    for k in 0..6u64 {
        let q = s.r64(opts + sndgs::OPTS_TAIL + 8 * k);
        s.w64(SNDGS + sndgs::OPTS_TAIL + 8 * k, q);
    }
    sndplatform_outputset(s);
    s.memcpy(SNDGS + sndgs::OPTS_SAVED, SNDGS + sndgs::OPTS_SET, sndgs::OPTS_SET_SIZE.wrap::<usize>());
    0
}

/// Stores 'S' in `SNDLIBAUTHOR[0]`.
/// If not yet initialised, clears and takes `heap` (`size` bytes) as the library heap.
/// If no options have been set (voice count = 0), applies default options by reading and then setting the options on `SNDGS` itself, returning any negative capabilities result.
/// Then seeds the generator, creates the mutex, allocates the voice table (`nvoices * 0x98`) and the bank table (`nbanks * 16`), resets the clock, master volume (127) and client counts, and starts the platform.
/// If the platform start fails, it restores the platform, frees the mutex and returns that result.
/// Finally sets the per-speaker defaults and the azimuth table. Returns 0, including when already initialised.
/// The `_a3` parameter is never read; callers pass 469760.
pub fn sndsysi_init(s: &mut Snd, heap: SndPtr, size: i32, _a3: u64) -> i32 {
    s.w8(SNDLIBAUTHOR, 0x53);
    if s.r8(SNDGS + sndgs::INITED) != 0 {
        return 0;
    }
    s.memset(heap, 0, i64::from(size).wrap::<usize>());
    sndmemi_init(s, heap, size);
    if s.ri16(SNDGS + sndgs::NVOICES) == 0 {
        let r = sndsys_getopts(s, SNDGS);
        if r < 0 {
            return r;
        }
        sndsys_setopts(s, SNDGS);
    }
    let seed = s.r32(SNDGS + sndgs::SEED);
    sndi_randomseed(s, seed);
    sndi_mutexalloc(s);
    sndsys_entercritical(s);
    let n = i32::from(s.ri16(SNDGS + sndgs::NVOICES)).wrapping_mul(voice::SIZE.trunc::<i32>());
    let v = sndmemi_allocz(s, n);
    s.w64(SNDGS + sndgs::VOICES, v);
    let n = i32::from(s.r16(SNDGS + sndgs::NBANKS)) << 4;
    let b = sndmemi_allocz(s, n);
    s.w64(SNDGS + sndgs::BANKS, b);
    sndsys_leavecritical(s);
    s.w32(SNDGS + sndgs::CLOCK, 0);
    s.w8(SNDGS + sndgs::MASTERVOL, 0x7f);
    s.w8(SNDGS + sndgs::NUSERDATACB, 0);
    // `movw $0, 0x1b4`: the client count and the byte after it.
    s.w16(SNDGS + sndgs::NCLIENTS, 0);
    let r = sndplatform_init(s);
    if r < 0 {
        sndplatform_restore(s);
        sndi_mutexfree(s);
        return r;
    }
    s.w8(SNDGS + sndgs::INITED, 1);
    let (a, b) = if s.r8(SNDGS + sndgs::NSPEAKERS) == 2 { (0xc000u16, 0x4000u16) } else { (0xe000, 0x2000) };
    s.w16(SNDGS + sndgs::F2D8, a);
    s.w16(SNDGS + sndgs::F2DA, b);
    let x = s.r16(SNDGS + sndgs::FA4);
    s.w16(SNDGS + sndgs::F2E0, x);
    let x = s.r32(SNDGS + sndgs::FA0);
    s.w32(SNDGS + sndgs::F2E2, x);
    s.w64(SNDGS + sndgs::F2E8, 0x6000a0002000e000);
    sndi_precalcaztospkrvol(s);
    0
}

/// Returns -14 when not initialised.
/// Otherwise clears every fx bus (fx bus init with arguments 0, 0, 0, -1, -1), calls the restore hooks, stops every voice, and removes every bank through the bank removal hook with `-1`.
/// It then restores the platform, frees the voice and bank tables, takes the heap's high-water result, clears the init flag and frees the mutex. Returns the heap restore result.
pub fn sndsys_restore(s: &mut Snd) -> i32 {
    if sndsys_inited(s) == 0 {
        return -14;
    }
    snd_fxinitbus(s, 0, 0, 0, u64::MAX, -1);
    for off in sndgs::RESTOREHOOKS {
        let f = s.r64(SNDGS + off);
        if f != 0 {
            RESTORE_HOOK.get(f)(s);
        }
    }
    snd_stopall(s);
    let f = s.r64(SNDGS + sndgs::BANKREMOVE);
    if f != 0 {
        BANK_REMOVE.get(f)(s, -1);
    }
    sndplatform_restore(s);
    sndsys_entercritical(s);
    let v = s.r64(SNDGS + sndgs::VOICES);
    sndmemi_free(s, v);
    let b = s.r64(SNDGS + sndgs::BANKS);
    sndmemi_free(s, b);
    sndsys_leavecritical(s);
    let r = sndmemi_restore(s);
    s.w8(SNDGS + sndgs::INITED, 0);
    sndi_mutexfree(s);
    r
}

/// Returns the init flag, sign-extended to i32.
pub fn sndsys_inited(s: &Snd) -> i32 {
    i32::from(s.ri8(SNDGS + sndgs::INITED))
}

#[cfg(test)]
mod tests;
