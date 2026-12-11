use super::*;
use crate::mem::IMAGE_BASE;
use crate::test_util::*;

#[test]
fn slot_by_codec_and_source() {
    let mut s = snd_mixer();
    heap(&mut s);
    super::super::sinit8::mixi_initunpack8(&mut s);
    super::super::sinitut::mixi_initunpackmt(&mut s);
    let gf = s.alloc(8, "gf");
    let data = s.alloc_bytes(vec![0; 64], "d");
    // codec 9 from memory: slot 0 (unpackf), 8-bit.
    let n = sndi_unpackallinit(&mut s, data, 9, 0, 0, 0, 16, 0, gf);
    assert_ne!(n, 0);
    assert_eq!(s.r64(n), super::super::supf::UNPACKF);
    assert_eq!(s.ri32(n + 0x48), 0, "8-bit");
    assert_eq!(s.ri32(n + 0x44), 16);
    assert_eq!(s.r64(gf), super::super::supf::UNPACKFGETFRAME);
    // codec 0 (default) from memory: slot 0 as 16-bit.
    let n = sndi_unpackallinit(&mut s, data, 0, 0, 0, 0, 16, 0, gf);
    assert_eq!(s.ri32(n + 0x48), 1);
    // arg4 > 0 would pick slot 1, the looped unpacker the game never reaches.
    assert_eq!(s.r64(SNDMIX + sndmix::UNPACKINIT + 8), IMAGE_BASE + 0x8f_4390);
    // codec 4 streamed: slot 11 (unpackmtpf); 10 (XA) has no init: 0.
    player(&mut s, &[]);
    s.w64(gf, 0x55);
    let n = sndi_unpackallinit(&mut s, 0, 4, 0, 0, 0, 0, 0, gf);
    assert_eq!(s.r64(n), super::super::supmutpf::UNPACKMTPF);
    assert_eq!(s.r64(gf), 0, "the mtpf init leaves the query null");
    assert_eq!(sndi_unpackallinit(&mut s, 0, 10, 0, 0, 0, 0, 0, gf), 0);
    // 64 has slot 23, empty.
    assert_eq!(sndi_unpackallinit(&mut s, data, 64, 0, 0, 0, 0, 0, gf), 0);
}
