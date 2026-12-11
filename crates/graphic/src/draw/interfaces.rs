//! The `Draw` COM interfaces: DrawContextInterface, DrawContextEngine,
//! DrawContextEngineFactory and DrawSystemInterface.
//!
//! Method order follows the vtables in the binary (DrawContext,
//! DrawContextRenderToBuffer, DrawSystemImpl); argument lists were read
//! from the machine code of the callers and implementations, where the
//! original text lost them (e.g. `SetGradientTransform`, `SetBltSource`).
//!
//! `Object*` parameters that only ever carry buffers (the blt source,
//! the engine target) are typed as `BufferInterface`: every caller QIs them for
//! BufferInterface (544416128) or ScreenBufferInterface first.

use std::rc::{Rc, Weak};

use framework::Object;
use framework::math::Rect;

use crate::buffer::{BufferHardwareCache, BufferInterface};
use crate::surface::BufferSurfaceDesc;

/// Drawing operations dispatched by the draw-context draw loop.
/// Points are (x, y) float pairs; the count passed with them is the number of points.
pub mod op {
    /// One point per pixel (`DirectDrawPoint`).
    pub const POINT: u32 = 0;
    /// Two points per segment.
    pub const LINE: u32 = 1;
    /// Four control points per curve.
    pub const CUBIC_BEZIER: u32 = 2;
    /// Two corners (left, top) (right, bottom) per rectangle.
    pub const FILL_RECT: u32 = 3;
    /// Two corners per ellipse (bounding box).
    pub const DRAW_ELLIPSE: u32 = 4;
    pub const FILL_ELLIPSE: u32 = 5;
    /// Three points per triangle.
    pub const FILL_TRI: u32 = 6;
    /// Four points per quad.
    pub const FILL_QUAD: u32 = 7;
    /// All the points form one polygon.
    pub const FILL_POLYGON: u32 = 8;
}

/// Result of the engine's draw call, as reported back to direct drawing.
pub mod draw_result {
    /// The engine drew the primitive.
    pub const HANDLED: i32 = 0;
    /// The context must break it into simpler primitives (Tesselate*).
    pub const TESSELATE: i32 = 1;
    /// The context must turn it into spans (Rasterize*) and send them
    /// through `DrawPreclippedSpanList`.
    pub const RASTERIZE: i32 = 2;
}

/// DrawContextInterface (IID 719729177), slots 3..47 of the DrawContext
/// vtable.
pub trait DrawContextInterface: Object {
    fn push_transform(&self);
    fn clip_reset(&self);
    fn clip(&self, rect: &Rect);
    fn clip_absolute(&self, rect: &Rect);
    /// Offset(const IntPoint&)
    fn offset(&self, x: i32, y: i32);
    fn offset_absolute(&self, x: i32, y: i32);
    fn pop_transform(&self);
    fn push_state(&self);
    fn pop_state(&self);
    fn get_canvas_area(&self) -> Rect;
    fn get_clip_rect(&self) -> Rect;
    fn get_origin(&self) -> (i32, i32);
    fn get_transform_stack_depth(&self) -> i32;
    fn is_target_attached(&self) -> bool;
    fn set_target(&self, target: Option<Rc<dyn BufferInterface>>);
    fn get_engine(&self) -> Option<Rc<dyn DrawContextEngine>>;
    fn reset_to_default_state(&self);
    /// SetColor(unsigned int): SetColor(0, color).
    fn set_color(&self, color: u32);
    /// SetColor(unsigned int index, unsigned int color): entry of the
    /// 4-color table (0xAARRGGBB).
    fn set_color_index(&self, index: u32, color: u32);
    fn set_alpha_blend(&self, mode: i32);
    fn set_blt_modulate(&self, on: bool);
    fn set_antialiasing(&self, on: bool);
    fn set_line_thickness(&self, thickness: f32);
    fn clear_gradient(&self);
    /// SetGradientTransform(const float (*)[4], float, float): rows are
    /// the color at the origin and its x and y derivatives, columns the
    /// channels; `None` turns the gradient off.
    fn set_gradient_transform(&self, matrix: Option<&[[f32; 4]; 3]>, x: f32, y: f32);
    fn clear_blt(&self);
    /// SetBlt(Object*, x, y, scaleX, scaleY)
    fn set_blt(&self, source: Option<&Rc<dyn BufferInterface>>, x: f32, y: f32, scale_x: f32, scale_y: f32);
    fn clear_blt_tiling(&self);
    fn set_blt_tiling(&self, tile: &Rect);
    fn clear(&self);
    fn point(&self, x: i32, y: i32);
    fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32);
    fn fill(&self, rect: &Rect);
    fn ellipse(&self, left: i32, top: i32, right: i32, bottom: i32);
    fn fill_ellipse(&self, left: i32, top: i32, right: i32, bottom: i32);
    fn blt(&self, source: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect);
    fn blt_tiled(&self, source: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect, x: i32, y: i32);
    fn flush(&self);
    fn is_suspended(&self) -> bool;
    fn suspend(&self);
    fn resume(&self);
    /// Draw(eDrawingOp, const float*, int count): `count` points, offset
    /// by the current transform.
    fn draw(&self, op: u32, points: &[f32], count: i32);
    fn draw_no_transform(&self, op: u32, points: &[f32], count: i32);
    fn lock(&self, desc: &mut BufferSurfaceDesc, write: bool) -> bool;
    fn unlock(&self);
    /// HD UI (not in the original): the port's DrawContext behind this
    /// interface, for the HD paths (its scale, `with_physical_pixels`);
    /// None for any other implementation. No COM call, so recording fakes
    /// see nothing.
    fn as_gz_draw_context(&self) -> Option<&crate::draw::context::DrawContext> {
        None
    }
}
framework::interface_id!(dyn DrawContextInterface = crate::draw::ids::IID_IGZDRAWCONTEXT);

/// DrawContextEngine (IID 719817223): what a draw context drives.
/// Slots 3..22 of the engine vtables.
pub trait DrawContextEngine: Object {
    /// Init(Object*): attach to the target.
    fn init(&self, target: &Rc<dyn BufferInterface>) -> bool;
    fn shutdown(&self);
    /// GetCanvasArea(IntRect&)
    fn get_canvas_area(&self, area: &mut Rect);
    fn set_clip_rect(&self, clip: &Rect);
    /// SetColorTable(int start, int count, const unsigned int*)
    fn set_color_table(&self, start: i32, count: i32, colors: &[u32]);
    fn set_alpha_blend(&self, mode: i32);
    fn set_blt_modulate(&self, on: bool);
    fn set_antialiasing(&self, on: bool);
    fn set_line_thickness(&self, thickness: f32);
    fn set_gradient_transform(&self, matrix: Option<&[[f32; 4]; 3]>, x: f32, y: f32);
    /// SetBltSource(Object*, x, y, scaleX, scaleY, IntRect& out):
    /// `out` receives the area the source covers on the target.
    fn set_blt_source(
        &self,
        source: Option<&Rc<dyn BufferInterface>>,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        out: &mut Rect,
    ) -> bool;
    fn clear_blt_tiling(&self);
    fn set_blt_tiling(&self, tile: &Rect);
    /// HD UI (not in the original): the blt source set next is stretched by
    /// the HD scale only (a whole number of target pixels per source
    /// pixel) and is to be sampled nearest. Never called at scale 1. The
    /// software engine always samples nearest.
    fn set_blt_nearest(&self, _on: bool) {}
    fn flush(&self);
    fn suspend(&self);
    fn resume(&self);
    fn lock_target(&self, desc: &mut BufferSurfaceDesc, write: bool) -> bool;
    fn unlock_target(&self);
    /// Draw(eDrawingOp, const float*, int): one of `draw_result`.
    fn draw(&self, op: u32, points: &[f32], count: i32) -> i32;
    /// DrawPreclippedSpanList(const unsigned int*, int count): `count`
    /// spans of two words, `y << 16 | x_start` and `y << 16 | x_end`
    /// (`x_end` exclusive), already clipped.
    fn draw_preclipped_span_list(&self, spans: &[u32], count: i32);
}
framework::interface_id!(dyn DrawContextEngine = crate::draw::ids::IID_IGZDRAWCONTEXTENGINE);

/// DrawContextEngineFactory (IID 1798219628).
pub trait DrawContextEngineFactory: Object {
    /// CreateEngine(Object* target, DrawContextEngine**)
    fn create_engine(&self, target: &Rc<dyn BufferInterface>) -> Option<Rc<dyn DrawContextEngine>>;
}
framework::interface_id!(dyn DrawContextEngineFactory = crate::draw::ids::IID_IGZDRAWCONTEXTENGINEFACTORY);

/// DrawSystemInterface (IID 1261347763), the DrawSystemImpl service.
pub trait DrawSystemInterface: Object {
    /// `AddEngine`: put a factory in front of the ones already known.
    fn add_engine(&self, factory: Rc<dyn DrawContextEngineFactory>);
    /// `CreateEngine`: asks every factory in turn.
    fn create_engine(&self, target: &Rc<dyn BufferInterface>) -> Option<Rc<dyn DrawContextEngine>>;
    /// CreatePrivateBuffer(BufferInterface**, int, int, eColorType): a buffer
    /// with its own draw context (DrawContextAsBuffer).
    fn create_private_buffer(&self, width: i32, height: i32, color_type: u32) -> Option<Rc<dyn BufferInterface>>;
    /// `RegisterBufferCache`: the system keeps a plain pointer (no `AddRef`),
    /// hence the weak reference.
    fn register_buffer_cache(&self, cache: Weak<dyn BufferHardwareCache>);
    fn unregister_buffer_cache(&self, cache: &Weak<dyn BufferHardwareCache>);
    fn flush_old_buffer_caches(&self, age: u32);
    fn flush_buffer_caches(&self);
    fn get_buffer_cache_clock(&self) -> u32;
}
framework::interface_id!(dyn DrawSystemInterface = crate::ids::IID_IGZDRAWSYSTEM);

/// Buffer-facing view of a draw context: the second interface that the implementing type exposes, alongside the base draw context.
pub trait DrawContextAsBufferInterface: Object {
    /// Returns this object viewed as an `BufferInterface`.
    fn as_igz_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    /// Returns the associated draw context, if any.
    fn get_context(&self) -> Option<Rc<dyn DrawContextInterface>>;
    /// Locks and returns the draw context, if available.
    fn lock_context(&self) -> Option<Rc<dyn DrawContextInterface>>;
    /// Releases the lock taken by `lock_context`.
    fn unlock_context(&self) -> bool;
    /// Initialises from a draw context and a buffer.
    fn init(&self, context: Rc<dyn DrawContextInterface>, buffer: Rc<dyn BufferInterface>) -> bool;
    /// Resets the size.
    fn reset_size(&self);
    /// Sets the blit shader from the given buffer.
    fn set_blt_shader(&self, source: &dyn BufferInterface);
    /// HD UI (not in the original): physical pixels per logical pixel (1
    /// unless made by `init_scaled`).
    fn scale(&self) -> u32 {
        1
    }
    /// HD UI (not in the original): the wrapped buffer (at scale `s`, `s`
    /// times the logical size).
    fn buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        None
    }
    /// Not in the original: the carried draw context as it is, without
    /// attaching it to the buffer (`get_context` attaches it). Its origin
    /// and clip rect say where this buffer's own drawing calls land.
    fn peek_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        None
    }
}
framework::interface_id!(dyn DrawContextAsBufferInterface = crate::draw::ids::IID_IGZDRAWCONTEXTASBUFFER);
