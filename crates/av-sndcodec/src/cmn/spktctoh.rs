//! source/snd/dev/cmn/spktctoh.c

use super::salloc::sndvoicei_get;
use super::spktplay::player;
use crate::globals::{SNDGS, sndgs};
use crate::mem::Mem;
use framework::cast::*;

/// Returns the packet player whose voice handle resolves to voice `v`, or -1 if none matches.
pub fn sndpktplayi_voicetopackethandle(m: &Mem, v: i32) -> i32 {
    let mut n = m.r8(SNDGS + sndgs::NPKTPLAYERS);
    let mut i = 0u64;
    while i < u64::from(n) {
        let p = player(m, i.trunc::<i32>());
        if p != 0 {
            if sndvoicei_get(m, m.ri32(p)) == v {
                return i.trunc::<i32>();
            }
            n = m.r8(SNDGS + sndgs::NPKTPLAYERS);
        }
        i += 1;
    }
    -1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::globals::{SNDPPS, voice};
    #[test]
    fn finds_player_of_voice() {
        let mut s = crate::Snd::new();
        let vt = s.alloc(4 * 0x98, "voices");
        s.w64(SNDGS + sndgs::VOICES, vt);
        s.wi16(SNDGS + sndgs::NVOICES, 4);
        s.w8(vt + 3 * 0x98 + voice::STATE, 1);
        s.wi32(vt + 3 * 0x98, 0x203);
        let p = s.alloc(8, "p");
        s.wi32(p, 0x203);
        s.w8(SNDGS + sndgs::NPKTPLAYERS, 3);
        assert_eq!(sndpktplayi_voicetopackethandle(&s, 3), -1, "player 2 not set yet");
        s.w64(SNDPPS + 0x608 + 16, p);
        assert_eq!(sndpktplayi_voicetopackethandle(&s, 3), 2);
        // an empty player 0 with handle 0 does not match voice 3 (get gives -8)
        let q = s.alloc(8, "q");
        s.w64(SNDPPS + 0x608, q);
        assert_eq!(sndpktplayi_voicetopackethandle(&s, -8), 0, "unresolved handles give -8");
    }
}
