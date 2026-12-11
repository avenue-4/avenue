//! source/snd/dev/cmn/sbadd.c

use crate::Snd;
use crate::cmn::saems::{swap_int, swap_ushort};
use crate::cmn::sballoc::{bankver5, sndbanki_alloc, sndbanki_getppatch};
use crate::cmn::sbremove::ADDR_BANKREMOVE;
use crate::cmn::stpparse::{ipatch, sndi_parsetimbre};
use crate::dispatch::BANK_USERDATA;
use crate::globals::{SNDGS, sndgs};
use crate::mem::{Mem, SndPtr};
use crate::win::sdresolv::sndplatform_resolvetimbre;
use framework::cast::*;

/// Pops the header's user-data entries and hands each one, as an event id, data pointer and length, to every registered user-data callback. The entry count is a byte that counts down; data pointers and lengths are read from per-entry slots in the header. The count is read once before the first entry and re-read after each callback call. An entry popped while the count is zero or below calls nothing.
pub fn sndbanki_userdatacallback(s: &mut Snd, hdr: SndPtr, event: i32) {
    let mut c = s.ri8(hdr + ipatch::NUSERDATA);
    if c <= 0 {
        return;
    }
    let mut n = s.ri8(SNDGS + sndgs::NUSERDATACB);
    // The {event, data, length} block lives in the original's frame (-0x48(%rbp)).
    let blk = s.alloc(0x18, "SNDBANKI_userdatacallback block");
    loop {
        c = c.wrapping_sub(1);
        s.wi8(hdr + ipatch::NUSERDATA, c);
        s.wi32(blk, event);
        let i = i64::from(c).cast_unsigned();
        let d = s.r64(hdr + ipatch::USERDATA + 8 * i);
        s.w64(blk + 8, d);
        let l = s.r32(hdr + ipatch::USERDATALEN + 4 * i);
        s.w32(blk + 0x10, l);
        if n > 0 {
            let mut k = 0u64;
            loop {
                let f = s.r64(SNDGS + sndgs::USERDATACB + 8 * k);
                BANK_USERDATA.get(f)(s, blk);
                k += 1;
                n = s.ri8(SNDGS + sndgs::NUSERDATACB);
                if k.cast_signed() >= i64::from(n) {
                    break;
                }
            }
            c = s.ri8(hdr + ipatch::NUSERDATA);
        }
        if c <= 0 {
            break;
        }
    }
    s.free(blk);
}

/// Adds a bank to the sound state. The byte-order swap is a no-op here. Stores the bank-remove routine in the state's remove slot, then places the bank in a slot from the bank-slot allocator (written to `*handle`) marked as being added. Then parses every timbre of every patch, resolving each through the platform timbre resolver and passing its user data to the callbacks with event 0. Returns 8 on success and -10 before initialisation. Intentionally preserved: when the table is full (-9), the bank is still written into 9 slots before the table.
pub fn snd_bankadd(s: &mut Snd, handle: SndPtr, bank: SndPtr) -> i32 {
    // The header lives in the original's frame (-0x118(%rbp)), the cursor at -0x30.
    let hdr = s.alloc(ipatch::SIZE.wrap::<usize>(), "SNDIPATCHHEADER");
    let cur = s.alloc(8, "patch cursor");
    sndipatchheader_c1(s, hdr);
    let r = if s.r8(SNDGS + sndgs::INITED) == 0 {
        -10
    } else {
        swap_bankver5(s, bank);
        s.w64(SNDGS + sndgs::BANKREMOVE, ADDR_BANKREMOVE);
        let b = sndbanki_alloc(s);
        s.wi32(handle, b);
        let e = s.r64(SNDGS + sndgs::BANKS).wrapping_add((i64::from(b) << 4).cast_unsigned());
        s.w64(e, bank);
        s.w8(e + 8, 1);
        let mut i = 0i32;
        while (i.cast_unsigned()) < u32::from(s.r16(bank + bankver5::NPATCHES)) {
            let p = sndbanki_getppatch(s, bank, i);
            s.w64(cur, p);
            if p != 0 {
                s.w64(cur, p + 4);
                loop {
                    let more = sndi_parsetimbre(s, cur, hdr);
                    sndplatform_resolvetimbre(s, hdr, bank);
                    sndbanki_userdatacallback(s, hdr, 0);
                    if more == 0 {
                        break;
                    }
                }
            }
            i += 1;
        }
        s.w8(e + 8, 0);
        8
    };
    s.free(cur);
    s.free(hdr);
    r
}

/// Full constructor: delegates directly to the base constructor.
pub fn sndipatchheader_c1(m: &mut Mem, hdr: SndPtr) {
    sndipatchheader_c2(m, hdr);
}

/// Base constructor: zeroes the 48 bytes of user-data pointers and lengths.
pub fn sndipatchheader_c2(m: &mut Mem, hdr: SndPtr) {
    for o in [0x70u64, 0x68, 0x60, 0x58, 0x50, 0x48] {
        m.w64(hdr + o, 0);
    }
}

/// Swaps the byte order of the bank header fields: a 32-bit value at the start, a 16-bit value at byte 6, 32-bit values at bytes 8, 12 and 16, and the patch offsets (the patch count is re-read after each swap, as a 16-bit value at byte 6). The swaps are no-ops on this little-endian build, so the bank is unchanged.
pub fn swap_bankver5(m: &mut Mem, bank: SndPtr) {
    swap_int(m, bank);
    swap_ushort(m, bank + 6);
    swap_int(m, bank + 8);
    swap_int(m, bank + 0xc);
    swap_int(m, bank + 0x10);
    if m.r16(bank + 6) == 0 {
        return;
    }
    let mut i = 0u64;
    loop {
        swap_int(m, bank + 0x14 + 4 * i);
        i += 1;
        if i >= u64::from(m.r16(bank + 6)) {
            break;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
