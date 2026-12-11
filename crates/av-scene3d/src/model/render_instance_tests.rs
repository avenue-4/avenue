//! The model-instance draw path (`ModelInstanceInterface::draw` into `render_model_instance`) is the hottest
//! per-instance path of the dynamic view and of model-based particle effects. These tests pin its driver output
//! call for call against a plain per-mesh walk, and pin the two costs it must not pay per mesh: a render-property
//! read for the second-stage setting, and a reference-count round trip on each mesh array.

use super::*;
use crate::res_com::{ModelInstanceAnimatedCom, ModelInstanceCom};
use crate::res_model::{IndexArray, ModelData, PrimitiveArray, PrimitiveData, VertexArray};
use crate::texture_binding::TextureBindingRef;
use av_iface::{
    FakeRenderPropertiesInterface, MeshAndMaterialInterface, ModelInstanceInterface, RenderPropertiesInterface,
};
use framework::Object;
use graphic::simgl::driver::{GDCombiner, GDIndices, GDMode, GDriverInterface};
use graphic::simgl_help::vertex_format::pack_standard_vertex_format;
use std::cell::{Cell, RefCell};
use std::sync::Arc;

thread_local! {
    /// Every driver call, one line each with its arguments.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The vertex array whose strong count `interleaved_arrays` samples (see [`COUNTS`]).
    static WATCH: RefCell<Option<Arc<VertexArray>>> = const { RefCell::new(None) };
    /// The watched array's strong count at each `interleaved_arrays` call that draws it.
    static COUNTS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

fn record(line: String) {
    LOG.with(|l| l.borrow_mut().push(line));
}

fn log_take() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// A driver that records every call with its arguments, including the vertex pointer and the index data.
struct RecDriver;
impl Object for RecDriver {}
impl GDriverInterface for RecDriver {
    fn draw_arrays(&self, prim: u32, first: i32, count: i32) {
        record(format!("DrawArrays({prim},{first},{count})"));
    }
    fn draw_elements(&self, prim: u32, count: i32, indices: GDIndices<'_>) {
        record(format!("DrawElements({prim},{count},{indices:?})"));
    }
    unsafe fn interleaved_arrays(&self, format: u32, stride: i32, vertices: *const u8) {
        record(format!("InterleavedArrays({format},{stride},{:#x})", vertices as usize));
        WATCH.with(|w| {
            if let Some(va) = w.borrow().as_ref()
                && std::ptr::eq(va.data.as_ptr(), vertices)
            {
                COUNTS.with(|c| c.borrow_mut().push(Arc::strong_count(va)));
            }
        });
    }
    fn make_vertex_format(&self, element_types: &[u32]) -> u32 {
        record(format!("MakeVertexFormat({element_types:?})"));
        0
    }
    fn make_vertex_format_standard(&self, format: u32) -> u32 {
        record(format!("MakeVertexFormatStandard({format})"));
        format
    }
    fn vertex_format_stride(&self, format: u32) -> i32 {
        record(format!("VertexFormatStride({format})"));
        0
    }
    fn vertex_format_element_offset(&self, format: u32, element: u32, index: u32) -> i32 {
        record(format!("VertexFormatElementOffset({format},{element},{index})"));
        0
    }
    fn vertex_format_num_elements(&self, format: u32, element: u32) -> i32 {
        record(format!("VertexFormatNumElements({format},{element})"));
        0
    }
    fn clear(&self, mask: u32) {
        record(format!("Clear({mask})"));
    }
    fn clear_color(&self, r: f32, g: f32, b: f32, a: f32) {
        record(format!("ClearColor({r},{g},{b},{a})"));
    }
    fn clear_depth(&self, depth: f64) {
        record(format!("ClearDepth({depth})"));
    }
    fn clear_stencil(&self, stencil: i32) {
        record(format!("ClearStencil({stencil})"));
    }
    fn color_mask(&self, enable: bool) {
        record(format!("ColorMask({enable})"));
    }
    fn depth_func(&self, func: u32) {
        record(format!("DepthFunc({func})"));
    }
    fn depth_mask(&self, enable: bool) {
        record(format!("DepthMask({enable})"));
    }
    fn stencil_func(&self, func: u32, reference: i32, mask: u32) {
        record(format!("StencilFunc({func},{reference},{mask})"));
    }
    fn stencil_mask(&self, mask: u32) {
        record(format!("StencilMask({mask})"));
    }
    fn stencil_op(&self, fail: u32, zfail: u32, zpass: u32) {
        record(format!("StencilOp({fail},{zfail},{zpass})"));
    }
    fn blend_func(&self, src: u32, dst: u32) {
        record(format!("BlendFunc({src},{dst})"));
    }
    fn alpha_func(&self, func: u32, reference: f32) {
        record(format!("AlphaFunc({func},{reference})"));
    }
    fn shade_model(&self, model: u32) {
        record(format!("ShadeModel({model})"));
    }
    fn bind_texture(&self, target: u32, texture: u32) {
        record(format!("BindTexture({target},{texture})"));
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
        record(format!(
            "TexImage2D({target},{level},{internal_format},{width},{height},{border},{format},{data_type},{:?})",
            pixels.map(<[u8]>::len)
        ));
    }
    fn pixel_store(&self, pixel_param: u32, value: i32) {
        record(format!("PixelStore({pixel_param},{value})"));
    }
    fn tex_env_mode(&self, target: u32, env_param: u32, mode: u32) {
        record(format!("TexEnvMode({target},{env_param},{mode})"));
    }
    fn tex_env_values(&self, target: u32, env_param: u32, values: &[f32]) {
        record(format!("TexEnvValues({target},{env_param},{values:?})"));
    }
    fn tex_parameter(&self, target: u32, param_name: u32, param_value: u32) {
        record(format!("TexParameter({target},{param_name},{param_value})"));
    }
    fn set_texture(&self, texture: u32, stage: u32) {
        record(format!("SetTexture({texture},{stage})"));
    }
    fn get_texture(&self, stage: u32) -> u32 {
        record(format!("GetTexture({stage})"));
        0
    }
    fn create_texture(&self, internal_format: u32, width: u32, height: u32, levels: u32, hints: u32) -> u32 {
        record(format!("CreateTexture({internal_format},{width},{height},{levels},{hints})"));
        0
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
        record(format!(
            "LoadTextureLevel({texture},{level},{x},{y},{width},{height},{format},{data_type},{stride},{})",
            texels.len()
        ));
        true
    }
    fn set_combiner(&self, combiner: &GDCombiner, stage: u32) {
        record(format!("SetCombiner({combiner:?},{stage})"));
    }
    fn fog_mode(&self, fog_param: u32, mode: u32) {
        record(format!("FogMode({fog_param},{mode})"));
    }
    fn fog_values(&self, fog_param: u32, values: &[f32]) {
        record(format!("FogValues({fog_param},{values:?})"));
    }
    fn color_multiplier(&self, r: f32, g: f32, b: f32) {
        record(format!("ColorMultiplier({r},{g},{b})"));
    }
    fn alpha_multiplier(&self, a: f32) {
        record(format!("AlphaMultiplier({a})"));
    }
    fn enable_vertex_colors(&self, color: bool, alpha: bool) {
        record(format!("EnableVertexColors({color},{alpha})"));
    }
    fn gen_textures(&self, out: &mut [u32]) {
        record(format!("GenTextures({})", out.len()));
    }
    fn delete_textures(&self, textures: &[u32]) {
        record(format!("DeleteTextures({textures:?})"));
    }
    fn is_texture(&self, texture: u32) -> bool {
        record(format!("IsTexture({texture})"));
        false
    }
    fn prioritize_textures(&self, textures: &[u32], priorities: &[f32]) {
        record(format!("PrioritizeTextures({textures:?},{priorities:?})"));
    }
    fn are_textures_resident(&self, textures: &[u32], _resident: &mut [bool]) -> bool {
        record(format!("AreTexturesResident({textures:?})"));
        false
    }
    fn matrix_mode(&self, target: u32) {
        record(format!("MatrixMode({target})"));
    }
    fn load_matrix(&self, m: &[f32; 16]) {
        record(format!("LoadMatrix({m:?})"));
    }
    fn load_identity(&self) {
        record("LoadIdentity".to_string());
    }
    fn flush(&self) {
        record("Flush".to_string());
    }
    fn enable(&self, state: u32) {
        record(format!("Enable({state})"));
    }
    fn disable(&self, state: u32) {
        record(format!("Disable({state})"));
    }
    fn is_enabled(&self, state: u32) -> bool {
        record(format!("IsEnabled({state})"));
        false
    }
    fn get_boolean(&self, pname: u32) -> Option<bool> {
        record(format!("GetBoolean({pname})"));
        None
    }
    fn get_integer(&self, pname: u32) -> Option<i32> {
        record(format!("GetInteger({pname})"));
        None
    }
    fn get_float(&self, pname: u32) -> Option<f32> {
        record(format!("GetFloat({pname})"));
        None
    }
    fn get_error(&self) -> u32 {
        record("GetError".to_string());
        0
    }
    fn tex_stage(&self, stage: u32) {
        record(format!("TexStage({stage})"));
    }
    fn tex_stage_coord(&self, source: u32) {
        record(format!("TexStageCoord({source})"));
    }
    fn tex_stage_matrix(&self, m: Option<&[f32; 16]>, a: u32, b: u32, flags: u32) {
        record(format!("TexStageMatrix({m:?},{a},{b},{flags})"));
    }
    fn tex_stage_combine_mode(&self, env_param: u32, mode: u32) {
        record(format!("TexStageCombineMode({env_param},{mode})"));
    }
    fn tex_stage_combine_source(&self, env_param: u32, source: u32) {
        record(format!("TexStageCombineSource({env_param},{source})"));
    }
    fn tex_stage_combine_operand(&self, env_param: u32, operand: u32) {
        record(format!("TexStageCombineOperand({env_param},{operand})"));
    }
    fn tex_stage_combine_scale(&self, env_param: u32, scale: u32) {
        record(format!("TexStageCombineScale({env_param},{scale})"));
    }
    fn count_video_modes(&self) -> u32 {
        unreachable!("not used by the instance draw")
    }
    fn get_video_mode_info(&self, _index: u32) -> Option<GDMode> {
        unreachable!("not used by the instance draw")
    }
    fn get_current_video_mode_info(&self) -> Option<GDMode> {
        unreachable!("not used by the instance draw")
    }
    fn set_video_mode(&self, _mode: i32, _window: *mut std::ffi::c_void, _windowed: bool, _flip: bool) -> bool {
        unreachable!("not used by the instance draw")
    }
    fn polygon_offset(&self, offset: u32) {
        record(format!("PolygonOffset({offset})"));
    }
    fn set_viewport_full(&self) {
        record("SetViewportFull".to_string());
    }
    fn set_viewport(&self, x: u32, y: u32, width: u32, height: u32) {
        record(format!("SetViewport({x},{y},{width},{height})"));
    }
    fn get_viewport(&self) -> framework::math::Rect {
        unreachable!("not used by the instance draw")
    }
    fn get_gz_clsid(&self) -> u32 {
        unreachable!("not used by the instance draw")
    }
    fn init(&self) -> bool {
        unreachable!("not used by the instance draw")
    }
    fn shutdown(&self) -> bool {
        unreachable!("not used by the instance draw")
    }
    fn is_device_ready(&self) -> bool {
        unreachable!("not used by the instance draw")
    }
}

/// Render properties with every flag off except the second-stage one (index 11), which the test sets, and with
/// a count of how often that flag is read.
#[derive(Default)]
struct RecProps {
    second_stage: Cell<bool>,
    second_stage_reads: Cell<u32>,
}
impl Object for RecProps {}
impl FakeRenderPropertiesInterface for RecProps {
    fn bool_value(&self, id: u32) -> bool {
        if id == 11 {
            self.second_stage_reads.set(self.second_stage_reads.get() + 1);
            return self.second_stage.get();
        }
        false
    }
}

/// A draw context over the recording driver and properties, set up so `set_model_transform` loads the model
/// transform as given and both texture stages exist.
fn draw_context(props: &Rc<RecProps>) -> crate::draw_context::DrawContext {
    let c = crate::draw_context::DrawContext::new();
    *c.driver.borrow_mut() = Some(Rc::new(RecDriver) as Rc<dyn GDriverInterface>);
    *c.render_properties.borrow_mut() = Some(props.clone() as Rc<dyn RenderPropertiesInterface>);
    c.xform_dirty.set(1);
    c.num_stages.set(2);
    c.stages.borrow_mut().resize_with(2, crate::draw_context::StageInfo::new);
    c.shade.set([0.75, 0.5, 0.25]);
    c
}

/// One triangle's vertices (format 2, stride 20).
fn vertices() -> Arc<VertexArray> {
    Arc::new(VertexArray {
        format: pack_standard_vertex_format(2),
        stride: 20,
        count: 3,
        data: (0..60).collect(),
        bbox: crate::res_model::BoundingBox::EMPTY,
    })
}

fn prims(p: &[(u32, u32, u32)]) -> Arc<PrimitiveArray> {
    Arc::new(PrimitiveArray {
        prims: p.iter().map(|&(prim_type, first, count)| PrimitiveData { prim_type, first, count }).collect(),
    })
}

fn layer(texture: u32, env: u8, transform: bool) -> crate::material::MaterialLayer {
    crate::material::MaterialLayer {
        texture_id: texture,
        binding: Some(TextureBindingRef::standalone(vec![texture, texture + 1])),
        bytes: [1, 2, 1, 0],
        b14: env,
        b15: 0,
        b16: u8::from(transform),
        scale: 4.0,
    }
}

fn material(flags: u16, layers: &[crate::material::MaterialLayer]) -> Material {
    let mut m = Material { valid: 1, flags, b6: 3, b7: 2, b8: 128, b9: 4, ba: 5, ..Material::default() };
    m.layer_count = u8::try_from(layers.len()).unwrap();
    for (dst, src) in m.layers.iter_mut().zip(layers) {
        *dst = src.clone();
    }
    m
}

/// Four meshes: indexed with two primitives, one of which leaves the index array; non-indexed; indexed naming a
/// missing vertex; and one with no vertices. Their materials: one textured layer with a texture transform; two
/// textured layers (the second-stage case); untextured two layers; and no layer at all.
fn frame(va: &Arc<VertexArray>, second_material_layers: usize) -> ModelData {
    let indexed = |i: Vec<u16>| Some(Arc::new(IndexArray { indices: i }));
    let meshes = vec![
        crate::res_model::ModelMesh {
            vertices: Some(va.clone()),
            indices: indexed(vec![0, 1, 2, 2, 1, 0]),
            prims: Some(prims(&[(4, 0, 3), (4, 3, 3), (4, 5, 3)])),
        },
        crate::res_model::ModelMesh { vertices: Some(va.clone()), indices: None, prims: Some(prims(&[(5, 0, 3)])) },
        crate::res_model::ModelMesh {
            vertices: Some(va.clone()),
            indices: indexed(vec![0, 1, 7]),
            prims: Some(prims(&[(4, 0, 3), (4, 0, 2)])),
        },
        crate::res_model::ModelMesh { vertices: None, indices: None, prims: Some(prims(&[(4, 0, 3)])) },
    ];
    let two = [layer(30, 1, false), layer(40, 4, true)];
    let materials = vec![
        material(0x1a3, &[layer(10, 1, true)]),
        material(0x1b0, &two[..second_material_layers]),
        material(0x180, &[layer(50, 1, false), layer(60, 2, false)]),
        material(0x180, &[]),
    ];
    ModelData { meshes, materials }
}

/// An animated instance on `data`, placed and scaled so the model transform is not the identity.
fn animated(data: ModelData) -> Rc<ModelInstanceAnimatedCom> {
    let anim = crate::animated_model::ModelInstanceAnimated::new();
    {
        let mut b = anim.base.borrow_mut();
        b.data = data;
        b.transform.trans = [12.0, -3.5, 7.25];
        b.transform.scale = 2.0;
        b.draw_attributes = [0x0000_0300, 0.5f32.to_bits(), 0.25f32.to_bits(), 1.0f32.to_bits(), 0.75f32.to_bits()];
    }
    ModelInstanceAnimatedCom::new(anim, None)
}

/// The per-mesh walk the draw path must match call for call: for each mesh, the material state (highlight or
/// normal), the mesh, and for a two-layer material without the native second stage the emulated second stage and
/// the mesh again; the shade is restored and the alpha multiplier reset at the end. This is the walk exactly as
/// written before the hot-path work, with a fresh reference on each array and the property read for each mesh.
fn reference_walk(
    dc: &crate::draw_context::DrawContext,
    inst: &Rc<dyn ModelInstanceInterface>,
    mm: &Rc<dyn MeshAndMaterialInterface>,
    attrs: &mut [u32; 5],
    highlight: bool,
) {
    let count = mm.mesh_count();
    let row = |x, y, z| av_iface::Vector3 { x, y, z };
    let mut t = av_iface::Transform {
        generation: 0,
        flags: 0,
        rot: av_iface::Matrix3 { rows: [row(1.0, 0.0, 0.0), row(0.0, 1.0, 0.0), row(0.0, 0.0, 1.0)] },
        trans_scale: [0.0, 0.0, 0.0, 1.0],
    };
    inst.get_transform(&mut t);
    dc.set_model_transform(&t);
    let c = |k: usize| f32::from_bits(attrs[k]);
    if !highlight && attrs[0] & 4 == 0 {
        let color = av_iface::Vector3 { x: c(1), y: c(2), z: c(3) };
        dc.set_model_shade(Some(inst), Some(&color));
    } else {
        dc.drv_().color_multiplier(c(1), c(2), c(3));
        dc.shade_set.set(1);
    }
    let mut i = 0i32;
    while i != count {
        let mat = crate::draw_context::res_material_of(mm.material_mut(i.cast_unsigned()));
        let mesh = crate::draw_context::res_mesh_of(mm.mesh_mut(i.cast_unsigned()));
        if highlight {
            dc.set_render_state_highlight_material(mat, attrs);
        } else {
            dc.set_render_state_material(mat, attrs);
        }
        dc.render_mesh(&mesh);
        if !dc.bool_prop(11) && mat.layer_count == 2 {
            dc.set_emulated_second_stage_render_state();
            dc.render_mesh(&mesh);
        }
        i += 1;
    }
    if dc.shade_set.get() != 0 {
        let s = dc.shade.get();
        dc.drv_().color_multiplier(s[0], s[1], s[2]);
        dc.shade_set.set(0);
    }
    dc.drv_().alpha_multiplier(1.0);
}

/// Draws `com` twice from identical fresh contexts, once through `ModelInstanceInterface::draw` and once through
/// [`reference_walk`], and returns both driver logs.
fn both_logs(com: &Rc<ModelInstanceAnimatedCom>, second_stage: bool, highlight: bool) -> (Vec<String>, Vec<String>) {
    let props = Rc::new(RecProps::default());
    props.second_stage.set(second_stage);
    let inst = com.clone() as Rc<dyn ModelInstanceInterface>;
    let mm = com.clone() as Rc<dyn MeshAndMaterialInterface>;
    log_take();
    let dc = draw_context(&props);
    assert!(inst.draw(&dc, highlight));
    let fast = log_take();
    let dc = draw_context(&props);
    let mut attrs = inst.get_draw_attributes();
    reference_walk(&dc, &inst, &mm, &mut attrs, highlight);
    let slow = log_take();
    (fast, slow)
}

/// The instance draw issues exactly the driver calls of the per-mesh walk (same matrices, textures, state,
/// vertex pointers, index data and order), for normal and highlighted draws, with the native second stage on and
/// off, and with the second material on one or two layers.
#[test]
fn instance_draw_matches_the_per_mesh_walk_call_for_call() {
    let va = vertices();
    for layers in [1, 2] {
        let com = animated(frame(&va, layers));
        for second_stage in [false, true] {
            for highlight in [false, true] {
                let (fast, slow) = both_logs(&com, second_stage, highlight);
                assert!(fast.iter().any(|l| l.starts_with("DrawElements(")), "{fast:#?}");
                assert!(fast.iter().any(|l| l.starts_with("DrawArrays(")), "{fast:#?}");
                assert!(fast.iter().any(|l| l.starts_with("LoadMatrix(")), "{fast:#?}");
                assert_eq!(fast, slow, "layers {layers}, second stage {second_stage}, highlight {highlight}");
            }
        }
    }
}

/// The plain (non-animated) instance draws through the same path and matches the per-mesh walk too.
#[test]
fn plain_instance_draw_matches_the_per_mesh_walk() {
    let va = vertices();
    let mut inst = ModelInstance::with_data(frame(&va, 2));
    inst.draw_attributes[0] = 0x10;
    let com = ModelInstanceCom::new(inst, None);
    let props = Rc::new(RecProps::default());
    let i = com.clone() as Rc<dyn ModelInstanceInterface>;
    let mm = com.clone() as Rc<dyn MeshAndMaterialInterface>;
    log_take();
    assert!(i.draw(&draw_context(&props), false));
    let fast = log_take();
    let mut attrs = i.get_draw_attributes();
    reference_walk(&draw_context(&props), &i, &mm, &mut attrs, false);
    assert_eq!(fast, log_take());
}

/// How often a draw of `com` reads the second-stage property: through `ModelInstanceInterface::draw`, and through
/// [`reference_walk`] (which reads it once per mesh). The render-state helpers read it too, equally on both paths.
fn second_stage_reads(com: &Rc<ModelInstanceAnimatedCom>) -> (u32, u32) {
    let inst = com.clone() as Rc<dyn ModelInstanceInterface>;
    let mm = com.clone() as Rc<dyn MeshAndMaterialInterface>;
    let props = Rc::new(RecProps::default());
    assert!(inst.draw(&draw_context(&props), false));
    let fast = props.second_stage_reads.get();
    let props = Rc::new(RecProps::default());
    let mut attrs = inst.get_draw_attributes();
    reference_walk(&draw_context(&props), &inst, &mm, &mut attrs, false);
    log_take();
    (fast, props.second_stage_reads.get())
}

/// The second-stage setting is a render property; the mesh walk reads it at most once per instance, and only
/// when a two-layer material needs it, instead of once per mesh.
#[test]
fn second_stage_property_is_read_once_per_instance_not_per_mesh() {
    let va = vertices();
    let (fast, per_mesh) = second_stage_reads(&animated(frame(&va, 2)));
    assert_eq!(per_mesh - fast, 4 - 1, "four meshes, two two-layer materials: one read instead of four");

    let mut data = frame(&va, 1);
    data.materials[2].layer_count = 1;
    let (fast, per_mesh) = second_stage_reads(&animated(data));
    assert_eq!(per_mesh - fast, 4, "no two-layer material: no read instead of four");
}

/// Drawing a mesh borrows its arrays from the instance's mesh slots: the vertex array's reference count during
/// the driver call is the count it has outside the draw (no clone and release per mesh draw).
#[test]
fn mesh_arrays_are_borrowed_not_reference_counted_per_draw() {
    let va = vertices();
    let com = animated(frame(&va, 2));
    WATCH.with(|w| *w.borrow_mut() = Some(va.clone()));
    let at_rest = Arc::strong_count(&va);
    COUNTS.with(|c| c.borrow_mut().clear());
    assert!(ModelInstanceInterface::draw(&*com, &draw_context(&Rc::new(RecProps::default())), false));
    let counts = COUNTS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    WATCH.with(|w| *w.borrow_mut() = None);
    log_take();
    assert!(counts.len() >= 3, "every mesh with vertices binds them: {counts:?}");
    assert!(counts.iter().all(|&n| n == at_rest), "count at rest {at_rest}, during the draws {counts:?}");
    assert_eq!(Arc::strong_count(&va), at_rest - 1, "only the watch handle was dropped");
}
