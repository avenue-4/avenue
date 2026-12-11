//! Test doubles shared by the integration tests.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::Object;
use framework::cast::*;
use framework::math::Rect;
use graphic::simgl::driver::{GDCombiner, GDIndices, GDMode, GDriverInterface};

/// A driver that only answers mode queries and records what it is asked,
/// in the text format of `drv_gs.c`.
pub struct RecordingDriver {
    pub modes: Vec<GDMode>,
    pub log: RefCell<Vec<String>>,
    pub viewport: RefCell<Rect>,
    /// Shutdown and Release calls, kept out of the log (the fixtures of
    /// `drv_gs.c` do not have them).
    pub shutdowns: Cell<u32>,
    pub releases: Cell<u32>,
    /// What `GetCurrentVideoModeInfo` answers (None by default).
    pub current_mode: RefCell<Option<GDMode>>,
    /// `BitBlt` / StretchBlt(AlphaModulate) calls, out of the log as well.
    pub blts: RefCell<Vec<String>>,
    /// Init calls (out of the log) and what `GetError` answers.
    pub inits: Cell<u32>,
    pub error: Cell<u32>,
    /// Texture work, counted out of the log: `CreateTexture` calls, texture names
    /// `DeleteTextures` got, `LoadTextureLevel` calls and `DrawElements` calls.
    pub textures_created: Cell<u32>,
    pub textures_deleted: Cell<u32>,
    pub texture_loads: Cell<u32>,
    pub element_draws: Cell<u32>,
}

impl RecordingDriver {
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
}

impl Object for RecordingDriver {
    // Counts how many times each driver is released, so tests can check release behaviour.
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        if op == framework::refcount::Op::Release {
            self.releases.set(self.releases.get() + 1);
        }
        1
    }
}

fn g(v: f32) -> String {
    // %.9g of the C side
    let s = format!("{v}");
    if s == "-0" { "-0".into() } else { s }
}

impl GDriverInterface for RecordingDriver {
    fn draw_arrays(&self, _p: u32, _f: i32, _c: i32) {}
    fn draw_elements(&self, _p: u32, _c: i32, _i: GDIndices<'_>) {
        self.element_draws.set(self.element_draws.get() + 1);
    }
    unsafe fn interleaved_arrays(&self, _f: u32, _s: i32, _d: *const u8) {}
    fn make_vertex_format(&self, _e: &[u32]) -> u32 {
        0
    }
    fn make_vertex_format_standard(&self, f: u32) -> u32 {
        f
    }
    fn vertex_format_stride(&self, _f: u32) -> i32 {
        0
    }
    fn vertex_format_element_offset(&self, _f: u32, _e: u32, _i: u32) -> i32 {
        0
    }
    fn vertex_format_num_elements(&self, _f: u32, _e: u32) -> i32 {
        0
    }
    fn clear(&self, m: u32) {
        self.rec(format!("call Clear {m}"));
    }
    fn clear_color(&self, r: f32, gg: f32, b: f32, a: f32) {
        self.rec(format!("call ClearColor {} {} {} {}", g(r), g(gg), g(b), g(a)));
    }
    fn clear_depth(&self, _d: f64) {}
    fn clear_stencil(&self, _s: i32) {}
    fn color_mask(&self, e: bool) {
        self.rec(format!("call ColorMask {}", u32::from(e)));
    }
    fn depth_func(&self, _f: u32) {}
    fn depth_mask(&self, e: bool) {
        self.rec(format!("call DepthMask {}", u32::from(e)));
    }
    fn stencil_func(&self, _f: u32, _r: i32, _m: u32) {}
    fn stencil_mask(&self, _m: u32) {}
    fn stencil_op(&self, _a: u32, _b: u32, _c: u32) {}
    fn blend_func(&self, _s: u32, _d: u32) {}
    fn alpha_func(&self, _f: u32, _r: f32) {}
    fn shade_model(&self, _m: u32) {}
    fn bind_texture(&self, _t: u32, _x: u32) {}
    fn tex_image_2d(&self, _t: u32, _l: i32, _i: u32, _w: i32, _h: i32, _b: i32, _f: u32, _d: u32, _x: Option<&[u8]>) {}
    fn pixel_store(&self, _p: u32, _v: i32) {}
    fn tex_env_mode(&self, _t: u32, _p: u32, _m: u32) {}
    fn tex_env_values(&self, _t: u32, _p: u32, _v: &[f32]) {}
    fn tex_parameter(&self, _t: u32, _p: u32, _v: u32) {}
    fn set_texture(&self, _t: u32, _s: u32) {}
    fn get_texture(&self, _s: u32) -> u32 {
        0
    }
    fn create_texture(&self, _f: u32, _w: u32, _h: u32, _l: u32, _x: u32) -> u32 {
        self.textures_created.set(self.textures_created.get() + 1);
        0
    }
    fn load_texture_level(
        &self,
        _t: u32,
        _l: u32,
        _x: u32,
        _y: u32,
        _w: u32,
        _h: u32,
        _f: u32,
        _d: u32,
        _s: u32,
        _p: &[u8],
    ) -> bool {
        self.texture_loads.set(self.texture_loads.get() + 1);
        true
    }
    fn set_combiner(&self, _c: &GDCombiner, _s: u32) {}
    fn fog_mode(&self, _p: u32, _v: u32) {}
    fn fog_values(&self, _p: u32, _v: &[f32]) {}
    fn color_multiplier(&self, r: f32, gg: f32, b: f32) {
        self.rec(format!("call ColorMultiplier {} {} {}", g(r), g(gg), g(b)));
    }
    fn alpha_multiplier(&self, a: f32) {
        self.rec(format!("call AlphaMultiplier {}", g(a)));
    }
    fn enable_vertex_colors(&self, c: bool, a: bool) {
        self.rec(format!("call EnableVertexColors {} {}", u32::from(c), u32::from(a)));
    }
    fn gen_textures(&self, _o: &mut [u32]) {}
    fn delete_textures(&self, t: &[u32]) {
        self.textures_deleted.set(self.textures_deleted.get() + t.len().trunc::<u32>());
    }
    fn is_texture(&self, _t: u32) -> bool {
        false
    }
    fn prioritize_textures(&self, _t: &[u32], _p: &[f32]) {}
    fn are_textures_resident(&self, _t: &[u32], _r: &mut [bool]) -> bool {
        true
    }
    fn matrix_mode(&self, t: u32) {
        self.rec(format!("call MatrixMode {t}"));
    }
    fn load_matrix(&self, m: &[f32; 16]) {
        let v: Vec<String> = m.iter().map(|x| g(*x)).collect();
        self.rec(format!("call LoadMatrix {}", v.join(" ")));
    }
    fn load_identity(&self) {
        self.rec("call LoadIdentity".into());
    }
    fn flush(&self) {}
    fn enable(&self, s: u32) {
        self.rec(format!("call Enable {s}"));
    }
    fn disable(&self, s: u32) {
        self.rec(format!("call Disable {s}"));
    }
    fn is_enabled(&self, _s: u32) -> bool {
        false
    }
    fn get_boolean(&self, _p: u32) -> Option<bool> {
        None
    }
    fn get_integer(&self, _p: u32) -> Option<i32> {
        None
    }
    fn get_float(&self, _p: u32) -> Option<f32> {
        None
    }
    fn get_error(&self) -> u32 {
        self.error.get()
    }
    fn tex_stage(&self, s: u32) {
        self.rec(format!("call TexStage {s}"));
    }
    fn tex_stage_coord(&self, s: u32) {
        self.rec(format!("call TexStageCoord {s}"));
    }
    fn tex_stage_matrix(&self, m: Option<&[f32; 16]>, a: u32, b: u32, f: u32) {
        self.rec(format!("call TexStageMatrix {} {a} {b} {f}", if m.is_some() { "matrix" } else { "null" }));
    }
    fn tex_stage_combine_mode(&self, _p: u32, _m: u32) {}
    fn tex_stage_combine_source(&self, _p: u32, _s: u32) {}
    fn tex_stage_combine_operand(&self, _p: u32, _o: u32) {}
    fn tex_stage_combine_scale(&self, _p: u32, _s: u32) {}
    fn count_video_modes(&self) -> u32 {
        self.modes.len().trunc::<u32>()
    }
    fn get_video_mode_info(&self, i: u32) -> Option<GDMode> {
        self.modes.get(i as usize).copied()
    }
    fn get_current_video_mode_info(&self) -> Option<GDMode> {
        *self.current_mode.borrow()
    }
    fn bit_blt(&self, x: i32, y: i32, w: i32, h: i32, format: u32, data_type: u32, pixels: &[u8], ck: bool, key: u32) {
        self.blts
            .borrow_mut()
            .push(format!("BitBlt {x} {y} {w} {h} {format} {data_type} {} {ck} {key:x}", pixels.len()));
    }
    fn stretch_blt(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        sw: i32,
        sh: i32,
        format: u32,
        data_type: u32,
        pixels: &[u8],
        ck: bool,
        key: u32,
    ) {
        self.blts
            .borrow_mut()
            .push(format!("StretchBlt {x} {y} {w} {h} {sw} {sh} {format} {data_type} {} {ck} {key:x}", pixels.len()));
    }
    fn bit_blt_alpha_modulate(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: u32,
        data_type: u32,
        pixels: &[u8],
        ck: bool,
        key: u32,
        color: u32,
    ) {
        self.blts.borrow_mut().push(format!(
            "BitBltAlphaModulate {x} {y} {w} {h} {format} {data_type} {} {ck} {key:x} {color:x}",
            pixels.len()
        ));
    }
    #[allow(clippy::too_many_arguments)]
    fn stretch_blt_alpha_modulate(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        sw: i32,
        sh: i32,
        format: u32,
        data_type: u32,
        pixels: &[u8],
        ck: bool,
        key: u32,
        color: u32,
    ) {
        self.blts.borrow_mut().push(format!(
            "StretchBltAlphaModulate {x} {y} {w} {h} {sw} {sh} {format} {data_type} {} {ck} {key:x} {color:x}",
            pixels.len()
        ));
    }
    fn set_video_mode(&self, _m: i32, _w: *mut std::ffi::c_void, _a: bool, _b: bool) -> bool {
        true
    }
    fn polygon_offset(&self, o: u32) {
        self.rec(format!("call PolygonOffset {o}"));
    }
    fn set_viewport_full(&self) {
        self.rec("call SetViewport".into());
    }
    fn set_viewport(&self, _x: u32, _y: u32, _w: u32, _h: u32) {}
    fn get_viewport(&self) -> Rect {
        self.rec("call GetViewport".into());
        *self.viewport.borrow()
    }
    fn get_gz_clsid(&self) -> u32 {
        graphic::simgl::graphic_system::CLSID_DEFAULT_GDRIVER
    }
    fn init(&self) -> bool {
        self.inits.set(self.inits.get() + 1);
        true
    }
    fn shutdown(&self) -> bool {
        self.shutdowns.set(self.shutdowns.get() + 1);
        true
    }
    fn is_device_ready(&self) -> bool {
        self.rec("call IsDeviceReady".into());
        true
    }
}

pub fn mode(i: usize, w: u32, h: u32, d: u32, full: bool) -> GDMode {
    let masks = if d == 8 {
        [0; 4]
    } else {
        [
            if d == 16 { 0xF800 } else { 0xFF0000 },
            if d == 16 { 0x07E0 } else { 0x00FF00 },
            if d == 16 { 0x001F } else { 0x0000FF },
            if d == 32 { 0xFF000000 } else { 0 },
        ]
    };
    GDMode { index: i.trunc::<i32>(), width: w, height: h, depth: d, masks, full_screen: full, ..Default::default() }
}

pub fn driver(list: &[(u32, u32, u32, bool)]) -> Rc<RecordingDriver> {
    Rc::new(RecordingDriver {
        modes: list.iter().enumerate().map(|(i, &(w, h, d, f))| mode(i, w, h, d, f)).collect(),
        log: RefCell::new(Vec::new()),
        viewport: RefCell::new(Rect::new(0, 0, 1024, 768)),
        shutdowns: Cell::new(0),
        releases: Cell::new(0),
        current_mode: RefCell::new(None),
        blts: RefCell::new(Vec::new()),
        inits: Cell::new(0),
        error: Cell::new(0),
        textures_created: Cell::new(0),
        textures_deleted: Cell::new(0),
        texture_loads: Cell::new(0),
        element_draws: Cell::new(0),
    })
}
