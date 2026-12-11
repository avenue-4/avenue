//! source/snd/dev/cmn/scalcfx.c

use crate::cmn::seffect::sndctrli_getfxbus;
use crate::globals::{SNDGS, sndgs, voice};
use crate::mem::Mem;
use framework::cast::*;

/// Computes voice `v`'s level on the fx bus `bus` (the bus of its render mode, read as a u16 from the voice): `(i8 voice[0x54 + bus] * i8 voice[0x55 + bus] * i8 fxbus[2]) >> 6` (logical shift), stored as a u16 in the voice's level
/// slot for `bus`.
/// Quirk preserved on purpose: for bus 1 the second factor is the low byte of bus 0's result, not the voice's own gain for bus 1.
/// A null bus faults when reading address 2.
pub fn sndi_calcfxlevel(m: &mut Mem, bus: i32, v: i32) {
    let vp = m.r64(SNDGS + sndgs::VOICES).wrapping_add((i64::from(v) * voice::SIZE.cast_signed()).cast_unsigned());
    let fb = sndctrli_getfxbus(bus, i32::from(m.r16(vp + 0x20)));
    let b = i64::from(bus).cast_unsigned();
    let a = i32::from(m.ri8(vp.wrapping_add(b) + 0x54));
    let c = i32::from(m.ri8(vp.wrapping_add(b) + 0x55));
    let l = i32::from(m.ri8(fb + 2));
    let r = (l.wrapping_mul(c.wrapping_mul(a)).cast_unsigned()) >> 6;
    m.w16(vp.wrapping_add(b.wrapping_mul(2)) + 0x56, r.trunc::<u16>());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_product() {
        let mut m = Mem::new();
        crate::globals::map_globals(&mut m);
        let vt = m.alloc(2 * voice::SIZE.wrap::<usize>(), "voices");
        m.w64(SNDGS + sndgs::VOICES, vt);
        let vp = vt + voice::SIZE;
        m.w16(vp + 0x20, 4); // bus type 4: sndgs+0x288
        m.wi8(vp + 0x54, 100);
        m.wi8(vp + 0x55, 64);
        m.wi8(SNDGS + 0x28a, 127);
        sndi_calcfxlevel(&mut m, 0, 1);
        assert_eq!(m.r16(vp + 0x56), ((100 * 64 * 127) >> 6).trunc::<u16>());
        // Negative product: logical shift of the 32-bit value.
        m.wi8(vp + 0x55, -2);
        sndi_calcfxlevel(&mut m, 0, 1);
        assert_eq!(m.r16(vp + 0x56), ((-(100 * 2 * 127i32)).cast_unsigned() >> 6).trunc::<u16>());
        // Bus 1 of type 16: its factors are the voice's gain byte for bus 1 and the low
        //         byte of bus 0's result.
        m.w16(vp + 0x20, 16);
        m.wi8(SNDGS + 0x2a8 + 0x22, 2);
        m.wi8(vp + 0x55, 3);
        m.w16(vp + 0x56, 5);
        sndi_calcfxlevel(&mut m, 1, 1);
        assert_eq!(m.r16(vp + 0x58), 0); // 3*5*2 >> 6
        m.w8(vp + 0x56, 100);
        sndi_calcfxlevel(&mut m, 1, 1);
        assert_eq!(m.r16(vp + 0x58), ((3 * 100 * 2) >> 6).trunc::<u16>());
    }
}
