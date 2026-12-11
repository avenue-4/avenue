//! Allocator over the heap handed to the sound system's init call, plus the virtual alloc and free
//! routines with the region map.
//! Heap header, at the start of the heap: the data base (u64, 16-aligned); the block table's top
//! entry (u64, `heap + size - 16`; the table grows down, entry `i` at `heap + 8 + 16 * i` for `i`
//! in `count + 1..=0`); the size (i32); the highest usable data offset (i32, shrinks 16 per block
//! for the table); the low-water free bytes (i32); `-count` (i32).
//! An entry is u64 offset (from the data base), i32 size, 4 bytes of padding, sorted by offset as `i` falls.

use crate::Snd;
use crate::globals::{SNDGS, sndgs};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

fn hdr(m: &Mem) -> SndPtr {
    m.r64(SNDGS + sndgs::MEMHDR)
}

/// Clips `*len` so that `*off + *len` does not pass the header's usable top (the highest usable data
/// offset, unsigned compare).
pub fn sndmemi_constrain(m: &Mem, off: u64, len: &mut i32) {
    let top = u64::from(m.r32(hdr(m) + 0x14));
    if off.wrapping_add(i64::from(*len).cast_unsigned()) > top {
        *len = (top.trunc::<u32>()).wrapping_sub(off.trunc::<u32>()).cast_signed();
    }
}

/// Makes the `size` bytes at `heap` the library heap (header described in the module doc).
pub fn sndmemi_init(m: &mut Mem, heap: SndPtr, size: i32) {
    m.w64(SNDGS + sndgs::MEMHDR, heap);
    m.wi32(heap + 0x10, size);
    m.w64(heap + 8, heap.wrapping_add(i64::from(size).cast_unsigned()).wrapping_sub(16));
    m.w64(heap, (heap + 0x2f) & !0xf);
    m.wi32(heap + 0x14, size.wrapping_sub(0x3f));
    m.wi32(heap + 0x18, size.wrapping_sub(0xf));
}

/// Returns the same value as the high-water query.
pub fn sndmemi_restore(m: &Mem) -> i32 {
    super::smemhigh::sndmem_gethighwater(m)
}

/// First fit of `(n + 15) & ~15` bytes: the gap before the first block, then between consecutive blocks, then after the last one (each clipped by [`sndmemi_constrain`]).
/// Inserts the table entry (shifting the later ones down), takes 16 bytes of the usable top for it and lowers the low-water mark. Returns the block's address or 0.
/// The block is not cleared, despite the name `allocz`.
pub fn sndmemi_allocz(m: &mut Mem, n: i32) -> SndPtr {
    let size = (n.wrapping_add(15).cast_unsigned() & 0xffff_fff0).cast_signed();
    let h = hdr(m);
    let cnt = m.ri32(h + 0x1c);
    let ent = |m: &Mem, i: i64| m.r64(hdr(m) + 8).wrapping_add((i * 16).cast_unsigned());
    let (idx, off): (i64, u64);
    if cnt == 0 {
        let mut avail = m.ri32(h + 0x14);
        sndmemi_constrain(m, 0, &mut avail);
        if size > avail {
            return 0;
        }
        idx = 0;
        off = 0;
    } else {
        let mut i: i64 = 0;
        let mut found = None;
        if cnt < 0 {
            loop {
                let (o, mut avail);
                if i.trunc::<i32>() == 0 {
                    o = 0;
                    avail = m.r64(ent(m, i)).trunc::<i32>();
                } else {
                    let prev = ent(m, i + 1);
                    o = (i64::from(m.ri32(prev + 8)).cast_unsigned()).wrapping_add(m.r64(prev));
                    avail = m.r64(ent(m, i)).wrapping_sub(o).trunc::<i32>();
                }
                sndmemi_constrain(m, o, &mut avail);
                if size <= avail {
                    found = Some((i, o));
                    break;
                }
                i -= 1;
                if i <= i64::from(m.ri32(hdr(m) + 0x1c)) {
                    break;
                }
            }
        }
        if let Some((i, o)) = found {
            // Shifts entries `cnt+1..=i` down by one to free slot `i`.
            let c = m.ri32(hdr(m) + 0x1c);
            if c < i.trunc::<i32>() {
                let c = i64::from(c);
                let (d, s) = (ent(m, c), ent(m, c + 1));
                m.memcpy(d, s, 16);
                if c + 1 != i {
                    for k in c + 2..=i {
                        let (d, s) = (ent(m, k - 1), ent(m, k));
                        m.memcpy(d, s, 16);
                    }
                }
            }
            idx = i;
            off = o;
        } else {
            // Handles the case after the last block (entry `i+1`, where `i` is the loop's end index).
            let i = i64::from(i.trunc::<i32>());
            let last = ent(m, i + 1);
            let o = (i64::from(m.ri32(last + 8)).cast_unsigned()).wrapping_add(m.r64(last));
            let mut avail = m.ri32(hdr(m) + 0x14).wrapping_sub(o.trunc::<i32>());
            sndmemi_constrain(m, o, &mut avail);
            if size > avail {
                return 0;
            }
            idx = i;
            off = o;
        }
    }
    // Commits the allocation.
    let h = hdr(m);
    let e = ent(m, i64::from(idx.trunc::<i32>()));
    m.w64(e, off);
    m.wi32(e + 8, size);
    let c = m.ri32(h + 0x1c).wrapping_sub(1);
    m.wi32(h + 0x1c, c);
    let top = m.ri32(h + 0x14);
    let low = m.ri32(h + 0x18);
    m.wi32(h + 0x14, top.wrapping_sub(16));
    let r = m.r64(h).wrapping_add(off);
    let free = top.wrapping_add((off.trunc::<i32>()).wrapping_add(size).wrapping_neg()).wrapping_sub(16);
    if low > free {
        m.wi32(h + 0x18, free);
    }
    r
}

/// Finds the block at `p` in the table, drops its entry (the entries of the later blocks move up by one) and gives the 16 table bytes back. Unknown pointers are ignored.
pub fn sndmemi_free(m: &mut Mem, p: SndPtr) {
    let h = hdr(m);
    let cnt = i64::from(m.ri32(h + 0x1c));
    if cnt >= 0 {
        return;
    }
    let rel = p.wrapping_sub(m.r64(h));
    let t = m.r64(h + 8);
    let at = |i: i64| t.wrapping_add((i * 16).cast_unsigned());
    let mut i: i64 = 0;
    loop {
        if m.r64(at(i)) == rel {
            break;
        }
        i -= 1;
        if i <= cnt {
            return;
        }
    }
    let nc = (cnt.trunc::<i32>()).wrapping_add(1);
    m.wi32(h + 0x1c, nc);
    let top = m.ri32(h + 0x14).wrapping_add(16);
    m.wi32(h + 0x14, top);
    if nc >= i.trunc::<i32>() {
        return;
    }
    let mut k = i - 1;
    m.memcpy(at(i), at(i - 1), 16);
    let mut src = i - 2;
    loop {
        let c = i64::from(m.ri32(hdr(m) + 0x1c));
        if k <= c {
            return;
        }
        let t = m.r64(hdr(m) + 8);
        k -= 1;
        let s = t.wrapping_add((src * 16).cast_unsigned());
        m.memcpy(s + 16, s, 16);
        src -= 1;
    }
}

/// Maps `size` bytes anonymously with `mmap(0, size, PROT_READ|PROT_WRITE, MAP_ANON, -1, 0)`, then `mprotect(block, size, 0)` and records `size` in the region map under the block address. Returns the block, or 0 when mmap fails.
/// The flags are `MAP_ANON` alone, with neither `MAP_SHARED` nor `MAP_PRIVATE`, which Darwin's mmap rejects with EINVAL. On this platform the call therefore always fails and returns 0; observed behaviour is that sample conversion then writes through the null block.
/// The success path is kept for reference (a `PROT_NONE` block); [`mmap_anon`] says when it would run.
pub fn virtual_alloc(s: &mut Snd, _addr: SndPtr, size: i32, _ty: u64, _protect: u64) -> SndPtr {
    if !mmap_anon(size, MAP_ANON) {
        return 0;
    }
    let b = s.mem.alloc(i64::from(size).wrap::<usize>(), "VirtualAlloc");
    s.mem.protect_none(b, true);
    *va_region_map_index(s, b) = size;
    b
}

/// `MAP_SHARED`, `MAP_PRIVATE`, `MAP_ANON` (Darwin `<sys/mman.h>`).
const MAP_SHARED: u32 = 0x1;
const MAP_PRIVATE: u32 = 0x2;
const MAP_ANON: u32 = 0x1000;

/// Whether Darwin's `mmap(0, size, .., flags, -1, 0)` of an anonymous mapping succeeds: the
/// length (a sign-extended int) must be positive and one of `MAP_SHARED` / `MAP_PRIVATE` must
/// be given (EINVAL otherwise). Unlike the original game, the host's own out-of-memory failures
/// do not exist in the address space model.
fn mmap_anon(size: i32, flags: u32) -> bool {
    size > 0 && flags & (MAP_SHARED | MAP_PRIVATE) != 0
}

/// Munmaps a block returned by `virtual_alloc` (its size comes from the map) and erases it. Returns 0 for an unknown block, 1 otherwise.
pub fn virtual_free(s: &mut Snd, p: SndPtr, _size: i32, _ty: u64) -> i32 {
    if va_region_map_find(s, p).is_none() {
        return 0;
    }
    if !s.mem.free(p) {
        return 0;
    }
    va_region_map_erase(s, p);
    1
}

/// Returns the value stored for `key`, inserting 0 when absent.
pub fn va_region_map_index(s: &mut Snd, key: SndPtr) -> &mut i32 {
    s.va_region_map.entry(key).or_insert(0)
}

/// Returns the value for `key`, or `None` if absent.
pub fn va_region_map_find(s: &Snd, key: SndPtr) -> Option<i32> {
    s.va_region_map.get(&key).copied()
}

/// Removes `key` from the region map.
pub fn va_region_map_erase(s: &mut Snd, key: SndPtr) {
    s.va_region_map.remove(&key);
}

/// Frees every node; the map is torn down this way at exit.
pub fn va_region_map_destroy(s: &mut Snd) {
    s.va_region_map.clear();
}

/// Constructs the region map empty; here the map is dropped with the `Snd`.
pub fn cxx_global_var_init(s: &mut Snd) {
    s.va_region_map = std::collections::BTreeMap::default();
}

/// Static initializer for the module.
pub fn global_sub_i_smemman(s: &mut Snd) {
    cxx_global_var_init(s);
}

#[cfg(test)]
mod tests;
