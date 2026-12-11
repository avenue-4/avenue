//! source/snd/dev/cmn/spantoaz.c

use crate::globals::SNDPANTOAZIMUTHTAB;
use crate::mem::Mem;

/// Looks up the azimuth for `pan` in the pan-to-azimuth table, whose entries are u16 values.
/// No bounds check is made on the index, so an out-of-range `pan` reads past the table.
pub fn sndi_pantoazimuth(m: &Mem, pan: i32) -> i32 {
    i32::from(m.r16(SNDPANTOAZIMUTHTAB.wrapping_add((i64::from(pan) * 2).cast_unsigned())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use framework::cast::*;
    #[test]
    fn table_lookup() {
        let s = crate::Snd::new();
        for p in [0, 1, 64, 127] {
            assert_eq!(sndi_pantoazimuth(&s, p), i32::from(crate::tables::SNDPANTOAZIMUTHTAB[p.wrap::<usize>()]));
        }
    }
}
