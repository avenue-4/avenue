//! Field layout of the struct: a base field with its count, the message target in `target`,
//! an initialized flag, three packed render states, seven texture bindings, tracked indicators as
//! a multimap keyed by u8, hidden tracker types as a set, the per-type maximum and count (7 each),
//! the active indicator, and screen rects as a list.
//! Init takes the texture binding factory from `SL::spTextureBindingFactory`, the same service the
//! framework lookup finds. With `SL::spRenderer` it stops at `pack_render_state`, which lives in
//! av_scene3d; avenue does not depend on av_scene3d yet.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use av_iface::*;
use av_win::win::WinInterface;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::string::EngineString;
use graphic::buffer::BufferInterface;

use crate::twenty_four_hour_clock::Timer;

/// PackedRenderStateBits (8 B: the state, the mask), as av_scene3d's `PackedRenderStateBits`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct PackedRenderState {
    pub state: u32,
    pub mask: u32,
}

impl PackedRenderState {
    /// Packs the render state; implemented as `PackedRenderStateBits::pack_render_state` in av_scene3d.
    #[allow(clippy::too_many_arguments)]
    /// Delegates to av_scene3d's implementation; the packed state keeps the same 8-byte layout.
    pub fn pack_render_state(
        &mut self,
        b0: bool,
        b1: bool,
        b2: bool,
        b3: bool,
        b4: bool,
        i5: i32,
        b6: bool,
        shadow_x: i32,
        shadow_y: i32,
        shadow_offset: i32,
        shadow_color: i32,
        f: f32,
        width: i32,
        height: i32,
    ) {
        let mut rs = ::av_scene3d::packed_render_state::PackedRenderStateBits { state: self.state, mask: self.mask };
        rs.pack_render_state(
            b0,
            b1,
            b2,
            b3,
            b4,
            i5,
            b6,
            shadow_x,
            shadow_y,
            shadow_offset,
            shadow_color,
            f,
            width,
            height,
        );
        self.state = rs.state;
        self.mask = rs.mask;
    }
}

/// The FSH texture instance IDs that Init binds to the seven texture bindings, in order.
pub const INIT_TEXTURE_IDS: [u32; 7] = [339829153, 339829154, 339829155, 1269886195, 733031711, 1269886195, 339829154];
/// The message Init registers and Shutdown removes (-1966429857).
pub const MSG_DISPATCH_VIEW: u32 = <msg::FlushBufferCaches as MessageId>::ID;
/// AutomatonInterface's IID as `RemoveTrackInfo` asks the tracked occupant (-1447817467).
pub const IID_AUTOMATON_DISPATCH: u32 = 0xa9b4_0f05;
/// The automaton flag `RemoveTrackInfo` clears (0x200000).
pub const K_AUTOMATA_FLAG_TRACKED: u32 = 0x0020_0000;
/// The window param sEnumChildWindows asks (-420898562): windows with it do not count.
pub const K_WIN_PARAM_SKIP: u32 = 0xe6e9_98fe;
/// The window ids sEnumChildWindows skips.
pub const SKIPPED_WINDOW_IDS: [u32; 3] = [0xaa32_bce6, 0xea8c_ad14, 0x4c30_e4fa];
/// `TrackInfo` flag: hidden from the priority sort (0x10).
pub const TRACK_FLAG_SKIP_PRIORITY: u32 = 0x10;
/// `TrackInfo` flag: the top-priority indicator of its occupant (0x800).
pub const TRACK_FLAG_TOP_PRIORITY: u32 = 0x800;

/// Screen rect and its tracker type (20 bytes; 0xff means any).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct TRectInfo {
    pub rect: GridRect<i32>,
    pub tracker: u8,
    /// Padding bytes copied with the struct; the original leaves them uninitialized (stack bytes),
    /// and the port writes 0.
    pub pad: [u8; 3],
}

/// The indicator map key: the original's multimap keyed by u8, stored as a `BTreeMap` keyed by
/// (key, insertion sequence). A track is inserted at the upper bound of its key, so equal keys
/// keep insertion order, as the sequence does.
pub type TrackKey = (u8, u32);

/// Tracked indicator record, holding only the fields the functions in this file use.
#[derive(Default)]
pub struct TrackInfo {
    /// Identifier for the track, a 32-bit value.
    pub handle: u32,
    /// The kind of tracker.
    pub tracker_type: i32,
    /// The tracked occupant, held by reference.
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    /// The indicator texture id (0: none).
    pub texture: u32,
    /// The call number that is printed.
    pub call_number: u32,
    /// For types 3 and 4, the PNG instance (group 0x46a006b0) of the icon; 0: the file at
    /// `image_path`.
    pub image_instance: u32,
    /// For types 3 and 4, the image file path (a string).
    pub image_path: EngineString,
    /// Zeroed when the track is set up; read by nothing ported.
    pub reserved: u64,
    /// The icon's texture binding (`**binding` is its texture id).
    pub binding: Option<Rc<TextureBindingRef>>,
    /// The overlay quad (4 vertices of x, y, z, u, v) drawn with `texture` when flag 2.
    pub overlay_verts: [[f32; 5]; 4],
    /// The icon quad (4 vertices of x, y, z, u, v) drawn with the binding.
    pub icon_verts: [[f32; 5]; 4],
    /// The overlay's 2D width and height.
    pub overlay_size: [f32; 2],
    /// The indicator's last screen rect (left, top, right, bottom).
    pub screen_rect: GridRect<i32>,
    /// The icon's last screen center (Update; the last value is copied as raw bits).
    pub last_center: [f32; 3],
    /// The button state that `SetActiveIndicator` writes.
    pub button_state: i32,
    /// The alpha (fade and flash).
    pub alpha: f32,
    /// Flags.
    pub flags: u32,
    /// The flash timer that `FlashIndicator` lowers to the period.
    pub flash_timer: f32,
    /// The flash period.
    pub flash_period: f32,
    /// The 3D model of a type 6 indicator, held by reference count; released through its base
    /// interface.
    pub animated_model: Option<Rc<dyn ModelInstanceAnimatedInterface>>,
    /// The model processor over `animated_model` for type 6 indicators; destroyed and freed with
    /// it.
    pub model_processor: Option<Box<::av_scene3d::model_processor::ModelProcessor>>,
}

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The IID `BuildWindowClipList` enumerates the view's children with (0x22ba0121).
pub const K_ENUM_CHILD_WINDOWS_IID: u32 = 0x22ba_0121;

/// `SL::spView3DWin` as an `WinInterface`.
fn view3d_win() -> Option<Rc<dyn WinInterface>> {
    view_env().view3d_win()
}

/// Tracker byte of a 2D icon's screen rect, by tracker type.
pub const K_TRACKER_CLIP_PRIORITY: [u8; 7] = [1, 1, 1, 1, 2, 2, 3];

/// The 2D icon quad that Update turns to face the occupant: x, y, z, u, v per corner.
pub const ICON_QUAD_2D: [[f32; 5]; 4] = [
    [-32.0, -32.0, 0.0, 0.0, 0.0],
    [-32.0, 32.0, 0.0, 0.0, 1.0],
    [32.0, 32.0, 0.0, 1.0, 1.0],
    [32.0, -32.0, 0.0, 1.0, 0.0],
];

/// The `DrawContext` calls of Update. `DrawContext` is not ported: its non-virtual methods,
/// by address, as the original calls them.
pub trait DispatchDrawContext {
    /// When `overlay_suppressed` returns true, Update returns at once.
    fn overlay_suppressed(&self) -> bool;
    fn clear_tex_transform(&self, stage: i32);
    fn set_model_transform(&self, t: &Transform);
    fn set_transparency(&self, alpha: f32);
    fn set_render_state(&self, state: &PackedRenderState);
    fn set_texture(&self, id: i32, stage: i32);
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: &[[f32; 5]]);
    fn reset_transparency(&self);
    fn reset_model_view_transform(&self);
    /// Calls the renderer's 2D camera-view setter before a 2D icon is drawn.
    fn f48_slot_25(&self);
    /// Calls the renderer's 3D camera-view setter after the 2D icon.
    fn f48_slot_24(&self);
    /// Draws `model` with this context (used by the 3D model indicator update).
    fn draw_model(&self, model: &Rc<dyn ModelInstanceInterface>, force: bool) -> bool;
}

/// The renderer held by the draw context (`renderer`); the original does not test it for null.
fn dc_renderer_call(d: &::av_scene3d::draw_context::DrawContext, f: impl FnOnce(&dyn Render3DInterface)) {
    let r = d.renderer.borrow().clone().expect("SC4DrawContext +0x48 (the original does not test it)");
    f(&*r);
}

/// The port's `DrawContext` (av_scene3d) as Update calls it.
impl DispatchDrawContext for ::av_scene3d::draw_context::DrawContext {
    /// Reads bool record 28 of the render properties.
    fn overlay_suppressed(&self) -> bool {
        self.render_properties
            .borrow()
            .as_ref()
            .expect("SC4DrawContext +0x50 (the original does not test it)")
            .bool_value(28)
    }
    fn clear_tex_transform(&self, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::clear_tex_transform(self, stage);
    }
    fn set_model_transform(&self, t: &Transform) {
        ::av_scene3d::draw_context::DrawContext::set_model_transform(self, t);
    }
    fn set_transparency(&self, alpha: f32) {
        ::av_scene3d::draw_context::DrawContext::set_transparency(self, alpha);
    }
    fn set_render_state(&self, state: &PackedRenderState) {
        let s = ::av_scene3d::packed_render_state::PackedRenderStateBits { state: state.state, mask: state.mask };
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, &s);
    }
    fn set_texture(&self, id: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, id, stage);
    }
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: &[[f32; 5]]) {
        assert!(verts.len() >= count as usize, "DrawPrims: fewer vertices than count");
        // SAFETY: `verts` holds `count` format-2 vertices (x, y, z, u, v) for the draw.
        unsafe {
            self.draw_prims_buffer(prim.cast_unsigned(), format.cast_unsigned(), count, verts.as_ptr().cast::<u8>());
        }
    }
    fn reset_transparency(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_transparency(self);
    }
    fn reset_model_view_transform(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Calls the 2D camera-view setter on the renderer.
    fn f48_slot_25(&self) {
        dc_renderer_call(self, av_api::Render3DInterface::set_2d_camera_view);
    }
    /// Calls the 3D camera-view setter on the renderer.
    fn f48_slot_24(&self) {
        dc_renderer_call(self, av_api::Render3DInterface::set_3d_camera_view);
    }
    /// Draws the model with this same context.
    fn draw_model(&self, model: &Rc<dyn ModelInstanceInterface>, force: bool) -> bool {
        model.draw(self, force)
    }
}

/// The renderer's shared draw context (`Rc<DrawContext>`): the same calls.
impl DispatchDrawContext for Rc<::av_scene3d::draw_context::DrawContext> {
    fn overlay_suppressed(&self) -> bool {
        DispatchDrawContext::overlay_suppressed(&**self)
    }
    fn clear_tex_transform(&self, stage: i32) {
        DispatchDrawContext::clear_tex_transform(&**self, stage);
    }
    fn set_model_transform(&self, t: &Transform) {
        DispatchDrawContext::set_model_transform(&**self, t);
    }
    fn set_transparency(&self, alpha: f32) {
        DispatchDrawContext::set_transparency(&**self, alpha);
    }
    fn set_render_state(&self, state: &PackedRenderState) {
        DispatchDrawContext::set_render_state(&**self, state);
    }
    fn set_texture(&self, id: i32, stage: i32) {
        DispatchDrawContext::set_texture(&**self, id, stage);
    }
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: &[[f32; 5]]) {
        DispatchDrawContext::draw_prims(&**self, prim, format, count, verts);
    }
    fn reset_transparency(&self) {
        DispatchDrawContext::reset_transparency(&**self);
    }
    fn reset_model_view_transform(&self) {
        DispatchDrawContext::reset_model_view_transform(&**self);
    }
    fn f48_slot_25(&self) {
        DispatchDrawContext::f48_slot_25(&**self);
    }
    fn f48_slot_24(&self) {
        DispatchDrawContext::f48_slot_24(&**self);
    }
    /// Draws the model with this same context.
    fn draw_model(&self, model: &Rc<dyn ModelInstanceInterface>, force: bool) -> bool {
        model.draw(self, force)
    }
}

/// Update reads these globals from outside `this`: `SL::spView3D`, `SL::spView3DWin`, `SL::spViewUtilities`, `SL::spRM`, COM, `WCM`... At runtime they are always reached through [`SlDispatchViewEnv`] (the SL globals themselves, nothing installed). The tests in this file swap in a recorder of the calls and their order via `set_dispatch_view_env` (test-only).
pub trait DispatchViewEnv {
    /// The current view level, from `SL::spView3D`.
    fn view3d_current_view_level(&self) -> i32;
    /// `SL::spView3DWin` as a WinInterface.
    fn view3d_win(&self) -> Option<Rc<dyn WinInterface>>;
    /// Projects a point into 2D viewport coordinates via `SL::spViewUtilities`.
    fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]);
    /// `**binding`: the texture id a TextureBindingRef starts with.
    fn binding_texture_id(&self, binding: &Rc<TextureBindingRef>) -> i32;
    /// Returns (zoom, rotation) from `SL::spViewUtilities`.
    fn get_zoom_and_rotation(&self) -> (i32, i32);
    /// Converts viewport units to world units via `SL::spViewUtilities`.
    fn viewport_units_to_world_units(&self, units: f32) -> f32;
    /// Three floats from `SL::spViewUtilities`: the cosf divisor, and the atan2f yaw of the negated
    /// other two.
    fn view_utilities_f20_f5c_f64(&self) -> (f32, f32, f32);
    /// For types 3 and 4 without a PNG instance: creates an image-loading instance of class
    /// 0xa2ffb5d3 through the COM factory, loads the file at the path into a buffer, then releases
    /// the instance. None: no instance or no buffer (the original returns).
    fn load_image_file(&self, path: &EngineString) -> Option<Rc<dyn BufferInterface>>;
    /// For types 3 and 4 with a PNG instance: looks up the resource {0x856ddbac, 0x46a006b0,
    /// instance} from `SL::spRM`, then reads its buffer (the resource is released after the width
    /// and height are read). Outer None: the lookup failed (the original returns); inner None: a
    /// null buffer (the original crashes).
    fn load_ui_image(&self, instance: u32) -> Option<Option<Rc<dyn BufferInterface>>>;
    /// Creates a buffer through `SL::spGS`. None: no `SL::spGS` or it failed.
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    /// `BuildCallNumberDisplay`: the window manager's system font lookup, using font id 0x68963c4c
    /// (`AddRef`'d; the original releases it at the end).
    fn call_number_font(&self) -> Rc<dyn CallNumberFont>;
    /// For tracker type 6, looks up the animated model for the resource key; when there is none, returns false (or a null instance).
    fn animated_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>>;
    /// Lighting manager for the 3D model indicator, from `SL::spLightingManager`.
    fn lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>>;
    /// The group lookup is done here rather than through the automaton interface: that lookup returns
    /// only the group id, so this code looks the group up again via the city, then the automata script
    /// system, then the group by id. Id 0, or no city or no script system, yields null.
    fn automata_group(&self, id: u32) -> Option<Rc<OccupantGroupTemplate>>;
}

/// The font `BuildCallNumberDisplay` renders the call number with (its vtable slots, by
/// offset, as the original calls them).
pub trait CallNumberFont {
    /// The font's int setting: read before and restored after.
    fn get_f78(&self) -> i32;
    /// The font's style setting is set to 3 for the call number, then restored.
    fn set_f80(&self, v: i32);
    /// Text width (text, len): the text's width in pixels.
    fn text_width(&self, text: &str) -> i32;
    /// Text height (text, len): the text's height in pixels.
    fn text_height(&self, text: &str) -> i32;
    /// Draws the text (buffer, 0, 0, text, len, 0xff000000, 0x8000000, 0, 0).
    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &self,
        buffer: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &str,
        color: u32,
        flags: u32,
        offset_x: i32,
        offset_y: i32,
    );
}

/// Height of the icon above the occupant for each zoom level, in viewport units.
pub const K_CALL_NUMBER_Y_OFFSET: [f32; 6] = [20.0, 30.0, 40.0, 50.0, 60.0, 60.0];
/// The occupant type `TrackOccupant` gives flag 1 (662775968 = 0x278128a0).
pub const K_OCCUPANT_TYPE_PARK_ICON: u32 = 0x2781_28a0;
/// The occupant types `TrackOccupant` flags as tracked automata (1231968131, -942901775).
pub const K_OCCUPANT_TYPE_VEHICLE_A: u32 = 0x496e_5783;
pub const K_OCCUPANT_TYPE_VEHICLE_B: u32 = 0xc7cc_75f1;

thread_local! {
    /// Tick timer with argument 4, built on first use; stopped at every Update and restarted after the indicators.
    static TICK_TIMER: RefCell<Timer> = RefCell::new(Timer::new(4));
}

#[cfg(test)]
thread_local! {
    static TEST_ENV: RefCell<Option<Rc<dyn DispatchViewEnv>>> = const { RefCell::new(None) };
}

/// Installs (or removes) the call recorder the tests use in place of [`SlDispatchViewEnv`].
#[cfg(test)]
pub(crate) fn set_dispatch_view_env(e: Option<Rc<dyn DispatchViewEnv>>) {
    TEST_ENV.with(|c| *c.borrow_mut() = e);
}

fn view_env() -> Rc<dyn DispatchViewEnv> {
    #[cfg(test)]
    if let Some(e) = TEST_ENV.with(|c| c.borrow().clone()) {
        return e;
    }
    Rc::new(SlDispatchViewEnv)
}

/// The game's [`DispatchViewEnv`]: the SL globals themselves (`av_iface::sl`).
pub struct SlDispatchViewEnv;

/// `SL::spViewUtilities` as the avenue `ViewUtilities` (the plain struct or a `RefCell` of it inside the `dyn Any`); it is not tested for null.
fn with_sp_view_utilities<R>(f: impl FnOnce(&::av_render::view_utilities::ViewUtilities) -> R) -> R {
    let vu = ctx().view_utilities();
    ::av_render::view_utilities::with_view_utilities(&vu, f)
}

/// The system font, from the window manager's `system_font`, as `BuildCallNumberDisplay` calls it.
struct SystemCallNumberFont(Rc<dyn graphic::font::FontInterface>);

impl CallNumberFont for SystemCallNumberFont {
    fn get_f78(&self) -> i32 {
        self.0.get_antialiasing().cast_signed()
    }
    fn set_f80(&self, v: i32) {
        self.0.set_antialiasing(v.cast_unsigned());
    }
    fn text_width(&self, text: &str) -> i32 {
        self.0.get_string_width(text.as_bytes(), text.len().trunc::<u32>()).cast_signed()
    }
    fn text_height(&self, text: &str) -> i32 {
        self.0.char_height(text.as_bytes(), text.len().trunc::<u32>())
    }
    /// The clip rectangle and position arguments are passed as null.
    fn draw_text(
        &self,
        buffer: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &str,
        color: u32,
        flags: u32,
        _a7: i32,
        _a8: i32,
    ) {
        self.0.draw_text_line(
            Some(graphic::font::FontSurface::Buffer(&**buffer)),
            x,
            y,
            text.as_bytes(),
            text.len().trunc::<u32>(),
            color,
            flags,
            None,
            None,
        );
    }
}

/// Uses the same font and buffer services as the call-number display: the font is held from `begin` to `end`.
/// The graphic system is the one the graphic service holds; buffers come from the env's `CreateBuffer`.
#[derive(Default)]
pub struct PylonCallNumberGraphicsImpl {
    font: RefCell<Option<Rc<dyn CallNumberFont>>>,
}

impl PylonCallNumberGraphicsImpl {
    fn font(&self) -> Rc<dyn CallNumberFont> {
        self.font.borrow().clone().expect("BuildCallNumberTexture: the font is taken in begin")
    }
}

impl ::av_lib::pylon_occupant::PylonCallNumberGraphics for PylonCallNumberGraphicsImpl {
    /// Fetches the system font 0x68963c4c and takes a reference to it. Reads the old setting, then
    /// sets the style to 3.
    fn begin(&self) -> i32 {
        let f = view_env().call_number_font();
        *self.font.borrow_mut() = Some(f.clone());
        let old = f.get_f78();
        f.set_f80(3);
        old
    }
    framework::delegate! { to self.font();
        /// Font text width (text, len).
        fn text_width(&self, text: &str) -> i32;
        /// Font text height (text, len).
        fn text_height(&self, text: &str) -> i32;
    }
    /// With the graphics service: `CreateBuffer`; Init(size, size, 9/32); Lock(0x8001) then Fill(0,
    /// 0) and Unlock; the font's `DrawText` (at 0, 0, colour 0xff000000, flags 0x8000000) and, with
    ///    the graphics driver service, setting up the texture from the buffer, driver, tex, true; the
    ///    buffer released. A failed Init draws nothing.
    fn render(&self, size: i32, text: &str, tex: &mut u32) {
        let Some(buf) = view_env().create_buffer() else { return };
        if buf.init(size.cast_unsigned(), size.cast_unsigned(), graphic::color_type::BufferColorType::new(9, 32)) {
            if buf.lock(0x8001) {
                buf.fill_all(0, None);
                buf.unlock(0x8001);
            }
            self.font().draw_text(&buf, 0, 0, text, 0xff00_0000, 0x0800_0000, 0, 0);
            if let Some(d) = ctx().try_g_driver() {
                ::av_lib::texture_util::setup_texture(&buf, &*d, tex, true, None, None, None);
            }
        }
        drop(buf);
    }
    /// Sets the font's style back to the old value, then releases the font.
    fn end(&self, old_style: i32) {
        let f = self.font.borrow_mut().take().expect("BuildCallNumberTexture: the font is taken in begin");
        f.set_f80(old_style);
    }
}

impl DispatchViewEnv for SlDispatchViewEnv {
    /// Asks the 3D view service for its current view level.
    fn view3d_current_view_level(&self) -> i32 {
        ctx().view3d().get_current_view_level()
    }
    /// Returns the 3D view service's window, if it provides one.
    fn view3d_win(&self) -> Option<Rc<dyn WinInterface>> {
        ctx().try_view3d_win()
    }
    /// Projects the point to 2D viewport coordinates.
    fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]) {
        with_sp_view_utilities(|vu| vu.project_point_to_viewport_coordinates_2d(p));
    }
    /// `**binding`: the first id of the TextureBindingRef.
    fn binding_texture_id(&self, binding: &Rc<TextureBindingRef>) -> i32 {
        binding.texture(0).cast_signed()
    }
    /// Returns the zoom and rotation values from the view utilities.
    fn get_zoom_and_rotation(&self) -> (i32, i32) {
        with_sp_view_utilities(|vu| (vu.zoom, vu.rotation))
    }
    /// Converts a length in viewport units to world units.
    fn viewport_units_to_world_units(&self, units: f32) -> f32 {
        with_sp_view_utilities(|vu| vu.viewport_units_to_world_units(units))
    }
    /// Reads `view_pitch` and `view_dir` (components 0 and 2) from the view utilities.
    fn view_utilities_f20_f5c_f64(&self) -> (f32, f32, f32) {
        with_sp_view_utilities(|vu| (vu.view_pitch, vu.view_dir[0], vu.view_dir[2]))
    }
    /// Creates an image factory through COM, loads the file at the path into a buffer with argument 8, then releases the factory.
    fn load_image_file(&self, path: &EngineString) -> Option<Rc<dyn BufferInterface>> {
        use av_iface::gz::GimexFactoryInterface;
        let gf = ctx().create_any::<dyn GimexFactoryInterface>(0xa2ff_b5d3, 0x02ff_bb60)?;
        let mut buf = None;
        gf.load_from_file_2(path, &mut buf, 8);
        buf
    }
    /// Calls the resource manager's `GetResource` with the key {0x856ddbac, 0x46a006b0, instance}
    /// as 0x6f1568e (colour type argument 0), then the resource's buffer.
    fn load_ui_image(&self, instance: u32) -> Option<Option<Rc<dyn BufferInterface>>> {
        let rm = ctx().rm_buffer();
        let key = PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x46a0_06b0, instance_id: instance };
        let mut res = None;
        if !rm.get_resource(&key, ::av_lib::sl_buffer::IID_BUFFER_RESOURCE, &mut res, 0) {
            return None;
        }
        Some(res.and_then(|r| r.get_buffer()))
    }
    /// Creates a buffer through the graphic system service.
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        let gs = ctx().try_gs()?;
        let gs = gs;
        gs.create_buffer()
    }
    /// The window manager's system font lookup (`GetSystemFont`) with 0x68963c4c.
    fn call_number_font(&self) -> Rc<dyn CallNumberFont> {
        let wcm = av_win::services::wcm().expect("RZ::WCM()");
        let f = wcm.system_font(0x6896_3c4c).expect("GetSystemFont(0x68963c4c) (the original does not test it)");
        // av_win's WCM() hands out the av_win face; the system fonts are `graphic_bind::GFont`
        // over the graphic Font this adapter calls.
        let f = f.graphic_font().unwrap_or_else(|| panic!("GetSystemFont(0x68963c4c) is a graphic_bind::GFont"));
        Rc::new(SystemCallNumberFont(f))
    }
    /// Looks up the animated model for the resource key through the resource manager.
    fn animated_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        ::av_render::model_maker::animated_model_from_resource_key(key)
    }
    /// Returns the lighting manager service, if any.
    fn lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
        ctx().try_lighting_manager()
    }
    /// Returns null when `f2dc` is 0 or there is no city service; otherwise reads the group through the city service.
    fn automata_group(&self, id: u32) -> Option<Rc<OccupantGroupTemplate>> {
        if id == 0 {
            return None;
        }
        ctx().try_city()?.get_automata_script_system()?.get_automata_group_by_id(id)
    }
}

/// A float of the player drive parameters that an occupant group template holds (the av_iface keeps
/// the 148 bytes little-endian in `fe8`).
fn player_drive_params_f32(bytes: &[u8], off: usize) -> f32 {
    let b: [u8; 4] = bytes[off..off + 4].try_into().expect("tAutomataPlayerDriveParams is 148 bytes");
    f32::from_le_bytes(b)
}

/// The u32 field of the automaton's current state (GetState): the damage of the player-drive
/// automata state, the state of the vehicle a type 6 indicator follows. The other state classes
/// have no such member in this port, so they count as undamaged.
fn automata_state_damage(state: &RefCell<tAutomataState>) -> u32 {
    let st = state.borrow();
    st.as_state::<::av_automata::automata::AutomataStatePlayerDrive>().map_or(0, |s| s.damage)
}

/// `minss a, b` (the second operand when unordered).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// `maxss a, b` (the second operand when unordered).
fn maxss(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si as cvtt;

/// Cosine matching the `x86_64` libm's `cosf` bit for bit.
fn cosf_x86(x: f32) -> f32 {
    framework::x86_libm::cosf(x)
}

/// Returns the sine and cosine of the argument, matching the `x86_64` libm's `sincosf` bit for bit on every host.
/// Rounding the host's double `sin`/`cos` to float is not the same: near zero the `x86_64` `cosf` gives 0x3f7fffff
/// where the correctly rounded result is 1.0.
fn sincosf_x86(a: f32) -> (f32, f32) {
    framework::x86_libm::sincosf(a)
}

/// Two-argument arctangent in float, matching the `x86_64` libm's bits on every host.
/// atan2f(0.94817775, 0.31774041) gives 0x3f9fac79 (one ulp above the rounded double result), and ±pi gives the
/// float value of pi, 0x40490fda. The 2D icon test relies on both.
fn atan2f_x86(y: f32, x: f32) -> f32 {
    framework::x86_libm::atan2f(y, x)
}

/// DispatchVehicleView.
pub struct DispatchVehicleView {
    /// Weak self-reference, so the view can hand out a handle to itself as the base unknown interface; set by `into_rc`.
    me: RefCell<std::rc::Weak<DispatchVehicleView>>,
    /// This as a message target (Init's `AddNotification` passes it); set by the owner.
    pub target: RefCell<Option<TargetRef>>,
    pub initialized: Cell<bool>,
    /// The packed render states Init fills when the renderer service exists.
    pub render_states: Cell<[PackedRenderState; 3]>,
    /// The seven texture bindings.
    pub textures: RefCell<[Option<Rc<TextureBindingRef>>; 7]>,
    pub track_infos: RefCell<BTreeMap<TrackKey, TrackInfo>>,
    pub hidden_types: RefCell<BTreeSet<i32>>,
    pub indicator_max: RefCell<[u32; 7]>,
    pub indicator_count: RefCell<[i32; 7]>,
    pub active_indicator: Cell<i32>,
    pub rects: RefCell<Vec<TRectInfo>>,
}

// Teardown is left to the struct's drop glue: fields drop in declaration order and only memory is freed.

impl Default for DispatchVehicleView {
    fn default() -> Self {
        Self::new()
    }
}

impl DispatchVehicleView {
    /// Creates the base unknown interface, with everything else zeroed or empty.
    /// The maximums are not written here: `init` fills them with 0xff.
    pub fn new() -> Self {
        DispatchVehicleView {
            me: RefCell::new(std::rc::Weak::new()),
            target: RefCell::new(None),
            initialized: Cell::new(false),
            render_states: Cell::new([PackedRenderState::default(); 3]),
            textures: RefCell::new(Default::default()),
            track_infos: RefCell::new(BTreeMap::new()),
            hidden_types: RefCell::new(BTreeSet::new()),
            indicator_max: RefCell::new([0; 7]),
            indicator_count: RefCell::new([0; 7]),
            active_indicator: Cell::new(0),
            rects: RefCell::new(Vec::new()),
        }
    }

    /// Places the view in an `Rc` and points `me` back at it, so the base unknown interface can be handed out.
    /// Build the view with this, not `Rc::new`.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        *rc.me.borrow_mut() = Rc::downgrade(&rc);
        rc
    }

    /// Returns true if already initialized. Otherwise sets up the view:
    /// Gets the renderer's draw context (result unused) and packs the three render states.
    /// Zeroes the seven texture bindings, then requests each from the texture binding factory by key, in order: 0x7ab50e44, 0x1abe787d, and `id`.
    /// Fills the maximums with 0xff, registers a notification for 0x8acaa95f, marks the view initialized, and returns true.
    /// The factory is taken from the texture binding factory service; if it is missing, this panics.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        if let Some(any) = ctx().try_renderer() {
            let r = &any;
            let _ = r.get_draw_context();
            let mut st = self.render_states.get();
            st[0].pack_render_state(true, true, true, true, true, 1, true, 3, 4, 5, 4, 0.0, 1, -1);
            st[1].pack_render_state(true, false, false, true, true, 1, true, 3, 4, 5, 4, 0.0, 1, -1);
            st[2].pack_render_state(true, false, false, false, false, 1, true, -1, -1, -1, -1, -1.0, 1, -1);
            self.render_states.set(st);
        }
        *self.textures.borrow_mut() = Default::default();
        let factory = ctx().texture_binding_factory();
        for (i, id) in INIT_TEXTURE_IDS.iter().enumerate() {
            let key = PersistResourceKey { type_id: 0x7ab5_0e44, group_id: 0x1abe_787d, instance_id: *id };
            let b = factory.get_binding_by_key(&key);
            self.textures.borrow_mut()[i] = b;
        }
        *self.indicator_max.borrow_mut() = [0xffff_ffff; 7];
        let ms2 = ms2().expect("SL::spMS2 null (the original crashes)");
        if let Some(t) = self.target.borrow().as_ref() {
            ms2.subscribe::<msg::FlushBufferCaches>(t);
        }
        self.initialized.set(true);
        drop(factory);
        true
    }

    /// The per-indicator releases Shutdown and `RemoveTrackInfo` share: the texture (released
    /// through the graphics driver), the animated model, and the model processor.
    fn release_track_resources(t: &mut TrackInfo, forget_texture: bool) {
        if t.texture != 0 {
            ::av_lib::texture_util::release_texture(ctx().try_g_driver().as_ref(), t.texture);
            if forget_texture {
                t.texture = 0;
            }
        }
        drop(t.animated_model.take());
        drop(t.model_processor.take());
    }

    /// Does nothing when not initialized. Otherwise removes the notification for 0x8acaa95f.
    /// For each indicator in key order, releases its texture, its extra state, the model processor and the occupant reference. Then empties the map, releases the seven texture bindings in order, and marks the view uninitialized.
    pub fn shutdown(&self) {
        if !self.initialized.get() {
            return;
        }
        let ms2 = ms2().expect("SL::spMS2 null (the original crashes)");
        if let Some(t) = self.target.borrow().as_ref() {
            ms2.unsubscribe::<msg::FlushBufferCaches>(t);
        }
        let mut map = std::mem::take(&mut *self.track_infos.borrow_mut());
        for t in map.values_mut() {
            Self::release_track_resources(t, true);
            drop(t.occupant.take());
        }
        drop(map);
        for slot in self.textures.borrow_mut().iter_mut() {
            drop(slot.take());
        }
        self.initialized.set(false);
    }

    /// A visible child window smaller than the parent in width or height is added to the rect list with tracker 0xff, unless its id is one of the three skipped or it has the param 0xe6e998fe.
    /// Always returns true.
    pub fn s_enum_child_windows(
        parent: &dyn WinInterface,
        id: u32,
        child: Option<&dyn WinInterface>,
        view: &DispatchVehicleView,
    ) -> bool {
        let Some(child) = child else { return true };
        if !child.is_visible() {
            return true;
        }
        let r = child.get_area_absolute();
        let p = parent.get_area_absolute();
        let narrower = r.right.wrapping_sub(r.left) < p.right.wrapping_sub(p.left);
        if !narrower && r.bottom.wrapping_sub(r.top) >= p.bottom.wrapping_sub(p.top) {
            return true;
        }
        if SKIPPED_WINDOW_IDS.contains(&id) {
            return true;
        }
        if child.get_param(K_WIN_PARAM_SKIP).is_some() {
            return true;
        }
        view.rects.borrow_mut().push(TRectInfo {
            rect: GridRect { x1: r.left, y1: r.top, x2: r.right, y2: r.bottom },
            tracker: 0xff,
            pad: [0; 3],
        });
        true
    }

    /// A rect not inside `bounds` yields `bounds` with tracker 0xff.
    /// Otherwise the first rect in the list with the same tracker (or 0xff) that touches it, inclusively, is returned. If none, returns `None`.
    pub fn test_overlap(a: &TRectInfo, list: &[TRectInfo], bounds: &GridRect<i32>) -> Option<TRectInfo> {
        if a.rect.x1 < bounds.x1 || a.rect.y1 < bounds.y1 || a.rect.x2 > bounds.x2 || a.rect.y2 > bounds.y2 {
            return Some(TRectInfo { tracker: 0xff, rect: *bounds, ..TRectInfo::default() });
        }
        for e in list {
            if (e.tracker == 0xff || e.tracker == a.tracker)
                && a.rect.x2 >= e.rect.x1
                && a.rect.x1 <= e.rect.x2
                && a.rect.y2 >= e.rect.y1
                && a.rect.y1 <= e.rect.y2
            {
                return Some(*e);
            }
        }
        None
    }

    /// Decrements the type's count when it is not 0, releases the texture, and clears flag 0x200000 on the occupant if it is an automaton.
    /// Removes the extra state and model processor, releases the occupant reference, and erases the entry.
    pub fn remove_track_info(&self, key: TrackKey) {
        let Some(mut t) = self.track_infos.borrow_mut().remove(&key) else { return };
        {
            let mut counts = self.indicator_count.borrow_mut();
            let c = &mut counts[t.tracker_type.wrap::<usize>()];
            if *c != 0 {
                *c -= 1;
            }
        }
        if t.texture != 0 {
            ::av_lib::texture_util::release_texture(ctx().try_g_driver().as_ref(), t.texture);
        }
        let automaton = t.occupant.as_ref().and_then(|o| o.as_automaton());
        if let Some(a) = &automaton {
            a.set_automata_flag(K_AUTOMATA_FLAG_TRACKED, false);
        }
        drop(t.animated_model.take());
        drop(t.model_processor.take());
        drop(t.occupant.take());
        drop(t);
        drop(automaton);
    }

    /// For one occupant, the highest tracker type among its indicators without flag 0x10 and not hidden gets flag 0x800; the others lose it.
    /// With no occupant, does this for every distinct tracked occupant, in address order.
    pub fn sort_indicator_priority(&self, occ: Option<&Rc<dyn OccupantInterface>>) {
        fn addr(o: &Rc<dyn OccupantInterface>) -> usize {
            Rc::as_ptr(o).cast::<()>() as usize
        }
        let Some(occ) = occ else {
            let mut set: BTreeMap<usize, Rc<dyn OccupantInterface>> = BTreeMap::new();
            for t in self.track_infos.borrow().values() {
                if let Some(o) = &t.occupant {
                    set.entry(addr(o)).or_insert_with(|| o.clone());
                }
            }
            for o in set.values() {
                self.sort_indicator_priority(Some(o));
            }
            return;
        };
        let me = addr(occ);
        let hidden = self.hidden_types.borrow();
        let mut map = self.track_infos.borrow_mut();
        let mut top = 0i32;
        for t in map.values() {
            if t.occupant.as_ref().map(addr) == Some(me)
                && (t.flags.trunc::<u8>()) & 0x10 == 0
                && !hidden.contains(&t.tracker_type)
                && t.tracker_type > top
            {
                top = t.tracker_type;
            }
        }
        for t in map.values_mut() {
            if t.occupant.as_ref().map(addr) == Some(me) {
                t.flags = if t.tracker_type == top {
                    t.flags | TRACK_FLAG_TOP_PRIORITY
                } else {
                    t.flags & !TRACK_FLAG_TOP_PRIORITY
                };
            }
        }
    }

    /// Selectable when `flags & 0x34 == 0x24`, the indicator's float field is at least 0.9, and its type is not hidden.
    pub fn is_selectable_indicator(&self, t: &TrackInfo) -> bool {
        (t.flags & 0x34) == 0x24 && t.alpha >= 0.9f32 && !self.hidden_types.borrow().contains(&t.tracker_type)
    }

    /// Returns the key of the first indicator, in key order, with the handle, or None if there is none.
    pub fn find_track_info_by_handle(&self, handle: u32) -> Option<TrackKey> {
        self.track_infos.borrow().iter().find(|(_, t)| t.handle == handle).map(|(k, _)| *k)
    }

    /// With the 3D view window present, clears the rect list and adds the view's area with tracker 0xff.
    /// Then enumerates the child windows of the view window with the child callback, passing the view window as parent.
    pub fn build_window_clip_list(&self) {
        let Some(win) = view3d_win() else { return };
        self.rects.borrow_mut().clear();
        let a = win.get_area_absolute();
        self.rects.borrow_mut().push(TRectInfo {
            rect: GridRect { x1: a.left, y1: a.top, x2: a.right, y2: a.bottom },
            tracker: 0xff,
            pad: [0; 3],
        });
        win.enum_children(K_ENUM_CHILD_WINDOWS_IID, &mut |child, id, _r| {
            Self::s_enum_child_windows(&*win, id, Some(child), self)
        });
    }

    /// In key order, returns the handle of the last selectable indicator whose screen rect contains the point (inclusive); 0 when none.
    pub fn find_indicator_handle(&self, x: i32, y: i32) -> u32 {
        let mut h = 0;
        for t in self.track_infos.borrow().values() {
            let r = &t.screen_rect;
            if self.is_selectable_indicator(t) && r.x1 <= x && r.y1 <= y && r.x2 >= x && r.y2 >= y {
                h = t.handle;
            }
        }
        h
    }

    /// Sets or clears flag 0x80 on the indicator with the handle.
    pub fn lock_indicator(&self, handle: u32, lock: bool) {
        let Some(k) = self.find_track_info_by_handle(handle) else { return };
        let mut m = self.track_infos.borrow_mut();
        let t = m.get_mut(&k).expect("FindTrackInfoByHandle key");
        t.flags = if lock { t.flags | 0x80 } else { t.flags & 0xffff_ff7f };
    }

    /// Turning off clears flag 0x100. Turning on sets it, stores the period, and lowers the timer to the period.
    pub fn flash_indicator(&self, handle: u32, flash: bool, period: f32) {
        let Some(k) = self.find_track_info_by_handle(handle) else { return };
        let mut m = self.track_infos.borrow_mut();
        let t = m.get_mut(&k).expect("FindTrackInfoByHandle key");
        if flash {
            t.flags |= 0x100;
            t.flash_period = period;
            if t.flash_timer > period {
                t.flash_timer = period;
            }
        } else {
            t.flags &= 0xffff_feff;
        }
    }

    /// Returns the occupant of the active indicator, without taking an extra reference.
    pub fn get_active_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        let k = self.find_track_info_by_handle(self.active_indicator.get().cast_unsigned())?;
        self.track_infos.borrow().get(&k).and_then(|t| t.occupant.clone())
    }

    /// Showing removes the type from the hidden set; hiding adds it.
    /// Then sorts indicator priority for all occupants, in every case.
    pub fn show_all_indicators(&self, tracker: i32, show: bool) {
        {
            let mut hidden = self.hidden_types.borrow_mut();
            if show {
                hidden.remove(&tracker);
            } else {
                hidden.insert(tracker);
            }
        }
        self.sort_indicator_priority(None);
    }

    /// Finds the first track entry whose key is at or after `key`, in the map ordered by (key, sequence).
    /// If that entry's key equals `key`, sets flag 0x400 on its track info.
    pub fn mark_first_track_of_key(&self, key: u8) {
        let mut m = self.track_infos.borrow_mut();
        if let Some(((k, _), t)) = m.range_mut((key, 0)..).next()
            && *k <= key
        {
            t.flags |= 0x400;
        }
    }

    /// Handle 0 or unknown returns false. If not forced and the indicator has flag 8, sets flag 0x10 (removed later) and returns true.
    /// Otherwise holds the occupant, removes the track info, sorts indicator priority for the occupant, releases it, and returns true.
    /// The return is a plain boolean; no other bits are meaningful.
    pub fn untrack_occupant(&self, handle: u32, force: bool) -> bool {
        if handle == 0 {
            return false;
        }
        let Some(k) = self.find_track_info_by_handle(handle) else { return false };
        let occ = {
            let mut m = self.track_infos.borrow_mut();
            let t = m.get_mut(&k).expect("FindTrackInfoByHandle key");
            if !force && (t.flags.trunc::<u8>()) & 8 != 0 {
                t.flags |= 0x10;
                return true;
            }
            t.occupant.clone()
        };
        self.remove_track_info(k);
        self.sort_indicator_priority(occ.as_ref());
        true
    }

    /// Returns the indicator's screen rect when it has nonzero width and height, else None.
    pub fn get_last_screen_icon_rect(&self, handle: u32) -> Option<GridRect<i32>> {
        let k = self.find_track_info_by_handle(handle)?;
        let m = self.track_infos.borrow();
        let r = m.get(&k)?.screen_rect;
        if r.x2 != r.x1 && r.y2 != r.y1 { Some(r) } else { None }
    }

    /// Stores the maximum indicator count allowed for the given tracker type.
    pub fn set_indicator_max(&self, tracker: u32, max: u32) {
        if let Some(slot) = self.indicator_max.borrow_mut().get_mut(tracker as usize) {
            *slot = max;
        }
    }
}

/// Per-call state for one update pass.
struct UpdatePass {
    /// -0x15c: the tick timer's elapsed milliseconds.
    elapsed: f32,
    /// -0x158: `elapsed * 0.001f` doubled, the fade step.
    fade_step: f32,
    /// -0x154 (low byte): `!IsEmergencyPaused()`, 1 without `SL::spSimulator`.
    not_paused: u8,
    /// -0x50: the indicators drawn per tracker type.
    counts: [u32; 7],
    /// -0x1d8: `map<unsigned int, unsigned char>`, the flag-1 indicators per occupant (the
    /// key is the occupant pointer's low 32 bits).
    per_occupant: BTreeMap<u32, u8>,
    /// -0x178: the window rects plus the 2D icons placed so far.
    rects: Vec<TRectInfo>,
}

/// `Transform` with the identity rotation and `t` (generation and flags = 1, scale 1).
fn identity_transform(t: [f32; 3]) -> Transform {
    let mut xf = Transform { generation: 1, flags: 1, ..Default::default() };
    xf.rot.rows[0].x = 1.0;
    xf.rot.rows[1].y = 1.0;
    xf.rot.rows[2].z = 1.0;
    xf.trans_scale = [t[0], t[1], t[2], 1.0];
    xf
}

/// Transforms a vertex by the identity rotation, then translates it by `t`, in that order.
fn transform_point(v: &[f32; 5], t: [f32; 3]) -> [f32; 3] {
    let (x, y, z) = (v[0], v[1], v[2]);
    let yz = y * 0.0;
    let a = x + yz;
    let xz = x * 0.0;
    let b = y + xz;
    let c = (xz + yz) + z;
    let zz = z * 0.0;
    [(a + zz) + t[0], (b + zz) + t[1], c + t[2]]
}

impl DispatchVehicleView {
    fn ti<R>(&self, key: TrackKey, f: impl FnOnce(&mut TrackInfo) -> R) -> R {
        f(self.track_infos.borrow_mut().get_mut(&key).expect("tracked indicator"))
    }

    fn next_key(&self, key: TrackKey) -> Option<TrackKey> {
        use std::ops::Bound::{Excluded, Unbounded};
        self.track_infos.borrow().range((Excluded(key), Unbounded)).next().map(|(k, _)| *k)
    }

    /// Rebuilds the call-number display for the map entry at `key`.
    pub fn build_call_number_display(&self, key: TrackKey) {
        let mut m = self.track_infos.borrow_mut();
        let t = m.get_mut(&key).expect("tracked indicator");
        Self::build_call_number_display_info(t);
    }

    /// Flag 0x40 does nothing. Any existing texture is released first.
    /// Types 3 and 4 load the icon image from the PNG data, or else from the file path; with neither, it returns. The image becomes the texture via the graphics driver and its size is recorded. Type 4 selects one frame of a 4-frame strip.
    /// Other types with flag 2 render the call number as text into a new square power-of-two buffer of at least 32 px. Without flag 2 the size is 1x1.
    /// The icon quad is 64 viewport units wide, raised by the call-number Y offset for the zoom level, and scaled by the cosine of the track's stored value. With flag 2 an overlay quad is also built, sized to the image or text, with its texture coordinates. Both quads are rotated by the yaw from atan2 of the negated view direction components.
    pub fn build_call_number_display_info(t: &mut TrackInfo) {
        if t.flags & 0x40 != 0 {
            return;
        }
        let env = view_env();
        if t.texture != 0 {
            ::av_lib::texture_util::release_texture(ctx().try_g_driver().as_ref(), t.texture);
            t.texture = 0;
        }
        let mut width: i32;
        let height: i32;
        let offset_x: i32;
        let f4c: i32;
        let f34: f32;
        let f44: f32;
        if (t.tracker_type.wrapping_sub(3).cast_unsigned()) <= 1 {
            let buf = if t.image_instance == 0 {
                match env.load_image_file(&t.image_path) {
                    Some(b) => b,
                    None => return,
                }
            } else {
                match env.load_ui_image(t.image_instance) {
                    Some(Some(b)) => b,
                    Some(None) | None => return,
                }
            };
            if let Some(d) = ctx().try_g_driver() {
                ::av_lib::texture_util::setup_texture(&buf, &*d, &mut t.texture, true, None, None, None);
            }
            width = buf.width().cast_signed();
            height = buf.height().cast_signed();
            drop(buf);
            if t.tracker_type == 4 {
                t.overlay_size = [35.0, 35.0];
                f4c = ::av_lib::texture_util::get_nearest_power_of_two(width);
                let quarter_w = cvtt(width.to_f32_lossy() * 0.25f32).to_f32_lossy();
                let scaled = t.button_state.to_f32_lossy() * quarter_w;
                offset_x = cvtt(scaled + 0.0f32);
                width = cvtt(scaled + quarter_w);
                f34 = 0.3;
                f44 = 0.0;
            } else {
                t.overlay_size = [32.0, 32.0];
                f4c = 64;
                f34 = 0.0;
                offset_x = 0;
                f44 = 0.3;
            }
        } else if t.flags & 2 == 0 {
            t.overlay_size = [0.0, 0.0];
            f4c = 32;
            f44 = 0.0;
            f34 = 0.0;
            height = 1;
            width = 1;
            offset_x = 0;
        } else {
            let font = env.call_number_font();
            let saved = font.get_f78();
            font.set_f80(3);
            let text = format!("{}", t.call_number.cast_signed());
            let w = font.text_width(&text);
            height = font.text_height(&text);
            let mut side = 32;
            if w > 32 || height >= 33 {
                side = ::av_lib::texture_util::get_nearest_power_of_two(if w > height { w } else { height });
            }
            f4c = side;
            if let Some(buf) = env.create_buffer()
                && buf.init(
                    side.cast_unsigned(),
                    side.cast_unsigned(),
                    graphic::color_type::BufferColorType::new(9, 32),
                )
            {
                if buf.lock(0x8001) {
                    buf.fill_all(0, None);
                    buf.unlock(0x8001);
                }
                font.draw_text(&buf, 0, 0, &text, 0xff00_0000, 0x0800_0000, 0, 0);
                if let Some(d) = ctx().try_g_driver() {
                    ::av_lib::texture_util::setup_texture(&buf, &*d, &mut t.texture, true, None, None, None);
                }
            }
            font.set_f80(saved);
            drop(font);
            width = w;
            t.overlay_size = [w.to_f32_lossy(), 14.0];
            f34 = 0.3;
            f44 = 0.0;
            offset_x = 0;
        }
        let (zoom, _rot) = env.get_zoom_and_rotation();
        let (f20, f5c, f64_) = env.view_utilities_f20_f5c_f64();
        let cos_scale = env.viewport_units_to_world_units(K_CALL_NUMBER_Y_OFFSET[zoom.wrap::<usize>()]) / cosf_x86(f20);
        let tex_w = env.viewport_units_to_world_units(64.0);
        let yaw = tex_w / cosf_x86(f20);
        let tex_h = tex_w * 0.5f32;
        let quad_x = height.to_f32_lossy();
        let quad_y = env.viewport_units_to_world_units(quad_x);
        let quad_w = env.viewport_units_to_world_units(width.wrapping_sub(offset_x).to_f32_lossy());
        let quad_h = cosf_x86(f20);
        if t.flags & 2 != 0 {
            let view_x = quad_y / quad_h;
            let view_y = quad_w * 0.5f32;
            let dir_x = view_x * 0.5f32;
            let dir_y = 1.0f32 / f4c.to_f32_lossy();
            let pad = 0.5f32 * yaw;
            let cell_w = -view_y;
            let cell_h = pad + cos_scale;
            let rows = cell_h + dir_x;
            let u_min = offset_x.to_f32_lossy() * dir_y;
            let v_min = 0.0f32 * dir_y;
            let u_max = cell_h - dir_x;
            let v_max = quad_x * dir_y;
            let frame = width.to_f32_lossy() * dir_y;
            t.overlay_verts = [
                [cell_w, rows, f34, u_min, v_min],
                [cell_w, u_max, f34, u_min, v_max],
                [view_y, u_max, f34, frame, v_max],
                [view_y, rows, f34, frame, v_min],
            ];
        }
        let frame_w = -tex_h;
        let frame_h = yaw + cos_scale;
        t.icon_verts = [
            [frame_w, frame_h, f44, 0.0, 0.0],
            [frame_w, cos_scale, f44, 0.0, 1.0],
            [tex_h, cos_scale, f44, 1.0, 1.0],
            [tex_h, frame_h, f44, 1.0, 0.0],
        ];
        let (s, c) = sincosf_x86(atan2f_x86(-f5c, -f64_));
        let overlay_x = c * 0.0f32;
        let overlay_y = s * 0.0f32;
        let overlay_w = c - overlay_y;
        let overlay_h = overlay_x - overlay_y;
        let cos_v = overlay_x - s;
        let sin_v = s + overlay_x;
        let rot_x = overlay_x + overlay_y;
        let rot_y = overlay_y + c;
        let flag2 = t.flags & 2 != 0;
        for i in 0..4 {
            let [x, y, z, _, _] = t.icon_verts[i];
            let y0 = y * 0.0f32;
            t.icon_verts[i][0] = (overlay_w * x + y0) + sin_v * z;
            t.icon_verts[i][1] = (overlay_h * x + y) + rot_x * z;
            t.icon_verts[i][2] = (x * cos_v + y0) + z * rot_y;
            if flag2 {
                let [x, y, z, _, _] = t.overlay_verts[i];
                let y0 = y * 0.0f32;
                t.overlay_verts[i][0] = (overlay_w * x + y0) + sin_v * z;
                t.overlay_verts[i][1] = rot_x * z + (overlay_h * x + y);
                t.overlay_verts[i][2] = (x * cos_v + y0) + z * rot_y;
            }
        }
    }

    /// Does nothing without an occupant or a model.
    /// The damage ratio: if the occupant is an automaton with a state and an automata group, the ratio is 1.0 when the automata flag 0x8000000 is set. Otherwise it is the state's damage over the hit points of the first drive-params record found up the group chain, or 0 if there is none or its hit points are 0.
    /// With flag 0x200, the draw colour blends from green to red by that ratio, with alpha 1.
    /// With a model processor, the model is lit through the lighting manager. The model takes the view's zoom and rotation, and a transform turned 7 degrees about y and placed 10 plus half its height above the occupant. Its opacity comes from the track (translucent below 1). Its frame is advanced by `elapsed`, it gets self-illumination, and it is drawn (not forced).
    pub fn update_3d_model_indicator(&self, dc: &dyn DispatchDrawContext, key: TrackKey, elapsed: f32) {
        let (occ, anim, flags, height, alpha) =
            self.ti(key, |t| (t.occupant.clone(), t.animated_model.clone(), t.flags, t.overlay_size[1], t.alpha));
        let (Some(occ), Some(anim)) = (occ, anim) else { return };
        let env = view_env();
        // Converts the animated model to its model instance (as_model_instance).
        let Some(model) = ModelInstanceAnimatedInterface::as_model_instance(&*anim) else { return };
        let automaton = occ.as_automaton();
        let mut damage = 0.0f32;
        if let Some(a) = &automaton {
            let state = a.get_state();
            let group = env.automata_group(a.get_automata_group());
            if let (Some(state), Some(group)) = (state, group) {
                let mut g = Some(group);
                let mut params = None;
                while let Some(gr) = g {
                    if !gr.buffer_e8.borrow().is_empty() {
                        params = Some(gr);
                        break;
                    }
                    g = gr.parent.borrow().clone();
                }
                if a.check_automata_flag(0x0800_0000) {
                    damage = 1.0;
                } else if let Some(p) = params {
                    let hit_points = player_drive_params_f32(&p.buffer_e8.borrow(), 0x5c);
                    damage = 0.0;
                    if hit_points != 0.0 {
                        damage = automata_state_damage(&state).to_f32_lossy() / hit_points;
                    }
                }
            }
        }
        if flags & 0x200 != 0 {
            let mut attrs = model.get_draw_attributes();
            let rest = 1.0f32 - damage;
            let b = 0.09765625f32 * rest + 0.05859375f32 * damage;
            let g = 0.89453125f32 * rest + 0.0546875f32 * damage;
            let r = 0.12890625f32 * rest + 0.921875f32 * damage;
            attrs[1] = r.to_bits();
            attrs[2] = g.to_bits();
            attrs[3] = b.to_bits();
            attrs[4] = 1.0f32.to_bits();
            model.set_draw_attributes(&mut attrs);
        }
        // The processor leaves the entry while it lights the model (no borrow of the map is
        // held across the lighting manager's calls).
        if let Some(mut mp) = self.ti(key, |t| t.model_processor.take()) {
            let lm = env.lighting_manager().expect("SL::spLightingManager null (LightModel calls through it)");
            mp.light_model(&*lm, false);
            self.ti(key, |t| t.model_processor = Some(mp));
        }
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (zoom, rotation) = env.get_zoom_and_rotation();
        anim.set_zoom_and_rotation(zoom, rotation);
        pos[1] = height * 0.5f32 + (pos[1] + 10.0f32);
        let mut t = Transform { generation: 0, flags: 0, ..Default::default() };
        t.rot.rows = [
            Vector3 { x: 1.0, y: 0.0, z: 0.0 },
            Vector3 { x: 0.0, y: 1.0, z: 0.0 },
            Vector3 { x: 0.0, y: 0.0, z: 1.0 },
        ];
        t.trans_scale = [0.0, 0.0, 0.0, 1.0];
        anim.get_transform(&mut t);
        // Cosine of 7 degrees, stored as raw bits.
        let c = f32::from_bits(0x3f7e_1781);
        let sn = f32::from_bits(0x3df9_96a3);
        let [r0, r1, r2] = t.rot.rows;
        t.rot.rows[0].x = r0.x * c - r0.z * sn;
        t.rot.rows[1].x = r1.x * c - r1.z * sn;
        t.rot.rows[2].x = r2.x * c - r2.z * sn;
        t.rot.rows[0].z = r0.z * c + r0.x * sn;
        t.rot.rows[1].z = r1.z * c + r1.x * sn;
        t.rot.rows[2].z = r2.z * c + r2.x * sn;
        // `addps` of the position with zeros (a -0.0 coordinate becomes +0.0).
        t.trans_scale[0] = 0.0f32 + pos[0];
        t.trans_scale[1] = 0.0f32 + pos[1];
        t.trans_scale[2] = 0.0f32 + pos[2];
        t.flags |= 5;
        t.generation = t.generation.wrapping_add(3);
        anim.set_transform(&t);
        anim.set_opacity(1.0f32 > alpha, alpha);
        anim.do_auto_frame_update(elapsed);
        anim.set_self_illuminated(true);
        dc.draw_model(&model, false);
        drop(automaton);
    }

    /// Returns 0 for a null occupant or when the type is already at its maximum count (a maximum of 0 means none allowed).
    /// Otherwise creates a new track with flags 0x28 and a flash period of 1.0. Per type it takes the call number or the image (for types 3 and 4 the path wins over a PNG instance), then sets the texture binding and its flags. Type 6 builds an animated model.
    /// A park occupant gets flag 1. Otherwise flag 1 is cleared and a vehicle automaton, identified by two class IDs, is flagged 0x200000.
    /// The occupant is held, the call-number display is built, and the type's count goes up. The handle is the next counter value. The entry is inserted under the type, indicator priorities are re-sorted for the occupant, and the handle is returned.
    pub fn track_occupant(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        tracker: u32,
        number: u32,
        path: Option<&EngineString>,
    ) -> u32 {
        let Some(occ) = occ else { return 0 };
        let ty = tracker as usize;
        if ty >= 7 {
            return 0;
        }
        let max = self.indicator_max.borrow()[ty];
        if max != 0 && self.indicator_count.borrow()[ty].cast_unsigned() >= max {
            return 0;
        }
        let mut t =
            TrackInfo { tracker_type: tracker.cast_signed(), flags: 0x28, flash_period: 1.0, ..Default::default() };
        {
            let tex = self.textures.borrow();
            match tracker {
                0 => {
                    t.call_number = number;
                    t.binding = tex[0].clone();
                    t.flags = 0x2a;
                }
                4 => {
                    let mut a4 = number;
                    if let Some(p) = path {
                        t.image_path.copy_from(p);
                        a4 = 0;
                    }
                    t.image_instance = a4;
                    t.binding = tex[4].clone();
                    t.flags = 0x28 | 6;
                    t.button_state = 1;
                }
                2 => {
                    t.call_number = number;
                    t.binding = tex[6].clone();
                    t.flags = 0x2a;
                }
                3 => {
                    let mut a4 = number;
                    if let Some(p) = path {
                        t.image_path.copy_from(p);
                        a4 = 0;
                    }
                    t.image_instance = a4;
                    t.binding = tex[2].clone();
                    t.alpha = 1.0;
                    t.flags = (0x28 & 0xffff_fff5) | 2;
                }
                1 => {
                    t.call_number = number;
                    t.binding = tex[1].clone();
                    t.flags = 0x2a;
                }
                5 => {
                    t.binding = tex[5].clone();
                    t.flags = 0x28;
                }
                6 => t.flags = 0x68,
                _ => {}
            }
        }
        if tracker == 6 {
            // The rest of case 6, after the texture table's borrow (nothing else runs between).
            Self::track_animated_model(&mut t, occ);
        }
        if occ.get_type() == K_OCCUPANT_TYPE_PARK_ICON {
            t.flags |= 1;
        } else {
            t.flags &= 0xffff_fffe;
            if (occ.get_type() == K_OCCUPANT_TYPE_VEHICLE_A || occ.get_type() == K_OCCUPANT_TYPE_VEHICLE_B)
                && let Some(a) = occ.as_automaton()
            {
                a.set_automata_flag(K_AUTOMATA_FLAG_TRACKED, true);
            }
        }
        // The reference the entry holds to the occupant.
        t.occupant = Some(occ.clone());
        Self::build_call_number_display_info(&mut t);
        {
            let mut c = self.indicator_count.borrow_mut();
            c[ty] = c[ty].wrapping_add(1);
        }
        let handle = THREAD_STATE.with(|tls| {
            let h = &tls.n_current_handle;
            h.set(h.get().wrapping_add(1));
            h.get()
        });
        t.handle = handle;
        {
            let mut m = self.track_infos.borrow_mut();
            let k = tracker.trunc::<u8>();
            let seq = m.range((k, 0)..=(k, u32::MAX)).next_back().map_or(0, |(key, _)| key.1 + 1);
            m.insert((k, seq), t);
        }
        self.sort_indicator_priority(Some(occ));
        handle
    }

    /// For type 6, loads an animated model from a fixed resource key. On success the model gets the occupant as owner and property 1, plus the view's zoom and rotation. It is stored with a reference added, along with a new model processor. The track gets flag 0x200 and draw attribute bit 0x10.
    /// The track height is the absolute height of the model's world bounds, computed from min (1,1,1) and max 0. The auto frame rate is 0.012, and the loader's reference is released.
    fn track_animated_model(t: &mut TrackInfo, occ: &Rc<dyn OccupantInterface>) {
        let key = PersistResourceKey { type_id: 0x5ad0_e817, group_id: 0xbadb_57f1, instance_id: 0x8bb9_0000 };
        let env = view_env();
        let Some(anim) = env.animated_model(&key) else { return };
        let model = ModelInstanceAnimatedInterface::as_model_instance(&*anim)
            .expect("cIS3DModelInstanceAnimated::AsModelInstance null (the original does not test it)");
        model.set_owner(Some(&av_iface::occupant_handle(occ.clone())));
        model.set_properties(1);
        let (zoom, rotation) = env.get_zoom_and_rotation();
        anim.set_zoom_and_rotation(zoom, rotation);
        t.animated_model = Some(anim.clone());
        let mut mp = Box::new(::av_scene3d::model_processor::ModelProcessor::new());
        // Sets the model using the animated model through its base model instance interface.
        let base = t.animated_model.clone().map(|a| a as Rc<dyn ModelInstanceInterface>);
        mp.set_model(base.as_ref());
        t.model_processor = Some(mp);
        t.flags |= 0x200;
        let mut attrs = model.get_draw_attributes();
        attrs[0] |= 0x10;
        model.set_draw_attributes(&mut attrs);
        let mut b = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        model.get_world_bounds(&mut b);
        let h = b.max.y - b.min.y;
        t.overlay_size[1] = if h < 0.0 { -h } else { h };
        // Auto frame rate of 0.012, stored as raw bits.
        anim.set_auto_frame_rate(f32::from_bits(0x3c44_9ba6));
        drop(anim);
    }

    /// Stops and reads the static tick timer in milliseconds. If the draw context has no required sub-object, returns true at once.
    /// Only at view level 1, it builds and copies the window clip list, then processes each indicator in key order, advancing to the successor before handling the current one.
    /// Each indicator fades (flag 8). Flag 0x10 fades it out and removes it below 0.01. Flag 0x100 flashes it using the cosine of the timer over its period.
    /// A top-priority, visible (0x820) indicator that is not hidden, not type 4 while emergency paused, and under its type's maximum is drawn. In 3D, it is drawn at the occupant above the terrain when its projected quad fits inside the view inset by 32. Otherwise it is drawn as a 2D icon clamped to the border. It moves toward the view centre in 2 px steps, away from window rects and earlier icons, and is turned toward the occupant.
    /// The timer restarts after the loop. Always returns true.
    pub fn update(&self, dc: &dyn DispatchDrawContext) -> bool {
        let elapsed = TICK_TIMER.with(|t| {
            let mut t = t.borrow_mut();
            t.stop();
            // Converts the stopped timer's 64-bit elapsed count to f32 via f64.
            t.elapsed.to_f64_lossy().to_f32_lossy()
        });
        if dc.overlay_suppressed() {
            return true;
        }
        let env = view_env();
        if env.view3d_current_view_level() != 1 {
            return true;
        }
        let paused = match ctx().try_simulator() {
            Some(s) => u8::from(s.is_emergency_paused()),
            None => 0,
        };
        self.build_window_clip_list();
        let mut pass = UpdatePass {
            elapsed,
            fade_step: 0.0,
            not_paused: paused ^ 1,
            counts: [0; 7],
            per_occupant: BTreeMap::new(),
            rects: self.rects.borrow().clone(),
        };
        let first = self.track_infos.borrow().keys().next().copied();
        if let Some(mut key) = first {
            let f = elapsed * 0.001f32;
            pass.fade_step = f + f;
            loop {
                let next = self.next_key(key);
                self.update_indicator(dc, &*env, key, &mut pass);
                match next {
                    Some(k) => key = k,
                    None => break,
                }
            }
        }
        TICK_TIMER.with(|t| t.borrow_mut().restart());
        true
    }

    /// Processes one indicator within the update loop.
    fn update_indicator(
        &self,
        dc: &dyn DispatchDrawContext,
        env: &dyn DispatchViewEnv,
        key: TrackKey,
        pass: &mut UpdatePass,
    ) {
        let flags0 = self.ti(key, |t| t.flags);
        if flags0 & 8 != 0 {
            if flags0 & 0x10 == 0 {
                self.ti(key, |t| t.alpha = minss(t.alpha + pass.fade_step, 1.0));
            } else {
                let a = self.ti(key, |t| {
                    t.alpha = maxss(t.alpha - pass.fade_step, 0.0);
                    t.alpha
                });
                if 0.01f32 > a {
                    let occ = self.ti(key, |t| t.occupant.clone());
                    self.remove_track_info(key);
                    self.sort_indicator_priority(occ.as_ref());
                    return;
                }
            }
        }
        if flags0 & 0x100 != 0 {
            self.ti(key, |t| {
                let mut v = pass.elapsed * 0.001f32 + t.flash_timer;
                t.flash_timer = v;
                let period = t.flash_period;
                if v > period {
                    t.flash_timer = 0.0;
                    v = 0.0;
                }
                t.alpha = cosf_x86(v / period * 1.570_796_4f32);
            });
        }
        if flags0 & 0x820 != 0x820 {
            return;
        }
        let ty = self.ti(key, |t| t.tracker_type);
        if self.hidden_types.borrow().contains(&ty) {
            return;
        }
        if (u8::from(ty != 4) | pass.not_paused) != 1 {
            return;
        }
        let c = pass.counts[ty.wrap::<usize>()];
        if c >= self.indicator_max.borrow()[ty.wrap::<usize>()] {
            return;
        }
        pass.counts[ty.wrap::<usize>()] = c + 1;
        let occ = self.ti(key, |t| t.occupant.clone()).expect("TrackInfo occupant (the original dereferences it)");
        let mut flags = self.ti(key, |t| t.flags);
        if flags & 0x10 == 0 {
            if let Some(a) = occ.as_automaton()
                && a.check_automata_flag(1)
            {
                self.ti(key, |t| t.flags |= 0x10);
            }
            flags = self.ti(key, |t| t.flags);
        }
        if flags & 0x40 != 0 {
            self.update_3d_model_indicator(dc, key, pass.elapsed);
            return;
        }
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let terrain = ctx().terrain();
        let alt = if terrain.location_is_in_bounds(pos[0], pos[2]) {
            terrain.get_altitude(pos[0], pos[2])
        } else {
            terrain.get_sea_level()
        };
        pos[1] = maxss(pos[1], alt);
        let t = [pos[0] + 0.0, pos[1] + 0.0, pos[2] + 0.0];
        let xf = identity_transform(t);
        // -0x138 (f98..fa0) and -0x128 (fa8..fb0): the icon's corners.
        let mut p1 = [0f32; 3];
        let mut p2 = [0f32; 3];
        let flags = self.ti(key, |t| t.flags);
        if (flags.trunc::<u8>().cast_signed()) < 0 {
            let r = self.ti(key, |t| t.screen_rect);
            p1[0] = r.x1.to_f32_lossy();
            p1[1] = r.y1.to_f32_lossy();
            p2[0] = r.x2.to_f32_lossy();
            p2[1] = r.y2.to_f32_lossy();
        } else if flags & 1 == 0 {
            let v = self.ti(key, |t| t.icon_verts);
            p1 = transform_point(&v[0], t);
            p2 = transform_point(&v[2], t);
            env.project_point_to_viewport_coordinates_2d(&mut p1);
            env.project_point_to_viewport_coordinates_2d(&mut p2);
        } else {
            let k = (Rc::as_ptr(&occ).cast::<()>() as usize).trunc::<u32>();
            let n = *pass.per_occupant.entry(k).and_modify(|c| *c = c.wrapping_add(1)).or_insert(1);
            env.project_point_to_viewport_coordinates_2d(&mut pos);
            let (s, c) = sincosf_x86((i32::from(n) * 72 - 90).to_f32_lossy() * 0.017_453_292f32);
            p1[0] = c * 50.0 + pos[0] + -21.0;
            p1[1] = s * 50.0 + pos[1] + -21.0;
            p2[0] = p1[0] + 42.0;
            p2[1] = p1[1] + 42.0;
        }
        // The view rect (the member list's first rect) inset by 32 (paddd). Unlike the original
        // game, when the list is empty the original reads the fields after this one and past them;
        // the port uses zeros.
        let first = self.rects.borrow().first().map(|r| r.rect).unwrap_or_default();
        let bounds = GridRect {
            x1: first.x1.wrapping_add(32),
            y1: first.y1.wrapping_add(32),
            x2: first.x2.wrapping_sub(32),
            y2: first.y2.wrapping_sub(32),
        };
        let bx1 = bounds.x1.to_f32_lossy();
        let by1 = bounds.y1.to_f32_lossy();
        let flags = self.ti(key, |t| t.flags);
        let three_d_check = if (flags.trunc::<u8>().cast_signed()) < 0 {
            true
        } else {
            let (x1, y1, x2, y2) = (p1[0], p1[1], p2[0], p2[1]);
            let w = x2 - x1;
            let mut inside = false;
            if bx1 > x1 {
                p1[0] = bx1;
                p2[0] = w + bx1;
            } else {
                let bx2 = bounds.x2.to_f32_lossy();
                if x2 > bx2 {
                    p2[0] = bx2;
                    p1[0] = bx2 - w;
                } else {
                    inside = true;
                }
            }
            let h = y2 - y1;
            if by1 > y1 {
                p1[1] = by1;
                p2[1] = h + by1;
                false
            } else {
                let by2 = bounds.y2.to_f32_lossy();
                if y2 > by2 {
                    p2[1] = by2;
                    p1[1] = by2 - h;
                    false
                } else {
                    inside
                }
            }
        };
        if three_d_check && flags.trailing_zeros() >= 2 && ty != 4 {
            self.draw_3d_indicator(dc, env, key, &xf, p1, p2);
            return;
        }
        self.draw_2d_indicator(dc, env, key, pass, &bounds, p1, pos);
    }

    /// Draws the icon quad at the occupant, plus the overlay when flag 2 is set. It is drawn twice: once at half alpha and once with the other alpha value.
    /// The projected corners become the screen rectangle, and the translation is the last centre.
    fn draw_3d_indicator(
        &self,
        dc: &dyn DispatchDrawContext,
        env: &dyn DispatchViewEnv,
        key: TrackKey,
        xf: &Transform,
        p1: [f32; 3],
        p2: [f32; 3],
    ) {
        let states = self.render_states.get();
        let (alpha, icon, overlay, texture, binding) =
            self.ti(key, |t| (t.alpha, t.icon_verts, t.overlay_verts, t.texture, t.binding.clone()));
        let binding = binding.expect("TrackInfo binding (the original dereferences it)");
        dc.clear_tex_transform(0);
        dc.set_model_transform(xf);
        dc.set_transparency(alpha * 0.5);
        for (n, state) in [states[1], states[0]].iter().enumerate() {
            if n == 1 {
                dc.set_transparency(alpha);
            }
            dc.set_render_state(state);
            dc.set_texture(env.binding_texture_id(&binding), 0);
            dc.draw_prims(6, 2, 4, &icon);
            if self.ti(key, |t| t.flags) & 2 != 0 {
                dc.set_texture(texture.cast_signed(), 0);
                dc.draw_prims(6, 2, 4, &overlay);
            }
        }
        dc.reset_transparency();
        dc.reset_model_view_transform();
        self.ti(key, |t| {
            t.screen_rect = GridRect { x1: cvtt(p1[0]), y1: cvtt(p1[1]), x2: cvtt(p2[0]), y2: cvtt(p2[1]) };
            t.last_center = [xf.trans_scale[0], xf.trans_scale[1], xf.trans_scale[2]];
        });
    }

    /// Draws a 2D indicator as a 42 px rectangle at the corner. It walks toward the view centre while it overlaps another rectangle, nudged by ±43 around the rectangle it hits. If it still overlaps at the end, it returns to its start.
    /// The icon quad is then turned toward the projected occupant, and the overlay is drawn around the rectangle centre.
    #[allow(clippy::too_many_arguments)]
    fn draw_2d_indicator(
        &self,
        dc: &dyn DispatchDrawContext,
        env: &dyn DispatchViewEnv,
        key: TrackKey,
        pass: &mut UpdatePass,
        bounds: &GridRect<i32>,
        p1: [f32; 3],
        mut pos: [f32; 3],
    ) {
        let ty = self.ti(key, |t| t.tracker_type);
        let cx = (bounds.x2.wrapping_sub(bounds.x1)).to_f32_lossy() * 0.5 + bounds.x1.to_f32_lossy();
        let cy = (bounds.y2.wrapping_sub(bounds.y1)).to_f32_lossy() * 0.5 + bounds.y1.to_f32_lossy();
        let x1i = cvtt(p1[0]);
        let y1i = cvtt(p1[1]);
        let x2i = cvtt(p1[0] + 42.0);
        let y2i = cvtt(p1[1] + 42.0);
        let start = GridRect { x1: x1i, y1: y1i, x2: x2i, y2: y2i };
        let mut a = TRectInfo { rect: start, tracker: K_TRACKER_CLIP_PRIORITY[ty.wrap::<usize>()], pad: [0; 3] };
        let mut px = x1i.to_f32_lossy() + 21.0;
        let mut py = y1i.to_f32_lossy() + 21.0;
        let dx = cx - px;
        let dy = cy - py;
        let len = (dy * dy + dx * dx).sqrt();
        let dist = len * 1.75;
        if dist > 0.0 {
            let inv = 1.0f32 / len;
            let sy = dy * inv;
            let sx = dx * inv;
            let (stepx, stepy) = (sx + sx, sy + sy);
            let mut t = 0.0f32;
            'walk: loop {
                a.rect =
                    GridRect { x1: cvtt(px + -21.0), y1: cvtt(py + -21.0), x2: cvtt(px + 21.0), y2: cvtt(py + 21.0) };
                let Some(out) = Self::test_overlap(&a, &pass.rects, bounds) else {
                    break;
                };
                if out.tracker != 0xff {
                    for (dy43, dx43) in [(43.0f32, 0.0f32), (-43.0, 0.0), (0.0, 43.0), (0.0, -43.0)] {
                        a.rect = out.rect;
                        if dy43 == 0.0 {
                            a.rect.x1 = cvtt(a.rect.x1.to_f32_lossy() + dx43);
                            a.rect.x2 = cvtt(a.rect.x2.to_f32_lossy() + dx43);
                        } else {
                            a.rect.y1 = cvtt(a.rect.y1.to_f32_lossy() + dy43);
                            a.rect.y2 = cvtt(a.rect.y2.to_f32_lossy() + dy43);
                        }
                        if Self::test_overlap(&a, &pass.rects, bounds).is_none() {
                            break 'walk;
                        }
                    }
                }
                px += stepx;
                py += stepy;
                t += 2.0;
                if !(dist > t) {
                    break;
                }
            }
        }
        if Self::test_overlap(&a, &pass.rects, bounds).is_some() {
            a.rect = start;
        }
        pass.rects.push(a);
        if self.ti(key, |t| t.flags) & 1 == 0 {
            env.project_point_to_viewport_coordinates_2d(&mut pos);
        }
        let flags = self.ti(key, |t| t.flags);
        let r = a.rect;
        let center = if (flags.trunc::<u8>().cast_signed()) >= 0 {
            [
                (r.x2.wrapping_sub(r.x1)).to_f32_lossy() * 0.5 + r.x1.to_f32_lossy(),
                (r.y2.wrapping_sub(r.y1)).to_f32_lossy() * 0.5 + r.y1.to_f32_lossy(),
                0.0,
            ]
        } else {
            self.ti(key, |t| t.last_center)
        };
        let (alpha, overlay, size, texture, binding) = self.ti(key, |t| {
            t.screen_rect = r;
            t.last_center = center;
            (t.alpha, t.overlay_verts, t.overlay_size, t.texture, t.binding.clone())
        });
        let (ccx, ccy) = (center[0], center[1]);
        let ddx = pos[0] - ccx;
        let ddy = pos[1] - ccy;
        let l = (ddy * ddy + ddx * ddx + 0.0).sqrt();
        let inv = 1.0f32 / l;
        let nx = ddx * inv;
        let ny = inv * ddy;
        let (s, c) = sincosf_x86(atan2f_x86(-nx, ny));
        #[cfg(test)]
        if std::env::var("DBG_R9").is_ok() {
            eprintln!(
                "DBG {:08x} {:08x} {:08x} {:08x} {:08x}",
                (-nx).to_bits(),
                ny.to_bits(),
                atan2f_x86(-nx, ny).to_bits(),
                s.to_bits(),
                c.to_bits()
            );
        }
        let c10 = c * 0.0 + s;
        let c9 = c - s * 0.0;
        let ox = ccx + 0.0;
        let oy = ccy + 0.0;
        let mut icon = ICON_QUAD_2D;
        let (hw, hh) = (size[0] * 0.5, size[1] * 0.5);
        let corners = [(-hw, -hh), (-hw, hh), (hw, hh), (hw, -hh)];
        let mut quad = [[0f32; 5]; 4];
        for i in 0..4 {
            let (x, y, z) = (ICON_QUAD_2D[i][0], ICON_QUAD_2D[i][1], ICON_QUAD_2D[i][2]);
            let zz = z * 0.0;
            icon[i][0] = ((c * x - s * y) + zz) + ox;
            icon[i][1] = ((y * c9 + x * c10) - zz) + oy;
            quad[i] = [corners[i].0 + ccx, corners[i].1 + ccy, 0.0, overlay[i][3], overlay[i][4]];
        }
        let states = self.render_states.get();
        dc.reset_model_view_transform();
        dc.clear_tex_transform(0);
        dc.f48_slot_25();
        dc.set_transparency(alpha);
        dc.set_render_state(&states[0]);
        let same = match (&binding, &self.textures.borrow()[2]) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let icon_id =
            || env.binding_texture_id(binding.as_ref().expect("TrackInfo binding (the original dereferences it)"));
        if same {
            if self.ti(key, |t| t.flags) & 2 != 0 {
                dc.set_texture(texture.cast_signed(), 0);
                dc.draw_prims(6, 2, 4, &quad);
            }
            dc.set_texture(icon_id(), 0);
            dc.draw_prims(6, 2, 4, &icon);
        } else {
            dc.set_texture(icon_id(), 0);
            dc.draw_prims(6, 2, 4, &icon);
            if self.ti(key, |t| t.flags) & 2 != 0 {
                dc.set_texture(texture.cast_signed(), 0);
                dc.draw_prims(6, 2, 4, &quad);
            }
        }
        dc.reset_transparency();
        dc.f48_slot_24();
    }

    /// Rebuilds the call-number display for every indicator in key order.
    pub fn handle_view_changed(&self) {
        let mut key = self.track_infos.borrow().keys().next().copied();
        while let Some(k) = key {
            self.build_call_number_display(k);
            key = self.next_key(k);
        }
    }

    /// If the handle is already active, nothing happens.
    /// The previous active indicator, if still tracked, returns to state 1 and its number is redrawn. The active handle is cleared.
    /// A new handle that is tracked and selectable becomes active with the given state, and its number is redrawn.
    pub fn set_active_indicator(&self, handle: u32, state: i32) {
        let cur = self.active_indicator.get().cast_unsigned();
        if cur == handle {
            return;
        }
        if cur != 0 {
            if let Some(k) = self.find_track_info_by_handle(cur) {
                self.ti(k, |t| t.button_state = 1);
                self.build_call_number_display(k);
            }
            self.active_indicator.set(0);
        }
        if handle == 0 {
            return;
        }
        let Some(k) = self.find_track_info_by_handle(handle) else { return };
        let selectable = {
            let m = self.track_infos.borrow();
            self.is_selectable_indicator(&m[&k])
        };
        if !selectable {
            return;
        }
        self.active_indicator.set(handle.cast_signed());
        self.ti(k, |t| t.button_state = state);
        self.build_call_number_display(k);
    }

    /// On the redraw message, rebuilds every indicator's call number in key order. Always returns true.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::FlushBufferCaches(_) => {
                self.handle_view_changed();
                true
            }
            _ => true,
        })
    }
}

impl Object for DispatchVehicleView {
    // The message-target interface returns the owner's target. Other interfaces go to the base unknown implementation, where the unknown interface answers with this object.
    // The typed query does not add a reference, since the `Rc` holds it.
    framework::interfaces! { DispatchVehicleView {
        dyn Object => |o| o.me.borrow().upgrade().map(|m| m as Rc<dyn Object>),
        dyn MessageTarget2Interface => |o| o.target.borrow().clone(),
    } }
    // Reference counting is handled by `Rc`, so there is no action on release.
}

#[cfg(test)]
mod tests_overlap_and_init;

#[allow(clippy::all)]
#[cfg(test)]
mod tests_update;

#[cfg(test)]
mod tests_model_indicator;

#[cfg(test)]
mod tests_libm;

#[cfg(test)]
mod tests_mark_track;

#[cfg(test)]
mod tests_tracker_bounds;
