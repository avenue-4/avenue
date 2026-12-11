//! source/snd/dev/cmn/sst.c

use crate::Snd;
use crate::cmn::slinklst::{sndlinki_pop, sndlinki_push};
use crate::cmn::smemman::sndmemi_free;
use crate::cmn::spktplay::sndpktplay_stop;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::globals::{SNDGS, SNDSS, sndgs, sndstream as st};
use crate::mem::{Mem, SndPtr};

/// Returns stream slot `i` from the sound-stream table when `i` is below the stream count, compared unsigned against the u8 count held in the sound global state; otherwise returns null.
pub fn sndstrmi_getstreamptr(m: &Mem, i: i32) -> SndPtr {
    if u32::from(m.r8(SNDGS + sndgs::NPKTPLAYERS)) <= i.cast_unsigned() {
        return 0;
    }
    m.r64(SNDSS + 8 * i64::from(i).cast_unsigned())
}

/// Stream kill hook: an intentional no-op stand-in for the streaming library's kill operation.
pub fn stream_kill(_s: &mut Snd, _h: i32) {}

/// Purges stream `i` inside a critical section. If its packet player is active (index >= 0), it is stopped and detached. The STREAM is killed unless its flag byte is set. Its buffers are freed, but only when the first one is non-null. Every request moves to the free list, and the related state fields are cleared.
/// Returns 0 on success, -8 if there is no stream, and -10 before initialisation.
pub fn snd_strm_purge(s: &mut Snd, i: i32) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    sndsys_entercritical(s);
    let p = sndstrmi_getstreamptr(s, i);
    if p == 0 {
        sndsys_leavecritical(s);
        return -8;
    }
    if s.ri32(p + st::PLAYER) >= 0 {
        let c = s.ri32(p + st::CHANNEL);
        sndpktplay_stop(s, c);
    }
    s.wi32(p + st::PLAYER, -1);
    if s.r8(p + st::NOKILL) == 0 {
        let h = s.ri32(p + st::STREAM);
        stream_kill(s, h);
    }
    let b0 = s.r64(p + st::BUFS);
    if b0 != 0 && s.r8(p + st::NBUFS) != 0 {
        sndmemi_free(s, b0);
        if s.r8(p + st::NBUFS) >= 2 {
            let mut k = 0x19u64;
            loop {
                let b = s.r64(p + 8 * k);
                sndmemi_free(s, b);
                let n = u64::from(s.r8(p + st::NBUFS));
                let more = k - 0x17 < n;
                k += 1;
                if !more {
                    break;
                }
            }
        }
    }
    loop {
        let r = sndlinki_pop(s, p + st::REQUESTS);
        if r == 0 {
            break;
        }
        sndlinki_push(s, p + st::FREE, r);
    }
    s.w64(p + st::F190, 0);
    s.w8(p + st::F10, 0);
    s.w64(p + 0x24, 0);
    s.memset(p + 0x30, 0, 0xf0);
    sndsys_leavecritical(s);
    0
}

#[cfg(test)]
pub(crate) mod tests;
