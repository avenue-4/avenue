//! Saved rectangles of the colour or depth buffer, and copies of the colour buffer into a graphics buffer.
//! A buffer region is an `IDirectDrawSurface7` the size of the screen, created with the pixel format of the buffer it saves (an off-screen plain surface for colour, a plain z buffer for depth). Reading and drawing a region are blits between that surface and the device's buffer, which the Mac backend performs with glReadPixels / glDrawPixels. Handles are the index in the region vector plus one.
//! The region vector mirrors libc++'s storage: slots past the end keep what they held (`DeleteAllBufferRegions` only moves the end), because `IsBufferRegion`, `ReadBufferRegion` and `DrawBufferRegion` read past the end without a bounds check. Storage never written (fresh capacity) reads as zero here; otherwise it holds whatever the allocator left.

use std::rc::Rc;

use framework::math::Rect;

use super::d3d::{
    DDBLT_WAIT, DDERR_OUTOFVIDEOMEMORY, DDERR_WASSTILLDRAWING, DDLOCK_WAIT, DdSurfaceRef, SurfaceDesc2, ddscaps, ddsd,
};
use super::gdriver::{ContextFactory, GDriver};
use super::tex_convert::{DDPF_RGB, DdPixelFormat};
use crate::buffer::{BufferInterface, PixelBuffer};
use crate::color_type::{BufferColorType, ct};
use crate::simgl::driver::buffer_region as region_type;
use framework::cast::*;

/// `nSGLDX7::cGDriver::BufferRegionData` (32 bytes). f10 and f14 are only
/// ever zeroed.
#[derive(Clone, Debug, Default)]
pub struct BufferRegion {
    /// f0: the slot's index, -1 when free.
    pub id: i32,
    /// f4: eGDBufferRegionType.
    pub kind: u32,
    /// f8: the saved surface.
    pub surface: Option<DdSurfaceRef>,
    /// f18, f1c: the screen size when the region was made (the bounds
    /// `DrawBufferRegion` checks).
    pub width: u32,
    pub height: u32,
}

/// vector<BufferRegionData> (f308 begin, f310 end, f318 capacity end):
/// `storage` is the allocation, `len` the end.
#[derive(Clone, Debug, Default)]
pub struct RegionVector {
    storage: Vec<BufferRegion>,
    len: usize,
}

impl RegionVector {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The live slots.
    pub fn slots(&self) -> &[BufferRegion] {
        &self.storage[..self.len]
    }

    /// Slot `i` of the allocation, live or not (None past the allocation,
    /// where the original reads other heap memory).
    pub fn raw(&self, i: usize) -> Option<&BufferRegion> {
        self.storage.get(i)
    }

    fn raw_mut(&mut self, i: usize) -> &mut BufferRegion {
        &mut self.storage[i]
    }

    /// `push_back` with libc++'s growth (max(2 × capacity, size + 1)).
    fn push(&mut self, r: BufferRegion) {
        if self.len == self.storage.len() {
            let cap = (2 * self.storage.len()).max(self.len + 1);
            self.storage.resize(cap, BufferRegion::default());
        }
        self.storage[self.len] = r;
        self.len += 1;
    }

    /// `end = begin`: the slots stay in the allocation as they are.
    fn truncate(&mut self) {
        self.len = 0;
    }
}

/// Lock flag used by `copy_color_buffer` for its fills and its copy.
const LOCK_FILL: u32 = 0x8001;
const LOCK_COPY: u32 = 0x8080;

/// x × 255 / 31 (and / 63), the expansion `PixelCopy16_32`_* compute with a
/// multiply-shift division.
fn expand5(c: u32) -> u32 {
    c * 255 / 31
}

fn expand6(c: u32) -> u32 {
    c * 255 / 63
}

/// The 16-bit layouts `CopyColorBuffer` converts (by A, R, G, B masks).
#[derive(Clone, Copy)]
enum Copy16 {
    /// `PixelCopy16_32_565_8888` (any alpha mask), opaque.
    Rgb565,
    /// `PixelCopy16_32_555_8888` (no alpha), opaque.
    Rgb555,
    /// `PixelCopy16_32_1555_8888`: alpha from bit 15.
    Argb1555,
    /// `PixelCopy16_32_5551_8888`: alpha from bit 0.
    Rgba5551,
}

impl Copy16 {
    fn for_masks(pf: &DdPixelFormat) -> Option<Copy16> {
        match (pf.a, pf.r, pf.g, pf.b) {
            (_, 0xf800, 0x7e0, 0x1f) => Some(Copy16::Rgb565),
            (0, 0x7c00, 0x3e0, 0x1f) => Some(Copy16::Rgb555),
            (0x8000, 0x7c00, 0x3e0, 0x1f) => Some(Copy16::Argb1555),
            (1, 0xf800, 0x7c0, 0x3e) => Some(Copy16::Rgba5551),
            _ => None,
        }
    }

    /// One pixel to 0xAARRGGBB.
    fn convert(self, v: u32) -> u32 {
        match self {
            Copy16::Rgb565 => 0xff00_0000 | expand5(v >> 11) << 16 | expand6((v >> 5) & 0x3f) << 8 | expand5(v & 0x1f),
            Copy16::Rgb555 => {
                0xff00_0000 | expand5((v >> 10) & 0x1f) << 16 | expand5((v >> 5) & 0x1f) << 8 | expand5(v & 0x1f)
            }
            Copy16::Argb1555 => {
                (v >> 15).wrapping_neg() << 24
                    | expand5((v >> 10) & 0x1f) << 16
                    | expand5((v >> 5) & 0x1f) << 8
                    | expand5(v & 0x1f)
            }
            Copy16::Rgba5551 => {
                (v & 1).wrapping_neg() << 24
                    | expand5(v >> 11) << 16
                    | expand5((v >> 6) & 0x1f) << 8
                    | expand5((v >> 1) & 0x1f)
            }
        }
    }
}

impl<D: ContextFactory> GDriver<D> {
    // ------------------------------------------------------------------
    // GBufferRegionExtension
    // ------------------------------------------------------------------

    /// `cGDriver::BufferRegionEnabled`.
    pub fn buffer_region_enabled(&self) -> bool {
        true
    }

    /// `cGDriver::CanDoPartialRegionWrites` (what Render3D asks, through
    /// slot 9 of the extension, to allow partial backing-store saves).
    pub fn can_do_partial_region_writes(&self) -> bool {
        true
    }

    /// `cGDriver::CanDoOffsetReads`.
    pub fn can_do_offset_reads(&self) -> bool {
        true
    }

    /// `cGDriver::NewBufferRegion(type)`: takes the first free slot (or
    /// appends one) and creates a screen-sized surface with the pixel
    /// format of the buffer `kind` names: off-screen plain for colour, a
    /// plain z buffer otherwise, in video memory when that buffer is.
    /// Returns the handle (slot + 1), or 0; a slot whose surface could not
    /// be made stays free.
    pub fn new_buffer_region(&mut self, kind: u32) -> u32 {
        if self.device_lost {
            return 0;
        }
        let n = self.regions.len();
        let idx = self.regions.slots().iter().position(|r| r.id == -1).unwrap_or(n);
        if idx == n {
            self.regions.push(BufferRegion { id: -1, ..BufferRegion::default() });
        }
        let source = match kind {
            region_type::COLOR => self.render_target.clone(),
            region_type::DEPTH => self.z_buffer.clone(),
            _ => None,
        };
        if let Some(src) = source {
            // Only dwSize is set before GetPixelFormat fills the rest.
            let mut pf = DdPixelFormat { size: 32, ..DdPixelFormat::default() };
            if self.dev.get_pixel_format(&src, &mut pf) >= 0 {
                let mut desc = SurfaceDesc2 { size: 136, ..SurfaceDesc2::default() };
                if self.dev.get_surface_desc(&src, &mut desc) >= 0 {
                    let memory = if desc.caps & ddscaps::VIDEOMEMORY != 0 {
                        ddscaps::VIDEOMEMORY
                    } else {
                        ddscaps::SYSTEMMEMORY
                    };
                    let caps = if kind == region_type::COLOR { ddscaps::OFFSCREENPLAIN } else { ddscaps::ZBUFFER };
                    let nd = SurfaceDesc2 {
                        size: 136,
                        flags: ddsd::CAPS | ddsd::HEIGHT | ddsd::WIDTH | ddsd::PIXELFORMAT,
                        height: desc.height,
                        width: desc.width,
                        pf,
                        caps: caps | memory,
                        ..SurfaceDesc2::default()
                    };
                    let mut made = self.dev.create_surface(&nd);
                    if matches!(made, Err(DDERR_OUTOFVIDEOMEMORY)) {
                        self.dev.evict_managed_textures();
                        made = self.dev.create_surface(&nd);
                    }
                    self.regions.raw_mut(idx).surface = made.ok();
                }
            }
        }
        let (w, h) = (self.screen_width, self.screen_height);
        let slot = self.regions.raw_mut(idx);
        if slot.surface.is_none() {
            return 0;
        }
        slot.id = idx.trunc::<i32>();
        slot.kind = kind;
        slot.width = w;
        slot.height = h;
        idx.trunc::<u32>() + 1
    }

    /// `cGDriver::DeleteBufferRegion(handle)`: releases the surface and
    /// frees the slot, when the handle names a live region.
    pub fn delete_buffer_region(&mut self, handle: u32) -> bool {
        let i = handle.wrapping_sub(1);
        if self.regions.len() as u64 <= u64::from(i)
            || self.regions.raw(i as usize).map(|r| r.id) != Some(i.cast_signed())
        {
            return false;
        }
        let slot = self.regions.raw_mut(i as usize);
        let surface = slot.surface.take();
        *slot = BufferRegion { id: -1, ..BufferRegion::default() };
        if let Some(s) = surface {
            self.dev.release_surface(s);
        }
        true
    }

    /// `cGDriver::IsBufferRegion(handle)`: the slot's id is its index. The
    /// original's bounds check lets the slot just past the end through (it
    /// reads `count >= index`), so a region deleted by
    /// `DeleteAllBufferRegions` can still answer true. When that slot is past
    /// the allocation the original reads other heap memory, or goes
    /// through a null vector before any slot was allocated (a crash);
    /// false here.
    pub fn is_buffer_region(&self, handle: u32) -> bool {
        let i = handle.wrapping_sub(1);
        if (self.regions.len() as u64) < u64::from(i) {
            return false;
        }
        self.regions.raw(i as usize).is_some_and(|r| r.id == i.cast_signed())
    }

    /// The buffer a region of `kind` saves (f298, f2a0; f2a8 for stencil is
    /// never set); `None` when the kind has no buffer.
    fn region_buffer(&self, kind: u32) -> Option<DdSurfaceRef> {
        match kind {
            region_type::COLOR => self.render_target.clone(),
            region_type::DEPTH => self.z_buffer.clone(),
            _ => None,
        }
    }

    /// The error bookkeeping after `cPrimitiveManager::Flush` in the region
    /// and snapshot methods.
    fn flush_for_blt(&mut self) {
        let hr = self.flush_queue();
        self.note(hr);
    }

    /// `cGDriver::ReadBufferRegion(handle`, x, y, w, h, srcX, srcY): saves the
    /// w×h rectangle of the buffer at (srcX, srcY) into the region at
    /// (x, y) — a Blt onto the saved surface. The rectangle must fit in the
    /// screen at (x, y) (unsigned comparisons); the handle is not checked
    /// (a slot past the allocation, where the original reads other memory,
    /// fails here).
    #[allow(clippy::too_many_arguments)]
    pub fn read_buffer_region(&mut self, handle: u32, x: i32, y: i32, w: i32, h: i32, src_x: i32, src_y: i32) -> bool {
        if self.device_lost || (x | y) < 0 {
            return false;
        }
        let right = w.wrapping_add(x);
        let bottom = h.wrapping_add(y);
        if right.cast_unsigned() > self.screen_width || bottom.cast_unsigned() > self.screen_height {
            return false;
        }
        self.flush_for_blt();
        let Some(slot) = self.regions.raw(handle.wrapping_sub(1) as usize) else { return false };
        let Some(saved) = slot.surface.clone() else { return false };
        let Some(buffer) = self.region_buffer(slot.kind) else { return false };
        let dst = Rect::new(x, y, right, bottom);
        let src = Rect::new(src_x, src_y, src_x.wrapping_add(w), src_y.wrapping_add(h));
        self.dev.blt_surface(&saved, &dst, &buffer, &src, DDBLT_WAIT) >= 0
    }

    /// `cGDriver::DrawBufferRegion(handle`, x, y, w, h, dstX, dstY): puts the
    /// w×h rectangle of the region at (x, y) back into the buffer at
    /// (dstX, dstY). Besides the screen it must fit the region's own size,
    /// and the device must have a z buffer (whatever the region's type).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_buffer_region(&mut self, handle: u32, x: i32, y: i32, w: i32, h: i32, dst_x: i32, dst_y: i32) -> bool {
        if self.device_lost || (x | y) < 0 {
            return false;
        }
        let right = w.wrapping_add(x);
        let bottom = h.wrapping_add(y);
        if right.cast_unsigned() > self.screen_width || bottom.cast_unsigned() > self.screen_height {
            return false;
        }
        let i = handle.wrapping_sub(1) as usize;
        let Some(slot) = self.regions.raw(i) else { return false };
        if right > slot.width.cast_signed() || bottom > slot.height.cast_signed() {
            return false;
        }
        self.flush_for_blt();
        let Some(slot) = self.regions.raw(i) else { return false };
        let Some(saved) = slot.surface.clone() else { return false };
        if self.z_buffer.is_none() {
            return false;
        }
        let Some(buffer) = self.region_buffer(slot.kind) else { return false };
        let dst = Rect::new(dst_x, dst_y, dst_x.wrapping_add(w), dst_y.wrapping_add(h));
        let src = Rect::new(x, y, right, bottom);
        self.dev.blt_surface(&buffer, &dst, &saved, &src, DDBLT_WAIT) >= 0
    }

    /// `cGDriver::DeleteAllBufferRegions` (virtual, also run by
    /// Cleanup3DEnvironment): releases every region's surface, empties the
    /// vector and pushes one zeroed slot — whose id 0 makes handle 1 look
    /// like a live region (IsBufferRegion(1) is true, `NewBufferRegion`
    /// starts at handle 2) until it is deleted.
    pub fn delete_all_buffer_regions(&mut self) -> bool {
        for i in 0..self.regions.len() {
            if let Some(s) = self.regions.raw_mut(i).surface.take() {
                self.dev.release_surface(s);
            }
        }
        self.regions.truncate();
        self.regions.push(BufferRegion::default());
        true
    }

    // ------------------------------------------------------------------
    // GSnapshotExtension
    // ------------------------------------------------------------------

    /// `copy_color_buffer(x, y, w, h, buffer)`: copies the colour buffer's (x, y, w, h) rectangle (clipped to the screen) to the top left of `buffer`, creating one when none is given, and initialised as w×h A8R8G8B8 when it is not ready (an initialised buffer smaller than the rectangle keeps its size, a larger one too). Returns that buffer (the one passed in when the render target does not lock).
    /// The first call per driver checks that the render target locks at all and returns None for good when it does not. The buffer is first filled with opaque black unless the copy covers it, a test that holds almost never (`y + bottom + height == 0`). Only 16-, 24- and 32-bit RGB targets are copied; others fill the buffer with 0xFF00FFFF. 24-bit pixels are stored as bytes FF, B, G, R.
    /// A new buffer is made directly when a graphic system is registered, and None otherwise. A null render target also yields None. A rectangle starting at or beyond the screen's right or bottom edge copies nothing, since a negative count would otherwise run on.
    pub fn copy_color_buffer(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        buffer: Option<Rc<dyn BufferInterface>>,
    ) -> Option<Rc<dyn BufferInterface>> {
        if self.device_lost {
            return None;
        }
        self.flush_for_blt();
        let rt = self.render_target.clone()?;
        if !self.color_lock_probed {
            let mut desc = SurfaceDesc2 { size: 136, ..SurfaceDesc2::default() };
            let ok = self.lock_waiting(&rt, &mut desc) >= 0;
            if ok {
                self.dev.unlock_surface(&rt);
            }
            self.color_lock_ok = ok;
            self.color_lock_probed = true;
        }
        if !self.color_lock_ok {
            return None;
        }
        let x1 = w.wrapping_add(x);
        let mut desc = SurfaceDesc2 { size: 136, ..SurfaceDesc2::default() };
        if self.lock_waiting(&rt, &mut desc) < 0 {
            return buffer;
        }
        let (mut buf_w, mut buf_h) = (w, h);
        let mut buffer = buffer;
        match &buffer {
            Some(b) => {
                if b.is_ready() {
                    let (bw, bh) = (b.width().cast_signed(), b.height().cast_signed());
                    if bw >= buf_w {
                        buf_w = bw;
                    }
                    buf_h = if bh < h { h } else { bh };
                }
            }
            None => {
                if crate::services::graphic_system().is_some() {
                    let b: Rc<dyn BufferInterface> = PixelBuffer::new();
                    buffer = Some(b);
                }
            }
        }
        let Some(b) = buffer.clone() else {
            self.dev.unlock_surface(&rt);
            return None;
        };
        let (screen_h, screen_w) = (desc.height.cast_signed(), desc.width.cast_signed());
        if !b.is_ready()
            && !b.init(buf_w.cast_unsigned(), buf_h.cast_unsigned(), BufferColorType::new(ct::ARGB8888, 32))
        {
            self.dev.unlock_surface(&rt);
            return buffer;
        }
        let y1 = h.wrapping_add(y);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = x1.min(screen_w);
        let y1 = y1.min(screen_h);
        let covers = (x | y) >= 0 && x1 == buf_w.wrapping_add(x) && y.wrapping_add(y1).wrapping_add(buf_h) == 0;
        if !covers && b.lock(LOCK_FILL) {
            b.fill_all(0xff00_0000, None);
            b.unlock(LOCK_FILL);
        }
        let bits = desc.pf.bits;
        let rgb = bits <= 32 && (0x1_0101_0000u64 >> bits) & 1 != 0 && desc.pf.flags & DDPF_RGB != 0;
        if !rgb {
            if b.lock(LOCK_FILL) {
                b.fill_all(0xff00_ffff, None);
                b.unlock(LOCK_FILL);
            }
        } else if b.lock(LOCK_COPY) {
            self.copy_rows(&rt, &desc, b.as_ref(), [x0, y0, x1, y1]);
            b.unlock(LOCK_COPY);
        }
        self.dev.unlock_surface(&rt);
        buffer
    }

    /// Lock(NULL, desc, `DDLOCK_WAIT`) again while `DDERR_WASSTILLDRAWING`.
    fn lock_waiting(&mut self, s: &DdSurfaceRef, desc: &mut SurfaceDesc2) -> i32 {
        loop {
            let hr = self.dev.lock_surface(s, None, desc, DDLOCK_WAIT);
            if hr != DDERR_WASSTILLDRAWING {
                return hr;
            }
        }
    }

    /// The copy loop of `copy_rows`: rows of the locked target from (x0, y0) to the buffer's first rows, converted by bit count. Each row writes its `cw` 4-byte pixels with no bound, and the rows stop once the row pointer reaches bits + ch × stride. A row wider than the buffer's stride therefore spills into the rows after it (the next row then writes over the spill), the last one into the rows below the rectangle. Past the end of the buffer the writes would run on into the heap; here they stop there.
    fn copy_rows(&self, rt: &DdSurfaceRef, desc: &SurfaceDesc2, b: &dyn BufferInterface, r: [i32; 4]) {
        let [x0, y0, x1, y1] = r;
        let cw = x1.wrapping_sub(x0);
        let ch = y1.wrapping_sub(y0);
        let stride = b.get_color_surface_stride();
        let rows_end = ch.wrapping_mul(stride);
        if rows_end == 0 || cw < 0 || ch < 0 || stride <= 0 {
            return;
        }
        let dst_bits = b.get_color_surface_bits();
        if dst_bits.is_null() {
            return;
        }
        // SAFETY: the buffer is locked; its surface is `stride` bytes per row for its `height` rows.
        let dst = unsafe { std::slice::from_raw_parts_mut(dst_bits, stride.wrap::<usize>() * b.height() as usize) };
        let s = rt.borrow();
        let mem = &s.memory;
        let pitch = desc.pitch as isize;
        let bpp = match desc.pf.bits {
            24 => 3,
            16 => 2,
            _ => 4,
        };
        let copy16 = Copy16::for_masks(&desc.pf);
        if desc.pf.bits == 16 && copy16.is_none() {
            return;
        }
        let mut src_row = desc.surface.cast_signed() + y0 as isize * pitch + x0 as isize * bpp;
        let mut d = 0usize;
        while d < rows_end.wrap::<usize>() {
            for k in 0..cw.wrap::<usize>() {
                let si = src_row + (k * bpp.cast_unsigned()).cast_signed();
                let di = d + k * 4;
                if si < 0 || si.cast_unsigned() + bpp.cast_unsigned() > mem.len() || di + 4 > dst.len() {
                    return;
                }
                let si = si.cast_unsigned();
                let px = &mem[si..si + bpp.cast_unsigned()];
                let out = match desc.pf.bits {
                    24 => [0xff, px[0], px[1], px[2]],
                    16 => copy16.map_or(0, |c| c.convert(u32::from(u16::from_le_bytes([px[0], px[1]])))).to_le_bytes(),
                    _ => [px[0], px[1], px[2], px[3]],
                };
                dst[di..di + 4].copy_from_slice(&out);
            }
            d += stride.wrap::<usize>();
            src_row += pitch;
        }
    }
}
