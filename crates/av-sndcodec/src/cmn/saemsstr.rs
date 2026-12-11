//! source/snd/dev/cmn/saemsstr.c

use crate::Snd;
use crate::cmn::sst::snd_strm_purge;
use crate::cmn::sstrstat::snd_strm_requeststatus;
use crate::globals::{SNDAEMS, sndaems as ga};
use crate::mem::SndPtr;
use crate::mix::with_local_snd;

/// Refreshes a stream player's playback state from its AEMS stream. Does nothing if no stream is found or the stream has no data. A purged player (request handle `i32::MAX`) resets itself and its stream.
/// Otherwise, unless the stream is in state 1 or 2, it queries the status of the current request and of the queued request (when >= 0):
/// - inactive or queued: the player becomes playing with no end (position of a playing queued request).
/// - playing: takes the request's times; with a queued request and stream state 3, the stream moves to state 2.
/// - gone (status 3): the player is reset and the stream purged.
pub fn sndaemsi_streamupdatestatus(s: &mut Snd, c: SndPtr) {
    with_local_snd(s, 0x20, |s, l| {
        let (l72, l56) = (l, l + 0x10);
        let t = s.r64(SNDAEMS + ga::STREAMS);
        let n = i64::from(s.ri32(t + 0xc));
        if n <= 0 {
            return;
        }
        let h = s.ri32(c + 0x34);
        let arr = s.r64(t + 0x18);
        let mut k = 0i64;
        let sp = loop {
            let p = s.r64(arr + 8 * k.cast_unsigned());
            if s.ri32(p + 8) == h {
                break p;
            }
            k += 1;
            if k >= n {
                return;
            }
        };
        if s.r64(sp + 0x10) == 0 {
            return;
        }
        let rq = s.ri32(c + 0x2c);
        if rq == i32::MAX {
            reset(s, c);
            s.wi32(c + 0x34, -1);
            s.w8(sp + 0x38, 0);
            s.w64(sp + 0x18, 0);
            s.w64(sp + 0x10, 0);
            s.w64(c + 0x38, 0);
            return;
        }
        if s.r8(sp + 0x38).wrapping_sub(1) < 2 {
            return;
        }
        snd_strm_requeststatus(s, rq, l72);
        let q = s.ri32(c + 0x30);
        if q >= 0 {
            snd_strm_requeststatus(s, q, l56);
        }
        let st = s.r32(l72);
        if st < 2 {
            s.w64(c + 0x20, 0x7fff_ffff_0000_0001);
            let v = if s.r64(c + 0x38) != 0 && s.ri32(c + 0x30) >= 0 && s.r32(l56) == 2 { s.r32(l56 + 4) } else { 0 };
            s.w32(c + 0x28, v);
        } else if st == 2 {
            s.wi32(c + 0x20, 1);
            if s.r64(c + 0x38) != 0 && s.r8(sp + 0x38) == 3 {
                s.w8(sp + 0x38, 2);
                return;
            }
            let v = s.r32(l72 + 8);
            s.w32(c + 0x24, v);
            let v = s.r32(l72 + 4);
            s.w32(c + 0x28, v);
        } else if st == 3 {
            reset(s, c);
            s.wi32(c + 0x30, -1);
            s.w64(sp + 0x10, 0);
            s.w8(sp + 0x38, 0);
            s.w64(c + 0x38, 0);
            let h = s.ri32(c + 0x34);
            snd_strm_purge(s, h);
            s.wi32(c + 0x34, -1);
        }
    });
}

/// Clears the player in one 16-byte write: not playing, times zeroed, request handle set to -1 (none).
fn reset(s: &mut Snd, c: SndPtr) {
    s.w64(c + 0x20, 0);
    s.w64(c + 0x28, 0xffff_ffff_0000_0000);
}

/// Clamps `a` to the range: returns `lo` if `a` is below it, otherwise the smaller of `a` and `hi`. Comparisons are 64-bit.
pub fn sndi_clipint32(a: i64, lo: i64, hi: i64) -> i64 {
    let v = if a <= hi { a } else { hi };
    if a < lo { lo } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;

    include!("saemsstr_tests.rs");

    #[test]
    fn clip() {
        assert_eq!(sndi_clipint32(5, 0, 10), 5);
        assert_eq!(sndi_clipint32(-1, 0, 10), 0);
        assert_eq!(sndi_clipint32(11, 0, 10), 10);
        // lo wins over hi when they cross
        assert_eq!(sndi_clipint32(-1, 5, 0), 5);
        assert_eq!(sndi_clipint32(3, 5, 0), 5);
        assert_eq!(sndi_clipint32(6, 5, 0), 0);
    }
}
