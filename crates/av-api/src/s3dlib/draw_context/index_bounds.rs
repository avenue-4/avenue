//! Index bounds for `DrawContext::render_mesh`, which only draws a primitive whose indices all name
//! a vertex the mesh holds. Checking that by scanning every index of every primitive on every draw
//! is the hot part of drawing a mesh, so the largest index of each index array is remembered: when
//! it is below the vertex count, every primitive passes without looking at its indices.
//!
//! The bound can never be stale. An entry holds a `Weak` handle on its array, which keeps the
//! array's allocation from being reused, so an array found at a remembered address is the
//! remembered array. That array cannot have changed either: `IndexArray` has no interior
//! mutability, `Arc::get_mut` refuses while the `Weak` exists, and `Arc::make_mut` then moves the
//! array to a new allocation, which is a different key.

use std::sync::{Arc, Weak};

use framework::cast::IntCast;

use super::super::model_data::{IndexArray, PrimitiveData};

/// Number of remembered arrays (a power of two). An array that lands on a taken slot replaces the
/// one there, which is scanned again the next time it is drawn.
const SLOT_BITS: u32 = 12;

/// One remembered array and its largest index (`None` when the array is empty).
struct Entry {
    array: Weak<IndexArray>,
    max_index: Option<u16>,
}

/// The largest index of each index array drawn so far, keyed by the array's allocation.
#[derive(Default)]
pub(super) struct IndexBoundsCache {
    /// `1 << SLOT_BITS` slots, allocated on the first lookup.
    slots: Vec<Option<Entry>>,
    /// Lookups that had to scan the array.
    #[cfg(test)]
    misses: usize,
}

impl IndexBoundsCache {
    /// The largest index of `array`, `None` when it is empty. Scans the array only when it is not
    /// remembered.
    pub(super) fn max_index(&mut self, array: &Arc<IndexArray>) -> Option<u16> {
        if self.slots.is_empty() {
            self.slots.resize_with(1 << SLOT_BITS, || None);
        }
        let key = Arc::as_ptr(array);
        let slot = &mut self.slots[slot_of(key)];
        if let Some(e) = slot
            && std::ptr::eq(e.array.as_ptr(), key)
        {
            return e.max_index;
        }
        #[cfg(test)]
        {
            self.misses += 1;
        }
        let max_index = max_of(&array.indices);
        *slot = Some(Entry { array: Arc::downgrade(array), max_index });
        max_index
    }

    /// Lookups that had to scan their array.
    #[cfg(test)]
    pub(super) fn misses(&self) -> usize {
        self.misses
    }
}

/// The slot of an array's address: Fibonacci hashing of the address, which spreads the aligned
/// heap addresses over the slots.
fn slot_of(key: *const IndexArray) -> usize {
    let addr: u64 = key.addr().wrap();
    (addr.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - SLOT_BITS)).trunc()
}

/// The largest index, `None` for no indices. A reduction without an early exit, so the compiler
/// can vectorise it.
fn max_of(indices: &[u16]) -> Option<u16> {
    indices.iter().copied().max()
}

/// The indices primitive `p` draws from `indices`, or `None` when it must not be drawn: its range
/// leaves the index array, or one of its indices names a vertex at or past `vertices`.
/// `max_index` is the array's largest index; when it names an existing vertex, so does every
/// primitive's index and the primitive's own indices are not read.
pub(super) fn indexed_prim_indices<'a>(
    indices: &'a [u16],
    p: &PrimitiveData,
    vertices: usize,
    max_index: Option<u16>,
) -> Option<&'a [u16]> {
    let first = p.first as usize;
    let range = first.checked_add(p.count as usize).and_then(|end| indices.get(first..end))?;
    let below = |m: Option<u16>| m.is_none_or(|m| usize::from(m) < vertices);
    (below(max_index) || below(max_of(range))).then_some(range)
}
