//! source/snd/dev/cmn/salloc.c: voice allocation.

use super::sstop::snd_stop;
use crate::Snd;
use crate::globals::{LASTHANDLE, SNDGS, SNDVOICERESERVED, sndgs, voice, voice_ptr};
use crate::mem::Mem;
use framework::cast::*;

fn reserved(m: &Mem, i: i64) -> i16 {
    m.ri16(SNDVOICERESERVED.wrapping_add((i * 2).cast_unsigned()))
}

/// Reports whether voice `v` is among the first `n` entries of the reserved-voice list.
pub fn sndvoicei_isreserved(m: &Mem, v: i32, n: i32) -> i32 {
    for i in 0..i64::from(n.max(0)) {
        if i32::from(reserved(m, i)) == v {
            return 1;
        }
    }
    0
}

/// Reserves `n` voices in `lo..hi` for a sound of priority `pri`. Free voices (state 0) are taken first, oldest age first. Then voices of priority <= 100 below `pri` are taken (`pri - 1` when the global flag is 0), lowest priority first and then oldest. Returns -9 when fewer than `n` were found.
/// The reserved list is bubble-sorted, and the lowest index is the master: `*handle = lasthandle (+256 per call, 0 on overflow) | master`. Busy voices that are taken are stopped via their master handle. Each becomes state 1, with the sound clock as its age and `pri` as its priority. Slaves get handle -1 and the master's index. Returns the master index.
pub fn sndvoicei_alloc(s: &mut Snd, n: i32, pri: i32, handle: crate::SndPtr, lo: i32, hi: i32) -> i32 {
    if n > 0 {
        let cnt = (u64::from((n - 1).cast_unsigned()) * 2 + 2).wrap::<usize>();
        s.memset(SNDVOICERESERVED, 0xff, cnt);
    }
    let lh = s.ri32(LASTHANDLE).wrapping_add(0x100);
    let lh = if lh < 0 { 0 } else { lh };
    s.wi32(LASTHANDLE, lh);
    let mut count: i32 = 0;
    if n > 0 {
        // Makes `n` passes over the free voices, each taking the oldest one not yet reserved.
        for _ in 0..n {
            if lo >= hi {
                continue;
            }
            let mut best: i32 = -1;
            let mut best_age: u32 = u32::MAX;
            for v in lo..hi {
                let p = voice_ptr(s, i64::from(v));
                if s.r8(p + voice::STATE) != 0 {
                    continue;
                }
                if sndvoicei_isreserved(s, v, count) != 0 {
                    continue;
                }
                let age = s.r32(p + voice::AGE);
                if age < best_age {
                    best = v;
                    best_age = age;
                }
            }
            if best >= 0 {
                s.wi16(SNDVOICERESERVED + 2 * count.wrap::<u64>(), best.trunc::<i16>());
                count += 1;
            }
        }
    }
    // Steals voices of lower priority when fewer than `n` were found.
    if count < n {
        let mut pass = count;
        while pass < n {
            if lo < hi {
                let mut bar = pri - i32::from(s.r8(SNDGS + sndgs::F3C) < 1);
                let mut best: i32 = -1;
                let mut best_age: u32 = u32::MAX;
                for v in lo..hi {
                    let p = voice_ptr(s, i64::from(v));
                    if sndvoicei_isreserved(s, v, count) != 0 {
                        continue;
                    }
                    let vp = i32::from(s.r8(p + voice::PRIORITY));
                    if vp > 100 {
                        continue;
                    }
                    if bar > vp {
                        best_age = s.r32(p + voice::AGE);
                        best = v;
                        bar = vp;
                    } else if bar == vp {
                        let age = s.r32(p + voice::AGE);
                        if age < best_age {
                            best = v;
                            best_age = age;
                        }
                    }
                }
                if best >= 0 {
                    s.wi16(SNDVOICERESERVED + 2 * count.wrap::<u64>(), best.trunc::<i16>());
                    count += 1;
                    if count >= n {
                        break;
                    }
                }
            }
            pass += 1;
        }
    }
    if count != n {
        return -9;
    }
    if n >= 2 {
        // Bubble-sorts the list using signed 16-bit comparisons, repeating until a pass makes no swap.
        loop {
            let mut sorted = true;
            let mut a = reserved(s, 0);
            for i in 0..i64::from(n - 1) {
                let b = reserved(s, i + 1);
                if a > b {
                    s.wi16(SNDVOICERESERVED + 2 * i.cast_unsigned(), b);
                    s.wi16(SNDVOICERESERVED + 2 * (i + 1).cast_unsigned(), a);
                    sorted = false;
                } else {
                    a = b;
                }
            }
            if sorted {
                break;
            }
        }
    }
    let master = reserved(s, 0);
    let h = lh | i32::from(master);
    s.wi32(handle, h);
    if n > 0 {
        for i in 0..i64::from(n) {
            let v = reserved(s, i);
            let p = voice_ptr(s, i64::from(v));
            if s.r8(p + voice::STATE) != 0 {
                let mut vh = s.ri32(p + voice::HANDLE);
                if vh < 0 {
                    let mv = s.ri16(p + voice::MASTER);
                    vh = s.ri32(voice_ptr(s, i64::from(mv)) + voice::HANDLE);
                }
                snd_stop(s, vh);
            }
            s.w8(p + voice::STATE, 1);
            let clock = s.r32(SNDGS + sndgs::CLOCK);
            s.w32(p + voice::AGE, clock);
            s.w8(p + voice::PRIORITY, pri.trunc::<u8>());
        }
    }
    // The handle and master index are re-read after the loop, because stopping voices may have changed them. The return value is the master read before that.
    let ret = i32::from(master);
    let h = s.ri32(handle);
    let master = reserved(s, 0);
    let mp = voice_ptr(s, i64::from(master));
    s.wi32(mp + voice::HANDLE, h);
    s.wi16(mp + voice::INDEX, master);
    s.w16(mp + voice::MASTER, 0xffff);
    for j in 1..i64::from(n.max(1)) {
        let v = reserved(s, j);
        s.wi16(mp + voice::CHANS + 2 * (j - 1).cast_unsigned(), v);
        let p = voice_ptr(s, i64::from(v));
        s.wi32(p + voice::HANDLE, -1);
        s.wi16(p + voice::MASTER, master);
    }
    ret
}

/// Frees voice `v`: clears its state and key, clears the key flag, and sets its age to the clock.
/// A keyed voice whose key is shared: if exactly one playing master holds that key, the voice is simply freed. Otherwise, look at the last flagged voice `k` of the key (index -1, one before the table, when there is none). If `k` is released (2) with two holders and `k != v`, both are freed. If `k == v` and it is playing (1), it is only marked released and kept.
pub fn sndvoicei_free(m: &mut Mem, v: i32) {
    let p = voice_ptr(m, i64::from(v));
    let clock = |m: &Mem| m.r32(SNDGS + sndgs::CLOCK);
    let clear = |m: &mut Mem| {
        m.w8(p + voice::STATE, 0);
        m.w8(p + voice::KEY, 0);
        m.w8(p + voice::F23, 0);
        let c = clock(m);
        m.w32(p + voice::AGE, c);
    };
    let key = m.r8(p + voice::KEY);
    if key == 0 {
        return clear(m);
    }
    let nv = i64::from(m.ri16(SNDGS + sndgs::NVOICES));
    let mut holders = 0;
    let mut flagged: i32 = -1;
    if nv > 0 {
        for i in 0..nv {
            let q = voice_ptr(m, i);
            if m.r8(q + voice::KEY) == key && m.ri32(q + voice::HANDLE) >= 0 && m.r8(q + voice::STATE) != 0 {
                holders += 1;
                if m.r8(q + voice::F23) != 0 {
                    flagged = i.trunc::<i32>();
                }
            }
        }
        if holders == 1 {
            return clear(m);
        }
    }
    // `flagged` may be -1, which refers to the entry before the table.
    let k = voice_ptr(m, i64::from(flagged));
    let st = m.r8(k + voice::STATE);
    if st == 2 {
        if holders == 2 && flagged != v {
            clear(m);
            m.w8(k + voice::STATE, 0);
            m.w16(k + voice::KEY, 0);
            let c = clock(m);
            m.w32(k + voice::AGE, c);
            return;
        }
    } else if flagged == v && st == 1 {
        m.w8(k + voice::STATE, 2);
        return;
    }
    clear(m);
}

/// Returns the voice index for handle `h` (its low byte) when that voice is active and still carries `h`; otherwise returns -8.
pub fn sndvoicei_get(m: &Mem, h: i32) -> i32 {
    if h >= 0 {
        let i = h & 0xff;
        if i < i32::from(m.ri16(SNDGS + sndgs::NVOICES)) {
            let p = voice_ptr(m, i64::from(i));
            if m.r8(p + voice::STATE) != 0 && m.ri32(p + voice::HANDLE) == h {
                return i;
            }
        }
    }
    -8
}

#[cfg(test)]
mod tests;
