use super::*;
use framework::cast::*;

#[test]
fn mt19937_reference_outputs() {
    // std::mt19937 default-constructed: first outputs (C++ standard
    // value of the 10000th output is 4123659995).
    let mut g = Mt19937::new(Mt19937::DEFAULT_SEED);
    assert_eq!(g.next_u32(), 3_499_211_612);
    assert_eq!(g.next_u32(), 581_869_302);
    let mut g = Mt19937::new(Mt19937::DEFAULT_SEED);
    let mut last = 0;
    for _ in 0..10_000 {
        last = g.next_u32();
    }
    assert_eq!(last, 4_123_659_995);
}

#[test]
fn atoi_like_libc() {
    assert_eq!(atoi("  123,Title"), 123);
    assert_eq!(atoi("-42"), -42);
    assert_eq!(atoi(""), 0);
    assert_eq!(atoi("x1"), 0);
    // strtol fits in a 64-bit long, the int cast keeps the low bits.
    assert_eq!(atoi("99999999999"), 99_999_999_999i64.trunc::<i32>());
    // Overflowing long: LONG_MAX, then the cast.
    assert_eq!(atoi("99999999999999999999"), i64::MAX.trunc::<i32>());
}

#[test]
fn sort_is_libcxx_unstable_order_on_ties() {
    // All keys equal: libc++'s __sort leaves the range untouched.
    let mut v: Vec<(u32, i32)> = (0..20).map(|i| (i, 7)).collect();
    libcxx_sort(&mut v, |a, b| a.1 > b.1);
    assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), (0..20).collect::<Vec<_>>());
    // Distinct keys: sorted descending.
    let mut w: Vec<(u32, i32)> =
        [5, 3, 9, 1, 7, 2, 8, 6, 4, 0].iter().enumerate().map(|(i, k)| (i.trunc::<u32>(), *k)).collect();
    libcxx_sort(&mut w, |a, b| a.1 > b.1);
    assert_eq!(w.iter().map(|x| x.1).collect::<Vec<_>>(), vec![9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
}
