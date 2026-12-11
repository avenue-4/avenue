use super::*;
use crate::mix::testutil::{floats, read_floats};

const UPSTREAM: u64 = 0x7500_1101;
/// Writes `n` floats `k, k+1, ..` (k = the stored f32 value, then advanced) into its output;
/// returns the stored i32 when non-zero, else `n`.
fn ramp(s: &mut Snd, nd: SndPtr, n: u32, _a: SndPtr, out: SndPtr, _p: i32) -> u32 {
    let k = s.rf32(nd + 0x38);
    for i in 0..u64::from(n) {
        s.wf32(out + 4 * i, k + i.to_f32_lossy());
    }
    s.wf32(nd + 0x38, k + n.to_f32_lossy());
    let r = s.ri32(nd + 0x40);
    if r != 0 { r.cast_unsigned() } else { n }
}

fn rsf(s: &mut Snd, cubic: i32, pitch: i32) -> (SndPtr, SndPtr) {
    crate::dispatch::FILTER.register(UPSTREAM, ramp);
    let st = s.alloc(0x60, "rsf");
    sfilter_rsfinit(s, st, 0, cubic);
    sfilter_rsfsetpitch(s, st, pitch);
    let up = s.alloc(0x48, "up");
    s.w64(up, UPSTREAM);
    s.w64(st + node::IN1, up);
    (st, up)
}

#[test]
fn init_picks_the_core() {
    let mut s = Snd::new();
    let st = s.alloc_bytes(vec![0xcc; 0x60], "st");
    sfilter_rsfinit(&mut s, st, 0, 0);
    assert_eq!((s.r64(st), s.r64(st + 8), s.r64(st + CORE), s.r32(st + PRIMED)), (ADDR_RSF, 0, ADDR_RSFLC, 0));
    assert!(s.bytes(st + HIST, 16).iter().all(|&b| b == 0));
    for (cpu, core) in [(0u8, ADDR_RSFCC), (2, ADDR_RSFCSSE), (6, ADDR_RSFCSSE), (4, ADDR_RSFC3DN)] {
        sfilter_rsfinit(&mut s, st, cpu, 1);
        assert_eq!((s.r64(st + CORE), s.ri16(st + TAPS)), (core, 1));
    }
    sfilter_rsfsetpitch(&mut s, st, 0x18000);
    assert_eq!(s.r32(st + PITCH), 0x18000);
}

#[test]
fn unity_pitch_passes_through_with_history() {
    let mut s = Snd::new();
    let (st, _) = rsf(&mut s, 0, 0x1_0000);
    let (a, b) = (s.alloc(4096, "a"), s.alloc(4096, "b"));
    assert_eq!(sfilter_rsf(&mut s, st, 8, a, b, 0), 8);
    // First call: n + 4 frames straight into b.
    assert_eq!(read_floats(&s, b, 12), (0..12).map(framework::cast::ToFloat::to_f32_lossy).collect::<Vec<_>>());
    assert_eq!(read_floats(&s, st + HIST, 4), vec![8.0, 9.0, 10.0, 11.0]);
    assert_eq!(sfilter_rsf(&mut s, st, 8, a, b, 0), 8);
    assert_eq!(read_floats(&s, b, 12), (8..20).map(framework::cast::ToFloat::to_f32_lossy).collect::<Vec<_>>());
}

#[test]
fn unity_pitch_with_fewer_than_4_frames_faults() {
    let mut s = Snd::new();
    let (st, _) = rsf(&mut s, 0, 0x1_0000);
    let (a, b) = (s.alloc(4096, "a"), s.alloc(4096, "b"));
    assert_eq!(sfilter_rsf(&mut s, st, 8, a, b, 0), 8);
    let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sfilter_rsf(&mut s, st, 1, a, b, 0)));
    assert!(e.is_err());
}

#[test]
fn linear_core_interpolates_at_half_pitch() {
    let mut s = Snd::new();
    let (st, _) = rsf(&mut s, 0, 0x8000);
    let (a, b) = (s.alloc(4096, "a"), s.alloc(4096, "b"));
    assert_eq!(sfilter_rsf(&mut s, st, 8, a, b, 0), 8);
    // 4 + 4 input frames 0..8, output steps by 0.5 (K = 1.5258e-5, not 1/65536).
    let k = f32::from_bits(0x377ffc9c);
    let want: Vec<f32> = (0..8)
        .map(|i| {
            let f = ((i & 1) * 0x8000).to_f32_lossy() * k;
            (((i / 2 + 1).to_f32_lossy() - (i / 2).to_f32_lossy()) * f) + (i / 2).to_f32_lossy()
        })
        .collect();
    assert_eq!(read_floats(&s, b, 8), want);
    assert_eq!(s.r32(st + FRAC), 0);
    assert_eq!(read_floats(&s, st + HIST, 4), vec![4.0, 5.0, 6.0, 7.0]);
    // An upstream answer of 0 ends the stream.
    let up = s.r64(st + node::IN1);
    s.wi32(up + 0x40, 0);
    let none = floats(&mut s, &[0.0], "x");
    let _ = none;
    s.w64(up, UPSTREAM);
    s.wi32(up + 0x40, 0);
    crate::dispatch::FILTER.register(0x7500_1102, |_, _, _, _, _, _| 0);
    s.w64(up, 0x7500_1102);
    assert_eq!(sfilter_rsf(&mut s, st, 8, a, b, 0), 0);
    assert!(s.bytes(st + HIST, 16).iter().all(|&x| x == 0));
}

#[test]
fn cubic_core_reads_before_its_source_as_the_original() {
    // The cubic core reads `src[index - 1]` with a 32-bit index: at index 0 (where
    // SFILTER_rsf always starts it) that is `src + 4 * 0xffffffff`, which faults.
    let mut s = Snd::new();
    let (st, _) = rsf(&mut s, 1, 0x4000);
    let (a, b) = (s.alloc(4096, "a"), s.alloc(4096, "b"));
    let e =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sfilter_rsf(&mut s, st, 16, a, b, 0))).err().unwrap();
    let msg = crate::panic_text(&*e);
    assert!(msg.contains(&format!("{:#x}", (a + 4).wrapping_add(4 * 0xffff_ffffu64))), "{msg}");
    // On its own, from index 1, it interpolates a ramp exactly between the inner taps.
    let src = floats(&mut s, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0], "ramp");
    let ip = s.alloc(8, "ip");
    s.w32(ip, 1);
    s.w32(ip + 4, 0x8000 << 16);
    crate::mix::scrsfc::rsfcc(&mut s, 4, src, b, ip, ip + 4, 0, 0x4000 << 16);
    let k = f32::from_bits(0x377ffc9c);
    let out = read_floats(&s, b, 4);
    assert!((out[0] - (1.0 + 0x8000_i32.to_f32_lossy() * k)).abs() < 1e-6, "{out:?}");
    assert_eq!((s.r32(ip), s.r32(ip + 4) >> 16), (2, 0x4000 * 4 + 0x8000 - 0x1_0000));
}
