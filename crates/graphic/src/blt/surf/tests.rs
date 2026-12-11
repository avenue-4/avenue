use super::*;

/// The steps of a walk that touch the surface, by brute force.
fn brute(start: i64, step: i64, n: u64, size: i64, len: i64) -> Vec<u64> {
    (0..n)
        .filter(|&k| {
            let off = i128::from(start) + i128::from(k) * i128::from(step);
            off + i128::from(size) > 0 && off < i128::from(len)
        })
        .collect()
}

#[test]
fn progression_in_finds_exactly_the_touching_steps() {
    let mut seed = 99u32;
    let mut rnd = |n: i64| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((u64::from(seed) * (2 * n + 1).cast_unsigned()) >> 32).cast_signed() - n
    };
    for _ in 0..20000 {
        let start = rnd(300);
        let step = rnd(9);
        let n = rnd(60).unsigned_abs();
        let size = 1 + rnd(4).abs();
        let len = rnd(200).abs();
        let want = brute(start, step, n, size, len);
        let (lo, hi) = progression_in(start, step, n, size, len);
        let got: Vec<u64> = (lo..hi).collect();
        assert_eq!(got, want, "start={start} step={step} n={n} size={size} len={len}");
    }
}

#[test]
fn accesses_straddling_the_end_keep_the_bytes_inside() {
    let mut mem = [0xaau8; 6];
    let s = Surf { base: mem.as_mut_ptr(), len: 5 };
    assert_eq!(s.get16(4), 0x00aa);
    assert_eq!(s.get32(-2), 0xaaaa_0000);
    s.put16(4, 0x1234);
    s.put32(-1, 0x5566_7788);
    s.zero(3, 100);
    assert_eq!(mem, [0x77, 0x66, 0x55, 0, 0, 0xaa]);
}
