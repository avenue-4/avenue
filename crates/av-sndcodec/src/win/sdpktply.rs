//! source/snd/dev/win/sdpktply.c (S01 ports the two voice helpers; the rest is S06's).

use crate::globals::{voice, voice_ptr};
use crate::mem::Mem;
use framework::cast::*;

/// Returns the master voice of `v`: `v` itself when it is a master, which is marked by a master link of -1.
pub fn snddrv_getmastervoice(m: &Mem, v: i32) -> i32 {
    let mv = i32::from(m.ri16(voice_ptr(m, i64::from(v)) + voice::MASTER));
    if mv == -1 { v } else { mv }
}

/// Returns the sample channel of `v`: 0 for a master, otherwise 1 plus its slot in its master's slave list, or 0 when it is not in that list.
pub fn snddrv_getsamplechan(m: &Mem, v: i32) -> i32 {
    let mv = i64::from(m.ri16(voice_ptr(m, i64::from(v)) + voice::MASTER));
    if mv == -1 {
        return 0;
    }
    let p = voice_ptr(m, mv);
    for k in 0..3u64 {
        if i32::from(m.ri16(p + voice::CHANS + 2 * k)) == v {
            return k.trunc::<i32>() + 1;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::globals::{SNDGS, sndgs};
    #[test]
    fn master_and_chan() {
        let mut s = crate::Snd::new();
        let vt = s.alloc(4 * 0x98, "voices");
        s.w64(SNDGS + sndgs::VOICES, vt);
        let v = |i: u64| vt + i * 0x98;
        s.wi16(v(0) + voice::MASTER, -1);
        s.wi16(v(0) + voice::CHANS, 2);
        s.wi16(v(0) + voice::CHANS + 2, 3);
        s.wi16(v(2) + voice::MASTER, 0);
        s.wi16(v(3) + voice::MASTER, 0);
        s.wi16(v(1) + voice::MASTER, 0);
        assert_eq!(snddrv_getmastervoice(&s, 0), 0);
        assert_eq!(snddrv_getmastervoice(&s, 3), 0);
        assert_eq!(snddrv_getsamplechan(&s, 0), 0);
        assert_eq!(snddrv_getsamplechan(&s, 2), 1);
        assert_eq!(snddrv_getsamplechan(&s, 3), 2);
        assert_eq!(snddrv_getsamplechan(&s, 1), 0, "not in the master's list");
    }
}
