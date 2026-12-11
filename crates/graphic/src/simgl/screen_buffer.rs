//! The screen as a buffer. On this target it never allocates pixels: its base buffer is initialised without surfaces, so Fill becomes a driver Clear on a viewport and Blt becomes `RenderBufferToScreen`. Drawing goes through the "active draw buffer", a buffer wrapper around a draw context whose engine renders to `SimGL`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::Object;
use framework::math::Rect;

use crate::buffer::{BufferHardwareCache, BufferInterface, BufferShader, BufferVirtuals, PixelBuffer};
use crate::color_type::{BufferColorType, ct};

use crate::simgl::graphic_system::GraphicSystemImpl;
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

/// ScreenBufferInterface (IID -485929528): the ScreenBuffer base at offset
/// 0x60.
pub trait ScreenBufferInterface: Object {
    fn is_page_flipping(&self) -> bool;
    fn swap(&self) -> bool;
    fn get_buffer_width_in_pixels(&self) -> u32;
    fn get_buffer_height_in_pixels(&self) -> u32;
}
framework::interface_id!(dyn ScreenBufferInterface = crate::ids::IID_IGZSCREENBUFFER);

/// This exists only in Avenue: the front end's GPU compositor presents this thread's frames
/// (`avenue::platform::frame::install`), so the 3D driver's target is never shown as it is
/// after the frame; [`ScreenBuffer`]'s `Swap` then draws nothing onto it.
pub fn set_presented_by_compositor(on: bool) {
    THREAD_STATE.with(|tls| tls.presented_by_compositor.set(on));
}

/// See [`set_presented_by_compositor`].
pub fn presented_by_compositor() -> bool {
    THREAD_STATE.try_with(|tls| Cell::get(&tls.presented_by_compositor)).unwrap_or(false)
}

/// ScreenBuffer.
pub struct ScreenBuffer {
    base: PixelBuffer,
    /// f68: Init done.
    screen_initialized: Cell<bool>,
    /// f6c..f78: `GetAppWindow`.
    app_window: Cell<Rect>,
    /// f7c..f88: `GetBufferArea`.
    area: Cell<Rect>,
    /// f98: the graphic system (GraphicSystem2Interface in the original).
    graphic_system: RefCell<Weak<GraphicSystemImpl>>,
    /// fa0: a 4×4 buffer in the screen format, filled with `solid_color`.
    solid: RefCell<Option<Rc<PixelBuffer>>>,
    /// fa8.
    solid_color: Cell<u32>,
    /// fb0: the active draw buffer.
    active_draw: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): queried and handed out
    /// through `&dyn BufferInterface` by the drawing code (no `Rc` reaches it).
    self_weak: RefCell<Weak<ScreenBuffer>>,
}

impl ScreenBuffer {
    pub fn new() -> Rc<ScreenBuffer> {
        let sb = Rc::new(ScreenBuffer {
            base: PixelBuffer::new_unshared(),
            screen_initialized: Cell::new(false),
            app_window: Cell::new(Rect::new(0, 0, 0, 0)),
            area: Cell::new(Rect::new(0, 0, 0, 0)),
            graphic_system: RefCell::new(Weak::new()),
            solid: RefCell::new(None),
            solid_color: Cell::new(0),
            active_draw: RefCell::new(None),
            self_weak: RefCell::new(Weak::new()),
        });
        *sb.self_weak.borrow_mut() = Rc::downgrade(&sb);
        sb
    }

    /// The graphic system the screen draws through. Init obtains it from the service registry (via [`Self::init_screen`]); this setter covers only a graphic system that is not registered as that service.
    pub fn set_graphic_system(&self, gs: Weak<GraphicSystemImpl>) {
        *self.graphic_system.borrow_mut() = gs;
    }

    fn gs(&self) -> Option<Rc<GraphicSystemImpl>> {
        self.graphic_system.borrow().upgrade()
    }

    /// Sets up the screen at `width` x `height` with the given colour type. The flipping preference is accepted but ignored.
    pub fn init_screen(&self, width: u32, height: u32, _prefer_flipping: bool, color_type: BufferColorType) -> bool {
        if self.screen_initialized.get() {
            return true;
        }
        if self.base.is_ready() || width == 0 || height == 0 {
            return false;
        }
        // GS(): the graphic system service (kept weak: it owns this
        // screen buffer).
        if let Some(gs) = crate::services::get::<Rc<GraphicSystemImpl>>(crate::ids::SERVICE_GZGRAPHICSYSTEM) {
            *self.graphic_system.borrow_mut() = Rc::downgrade(&gs);
        }
        let r = Rect::new(0, 0, width.cast_signed(), height.cast_signed());
        self.area.set(r);
        self.app_window.set(r);
        self.base.init_without_surfaces(r, color_type);
        self.base.determine_pixel_format();
        if self.solid.borrow().is_none() {
            let b = PixelBuffer::new();
            if b.init(4, 4, self.base.get_color_type()) {
                if b.lock(0x8001) {
                    b.fill_all(self.solid_color.get(), None);
                    b.unlock(0x8001);
                }
                *self.solid.borrow_mut() = Some(b);
            }
        }
        self.base.set_ready(true);
        self.screen_initialized.set(true);
        self.create_active_draw_buffer();
        true
    }

    /// Final setup step: registers the `SimGL` engine factory with the draw system, then builds the active draw buffer, a buffer wrapper over a draw context that targets this screen, with alpha blending and blt modulation enabled.
    fn create_active_draw_buffer(&self) {
        use crate::draw::{
            DrawContext, DrawContextAsBuffer, DrawContextInterface, DrawContextRenderToSimGLFactory, draw_system,
        };
        let Some(ds) = draw_system() else { return };
        ds.add_engine(DrawContextRenderToSimGLFactory::new());
        let Some(me) = self.self_weak.borrow().upgrade() else { return };
        let target: Rc<dyn BufferInterface> = me;
        let dc = DrawContext::new();
        let as_buffer = DrawContextAsBuffer::new();
        let dc_dyn: Rc<dyn DrawContextInterface> = dc.clone();
        as_buffer.init(dc_dyn, target);
        dc.set_alpha_blend(1);
        dc.set_blt_modulate(true);
        let active: Rc<dyn BufferInterface> = as_buffer;
        *self.active_draw.borrow_mut() = Some(active);
    }

    /// Installs the active draw buffer (the DrawContextAsBuffer the
    /// original creates at the end of Init).
    pub fn set_active_draw_buffer(&self, buffer: Option<Rc<dyn BufferInterface>>) {
        *self.active_draw.borrow_mut() = buffer;
    }

    /// `ActiveDrawBuffer`: the draw-context buffer, or the screen buffer.
    pub fn active_draw_buffer(&self) -> Rc<dyn BufferInterface> {
        if let Some(b) = self.active_draw.borrow().clone() {
            return b;
        }
        let me: Rc<ScreenBuffer> = self.self_weak.borrow().upgrade().expect("GZScreenBuffer::new");
        me
    }

    pub fn shutdown_screen(&self) -> bool {
        *self.active_draw.borrow_mut() = None;
        *self.graphic_system.borrow_mut() = Weak::new();
        if let Some(s) = self.solid.borrow_mut().take() {
            s.shutdown();
        }
        self.base.set_ready(false);
        self.screen_initialized.set(false);
        true
    }

    pub fn is_initialized(&self) -> bool {
        self.screen_initialized.get()
    }

    /// `GetAppWindow`.
    pub fn get_app_window(&self) -> Rect {
        self.app_window.get()
    }

    /// Updates the app window and buffer size to `r`, and resets the size of the active draw buffer (via its as-buffer interface, using `ResetSize`).
    pub fn modify_app_window(&self, r: Rect) -> bool {
        self.app_window.set(r);
        let size = Rect::new(0, 0, r.right.wrapping_sub(r.left), r.bottom.wrapping_sub(r.top));
        self.base.set_area(size);
        self.area.set(size);
        let active = self.active_draw.borrow().clone();
        if let Some(a) = active
            && let Some(ab) = a.as_draw_context_buffer()
        {
            ab.reset_size();
        }
        true
    }

    /// `AdjustClientRect` / `AdjustClientPoint`: offset by the app window
    /// origin.
    pub fn adjust_client_rect(&self, r: &mut Rect) {
        let a = self.app_window.get();
        r.left += a.left;
        r.top += a.top;
        r.right += a.left;
        r.bottom += a.top;
    }
    pub fn adjust_client_point(&self, x: &mut i32, y: &mut i32) {
        let a = self.app_window.get();
        *x += a.left;
        *y += a.top;
    }
}

/// Reference counting uses the base buffer part's single counter. Querying answers this object's own interface ID and otherwise defers to the base buffer's query, whose `AddRef` shares the same counter.
impl Object for ScreenBuffer {
    // Interfaces exposed: its own screen-buffer interface first, then the base buffer's interfaces, all resolving to this object.
    framework::interfaces! { ScreenBuffer {
        dyn ScreenBufferInterface => |o| o.self_weak.borrow().upgrade().map(|m| m as Rc<dyn ScreenBufferInterface>),
        dyn BufferShader => |o| o.self_weak.borrow().upgrade().map(|m| m as Rc<dyn BufferShader>),
        dyn Object => |o| o.self_weak.borrow().upgrade().map(|m| m as Rc<dyn Object>),
        dyn BufferInterface => |o| o.self_weak.borrow().upgrade().map(|m| m as Rc<dyn BufferInterface>),
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&self.base),
            framework::refcount::Op::Release => framework::refcount::release(&self.base),
            framework::refcount::Op::Get => framework::refcount::get(&self.base),
        }
    }
}

impl ScreenBufferInterface for ScreenBuffer {
    fn is_page_flipping(&self) -> bool {
        false
    }
    /// Swap: renders the buffer area to the screen and asks for a flush.
    ///
    /// Unlike the original game, while the front end's compositor presents
    /// ([`set_presented_by_compositor`]) a screen without pixels gets the state calls only
    /// ([`GraphicSystemImpl::render_buffer_state_only`]). Its tiles would be drawn onto the 3D
    /// driver's target after the frame's 3D was already taken from it (`compose_3d` runs right
    /// after the renderer's Draw) and before the next Draw restores or clears the whole view;
    /// the window shows the compositor's layers, never that target. Drawing them cost a
    /// full-screen texture set per frame (about half of the game thread in Zoom 1 drags).
    fn swap(&self) -> bool {
        if !self.base.is_ready() {
            return false;
        }
        let Some(gs) = self.gs() else { return true };
        let a = self.base.get_buffer_area();
        if presented_by_compositor() && self.base.get_color_surface_bits().is_null() {
            gs.render_buffer_state_only(self, &a, &a);
        } else {
            gs.render_buffer_to_screen(self, &a, &a);
        }
        gs.lazy_flush_request();
        true
    }
    fn get_buffer_width_in_pixels(&self) -> u32 {
        let a = self.app_window.get();
        (a.right - a.left).cast_unsigned()
    }
    fn get_buffer_height_in_pixels(&self) -> u32 {
        let a = self.app_window.get();
        (a.bottom - a.top).cast_unsigned()
    }
}

impl ScreenBuffer {
    /// Swap through the ScreenBufferInterface interface.
    pub fn swap(&self) -> bool {
        ScreenBufferInterface::swap(self)
    }
}

impl BufferInterface for ScreenBuffer {
    fn init(&self, width: u32, height: u32, color_type: BufferColorType) -> bool {
        self.base.init_via(self, width, height, color_type)
    }
    fn shutdown(&self) -> bool {
        self.shutdown_screen()
    }
    /// Uninitialize: only clears the ready flag of an initialised screen.
    fn uninitialize(&self) -> bool {
        if !self.screen_initialized.get() {
            return false;
        }
        self.base.set_ready(false);
        true
    }
    /// Lock: refuses flags in 0xfe0, never needs surfaces.
    fn lock(&self, flags: u32) -> bool {
        if (flags.trunc::<u16>() & 0xfe0) != 0 {
            return false;
        }
        self.base.lock_without_surface(flags);
        true
    }
    fn unlock(&self, flags: u32) -> bool {
        if (flags.trunc::<u16>() & 0xfe0) != 0 {
            return false;
        }
        self.base.unlock(flags)
    }
    framework::delegate! { to self.base;
        fn is_locked(&self) -> bool;
        fn width(&self) -> u32;
        fn height(&self) -> u32;
    }
    fn get_buffer_area(&self) -> Rect {
        self.area.get()
    }
    framework::delegate! { to self.base;
        fn get_memory_usage(&self) -> u32;
        fn get_color_type(&self) -> BufferColorType;
        fn get_bits_per_pixel(&self) -> u32;
        fn get_bytes_per_pixel(&self) -> u32;
    }
    /// Fills by issuing a driver Clear on a viewport around `rect`, using bottom-up y and the unclipped rect, then restores the previous viewport.
    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        let mut src = Rect::new(0, 0, rect.right - rect.left, rect.bottom - rect.top);
        let mut dst = *rect;
        if !self.generic_buffer_clip(self, &mut src, &mut dst, clip) {
            return false;
        }
        let Some(gs) = self.gs() else { return true };
        let Some(d) = gs.gdriver() else { return true };
        let saved = d.get_viewport();
        let h = self.base.get_buffer_area().bottom;
        d.set_viewport(
            rect.left.cast_unsigned(),
            (h - rect.bottom).cast_unsigned(),
            (rect.right - rect.left).cast_unsigned(),
            (rect.bottom - rect.top).cast_unsigned(),
        );
        let (r, g, b) = self.convert_native_value_to_rgb(color).unwrap_or((0, 0, 0));
        d.clear_color(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0);
        d.clear(0x4000);
        d.set_viewport(
            saved.left.cast_unsigned(),
            saved.top.cast_unsigned(),
            (saved.right - saved.left).cast_unsigned(),
            (saved.bottom - saved.top).cast_unsigned(),
        );
        true
    }
    fn fill_ltrb(&self, color: u32, left: i32, top: i32, right: i32, bottom: i32, clip: Option<&Rect>) -> bool {
        self.fill(color, &Rect::new(left, top, right, bottom), clip)
    }
    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool {
        let a = self.area.get();
        self.fill(color, &a, clip)
    }
    framework::delegate! { to self.base;
        fn get_pixel(&self, x: u32, y: u32) -> u32;
        fn set_pixel(&self, x: u32, y: u32, value: u32);
        fn set_transparency(&self, color: u32);
        fn get_transparency(&self) -> bool;
        fn get_transparent_color(&self) -> Option<u32>;
        fn remove_transparency(&self);
    }
    fn is_pixel_transparent(&self, x: u32, y: u32) -> bool {
        self.base.is_pixel_transparent_via(self, x, y)
    }
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool {
        self.base.draw_line_via(self, x1, y1, x2, y2, color, thickness)
    }
    /// Blits via a software copy when the buffer has pixels; otherwise renders the buffer to the screen and then lazily flushes.
    fn blt(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool {
        if !self.base.get_color_surface_bits().is_null() {
            return self.base.blt_via(self, src, src_rect, dst_rect, clip);
        }
        if src_rect.right <= src_rect.left || src_rect.bottom <= src_rect.top {
            return true;
        }
        if let Some(gs) = self.gs() {
            gs.render_buffer_to_screen(src, src_rect, dst_rect);
            gs.lazy_flush_request();
        }
        true
    }
    framework::delegate! { to self.base;
        fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32;
        fn convert_native_value_to_rgb(&self, value: u32) -> Option<(u8, u8, u8)>;
        fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32;
        fn convert_native_value_to_rgba(&self, value: u32) -> Option<(u8, u8, u8, u8)>;
        fn get_color_surface_bits(&self) -> *mut u8;
        fn get_color_surface_stride(&self) -> i32;
        fn get_change_counter(&self) -> u32;
        fn get_hardware_cache(&self) -> Option<Rc<dyn BufferHardwareCache>>;
        fn is_ready(&self) -> bool;
    }
    fn set_hardware_cache(&self, cache: Option<Rc<dyn BufferHardwareCache>>) -> bool {
        self.base.set_hardware_cache_via(self, cache)
    }
    fn query_screen_buffer(&self) -> Option<Rc<dyn ScreenBufferInterface>> {
        let me: Rc<ScreenBuffer> = self.self_weak.borrow().upgrade()?;
        Some(me)
    }
    fn query_shade_color(&self) -> Option<(u8, u8, u8, u8)> {
        self.base.get_shade_color()
    }
    /// Falls through to the base buffer's query, which answers the shade interface ID with its own shade part.
    fn query_set_shade_color(&self, c0: u8, c1: u8, c2: u8, c3: u8) -> Option<bool> {
        Some(self.base.set_shade_color(c0, c1, c2, c3))
    }
    fn as_rc(&self) -> Option<Rc<dyn BufferInterface>> {
        let me: Rc<ScreenBuffer> = self.self_weak.borrow().upgrade()?;
        Some(me)
    }
}

impl BufferShader for ScreenBuffer {
    framework::delegate! { to self.base;
        fn set_shade_color(&self, c0: u8, c1: u8, c2: u8, c3: u8) -> bool;
        fn get_shade_color(&self) -> Option<(u8, u8, u8, u8)>;
    }
}

impl BufferVirtuals for ScreenBuffer {
    framework::delegate! { to self.base;
        fn generic_buffer_clip(&self, target: &dyn BufferInterface, src: &mut Rect, dst: &mut Rect, clip: Option<&Rect>) -> bool;
        fn destroy_surfaces(&self) -> bool;
        fn determine_pixel_format(&self);
    }
    fn create_surfaces(&self) -> bool {
        self.base.create_surfaces_via(self)
    }
    fn initialize_surfaces(&self) -> bool {
        self.base.initialize_surfaces_via(self)
    }
    fn blt_no_clip(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect) -> bool {
        self.base.blt_no_clip_via(self, src, src_rect, dst_rect)
    }
}

/// Screen color type when there is no graphic system yet: like
/// `GraphicSystemImpl::GetScreenColorType` without a screen buffer.
pub const DEFAULT_SCREEN_COLOR_TYPE: BufferColorType = BufferColorType::new(ct::NATIVE_1, 16);
