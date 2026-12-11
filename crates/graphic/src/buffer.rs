//! Buffer interface and its concrete implementation. Fields: an initialized flag; the color type (type and bits per pixel); the area rect (0, 0, w, h); the transparent color; flags (bit 1 = has transparency); a ref count; a change counter; the shade color (-1 = none); a lock count; bytes per pixel, set by surfaces; the color surface pointer and stride; lock flags; and the hardware cache.

use std::cell::{RefCell, UnsafeCell};
use std::rc::{Rc, Weak};

use framework::Object;
use framework::math::Rect;

use crate::blitter::get_pixel_blitter;
use crate::color_type::{BufferColorType, ct, table_bytes_per_pixel, table_color_mask};
use framework::cast::*;

use crate::surface::{BltInfo, BufferSurfaceDesc};

/// Flag bit that marks a write lock. Lock bumps the change counter when the flags are negative as a 16-bit value.
pub const LOCK_WRITE: u32 = 0x8000;

/// BufferHardwareCache (vtable of BufferSimGLCache, slots 3..11).
pub trait BufferHardwareCache: Object {
    /// Called by `set_hardware_cache` with the buffer the cache belongs to. The cache must not keep it alive.
    fn init(&self, buffer: Weak<dyn BufferInterface>) -> bool;
    fn shutdown(&self) -> bool;
    fn init_cache(&self, clock: u32) -> bool;
    fn shutdown_cache(&self) -> bool;
    fn is_dirty(&self) -> bool;
    /// Called by `SetTransparency` / `RemoveTransparency`.
    fn invalidate(&self);
    fn is_allocated(&self) -> bool;
    fn refresh(&self, clock: u32) -> bool;
    fn get_last_access(&self) -> u32;
    /// The cache as a tiled texture cache of the `SimGL` engine. Only that kind of cache answers; the default is None.
    fn as_simgl_cache(&self) -> Option<Rc<dyn crate::draw::simgl_cache::BufferSimGLCacheInterface>> {
        None
    }
}
framework::interface_id!(dyn BufferHardwareCache = crate::draw::ids::IID_IGZBUFFERHARDWARECACHE);

/// BufferInterface: the interface slots 5..41 of the PixelBuffer vtable.
pub trait BufferInterface: Object {
    fn init(&self, width: u32, height: u32, color_type: BufferColorType) -> bool;
    fn shutdown(&self) -> bool;
    fn uninitialize(&self) -> bool;
    fn lock(&self, flags: u32) -> bool;
    fn unlock(&self, flags: u32) -> bool;
    fn is_locked(&self) -> bool;
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn get_buffer_area(&self) -> Rect;
    fn get_memory_usage(&self) -> u32;
    fn get_color_type(&self) -> BufferColorType;
    fn get_bits_per_pixel(&self) -> u32;
    fn get_bytes_per_pixel(&self) -> u32;
    /// Fill(color, const IntRect&, IntRect* clip)
    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool;
    /// Fill(color, left, top, right, bottom, IntRect* clip)
    fn fill_ltrb(&self, color: u32, left: i32, top: i32, right: i32, bottom: i32, clip: Option<&Rect>) -> bool;
    /// Fill(color, IntRect* clip): the whole buffer area.
    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool;
    fn get_pixel(&self, x: u32, y: u32) -> u32;
    fn set_pixel(&self, x: u32, y: u32, value: u32);
    fn set_transparency(&self, color: u32);
    fn get_transparency(&self) -> bool;
    fn is_pixel_transparent(&self, x: u32, y: u32) -> bool;
    fn get_transparent_color(&self) -> Option<u32>;
    fn remove_transparency(&self);
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool;
    /// Blt(source, sourceRect, destRect, clip): only the top-left corner of
    /// destRect is used; the size comes from sourceRect.
    fn blt(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool;
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32;
    fn convert_native_value_to_rgb(&self, value: u32) -> Option<(u8, u8, u8)>;
    fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32;
    fn convert_native_value_to_rgba(&self, value: u32) -> Option<(u8, u8, u8, u8)>;
    /// Raw pixels, valid until the surfaces are destroyed or re-created.
    fn get_color_surface_bits(&self) -> *mut u8;
    fn get_color_surface_stride(&self) -> i32;
    fn get_change_counter(&self) -> u32;
    fn get_hardware_cache(&self) -> Option<Rc<dyn BufferHardwareCache>>;
    fn set_hardware_cache(&self, cache: Option<Rc<dyn BufferHardwareCache>>) -> bool;
    fn is_ready(&self) -> bool;

    /// Only the screen buffer answers the screen-buffer query. The render-to-SimGL engine factory uses it to recognise hardware targets.
    fn query_screen_buffer(&self) -> Option<Rc<dyn crate::simgl::screen_buffer::ScreenBufferInterface>> {
        None
    }

    /// `self` as a counted reference, for callers that keep a buffer they were handed as a buffer interface pointer. The draw context's as-buffer blit passes its source on, and the draw context holds it as blit source.
    fn as_rc(&self) -> Option<Rc<dyn BufferInterface>> {
        None
    }

    /// The buffer as a draw context's buffer view. Only the buffer a draw context exposes answers; the default is None.
    fn as_draw_context_buffer(&self) -> Option<Rc<dyn crate::draw::DrawContextAsBufferInterface>> {
        None
    }

    /// The interface lookup for the shade-color base (IID 2262248279) followed by
    /// `GetShadeColor`: `None` when the buffer has no such base or no shade.
    fn query_shade_color(&self) -> Option<(u8, u8, u8, u8)> {
        None
    }

    /// The interface lookup for the shade-color base (IID 2262248279) followed by
    /// `SetShadeColor`: what `SetShadeColor` returned, `None` when the buffer
    /// has no such base. PixelBuffer and ScreenBuffer answer for
    /// themselves, DrawContextAsBuffer for the buffer it wraps.
    fn query_set_shade_color(&self, _c0: u8, _c1: u8, _c2: u8, _c3: u8) -> Option<bool> {
        None
    }

    /// This exists only in Avenue; the original buffer interface has no equivalent. The buffer is
    /// the front end's UI layer, an X8R8G8B8 screen whose alpha byte is coverage (premultiplied),
    /// composited over the 3D on the GPU (`BufferSurfaceDesc::layer`). False for every buffer of
    /// the original game.
    fn is_alpha_layer(&self) -> bool {
        false
    }

    /// This exists only in Avenue: it makes the buffer the UI layer (see
    /// [`BufferInterface::is_alpha_layer`]);
    /// false where a buffer cannot be one.
    fn set_alpha_layer(&self, _on: bool) -> bool {
        false
    }
}
framework::interface_id!(dyn BufferInterface = crate::ids::IID_IGZBUFFER);

/// Shader interface providing the shade-color operations that `PixelBuffer` implements.
pub trait BufferShader: Object {
    /// Sets the four-byte shade color.
    fn set_shade_color(&self, c0: u8, c1: u8, c2: u8, c3: u8) -> bool;
    /// Returns the four shade-color bytes, or None where the getter reports failure.
    fn get_shade_color(&self) -> Option<(u8, u8, u8, u8)>;
}
framework::interface_id!(dyn BufferShader = crate::ids::IID_IGZBUFFER_SHADE);

/// PixelBuffer virtuals that are not part of BufferInterface (slots 42..49 plus
/// the shade-color interface). ScreenBuffer overrides some of them; the
/// PixelBuffer slots that call them through `this` are its `*_via` methods,
/// which take the most derived object (no stored back-pointer).
pub trait BufferVirtuals: BufferInterface + BufferShader {
    fn generic_buffer_clip(
        &self,
        target: &dyn BufferInterface,
        src: &mut Rect,
        dst: &mut Rect,
        clip: Option<&Rect>,
    ) -> bool;
    fn create_surfaces(&self) -> bool;
    fn initialize_surfaces(&self) -> bool;
    fn destroy_surfaces(&self) -> bool;
    fn determine_pixel_format(&self);
    fn blt_no_clip(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect) -> bool;
}

/// Resolves the native color types 1 and 3 to a concrete format. Without a graphic system this is RGB565/16. Otherwise it is the screen pixel format reported by the graphic system: a depth (flags & 0x3f) of 16 or less gives ARGB4444/16, and more gives ARGB8888/32. Before Init the graphic system reports flags of 0x40 with depth 0, so buffers created then are ARGB4444. The fallback to the graphic system's slot 9 when it does not answer the `GraphicSystem2` interface does not apply here, since the service always answers.
fn native_format() -> BufferColorType {
    let Some(gs) = crate::services::graphic_system() else {
        return BufferColorType::new(ct::RGB565, 16);
    };
    let mut desc = crate::simgl::graphic_system::GPixelFormatDesc { flags: 64, ..Default::default() };
    gs.get_screen_pixel_format(&mut desc);
    if desc.flags & 0x3f <= 16 {
        BufferColorType::new(ct::ARGB4444, 16)
    } else {
        BufferColorType::new(ct::ARGB8888, 32)
    }
}

/// PixelBuffer.
/// Plain-data state of a [`PixelBuffer`]; holds no handles, so it is `Send + Sync`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BufferState {
    initialized: bool,
    color_type: BufferColorType,
    area: Rect,
    transparent_color: u32,
    flags: u8,
    change_counter: u32,
    shade_color: u32,
    lock_count: u16,
    bytes_per_pixel: u8,
    bits_len: usize,
    stride: i32,
    lock_flags: u32,
    /// This exists only in Avenue. Whether the buffer is the UI layer (see
    /// [`BufferInterface::is_alpha_layer`]).
    alpha_layer: bool,
}

impl Default for BufferState {
    fn default() -> Self {
        Self {
            initialized: false,
            color_type: BufferColorType::default(),
            area: Rect::new(0, 0, 0, 0),
            transparent_color: 0,
            flags: 0,
            change_counter: 0,
            shade_color: u32::MAX,
            lock_count: 0,
            bytes_per_pixel: 0,
            bits_len: 0,
            stride: 0,
            lock_flags: 0,
            alpha_layer: false,
        }
    }
}

/// PixelBuffer.
pub struct PixelBuffer {
    st: RefCell<BufferState>,
    /// Pixel storage. Kept 16-byte aligned like the operator new[] memory
    /// of the original, because memset16 behaves differently on addresses
    /// that are not 4-byte aligned.
    bits: UnsafeCell<Option<Box<[u128]>>>,
    hardware_cache: RefCell<Option<Rc<dyn BufferHardwareCache>>>,
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): the drawing code holds
    /// buffers as `&dyn BufferInterface` and queries them (the interface lookup, the hardware
    /// cache's Init(this)), so no `Rc` reaches those methods.
    self_weak: RefCell<Weak<PixelBuffer>>,
}

const FLAG_TRANSPARENCY: u8 = 2;

impl PixelBuffer {
    pub fn new() -> Rc<PixelBuffer> {
        let rc = Rc::new(Self::new_unshared());
        *rc.self_weak.borrow_mut() = Rc::downgrade(&rc);
        rc
    }

    /// The bare object, for types that embed a PixelBuffer (they pass
    /// themselves to its `*_via` methods).
    pub fn new_unshared() -> PixelBuffer {
        PixelBuffer {
            st: RefCell::new(BufferState::default()),
            bits: UnsafeCell::new(None),
            hardware_cache: RefCell::new(None),
            self_weak: RefCell::new(Weak::new()),
        }
    }

    /// This exists only in Avenue. For the UI layer (see [`BufferInterface::is_alpha_layer`]), a fill is
    /// opaque.
    fn layer_color(&self, color: u32) -> u32 {
        if self.st.borrow().alpha_layer { color | 0xff00_0000 } else { color }
    }

    /// Sets the area and color type without creating surfaces. The screen buffer uses this when it initialises its buffer part.
    pub(crate) fn init_without_surfaces(&self, area: Rect, color_type: BufferColorType) {
        self.st.borrow_mut().area = area;
        self.st.borrow_mut().color_type = color_type;
    }

    /// The initialized byte (f10), written directly by ScreenBuffer.
    pub(crate) fn set_ready(&self, ready: bool) {
        self.st.borrow_mut().initialized = ready;
    }

    /// Sets the buffer area directly. The screen buffer uses this when its app window changes.
    pub(crate) fn set_area(&self, area: Rect) {
        self.st.borrow_mut().area = area;
    }

    /// Lock without the has-surfaces check of the regular lock. The screen buffer calls it after its own flag check.
    pub(crate) fn lock_without_surface(&self, flags: u32) {
        if (flags.trunc::<u16>().cast_signed()) < 0 {
            {
                let mut s = self.st.borrow_mut();
                s.change_counter = s.change_counter.wrapping_add(1);
            }
        }
        {
            let mut s = self.st.borrow_mut();
            s.lock_flags = s.lock_flags | flags;
        }
        {
            let mut s = self.st.borrow_mut();
            s.lock_count = s.lock_count.wrapping_add(1);
        }
    }

    /// This buffer in its `Rc` (None for a bare buffer embedded in another object).
    fn self_rc(&self) -> Option<Rc<PixelBuffer>> {
        self.self_weak.borrow().upgrade()
    }

    /// Cohen–Sutherland clip of a segment against [xmin, xmax] × [ymin, ymax] (inclusive). Outcodes: 1 = above ymin, 2 = below ymax, 4 = left of xmin, 8 = right of xmax. Outcodes are tested in the order 1, 2, 8, 4, and division truncates.
    #[allow(clippy::too_many_arguments)]
    pub fn clip_rect(
        x1: &mut i32,
        y1: &mut i32,
        x2: &mut i32,
        y2: &mut i32,
        xmin: i32,
        ymin: i32,
        xmax: i32,
        ymax: i32,
    ) -> bool {
        let outcode = |x: i32, y: i32| -> u32 {
            let left = u32::from(x < xmin) * 4;
            let mut c = if x <= xmax { left } else { left + 8 };
            c |= u32::from(y < ymin);
            if y > ymax {
                c |= 2;
            }
            c
        };
        let mut c1 = outcode(*x1, *y1);
        let mut c2 = outcode(*x2, *y2);
        while (c1 | c2) != 0 {
            if (c1 & c2) != 0 {
                return false;
            }
            let out = if c1 == 0 { c2 } else { c1 };
            let (x, y);
            if out & 1 != 0 {
                x = ((ymin.wrapping_sub(*y1)).wrapping_mul(x2.wrapping_sub(*x1)) / (y2.wrapping_sub(*y1)))
                    .wrapping_add(*x1);
                y = ymin;
            } else if out & 2 != 0 {
                x = ((ymax.wrapping_sub(*y1)).wrapping_mul(x2.wrapping_sub(*x1)) / (y2.wrapping_sub(*y1)))
                    .wrapping_add(*x1);
                y = ymax;
            } else if out & 8 != 0 {
                y = ((xmax.wrapping_sub(*x1)).wrapping_mul(y2.wrapping_sub(*y1)) / (x2.wrapping_sub(*x1)))
                    .wrapping_add(*y1);
                x = xmax;
            } else {
                y = ((xmin.wrapping_sub(*x1)).wrapping_mul(y2.wrapping_sub(*y1)) / (x2.wrapping_sub(*x1)))
                    .wrapping_add(*y1);
                x = xmin;
            }
            if out == c1 {
                *x1 = x;
                *y1 = y;
                c1 = outcode(*x1, y);
            } else {
                *x2 = x;
                *y2 = y;
                c2 = outcode(*x2, y);
            }
        }
        true
    }

    fn bits_ptr(&self) -> *mut u8 {
        // SAFETY: the box is only replaced by create/destroy surfaces.
        unsafe { (*self.bits.get()).as_mut().map_or(std::ptr::null_mut(), |b| b.as_mut_ptr().cast::<u8>()) }
    }

    fn surface_len(&self) -> usize {
        if self.bits_ptr().is_null() { 0 } else { self.st.borrow().bits_len }
    }

    /// Copy of the pixel bytes (stride × height).
    pub fn surface_bytes(&self) -> Vec<u8> {
        let p = self.bits_ptr();
        if p.is_null() {
            return Vec::new();
        }
        // SAFETY: `p` is non-null (checked) and the surface allocation (a boxed [u128] slice) holds at least
        // `bits_len` bytes; the bytes are copied out at once.
        let len = self.st.borrow().bits_len;
        unsafe { std::slice::from_raw_parts(p, len).to_vec() }
    }

    /// Overwrites the pixel bytes from `data` (up to the surface size).
    pub fn write_surface_bytes(&self, bytes: &[u8]) {
        let p = self.bits_ptr();
        let n = bytes.len().min(self.surface_len());
        if !p.is_null() {
            // SAFETY: `p` is non-null (checked) and the surface holds `surface_len()` >= `n` bytes; `data` is a
            // separate slice, so the ranges cannot overlap.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, n) };
        }
    }

    fn color_type_value(&self) -> u32 {
        self.st.borrow().color_type.color_type
    }

    /// One span of Fill: memset16 / memset32 / memset by bit depth.
    unsafe fn fill_span(p: *mut u8, bpp: u32, color: u32, count: u32) {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "one match over three fill primitives under one contract"
        )]
        // SAFETY: `p` is valid for `count` pixels of `bpp` bits (the caller's contract), which
        // memset16/memset32/write_bytes require.
        unsafe {
            match bpp {
                16 => memset16(p, color.trunc::<u16>(), count),
                8 => std::ptr::write_bytes(p, color.trunc::<u8>(), count as usize),
                32 => memset32(p, color, count),
                _ => {}
            }
        }
    }

    /// The thick-line path of draw line. It always writes 16-bit pixels (stride / 2 as a u16 count), whatever the buffer format. On buffers under 16 bits per pixel, lines near the bottom right would run past the end of the surface and overwrite whatever follows it on the heap. Here every store is checked against the surface: pixels inside it are written, and those past its end are dropped.
    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_thick_line(
        &self,
        bits: *mut u8,
        color: u32,
        thickness: u32,
        (x1, y1, x2, y2): (i32, i32, i32, i32),
        major: i32,
        mut d: i32,
        (d_inc_neg, d_inc_pos): (i32, i32),
        (x_step_neg, x_step_pos): (i32, i32),
        (y_step_neg, y_step_pos): (i32, i32),
    ) {
        let width = self.st.borrow().area.right;
        let height = self.st.borrow().area.bottom;
        let stride = self.st.borrow().stride.cast_unsigned();
        let stride16 = i64::from((stride >> 1).trunc::<u16>());
        let thick = thickness.cast_signed();
        // A thickness of 2^31 or more stores 2^31 or more pixels a row: the
        // original runs off its surface at the first step and faults; here
        // nothing is drawn.
        if thick < 0 {
            return;
        }
        let rows = thickness.trunc::<u16>();
        let x_limit = width.wrapping_sub(thick); // v16
        let y_limit = height.wrapping_sub(thick); // v17
        let thick_m1 = thick - 1; // v76
        let row_step: i64 = if y2 >= y1 { stride16 } else { -stride16 };
        // Byte offsets from `bits`: the row test of the slow path is the
        // original's; `len` bounds each store to the surface.
        let end = i64::from(height.cast_unsigned()) * stride16 * 2;
        let len = i64::from(height.max(0)) * i64::from(stride);
        let color16 = color.trunc::<u16>();
        let put = |off: i64| {
            if off >= 0 && off + 2 <= len {
                // SAFETY: inside the surface, checked above.
                let at = unsafe { bits.add(off.wrap::<usize>()) };
                // SAFETY: `off + 2 <= len`, so two bytes at `at` are inside the surface; the store is unaligned-safe.
                unsafe { at.cast::<u16>().write_unaligned(color16) };
            }
        };
        // `n` pixels from byte offset `p`; only the ones that can land
        // inside the surface are visited.
        let run = |p: i64, n: i64| {
            let lo = if p < 0 { (1 - p) / 2 } else { 0 };
            let hi = n.min(if len - p >= 2 { (len - p) / 2 } else { 0 });
            for i in lo..hi {
                put(p + i * 2);
            }
        };
        let leftward = x2 < x1;
        let mut count = major.wrapping_add(1);
        let mut y = y1;
        let mut x = x1;
        let mut slow = false;
        while count != 0 {
            if !slow && (y > y_limit || x < thick_m1 || x > x_limit || y < thick_m1) {
                slow = true;
            }
            if slow {
                let start = if leftward { x.wrapping_sub(thick).wrapping_add(1).max(0) } else { (width - 1).min(x) };
                let n_left = if x >= thick_m1 { thickness } else { x.wrapping_add(1).cast_unsigned() };
                let n_right = if x <= x_limit { thickness } else { width.wrapping_sub(x).cast_unsigned() };
                let mut p = i64::from(y).wrapping_mul(stride16) * 2 + i64::from(start) * 2;
                for _ in 0..rows {
                    if p >= 0 && p < end {
                        let n = if leftward { n_left } else { n_right };
                        run(p, i64::from(n));
                    }
                    p += row_step * 2;
                }
            } else {
                let mut p = (i64::from(y) * stride16 + i64::from(x)) * 2;
                if leftward {
                    p += (1 - i64::from(thick)) * 2;
                }
                for _ in 0..rows {
                    run(p, i64::from(thickness));
                    p += row_step * 2;
                }
            }
            if d < 0 {
                x = x.wrapping_add(x_step_neg);
                y = y.wrapping_add(y_step_neg);
                d = d.wrapping_add(d_inc_neg);
            } else {
                x = x.wrapping_add(x_step_pos);
                y = y.wrapping_add(y_step_pos);
                d = d.wrapping_add(d_inc_pos);
            }
            count = count.wrapping_sub(1);
        }
    }
}

/// Fills `count` u16 values of `value` starting at `p`. Up to 32 values are stored one u16 at a time. Above that, pairs are stored as u32. When `p` is not 4-byte aligned, one u16 is first written without advancing, so the pairs start at `p` again. With an even count the last value of the span is then never written; an odd count ends with a single u16 store and writes everything. Fill and other callers inherit that.
///
/// # Safety
/// `p` must be valid for `count` u16 writes.
pub unsafe fn memset16(p: *mut u8, value: u16, count: u32) {
    #[allow(
        clippy::multiple_unsafe_ops_per_block,
        reason = "one cursor loop: pointer steps and stores under one contract"
    )]
    // SAFETY: `p` is valid for `count` u16 writes (the function's contract), so every cursor step and unaligned store
    // stays inside the span.
    unsafe {
        let end = p.add(count as usize * 2);
        let mut p = p;
        if count <= 32 {
            while p < end {
                (p.cast::<u16>()).write_unaligned(value);
                p = p.add(2);
            }
            return;
        }
        let mut n = count;
        if (p as usize) & 3 != 0 {
            (p.cast::<u16>()).write_unaligned(value);
            n -= 1;
        }
        n >>= 1;
        if n != 0 {
            let pair = u32::from(value) << 16 | u32::from(value);
            for _ in 0..n {
                (p.cast::<u32>()).write_unaligned(pair);
                p = p.add(4);
            }
        }
        if p < end {
            (p.cast::<u16>()).write_unaligned(value);
        }
    }
}

/// memset32(void*, unsigned int, unsigned int) of the original.
///
/// # Safety
/// `p` must be valid for `count` u32 writes.
pub unsafe fn memset32(p: *mut u8, value: u32, count: u32) {
    #[allow(
        clippy::multiple_unsafe_ops_per_block,
        reason = "one cursor loop: pointer steps and stores under one contract"
    )]
    // SAFETY: `p` is valid for `count` u32 writes (the function's contract), so every cursor step and unaligned store
    // stays inside the span.
    unsafe {
        let end = p.add(count as usize * 4);
        let mut p = p;
        while p < end {
            (p.cast::<u32>()).write_unaligned(value);
            p = p.add(4);
        }
    }
}

impl Object for PixelBuffer {
    // Interfaces this buffer answers: the shader base, the unknown interface and the buffer interface. Every face is this object. The screen buffer answers its own faces with itself, as the most derived object.
    framework::interfaces! { PixelBuffer {
        dyn BufferShader => |o| o.self_rc().map(|v| v as Rc<dyn BufferShader>),
        dyn Object => |o| o.self_rc().map(|v| v as Rc<dyn Object>),
        dyn BufferInterface => |o| o.self_rc().map(|v| v as Rc<dyn BufferInterface>),
    } }
}

impl BufferInterface for PixelBuffer {
    fn is_alpha_layer(&self) -> bool {
        self.st.borrow().alpha_layer
    }

    /// This exists only in Avenue: only a 32-bit buffer can be the UI layer.
    fn set_alpha_layer(&self, on: bool) -> bool {
        if on && self.st.borrow().bytes_per_pixel != 4 {
            return false;
        }
        self.st.borrow_mut().alpha_layer = on;
        true
    }

    fn init(&self, width: u32, height: u32, color_type: BufferColorType) -> bool {
        self.init_via(self, width, height, color_type)
    }

    fn shutdown(&self) -> bool {
        self.shutdown_via(self)
    }

    fn uninitialize(&self) -> bool {
        self.uninitialize_via(self)
    }

    fn lock(&self, flags: u32) -> bool {
        if self.bits_ptr().is_null() {
            return false;
        }
        if (flags.trunc::<u16>().cast_signed()) < 0 {
            {
                let mut s = self.st.borrow_mut();
                s.change_counter = s.change_counter.wrapping_add(1);
            }
        }
        {
            let mut s = self.st.borrow_mut();
            s.lock_flags = s.lock_flags | flags;
        }
        {
            let mut s = self.st.borrow_mut();
            s.lock_count = s.lock_count.wrapping_add(1);
        }
        true
    }

    fn unlock(&self, flags: u32) -> bool {
        {
            let mut s = self.st.borrow_mut();
            s.lock_flags = s.lock_flags & !flags;
        }
        {
            let mut s = self.st.borrow_mut();
            s.lock_count = s.lock_count.wrapping_sub(1);
        }
        true
    }

    fn is_locked(&self) -> bool {
        self.st.borrow().lock_count != 0
    }

    fn width(&self) -> u32 {
        self.st.borrow().area.right.cast_unsigned()
    }

    fn height(&self) -> u32 {
        self.st.borrow().area.bottom.cast_unsigned()
    }

    fn get_buffer_area(&self) -> Rect {
        self.st.borrow().area
    }

    fn get_memory_usage(&self) -> u32 {
        if self.bits_ptr().is_null() {
            return 0;
        }
        let w = self.st.borrow().area.right;
        let h = self.st.borrow().area.bottom;
        let bpp = self.st.borrow().color_type.bits_per_pixel;
        ((w.wrapping_sub(1) | 3).wrapping_add(1).cast_unsigned())
            .wrapping_mul((bpp >> 3).wrapping_mul(h.cast_unsigned()))
    }

    fn get_color_type(&self) -> BufferColorType {
        self.st.borrow().color_type
    }

    fn get_bits_per_pixel(&self) -> u32 {
        self.st.borrow().color_type.bits_per_pixel
    }

    fn get_bytes_per_pixel(&self) -> u32 {
        self.st.borrow().color_type.bits_per_pixel >> 3
    }

    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        self.fill_via(self, self.layer_color(color), rect, clip)
    }

    fn fill_ltrb(&self, color: u32, left: i32, top: i32, right: i32, bottom: i32, clip: Option<&Rect>) -> bool {
        self.fill_ltrb_via(self, self.layer_color(color), left, top, right, bottom, clip)
    }

    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool {
        self.fill_all_via(self, self.layer_color(color), clip)
    }

    /// `GetPixel`. The original reads wherever x and y point, with no bounds
    /// or surface test (it faults on a buffer without surfaces); reads that
    /// would leave the surface return 0 here.
    fn get_pixel(&self, x: u32, y: u32) -> u32 {
        let bpp = u32::from(self.st.borrow().bytes_per_pixel);
        let off = x.wrapping_mul(bpp).wrapping_add(y.wrapping_mul(self.st.borrow().stride.cast_unsigned())) as usize;
        let p = self.bits_ptr();
        if p.is_null() || off + (bpp.max(1) as usize) > self.st.borrow().bits_len {
            return 0;
        }
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "one match arm per pixel size, each a bounds-checked read"
        )]
        // SAFETY: `p` is non-null and `off + max(bpp,1) <= bits_len` was checked above, so every access below is
        // inside the surface; reads are unaligned-safe.
        unsafe {
            match bpp {
                4 => (p.add(off) as *const u32).read_unaligned(),
                2 => u32::from((p.add(off) as *const u16).read_unaligned()),
                3 => u32::from(*p.add(off)) | u32::from(*p.add(off + 1)) << 8 | u32::from(*p.add(off + 2)) << 16,
                _ => u32::from(*p.add(off)),
            }
        }
    }

    /// `SetPixel`. Like `GetPixel`, the original writes wherever x and y point;
    /// writes that would leave the surface are dropped here.
    fn set_pixel(&self, x: u32, y: u32, value: u32) {
        let bpp = u32::from(self.st.borrow().bytes_per_pixel);
        let off = x.wrapping_mul(bpp).wrapping_add(y.wrapping_mul(self.st.borrow().stride.cast_unsigned())) as usize;
        let p = self.bits_ptr();
        if p.is_null() || off + (bpp.max(1) as usize) > self.st.borrow().bits_len {
            return;
        }
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "one match arm per pixel size, each a bounds-checked write"
        )]
        // SAFETY: `p` is non-null and `off + max(bpp,1) <= bits_len` was checked above, so every store below is
        // inside the surface; stores are unaligned-safe.
        unsafe {
            match bpp {
                4 => (p.add(off).cast::<u32>()).write_unaligned(value),
                2 => (p.add(off).cast::<u16>()).write_unaligned(value.trunc::<u16>()),
                3 => {
                    *p.add(off + 2) = (value >> 16).trunc::<u8>();
                    *p.add(off + 1) = (value >> 8).trunc::<u8>();
                    *p.add(off) = value.trunc::<u8>();
                }
                _ => *p.add(off) = value.trunc::<u8>(),
            }
        }
    }

    fn set_transparency(&self, color: u32) {
        self.st.borrow_mut().transparent_color = color;
        {
            let mut s = self.st.borrow_mut();
            s.flags = s.flags | FLAG_TRANSPARENCY;
        }
        if let Some(c) = self.hardware_cache.borrow().as_ref() {
            c.invalidate();
        }
    }

    fn get_transparency(&self) -> bool {
        self.st.borrow().flags & FLAG_TRANSPARENCY != 0
    }

    fn is_pixel_transparent(&self, x: u32, y: u32) -> bool {
        self.is_pixel_transparent_via(self, x, y)
    }

    fn get_transparent_color(&self) -> Option<u32> {
        if self.st.borrow().flags & FLAG_TRANSPARENCY == 0 {
            return None;
        }
        Some(self.st.borrow().transparent_color)
    }

    fn remove_transparency(&self) {
        {
            let mut s = self.st.borrow_mut();
            s.flags = s.flags & 0xfd;
        }
        if let Some(c) = self.hardware_cache.borrow().as_ref() {
            c.invalidate();
        }
    }

    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool {
        self.draw_line_via(self, x1, y1, x2, y2, color, thickness)
    }

    fn blt(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool {
        self.blt_via(self, src, src_rect, dst_rect, clip)
    }

    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        let (r, g, b) = (u32::from(r), u32::from(g), u32::from(b));
        match self.color_type_value() {
            ct::RGB555 | ct::ARGB1555 => ((r & 0xf8) << 7) + (g & 0xf8) * 4 + (b >> 3) + 32768,
            ct::XRGB8888 | ct::ARGB8888 => r << 16 | g << 8 | b | 0xff000000,
            ct::RGB565 => (((r & 0xf8) << 8) + (g & 0xfc) * 8) | (b >> 3),
            ct::ARGB4444 => (((r & 0xf0) << 4) | (g & 0xf0)) + (b >> 4) + 61440,
            _ => 0,
        }
    }

    fn convert_native_value_to_rgb(&self, v: u32) -> Option<(u8, u8, u8)> {
        match self.color_type_value() {
            ct::RGB555 | ct::ARGB1555 => Some((
                (((v & 0x7c00) * 33) >> 12).trunc::<u8>(),
                (((v & 0x3e0) * 33) >> 7).trunc::<u8>(),
                (((v & 0x1f) * 33) >> 2).trunc::<u8>(),
            )),
            ct::XRGB8888 | ct::ARGB8888 => Some(((v >> 16).trunc::<u8>(), (v >> 8).trunc::<u8>(), v.trunc::<u8>())),
            ct::RGB565 => Some((
                (((v & 0xf800) * 33) >> 13).trunc::<u8>(),
                (((v & 0x7e0) * 65) >> 9).trunc::<u8>(),
                (((v & 0x1f) * 33) >> 2).trunc::<u8>(),
            )),
            ct::ARGB4444 => Some((
                (((v & 0xf00) * 17) >> 8).trunc::<u8>(),
                (((v & 0xf0) * 17) >> 4).trunc::<u8>(),
                ((v & 0xf) * 17).trunc::<u8>(),
            )),
            _ => None,
        }
    }

    fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32 {
        let (r, g, b, a) = (u32::from(r), u32::from(g), u32::from(b), u32::from(a));
        match self.color_type_value() {
            ct::RGB555 | ct::ARGB1555 => (((r & 0xf8) << 7) + (g & 0xf8) * 4) | (b >> 3) | (a & 0x80) << 8,
            ct::XRGB8888 | ct::ARGB8888 => b | (r << 16 | g << 8) | a << 24,
            ct::RGB565 => (((r & 0xf8) << 8) + (g & 0xfc) * 8) | (b >> 3),
            ct::ARGB4444 => b >> 4 | ((r & 0xf0) << 4 | (g & 0xf0)) | (a & 0xf0) << 8,
            _ => 0,
        }
    }

    fn convert_native_value_to_rgba(&self, v: u32) -> Option<(u8, u8, u8, u8)> {
        match self.color_type_value() {
            ct::RGB555 | ct::ARGB1555 => Some((
                (((v & 0x7c00) * 33) >> 12).trunc::<u8>(),
                (((v & 0x3e0) * 33) >> 7).trunc::<u8>(),
                (((v & 0x1f) * 33) >> 2).trunc::<u8>(),
                (((v & 0x8000) * 33) >> 13).trunc::<u8>(),
            )),
            ct::XRGB8888 | ct::ARGB8888 => {
                Some(((v >> 16).trunc::<u8>(), (v >> 8).trunc::<u8>(), v.trunc::<u8>(), (v >> 24) as u8))
            }
            ct::RGB565 => Some((
                (((v & 0xf800) * 33) >> 13).trunc::<u8>(),
                (((v & 0x7e0) * 65) >> 9).trunc::<u8>(),
                (((v & 0x1f) * 33) >> 2).trunc::<u8>(),
                255,
            )),
            ct::ARGB4444 => {
                // Alpha keeps the original's quirk: (n << 4 | n) >> 8 is cut
                // to a byte, so only 0xF0 is promoted to 0xFF.
                let a4 = v & 0xf000;
                let mut a = ((a4 << 4 | a4) >> 8).trunc::<u8>();
                if a == 240 {
                    a = 255;
                }
                let r4 = v & 0xf00;
                let g4 = v & 0xf0;
                let b4 = v & 0xf;
                Some((
                    ((r4 << 4 | r4) >> 8).trunc::<u8>(),
                    ((g4 << 4 | g4) >> 4).trunc::<u8>(),
                    (b4 | b4 << 4).trunc::<u8>(),
                    a,
                ))
            }
            _ => None,
        }
    }

    fn get_color_surface_bits(&self) -> *mut u8 {
        self.bits_ptr()
    }

    fn get_color_surface_stride(&self) -> i32 {
        self.st.borrow().stride
    }

    fn get_change_counter(&self) -> u32 {
        self.st.borrow().change_counter
    }

    fn get_hardware_cache(&self) -> Option<Rc<dyn BufferHardwareCache>> {
        self.hardware_cache.borrow().clone()
    }

    /// Drops the current cache, then keeps the new one only if its init with this buffer succeeds. A None cache just clears it and returns false. Caches are kept alive by `Rc` here, so no COM reference counts are adjusted.
    fn set_hardware_cache(&self, cache: Option<Rc<dyn BufferHardwareCache>>) -> bool {
        self.set_hardware_cache_via(self, cache)
    }

    fn is_ready(&self) -> bool {
        self.st.borrow().initialized
    }

    fn query_shade_color(&self) -> Option<(u8, u8, u8, u8)> {
        self.query_shade_color_via(self)
    }

    fn query_set_shade_color(&self, c0: u8, c1: u8, c2: u8, c3: u8) -> Option<bool> {
        Some(self.query_set_shade_color_via(self, c0, c1, c2, c3))
    }

    fn as_rc(&self) -> Option<Rc<dyn BufferInterface>> {
        let me: Rc<dyn BufferInterface> = self.self_rc()?;
        Some(me)
    }
}

impl BufferShader for PixelBuffer {
    fn set_shade_color(&self, c0: u8, c1: u8, c2: u8, c3: u8) -> bool {
        self.st.borrow_mut().shade_color =
            u32::from(c1) << 8 | u32::from(c0) | u32::from(c2) << 16 | u32::from(c3) << 24;
        true
    }

    fn get_shade_color(&self) -> Option<(u8, u8, u8, u8)> {
        let v = self.st.borrow().shade_color;
        if v == u32::MAX {
            return None;
        }
        Some((v.trunc::<u8>(), (v >> 8).trunc::<u8>(), (v >> 16).trunc::<u8>(), (v >> 24) as u8))
    }
}

impl BufferVirtuals for PixelBuffer {
    /// Clips `dst` to the target's buffer area (right and bottom against the area, left and top against 0), then to `clip`, moving `src` by the same amounts.
    fn generic_buffer_clip(
        &self,
        target: &dyn BufferInterface,
        src: &mut Rect,
        dst: &mut Rect,
        clip: Option<&Rect>,
    ) -> bool {
        let area = target.get_buffer_area();
        if dst.right > area.right {
            let d = dst.right.wrapping_sub(area.right);
            dst.right = dst.right.wrapping_sub(d);
            src.right = src.right.wrapping_sub(d);
            if dst.right <= dst.left {
                return false;
            }
        }
        if dst.left < 0 {
            let d = dst.left;
            dst.left = 0;
            src.left = src.left.wrapping_sub(d);
            if dst.left >= dst.right {
                return false;
            }
        }
        let area = target.get_buffer_area();
        if dst.bottom > area.bottom {
            let d = dst.bottom.wrapping_sub(area.bottom);
            dst.bottom = dst.bottom.wrapping_sub(d);
            src.bottom = src.bottom.wrapping_sub(d);
            if dst.bottom <= dst.top {
                return false;
            }
        }
        if dst.top < 0 {
            let d = dst.top;
            dst.top = 0;
            src.top = src.top.wrapping_sub(d);
            if dst.top >= dst.bottom {
                return false;
            }
        }
        if let Some(c) = clip {
            if dst.right > c.right {
                let d = dst.right.wrapping_sub(c.right);
                dst.right = c.right;
                src.right = src.right.wrapping_sub(d);
            }
            if c.left > dst.left {
                let d = c.left.wrapping_sub(dst.left);
                dst.left = c.left;
                src.left = src.left.wrapping_add(d);
            }
            if dst.bottom > c.bottom {
                let d = dst.bottom.wrapping_sub(c.bottom);
                dst.bottom = c.bottom;
                src.bottom = src.bottom.wrapping_sub(d);
            }
            if c.top > dst.top {
                let d = c.top.wrapping_sub(dst.top);
                dst.top = c.top;
                src.top = src.top.wrapping_add(d);
            }
        }
        if dst.left >= dst.right {
            return false;
        }
        dst.top < dst.bottom
    }

    fn create_surfaces(&self) -> bool {
        self.create_surfaces_via(self)
    }

    /// stride = (bytesPerPixel * width + 3) & ~3; allocates stride * height.
    /// The original's operator new[] leaves the memory as it finds it and
    /// throws on a negative size; here the surface starts zeroed and a
    /// negative size gives an empty one.
    fn initialize_surfaces(&self) -> bool {
        self.initialize_surfaces_via(self)
    }

    fn destroy_surfaces(&self) -> bool {
        // SAFETY: the surface box is only touched through this cell on the owner's thread (PixelBuffer is not Sync), and
        // no reference into it outlives a call; raw pointers from `bits_ptr` are re-read after surfaces change.
        unsafe { *self.bits.get() = None };
        self.st.borrow_mut().bits_len = 0;
        true
    }

    /// Resolves color types 1 and 3 ("native") through the graphic system
    /// service (see [`native_format`]).
    fn determine_pixel_format(&self) {
        if (self.color_type_value() | 2) != 3 {
            return;
        }
        let native = native_format();
        self.st.borrow_mut().color_type = native;
    }

    /// `BltNoClip`. Neither it nor Blt clips the source rect against the
    /// source buffer, and `BltNoClip` trusts its destination rect, so the
    /// original reads past the source and writes past the destination when
    /// they are out of range (and loops 2^32 times on an empty or inverted
    /// rect). Those cases go through [`PixelBuffer::blt_out_of_range`], which
    /// keeps every byte inside both surfaces: source bytes outside read as
    /// 0, destination bytes outside are dropped, and pixels in range come
    /// out as in the original.
    fn blt_no_clip(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect) -> bool {
        self.blt_no_clip_via(self, src, src_rect, dst_rect)
    }
}

/// Bytes of a buffer's color surface: its height times its stride, the size allocated for the surface.
fn surface_len(b: &dyn BufferInterface) -> u64 {
    (b.get_buffer_area().bottom.max(0).wrap::<u64>()) * (b.get_color_surface_stride().max(0).wrap::<u64>())
}

/// A `BltNoClip` whose rows leave the source or the destination surface.
/// It walks the pixels in the original's order (rows top-down, or bottom-up
/// for overlapping rows of one buffer; each row left to right), and each
/// pixel goes through the blitter on its own: the source bytes are read
/// from memory at that moment (so a destination row that starts inside its
/// own source row repeats its first pixels, as the in-place copy of the
/// original does), 0 where they are outside the source; the destination
/// bytes are loaded and stored back only where they are inside it.
struct OutOfRangeBlt {
    /// bits, first byte offset, stride, bytes per pixel the blitter moves,
    /// surface length, color type.
    src: (*mut u8, u64, i64, u32, u64, u32),
    dst: (*mut u8, u64, i64, u32, u64, u32),
    w: u32,
    h: u32,
    /// Overlapping rows of one buffer, which the original walks bottom-up.
    bottom_up: bool,
}

impl OutOfRangeBlt {
    /// # Safety
    /// `src.0` and `dst.0` must be valid for their surface lengths.
    unsafe fn run(&self, blitter: &crate::blitter::Blitter, info: &BltInfo) {
        let (sb, s_base, s_stride, s_bpp, s_len, s_type) = self.src;
        let (db, d_base, d_stride, d_bpp, d_len, d_type) = self.dst;
        let (s_px, d_px) = (s_bpp.max(1) as usize, d_bpp.max(1) as usize);
        let mut spx = vec![0u8; s_px];
        let mut dpx = vec![0u8; d_px];
        for i in 0..i64::from(self.h) {
            let r = if self.bottom_up { i64::from(self.h) - 1 - i } else { i };
            let d_row = d_base.cast_signed() + r * d_stride;
            let s_row = s_base.cast_signed() + r * s_stride;
            if d_row < 0 || d_row.cast_unsigned() >= d_len {
                continue;
            }
            // Pixels whose first byte is inside the destination.
            let n = u64::from(self.w).min((d_len - d_row.cast_unsigned()).div_ceil(d_px as u64)).cast_signed();
            for j in 0..n {
                for (k, b) in spx.iter_mut().enumerate() {
                    let o = s_row + j * s_px.wrap::<i64>() + k.wrap::<i64>();
                    *b = if o >= 0 && (o.cast_unsigned()) < s_len {
                        // SAFETY: `o` is inside the source surface (`s_len`, the function's contract).
                        let q = unsafe { sb.add(o.wrap::<usize>()) };
                        // SAFETY: as above.
                        unsafe { *q }
                    } else {
                        0
                    };
                }
                let d_at = d_row.cast_unsigned() + (j.cast_unsigned()) * d_px as u64;
                for (k, b) in dpx.iter_mut().enumerate() {
                    let o = d_at + k as u64;
                    *b = if o < d_len {
                        // SAFETY: `o` is inside the destination surface (`d_len`, the function's contract).
                        let q = unsafe { db.add(o.wrap::<usize>()) };
                        // SAFETY: as above.
                        unsafe { *q }
                    } else {
                        0
                    };
                }
                let sd = BufferSurfaceDesc {
                    bits: spx.as_mut_ptr(),
                    stride: s_px.cast_signed(),
                    width: 1,
                    height: 1,
                    color_type: s_type,
                    bytes_per_pixel: s_bpp,
                    layer: false,
                };
                let dd = BufferSurfaceDesc {
                    bits: dpx.as_mut_ptr(),
                    stride: d_px.cast_signed(),
                    width: 1,
                    height: 1,
                    color_type: d_type,
                    bytes_per_pixel: d_bpp,
                    layer: false,
                };
                // SAFETY: both descriptors cover one pixel in the live `spx`/`dpx` buffers.
                unsafe { blitter.blt_rect(1, 1, &dd, &sd, info) };
                for (k, b) in dpx.iter().enumerate() {
                    let o = d_at + k as u64;
                    if o < d_len {
                        // SAFETY: `o < d_len`, inside the destination surface (the function's contract).
                        let q = unsafe { db.add(o.wrap::<usize>()) };
                        // SAFETY: as above.
                        unsafe { *q = *b };
                    }
                }
            }
        }
    }
}

/// The bodies of `PixelBuffer`'s slots that make virtual calls on `this`: the most derived object is
/// passed in (no stored back-pointer).
impl PixelBuffer {
    pub(crate) fn init_via(
        &self,
        this: &dyn BufferVirtuals,
        width: u32,
        height: u32,
        color_type: BufferColorType,
    ) -> bool {
        if self.st.borrow().initialized || width == 0 || height == 0 {
            return false;
        }
        self.st.borrow_mut().area = Rect::new(0, 0, width.cast_signed(), height.cast_signed());
        self.st.borrow_mut().color_type = color_type;
        if !this.create_surfaces() {
            return false;
        }
        self.st.borrow_mut().initialized = true;
        true
    }

    pub(crate) fn shutdown_via(&self, this: &dyn BufferVirtuals) -> bool {
        this.destroy_surfaces();
        self.st.borrow_mut().initialized = false;
        true
    }

    pub(crate) fn uninitialize_via(&self, this: &dyn BufferVirtuals) -> bool {
        this.destroy_surfaces();
        self.st.borrow_mut().initialized = false;
        true
    }

    pub(crate) fn fill_via(&self, this: &dyn BufferVirtuals, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        let mut src = Rect::new(0, 0, rect.right.wrapping_sub(rect.left), rect.bottom.wrapping_sub(rect.top));
        let mut dst = *rect;
        let me = this;
        if !me.generic_buffer_clip(me, &mut src, &mut dst, clip) {
            return false;
        }
        let bpp = self.st.borrow().color_type.bits_per_pixel;
        let bits = self.bits_ptr();
        let stride = self.get_color_surface_stride().cast_unsigned() as usize;
        let count = dst.right.wrapping_sub(dst.left).cast_unsigned();
        // Writing to a buffer without surfaces does nothing rather than faulting.
        if !bits.is_null() && matches!(bpp, 8 | 16 | 32) {
            let bytes = (bpp / 8) as usize;
            for y in dst.top..dst.bottom {
                #[allow(clippy::multiple_unsafe_ops_per_block, reason = "pointer offset and span fill form one step")]
                // SAFETY: the caller sized every row: `y` is inside the area, so each span of `count` pixels starts
                // inside the surface; `bits` is non-null (checked).
                unsafe {
                    let p = bits.add(y.cast_unsigned() as usize * stride + dst.left.cast_unsigned() as usize * bytes);
                    Self::fill_span(p, bpp, color, count);
                }
            }
        }
        {
            let mut s = self.st.borrow_mut();
            s.change_counter = s.change_counter.wrapping_add(1);
        }
        true
    }

    pub(crate) fn fill_ltrb_via(
        &self,
        this: &dyn BufferVirtuals,
        color: u32,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        clip: Option<&Rect>,
    ) -> bool {
        this.fill(color, &Rect::new(left, top, right, bottom), clip)
    }

    pub(crate) fn fill_all_via(&self, this: &dyn BufferVirtuals, color: u32, clip: Option<&Rect>) -> bool {
        let me = this;
        let area = me.get_buffer_area();
        me.fill(color, &area, clip)
    }

    pub(crate) fn is_pixel_transparent_via(&self, this: &dyn BufferVirtuals, x: u32, y: u32) -> bool {
        if self.st.borrow().flags & FLAG_TRANSPARENCY == 0
            || self.st.borrow().area.right.cast_unsigned() <= x
            || self.st.borrow().area.bottom.cast_unsigned() <= y
        {
            return false;
        }
        let mask = table_color_mask(self.color_type_value());
        let v = this.get_pixel(x, y);
        ((v ^ self.st.borrow().transparent_color) & mask) == 0
    }

    pub(crate) fn draw_line_via(
        &self,
        this: &dyn BufferVirtuals,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        color: u32,
        thickness: u32,
    ) -> bool {
        let (mut x1, mut y1, mut x2, mut y2) = (x1, y1, x2, y2);
        let me = this;
        let bits = me.get_color_surface_bits();
        let stride = me.get_color_surface_stride().cast_unsigned();
        let width = self.st.borrow().area.right;
        let height = self.st.borrow().area.bottom;
        let x_limit = width.wrapping_sub(thickness.cast_signed());
        let y_limit = height.wrapping_sub(thickness.cast_signed());
        if !Self::clip_rect(&mut x1, &mut y1, &mut x2, &mut y2, 0, 0, x_limit, y_limit) {
            return true;
        }
        let dy = y2.wrapping_sub(y1);
        let dx = x2.wrapping_sub(x1);
        if dy == 0 {
            let (l, r) = if x2 < x1 { (x2, x1.wrapping_add(1)) } else { (x1, x2.wrapping_add(1)) };
            me.fill_ltrb(color, l, y1, r, y1.wrapping_add(thickness.cast_signed()), None);
            return true;
        }
        if dx == 0 {
            let r = x1.wrapping_add(thickness.cast_signed());
            if y2 < y1 {
                me.fill_ltrb(color, x1, y2, r, y1.wrapping_add(1), None);
            } else {
                me.fill_ltrb(color, x1, y1, r, y2.wrapping_add(1), None);
            }
            return true;
        }
        if bits.is_null() {
            return true;
        }
        let adx = dx.wrapping_abs();
        let ady = dy.wrapping_abs();
        // y-major when |dx| < |dy|.
        let (minor, major, mut d, x_on_neg, y_on_neg) = if adx < ady {
            (adx, ady, adx.wrapping_mul(2).wrapping_sub(ady), 0, 1)
        } else {
            (ady, adx, ady.wrapping_mul(2).wrapping_sub(adx), 1, 0)
        };
        let d_inc_neg = minor.wrapping_shl(1);
        let d_inc_pos = minor.wrapping_sub(major).wrapping_shl(1);
        let (x_step_neg, x_step_pos) = if x2 >= x1 { (x_on_neg, 1) } else { (-x_on_neg, -1) };
        let (y_step_neg, y_step_pos) = if y2 >= y1 { (y_on_neg, 1) } else { (-y_on_neg, -1) };

        if thickness != 1 {
            // SAFETY: `bits` is non-null and the line stays inside the surface by the clipping done above;
            // draw_thick_line additionally checks every store against the surface length.
            unsafe {
                self.draw_thick_line(
                    bits,
                    color,
                    thickness,
                    (x1, y1, x2, y2),
                    major,
                    d,
                    (d_inc_neg, d_inc_pos),
                    (x_step_neg, x_step_pos),
                    (y_step_neg, y_step_pos),
                );
            };
            return true;
        }

        let bpp = me.get_bits_per_pixel();
        let sel = bpp.wrapping_sub(8).rotate_right(3);
        if sel > 3 {
            return true;
        }
        let bytes = sel as usize + 1;
        // SAFETY: the clipped first row is inside the surface.
        let mut row = unsafe { bits.add((y1.cast_unsigned() as usize).wrapping_mul(stride as usize)) };
        let mut x = x1;
        for _ in 0..=major {
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // a pixel step: pointer offset and the stores for one pixel size
            // SAFETY: the clipped line's pixels are inside the surface, as in the original; each store writes `bytes`
            // bytes at the pixel's address.
            unsafe {
                let p = row.offset(x as isize * bytes.cast_signed());
                match bytes {
                    1 => *p = color.trunc::<u8>(),
                    2 => (p.cast::<u16>()).write_unaligned(color.trunc::<u16>()),
                    3 => {
                        *p = color.trunc::<u8>();
                        *p.add(1) = (color >> 8).trunc::<u8>();
                        *p.add(2) = (color >> 16).trunc::<u8>();
                    }
                    _ => (p.cast::<u32>()).write_unaligned(color),
                }
            }
            let (ys, xs, inc) =
                if d < 0 { (y_step_neg, x_step_neg, d_inc_neg) } else { (y_step_pos, x_step_pos, d_inc_pos) };
            row = row.wrapping_offset(ys as isize * stride.wrap::<isize>());
            d = d.wrapping_add(inc);
            x = x.wrapping_add(xs);
        }
        true
    }

    pub(crate) fn blt_via(
        &self,
        this: &dyn BufferVirtuals,
        src: &dyn BufferInterface,
        src_rect: &Rect,
        dst_rect: &Rect,
        clip: Option<&Rect>,
    ) -> bool {
        let mut s = *src_rect;
        let w = s.right.wrapping_sub(s.left);
        let h = s.bottom.wrapping_sub(s.top);
        let mut d = Rect::new(dst_rect.left, dst_rect.top, dst_rect.left.wrapping_add(w), dst_rect.top.wrapping_add(h));
        let me = this;
        if !me.generic_buffer_clip(me, &mut s, &mut d, clip) {
            return false;
        }
        me.blt_no_clip(src, &s, &d)
    }

    /// Drops the current cache, then keeps the new one only if its init with this buffer succeeds. A None cache just clears it and returns false. Caches are kept alive by `Rc` here, so no COM reference counts are adjusted.
    pub(crate) fn set_hardware_cache_via(
        &self,
        this: &dyn BufferVirtuals,
        cache: Option<Rc<dyn BufferHardwareCache>>,
    ) -> bool {
        let old = self.hardware_cache.borrow_mut().take();
        drop(old);
        let Some(cache) = cache else { return false };
        let as_buffer: Rc<dyn BufferInterface> = this.as_rc().expect("GZBuffer used without Rc (see GZBuffer::new)");
        if !cache.init(Rc::downgrade(&as_buffer)) {
            return false;
        }
        *self.hardware_cache.borrow_mut() = Some(cache);
        true
    }

    pub(crate) fn query_shade_color_via(&self, this: &dyn BufferVirtuals) -> Option<(u8, u8, u8, u8)> {
        this.get_shade_color()
    }

    pub(crate) fn query_set_shade_color_via(&self, this: &dyn BufferVirtuals, c0: u8, c1: u8, c2: u8, c3: u8) -> bool {
        this.set_shade_color(c0, c1, c2, c3)
    }

    pub(crate) fn create_surfaces_via(&self, this: &dyn BufferVirtuals) -> bool {
        if this.initialize_surfaces() {
            return true;
        }
        // SAFETY: as in destroy_surfaces: the surface box is only touched through this cell on the owner's thread.
        unsafe { *self.bits.get() = None };
        false
    }

    /// stride = (bytesPerPixel * width + 3) & ~3; allocates stride * height.
    /// The original's operator new[] leaves the memory as it finds it and
    /// throws on a negative size; here the surface starts zeroed and a
    /// negative size gives an empty one.
    pub(crate) fn initialize_surfaces_via(&self, this: &dyn BufferVirtuals) -> bool {
        this.determine_pixel_format();
        let h = self.st.borrow().area.bottom;
        let bytes = self.st.borrow().color_type.bits_per_pixel >> 3;
        let stride = (bytes.wrapping_mul(self.st.borrow().area.right.cast_unsigned()).wrapping_add(3) & 0xffff_fffc)
            .cast_signed();
        let size = (i64::from(h) * i64::from(stride)).max(0).wrap::<usize>();
        let alloc = vec![0u128; size.div_ceil(16)].into_boxed_slice();
        // SAFETY: as in destroy_surfaces: the surface box is only touched through this cell on the owner's thread.
        unsafe { *self.bits.get() = Some(alloc) };
        self.st.borrow_mut().bits_len = size;
        self.st.borrow_mut().stride = stride;
        self.st.borrow_mut().bytes_per_pixel = bytes.trunc::<u8>();
        {
            let mut s = self.st.borrow_mut();
            s.change_counter = s.change_counter.wrapping_add(1);
        }
        true
    }

    /// `BltNoClip`. Neither it nor Blt clips the source rect against the
    /// source buffer, and `BltNoClip` trusts its destination rect, so the
    /// original reads past the source and writes past the destination when
    /// they are out of range (and loops 2^32 times on an empty or inverted
    /// rect). Those cases go through [`PixelBuffer::blt_out_of_range`], which
    /// keeps every byte inside both surfaces: source bytes outside read as
    /// 0, destination bytes outside are dropped, and pixels in range come
    /// out as in the original.
    pub(crate) fn blt_no_clip_via(
        &self,
        this: &dyn BufferVirtuals,
        src: &dyn BufferInterface,
        src_rect: &Rect,
        dst_rect: &Rect,
    ) -> bool {
        {
            let mut s = self.st.borrow_mut();
            s.change_counter = s.change_counter.wrapping_add(1);
        }
        let src_type = src.get_color_type();
        let mut src_stride = src.get_color_surface_stride();
        let mut dst_stride = this.get_color_surface_stride();
        let wi = dst_rect.right.wrapping_sub(dst_rect.left);
        let hi = dst_rect.bottom.wrapping_sub(dst_rect.top);
        let w = wi.cast_unsigned();
        let h = hi.cast_unsigned();
        let src_bpp = table_bytes_per_pixel(src_type.color_type);
        let dst_type = self.st.borrow().color_type;
        let dst_bpp = table_bytes_per_pixel(dst_type.color_type);
        let dst_bits = this.get_color_surface_bits();
        let src_bits = src.get_color_surface_bits();
        if dst_bits.is_null() || src_bits.is_null() {
            return true;
        }
        if wi <= 0 || hi <= 0 {
            return true;
        }
        let src_len = surface_len(src);
        let dst_len = surface_len(this);
        // Offsets are computed in 32 bits and zero-extended, as in the binary.
        let src_base = u64::from(
            (src_rect.top.wrapping_mul(src_stride))
                .wrapping_add(src_rect.left.wrapping_mul(src_bpp.cast_signed()))
                .cast_unsigned(),
        );
        let dst_base = u64::from(
            (dst_rect.top.wrapping_mul(dst_stride))
                .wrapping_add(dst_rect.left.wrapping_mul(dst_bpp.cast_signed()))
                .cast_unsigned(),
        );
        // The first pixel's offset uses the table's bytes per pixel (0 for
        // types outside 4..9), but the blitter moves its own format's
        // pixels (RGB555's 2 bytes for those types), so rows are measured
        // with the blitter's sizes.
        let has_key = src.get_transparent_color().is_some();
        let (dst_px, src_px) = {
            let b = get_pixel_blitter(dst_type.color_type, src_type.color_type, has_key);
            (b.dst.bytes, b.src.bytes)
        };
        let fits = |base: u64, stride: i32, bpp: u32, len: u64| {
            stride >= 0 && base + (u64::from(h) - 1) * stride.wrap::<u64>() + u64::from(w) * u64::from(bpp) <= len
        };
        if !fits(src_base, src_stride, src_px, src_len) || !fits(dst_base, dst_stride, dst_px, dst_len) {
            let same = std::ptr::addr_eq(
                std::ptr::from_ref::<dyn BufferVirtuals>(this),
                std::ptr::from_ref::<dyn BufferInterface>(src),
            );
            let bottom_up = same && src_rect.top < dst_rect.bottom && src_rect.bottom > dst_rect.top;
            let mut info = BltInfo::default();
            if let Some(key) = src.get_transparent_color() {
                info.has_color_key = true;
                info.color_key = key & table_color_mask(src_type.color_type);
            }
            let blitter = get_pixel_blitter(dst_type.color_type, src_type.color_type, info.has_color_key);
            let rows = OutOfRangeBlt {
                src: (src_bits, src_base, i64::from(src_stride), src_px, src_len, src_type.color_type),
                dst: (dst_bits, dst_base, i64::from(dst_stride), dst_px, dst_len, dst_type.color_type),
                w,
                h,
                bottom_up,
            };
            // SAFETY: both base pointers are non-null (checked) and every row access is checked against
            // `src_len`/`dst_len` inside `run`.
            unsafe { rows.run(&blitter, &info) };
            return true;
        }
        // Offsets are computed in 32 bits and zero-extended, as in the binary.
        // SAFETY: `fits` was checked above, so the first pixel's offset is inside the destination surface.
        let mut dst_p = unsafe {
            dst_bits.add(
                (dst_rect.top.wrapping_mul(dst_stride))
                    .wrapping_add(dst_rect.left.wrapping_mul(dst_bpp.cast_signed()))
                    .cast_unsigned() as usize,
            )
        };
        // SAFETY: `fits` was checked above, so the first pixel's offset is inside the source surface.
        let mut src_p = unsafe {
            src_bits.add(
                (src_rect.top.wrapping_mul(src_stride))
                    .wrapping_add(src_rect.left.wrapping_mul(src_bpp.cast_signed()))
                    .cast_unsigned() as usize,
            )
        };
        let same = std::ptr::addr_eq(
            std::ptr::from_ref::<dyn BufferVirtuals>(this),
            std::ptr::from_ref::<dyn BufferInterface>(src),
        );
        if same && src_rect.top < dst_rect.bottom && src_rect.bottom > dst_rect.top {
            // Overlapping rows of one buffer: walk both rects bottom-up.
            dst_p = dst_p.wrapping_offset(((dst_rect.bottom - dst_rect.top - 1).wrapping_mul(dst_stride)) as isize);
            src_p = src_p.wrapping_offset(((src_rect.bottom - src_rect.top - 1).wrapping_mul(src_stride)) as isize);
            dst_stride = -dst_stride;
            src_stride = -src_stride;
        }
        let dst_desc = BufferSurfaceDesc {
            bits: dst_p,
            stride: dst_stride as isize,
            width: w,
            height: h,
            color_type: dst_type.color_type,
            bytes_per_pixel: dst_bpp,
            layer: this.is_alpha_layer(),
        };
        let src_desc = BufferSurfaceDesc {
            bits: src_p,
            stride: src_stride as isize,
            width: w,
            height: h,
            color_type: src_type.color_type,
            bytes_per_pixel: src_bpp,
            layer: src.is_alpha_layer(),
        };
        let mut info = BltInfo::default();
        if let Some(key) = src.get_transparent_color() {
            info.has_color_key = true;
            info.color_key = key & table_color_mask(src_type.color_type);
        }
        let blitter = get_pixel_blitter(dst_type.color_type, src_type.color_type, info.has_color_key);
        // SAFETY: both descriptors point at the surfaces' bits with the offsets computed above; `fits` was checked,
        // so the blit stays inside both.
        unsafe { blitter.blt_rect(w, h, &dst_desc, &src_desc, &info) };
        true
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn buffer_state_is_send_sync() {
        assert_send_sync::<BufferState>();
    }

    #[test]
    fn default_state_matches_fresh_buffer() {
        let s = BufferState::default();
        assert!(!s.initialized);
        assert_eq!(s.shade_color, u32::MAX);
        assert_eq!(s.lock_count, 0);
        assert_eq!(s.bits_len, 0);
    }

    #[test]
    fn lock_unlock_round_trip_does_not_double_borrow() {
        let b = PixelBuffer::new_unshared();
        b.lock_without_surface(0x8000);
        assert_eq!(b.st.borrow().lock_count, 1);
        assert_eq!(b.st.borrow().change_counter, 1);
        assert_eq!(b.st.borrow().lock_flags, 0x8000);
    }
}
