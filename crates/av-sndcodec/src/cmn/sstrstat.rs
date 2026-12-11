//! source/snd/dev/cmn/sstrstat.c

use crate::cmn::smath64::{isnd_divu64, isnd_mulu64};
use crate::cmn::sst::sndstrmi_getstreamptr;
use crate::cmn::sstgetrp::sndstrmi_getrequestptr;
use crate::globals::{SNDGS, sndgs, sndrequest as rq, sndstream as st};
use crate::mem::{Mem, SndPtr};

/// Clears the 16-byte status first, then fills it in.
/// State is 3 for no such request, 0 for inactive, 2 for playing (the head of the list), and 1 for queued.
/// For playing and queued requests, the played and remaining times in ms are computed at that request's rate field using 64-bit multiply and divide, and the buffered time is (u32)(buffered * 1000) / rate.
/// Returns 0 on success, -8 for a negative handle or no stream, and -10 if called before init (the status is still cleared).
pub fn snd_strm_requeststatus(m: &mut Mem, h: i32, out: SndPtr) -> i32 {
    m.w64(out + 8, 0);
    m.w64(out, 0);
    if m.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    if h < 0 {
        return -8;
    }
    let p = sndstrmi_getstreamptr(m, (h.cast_unsigned() & 0xff).cast_signed());
    if p == 0 {
        return -8;
    }
    let r = sndstrmi_getrequestptr(m, h);
    if r == 0 {
        m.w32(out, 3);
        return 0;
    }
    if m.r8(r + rq::ACTIVE) == 0 {
        m.w32(out, 0);
        return 0;
    }
    let rate = u32::from(if m.r64(p + st::REQUESTS) == r {
        m.w32(out, 2);
        m.r16(p + st::PLAYRATE)
    } else {
        m.w32(out, 1);
        m.r16(p + st::QUEUERATE)
    });
    let t = isnd_divu64(isnd_mulu64(m.r32(r + rq::PLAYED), 1000), rate);
    m.wi32(out + 4, t);
    let t = isnd_divu64(isnd_mulu64(m.r32(r + rq::TOTAL).wrapping_sub(m.r32(r + rq::PLAYED)), 1000), rate);
    m.wi32(out + 8, t);
    m.w32(out + 0xc, m.r32(r + rq::BUFFERED).wrapping_mul(1000) / rate);
    0
}

#[cfg(test)]
mod tests;
