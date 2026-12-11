//! `Draw`: DrawContext, the draw context engines (render to buffer, to
//! hardware, to `SimGL`), the software span renderers, DrawSystemImpl.
//!
//! How the pieces fit (as in the original):
//!
//! * [`DrawContext`] is what game code draws with. `SetTarget` asks the
//!   draw system for an engine that can render into the target buffer.
//! * Engines ([`DrawContextEngine`]) either draw a primitive, or ask the
//!   context to tessellate it into simpler ones (triangles, quads, rects)
//!   or to rasterize it into spans, which come back through
//!   `DrawPreclippedSpanList`.
//! * [`DrawContextRenderToSimGL`] (on top of the generic
//!   [`hardware`] part, DrawContextRenderToHardware) renders into the
//!   screen buffer with the `SimGL` driver; [`DrawContextRenderToBuffer`]
//!   renders into plain buffers with the software span renderers.
//! * [`DrawSystemImpl`] is the service that keeps the engine factories and
//!   the hardware caches of buffers used as textures
//!   ([`BufferSimGLCache`]).
//! * [`DrawFontRenderer`] is the font renderer the game gives every font:
//!   text drawn into a draw-context buffer whose target the CPU cannot
//!   reach goes through the context as blits from a glyph texture page.

pub mod as_buffer;
pub mod context;
mod context_raster;
mod context_tess;
pub mod font_renderer;
pub mod hardware;
pub mod image_util;
pub mod interfaces;
pub mod render_to_buffer;
pub mod simgl;
pub mod simgl_cache;
pub mod soft_render;
pub mod span_list;
pub mod system;
pub mod tile_setup;
pub(crate) mod x86;

pub use as_buffer::DrawContextAsBuffer;
pub use context::DrawContext;
pub use font_renderer::DrawFontRenderer;
pub use interfaces::{
    DrawContextAsBufferInterface, DrawContextEngine, DrawContextEngineFactory, DrawContextInterface,
    DrawSystemInterface, draw_result, op,
};
pub use render_to_buffer::{DrawContextRenderToBuffer, DrawContextRenderToBufferFactory};
pub use simgl::{DrawContextRenderToSimGL, DrawContextRenderToSimGLFactory};
pub use simgl_cache::{BufferSimGLCache, BufferSimGLCacheInterface};
pub use span_list::SpanList;
pub use system::{DrawSystemImpl, draw_system};

/// Interface and class IDs used by this module. They are collected in
/// `crate::ids` by the coordinator; each cites where it was read.
pub mod ids {
    /// Interface ID under which the draw context answers when queried for it.
    pub const IID_IGZDRAWCONTEXT: u32 = 719729177;
    /// DrawContextRenderToBuffer / the interface lookup.
    pub const IID_IGZDRAWCONTEXTENGINE: u32 = 719817223;
    /// `DrawContextRenderTo{Buffer,SimGL}` the interface lookup.
    pub const IID_IGZDRAWCONTEXTENGINEFACTORY: u32 = 1798219628;
    /// Interface ID under which the draw system answers when queried for it; also the ID passed alongside the service ID when looking up the draw system.
    pub const IID_IGZDRAWSYSTEM: u32 = 1261347763;
    /// Service ID for the draw system. The system registers under this ID, with 1500000 as the second argument.
    pub const SERVICE_GZDRAWSYSTEM: u32 = 3_945_702_347; // -349264949 as a signed value
    pub const PRIORITY_GZDRAWSYSTEM: i32 = 1500000;
    /// Interface ID for the `SimGL` buffer cache part, which exposes `GetTileCount`, `GetMaxFragments` and `GetTile`. The signed form is -347271137.
    /// The render-to-SimGL image upload path requests this interface.
    pub const IID_IGZBUFFERSIMGLCACHE: u32 = 3947696159;
    /// Interface ID for the hardware-cache part of the buffer cache.
    pub const IID_IGZBUFFERHARDWARECACHE: u32 = 4200200121;
    /// Interface ID for the draw-context-as-buffer part, which exposes `GetContext`, `LockContext`, `UnlockContext` and related methods.
    pub const IID_IGZDRAWCONTEXTASBUFFER: u32 = 2872052523;
    /// `COM_DrawContextCLSID`
    pub const CLSID_GZDRAWCONTEXT: u32 = 182858254;
    /// `COM_DrawSystemCLSID`
    pub const CLSID_GZDRAWSYSTEM: u32 = 2_871_960_490; // -1423006806 as a signed value
    /// `COM_DrawContextAsBufferCLSID`
    pub const CLSID_GZDRAWCONTEXTASBUFFER: u32 = 2_872_052_512; // -1422914784 as a signed value
}
