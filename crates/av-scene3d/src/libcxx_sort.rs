//! `std::sort` is not stable: elements that compare equal end up in whatever order this algorithm leaves them, so this port runs the same algorithm.
//! The insertion-sort cutoff is 6 elements because the element type (88 bytes) is not trivially copyable. The median-of-five pivot selection starts at 1000 elements.
//! Every instance uses the same `__sort`, so the body lives in [`framework::libcxx::sort_nontrivial`], the single implementation of this algorithm.

/// `std::sort(first, last, comp)` with libc++'s algorithm: [`framework::libcxx::sort_nontrivial`].
pub(crate) fn libcxx_sort<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], comp: F) {
    framework::libcxx::sort_nontrivial(v, comp);
}

#[cfg(test)]
mod tests {
    use super::libcxx_sort;

    #[test]
    fn sorts_like_a_sort() {
        let mut seed = 12345u32;
        for n in 0..200usize {
            let mut v: Vec<(u16, usize)> = (0..n)
                .map(|i| {
                    seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                    (((seed >> 16) % 7) as u16, i)
                })
                .collect();
            libcxx_sort(&mut v, |a, b| a.0 < b.0);
            assert!(v.windows(2).all(|w| w[0].0 <= w[1].0), "n={n}");
        }
    }
}
