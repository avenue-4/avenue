//! A read-only memory map of a DBPF file, used only in Avenue. It makes a read of a read-only
//! [`super::PackedFileSegment`] a slice copy instead of a `seek` + `read` pair. The bytes are the
//! file's, so what the reads return is unchanged.
//!
//! Safety invariant of every mapping: the file is never truncated while it is mapped. The only
//! in-place writer of DBPF files is `PackedFileWriter` (`db_segment_write.rs`); a path it opens
//! is marked written first ([`super::note_path_written`]), which unmaps every live mapping of that
//! path and keeps the path from being mapped again on this thread. Unix only; elsewhere
//! [`MmapRegion::map`] is always `None` and the reads stay on `File::read`.

#[cfg(unix)]
use std::fs::File;

/// A `PROT_READ`, `MAP_PRIVATE` mapping of a whole file, unmapped on drop.
#[cfg(unix)]
pub(crate) struct MmapRegion {
    ptr: *const u8,
    len: usize,
}

// SAFETY: the mapping is `PROT_READ` and never written through; the pointer is owned by the region
// (unmapped once, in Drop), so moving the region to another thread, or reading it from several,
// is the same as sharing a `&[u8]`.
#[cfg(unix)]
unsafe impl Send for MmapRegion {}
// SAFETY: see the `Send` impl; every access is a read of immutable bytes.
#[cfg(unix)]
unsafe impl Sync for MmapRegion {}

#[cfg(unix)]
impl MmapRegion {
    /// Maps the first `len` bytes of `f` (its size). `None` when `len` is 0 or does not fit a
    /// `usize`, or when `mmap` fails: the caller reads through the file then.
    pub(crate) fn map(f: &File, len: u64) -> Option<Self> {
        use std::os::fd::AsRawFd as _;
        let len = usize::try_from(len).ok().filter(|&n| n != 0)?;
        // SAFETY: a fresh read-only private mapping chosen by the kernel (null hint); `f` is an
        // open descriptor for the whole call. The mapping outlives neither `Self` (munmap in
        // Drop) nor the file's size (module invariant), and nothing writes through it.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
        if p == libc::MAP_FAILED || p.is_null() {
            return None;
        }
        Some(MmapRegion { ptr: p.cast::<u8>().cast_const(), len })
    }

    /// The mapped bytes.
    pub(crate) fn as_slice(&self) -> &[u8] {
        // SAFETY: `ptr` is a live `PROT_READ` mapping of `len` bytes (it is unmapped only in
        // Drop, which needs `&mut self`); the file is not truncated while mapped (module
        // invariant), so every page is backed; the bytes are never written through this
        // process's mapping.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

#[cfg(unix)]
impl Drop for MmapRegion {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`len` are exactly what `mmap` returned and they are unmapped once; no
        // slice of the region outlives `&self`.
        unsafe {
            libc::munmap(self.ptr.cast_mut().cast::<libc::c_void>(), self.len);
        }
    }
}

/// The fallback where memory maps are not available: it never maps, so the reads stay on `File::read`. It is plain
/// code that builds on every OS (only Unix does not use it) so that it is tested everywhere.
pub(crate) mod unmapped {
    use std::fs::File;

    /// A region that cannot exist: there is no value of it, so `as_slice` has nothing to return.
    pub(crate) struct UnmappedRegion(std::convert::Infallible);

    #[cfg_attr(unix, allow(dead_code, reason = "Unix maps for real; only the tests use the fallback there"))]
    impl UnmappedRegion {
        pub(crate) fn map(_f: &File, _len: u64) -> Option<Self> {
            None
        }

        pub(crate) fn as_slice(&self) -> &[u8] {
            match self.0 {}
        }
    }
}

#[cfg(not(unix))]
pub(crate) use unmapped::UnmappedRegion as MmapRegion;

impl MmapRegion {
    /// `len` bytes at `at`, `None` when the span is not inside the mapping.
    pub(crate) fn span(&self, at: u64, len: u32) -> Option<&[u8]> {
        let s = self.as_slice();
        let at = usize::try_from(at).ok()?;
        let end = at.checked_add(len as usize)?;
        s.get(at..end)
    }
}
