//! source/snd/dev/win/sdplay.c

use crate::Snd;
use crate::mem::SndPtr;
use crate::mix::with_local_snd;
use crate::win::sdriver::snddrv_play;

/// Plays a timbre (instrument patch) on the given voice.
/// Sets one sample data pointer per channel from the patch header: each is the bank base plus the stored offset, for as many channels as the header's channel count. The remaining slots are zeroed.
/// Then starts playback on the voice using the header's fields and the trailing arguments; the fourth and fifth arguments are unused.
#[allow(clippy::too_many_arguments)]
pub fn sndplatform_playtimbre(
    s: &mut Snd,
    hdr: SndPtr,
    bank: SndPtr,
    voice: i32,
    _a4: i32,
    _a5: i32,
    volume: i32,
    pan: i32,
) -> i32 {
    with_local_snd(s, 0x28, |s, l| {
        let n = i64::from(s.ri8(hdr + 3));
        for i in 0..n.max(0).cast_unsigned() {
            let p = (i64::from(s.ri32(hdr + 0x90 + 4 * i)).cast_unsigned()).wrapping_add(bank);
            s.w64(l + 8 * i, p);
        }
        let (a2, b3, a9, key) = (s.ri32(hdr + 0x80), s.ri32(hdr + 0x84), s.ri32(hdr + 0xa0), s.r64(hdr + 0xd8));
        snddrv_play(s, voice, a2, b3, 0, 0, volume, pan, l, a9, hdr + 0xa8, key)
    })
}
