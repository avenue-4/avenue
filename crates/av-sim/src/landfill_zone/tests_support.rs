//! Shared fixtures of the landfill tests: a byte stream that is both the output and the input stream,
//! and builders for cell regions and zones.
use super::*;
use std::cell::{Cell, RefCell};

/// A memory stream. Writes append little-endian values, reads consume them in order; a read past the end fails.
#[derive(Default)]
pub(crate) struct MemStream {
    pub buf: RefCell<Vec<u8>>,
    pub pos: Cell<usize>,
}

impl MemStream {
    /// A stream holding `bytes`, ready to be read from the start.
    pub fn with_bytes(bytes: &[u8]) -> Self {
        Self { buf: RefCell::new(bytes.to_vec()), pos: Cell::new(0) }
    }

    /// A copy of everything written so far.
    pub fn bytes(&self) -> Vec<u8> {
        self.buf.borrow().clone()
    }

    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        let p = self.pos.get();
        let buf = self.buf.borrow();
        let slice = buf.get(p..p + N)?;
        self.pos.set(p + N);
        slice.try_into().ok()
    }

    fn put(&self, bytes: &[u8]) -> bool {
        self.buf.borrow_mut().extend_from_slice(bytes);
        true
    }
}

impl framework::Object for MemStream {}

impl av_testkit::api::FakeOStream for MemStream {
    fn set_uint16(&self, v: u16) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_sint32(&self, v: i32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint8(&self, v: u8) -> bool {
        self.put(&v.to_le_bytes())
    }
}

impl av_testkit::api::FakeIStream for MemStream {
    fn get_uint16(&self, out: &mut u16) -> bool {
        self.take::<2>().map(|b| *out = u16::from_le_bytes(b)).is_some()
    }
    fn get_uint32(&self, out: &mut u32) -> bool {
        self.take::<4>().map(|b| *out = u32::from_le_bytes(b)).is_some()
    }
    fn get_sint32(&self, out: &mut i32) -> bool {
        self.take::<4>().map(|b| *out = i32::from_le_bytes(b)).is_some()
    }
    fn get_uint8(&self, out: &mut u8) -> bool {
        self.take::<1>().map(|b| *out = b[0]).is_some()
    }
}

/// A region over the inclusive cell rectangle `(x1, y1)..=(x2, y2)` with exactly the listed cells set.
pub(crate) fn region(x1: i32, y1: i32, x2: i32, y2: i32, set: &[(i32, i32)]) -> CellRegion<i32> {
    let width = u32::try_from(x2 - x1 + 1).unwrap();
    let height = u32::try_from(y2 - y1 + 1).unwrap();
    let words = usize::try_from(height.div_ceil(32)).unwrap();
    let mut rows = vec![vec![0u32; words]; usize::try_from(width).unwrap()];
    for &(x, z) in set {
        let dx = usize::try_from(x - x1).unwrap();
        let dz = u32::try_from(z - y1).unwrap();
        rows[dx][usize::try_from(dz / 32).unwrap()] |= 1 << (dz % 32);
    }
    CellRegion { bounds: GridRect { x1, y1, x2, y2 }, unused_10: 0, width, height, row_word_count: 0, rows }
}

/// A zone over the region with every heap given the capacity and garbage from `fill` (`(capacity, garbage)` per heap, in order).
pub(crate) fn zone_with_heaps(r: &CellRegion<i32>, fill: &[(u32, u32)]) -> LandfillZone {
    let mut z = LandfillZone::new_with_region(r);
    for (h, &(capacity, garbage)) in z.heaps.iter_mut().zip(fill) {
        h.capacity = capacity;
        h.garbage = garbage;
    }
    z
}
