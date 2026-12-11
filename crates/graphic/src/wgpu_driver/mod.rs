//! The wgpu implementation of GDriverInterface, standing in for `nSGLDX7::cGDriver`
//! and the Mac Direct3D 7 → OpenGL shim
//! (Mac/DirectX/Source).
//!
//! Layers, as in the original:
//! - `gdriver`: `nSGLDX7::cGDriver` with its texture and primitive managers
//!   (`tex_manager`, `prim_manager`) and its buffer region and snapshot
//!   extensions (`regions`), talking to an `IDirect3DDevice7`
//!   (`d3d::D3dDevice`) and to `DirectDraw` (`d3d::DirectDraw`);
//! - `mac_device`: the Mac shim's `CDirect3DDevice7`, which turns D3D state
//!   into OpenGL state (`gl_state`), and its `CDirectDraw7` /
//!   `CDirectDrawSurface7`, whose Blt and Lock are GL pixel transfers
//!   (`gl_pixels`);
//! - `render`: wgpu reproducing that GL fixed-function state and those
//!   transfers, and reporting a lost device or surface (which the
//!   original's `TestCooperativeLevel` never does on the Mac) so cGDriver's
//!   loss and restore run.
//!
//! `WgpuDriver` puts them together behind `GDriverInterface` and the
//! `GBufferRegionExtension` / `GSnapshotExtension` interfaces.

pub mod command;
pub mod compositor;
pub mod d3d;
pub mod depth_ao;
pub mod gdriver;
pub mod gl_pixels;
pub mod gl_state;
pub mod help;
pub mod mac_device;
pub mod null_sink;
pub mod prim_manager;
pub mod regions;
pub mod render;
pub mod render_thread;
pub mod shaders;
pub mod surface;
pub mod tex_convert;
pub mod tex_manager;
pub mod vertex;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use framework::Object;
use framework::math::Rect;

use crate::buffer::BufferInterface;
use crate::simgl::driver::{
    GBufferRegionExtension, GDCombiner, GDIndices, GDMode, GDriverInterface, GSnapshotExtension,
};
use crate::simgl_help::vertex_format as vfmt;
pub use depth_ao::{DEPTH_AO_HALF_WGSL, DEPTH_RELIEF_COMPOSITE_WGSL, DepthReliefParams};
use framework::cast::*;
use gdriver::{DisplayInfo, GDriver};
use mac_device::MacDevice;
use mac_device::RenderSink;
pub use null_sink::NullSink;
use render::Renderer;
pub use render::retained::StaticSlotReplay;
pub use render_thread::{RenderBackend, render_thread_stats, shutdown};
pub use shaders::{
    CAS_SHARPEN_POST_WGSL, DrawClass, FrameBlock, ModShaderSpec, SHADOW_MAP_SIZE, ShaderError, ShaderSet, ShaderSlot,
};
use vertex::CanonicalVertex;

/// `COM_cSGLDriverDX7CLSID`: the class the wgpu driver registers as.
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_sign_loss)]
pub const CLSID_SGLDRIVERDX7: u32 = -1160025850i32 as u32;

/// The interface lookup cases.
pub mod iid {
    /// GDriverInterface (also answered for IID 1).
    pub const GDRIVER: u32 = crate::simgl::driver::iid::GDRIVER;
    /// GSnapshotExtension, the interface at `this + 8` (`CopyColorBuffer`).
    pub const SNAPSHOT_EXTENSION: u32 = crate::simgl::driver::iid::SNAPSHOT_EXTENSION;
    /// GDriverVertexBufferExtension: handed out by the primitive manager.
    pub const VERTEX_BUFFER_EXTENSION: u32 = 164464377;
    /// GDriverLightingExtension (`this + 0x10`).
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const LIGHTING_EXTENSION: u32 = -2015184771i32 as u32;
    /// GBufferRegionExtension (the primary base).
    pub const BUFFER_REGION_EXTENSION: u32 = crate::simgl::driver::iid::BUFFER_REGION_EXTENSION;
}

type Driver<S = Renderer> = GDriver<MacDevice<S>>;

/// What `WgpuDriver` needs from its sink besides the device's `RenderSink`
/// work: the window side and the read-back of the whole back buffer.
pub trait DriverSink: RenderSink + 'static {
    /// The window surface size changed.
    fn resize_window(&mut self, width: u32, height: u32);
    /// RGBA8 of the back buffer, rows top to bottom.
    fn read_back(&mut self) -> Vec<u8>;
    /// Back buffer size.
    fn size(&self) -> (u32, u32);
    /// How DXT textures are decoded.
    fn dxt_path(&self) -> render::DxtPath;
    /// Decodes DXT textures on the CPU even with BC support.
    fn force_cpu_dxt(&mut self);
    /// Exists only in Avenue (owner decision 2026-11-20): opens a scope whose draws render at scale
    /// 1, so the game's readbacks inside it are the original's
    /// ([`render::Renderer::begin_readback_scale1`]). A sink without a render scale has nothing to
    /// do.
    fn begin_readback_scale1(&mut self) {}
    /// Closes the scope [`DriverSink::begin_readback_scale1`] opened.
    fn end_readback_scale1(&mut self) {}
    /// Whether such a scope is open.
    fn in_readback_scale1(&self) -> bool {
        false
    }
    /// The scale the player's frame renders at (`HiDPI`; 1 for a sink without one).
    fn frame_scale(&self) -> u32 {
        1
    }
    /// [`render::Renderer::set_render_scale`]; a sink without a render scale ignores it.
    fn set_render_scale(&mut self, _scale: u32) {}
    /// [`render::Renderer::render_scale`].
    fn render_scale(&self) -> u32 {
        1
    }
    /// [`render::Renderer::target_size`] (the back buffer's size for a sink without a scale).
    fn target_size(&self) -> (u32, u32) {
        self.size()
    }
    /// [`render::Renderer::read_target_pixels`] (the back buffer for a sink without a scale).
    fn read_target_pixels(&mut self) -> Vec<u8> {
        self.read_back()
    }
    /// [`render::Renderer::submitted_target`]; None for a sink without a GPU target.
    fn submitted_target(&mut self) -> Option<(wgpu::Texture, wgpu::Device, wgpu::Queue)> {
        None
    }
    /// Exists only in Avenue: [`render::Renderer::set_frame_block`]; a sink without a GPU ignores
    /// it.
    fn set_frame_block(&mut self, _block: FrameBlock) {}
    /// Exists only in Avenue: [`render::Renderer::install_mod_shaders`]. A sink without a GPU only
    /// validates the shaders (naga), so a mod gets the same answer about its WGSL.
    fn install_mod_shaders(&mut self, spec: ModShaderSpec) -> Result<(), ShaderError> {
        ShaderSet::compose(&spec).map(|_| ())
    }
    /// Exists only in Avenue: [`render::Renderer::clear_mod_shaders`].
    fn clear_mod_shaders(&mut self) {}
    /// Exists only in Avenue: [`render::Renderer::set_shadow_light_vp`]; a sink without a GPU
    /// ignores it.
    fn set_shadow_light_vp(&mut self, _light_vp: Option<[[f32; 4]; 4]>) {}
    /// Exists only in Avenue: [`render::Renderer::read_presented_pixels`] (the back buffer for a
    /// sink without a post chain).
    fn read_presented_pixels(&mut self) -> Vec<u8> {
        self.read_target_pixels()
    }
    /// Exists only in Avenue, for speed: [`render::Renderer::begin_static_scene_capture`]; a sink
    /// without a GPU keeps nothing.
    fn begin_static_scene_capture(&mut self, _capture_view: [[f32; 4]; 4]) {}
    /// Exists only in Avenue: [`render::Renderer::end_static_scene_capture`] (false without a GPU).
    fn end_static_scene_capture(&mut self) -> bool {
        false
    }
    /// Exists only in Avenue: [`render::Renderer::has_retained_static_scene`].
    fn has_retained_static_scene(&self) -> bool {
        false
    }
    /// Exists only in Avenue: [`render::Renderer::invalidate_static_scene`].
    fn invalidate_static_scene(&mut self) {}
    /// Exists only in Avenue: [`render::Renderer::replay_static_scene`] (false without a GPU: the
    /// caller draws).
    fn replay_static_scene(&mut self, _new_view: [[f32; 4]; 4], _new_proj: [[f32; 4]; 4]) -> bool {
        false
    }
    /// Exists only in Avenue: [`render::Renderer::begin_static_scene_capture_slot`]; a sink without
    /// a GPU keeps nothing.
    fn begin_static_scene_capture_slot(&mut self, _slot: u64, _capture_view: [[f32; 4]; 4]) {}
    /// Exists only in Avenue: [`render::Renderer::begin_static_scene_capture_slot_with`]; a sink
    /// without a GPU keeps nothing.
    fn begin_static_scene_capture_slot_with(
        &mut self,
        _slot: u64,
        _capture_view: [[f32; 4]; 4],
        _opts: render::retained::StaticCaptureOptions,
    ) {
    }
    /// Exists only in Avenue: [`render::Renderer::end_static_scene_capture_slot`] (false without a
    /// GPU).
    fn end_static_scene_capture_slot(&mut self) -> bool {
        false
    }
    /// Exists only in Avenue: [`render::Renderer::has_retained_static_scene_slot`].
    fn has_retained_static_scene_slot(&self, _slot: u64) -> bool {
        false
    }
    /// Exists only in Avenue: [`render::Renderer::retained_static_scene_bytes`] (0 without a GPU).
    fn retained_static_scene_bytes(&self) -> u64 {
        0
    }
    /// Exists only in Avenue: [`render::Renderer::invalidate_static_scene_slot`].
    fn invalidate_static_scene_slot(&mut self, _slot: u64) {}
    /// Exists only in Avenue: [`render::Renderer::replay_static_scene_slot`] (false without a GPU).
    fn replay_static_scene_slot(&mut self, _slot: u64, _new_view: [[f32; 4]; 4], _new_proj: [[f32; 4]; 4]) -> bool {
        false
    }
    /// Exists only in Avenue: [`render::Renderer::set_static_scene_light`].
    fn set_static_scene_light(&mut self, _light: Option<[f32; 3]>) {}
    /// Exists only in Avenue: [`render::Renderer::set_static_scene_projection`].
    fn set_static_scene_projection(&mut self, _proj: Option<[[f32; 4]; 4]>) {}
    /// Exists only in Avenue: [`render::Renderer::replay_static_scene_slots`] (all false without a GPU: the
    /// caller draws every scene).
    fn replay_static_scene_slots(&mut self, slots: &[StaticSlotReplay]) -> Vec<bool> {
        vec![false; slots.len()]
    }
    /// Exists only in Avenue: [`render::Renderer::set_static_scene_max_distance`]; a sink without a GPU
    /// ignores it.
    fn set_static_scene_max_distance(&mut self, _max_dist: Option<f32>) {}
    /// Exists only in Avenue: [`render::Renderer::set_depth_relief_params`]; a sink without a GPU ignores it.
    fn set_depth_relief_params(&mut self, _params: DepthReliefParams) {}
}

impl DriverSink for Renderer {
    fn resize_window(&mut self, width: u32, height: u32) {
        Renderer::resize_window(self, width, height);
    }
    fn read_back(&mut self) -> Vec<u8> {
        Renderer::read_pixels(self)
    }
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    fn dxt_path(&self) -> render::DxtPath {
        self.dxt_path
    }
    fn force_cpu_dxt(&mut self) {
        Renderer::force_cpu_dxt(self);
    }
    fn begin_readback_scale1(&mut self) {
        Renderer::begin_readback_scale1(self);
    }
    fn end_readback_scale1(&mut self) {
        Renderer::end_readback_scale1(self);
    }
    fn in_readback_scale1(&self) -> bool {
        Renderer::in_readback_scale1(self)
    }
    fn frame_scale(&self) -> u32 {
        Renderer::frame_scale(self)
    }
    fn set_render_scale(&mut self, scale: u32) {
        Renderer::set_render_scale(self, scale);
    }
    fn render_scale(&self) -> u32 {
        Renderer::render_scale(self)
    }
    fn target_size(&self) -> (u32, u32) {
        Renderer::target_size(self)
    }
    fn read_target_pixels(&mut self) -> Vec<u8> {
        Renderer::read_target_pixels(self)
    }
    fn submitted_target(&mut self) -> Option<(wgpu::Texture, wgpu::Device, wgpu::Queue)> {
        Renderer::submitted_target(self)
    }
    fn set_frame_block(&mut self, block: FrameBlock) {
        Renderer::set_frame_block(self, block);
    }
    fn install_mod_shaders(&mut self, spec: ModShaderSpec) -> Result<(), ShaderError> {
        Renderer::install_mod_shaders(self, &spec)
    }
    fn clear_mod_shaders(&mut self) {
        Renderer::clear_mod_shaders(self);
    }
    fn set_shadow_light_vp(&mut self, light_vp: Option<[[f32; 4]; 4]>) {
        Renderer::set_shadow_light_vp(self, light_vp);
    }
    fn read_presented_pixels(&mut self) -> Vec<u8> {
        Renderer::read_presented_pixels(self)
    }
    fn begin_static_scene_capture(&mut self, capture_view: [[f32; 4]; 4]) {
        Renderer::begin_static_scene_capture(self, capture_view);
    }
    fn end_static_scene_capture(&mut self) -> bool {
        Renderer::end_static_scene_capture(self)
    }
    fn has_retained_static_scene(&self) -> bool {
        Renderer::has_retained_static_scene(self)
    }
    fn invalidate_static_scene(&mut self) {
        Renderer::invalidate_static_scene(self);
    }
    fn replay_static_scene(&mut self, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        Renderer::replay_static_scene(self, new_view, new_proj)
    }
    fn begin_static_scene_capture_slot(&mut self, slot: u64, capture_view: [[f32; 4]; 4]) {
        Renderer::begin_static_scene_capture_slot(self, slot, capture_view);
    }
    fn begin_static_scene_capture_slot_with(
        &mut self,
        slot: u64,
        capture_view: [[f32; 4]; 4],
        opts: render::retained::StaticCaptureOptions,
    ) {
        Renderer::begin_static_scene_capture_slot_with(self, slot, capture_view, opts);
    }
    fn end_static_scene_capture_slot(&mut self) -> bool {
        Renderer::end_static_scene_capture_slot(self)
    }
    fn has_retained_static_scene_slot(&self, slot: u64) -> bool {
        Renderer::has_retained_static_scene_slot(self, slot)
    }
    fn retained_static_scene_bytes(&self) -> u64 {
        Renderer::retained_static_scene_bytes(self)
    }
    fn invalidate_static_scene_slot(&mut self, slot: u64) {
        Renderer::invalidate_static_scene_slot(self, slot);
    }
    fn replay_static_scene_slot(&mut self, slot: u64, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        Renderer::replay_static_scene_slot(self, slot, new_view, new_proj)
    }
    fn set_static_scene_light(&mut self, light: Option<[f32; 3]>) {
        Renderer::set_static_scene_light(self, light);
    }
    fn set_static_scene_projection(&mut self, proj: Option<[[f32; 4]; 4]>) {
        Renderer::set_static_scene_projection(self, proj);
    }
    fn replay_static_scene_slots(&mut self, slots: &[StaticSlotReplay]) -> Vec<bool> {
        Renderer::replay_static_scene_slots(self, slots)
    }
    fn set_static_scene_max_distance(&mut self, max_dist: Option<f32>) {
        Renderer::set_static_scene_max_distance(self, max_dist);
    }
    fn set_depth_relief_params(&mut self, params: DepthReliefParams) {
        Renderer::set_depth_relief_params(self, params);
    }
}

/// Exists only in Avenue: the driver on the null sink (no GPU, nothing drawn), for the
/// headless test kernel; the game binary keeps `WgpuDriver` (= on wgpu).
pub type NullDriver = WgpuDriver<NullSink>;

/// The wgpu `SimGL` driver (`S`: where the shim's GL work goes; the wgpu
/// renderer in the game).
pub struct WgpuDriver<S: DriverSink = Renderer> {
    /// Dropped by hand, see `Drop`.
    inner: std::mem::ManuallyDrop<RefCell<Driver<S>>>,
    /// Exists only in Avenue: what redraws the game's 3D view for a readback of the last frame at
    /// Retina scale ([`WgpuDriver::set_readback_redraw`]).
    readback_redraw: RefCell<Option<Rc<dyn Fn()>>>,
    /// Exists only in Avenue: the settings last given to the renderer, cached here (asking costs no round trip
    /// to a render thread).
    st: Cell<WgpuDriverState>,
}

/// The renderer settings [`WgpuDriver`] mirrors. Plain `Copy` data, so it lives in one `Cell` and is
/// read or written whole (no borrow can be held across a call).
#[derive(Clone, Copy, Debug, Default)]
struct WgpuDriverState {
    /// The last [`WgpuDriver::set_static_scene_max_distance`], as the renderer keeps it.
    static_max_distance: Option<f32>,
    /// The last [`WgpuDriver::set_depth_relief_params`], sanitized as the renderer keeps it.
    depth_relief: DepthReliefParams,
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<WgpuDriverState>();
};

impl<S: DriverSink> Drop for WgpuDriver<S> {
    /// Dropped from a thread-local destructor (a service registry, say),
    /// the GPU objects are left to the process exit: tearing wgpu down
    /// there aborts on the Metal backend.
    fn drop(&mut self) {
        if !render::thread_teardown_started() {
            // SAFETY: `inner` is not used after this.
            unsafe { std::mem::ManuallyDrop::drop(&mut self.inner) }
        }
    }
}

impl<S: DriverSink> WgpuDriver<S> {
    fn from_sink(r: S, display: DisplayInfo) -> Rc<Self> {
        let mut g = GDriver::new(MacDevice::new(r));
        g.display = display;
        Rc::new(Self {
            inner: std::mem::ManuallyDrop::new(RefCell::new(g)),
            readback_redraw: RefCell::new(None),
            st: Cell::new(WgpuDriverState::default()),
        })
    }

    /// Init and `SetVideoMode` on the window-sized mode, and a first Flush:
    /// cGDriver only starts its primitive manager there, so draws are
    /// taken from the start.
    fn ready(self: Rc<Self>) -> Rc<Self> {
        self.init();
        let n = self.count_video_modes();
        self.set_video_mode(n.cast_signed() - 1, std::ptr::null_mut(), true, false);
        self.flush();
        self
    }
}

impl WgpuDriver<NullSink> {
    /// Exists only in Avenue: a driver on the null sink with a `width`×`height` back buffer, the
    /// same single video mode as `new_headless`.
    pub fn new_null(width: u32, height: u32) -> Rc<Self> {
        Self::from_sink(NullSink::new(width, height), DisplayInfo { modes: Vec::new(), max_window: (width, height) })
    }

    /// `new_null`, then what `new_headless_ready` does.
    pub fn new_null_ready(width: u32, height: u32) -> Rc<Self> {
        Self::new_null(width, height).ready()
    }

    /// Exists only in Avenue: a null-sink driver whose video modes are a display's (`modes`, the
    /// display's video modes) and its largest window, as
    /// [`WgpuDriver::new_headless_display_ready`].
    pub fn new_null_display_ready(modes: Vec<(u32, u32, u32)>, max_window: (u32, u32)) -> Rc<Self> {
        let (w, h) = initial_size(&modes, max_window);
        Self::from_sink(NullSink::new(w, h), DisplayInfo { modes, max_window }).ready()
    }
}

impl WgpuDriver<Renderer> {
    /// A driver rendering into an offscreen back buffer. Its only video
    /// mode is a 32-bit window of `width`×`height` (plus the standard
    /// window sizes that fit in it); call `init` and `set_video_mode`, or
    /// use `new_headless_ready`.
    pub fn new_headless(width: u32, height: u32) -> Option<Rc<Self>> {
        let r = Renderer::new_headless(width, height)?;
        Some(Self::from_sink(r, DisplayInfo { modes: Vec::new(), max_window: (width, height) }))
    }

    /// `new_headless`, then Init and `SetVideoMode` on the window-sized mode,
    /// and a first Flush: cGDriver only starts its primitive manager there,
    /// so draws are taken from the start.
    pub fn new_headless_ready(width: u32, height: u32) -> Option<Rc<Self>> {
        Some(Self::new_headless(width, height)?.ready())
    }

    /// A driver on an offscreen back buffer that reports the display's video modes: `modes` is the list of modes the display offers, and the driver's mode count reads it. `max_window` is the largest window size, or 9999 when unknown.
    /// Then Init, `SetVideoMode` on the last mode and a first Flush, as `new_headless_ready`. The canvas's `SetVideoMode` later resizes the back buffer to the size the graphic system chose.
    pub fn new_headless_display_ready(modes: Vec<(u32, u32, u32)>, max_window: (u32, u32)) -> Option<Rc<Self>> {
        let (w, h) = initial_size(&modes, max_window);
        let r = Renderer::new_headless(w, h)?;
        Some(Self::from_sink(r, DisplayInfo { modes, max_window }).ready())
    }

    /// [`WgpuDriver::new_headless_display_ready`] on the device the front end shares with its
    /// presenter (`compositor::SharedGpu`): the 3D frame is handed to the window as a texture.
    pub fn new_shared_display_ready(
        gpu: &compositor::SharedGpu,
        modes: Vec<(u32, u32, u32)>,
        max_window: (u32, u32),
    ) -> Rc<Self> {
        let (w, h) = initial_size(&modes, max_window);
        let r = Renderer::new_shared(gpu, w, h);
        Self::from_sink(r, DisplayInfo { modes, max_window }).ready()
    }

    /// A driver presenting to `window`. The display modes are the window's
    /// monitor's; the largest window is the window's current size.
    pub fn new_for_window(window: Arc<winit::window::Window>, width: u32, height: u32) -> Option<Rc<Self>> {
        let mut modes = Vec::new();
        if let Some(m) = window.current_monitor() {
            for v in m.video_modes() {
                let s = v.size();
                let e = (s.width, s.height, u32::from(v.bit_depth()));
                if !modes.contains(&e) {
                    modes.push(e);
                }
            }
        }
        let r = Renderer::new_for_window(window, width, height)?;
        Some(Self::from_sink(r, DisplayInfo { modes, max_window: (width, height) }))
    }
}

/// The front end's driver: the wgpu renderer inline on the game thread, or on its own thread
/// (`AVENUE_RENDER_THREAD=1`, see [`render_thread`]).
pub type FrontDriver = WgpuDriver<RenderBackend>;

impl WgpuDriver<RenderBackend> {
    /// [`WgpuDriver::new_headless_display_ready`] on a [`RenderBackend`] (the mode comes from
    /// `AVENUE_RENDER_THREAD`).
    pub fn new_backend_headless_display_ready(modes: Vec<(u32, u32, u32)>, max_window: (u32, u32)) -> Option<Rc<Self>> {
        let (w, h) = initial_size(&modes, max_window);
        let r = RenderBackend::new(Renderer::new_headless(w, h)?);
        Some(Self::from_sink(r, DisplayInfo { modes, max_window }).ready())
    }

    /// [`WgpuDriver::new_shared_display_ready`] on a [`RenderBackend`].
    pub fn new_backend_shared_display_ready(
        gpu: &compositor::SharedGpu,
        modes: Vec<(u32, u32, u32)>,
        max_window: (u32, u32),
    ) -> Rc<Self> {
        let (w, h) = initial_size(&modes, max_window);
        let r = RenderBackend::new(Renderer::new_shared(gpu, w, h));
        Self::from_sink(r, DisplayInfo { modes, max_window }).ready()
    }

    /// [`WgpuDriver::new_for_window`] on a [`RenderBackend`].
    pub fn new_backend_for_window(window: Arc<winit::window::Window>, width: u32, height: u32) -> Option<Rc<Self>> {
        let mut modes = Vec::new();
        if let Some(m) = window.current_monitor() {
            for v in m.video_modes() {
                let s = v.size();
                let e = (s.width, s.height, u32::from(v.bit_depth()));
                if !modes.contains(&e) {
                    modes.push(e);
                }
            }
        }
        let r = RenderBackend::new(Renderer::new_for_window(window, width, height)?);
        Some(Self::from_sink(r, DisplayInfo { modes, max_window: (width, height) }))
    }
}

/// The back buffer's size before the first `SetVideoMode`: the largest window, else the first
/// display mode, else 1024x768.
fn initial_size(modes: &[(u32, u32, u32)], max_window: (u32, u32)) -> (u32, u32) {
    if max_window.0 != 9999 && max_window.0 > 0 && max_window.1 > 0 {
        return max_window;
    }
    modes.first().map_or((1024, 768), |m| (m.0, m.1))
}

impl<S: DriverSink> WgpuDriver<S> {
    /// The front end's frame path (`compositor`): what is queued drawn and submitted, then the
    /// colour target (at the render scale) and its device. No CPU copy. None without a context.
    pub fn submitted_target(&self) -> Option<(wgpu::Texture, wgpu::Device, wgpu::Queue)> {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.submitted_target()
    }

    /// Exists only in Avenue for `HiDPI` (owner decision 2026-11-20; the front end sets the window's scale
    /// factor, `avenue::platform::frame`): the 3D is rasterized at `scale` target pixels per back-buffer
    /// pixel; the game still sees a back buffer of the video mode's size. See
    /// [`render::Renderer::set_render_scale`].
    pub fn set_render_scale(&self, scale: u32) {
        self.inner.borrow_mut().dev.sink.set_render_scale(scale);
    }

    /// See [`WgpuDriver::set_render_scale`] (1 unless the front end set another).
    pub fn render_scale(&self) -> u32 {
        self.inner.borrow().dev.sink.render_scale()
    }

    /// The high-resolution frame (tests): the colour target at its own resolution (the back buffer's
    /// size times the scale) as (width, height, RGBA8 rows top to bottom), after drawing what is
    /// queued.
    pub fn read_target_pixels(&self) -> (u32, u32, Vec<u8>) {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        let (w, h) = dev.sink.target_size();
        (w, h, dev.sink.read_target_pixels())
    }

    /// Exists only in Avenue (owner decision 2026-11-20: the game's readbacks are the original's):
    /// runs `f` with the 3D rendered at scale 1 into targets of its own, so what `f` draws and then
    /// reads (a GL pixel read, a colour buffer copy) is what the original reads; the player's frame
    /// at the window's scale is untouched. Nothing happens at scale 1, and nothing in the normal
    /// frame path: only the game's rare readbacks open such a scope (render/readback.rs).
    pub fn at_readback_scale<R>(&self, f: impl FnOnce() -> R) -> R {
        /// Closes the scope even when `f` unwinds.
        struct Close<'a, S: DriverSink>(&'a WgpuDriver<S>);
        impl<S: DriverSink> Drop for Close<'_, S> {
            fn drop(&mut self) {
                self.0.readback_scope(false);
            }
        }
        self.readback_scope(true);
        let _close = Close(self);
        f()
    }

    fn readback_scope(&self, open: bool) {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        // What is queued is drawn where it was meant to go first.
        prims.flush_internal(dev);
        if open {
            dev.sink.begin_readback_scale1();
        } else {
            dev.sink.end_readback_scale1();
        }
    }

    /// Exists only in Avenue: what redraws the game's 3D view (the front end's full redraw of the
    /// 3D view), for a colour buffer copy of the last frame while the player's frame is at a Retina
    /// scale and no readback scope is open (an album snapshot, a snapshot written to file): the
    /// view is drawn again at scale 1 and that is read. None: such a read answers the 2x2 mean.
    pub fn set_readback_redraw(&self, f: Option<Rc<dyn Fn()>>) {
        *self.readback_redraw.borrow_mut() = f;
    }

    /// Exists only in Avenue (`shaders`): the per-frame values mod shaders read, set once per frame
    /// by the front end (sun, time, camera, mod parameters).
    pub fn set_frame_block(&self, block: FrameBlock) {
        self.inner.borrow_mut().dev.sink.set_frame_block(block);
    }

    /// Exists only in Avenue (`shaders`): validates and installs a mod's shaders, after drawing
    /// what is queued with the current set. On any error the current set keeps rendering and the
    /// error (slot, line, column) is returned; nothing panics.
    pub fn install_mod_shaders(&self, spec: ModShaderSpec) -> Result<(), ShaderError> {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.install_mod_shaders(spec)
    }

    /// Exists only in Avenue (`shaders`): tags the draws that follow with `class` (terrain,
    /// building, cloud, UI...), which mod shaders read with `avenue_draw_class()` and the shadow
    /// pass uses to pick its casters. What is queued is drawn with the previous class first. The
    /// base shader never reads it: vanilla pixels do not change.
    pub fn set_draw_class(&self, class: DrawClass) {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        if dev.gl.draw_class == class {
            return;
        }
        prims.flush_internal(dev);
        dev.gl.draw_class = class;
    }

    /// Exists only in Avenue: the class [`WgpuDriver::set_draw_class`] set last.
    pub fn draw_class(&self) -> DrawClass {
        self.inner.borrow().dev.gl.draw_class
    }

    /// Exists only in Avenue (`shaders`): the directional light's view-projection (world to wgpu
    /// clip space, depth 0..1) of the shadow pass mod Lighting/Shadow slots read through
    /// `avenue_sample_shadow`; see [`render::Renderer::set_shadow_light_vp`].
    pub fn set_shadow_light_vp(&self, light_vp: [[f32; 4]; 4]) {
        self.set_shadow_light(Some(light_vp));
    }

    /// Exists only in Avenue (`shaders`): no shadow pass any more (`avenue_sample_shadow` answers
    /// 1.0).
    pub fn clear_shadow_light_vp(&self) {
        self.set_shadow_light(None);
    }

    fn set_shadow_light(&self, light_vp: Option<[[f32; 4]; 4]>) {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.set_shadow_light_vp(light_vp);
    }

    /// Exists only in Avenue (`shaders`): back to the base shaders at once, after drawing what is
    /// queued.
    pub fn clear_mod_shaders(&self) {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.clear_mod_shaders();
    }

    /// Exists only in Avenue (tests): what leaves the renderer for the window, post chain included,
    /// at the target's resolution (RGBA8, rows top to bottom), after drawing what is queued.
    pub fn read_presented_pixels(&self) -> Vec<u8> {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.read_presented_pixels()
    }

    /// Exists only in Avenue (speed, `render::retained`): draws what is queued, then keeps every
    /// draw that follows (still drawn as usual) as a static scene seen from `capture_view` (the
    /// view part of those draws' modelviews, GL column-major), until
    /// [`WgpuDriver::end_static_scene_capture`].
    pub fn begin_static_scene_capture(&self, capture_view: [[f32; 4]; 4]) {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.begin_static_scene_capture(capture_view);
    }

    /// Exists only in Avenue (`render::retained`): draws what is queued and moves the captured
    /// draws into persistent GPU buffers; true when a non-empty scene was retained (false over the
    /// VRAM cap, in deterministic runs, inside a readback scope, or without a GPU).
    pub fn end_static_scene_capture(&self) -> bool {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.end_static_scene_capture()
    }

    /// Exists only in Avenue (`render::retained`): whether a static scene is retained.
    pub fn has_retained_static_scene(&self) -> bool {
        self.inner.borrow().dev.sink.has_retained_static_scene()
    }

    /// Exists only in Avenue (`render::retained`): drops every retained scene's GPU buffers.
    pub fn invalidate_static_scene(&self) {
        self.inner.borrow_mut().dev.sink.invalidate_static_scene();
    }

    /// Exists only in Avenue (`render::retained`): [`WgpuDriver::begin_static_scene_capture`] into
    /// slot `slot`; the other slots stay resident.
    pub fn begin_static_scene_capture_slot(&self, slot: u64, capture_view: [[f32; 4]; 4]) {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.begin_static_scene_capture_slot(slot, capture_view);
    }

    /// Exists only in Avenue: takes the same arguments as [`Self::begin_static_scene_capture_slot`]
    /// but as options (offscreen: kept, not drawn; a byte cap).
    pub fn begin_static_scene_capture_slot_with(
        &self,
        slot: u64,
        capture_view: [[f32; 4]; 4],
        opts: render::retained::StaticCaptureOptions,
    ) {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.begin_static_scene_capture_slot_with(slot, capture_view, opts);
    }

    /// Exists only in Avenue: ends the capture into the slot the capture began with (least recently
    /// used slots are evicted past the VRAM budget or slot count).
    pub fn end_static_scene_capture_slot(&self) -> bool {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.end_static_scene_capture_slot()
    }

    /// Exists only in Avenue: the VRAM that all retained scenes take together.
    pub fn retained_static_scene_bytes(&self) -> u64 {
        self.inner.borrow().dev.sink.retained_static_scene_bytes()
    }

    /// Exists only in Avenue: whether slot `slot` holds a scene.
    pub fn has_retained_static_scene_slot(&self, slot: u64) -> bool {
        self.inner.borrow().dev.sink.has_retained_static_scene_slot(slot)
    }

    /// Exists only in Avenue: drops slot `slot`'s scene alone.
    pub fn invalidate_static_scene_slot(&self, slot: u64) {
        self.inner.borrow_mut().dev.sink.invalidate_static_scene_slot(slot);
    }

    /// Exists only in Avenue: the game's current global light for the retained scenes
    /// ([`render::Renderer::set_static_scene_light`]): captures keep it, replays relight to it.
    pub fn set_static_scene_light(&self, light: Option<[f32; 3]>) {
        self.inner.borrow_mut().dev.sink.set_static_scene_light(light);
    }

    /// Exists only in Avenue: the camera projection of the captures that follow
    /// ([`render::Renderer::set_static_scene_projection`]): a captured draw keeps its own depth
    /// offset from it on replay.
    pub fn set_static_scene_projection(&self, proj: Option<[[f32; 4]; 4]>) {
        self.inner.borrow_mut().dev.sink.set_static_scene_projection(proj);
    }

    /// Exists only in Avenue: [`WgpuDriver::replay_static_scene`] of slot `slot`.
    pub fn replay_static_scene_slot(&self, slot: u64, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.replay_static_scene_slot(slot, new_view, new_proj)
    }

    /// Exists only in Avenue: after what is queued, the retained scene drawn from VRAM as seen from
    /// `new_view` / `new_proj` (GL eye and clip space, column-major) over the target as it is
    /// (clear it first). False when nothing was drawn and the caller must draw the scene itself: no
    /// scene, deterministic runs, a readback scope (F5), or a texture of the scene dropped.
    pub fn replay_static_scene(&self, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.replay_static_scene(new_view, new_proj)
    }

    /// Exists only in Avenue: after what is queued, every slot of `slots` drawn from its own camera in one
    /// batch (one shadow pass and one submission for all of them,
    /// [`render::Renderer::replay_static_scene_slots`]). Answers, per entry in order, whether it was drawn;
    /// the caller draws the scenes answered false itself. Without a GPU every answer is false.
    pub fn replay_static_scene_slots(&self, slots: &[StaticSlotReplay]) -> Vec<bool> {
        if slots.is_empty() {
            return Vec::new();
        }
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.replay_static_scene_slots(slots)
    }

    /// Exists only in Avenue: how far from a perspective replay's eye, in metres, a retained chunk is still
    /// drawn ([`render::Renderer::set_static_scene_max_distance`]; meant for where the view fog is total).
    /// None, or a limit that is not a positive finite number, skips nothing for distance.
    pub fn set_static_scene_max_distance(&self, max_dist: Option<f32>) {
        let max_dist = max_dist.filter(|m| m.is_finite() && *m > 0.0);
        let mut st = self.st.get();
        st.static_max_distance = max_dist;
        self.st.set(st);
        self.inner.borrow_mut().dev.sink.set_static_scene_max_distance(max_dist);
    }

    /// Exists only in Avenue: the limit [`Self::set_static_scene_max_distance`] set last (None by default).
    pub fn static_scene_max_distance(&self) -> Option<f32> {
        self.st.get().static_max_distance
    }

    /// Exists only in Avenue (visual quality): the built-in depth relief stage's settings ([`depth_ao`]:
    /// half-resolution contact AO, filmic curve, sharpening, aerial haze), sanitized. All zero (the default)
    /// turns it off entirely; the renderer never runs it in deterministic runs or inside a readback scope.
    pub fn set_depth_relief_params(&self, params: DepthReliefParams) {
        let params = params.sanitized();
        let mut st = self.st.get();
        let unchanged = st.depth_relief == params;
        st.depth_relief = params;
        self.st.set(st);
        if unchanged {
            return;
        }
        self.inner.borrow_mut().dev.sink.set_depth_relief_params(params);
    }

    /// Exists only in Avenue: the settings [`Self::set_depth_relief_params`] set last, sanitized.
    pub fn depth_relief_params(&self) -> DepthReliefParams {
        self.st.get().depth_relief
    }

    /// The window was resized: the presentation surface follows (the back
    /// buffer keeps the video mode's size until the next `SetVideoMode`).
    pub fn resize(&self, width: u32, height: u32) {
        self.inner.borrow_mut().dev.sink.resize_window(width, height);
    }

    /// End of frame: `cGDriver::Flush` (draw the queue, present, begin the
    /// next scene) — or, when the wgpu device or surface was lost, the
    /// driver's loss, and at the following call its restore on a new
    /// device.
    pub fn present(&self) {
        self.inner.borrow_mut().flush();
    }

    /// RGBA8 of the back buffer (rows top to bottom), after drawing what
    /// is queued.
    pub fn read_pixels(&self) -> Vec<u8> {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        dev.sink.read_back()
    }

    /// The colour (RGBA8) and depth of the back buffer's `w`×`h` rectangle whose top left corner
    /// is (`x`, `top`) in screen coordinates (origin top left), rows top to bottom, after drawing
    /// what is queued. Pixels outside the buffer read as 0.
    pub fn read_rect(&self, x: i32, top: i32, w: i32, h: i32) -> (Vec<u8>, Vec<f32>) {
        if w <= 0 || h <= 0 {
            return (Vec::new(), Vec::new());
        }
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.flush_internal(dev);
        let (_, bh) = dev.sink.size();
        // glReadPixels' origin is the bottom left corner and its rows go upwards.
        let y = bh.cast_signed() - top - h;
        let stride = w.wrap::<usize>() * 4;
        let mut color = vec![0u8; stride * h.wrap::<usize>()];
        let mut depth = vec![0u8; stride * h.wrap::<usize>()];
        dev.sink.read_pixels(x, y, w, h, gl_pixels::gl::RGBA, gl_pixels::gl::UNSIGNED_BYTE, &mut color, stride);
        dev.sink.read_pixels(x, y, w, h, gl_pixels::gl::DEPTH_COMPONENT, gl_pixels::gl::FLOAT, &mut depth, stride);
        let mut rgba = Vec::with_capacity(color.len());
        let mut z = Vec::with_capacity(w.wrap::<usize>() * h.wrap::<usize>());
        for r in (0..h.wrap::<usize>()).rev() {
            rgba.extend_from_slice(&color[r * stride..(r + 1) * stride]);
            z.extend(
                depth[r * stride..(r + 1) * stride]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]])),
            );
        }
        (rgba, z)
    }

    /// Back buffer size.
    pub fn size(&self) -> (u32, u32) {
        let g = self.inner.borrow();
        g.dev.sink.size()
    }

    /// How DXT textures are decoded.
    pub fn dxt_path(&self) -> render::DxtPath {
        self.inner.borrow().dev.sink.dxt_path()
    }

    /// Decodes DXT textures on the CPU (av_image) even with BC support.
    pub fn force_cpu_dxt(&self) {
        self.inner.borrow_mut().dev.sink.force_cpu_dxt();
    }

    // The GL framebuffer objects of the backing store.
    // The renderer creates, saves and restores its backing store with GL_EXT_framebuffer_object/_blit directly, not through the driver interface, so these calls go straight to the context. Primitives still queued in the driver are not flushed first, since GL would not see them either.

    /// The backing store framebuffer: its name and whether it is complete
    /// (None: the sink has no framebuffer objects).
    pub fn gl_create_framebuffer(&self, width: i32, height: i32) -> Option<(u32, bool)> {
        self.inner.borrow_mut().dev.gl_create_framebuffer(width, height)
    }

    /// glBlitFramebufferEXT from framebuffer `read` to `draw` (0: the back
    /// buffer); rectangles (x0, y0, x1, y1), origin bottom left.
    pub fn gl_blit_framebuffer(&self, read: u32, draw: u32, src: [i32; 4], dst: [i32; 4], mask: u32, filter: u32) {
        self.inner.borrow_mut().dev.gl_blit_framebuffer(read, draw, src, dst, mask, filter);
    }

    /// glDeleteFramebuffersEXT.
    pub fn gl_delete_framebuffer(&self, fbo: u32) {
        self.inner.borrow_mut().dev.gl_delete_framebuffer(fbo);
    }

    /// Runs `f` on the driver state (tests and tools).
    pub fn with_state<R>(&self, f: impl FnOnce(&mut Driver<S>) -> R) -> R {
        f(&mut self.inner.borrow_mut())
    }

    // --- GDriverVertexBufferExtension --------------------------------

    /// `GetVertexBufferName`.
    pub fn vertex_buffer_name(&self, format: u32) -> u32 {
        self.inner.borrow().prims.vertex_buffer_name(format)
    }

    /// `VertexBufferType`.
    pub fn vertex_buffer_type(&self, buffer: u32) -> u32 {
        self.inner.borrow().prims.vertex_buffer_type(buffer)
    }

    /// `MaxVertices`.
    pub fn max_vertices(&self, buffer: u32) -> u32 {
        self.inner.borrow().prims.max_vertices(buffer)
    }

    /// `GetVertices` + fill + `ReleaseVertices`: `fill` writes `count` canonical
    /// vertices into the ring (the original hands out a pointer).
    pub fn fill_vertices(&self, buffer: u32, count: u32, fill: impl FnOnce(&mut [CanonicalVertex])) -> bool {
        let mut g = self.inner.borrow_mut();
        let GDriver { prims, dev, .. } = &mut *g;
        match prims.ext_get_vertices(dev, buffer, count) {
            Some(v) => {
                fill(v);
                prims.ext_release_vertices();
                true
            }
            None => false,
        }
    }

    /// DrawPrims(buffer, prim): applies the texture stages, then draws the
    /// vertices of the last fill.
    pub fn draw_prims(&self, _buffer: u32, prim: u32) {
        let mut g = self.inner.borrow_mut();
        g.apply_texture_state();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.ext_draw_prims(dev, prim);
    }

    /// DrawPrimsIndexed(buffer, prim, indices).
    pub fn draw_prims_indexed(&self, _buffer: u32, prim: u32, indices: &[u16]) {
        let mut g = self.inner.borrow_mut();
        g.apply_texture_state();
        let GDriver { prims, dev, .. } = &mut *g;
        prims.ext_draw_prims_indexed(dev, prim, indices);
    }

    // --- GDriverLightingExtension -----------------------------------

    pub fn enable_lighting(&self, enable: bool) {
        self.inner.borrow_mut().enable_lighting(enable);
    }

    pub fn enable_light(&self, index: u32, enable: bool) {
        self.inner.borrow_mut().enable_light(index, enable);
    }

    pub fn light_model_ambient(&self, r: f32, g: f32, b: f32, a: f32) {
        self.inner.borrow_mut().light_model_ambient(r, g, b, a);
    }

    pub fn light_color(&self, index: u32, which: u32, rgba: &[f32; 4]) {
        self.inner.borrow_mut().light_color(index, which, rgba);
    }

    pub fn light_colors(
        &self,
        index: u32,
        ambient: Option<&[f32; 4]>,
        diffuse: Option<&[f32; 4]>,
        specular: Option<&[f32; 4]>,
    ) {
        self.inner.borrow_mut().light_colors(index, ambient, diffuse, specular);
    }

    /// `LightPosition` and `LightDirection` are empty in nSGLDX7.
    pub fn light_position(&self, _index: u32, _xyz: &[f32; 3]) {}

    pub fn light_direction(&self, _index: u32, _xyz: &[f32; 3]) {}

    pub fn material_color(&self, which: u32, rgba: &[f32; 4]) {
        self.inner.borrow_mut().material_color(which, rgba);
    }

    pub fn material_colors(
        &self,
        ambient: Option<&[f32; 4]>,
        diffuse: Option<&[f32; 4]>,
        specular: Option<&[f32; 4]>,
        emissive: Option<&[f32; 4]>,
        power: f32,
    ) {
        self.inner.borrow_mut().material_colors(ambient, diffuse, specular, emissive, power);
    }
}

impl<S: DriverSink> Object for WgpuDriver<S> {
    // Answers the COM interfaces this driver supports, checked in this order: `GDriverLightingExtension`, `GDriverInterface`, `GSnapshotExtension`, `Object`, `GBufferRegionExtension`.
    // The port has no trait for the lighting and vertex buffer extensions. Lighting is provided by the driver's inherent methods, and the primitive manager has no COM face, so those two IIDs are not answered. Nothing in the port queries the driver for them.
    framework::interfaces! { WgpuDriver<S> {
        dyn GDriverInterface,
        dyn GSnapshotExtension,
        dyn Object,
        dyn GBufferRegionExtension,
    } }
    // AddRef/Release: no last-release action, the `Rc` counts.
}

impl<S: DriverSink> GDriverInterface for WgpuDriver<S> {
    fn draw_arrays(&self, prim: u32, first: i32, count: i32) {
        // SAFETY: interleaved_arrays' contract covers the vertices drawn.
        unsafe { self.inner.borrow_mut().draw_arrays(prim, first, count) }
    }
    fn draw_elements(&self, prim: u32, count: i32, indices: GDIndices<'_>) {
        // SAFETY: as draw_arrays.
        unsafe { self.inner.borrow_mut().draw_elements(prim, count, indices) }
    }
    unsafe fn interleaved_arrays(&self, format: u32, stride: i32, vertices: *const u8) {
        self.inner.borrow_mut().interleaved_arrays(format, stride, vertices);
    }
    fn make_vertex_format(&self, element_types: &[u32]) -> u32 {
        vfmt::make_standard_vertex_format(element_types)
    }
    fn make_vertex_format_standard(&self, format: u32) -> u32 {
        vfmt::pack_standard_vertex_format(format)
    }
    fn vertex_format_stride(&self, format: u32) -> i32 {
        vfmt::standard_vf_stride(format)
    }
    fn vertex_format_element_offset(&self, format: u32, element: u32, index: u32) -> i32 {
        vfmt::standard_vf_element_offset(format, element, index)
    }
    fn vertex_format_num_elements(&self, format: u32, element: u32) -> i32 {
        vfmt::standard_vf_num_elements(format, element)
    }
    fn clear(&self, mask: u32) {
        self.inner.borrow_mut().clear(mask);
    }
    fn clear_color(&self, r: f32, g: f32, b: f32, a: f32) {
        self.inner.borrow_mut().clear_color(r, g, b, a);
    }
    fn clear_depth(&self, depth: f64) {
        self.inner.borrow_mut().clear_depth(depth);
    }
    fn clear_stencil(&self, stencil: i32) {
        self.inner.borrow_mut().clear_stencil(stencil);
    }
    fn color_mask(&self, enable: bool) {
        self.inner.borrow_mut().color_mask(enable);
    }
    fn depth_func(&self, func: u32) {
        self.inner.borrow_mut().depth_func(func);
    }
    fn depth_mask(&self, enable: bool) {
        self.inner.borrow_mut().depth_mask(enable);
    }
    fn stencil_func(&self, func: u32, reference: i32, mask: u32) {
        self.inner.borrow_mut().stencil_func(func, reference, mask);
    }
    fn stencil_mask(&self, mask: u32) {
        self.inner.borrow_mut().stencil_mask(mask);
    }
    fn stencil_op(&self, fail: u32, zfail: u32, zpass: u32) {
        self.inner.borrow_mut().stencil_op(fail, zfail, zpass);
    }
    fn blend_func(&self, src: u32, dst: u32) {
        self.inner.borrow_mut().blend_func(src, dst);
    }
    fn alpha_func(&self, func: u32, reference: f32) {
        self.inner.borrow_mut().alpha_func(func, reference);
    }
    fn shade_model(&self, model: u32) {
        self.inner.borrow_mut().shade_model(model);
    }
    fn bind_texture(&self, target: u32, texture: u32) {
        self.inner.borrow_mut().bind_texture(target, texture);
    }
    fn tex_image_2d(
        &self,
        target: u32,
        level: i32,
        internal_format: u32,
        width: i32,
        height: i32,
        border: i32,
        format: u32,
        data_type: u32,
        pixels: Option<&[u8]>,
    ) {
        self.inner.borrow_mut().tex_image_2d(
            target,
            level,
            internal_format,
            width,
            height,
            border,
            format,
            data_type,
            pixels,
        );
    }
    fn pixel_store(&self, pname: u32, alignment: i32) {
        self.inner.borrow_mut().pixel_store(pname, alignment);
    }
    fn tex_env_mode(&self, target: u32, pname: u32, mode: u32) {
        self.inner.borrow_mut().tex_env_mode(target, pname, mode);
    }
    fn tex_env_values(&self, target: u32, pname: u32, values: &[f32]) {
        self.inner.borrow_mut().tex_env_values(target, pname, values);
    }
    fn tex_parameter(&self, target: u32, pname: u32, setting: u32) {
        self.inner.borrow_mut().tex_parameter(target, pname, setting);
    }
    fn set_texture(&self, texture: u32, stage: u32) {
        self.inner.borrow_mut().set_texture(texture, stage);
    }
    fn get_texture(&self, stage: u32) -> u32 {
        self.inner.borrow().get_texture(stage)
    }
    framework::delegate! { to self.inner.borrow_mut();
        fn create_texture(&self, internal_format: u32, width: u32, height: u32, levels: u32, hints: u32) -> u32;
        fn load_texture_level(&self, texture: u32, level: u32, x: u32, y: u32, width: u32, height: u32, format: u32, data_type: u32, stride: u32, texels: &[u8]) -> bool;
    }
    fn set_combiner(&self, combiner: &GDCombiner, stage: u32) {
        self.inner.borrow_mut().set_combiner(combiner, stage);
    }
    fn fog_mode(&self, pname: u32, setting: u32) {
        self.inner.borrow_mut().fog_mode(pname, setting);
    }
    fn fog_values(&self, pname: u32, values: &[f32]) {
        self.inner.borrow_mut().fog_values(pname, values);
    }
    fn color_multiplier(&self, r: f32, g: f32, b: f32) {
        self.inner.borrow_mut().color_multiplier(r, g, b);
    }
    fn alpha_multiplier(&self, a: f32) {
        self.inner.borrow_mut().alpha_multiplier(a);
    }
    fn enable_vertex_colors(&self, color: bool, alpha: bool) {
        self.inner.borrow_mut().enable_vertex_colors(color, alpha);
    }
    fn gen_textures(&self, out: &mut [u32]) {
        self.inner.borrow_mut().gen_textures(out);
    }
    fn delete_textures(&self, textures: &[u32]) {
        self.inner.borrow_mut().delete_textures(textures);
    }
    fn is_texture(&self, texture: u32) -> bool {
        self.inner.borrow().tex.is_valid(texture)
    }
    fn prioritize_textures(&self, textures: &[u32], priorities: &[f32]) {
        self.inner.borrow_mut().prioritize_textures(textures, priorities);
    }
    fn are_textures_resident(&self, textures: &[u32], resident: &mut [bool]) -> bool {
        self.inner.borrow_mut().are_textures_resident(textures, resident)
    }
    fn matrix_mode(&self, target: u32) {
        self.inner.borrow_mut().matrix_mode(target);
    }
    fn load_matrix(&self, m: &[f32; 16]) {
        self.inner.borrow_mut().load_matrix(m);
    }
    fn load_identity(&self) {
        self.inner.borrow_mut().load_identity();
    }
    fn flush(&self) {
        self.inner.borrow_mut().flush();
    }
    fn enable(&self, state: u32) {
        self.inner.borrow_mut().enable(state);
    }
    fn disable(&self, state: u32) {
        self.inner.borrow_mut().disable(state);
    }
    fn is_enabled(&self, state: u32) -> bool {
        self.inner.borrow_mut().is_enabled(state)
    }
    /// `cGDriver::GetBoolean` writes nothing.
    fn get_boolean(&self, _param: u32) -> Option<bool> {
        None
    }
    fn get_integer(&self, pname: u32) -> Option<i32> {
        Some(self.inner.borrow().get_integer(pname))
    }
    /// `cGDriver::GetFloat` writes nothing.
    fn get_float(&self, _param: u32) -> Option<f32> {
        None
    }
    fn get_error(&self) -> u32 {
        self.inner.borrow_mut().get_error()
    }
    fn tex_stage(&self, stage: u32) {
        self.inner.borrow_mut().tex_stage(stage);
    }
    fn tex_stage_coord(&self, source: u32) {
        self.inner.borrow_mut().tex_stage_coord(source);
    }
    fn tex_stage_matrix(&self, m: Option<&[f32; 16]>, a: u32, b: u32, flags: u32) {
        self.inner.borrow_mut().tex_stage_matrix(m, a, b, flags);
    }
    fn tex_stage_combine_mode(&self, pname: u32, mode: u32) {
        self.inner.borrow_mut().tex_stage_combine_mode(pname, mode);
    }
    fn tex_stage_combine_source(&self, pname: u32, source: u32) {
        self.inner.borrow_mut().tex_stage_combine_source(pname, source);
    }
    fn tex_stage_combine_operand(&self, pname: u32, operand: u32) {
        self.inner.borrow_mut().tex_stage_combine_operand(pname, operand);
    }
    fn tex_stage_combine_scale(&self, pname: u32, scale: u32) {
        self.inner.borrow_mut().tex_stage_combine_scale(pname, scale);
    }
    framework::delegate! { to self.inner.borrow_mut();
        fn count_video_modes(&self) -> u32;
        fn get_video_mode_info(&self, index: u32) -> Option<GDMode>;
    }
    /// `cGDriver::GetVideoModeInfo(sGDMode&)`: the current mode (index -1
    /// when none is set).
    fn get_current_video_mode_info(&self) -> Option<GDMode> {
        Some(self.inner.borrow().mode)
    }
    fn set_video_mode(&self, mode: i32, window: *mut std::ffi::c_void, windowed: bool, flip: bool) -> bool {
        self.inner.borrow_mut().set_video_mode(mode, window as usize, windowed, flip)
    }
    fn polygon_offset(&self, offset: u32) {
        self.inner.borrow_mut().polygon_offset(offset);
    }
    fn bit_blt(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
    ) {
        self.inner.borrow_mut().bit_blt();
    }
    fn stretch_blt(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _sw: i32,
        _sh: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
    ) {
        self.inner.borrow_mut().stretch_blt();
    }
    fn bit_blt_alpha(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
        _color: u32,
    ) {
        self.inner.borrow_mut().bit_blt_alpha();
    }
    fn stretch_blt_alpha(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _sw: i32,
        _sh: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
        _color: u32,
    ) {
        self.inner.borrow_mut().stretch_blt_alpha();
    }
    fn bit_blt_alpha_modulate(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
        _color: u32,
    ) {
        self.inner.borrow_mut().bit_blt_alpha_modulate();
    }
    fn stretch_blt_alpha_modulate(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _sw: i32,
        _sh: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
        _color: u32,
    ) {
        self.inner.borrow_mut().stretch_blt_alpha_modulate();
    }
    fn set_viewport_full(&self) {
        self.inner.borrow_mut().set_viewport_full();
    }
    fn set_viewport(&self, x: u32, y: u32, width: u32, height: u32) {
        self.inner.borrow_mut().set_viewport(x, y, width, height);
    }
    fn get_viewport(&self) -> Rect {
        self.inner.borrow().get_viewport()
    }
    fn get_gz_clsid(&self) -> u32 {
        CLSID_SGLDRIVERDX7
    }
    framework::delegate! { to self.inner.borrow_mut();
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
    }
    fn is_device_ready(&self) -> bool {
        self.inner.borrow().is_device_ready()
    }
    /// gDriverInfo (gDriverInfoPrefix, then the adapter's description).
    fn get_driver_info(&self) -> String {
        "SimGL wgpu driver\n".to_string()
    }
    fn query_buffer_region_extension(&self) -> Option<&dyn GBufferRegionExtension> {
        Some(self)
    }
    fn query_snapshot_extension(&self) -> Option<&dyn GSnapshotExtension> {
        Some(self)
    }
}

impl<S: DriverSink> GBufferRegionExtension for WgpuDriver<S> {
    fn buffer_region_enabled(&self) -> bool {
        self.inner.borrow().buffer_region_enabled()
    }
    framework::delegate! { to self.inner.borrow_mut();
        fn new_buffer_region(&self, kind: u32) -> u32;
        fn delete_buffer_region(&self, region: u32) -> bool;
        fn read_buffer_region(&self, region: u32, x: i32, y: i32, width: i32, height: i32, src_x: i32, src_y: i32) -> bool;
        fn draw_buffer_region(&self, region: u32, x: i32, y: i32, width: i32, height: i32, dst_x: i32, dst_y: i32) -> bool;
    }
    framework::delegate! { to self.inner.borrow();
        fn is_buffer_region(&self, region: u32) -> bool;
        fn can_do_partial_region_writes(&self) -> bool;
        fn can_do_offset_reads(&self) -> bool;
    }
}

impl<S: DriverSink> GSnapshotExtension for WgpuDriver<S> {
    /// Equivalent of `cGDriver::CopyColorBuffer`. Exists only in Avenue (owner decision
    /// 2026-11-20):
    /// outside a readback scope at a Retina scale, the last frame is drawn again at scale 1 for it
    /// ([`WgpuDriver::set_readback_redraw`]), so the bytes are the original's.
    fn copy_color_buffer(
        &self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        buffer: Option<Rc<dyn BufferInterface>>,
    ) -> Option<Rc<dyn BufferInterface>> {
        let redraw = {
            let g = self.inner.borrow();
            (g.dev.sink.frame_scale() > 1 && !g.dev.sink.in_readback_scale1())
                .then(|| self.readback_redraw.borrow().clone())
                .flatten()
        };
        match redraw {
            Some(redraw) => self.at_readback_scale(|| {
                redraw();
                self.inner.borrow_mut().copy_color_buffer(x, y, width, height, buffer)
            }),
            None => self.inner.borrow_mut().copy_color_buffer(x, y, width, height, buffer),
        }
    }

    fn snapshot_scope(&self, f: &mut dyn FnMut()) {
        self.at_readback_scale(f);
    }
}

/// What receives the class of the draws that follow ([`set_draw_class_tagger`]).
pub type DrawClassTagger = Rc<dyn Fn(DrawClass)>;

thread_local! {
    /// Where [`tag_draws`] sends classes ([`set_draw_class_tagger`]); only the game thread draws.
    static DRAW_CLASS_TAGGER: RefCell<Option<DrawClassTagger>> = const { RefCell::new(None) };
    /// The class the innermost live [`DrawClassScope`] set.
    static TAGGED_CLASS: std::cell::Cell<DrawClass> = const { std::cell::Cell::new(DrawClass::Unknown) };
}

/// Exists only in Avenue (mod shaders): installs (or removes, with `None`) what receives the
/// classes [`tag_draws`] gives, so the front end (terrain, models, the game's own shadows) can tag
/// its draws without holding the driver. The host installs the live driver's
/// [`WgpuDriver::set_draw_class`] only while a mod shader set is installed in live play; without a
/// tagger no draw is tagged and every tagging site runs the original's code.
pub fn set_draw_class_tagger(tagger: Option<DrawClassTagger>) {
    DRAW_CLASS_TAGGER.with(|t| *t.borrow_mut() = tagger);
    TAGGED_CLASS.set(DrawClass::Unknown);
}

/// Exists only in Avenue (mod shaders): whether a tagger is installed ([`set_draw_class_tagger`]),
/// so a tagging site can skip even the work of finding its class while no mod shader set reads it.
pub fn draw_tagging_on() -> bool {
    DRAW_CLASS_TAGGER.with(|t| t.borrow().is_some())
}

fn send_draw_class(class: DrawClass) {
    let tagger = DRAW_CLASS_TAGGER.with(|t| t.borrow().clone());
    if let Some(tagger) = tagger {
        tagger(class);
    }
}

/// Exists only in Avenue (mod shaders): tags the draws that follow with `class` until the returned
/// scope drops, which gives back the class that was in force before (scopes nest). `None`, with
/// nothing tagged, while no tagger is installed.
#[must_use = "the class holds only while the scope lives"]
pub fn tag_draws(class: DrawClass) -> Option<DrawClassScope> {
    if !draw_tagging_on() {
        return None;
    }
    let previous = TAGGED_CLASS.replace(class);
    send_draw_class(class);
    Some(DrawClassScope { previous })
}

/// The scope of a [`tag_draws`] class; dropping it gives the previous class back.
pub struct DrawClassScope {
    previous: DrawClass,
}

impl Drop for DrawClassScope {
    fn drop(&mut self) {
        TAGGED_CLASS.set(self.previous);
        send_draw_class(self.previous);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use framework::object::IID_OBJECT;
    use framework::object::RoleLookup;

    /// Answers the interface queries the port supports, in the order they are checked. The lighting and vertex buffer extensions (no trait in the port) and other IIDs are refused.
    #[test]
    fn driver_faces_follow_the_original_qi() {
        assert_eq!(NullDriver::interface_ids(), &[0xa455_4849, 0xe69b_fe2a, IID_OBJECT, 0x6695_65fe]);
        let d = NullDriver::new_null_ready(64, 48);
        let g = d.role::<dyn GDriverInterface>().expect("cIGZGDriver");
        assert!(g.is_device_ready());
        assert!(d.role::<dyn GSnapshotExtension>().is_some());
        assert!(d.role::<dyn GBufferRegionExtension>().is_some());
        let u = d.role::<dyn Object>().expect("Object");
        assert!(std::ptr::eq(Rc::as_ptr(&u).cast::<u8>(), Rc::as_ptr(&d).cast::<u8>()));
        for other in [iid::LIGHTING_EXTENSION, iid::VERTEX_BUFFER_EXTENSION, 0x1234_5678] {
            assert!(d.clone().by_id(other).is_none(), "0x{other:08x}");
        }
    }
}

#[cfg(test)]
mod draw_class_tag_tests {
    use super::*;

    /// Behaviour: scopes nest and each gives back the class before it; without a tagger nothing is tagged.
    /// Why: port-only; the terrain tags the game's shadows inside its own terrain scope, and the UI drawn after the
    /// 3D view must be back to `Unknown`, which mod shaders leave alone.
    #[test]
    fn tag_scopes_nest_and_give_the_previous_class_back() {
        let sent = Rc::new(RefCell::new(Vec::new()));
        assert!(!draw_tagging_on());
        assert!(tag_draws(DrawClass::Terrain).is_none(), "no tagger: nothing is tagged");
        let sink = sent.clone();
        set_draw_class_tagger(Some(Rc::new(move |c| sink.borrow_mut().push(c))));
        {
            let _terrain = tag_draws(DrawClass::Terrain);
            {
                let _shadow = tag_draws(DrawClass::GameShadow);
            }
            let _building = tag_draws(DrawClass::Building);
        }
        set_draw_class_tagger(None);
        assert_eq!(
            *sent.borrow(),
            [
                DrawClass::Terrain,
                DrawClass::GameShadow,
                DrawClass::Terrain,
                DrawClass::Building,
                DrawClass::Terrain,
                DrawClass::Unknown,
            ]
        );
        assert_eq!(TAGGED_CLASS.with(std::cell::Cell::get), DrawClass::Unknown);
    }

    /// Behaviour: neither the game's own shadows nor moving models go into the shadow map.
    /// Why: port-only; the map is kept between frames, so a moving caster would leave a trail, and the game's flat
    /// shadows are what the mod's shadows replace.
    #[test]
    fn game_shadows_and_dynamic_models_cast_no_shadow() {
        assert!(!DrawClass::GameShadow.casts_shadow());
        assert!(!DrawClass::Dynamic.casts_shadow());
        assert!(DrawClass::Building.casts_shadow());
    }
}
