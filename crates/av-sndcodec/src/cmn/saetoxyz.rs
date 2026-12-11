//! source/snd/dev/cmn/saetoxyz.c

use super::ssine::isnd_sin;
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// Converts an azimuth and elevation into a float vector written to `out`. Both angles are 16.16 fixed point and are shifted right by 6 to give 1024 steps per turn.
/// x = sin(az) * cos(el) / 65536, y = -sin(1024 - el) (unscaled), z = sin(az + 256) * cos(el) / 65536.
pub fn isnd_aetoxyz(m: &mut Mem, az: i32, el: i32, out: SndPtr) {
    let e = ((el.cast_unsigned()) >> 6) & 0x3ff;
    let a = az >> 6;
    let s1 = isnd_sin(m, 1024u32.wrapping_sub(e));
    let s2 = isnd_sin(m, 1280u32.wrapping_sub(e));
    let s3 = isnd_sin(m, a.cast_unsigned());
    let s4 = isnd_sin(m, a.wrapping_add(256).cast_unsigned());
    let k = f32::from_bits(0x37800000); // Scale factor 1/65536, which converts 16.16 fixed point to float.
    let c = s2.to_f32_lossy();
    m.wf32(out, s3.to_f32_lossy() * c * k);
    m.wf32(out + 4, -(s1.to_f32_lossy()));
    m.wf32(out + 8, s4.to_f32_lossy() * c * k);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn straight_ahead_and_up() {
        let mut s = crate::Snd::new();
        let out = s.alloc(12, "v");
        isnd_aetoxyz(&mut s, 0, 0, out);
        // el 0: y = -sin(1024) = -0; x = sin(0)*cos(0) = 0; z = sin(256)*sin(1280)/65536
        assert_eq!(s.rf32(out), 0.0);
        assert_eq!(s.rf32(out + 4).to_bits(), 0x8000_0000);
        let t = f32::from(crate::tables::SNDSINTBL[256]);
        assert_eq!(s.rf32(out + 8), t * t * f32::from_bits(0x37800000));
        isnd_aetoxyz(&mut s, 0, 256 << 6, out);
        assert_eq!(s.rf32(out + 4), t); // -sin(768) = -(-t)
    }
}
