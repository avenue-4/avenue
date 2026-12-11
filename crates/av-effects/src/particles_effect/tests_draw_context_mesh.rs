//! The mesh members of [`ParticlesDrawContext`] dispatch through the same draw-context routines as a direct call, and the driver logs from both paths are compared.
use super::*;
use crate::geometry_sourced_particles_effect::GSDrawAttributes;
use ::av_scene3d::draw_context::DrawContext;
use ::av_scene3d::material::Material as ResMaterial;
use ::av_scene3d::res_model::{ModelMesh as ResMesh, PrimitiveArray, PrimitiveData, VertexArray};
use graphic::simgl::driver::{GDCombiner, GDIndices, GDMode, GDriverInterface};
use std::sync::Arc;

thread_local! {
    /// Driver calls the stub driver received, one line each (name and arguments).
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
fn record(line: String) {
    LOG.with(|l| l.borrow_mut().push(line));
}
fn log_take() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut())).join("\n")
}

/// A driver that records the calls the draw context makes and ignores them otherwise.
struct StubDriver;
impl Object for StubDriver {}
impl GDriverInterface for StubDriver {
    fn draw_arrays(&self, mode: u32, first: i32, count: i32) {
        record(format!("drv.DrawArrays({mode},{first},{count})"));
    }
    unsafe fn interleaved_arrays(&self, format: u32, stride: i32, _data: *const u8) {
        record(format!("drv.InterleavedArrays({format},{stride})"));
    }
    fn load_matrix(&self, m: &[f32; 16]) {
        record(format!("drv.LoadMatrix({m:?})"));
    }
    fn color_multiplier(&self, r: f32, g: f32, b: f32) {
        record(format!("drv.ColorMultiplier({r},{g},{b})"));
    }
    fn draw_elements(&self, _prim: u32, _count: i32, _indices: GDIndices<'_>) {
        record("drv.draw_elements".to_string());
    }
    fn make_vertex_format(&self, _element_types: &[u32]) -> u32 {
        unreachable!("stub driver: make_vertex_format")
    }
    fn make_vertex_format_standard(&self, _format: u32) -> u32 {
        unreachable!("stub driver: make_vertex_format_standard")
    }
    fn vertex_format_stride(&self, _format: u32) -> i32 {
        unreachable!("stub driver: vertex_format_stride")
    }
    fn vertex_format_element_offset(&self, _format: u32, _element: u32, _index: u32) -> i32 {
        unreachable!("stub driver: vertex_format_element_offset")
    }
    fn vertex_format_num_elements(&self, _format: u32, _element: u32) -> i32 {
        unreachable!("stub driver: vertex_format_num_elements")
    }
    fn clear(&self, _mask: u32) {
        record("drv.clear".to_string());
    }
    fn clear_color(&self, _r: f32, _g: f32, _b: f32, _a: f32) {
        record("drv.clear_color".to_string());
    }
    fn clear_depth(&self, _depth: f64) {
        record("drv.clear_depth".to_string());
    }
    fn clear_stencil(&self, _stencil: i32) {
        record("drv.clear_stencil".to_string());
    }
    fn color_mask(&self, _enable: bool) {
        record("drv.color_mask".to_string());
    }
    fn depth_func(&self, _func: u32) {
        record("drv.depth_func".to_string());
    }
    fn depth_mask(&self, _enable: bool) {
        record("drv.depth_mask".to_string());
    }
    fn stencil_func(&self, _func: u32, _reference: i32, _mask: u32) {
        record("drv.stencil_func".to_string());
    }
    fn stencil_mask(&self, _mask: u32) {
        record("drv.stencil_mask".to_string());
    }
    fn stencil_op(&self, _fail: u32, _zfail: u32, _zpass: u32) {
        record("drv.stencil_op".to_string());
    }
    fn blend_func(&self, _src: u32, _dst: u32) {
        record("drv.blend_func".to_string());
    }
    fn alpha_func(&self, _func: u32, _reference: f32) {
        record("drv.alpha_func".to_string());
    }
    fn shade_model(&self, _model: u32) {
        record("drv.shade_model".to_string());
    }
    fn bind_texture(&self, _target: u32, _texture: u32) {
        record("drv.bind_texture".to_string());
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
        record("drv.tex_image_2d".to_string());
    }
    fn pixel_store(&self, _pname: u32, _alignment: i32) {
        record("drv.pixel_store".to_string());
    }
    fn tex_env_mode(&self, _target: u32, _pname: u32, _mode: u32) {
        record("drv.tex_env_mode".to_string());
    }
    fn tex_env_values(&self, _target: u32, _pname: u32, _values: &[f32]) {
        record("drv.tex_env_values".to_string());
    }
    fn tex_parameter(&self, _target: u32, _pname: u32, _setting: u32) {
        record("drv.tex_parameter".to_string());
    }
    fn set_texture(&self, _texture: u32, _stage: u32) {
        record("drv.set_texture".to_string());
    }
    fn get_texture(&self, _stage: u32) -> u32 {
        unreachable!("stub driver: get_texture")
    }
    fn create_texture(&self, _internal_format: u32, _width: u32, _height: u32, _levels: u32, _hints: u32) -> u32 {
        unreachable!("stub driver: create_texture")
    }
    fn load_texture_level(
        &self,
        _texture: u32,
        _level: u32,
        _x: u32,
        _y: u32,
        _width: u32,
        _height: u32,
        _format: u32,
        _data_type: u32,
        _stride: u32,
        _pixels: &[u8],
    ) -> bool {
        unreachable!("stub driver: load_texture_level")
    }
    fn set_combiner(&self, _combiner: &GDCombiner, _stage: u32) {
        record("drv.set_combiner".to_string());
    }
    fn fog_mode(&self, _pname: u32, _mode: u32) {
        record("drv.fog_mode".to_string());
    }
    fn fog_values(&self, _pname: u32, _values: &[f32]) {
        record("drv.fog_values".to_string());
    }
    fn alpha_multiplier(&self, _a: f32) {
        record("drv.alpha_multiplier".to_string());
    }
    fn enable_vertex_colors(&self, _color: bool, _alpha: bool) {
        record("drv.enable_vertex_colors".to_string());
    }
    fn gen_textures(&self, _out: &mut [u32]) {
        record("drv.gen_textures".to_string());
    }
    fn delete_textures(&self, _textures: &[u32]) {
        record("drv.delete_textures".to_string());
    }
    fn is_texture(&self, _texture: u32) -> bool {
        unreachable!("stub driver: is_texture")
    }
    fn prioritize_textures(&self, _textures: &[u32], _priorities: &[f32]) {
        record("drv.prioritize_textures".to_string());
    }
    fn are_textures_resident(&self, _textures: &[u32], _resident: &mut [bool]) -> bool {
        unreachable!("stub driver: are_textures_resident")
    }
    fn matrix_mode(&self, _target: u32) {
        record("drv.matrix_mode".to_string());
    }
    fn load_identity(&self) {
        record("drv.load_identity".to_string());
    }
    fn flush(&self) {
        record("drv.flush".to_string());
    }
    fn enable(&self, _state: u32) {
        record("drv.enable".to_string());
    }
    fn disable(&self, _state: u32) {
        record("drv.disable".to_string());
    }
    fn is_enabled(&self, _state: u32) -> bool {
        unreachable!("stub driver: is_enabled")
    }
    fn get_boolean(&self, _pname: u32) -> Option<bool> {
        unreachable!("stub driver: get_boolean")
    }
    fn get_integer(&self, _pname: u32) -> Option<i32> {
        unreachable!("stub driver: get_integer")
    }
    fn get_float(&self, _pname: u32) -> Option<f32> {
        unreachable!("stub driver: get_float")
    }
    fn get_error(&self) -> u32 {
        unreachable!("stub driver: get_error")
    }
    fn tex_stage(&self, _stage: u32) {
        record("drv.tex_stage".to_string());
    }
    fn tex_stage_coord(&self, _source: u32) {
        record("drv.tex_stage_coord".to_string());
    }
    fn tex_stage_matrix(&self, _m: Option<&[f32; 16]>, _a: u32, _b: u32, _flags: u32) {
        record("drv.tex_stage_matrix".to_string());
    }
    fn tex_stage_combine_mode(&self, _pname: u32, _mode: u32) {
        record("drv.tex_stage_combine_mode".to_string());
    }
    fn tex_stage_combine_source(&self, _pname: u32, _source: u32) {
        record("drv.tex_stage_combine_source".to_string());
    }
    fn tex_stage_combine_operand(&self, _pname: u32, _operand: u32) {
        record("drv.tex_stage_combine_operand".to_string());
    }
    fn tex_stage_combine_scale(&self, _pname: u32, _scale: u32) {
        record("drv.tex_stage_combine_scale".to_string());
    }
    fn count_video_modes(&self) -> u32 {
        unreachable!("stub driver: count_video_modes")
    }
    fn get_video_mode_info(&self, _index: u32) -> Option<GDMode> {
        unreachable!("stub driver: get_video_mode_info")
    }
    fn get_current_video_mode_info(&self) -> Option<GDMode> {
        unreachable!("stub driver: get_current_video_mode_info")
    }
    fn set_video_mode(&self, _mode: i32, _window: *mut std::ffi::c_void, _windowed: bool, _flip: bool) -> bool {
        unreachable!("stub driver: set_video_mode")
    }
    fn polygon_offset(&self, _offset: u32) {
        record("drv.polygon_offset".to_string());
    }
    fn set_viewport_full(&self) {
        record("drv.set_viewport_full".to_string());
    }
    fn set_viewport(&self, _x: u32, _y: u32, _width: u32, _height: u32) {
        record("drv.set_viewport".to_string());
    }
    fn get_viewport(&self) -> framework::math::Rect {
        unreachable!("stub driver: get_viewport")
    }
    fn get_gz_clsid(&self) -> u32 {
        unreachable!("stub driver: get_gz_clsid")
    }
    fn init(&self) -> bool {
        unreachable!("stub driver: init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("stub driver: shutdown")
    }
    fn is_device_ready(&self) -> bool {
        unreachable!("stub driver: is_device_ready")
    }
}

/// Render properties with every flag off.
struct StubRenderProperties;
impl Object for StubRenderProperties {}
impl FakeRenderPropertiesInterface for StubRenderProperties {
    fn bool_value(&self, _id: u32) -> bool {
        false
    }
}

fn ctx() -> DrawContext {
    let c = DrawContext::new();
    *c.driver.borrow_mut() = Some(Rc::new(StubDriver) as Rc<dyn GDriverInterface>);
    *c.render_properties.borrow_mut() = Some(Rc::new(StubRenderProperties) as Rc<dyn RenderPropertiesInterface>);
    // Setting the transform-dirty flag: SetModelTransform keeps the model transform and does not
    // use the camera view transform.
    c.xform_dirty.set(1);
    // Sizes the texture stages to two, for a driver that reports fewer than two.
    c.num_stages.set(2);
    c.stages.borrow_mut().resize_with(2, ::av_scene3d::draw_context::StageInfo::new);
    c
}

#[test]
fn set_model_transform_forwards_to_the_context() {
    let t = Transform { trans_scale: [4.0, -2.0, 0.5, 2.0], ..Default::default() };
    let a = ctx();
    log_take();
    <DrawContext as ParticlesDrawContext>::set_model_transform(&a, &t);
    let via_trait = log_take();
    let b = ctx();
    log_take();
    b.set_model_transform(&t);
    let direct = log_take();
    assert!(via_trait.contains("drv.LoadMatrix("), "{via_trait}");
    assert_eq!(via_trait, direct);
    assert_eq!(a.xform_dirty.get(), 0);
}

#[test]
fn set_render_state_material_forwards_the_attribute_words() {
    let m = ResMaterial::default();
    for f4 in [[1.0f32; 4], [1.0, 1.0, 1.0, 0.5]] {
        for f0 in [0u16, 8, 0x10, 0x22] {
            let mut attrs = GSDrawAttributes { flags: f0, color: f4 };
            let a = ctx();
            log_take();
            <DrawContext as ParticlesDrawContext>::set_render_state_material(&a, &m, &mut attrs);
            let via_trait = log_take();
            let b = ctx();
            log_take();
            b.set_render_state_material(&m, &attrs.words());
            let direct = log_take();
            assert_eq!(via_trait, direct, "f0={f0:#x} f4={f4:?}");
            assert_ne!(via_trait, "");
            // Bit 3: the colour fade by the alpha (the alpha value stored in the attributes).
            assert_eq!(via_trait.contains("drv.ColorMultiplier("), f0 & 8 != 0, "{via_trait}");
            // SetRenderState only reads the attributes.
            assert_eq!(attrs, GSDrawAttributes { flags: f0, color: f4 });
        }
    }
}

#[test]
fn render_mesh_forwards_the_mesh_arrays() {
    let va = Arc::new(VertexArray {
        format: 2,
        stride: 20,
        count: 3,
        data: vec![0; 60],
        bbox: ::av_scene3d::res_model::BoundingBox::EMPTY,
    });
    let pa = Arc::new(PrimitiveArray { prims: vec![PrimitiveData { prim_type: 4, first: 0, count: 3 }] });
    let m = ModelMesh {
        vertices: Arc::into_raw(va.clone()) as *mut c_void,
        indices: std::ptr::null_mut(),
        primitives: Arc::into_raw(pa.clone()) as *mut c_void,
    };
    let a = ctx();
    log_take();
    <DrawContext as ParticlesDrawContext>::render_mesh(&a, &m);
    let via_trait = log_take();
    let b = ctx();
    log_take();
    b.render_mesh(&ResMesh { vertices: Some(va.clone()), indices: None, prims: Some(pa.clone()) });
    let direct = log_take();
    assert!(via_trait.contains("drv.InterleavedArrays(") && via_trait.contains("drv.DrawArrays("), "{via_trait}");
    assert_eq!(via_trait, direct);
    // SAFETY: the two `into_raw` above, released once each.
    unsafe { drop(Arc::from_raw(m.vertices as *const VertexArray)) };
    // SAFETY: as above, for the primitive array.
    unsafe { drop(Arc::from_raw(m.primitives as *const PrimitiveArray)) };
    assert_eq!(Arc::strong_count(&va), 1);
    assert_eq!(Arc::strong_count(&pa), 1);
}
