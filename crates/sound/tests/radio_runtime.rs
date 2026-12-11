//! Checks the runtime behaviour the radio's choices depend on against reference output from the macOS 27.2 system libraries: a C program using `srand`/`rand`, built natively for arm64 and for `x86_64` (the game's architecture, run under translation), which gave identical output, and a C++ program calling `std::random_shuffle` with the system libc++ default generator `__rs_default`.

use sound::radio::libc;

// One lock for the process-wide libc rand and libc++ generator states, shared by the files of this binary.
use crate::radio_select::serial;

/// `srand(seed)` then six `rand()`; "default" = no srand.
const RAND_TRUTH: &[(Option<u32>, [i32; 6])] = &[
    (None, [16807, 282475249, 1622650073, 984943658, 1144108930, 470211272]),
    (Some(0), [520932930, 28925691, 822784415, 890459872, 145532761, 2132723841]),
    (Some(1), [16807, 282475249, 1622650073, 984943658, 1144108930, 470211272]),
    (Some(2), [33614, 564950498, 1097816499, 1969887316, 140734213, 940422544]),
    (Some(12345), [207482415, 1790989824, 2035175616, 77048696, 24794531, 109854999]),
    (Some(0x7fff_ffff), [0, 520932930, 28925691, 822784415, 890459872, 145532761]),
    (Some(0x7fff_fffe), [2147466840, 1865008398, 524833574, 1162539989, 1003374717, 1677272375]),
    (Some(0x8000_0000), [16807, 282475249, 1622650073, 984943658, 1144108930, 470211272]),
    (Some(0xffff_ffff), [16807, 282475249, 1622650073, 984943658, 1144108930, 470211272]),
    (Some(123459876), [520932930, 28925691, 822784415, 890459872, 145532761, 2132723841]),
    (Some(42), [705894, 1126542223, 1579310009, 565444343, 807934826, 421520601]),
];

#[test]
fn libc_rand_matches_the_mac_libc() {
    let _serial = serial();
    for (seed, want) in RAND_TRUTH {
        match seed {
            Some(s) => libc::srand(*s),
            None => libc::srand(1), // the initial state is 1
        }
        let got: Vec<i32> = (0..6).map(|_| libc::rand()).collect();
        assert_eq!(&got[..], &want[..], "seed {seed:?}");
    }
}

#[test]
fn random_shuffle_matches_system_libcxx() {
    let _serial = serial();
    // A fresh process: six shuffles of {0,1,2,3} (what six radio station
    // constructors do), then a 25-element shuffle, all on one __rs_g.
    libc::rs_default_reset();
    let want4 = [[0, 3, 2, 1], [1, 0, 3, 2], [1, 2, 0, 3], [3, 2, 1, 0], [2, 1, 3, 0], [0, 2, 1, 3]];
    for w in want4 {
        let mut v = vec![0, 1, 2, 3];
        libc::random_shuffle(&mut v);
        assert_eq!(v, w);
    }
    let mut v: Vec<i32> = (0..25).collect();
    libc::random_shuffle(&mut v);
    assert_eq!(v, vec![1, 18, 21, 13, 22, 0, 23, 2, 15, 5, 6, 4, 20, 10, 14, 12, 11, 8, 24, 7, 9, 3, 17, 19, 16]);
}

#[test]
fn mt19937_default_outputs() {
    let _serial = serial();
    let mut g = libc::Mt19937::new(libc::Mt19937::DEFAULT_SEED);
    let got: Vec<u32> = (0..5).map(|_| g.next_u32()).collect();
    assert_eq!(got, vec![3499211612, 581869302, 3890346734, 3586334585, 545404204]);
}

#[test]
fn libcxx_sort_orders_like_std_sort() {
    let _serial = serial();
    // Checks that the keys come out in descending order and that an all-equal input is left unchanged.
    // It does not check the order of partially tied keys against the reference sort. That order is only reachable with the by-date shuffle strategy, which requires settings bit 0. The game never reads its settings, so it always uses `random_shuffle`.
    for n in 0..40u32 {
        let mut v: Vec<(u32, i32)> = (0..n).map(|i| (i, ((i * 7919) % 101).cast_signed())).collect();
        let mut w = v.clone();
        libc::libcxx_sort(&mut v, |a, b| a.1 > b.1);
        w.sort_by_key(|a| std::cmp::Reverse(a.1));
        assert_eq!(v.iter().map(|x| x.1).collect::<Vec<_>>(), w.iter().map(|x| x.1).collect::<Vec<_>>());
    }
    // Equal keys: unchanged.
    let mut v: Vec<(u32, i32)> = (0..25).map(|i| (i, 1_731_256_560)).collect();
    libc::libcxx_sort(&mut v, |a, b| a.1 > b.1);
    assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), (0..25).collect::<Vec<_>>());
}
