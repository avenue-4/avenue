//! A buffer that carries its own draw context. The pixels live in a wrapped buffer. Drawing through the [`BufferInterface`] interface goes through the draw context (fills, lines, blts), and reading goes through the context's Lock (the engine's surface).
//! Field layout, 112 bytes: buffer-interface vtable at offset 0, reference count at 8, draw-context-as-buffer vtable at offset 24, the context at 32, the buffer at 40, its area at 48, the lock count at 64, the color type at 68, a surface descriptor at 72 (filled by Lock; Init sets its width, height and bytes per pixel, the constructor sets its color type to 1), the transparency flag at 104, and at 105 whether the context must be suspended again when the last lock goes.
//! HD UI extension: the display-resolution scaling of the UI, created by [`DrawSystemImpl::create_private_buffer_scaled`](crate::draw::DrawSystemImpl::create_private_buffer_scaled) and set up by [`DrawContextAsBuffer::init_scaled`]. A buffer of `w × h` logical pixels whose wrapped buffer holds `w·s × h·s` physical ones, drawn by a context at scale `s`. Through [`BufferInterface`] it reports the logical size and takes logical coordinates (fills, lines, blts and `SetPixel` go through the context, which scales them). `GetPixel` and `IsPixelTransparent` read the top-left physical pixel of a logical one. Lock describes the physical surface (bits, stride, size), which is what code writing the surface directly gets. At scale 1 nothing differs.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::Object;
use framework::math::Rect;

use crate::buffer::{BufferHardwareCache, BufferInterface};
use crate::color_type::BufferColorType;
use crate::draw::context::unscale_rect;
use crate::draw::interfaces::{DrawContextAsBufferInterface, DrawContextInterface, op};
use crate::surface::BufferSurfaceDesc;
use framework::cast::*;

/// Lock flags used by `LockContext` and `UnlockContext`.
const CONTEXT_LOCK: u32 = 0x8010;

/// `d_100a27ef0`: bits per pixel of color types 2..=9 (`GetColorType`).
const BITS: [u32; 8] = [8, 16, 16, 16, 16, 16, 32, 32];

/// `d_100a27f30`: the bits `IsPixelTransparent` compares, color types 4..=9.
const COLOR_MASK: [u32; 6] = [0x7fff, 0xffff, 0x7fff, 0xfff, 0xff_ffff, 0xff_ffff];

/// DrawContextAsBuffer.
pub struct DrawContextAsBuffer {
    /// 0x20
    context: RefCell<Option<Rc<dyn DrawContextInterface>>>,
    /// 0x28
    buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// 0x30
    area: Cell<Rect>,
    /// 0x40
    lock_count: Cell<i32>,
    /// 0x44
    color_type: Cell<u32>,
    /// 0x48
    desc: Cell<BufferSurfaceDesc>,
    /// 0x68
    transparency: Cell<bool>,
    /// 0x69
    resuspend: Cell<bool>,
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): the drawing code queries
    /// buffers for DrawContextAsBufferInterface through `&dyn BufferInterface` (no `Rc` reaches it).
    self_weak: RefCell<Weak<DrawContextAsBuffer>>,
    /// HD UI: physical pixels per logical pixel (1: the original).
    scale: Cell<u32>,
}

impl DrawContextAsBuffer {
    /// `COM_CreateDrawContextAsBuffer`.
    pub fn new() -> Rc<DrawContextAsBuffer> {
        let rc = Rc::new(DrawContextAsBuffer {
            context: RefCell::new(None),
            buffer: RefCell::new(None),
            area: Cell::new(Rect::default()),
            lock_count: Cell::new(0),
            color_type: Cell::new(0),
            desc: Cell::new(BufferSurfaceDesc { color_type: 1, ..BufferSurfaceDesc::default() }),
            transparency: Cell::new(false),
            resuspend: Cell::new(false),
            self_weak: RefCell::new(Weak::new()),
            scale: Cell::new(1),
        });
        *rc.self_weak.borrow_mut() = Rc::downgrade(&rc);
        // A caller holding this object as an opaque handle finds its buffer interfaces again.
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn DrawContextAsBufferInterface>));
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn BufferInterface>));
        rc
    }

    /// HD UI: physical pixels per logical pixel (1 unless made by
    /// [`DrawContextAsBuffer::init_scaled`]).
    pub fn scale(&self) -> u32 {
        self.scale.get()
    }

    /// The wrapped buffer (at scale `s`, `s` times the logical size).
    pub fn buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buf()
    }

    /// The object as the BufferInterface it is (`AsBuffer`).
    pub fn as_buffer(self: &Rc<Self>) -> Rc<dyn BufferInterface> {
        self.clone()
    }

    fn ctx(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.context.borrow().clone()
    }

    fn buf(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer.borrow().clone()
    }

    /// Init(DrawContextInterface*, BufferInterface*): keeps both, copies the buffer's
    /// area, color type and bytes per pixel, and detaches the context (it
    /// is attached again on demand by `GetContext` and Lock).
    pub fn init(&self, context: Rc<dyn DrawContextInterface>, buffer: Rc<dyn BufferInterface>) -> bool {
        self.init_scaled(context, buffer, 1)
    }

    /// HD UI (not in the original): Init for a `buffer` of `scale` physical
    /// pixels per logical pixel, drawn by `context` at that scale. The area
    /// is the buffer's divided by the scale; the surface description keeps
    /// the buffer's (physical) size. Scale 1 (or 0) is Init.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "the public entry point keeps the owning handles the callers hand over"
    )]
    pub fn init_scaled(
        &self,
        context: Rc<dyn DrawContextInterface>,
        buffer: Rc<dyn BufferInterface>,
        scale: u32,
    ) -> bool {
        let s = scale.max(1);
        self.scale.set(s);
        *self.context.borrow_mut() = Some(context.clone());
        *self.buffer.borrow_mut() = Some(buffer.clone());
        let physical = buffer.get_buffer_area();
        self.area.set(unscale_rect(&physical, s));
        self.color_type.set(buffer.get_color_type().color_type);
        let mut d = self.desc.get();
        d.bytes_per_pixel = buffer.get_bytes_per_pixel();
        d.width = physical.right.wrapping_sub(physical.left).cast_unsigned();
        d.height = physical.bottom.wrapping_sub(physical.top).cast_unsigned();
        self.desc.set(d);
        context.set_target(None);
        true
    }

    /// `GetContext`: the context, attached to the buffer (and suspended, so
    /// the buffer is not kept locked) if it was not.
    pub fn get_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        let ctx = self.ctx()?;
        if !ctx.is_target_attached() {
            ctx.set_target(self.buf());
            ctx.suspend();
        }
        Some(ctx)
    }

    /// `LockContext`: Lock(0x8010), then the context.
    pub fn lock_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.lock(CONTEXT_LOCK);
        self.ctx()
    }

    /// `UnlockContext`: Unlock(0x8010).
    pub fn unlock_context(&self) -> bool {
        self.unlock(CONTEXT_LOCK)
    }

    /// `ResetSize`: the buffer's area again, and the context re-attached and
    /// suspended (width and height of the surface desc are left as they
    /// are).
    pub fn reset_size(&self) {
        if let Some(b) = self.buf() {
            self.area.set(unscale_rect(&b.get_buffer_area(), self.scale.get()));
        }
        if let Some(ctx) = self.ctx() {
            ctx.set_target(None);
            ctx.set_target(self.buf());
            ctx.suspend();
        }
    }

    /// `SetBltShader`: color 0 of the context becomes the source's shade
    /// color (0xAARRGGBB from `GetShadeColor`'s four bytes, through
    /// The interface lookup 0x86d72b57, see [`BufferInterface::query_shade_color`]), or
    /// opaque white when the source has none.
    pub fn set_blt_shader(&self, source: &dyn BufferInterface) {
        let Some(ctx) = self.ctx() else { return };
        match source.query_shade_color() {
            Some((c0, c1, c2, c3)) => {
                ctx.set_color(u32::from(c3) << 24 | u32::from(c0) << 16 | u32::from(c1) << 8 | u32::from(c2));
            }
            None => ctx.set_color(0xffff_ffff),
        }
    }

    /// `NativeToARGB32`: a native value of the buffer's color type as
    /// opaque 0xAARRGGBB (channels widened by bit replication; the alpha of
    /// 1555 and 4444 values is dropped). Unknown types give 0.
    pub fn native_to_argb32(&self, v: u32) -> u32 {
        match self.color_type.get() {
            4 | 6 => {
                let c = (v << 9 & 0xf8_0000 | v << 6 & 0xf800).wrapping_add((v & 0x1f) * 8);
                (c >> 5 & 0x70707).wrapping_add(c).wrapping_sub(0x100_0000)
            }
            5 => {
                let rb = (v << 8 & 0xf8_0000).wrapping_add((v & 0x1f) * 8);
                let all = v << 5 & 0xfc00 | v >> 1 & 0x300 | rb;
                (rb >> 5 & 0x70007).wrapping_add(all).wrapping_sub(0x100_0000)
            }
            7 => {
                let c = v << 8 & 0xf0000 | v << 4 & 0xf00 | v & 0xf;
                (c << 4).wrapping_add(c).wrapping_sub(0x100_0000)
            }
            8 | 9 => v | 0xff00_0000,
            _ => 0,
        }
    }
}

impl Object for DrawContextAsBuffer {
    /// Answers the `BufferInterface` ID and the base object ID with this object, and the
    /// `DrawContextAsBufferInterface` ID with its `DrawContextAsBufferInterface` part. Any other ID is forwarded to
    /// the wrapped buffer, or answers nothing without one. Written out by hand rather than with
    /// `interfaces!` because of that forwarding default.
    fn interface_ids() -> &'static [u32] {
        &[crate::ids::IID_IGZBUFFER, crate::ids::IID_IGZUNKNOWN, super::ids::IID_IGZDRAWCONTEXTASBUFFER]
    }
    // The interface lookup (restored: the hand-written one, now on the Rc)
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        let me = || self.self_weak.borrow().upgrade();
        match iid {
            crate::ids::IID_IGZBUFFER => Some(framework::answer!(dyn BufferInterface, me()?)),
            crate::ids::IID_IGZUNKNOWN => Some(framework::answer!(dyn framework::Object, me()?)),
            super::ids::IID_IGZDRAWCONTEXTASBUFFER => Some(framework::answer!(dyn DrawContextAsBufferInterface, me()?)),
            _ => self.buf()?.by_id(iid),
        }
    }
}

/// The `DrawContextAsBufferInterface` part: each method is the object's own method of the same name.
impl DrawContextAsBufferInterface for DrawContextAsBuffer {
    /// `AsBuffer`: returns this object viewed as an [`BufferInterface`].
    fn as_igz_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        let me: Rc<dyn BufferInterface> = self.self_weak.borrow().upgrade()?;
        Some(me)
    }
    /// Returns the draw context this buffer carries.
    fn get_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        DrawContextAsBuffer::get_context(self)
    }
    /// Locks the carried draw context and returns it.
    fn lock_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        DrawContextAsBuffer::lock_context(self)
    }
    /// Unlocks the carried draw context and returns a success flag.
    fn unlock_context(&self) -> bool {
        DrawContextAsBuffer::unlock_context(self)
    }
    /// Initialises the object with its draw context and wrapped buffer; returns whether that succeeded.
    fn init(&self, context: Rc<dyn DrawContextInterface>, buffer: Rc<dyn BufferInterface>) -> bool {
        DrawContextAsBuffer::init(self, context, buffer)
    }
    /// Resets the cached surface size.
    fn reset_size(&self) {
        DrawContextAsBuffer::reset_size(self);
    }
    /// Sets the blit shader used for blts from the source buffer.
    fn set_blt_shader(&self, source: &dyn BufferInterface) {
        DrawContextAsBuffer::set_blt_shader(self, source);
    }
    fn scale(&self) -> u32 {
        DrawContextAsBuffer::scale(self)
    }
    fn buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        DrawContextAsBuffer::buffer(self)
    }
    fn peek_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.ctx()
    }
}

impl BufferInterface for DrawContextAsBuffer {
    /// This exists only in Avenue: it reports the wrapped buffer's UI layer flag.
    fn is_alpha_layer(&self) -> bool {
        self.buffer().is_some_and(|b| b.is_alpha_layer())
    }

    fn set_alpha_layer(&self, on: bool) -> bool {
        self.buffer().is_some_and(|b| b.set_alpha_layer(on))
    }

    /// Init(w, h, colorType): not supported.
    fn init(&self, _width: u32, _height: u32, _color_type: BufferColorType) -> bool {
        false
    }

    fn shutdown(&self) -> bool {
        true
    }

    fn uninitialize(&self) -> bool {
        false
    }

    /// Lock: the first lock attaches the context (remembering whether it
    /// has to be suspended again at the last Unlock) and resumes it; every
    /// lock refreshes the surface description from the context.
    fn lock(&self, flags: u32) -> bool {
        let Some(ctx) = self.ctx() else { return false };
        if self.lock_count.get() == 0 {
            let resuspend = if ctx.is_target_attached() { ctx.is_suspended() } else { true };
            self.resuspend.set(resuspend);
            ctx.set_target(self.buf());
            if ctx.is_suspended() {
                ctx.resume();
            }
        }
        let mut d = self.desc.get();
        ctx.lock(&mut d, (flags.trunc::<u16>().cast_signed()) >= 0);
        self.desc.set(d);
        self.lock_count.set(self.lock_count.get() + 1);
        true
    }

    fn unlock(&self, _flags: u32) -> bool {
        self.lock_count.set(self.lock_count.get() - 1);
        if self.lock_count.get() == 0
            && self.resuspend.get()
            && let Some(ctx) = self.ctx()
        {
            ctx.suspend();
        }
        true
    }

    fn is_locked(&self) -> bool {
        self.lock_count.get() != 0
    }

    fn width(&self) -> u32 {
        let a = self.get_buffer_area();
        a.right.wrapping_sub(a.left).cast_unsigned()
    }

    fn height(&self) -> u32 {
        let a = self.get_buffer_area();
        a.bottom.wrapping_sub(a.top).cast_unsigned()
    }

    fn get_buffer_area(&self) -> Rect {
        self.area.get()
    }

    fn get_memory_usage(&self) -> u32 {
        0
    }

    fn get_color_type(&self) -> BufferColorType {
        let t = self.color_type.get();
        let i = t.wrapping_sub(2);
        BufferColorType::new(t, if i <= 7 { BITS[i as usize] } else { 0 })
    }

    fn get_bits_per_pixel(&self) -> u32 {
        self.desc.get().bytes_per_pixel.wrapping_mul(8)
    }

    fn get_bytes_per_pixel(&self) -> u32 {
        self.desc.get().bytes_per_pixel
    }

    /// Fill(color, rect, clip): through the context, clipped by `clip`.
    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        let Some(ctx) = self.ctx() else { return false };
        ctx.push_transform();
        if let Some(c) = clip {
            ctx.clip(c);
        }
        ctx.set_color_index(0, self.native_to_argb32(color));
        ctx.fill(rect);
        ctx.pop_transform();
        ctx.flush();
        true
    }

    fn fill_ltrb(&self, color: u32, left: i32, top: i32, right: i32, bottom: i32, clip: Option<&Rect>) -> bool {
        self.fill(color, &Rect::new(left, top, right, bottom), clip)
    }

    /// Fill(color, clip): Clear on the context.
    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool {
        let Some(ctx) = self.ctx() else { return false };
        ctx.push_transform();
        if let Some(c) = clip {
            ctx.clip(c);
        }
        ctx.set_color_index(0, self.native_to_argb32(color));
        ctx.clear();
        ctx.pop_transform();
        ctx.flush();
        true
    }

    /// `GetPixel`: reads the surface the context's Lock describes (the
    /// original never unlocks it again).
    ///
    /// HD UI: (x, y) is logical; the pixel read is the top-left physical
    /// pixel of its block.
    fn get_pixel(&self, x: u32, y: u32) -> u32 {
        let Some(ctx) = self.ctx() else { return 0 };
        let mut d = BufferSurfaceDesc::default();
        if !ctx.lock(&mut d, true) {
            return 0;
        }
        let s = self.scale.get();
        let (x, y) = if s == 1 { (x, y) } else { (x.wrapping_mul(s), y.wrapping_mul(s)) };
        let row = (y.cast_signed() as isize).wrapping_mul(d.stride);
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a bounds-free pixel read, one match over the pixel size"
        )]
        // SAFETY: UNVERIFIED: (x, y) lies inside the surface `ctx.lock` described; the original reads there
        // unchecked, and so does this port (no bounds check), so an out-of-range pixel reads past the surface as the
        // original would.
        unsafe {
            let p = d.bits.wrapping_offset(row);
            match d.bytes_per_pixel {
                1 => u32::from(*p.add(x as usize)),
                2 => u32::from((p.add(x as usize * 2) as *const u16).read_unaligned()),
                3 => {
                    let q = p.add(x.wrapping_mul(3) as usize);
                    u32::from(*q) | u32::from(*q.add(1)) << 8 | u32::from(*q.add(2)) << 16
                }
                4 => (p.add(x as usize * 4) as *const u32).read_unaligned(),
                _ => 0,
            }
        }
    }

    /// `SetPixel`: a point in the color, through the context.
    fn set_pixel(&self, x: u32, y: u32, value: u32) {
        let Some(ctx) = self.ctx() else { return };
        ctx.set_color_index(0, self.native_to_argb32(value));
        ctx.point(x.cast_signed(), y.cast_signed());
        ctx.flush();
    }

    fn set_transparency(&self, color: u32) {
        self.transparency.set(true);
        if let Some(b) = self.buf() {
            b.set_transparency(color);
        }
    }

    fn get_transparency(&self) -> bool {
        self.transparency.get()
    }

    /// `IsPixelTransparent`: (x, y) moved by the context's origin, checked
    /// against the surface size and compared on the color bits of the type
    /// the last Lock reported.
    ///
    /// HD UI: against the logical size of that surface (`GetPixel` reads the
    /// block's top-left pixel).
    fn is_pixel_transparent(&self, x: u32, y: u32) -> bool {
        let Some(ctx) = self.ctx() else { return false };
        let (ox, oy) = ctx.get_origin();
        let Some(key) = self.buf().and_then(|b| b.get_transparent_color()) else { return false };
        let d = self.desc.get();
        let s = self.scale.get();
        let (w, h) = if s == 1 { (d.width, d.height) } else { (d.width / s, d.height / s) };
        let x = x.wrapping_add(ox.cast_unsigned());
        if x >= w {
            return false;
        }
        let y = y.wrapping_add(oy.cast_unsigned());
        if y >= h {
            return false;
        }
        let v = self.get_pixel(x, y) ^ key;
        let i = d.color_type.wrapping_sub(4);
        let mask = if i <= 5 { COLOR_MASK[i as usize] } else { u32::MAX };
        v & mask == 0
    }

    fn get_transparent_color(&self) -> Option<u32> {
        self.buf().and_then(|b| b.get_transparent_color())
    }

    fn remove_transparency(&self) {
        self.transparency.set(false);
        if let Some(b) = self.buf() {
            b.remove_transparency();
        }
    }

    /// `DrawLine`: a context line (Line for thickness 0 and 1); thicker lines
    /// move the end points by (thickness - 1) / 2 across the major axis and
    /// go through Draw. The context keeps the line thickness afterwards.
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool {
        let Some(ctx) = self.ctx() else { return false };
        ctx.push_transform();
        ctx.set_color_index(0, self.native_to_argb32(color));
        ctx.set_line_thickness(thickness.to_f32_lossy());
        if thickness < 2 {
            ctx.line(x1, y1, x2, y2);
        } else {
            let mut p = [x1.to_f32_lossy(), y1.to_f32_lossy(), x2.to_f32_lossy(), y2.to_f32_lossy()];
            let h = thickness.wrapping_sub(1).to_f32_lossy() * 0.5;
            let dx = x2.wrapping_sub(x1).wrapping_abs();
            let dy = y2.wrapping_sub(y1).wrapping_abs();
            if dx >= dy {
                p[1] += h;
                p[3] += h;
            } else {
                p[0] += h;
                p[2] += h;
            }
            ctx.draw(op::LINE, &p, 2);
        }
        ctx.pop_transform();
        ctx.flush();
        true
    }

    /// Blt: through the context, unscaled: the shade color of the source
    /// becomes color 0, and the source rect takes the size of `dst_rect`.
    fn blt(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool {
        let Some(ctx) = self.ctx() else { return false };
        ctx.push_transform();
        if let Some(c) = clip {
            ctx.clip(c);
        }
        self.set_blt_shader(src);
        let s = Rect::new(
            src_rect.left,
            src_rect.top,
            dst_rect.right.wrapping_add(src_rect.left.wrapping_sub(dst_rect.left)),
            dst_rect.bottom.wrapping_add(src_rect.top.wrapping_sub(dst_rect.top)),
        );
        if let Some(source) = src.as_rc() {
            ctx.blt(&source, &s, dst_rect);
        }
        ctx.pop_transform();
        ctx.flush();
        true
    }

    /// `ConvertRGBValueToNative`: the original adds 0xF000 for the 15- and
    /// 16-bit types too (as for 4444), which carries into the red bits.
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        let (r, g, b) = (u32::from(r), u32::from(g), u32::from(b));
        match self.color_type.get() {
            4 | 6 => ((r & 0xf8) << 7).wrapping_add((g & 0xf8) * 4).wrapping_add(0xf000) | b >> 3,
            5 => ((r & 0xf8) << 8).wrapping_add((g & 0xfc) * 8).wrapping_add(0xf000) | b >> 3,
            7 => ((r & 0xf0) << 4 | g & 0xf0).wrapping_add(b >> 4).wrapping_add(0xf000),
            8 | 9 => r << 16 | g << 8 | b | 0xff00_0000,
            _ => 0,
        }
    }

    /// `ConvertNativeValueToRGB`: through `NativeToARGB32` (always succeeds).
    fn convert_native_value_to_rgb(&self, value: u32) -> Option<(u8, u8, u8)> {
        let c = self.native_to_argb32(value);
        Some(((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>()))
    }

    fn convert_rgba_value_to_native(&self, _r: u8, _g: u8, _b: u8, _a: u8) -> u32 {
        0
    }

    fn convert_native_value_to_rgba(&self, _value: u32) -> Option<(u8, u8, u8, u8)> {
        None
    }

    /// The bits of the last Lock.
    fn get_color_surface_bits(&self) -> *mut u8 {
        self.desc.get().bits
    }

    fn get_color_surface_stride(&self) -> i32 {
        self.desc.get().stride.trunc::<i32>()
    }

    fn get_change_counter(&self) -> u32 {
        self.buf().map_or(0, |b| b.get_change_counter())
    }

    fn get_hardware_cache(&self) -> Option<Rc<dyn BufferHardwareCache>> {
        self.buf().and_then(|b| b.get_hardware_cache())
    }

    fn set_hardware_cache(&self, cache: Option<Rc<dyn BufferHardwareCache>>) -> bool {
        self.buf().is_some_and(|b| b.set_hardware_cache(cache))
    }

    fn is_ready(&self) -> bool {
        true
    }

    fn as_rc(&self) -> Option<Rc<dyn BufferInterface>> {
        let me: Rc<dyn BufferInterface> = self.self_weak.borrow().upgrade()?;
        Some(me)
    }

    fn as_draw_context_buffer(&self) -> Option<Rc<dyn DrawContextAsBufferInterface>> {
        let me: Rc<dyn DrawContextAsBufferInterface> = self.self_weak.borrow().upgrade()?;
        Some(me)
    }

    /// The interface lookup (ScreenBufferInterface) goes to the wrapped buffer.
    fn query_screen_buffer(&self) -> Option<Rc<dyn crate::simgl::screen_buffer::ScreenBufferInterface>> {
        self.buf().and_then(|b| b.query_screen_buffer())
    }

    /// The interface lookup (0x86d72b57) and `GetShadeColor`: the wrapper does not
    /// know the shade-color IID, so its interface lookup hands it to the
    /// wrapped buffer (as every IID but DrawContextAsBufferInterface, BufferInterface
    /// and Object), and the answer is the wrapped buffer's shade
    /// color. None without a wrapped buffer.
    fn query_shade_color(&self) -> Option<(u8, u8, u8, u8)> {
        self.buf().and_then(|b| b.query_shade_color())
    }

    /// The shade base is the wrapped buffer's (the interface lookup forwards the
    /// IID), so `SetShadeColor` reaches it.
    fn query_set_shade_color(&self, c0: u8, c1: u8, c2: u8, c3: u8) -> Option<bool> {
        self.buf().and_then(|b| b.query_set_shade_color(c0, c1, c2, c3))
    }
}
