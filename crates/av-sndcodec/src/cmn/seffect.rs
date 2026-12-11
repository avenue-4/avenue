//! source/snd/dev/cmn/seffect.c

use crate::Snd;
use crate::cmn::sfxlevel::snd_fxlevel;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::globals::{SNDGS, fxbus, sndgs, voice};
use crate::mem::SndPtr;
use crate::win::sdfxinit::sndplatform_fxinit;
use framework::cast::*;

/// Returns the fx bus `i` for the render location `loc & 0x71c`: location 16 selects one bank of buses and location 4 selects another, each indexed by `i`. Any other location yields a null pointer.
pub fn sndctrli_getfxbus(i: i32, loc: i32) -> SndPtr {
    let m = loc & 0x71c;
    let base = match m {
        0x10 => sndgs::FXBUS16,
        4 => sndgs::FXBUS4,
        _ => return 0,
    };
    (SNDGS + base).wrapping_add((i64::from(i) << 5).cast_unsigned())
}

/// Maps a bus mask to render-location bits: mask bit `0x10` yields location 4, and mask bit `0x80` yields location 16.
pub fn sndctrli_fxbustoplayloc(mask: u32) -> i32 {
    (((mask >> 3) & 0x10) + ((mask >> 2) & 4)).cast_signed()
}

/// The bus mask with the "all buses" default: bits 3..8 clear means all of them (`| 0x1f8`).
fn busmask(a: u32) -> u32 {
    if a & 0x1f8 != 0 { a } else { a | 0x1f8 }
}

/// Initializes the fx bus identified by `mask & ~0x1f8` for each render location in the mask, handling location 4 first and then location 16. For each one it stores the fx type, `p` and `p2`, then runs the platform's fx init hook. Afterwards it sets the master level via [`snd_fxmasterlevel`], forcing it to 0 when the type is 0. Returns 0, or -10 if the library is not initialized.
pub fn snd_fxinitbus(s: &mut Snd, mask: u32, level: i32, ty: i32, p: u64, p2: i32) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let m = busmask(mask);
    let mut loc = sndctrli_fxbustoplayloc(m);
    if loc != 0 {
        let bus = (m & 0xfffffe07).cast_signed();
        let mut bit = 4i32;
        loop {
            if bit & loc == 0 {
                bit = bit.wrapping_shl(1);
                continue;
            }
            let b = sndctrli_getfxbus(bus, bit);
            s.w16(b + fxbus::TYPE, ty.trunc::<u16>());
            s.w64(b + fxbus::PARAM, p);
            s.wi32(b + fxbus::PARAM2, p2);
            sndplatform_fxinit(s, bus, bit);
            loc &= !bit;
            bit = bit.wrapping_shl(1);
            if loc == 0 {
                break;
            }
        }
    }
    snd_fxmasterlevel(s, m, if ty == 0 { ty } else { level });
    0
}

/// Stores `level` (as a u8) as the master level of the bus identified by `mask & ~0x1f8`, for each render location in the mask (location 4, or location 16 via mask bits `0x80` and `0x100`). Inside a critical section it then re-applies each voice's own stored level on that bus, so voices keep their relative levels. Returns 0, or -10 if the library is not initialized.
pub fn snd_fxmasterlevel(s: &mut Snd, mask: u32, level: i32) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let bus = (mask & 0xfffffe07).cast_signed();
    let m = busmask(mask);
    let o = (i64::from(bus) << 5).cast_unsigned();
    if m & 0x10 != 0 {
        s.w8((SNDGS + sndgs::FXBUS4 + fxbus::LEVEL).wrapping_add(o), level.trunc::<u8>());
    }
    if m & 0x180 != 0 {
        s.w8((SNDGS + sndgs::FXBUS16 + fxbus::LEVEL).wrapping_add(o), level.trunc::<u8>());
    }
    sndsys_entercritical(s);
    if s.ri16(SNDGS + sndgs::NVOICES) > 0 {
        let mut i = 0i64;
        loop {
            let vp = s.r64(SNDGS + sndgs::VOICES) + i.cast_unsigned() * voice::SIZE;
            let h = s.ri32(vp);
            let l = i32::from(s.ri8(vp.wrapping_add(i64::from(bus).cast_unsigned()) + 0x55));
            snd_fxlevel(s, h, bus, l);
            i += 1;
            if i >= i64::from(s.ri16(SNDGS + sndgs::NVOICES)) {
                break;
            }
        }
    }
    sndsys_leavecritical(s);
    0
}
