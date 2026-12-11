use super::*;
use crate::dispatch::DRV_STOP;
use crate::globals::{SNDDRV, drvvoice as dv, snddrv, voice};
use framework::cast::*;

fn count(s: &mut Snd, n: crate::SndPtr) {
    let c = s.r32(n + 4);
    s.w32(n + 4, c + 1);
}

/// Three voices, 0 and 2 sharing patch key 5 (both playing masters), 1 alone (key 0).
pub(crate) fn voices() -> Snd {
    let mut s = Snd::new();
    let vt = s.alloc(3 * voice::SIZE.wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi16(SNDGS + sndgs::NVOICES, 3);
    let t = s.alloc(3 * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    DRV_STOP.register(0x7300_0301, count);
    for i in 0..3u64 {
        let v = vt + i * voice::SIZE;
        s.wi32(v, 0x100 + i.trunc::<i32>());
        s.wi16(v + voice::INDEX, i.trunc::<i16>());
        s.wi16(v + voice::MASTER, -1);
        s.w8(v + voice::STATE, 1);
        s.w8(v + voice::KEY, if i == 1 { 0 } else { 5 });
        s.w64(t + i * dv::SIZE + dv::STOP, 0x7300_0301);
    }
    s
}

fn stops(s: &Snd, i: u64) -> u32 {
    s.r32(s.r64(SNDDRV + snddrv::VOICES) + i * dv::SIZE + dv::NODE + 4)
}

#[test]
fn before_init_and_bad_handle() {
    let mut s = voices();
    assert_eq!(snd_stop(&mut s, 0x100), -10);
    s.w8(SNDGS + sndgs::INITED, 1);
    assert!(snd_stop(&mut s, 0x7777) < 0, "unknown handle: the SNDVOICEI_get error");
    assert_eq!((stops(&s, 0), stops(&s, 1), stops(&s, 2)), (0, 0, 0));
}

#[test]
fn stops_every_voice_of_the_key() {
    let mut s = voices();
    s.w8(SNDGS + sndgs::INITED, 1);
    let v = snd_stop(&mut s, 0x100);
    assert_eq!(v, sndvoicei_get(&s, 0x100));
    assert_eq!((stops(&s, 0), stops(&s, 1), stops(&s, 2)), (1, 0, 1));
    assert_eq!(snd_stop(&mut s, 0x101), 1);
    assert_eq!(stops(&s, 1), 1, "key 0: only the voice itself");
}
