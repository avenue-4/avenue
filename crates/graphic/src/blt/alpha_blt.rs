//! The system service that exposes the software alpha blits through the alpha-blit interface and loads 8-bit alpha and mask surfaces.
//! It is created by [`AlphaBlt::create_object`], the factory registered under CLSID 1663435617 ([`crate::ids::CLSID_GZALPHABLT`]). Every method forwards to the free function of the same name in [`crate::blt::alpha`] / [`crate::blt::clip`] / [`crate::blt::tables`].

use std::cell::Cell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::rc::Rc;

use framework::Object;
use framework::SystemServiceInterface;
use framework::math::Rect;

use crate::blt::alpha::{self, ShadeTable};
use crate::blt::clip;
use crate::blt::surf::LOCK_BLIT;
use crate::blt::tables;
use crate::buffer::{BufferInterface, PixelBuffer};
use crate::color_type::BufferColorType;
use crate::director::ComObject;
use crate::ids;
use framework::cast::*;

/// Queries for the alpha-blit interface, whose base sits at offset 0x28 of the object.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_IGZALPHABLT: u32 = -484048095i32 as u32;
/// Registered as a system service with ID 1142124508 and tick priority -1000000.
pub const SERVICE_GZALPHABLT: u32 = 1142124508;
/// The service priority, which is also what the service's tick-priority getter returns (see [`AlphaBlt::service_tick_priority`]).
pub const PRIORITY_GZALPHABLT: i32 = -1000000;

/// AlphaBltInterface: slots 16..46 of the AlphaBlt vtable. Points are
/// IntPoint (x, y); rectangles are IntRect; `clip` is the optional
/// `const IntRect*`.
pub trait AlphaBltInterface: Object {
    fn generic_buffer_clip(
        &self,
        target: &dyn BufferInterface,
        src: &mut Rect,
        dst: &mut Rect,
        clip: Option<&Rect>,
    ) -> bool;
    fn init_alpha_system(&self, color_type: &BufferColorType) -> bool;
    fn get_alpha_level_count(&self) -> u32;
    fn alpha_surface_from_file(&self, path: &str, levels: u32) -> Option<Rc<dyn BufferInterface>>;
    fn mask_surface_from_file(&self, path: &str) -> Option<Rc<dyn BufferInterface>>;
    fn alpha_blt(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        alpha: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn alpha_blt_no_clip(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        alpha: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
    fn alpha_blt_const_alpha(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        alpha: f32,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn alpha_blt_const_alpha_no_clip(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        alpha: f32,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
    fn alpha_blt_const_source(
        &self,
        color: u32,
        dst: &dyn BufferInterface,
        alpha: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn alpha_blt_const_source_no_clip(
        &self,
        color: u32,
        dst: &dyn BufferInterface,
        alpha: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
    #[allow(clippy::too_many_arguments)]
    fn shade_blt_const_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        table: &[u16],
        clip: Option<&Rect>,
    ) -> bool;
    fn shade_blt_const_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        table: &[u16],
    ) -> bool;
    fn shadow_blit_const_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn shadow_blit_const_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
    fn bright_blit_const_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn bright_blit_const_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
    fn shade_blt(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn shade_blt_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
    fn shade_blt_stretch(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        mask_rect: &Rect,
        dst_rect: &Rect,
        clip: Option<&Rect>,
    ) -> bool;
    fn shade_blt_stretch_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        mask_rect: &Rect,
        dst_rect: &Rect,
    ) -> bool;
    fn shade_blt_with_additional_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        alpha: f32,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn shade_blt_with_additional_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        alpha: f32,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
    #[allow(clippy::too_many_arguments)]
    fn shade_blt_stretch_with_additional_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        alpha: f32,
        mask_rect: &Rect,
        dst_rect: &Rect,
        clip: Option<&Rect>,
    ) -> bool;
    fn shade_blt_stretch_with_additional_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        alpha: f32,
        mask_rect: &Rect,
        dst_rect: &Rect,
    ) -> bool;
    fn alpha_blt_self_alpha(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn alpha_blt_self_alpha_no_clip(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
    #[allow(clippy::too_many_arguments)]
    fn alpha_blt_half_alpha_variable_source1_const_source2(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        color: u32,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool;
    fn alpha_blt_half_alpha_variable_source1_const_source2_no_clip(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        color: u32,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool;
}
framework::interface_id!(dyn AlphaBltInterface = IID_IGZALPHABLT);

/// AlphaBlt: a SystemService (service 1142124508, priority -1000000,
/// tick priority 0) with the AlphaBltInterface interface. The tables it works
/// with are global ([`crate::blt::tables`]), like in the original.
pub struct AlphaBlt {
    service_id: Cell<u32>,
    priority: i32,
    running: Cell<bool>,
}

impl AlphaBlt {
    /// The service object the factory creates.
    pub fn new() -> Rc<AlphaBlt> {
        Rc::new(AlphaBlt {
            service_id: Cell::new(SERVICE_GZALPHABLT),
            priority: PRIORITY_GZALPHABLT,
            running: Cell::new(false),
        })
    }

    /// Class factory for the COM director, registered under CLSID [`ids::CLSID_GZALPHABLT`].
    pub fn create_object() -> Rc<dyn Object> {
        ComObject::wrap(AlphaBlt::new())
    }
}

impl Object for AlphaBlt {
    // Answers queries for the alpha-blit interface first, then the system service and base unknown interfaces.
    framework::interfaces! { AlphaBlt {
        dyn AlphaBltInterface,
        dyn SystemServiceInterface,
        dyn Object,
    } }
}

/// Unlike the original game, this is the concrete face keyed by the class ID, for the director's
/// services that keep the port's struct.
impl framework::object::InterfaceId for AlphaBlt {
    const IID: u32 = ids::CLSID_GZALPHABLT;
}

impl SystemServiceInterface for AlphaBlt {
    fn service_id(&self) -> u32 {
        self.service_id.get()
    }
    fn set_service_id(&mut self, id: u32) {
        self.service_id.set(id);
    }
    fn service_priority(&self) -> i32 {
        self.priority
    }
    /// Through the system-service interface the tick priority is 0. The service's own tick-priority getter is a `const` method returning the -1000000 stored at construction, but it does not override the interface method, so the framework's tick registration, calling through the interface, gets 0.
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        self.running.get()
    }
    fn set_service_running(&mut self, running: bool) {
        self.running.set(running);
    }
}

impl AlphaBltInterface for AlphaBlt {
    fn generic_buffer_clip(
        &self,
        target: &dyn BufferInterface,
        src: &mut Rect,
        dst: &mut Rect,
        clip: Option<&Rect>,
    ) -> bool {
        clip::generic_buffer_clip(target, src, dst, clip)
    }
    fn init_alpha_system(&self, color_type: &BufferColorType) -> bool {
        tables::init_alpha_system(color_type)
    }
    fn get_alpha_level_count(&self) -> u32 {
        tables::get_alpha_level_count()
    }
    fn alpha_surface_from_file(&self, path: &str, levels: u32) -> Option<Rc<dyn BufferInterface>> {
        alpha_surface_from_file(path, levels)
    }
    fn mask_surface_from_file(&self, path: &str) -> Option<Rc<dyn BufferInterface>> {
        mask_surface_from_file(path)
    }
    fn alpha_blt(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        alpha: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::alpha_blt(src, dst, alpha, rect, pt, clip)
    }
    fn alpha_blt_no_clip(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        alpha: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::alpha_blt_no_clip(src, dst, alpha, rect, pt)
    }
    fn alpha_blt_const_alpha(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        alpha: f32,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::alpha_blt_const_alpha(src, dst, alpha, rect, pt, clip)
    }
    fn alpha_blt_const_alpha_no_clip(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        alpha: f32,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::alpha_blt_const_alpha_no_clip(src, dst, alpha, rect, pt)
    }
    fn alpha_blt_const_source(
        &self,
        color: u32,
        dst: &dyn BufferInterface,
        alpha: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::alpha_blt_const_source(color, dst, alpha, rect, pt, clip)
    }
    fn alpha_blt_const_source_no_clip(
        &self,
        color: u32,
        dst: &dyn BufferInterface,
        alpha: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::alpha_blt_const_source_no_clip(color, dst, alpha, rect, pt)
    }
    fn shade_blt_const_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        table: &[u16],
        clip: Option<&Rect>,
    ) -> bool {
        alpha::shade_blt_const_alpha(dst, mask, rect, pt, ShadeTable::Custom(table), clip)
    }
    fn shade_blt_const_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        table: &[u16],
    ) -> bool {
        alpha::shade_blt_const_alpha_no_clip(dst, mask, rect, pt, ShadeTable::Custom(table))
    }
    fn shadow_blit_const_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::shadow_blit_const_alpha(dst, mask, rect, pt, clip)
    }
    fn shadow_blit_const_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::shadow_blit_const_alpha_no_clip(dst, mask, rect, pt)
    }
    fn bright_blit_const_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::bright_blit_const_alpha(dst, mask, rect, pt, clip)
    }
    fn bright_blit_const_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::bright_blit_const_alpha_no_clip(dst, mask, rect, pt)
    }
    fn shade_blt(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::shade_blt(dst, mask, rect, pt, clip)
    }
    fn shade_blt_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::shade_blt_no_clip(dst, mask, rect, pt)
    }
    fn shade_blt_stretch(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        mask_rect: &Rect,
        dst_rect: &Rect,
        clip: Option<&Rect>,
    ) -> bool {
        alpha::shade_blt_stretch(dst, mask, mask_rect, dst_rect, clip)
    }
    fn shade_blt_stretch_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        mask_rect: &Rect,
        dst_rect: &Rect,
    ) -> bool {
        alpha::shade_blt_stretch_no_clip(dst, mask, mask_rect, dst_rect)
    }
    fn shade_blt_with_additional_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        alpha: f32,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::shade_blt_with_additional_alpha(dst, mask, alpha, rect, pt, clip)
    }
    fn shade_blt_with_additional_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        alpha: f32,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::shade_blt_with_additional_alpha_no_clip(dst, mask, alpha, rect, pt)
    }
    fn shade_blt_stretch_with_additional_alpha(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        alpha: f32,
        mask_rect: &Rect,
        dst_rect: &Rect,
        clip: Option<&Rect>,
    ) -> bool {
        alpha::shade_blt_stretch_with_additional_alpha(dst, mask, alpha, mask_rect, dst_rect, clip)
    }
    fn shade_blt_stretch_with_additional_alpha_no_clip(
        &self,
        dst: &dyn BufferInterface,
        mask: &dyn BufferInterface,
        alpha: f32,
        mask_rect: &Rect,
        dst_rect: &Rect,
    ) -> bool {
        alpha::shade_blt_stretch_with_additional_alpha_no_clip(dst, mask, alpha, mask_rect, dst_rect)
    }
    fn alpha_blt_self_alpha(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::alpha_blt_self_alpha(src, dst, rect, pt, clip)
    }
    fn alpha_blt_self_alpha_no_clip(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::alpha_blt_self_alpha_no_clip(src, dst, rect, pt)
    }
    fn alpha_blt_half_alpha_variable_source1_const_source2(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        color: u32,
        rect: &Rect,
        pt: (i32, i32),
        clip: Option<&Rect>,
    ) -> bool {
        alpha::alpha_blt_half_alpha_variable_source1_const_source2(src, dst, color, rect, pt, clip)
    }
    fn alpha_blt_half_alpha_variable_source1_const_source2_no_clip(
        &self,
        src: &dyn BufferInterface,
        dst: &dyn BufferInterface,
        color: u32,
        rect: &Rect,
        pt: (i32, i32),
    ) -> bool {
        alpha::alpha_blt_half_alpha_variable_source1_const_source2_no_clip(src, dst, color, rect, pt)
    }
}

/// Size of the header `AlphaSurfaceFromFile` / `MaskSurfaceFromFile` read
/// after skipping the 14-byte BITMAPFILEHEADER: a 40-byte
/// BITMAPINFOHEADER and a 256-entry palette.
const BMP_HEADER: usize = 1064;
/// Where both loaders start reading: past the file header.
const BMP_INFO_OFFSET: u64 = 14;

/// Loads an uncompressed 8-bit BMP from `path` into a new 8-bit buffer, dividing each byte by `256 / levels` (32 levels: 0..=31, the range the alpha blits expect).
/// The header is trusted: width and height come from the BITMAPINFOHEADER, pixels are read right after the 1024-byte palette regardless of the file's pixel-data offset, and rows are padded to 4 bytes and stored bottom-up. Missing bytes of a short file read as 0.
/// The buffer is created through the COM instance factory and holds one reference.
/// Returns `None` when the file cannot be opened.
/// Returns `None` when the pixel block cannot be allocated. The block is allocated before the surface is initialised, so a size no allocation can satisfy gives `None` rather than failing inside surface allocation.
/// Returns `None` when `levels` is 0 or above 256 for an image with pixels, where the divisor `256 / levels` would be zero.
/// Division only happens for a non-empty pixel block of `row * height` bytes (computed in 32 bits). With no pixels, any `levels` returns the buffer.
/// A width of 0 returns the buffer uninitialized, since initialisation rejects it.
/// A height of 0 with a width above 0 makes the end address of the pixel block wrap around in 32 bits, which would abort on deletion. Here the buffer is returned uninitialized instead.
/// Images whose `row * height` does not fit in 32 bits get a pixel block smaller than their rows need. Bytes read past the block return 0 here.
pub fn alpha_surface_from_file(path: &str, levels: u32) -> Option<Rc<dyn BufferInterface>> {
    surface_from_bmp(path, Some(levels))
}

/// Loads the file like [`alpha_surface_from_file`] but keeps the raw bytes without the division, with the same reference count and the same short-file and height-0 behaviour.
pub fn mask_surface_from_file(path: &str) -> Option<Rc<dyn BufferInterface>> {
    surface_from_bmp(path, None)
}

/// Fills `buf` from `offset` on as far as the file goes (fseek + fread);
/// bytes past its end are left as they are.
fn read_at(file: &mut File, offset: u64, buf: &mut [u8]) {
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return;
    }
    let mut done = 0;
    while done < buf.len() {
        match file.read(&mut buf[done..]) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

/// `n` zero bytes, or `None` when they cannot be allocated. Zeroed memory
/// from the allocator, so the pages of a large block that the file does
/// not fill are not touched.
fn zeroed_block(n: usize) -> Option<Box<[u8]>> {
    if n == 0 {
        return Some(Box::default());
    }
    let layout = std::alloc::Layout::array::<u8>(n).ok()?;
    // SAFETY: the layout's size is not zero.
    let p = unsafe { std::alloc::alloc_zeroed(layout) };
    if p.is_null() {
        return None;
    }
    // SAFETY: `p` holds `n` initialized (zero) bytes allocated with the
    // layout of `[u8; n]`, the one a `Box<[u8]>` of length `n` frees with.
    Some(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n)) })
}

fn surface_from_bmp(path: &str, levels: Option<u32>) -> Option<Rc<dyn BufferInterface>> {
    // COM()->CreateInstance(PixelBuffer, BufferInterface) comes first; its
    // The interface lookup takes the one reference the caller gets.
    let buffer = PixelBuffer::new();
    framework::refcount::add_ref(&*buffer); // Takes an extra reference on the loaded buffer.
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; BMP_HEADER];
    read_at(&mut file, BMP_INFO_OFFSET, &mut header);
    let width = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    let height = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let row = (width.wrapping_sub(1) | 3).wrapping_add(1);
    // operator new[](row * height), then fread right after the header.
    let size = row.wrapping_mul(height);
    let mut pixels = zeroed_block(size as usize)?;
    read_at(&mut file, BMP_INFO_OFFSET + BMP_HEADER as u64, &mut pixels);
    buffer.init(width, height, BufferColorType::new(2, 8));
    if let Some(levels) = levels.filter(|_| size != 0) {
        if levels == 0 || levels > 256 {
            return None;
        }
        let div = 256 / levels;
        for p in &mut pixels {
            *p = (u32::from(*p) / div).trunc::<u8>();
        }
    }
    if buffer.lock(LOCK_BLIT) {
        let bits = buffer.get_color_surface_bits();
        let stride = buffer.get_color_surface_stride().wrap::<usize>();
        let len = stride * buffer.height() as usize;
        let n = (width as usize).min(stride);
        // File rows are bottom-up: the last one is the buffer's first. The
        // source starts at `pixels + row * (height - 1)`, the product in 32
        // bits, and moves back one row at a time.
        let last = i64::from(row.wrapping_mul(height.wrapping_sub(1)));
        for y in 0..height as usize {
            let from = last - y.wrap::<i64>() * i64::from(row);
            let to = y * stride;
            if to + n > len {
                break;
            }
            let src = usize::try_from(from).ok().and_then(|f| pixels.get(f..)).unwrap_or(&[]);
            let k = n.min(src.len());
            // SAFETY: `to + n` lies inside the surface (checked above) and
            // `k` bytes from `from` inside `pixels`.
            #[allow(clippy::multiple_unsafe_ops_per_block, reason = "two stores into the same checked span")]
            // SAFETY: `bits` is the locked surface of `pixels.len()` bytes; the copy of `k` bytes from `from` and the
            // zero fill of the remaining `n - k` bytes end at `to + n`, inside it (checked above), and `src` is a
            // separate slice.
            unsafe {
                std::ptr::copy_nonoverlapping(src.as_ptr(), bits.add(to), k);
                std::ptr::write_bytes(bits.add(to + k), 0, n - k);
            }
        }
        buffer.unlock(LOCK_BLIT);
    }
    Some(buffer)
}
