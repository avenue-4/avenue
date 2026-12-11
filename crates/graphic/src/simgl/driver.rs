//! GDriverInterface — the `SimGL` driver interface.
//!
//! Method order is the GDriverInterface vtable of `nSGLDX7::cGDriver` (dumped from
//! __`ZTVN7nSGLDX78cGDriverE`: the "non-virtual thunk" block that follows the
//! GDriverLightingExtension part). Enum parameters stay plain `u32`,
//! as in the original; the values that are known are in the `gd` module,
//! each next to the table it was read from.
//!
//! In the original the implementation is `nSGLDX7::cGDriver` (Direct3D 7,
//! which the Mac port emulates on OpenGL). Here it is the wgpu backend in
//! `crate::wgpu_driver`.

use std::rc::Rc;

use framework::Object;

use crate::buffer::BufferInterface;

/// Values of the eGD* enums.
pub mod gd {
    /// eGDPrimType — index into vLookupPrimitiveType
    /// `{4, 5, 6, 1, 2, 3, 4, 4}` (D3DPRIMITIVETYPE); strips, fans, quads and
    /// quad strips are turned into indexed triangle lists by the driver.
    pub mod prim {
        pub const TRIANGLES: u32 = 0;
        pub const TRIANGLE_STRIP: u32 = 1;
        pub const TRIANGLE_FAN: u32 = 2;
        pub const POINTS: u32 = 3;
        pub const LINES: u32 = 4;
        pub const LINE_STRIP: u32 = 5;
        pub const QUADS: u32 = 6;
        pub const QUAD_STRIP: u32 = 7;
    }

    /// eGDBlend — index into vLookupBlendMode `{1..=11}` (D3DBLEND_*).
    pub mod blend {
        pub const ZERO: u32 = 0;
        pub const ONE: u32 = 1;
        pub const SRC_COLOR: u32 = 2;
        pub const INV_SRC_COLOR: u32 = 3;
        pub const SRC_ALPHA: u32 = 4;
        pub const INV_SRC_ALPHA: u32 = 5;
        pub const DEST_ALPHA: u32 = 6;
        pub const INV_DEST_ALPHA: u32 = 7;
        pub const DEST_COLOR: u32 = 8;
        pub const INV_DEST_COLOR: u32 = 9;
        pub const SRC_ALPHA_SAT: u32 = 10;
    }

    /// eGDTestFunc — index into vLookupCompareFunction `{1..=8}` (D3DCMP_*).
    pub mod test {
        pub const NEVER: u32 = 0;
        pub const LESS: u32 = 1;
        pub const EQUAL: u32 = 2;
        pub const LEQUAL: u32 = 3;
        pub const GREATER: u32 = 4;
        pub const NOT_EQUAL: u32 = 5;
        pub const GEQUAL: u32 = 6;
        pub const ALWAYS: u32 = 7;
    }

    /// eGDShade — index into vLookupShadeModel `{1, 2}`.
    pub mod shade {
        pub const FLAT: u32 = 0;
        pub const SMOOTH: u32 = 1;
    }

    /// eGDMatrixTarget — `cGDriver::LoadMatrix`: 0 → SetTransform(1 =
    /// `D3DTRANSFORMSTATE_WORLD`), 1 → SetTransform(3 = PROJECTION); other
    /// values are ignored.
    pub mod matrix {
        pub const MODELVIEW: u32 = 0;
        pub const PROJECTION: u32 = 1;
    }
}

/// Index data for `DrawElements` (eGDType + pointer in the original).
#[derive(Clone, Copy, Debug)]
pub enum GDIndices<'a> {
    U8(&'a [u8]),
    U16(&'a [u16]),
    U32(&'a [u32]),
}

/// sGDMode (`GetVideoModeInfo` copies 52 bytes). Offsets in comments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GDMode {
    /// 0x00: mode index (-1 = none, as `cGDriver::SetVideoMode` keeps it).
    pub index: i32,
    /// 0x04, 0x08, 0x0c.
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// 0x10..0x1c: copied as a block into the screen pixel format.
    pub masks: [u32; 4],
    /// Whether the display is in full-screen mode.
    pub full_screen: bool,
    /// 0x2d, 0x2e: copied by `OnCanvasInit` into the graphic system.
    pub flag_2d: u8,
    pub flag_2e: u8,
    /// Remaining bytes of the 52, kept as read.
    pub raw: [u8; 52],
}

impl Default for GDMode {
    fn default() -> Self {
        Self {
            index: -1,
            width: 0,
            height: 0,
            depth: 0,
            masks: [0; 4],
            full_screen: false,
            flag_2d: 0,
            flag_2e: 0,
            raw: [0; 52],
        }
    }
}

impl GDMode {
    /// Writes the named fields into `raw` at their sGDMode offsets (the
    /// bytes without a name are kept).
    pub fn sync_raw(&mut self) {
        self.raw[0..4].copy_from_slice(&self.index.to_le_bytes());
        self.raw[4..8].copy_from_slice(&self.width.to_le_bytes());
        self.raw[8..12].copy_from_slice(&self.height.to_le_bytes());
        self.raw[12..16].copy_from_slice(&self.depth.to_le_bytes());
        for (k, m) in self.masks.iter().enumerate() {
            self.raw[16 + k * 4..20 + k * 4].copy_from_slice(&m.to_le_bytes());
        }
        self.raw[0x20] = u8::from(self.full_screen);
        self.raw[0x2d] = self.flag_2d;
        self.raw[0x2e] = self.flag_2e;
    }
}

/// cGDCombiner (12 bytes, copied whole by `DrawContext::SetTexCombiner`),
/// as `cGDriver::SetCombiner` reads it: byte 0 colour op, bytes 1-3 colour
/// arguments, byte 4 alpha op, bytes 5-7 alpha arguments (low nibble the
/// source, high nibble the operand), bytes 8 and 9 the colour and alpha
/// scales. A colour op of 255 only switches the stage to the combiner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GDCombiner {
    pub bytes: [u8; 12],
}

/// Buffer regions (GBufferRegionExtension): saved rectangles of one of
/// the device's buffers, picked by type in `cGDriver::NewBufferRegion`.
pub mod buffer_region {
    /// eGDBufferRegionType: 0 saves the render target (into an off-screen
    /// plain surface), 1 the z buffer, 2 the stencil surface (which the
    /// Mac driver never has, so those regions are never made).
    pub const COLOR: u32 = 0;
    pub const DEPTH: u32 = 1;
    pub const STENCIL: u32 = 2;
}

/// The interface lookup IIDs of the driver extensions.
pub mod iid {
    /// GBufferRegionExtension (cGDriver's primary base).
    pub const BUFFER_REGION_EXTENSION: u32 = 0x6695_65fe;
    /// GSnapshotExtension (cGDriver + 8; Render3D's
    /// mpDriverSnapshotExtension).
    pub const SNAPSHOT_EXTENSION: u32 = 0xe69b_fe2a;
    /// Interface ID for the `GDriver` interface, used when querying an object for it.
    pub const GDRIVER: u32 = 0xa455_4849;
}

framework::interface_id!(
    dyn GBufferRegionExtension = iid::BUFFER_REGION_EXTENSION;
    dyn GSnapshotExtension = iid::SNAPSHOT_EXTENSION;
    dyn GDriverInterface = iid::GDRIVER;
);

/// GBufferRegionExtension: its eight methods, in vtable order after
/// `Object`. Handles are 1-based; 0 is "no region". Render3D only
/// asks `CanDoPartialRegionWrites` (slot 9), which allows partial saves of
/// its backing store (an FBO on the Mac, not a region).
pub trait GBufferRegionExtension: Object {
    fn buffer_region_enabled(&self) -> bool;
    /// NewBufferRegion(eGDBufferRegionType): a handle, or 0.
    fn new_buffer_region(&self, kind: u32) -> u32;
    fn delete_buffer_region(&self, region: u32) -> bool;
    /// ReadBufferRegion(region, x, y, w, h, srcX, srcY): the buffer's w×h
    /// rectangle at (srcX, srcY) saved at (x, y) of the region.
    #[allow(clippy::too_many_arguments)]
    fn read_buffer_region(&self, region: u32, x: i32, y: i32, width: i32, height: i32, src_x: i32, src_y: i32) -> bool;
    /// DrawBufferRegion(region, x, y, w, h, dstX, dstY): the region's w×h
    /// rectangle at (x, y) put back at (dstX, dstY) of the buffer.
    #[allow(clippy::too_many_arguments)]
    fn draw_buffer_region(&self, region: u32, x: i32, y: i32, width: i32, height: i32, dst_x: i32, dst_y: i32) -> bool;
    fn is_buffer_region(&self, region: u32) -> bool;
    fn can_do_partial_region_writes(&self) -> bool;
    fn can_do_offset_reads(&self) -> bool;
}

/// GSnapshotExtension: `CopyColorBuffer` (slot 3), what `TakeSnapshot`,
/// `TakeSnapshot`, the snapshot window and the animation recorder call.
pub trait GSnapshotExtension: Object {
    /// CopyColorBuffer(x, y, w, h, buffer): the colour buffer's rectangle
    /// copied into `buffer` (a new A8R8G8B8 one when None), which is
    /// returned; None when the colour buffer cannot be read.
    fn copy_color_buffer(
        &self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        buffer: Option<Rc<dyn BufferInterface>>,
    ) -> Option<Rc<dyn BufferInterface>>;
    /// Exists only in Avenue (owner decision 2026-11-20: the game's readbacks are the original's):
    /// runs `f`, a draw and the readbacks of it, with the 3D rendered at scale 1 when the player's
    /// frame is at a Retina scale (`wgpu_driver::WgpuDriver::at_readback_scale`). A driver without
    /// a render scale just runs it.
    fn snapshot_scope(&self, f: &mut dyn FnMut()) {
        f();
    }
}

/// GDriverInterface.
pub trait GDriverInterface: Object {
    fn draw_arrays(&self, prim: u32, first: i32, count: i32);
    fn draw_elements(&self, prim: u32, count: i32, indices: GDIndices<'_>);
    /// InterleavedArrays(eGDVertexFormat, stride, pointer). Like the
    /// original, the driver keeps the pointer and reads the vertices at
    /// DrawArrays/DrawElements time.
    ///
    /// # Safety
    /// `data` must stay valid (and hold enough vertices) until the next
    /// call to `interleaved_arrays` or until the last draw that uses it.
    unsafe fn interleaved_arrays(&self, format: u32, stride: i32, vertices: *const u8);
    fn make_vertex_format(&self, element_types: &[u32]) -> u32;
    fn make_vertex_format_standard(&self, format: u32) -> u32;
    fn vertex_format_stride(&self, format: u32) -> i32;
    fn vertex_format_element_offset(&self, format: u32, element: u32, index: u32) -> i32;
    fn vertex_format_num_elements(&self, format: u32, element: u32) -> i32;
    fn clear(&self, mask: u32);
    fn clear_color(&self, r: f32, g: f32, b: f32, a: f32);
    fn clear_depth(&self, depth: f64);
    fn clear_stencil(&self, stencil: i32);
    fn color_mask(&self, enable: bool);
    fn depth_func(&self, func: u32);
    fn depth_mask(&self, enable: bool);
    fn stencil_func(&self, func: u32, reference: i32, mask: u32);
    fn stencil_mask(&self, mask: u32);
    fn stencil_op(&self, fail: u32, zfail: u32, zpass: u32);
    fn blend_func(&self, src: u32, dst: u32);
    fn alpha_func(&self, func: u32, reference: f32);
    fn shade_model(&self, model: u32);
    fn bind_texture(&self, target: u32, texture: u32);
    #[allow(clippy::too_many_arguments)]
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
    );
    fn pixel_store(&self, pixel_param: u32, value: i32);
    fn tex_env_mode(&self, target: u32, env_param: u32, mode: u32);
    fn tex_env_values(&self, target: u32, env_param: u32, values: &[f32]);
    fn tex_parameter(&self, target: u32, param_name: u32, param_value: u32);
    /// SetTexture(texture, stage) — texture first (`cGDriver::SetTexture`
    /// indexes its stage array with the second argument).
    fn set_texture(&self, texture: u32, stage: u32);
    fn get_texture(&self, stage: u32) -> u32;
    fn create_texture(&self, internal_format: u32, width: u32, height: u32, levels: u32, hints: u32) -> u32;
    #[allow(clippy::too_many_arguments)]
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
    ) -> bool;
    fn set_combiner(&self, combiner: &GDCombiner, stage: u32);
    fn fog_mode(&self, fog_param: u32, mode: u32);
    fn fog_values(&self, fog_param: u32, values: &[f32]);
    fn color_multiplier(&self, r: f32, g: f32, b: f32);
    fn alpha_multiplier(&self, a: f32);
    fn enable_vertex_colors(&self, color: bool, alpha: bool);
    fn gen_textures(&self, out: &mut [u32]);
    fn delete_textures(&self, textures: &[u32]);
    fn is_texture(&self, texture: u32) -> bool;
    fn prioritize_textures(&self, textures: &[u32], priorities: &[f32]);
    fn are_textures_resident(&self, textures: &[u32], resident: &mut [bool]) -> bool;
    fn matrix_mode(&self, target: u32);
    fn load_matrix(&self, m: &[f32; 16]);
    fn load_identity(&self);
    fn flush(&self);
    fn enable(&self, state: u32);
    fn disable(&self, state: u32);
    fn is_enabled(&self, state: u32) -> bool;
    fn get_boolean(&self, pname: u32) -> Option<bool>;
    fn get_integer(&self, pname: u32) -> Option<i32>;
    fn get_float(&self, pname: u32) -> Option<f32>;
    fn get_error(&self) -> u32;
    fn tex_stage(&self, stage: u32);
    fn tex_stage_coord(&self, source: u32);
    /// TexStageMatrix(const float*, …): a null matrix is handled apart
    /// (cGDriver tests `matrix != 0`).
    fn tex_stage_matrix(&self, m: Option<&[f32; 16]>, a: u32, b: u32, flags: u32);
    fn tex_stage_combine_mode(&self, env_param: u32, mode: u32);
    fn tex_stage_combine_source(&self, env_param: u32, source: u32);
    fn tex_stage_combine_operand(&self, env_param: u32, operand: u32);
    fn tex_stage_combine_scale(&self, env_param: u32, scale: u32);
    fn count_video_modes(&self) -> u32;
    fn get_video_mode_info(&self, index: u32) -> Option<GDMode>;
    fn get_current_video_mode_info(&self) -> Option<GDMode>;
    fn set_video_mode(&self, mode: i32, window: *mut std::ffi::c_void, windowed: bool, flip: bool) -> bool;
    fn polygon_offset(&self, offset: u32);
    /// BitBlt(x, y, w, h, eGDTextureFormat, eGDType, pixels, colorKey, key):
    /// draws `width`×`height` pixels at (x, y) without scaling. `data`
    /// starts at the first source pixel and runs to the end of the source
    /// surface; rows are PixelStore(0, rowLength) pixels apart. `key` is the
    /// value `data` would point at for the colour key, meaningful only with
    /// `color_key`.
    ///
    /// `nSGLDX7::cGDriver` only sets error 3 in this and the five slots that
    /// follow (the Mac driver never draws blts itself: its modes report no
    /// blt capability, sGDMode byte 46). The bodies here do nothing so that
    /// stand-in drivers need not spell them out.
    #[allow(clippy::too_many_arguments)]
    fn bit_blt(
        &self,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
    ) {
    }
    /// StretchBlt(x, y, w, h, srcW, srcH, format, type, pixels, colorKey,
    /// key): scales `src_width`×`src_height` source pixels to the destination rectangle.
    /// Used for blt rectangles when the mode has the blt capability.
    #[allow(clippy::too_many_arguments)]
    fn stretch_blt(
        &self,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
        _src_width: i32,
        _src_height: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
    ) {
    }
    /// `BitBltAlpha`: `BitBlt` blended with the source alpha; `color` is the
    /// draw context's vertex colour (0xAABBGGRR).
    #[allow(clippy::too_many_arguments)]
    fn bit_blt_alpha(
        &self,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
        _color: u32,
    ) {
    }
    /// `StretchBltAlpha`: `StretchBlt` blended with the source alpha.
    #[allow(clippy::too_many_arguments)]
    fn stretch_blt_alpha(
        &self,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
        _src_width: i32,
        _src_height: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
        _color: u32,
    ) {
    }
    /// `BitBltAlphaModulate`: `BitBltAlpha` with the pixels modulated by `color`.
    #[allow(clippy::too_many_arguments)]
    fn bit_blt_alpha_modulate(
        &self,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
        _color: u32,
    ) {
    }
    /// `StretchBltAlphaModulate`: `StretchBltAlpha` with the pixels modulated by
    /// `color`.
    #[allow(clippy::too_many_arguments)]
    fn stretch_blt_alpha_modulate(
        &self,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
        _src_width: i32,
        _src_height: i32,
        _format: u32,
        _data_type: u32,
        _data: &[u8],
        _color_key: bool,
        _key: u32,
        _color: u32,
    ) {
    }
    fn set_viewport_full(&self);
    fn set_viewport(&self, x: u32, y: u32, width: u32, height: u32);
    /// `GetViewport`: {left, top, right, bottom} (16 bytes returned in
    /// rax:rdx), while `SetViewport` takes x, y, width, height.
    fn get_viewport(&self) -> framework::math::Rect;
    fn get_gz_clsid(&self) -> u32;
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn is_device_ready(&self) -> bool;
    /// `GetDriverInfo`: the description text (adapter and version lines).
    fn get_driver_info(&self) -> String {
        String::new()
    }
    /// Punt: always 0 in nSGLDX7.
    fn punt(&self, _code: u32, _data: *mut std::ffi::c_void) -> i32 {
        0
    }
    /// The interface lookup (`iid::BUFFER_REGION_EXTENSION`) as the extension
    /// interface (`query_interface` answers the IID too); drivers without
    /// it answer None.
    fn query_buffer_region_extension(&self) -> Option<&dyn GBufferRegionExtension> {
        None
    }
    /// The interface lookup (`iid::SNAPSHOT_EXTENSION`) as the extension interface.
    fn query_snapshot_extension(&self) -> Option<&dyn GSnapshotExtension> {
        None
    }
}
