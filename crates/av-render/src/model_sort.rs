//! Sorts the model sort elements in place with a recursive quicksort, using the 3D view's model
//! sorter. Elements are ordered by their u32 sort key, with the middle element as the pivot
//! (K&R `qsort` shape). The comparison is unsigned.

/// One element in the model sort: a pointer to the model, the u32 sort key, and four bytes that
/// the sorter moves with the element but never reads.
use framework::cast::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct ModelSortElement {
    pub model: u64,
    pub key: u32,
    pub extra: u32,
}

/// The shared body of both instances; `goes_before(a, pivot)` is the order's comparator.
fn quick_sort(a: &mut [ModelSortElement], goes_before: fn(u32, u32) -> bool) {
    let mut a = a;
    loop {
        let n = a.len().trunc::<i32>();
        if n < 2 {
            return;
        }
        // (n - 1) / 2 with the signed rounding of `sar` (n >= 2 here).
        let mid = ((n - 1) / 2).wrap::<usize>();
        a.swap(0, mid);
        let pivot = a[0].key;
        let mut last = 0usize;
        for i in 1..n.wrap::<usize>() {
            if goes_before(a[i].key, pivot) {
                last += 1;
                a.swap(last, i);
            }
        }
        a.swap(0, last);
        let whole = a;
        let (left, right) = whole.split_at_mut(last);
        quick_sort(left, goes_before);
        // Tail call on a[last + 1 ..], n - 1 - last elements.
        a = &mut right[1..];
    }
}

/// Keeps an element when its key is less than or equal to the pivot, so larger keys go first.
pub fn sort_front_to_back(a: &mut [ModelSortElement]) {
    quick_sort(a, |k, pivot| k > pivot);
}

/// Uses the same partitioning with the comparison reversed, so smaller keys go first.
pub fn sort_back_to_front(a: &mut [ModelSortElement]) {
    quick_sort(a, |k, pivot| k < pivot);
}
