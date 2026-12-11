//! Entry pointers are sorted with [`framework::libcxx::sort`], the same algorithm used for every sort in this crate, in its variant for trivially copyable elements.

type Less<T> = dyn Fn(&T, &T) -> bool;

/// Sorts pointers to entries (a trivially copyable element type), so insertion sort handles ranges of 30 or fewer elements and a median-of-five pivot is chosen from 1000 elements upward. Entries the comparator considers equal keep the order this algorithm leaves them in.
pub fn pointer_sort<T>(v: &mut [T], less: &Less<T>) {
    framework::libcxx::sort(v, |a, b| less(a, b));
}
