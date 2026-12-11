//! Behaviour of `LinearRandomIterator::reset`: the shuffled-vector mode builds a permutation of 0..N, the prime-step
//! mode picks a step coprime with N (so stepping modulo N visits every index once) and a start drawn from `rand()`, and
//! N = 0 ends the iteration at once. The walk helper below advances exactly as the callers' inline `Next` does.

use av_lib::linear_random_iterator::LinearRandomIterator;
use framework::libc_rand::{rand, srand};
use framework::libcxx::rs_default_reset;

/// An iterator as the callers build it before `reset`.
fn iter(mode: u8, count: u32) -> LinearRandomIterator {
    LinearRandomIterator {
        state: 1,
        mode,
        needs_rebuild: 1,
        vector_8: Vec::new(),
        count,
        position: 0,
        start: 0,
        step: 1,
    }
}

/// Every index the callers' inline `Next` yields until the iterator reports the end (state 2).
fn walk(it: &mut LinearRandomIterator) -> Vec<i64> {
    let mut out = Vec::new();
    loop {
        if it.mode == 0 {
            let i = it.position as usize;
            if i >= it.vector_8.len() {
                it.state = 2;
                return out;
            }
            it.position += 1;
            out.push(i64::from(it.vector_8[i]));
        } else {
            if i64::from(it.position) >= i64::from(it.count) {
                it.state = 2;
                return out;
            }
            let v = it.step.wrapping_add(it.start) % (it.count as i32);
            it.start = v;
            it.position += 1;
            out.push(i64::from(v));
        }
    }
}

fn is_permutation(v: &[i64], n: u32) -> bool {
    let mut seen = vec![false; n as usize];
    v.len() == n as usize
        && v.iter().all(|&i| {
            let ok = (0..i64::from(n)).contains(&i) && !seen[i as usize];
            if ok {
                seen[i as usize] = true;
            }
            ok
        })
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

// --- N = 0 ------------------------------------------------------------------------------------

/// With N = 0 the iterator is finished at once in both modes: state 2, start and step zeroed, rebuild flagged.
#[test]
fn zero_count_finishes_immediately() {
    for mode in [0u8, 1] {
        let mut it = iter(mode, 0);
        it.start = 9;
        it.step = 7;
        it.position = 3;
        it.reset(true);
        assert_eq!((it.state, it.start, it.step, it.needs_rebuild, it.position), (2, 0, 0, 1, 0), "mode {mode}");
        assert!(walk(&mut it).is_empty());
    }
}

// --- Vector mode ------------------------------------------------------------------------------

/// Without shuffling, the vector is the identity 0..N and the walk visits it in order.
#[test]
fn vector_mode_without_shuffle_is_identity() {
    let mut it = iter(0, 6);
    it.reset(false);
    assert_eq!(it.vector_8, [0, 1, 2, 3, 4, 5]);
    assert_eq!((it.state, it.position, it.needs_rebuild), (1, 0, 1));
    assert_eq!(walk(&mut it), [0, 1, 2, 3, 4, 5]);
    assert_eq!(it.state, 2);
}

/// N = 1 yields exactly index 0, shuffled or not.
#[test]
fn vector_mode_single_element() {
    for shuffle in [false, true] {
        let mut it = iter(0, 1);
        it.reset(shuffle);
        assert_eq!(walk(&mut it), [0]);
    }
}

/// With shuffling, every size yields a permutation of 0..N: each index exactly once.
#[test]
fn vector_mode_shuffle_is_a_permutation() {
    rs_default_reset();
    for n in [2u32, 3, 4, 7, 16, 64, 100, 257, 1000] {
        let mut it = iter(0, n);
        it.reset(true);
        let v = walk(&mut it);
        assert!(is_permutation(&v, n), "n = {n}: {v:?}");
    }
}

/// The shuffle draws from the shared generator: after resetting that generator the same permutation comes back.
#[test]
fn vector_mode_shuffle_is_deterministic_from_the_generator_state() {
    let perm = || {
        let mut it = iter(0, 50);
        it.reset(true);
        it.vector_8.clone()
    };
    rs_default_reset();
    let a = perm();
    let b = perm();
    rs_default_reset();
    let a2 = perm();
    let b2 = perm();
    assert_eq!(a, a2);
    assert_eq!(b, b2);
    assert_ne!(a, b, "successive shuffles continue the generator sequence");
    assert_ne!(a, (0..50).collect::<Vec<u32>>(), "a 50-element shuffle is not the identity");
}

/// A new N resizes and refills the vector with the identity before shuffling.
#[test]
fn vector_mode_count_change_rebuilds() {
    let mut it = iter(0, 3);
    it.reset(false);
    it.count = 5;
    it.reset(false);
    assert_eq!(it.vector_8, [0, 1, 2, 3, 4]);
    it.count = 2;
    it.reset(false);
    assert_eq!(it.vector_8, [0, 1]);
}

/// With the size unchanged and no rebuild requested, the vector is kept as it is (only reshuffled when asked).
#[test]
fn vector_mode_keeps_existing_order_without_rebuild() {
    let mut it = iter(0, 5);
    it.vector_8 = vec![4, 3, 2, 1, 0];
    it.needs_rebuild = 0;
    it.position = 4;
    it.reset(false);
    assert_eq!(it.vector_8, [4, 3, 2, 1, 0]);
    assert_eq!(it.position, 0, "reset rewinds the walk");
    rs_default_reset();
    it.reset(true);
    let mut sorted = it.vector_8.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, [0, 1, 2, 3, 4], "a reshuffle keeps the same elements");
}

/// With a rebuild requested and the size unchanged, the vector is refilled with the identity.
#[test]
fn vector_mode_rebuild_refills_identity() {
    let mut it = iter(0, 4);
    it.vector_8 = vec![3, 3, 3, 3];
    it.needs_rebuild = 1;
    it.reset(false);
    assert_eq!(it.vector_8, [0, 1, 2, 3]);
}

// --- Prime-step mode --------------------------------------------------------------------------

/// The step for small N: the first table prime from the band start that is >= N/4 and does not divide N.
#[test]
fn prime_mode_steps_for_small_counts() {
    // (N, step): N=1..3 skip the non-prime 1 and any divisor; N=4 and 10 take 3; bands 29, 71 and 113 start at
    // indices 10, 20 and 30 of the table.
    let cases = [
        (1u32, 3i32),
        (2, 3),
        (3, 5),
        (4, 3),
        (9, 5),
        (10, 3),
        (28, 11),
        (30, 31),
        (31, 37),
        (100, 73),
        (113, 179),
        (4096, 3733),
        (65_536, 17_431),
        (130_443, 32_611),
    ];
    for (n, step) in cases {
        let mut it = iter(1, n);
        it.reset(false);
        assert_eq!(it.step, step, "N = {n}");
        assert_eq!(it.count, n, "N below the cap is kept");
    }
}

/// For every N below the cap the chosen step is coprime with N, so the prime walk can visit every index once.
#[test]
fn prime_mode_step_is_coprime_for_every_count_below_the_cap() {
    let mut it = iter(1, 0);
    for n in 1u32..130_444 {
        it.count = n;
        it.reset(false);
        assert!(it.step > 0, "N = {n}");
        assert_eq!(gcd(i64::from(it.step), i64::from(n)), 1, "N = {n}, step {}", it.step);
    }
}

/// The prime walk visits each index of 0..N exactly once, from any start (vanilla and band-boundary sizes).
#[test]
fn prime_mode_walk_visits_every_index_once() {
    let sizes = (1u32..=300).chain([856, 857, 1024, 3258, 3259, 4096, 12_226, 12_227, 16_384, 65_536]);
    for n in sizes {
        for start in [0, 1, n.saturating_sub(1)] {
            let mut it = iter(1, n);
            it.reset(false);
            it.start = start as i32;
            let v = walk(&mut it);
            assert!(is_permutation(&v, n), "N = {n}, start {start}");
            assert_eq!(it.state, 2);
        }
    }
}

/// The first index visited is one step past the start, not the start itself; the walk ends back on the start.
#[test]
fn prime_mode_walk_begins_one_step_after_start() {
    let mut it = iter(1, 10);
    it.reset(false);
    it.start = 4;
    let v = walk(&mut it);
    assert_eq!(v, [7, 0, 3, 6, 9, 2, 5, 8, 1, 4]);
}

/// Without shuffling the start is left as the caller set it; with shuffling it is `rand() % N`.
#[test]
fn prime_mode_start_comes_from_rand_only_when_shuffling() {
    let mut it = iter(1, 100);
    it.start = 42;
    it.reset(false);
    assert_eq!(it.start, 42);

    srand(1);
    let expected = rand() % 100;
    srand(1);
    it.reset(true);
    assert_eq!(it.start, expected);
    assert!((0..100).contains(&it.start));
    if !framework::clock::deterministic() {
        // Park-Miller from seed 1: the first output is 16807.
        assert_eq!(it.start, 16_807 % 100);
    }
}

/// Prime mode does not touch the vector; the walk is driven by count, start and step alone.
#[test]
fn prime_mode_leaves_the_vector_alone() {
    let mut it = iter(1, 12);
    it.vector_8 = vec![99];
    it.reset(true);
    assert_eq!(it.vector_8, [99]);
    assert_eq!(it.state, 1);
    assert_eq!(it.position, 0);
}

/// Counts at or above 130444 (4 x the last table prime) are capped to 130444. The last real prime divides the cap,
/// so the search reads the entry just past the table, and the step becomes that entry (-512), kept on purpose to match
/// the original's sequence.
#[test]
fn prime_mode_caps_huge_counts() {
    for n in [130_444u32, 200_000, 1 << 20] {
        let mut it = iter(1, n);
        it.reset(false);
        assert_eq!(it.count, 130_444, "N = {n}");
        assert_eq!(it.step, -512, "N = {n}");
    }
}
