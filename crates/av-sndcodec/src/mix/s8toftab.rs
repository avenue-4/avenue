//! source/snd/dev/mix/s8toftab.c: the signed 8-bit sample to float table.

use crate::globals::S8TOFTABLE;
use crate::mem::Mem;
use framework::cast::*;

/// Fills the lookup table indexed by the byte value of each signed 8-bit sample. Each entry holds that sample converted to a float and scaled by 256.
pub fn inits8toftable(m: &mut Mem) {
    for v in -128i32..128 {
        m.wf32(S8TOFTABLE + 4 * u64::from(v.trunc::<u8>()), v.to_f32_lossy() * 256.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_is_signed_byte_times_256() {
        let mut s = crate::Snd::new();
        inits8toftable(&mut s);
        assert_eq!(s.rf32(S8TOFTABLE), 0.0);
        assert_eq!(s.rf32(S8TOFTABLE + 4), 256.0);
        assert_eq!(s.rf32(S8TOFTABLE + 4 * 0x7f), 32512.0);
        assert_eq!(s.rf32(S8TOFTABLE + 4 * 0x80), -32768.0);
        assert_eq!(s.rf32(S8TOFTABLE + 4 * 0xff), -256.0);
    }
}
