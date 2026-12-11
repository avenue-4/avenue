//! Behaviour of `texture_util`: the power-of-two rounding, texture release, and `setup_texture` uploading a real
//! software buffer through a recording driver: the direct path for 32-bit power-of-two squares (whole buffer or a
//! sub-rectangle), the padded copy for every other buffer, and the early exits.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_lib::texture_util::*;
use framework::math::Rect;
use graphic::simgl::driver::{GDCombiner, GDIndices, GDMode, GDriverInterface};
use graphic::{BufferColorType, BufferInterface, PixelBuffer};

/// One `LoadTextureLevel` call: texture, width, height, format, data type, row length in pixels and the texels.
#[derive(Debug, PartialEq)]
struct Load {
    texture: u32,
    width: u32,
    height: u32,
    format: u32,
    data_type: u32,
    stride: u32,
    texels: Vec<u8>,
}

/// A driver that records texture creation, uploads and deletions; any other call is a test failure.
#[derive(Default)]
struct Driver {
    created: RefCell<Vec<(u32, u32, u32, u32, u32)>>,
    loads: RefCell<Vec<Load>>,
    deleted: RefCell<Vec<u32>>,
    next: Cell<u32>,
}

impl framework::Object for Driver {}

impl GDriverInterface for Driver {
    fn create_texture(&self, internal_format: u32, width: u32, height: u32, levels: u32, hints: u32) -> u32 {
        self.created.borrow_mut().push((internal_format, width, height, levels, hints));
        self.next.set(self.next.get() + 1);
        100 + self.next.get()
    }
    fn load_texture_level(
        &self,
        texture: u32,
        level: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        format: u32,
        data_type: u32,
        stride: u32,
        texels: &[u8],
    ) -> bool {
        assert_eq!((level, x, y), (0, 0, 0), "only the base level is loaded, at the origin");
        self.loads.borrow_mut().push(Load {
            texture,
            width,
            height,
            format,
            data_type,
            stride,
            texels: texels.to_vec(),
        });
        true
    }
    fn delete_textures(&self, textures: &[u32]) {
        self.deleted.borrow_mut().extend_from_slice(textures);
    }
    fn draw_arrays(&self, _prim: u32, _first: i32, _count: i32) {
        unreachable!("draw_arrays")
    }
    fn draw_elements(&self, _prim: u32, _count: i32, _indices: GDIndices<'_>) {
        unreachable!("draw_elements")
    }
    unsafe fn interleaved_arrays(&self, _format: u32, _stride: i32, _vertices: *const u8) {
        unreachable!("interleaved_arrays")
    }
    fn make_vertex_format(&self, _element_types: &[u32]) -> u32 {
        unreachable!("make_vertex_format")
    }
    fn make_vertex_format_standard(&self, _format: u32) -> u32 {
        unreachable!("make_vertex_format_standard")
    }
    fn vertex_format_stride(&self, _format: u32) -> i32 {
        unreachable!("vertex_format_stride")
    }
    fn vertex_format_element_offset(&self, _format: u32, _element: u32, _index: u32) -> i32 {
        unreachable!("vertex_format_element_offset")
    }
    fn vertex_format_num_elements(&self, _format: u32, _element: u32) -> i32 {
        unreachable!("vertex_format_num_elements")
    }
    fn clear(&self, _mask: u32) {
        unreachable!("clear")
    }
    fn clear_color(&self, _r: f32, _g: f32, _b: f32, _a: f32) {
        unreachable!("clear_color")
    }
    fn clear_depth(&self, _depth: f64) {
        unreachable!("clear_depth")
    }
    fn clear_stencil(&self, _stencil: i32) {
        unreachable!("clear_stencil")
    }
    fn color_mask(&self, _enable: bool) {
        unreachable!("color_mask")
    }
    fn depth_func(&self, _func: u32) {
        unreachable!("depth_func")
    }
    fn depth_mask(&self, _enable: bool) {
        unreachable!("depth_mask")
    }
    fn stencil_func(&self, _func: u32, _reference: i32, _mask: u32) {
        unreachable!("stencil_func")
    }
    fn stencil_mask(&self, _mask: u32) {
        unreachable!("stencil_mask")
    }
    fn stencil_op(&self, _fail: u32, _zfail: u32, _zpass: u32) {
        unreachable!("stencil_op")
    }
    fn blend_func(&self, _src: u32, _dst: u32) {
        unreachable!("blend_func")
    }
    fn alpha_func(&self, _func: u32, _reference: f32) {
        unreachable!("alpha_func")
    }
    fn shade_model(&self, _model: u32) {
        unreachable!("shade_model")
    }
    fn bind_texture(&self, _target: u32, _texture: u32) {
        unreachable!("bind_texture")
    }
    fn tex_image_2d(
        &self,
        _target: u32,
        _level: i32,
        _internal_format: u32,
        _width: i32,
        _height: i32,
        _border: i32,
        _format: u32,
        _data_type: u32,
        _pixels: Option<&[u8]>,
    ) {
        unreachable!("tex_image_2d")
    }
    fn pixel_store(&self, _pixel_param: u32, _value: i32) {
        unreachable!("pixel_store")
    }
    fn tex_env_mode(&self, _target: u32, _env_param: u32, _mode: u32) {
        unreachable!("tex_env_mode")
    }
    fn tex_env_values(&self, _target: u32, _env_param: u32, _values: &[f32]) {
        unreachable!("tex_env_values")
    }
    fn tex_parameter(&self, _target: u32, _param_name: u32, _param_value: u32) {
        unreachable!("tex_parameter")
    }
    fn set_texture(&self, _texture: u32, _stage: u32) {
        unreachable!("set_texture")
    }
    fn get_texture(&self, _stage: u32) -> u32 {
        unreachable!("get_texture")
    }
    fn set_combiner(&self, _combiner: &GDCombiner, _stage: u32) {
        unreachable!("set_combiner")
    }
    fn fog_mode(&self, _fog_param: u32, _mode: u32) {
        unreachable!("fog_mode")
    }
    fn fog_values(&self, _fog_param: u32, _values: &[f32]) {
        unreachable!("fog_values")
    }
    fn color_multiplier(&self, _r: f32, _g: f32, _b: f32) {
        unreachable!("color_multiplier")
    }
    fn alpha_multiplier(&self, _a: f32) {
        unreachable!("alpha_multiplier")
    }
    fn enable_vertex_colors(&self, _color: bool, _alpha: bool) {
        unreachable!("enable_vertex_colors")
    }
    fn gen_textures(&self, _out: &mut [u32]) {
        unreachable!("gen_textures")
    }
    fn is_texture(&self, _texture: u32) -> bool {
        unreachable!("is_texture")
    }
    fn prioritize_textures(&self, _textures: &[u32], _priorities: &[f32]) {
        unreachable!("prioritize_textures")
    }
    fn are_textures_resident(&self, _textures: &[u32], _resident: &mut [bool]) -> bool {
        unreachable!("are_textures_resident")
    }
    fn matrix_mode(&self, _target: u32) {
        unreachable!("matrix_mode")
    }
    fn load_matrix(&self, _m: &[f32; 16]) {
        unreachable!("load_matrix")
    }
    fn load_identity(&self) {
        unreachable!("load_identity")
    }
    fn flush(&self) {
        unreachable!("flush")
    }
    fn enable(&self, _state: u32) {
        unreachable!("enable")
    }
    fn disable(&self, _state: u32) {
        unreachable!("disable")
    }
    fn is_enabled(&self, _state: u32) -> bool {
        unreachable!("is_enabled")
    }
    fn get_boolean(&self, _pname: u32) -> Option<bool> {
        unreachable!("get_boolean")
    }
    fn get_integer(&self, _pname: u32) -> Option<i32> {
        unreachable!("get_integer")
    }
    fn get_float(&self, _pname: u32) -> Option<f32> {
        unreachable!("get_float")
    }
    fn get_error(&self) -> u32 {
        unreachable!("get_error")
    }
    fn tex_stage(&self, _stage: u32) {
        unreachable!("tex_stage")
    }
    fn tex_stage_coord(&self, _source: u32) {
        unreachable!("tex_stage_coord")
    }
    fn tex_stage_matrix(&self, _m: Option<&[f32; 16]>, _a: u32, _b: u32, _flags: u32) {
        unreachable!("tex_stage_matrix")
    }
    fn tex_stage_combine_mode(&self, _env_param: u32, _mode: u32) {
        unreachable!("tex_stage_combine_mode")
    }
    fn tex_stage_combine_source(&self, _env_param: u32, _source: u32) {
        unreachable!("tex_stage_combine_source")
    }
    fn tex_stage_combine_operand(&self, _env_param: u32, _operand: u32) {
        unreachable!("tex_stage_combine_operand")
    }
    fn tex_stage_combine_scale(&self, _env_param: u32, _scale: u32) {
        unreachable!("tex_stage_combine_scale")
    }
    fn count_video_modes(&self) -> u32 {
        unreachable!("count_video_modes")
    }
    fn get_video_mode_info(&self, _index: u32) -> Option<GDMode> {
        unreachable!("get_video_mode_info")
    }
    fn get_current_video_mode_info(&self) -> Option<GDMode> {
        unreachable!("get_current_video_mode_info")
    }
    fn set_video_mode(&self, _mode: i32, _window: *mut std::ffi::c_void, _windowed: bool, _flip: bool) -> bool {
        unreachable!("set_video_mode")
    }
    fn polygon_offset(&self, _offset: u32) {
        unreachable!("polygon_offset")
    }
    fn set_viewport_full(&self) {
        unreachable!("set_viewport_full")
    }
    fn set_viewport(&self, _x: u32, _y: u32, _width: u32, _height: u32) {
        unreachable!("set_viewport")
    }
    fn get_viewport(&self) -> framework::math::Rect {
        unreachable!("get_viewport")
    }
    fn get_gz_clsid(&self) -> u32 {
        unreachable!("get_gz_clsid")
    }
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn is_device_ready(&self) -> bool {
        unreachable!("is_device_ready")
    }
}

// --- Power of two -----------------------------------------------------------------------------

/// The result is the first power of two at or above `n`, and 1 for anything up to 1 (including negatives).
#[test]
fn nearest_power_of_two_rounds_up() {
    for n in [i32::MIN, -5, -1, 0, 1] {
        assert_eq!(get_nearest_power_of_two(n), 1, "{n}");
    }
    for (n, p) in [(2, 2), (3, 4), (5, 8), (255, 256), (256, 256), (257, 512), (1023, 1024), (1025, 2048)] {
        assert_eq!(get_nearest_power_of_two(n), p, "{n}");
    }
    assert_eq!(get_nearest_power_of_two(1 << 30), 1 << 30);
    assert_eq!(get_nearest_power_of_two((1 << 29) + 1), 1 << 30);
}

/// Agrees with the standard next power of two over a large range.
#[test]
fn nearest_power_of_two_matches_the_standard_rounding() {
    for n in 1..=70_000u32 {
        assert_eq!(get_nearest_power_of_two(n as i32) as u32, n.next_power_of_two(), "{n}");
    }
}

// --- Release ----------------------------------------------------------------------------------

/// Releasing deletes exactly that texture; without a driver nothing happens.
#[test]
fn release_texture_deletes_one_name() {
    let d = Rc::new(Driver::default());
    let dyn_d: Rc<dyn GDriverInterface> = d.clone();
    release_texture(Some(&dyn_d), 42);
    release_texture(None, 43);
    assert_eq!(*d.deleted.borrow(), [42]);
}

// --- setup_texture ----------------------------------------------------------------------------

/// A 32-bit software buffer of `w` x `h` whose pixel at (x, y) is `0xff00_0000 | (y << 8) | x`.
fn buffer(w: u32, h: u32, color_type: BufferColorType) -> Rc<dyn BufferInterface> {
    let b: Rc<dyn BufferInterface> = PixelBuffer::new();
    assert!(b.init(w, h, color_type));
    for y in 0..h {
        for x in 0..w {
            b.set_pixel(x, y, 0xff00_0000 | (y << 8) | x);
        }
    }
    b
}

fn argb32() -> BufferColorType {
    BufferColorType::new(9, 32)
}

/// The pixel at (x, y) of a texture upload whose rows are `stride` pixels apart.
fn texel(l: &Load, x: u32, y: u32) -> u32 {
    let at = ((y * l.stride + x) * 4) as usize;
    u32::from_le_bytes(l.texels[at..at + 4].try_into().unwrap())
}

/// Installs a buffer factory for the padded copy and counts the buffers it hands out.
fn install_factory(made: &Rc<Cell<u32>>) {
    let made = made.clone();
    set_rz_gs_create_buffer(Some(Rc::new(move || {
        made.set(made.get() + 1);
        Some(PixelBuffer::new() as Rc<dyn BufferInterface>)
    })));
}

/// A buffer that cannot be locked (never initialised) is accepted without touching the driver.
#[test]
fn unlockable_buffer_is_skipped() {
    let d = Driver::default();
    let b: Rc<dyn BufferInterface> = PixelBuffer::new();
    let mut tex = 7;
    assert!(setup_texture(&b, &d, &mut tex, false, None, None, None));
    assert_eq!(tex, 7);
    assert!(d.created.borrow().is_empty() && d.loads.borrow().is_empty());
}

/// A 32-bit power-of-two square goes straight to the driver: one texture of that side, format 3 / type 1, rows of
/// the buffer's width, every pixel uploaded; the reported size is the side and the buffer is unlocked afterwards.
#[test]
fn power_of_two_square_uploads_directly() {
    let d = Driver::default();
    let b = buffer(4, 4, argb32());
    let (mut tex, mut w, mut h) = (0, 0, 0);
    assert!(setup_texture(&b, &d, &mut tex, false, None, Some(&mut w), Some(&mut h)));
    assert_eq!((tex, w, h), (101, 4, 4));
    assert_eq!(*d.created.borrow(), [(1, 4, 4, 1, 2)]);
    let loads = d.loads.borrow();
    assert_eq!(loads.len(), 1);
    let l = &loads[0];
    assert_eq!((l.texture, l.width, l.height, l.format, l.data_type, l.stride), (101, 4, 4, 3, 1, 4));
    assert_eq!(l.texels.len(), 64);
    for (x, y) in [(0, 0), (3, 0), (0, 3), (2, 1), (3, 3)] {
        assert_eq!(texel(l, x, y), 0xff00_0000 | (y << 8) | x, "({x},{y})");
    }
    assert!(!b.is_locked());
}

/// Asking for mipmaps selects internal format 4 instead of 1.
#[test]
fn mipmaps_select_the_mipmapped_format() {
    let d = Driver::default();
    let mut tex = 0;
    assert!(setup_texture(&buffer(8, 8, argb32()), &d, &mut tex, true, None, None, None));
    assert_eq!(d.created.borrow()[0], (4, 8, 8, 1, 2));
}

/// A power-of-two square sub-rectangle uploads only that area: the texels start at its corner and rows keep the
/// whole buffer's width.
#[test]
fn square_sub_rectangle_uploads_from_its_corner() {
    let d = Driver::default();
    let b = buffer(4, 4, argb32());
    let mut tex = 0;
    let r = Rect { left: 1, top: 2, right: 3, bottom: 4 };
    assert!(setup_texture(&b, &d, &mut tex, false, Some(&r), None, None));
    assert_eq!(*d.created.borrow(), [(1, 2, 2, 1, 2)]);
    let l = &d.loads.borrow()[0];
    assert_eq!((l.width, l.height, l.stride), (2, 2, 4));
    assert_eq!(l.texels.len(), ((2 - 1) * 4 + 2) * 4, "the span covers exactly the rectangle's rows");
    assert_eq!(texel(l, 0, 0), 0xff00_0000 | (2 << 8) | 1);
    assert_eq!(texel(l, 1, 0), 0xff00_0000 | (2 << 8) | 2);
    assert_eq!(texel(l, 0, 1), 0xff00_0000 | (3 << 8) | 1);
    assert_eq!(texel(l, 1, 1), 0xff00_0000 | (3 << 8) | 2);
}

/// A buffer that is not a power-of-two square is copied into a zero-filled 32-bit square of the next power of two,
/// which is uploaded: the original pixels sit in the top-left corner and the padding is transparent black.
#[test]
fn other_sizes_are_padded_into_a_power_of_two_copy() {
    let made = Rc::new(Cell::new(0));
    install_factory(&made);
    let d = Driver::default();
    let b = buffer(3, 2, argb32());
    let (mut tex, mut w, mut h) = (0, 0, 0);
    assert!(setup_texture(&b, &d, &mut tex, false, None, Some(&mut w), Some(&mut h)));
    set_rz_gs_create_buffer(None);
    assert_eq!(made.get(), 1);
    assert_eq!((w, h), (4, 4));
    assert_eq!(*d.created.borrow(), [(1, 4, 4, 1, 2)]);
    let l = &d.loads.borrow()[0];
    assert_eq!((l.width, l.height, l.stride), (4, 4, 4));
    for y in 0..4 {
        for x in 0..4 {
            let want = if x < 3 && y < 2 { 0xff00_0000 | (y << 8) | x } else { 0 };
            assert_eq!(texel(l, x, y), want, "({x},{y})");
        }
    }
    assert!(!b.is_locked());
}

/// A non-square power-of-two buffer is padded to the square of its larger side.
#[test]
fn non_square_buffers_pad_to_the_larger_side() {
    let made = Rc::new(Cell::new(0));
    install_factory(&made);
    let d = Driver::default();
    let mut tex = 0;
    assert!(setup_texture(&buffer(8, 2, argb32()), &d, &mut tex, false, None, None, None));
    set_rz_gs_create_buffer(None);
    assert_eq!(*d.created.borrow(), [(1, 8, 8, 1, 2)]);
    let l = &d.loads.borrow()[0];
    assert_eq!(texel(l, 7, 1), 0xff00_0000 | (1 << 8) | 7);
    assert_eq!(texel(l, 7, 2), 0);
}

/// A rectangle is ignored on the copy path: the whole buffer is padded and uploaded.
#[test]
fn copy_path_ignores_the_rectangle() {
    let made = Rc::new(Cell::new(0));
    install_factory(&made);
    let d = Driver::default();
    let mut tex = 0;
    let r = Rect { left: 0, top: 0, right: 3, bottom: 1 };
    assert!(setup_texture(&buffer(3, 3, argb32()), &d, &mut tex, false, Some(&r), None, None));
    set_rz_gs_create_buffer(None);
    let l = &d.loads.borrow()[0];
    assert_eq!((l.width, l.height), (4, 4));
    assert_eq!(texel(l, 2, 2), 0xff00_0000 | (2 << 8) | 2, "rows below the rectangle are uploaded too");
}

/// When no copy buffer can be created the setup fails, nothing reaches the driver, and the source is unlocked.
#[test]
fn copy_path_fails_without_a_buffer_factory_result() {
    set_rz_gs_create_buffer(Some(Rc::new(|| None)));
    let d = Driver::default();
    let b = buffer(3, 3, argb32());
    let mut tex = 5;
    assert!(!setup_texture(&b, &d, &mut tex, false, None, None, None));
    set_rz_gs_create_buffer(None);
    assert_eq!(tex, 5);
    assert!(d.created.borrow().is_empty());
    assert!(!b.is_locked());
}
