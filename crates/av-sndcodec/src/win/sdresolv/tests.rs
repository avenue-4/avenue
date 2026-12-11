use super::*;
use crate::globals::{SNDDRV, SNDDS, SNDGS, snddrv, sndgs};
use crate::mac::dsound_mac::direct_sound_create;
use framework::cast::*;

fn patch(s: &mut Snd, chans: i8) -> (SndPtr, SndPtr) {
    let bank = s.alloc(0x200, "bank");
    let h = s.alloc(0xe0, "hdr");
    s.wi8(h + 3, chans);
    s.wi32(h + 0x90, 0x40);
    s.w64(h + 0xd8, 0xabcd);
    (h, bank)
}

fn table(s: &mut Snd) -> SndPtr {
    let t = s.alloc(64, "timbres");
    s.w64(SNDDRV + snddrv::TIMBRES, t);
    s.w16(SNDDRV + snddrv::NTIMBRES, 4);
    t
}

fn modes(s: &mut Snd, m: &[u16]) {
    s.w8(SNDGS + sndgs::NRENDERMODES, m.len().trunc::<u8>());
    for (i, v) in m.iter().enumerate() {
        s.w16(SNDGS + sndgs::RENDERMODES + 2 * i as u64, *v);
    }
}

#[test]
fn resolve_adds_hardware_timbres_only_for_mono_hardware_modes() {
    let mut s = Snd::new();
    let t = table(&mut s);
    let (h, bank) = patch(&mut s, 1);
    // Software mode only: nothing.
    modes(&mut s, &[0x24]);
    assert_eq!(sndplatform_resolvetimbre(&mut s, h, bank), 8);
    assert_eq!(s.r64(t), 0);
    // A hardware mode, no device: the slot cannot be made, the entry is taken and released.
    modes(&mut s, &[0x24, 0x91]);
    assert_eq!(sndplatform_resolvetimbre(&mut s, h, bank), 8);
    assert_eq!((s.r64(t), s.ri32(t + 8)), (0, 0));
    // A stereo patch never takes an entry (the mode with bit 7 is not even valid for it).
    let (h2, bank2) = patch(&mut s, 2);
    s.w64(t, 0x1111);
    modes(&mut s, &[0x11]);
    assert_eq!(sndplatform_resolvetimbre(&mut s, h2, bank2), 8);
    assert_eq!(s.r64(t + 16), 0);
    // No valid mode at all.
    modes(&mut s, &[]);
    assert_eq!(sndplatform_resolvetimbre(&mut s, h, bank), 8);
}

#[test]
fn resolve_with_a_device_faults_in_convertsample_as_the_original() {
    let mut s = crate::test_util::snd_mixer();
    crate::test_util::heap(&mut s);
    s.aq.log = Some(Vec::new());
    table(&mut s);
    direct_sound_create(&mut s, 0, SNDDS, 0);
    let (h, bank) = patch(&mut s, 1);
    s.w8(h + 0x13, 8);
    s.w16(h + 0x7a, 22050);
    s.wi32(h + 0x7c, 64);
    modes(&mut s, &[0x91]);
    let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sndplatform_resolvetimbre(&mut s, h, bank)))
        .err()
        .unwrap();
    assert!(crate::panic_text(&*e).contains("at 0x0"));
    assert_eq!(s.r64(SNDDS + 0x70 + 0x20), bank + 0x40, "slot 1 holds the sample (bank + offset)");
}

#[test]
fn remove_releases_the_slot() {
    let mut s = Snd::new();
    let t = table(&mut s);
    let (h, _) = patch(&mut s, 1);
    assert_eq!(sndplatform_removetimbre(&mut s, h), 0, "no entry");
    s.w64(t + 16, 0xabcd);
    assert_eq!(sndplatform_removetimbre(&mut s, h), 0, "an entry without a slot stays");
    assert_eq!(s.r64(t + 16), 0xabcd);
    s.wi32(t + 16 + 8, 5);
    s.w64(SNDDS + 0x70 + 5 * 0x20, 0x999);
    assert_eq!(sndplatform_removetimbre(&mut s, h), 0);
    assert_eq!(s.r64(t + 16), 0, "entry removed");
    assert_eq!(s.r64(SNDDS + 0x70 + 5 * 0x20), 0, "slot freed (no device: no Release)");
}
