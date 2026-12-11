//! The bucket of a hash: the precomputed reducer must give exactly `h & (bc - 1)` for a power-of-two bucket
//! count and `h % bc` otherwise, for every hash, or tables would place nodes in other buckets and iterate in
//! another order.
use super::*;

/// The libc++ definition the reducer replaces.
fn reference(h: usize, bc: usize) -> usize {
    if bc.is_power_of_two() { h & (bc - 1) } else { h % bc }
}

/// Builds test inputs only (splitmix64).
fn mix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Hashes at the edges of every remainder class: around 0, around multiples of `bc` (low, middle and at
/// the top of the range), around powers of two, and the top of the range.
fn edge_hashes(bc: usize) -> Vec<usize> {
    let mut out = vec![0, 1, 2, usize::MAX, usize::MAX - 1, usize::MAX / 2, usize::MAX / 2 + 1];
    for shift in 1..usize::BITS {
        let p = 1usize << shift;
        out.extend([p - 1, p, p + 1]);
    }
    let top = usize::MAX / bc;
    for k in [1, 2, 3, 7, top / 3, top / 2, top.saturating_sub(2), top.saturating_sub(1), top] {
        let m = k.wrapping_mul(bc);
        out.extend([m.wrapping_sub(1), m, m.wrapping_add(1), m.wrapping_add(bc - 1)]);
    }
    out
}

fn check(bc: usize, hashes: impl IntoIterator<Item = usize>) {
    let r = BucketReducer::new(bc);
    for h in hashes {
        assert_eq!(r.apply(h), reference(h, bc), "bucket of {h:#x} among {bc}");
    }
}

/// Behaviour: every hash up to 2^17 lands in the same bucket as with the division, for every bucket count
/// up to 300. Why: small tables are the common case; this covers every remainder of every small count.
#[test]
fn every_small_hash_matches_the_division() {
    for bc in 1..=300 {
        check(bc, 0..=1 << 17);
    }
}

/// Behaviour: for every bucket count up to 70 000 (and every prime a table grows through beyond), the edge
/// hashes and a spread of random ones land in the same bucket as with the division. Why: the reducer is a
/// multiply-and-shift by a rounded reciprocal, and any rounding error would show at the edges of a class.
#[test]
fn edge_hashes_match_the_division_for_every_bucket_count() {
    let mut seed = 0x5eed_u64;
    for bc in 1..=70_000usize {
        let mut hashes = edge_hashes(bc);
        hashes.extend((0..16).map(|_| mix(&mut seed) as usize));
        check(bc, hashes);
    }
    let mut bc = 70_000;
    while bc < 1 << 40 {
        bc = next_prime(bc + bc / 3);
        let mut hashes = edge_hashes(bc);
        hashes.extend((0..4096).map(|_| mix(&mut seed) as usize));
        check(bc, hashes);
    }
}

/// Behaviour: the largest bucket counts, powers of two and the largest odd counts, still match. Why: the
/// reciprocal must fit its 128 bits for every count a table could hold.
#[test]
fn the_largest_bucket_counts_match_the_division() {
    let mut seed = 0xb16_u64;
    for bc in (1..usize::BITS).map(|s| 1usize << s).chain([usize::MAX, usize::MAX - 2, (1 << 63) + 1, (1 << 32) + 15]) {
        let mut hashes = edge_hashes(bc);
        hashes.extend((0..4096).map(|_| mix(&mut seed) as usize));
        check(bc, hashes);
    }
}
