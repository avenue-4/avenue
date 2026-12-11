use super::*;

fn setup(tags: &[u8]) -> (Mem, SndPtr, SndPtr, SndPtr) {
    let mut m = Mem::new();
    crate::globals::map_globals(&mut m);
    let mut b = tags.to_vec();
    b.extend([0u8; 16]);
    let buf = m.alloc_bytes(b, "tags");
    let hdr = m.alloc_bytes(vec![0xcc; ipatch::SIZE.wrap::<usize>()], "hdr");
    let cur = m.alloc(8, "cursor");
    m.w64(cur, buf);
    (m, buf, hdr, cur)
}

#[test]
fn defaults_of_an_empty_timbre() {
    let (mut m, buf, hdr, cur) = setup(&[0xff]);
    m.w8(SNDGS + sndgs::NSPEAKERS, 1);
    m.w16(SNDGS + 0x2c8 + 8, 0x1234); // the 1-channel azimuth row (sndgs+0x2c8 + 8n)
    assert_eq!(sndi_parsetimbre(&mut m, cur, hdr), 0);
    assert_eq!(m.r64(cur), buf); // the end tag is not consumed
    assert_eq!(m.r64(hdr + ipatch::KEY), buf);
    assert_eq!(m.bytes(hdr + 8, 4), &[0, 0x7f, 0, 0x7f]);
    assert_eq!(
        (m.r8(hdr + 0xd), m.r8(hdr + 0xe), m.r8(hdr + 0xf), m.r8(hdr + 0x11), m.r8(hdr + 0x14)),
        (0x3c, 0xff, 1, 0x40, 0x7f)
    );
    assert_eq!(m.r64(hdr + ipatch::ENVELOPE), SNDDEFAULTENVELOPE);
    assert_eq!((m.r8(hdr + 3), m.r16(hdr + 0x7a), m.ri32(hdr + 0x80), m.ri32(hdr + 0x84)), (1, 22050, -1, -1));
    assert_eq!((m.r8(hdr + 0x13), m.ri32(hdr + 0xa0), m.r8(hdr + 0x1a), m.r8(hdr + 0x1f)), (10, -1, 0x7f, 1));
    assert_eq!(m.r16(hdr + ipatch::CHANAZ), 0x1234);
    assert_eq!(m.r16(hdr + ipatch::RENDER), 0);
    assert!(m.bytes(hdr + 0xa8, 0x28).iter().all(|&b| b == 0));
    assert_eq!(m.r8(hdr + ipatch::NUSERDATA), 0);
}

#[test]
fn tags_user_data_and_two_timbres() {
    let tags = [
        0x01, 0x01, 0x05, // tag 1 (velocity low) = 5
        0x14, 0x02, 0xaa, 0xbb, // user data 1
        0x14, 0x01, 0xcc, // user data 2
        0x98, 0x02, 0x01, 0x02, // tag 152: (data, u16 length) at +0xa8 / +0xc8
        0x82, 0x01, 0x02, // tag 130: 2 channels
        0xa1, 0x01, 0xc1, // tag 161 [b33] flags 0xc1: render 0x21 | 0x40
        0xfe, // end of timbre 1
        0x01, 0x01, 0x07, 0x8c, 0x01, 0x05, 0xa1, 0x01, 0x03, 0xff, // timbre 2: render 5 kept
    ];
    let (mut m, buf, hdr, cur) = setup(&tags);
    m.w8(SNDGS + sndgs::NSPEAKERS, 2);
    m.w16(SNDGS + 0x2c8 + 16, 0x10);
    m.w16(SNDGS + 0x2c8 + 18, 0x20);
    assert_eq!(sndi_parsetimbre(&mut m, cur, hdr), 1);
    assert_eq!(m.r64(cur), buf + 21);
    assert_eq!(m.r8(hdr + 8), 5);
    assert_eq!(m.r8(hdr + ipatch::NUSERDATA), 2);
    assert_eq!((m.r64(hdr + 0x48), m.r32(hdr + 0x68), m.r64(hdr + 0x50), m.r32(hdr + 0x6c)), (buf + 5, 2, buf + 9, 1));
    assert_eq!((m.r64(hdr + 0xa8), m.r16(hdr + 0xc8)), (buf + 12, 2));
    assert_eq!(m.r8(hdr + 3), 2);
    assert_eq!((m.r16(hdr + 0xd0), m.r16(hdr + 0xd2)), (0x10, 0x20)); // 2 speakers, 2 channels: no offsets
    assert_eq!(m.r16(hdr + ipatch::RENDER), 0x61);
    assert_eq!(sndi_parsetimbre(&mut m, cur, hdr), 0);
    assert_eq!(m.r64(hdr + ipatch::KEY), buf + 21);
    assert_eq!((m.r8(hdr + 8), m.r8(hdr + ipatch::NUSERDATA)), (7, 0));
    assert_eq!(m.r16(hdr + ipatch::RENDER), 5); // [b12] given: the flags do not apply
}
