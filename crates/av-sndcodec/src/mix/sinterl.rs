//! source/snd/dev/mix/sinterl.c

use crate::mem::{Mem, SndPtr};

/// Interleaves the two channel planes of `n` frames into stereo pairs, with the second plane written first in each pair: `out[2i] = planar[n + i]`, `out[2i+1] = planar[i]`, where the first plane is `planar[0..n]` and the second is `planar[n..2n]`.
/// `n` is compared as a signed value.
pub fn mixi_interleave(m: &mut Mem, n: i32, planar: SndPtr, out: SndPtr) {
    if n <= 0 {
        return;
    }
    let nn = i64::from(n).cast_unsigned();
    for i in 0..u64::from(n.cast_unsigned()) {
        let a = m.r16(planar + 2 * (nn + i));
        m.w16(out + 4 * i, a);
        let b = m.r16(planar + 2 * i);
        m.w16(out + 4 * i + 2, b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn second_plane_goes_first() {
        let mut m = Mem::new();
        let p = m.alloc(12, "p");
        for (i, v) in [1u16, 2, 3, 10, 20, 30].iter().enumerate() {
            m.w16(p + 2 * i as u64, *v);
        }
        let o = m.alloc(12, "o");
        mixi_interleave(&mut m, 3, p, o);
        let got: Vec<u16> = (0..6).map(|i| m.r16(o + 2 * i)).collect();
        assert_eq!(got, vec![10, 1, 20, 2, 30, 3]);
        m.w16(o, 7);
        mixi_interleave(&mut m, -1, p, o);
        assert_eq!(m.r16(o), 7);
    }
}
