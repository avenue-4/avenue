use super::*;
use crate::globals::{SNDMIX, mixvoice as mv, sndmix, voice};
use crate::tables::DSVOLTAB as TAB;

fn setup() -> (Snd, u64, u64, u64) {
    let mut s = Snd::new();
    let vt = s.alloc(4 * voice::SIZE.wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    let t = s.alloc(4 * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    let mix = s.alloc(4 * mv::SIZE.wrap::<usize>(), "mix");
    s.w64(SNDMIX + sndmix::VOICES, mix);
    (s, vt, t, mix)
}

#[test]
fn software_voice_sets_dry_gains_per_speaker() {
    let (mut s, vt, t, mix) = setup();
    s.w8(SNDGS + sndgs::NSPEAKERS, 2);
    let v = vt + voice::SIZE;
    s.w16(v + 0x20, 4);
    s.w8(v + 0x1f, 2);
    s.wi16(v + 4, 2);
    s.wi16(v + 6, 3);
    s.wi8(v + 0x45, 127);
    s.wi8(v + 0x53, 100);
    for (k, a, b) in [(2u64, 0x4000i16, 0x2000i16), (3, -0x100, 0x7fff)] {
        s.wi16(t + k * dv::SIZE, a);
        s.wi16(t + k * dv::SIZE + 2, b);
    }
    sndplatform_setvol(&mut s, 1);
    let g = 100.0f32 * 127.0 * f32::from_bits(0x31020714);
    for (k, a, b) in [(2u64, 0x4000i16, 0x2000i16), (3, -0x100, 0x7fff)] {
        let m = mix + k * mv::SIZE;
        assert_eq!(s.rf32(m + mv::DRYTARGET), f32::from(a) * g);
        assert_eq!(s.rf32(m + mv::DRYTARGET + 4), f32::from(b) * g);
        assert_eq!(s.r8(m + mv::RAMP), 1);
    }
    assert_eq!(s.rf32(mix + mv::SIZE + mv::DRYTARGET), 0.0);
    // No mixer voices: nothing happens.
    s.w8(v + 0x1f, 0);
    s.wf32(mix + 2 * mv::SIZE + mv::DRYTARGET, 5.0);
    sndplatform_setvol(&mut s, 1);
    assert_eq!(s.rf32(mix + 2 * mv::SIZE + mv::DRYTARGET), 5.0);
    // No speakers: no gains, the loop still runs over the voices.
    s.w8(v + 0x1f, 2);
    s.w8(SNDGS + sndgs::NSPEAKERS, 0);
    sndplatform_setvol(&mut s, 1);
    assert_eq!(s.rf32(mix + 2 * mv::SIZE + mv::DRYTARGET), 5.0);
}

#[test]
fn directsound_voice_sets_the_buffer_volume_from_the_table() {
    let (mut s, vt, t, _) = setup();
    s.aq.log = Some(Vec::new());
    let ds = s.alloc(8, "ds out");
    crate::mac::dsound_mac::direct_sound_create(&mut s, 0, ds, 0);
    let d = s.r64(ds);
    let desc = s.alloc(0x30, "desc");
    let wfx = s.alloc(0x14, "wfx");
    s.w64(wfx, 0x562200010001);
    s.w64(wfx + 8, 0x10_0002_0000_ac44);
    s.w64(desc, 0x80b400000030);
    s.w32(desc + 8, 0x8000);
    s.w64(desc + 0x10, wfx);
    let out = s.alloc(8, "buf out");
    assert_eq!(vcall::create_sound_buffer(&mut s, d, desc, out, 0), 0);
    let buf = s.r64(out);
    let node = s.alloc(0x70, "node");
    s.w64(node + 0x58, buf);
    s.w64(t + 2 * dv::SIZE + dv::VOLARG, node);
    let v = vt + 2 * voice::SIZE;
    for vol in [0i8, 1, 64, 127] {
        s.wi8(v + 0x45, vol);
        sndplatform_setvol(&mut s, 2);
        let r = s.alloc(4, "r");
        crate::mac::dsound_mac::IDirectSoundBufferMac::get_volume(&mut s, buf, r);
        assert_eq!(s.ri32(r), i32::from(TAB[vol.wrap::<usize>()]), "vol {vol}");
    }
}
