//! source/snd/dev/mix/smixtmul.c

use crate::globals::{SNDMIX, mixvoice as mv, sndmix};
use crate::mem::Mem;
use crate::mix::stretch::sfilter_timestretchsetratio;

/// Sets the mixer voice's time stretch ratio, when it has a stretch node (`stretch`).
pub fn mix_settimemult(m: &mut Mem, v: i32, r: i32) {
    let p = m.r64(SNDMIX + sndmix::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(mv::SIZE));
    let st = m.r64(p + mv::STRETCH);
    if st == 0 {
        return;
    }
    sfilter_timestretchsetratio(m, st, r);
}

#[cfg(test)]
mod tests {
    use super::*;
    use framework::cast::*;

    #[test]
    fn only_with_a_stretch_node() {
        let mut m = Mem::new();
        crate::globals::map_globals(&mut m);
        let mix = m.alloc(2 * mv::SIZE.wrap::<usize>(), "mix");
        m.w64(SNDMIX + sndmix::VOICES, mix);
        mix_settimemult(&mut m, 1, 5000); // no node: nothing
        let st = m.alloc(0x1848, "stretch");
        m.w64(mix + mv::SIZE + mv::STRETCH, st);
        mix_settimemult(&mut m, 1, 5000);
        let mut e = Mem::new();
        let st2 = e.alloc(0x1848, "stretch");
        sfilter_timestretchsetratio(&mut e, st2, 5000);
        assert_eq!(m.bytes(st, 0x1848), e.bytes(st2, 0x1848));
    }
}
