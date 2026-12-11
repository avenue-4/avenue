//! Bounds-checked raw access to locked buffer surfaces, and the x86-style conversions the arithmetic relies on.
//! The blit loops walk pointers without any bounds checks. Here every access goes through [`Surf`], which allows exactly the bytes of the surface (stride × height). Where a walk reads or writes past them, the `get*` accessors read 0 and the `put*` ones drop the store, byte by byte, so a walk carries on and loses only the accesses that fall outside. The `r*` / `w*` accessors report such an access instead ([`OutOfBounds`]), for callers that treat it differently.
//! [`progression_in`] and [`for_rows_in`] find the steps of a walk that can touch a surface, so that the loops skip the rest of a walk (which only touches memory outside the surface) without running it.

use crate::buffer::BufferInterface;

/// Lock flags passed to Lock and Unlock by every blit function (0x8040: write, so each lock bumps the change counter).
pub(crate) const LOCK_BLIT: u32 = 0x8040;

/// An access fell outside the surface.
#[derive(Debug)]
pub(crate) struct OutOfBounds;

/// The pixel memory of one buffer, as `GetColorSurfaceBits` /
/// `GetColorSurfaceStride` describe it.
#[derive(Clone, Copy)]
pub(crate) struct Surf {
    base: *mut u8,
    len: i64,
}

impl Surf {
    pub(crate) fn of(buffer: &dyn BufferInterface) -> Surf {
        let base = buffer.get_color_surface_bits();
        let stride = i64::from(buffer.get_color_surface_stride());
        let len = if base.is_null() || stride <= 0 { 0 } else { stride * i64::from(buffer.height()) };
        Surf { base, len }
    }

    /// Size of the surface in bytes (0 without one).
    #[inline]
    pub(crate) fn len(&self) -> i64 {
        self.len
    }

    /// The `n` bytes at `off` when they lie inside the surface.
    #[inline]
    fn span(&self, off: i64, n: usize) -> Result<&mut [u8], OutOfBounds> {
        if off >= 0 && off <= self.len - n.wrap::<i64>() {
            // SAFETY: `off..off + n` lies inside the surface (`len` is zero without one), which `base` points to; the
            // slice is used immediately and never kept next to another one over the same bytes.
            Ok(unsafe { std::slice::from_raw_parts_mut(self.base.add(off.wrap::<usize>()), n) })
        } else {
            Err(OutOfBounds)
        }
    }

    /// The byte at `off` when it lies inside the surface.
    #[inline]
    fn byte(&self, off: i64) -> u8 {
        self.r8(off).unwrap_or(0)
    }

    /// Stores the byte at `off` when it lies inside the surface.
    #[inline]
    fn set_byte(&self, off: i64, v: u8) {
        let _ = self.w8(off, v);
    }

    /// `N` little-endian bytes at `off`; those outside the surface read 0.
    #[inline]
    fn get_n<const N: usize>(&self, off: i64) -> [u8; N] {
        match self.span(off, N) {
            Ok(bytes) => std::array::from_fn(|i| bytes[i]),
            Err(_) => std::array::from_fn(|i| self.byte(off.wrapping_add(i.wrap::<i64>()))),
        }
    }

    /// Stores `N` bytes at `off`, dropping those outside the surface.
    #[inline]
    fn put_n<const N: usize>(&self, off: i64, v: [u8; N]) {
        match self.span(off, N) {
            Ok(bytes) => bytes.copy_from_slice(&v),
            Err(_) => {
                for (i, b) in v.into_iter().enumerate() {
                    self.set_byte(off.wrapping_add(i.wrap::<i64>()), b);
                }
            }
        }
    }

    #[inline]
    pub(crate) fn get8(&self, off: i64) -> u8 {
        self.byte(off)
    }

    #[inline]
    pub(crate) fn get16(&self, off: i64) -> u16 {
        u16::from_le_bytes(self.get_n(off))
    }

    #[inline]
    pub(crate) fn get32(&self, off: i64) -> u32 {
        u32::from_le_bytes(self.get_n(off))
    }

    #[inline]
    pub(crate) fn put16(&self, off: i64, v: u16) {
        self.put_n(off, v.to_le_bytes());
    }

    #[inline]
    pub(crate) fn put32(&self, off: i64, v: u32) {
        self.put_n(off, v.to_le_bytes());
    }

    /// `n` zero bytes at `off` (the original's bzero of a span), the part
    /// inside the surface.
    pub(crate) fn zero(&self, off: i64, n: i64) {
        let lo = off.max(0);
        let hi = off.saturating_add(n.max(0)).min(self.len);
        if lo < hi
            && let Ok(bytes) = self.span(lo, (hi - lo).wrap::<usize>())
        {
            bytes.fill(0);
        }
    }

    #[inline]
    pub(crate) fn r8(&self, off: i64) -> Result<u8, OutOfBounds> {
        Ok(self.span(off, 1)?[0])
    }

    #[inline]
    pub(crate) fn w8(&self, off: i64, v: u8) -> Result<(), OutOfBounds> {
        self.span(off, 1)?[0] = v;
        Ok(())
    }

    #[inline]
    pub(crate) fn r16(&self, off: i64) -> Result<u16, OutOfBounds> {
        Ok(u16::from_le_bytes(self.get_exact(off)?))
    }

    #[inline]
    pub(crate) fn w16(&self, off: i64, v: u16) -> Result<(), OutOfBounds> {
        self.span(off, 2)?.copy_from_slice(&v.to_le_bytes());
        Ok(())
    }

    #[inline]
    pub(crate) fn r32(&self, off: i64) -> Result<u32, OutOfBounds> {
        Ok(u32::from_le_bytes(self.get_exact(off)?))
    }

    #[inline]
    pub(crate) fn w32(&self, off: i64, v: u32) -> Result<(), OutOfBounds> {
        self.span(off, 4)?.copy_from_slice(&v.to_le_bytes());
        Ok(())
    }

    /// `N` bytes at `off`, or an error when any lies outside the surface.
    #[inline]
    fn get_exact<const N: usize>(&self, off: i64) -> Result<[u8; N], OutOfBounds> {
        let bytes = self.span(off, N)?;
        Ok(std::array::from_fn(|i| bytes[i]))
    }
}

/// Floor of `a / b` for `b > 0`.
fn floor_div(a: i128, b: i128) -> i128 {
    a.div_euclid(b)
}

/// The steps `k` in `0..n` of the walk `start + k * step` (byte offsets)
/// whose `size`-byte access touches a surface of `len` bytes, as `lo..hi`
/// (empty when there are none). They are consecutive whatever the sign of
/// `step`; with a `step` of 0 either all steps touch it or none does.
pub(crate) fn progression_in(start: i64, step: i64, n: u64, size: i64, len: i64) -> (u64, u64) {
    let (start, step, n, size, len) =
        (i128::from(start), i128::from(step), i128::from(n), i128::from(size), i128::from(len));
    // Step k touches the surface when start + k * step lies in
    // (-size, len): the access ends after byte 0 and starts before `len`.
    // Three-way split on the sign of `step`; each branch has its own formula.
    #[allow(clippy::comparison_chain)]
    let (lo, hi) = if step == 0 {
        if start > -size && start < len { (0, n) } else { (0, 0) }
    } else if step > 0 {
        (floor_div(-size - start, step) + 1, -floor_div(start - len, step))
    } else {
        let s = -step;
        (floor_div(start - len, s) + 1, -floor_div(-size - start, s))
    };
    let lo = lo.clamp(0, n);
    let hi = hi.clamp(lo, n);
    (lo.trunc::<u64>(), hi.trunc::<u64>())
}

/// Calls `f(r, x0, x1)` for each row `r` in `0..rows` of a rectangle walk
/// whose row `r` starts `d0 + r * dstep` bytes into the destination `d`
/// and holds `w` pixels of `px` bytes, when some of those pixels touch
/// the surface: `x0..x1` are those pixels. Rows that lie wholly outside
/// are skipped without being visited (the blits only store into the
/// destination, so a pixel outside it has no effect).
pub(crate) fn for_rows_in(d: &Surf, d0: i64, dstep: i64, rows: u64, w: u64, px: i64, mut f: impl FnMut(i64, i64, i64)) {
    let len = d.len();
    if len == 0 || rows == 0 || w == 0 {
        return;
    }
    // A row touches the surface when its bytes d_r .. d_r + px * w overlap
    // 0 .. len: the steps of the progression d0 + r * dstep with an access
    // `px * w` bytes long.
    let row_bytes = (i128::from(px) * i128::from(w)).min(i128::from(i64::MAX)).trunc::<i64>();
    let (r0, r1) = progression_in(d0, dstep, rows, row_bytes, len);
    for r in r0..r1 {
        let d_r = d0.wrapping_add((r.cast_signed()).wrapping_mul(dstep));
        let (x0, x1) = progression_in(d_r, px, w, px, len);
        if x0 < x1 {
            f(r.cast_signed(), x0.cast_signed(), x1.cast_signed());
        }
    }
}

/// Byte offset of pixel (x, y) of a 16-bit surface as the loops compute
/// it: `2 * x` sign-extended plus `2 * (y * pitch)` with the product taken
/// in 32 bits and zero-extended (`imull` then an index register).
#[inline]
pub(crate) fn offset16(x: i32, y: i32, pitch: u32) -> i64 {
    2 * i64::from(x) + 2 * i64::from((y.cast_unsigned()).wrapping_mul(pitch))
}

/// The same for an 8-bit surface (`pitch` = stride in bytes).
#[inline]
pub(crate) fn offset8(x: i32, y: i32, pitch: u32) -> i64 {
    i64::from(x) + i64::from((y.cast_unsigned()).wrapping_mul(pitch))
}

pub(crate) use framework::x86::cvttss2si as cvtt_i32;

use framework::cast::*;
pub(crate) use framework::x86::cvttss2si64 as cvtt_i64;

#[cfg(test)]
mod tests;
