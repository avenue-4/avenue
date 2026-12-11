//! source/snd/dev/cmn/spatkey.c

use crate::globals::{SNDGS, sndgs, voice, voice_ptr};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// Iterates the voices that share voice `v`'s patch key, one call at a time.
/// Key 0 is special: it yields `v` itself exactly once. A negative iterator is set to `v` and 1 is returned.
/// Otherwise the iterator advances to the next voice with the same key that is in state 1 and has a master handle (>= 0). Returns 1 if one is found, 0 at the end.
pub fn isnd_patchkey(m: &mut Mem, v: i32, it: SndPtr) -> i32 {
    let key = m.r8(voice_ptr(m, i64::from(v)) + voice::KEY);
    let mut i = i64::from(m.ri32(it));
    if key == 0 {
        if i >= 0 {
            return 0;
        }
        m.wi32(it, v);
        return 1;
    }
    i += 1;
    m.wi32(it, i.trunc::<i32>());
    let n = i32::from(m.ri16(SNDGS + sndgs::NVOICES));
    let mut idx = i.trunc::<i32>();
    if idx >= n {
        return 0;
    }
    let mut p = voice_ptr(m, i);
    loop {
        if m.r8(p + voice::KEY) == key && m.r8(p + voice::STATE) == 1 && m.ri32(p + voice::HANDLE) >= 0 {
            return 1;
        }
        idx += 1;
        m.wi32(it, idx);
        p += voice::SIZE;
        if idx >= n {
            return 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn iterates_same_key() {
        let mut s = crate::Snd::new();
        let vt = s.alloc(4 * 0x98, "voices");
        s.w64(SNDGS + sndgs::VOICES, vt);
        s.wi16(SNDGS + sndgs::NVOICES, 4);
        let it = s.alloc(4, "it");
        // key 0: v itself once
        s.wi32(it, -1);
        assert_eq!(isnd_patchkey(&mut s, 2, it), 1);
        assert_eq!(s.ri32(it), 2);
        assert_eq!(isnd_patchkey(&mut s, 2, it), 0);
        // key 5 on voices 0, 1 (slave), 3
        for (i, st, h) in [(0u64, 1u8, 0x100i32), (1, 1, -1), (3, 1, 0x103)] {
            s.w8(vt + i * 0x98 + voice::KEY, 5);
            s.w8(vt + i * 0x98 + voice::STATE, st);
            s.wi32(vt + i * 0x98 + voice::HANDLE, h);
        }
        s.wi32(it, -1);
        assert_eq!(isnd_patchkey(&mut s, 0, it), 1);
        assert_eq!(s.ri32(it), 0);
        assert_eq!(isnd_patchkey(&mut s, 0, it), 1);
        assert_eq!(s.ri32(it), 3);
        assert_eq!(isnd_patchkey(&mut s, 0, it), 0);
        assert_eq!(s.ri32(it), 4);
    }
}
