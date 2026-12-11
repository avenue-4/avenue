//! `framework::libcxx`: ports of the libc++ instantiations the binary links (`std::sort`,
//! `std::stable_sort`, `std::random_shuffle`, `unordered_map`/`unordered_multiset`, the city hash).
//! Each test feeds a deterministic input through the port and checks the first cases against the
//! output the original produced for the same input (comparator calls, tie order, rehash primes
//! and shuffle draws all show in these orders); the inputs come from a fixed-seed generator.

use framework::cast::*;
use framework::libcxx::*;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Builds test inputs only (xorshift64).
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

// ---------------------------------------------------------------------------
// std::sort
// ---------------------------------------------------------------------------

type Pair = (i32, (f32, f32));

/// `std::`__less<pair<int, pair<float, float>>>: libc++'s pair operator<, both levels.
fn pair_less(x: &Pair, y: &Pair) -> bool {
    let inner = |a: &(f32, f32), b: &(f32, f32)| a.0 < b.0 || (!(b.0 < a.0) && a.1 < b.1);
    x.0 < y.0 || ((y.0 >= x.0) && inner(&x.1, &y.1))
}

/// +0, -0, 1, 2.5, then NaN, -1 and a negative NaN: equal elements that are not identical
/// (+0/-0) and a comparator that is not a strict weak order (NaN).
const FLOATS: [u32; 7] = [0x0000_0000, 0x8000_0000, 0x3f80_0000, 0x4020_0000, 0x7fc0_0000, 0xbf80_0000, 0xffc0_0001];

fn pair_cases() -> Vec<Vec<[u32; 3]>> {
    let mut g = Gen(0x9e37_79b9_7f4a_7c15);
    let mut cases = Vec::new();
    for &n in &[1usize, 2, 3, 4, 5, 6, 7, 8, 9, 12, 20, 31, 64, 100, 300, 999, 1000, 1001, 1500] {
        for nan in [false, true] {
            let k = 1 + g.below(n as u64 / 2 + 2);
            let fl = if nan { 7 } else { 4 };
            cases.push(
                (0..n)
                    .map(|_| {
                        [
                            g.below(k).trunc::<u32>(),
                            FLOATS[g.below(fl).wrap::<usize>()],
                            FLOATS[g.below(fl).wrap::<usize>()],
                        ]
                    })
                    .collect(),
            );
        }
    }
    cases.push(vec![[3, 0x3f80_0000, 0x3f80_0000]; 50]);
    cases.push((0..200).map(|i| [i, 0, 0]).collect());
    cases.push((0..200).rev().map(|i| [i, 0, 0]).collect());
    let mut near: Vec<[u32; 3]> = (0..1200).map(|i| [i, 0, 0]).collect();
    for (a, b) in [(10, 11), (100, 150), (3, 190), (700, 701), (1000, 20)] {
        near.swap(a, b);
    }
    cases.push(near);
    cases.push((0..40).map(|i| [7, if i % 3 == 0 { 0x8000_0000 } else { 0 }, 0]).collect());
    cases.push((0..1500).map(|_| [5, if g.below(2) == 0 { 0 } else { 0x8000_0000 }, 0]).collect());
    cases
}

/// Sorts pair<int, pair<float, float>> with `std::less` through the non-trivially-copyable path (insertion sort up to 6 elements). Covers duplicates, +0/-0 and NaN.
#[test]
fn sort_pair_less_keeps_the_original_order() {
    let mut cases = pair_cases();
    cases.truncate(6);
    let mut port = Vec::new();
    for v in &cases {
        let mut e: Vec<Pair> =
            v.iter().map(|x| (x[0].cast_signed(), (f32::from_bits(x[1]), f32::from_bits(x[2])))).collect();
        sort_nontrivial(&mut e, pair_less);
        let mut line = String::new();
        for x in &e {
            write!(line, " {} {} {}", x.0.cast_unsigned(), x.1.0.to_bits(), x.1.1.to_bits()).unwrap();
        }
        port.push(line);
    }
    // (key, first float bits, second float bits) triples, as the original's __sort left them
    let expected = [
        " 0 1065353216 0",
        " 0 4290772993 0",
        " 0 2147483648 1075838976 1 1065353216 1075838976",
        " 0 0 1075838976 1 0 2143289344",
        " 0 2147483648 0 1 1075838976 2147483648 1 1075838976 2147483648",
        " 1 4290772993 4290772993 1 3212836864 4290772993 2 2147483648 2143289344",
    ];
    assert_eq!(port, expected);
}

const SCORES: [u32; 7] = [0x3f80_0000, 0x4000_0000, 0x4040_0000, 0x3f00_0000, 0x8000_0000, 0x0000_0000, 0x7fc0_0000];

fn lot_cases() -> Vec<Vec<u32>> {
    let mut g = Gen(0x1234_5678_9abc_def1);
    let mut cases = Vec::new();
    for &n in &[1usize, 2, 3, 4, 5, 6, 7, 8, 10, 20, 29, 30, 31, 32, 33, 40, 100, 500, 999, 1000, 1001, 1500] {
        let nan = n % 2 == 1;
        let k = if nan { 7 } else { 6 };
        cases.push((0..n).map(|_| SCORES[g.below(k).wrap::<usize>()]).collect());
    }
    cases.push(vec![0x3f80_0000; 60]);
    cases.push((0..300).map(|i| (i.to_f32_lossy()).to_bits()).collect());
    cases.push((0..300).rev().map(|i| (i.to_f32_lossy()).to_bits()).collect());
    let mut near: Vec<u32> = (0..1200).map(|i| (i.to_f32_lossy()).to_bits()).collect();
    near.swap(5, 6);
    near.swap(600, 900);
    cases.push(near);
    cases.push(vec![0x4000_0000; 1200]);
    cases
}

/// Sorts `CandidateLot*` pointers with a comparator that orders by `b.f48 > a.f48` (float). Elements are trivially copyable (insertion sort up to 30). Equal scores show the unstable order; NaN breaks the strict weak order.
#[test]
fn sort_candidate_lots_keeps_the_original_order() {
    let mut cases = lot_cases();
    cases.truncate(12);
    let mut port = Vec::new();
    for v in &cases {
        let mut e: Vec<(usize, f32)> = v.iter().enumerate().map(|(i, &b)| (i, f32::from_bits(b))).collect();
        sort(&mut e, |a, b| b.1 > a.1);
        port.push(e.iter().map(|x| x.0.to_string()).collect::<Vec<_>>().join(" "));
    }
    // indices of the lots after the sort: up to 30 elements `__sort` insertion-sorts, and the
    // order of equal scores (and of the NaN ones) shows the unstable result
    let expected = [
        "0",
        "0 1",
        "1 0 2",
        "0 1 2 3",
        "0 1 2 3 4",
        "0 4 5 1 2 3",
        "0 1 4 5 6 3 2",
        "3 4 5 7 6 0 1 2",
        "0 2 7 8 3 4 1 5 6 9",
        "2 5 9 16 1 7 13 18 0 4 8 10 12 15 19 11 3 6 14 17",
        "0 1 4 7 8 2 6 3 5 9 10 11 12 13 14 15 16 17 18 19 20 21 22 24 25 23 26 28 27",
        "6 9 12 14 18 29 2 4 8 10 19 25 26 28 1 3 17 22 27 0 5 13 15 7 11 16 20 21 23 24",
    ];
    assert_eq!(port, expected);
}

// ---------------------------------------------------------------------------
// std::stable_sort
// ---------------------------------------------------------------------------

const WORDS: [&str; 12] = ["a", "b", "ab", "AB", "Ab", "abc", "B", "ba", "", "zz", "Zz", "a1"];

struct Cell {
    ty: u32,
    s: &'static str,
}

/// strcasecmp of the C library over ASCII.
fn strcasecmp(a: &[u8], b: &[u8]) -> i32 {
    let mut i = 0;
    loop {
        let x = i32::from(a.get(i).copied().unwrap_or(0).to_ascii_lowercase());
        let y = i32::from(b.get(i).copied().unwrap_or(0).to_ascii_lowercase());
        if x != y || x == 0 {
            return x - y;
        }
        i += 1;
    }
}

/// Default grid-cell comparison: compares case-insensitively only when both cells are strings (type 2), otherwise returns 0. That is not a strict weak order when cell types mix.
fn default_sort(a: &Cell, b: &Cell) -> i32 {
    if a.ty != b.ty || a.ty != 2 {
        return 0;
    }
    strcasecmp(a.s.as_bytes(), b.s.as_bytes())
}

/// Stable sort of cell indices using a comparator that holds the compare function, a pointer to the cell vector, and a flag. The comparator calls fn(vec[y], vec[x]) < 0, or fn(vec[x], vec[y]) < 0 when the flag is set, over the default sort function. Above 128 elements the caller passes a buffer of len elements.
#[test]
fn stable_sort_grid_keeps_the_original_order() {
    let mut g = Gen(0x0bad_cafe_f00d_1234);
    let mut cases: Vec<(Vec<Cell>, Vec<i32>, u8)> = Vec::new();
    for &n in &[1usize, 2, 3, 5, 8, 9, 16] {
        for (rev, mixed) in [(0u8, false), (1u8, true)] {
            let cells: Vec<Cell> = (0..n)
                .map(|_| Cell {
                    ty: if mixed && g.below(5) == 0 { 1 } else { 2 },
                    s: WORDS[g.below(12).wrap::<usize>()],
                })
                .collect();
            let mut perm: Vec<i32> = (0..n.trunc::<i32>()).collect();
            for i in (1..n).rev() {
                perm.swap(i, g.below(i as u64 + 1).wrap::<usize>());
            }
            cases.push((cells, perm, rev));
        }
    }
    let mut port = Vec::new();
    for (cells, perm, rev) in &cases {
        let mut e = perm.clone();
        stable_sort(&mut e, |&x, &y| {
            let (a, b) = (&cells[x.wrap::<usize>()], &cells[y.wrap::<usize>()]);
            if *rev != 0 { default_sort(a, b) < 0 } else { default_sort(b, a) < 0 }
        });
        port.push(e.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "));
    }
    let expected = [
        "0",
        "0",
        "1 0",
        "0 1",
        "1 0 2",
        "2 0 1",
        "2 4 1 3 0",
        "0 2 3 1 4",
        "1 5 6 7 0 2 3 4",
        "4 3 5 0 1 7 2 6",
        "4 7 1 0 8 5 2 6 3",
        "3 5 7 8 0 6 2 1 4",
        "4 2 14 11 15 12 10 8 3 0 5 1 13 9 7 6",
        "15 9 3 10 2 8 12 13 0 7 14 4 1 11 5 6",
    ];
    assert_eq!(port, expected);
}

// ---------------------------------------------------------------------------
// std::random_shuffle
// ---------------------------------------------------------------------------

/// Several `std::random_shuffle` calls in a row, over `<unsigned int*>`, `<unsigned short*>` and `<int*>` instantiations that share the default generator. The process starts with the generator at its default seed, so every call continues the sequence.
#[test]
fn random_shuffle_draws_the_original_sequence() {
    let seq: [(&str, usize); 5] = [("u32", 1), ("u32", 2), ("u32", 3), ("u32", 10), ("u16", 7)];
    rs_default_reset();
    let mut port = Vec::new();
    for &(ty, n) in &seq {
        let line: Vec<String> = if ty == "u16" {
            let mut v: Vec<u16> = (0..n.trunc::<u16>()).collect();
            random_shuffle(&mut v);
            v.iter().map(std::string::ToString::to_string).collect()
        } else {
            let mut v: Vec<u32> = (0..n.trunc::<u32>()).collect();
            random_shuffle(&mut v);
            v.iter().map(std::string::ToString::to_string).collect()
        };
        port.push(line.join(" "));
    }
    assert_eq!(port, ["0", "0 1", "2 1 0", "9 6 3 5 7 8 4 1 2 0", "0 5 3 1 2 6 4"]);
}

// ---------------------------------------------------------------------------
// unordered_map / unordered_multiset
// ---------------------------------------------------------------------------

enum Op {
    Insert(usize),
    Remove(usize),
    Dump,
}

/// Exercises `unordered_map`<unsigned, unsigned> with unique-key insertion and erase by const iterator, and `unordered_multiset`<unsigned> with repeated-key insertion. Keys collide in the prime bucket counts, repeat, and grow the table through the rehash primes; the dumps list the iteration order (the node list) and the bucket count.
#[test]
fn unordered_map_keeps_the_original_iteration_order() {
    let mut g = Gen(0x5eed_1e55_c0ff_ee00);
    const N: usize = 200;
    let keys: Vec<u32> = (0..N)
        .map(|_| match g.below(4) {
            0 => g.below(48).trunc::<u32>(),
            1 => g.below(40).trunc::<u32>() * 97,
            2 => 0xffff_ff00 + g.below(256).trunc::<u32>(),
            _ => g.next().trunc::<u32>(),
        })
        .collect();
    let mut ops = Vec::new();
    let mut live: BTreeMap<u32, usize> = BTreeMap::new();
    for (i, &key) in keys.iter().enumerate() {
        ops.push(Op::Insert(i));
        live.entry(key).or_insert(i);
        if g.below(4) == 0 && !live.is_empty() {
            let k = *live.keys().nth(g.below(live.len() as u64).wrap::<usize>()).unwrap();
            ops.push(Op::Remove(live.remove(&k).unwrap()));
        }
        if i % 6 == 5 || i == N - 1 {
            ops.push(Op::Dump);
        }
    }
    const M: usize = 150;
    let mvals: Vec<u32> = (0..M)
        .map(|_| if g.below(3) == 0 { g.below(10).trunc::<u32>() * 97 } else { g.below(24).trunc::<u32>() })
        .collect();

    let mut maps = Vec::new();
    let mut m: UnorderedMap<u32, u32> = UnorderedMap::new();
    for op in &ops {
        match *op {
            Op::Insert(i) => {
                m.insert(keys[i], i.trunc::<u32>());
            }
            Op::Remove(j) => assert_eq!(m.remove(&keys[j]), Some(j.trunc::<u32>())),
            Op::Dump => {
                let ks: Vec<String> = m.keys().map(std::string::ToString::to_string).collect();
                maps.push(format!("bc {} size {}: {}", m.bucket_count(), m.len(), ks.join(" ")));
            }
        }
    }
    let mut sets = Vec::new();
    let mut ms: UnorderedMultiSet<u32> = UnorderedMultiSet::new();
    for (i, v) in mvals.iter().enumerate() {
        ms.insert(*v);
        if i % 10 == 9 || i == M - 1 {
            let ks: Vec<String> = ms.iter().map(std::string::ToString::to_string).collect();
            sets.push(format!("bc {} size {}: {}", ms.bucket_count(), ms.len(), ks.join(" ")));
        }
    }
    // the node list order of the first dumps (the iteration order), bucket counts at the rehash primes
    assert_eq!(
        maps[..5],
        [
            "bc 5 size 3: 873 4294967106 6",
            "bc 11 size 8: 1746 4294967115 776 6 4294967177 15 873 4294967106",
            "bc 23 size 12: 28 0 4294967206 4294967233 4294967115 776 4294967106 6 1940 4294967177 4294967120 873",
            "bc 23 size 18: 4294967107 679 1067 1336302324 3589 4294967105 28 0 4294967206 4294967233 \
             4294967115 776 4294967106 6 1940 4294967177 4294967120 873",
            "bc 23 size 22: 4294967107 679 1067 1336302324 3589 2328 4294967105 28 0 4294967206 4294967233 \
             15 4294967115 776 1455 4294967106 6 1940 4294967177 4294967120 22 4294967237",
        ]
    );
    assert_eq!(
        sets[..3],
        [
            "bc 11 size 10: 873 4 21 582 18 0 0 5 2 13",
            "bc 23 size 20: 17 17 14 873 873 4 4 21 582 7 18 18 18 0 0 0 0 5 2 13",
            "bc 47 size 30: 23 8 6 16 17 17 14 873 873 873 4 4 4 21 18 18 18 18 582 7 0 0 0 0 0 0 0 5 2 13",
        ]
    );
}

/// Hashing of `std::string` and pointer keys with the 64-bit murmur2/cityhash-style hash, over every length branch (0-16, 17-32, 33-64, and the 64-byte loop) and an unaligned key.
#[test]
fn cityhash_matches_the_original_for_every_length_branch() {
    let mut g = Gen(0xc17e_4a54_0000_0001);
    let bytes: Vec<u8> = (0..260).map(|_| g.next().trunc::<u8>()).collect();
    let h = |range: std::ops::Range<usize>| murmur2_or_cityhash(&bytes[range]);
    assert_eq!(h(0..0), 11160318154034397263);
    assert_eq!(h(0..1), 3397809020744382953);
    assert_eq!(h(0..4), 14688161678819401422);
    assert_eq!(h(0..8), 16061663211734495106);
    assert_eq!(h(0..16), 15337441363766672928);
    assert_eq!(h(0..17), 16227156969780344463);
    assert_eq!(h(0..32), 8734489971536231238);
    assert_eq!(h(0..33), 12461463943243275141);
    assert_eq!(h(0..64), 7372919548952913869);
    assert_eq!(h(0..65), 14455567777243551021);
    assert_eq!(h(0..130), 1732432683045278475);
    assert_eq!(h(0..192), 15087636700849292571);
    assert_eq!(h(0..256), 8852035885351684155);
    // unaligned key
    assert_eq!(h(3..73), 2167014706785173658);
}

/// Deque erase keeps the order of the remaining elements (the shorter side is moved). `std::hash` of a signed int sign-extends (`static_cast<size_t>(int)`), and `next_prime` returns the smallest prime >= n.
#[test]
fn deque_erase_and_small_helpers() {
    let mut d: std::collections::VecDeque<u32> = (0..10).collect();
    assert_eq!(deque_erase(&mut d, 2), Some(2));
    assert_eq!(deque_erase(&mut d, 7), Some(8));
    assert_eq!(d.iter().copied().collect::<Vec<_>>(), [0, 1, 3, 4, 5, 6, 7, 9]);
    assert_eq!(<StdHash as LibcxxHash<i32>>::hash(&-1), usize::MAX);
    assert_eq!(<StdHash as LibcxxHash<u32>>::hash(&0xffff_ffff), 0xffff_ffff);
    assert_eq!([0, 1, 2, 3, 4, 95, 211, 212, 409].map(next_prime), [0, 2, 2, 3, 5, 97, 211, 223, 409]);
}

/// Test kernel helper: `rs_default_state` / `rs_default_restore` replay the shared generator. That generator is one per process, and every `random_shuffle` in the game draws from it (for example the `unsigned short` instantiation that the random iterator reset calls), so its state carries over from city to city. The scenario worker restores the post-boot state at each reset, so a reused worker draws what a fresh one draws.
#[test]
fn rs_default_state_restores_the_shared_sequence() {
    rs_default_reset();
    rs_default_next();
    let saved = rs_default_state();
    let mut a: Vec<u32> = (0..50).collect();
    random_shuffle(&mut a);
    let after_a = rs_default_next();
    rs_default_restore(&saved);
    let mut b: Vec<u32> = (0..50).collect();
    random_shuffle(&mut b);
    assert_eq!(a, b, "the same shuffle from the restored state");
    assert_eq!(rs_default_next(), after_a, "and the same draw after it");
    let mut c: Vec<u32> = (0..50).collect();
    random_shuffle(&mut c);
    assert_ne!(c, a, "without a restore the sequence goes on");
}

/// Behaviour: after `rs_default_reset` the calling thread draws the generator's start sequence
/// (3499211612, 581869302, ...) even while another thread draws from the shared generator. Why:
/// the original has one `__rs_g` per process and never reseeds it; the unit tests that assert its
/// outputs run in parallel threads of one process, so each one draws from its own copy from its
/// reset on, or they draw from each other's sequence and fail at random (B0612).
#[test]
fn rs_default_reset_gives_the_thread_its_own_sequence() {
    rs_default_reset();
    assert_eq!(rs_default_next(), 3_499_211_612);
    std::thread::spawn(|| {
        for _ in 0..100 {
            rs_default_next();
        }
    })
    .join()
    .unwrap();
    assert_eq!(rs_default_next(), 581_869_302, "the other thread drew from the shared generator");
}

/// Behaviour: the generator counts its outputs since the seed, and a restored state carries its
/// count. Why: the per-step trace compares it with the original's count of the game's
/// `__rs_default::operator()` calls (the engine is never reseeded, so the count is its position);
/// a 10-element `random_shuffle` from the fresh start consumes 14 outputs (some draws are
/// rejected) and an 8-element one 8 outputs, as the power simulator's tests show.
#[test]
fn rs_default_draws_counts_the_outputs() {
    rs_default_reset();
    assert_eq!(rs_default_draws(), 0);
    rs_default_next();
    assert_eq!(rs_default_draws(), 1);
    rs_default_reset();
    let mut ten: Vec<u32> = (0..10).collect();
    random_shuffle(&mut ten);
    assert_eq!(rs_default_draws(), 14);
    let saved = rs_default_state();
    rs_default_reset();
    let mut eight: Vec<u32> = (0..8).collect();
    random_shuffle(&mut eight);
    assert_eq!(rs_default_draws(), 8);
    rs_default_restore(&saved);
    assert_eq!(rs_default_draws(), 14, "a restored state carries its count");
}

/// Behaviour: a `ByCreation` set walks its objects in creation-serial order wherever they live,
/// holds one object once, and orders objects that share a serial by address. Why: the original's
/// `std::set<cIFoo*>` compares raw pointers, and in its reference runs every object is allocated
/// above the ones before it, so its walk is creation order (two runs on Kensington: 2335 lots
/// sorted by address in creation order, 1908 lot configurations in creation order).
#[test]
fn by_creation_orders_by_serial_then_address() {
    use std::collections::BTreeSet;
    use std::rc::Rc;
    let objs: Vec<Rc<u32>> = (0..6).map(Rc::new).collect();
    let mut by_addr: Vec<&Rc<u32>> = objs.iter().collect();
    by_addr.sort_by_key(|r| Rc::as_ptr(r) as usize);
    // Serials run opposite to the addresses: the highest address was created first.
    let mut set = BTreeSet::new();
    for (r, serial) in by_addr.iter().zip((95..=100u64).rev()) {
        set.insert(ByCreation(Rc::clone(r), serial));
    }
    assert!(!set.insert(ByCreation(Rc::clone(by_addr[0]), 100)), "one object is one key");
    let walk: Vec<u64> = set.iter().map(|k| k.1).collect();
    assert_eq!(walk, [95, 96, 97, 98, 99, 100]);
    let walked: Vec<*const u32> = set.iter().map(|k| Rc::as_ptr(&k.0)).collect();
    let expected: Vec<*const u32> = by_addr.iter().rev().map(|r| Rc::as_ptr(r)).collect();
    assert_eq!(walked, expected);
    let zero: BTreeSet<ByCreation<Rc<u32>>> = objs.iter().map(|r| ByCreation(Rc::clone(r), 0)).collect();
    let zero_walk: Vec<*const u32> = zero.iter().map(|k| Rc::as_ptr(&k.0)).collect();
    let addr_walk: Vec<*const u32> = by_addr.iter().map(|r| Rc::as_ptr(r)).collect();
    assert_eq!(zero_walk, addr_walk, "no serial: address order");
    let (a, b) = (next_creation_serial(), next_creation_serial());
    assert!(a > 0 && b > a);
}

/// Behaviour: `for_each_mut` visits every entry once, in the iteration order of `iter`, and its changes are
/// kept. Why: callers that only update values walk the table in place, and must see the order the
/// original's node list has.
#[test]
fn unordered_map_for_each_mut_walks_in_iteration_order() {
    let mut g = Gen(0xf0e4_c0de_0000_0001);
    let mut m: UnorderedMap<u32, u32> = UnorderedMap::new();
    for i in 0..300u32 {
        m.insert(g.below(1000).trunc::<u32>(), i);
        if i % 7 == 0 {
            let k = g.below(1000).trunc::<u32>();
            m.remove(&k);
        }
    }
    let before: Vec<(u32, u32)> = m.iter().map(|(k, v)| (*k, *v)).collect();
    let mut seen = Vec::new();
    m.for_each_mut(|k, v| {
        seen.push((*k, *v));
        *v = v.wrapping_mul(3).wrapping_add(*k);
    });
    assert_eq!(seen, before);
    let after: Vec<(u32, u32)> = m.iter().map(|(k, v)| (*k, *v)).collect();
    let expected: Vec<(u32, u32)> = before.iter().map(|&(k, v)| (k, v.wrapping_mul(3).wrapping_add(k))).collect();
    assert_eq!(after, expected);
}
