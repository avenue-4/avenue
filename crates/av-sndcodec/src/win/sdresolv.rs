//! source/snd/dev/win/sdresolv.c

use crate::Snd;
use crate::cmn::srender::sndi_validrendermode;
use crate::mem::SndPtr;
use crate::mix::with_local_snd;
use crate::win::sdirectx::{
    snddrv_addtimbre, snddrv_lookuptimbre, snddrv_removetimbre, snddx_create3dbuf, snddx_removebuf,
};

/// Resolves the timbre for a patch. For each render mode the patch can use (`SNDI_validrendermode`), a mode with bit 0 (hardware) set and a mono patch gets a timbre entry keyed by `hdr + 0xd8`, holding a hardware slot created from the sample's fields at offsets `0x13`, `0x7a`, `0x7c`, `0x80`, `0x84` and the bank's `i32` at `0x90`.
/// If no slot can be created, the entry is removed again.
/// Always returns 8.
/// Known quirk kept on purpose: when the driver's timbre table is full (add returns 0), the write goes through to address 8.
pub fn sndplatform_resolvetimbre(s: &mut Snd, hdr: SndPtr, bank: SndPtr) -> i32 {
    // The original keeps up to 4 data pointers; only the first is used.
    let n = i64::from(s.ri8(hdr + 3));
    let data = if n > 0 { (i64::from(s.ri32(hdr + 0x90)).cast_unsigned()).wrapping_add(bank) } else { 0 };
    with_local_snd(s, 4, |s, it| {
        let mut m = sndi_validrendermode(s, it, hdr);
        while m != 0 {
            if m & 1 != 0 && s.r8(hdr + 3) == 1 {
                let key = s.r64(hdr + 0xd8);
                let e = snddrv_addtimbre(s, key);
                let (ty, rate, frames, st, en) = (
                    i32::from(s.r8(hdr + 0x13)),
                    i32::from(s.r16(hdr + 0x7a)),
                    s.ri32(hdr + 0x7c),
                    s.ri32(hdr + 0x80),
                    s.ri32(hdr + 0x84),
                );
                let k = snddx_create3dbuf(s, ty, rate, frames, st, en, data);
                s.wi32(e + 8, k);
                if k == 0 {
                    let key = s.r64(hdr + 0xd8);
                    snddrv_removetimbre(s, key);
                }
            }
            m = sndi_validrendermode(s, it, hdr);
        }
    });
    8
}

/// Releases a patch's timbre entry and its hardware slot. Returns the result of `SNDDX_removebuf`, or 0 if there is no entry or no slot.
pub fn sndplatform_removetimbre(s: &mut Snd, hdr: SndPtr) -> i32 {
    let e = snddrv_lookuptimbre(s, s.r64(hdr + 0xd8));
    if e == 0 || s.ri32(e + 8) == 0 {
        return 0;
    }
    let key = s.r64(hdr + 0xd8);
    snddrv_removetimbre(s, key);
    let k = s.ri32(e + 8);
    snddx_removebuf(s, k)
}

#[cfg(test)]
mod tests;
