use super::*;
use crate::dispatch::MIX_ADD;
use crate::mem::Mem;
use crate::mix::testutil::{floats, read_floats};
use std::cell::RefCell;

thread_local! { static LOG: RefCell<Vec<(i32, SndPtr, SndPtr, f32)>> = const { RefCell::new(Vec::new()) }; }
fn rec(_: &mut Mem, n: i32, src: SndPtr, dst: SndPtr, g: f32) {
    LOG.with(|l| l.borrow_mut().push((n, src, dst, g)));
}
fn log() -> Vec<(i32, SndPtr, SndPtr, f32)> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// A mixer with `ch` buses (fake addresses) and the recording accumulate hook.
fn mixer(ch: u8) -> Snd {
    MIX_ADD.register(0x7400_0001, rec);
    let mut s = Snd::new();
    s.w8(SNDMIX + sndmix::NCHANNELS, ch);
    s.w64(SNDMIX + sndmix::MIXFN, 0x7400_0001);
    for i in 0..4 {
        s.w64(SNDMIX + sndmix::BUS + 8 * i, 0xb000 + i);
    }
    log();
    s
}

#[test]
fn fxinit_counter_clear_and_source_index() {
    let mut s = mixer(2);
    s.memset(SNDFX, 0x11, 0xc04);
    let h = s.alloc(8, "hdr");
    sndmixi_fxinit(&mut s, h);
    assert_eq!(s.ri32(FXIDLE), 3000);
    assert!(s.bytes(SNDFX, 0x400).iter().all(|&b| b == 0));
    assert_eq!(s.r8(SNDFX + 0x400), 0x11, "only 256 floats");
    // type 10: the SOURCE first -> 0.
    s.w8(h + 2, 10);
    let l = s.alloc_bytes(vec![0, 0, 0, 0, 6, 0, 0, 0], "mods");
    s.w64(PLISTHEAD, l);
    s.wi32(FXFILTERINDEX, 9);
    sndmixi_fxinit(&mut s, h);
    assert_eq!(s.ri32(FXFILTERINDEX), 0);
    // the stride bug: an AMPLF (size 4) first steps 80 bytes, not 4.
    // (then an LPFRC, size 8, at 80 steps 160 more to the 0 at 240).
    let mut m = vec![0u8; 300];
    m[0] = 6;
    m[80] = 1;
    m[240 - 160 + 4] = 9;
    let l = s.alloc_bytes(m, "mods2");
    s.w64(PLISTHEAD, l);
    sndmixi_fxinit(&mut s, h);
    assert_eq!(s.ri32(FXFILTERINDEX), 2);
}

fn reverb(s: &mut Snd, counts: [i32; 3]) {
    let mut k = 0u64;
    for (st, &c) in counts.iter().enumerate() {
        s.wi32(SNDFXNUMMODULES + 4 * st as u64, c);
        for _ in 0..c {
            let fb = SNDFB + k * sndfb::SIZE;
            let line = floats(s, &[0.0; 7], "line");
            s.w64(fb + sndfb::BUF, line);
            s.wi32(fb + sndfb::LEN, 7);
            s.wi32(fb + sndfb::RPOS, 7);
            s.wf32(fb + sndfb::G, 0.5);
            s.wf32(fb + sndfb::NEGG, -0.5);
            s.wf32(fb + sndfb::LPIN, 1.0);
            k += 1;
        }
    }
}

#[test]
fn fxadd_idle_counter_and_block_splitting() {
    let mut s = mixer(2);
    reverb(&mut s, [1, 0, 0]);
    s.wi32(FXIDLE, 2999);
    sndmixi_fxadd(&mut s, 10);
    assert_eq!(s.ri32(FXIDLE), 3000);
    assert!(log().is_empty(), "idle: nothing runs");
    s.wi32(FXIDLE, 2998);
    let v: Vec<f32> = (1..=10).map(framework::cast::ToFloat::to_f32_lossy).collect();
    let src = floats(&mut s, &v, "v");
    s.memcpy(SNDFX, src, 40);
    sndmixi_fxadd(&mut s, 10);
    // 10 frames over a 7-frame line: pieces of 7 (write pos reset from 0 to 7) and 3.
    assert_eq!((s.ri32(SNDFB + sndfb::WPOS), s.ri32(SNDFB + sndfb::RPOS)), (4, 4));
    // Stage 0 ran in place, then both channels took `_sndfx` (no stage 1/2 blocks) before the
    // bus was cleared.
    assert_eq!(log(), vec![(10, SNDFX, 0xb000, 1.0), (10, SNDFX, 0xb001, 1.0)]);
    assert!(s.bytes(SNDFX, 40).iter().all(|&b| b == 0));
    // The same run by hand: block of 7 then 3 from the reset positions.
    let mut t = mixer(2);
    reverb(&mut t, [1, 0, 0]);
    let io = floats(&mut t, &v, "io");
    t.wi32(SNDFB + sndfb::WPOS, 7);
    sfxrev::mixi_reverbblock(&mut t, SNDFB, 7, io, io);
    t.wi32(SNDFB + sndfb::WPOS, 7);
    t.wi32(SNDFB + sndfb::RPOS, 7);
    sfxrev::mixi_reverbblock(&mut t, SNDFB, 3, io + 28, io + 28);
    let line = |m: &Snd| read_floats(m, m.r64(SNDFB + sndfb::BUF), 7);
    assert_eq!(line(&s), line(&t));
    assert_eq!(s.rf32(SNDFB + sndfb::LP), t.rf32(SNDFB + sndfb::LP));
}

#[test]
fn fxadd_stage_buffers_and_channel_sources() {
    let mut s = mixer(4);
    reverb(&mut s, [0, 2, 1]);
    s.wi32(FXIDLE, 0);
    sndmixi_fxadd(&mut s, 4);
    // Stage 1 block 0 writes to SNDFX + 0x400 from SNDFX, and block 1 is updated in place there;
    // stage 2 block 2 writes from SNDFX into SNDFX + 0x800: each line gets its first 4 cells
    // written.
    for k in 0..3 {
        assert_eq!(s.ri32(SNDFB + k * sndfb::SIZE + sndfb::WPOS), 3, "block {k}");
    }
    // odd channels: SNDFX + 0x800 (stage 1 has blocks); even: SNDFX + 0x400 (stage 2 has blocks).
    let l: Vec<SndPtr> = log().iter().map(|e| e.1).collect();
    assert_eq!(l, vec![SNDFX + 0x400, SNDFX + 0x800, SNDFX + 0x400, SNDFX + 0x800]);
    reverb(&mut s, [1, 0, 0]);
    s.wi32(SNDFXNUMMODULES + 4, 0);
    s.wi32(SNDFXNUMMODULES + 8, 0);
    s.w8(SNDMIX + sndmix::NCHANNELS, 6);
    for i in 4..6 {
        s.w64(SNDMIX + sndmix::BUS + 8 * i, 0xb000 + i);
    }
    sndmixi_fxadd(&mut s, 0);
    let l: Vec<SndPtr> = log().iter().map(|e| e.2).collect();
    assert_eq!(l, vec![0xb000, 0xb001, 0xb002, 0xb003, 0xb004], "channel 5 skipped");
}

#[test]
fn modlapifxadd_renders_each_output_and_its_copies() {
    let (mut s, _) = crate::mix::testutil::snd_with_heap();
    MIX_ADD.register(0x7400_0001, rec);
    s.w8(SNDMIX + sndmix::NCHANNELS, 2);
    s.w64(SNDMIX + sndmix::MIXFN, 0x7400_0001);
    for i in 0..2 {
        s.w64(SNDMIX + sndmix::BUS + 8 * i, 0xb000 + i);
    }
    let a = s.alloc(64, "a");
    let b = s.alloc(64, "b");
    s.w64(SNDMIX + sndmix::SCRATCHA, a);
    s.w64(SNDMIX + sndmix::SCRATCHB, b);
    let h = s.alloc_bytes(crate::mix::sfxrevc::tests::graph_header(), "hdr");
    crate::mix::sfxrevc::mix_initreverb(&mut s, 22050, h);
    log();
    // The type-10 init does not call fxinit: the counter is the caller's.
    s.wi32(FXIDLE, 2999);
    sndmixi_modlapifxadd(&mut s, 4);
    assert_eq!(log(), [] as [(i32, u64, u64, f32); 0]);
    assert_eq!(s.ri32(FXIDLE), 3000);
    s.wi32(FXIDLE, 0);
    for i in 0..4 {
        s.wf32(SNDFX + 4 * i, 1000.0 * (i + 1).to_f32_lossy());
    }
    sndmixi_modlapifxadd(&mut s, 4);
    let src = s.r64(s.r64(PFILTERLIST));
    assert_eq!(s.r64(src + 0x38), SNDFX + 16, "the SOURCE read 4 frames of _sndfx");
    let l = log();
    // _tablecopyto[1][1][ch] lists no extra channel for 2 outputs on 2 channels.
    assert_eq!(l.iter().map(|e| (e.1, e.2)).collect::<Vec<_>>(), vec![(b, 0xb000), (b, 0xb001)]);
    assert!(s.bytes(SNDFX, 16).iter().all(|&x| x == 0));
    assert_eq!(s.ri32(FXIDLE), 1);
    // A copy entry (this instance's table patched): channel 0's output also goes to channel 0
    // again, then channel 1 renders its own.
    let e = TABLECOPYTO + 2 * 216 + 2 * 36 - 0xfc;
    assert_eq!((s.ri8(e), s.ri8(e + 1)), (-1, -1));
    s.wi8(e, 0);
    sndmixi_modlapifxadd(&mut s, 4);
    assert_eq!(log().iter().map(|e| e.2).collect::<Vec<_>>(), vec![0xb000, 0xb000, 0xb001]);
    // Channel 0 copied to 1: channel 1 counts as fed and is not rendered.
    s.wi8(e, 1);
    sndmixi_modlapifxadd(&mut s, 4);
    assert_eq!(log().iter().map(|e| e.2).collect::<Vec<_>>(), vec![0xb000, 0xb001]);
}
