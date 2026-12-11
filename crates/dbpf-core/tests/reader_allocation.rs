//! The reader sizes its entry table from the bytes the file holds after the index offset, never from the header's
//! count alone. Observed through a global allocator that records, per thread, the largest single request.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::{Cursor, ErrorKind};

use avenue_dbpf::dbpf::DBPF;

thread_local! {
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

/// The system allocator, recording the largest request made on each thread.
struct Recording;

// SAFETY: every call forwards to `System` with the same arguments; the bookkeeping only reads and writes a
// const-initialised thread-local `Cell`, which never allocates.
unsafe impl GlobalAlloc for Recording {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = LARGEST.try_with(|l| l.set(l.get().max(layout.size())));
        // SAFETY: the caller's contract for `alloc` is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` was returned by `System` for this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = LARGEST.try_with(|l| l.set(l.get().max(new_size)));
        // SAFETY: the caller's contract for `realloc` is passed on unchanged.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Recording = Recording;

/// A 96-byte DBPF 1.0 header with the given index count and offset, padded with zeros to `len` bytes.
fn file(len: usize, index_count: u32, index_offset: u32) -> Vec<u8> {
    let mut b = b"DBPF".to_vec();
    // major, minor, user major/minor, flags, created, modified, index major
    for v in [1u32, 0, 0, 0, 0, 0, 0, 7, index_count, index_offset, 0] {
        b.extend(v.to_le_bytes());
    }
    b.resize(len, 0);
    b
}

/// Behaviour: a 1 MB file whose index sits in its last 20 bytes but claims 50 000 entries (exactly what the
/// whole-file check lets through) fails with the end-of-stream error of the second entry, and no allocation made
/// while reading comes near the 50 000-entry table. Why: a corrupt count must not size an allocation the bytes
/// after the index offset cannot fill.
#[test]
fn a_count_past_the_room_after_the_index_reserves_no_table_for_it() {
    const LEN: usize = 1_000_000;
    let count = u32::try_from(LEN / 20).unwrap();
    let offset = u32::try_from(LEN - 20).unwrap();
    let mut c = Cursor::new(file(LEN, count, offset));
    LARGEST.with(|l| l.set(0));
    let result = DBPF::read(&mut c);
    let largest = LARGEST.with(Cell::get);
    let err = result.err().expect("the index runs past the end of the file");
    assert_eq!(err.kind(), ErrorKind::UnexpectedEof);
    assert!(largest < 4096, "reading reserved {largest} bytes at once");
}

/// Behaviour: a well-formed index still reads in full, every entry present.
#[test]
fn an_index_that_fits_still_reads_every_entry() {
    const LEN: usize = 96 + 3 * 20;
    let mut b = file(96, 3, 96);
    for i in 0..3u32 {
        for v in [1, 2, i, 0, 0] {
            b.extend(u32::to_le_bytes(v));
        }
    }
    assert_eq!(b.len(), LEN);
    let d = DBPF::read(&mut Cursor::new(b)).unwrap();
    assert_eq!(d.entry_count(), 3);
}
