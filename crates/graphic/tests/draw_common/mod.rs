//! Test doubles shared by the draw tests: a `SimGL` driver and a graphic
//! system that record what the draw code asks of them as text logs, so
//! two runs can be compared line by line.
#![allow(dead_code, reason = "shared by several test binaries; each uses a subset")]

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;

use framework::Object;
use framework::cast::*;
use framework::math::Rect;
use graphic::buffer::BufferInterface;
use graphic::simgl::driver::{GDCombiner, GDIndices, GDMode, GDriverInterface};
use graphic::simgl::graphic_system::{GPixelFormatDesc, GraphicSystem2Interface};

/// FNV-1a 64, as `fake_fnv`.
pub fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}
pub const FNV_INIT: u64 = 0xcbf29ce484222325;

/// The LCG the C drivers use for inputs.
pub struct Lcg(pub u32);
impl Lcg {
    pub fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        self.0
    }
    /// Uniform in [lo, hi) with the same arithmetic as `lcg_range` in C.
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() >> 8).cast_signed() % (hi - lo)
    }
}

/// The shared call log.
#[derive(Clone, Default)]
pub struct Log(pub Rc<RefCell<String>>);
impl Log {
    pub fn push(&self, s: &str) {
        self.0.borrow_mut().push_str(s);
    }
    pub fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

fn fb(v: f32) -> String {
    format!("{:08x}", v.to_bits())
}

/// Bytes per pixel of the eGDType values the draw code passes.
fn type_bpp(t: u32) -> usize {
    if t == 1 { 4 } else { 2 }
}

/// GDriverInterface recording every call (`fake_gz.c`'s d_* functions).
pub struct RecordingDriver {
    pub log: Log,
    va: Cell<(*const u8, u32, i32)>,
    row_length: Cell<i32>,
    next_texture: Cell<u32>,
    /// Byte 46 of sGDMode (the `StretchBlt` capability flag).
    pub mode_blt_flag: Cell<u8>,
}

impl RecordingDriver {
    pub fn new(log: Log) -> Rc<RecordingDriver> {
        Rc::new(RecordingDriver {
            log,
            va: Cell::new((std::ptr::null(), 0, 0)),
            row_length: Cell::new(0),
            next_texture: Cell::new(1),
            mode_blt_flag: Cell::new(0),
        })
    }
    #[allow(clippy::needless_pass_by_value, reason = "most callers build the line in place; the log copies it")]
    fn rec(&self, s: String) {
        self.log.push(&s);
        self.log.push("\n");
    }
    fn other(&self, slot: u32) {
        self.rec(format!("drv.slot{slot} (not expected)"));
    }
    /// Stride of the last `InterleavedArrays` (0 = the format's own: 24 for
    /// format 10), or 0 when there is no vertex pointer.
    fn va_stride(&self) -> i32 {
        let (p, format, stride) = self.va.get();
        if p.is_null() {
            0
        } else if stride > 0 {
            stride
        } else if format == 10 {
            24
        } else {
            0
        }
    }
    fn dump_vertex(&self, index: usize) {
        let (p, _, _) = self.va.get();
        let stride = self.va_stride().wrap::<usize>();
        let mut line = String::from("  v");
        for k in 0..stride / 4 {
            #[allow(clippy::multiple_unsafe_ops_per_block, reason = "pointer offset and the unaligned read")]
            // SAFETY: `p` is the locked surface of the buffer and `index * stride + k * 4` addresses a pixel of row
            // `index` (k < stride / 4).
            let w = unsafe { (p.add(index * stride + k * 4).cast::<u32>()).read_unaligned() };
            let _ = write!(line, " {w:08x}");
        }
        self.rec(line);
    }
    /// `fake_gz.c`'s `log_blt`: the rectangle, the format, an FNV hash of the
    /// `sh` rows of `sw` pixels read (rows PixelStore(0)'s row length
    /// apart) and the colour key.
    #[allow(clippy::too_many_arguments)]
    fn blt_line(
        &self,
        name: &str,
        r: [i32; 6],
        format: u32,
        data_type: u32,
        pixels: &[u8],
        color_key: bool,
        key: u32,
    ) -> String {
        let [dx, dy, dw, dh, sw, sh] = r;
        let bpp = type_bpp(data_type);
        let row = if self.row_length.get() != 0 { self.row_length.get() } else { sw };
        let mut hash = FNV_INIT;
        if sw > 0 {
            for y in 0..sh.max(0).wrap::<usize>() {
                let at = y * row.wrap::<usize>() * bpp;
                let end = (at + sw.wrap::<usize>() * bpp).min(pixels.len());
                hash = fnv(&pixels[at.min(end)..end], hash);
            }
        }
        format!(
            "{name} {dx} {dy} {dw} {dh} {sw} {sh} {} {} {hash:016x} {} {:08x}",
            format.cast_signed(),
            data_type.cast_signed(),
            u32::from(color_key),
            if color_key { key } else { 0 }
        )
    }
}

impl Object for RecordingDriver {}

impl GDriverInterface for RecordingDriver {
    fn draw_arrays(&self, prim: u32, first: i32, count: i32) {
        self.rec(format!("DrawArrays {prim} {first} {count}"));
        if self.va_stride() <= 0 {
            return;
        }
        for i in 0..count {
            self.dump_vertex((first + i).wrap::<usize>());
        }
    }
    /// `DrawElements`: eGDType 1 = u8, 3 = u16, 5 = u32 in the log, then
    /// one vertex line per index (`fake_gz.c`'s `d_DrawElements`).
    fn draw_elements(&self, prim: u32, count: i32, indices: GDIndices<'_>) {
        let ty = match indices {
            GDIndices::U8(_) => 1,
            GDIndices::U16(_) => 3,
            GDIndices::U32(_) => 5,
        };
        self.rec(format!("DrawElements {prim} {count} {ty}"));
        if self.va_stride() <= 0 {
            return;
        }
        for i in 0..count.max(0).wrap::<usize>() {
            let idx = match indices {
                GDIndices::U8(v) => v[i] as usize,
                GDIndices::U16(v) => v[i] as usize,
                GDIndices::U32(v) => v[i] as usize,
            };
            self.dump_vertex(idx);
        }
    }
    unsafe fn interleaved_arrays(&self, format: u32, stride: i32, vertices: *const u8) {
        self.va.set((vertices, format, stride));
        self.rec(format!("InterleavedArrays {format} {stride}"));
    }
    fn make_vertex_format(&self, _e: &[u32]) -> u32 {
        self.other(6);
        0
    }
    fn make_vertex_format_standard(&self, _f: u32) -> u32 {
        self.other(7);
        0
    }
    fn vertex_format_stride(&self, _f: u32) -> i32 {
        self.other(8);
        0
    }
    fn vertex_format_element_offset(&self, _f: u32, _e: u32, _i: u32) -> i32 {
        self.other(9);
        0
    }
    fn vertex_format_num_elements(&self, _f: u32, _e: u32) -> i32 {
        self.other(10);
        0
    }
    fn clear(&self, _m: u32) {
        self.other(11);
    }
    fn clear_color(&self, _r: f32, _g: f32, _b: f32, _a: f32) {
        self.other(12);
    }
    fn clear_depth(&self, _d: f64) {
        self.other(13);
    }
    fn clear_stencil(&self, _s: i32) {
        self.other(14);
    }
    fn color_mask(&self, _e: bool) {
        self.other(15);
    }
    fn depth_func(&self, _f: u32) {
        self.other(16);
    }
    fn depth_mask(&self, _e: bool) {
        self.other(17);
    }
    fn stencil_func(&self, _f: u32, _r: i32, _m: u32) {
        self.other(18);
    }
    fn stencil_mask(&self, _m: u32) {
        self.other(19);
    }
    fn stencil_op(&self, _a: u32, _b: u32, _c: u32) {
        self.other(20);
    }
    fn blend_func(&self, src: u32, dst: u32) {
        self.rec(format!("BlendFunc {src} {dst}"));
    }
    fn alpha_func(&self, func: u32, reference: f32) {
        self.rec(format!("AlphaFunc {func} {}", fb(reference)));
    }
    fn shade_model(&self, _m: u32) {
        self.other(23);
    }
    fn bind_texture(&self, _t: u32, _x: u32) {
        self.other(24);
    }
    fn tex_image_2d(&self, _t: u32, _l: i32, _i: u32, _w: i32, _h: i32, _b: i32, _f: u32, _d: u32, _x: Option<&[u8]>) {
        self.other(25);
    }
    fn pixel_store(&self, pname: u32, value: i32) {
        if pname == 0 {
            self.row_length.set(value);
        }
        self.rec(format!("PixelStore {pname} {value}"));
    }
    fn tex_env_mode(&self, target: u32, pname: u32, mode: u32) {
        self.rec(format!("TexEnv {target} {pname} {mode}"));
    }
    fn tex_env_values(&self, _t: u32, _p: u32, _v: &[f32]) {
        self.other(28);
    }
    fn tex_parameter(&self, target: u32, pname: u32, value: u32) {
        self.rec(format!("TexParameter {target} {pname} {value}"));
    }
    fn set_texture(&self, texture: u32, stage: u32) {
        self.rec(format!("SetTexture {texture} {stage}"));
    }
    fn get_texture(&self, _s: u32) -> u32 {
        self.other(59);
        0
    }
    fn create_texture(&self, f: u32, w: u32, h: u32, levels: u32, hints: u32) -> u32 {
        let id = self.next_texture.get();
        self.next_texture.set(id + 1);
        self.rec(format!("CreateTexture {} {w} {h} {levels} {} -> {id}", f.cast_signed(), hints.cast_signed()));
        id
    }
    fn load_texture_level(
        &self,
        texture: u32,
        level: u32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        format: u32,
        data_type: u32,
        stride: u32,
        pixels: &[u8],
    ) -> bool {
        // `stride` is a row length in pixels, 0 meaning `w`
        // (nSGLDX7::cTextureManager::LoadTextureLevel).
        let mut hash = FNV_INIT;
        let row = w as usize * type_bpp(data_type);
        let pitch = if stride != 0 { stride } else { w } as usize * type_bpp(data_type);
        for r in 0..h as usize {
            let at = r * pitch;
            hash = fnv(&pixels[at..at + row], hash);
        }
        self.rec(format!(
            "LoadTextureLevel {texture} {level} {x} {y} {w} {h} {} {} {stride} {hash:016x}",
            format.cast_signed(),
            data_type.cast_signed()
        ));
        true
    }
    fn set_combiner(&self, _c: &GDCombiner, _s: u32) {
        self.other(62);
    }
    fn fog_mode(&self, _p: u32, _v: u32) {
        self.other(30);
    }
    fn fog_values(&self, _p: u32, _v: &[f32]) {
        self.other(31);
    }
    fn color_multiplier(&self, _r: f32, _g: f32, _b: f32) {
        self.other(32);
    }
    fn alpha_multiplier(&self, _a: f32) {
        self.other(33);
    }
    fn enable_vertex_colors(&self, _c: bool, _a: bool) {
        self.other(34);
    }
    fn gen_textures(&self, _o: &mut [u32]) {
        self.other(35);
    }
    fn delete_textures(&self, textures: &[u32]) {
        let mut s = format!("DeleteTextures {}", textures.len());
        for t in textures {
            let _ = write!(s, " {t}");
        }
        self.rec(s);
    }
    fn is_texture(&self, _t: u32) -> bool {
        self.other(37);
        false
    }
    fn prioritize_textures(&self, _t: &[u32], _p: &[f32]) {
        self.other(38);
    }
    fn are_textures_resident(&self, _t: &[u32], _r: &mut [bool]) -> bool {
        self.other(39);
        false
    }
    fn matrix_mode(&self, target: u32) {
        self.rec(format!("MatrixMode {target}"));
    }
    fn load_matrix(&self, m: &[f32; 16]) {
        let mut s = String::from("LoadMatrix");
        for v in m {
            s.push(' ');
            s.push_str(&fb(*v));
        }
        self.rec(s);
    }
    fn load_identity(&self) {
        self.rec("LoadIdentity".into());
    }
    fn flush(&self) {
        self.rec("Flush".into());
    }
    fn enable(&self, state: u32) {
        self.rec(format!("Enable {state}"));
    }
    fn disable(&self, state: u32) {
        self.rec(format!("Disable {state}"));
    }
    fn is_enabled(&self, _s: u32) -> bool {
        self.other(46);
        false
    }
    fn get_boolean(&self, _p: u32) -> Option<bool> {
        self.other(47);
        None
    }
    fn get_integer(&self, _p: u32) -> Option<i32> {
        self.other(48);
        None
    }
    fn get_float(&self, _p: u32) -> Option<f32> {
        self.other(49);
        None
    }
    fn get_error(&self) -> u32 {
        self.other(50);
        0
    }
    fn tex_stage(&self, _s: u32) {
        self.other(51);
    }
    fn tex_stage_coord(&self, _s: u32) {
        self.other(52);
    }
    fn tex_stage_matrix(&self, _m: Option<&[f32; 16]>, _a: u32, _b: u32, _f: u32) {
        self.other(53);
    }
    fn tex_stage_combine_mode(&self, _p: u32, _m: u32) {
        self.other(54);
    }
    fn tex_stage_combine_source(&self, _p: u32, _s: u32) {
        self.other(55);
    }
    fn tex_stage_combine_operand(&self, _p: u32, _o: u32) {
        self.other(56);
    }
    fn tex_stage_combine_scale(&self, _p: u32, _s: u32) {
        self.other(57);
    }
    fn count_video_modes(&self) -> u32 {
        self.other(63);
        0
    }
    fn get_video_mode_info(&self, _i: u32) -> Option<GDMode> {
        self.other(64);
        None
    }
    fn get_current_video_mode_info(&self) -> Option<GDMode> {
        self.rec("GetVideoModeInfo".into());
        let mut m = GDMode { raw: [0; 52], index: 0, flag_2e: self.mode_blt_flag.get(), ..GDMode::default() };
        m.raw[46] = self.mode_blt_flag.get();
        Some(m)
    }
    fn set_video_mode(&self, _m: i32, _w: *mut std::ffi::c_void, _x: bool, _f: bool) -> bool {
        self.other(66);
        false
    }
    fn polygon_offset(&self, _o: u32) {
        self.other(67);
    }
    fn bit_blt(&self, _x: i32, _y: i32, _w: i32, _h: i32, _f: u32, _t: u32, _d: &[u8], _c: bool, _k: u32) {
        self.other(68);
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
        color_key: bool,
        key: u32,
    ) {
        let line = self.blt_line("StretchBlt", [x, y, w, h, sw, sh], format, data_type, pixels, color_key, key);
        self.rec(line);
    }
    fn bit_blt_alpha(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _f: u32,
        _t: u32,
        _d: &[u8],
        _c: bool,
        _k: u32,
        _a: u32,
    ) {
        self.other(70);
    }
    fn stretch_blt_alpha(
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
        color_key: bool,
        key: u32,
        color: u32,
    ) {
        let line = self.blt_line("StretchBltAlpha", [x, y, w, h, sw, sh], format, data_type, pixels, color_key, key);
        self.rec(format!("{line} {color:08x}"));
    }
    fn bit_blt_alpha_modulate(
        &self,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _f: u32,
        _t: u32,
        _d: &[u8],
        _c: bool,
        _k: u32,
        _a: u32,
    ) {
        self.other(72);
    }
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
        color_key: bool,
        key: u32,
        color: u32,
    ) {
        let line =
            self.blt_line("StretchBltAlphaModulate", [x, y, w, h, sw, sh], format, data_type, pixels, color_key, key);
        self.rec(format!("{line} {color:08x}"));
    }
    /// Punt: the code and the byte its data points at (`fake_gz.c`'s `d_Punt`).
    fn punt(&self, code: u32, data_ptr: *mut std::ffi::c_void) -> i32 {
        // SAFETY: the Punt caller passes a pointer to at least one readable byte (non-null, checked).
        let v = if data_ptr.is_null() { -1 } else { i32::from(unsafe { *(data_ptr as *const u8) }) };
        self.rec(format!("Punt {code} {v}"));
        0
    }
    fn set_viewport_full(&self) {
        self.other(74);
    }
    fn set_viewport(&self, x: u32, y: u32, width: u32, height: u32) {
        self.rec(format!("SetViewport {x} {y} {width} {height}"));
    }
    fn get_viewport(&self) -> Rect {
        self.other(76);
        Rect::default()
    }
    fn get_gz_clsid(&self) -> u32 {
        self.other(78);
        0
    }
    fn init(&self) -> bool {
        self.other(79);
        true
    }
    fn shutdown(&self) -> bool {
        self.other(80);
        true
    }
    fn is_device_ready(&self) -> bool {
        self.other(81);
        true
    }
}

/// GraphicSystem2Interface as `fake_gz.c`'s gs2_* functions answer it.
pub struct MockGraphicSystem {
    pub log: Log,
    pub driver: Rc<RecordingDriver>,
    pub translucency: Cell<bool>,
    pub threshold: Cell<f32>,
}

impl MockGraphicSystem {
    pub fn new(log: Log, driver: Rc<RecordingDriver>) -> Rc<MockGraphicSystem> {
        Rc::new(MockGraphicSystem { log, driver, translucency: Cell::new(true), threshold: Cell::new(0.5) })
    }
    /// Registers it as `GS()` (and `fake_gz_install`'s spGS).
    pub fn install(self: &Rc<Self>) {
        let gs: Rc<dyn GraphicSystem2Interface> = self.clone();
        graphic::services::register(graphic::ids::SERVICE_GZGRAPHICSYSTEM, gs);
    }
    fn other(&self, name: &str) {
        self.log.push(&format!("gs2.{name} (not expected)\n"));
    }
}

impl Object for MockGraphicSystem {}

impl GraphicSystem2Interface for MockGraphicSystem {
    fn get_gdriver(&self) -> Option<Rc<dyn GDriverInterface>> {
        Some(self.driver.clone())
    }
    fn get_gdriver_count(&self) -> u32 {
        self.other("GetGDriverCount");
        1
    }
    fn set_ui_rendering_mode(&self) {
        self.log.push("SetUIRenderingMode\n");
    }
    fn render_buffer_to_screen(&self, _b: &dyn BufferInterface, _s: &Rect, _d: &Rect) -> bool {
        self.other("RenderBufferToScreen");
        false
    }
    fn disable_screen_buffer(&self) {
        self.other("DisableScreenBuffer");
    }
    fn get_screen_pixel_format(&self, _d: &mut GPixelFormatDesc) -> bool {
        self.other("GetScreenPixelFormat");
        false
    }
    fn lazy_flush(&self) {
        self.log.push("LazyFlush\n");
    }
    fn set_enable_render_to_screen(&self, _e: bool) {
        self.other("SetEnableRenderToScreen");
    }
    fn set_force_no_translucency(&self, _f: bool, _t: f32) {
        self.other("SetForceNoTranslucency");
    }
    fn is_translucency_enabled(&self) -> bool {
        self.log.push("IsTranslucencyEnabled\n");
        self.translucency.get()
    }
    fn get_translucency_threshold(&self) -> f32 {
        self.log.push("GetTranslucencyThreshold\n");
        self.threshold.get()
    }
    fn enable_cursor_emulation(&self, _e: bool) {
        self.other("EnableCursorEmulation");
    }
    fn enable_page_flipping(&self, _e: bool) {
        self.other("EnablePageFlipping");
    }
    fn is_page_flipping_enabled(&self) -> bool {
        self.other("IsPageFlippingEnabled");
        false
    }
}
