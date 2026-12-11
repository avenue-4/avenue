use super::*;

#[test]
fn test_lcg_deterministic() {
    let mut rng1 = Random::new(42);
    let mut rng2 = Random::new(42);
    for _ in 0..100 {
        assert_eq!(rng1.random_uint32_uniform(1000), rng2.random_uint32_uniform(1000));
    }
}

#[test]
fn test_mt_deterministic() {
    let mut rng1 = RandomSuper::new(42);
    let mut rng2 = RandomSuper::new(42);
    for _ in 0..1000 {
        assert_eq!(rng1.random_uint32_uniform_raw(), rng2.random_uint32_uniform_raw());
    }
}

#[test]
fn test_range_bounds() {
    let mut rng = Random::new(12345);
    for _ in 0..10000 {
        let v = rng.random_sint32_range_uniform(10, 20);
        assert!((10..20).contains(&v));
    }
}

#[test]
fn lcg_seed_42_draws() {
    let mut rng = Random::new(42);
    let v: Vec<u32> = (0..3).map(|_| rng.random_uint32_uniform(100)).collect();
    assert_eq!(v, vec![0, 68, 58]);
}

fn burn_cpu_until_clock_moves(micros: u64) {
    let start = c_clock();
    let mut x = 0u64;
    while c_clock().wrapping_sub(start) < micros {
        for i in 0..1000u64 {
            x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i));
        }
    }
    std::hint::black_box(x);
}

/// `Seed(-1)` uses `time(0) ^ (clock() << 16 | clock())` as the seed. With the real CPU clock, two generators seeded in the same second, with work in between, start from different states. With the old `Instant::now().elapsed()` (about 0), both seeds were just `time(0)`.
#[test]
fn seed_minus_one_differs_within_the_same_second() {
    for _ in 0..5 {
        let t0 = c_time();
        let a = Random::new(u32::MAX);
        burn_cpu_until_clock_moves(2_000);
        let b = Random::new(u32::MAX);
        if c_time() != t0 {
            continue; // crossed a second boundary, try again
        }
        assert_ne!(a.state_a, b.state_a, "same second, different clock(): seeds must differ");
        assert_ne!(a.state_a, t0, "the seed is not plain time(0)");
        assert_eq!(a.state_a, a.state_b);
        return;
    }
    panic!("never stayed within one second");
}

/// The seed formula itself, with `clock()` read once: (c << 16 | c) ^ time.
#[test]
fn time_clock_seed_formula() {
    let t = c_time();
    let before = clock_int();
    let s = time_clock_seed();
    let after = clock_int();
    let ok = (before..=after).any(|c| s == t ^ (c << 16 | c));
    assert!(ok, "seed {s:#x} not time ^ (clock << 16 | clock) for clock in {before}..={after}");
}

/// `if (f4 == 0) f4 = clock();` before each double draw (`RandomDoubleUniform`
/// L77-80, `RandomDoubleRangeUniform` L42-45, `RandomDoubleGaussian` L105-126,
/// `RandomDoubleRangeGaussianFast` L156-178). Seed(0) leaves f4 = 0, so the
/// first draw takes `clock()` and the result is not the 0.5 that f4 = 0
/// would give; the LCG state (f0) is untouched.
#[test]
fn zero_state_b_reseeds_from_clock() {
    let mut r = Random::new(0);
    burn_cpu_until_clock_moves(1);
    let before = clock_int();
    let v = r.random_double_uniform();
    let after = clock_int();
    assert_ne!(v, 0.5);
    assert_eq!(r.state_a, 0);
    let ok = (before..=after).any(|c| r.state_b == c.wrapping_mul(663608941));
    assert!(ok, "state_b must be clock() * 663608941");

    for draw in [
        |r: &mut Random| r.random_double_range_uniform(-3.0, 7.0),
        |r: &mut Random| r.random_double_gaussian(),
        |r: &mut Random| r.random_double_range_gaussian_fast(1.0, 4.0),
        |r: &mut Random| r.random_double_range_gaussian(10.0, 20.0),
    ] {
        let mut r = Random::new(0);
        let v = draw(&mut r);
        assert!(v.is_finite());
        assert_ne!(r.state_b, 0, "the draw reseeded f4 from clock()");
    }
}

/// The gaussian loops only meet f4 == 0 when it started at 0: 663608941 is
/// odd, so f4 * 663608941 == 0 implies f4 == 0. That is why the per-draw
/// check of `step_b` covers the mid-loop `if (v8 == 0) clock()` of L113-118.
#[test]
fn state_b_multiplier_is_invertible() {
    assert_eq!(0x278d_de6d_u32 & 1, 1);
}

/// The static generator is seeded at startup with `time ^ (clock << 16 | clock)`, stored in both state words, with the gaussian flag cleared.
#[test]
fn static_generator_is_seeded_like_the_initializer() {
    let g = static_random_generator().lock().unwrap();
    assert_eq!(g.state_a, g.state_b);
    assert_eq!(g.gaussian_cached, 0);
}

/// The range gaussian multiplies by `0.16666666666666666` rather than dividing by 6, and the two round differently.
#[test]
fn range_gaussian_multiplies_by_one_sixth() {
    let mut a = Random::new(42);
    let mut b = Random::new(42);
    for _ in 0..1000 {
        let v = a.random_double_range_gaussian(10.0, 20.0);
        let g = b.random_double_gaussian() + 3.0;
        let c = if g >= 6.0 { 5.9999 } else { g };
        let c = if 0.0 > c { 0.0 } else { c };
        assert_eq!(v.to_bits(), (10.0 + c * 0.16666666666666666 * 10.0).to_bits());
    }
    // 5.0 / 6.0 != 5.0 * 0.16666666666666666 in f64: the difference is real.
    assert_ne!((5.0f64 / 6.0).to_bits(), (5.0f64 * 0.16666666666666666).to_bits());
}

// Values the generators produce with time = 1000000000 and clock = 12345 (0x12345678 for the `Seed(-1)` lines of the super generator).

const ORIGINAL_TIME: u32 = 1000000000;
const ORIGINAL_CLOCK: u32 = 12345;

/// `static a=195295801 b=195295801 cached=0` and `seed-1 a=195295801`: both the static generator's startup seed and `Seed(-1)` give `time ^ (clock << 16 | clock)`.
#[test]
fn time_clock_seed_value() {
    let c = ORIGINAL_CLOCK;
    assert_eq!(ORIGINAL_TIME ^ (c << 16 | c), 195295801);
}

/// A generator whose f4 is 0 after `clock()` returns 12345 (`Seed(0)` then reseed). It is exercised through the uniform double, uniform range, gaussian (4 values, one `clock()` call) and fast range gaussian functions. The asserts give the result and the state after it.
#[test]
fn double_draws_after_clock_reseed() {
    let fresh = || {
        let mut r = Random::new(0);
        r.state_b = ORIGINAL_CLOCK; // what `if (f4 == 0) f4 = clock();` stores
        r
    };
    let mut r = fresh();
    assert_eq!(r.random_double_uniform().to_bits(), 0.907_393_842_935_562_1_f64.to_bits());
    assert_eq!((r.state_a, r.state_b), (0, 1749743173));

    let mut r = fresh();
    assert_eq!(r.random_double_range_uniform(-3.0, 7.0).to_bits(), 6.073_938_429_355_621_f64.to_bits());
    assert_eq!(r.state_b, 1749743173);

    let mut r = fresh();
    let g: Vec<u64> = (0..4).map(|_| r.random_double_gaussian().to_bits()).collect();
    let want = [-0.558_301_862_022_220_7_f64, 1.4357868737842048, -0.184_215_537_259_591_7, -0.1174126070441891];
    assert_eq!(g, want.map(f64::to_bits).to_vec());
    assert_eq!(r.state_b, 2505516657);

    let mut r = fresh();
    assert_eq!(r.random_double_range_gaussian_fast(1.0, 4.0).to_bits(), 2.7292526066303253f64.to_bits());
    assert_eq!(r.state_b, 1105830989);
}

/// Seed 42: `RandomDoubleRangeGaussian(10, 20)` four times, which multiplies by `0.16666666666666666`, and `RandomSint32RangeGaussianFast(20, 10)` four times. The reversed range wraps around.
#[test]
fn gaussian_ranges_seed_42() {
    let mut r = Random::new(42);
    let v: Vec<u64> = (0..4).map(|_| r.random_double_range_gaussian(10.0, 20.0).to_bits()).collect();
    let want = [13.764598076249719f64, 14.030476179536162, 15.089864313952546, 11.654804901692435];
    assert_eq!(v, want.map(f64::to_bits).to_vec());

    let mut r = Random::new(42);
    let v: Vec<i32> = (0..4).map(|_| r.random_sint32_range_gaussian_fast(20, 10)).collect();
    assert_eq!(v, vec![1671875355, 862893543, -1050730274, -1587168521]);
}

/// `mt42 ... | 700: ...`: a super generator seeded with 42 draws 0..5 and 700..703, the second batch after a reload. Reload uses `0x9908b0df` when bit 0 of the raw next word is set, and 0 otherwise.
#[test]
fn mt_seed_42_draws() {
    let mut r = RandomSuper::new(42);
    let first: Vec<u32> = (0..5).map(|_| r.random_uint32_uniform_raw()).collect();
    assert_eq!(first, vec![1246804838, 923922975, 885976885, 2092183951, 1732391385]);
    for _ in 5..700 {
        r.random_uint32_uniform_raw();
    }
    let later: Vec<u32> = (0..3).map(|_| r.random_uint32_uniform_raw()).collect();
    assert_eq!(later, vec![1477823692, 506564066, 3408955284]);
}

/// `mtseed-1 first=2542481013 inc=1` / `second=1561196594 inc=2`: `Seed(-1)` on the super generator hashes time and clock with a static incrementor that is 0 on the first call and 1 on the next.
#[test]
fn mt_seed_minus_one_hash() {
    let first = [(0, 2542481013u32), (1, 1561196594)];
    for (inc, want) in first {
        let seed = RandomSuper::hash_with(ORIGINAL_TIME.cast_signed(), 0x12345678, inc).cast_unsigned();
        let mut r = RandomSuper::new(seed);
        assert_eq!(r.random_uint32_uniform_raw(), want, "inc={inc}");
    }
}

/// `wc 3 3 4 3 3 3 | zero 0 0 2 | one 0` and `ssru 22671293 109824330 1824471055 -557393060` (range 20..10), each on a fresh super generator seeded with 7. The zero table draws uniformly; a single entry returns 0 without drawing.
#[test]
fn weighted_choice_and_range_seed_7() {
    let mut r = RandomSuper::new(7);
    let w = [1.0, 0.0, -2.0, 3.0, 0.5];
    let picks: Vec<u32> = (0..6).map(|_| r.random_uint32_weighted_choice(&w)).collect();
    assert_eq!(picks, vec![3, 3, 4, 3, 3, 3]);
    let z = [0.0; 3];
    let picks: Vec<u32> = (0..3).map(|_| r.random_uint32_weighted_choice(&z)).collect();
    assert_eq!(picks, vec![0, 0, 2]);
    let mut b = RandomSuper::new(7);
    for _ in 0..9 {
        b.random_uint32_uniform_raw();
    }
    assert_eq!(r.random_uint32_weighted_choice(&w[..1]), 0);
    assert_eq!(r.random_uint32_uniform_raw(), b.random_uint32_uniform_raw());

    let mut r = RandomSuper::new(7);
    let v: Vec<i32> = (0..4).map(|_| r.random_sint32_range_uniform(20, 10)).collect();
    assert_eq!(v, vec![22671293, 109824330, 1824471055, -557393060]);
}

/// Two Hash calls with the same inputs differ (the incrementor moves).
/// Two `-1` seedings in the same `clock()` tick are not compared: their hashes differ only by the
/// incrementor, often just in bit 0, which the seeding's `seed | 1` drops, so the original's states
/// coincide too. A host whose `clock()` ticks by milliseconds (Windows) hit that every other run.
#[test]
fn super_hash_uses_incrementor() {
    let h1 = RandomSuper::hash(1000000000, 12345);
    let h2 = RandomSuper::hash(1000000000, 12345);
    assert_ne!(h1, h2);
    assert_ne!(RandomSuper::hash_with(1000000000, 12345, 6), RandomSuper::hash_with(1000000000, 12345, 7));
}

/// Behaviour: two `-1` seedings in the same clock tick may give the same state.
/// Why: the seed is `(incrementor + h1) ^ h2` and the state uses `seed | 1`, so consecutive
/// incrementors that differ only in bit 0 of the seed collapse, in the original as well.
#[test]
fn super_same_tick_seeds_collapse_when_only_bit_0_differs() {
    let (a, b) = (RandomSuper::hash_with(0, 0, 0), RandomSuper::hash_with(0, 0, 1));
    assert_eq!((a, b), (0, 1));
    let (mut x, mut y) = (RandomSuper::new(0), RandomSuper::new(0));
    x.seed(a.cast_unsigned());
    y.seed(b.cast_unsigned());
    assert_eq!(x.state, y.state);
}

/// av_e2e.c `rng_reseed`: after a takeover a game static draws as if just seeded with
/// 0x5c4e2e (Super: with the constructor's bookkeeping); other generators are untouched; a
/// `Seed()` made after the takeover wins.
#[test]
fn takeover_reseeds_only_game_statics() {
    let mut st = Random::new(1234).game_static();
    let mut other = Random::new(1234);
    let mut sup = RandomSuper::new(99).game_static();
    let mut sup_other = RandomSuper::new(99);
    st.random_uint32_uniform_raw();
    sup.random_uint32_uniform_raw();
    sup_other.random_uint32_uniform_raw();
    takeover_reseed();
    let mut fresh = Random::new(TAKEOVER_SEED);
    let mut fresh_sup = RandomSuper::new(TAKEOVER_SEED);
    for _ in 0..5 {
        assert_eq!(st.random_uint32_uniform_raw(), fresh.random_uint32_uniform_raw());
        assert_eq!(sup.random_uint32_uniform_raw(), fresh_sup.random_uint32_uniform_raw());
    }
    assert_eq!(st.random_double_uniform(), fresh.random_double_uniform());
    let mut base = Random::new(1234);
    assert_eq!(other.random_uint32_uniform_raw(), base.random_uint32_uniform_raw());
    let mut base_sup = RandomSuper::new(99);
    base_sup.random_uint32_uniform_raw();
    assert_eq!(sup_other.random_uint32_uniform_raw(), base_sup.random_uint32_uniform_raw());
    takeover_reseed();
    st.seed(77);
    let mut s77 = Random::new(77);
    assert_eq!(st.random_uint32_uniform_raw(), s77.random_uint32_uniform_raw());
}
