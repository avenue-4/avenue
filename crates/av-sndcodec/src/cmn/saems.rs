//! Part 1 (S09): the AEMS runtime. Component evaluators, module evaluation, the 100 Hz client timer
//! update, component values, instance creation and destruction, and the module link ordering. The
//! byte swappers that the bank version 5 swap in S08 calls are here too. Part 2 (S10, below): the
//! system API (add/remove system and banks, events, globals), the remaining swappers and the
//! SNDAEMS pointer table entry points.
//!
//! Layouts (`x86_64`):
//! - a module bank: an i32 module count, then the modules ([`module`]).
//! - a module's static components: records ([`st`]) that follow the module header.
//! - an instance ([`inst`]): a header, then one component ([`comp`]) per static record, then the
//!   components' input slots and private arrays (sized when the instance is created).
//!
//! Integer semantics are the binary's: wrapping arithmetic, 32/64-bit `idiv`/`div` where the
//! machine code has them. An unguarded division by zero (or `INT_MIN / -1`) is a SIGFPE in the
//! original; the port panics with the function's address there ([`fpe`]).

use crate::Snd;
use crate::cmn::saemsbnk::snd_aems_linkbank;
use crate::cmn::saemsstr::sndaemsi_streamupdatestatus;
use crate::cmn::sbremove::snd_bankremove;
use crate::cmn::sclnt100::{sndsys_add100hzclient, sndsys_remove100hzclient};
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::cmn::srandom::isnd_random;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::cmn::ssine::isnd_sin;
use crate::cmn::sst::snd_strm_purge;
use crate::cmn::sstop::snd_stop;
use crate::dispatch::{
    AEMS_ADDBANK, AEMS_COMP, AEMS_EVENT, AEMS_INT, AEMS_INT_INT, AEMS_INT_PTR, AEMS_PLAYER, AEMS_SEND, AEMS_VOID,
    CLIENT_100HZ, RESTORE_HOOK,
};
use crate::globals::{
    AEMSCOMPINFO, SNDAEMS, SNDAEMS_ADDMODULEBANK, SNDAEMS_ADDSYSTEM, SNDAEMS_BEGINEVENT, SNDAEMS_ENDEVENT,
    SNDAEMS_REMOVEMODULEBANK, SNDAEMS_REMOVESYSTEM, SNDAEMS_SETGLOBAL, SNDGS, sndaems as ga, sndgs,
};
use crate::mac::enum_list_swap::{safe_swap_complinks, safe_swap_connectionlists, safe_swap_enumlists};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::mix::with_local_snd;
use framework::cast::*;

/// `swap_int` does nothing: the data is already little-endian.
pub fn swap_int(_m: &mut Mem, _p: SndPtr) {}

/// `swap_ushort` does nothing: the data is already little-endian.
pub fn swap_ushort(_m: &mut Mem, _p: SndPtr) {}

/// A component instance (0x58 bytes; `AEMSCOMPDYNAMIC*`).
pub mod comp {
    pub const SIZE: u64 = 0x58;
    /// The static record ([`super::st`]).
    pub const STATIC: u64 = 0x00;
    /// u8: connected inputs (reordering) / for a warp, 1.
    pub const NCONN: u64 = 0x08;
    /// u8: already ordered.
    pub const ORDERED: u64 = 0x09;
    /// u16: number of output links at [`LINKS`].
    pub const NLINKS: u64 = 0x0a;
    /// Output links: {int* src, int* dst}, 16 bytes each.
    pub const LINKS: u64 = 0x10;
    /// int*: the input slots.
    pub const INPUTS: u64 = 0x18;
    /// i32 output (or, for a demux, the output array pointer).
    pub const OUT: u64 = 0x20;
}

/// A static component record (0x28 bytes, in the module bank).
pub mod st {
    pub const SIZE: u64 = 0x28;
    /// u8: the component type (index of `_aemscompinfo`).
    pub const TYPE: u64 = 0x04;
    /// u8: number of inputs.
    pub const NIN: u64 = 0x05;
    /// u8: number of outputs (the reorder code reads a byte).
    pub const NOUT: u64 = 0x06;
    /// Output lists: {u16 (comp, input)* targets, i16 count at +8}, 16 bytes each.
    pub const OUTS: u64 = 0x08;
    /// First parameter.
    pub const P10: u64 = 0x10;
}

/// A module (0x28 bytes, `MODULE`).
pub mod module {
    pub const SIZE: u64 = 0x28;
    /// i16: maximum instances.
    pub const MAXINST: u64 = 0x02;
    /// i16: number of components.
    pub const NCOMP: u64 = 0x04;
    /// i16: update kind (0 timer, 1 event), compared with `_SNDAEMSI_updatemodule`'s third arg.
    pub const KIND: u64 = 0x06;
    /// The static records ([`super::st`]).
    pub const STATICS: u64 = 0x10;
    /// The instance table: {INSTANCE** slots, i16 count at +8}.
    pub const INSTTAB: u64 = 0x18;
    /// i32: number of links of one instance (reordermodule2).
    pub const NLINKS: u64 = 0x20;
    /// i32: number of ordered components (reordermodule2).
    pub const NORDER: u64 = 0x24;
}

/// An instance header (0x30 bytes).
pub mod inst {
    pub const HEADER: u64 = 0x30;
    /// i32 id.
    pub const ID: u64 = 0x00;
    /// u8: created.
    pub const ACTIVE: u64 = 0x04;
    /// The instance's component records.
    pub const COMPS: u64 = 0x08;
    /// i32: number of components in [`ORDER`].
    pub const NORDER: u64 = 0x10;
    /// comp*[]: evaluation order (followed by the links).
    pub const ORDER: u64 = 0x18;
    /// The link array.
    pub const LINKS: u64 = 0x20;
    /// The destroy component (type 28) or the last component.
    pub const DESTROY: u64 = 0x28;
}

/// Component types (the `_aemscompinfo` index) the runtime treats specially.
pub const T_PLAYER: u8 = 4;
pub const T_STATIC: u8 = 20;
pub const T_WARP: u8 = 22;
pub const T_DESTROY: u8 = 28;

/// The original's SIGFPE (an `idiv`/`div` by zero or `INT_MIN / -1`): the port panics with the
/// name of the function that divided.
#[cold]
fn fpe(at: &'static str) -> ! {
    panic!("{at}: integer division fault (SIGFPE in the original)")
}

fn idiv32(a: i32, b: i32, at: &'static str) -> i32 {
    a.checked_div(b).unwrap_or_else(|| fpe(at))
}
fn idiv64(a: i64, b: i64, at: &'static str) -> i64 {
    a.checked_div(b).unwrap_or_else(|| fpe(at))
}
fn udiv32(a: u32, b: u32, at: &'static str) -> u32 {
    a.checked_div(b).unwrap_or_else(|| fpe(at))
}
fn urem32(a: u32, b: u32, at: &'static str) -> u32 {
    a.checked_rem(b).unwrap_or_else(|| fpe(at))
}

/// Input slot `i` of component `c`.
fn inp(m: &Mem, c: SndPtr, i: u64) -> i32 {
    m.ri32(m.r64(c + comp::INPUTS) + 4 * i)
}
fn period(m: &Mem) -> i32 {
    m.ri32(SNDAEMS + ga::PERIOD)
}

/// Empty: the value is set by the event code.
pub fn aemsi_updateinparam(_s: &mut Snd, _c: SndPtr, _m: SndPtr) {}

/// A positive output lasts two updates: the first sets the flag, the second clears the output and the flag together.
pub fn aemsi_updatetrigger(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    if s.ri32(c + 0x20) <= 0 {
        return;
    }
    if s.ri32(c + 0x24) != 0 {
        s.w64(c + 0x20, 0);
    } else {
        s.wi32(c + 0x24, 1);
    }
}

/// Clamps the pitch input to at most 0xffff and the volume input to at most 0x7fff.
/// On a start (the first byte of the flag is set and the start input is 1), picks the patch number from the
/// static's patch list (index input, clamped unsigned to count-1) into the u16 patch number field, then
/// dispatches by it: >= 0xc000 to the stream hook, 0x8000..0xbfff to the second hook, 0x4000..0x7fff to the
/// bank hook.
pub fn sndaemsi_updateplayer(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let mut i = s.r64(c + comp::INPUTS);
    if s.r32(i) >= 0x1_0000 {
        s.w32(i, 0xffff);
        i = s.r64(c + comp::INPUTS);
    }
    if s.r32(i + 8) >= 0x8000 {
        s.w32(i + 8, 0x7fff);
        i = s.r64(c + comp::INPUTS);
    }
    let dl = u32::from(s.r8(c + 0x42));
    let ax = if dl == 0 && s.r32(i + 0x1c) != dl && s.r32(i + 0x1c) == 1 {
        let idx = s.r32(i + 0x18);
        let pl = s.r64(stp + 0x10);
        let n = i32::from(s.ri16(pl + 8));
        let k = if idx < n.cast_unsigned() { idx } else { (n - 1).cast_unsigned() };
        let ax = s.r16(s.r64(pl) + 4 * u64::from(k));
        s.w16(c + 0x40, ax);
        ax
    } else {
        s.r16(c + 0x40)
    };
    let hook = if ax >= 0xc000 {
        ga::PLAYER_STREAM
    } else if (ax.cast_signed()) < 0 {
        ga::PLAYER_8000
    } else if ax >= 0x4000 {
        ga::PLAYER_BANK
    } else {
        return;
    };
    let f = s.r64(SNDAEMS + hook);
    AEMS_PLAYER.get(f)(s, c);
}

/// Entering the range between the first pair of bounds while disarmed arms (sets the armed flag to 1) and fires:
/// output and hold are set to 1 together.
/// The hold counts down. Inside the second pair of bounds while armed it disarms; otherwise the output drops.
pub fn aemsi_updaterangetrig(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let v = inp(s, c, 0);
    if v >= s.ri32(stp + 0x10) && v <= s.ri32(stp + 0x14) && s.ri32(c + 0x28) == 0 {
        s.wi32(c + 0x28, 1);
        s.w64(c + 0x20, 0x1_0000_0001);
        return;
    }
    let h = s.ri32(c + 0x24);
    if h > 0 {
        s.wi32(c + 0x24, h - 1);
        return;
    }
    let off = if v >= s.ri32(stp + 0x18) && v <= s.ri32(stp + 0x1c) && s.ri32(c + 0x28) == 1 { 0x28 } else { 0x20 };
    s.wi32(c + off, 0);
}

/// A breakpoint envelope of segments, each an i32 duration ms and an i32 level, with an i16 count, an i16
/// release segment and a start level.
/// The gate input drives it: 1 attack, 2 hold, 3 release, anything else off. Within a segment the level is `start + (((end - start) * ((elapsed << 32) / duration)) >> 32)`, computed in 64 bits. A u16 field keeps the last
/// gate.
pub fn aemsi_updateenvelope(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    const AT: &str = "aemsi_updateenvelope";
    let stp = s.r64(c);
    let ip = s.r64(c + comp::INPUTS);
    let g = s.ri32(ip);
    let run = match g {
        3 => {
            let last = i32::from(s.r16(c + 0x2a));
            if last != 3 && (i32::from(s.ri16(stp + 0x1a)) - 1) > i32::from(s.ri16(c + 0x28)) {
                s.wi32(c + 0x24, 0);
                let k = (i32::from(s.r16(stp + 0x1a)) - 1).trunc::<i16>();
                s.wi16(c + 0x28, k);
                let lv = s.ri32(s.r64(stp + 0x10).wrapping_add((i64::from(k) * 8 - 4).cast_unsigned()));
                s.wi32(c + 0x2c, lv);
                s.wi32(c + 0x20, lv);
                false
            } else {
                true
            }
        }
        2 => false,
        1 => {
            if s.r16(c + 0x2a) == 0 {
                s.wi32(c + 0x24, 0);
                s.wi16(c + 0x28, 0);
                let v = s.ri32(stp + 0x1c);
                s.wi32(c + 0x20, v);
                let v = s.ri32(stp + 0x1c);
                s.wi32(c + 0x2c, v);
                false
            } else {
                true
            }
        }
        _ => {
            s.wi32(c + 0x20, 0);
            false
        }
    };
    if run {
        let k = i64::from(s.ri16(c + 0x28));
        if (k.trunc::<i16>()) < s.ri16(stp + 0x18) {
            let t = s.ri32(c + 0x24).wrapping_add(period(s));
            s.wi32(c + 0x24, t);
            let seg = s.r64(stp + 0x10).wrapping_add((k * 8).cast_unsigned());
            let dur = i64::from(s.ri32(seg));
            if t < dur.trunc::<i32>() {
                let q = idiv64((u64::from(t.cast_unsigned()) << 32).cast_signed(), dur, AT);
                let start = s.ri32(c + 0x2c);
                let d = i64::from(s.ri32(seg + 4)).wrapping_sub(i64::from(start)).wrapping_mul(q);
                s.wi32(c + 0x20, ((d.cast_unsigned() >> 32) as i32).wrapping_add(start));
            } else {
                s.wi32(c + 0x24, 0);
                let lv = s.ri32(s.r64(stp + 0x10).wrapping_add((k * 8 + 4).cast_unsigned()));
                s.wi32(c + 0x2c, lv);
                let n = (k.trunc::<i32>() + 1).trunc::<i16>();
                s.wi16(c + 0x28, n);
                let v = if n < s.ri16(stp + 0x18) { lv } else { 0 };
                s.wi32(c + 0x20, v);
            }
        } else if g != 2 {
            s.wi32(c + 0x20, 0);
        }
    }
    let g = s.r16(ip);
    s.w16(c + 0x2a, g);
}

/// Input 1 inside [p10, p14] loads the count.
/// Otherwise a rising edge of input 0 steps it up (if byte p18 is nonzero) or down, wrapping to the other bound once it was at or past the bound.
pub fn aemsi_updatecounter(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let v = inp(s, c, 1);
    if v >= s.ri32(stp + 0x10) && v <= s.ri32(stp + 0x14) {
        s.wi32(c + 0x20, v);
    } else if inp(s, c, 0) != 0 && s.ri32(c + 0x24) == 0 {
        let d = s.ri32(c + 0x20);
        if s.r8(stp + 0x18) != 0 {
            s.wi32(c + 0x20, d.wrapping_add(1));
            if d >= s.ri32(stp + 0x14) {
                let lo = s.ri32(stp + 0x10);
                s.wi32(c + 0x20, lo);
            }
        } else {
            s.wi32(c + 0x20, d.wrapping_sub(1));
            if d <= s.ri32(stp + 0x10) {
                let hi = s.ri32(stp + 0x14);
                s.wi32(c + 0x20, hi);
            }
        }
    }
    let t = inp(s, c, 0);
    s.wi32(c + 0x24, t);
}

/// On a rising edge of input 0, draws a random value by mode (a byte field):
/// 0 weighted: u8 weights are summed until they pass `rnd % 100`; 1 uniform in [min, max]; 2 no-repeat: u16 use counts are compared against the round i16.
/// The last trigger is stored in a field on every call.
pub fn aemsi_updaterandom(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    const AT: &str = "aemsi_updaterandom";
    if inp(s, c, 0) != 0 && s.ri32(c + 0x34) == 0 {
        let stp = s.r64(c);
        match s.r8(stp + 0x20) {
            2 => {
                let r = isnd_random(s);
                let mut lo = s.ri32(stp + 0x10);
                let mut hi = s.ri32(stp + 0x14);
                let mut e = urem32(r, (hi.wrapping_add(1).wrapping_sub(lo)).cast_unsigned(), AT).cast_signed();
                loop {
                    let range = hi.wrapping_sub(lo);
                    if e <= range {
                        let cnt = s.r64(c + 0x28);
                        let round = i32::from(s.ri16(c + 0x30));
                        let mut k = i64::from(e) - 1;
                        let mut ecx = e;
                        loop {
                            let a = cnt.wrapping_add(((k + 1) * 2).cast_unsigned());
                            let u = i32::from(s.r16(a));
                            if u != round {
                                s.w16(a, (u + 1).trunc::<u16>());
                                let v = ecx.wrapping_add(s.ri32(stp + 0x10));
                                s.wi32(c + 0x20, v);
                                return finish_random(s, c);
                            }
                            ecx = ecx.wrapping_add(1);
                            k += 1;
                            if k >= i64::from(range) {
                                break;
                            }
                        }
                    }
                    if e > 0 {
                        let cnt = s.r64(c + 0x28);
                        let round = i32::from(s.ri16(c + 0x30));
                        for k in 0..i64::from(e) {
                            let a = cnt.wrapping_add((k * 2).cast_unsigned());
                            let u = i32::from(s.r16(a));
                            if u != round {
                                s.w16(a, (u + 1).trunc::<u16>());
                                let v = (k.trunc::<i32>()).wrapping_add(s.ri32(stp + 0x10));
                                s.wi32(c + 0x20, v);
                                return finish_random(s, c);
                            }
                        }
                    }
                    let lo0 = s.ri32(stp + 0x10);
                    e = e.wrapping_add(i32::from(s.ri32(c + 0x20) == lo0.wrapping_add(e)));
                    if e > s.ri32(stp + 0x14) {
                        e = lo0;
                    }
                    let rd = s.r16(c + 0x30).wrapping_add(1);
                    s.w16(c + 0x30, rd);
                    lo = s.ri32(stp + 0x10);
                    hi = s.ri32(stp + 0x14);
                }
            }
            0 => {
                let r = isnd_random(s);
                let lo = s.ri32(stp + 0x10);
                let hi = s.ri32(stp + 0x14);
                if hi >= lo {
                    let x = (r % 100).cast_signed();
                    let w = s.r64(stp + 0x18);
                    let last = i64::from(hi.wrapping_sub(lo));
                    let mut acc = 0i32;
                    let mut k = 0i64;
                    loop {
                        acc = i32::from(s.r8(w.wrapping_add(k.cast_unsigned()))).wrapping_add(acc);
                        if acc > x {
                            s.wi32(c + 0x20, lo.wrapping_add(k.trunc::<i32>()));
                            break;
                        }
                        let more = k < last;
                        k += 1;
                        if !more {
                            break;
                        }
                    }
                }
            }
            1 => {
                let r = isnd_random(s);
                let lo = s.ri32(stp + 0x10);
                let n = s.ri32(stp + 0x14).wrapping_add(1).wrapping_sub(lo).cast_unsigned();
                s.wi32(c + 0x20, (urem32(r, n, AT).cast_signed()).wrapping_add(lo));
            }
            _ => {}
        }
    }
    finish_random(s, c);
}

fn finish_random(s: &mut Snd, c: SndPtr) {
    let t = inp(s, c, 0);
    s.wi32(c + 0x34, t);
}

/// Input 0 selects input `n` (u32 index); 0 selects nothing (output 0).
pub fn aemsi_updatemux(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let ip = s.r64(c + comp::INPUTS);
    let n = u64::from(s.r32(ip));
    let v = if n == 0 { 0 } else { s.ri32(ip.wrapping_add(4 * n)) };
    s.wi32(c + 0x20, v);
}

/// Output `k` of the array (its count is the first parameter) is input 1 when `k == (u32)(input 0 - 1)`,
/// otherwise 0.
pub fn aemsi_updatedemux(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    if s.ri32(stp + 0x10) <= 0 {
        return;
    }
    let mut k = 0u64;
    loop {
        let ip = s.r64(c + comp::INPUTS);
        let sel = u64::from(s.ri32(ip).wrapping_sub(1).cast_unsigned());
        let v = if k == sel { s.ri32(ip + 4) } else { 0 };
        let o = s.r64(c + 0x20);
        s.wi32(o + 4 * k, v);
        k += 1;
        if k.cast_signed() >= i64::from(s.ri32(stp + 0x10)) {
            break;
        }
    }
}

/// The wrapping sum of the p10 inputs, capped at p14.
pub fn aemsi_updateadd(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let n = i64::from(s.ri32(stp + 0x10));
    let mut v = 0i32;
    for k in 0..n.max(0).cast_unsigned() {
        v = v.wrapping_add(inp(s, c, k));
    }
    let cap = s.ri32(stp + 0x14);
    s.wi32(c + 0x20, if v > cap { cap } else { v });
}

/// `in0 - in1` with wrapping, floored at p10.
pub fn aemsi_updatesubtract(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let v = inp(s, c, 0).wrapping_sub(inp(s, c, 1));
    let f = s.ri32(stp + 0x10);
    s.wi32(c + 0x20, if v < f { f } else { v });
}

/// Starts at input 0, then for inputs 1..p14 computes `v = ((u64)(u32)in[k] * (i64)v) / (i64)p10` in 64-bit arithmetic, keeping the low 32 bits.
/// p10 = 0 faults.
pub fn aemsi_updatescale(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    const AT: &str = "aemsi_updatescale";
    let stp = s.r64(c);
    let mut v = inp(s, c, 0);
    s.wi32(c + 0x20, v);
    if s.ri32(stp + 0x14) < 2 {
        return;
    }
    let mut k = 1u64;
    loop {
        let x = i64::from(inp(s, c, k).cast_unsigned()).wrapping_mul(i64::from(v));
        v = idiv64(x, i64::from(s.ri32(stp + 0x10)), AT).trunc::<i32>();
        s.wi32(c + 0x20, v);
        k += 1;
        if k.cast_signed() >= i64::from(s.ri32(stp + 0x14)) {
            break;
        }
    }
}

/// `in1 * in0` in 32 bits, capped at p10.
pub fn aemsi_updatemultiply(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let v = inp(s, c, 1).wrapping_mul(inp(s, c, 0));
    let cap = s.ri32(stp + 0x10);
    s.wi32(c + 0x20, if v > cap { cap } else { v });
}

/// Unsigned `in0 / in1`, or 0 when in1 = 0.
// Kept as an explicit branch: the dividend is read only when the divisor is non-zero.
#[allow(clippy::manual_checked_ops)]
pub fn aemsi_updatedivide(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let d = inp(s, c, 1).cast_unsigned();
    let v = if d == 0 { 0 } else { inp(s, c, 0).cast_unsigned() / d };
    s.w32(c + 0x20, v);
}

/// Unsigned `in0 % in1`, unguarded: in1 = 0 faults.
pub fn aemsi_updatemodulo(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let v = urem32(inp(s, c, 0).cast_unsigned(), inp(s, c, 1).cast_unsigned(), "aemsi_updatemodulo");
    s.w32(c + 0x20, v);
}

/// Input 0 is clamped to [i16 p1a, i16 p1c] and scaled to an index `(v - lo) * (i16 p18 - 1) / (hi - lo)` (32-bit, unguarded) into the i16 table at p10.
pub fn aemsi_updatetable(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let mut v = inp(s, c, 0);
    s.wi32(c + 0x20, v);
    let lo = i32::from(s.ri16(stp + 0x1a));
    let hi = i32::from(s.ri16(stp + 0x1c));
    if v < lo {
        s.wi32(c + 0x20, lo);
        v = lo;
    } else if v > hi {
        s.wi32(c + 0x20, hi);
        v = hi;
    }
    let n = i32::from(s.ri16(stp + 0x18)) - 1;
    let k = idiv32(n.wrapping_mul(v.wrapping_sub(lo)), hi.wrapping_sub(lo), "aemsi_updatetable");
    s.wi32(c + 0x20, k);
    let t = i32::from(s.ri16(s.r64(stp + 0x10).wrapping_add((i64::from(k) * 2).cast_unsigned())));
    s.wi32(c + 0x20, t);
}

/// A rising edge of input 0 restarts the elapsed time.
/// Once it reaches input 1 (and is within the bound parameter), the output fires for one update. Past either bound the timer stops (-1). The elapsed time advances by the engine update
/// period while >= 0.
pub fn aemsi_updatedelaytrig(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let ip = s.r64(c + comp::INPUTS);
    if s.ri32(ip) != 0 && s.ri32(c + 0x28) == 0 {
        s.wi32(c + 0x24, 0);
    }
    let t = s.ri32(c + 0x24);
    let d = s.ri32(ip + 4);
    let lim = s.ri32(stp + 0x10);
    if !(t < d && t <= lim) && s.ri32(c + 0x20) == 0 {
        s.wi32(c + 0x20, 1);
    } else if t > d || t > lim {
        s.w64(c + 0x20, 0xffff_ffff_0000_0000);
        let v = s.ri32(ip);
        s.wi32(c + 0x28, v);
        return;
    } else {
        s.wi32(c + 0x20, 0);
    }
    let v = s.ri32(ip);
    s.wi32(c + 0x28, v);
    if t >= 0 {
        let v = t.wrapping_add(period(s));
        s.wi32(c + 0x24, v);
    }
}

/// A ring of i16 samples (its length is the first parameter divided by the period, with a write head and a read head) records input 0 and reads it back input 1 ms later,
/// capped at the ring length.
/// The divisions by the period are unguarded.
pub fn aemsi_updatedelayline(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    const AT: &str = "aemsi_updatedelayline";
    let stp = s.r64(c);
    let base = s.r64(c + 0x28);
    let mut w = s.r64(c + 0x30).wrapping_add(2);
    s.w64(c + 0x30, w);
    let per = period(s);
    let n = idiv32(s.ri32(stp + 0x10), per, AT);
    if w >= base.wrapping_add((i64::from(n) * 2).cast_unsigned()) {
        s.w64(c + 0x30, base);
        w = base;
    }
    let v = s.r16(s.r64(c + comp::INPUTS));
    s.w16(w, v);
    let dly = idiv32(inp(s, c, 1), per, AT);
    let n = idiv32(s.ri32(stp + 0x10), per, AT);
    let back = w.wrapping_sub((i64::from(dly) * 2).cast_unsigned());
    let mut r = if dly < n { back } else { w.wrapping_add(2).wrapping_sub((i64::from(n) * 2).cast_unsigned()) };
    s.w64(c + 0x38, r);
    if r < base {
        let n = idiv32(s.ri32(stp + 0x10), per, AT);
        r = r.wrapping_add((i64::from(n) * 2).cast_unsigned());
        s.w64(c + 0x38, r);
    }
    let v = i32::from(s.ri16(r));
    s.wi32(c + 0x20, v);
}

/// Empty: a static's value is copied into its targets when the instance is ordered.
pub fn aemsi_updatestatic(_s: &mut Snd, _c: SndPtr, _m: SndPtr) {}

/// With two inputs connected, the u16 phase step is `min((period << 16) / max(period input, 1), 0xffff)` (unsigned). The phase wraps at `0x1_0000`.
/// Wave selected by a u16 parameter: 0 sine (`sin(phase >> 6) * amp >> 16`, with the unipolar flag == 1 shifted to unipolar), 1 square, 2 saw, 3 triangle. The unipolar flag
/// selects unipolar or bipolar output for each wave.
/// Amplitude is input 1; products are 32-bit.
pub fn aemsi_updateoscillator(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let step = u32::from(if s.r8(c + 8) == 2 {
        let p = inp(s, c, 0);
        let d = (if p != 0 { p } else { 1 }).cast_unsigned();
        let q = udiv32((period(s).cast_unsigned()) << 16, d, "aemsi_updateoscillator");
        let v = if q < 0xffff { q.trunc::<u16>() } else { 0xffff };
        s.w16(c + 0x24, v);
        v
    } else {
        s.r16(c + 0x24)
    });
    let ph = s.r32(c + 0x28);
    let e = ph.wrapping_add(step);
    let phase = if e <= 0xffff { e } else { ph.wrapping_add(step).wrapping_sub(0x1_0000) };
    s.w32(c + 0x28, phase);
    let out = match s.r16(stp + 0x10) {
        0 => {
            let a = inp(s, c, 1).cast_unsigned();
            let v = (isnd_sin(s, phase >> 6).cast_unsigned()).wrapping_mul(a) >> 16;
            s.w32(c + 0x20, v);
            if s.r16(stp + 0x12) != 1 {
                return;
            }
            (v.wrapping_add(inp(s, c, 1).cast_unsigned()).cast_signed() >> 1).cast_unsigned()
        }
        2 => {
            let x = phase.wrapping_mul(inp(s, c, 1).cast_unsigned());
            if s.r16(stp + 0x12) == 1 {
                x >> 16
            } else {
                let v = x >> 15;
                s.w32(c + 0x20, v);
                v.wrapping_sub(inp(s, c, 1).cast_unsigned())
            }
        }
        3 => {
            let t = if phase < 0x8000 { phase } else { 0x10000u32.wrapping_sub(phase) };
            let x = t.wrapping_mul(inp(s, c, 1).cast_unsigned());
            if s.r16(stp + 0x12) != 0 {
                x >> 15
            } else {
                let v = x >> 14;
                s.w32(c + 0x20, v);
                v.wrapping_sub(inp(s, c, 1).cast_unsigned())
            }
        }
        1 => {
            if phase >= 0x8000 {
                inp(s, c, 1).cast_unsigned()
            } else if s.r16(stp + 0x12) == 1 {
                0
            } else {
                0u32.wrapping_sub(inp(s, c, 1).cast_unsigned())
            }
        }
        _ => return,
    };
    s.w32(c + 0x20, out);
}

/// Output equals input 0.
pub fn aemsi_updatewarp(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let v = inp(s, c, 0);
    s.wi32(c + 0x20, v);
}

/// The largest of the p10 inputs, starting from 0.
pub fn aemsi_updatemax(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let n = i64::from(s.ri32(stp + 0x10));
    let mut v = 0i32;
    for k in 0..n.max(0).cast_unsigned() {
        let x = inp(s, c, k);
        if x >= v {
            v = x;
        }
    }
    s.wi32(c + 0x20, v);
}

/// The smallest of the p10 inputs, starting from 0x7fffffff.
pub fn aemsi_updatemin(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let n = i64::from(s.ri32(stp + 0x10));
    let mut v = i32::MAX;
    for k in 0..n.max(0).cast_unsigned() {
        let x = inp(s, c, k);
        if x <= v {
            v = x;
        }
    }
    s.wi32(c + 0x20, v);
}

/// A rising edge of input k (its last value, an i16 kept per input, <= 0) outputs state k from the i16 table parameter. The inputs' low halves are kept as the
/// last values.
pub fn aemsi_updatestategen(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    if s.ri32(stp + 0x10) <= 0 {
        return;
    }
    let prev = s.r64(c + 0x28);
    let mut k = 0u64;
    loop {
        let ip = s.r64(c + comp::INPUTS);
        if s.ri16(prev + 2 * k) <= 0 && s.ri32(ip + 4 * k) != 0 {
            let v = i32::from(s.ri16(s.r64(stp + 0x18) + 2 * k));
            s.wi32(c + 0x20, v);
        }
        let v = s.r16(ip + 4 * k);
        s.w16(prev + 2 * k, v);
        k += 1;
        if k.cast_signed() >= i64::from(s.ri32(stp + 0x10)) {
            break;
        }
    }
}

/// A nonzero input destroys the instance (its id) of `module`, via [`sndaemsi_destroyinstance`].
pub fn sndaemsi_updatedestroy(s: &mut Snd, c: SndPtr, module: SndPtr) {
    if inp(s, c, 0) == 0 {
        return;
    }
    let id = s.ri32(c + 0x24);
    sndaemsi_destroyinstance(s, module, id);
}

/// When any of the inputs changed (last values kept per input), sends the configured event with them as parameters.
/// Begins the event through the engine's event-begin hook, then calls each send callback in the callback table with the instance id and the event. The event is built on the stack: i32 id, then the parameters.
pub fn sndaemsi_updatesend(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    if s.ri32(stp + 0x10) <= 0 {
        return;
    }
    let prev = s.r64(c + 0x28);
    let mut changed = false;
    let mut k = 0u64;
    let n = loop {
        let v = inp(s, c, k);
        if s.ri32(prev + 4 * k) != v {
            changed = true;
        }
        s.wi32(prev + 4 * k, v);
        k += 1;
        let n = i64::from(s.ri32(stp + 0x10));
        if k.cast_signed() >= n {
            break n;
        }
    };
    if !changed {
        return;
    }
    // The EVENT local spans -0x70..-0x28 of the frame (the stack canary follows).
    with_local_snd(s, 0x48, |s, l| {
        let id = s.ri32(stp + 0x14);
        s.wi32(l, id);
        if n.trunc::<i32>() > 0 {
            let mut k = 0u64;
            loop {
                let v = inp(s, c, k);
                s.wi32(l + 4 + 4 * k, v);
                k += 1;
                if k.cast_signed() >= i64::from(s.ri32(stp + 0x10)) {
                    break;
                }
            }
        }
        let f = s.r64(SNDAEMS_BEGINEVENT);
        AEMS_EVENT.get(f)(s, l);
        let mut i = 0u64;
        while i < u64::from(s.r8(SNDAEMS + ga::NSENDS)) {
            let f = s.r64(SNDAEMS + ga::SENDS + 8 * i);
            let id = s.ri32(c + 0x24);
            AEMS_SEND.get(f)(s, id, l);
            i += 1;
        }
    });
}

/// Input 0 is clamped to [p1c, p20] and turned into an index `(v - lo) * p18 / (1 - lo + hi)` (32-bit, unguarded) into the table at p10.
/// Entries are i32 (p24 = 4), i16 (2) or i8.
pub fn aemsi_updatetable2(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let stp = s.r64(c);
    let mut v = inp(s, c, 0);
    s.wi32(c + 0x20, v);
    let lo = s.ri32(stp + 0x1c);
    if v < lo {
        v = lo;
        s.wi32(c + 0x20, v);
    } else {
        let hi = s.ri32(stp + 0x20);
        if v > hi {
            v = hi;
            s.wi32(c + 0x20, v);
        }
    }
    let (lo, hi) = (s.ri32(stp + 0x1c), s.ri32(stp + 0x20));
    let k = idiv32(
        v.wrapping_sub(lo).wrapping_mul(s.ri32(stp + 0x18)),
        1i32.wrapping_sub(lo).wrapping_add(hi),
        "aemsi_updatetable2",
    );
    s.wi32(c + 0x20, k);
    let t = s.r64(stp + 0x10);
    let k = i64::from(k);
    let v = match s.ri32(stp + 0x24) {
        4 => s.ri32(t.wrapping_add((k * 4).cast_unsigned())),
        2 => i32::from(s.ri16(t.wrapping_add((k * 2).cast_unsigned()))),
        _ => i32::from(s.ri8(t.wrapping_add(k.cast_unsigned()))),
    };
    s.wi32(c + 0x20, v);
}

/// Ramps the output toward input 2 over input 0 ms.
/// A new target or time restarts the ramp: start is stored in a field, the accumulator `(u32)out << 36` in another field, and the step `((i64)(target - out) * period << 24) / time` in a third. There is no ramp
/// when time <= 0.
/// Each update adds `(u64)(u32)in1 * step` and takes `acc >> 36`, stopping at the target.
pub fn sndaemsi_updateramp(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    let ip = s.r64(c + comp::INPUTS);
    let tgt = s.ri32(ip + 8);
    let cur = s.ri32(c + 0x20);
    if tgt == cur {
        return;
    }
    if tgt == s.ri32(c + 0x2c) && s.ri32(ip) == s.ri32(c + 0x24) {
        let st = s.r64(s.r64(c + 0x48));
        let acc = s.r64(c + 0x50);
        let v = u64::from(s.r32(ip + 4)).wrapping_mul(st).wrapping_add(s.r64(acc));
        s.w64(acc, v);
        let o = ((v.cast_signed()) >> 36) as i32;
        s.wi32(c + 0x20, o);
        let past = if cur < tgt { tgt < o } else { tgt > o };
        if past {
            s.wi32(c + 0x20, tgt);
        }
        return;
    }
    s.wi32(c + 0x28, cur);
    let acc = s.r64(c + 0x50);
    s.w64(acc, u64::from(cur.cast_unsigned()) << 36);
    let ip = s.r64(c + comp::INPUTS);
    let t = s.ri32(ip + 8);
    s.wi32(c + 0x2c, t);
    let d = i64::from(s.ri32(ip));
    s.wi32(c + 0x24, d.trunc::<i32>());
    if d > 0 {
        let x = (i64::from(period(s)).wrapping_mul(i64::from(t.wrapping_sub(cur)))) << 24;
        let st = s.r64(c + 0x48);
        s.w64(st, idiv64(x, d, "sndaemsi_updateramp").cast_unsigned());
    } else {
        s.wi32(c + 0x20, t);
    }
}

/// A one-update pulse when any input is nonzero. The input count is a u8 at the static's +5. The update after a pulse clears it.
pub fn sndaemsi_updatemerge(s: &mut Snd, c: SndPtr, _m: SndPtr) {
    if s.ri32(c + 0x20) == 1 {
        s.wi32(c + 0x20, 0);
        return;
    }
    let n = u64::from(s.r8(s.r64(c) + st::NIN));
    for k in 0..n {
        if inp(s, c, k) != 0 {
            s.wi32(c + 0x20, 1);
            return;
        }
    }
}

/// Runs at 100 Hz: updates the timer modules (kind 0).
pub fn aemsi_timerupdate(s: &mut Snd) {
    sndaemsi_updatemodules(s, 0);
}
pub const ADDR_TIMERUPDATE: u64 = IMAGE_BASE + 0x8e_9092;

/// Finds instance `id` of `module`: -1 when it has none, -13 when not found. Clears its slot.
/// Stops its playing players. Stream (>= 0xc000): the start input is cleared, the stream is purged and its status updated, and the stream hook runs. 0x8000..0xbfff: the second hook. Bank: the sound is
/// stopped.
/// Then frees its links and itself.
pub fn sndaemsi_destroyinstance(s: &mut Snd, module: SndPtr, id: i32) -> i32 {
    let t = s.r64(module + module::INSTTAB);
    if s.r16(t + 8) == 0 {
        return -1;
    }
    let n = i64::from(s.ri16(module + module::MAXINST));
    if n <= 0 {
        return -13;
    }
    let arr = s.r64(t);
    let mut k = 0i64;
    let p = loop {
        let p = s.r64(arr + 8 * k.cast_unsigned());
        if p != 0 && s.ri32(p) == id {
            break p;
        }
        k += 1;
        if k >= n {
            return -13;
        }
    };
    s.w64(arr + 8 * k.cast_unsigned(), 0);
    let t = s.r64(module + module::INSTTAB);
    let c = s.r16(t + 8).wrapping_sub(1);
    s.w16(t + 8, c);
    if s.ri16(module + module::NCOMP) > 0 {
        let mut j = 0i64;
        let mut off = 0u64;
        loop {
            let cs = s.r64(p + inst::COMPS);
            let cp = cs + off;
            if s.r8(s.r64(cp) + st::TYPE) == T_PLAYER && s.ri32(cp + 0x20) != 0 {
                let ax = s.r16(cp + 0x40);
                if ax >= 0xc000 {
                    let ip = s.r64(cp + comp::INPUTS);
                    s.wi32(ip + 0x1c, 0);
                    let h = s.ri32(cp + 0x34);
                    if h >= 0 {
                        snd_strm_purge(s, h);
                        s.wi32(cp + 0x2c, i32::MAX);
                        sndaemsi_streamupdatestatus(s, cp);
                    }
                    s.w8(cp + 0x42, 0);
                    let f = s.r64(SNDAEMS + ga::PLAYER_STREAM);
                    AEMS_PLAYER.get(f)(s, cp);
                } else if (ax.cast_signed()) < 0 {
                    let f = s.r64(SNDAEMS + ga::STOP_8000);
                    AEMS_PLAYER.get(f)(s, cp);
                } else if ax >= 0x4000 {
                    let h = s.ri32(cp + 0x2c);
                    snd_stop(s, h);
                }
            }
            j += 1;
            off += comp::SIZE;
            if j >= i64::from(s.ri16(module + module::NCOMP)) {
                break;
            }
        }
    }
    let l = s.r64(p + inst::ORDER);
    sndmemi_free(s, l);
    sndmemi_free(s, p);
    0
}

/// Runs the module update on every module of the 16 banks, rereading the bank list each time, with the update kind `kind`.
pub fn sndaemsi_updatemodules(s: &mut Snd, kind: i32) {
    for b in 0..16u64 {
        let bank = s.r64(s.r64(SNDAEMS + ga::BANKS) + 8 * b);
        if bank == 0 || s.ri32(bank + 0xc) <= 0 {
            continue;
        }
        let mut m = 0i32;
        loop {
            sndaemsi_updatemodule(s, b.trunc::<i32>(), m, kind);
            m += 1;
            let bank = s.r64(s.r64(SNDAEMS + ga::BANKS) + 8 * b);
            if m >= s.ri32(bank + 0xc) {
                break;
            }
        }
    }
}

/// Returns -9 when the module is at its maximum instance count. Otherwise uses the first free slot and allocates one zeroed block.
/// The block is sized for the header, 0x58 per component, 4 per input, and the private arrays: demux/send (p10 ints), delay line (p10 / period shorts + 4), state generator (p10 shorts + 2) and no-repeat random (range shorts + 4).
/// Each component is wired to its static record, input slots and arrays. The per-type initial state is set (delay trigger -1, counter start, destroy/send id, ramp accumulators).
/// The instance is ordered by [`sndaemsi_reordermodule2`] when `sys[2]` >= 8, otherwise by [`sndaemsi_reordermodule`]. Returns 0.
pub fn sndaemsi_createinstance(s: &mut Snd, sys: SndPtr, module: SndPtr, id: i32) -> i32 {
    const AT: &str = "sndaemsi_createinstance";
    let t = s.r64(module + module::INSTTAB);
    let nmax = i64::from(s.ri16(module + module::MAXINST));
    if i64::from(s.ri16(t + 8)) >= nmax {
        return -9;
    }
    let mut slot = 0i64;
    if nmax > 0 {
        let arr = s.r64(t);
        while slot < nmax && s.r64(arr + 8 * slot.cast_unsigned()) != 0 {
            slot += 1;
        }
    }
    let nc = i64::from(s.ri16(module + module::NCOMP));
    let mut size: i32 = 0x30;
    let mut comps: u64 = 0;
    if nc > 0 {
        let statics = s.r64(module + module::STATICS);
        let per = period(s);
        for k in 0..nc.cast_unsigned() {
            let sp = statics + k * st::SIZE;
            let ni = i32::from(s.r8(sp + st::NIN));
            size = size.wrapping_add(0x58).wrapping_add(ni * 4);
            let p10 = s.ri32(sp + 0x10);
            match s.ri8(sp + st::TYPE) {
                10 | 29 => size = size.wrapping_add(p10.wrapping_mul(4)),
                19 => size = size.wrapping_add(4).wrapping_add(idiv32(p10, per, AT).wrapping_mul(2)),
                25 => size = size.wrapping_add(2).wrapping_add(p10.wrapping_mul(2)),
                8 if s.r64(sp + 0x18) == 0 && s.r8(sp + 0x20) == 2 => {
                    size = size.wrapping_add(4).wrapping_add(s.ri32(sp + 0x14).wrapping_sub(p10).wrapping_mul(2));
                }
                _ => {}
            }
            comps += comp::SIZE;
        }
    }
    let b = sndmemi_allocz(s, size);
    let t = s.r64(module + module::INSTTAB);
    let a = s.r64(t) + 8 * slot.cast_unsigned();
    s.w64(a, b);
    let p = s.r64(s.r64(t) + 8 * slot.cast_unsigned());
    s.memset(b, 0, i64::from(size).wrap::<usize>());
    s.w8(p + inst::ACTIVE, 0);
    s.wi32(p + inst::ID, id);
    s.w64(p + inst::COMPS, b + inst::HEADER);
    if s.ri16(module + module::NCOMP) > 0 {
        let mut data = b + inst::HEADER + comps;
        let mut k = 0u64;
        loop {
            let c = b + inst::HEADER + k * comp::SIZE;
            let sp = s.r64(module + module::STATICS) + k * st::SIZE;
            s.w64(c + comp::STATIC, sp);
            let ni = u64::from(s.r8(sp + st::NIN));
            if ni != 0 {
                s.w64(c + comp::INPUTS, data);
                data = data.wrapping_add(4 * ni);
            } else {
                s.w64(c + comp::INPUTS, 0);
            }
            // 2-byte arrays end on a 4-byte boundary (`test $2` on the end address).
            let round4 = |end: u64| if end & 2 == 0 { end } else { end.wrapping_add(2) };
            match s.ri8(sp + st::TYPE) {
                18 => s.wi32(c + 0x24, -1),
                19 => {
                    s.w64(c + 0x28, data);
                    let n = i64::from(idiv32(s.ri32(sp + 0x10), period(s), AT));
                    s.w64(c + 0x30, data);
                    s.w64(c + 0x38, data);
                    data = round4(data.wrapping_add((2 + n * 2).cast_unsigned()));
                }
                25 => {
                    s.w64(c + 0x28, data);
                    let n = i64::from(s.ri32(sp + 0x10));
                    data = round4(data.wrapping_add((n * 2).cast_unsigned()));
                }
                28 => s.wi32(c + 0x24, id),
                29 => {
                    s.wi32(c + 0x24, id);
                    s.w64(c + 0x28, data);
                    data = data.wrapping_add((i64::from(s.ri32(sp + 0x10)) * 4).cast_unsigned());
                }
                31 => {
                    let a = (c + 0x30 + 7) & !7;
                    s.w64(c + 0x48, a);
                    s.w64(c + 0x50, a + 8);
                }
                10 => {
                    s.w64(c + 0x20, data);
                    data = data.wrapping_add((i64::from(s.ri32(sp + 0x10)) * 4).cast_unsigned());
                }
                7 => {
                    let v = if s.r8(sp + 0x18) == 0 { s.ri32(sp + 0x14) } else { s.ri32(sp + 0x10) };
                    s.wi32(c + 0x20, v);
                }
                8 if s.r64(sp + 0x18) == 0 && s.r8(sp + 0x20) == 2 => {
                    let n = i64::from(s.ri32(sp + 0x14).wrapping_add(1).wrapping_sub(s.ri32(sp + 0x10)));
                    s.w64(c + 0x28, data);
                    data = round4(data.wrapping_add((n * 2).cast_unsigned()));
                }
                _ => {}
            }
            k += 1;
            if k.cast_signed() >= i64::from(s.ri16(module + module::NCOMP)) {
                break;
            }
        }
    }
    s.w8(p + inst::ACTIVE, 1);
    let t = s.r64(module + module::INSTTAB);
    let c = s.r16(t + 8).wrapping_add(1);
    s.w16(t + 8, c);
    if s.ri8(sys + 2) >= 8 {
        sndaemsi_reordermodule2(s, module, p);
    } else {
        sndaemsi_reordermodule(s, module, p);
    }
    0
}

/// For module `m` of bank `b`, when its update kind (i16 +6) is `kind`: every created instance runs its ordered components through the component-type table's update function, each followed by its output links (`*dst = *src`).
/// An instance is then destroyed when its destroy component's input is set.
pub fn sndaemsi_updatemodule(s: &mut Snd, b: i32, m: i32, kind: i32) {
    let bank = s.r64(s.r64(SNDAEMS + ga::BANKS) + 8 * i64::from(b).cast_unsigned());
    let md = s.r64(bank + 0x10).wrapping_add((i64::from(m) * module::SIZE.cast_signed()).cast_unsigned());
    if i32::from(s.ri16(md + module::KIND)) != kind || s.ri16(md + module::MAXINST) <= 0 {
        return;
    }
    let mut i = 0u64;
    loop {
        let p = s.r64(s.r64(s.r64(md + module::INSTTAB)) + 8 * i);
        if p != 0 && s.r8(p + inst::ACTIVE) != 0 {
            let mut j = 0u64;
            while (j.cast_signed()) < i64::from(s.ri32(p + inst::NORDER)) {
                let c = s.r64(s.r64(p + inst::ORDER) + 8 * j);
                let ty = u64::from(s.r8(s.r64(c) + st::TYPE));
                let f = s.r64(AEMSCOMPINFO + 16 * ty);
                AEMS_COMP.get(f)(s, c, md);
                let mut l = 0u64;
                while l < u64::from(s.r16(c + comp::NLINKS)) {
                    let lk = s.r64(c + comp::LINKS) + 16 * l;
                    let v = s.r32(s.r64(lk));
                    let d = s.r64(lk + 8);
                    s.w32(d, v);
                    l += 1;
                }
                j += 1;
            }
            let dc = s.r64(p + inst::DESTROY);
            if s.ri32(s.r64(dc + comp::INPUTS)) != 0 {
                let id = s.ri32(p + inst::ID);
                sndaemsi_destroyinstance(s, md, id);
            }
        }
        i += 1;
        if i.cast_signed() >= i64::from(s.ri16(md + module::MAXINST)) {
            break;
        }
    }
}

/// The value kind of a component's type in the component info table (a u16).
fn value_kind(m: &Mem, c: SndPtr) -> u16 {
    m.r16(AEMSCOMPINFO + 16 * u64::from(m.r8(m.r64(c) + st::TYPE)) + 0xc)
}

/// Output `k` of component `c`, by its value kind:
/// 0: the static's value field, read via [`swap_int`] (a no-op); 1: the i32 slot at `0x20 + 4k` (k <= 0 uses the first); 2: element k of the array field. Any other kind reads address
/// 0.
pub fn aemsi_getcomponentvalue(m: &mut Mem, c: SndPtr, k: i32) -> i32 {
    match value_kind(m, c) {
        0 => {
            m.ri32(m.r64(c) + st::P10) // `SwapInt` on a stack copy: no-op on this build
        }
        2 => m.ri32(m.r64(c + 0x20).wrapping_add((i64::from(k) * 4).cast_unsigned())),
        1 => m.ri32(if k <= 0 { c + 0x20 } else { (c + 0x20).wrapping_add((i64::from(k) * 4).cast_unsigned()) }),
        _ => m.ri32(0),
    }
}

/// The address of output `k` (see [`aemsi_getcomponentvalue`]). Returns 0 for an unknown kind.
pub fn aemsi_getcomponentvaladdr(m: &Mem, c: SndPtr, k: i32) -> SndPtr {
    match value_kind(m, c) {
        0 => m.r64(c) + st::P10,
        2 => m.r64(c + 0x20).wrapping_add((i64::from(k) * 4).cast_unsigned()),
        1 => {
            if k <= 0 {
                c + 0x20
            } else {
                (c + 0x20).wrapping_add((i64::from(k) * 4).cast_unsigned())
            }
        }
        _ => 0,
    }
}

/// Output list `o` of static `sp`: (targets, i16 count address).
fn outs(m: &Mem, sp: SndPtr, o: u64) -> SndPtr {
    m.r64(sp + st::OUTS) + 16 * o
}

/// Destination slot of target `k` of output list `ol`: input `u16 +2` of component `u16 +0`.
fn target(m: &Mem, p: SndPtr, ol: SndPtr, k: u64) -> (SndPtr, SndPtr) {
    let e = m.r64(ol) + 4 * k;
    let tc = m.r64(p + inst::COMPS) + comp::SIZE * u64::from(m.r16(e));
    (tc, m.r64(tc + comp::INPUTS) + 4 * u64::from(m.r16(e + 2)))
}

/// Appends the link (output `o` of `c` -> `dst`) to `c`'s links.
fn add_link(m: &mut Mem, c: SndPtr, o: u64, dst: SndPtr) {
    let n = u64::from(m.r16(c + comp::NLINKS));
    m.w64(m.r64(c + comp::LINKS) + 16 * n + 8, dst);
    let a = aemsi_getcomponentvaladdr(m, c, o.trunc::<i32>());
    let n = u64::from(m.r16(c + comp::NLINKS));
    m.w64(m.r64(c + comp::LINKS) + 16 * n, a);
    m.w16(c + comp::NLINKS, (n + 1).trunc::<u16>());
}

/// Orders instance `p` of a version 8+ module. The bank's component order is already the evaluation order.
/// Allocates one block of `NORDER` order slots and `NLINKS` links. Every component except a sourceless static is ordered. A static's value is copied into its targets once. Every other output target becomes a link.
/// The destroy pointer is the last component. NCONN takes the static's input count.
pub fn sndaemsi_reordermodule2(s: &mut Snd, md: SndPtr, p: SndPtr) {
    let nord = s.ri32(md + module::NORDER);
    s.wi32(p + inst::NORDER, nord);
    let nl = s.ri32(md + module::NLINKS);
    let blk = sndmemi_allocz(s, (nl << 4).wrapping_add(nord.wrapping_mul(8)));
    s.w64(p + inst::ORDER, blk);
    let links = if s.ri32(md + module::NLINKS) == 0 {
        0
    } else {
        blk.wrapping_add((i64::from(s.ri32(md + module::NORDER)) * 8).cast_unsigned())
    };
    s.w64(p + inst::LINKS, links);
    let cs = s.r64(p + inst::COMPS);
    let n = i64::from(s.ri16(md + module::NCOMP));
    s.w64(p + inst::DESTROY, cs.wrapping_add((n * 0x58 - 0x58).cast_unsigned()));
    if n <= 0 {
        return;
    }
    let mut ord = blk;
    let mut li: i32 = 0;
    let mut ci = 0u64;
    loop {
        let c = cs + ci * comp::SIZE;
        let sp = s.r64(c);
        s.w16(c + comp::NLINKS, 0);
        let has_inputs = s.r8(sp + st::NIN) != 0;
        let is_static = s.r8(sp + st::TYPE) == T_STATIC;
        if has_inputs || !is_static {
            s.w64(ord, c);
            ord += 8;
        }
        let l = s.r64(p + inst::LINKS).wrapping_add((i64::from(li) * 16).cast_unsigned());
        s.w64(c + comp::LINKS, l);
        let mut o = 0u64;
        while o < u64::from(s.r8(sp + st::NOUT)) {
            let ol = outs(s, sp, o);
            let mut k = 0u64;
            while (k.cast_signed()) < i64::from(s.ri16(ol + 8)) {
                let (_, dst) = target(s, p, ol, k);
                if !has_inputs && s.r8(sp + st::TYPE) == T_STATIC {
                    let v = aemsi_getcomponentvalue(s, c, o.trunc::<i32>());
                    s.wi32(dst, v);
                } else {
                    if !has_inputs {
                        li = li.wrapping_add(1);
                    }
                    add_link(s, c, o, dst);
                }
                k += 1;
            }
            if has_inputs {
                li = li.wrapping_add(k.trunc::<i32>());
            }
            o += 1;
        }
        s.w8(c + comp::ORDERED, 1);
        let ni = s.r8(sp + st::NIN);
        s.w8(c + comp::NCONN, ni);
        ci += 1;
        if ci.cast_signed() >= i64::from(s.ri16(md + module::NCOMP)) {
            break;
        }
    }
}

/// Orders instance `p` of an older module by dependencies.
/// Counts the links (every output target of non-statics), allocates the order and link block, then orders the sourceless components first. Sourceless statics only copy their value into their targets. Each marks its targets' NCONN.
/// Then repeatedly orders the unordered components whose NCONN (signed byte) has reached their input count, never the destroy component, until a pass orders none.
/// The destroy pointer is the type-28 component. A warp starts with NCONN 1.
pub fn sndaemsi_reordermodule(s: &mut Snd, md: SndPtr, p: SndPtr) {
    s.wi32(p + inst::NORDER, 0);
    let n0 = s.ri16(md + module::NCOMP);
    let mut total: i32 = 0;
    if n0 > 0 {
        let mut ci = 0u64;
        loop {
            let c = s.r64(p + inst::COMPS) + ci * comp::SIZE;
            let sp = s.r64(c);
            s.w16(c + comp::NLINKS, 0);
            let w = u8::from(s.r8(sp + st::TYPE) == T_WARP);
            s.w8(c + comp::NCONN, w);
            if s.r8(sp + st::TYPE) == T_DESTROY {
                s.w64(p + inst::DESTROY, c);
            }
            if s.r8(sp + st::TYPE) != T_STATIC {
                let no = u64::from(s.r8(sp + st::NOUT));
                for o in 0..no {
                    total = total.wrapping_add(i32::from(s.ri16(outs(s, sp, o) + 8)));
                }
            }
            s.w8(c + comp::ORDERED, 0);
            ci += 1;
            if ci.cast_signed() >= i64::from(s.ri16(md + module::NCOMP)) {
                break;
            }
        }
    }
    let blk = sndmemi_allocz(s, (total << 4).wrapping_add(i32::from(n0).wrapping_mul(8)));
    s.w64(p + inst::ORDER, blk);
    let links =
        if total != 0 { blk.wrapping_add((i64::from(s.ri16(md + module::NCOMP)) * 8).cast_unsigned()) } else { 0 };
    let mut n = s.ri16(md + module::NCOMP);
    s.w64(p + inst::LINKS, links);
    let mut li: i32 = 0;
    let push = |s: &mut Snd, c: SndPtr| {
        let k = s.ri32(p + inst::NORDER);
        let a = s.r64(p + inst::ORDER).wrapping_add((i64::from(k) * 8).cast_unsigned());
        s.w64(a, c);
        s.wi32(p + inst::NORDER, k.wrapping_add(1));
    };
    if n > 0 {
        let mut ci = 0u64;
        loop {
            let c = s.r64(p + inst::COMPS) + ci * comp::SIZE;
            let sp = s.r64(c);
            if s.r8(sp + st::NIN) == 0 {
                if s.r8(sp + st::TYPE) != T_STATIC {
                    push(s, c);
                }
                let l = s.r64(p + inst::LINKS).wrapping_add((i64::from(li) * 16).cast_unsigned());
                s.w64(c + comp::LINKS, l);
                let mut o = 0u64;
                while o < u64::from(s.r8(sp + st::NOUT)) {
                    let ol = outs(s, sp, o);
                    let mut k = 0u64;
                    while (k.cast_signed()) < i64::from(s.ri16(ol + 8)) {
                        let (tc, dst) = target(s, p, ol, k);
                        let nc = s.r8(tc + comp::NCONN).wrapping_add(1);
                        s.w8(tc + comp::NCONN, nc);
                        if s.r8(sp + st::TYPE) == T_STATIC {
                            let v = aemsi_getcomponentvalue(s, c, o.trunc::<i32>());
                            let (_, dst) = target(s, p, outs(s, sp, o), k);
                            s.wi32(dst, v);
                        } else {
                            li = li.wrapping_add(1);
                            add_link(s, c, o, dst);
                        }
                        k += 1;
                    }
                    o += 1;
                }
                s.w8(c + comp::ORDERED, 1);
                n = s.ri16(md + module::NCOMP);
            }
            ci += 1;
            if ci.cast_signed() >= i64::from(n) {
                break;
            }
        }
    }
    loop {
        if n <= 0 {
            return;
        }
        let mut done = true;
        let mut ci = 0u64;
        loop {
            let c = s.r64(p + inst::COMPS) + ci * comp::SIZE;
            let sp = s.r64(c);
            let ni = i32::from(s.r8(sp + st::NIN));
            if ni != 0
                && i32::from(s.ri8(c + comp::NCONN)) >= ni
                && s.r8(c + comp::ORDERED) == 0
                && s.r8(sp + st::TYPE) != T_DESTROY
            {
                push(s, c);
                let l = s.r64(p + inst::LINKS).wrapping_add((i64::from(li) * 16).cast_unsigned());
                s.w64(c + comp::LINKS, l);
                let mut o = 0u64;
                while o < u64::from(s.r8(sp + st::NOUT)) {
                    let ol = outs(s, sp, o);
                    let mut k = 0u64;
                    while (k.cast_signed()) < i64::from(s.ri16(ol + 8)) {
                        let (tc, dst) = target(s, p, ol, k);
                        add_link(s, c, o, dst);
                        let nc = s.r8(tc + comp::NCONN).wrapping_add(1);
                        s.w8(tc + comp::NCONN, nc);
                        s.w8(c + comp::ORDERED, 1);
                        k += 1;
                    }
                    if k > 0 {
                        li = li.wrapping_add(k.trunc::<i32>());
                    }
                    o += 1;
                }
                s.w8(c + comp::ORDERED, 1);
                n = s.ri16(md + module::NCOMP);
                done = false;
            }
            ci += 1;
            if ci.cast_signed() >= i64::from(n) {
                break;
            }
        }
        if done {
            return;
        }
    }
}

// Part 2: the system API.
// Part 2: the system API. `sndaemsi_addsystem` / `sndaemsi_removesystem` (the system resource: input parameters, triggers, events, globals), the module banks (`sndaemsi_resolvemodulebank`, `sndaemsi_removemodulebank`; the module bank adder is in `saemsamb`), the events (`sndaemsi_beginevent`, `sndaemsi_endevent`, `sndaemsi_stufftrigger`, `sndaemsi_stuffparam`, `sndaemsi_setglobal`), the byte swappers and the SNDAEMS pointer table entry points ([`sndaems_addsystem`] ..).
// Memory model: the module bank and the system resource are resolved in place inside the caller's buffers. A module bank is resolved inside those bytes and the MODULEBANK keeps pointers into them, and the system resource is read in place by `sndaemsi_addsystem` (the swap guards key on its addresses). In the port those buffers are external `Mem` regions: [`sndaems_addsystem_bytes`] / [`sndaems_addmodulebank_bytes`] map the caller's bytes (`Mem::alloc_bytes`) and record the region in `Snd::aems_external`. `sndaemsi_removemodulebank` / `sndaemsi_removesystem` release the recorded region at their end. `Mem` owns these bytes, so they are dropped at the point where a caller would free its own buffer; nothing reads them after the remove. Regions mapped directly by the caller (`Mem::map_bytes`, the test harness) are not recorded and stay mapped.
// Layouts (x86_64):
// - The system resource: two u16 fields, an i32 field, i16 counts for input parameters, triggers, events and globals, and i32 offsets to the input parameters, triggers, events, and to the globals' enum list readers.
// - INPARAM: i32 min, i32 max, u16 bank id, u16 module id, i32 component id; resolved: u16 bank id (0xffff once the bank is removed), u16 module index, u16 component index.
// - TRIGGER: u16 bank id, u16 module id, i32 component id; resolved: u16 bank id, u16 module index, u16 component index.
// - EVENT: i16 number of parameters, a u16 field, the parameters' enum lists, and the trigger lists of kind 0 (begin), 1, and 2 (end). In the resource: the same i16 and u16 fields, an i32 offset of the parameter readers, and the three readers.
// - ENUMLIST: a pointer to the values, an i16 count, a u16 field; its reader in the resource: an i32 offset of the values, an i16 count, a u16 field.
// - The module bank ([`mbank`]), allocated when the module bank is added.

/// A module bank (`MODULEBANK`, 0x48 bytes).
pub mod mbank {
    pub const SIZE: u64 = 0x48;
    /// u8: the bank format version (`_SNDAEMSI_createinstance` orders with reordermodule2 from 8).
    pub const VERSION: u64 = 0x02;
    /// i32: the size of the data.
    pub const DATASIZE: u64 = 0x04;
    /// i32: number of modules; MODULE[] (40 bytes each, [`super::module`]).
    pub const NMODULES: u64 = 0x0c;
    pub const MODULES: u64 = 0x10;
    /// u16: the bank id (matched with the INPARAM / TRIGGER bank ids).
    pub const ID: u64 = 0x18;
    /// i16: number of MIDI sequence records, of stream records.
    pub const NMIDISEQ: u64 = 0x1c;
    pub const NSTREAMS: u64 = 0x1e;
    /// The data's bank table: i32 offset of the first SND bank, i32 its size,
    /// i32 offset of the second, i32 its size.
    pub const BANKINFO: u64 = 0x20;
    /// {i32 0, i32 the record's +4, char* data}[] (16 bytes each).
    pub const MIDISEQS: u64 = 0x30;
    /// A bank's record: two i32 handles from the bank-add call, a char* name, and an i32 user
    /// value.
    pub const INFO: u64 = 0x38;
    /// The stream records (12 bytes each, in the data).
    pub const STREAMS: u64 = 0x40;
}

/// No-op on this little-endian build; the body is empty.
pub fn swap_short(_m: &mut Mem, _p: SndPtr) {}

/// No-op: the body is empty.
pub fn swap_uint(_m: &mut Mem, _p: SndPtr) {}

/// Empty.
pub fn swap_int_array(_m: &mut Mem, _p: SndPtr, _n: i32) {}

/// Swaps the header fields, each through a no-op swapper.
pub fn swap_eventlayer(m: &mut Mem, p: SndPtr) {
    swap_short(m, p);
    swap_short(m, p + 2);
    swap_int(m, p + 4);
    for o in [8, 0xa, 0xc, 0xe] {
        swap_short(m, p + o);
    }
    for o in [0x10, 0x18, 0x14, 0x1c] {
        swap_int(m, p + o);
    }
}

/// Swaps the record's fields through no-op swappers.
pub fn swap_inparam(m: &mut Mem, p: SndPtr) {
    swap_int(m, p);
    swap_int(m, p + 4);
    swap_ushort(m, p + 8);
    swap_ushort(m, p + 0xa);
    swap_uint(m, p + 0xc);
    swap_ushort(m, p + 0x10);
    swap_short(m, p + 0x12);
    swap_ushort(m, p + 0x14);
    swap_ushort(m, p + 0x16);
}

/// Swaps the record's fields through no-op swappers.
pub fn swap_trigger(m: &mut Mem, p: SndPtr) {
    swap_ushort(m, p);
    swap_ushort(m, p + 2);
    swap_uint(m, p + 4);
    swap_ushort(m, p + 8);
    swap_short(m, p + 0xa);
    swap_ushort(m, p + 0xc);
    swap_ushort(m, p + 0xe);
}

/// Swaps the counts, the offset and the three enum list readers.
pub fn swap_event(m: &mut Mem, p: SndPtr) {
    swap_short(m, p);
    swap_short(m, p + 2);
    swap_int(m, p + 4);
    swap_enumlist(m, p + 8);
    swap_enumlist(m, p + 0x10);
    swap_enumlist(m, p + 0x18);
}

/// Swaps the i32 at +0 and the i16 fields at +4 and +6.
pub fn swap_enumlist(m: &mut Mem, p: SndPtr) {
    swap_int(m, p);
    swap_short(m, p + 4);
    swap_short(m, p + 6);
}

/// No-op on this little-endian build.
pub fn swap_streamrecord(m: &mut Mem, p: SndPtr) {
    swap_midiseqrecord(m, p);
}

/// Swaps the i32 fields at +0, +4 and +8.
pub fn swap_midiseqrecord(m: &mut Mem, p: SndPtr) {
    for o in [0, 4, 8] {
        swap_int(m, p + o);
    }
}

/// Swaps the module record's fields through no-op swappers.
pub fn swap_module(m: &mut Mem, p: SndPtr) {
    swap_ushort(m, p);
    for o in [2, 4, 6] {
        swap_short(m, p + o);
    }
    for o in [8, 0xc, 0x10, 0x14, 0x18] {
        swap_int(m, p + o);
    }
}

/// Swaps the u32 at +0 and the i32 at +8.
pub fn swap_aemscompstatic(m: &mut Mem, p: SndPtr) {
    swap_uint(m, p);
    swap_int(m, p + 8);
}

/// No-op.
pub fn swap_aemscompstaticstategen(m: &mut Mem, p: SndPtr) {
    swap_aemscompstaticcounter(m, p);
}
/// No-op.
pub fn swap_aemscompstaticcounter(m: &mut Mem, p: SndPtr) {
    swap_aemscompstaticsend(m, p);
}
/// No-op.
pub fn swap_aemscompstaticsend(m: &mut Mem, p: SndPtr) {
    swap_aemscompstaticplayer(m, p);
}

/// Swaps the two i32 fields.
pub fn swap_aemscompstaticplayer(m: &mut Mem, p: SndPtr) {
    swap_int(m, p + 0xc);
    swap_int(m, p + 0x10);
}

/// Swaps one i32 field and two i16 fields.
pub fn swap_aemscompstaticenvelope(m: &mut Mem, p: SndPtr) {
    swap_int(m, p + 0xc);
    swap_short(m, p + 0x10);
    swap_short(m, p + 0x12);
    swap_int(m, p + 0x14);
}

/// Swaps the i32 fields at +0 and +4.
pub fn swap_envelope(m: &mut Mem, p: SndPtr) {
    swap_int(m, p);
    swap_int(m, p + 4);
}

/// Swaps three i32 fields.
pub fn swap_aemscompstaticrandom(m: &mut Mem, p: SndPtr) {
    for o in [0xc, 0x10, 0x14] {
        swap_int(m, p + o);
    }
}

/// Swaps one i32 field and four i16 fields.
pub fn swap_aemscompstatictable(m: &mut Mem, p: SndPtr) {
    swap_int(m, p + 0xc);
    for o in [0x10, 0x12, 0x14, 0x16] {
        swap_short(m, p + o);
    }
}

/// Swaps five i32 fields.
pub fn swap_aemscompstatictable2(m: &mut Mem, p: SndPtr) {
    for o in [0xc, 0x10, 0x14, 0x18, 0x1c] {
        swap_int(m, p + o);
    }
}

/// Swaps four i32 fields.
pub fn swap_aemscompstaticrangetrig(m: &mut Mem, p: SndPtr) {
    for o in [0xc, 0x10, 0x14, 0x18] {
        swap_int(m, p + o);
    }
}

/// No-op.
pub fn swap_aemscompstaticdemux(m: &mut Mem, p: SndPtr) {
    swap_aemscompstaticsubtract(m, p);
}
/// No-op.
pub fn swap_aemscompstaticsubtract(m: &mut Mem, p: SndPtr) {
    swap_aemscompstaticmultiply(m, p);
}
/// No-op.
pub fn swap_aemscompstaticmultiply(m: &mut Mem, p: SndPtr) {
    swap_aemscompstaticdelayline(m, p);
}
/// No-op.
pub fn swap_aemscompstaticdelayline(m: &mut Mem, p: SndPtr) {
    swap_aemscompstaticmaxmin(m, p);
}
/// No-op.
pub fn swap_aemscompstaticmaxmin(m: &mut Mem, p: SndPtr) {
    swap_aemscompstaticmux(m, p);
}

/// Swaps one i32 field.
pub fn swap_aemscompstaticmux(m: &mut Mem, p: SndPtr) {
    swap_int(m, p + 0xc);
}

/// Swaps the two i16 fields.
pub fn swap_aemscompstaticoscillator(m: &mut Mem, p: SndPtr) {
    swap_short(m, p + 0xc);
    swap_short(m, p + 0xe);
}

/// No-op: the modulo, warp, ramp and merge swappers do nothing on this little-endian build.
pub fn swap_aemscompstaticmodulo(_m: &mut Mem, _p: SndPtr) {}
pub fn swap_aemscompstaticwarp(_m: &mut Mem, _p: SndPtr) {}
pub fn swap_aemscompstaticramp(_m: &mut Mem, _p: SndPtr) {}
pub fn swap_aemscompstaticmerge(_m: &mut Mem, _p: SndPtr) {}

fn inited(m: &Mem) -> bool {
    m.r8(crate::globals::SNDGS + crate::globals::sndgs::INITED) != 0
}
fn off(p: SndPtr, o: i32) -> SndPtr {
    p.wrapping_add(i64::from(o).cast_unsigned())
}

/// The first of the 16 module banks whose id field is the u16 at `id` (the search the event
/// functions use).
fn find_bank(m: &Mem, id: SndPtr) -> Option<SndPtr> {
    let banks = m.r64(SNDAEMS + ga::BANKS);
    (0..16u64).map(|i| m.r64(banks + 8 * i)).find(|&b| b != 0 && m.r16(b + mbank::ID) == m.r16(id))
}

/// The value stores of the event functions: for every instance of module `md` (with id `id`
/// when given), component (u16 at `ci`) has its value set to `v` and the instance made active.
/// True when one was set (the callers' result becomes 0).
fn set_instances(m: &mut Mem, md: SndPtr, id: Option<i32>, ci: SndPtr, v: i32) -> bool {
    let mut n = i64::from(m.ri16(md + module::MAXINST));
    if n <= 0 {
        return false;
    }
    let mut any = false;
    let mut j = 0i64;
    loop {
        let p = m.r64(m.r64(m.r64(md + module::INSTTAB)) + 8 * j.cast_unsigned());
        if p != 0 && id.is_none_or(|id| m.ri32(p + inst::ID) == id) {
            let c = m.r64(p + inst::COMPS) + comp::SIZE * u64::from(m.r16(ci));
            m.wi32(c + comp::OUT, v);
            m.w8(p + inst::ACTIVE, 1);
            n = i64::from(m.ri16(md + module::MAXINST));
            any = true;
        }
        j += 1;
        if j >= n {
            break;
        }
    }
    any
}

/// The clamp of the parameter / global stores (to the INPARAM's [min, max]; the clamped value is
/// kept for the next parameters of the list, as in the binary).
fn clamp(m: &Mem, ip: SndPtr, v: i32) -> i32 {
    let hi = m.ri32(ip + 4);
    if v > hi {
        return hi;
    }
    let lo = m.ri32(ip);
    if v < lo { lo } else { v }
}

/// Library restore hook: forwards to `sndaems_removesystem` through the pointer table.
pub fn sndaemsi_restore(s: &mut Snd) {
    let f = s.r64(SNDAEMS_REMOVESYSTEM);
    AEMS_VOID.get(f)(s);
}
pub const ADDR_RESTORE: u64 = IMAGE_BASE + 0x8e_8c0c;

/// Loads an ENUMLIST from reader `src`: its values sit at `base` plus the reader's offset and are
/// byte-swapped when `swap` is set. The count and the next field are copied, and the values go
/// into a new heap block (none when count <= 0).
pub fn load_enum_list(s: &mut Snd, dst: SndPtr, src: SndPtr, base: SndPtr, swap: u8) {
    let vals = off(base, s.ri32(src));
    if swap != 0 {
        let n = i32::from(s.ri16(src + 4));
        swap_int_array(s, vals, n);
    }
    let n = i32::from(s.ri16(src + 4));
    s.wi16(dst + 8, n.trunc::<i16>());
    let x = s.r16(src + 6);
    s.w16(dst + 0xa, x);
    s.w64(dst, 0);
    if n > 0 {
        let p = sndmemi_allocz(s, n << 2);
        s.w64(dst, p);
        let len = (i64::from(s.ri16(src + 4)) * 4).wrap::<usize>();
        s.memcpy(p, vals, len);
    }
}

/// Returns -10 before init. Otherwise links the bank player and, under the critical section, loads the EVENTLAYER resource `sys`: header counts go into the system state, the restore hook is set to `sndaemsi_restore`, next id is 0 and period 10 ms, the 100 Hz client `sndaemsi_timerupdate` is registered, and no sends are created. It copies the input parameters and triggers, the events (parameter and trigger enum lists loaded through `load_enum_list`, readers swapped once), the globals' enum lists, zeroed global values, and an empty 16-slot bank table. Returns 0.
pub fn sndaemsi_addsystem(s: &mut Snd, sys: SndPtr) -> i32 {
    if !inited(s) {
        return -10;
    }
    snd_aems_linkbank(s);
    sndsys_entercritical(s);
    swap_eventlayer(s, sys);
    for (d, o) in [(ga::F8, 0u64), (ga::FA, 2)] {
        let v = s.r16(sys + o);
        s.w16(SNDAEMS + d, v);
    }
    let v = s.r32(sys + 4);
    s.w32(SNDAEMS + ga::FC, v);
    for (d, o) in [(ga::NINPARAMS, 8u64), (ga::NTRIGGERS, 0xa), (ga::NEVENTS, 0xc), (ga::NGLOBALS, 0xe)] {
        let v = s.r16(sys + o);
        s.w16(SNDAEMS + d, v);
    }
    s.w64(SNDGS + sndgs::RESTOREHOOKS[0], ADDR_RESTORE);
    s.w64(SNDAEMS + ga::NEXTID, 0xa_0000_0000);
    sndsys_add100hzclient(s, ADDR_TIMERUPDATE);
    s.w8(SNDAEMS + ga::NSENDS, 0);
    let ips = off(sys, s.ri32(sys + 0x10));
    let tro = s.ri32(sys + 0x14);
    if s.ri16(sys + 8) > 0 {
        let mut k = 0i64;
        loop {
            swap_inparam(s, ips + 24 * k.cast_unsigned());
            k += 1;
            if k >= i64::from(s.ri16(sys + 8)) {
                break;
            }
        }
    }
    let trs = off(sys, tro);
    if s.ri16(sys + 0xa) > 0 {
        let mut k = 0i64;
        loop {
            swap_trigger(s, trs + 16 * k.cast_unsigned());
            k += 1;
            if k >= i64::from(s.ri16(sys + 0xa)) {
                break;
            }
        }
    }
    s.w64(SNDAEMS + ga::INPARAMS, 0);
    let n = i32::from(s.ri16(sys + 8));
    if n > 0 {
        let sz = (n << 3).wrapping_mul(3);
        let p = sndmemi_allocz(s, sz);
        s.w64(SNDAEMS + ga::INPARAMS, p);
        s.memcpy(p, ips, i64::from(sz).wrap::<usize>());
    }
    s.w64(SNDAEMS + ga::TRIGGERS, 0);
    let n = i32::from(s.ri16(sys + 0xa));
    if n > 0 {
        let sz = n << 4;
        let p = sndmemi_allocz(s, sz);
        s.w64(SNDAEMS + ga::TRIGGERS, p);
        s.memcpy(p, trs, i64::from(sz).wrap::<usize>());
    }
    let evo = s.ri32(sys + 0x18);
    s.w64(SNDAEMS + ga::EVENTS, 0);
    let n = i32::from(s.ri16(sys + 0xc));
    if n > 0 {
        let t = sndmemi_allocz(s, n << 6);
        s.w64(SNDAEMS + ga::EVENTS, t);
        if s.ri16(sys + 0xc) > 0 {
            let evs = off(sys, evo);
            let mut k = 0u64;
            loop {
                let ep = evs + 32 * k;
                swap_event(s, ep);
                let np = i32::from(s.ri16(ep));
                let d = s.r64(SNDAEMS + ga::EVENTS) + 64 * k;
                s.wi16(d, np.trunc::<i16>());
                let x = s.r16(ep + 2);
                s.w16(d + 2, x);
                let lo = s.ri32(ep + 4);
                s.w64(d + 8, 0);
                if np > 0 {
                    let pl = sndmemi_allocz(s, np << 4);
                    let d = s.r64(SNDAEMS + ga::EVENTS) + 64 * k;
                    s.w64(d + 8, pl);
                    if s.ri16(ep) > 0 {
                        let mut rd = off(sys, lo);
                        let mut j = 0u64;
                        loop {
                            let f = safe_swap_enumlists(s, rd);
                            let dst = s.r64(s.r64(SNDAEMS + ga::EVENTS) + 64 * k + 8) + 16 * j;
                            load_enum_list(s, dst, rd, sys, f);
                            j += 1;
                            rd += 8;
                            if j.cast_signed() >= i64::from(s.ri16(ep)) {
                                break;
                            }
                        }
                    }
                }
                for o in [0x10u64, 0x20, 0x30] {
                    let dst = s.r64(SNDAEMS + ga::EVENTS) + 64 * k + o;
                    load_enum_list(s, dst, ep + 8 + (o - 0x10) / 2, sys, 1);
                }
                k += 1;
                if k.cast_signed() >= i64::from(s.ri16(sys + 0xc)) {
                    break;
                }
            }
        }
    }
    let go = s.ri32(sys + 0x1c);
    s.w64(SNDAEMS + ga::GLOBALLISTS, 0);
    let n = i32::from(s.ri16(sys + 0xe));
    if n > 0 {
        let t = sndmemi_allocz(s, n << 4);
        s.w64(SNDAEMS + ga::GLOBALLISTS, t);
        if s.ri16(sys + 0xe) > 0 {
            let mut rd = off(sys, go);
            let mut j = 0u64;
            loop {
                let f = safe_swap_enumlists(s, rd);
                let dst = s.r64(SNDAEMS + ga::GLOBALLISTS) + 16 * j;
                load_enum_list(s, dst, rd, sys, f);
                j += 1;
                rd += 8;
                if j.cast_signed() >= i64::from(s.ri16(sys + 0xe)) {
                    break;
                }
            }
        }
    }
    let n = i32::from(s.ri16(SNDAEMS + ga::NGLOBALS));
    if n > 0 {
        let p = sndmemi_allocz(s, n << 2);
        s.w64(SNDAEMS + ga::GLOBALS, p);
        let len = (i64::from(s.ri16(SNDAEMS + ga::NGLOBALS)) * 4).wrap::<usize>();
        s.memset(p, 0, len);
    }
    let b = sndmemi_allocz(s, 0x80);
    s.w64(SNDAEMS + ga::BANKS, b);
    s.memset(b, 0, 0x80);
    sndsys_leavecritical(s);
    0
}

/// Returns -10 before init. Otherwise, under the critical section, clears the sends and, when a system is loaded (bank table set), removes the 100 Hz client and every module bank (via `sndaems_removemodulebank`), then frees the bank table, the global values, the globals' enum lists, each event's lists and the event, trigger and input parameter tables. Returns 0. The system's external region is then released (see the memory model above).
pub fn sndaemsi_removesystem(s: &mut Snd) -> i32 {
    if !inited(s) {
        return -10;
    }
    sndsys_entercritical(s);
    s.w8(SNDAEMS + ga::NSENDS, 0);
    if s.r64(SNDAEMS + ga::BANKS) != 0 {
        sndsys_remove100hzclient(s, ADDR_TIMERUPDATE);
        let mut t = s.r64(SNDAEMS + ga::BANKS);
        for i in 0..16u64 {
            if s.r64(t + 8 * i) != 0 {
                let f = s.r64(SNDAEMS_REMOVEMODULEBANK);
                AEMS_INT.get(f)(s, i.trunc::<i32>());
                t = s.r64(SNDAEMS + ga::BANKS);
            }
        }
        sndmemi_free(s, t);
        s.w64(SNDAEMS + ga::BANKS, 0);
        let mut gl;
        if s.ri16(SNDAEMS + ga::NGLOBALS) > 0 {
            let g = s.r64(SNDAEMS + ga::GLOBALS);
            sndmemi_free(s, g);
            let mut cx = s.ri16(SNDAEMS + ga::NGLOBALS);
            s.w64(SNDAEMS + ga::GLOBALS, 0);
            gl = s.r64(SNDAEMS + ga::GLOBALLISTS);
            if cx > 0 {
                let mut bx: i16 = 0;
                loop {
                    let a = gl.wrapping_add((i64::from(bx) * 16).cast_unsigned());
                    let v = s.r64(a);
                    if v != 0 {
                        sndmemi_free(s, v);
                        gl = s.r64(SNDAEMS + ga::GLOBALLISTS);
                        s.w64(gl.wrapping_add((i64::from(bx) * 16).cast_unsigned()), 0);
                        cx = s.ri16(SNDAEMS + ga::NGLOBALS);
                    }
                    bx = bx.wrapping_add(1);
                    if bx >= cx {
                        break;
                    }
                }
            }
        } else {
            s.w64(SNDAEMS + ga::GLOBALS, 0);
            gl = s.r64(SNDAEMS + ga::GLOBALLISTS);
        }
        if gl != 0 {
            sndmemi_free(s, gl);
            s.w64(SNDAEMS + ga::GLOBALLISTS, 0);
        }
        let mut ev = s.r64(SNDAEMS + ga::EVENTS);
        if s.ri16(SNDAEMS + ga::NEVENTS) > 0 {
            let mut k: i16 = 0;
            loop {
                let e = |ev: SndPtr| ev.wrapping_add((i64::from(k) * 64).cast_unsigned());
                for o in [0x30u64, 0x20, 0x10] {
                    let v = s.r64(e(ev) + o);
                    if v != 0 {
                        sndmemi_free(s, v);
                        ev = s.r64(SNDAEMS + ga::EVENTS);
                        s.w64(e(ev) + o, 0);
                    }
                }
                let mut pl = s.r64(e(ev) + 8);
                if s.ri16(e(ev)) > 0 {
                    let mut j: i16 = 0;
                    loop {
                        let a = pl.wrapping_add((i64::from(j) * 16).cast_unsigned());
                        let v = s.r64(a);
                        if v != 0 {
                            sndmemi_free(s, v);
                            ev = s.r64(SNDAEMS + ga::EVENTS);
                            pl = s.r64(e(ev) + 8);
                            s.w64(pl.wrapping_add((i64::from(j) * 16).cast_unsigned()), 0);
                        }
                        j = j.wrapping_add(1);
                        if j >= s.ri16(e(ev)) {
                            break;
                        }
                    }
                }
                if pl != 0 {
                    sndmemi_free(s, pl);
                    ev = s.r64(SNDAEMS + ga::EVENTS);
                    s.w64(e(ev) + 8, 0);
                }
                k = k.wrapping_add(1);
                if k >= s.ri16(SNDAEMS + ga::NEVENTS) {
                    break;
                }
            }
        }
        if ev != 0 {
            sndmemi_free(s, ev);
            s.w64(SNDAEMS + ga::EVENTS, 0);
        }
        for t in [ga::TRIGGERS, ga::INPARAMS] {
            let v = s.r64(SNDAEMS + t);
            if v != 0 {
                sndmemi_free(s, v);
                s.w64(SNDAEMS + t, 0);
            }
        }
    }
    sndsys_leavecritical(s);
    // Port: release the system resource's external region (memory model, top of part 2).
    if let Some(r) = s.aems_external.remove(&None) {
        s.free(r);
    }
    0
}

/// Builds MODULEBANK `mb` over the bank data `a2`, resolving in place so the structures keep pointers into it,
/// under the critical section: the info block; the MIDI sequence records (every record takes the first record's
/// value for that field, a deliberate quirk kept); the stream records (version 5 or later; only swapped);
/// the modules (records from version 8 on, else the older layout; each with its instance table {slots, count,
/// component data offsets}) and their static components (output connection lists and links swapped once through
/// the enum list swapper, the per-type parameters copied by type dispatch over 4..32, record sizes and data offsets
/// from the component info). It then resolves the system's input parameters and triggers that name this bank
/// (bank id, module index, component index). The name (`a3`, copied when non-empty) and `a4` go into the info block.
pub fn sndaemsi_resolvemodulebank(s: &mut Snd, mb: SndPtr, bank_data: SndPtr, name: SndPtr, bank_flags: i32) {
    sndsys_entercritical(s);
    let info = sndmemi_allocz(s, 0x18);
    s.w64(mb + mbank::INFO, info);
    s.memset(info, 0, 0x18);
    let o = s.ri32(bank_data + 0x2c);
    if o != 0 {
        let n = i32::from(s.ri16(mb + mbank::NMIDISEQ));
        let t = if n > 0 { sndmemi_allocz(s, n << 4) } else { 0 };
        s.w64(mb + mbank::MIDISEQS, t);
        if n > 0 && s.ri16(mb + mbank::NMIDISEQ) > 0 {
            let first = off(bank_data, s.ri32(bank_data + 0x2c));
            let mut k = 0u64;
            loop {
                let rec = first + 12 * k;
                swap_midiseqrecord(s, rec);
                let p = off(bank_data, s.ri32(rec + 8));
                let t = s.r64(mb + mbank::MIDISEQS) + 16 * k;
                s.w64(t + 8, p);
                s.wi32(t, 0);
                let v = s.ri32(first + 4);
                s.wi32(t + 4, v);
                k += 1;
                if k.cast_signed() >= i64::from(s.ri16(mb + mbank::NMIDISEQ)) {
                    break;
                }
            }
        }
    }
    if s.ri8(bank_data + 2) >= 5 {
        let o = s.ri32(bank_data + 0x34);
        if o != 0 {
            let p = off(bank_data, o);
            s.w64(mb + mbank::STREAMS, p);
            if s.ri16(mb + mbank::NSTREAMS) > 0 {
                swap_streamrecord(s, p);
                if i32::from(s.ri16(mb + mbank::NSTREAMS)) >= 2 {
                    let mut k = 1u64;
                    loop {
                        let r = s.r64(mb + mbank::STREAMS) + 12 * k;
                        swap_streamrecord(s, r);
                        k += 1;
                        if k.cast_signed() >= i64::from(s.ri16(mb + mbank::NSTREAMS)) {
                            break;
                        }
                    }
                }
            }
        }
    }
    let n = s.ri32(mb + mbank::NMODULES);
    let mods = if n > 0 { sndmemi_allocz(s, (n << 3).wrapping_mul(5)) } else { 0 };
    s.w64(mb + mbank::MODULES, mods);
    if s.ri32(mb + mbank::NMODULES) > 0 {
        let base = off(bank_data, s.ri32(bank_data + 0x10));
        let mut m = 0u64;
        loop {
            let rec = if s.ri8(bank_data + 2) > 7 { base + 28 * m } else { base + 20 * m };
            swap_module(s, rec);
            let md = |s: &Snd| s.r64(mb + mbank::MODULES) + module::SIZE * m;
            let d = md(s);
            for o in [0u64, 2, 4, 6] {
                let v = s.r16(rec + o);
                s.w16(d + o, v);
            }
            let v = s.r32(rec + 8);
            s.w32(d + 8, v);
            let v = s.r32(rec + 0x14);
            s.w32(d + module::NLINKS, v);
            let v = s.r32(rec + 0x18);
            s.w32(d + module::NORDER, v);
            let it = sndmemi_allocz(s, 0x18);
            let d = md(s);
            s.w64(d + module::INSTTAB, it);
            s.w16(it + 8, 0);
            let ni = i32::from(s.ri16(d + module::MAXINST));
            if ni > 0 {
                let sl = sndmemi_allocz(s, ni << 3);
                let d = md(s);
                let it = s.r64(d + module::INSTTAB);
                s.w64(it, sl);
                if s.ri16(d + module::MAXINST) > 0 {
                    let sl0 = s.r64(it);
                    s.w64(sl0, 0);
                    if i32::from(s.ri16(md(s) + module::MAXINST)) >= 2 {
                        let mut k = 1u64;
                        loop {
                            let sl = s.r64(s.r64(md(s) + module::INSTTAB));
                            s.w64(sl + 8 * k, 0);
                            k += 1;
                            if k.cast_signed() >= i64::from(s.ri16(md(s) + module::MAXINST)) {
                                break;
                            }
                        }
                    }
                }
            } else {
                s.w64(it, 0);
            }
            let d = md(s);
            let nc = i32::from(s.ri16(d + module::NCOMP));
            let (statics, dx) = if nc != 0 {
                let offs = sndmemi_allocz(s, nc << 2);
                let it = s.r64(md(s) + module::INSTTAB);
                s.w64(it + 0x10, offs);
                let nc = i32::from(s.ri16(md(s) + module::NCOMP));
                let st = sndmemi_allocz(s, (nc << 3).wrapping_mul(5));
                (st, s.ri16(md(s) + module::NCOMP))
            } else {
                let it = s.r64(d + module::INSTTAB);
                s.w64(it + 0x10, 0);
                (0, 0)
            };
            let d = md(s);
            s.w64(d + module::STATICS, statics);
            if dx > 0 {
                let mut src = off(bank_data, s.ri32(rec + 0xc));
                let mut acc: i32 = 0;
                let mut k = 0u64;
                loop {
                    swap_aemscompstatic(s, src);
                    let sp = s.r64(md(s) + module::STATICS) + st::SIZE * k;
                    let v = s.r32(src);
                    s.w32(sp, v);
                    for o in [4u64, 5] {
                        let v = s.r8(src + o);
                        s.w8(sp + o, v);
                    }
                    let nout = s.r8(src + 6);
                    s.w8(sp + 6, nout);
                    let v = s.r8(src + 7);
                    s.w8(sp + 7, v);
                    if nout != 0 {
                        let ol = sndmemi_allocz(s, i32::from(nout) << 4);
                        s.w64(sp + st::OUTS, ol);
                        if s.r8(sp + st::NOUT) != 0 {
                            let cl = off(bank_data, s.ri32(src + 8));
                            let mut j = 0u64;
                            loop {
                                let c = cl + 8 * j;
                                safe_swap_connectionlists(s, c);
                                let p = off(bank_data, s.ri32(c));
                                let o = s.r64(sp + st::OUTS) + 16 * j;
                                s.w64(o, p);
                                let v = s.r16(c + 4);
                                s.w16(o + 8, v);
                                let v = s.r16(c + 6);
                                s.w16(o + 0xa, v);
                                if s.ri16(o + 8) > 0 {
                                    let mut q = 0u64;
                                    loop {
                                        let o = s.r64(sp + st::OUTS) + 16 * j;
                                        let l = s.r64(o) + 4 * q;
                                        safe_swap_complinks(s, l);
                                        q += 1;
                                        if q.cast_signed() >= i64::from(s.ri16(s.r64(sp + st::OUTS) + 16 * j + 8)) {
                                            break;
                                        }
                                    }
                                }
                                j += 1;
                                if j >= u64::from(s.r8(sp + st::NOUT)) {
                                    break;
                                }
                            }
                        }
                    }
                    resolve_static(s, sp, src, bank_data, mb);
                    let offs = s.r64(s.r64(md(s) + module::INSTTAB) + 0x10);
                    s.wi32(offs + 4 * k, acc);
                    let ty = u64::from(s.r8(sp + st::TYPE));
                    acc = acc.wrapping_add(i32::from(s.r8(AEMSCOMPINFO + 16 * ty + 0xa)));
                    src = src.wrapping_add(u64::from(s.r8(AEMSCOMPINFO + 16 * ty + 9)));
                    k += 1;
                    if k.cast_signed() >= i64::from(s.ri16(md(s) + module::NCOMP)) {
                        break;
                    }
                }
            }
            m += 1;
            if m.cast_signed() >= i64::from(s.ri32(mb + mbank::NMODULES)) {
                break;
            }
        }
    }
    let nm = i64::from(s.ri32(mb + mbank::NMODULES));
    let mods = s.r64(mb + mbank::MODULES);
    let id = s.r16(mb + mbank::ID);
    // The system's input parameters, then its triggers, that name this bank: (records, stride,
    // count, bank id, module id, component id, resolved bank, module index, component index).
    let lists = [
        (ga::INPARAMS, 24u64, ga::NINPARAMS, 8u64, 0xau64, 0xcu64, 0x10u64, 0x14u64, 0x16u64),
        (ga::TRIGGERS, 16, ga::NTRIGGERS, 0, 2, 4, 8, 0xc, 0xe),
    ];
    for (tab, stride, cnt, fb, fm, fc, rb, rm, rc) in lists {
        let n = i64::from(s.ri16(SNDAEMS + cnt));
        if n <= 0 {
            continue;
        }
        let recs = s.r64(SNDAEMS + tab);
        for i in 0..n.cast_unsigned() {
            let r = recs + stride * i;
            if s.r16(r + fb) != id || nm <= 0 {
                continue;
            }
            let modid = s.r16(r + fm);
            let mut e: i64 = 0;
            loop {
                let md = mods.wrapping_add((e * 40).cast_unsigned());
                if s.r16(md) == modid {
                    let nc = i64::from(s.ri16(md + module::NCOMP));
                    if nc > 0 {
                        let sts = s.r64(md + module::STATICS);
                        let cid = s.ri32(r + fc);
                        if let Some(d) = (0..nc.cast_unsigned()).find(|&d| s.ri32(sts + st::SIZE * d) == cid) {
                            s.w16(r + rb, id);
                            s.w16(r + rm, e.trunc::<u16>());
                            s.w16(r + rc, d.trunc::<u16>());
                            e = nm;
                        }
                    }
                }
                e += 1;
                if e >= nm {
                    break;
                }
            }
        }
    }
    if name != 0 && s.r8(name) != 0 {
        let mut len = 0u64;
        while s.r8(name + len) != 0 {
            len += 1;
        }
        let p = sndmemi_allocz(s, (len.trunc::<i32>()).wrapping_add(1));
        let info = s.r64(mb + mbank::INFO);
        s.w64(info + 8, p);
        s.memcpy(p, name, len.wrap::<usize>() + 1);
    } else {
        let info = s.r64(mb + mbank::INFO);
        s.w64(info + 8, 0);
    }
    let info = s.r64(mb + mbank::INFO);
    s.wi32(info + 0x10, bank_flags);
    sndsys_leavecritical(s);
}

/// Dispatches on component type (4..32, via a 29-entry table). Each type's swapper runs, and its parameters are copied from the component record `src` into the static `sp`, with pointer parameters relocated to the bank data `a2`.
// Arms stay separate: one per component type, in table order.
#[allow(clippy::match_same_arms)]
fn resolve_static(s: &mut Snd, sp: SndPtr, src: SndPtr, bank_data: SndPtr, mb: SndPtr) {
    let cp32 = |s: &mut Snd, d: u64, o: u64| {
        let v = s.r32(src + o);
        s.w32(sp + d, v);
    };
    let cp16 = |s: &mut Snd, d: u64, o: u64| {
        let v = s.r16(src + o);
        s.w16(sp + d, v);
    };
    match s.r8(sp + st::TYPE) {
        4 => {
            swap_aemscompstaticplayer(s, src);
            let b = sndmemi_allocz(s, 16);
            s.w64(sp + 0x10, b);
            let q = off(bank_data, s.ri32(src + 0xc));
            let v = s.r16(q + 4);
            s.w16(b + 8, v);
            let v = s.r16(q + 6);
            let b = s.r64(sp + 0x10);
            s.w16(b + 0xa, v);
            // `cmpq %rsi, %rax; jae`: the sign-extended offset compared, unsigned, with the data
            // address (true for any non-negative offset).
            let v = i64::from(s.ri32(q)).cast_unsigned();
            if v < bank_data {
                let b = s.r64(sp + 0x10);
                s.w64(b, v.wrapping_add(bank_data));
                let (p, n) = (s.r64(b), i32::from(s.ri16(b + 8)));
                swap_int_array(s, p, n);
            }
            s.w64(sp + 0x18, mb);
        }
        5 => {
            swap_aemscompstaticrangetrig(s, src);
            for (d, o) in [(0x10, 0xc), (0x14, 0x10), (0x18, 0x14), (0x1c, 0x18)] {
                cp32(s, d, o);
            }
        }
        6 => {
            swap_aemscompstaticenvelope(s, src);
            let p = off(bank_data, s.ri32(src + 0xc));
            s.w64(sp + 0x10, p);
            cp16(s, 0x18, 0x10);
            cp16(s, 0x1a, 0x12);
            cp32(s, 0x1c, 0x14);
            if s.ri16(sp + 0x18) > 0 {
                swap_envelope(s, p);
                if i32::from(s.ri16(sp + 0x18)) >= 2 {
                    let mut k = 1u64;
                    loop {
                        let e = s.r64(sp + 0x10) + 8 * k;
                        swap_envelope(s, e);
                        k += 1;
                        if k.cast_signed() >= i64::from(s.ri16(sp + 0x18)) {
                            break;
                        }
                    }
                }
            }
        }
        7 => {
            swap_aemscompstaticcounter(s, src);
            cp32(s, 0x10, 0xc);
            cp32(s, 0x14, 0x10);
            let v = s.r8(src + 0x14);
            s.w8(sp + 0x18, v);
        }
        8 => {
            swap_aemscompstaticrandom(s, src);
            cp32(s, 0x10, 0xc);
            cp32(s, 0x14, 0x10);
            let v = s.r8(src + 0x18);
            s.w8(sp + 0x20, v);
            s.w64(sp + 0x18, 0);
            let o = s.ri32(src + 0x14);
            if o != 0 {
                s.w64(sp + 0x18, off(bank_data, o));
            }
        }
        9 => {
            swap_aemscompstaticmux(s, src);
            cp32(s, 0x10, 0xc);
        }
        10 => {
            swap_aemscompstaticdemux(s, src);
            cp32(s, 0x10, 0xc);
        }
        11 => {
            swap_aemscompstaticcounter(s, src);
            cp32(s, 0x10, 0xc);
            cp32(s, 0x14, 0x10);
        }
        12 => {
            swap_aemscompstaticsubtract(s, src);
            cp32(s, 0x10, 0xc);
        }
        13 => {
            swap_aemscompstaticsend(s, src);
            cp32(s, 0x10, 0xc);
            cp32(s, 0x14, 0x10);
        }
        14 => {
            swap_aemscompstaticmultiply(s, src);
            cp32(s, 0x10, 0xc);
        }
        // `callq SwapShort` on the record: nothing copied.
        15 => swap_short(s, src),
        16 => swap_aemscompstaticmodulo(s, src),
        17 => {
            swap_aemscompstatictable(s, src);
            for (d, o) in [(0x18, 0x10), (0x1a, 0x12), (0x1c, 0x14), (0x1e, 0x16)] {
                cp16(s, d, o);
            }
            let p = off(bank_data, s.ri32(src + 0xc));
            s.w64(sp + 0x10, p);
        }
        18 | 23 | 24 => {
            swap_aemscompstaticmaxmin(s, src);
            cp32(s, 0x10, 0xc);
        }
        19 => {
            swap_aemscompstaticdelayline(s, src);
            cp32(s, 0x10, 0xc);
        }
        20 => cp32(s, 0x10, 0xc),
        21 => {
            swap_aemscompstaticoscillator(s, src);
            cp16(s, 0x10, 0xc);
            cp16(s, 0x12, 0xe);
        }
        22 | 28 => swap_aemscompstaticwarp(s, src),
        25 => {
            swap_aemscompstaticstategen(s, src);
            let n = s.ri32(src + 0xc);
            s.wi32(sp + 0x10, n);
            let p = off(bank_data, s.ri32(src + 0x10));
            s.w64(sp + 0x18, p);
            if n > 0 {
                swap_short(s, p);
                if s.ri32(sp + 0x10) >= 2 {
                    let mut k = 1u64;
                    loop {
                        let e = s.r64(sp + 0x18) + 2 * k;
                        swap_short(s, e);
                        k += 1;
                        if k.cast_signed() >= i64::from(s.ri32(sp + 0x10)) {
                            break;
                        }
                    }
                }
            }
        }
        29 => {
            swap_aemscompstaticsend(s, src);
            cp32(s, 0x10, 0xc);
            cp32(s, 0x14, 0x10);
        }
        30 => {
            swap_aemscompstatictable2(s, src);
            let n = s.ri32(src + 0x10);
            s.wi32(sp + 0x18, n);
            for (d, o) in [(0x1c, 0x14), (0x20, 0x18), (0x24, 0x1c)] {
                cp32(s, d, o);
            }
            let p = off(bank_data, s.ri32(src + 0xc));
            s.w64(sp + 0x10, p);
            if n > 0 {
                let (mut p4, mut p2, mut k) = (p, p, 1i64);
                loop {
                    if s.ri32(sp + 0x24) == 4 {
                        swap_int(s, p4);
                    }
                    if s.ri32(sp + 0x24) == 2 {
                        swap_short(s, p2);
                    }
                    if k >= i64::from(s.ri32(sp + 0x18)) {
                        break;
                    }
                    p4 += 4;
                    p2 += 2;
                    k += 1;
                }
            }
        }
        31 => swap_aemscompstaticramp(s, src),
        32 => swap_aemscompstaticmerge(s, src),
        // 26, 27 and the types outside 4..32: nothing.
        _ => {}
    }
}

/// Returns -10 before init. Otherwise, under the critical section, for module bank `b` (the slot is not checked for use): frees its name, unresolves the input parameters and triggers that name it (resolved bank id 0xffff), and per module frees each static's player block (type 4) and output lists, the statics, destroys every instance (`sndaemsi_destroyinstance`) and frees the instance table. It removes the bank's SND banks for handles >= 0, frees the module, MIDI sequence and info tables and the bank, and clears the slot. Returns 0. The bank's external region is then released.
pub fn sndaemsi_removemodulebank(s: &mut Snd, b: i32) -> i32 {
    if !inited(s) {
        return -10;
    }
    sndsys_entercritical(s);
    let slot = s.r64(SNDAEMS + ga::BANKS).wrapping_add((i64::from(b) * 8).cast_unsigned());
    let mb = s.r64(slot);
    let name = s.r64(s.r64(mb + mbank::INFO) + 8);
    if name != 0 {
        sndmemi_free(s, name);
    }
    let id = s.r16(mb + mbank::ID);
    for (tab, stride, cnt, fb, rb) in
        [(ga::INPARAMS, 24u64, ga::NINPARAMS, 8u64, 0x10u64), (ga::TRIGGERS, 16, ga::NTRIGGERS, 0, 8)]
    {
        let n = i64::from(s.ri16(SNDAEMS + cnt));
        if n <= 0 {
            continue;
        }
        let recs = s.r64(SNDAEMS + tab);
        for i in 0..n.cast_unsigned() {
            if s.r16(recs + stride * i + fb) == id {
                s.w16(recs + stride * i + rb, 0xffff);
            }
        }
    }
    if s.ri32(mb + mbank::NMODULES) > 0 {
        let mut m = 0u64;
        loop {
            let md = s.r64(mb + mbank::MODULES) + module::SIZE * m;
            let mut sts = s.r64(md + module::STATICS);
            if s.ri16(md + module::NCOMP) > 0 {
                let mut k = 0u64;
                loop {
                    let sp = sts + st::SIZE * k;
                    if s.r8(sp + st::TYPE) == T_PLAYER {
                        let p = s.r64(sp + 0x10);
                        sndmemi_free(s, p);
                        sts = s.r64(md + module::STATICS);
                    }
                    let o = s.r64(sts + st::SIZE * k + st::OUTS);
                    sndmemi_free(s, o);
                    k += 1;
                    sts = s.r64(md + module::STATICS);
                    if k.cast_signed() >= i64::from(s.ri16(md + module::NCOMP)) {
                        break;
                    }
                }
            }
            sndmemi_free(s, sts);
            let mut cx = s.ri16(md + module::MAXINST);
            let mut it = s.r64(md + module::INSTTAB);
            if cx > 0 {
                let mut j = 0u64;
                loop {
                    let p = s.r64(s.r64(it) + 8 * j);
                    if p != 0 {
                        let iid = s.ri32(p + inst::ID);
                        sndaemsi_destroyinstance(s, md, iid);
                        cx = s.ri16(md + module::MAXINST);
                        it = s.r64(md + module::INSTTAB);
                    }
                    j += 1;
                    if j.cast_signed() >= i64::from(cx) {
                        break;
                    }
                }
            }
            let o = s.r64(it + 0x10);
            sndmemi_free(s, o);
            let it = s.r64(md + module::INSTTAB);
            let sl = s.r64(it);
            sndmemi_free(s, sl);
            let it = s.r64(md + module::INSTTAB);
            sndmemi_free(s, it);
            m += 1;
            if m.cast_signed() >= i64::from(s.ri32(mb + mbank::NMODULES)) {
                break;
            }
        }
    }
    let h = s.ri32(s.r64(mb + mbank::INFO));
    if h >= 0 {
        snd_bankremove(s, h);
    }
    let h = s.ri32(s.r64(mb + mbank::INFO) + 4);
    if h >= 0 {
        snd_bankremove(s, h);
    }
    for o in [mbank::MODULES, mbank::MIDISEQS, mbank::INFO] {
        let p = s.r64(mb + o);
        sndmemi_free(s, p);
    }
    sndmemi_free(s, mb);
    let slot = s.r64(SNDAEMS + ga::BANKS).wrapping_add((i64::from(b) * 8).cast_unsigned());
    s.w64(slot, 0);
    sndsys_leavecritical(s);
    // Port: release the bank's external region (memory model, top of part 2).
    if let Some(r) = s.aems_external.remove(&Some(b)) {
        s.free(r);
    }
    0
}

/// Returns -10 before init. Otherwise takes the next instance id (wrapping to 0 below -1), fires the event's begin triggers (`sndaemsi_stufftrigger` with kind 0, which creates the instances), stuffs its parameters from `e+4..`, and when the triggers succeeded restores every global into the new instances. Then runs the event modules (`sndaemsi_updatemodules(1)`). Returns the id, or the trigger error when no parameter was stored either.
pub fn sndaemsi_beginevent(s: &mut Snd, e: SndPtr) -> i32 {
    if !inited(s) {
        return -10;
    }
    let ev = s.ri32(e);
    let id = s.ri32(SNDAEMS + ga::NEXTID);
    s.wi32(SNDAEMS + ga::NEXTID, if id < -1 { 0 } else { id.wrapping_add(1) });
    let r = sndaemsi_stufftrigger(s, ev, 0, id);
    let evt = |s: &Snd| s.r64(SNDAEMS + ga::EVENTS).wrapping_add((i64::from(ev) * 64).cast_unsigned());
    let mut r12 = -8;
    if s.ri16(evt(s)) > 0 {
        let mut k = 0u64;
        loop {
            let v = s.ri32(e + 4 + 4 * k);
            if sndaemsi_stuffparam(s, v, ev, k.trunc::<i32>(), id) == 0 {
                r12 = 0;
            }
            k += 1;
            if k.cast_signed() >= i64::from(s.ri16(evt(s))) {
                break;
            }
        }
    }
    let mut ret = id;
    if r >= 0 {
        if s.ri16(SNDAEMS + ga::NGLOBALS) > 0 {
            let mut g = 0u64;
            loop {
                let v = s.ri32(s.r64(SNDAEMS + ga::GLOBALS) + 4 * g);
                sndaemsi_setglobal(s, g.trunc::<i32>(), v);
                g += 1;
                if g.cast_signed() >= i64::from(s.ri16(SNDAEMS + ga::NGLOBALS)) {
                    break;
                }
            }
        }
    } else if r12 < 0 {
        ret = r;
    }
    sndaemsi_updatemodules(s, 1);
    ret
}

/// For each trigger in event `ev`'s list `kind` (0 begin, 1, otherwise end) whose bank is loaded: on a module of this
/// event, component index 0 with kind 0 creates instance `id` (`sndaemsi_createinstance`) and sets its component 0,
/// and another component index sets that component of instance `id`. On a module of another event the component is
/// set in every instance. A set means the component's value is set to 1 and the instance is made active. Returns -8
/// when the list is empty or nothing was set; otherwise returns 0, or the createinstance result when that fails.
pub fn sndaemsi_stufftrigger(s: &mut Snd, ev: i32, kind: i32, id: i32) -> i32 {
    let e = s.r64(SNDAEMS + ga::EVENTS).wrapping_add((i64::from(ev) * 64).cast_unsigned());
    let l = match kind {
        0 => e + 0x10,
        1 => e + 0x20,
        _ => e + 0x30,
    };
    let mut r15 = -8;
    let mut eax = 0;
    if s.ri16(l + 8) > 0 {
        let mut k = 0u64;
        loop {
            let tr =
                s.r64(SNDAEMS + ga::TRIGGERS).wrapping_add((i64::from(s.ri32(s.r64(l) + 4 * k)) * 16).cast_unsigned());
            if let Some(b) = find_bank(s, tr + 8) {
                let md = s.r64(b + mbank::MODULES) + module::SIZE * u64::from(s.r16(tr + 0xc));
                if s.ri32(md + 8) == ev {
                    if s.r16(tr + 0xe) == 0 {
                        if kind == 0 {
                            eax = sndaemsi_createinstance(s, b, md, id);
                            if eax >= 0 {
                                set_instances(s, md, Some(id), tr + 0xe, 1);
                                r15 = eax;
                            }
                        }
                    } else if set_instances(s, md, Some(id), tr + 0xe, 1) {
                        r15 = 0;
                    }
                } else if set_instances(s, md, None, tr + 0xe, 1) {
                    r15 = 0;
                }
            }
            k += 1;
            if k.cast_signed() >= i64::from(s.ri16(l + 8)) {
                break;
            }
        }
    }
    if (r15 & eax) < 0 {
        r15 = eax;
    }
    r15
}

/// Stores `v`, clamped to each input parameter's range with the clamp carried to the next, into the input parameters of parameter `p` of event `ev`: on a module of this event in instance `id`, and on another event's module in every instance. Returns 0 when one was stored, else -8.
pub fn sndaemsi_stuffparam(s: &mut Snd, v: i32, ev: i32, p: i32, id: i32) -> i32 {
    let e = s.r64(SNDAEMS + ga::EVENTS).wrapping_add((i64::from(ev) * 64).cast_unsigned());
    let l = s.r64(e + 8).wrapping_add((i64::from(p) * 16).cast_unsigned());
    if s.ri16(l + 8) <= 0 {
        return -8;
    }
    let mut r = -8;
    let mut v = v;
    let ips = s.r64(SNDAEMS + ga::INPARAMS);
    let mut k = 0u64;
    loop {
        let ip = ips.wrapping_add((i64::from(s.ri32(s.r64(l) + 4 * k)) * 24).cast_unsigned());
        v = clamp(s, ip, v);
        if let Some(b) = find_bank(s, ip + 0x10) {
            let md = s.r64(b + mbank::MODULES) + module::SIZE * u64::from(s.r16(ip + 0x14));
            let only = if s.ri32(md + 8) == ev { Some(id) } else { None };
            if set_instances(s, md, only, ip + 0x16, v) {
                r = 0;
            }
        }
        k += 1;
        if k.cast_signed() >= i64::from(s.ri16(l + 8)) {
            break;
        }
    }
    r
}

/// Returns -10 before init and -8 for `g` >= the number of globals (a negative `g` is not checked). Otherwise stores `v`, clamped by each input parameter in turn, into every instance of the global's input parameters, and stores the clamped value in the global table. Returns 0.
pub fn sndaemsi_setglobal(s: &mut Snd, g: i32, v: i32) -> i32 {
    if !inited(s) {
        return -10;
    }
    if i32::from(s.ri16(SNDAEMS + ga::NGLOBALS)) <= g {
        return -8;
    }
    let l = s.r64(SNDAEMS + ga::GLOBALLISTS).wrapping_add((i64::from(g) * 16).cast_unsigned());
    let mut v = v;
    if s.ri16(l + 8) > 0 {
        let ips = s.r64(SNDAEMS + ga::INPARAMS);
        let mut k = 0u64;
        loop {
            let ip = ips.wrapping_add((i64::from(s.ri32(s.r64(l) + 4 * k)) * 24).cast_unsigned());
            v = clamp(s, ip, v);
            if let Some(b) = find_bank(s, ip + 0x10) {
                let md = s.r64(b + mbank::MODULES) + module::SIZE * u64::from(s.r16(ip + 0x14));
                set_instances(s, md, None, ip + 0x16, v);
            }
            k += 1;
            if k.cast_signed() >= i64::from(s.ri16(l + 8)) {
                break;
            }
        }
    }
    let a = s.r64(SNDAEMS + ga::GLOBALS).wrapping_add((i64::from(g) * 4).cast_unsigned());
    s.wi32(a, v);
    0
}

/// Returns -10 before init. Otherwise stuffs the parameters of `e` into instance `id`, fires the end triggers (trigger kind 2), and runs the event modules. Returns 0.
pub fn sndaemsi_endevent(s: &mut Snd, id: i32, e: SndPtr) -> i32 {
    if !inited(s) {
        return -10;
    }
    let ev = s.ri32(e);
    let evt = |s: &Snd| s.r64(SNDAEMS + ga::EVENTS).wrapping_add((i64::from(ev) * 64).cast_unsigned());
    if s.ri16(evt(s)) > 0 {
        let mut k = 0u64;
        loop {
            let v = s.ri32(e + 4 + 4 * k);
            sndaemsi_stuffparam(s, v, ev, k.trunc::<i32>(), id);
            k += 1;
            if k.cast_signed() >= i64::from(s.ri16(evt(s))) {
                break;
            }
        }
    }
    sndaemsi_stufftrigger(s, ev, 2, id);
    sndaemsi_updatemodules(s, 1);
    0
}

// ---- the SNDAEMS pointer table: the entry points S12 calls ----
// Each reads its slot (initial values from the binary, `tables::AEMS_DATA`) and calls through it,
// as the original's callers do (`callq *_SNDAEMS_xxx(%rip)`).

pub fn sndaems_addsystem(s: &mut Snd, sys: SndPtr) -> i32 {
    let f = s.r64(SNDAEMS_ADDSYSTEM);
    AEMS_EVENT.get(f)(s, sys)
}
pub fn sndaems_removesystem(s: &mut Snd) -> i32 {
    let f = s.r64(SNDAEMS_REMOVESYSTEM);
    AEMS_VOID.get(f)(s)
}
pub fn sndaems_addmodulebank(s: &mut Snd, bank: SndPtr, name: SndPtr, user: i32, malloc: u64) -> i32 {
    let f = s.r64(SNDAEMS_ADDMODULEBANK);
    AEMS_ADDBANK.get(f)(s, bank, name, user, malloc)
}
pub fn sndaems_removemodulebank(s: &mut Snd, b: i32) -> i32 {
    let f = s.r64(SNDAEMS_REMOVEMODULEBANK);
    AEMS_INT.get(f)(s, b)
}
pub fn sndaems_beginevent(s: &mut Snd, e: SndPtr) -> i32 {
    let f = s.r64(SNDAEMS_BEGINEVENT);
    AEMS_EVENT.get(f)(s, e)
}
pub fn sndaems_endevent(s: &mut Snd, id: i32, e: SndPtr) -> i32 {
    let f = s.r64(SNDAEMS_ENDEVENT);
    AEMS_INT_PTR.get(f)(s, id, e)
}
pub fn sndaems_setglobal(s: &mut Snd, g: i32, v: i32) -> i32 {
    let f = s.r64(SNDAEMS_SETGLOBAL);
    AEMS_INT_INT.get(f)(s, g, v)
}

/// [`sndaems_addsystem`] over caller-owned bytes: maps them as an external region (the memory
/// model above), recorded on success (replacing, and releasing, a previous system's) for
/// `_SNDAEMSI_removesystem` to release; released at once on failure.
pub fn sndaems_addsystem_bytes(s: &mut Snd, bytes: Vec<u8>) -> i32 {
    let p = s.alloc_bytes(bytes, "AEMS system resource");
    let r = sndaems_addsystem(s, p);
    if r < 0 {
        s.free(p);
    } else if let Some(old) = s.aems_external.insert(None, p) {
        s.free(old);
    }
    r
}

/// [`sndaems_addmodulebank`] over caller-owned bytes (the bank) and name (copied, NUL added):
/// the bank is mapped as an external region, recorded by the returned slot for
/// `_SNDAEMSI_removemodulebank` to release (released at once on failure); the name's region is
/// temporary (the library copies it).
pub fn sndaems_addmodulebank_bytes(s: &mut Snd, bank: Vec<u8>, name: Option<&[u8]>, user: i32, malloc: u64) -> i32 {
    let p = s.alloc_bytes(bank, "AEMS module bank");
    let n = name.map(|n| {
        let mut v = n.to_vec();
        v.push(0);
        s.alloc_bytes(v, "AEMS module bank name")
    });
    let r = sndaems_addmodulebank(s, p, n.unwrap_or(0), user, malloc);
    if let Some(n) = n {
        s.free(n);
    }
    if r < 0 {
        s.free(p);
    } else if let Some(old) = s.aems_external.insert(Some(r), p) {
        s.free(old);
    }
    r
}

/// Registers the evaluators (`_aemscompinfo[1..32].f0`), the 100 Hz client, the restore hook
/// and the system API reached through the SNDAEMS pointer table, once.
pub fn register() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let t: &[(u64, crate::dispatch::AemsCompFn)] = &[
            (IMAGE_BASE + 0x8e_8118, aemsi_updateinparam),
            (IMAGE_BASE + 0x8e_811e, aemsi_updatetrigger),
            (IMAGE_BASE + 0x8e_8141, sndaemsi_updateplayer),
            (IMAGE_BASE + 0x8e_81d9, aemsi_updaterangetrig),
            (IMAGE_BASE + 0x8e_823d, aemsi_updateenvelope),
            (IMAGE_BASE + 0x8e_8349, aemsi_updatecounter),
            (IMAGE_BASE + 0x8e_83a2, aemsi_updaterandom),
            (IMAGE_BASE + 0x8e_851b, aemsi_updatemux),
            (IMAGE_BASE + 0x8e_8536, aemsi_updatedemux),
            (IMAGE_BASE + 0x8e_856f, aemsi_updateadd),
            (IMAGE_BASE + 0x8e_85a4, aemsi_updatesubtract),
            (IMAGE_BASE + 0x8e_85c1, aemsi_updatescale),
            (IMAGE_BASE + 0x8e_8603, aemsi_updatemultiply),
            (IMAGE_BASE + 0x8e_8621, aemsi_updatedivide),
            (IMAGE_BASE + 0x8e_863f, aemsi_updatemodulo),
            (IMAGE_BASE + 0x8e_8653, aemsi_updatetable),
            (IMAGE_BASE + 0x8e_86b5, aemsi_updatedelaytrig),
            (IMAGE_BASE + 0x8e_8729, aemsi_updatedelayline),
            (IMAGE_BASE + 0x8e_87c6, aemsi_updatestatic),
            (IMAGE_BASE + 0x8e_87cc, aemsi_updateoscillator),
            (IMAGE_BASE + 0x8e_890c, aemsi_updatewarp),
            (IMAGE_BASE + 0x8e_891b, aemsi_updatemax),
            (IMAGE_BASE + 0x8e_894c, aemsi_updatemin),
            (IMAGE_BASE + 0x8e_8983, aemsi_updatestategen),
            (IMAGE_BASE + 0x8e_89c9, sndaemsi_updatedestroy),
            (IMAGE_BASE + 0x8e_89e6, sndaemsi_updatesend),
            (IMAGE_BASE + 0x8e_8ac1, aemsi_updatetable2),
            (IMAGE_BASE + 0x8e_8b36, sndaemsi_updateramp),
            (IMAGE_BASE + 0x8e_8bd4, sndaemsi_updatemerge),
        ];
        for &(a, f) in t {
            AEMS_COMP.register(a, f);
        }
        CLIENT_100HZ.register(ADDR_TIMERUPDATE, aemsi_timerupdate);
        RESTORE_HOOK.register(ADDR_RESTORE, sndaemsi_restore);
        AEMS_EVENT.register(IMAGE_BASE + 0x8e_a4fd, sndaemsi_beginevent);
        AEMS_EVENT.register(IMAGE_BASE + 0x8e_8c17, sndaemsi_addsystem);
        AEMS_VOID.register(IMAGE_BASE + 0x8e_9206, sndaemsi_removesystem);
        AEMS_INT.register(IMAGE_BASE + 0x8e_a194, sndaemsi_removemodulebank);
        AEMS_INT_PTR.register(IMAGE_BASE + 0x8e_ab6b, sndaemsi_endevent);
        AEMS_INT_INT.register(IMAGE_BASE + 0x8e_a9d6, sndaemsi_setglobal);
        AEMS_ADDBANK.register(crate::cmn::saemsamb::ADDR_ADDMODULEBANK, crate::cmn::saemsamb::sndaemsi_addmodulebank);
    });
}

#[cfg(test)]
#[path = "saems_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "saems_api_tests.rs"]
mod api_tests;
