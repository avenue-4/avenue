use super::*;
use crate::mix::node;
use crate::mix::testutil::snd_with_heap;

#[test]
fn small_helpers() {
    assert_eq!(osswapint16(0x1234), 0x3412);
    assert_eq!([0, 1, 4, 5, 8, 9, 10, 99, 100].map(cheapsqrt), [0, 1, 2, 2, 2, 3, 3, 9, 10]);
    assert_eq!(cheapsqrt(-5), -1);
    // 22050 Hz: 100 ms -> 2205 -> 2207 (prime); tiny delays clamp to 3; 4 -> 5.
    assert_eq!(findprime(22050, 100), 2207);
    assert_eq!(findprime(22050, 0), 3);
    assert_eq!(findprime(1000, 4), 5);
    assert_eq!(findprime(44100, 70), 3089);
    let s = Snd::new();
    // _mapchannel[1][1][0], [1][1][1] (structure of 2 outputs to 2 channels).
    assert_eq!((remap(&s, 2, 2, 1), remap(&s, 2, 2, 2)), (1, 2));
    assert_eq!(remap(&s, 1, 1, 1), 1);
}

/// `_fxdefault` is the driver's preset: 4 blocks in stage 0.
use crate::tables::FXDEFAULT;

#[test]
fn initreverb_blocks_and_restore() {
    let (mut s, _) = snd_with_heap();
    let h = s.alloc_bytes(FXDEFAULT.to_vec(), "fxdefault");
    mix_initreverb(&mut s, 22050, h);
    assert_eq!(s.r8(SNDMIX + sndmix::FXMODE), 2);
    assert_eq!(
        (s.r64(SNDMIX + sndmix::FXINIT), s.r64(SNDMIX + sndmix::FXADD)),
        (smixfx::ADDR_FXINIT, smixfx::ADDR_FXADD)
    );
    assert_eq!((s.ri32(SNDFXNUMMODULES), s.ri32(SNDFXNUMMODULES + 4), s.ri32(SNDFXNUMMODULES + 8)), (4, 0, 0));
    let fb1 = SNDFB + sndfb::SIZE;
    // block 1: 70 ms -> 1543 (prime), gain 64/127, damping 95/127, byte 7 = 250 -> damp 1.
    assert_eq!((s.ri32(fb1 + sndfb::WPOS), s.ri32(fb1 + sndfb::RPOS), s.ri32(fb1 + sndfb::LEN)), (0, 1543, 1543));
    assert_eq!(s.rf32(fb1 + sndfb::G), 64.0 / 127.0);
    assert_eq!(s.rf32(fb1 + sndfb::NEGG), -(64.0f32 / 127.0));
    assert_eq!(s.rf32(fb1 + sndfb::LPFB), 95.0 / 127.0);
    assert_eq!(s.rf32(fb1 + sndfb::LPIN), 1.0 - 95.0f32 / 127.0);
    let line = s.r64(fb1 + sndfb::BUF);
    assert!(line != 0 && s.bytes(line, 1543 * 4).iter().all(|&b| b == 0));
    assert_eq!(s.r64(SNDFB + 4 * sndfb::SIZE + sndfb::BUF), 0, "only 4 blocks");
    assert_eq!(s.ri32(SNDFX + 0xc00), 3000, "fxinit parks the idle counter");
    // A non-zero, non-10 type: blocks but no add hook.
    let mut d = FXDEFAULT;
    d[2] = 3;
    d[4] = 1;
    d[5] = 2;
    let h2 = s.alloc_bytes(d.to_vec(), "t3");
    mix_initreverb(&mut s, 22050, h2);
    assert_eq!((s.r64(SNDMIX + sndmix::FXADD), s.r8(SNDMIX + sndmix::FXMODE)), (0, 2));
    assert_eq!((s.ri32(SNDFXNUMMODULES), s.ri32(SNDFXNUMMODULES + 4)), (1, 2));
    // stage 1 continues with the second record: 70 ms.
    assert_eq!(s.ri32(fb1 + sndfb::LEN), 1543);
    assert!(s.r64(SNDFB + 2 * sndfb::SIZE + sndfb::BUF) != 0 && s.r64(SNDFB + 3 * sndfb::SIZE + sndfb::BUF) == 0);
    mix_restorereverb(&mut s);
    assert_eq!((s.r64(SNDMIX + sndmix::FXINIT), s.r8(SNDMIX + sndmix::FXMODE)), (0, 0));
    assert!((0..11).all(|i| s.r64(SNDFB + i * sndfb::SIZE + sndfb::BUF) == 0));
}

/// A type-10 header for 1 and 2 channels: mono = SOURCE -> AMPLF; stereo = SOURCE -> LPFRC ->
/// SPLIT, out 1 -> ECHO (slot 1), out 2 -> RESON (slot 2).
pub(crate) fn graph_header() -> Vec<u8> {
    let mut h = vec![0u8; 0x38];
    h[2] = 10;
    let be = |h: &mut Vec<u8>, off: usize, v: u32| h[off..off + 4].copy_from_slice(&v.to_be_bytes());
    be(&mut h, 8, 2);
    be(&mut h, 0x20, 1);
    be(&mut h, 12, 5);
    be(&mut h, 0x24, 4);
    // mono modules (4 + 4 bytes) and its connection.
    h.extend([0, 0, 0, 0, 6, 1, 0x00, 0x80]);
    h.extend([0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0]);
    // stereo modules.
    h.extend([0, 0, 0, 0]);
    h.extend([1, 0, 0, 0, 0x0f, 0xa0, 0x01, 0x00]);
    h.extend([9, 0, 0, 0]);
    h.extend([7, 1, 0x00, 0x60, 0x00, 0x40, 0, 0]);
    h.extend([5, 2, 0x03, 0xe8, 0x00, 0x80, 0x00, 0x40]);
    for (a, b, o, i) in [(0u32, 1u32, 1u8, 1u8), (1, 2, 1, 1), (2, 3, 1, 1), (2, 4, 2, 1)] {
        h.extend(a.to_be_bytes());
        h.extend(b.to_be_bytes());
        h.extend([o, i, 0, 0]);
    }
    h.extend([0u8; 256]);
    h
}

#[test]
fn initfx2_picks_the_structure_and_builds_the_graph() {
    let (mut s, _) = snd_with_heap();
    s.w8(SNDMIX + sndmix::NCHANNELS, 2);
    let h = s.alloc_bytes(graph_header(), "hdr");
    mix_initreverb(&mut s, 22050, h);
    assert_eq!(s.r8(SNDMIX + sndmix::FXMODE), 1);
    assert_eq!(s.r64(SNDMIX + sndmix::FXADD), smixfx::ADDR_MODLAPIFXADD);
    assert_eq!((s.ri32(VALIDSTRUCTOUTPUTS), s.ri32(LASTOUTPUTCHANNELS), s.ri32(SNDMIXFXV2INITED)), (2, 2, 1));
    assert_eq!(s.r64(MODLIST), h + 0x38 + 8 + 12);
    assert_eq!(s.r64(CONLIST), h + 0x38 + 8 + 12 + 32);
    assert_eq!((s.r64(PLISTHEAD), s.r64(PCONHEAD), s.r64(PHEADERINFO)), (s.r64(MODLIST), s.r64(CONLIST), FILEHEAD));
    let list = s.r64(PFILTERLIST);
    let n: Vec<SndPtr> = (0..5).map(|i| s.r64(list + 8 * i)).collect();
    assert_eq!(s.r64(n[1]), sflpf::ADDR_LPFRC);
    assert_eq!(s.r64(n[2]), sfsplit::ADDR_SPLITTER);
    assert_eq!(s.r64(n[3]), sfecho::ADDR_ECHO);
    assert_eq!(s.r64(n[4]), sfreson::ADDR_RESON);
    let ph = s.r64(PHEAD);
    assert_eq!((s.r64(ph), s.r64(ph + 8), s.r64(ph + 16)), (0, n[3], n[4]));
    assert_eq!(
        (s.r64(n[1] + node::IN1), s.r64(n[2] + node::IN1), s.r64(n[3] + node::IN1), s.r64(n[4] + node::IN1)),
        (n[0], n[1], n[2], n[2])
    );
    assert_eq!((s.r64(n[2] + node::OUT1), s.r64(n[2] + node::OUT2), s.r8(n[4] + node::PORT)), (n[3], n[4], 2));
    // restore frees it all.
    mix_restorereverb(&mut s);
    assert_eq!(
        (s.r64(PFILTERLIST), s.r64(PHEAD), s.r64(MODLIST), s.r64(CONLIST), s.ri32(SNDMIXFXV2INITED)),
        (0, 0, 0, 0, 0)
    );
    // Mono, or stereo with no stereo structure: the mono one.
    let mut g = graph_header();
    g[12..16].copy_from_slice(&[0; 4]);
    let h2 = s.alloc_bytes(g, "hdr2");
    mix_initreverb(&mut s, 22050, h2);
    assert_eq!(s.ri32(VALIDSTRUCTOUTPUTS), 1);
    assert_eq!(s.r64(MODLIST), h2 + 0x38);
    let list = s.r64(PFILTERLIST);
    let amp = s.r64(list + 8);
    assert_eq!(s.r64(amp), sfamplf::ADDR_AMPLF);
    assert_eq!(s.r64(amp + node::IN1), s.r64(list));
    // remap(1, 2, 1) = _mapchannel[0][1][0] = 1.
    assert_eq!(s.r64(s.r64(PHEAD) + 8), amp);
}
