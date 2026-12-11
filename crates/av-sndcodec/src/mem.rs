//! The flat little-endian address space the library's C code runs over.
//!
//! A pointer is a [`SndPtr`] (`u64`, the `x86_64` pointer width). Memory is a set of non-overlapping
//! regions: the library globals at their ORIGINAL addresses (`globals.rs`), the SNDSYSI heap the game
//! hands to `SNDSYSI_init`, each malloc/`_VirtualAlloc` block (placed at synthetic addresses from
//! [`HEAP_BASE`] up, 16-byte aligned like the Mac malloc, one page apart) and external regions over
//! caller-owned bytes (AEMS system data, module banks). An access must lie inside one region;
//! anything else panics with the address, the port's equivalent of the original's SIGSEGV.

use framework::cast::*;
use std::collections::BTreeMap;

/// A pointer of the original (`x86_64)`: an address in [`Mem`].
pub type SndPtr = u64;

/// First synthetic address handed out by [`Mem::alloc`]; placed above every address used by the game image's globals so a global and a heap block never collide.
pub const HEAP_BASE: SndPtr = 0x0000_0002_0000_0000;

/// Base address of the library image. The library's globals and function handles keep the fixed layout its code assumes (cross-symbol writes, pointers stored in the data tables), expressed as offsets from this one base.
pub const IMAGE_BASE: SndPtr = 1 << 32;

/// One mapped range.
#[derive(Clone, Debug)]
pub struct Region {
    pub name: String,
    pub bytes: Vec<u8>,
    /// Mapped with `PROT_NONE` (no access permissions): any access panics.
    pub no_access: bool,
}

/// The address space.
#[derive(Clone, Debug, Default)]
pub struct Mem {
    regions: BTreeMap<SndPtr, Region>,
    next: SndPtr,
}

impl Mem {
    pub fn new() -> Self {
        Mem { regions: BTreeMap::new(), next: HEAP_BASE }
    }

    /// Maps `size` zero bytes at the fixed address `base`. Panics when it overlaps a region.
    pub fn map(&mut self, base: SndPtr, size: usize, name: &str) -> SndPtr {
        self.map_bytes(base, vec![0; size], name)
    }

    /// Maps `bytes` at the fixed address `base`. Panics when it overlaps a region.
    pub fn map_bytes(&mut self, base: SndPtr, bytes: Vec<u8>, name: &str) -> SndPtr {
        let end = base + bytes.len() as u64;
        if let Some((&b, r)) = self.regions.range(..end).next_back() {
            assert!(b + r.bytes.len() as u64 <= base, "region {name} at {base:#x} overlaps {} at {b:#x}", r.name);
        }
        self.regions.insert(base, Region { name: name.to_string(), bytes, no_access: false });
        base
    }

    /// malloc: `size` zero bytes at the next synthetic address (16-byte aligned; consecutive blocks
    /// are one page apart so an overrun hits unmapped memory). Returns the block address.
    pub fn alloc(&mut self, size: usize, name: &str) -> SndPtr {
        self.alloc_bytes(vec![0; size], name)
    }

    /// Like [`Mem::alloc`] over the given bytes (an external region over caller-owned data).
    pub fn alloc_bytes(&mut self, bytes: Vec<u8>, name: &str) -> SndPtr {
        let base = self.next;
        let len = bytes.len() as u64;
        self.next = (base + len + 0x1fff) & !0xfff;
        self.map_bytes(base, bytes, name)
    }

    /// free/munmap: removes the region that starts at `base`. Returns false when none starts there.
    pub fn free(&mut self, base: SndPtr) -> bool {
        self.regions.remove(&base).is_some()
    }

    /// Marks the region that starts at `base` as `PROT_NONE` (or accessible again).
    pub fn protect_none(&mut self, base: SndPtr, none: bool) {
        self.regions.get_mut(&base).unwrap_or_else(|| panic!("no region at {base:#x}")).no_access = none;
    }

    /// The region containing `addr`: its base and contents.
    pub fn region(&self, addr: SndPtr) -> Option<(SndPtr, &Region)> {
        let (&b, r) = self.regions.range(..=addr).next_back()?;
        (addr < b + r.bytes.len() as u64).then_some((b, r))
    }

    /// Whether `len` bytes at `addr` are mapped and accessible.
    /// Number of mapped regions (tests check that a call released what it mapped).
    pub fn region_count(&self) -> usize {
        self.regions.len()
    }

    pub fn is_mapped(&self, addr: SndPtr, len: usize) -> bool {
        self.region(addr).is_some_and(|(b, r)| !r.no_access && addr + len as u64 <= b + r.bytes.len() as u64)
    }

    fn locate(&self, addr: SndPtr, len: usize) -> (SndPtr, usize) {
        match self.regions.range(..=addr).next_back() {
            Some((&b, r)) if addr.checked_add(len as u64).is_some_and(|e| e <= b + r.bytes.len() as u64) => {
                assert!(!r.no_access, "access to {addr:#x} in PROT_NONE region {} (the original faults)", r.name);
                (b, (addr - b).wrap::<usize>())
            }
            _ => panic!("bad access: {len} bytes at {addr:#x} (unmapped; the original faults)"),
        }
    }

    /// `len` bytes at `addr`.
    pub fn bytes(&self, addr: SndPtr, len: usize) -> &[u8] {
        let (b, o) = self.locate(addr, len);
        &self.regions[&b].bytes[o..o + len]
    }

    /// `len` bytes at `addr`, writable.
    pub fn bytes_mut(&mut self, addr: SndPtr, len: usize) -> &mut [u8] {
        let (b, o) = self.locate(addr, len);
        &mut self.regions.get_mut(&b).unwrap().bytes[o..o + len]
    }

    fn rd<const N: usize>(&self, addr: SndPtr) -> [u8; N] {
        self.bytes(addr, N).try_into().unwrap()
    }

    pub fn r8(&self, a: SndPtr) -> u8 {
        self.rd::<1>(a)[0]
    }
    pub fn r16(&self, a: SndPtr) -> u16 {
        u16::from_le_bytes(self.rd(a))
    }
    pub fn r32(&self, a: SndPtr) -> u32 {
        u32::from_le_bytes(self.rd(a))
    }
    pub fn r64(&self, a: SndPtr) -> u64 {
        u64::from_le_bytes(self.rd(a))
    }
    pub fn ri8(&self, a: SndPtr) -> i8 {
        self.r8(a).cast_signed()
    }
    pub fn ri16(&self, a: SndPtr) -> i16 {
        self.r16(a).cast_signed()
    }
    pub fn ri32(&self, a: SndPtr) -> i32 {
        self.r32(a).cast_signed()
    }
    pub fn ri64(&self, a: SndPtr) -> i64 {
        self.r64(a).cast_signed()
    }
    pub fn rf32(&self, a: SndPtr) -> f32 {
        f32::from_bits(self.r32(a))
    }

    pub fn w8(&mut self, a: SndPtr, v: u8) {
        self.bytes_mut(a, 1)[0] = v;
    }
    pub fn w16(&mut self, a: SndPtr, v: u16) {
        self.bytes_mut(a, 2).copy_from_slice(&v.to_le_bytes());
    }
    pub fn w32(&mut self, a: SndPtr, v: u32) {
        self.bytes_mut(a, 4).copy_from_slice(&v.to_le_bytes());
    }
    pub fn w64(&mut self, a: SndPtr, v: u64) {
        self.bytes_mut(a, 8).copy_from_slice(&v.to_le_bytes());
    }
    pub fn wi8(&mut self, a: SndPtr, v: i8) {
        self.w8(a, v.cast_unsigned());
    }
    pub fn wi16(&mut self, a: SndPtr, v: i16) {
        self.w16(a, v.cast_unsigned());
    }
    pub fn wi32(&mut self, a: SndPtr, v: i32) {
        self.w32(a, v.cast_unsigned());
    }
    pub fn wf32(&mut self, a: SndPtr, v: f32) {
        self.w32(a, v.to_bits());
    }

    /// memcpy (and memmove: the copy goes through a temporary).
    pub fn memcpy(&mut self, dst: SndPtr, src: SndPtr, n: usize) {
        if n == 0 {
            return;
        }
        let tmp = self.bytes(src, n).to_vec();
        self.bytes_mut(dst, n).copy_from_slice(&tmp);
    }

    /// memset.
    pub fn memset(&mut self, dst: SndPtr, v: u8, n: usize) {
        if n == 0 {
            return;
        }
        self.bytes_mut(dst, n).fill(v);
    }

    /// Copies `data` to `dst`.
    pub fn write_bytes(&mut self, dst: SndPtr, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.bytes_mut(dst, bytes.len()).copy_from_slice(bytes);
    }
}

#[cfg(test)]
mod tests;
