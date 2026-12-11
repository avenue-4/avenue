//! The `SimGL` driver state machine, layered over the [`D3dDevice`] boundary. Field names like fNNN are the driver's state offsets.
//! The driver flushes the primitive queue before any device state change, so draws always see the state that was current when they were made. Texture stage state is only shadowed here and applied lazily at the next draw.

use super::d3d::{self, D3dDevice, DDERR_SURFACELOST, DdSurfaceRef, DirectDraw, Light7, Material7, rs, tss};
use super::help;
use super::prim_manager::PrimitiveManager;
use super::regions::RegionVector;
use super::tex_convert::{self, FormatInfo};
use super::tex_manager::TextureManager;
use crate::simgl::driver::{GDCombiner, GDIndices, GDMode};
use crate::simgl_help::vertex_format::{self as vfmt};
use framework::cast::*;

/// f288 as the D3D calls see it: the device, or — between a loss and its
/// restore (`cGDriver::Flush`) — cSGLDX7Direct3DDevice7Stub. The GL calls
/// cGDriver makes itself and the `DirectDraw` / context calls go to `dev`
/// whatever f288 holds.
macro_rules! d3d {
    ($g:expr) => {
        if $g.device_stub { &mut $g.stub as &mut dyn D3dDevice } else { &mut $g.dev as &mut dyn D3dDevice }
    };
}

/// vLookupPrimitiveType: eGDPrimType → D3DPRIMITIVETYPE.
pub const LOOKUP_PRIMITIVE_TYPE: [u32; 8] = [4, 5, 6, 1, 2, 3, 4, 4];
/// vLookupCompareFunction: eGDTestFunc → D3DCMPFUNC.
pub const LOOKUP_COMPARE_FUNCTION: [u32; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
/// vLookupStencilOperation: eGDStencilOp → D3DSTENCILOP.
pub const LOOKUP_STENCIL_OPERATION: [u32; 8] = [2, 1, 3, 4, 5, 6, 0, 0];
/// vLookupBlendMode: eGDBlend → D3DBLEND.
pub const LOOKUP_BLEND_MODE: [u32; 11] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
/// vLookupShadeModel: eGDShade → D3DSHADEMODE.
pub const LOOKUP_SHADE_MODEL: [u32; 2] = [1, 2];
/// vLookupFogMode: eGDFogParam → D3DFOGMODE (EXP, EXP2, LINEAR).
pub const LOOKUP_FOG_MODE: [u32; 3] = [1, 2, 3];
/// vLookupDriverMode: eGDDriverState → D3DRENDERSTATETYPE (3, 5, 6 and 7
/// are handled apart).
pub const LOOKUP_DRIVER_MODE: [u32; 8] = [15, 7, 52, 22, 27, 0, 0, 0];
/// vLookupCombineSource: eGDTextureStageCombineSourceParam → D3DTA_*.
pub const LOOKUP_COMBINE_SOURCE: [u32; 4] = [2, 1, 3, 0];
/// `d_100a26760`: interpolation (combine mode 4) op by third colour source.
pub const LOOKUP_INTERPOLATE_OP: [u32; 4] = [13, 16, 14, 12];
/// `d_100a26750`: eGDTexCoordSource >> 4 → `D3DTSS_TCI`_* flags.
pub const LOOKUP_TEXCOORD_SOURCE: [u32; 4] = [0, 0x20000, 0x1_0000, 0x30000];
/// `SetCombiner`'s operand tables as they sit in the binary:
/// kColorOperandLookup (4 ints), kAlphaOperandLookup (4 ints) and the
/// typeinfo names that follow, which operand nibbles above 3 read into.
/// Colour operands index from 0, alpha operands from 4.
pub const OPERAND_LOOKUP: [u32; 20] = [
    2,
    3,
    4,
    5,
    4,
    5,
    4,
    5,
    0x536e_374e,
    0x5844_4c47,
    0x4763_3837,
    0x7669_7244,
    0x0045_7265,
    0,
    0,
    0,
    0x4963_3632,
    0x4247_5a47,
    0x6566_6675,
    0x6765_5272,
];

/// eGDDriverState values.
pub mod state {
    pub const ALPHA_TEST: u32 = 0;
    pub const DEPTH_TEST: u32 = 1;
    pub const STENCIL_TEST: u32 = 2;
    pub const CULL_FACE: u32 = 3;
    pub const BLEND: u32 = 4;
    pub const TEXTURE_2D: u32 = 5;
    pub const FOG: u32 = 6;
}

/// 0x7000 / 0x4000 …: Clear's eGD mask bits.
pub mod clear_mask {
    pub const COLOR: u32 = 0x4000;
    pub const DEPTH: u32 = 0x1000;
    pub const STENCIL: u32 = 0x2000;
}

/// The float → byte conversion cGDriver uses for colours:
/// `f2i(x + 49152.0f) - 0x47400000`, then `v - (v >> 8)`, low byte kept.
pub fn color_byte(x: f32) -> u32 {
    let v = (x + 49152.0f32).to_bits().wrapping_sub(0x4740_0000);
    v.wrapping_sub(v >> 8)
}

/// ARGB from four floats, as ClearColor/TexEnv/Fog build it.
pub fn argb_from_floats(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let a = color_byte(a) << 24;
    let r = (color_byte(r) << 16) & 0xff0000;
    let g = (color_byte(g) << 8) & 0xffff;
    let b = color_byte(b) & 0xff;
    b | (g | r) | a
}

/// cTextureStageData (128 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureStageData {
    /// f0: needs applying.
    pub dirty: bool,
    /// f1: texturing enabled (Enable(5)).
    pub enabled: bool,
    /// f2: the texture has alpha.
    pub has_alpha: bool,
    /// f4: texture handle.
    pub texture: u32,
    /// fc, f10, f14, f18: mag filter, min filter, wrap s, wrap t.
    pub params: [u32; 4],
    /// f1c: env mode (0 replace, 1 modulate, 2 decal, 3 off, 4/5 combiner).
    pub env_mode: u32,
    /// f20: env mode last applied (-1 = none).
    pub applied_env_mode: i32,
    /// f24, f28: colour / alpha combine modes.
    pub combine_mode: [u32; 2],
    /// f2c..f34 colour sources, f38..f40 alpha sources.
    pub color_source: [u32; 3],
    pub alpha_source: [u32; 3],
    /// f44..f4c colour operands, f50..f58 alpha operands (eGDBlend).
    pub color_operand: [u32; 3],
    pub alpha_operand: [u32; 3],
    /// f5c, f60: colour / alpha scale.
    pub scale: [u32; 2],
}

impl Default for TextureStageData {
    /// `cTextureStageData::cTextureStageData`.
    fn default() -> Self {
        Self {
            dirty: false,
            enabled: false,
            has_alpha: true,
            texture: 0,
            params: [0, 0, 3, 3],
            env_mode: 0,
            applied_env_mode: -1,
            combine_mode: [0, 0],
            color_source: [3, 3, 3],
            alpha_source: [3, 3, 3],
            color_operand: [2, 2, 2],
            alpha_operand: [4, 4, 4],
            scale: [0, 0],
        }
    }
}

impl TextureStageData {
    /// `cTextureStageData::ApplyState`.
    fn apply_state(&mut self, stage: u32, dev: &mut dyn D3dDevice, tm: &TextureManager) {
        self.dirty = false;
        if !self.apply_texture_state(stage, dev, tm) || self.applied_env_mode == self.env_mode.cast_signed() {
            return;
        }
        self.applied_env_mode = self.env_mode.cast_signed();
        self.apply_env_mode_state(stage, dev);
    }

    /// `cTextureStageData::ApplyTextureState`: binds the texture and its
    /// filters/addressing, or disables the stage.
    fn apply_texture_state(&mut self, stage: u32, dev: &mut dyn D3dDevice, tm: &TextureManager) -> bool {
        if self.enabled
            && let Some(h) = tm.texture_handle(self.texture)
            && let Some(surface) = h.surface.as_ref()
        {
            dev.set_texture(stage, Some(surface));
            match self.params[0] {
                0 => {
                    dev.set_texture_stage_state(stage, tss::MAGFILTER, 1);
                }
                1 => {
                    dev.set_texture_stage_state(stage, tss::MAGFILTER, 2);
                }
                _ => {}
            }
            match self.params[1] {
                0 => {
                    dev.set_texture_stage_state(stage, tss::MINFILTER, 1);
                    dev.set_texture_stage_state(stage, tss::MIPFILTER, 1);
                }
                1 => {
                    dev.set_texture_stage_state(stage, tss::MINFILTER, 2);
                    dev.set_texture_stage_state(stage, tss::MIPFILTER, 1);
                }
                4 => {
                    dev.set_texture_stage_state(stage, tss::MINFILTER, 1);
                    dev.set_texture_stage_state(stage, tss::MIPFILTER, 2);
                }
                5 => {
                    dev.set_texture_stage_state(stage, tss::MINFILTER, 2);
                    dev.set_texture_stage_state(stage, tss::MIPFILTER, 2);
                }
                6 => {
                    dev.set_texture_stage_state(stage, tss::MINFILTER, 1);
                    dev.set_texture_stage_state(stage, tss::MIPFILTER, 3);
                }
                7 => {
                    dev.set_texture_stage_state(stage, tss::MINFILTER, 2);
                    dev.set_texture_stage_state(stage, tss::MIPFILTER, 3);
                }
                _ => {}
            }
            match self.params[2] {
                3 => {
                    dev.set_texture_stage_state(stage, tss::ADDRESSU, 1);
                }
                2 => {
                    dev.set_texture_stage_state(stage, tss::ADDRESSU, 3);
                }
                _ => {}
            }
            match self.params[3] {
                3 => {
                    dev.set_texture_stage_state(stage, tss::ADDRESSV, 1);
                }
                2 => {
                    dev.set_texture_stage_state(stage, tss::ADDRESSV, 3);
                }
                _ => {}
            }
            return true;
        }
        self.applied_env_mode = -1;
        dev.set_texture_stage_state(stage, tss::COLOROP, 1);
        dev.set_texture_stage_state(stage, tss::ALPHAOP, 1);
        false
    }

    /// `cTextureStageData::ApplyEnvModeState`.
    fn apply_env_mode_state(&self, stage: u32, dev: &mut dyn D3dDevice) {
        let s = stage;
        match self.env_mode {
            4 | 5 => {
                self.apply_color_combiner_state(s, dev);
                self.apply_alpha_combiner_state(s, dev);
            }
            0 => {
                dev.set_texture_stage_state(s, tss::COLORARG1, 2);
                dev.set_texture_stage_state(s, tss::COLOROP, 2);
                dev.set_texture_stage_state(s, tss::ALPHAARG1, 2);
                dev.set_texture_stage_state(s, tss::ALPHAOP, 2);
            }
            1 => {
                dev.set_texture_stage_state(s, tss::COLOROP, 4);
                dev.set_texture_stage_state(s, tss::COLORARG1, 2);
                dev.set_texture_stage_state(s, tss::COLORARG2, 1);
                if self.has_alpha {
                    dev.set_texture_stage_state(s, tss::ALPHAOP, 4);
                    dev.set_texture_stage_state(s, tss::ALPHAARG1, 2);
                    dev.set_texture_stage_state(s, tss::ALPHAARG2, 1);
                } else {
                    dev.set_texture_stage_state(s, tss::ALPHAOP, 2);
                    dev.set_texture_stage_state(s, tss::ALPHAARG1, 1);
                }
            }
            2 => {
                if self.has_alpha {
                    dev.set_texture_stage_state(s, tss::COLORARG1, 2);
                    dev.set_texture_stage_state(s, tss::COLOROP, 13);
                    dev.set_texture_stage_state(s, tss::COLORARG2, 1);
                } else {
                    dev.set_texture_stage_state(s, tss::COLOROP, 2);
                    dev.set_texture_stage_state(s, tss::COLORARG1, 2);
                }
                dev.set_texture_stage_state(s, tss::ALPHAOP, 2);
                dev.set_texture_stage_state(s, tss::ALPHAARG1, 1);
            }
            3 => {
                dev.set_texture_stage_state(s, tss::COLOROP, 1);
                dev.set_texture_stage_state(s, tss::ALPHAOP, 1);
            }
            _ => {}
        }
    }

    /// The D3DTOP for a combine mode (shared by the colour and alpha halves).
    fn combine_op(mode: u32, third_source: u32, scale: u32) -> u32 {
        match mode {
            0 => 2,
            4 => {
                if third_source <= 3 {
                    LOOKUP_INTERPOLATE_OP[third_source as usize]
                } else {
                    0
                }
            }
            1 => {
                if scale < 3 {
                    scale + 4
                } else {
                    0
                }
            }
            2 => 7,
            3 => {
                if scale < 1 {
                    8
                } else {
                    9
                }
            }
            5 => 24,
            _ => 1,
        }
    }

    fn source(src: u32) -> u32 {
        LOOKUP_COMBINE_SOURCE.get(src as usize).copied().unwrap_or(0)
    }

    /// `cTextureStageData::ApplyColorCombinerState`.
    fn apply_color_combiner_state(&self, stage: u32, dev: &mut dyn D3dDevice) {
        for (k, state) in [(0usize, tss::COLORARG1), (1, tss::COLORARG2)] {
            let mut a = Self::source(self.color_source[k]) & 0xffff;
            match self.color_operand[k] {
                3 => a |= 0x10,
                5 => a |= 0x30,
                4 => a |= 0x20,
                _ => {}
            }
            dev.set_texture_stage_state(stage, state, a);
        }
        let op = Self::combine_op(self.combine_mode[0], self.color_source[2], self.scale[0]);
        dev.set_texture_stage_state(stage, tss::COLOROP, op);
    }

    /// `cTextureStageData::ApplyAlphaCombinerState`.
    fn apply_alpha_combiner_state(&self, stage: u32, dev: &mut dyn D3dDevice) {
        for (k, state) in [(0usize, tss::ALPHAARG1), (1, tss::ALPHAARG2)] {
            let v = Self::source(self.alpha_source[k]);
            let a = if self.alpha_operand[k] == 5 { (v | 0x10) & 0xffff } else { v & 0xffff };
            dev.set_texture_stage_state(stage, state, a);
        }
        let op = Self::combine_op(self.combine_mode[1], self.alpha_source[2], self.scale[1]);
        dev.set_texture_stage_state(stage, tss::ALPHAOP, op);
    }
}

/// What the device offers once a context exists (`GetCaps` and the texture
/// formats it enumerates).
#[derive(Clone, Debug)]
pub struct DeviceCaps {
    /// D3DDEVICEDESC7.dpcTriCaps.dwRasterCaps (bit 7: fog vertex).
    pub raster_caps: u32,
    /// dpcTriCaps.dwTextureCaps (bit 0: perspective).
    pub texture_caps: u32,
    pub stencil_caps: u32,
    pub max_texture_blend_stages: u32,
    pub max_simultaneous_textures: u32,
    /// dwReserved2, which the Mac shim sets to 4 to mean "fog supported"
    /// (cGDriver tests `f120 & 4`).
    pub reserved2: u32,
    /// The render target's pixel format masks (A, R, G, B order).
    pub target_masks: [u32; 4],
    /// The texture formats `EnumTextureFormats` reports.
    pub texture_formats: Vec<tex_convert::DdPixelFormat>,
}

impl DeviceCaps {
    /// The caps `MacOpenGL::InitializeOpenGL` builds for a screen depth.
    pub fn mac(depth: u32) -> Self {
        let masks = if depth == 16 { [0x8000, 0x7c00, 0x3e0, 0x1f] } else { [0xff00_0000, 0xff, 0xff00, 0xff0000] };
        Self {
            raster_caps: 0x80,
            texture_caps: 1,
            stencil_caps: 0,
            max_texture_blend_stages: 2,
            max_simultaneous_textures: 2,
            reserved2: 4,
            target_masks: masks,
            texture_formats: tex_convert::mac_texture_formats(depth, true),
        }
    }
}

/// The display the driver enumerates modes from (`MacDisplay`'s resolution
/// list and `NCT_GetWindowMaxSizes`).
#[derive(Clone, Debug, Default)]
pub struct DisplayInfo {
    /// (width, height, depth) of each display mode.
    pub modes: Vec<(u32, u32, u32)>,
    /// Largest window client size (9999 = unlimited).
    pub max_window: (u32, u32),
}

/// Window sizes `CountVideoModes` offers as windowed modes (the table after
/// the typeinfo name of `nSGLDX7::cTextureManager`).
pub const WINDOWED_SIZES: [(u32, u32); 12] = [
    (800, 600),
    (1024, 768),
    (1280, 800),
    (1280, 960),
    (1280, 1024),
    (1344, 756),
    (1344, 1008),
    (1440, 900),
    (1440, 1080),
    (1600, 900),
    (1600, 1200),
    (1680, 1050),
];

/// D3DLIGHT7 kept by `LightColor` (vector<D3DLight>, 104 bytes each).
#[derive(Clone, Copy, Debug)]
struct D3dLight {
    words: [u32; 26],
}

impl Default for D3dLight {
    /// `nSGLDX7::cGDriver::D3DLight`'s constructor (as `vector::resize` builds
    /// it): a point light, direction (0, 0, 10), range `sqrt(FLT_MAX)`,
    /// falloff 1, no attenuation, theta π/4, phi π/2.
    fn default() -> Self {
        let mut w = [0u32; 26];
        w[0] = 1;
        w[18] = 10.0f32.to_bits();
        w[19] = 0x5f7f_ffff;
        w[20] = 1.0f32.to_bits();
        w[24] = 0x3f47_ae14;
        w[25] = 0x3fc8_f5c3;
        Self { words: w }
    }
}

/// `nSGLDX7::cGDriver`.
pub struct GDriver<D: D3dDevice> {
    pub dev: D,
    /// f30
    pub tex: TextureManager,
    /// f38
    pub prims: PrimitiveManager,
    /// f40: the device caps that matter.
    pub caps: Option<DeviceCaps>,
    /// f138: the video modes (sGDModeD3D, 56 bytes; the first 52 are the
    /// public sGDMode).
    pub modes: Vec<GDMode>,
    /// f150: window (non-zero once a mode is set).
    pub window: usize,
    /// f158: `GetError` value.
    pub error: u32,
    /// f15c: current texture stage (`TexStage`).
    pub stage: u32,
    /// f160: number of texture stages.
    pub num_stages: u32,
    /// f168: per-stage state.
    pub stages: Vec<TextureStageData>,
    /// f180: some stage needs applying.
    pub stages_dirty: bool,
    /// f188: the last texture came from `BindTexture` (`TexParameter` then
    /// also updates the texture's own parameters).
    pub bound_by_bind_texture: bool,
    /// f18c: `PixelStore` row length.
    pub unpack_row_length: i32,
    /// f1e0, f1e4, f1e8: clear values.
    pub clear_color: u32,
    pub clear_depth: f32,
    pub clear_stencil: i32,
    /// f20c, f210, f214, f220: `InterleavedArrays`.
    pub vertex_format: u32,
    pub vertex_stride: i32,
    pub vertex_standard_stride: i32,
    pub vertex_data: *const u8,
    /// f21c
    pub arrays_set: bool,
    /// f23c: the current mode (index -1 = none).
    pub mode: GDMode,
    /// f270: `MatrixMode`.
    pub matrix_mode: u32,
    /// f2b8, f2bc: the D3D viewport size (screen size).
    pub screen_width: u32,
    pub screen_height: u32,
    /// f2c8..f2d4: the last viewport set (x, y, w, h).
    pub viewport: [i32; 4],
    /// f2ea: windowed, f2eb: flip.
    pub windowed: bool,
    pub flip: bool,
    /// f2ec: inside BeginScene/EndScene.
    pub in_scene: bool,
    /// f2ed: the device is lost (set by Flush when `TestCooperativeLevel`
    /// fails, cleared by its restore). Never set on the Mac, where
    /// `TestCooperativeLevel` is always 0; on wgpu the device and the
    /// surface can be lost.
    pub device_lost: bool,
    /// f288 holds cSGLDX7Direct3DDevice7Stub (from the loss to the
    /// restore): the D3D calls do nothing meanwhile.
    pub device_stub: bool,
    stub: d3d::DeviceStub,
    /// f2ee: Init ran.
    pub initialized: bool,
    /// f2ef: a viewport (device) is set up.
    pub viewport_ready: bool,
    /// f300: adapter.
    pub adapter: i32,
    /// f290: the primary surface (`cISGLDX7D3DX::GetPrimary`).
    pub primary: Option<DdSurfaceRef>,
    /// f298: the device's render target, the back buffer.
    pub render_target: Option<DdSurfaceRef>,
    /// f2a0: the z buffer (`cISGLDX7D3DX::GetZBuffer`). f2a8, the stencil
    /// surface, is never set by any code and has no field here.
    pub z_buffer: Option<DdSurfaceRef>,
    /// f308: buffer regions.
    pub regions: RegionVector,
    /// f320: `CopyColorBuffer` has tried locking the render target; f321: it
    /// locked.
    pub color_lock_probed: bool,
    pub color_lock_ok: bool,
    /// f324: D3DMATERIAL7.
    pub material: Material7,
    /// f368: lights.
    lights: Vec<D3dLight>,
    /// f380: lighting on, f381: clear at `BeginScene`, f382/f383: vertex
    /// colour / alpha used.
    pub lighting: bool,
    pub clear_on_begin: bool,
    pub vertex_colors: bool,
    pub vertex_alpha: bool,
    /// The display modes come from.
    pub display: DisplayInfo,
    /// Indices of a conversion in progress (reused buffer).
    scratch: Vec<u16>,
}

/// sD3DIdentMat.
pub const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

impl<D: D3dDevice> GDriver<D> {
    /// `cGDriver::cGDriver`.
    pub fn new(dev: D) -> Self {
        Self {
            dev,
            tex: TextureManager::new(),
            prims: PrimitiveManager::new(),
            caps: None,
            modes: Vec::new(),
            window: 0,
            error: 0,
            stage: 0,
            num_stages: 0,
            stages: Vec::new(),
            stages_dirty: false,
            bound_by_bind_texture: false,
            unpack_row_length: 0,
            clear_color: 0,
            clear_depth: 1.0,
            clear_stencil: 0,
            vertex_format: 0,
            vertex_stride: 0,
            vertex_standard_stride: 0,
            vertex_data: std::ptr::null(),
            arrays_set: false,
            mode: GDMode { index: -1, ..GDMode::default() },
            matrix_mode: 0,
            screen_width: 0,
            screen_height: 0,
            viewport: [0; 4],
            windowed: false,
            flip: true,
            in_scene: false,
            device_lost: false,
            device_stub: false,
            stub: d3d::DeviceStub,
            initialized: false,
            viewport_ready: false,
            adapter: -1,
            primary: None,
            render_target: None,
            z_buffer: None,
            regions: RegionVector::default(),
            color_lock_probed: false,
            color_lock_ok: false,
            material: Material7::default(),
            lights: Vec::new(),
            lighting: false,
            clear_on_begin: false,
            vertex_colors: true,
            vertex_alpha: true,
            display: DisplayInfo::default(),
            scratch: Vec::new(),
        }
    }

    /// Records an HRESULT the way cGDriver does after device calls:
    /// `DDERR_SURFACELOST` → 0, other failures → 1, success leaves it.
    pub(super) fn note(&mut self, hr: i32) {
        if hr == DDERR_SURFACELOST {
            self.error = 0;
        } else if hr != 0 {
            self.error = 1;
        }
    }

    /// `cPrimitiveManager::Flush`.
    pub(super) fn flush_queue(&mut self) -> i32 {
        self.prims.flush(d3d!(self))
    }

    // ------------------------------------------------------------------
    // Lifetime and modes
    // ------------------------------------------------------------------

    /// `cGDriver::Init`.
    pub fn init(&mut self) -> bool {
        self.error = 0;
        if self.initialized {
            return true;
        }
        self.initialized = true;
        self.stage = 0;
        self.num_stages = 0;
        self.mode.index = -1;
        // InitViewport: forget the mode list (CountVideoModes rebuilds it).
        self.modes.clear();
        true
    }

    /// Shutdown tears down the viewport: it calls SetVideoMode(-1), empties the mode list, then releases the `DirectDraw`, Direct3D and device interfaces (`dev`) and the primary, render target and z buffer, in that order.
    /// These surfaces are still held when SetVideoMode(-1) did nothing (no window or no mode).
    pub fn shutdown(&mut self) -> bool
    where
        D: ContextFactory,
    {
        if !self.initialized {
            return true;
        }
        self.initialized = false;
        self.set_video_mode(-1, 0, false, false);
        self.modes.clear();
        for s in [self.primary.take(), self.render_target.take(), self.z_buffer.take()].into_iter().flatten() {
            self.dev.release_surface(s);
        }
        true
    }

    fn push_mode(&mut self, w: u32, h: u32, depth: u32, full_screen: bool) {
        let mut m = GDMode {
            index: self.modes.len().trunc::<i32>(),
            width: w,
            height: h,
            depth,
            full_screen,
            ..GDMode::default()
        };
        m.raw[0x22] = 1;
        m.sync_raw();
        self.modes.push(m);
    }

    /// `cGDriver::CountVideoModes`: every display mode twice (full screen,
    /// then windowed when it fits in the largest window, else full screen
    /// again), the standard window sizes that are not display modes and fit,
    /// and the largest window itself.
    pub fn count_video_modes(&mut self) -> u32 {
        if !self.modes.is_empty() {
            return self.modes.len().trunc::<u32>();
        }
        let (max_w, max_h) = self.display.max_window;
        let mut present = [false; 12];
        for &(w, h, depth) in &self.display.modes.clone() {
            let index = self.modes.len().trunc::<i32>();
            let mut m = GDMode { index, width: w, height: h, depth, full_screen: true, ..GDMode::default() };
            m.raw[0x22] = 1;
            m.sync_raw();
            self.modes.push(m);
            if w < max_w && h < max_h {
                m.index = self.modes.len().trunc::<i32>();
                m.full_screen = false;
                m.sync_raw();
            }
            self.modes.push(m);
            if let Some(k) = WINDOWED_SIZES.iter().position(|&s| s == (w, h)) {
                present[k] = true;
            }
        }
        for (k, &(w, h)) in WINDOWED_SIZES.iter().enumerate() {
            if !present[k] && w < max_w && h < max_h {
                self.push_mode(w, h, 32, false);
            }
        }
        if max_w != 9999 {
            self.push_mode(max_w, max_h, 32, false);
        }
        self.modes.len().trunc::<u32>()
    }

    /// `cGDriver::GetVideoModeInfo(index`, mode).
    pub fn get_video_mode_info(&mut self, index: u32) -> Option<GDMode> {
        if let Some(m) = self.modes.get(index as usize) {
            Some(*m)
        } else {
            self.error = 2;
            None
        }
    }

    /// `cGDriver::SetVideoMode(mode`, window, windowed, flip). `create` makes
    /// the device context for the mode (`CreateSGLD3DXContext` →
    /// `MacOpenGL::InitializeOpenGL`) and returns its caps, or None.
    pub fn set_video_mode(&mut self, mode: i32, window: usize, _windowed: bool, flip: bool) -> bool
    where
        D: ContextFactory,
    {
        self.end_scene();
        if mode == -1 {
            if self.mode.index == -1 || self.window == 0 {
                return true;
            }
            self.destroy_viewport();
            self.window = 0;
            self.mode.index = -1;
            true
        } else {
            self.flip = flip;
            if (mode.wrap::<usize>()) < self.modes.len() && mode >= 0 {
                if self.mode.index != -1 {
                    self.set_video_mode(-1, 0, false, false);
                }
                self.mode = self.modes[mode.wrap::<usize>()];
                self.windowed = !self.mode.full_screen;
                self.window = window.max(1);
                if self.setup_viewport() {
                    return true;
                }
                self.destroy_viewport();
                self.window = 0;
                self.error = 6;
                self.mode.index = -1;
                false
            } else {
                self.error = 2;
                false
            }
        }
    }

    /// `cGDriver::SetupViewport`: context, device properties, texture and
    /// primitive managers, default state.
    fn setup_viewport(&mut self) -> bool
    where
        D: ContextFactory,
    {
        self.end_scene();
        let Some(caps) = self.dev.create_context(self.mode.width, self.mode.height, self.mode.depth, self.windowed)
        else {
            return false;
        };
        self.initialize_3d_environment();
        let formats = self.get_device_properties(&caps);
        let index = self.mode.index;
        if let Some(m) = self.modes.get(index.wrap::<usize>()) {
            self.mode = *m;
        }
        self.tex.init(&formats);
        // cPrimitiveManager::Init only: the manager starts at the first
        // Flush (which restarts a stopped one), so draws made before it are
        // dropped, as in the original.
        self.set_default_d3d_device_state();
        self.viewport_ready = true;
        self.caps = Some(caps);
        true
    }

    /// `cGDriver::GetDeviceProperties`: stage count, mode flags and the
    /// enumerated texture formats.
    fn get_device_properties(&mut self, caps: &DeviceCaps) -> Vec<FormatInfo> {
        self.num_stages = caps.max_texture_blend_stages;
        self.stages.resize(self.num_stages as usize, TextureStageData::default());
        let mut dxt = false;
        let formats: Vec<FormatInfo> =
            caps.texture_formats.iter().filter_map(|pf| tex_convert::surface_format_enumerator(pf, &mut dxt)).collect();
        if let Some(m) = self.modes.get_mut(self.mode.index.wrap::<usize>()) {
            m.raw[0x21] = u8::from(caps.stencil_caps != 0);
            m.raw[0x24..0x28].copy_from_slice(&caps.max_simultaneous_textures.to_le_bytes());
            m.raw[0x28] = u8::from(caps.max_simultaneous_textures > 1);
            m.raw[0x2b] = ((caps.raster_caps & 0xff) >> 7) as u8;
            m.raw[0x2d] = 0;
            m.raw[0x29] = 1;
            m.raw[0x2f] = (caps.texture_caps & 1) as u8;
            m.raw[0x30..0x34].copy_from_slice(&1u32.to_le_bytes());
            m.masks = caps.target_masks;
            if dxt {
                m.raw[0x2c] = 1;
            }
            m.flag_2d = m.raw[0x2d];
            m.flag_2e = m.raw[0x2e];
            m.sync_raw();
        }
        formats
    }

    /// The device-side half of `SetupViewport` for a context that already
    /// exists: stage count and mode flags from the caps, texture formats,
    /// texture and primitive managers (Init and Restart), default state.
    /// `orig_runner`'s recording harness sets a real cGDriver up the same
    /// way.
    pub fn attach_device(&mut self, caps: DeviceCaps, width: u32, height: u32)
    where
        D: ContextFactory,
    {
        self.screen_width = width;
        self.screen_height = height;
        self.viewport = [0, 0, width.cast_signed(), height.cast_signed()];
        self.num_stages = caps.max_texture_blend_stages;
        self.stages.resize(self.num_stages as usize, TextureStageData::default());
        self.mode.index = 0;
        self.mode.raw[0x21] = u8::from(caps.stencil_caps != 0);
        self.mode.raw[0x29] = 1;
        let mut dxt = false;
        let formats: Vec<FormatInfo> =
            caps.texture_formats.iter().filter_map(|pf| tex_convert::surface_format_enumerator(pf, &mut dxt)).collect();
        self.tex.init(&formats);
        self.restart_primitives();
        self.caps = Some(caps);
        self.set_default_d3d_device_state();
        self.viewport_ready = true;
    }

    /// `cPrimitiveManager::Restart` with the driver's device: Reset's
    /// `AllocateVertexBuffer` asks `TestCooperativeLevel` first.
    fn restart_primitives(&mut self)
    where
        D: ContextFactory,
    {
        let cooperative = self.dev.test_cooperative_level() >= 0;
        self.prims.start(cooperative);
    }

    /// `cGDriver::DestroyViewport`.
    fn destroy_viewport(&mut self)
    where
        D: ContextFactory,
    {
        self.end_scene();
        for s in 0..self.num_stages {
            d3d!(self).set_texture(s, None);
        }
        self.num_stages = 0;
        self.stages.clear();
        self.tex.shutdown();
        self.prims.stop();
        self.cleanup_3d_environment();
        self.viewport_ready = false;
    }

    /// `cGDriver::Cleanup3DEnvironment`: unbinds the textures of every blend
    /// stage of the caps, deletes the buffer regions and lets go of the
    /// context's surfaces (f298, f290, f2a0). The device, `IDirect3D7`,
    /// `IDirectDraw7` and context pointers it releases are `dev` here;
    /// releasing the context (f2e0, its last reference) runs
    /// `cSGLDX7D3DX::Shutdown` → `ShutdownDevice`. Public for the comparison
    /// with the original (`tests/orig_driver_lost.rs`).
    pub fn cleanup_3d_environment(&mut self)
    where
        D: ContextFactory,
    {
        let stages = self.caps.as_ref().map_or(0, |c| c.max_texture_blend_stages);
        if stages != 0 {
            d3d!(self).set_texture(0, None);
            for s in 1..stages {
                d3d!(self).set_texture(s, None);
            }
        }
        self.delete_all_buffer_regions();
        for s in [self.render_target.take(), self.primary.take(), self.z_buffer.take()].into_iter().flatten() {
            self.dev.release_surface(s);
        }
        self.dev.shutdown_device();
    }

    /// `cGDriver::Initialize3DEnvironment` (after the context exists): the
    /// context's primary and z buffer, the device's render target, then
    /// view, world and projection matrices and the first clear.
    fn initialize_3d_environment(&mut self)
    where
        D: ContextFactory,
    {
        self.device_stub = false;
        self.primary = self.dev.primary();
        self.z_buffer = self.dev.z_buffer();
        if let Some(old) = self.render_target.take() {
            self.dev.release_surface(old);
        }
        self.render_target = d3d!(self).get_render_target();
        self.screen_width = self.mode.width;
        self.screen_height = self.mode.height;
        self.viewport = [0, 0, self.mode.width.cast_signed(), self.mode.height.cast_signed()];
        d3d!(self).set_transform(d3d::ts::VIEW, &IDENTITY);
        self.matrix_mode(0);
        self.load_matrix(&IDENTITY);
        let mut proj = IDENTITY;
        proj[0] = 2.0 / self.screen_width.to_f32_lossy();
        proj[12] = -1.0;
        proj[13] = 1.0;
        proj[5] = -2.0 / self.screen_height.to_f32_lossy();
        proj[10] = -1.0;
        proj[15] = 1.0;
        self.matrix_mode(1);
        self.load_matrix(&proj);
        self.matrix_mode(0);
        self.clear(clear_mask::COLOR | clear_mask::DEPTH | clear_mask::STENCIL);
    }

    /// `cGDriver::SetDefaultD3DDeviceState`.
    pub fn set_default_d3d_device_state(&mut self) {
        let d = d3d!(self);
        for (s, v) in [
            (rs::CULLMODE, 1),
            (rs::DITHERENABLE, 1),
            (rs::COLORKEYENABLE, 0),
            (rs::SPECULARENABLE, 0),
            (rs::ALPHABLENDENABLE, 0),
            (rs::TEXTUREPERSPECTIVE, 1),
            (rs::ZWRITEENABLE, 1),
            (rs::ZFUNC, 4),
            (rs::ALPHATESTENABLE, 0),
            (rs::FOGENABLE, 0),
            (rs::FILLMODE, 3),
            (rs::STENCILENABLE, 0),
            (rs::STENCILFAIL, 1),
            (rs::STENCILZFAIL, 6),
            (rs::STENCILPASS, 1),
            (rs::STENCILFUNC, 8),
            (rs::STENCILREF, 1),
            (rs::STENCILMASK, 1),
            (rs::STENCILWRITEMASK, 1),
            (rs::TEXTUREFACTOR, 0xffff_ffff),
            (rs::AMBIENT, 0),
            (rs::LIGHTING, 0),
            (rs::AMBIENTMATERIALSOURCE, 1),
            (rs::DIFFUSEMATERIALSOURCE, 1),
            (rs::SPECULARMATERIALSOURCE, 0),
            (rs::COLORVERTEX, 1),
        ] {
            d.set_render_state(s, v);
        }
        self.lighting = false;
        self.clear_on_begin = false;
        self.vertex_colors = true;
        self.vertex_alpha = true;
        for (s, v) in [
            (tss::COLOROP, 2),
            (tss::ADDRESS, 1),
            (tss::TEXCOORDINDEX, 0),
            (tss::MAGFILTER, 1),
            (tss::MINFILTER, 1),
            (tss::MIPFILTER, 1),
            (tss::COLORARG1, 2),
            (tss::COLORARG2, 0),
            (tss::ALPHAOP, 2),
            (tss::ALPHAARG1, 2),
            (tss::ALPHAARG2, 0),
        ] {
            d.set_texture_stage_state(0, s, v);
        }
        d.set_texture_stage_state(1, tss::COLOROP, 1);
        d.set_texture(0, None);
        self.stages_dirty = true;
        for s in self.stages.iter_mut().take(self.num_stages as usize) {
            s.dirty = true;
        }
    }

    /// `cGDriver::BeginScene`: resets the stage shadows (the device keeps its
    /// state) and clears when f381 asks for it.
    pub fn begin_scene(&mut self) {
        if self.in_scene {
            return;
        }
        self.error = 0;
        let hr = d3d!(self).begin_scene();
        if hr == 0 {
            self.in_scene = true;
        } else {
            self.error = u32::from(hr != DDERR_SURFACELOST);
            if hr >= 0 || hr == -2005531912 {
                self.in_scene = true;
            }
        }
        for s in &mut self.stages {
            *s = TextureStageData::default();
        }
        if self.clear_on_begin {
            self.clear(clear_mask::COLOR);
        }
    }

    /// `cGDriver::EndScene`.
    pub fn end_scene(&mut self) {
        if !self.in_scene {
            return;
        }
        let hr = d3d!(self).end_scene();
        self.note(hr);
        self.in_scene = false;
    }

    // ------------------------------------------------------------------
    // Matrices
    // ------------------------------------------------------------------

    /// `cGDriver::MatrixMode`.
    pub fn matrix_mode(&mut self, target: u32) {
        self.matrix_mode = target;
    }

    /// `cGDriver::LoadMatrix`: MODELVIEW → D3D WORLD, PROJECTION → D3D
    /// PROJECTION; other targets are ignored.
    pub fn load_matrix(&mut self, m: &[f32; 16]) {
        self.flush_queue();
        let which = match self.matrix_mode {
            0 => d3d::ts::WORLD,
            1 => d3d::ts::PROJECTION,
            _ => return,
        };
        d3d!(self).set_transform(which, m);
    }

    /// `cGDriver::LoadIdentity`.
    pub fn load_identity(&mut self) {
        self.load_matrix(&IDENTITY);
    }

    // ------------------------------------------------------------------
    // Drawing
    // ------------------------------------------------------------------

    /// `cGDriver::ApplyTextureState`.
    pub fn apply_texture_state(&mut self) {
        if !self.stages_dirty {
            return;
        }
        for (i, s) in self.stages.iter_mut().enumerate() {
            if s.dirty {
                s.apply_state(i.trunc::<u32>(), d3d!(self), &self.tex);
            }
        }
        self.stages_dirty = false;
    }

    /// The draw calls apply dirty stages after flushing the queue.
    fn apply_stages_before_draw(&mut self, only_first_num_stages: bool) {
        if !self.stages_dirty {
            return;
        }
        self.flush_queue();
        let n = if only_first_num_stages { self.num_stages as usize } else { self.stages.len() };
        for i in 0..n.min(self.stages.len()) {
            if self.stages[i].dirty {
                let mut s = self.stages[i];
                s.apply_state(i.trunc::<u32>(), d3d!(self), &self.tex);
                self.stages[i] = s;
            }
        }
        self.stages_dirty = false;
    }

    /// `cGDriver::InterleavedArrays`. The pointer is kept and read by the
    /// next draws.
    pub fn interleaved_arrays(&mut self, format: u32, stride: i32, vertex_array: *const u8) {
        self.arrays_set = true;
        self.vertex_stride = stride;
        let s = vfmt::standard_vf_stride(format);
        self.vertex_standard_stride = s;
        if stride == 0 {
            self.vertex_stride = s;
        }
        self.vertex_format = format;
        self.vertex_data = vertex_array;
    }

    fn queue_result(&mut self, hr: i32) {
        if hr == DDERR_SURFACELOST {
            self.error = 0;
        } else {
            if hr == 0 {
                return;
            }
            self.error = 1;
        }
    }

    /// `cGDriver::DrawArrays`.
    ///
    /// # Safety
    /// The vertex array given to `InterleavedArrays` must hold `first + count`
    /// vertices.
    pub unsafe fn draw_arrays(&mut self, prim: u32, first: i32, count: i32) {
        if !self.prims.is_started() {
            return;
        }
        self.apply_stages_before_draw(true);
        if count <= 0 || prim > 7 {
            return;
        }
        let stride = self.vertex_stride;
        let Some((base, end)) = array_span(first, count, stride) else { return };
        // SAFETY: `vertex_data` is the array the caller set with its stride and keeps alive for the draw (set_vertex_buffer's
        // contract), covering vertices up to `end`.
        let all = unsafe { vertex_bytes(self.vertex_data, stride, end) };
        let data = all.get(base..).unwrap_or(&[]);
        let format = self.vertex_format;
        let mut dev_prim = 4;
        let mut index_count = 0u32;
        let mut indices = None;
        match prim {
            0 | 3 | 4 | 5 => dev_prim = LOOKUP_PRIMITIVE_TYPE[prim as usize],
            1 | 2 | 7 => {
                let n = u32::from((count.cast_unsigned()).wrapping_mul(3).wrapping_add(65530).trunc::<u16>());
                let at = self.prims.get_indices(d3d!(self), n);
                let mut generated = std::mem::take(&mut self.scratch);
                match prim {
                    1 => help::tri_list_for_triangle_strip(n.cast_signed(), &mut generated),
                    2 => help::tri_list_for_triangle_fan(n.cast_signed(), &mut generated),
                    _ => help::tri_list_for_quad_strip(count, &mut generated),
                }
                self.copy_generated(at, n as usize, &generated);
                self.scratch = generated;
                index_count = n;
                indices = Some(at);
            }
            _ => {
                let n = u32::from(((count.cast_unsigned() >> 1) * 3).trunc::<u16>());
                let at = self.prims.get_indices(d3d!(self), n);
                let mut generated = std::mem::take(&mut self.scratch);
                help::tri_list_for_quads(count, &mut generated);
                self.copy_generated(at, n as usize, &generated);
                self.scratch = generated;
                index_count = n;
                indices = Some(at);
            }
        }
        let hr = self.prims.queue(
            d3d!(self),
            format,
            dev_prim,
            stride.cast_unsigned(),
            0,
            count.cast_unsigned(),
            data,
            index_count,
            indices,
        );
        self.queue_result(hr);
    }

    /// Copies generated indices into the primitive manager's array (only
    /// the requested count; the generators may write a little more).
    fn copy_generated(&mut self, at: usize, n: usize, generated: &[u16]) {
        help::copy_zero_padded(self.prims.index_slice(at, n), generated);
    }

    /// `cGDriver::DrawElements`.
    ///
    /// # Safety
    /// The vertex array given to `InterleavedArrays` must hold every vertex
    /// the indices name.
    pub unsafe fn draw_elements(&mut self, prim: u32, count: i32, indices: GDIndices<'_>) {
        if !self.prims.is_started() {
            return;
        }
        self.apply_stages_before_draw(false);
        if count <= 0 || prim > 7 {
            return;
        }
        let format = self.vertex_format;
        let stride = self.vertex_stride;
        let mut generated = std::mem::take(&mut self.scratch);
        let (n, dev_prim, range) = match prim {
            0 | 3 | 4 | 5 => {
                let r = match indices {
                    GDIndices::U8(s) => help::convert_indices_to_u16(count, s, &mut generated),
                    GDIndices::U16(s) => help::convert_indices_to_u16(count, s, &mut generated),
                    GDIndices::U32(s) => help::convert_indices_to_u16(count, s, &mut generated),
                };
                (count.cast_unsigned(), LOOKUP_PRIMITIVE_TYPE[prim as usize], r)
            }
            1 | 2 | 7 => {
                let n = u32::from((count.cast_unsigned()).wrapping_mul(3).wrapping_add(65530).trunc::<u16>());
                let r = match (prim, indices) {
                    (1, GDIndices::U8(s)) => help::indexed_triangle_strip(count, s, &mut generated),
                    (1, GDIndices::U16(s)) => help::indexed_triangle_strip(count, s, &mut generated),
                    (1, GDIndices::U32(s)) => help::indexed_triangle_strip(count, s, &mut generated),
                    (2, GDIndices::U8(s)) => help::indexed_triangle_fan(count, s, &mut generated),
                    (2, GDIndices::U16(s)) => help::indexed_triangle_fan(count, s, &mut generated),
                    (2, GDIndices::U32(s)) => help::indexed_triangle_fan(count, s, &mut generated),
                    (_, GDIndices::U8(s)) => help::indexed_quad_strip(count, s, &mut generated),
                    (_, GDIndices::U16(s)) => help::indexed_quad_strip(count, s, &mut generated),
                    (_, GDIndices::U32(s)) => help::indexed_quad_strip(count, s, &mut generated),
                };
                (n, 4, r)
            }
            _ => {
                let n = u32::from(((count.cast_unsigned() >> 1) * 3).trunc::<u16>());
                let r = match indices {
                    GDIndices::U8(s) => help::indexed_quads(count, s, &mut generated),
                    GDIndices::U16(s) => help::indexed_quads_u16(count, s, &mut generated),
                    GDIndices::U32(s) => help::indexed_quads(count, s, &mut generated),
                };
                (n, 4, r)
            }
        };
        let at = self.prims.get_indices(d3d!(self), n);
        self.copy_generated(at, n as usize, &generated);
        self.scratch = generated;
        let min = range.min;
        let num_verts = 1u32.wrapping_sub(min).wrapping_add(range.max);
        let end = (min as usize).saturating_add(num_verts as usize);
        // SAFETY: as above, the array set by the caller covers vertices up to `end`.
        let data = unsafe { vertex_bytes(self.vertex_data, stride, end) };
        let hr =
            self.prims.queue(d3d!(self), format, dev_prim, stride.cast_unsigned(), min, num_verts, data, n, Some(at));
        self.queue_result(hr);
    }

    // ------------------------------------------------------------------
    // Clearing and fixed-function state
    // ------------------------------------------------------------------

    /// `cGDriver::Clear`: eGD mask bits 0x4000 colour, 0x1000 depth, 0x2000
    /// stencil (stencil dropped without device support).
    pub fn clear(&mut self, mask: u32) {
        self.flush_queue();
        let v = ((mask >> 11) & 6) | ((mask >> 14) & 1);
        let flags = if self.mode_byte(0x21) != 0 { v } else { v & 3 };
        let (c, z, s) = (self.clear_color, self.clear_depth, self.clear_stencil);
        d3d!(self).clear(flags, c, z, s.cast_unsigned());
    }

    fn mode_byte(&self, off: usize) -> u8 {
        self.mode.raw[off]
    }

    /// `cGDriver::ClearColor`.
    pub fn clear_color(&mut self, r: f32, g: f32, b: f32, a: f32) {
        self.clear_color = argb_from_floats(r, g, b, a);
    }

    /// `cGDriver::ClearDepth` (stored as a float).
    pub fn clear_depth(&mut self, depth: f64) {
        self.clear_depth = depth.to_f32_lossy();
    }

    /// `cGDriver::ClearStencil`.
    pub fn clear_stencil(&mut self, s: i32) {
        self.clear_stencil = s;
    }

    /// `cGDriver::ColorMask`: only flushes.
    pub fn color_mask(&mut self, _enable: bool) {
        self.flush_queue();
    }

    /// `cGDriver::DepthFunc`.
    pub fn depth_func(&mut self, func: u32) {
        self.flush_queue();
        d3d!(self).set_render_state(rs::ZFUNC, LOOKUP_COMPARE_FUNCTION[(func & 7) as usize]);
    }

    /// `cGDriver::DepthMask`.
    pub fn depth_mask(&mut self, enable: bool) {
        self.flush_queue();
        d3d!(self).set_render_state(rs::ZWRITEENABLE, u32::from(enable));
    }

    /// `cGDriver::StencilFunc` (error 3 without stencil support).
    pub fn stencil_func(&mut self, func: u32, reference: i32, mask: u32) {
        if self.mode_byte(0x21) == 0 {
            self.error = 3;
            return;
        }
        self.flush_queue();
        let hr = d3d!(self).set_render_state(rs::STENCILMASK, mask);
        self.note(hr);
        let hr = d3d!(self).set_render_state(rs::STENCILFUNC, LOOKUP_COMPARE_FUNCTION[(func & 7) as usize]);
        self.note(hr);
        let hr = d3d!(self).set_render_state(rs::STENCILREF, reference.cast_unsigned());
        self.note(hr);
    }

    /// `cGDriver::StencilMask`.
    pub fn stencil_mask(&mut self, mask: u32) {
        if self.mode_byte(0x21) == 0 {
            self.error = 3;
            return;
        }
        self.flush_queue();
        let hr = d3d!(self).set_render_state(rs::STENCILWRITEMASK, mask);
        self.note(hr);
    }

    /// `cGDriver::StencilOp`.
    pub fn stencil_op(&mut self, fail: u32, zfail: u32, zpass: u32) {
        if self.mode_byte(0x21) == 0 {
            self.error = 3;
            return;
        }
        self.flush_queue();
        for (s, v) in [(rs::STENCILFAIL, fail), (rs::STENCILZFAIL, zfail), (rs::STENCILPASS, zpass)] {
            let hr = d3d!(self).set_render_state(s, LOOKUP_STENCIL_OPERATION[(v & 7) as usize]);
            self.note(hr);
        }
    }

    /// `cGDriver::BlendFunc`.
    pub fn blend_func(&mut self, src: u32, dst: u32) {
        self.flush_queue();
        d3d!(self).set_render_state(rs::SRCBLEND, blend_value(src));
        d3d!(self).set_render_state(rs::DESTBLEND, blend_value(dst));
    }

    /// `cGDriver::AlphaFunc`: the reference goes through the float → byte
    /// conversion (no clamping).
    pub fn alpha_func(&mut self, func: u32, reference: f32) {
        self.flush_queue();
        d3d!(self).set_render_state(rs::ALPHAFUNC, LOOKUP_COMPARE_FUNCTION[(func & 7) as usize]);
        d3d!(self).set_render_state(rs::ALPHAREF, color_byte(reference));
    }

    /// `cGDriver::ShadeModel`.
    pub fn shade_model(&mut self, model: u32) {
        self.flush_queue();
        d3d!(self).set_render_state(rs::SHADEMODE, LOOKUP_SHADE_MODEL[(model & 1) as usize]);
    }

    /// `cGDriver::PolygonOffset` (`D3DRENDERSTATE_ZBIAS`).
    pub fn polygon_offset(&mut self, offset: u32) {
        let hr = self.flush_queue();
        self.note(hr);
        let hr = d3d!(self).set_render_state(rs::ZBIAS, offset);
        self.note(hr);
    }

    // ------------------------------------------------------------------
    // Blts: the six blt entry points only report "unsupported" (error 3); nothing is drawn or read.
    // ------------------------------------------------------------------

    /// `cGDriver::BitBlt`.
    pub fn bit_blt(&mut self) {
        self.error = 3;
    }

    /// `cGDriver::StretchBlt`.
    pub fn stretch_blt(&mut self) {
        self.error = 3;
    }

    /// `cGDriver::BitBltAlpha`.
    pub fn bit_blt_alpha(&mut self) {
        self.error = 3;
    }

    /// `cGDriver::StretchBltAlpha`.
    pub fn stretch_blt_alpha(&mut self) {
        self.error = 3;
    }

    /// `cGDriver::BitBltAlphaModulate`.
    pub fn bit_blt_alpha_modulate(&mut self) {
        self.error = 3;
    }

    /// `cGDriver::StretchBltAlphaModulate`.
    pub fn stretch_blt_alpha_modulate(&mut self) {
        self.error = 3;
    }

    // ------------------------------------------------------------------
    // Textures
    // ------------------------------------------------------------------

    fn cur_stage(&mut self) -> &mut TextureStageData {
        let s = self.stage as usize;
        if self.stages.len() <= s {
            self.stages.resize(s + 1, TextureStageData::default());
        }
        &mut self.stages[s]
    }

    /// `cGDriver::BindTexture`: binds to the current stage and takes the
    /// texture's own parameters (texture 0's when it has none).
    pub fn bind_texture(&mut self, target: u32, texture: u32) {
        if target != 0 {
            self.error = 1;
            return;
        }
        self.bound_by_bind_texture = true;
        let params =
            self.tex.get_texture_params(texture).or_else(|| self.tex.get_texture_params(0)).unwrap_or([0, 0, 3, 3]);
        let has_alpha = self.tex.has_alpha(texture);
        self.stages_dirty = true;
        let s = self.cur_stage();
        s.dirty = true;
        s.applied_env_mode = -1;
        s.params = params;
        s.texture = texture;
        s.has_alpha = has_alpha;
    }

    /// `cGDriver::SetTexture(texture`, stage).
    pub fn set_texture(&mut self, texture: u32, stage: u32) {
        let st = stage as usize;
        if self.stages.len() <= st {
            self.stages.resize(st + 1, TextureStageData::default());
        }
        if self.stages[st].texture == texture {
            return;
        }
        self.bound_by_bind_texture = false;
        self.stages_dirty = true;
        let has_alpha = self.tex.has_alpha(texture);
        let s = &mut self.stages[st];
        s.dirty = true;
        s.applied_env_mode = -1;
        s.texture = texture;
        s.has_alpha = has_alpha;
    }

    /// `cGDriver::GetTexture(stage)`.
    pub fn get_texture(&self, stage: u32) -> u32 {
        self.stages.get(stage as usize).map_or(0, |s| s.texture)
    }

    /// `cGDriver::CreateTexture(internalFormat`, width, height, levels, hints).
    pub fn create_texture(&mut self, internal_format: u32, width: u32, height: u32, levels: u32, hints: u32) -> u32 {
        let t = self.tex.new_texture();
        if !self.tex.create_texture(t, hints, internal_format, width, height, levels) {
            self.error = 3;
        }
        t
    }

    /// `cGDriver::LoadTextureLevel`.
    #[allow(clippy::too_many_arguments)]
    pub fn load_texture_level(
        &mut self,
        texture: u32,
        level: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        format: u32,
        data_type: u32,
        stride: u32,
        pixels: &[u8],
    ) -> bool {
        self.flush_queue();
        let ok = self.tex.load_texture_level(texture, level, x, y, width, height, format, data_type, stride, pixels);
        if !ok {
            self.error = 3;
        }
        ok
    }

    /// `cGDriver::TexImage2D`: (re)creates the texture bound to the current
    /// stage when it has no surface yet, then loads the level.
    #[allow(clippy::too_many_arguments)]
    pub fn tex_image_2d(
        &mut self,
        _target: u32,
        level: i32,
        internal_format: u32,
        width: i32,
        height: i32,
        _border: i32,
        format: u32,
        data_type: u32,
        pixels: Option<&[u8]>,
    ) {
        if width <= 0 || height <= 0 {
            self.error = 2;
            return;
        }
        let t = self.stages.get(self.stage as usize).map_or(0, |s| s.texture);
        if t == 0 {
            self.error = 2;
            return;
        }
        let stride = (if self.unpack_row_length == 0 { width } else { self.unpack_row_length }).cast_unsigned();
        if !self.tex.has_texture(t) {
            let hints = self.tex.texture_handle(t).map_or(0, |h| h.hints);
            if !self.tex.create_texture(t, hints, internal_format, width.cast_unsigned(), height.cast_unsigned(), 1) {
                self.error = 2;
                return;
            }
        }
        let ok = self.tex.load_texture_level(
            t,
            level.cast_unsigned(),
            0,
            0,
            width.cast_unsigned(),
            height.cast_unsigned(),
            format,
            data_type,
            stride,
            pixels.unwrap_or(&[]),
        );
        if !ok {
            self.error = 3;
        }
    }

    /// `cGDriver::PixelStore`: parameter 0 is the row length.
    pub fn pixel_store(&mut self, pname: u32, row_length: i32) {
        if pname == 0 {
            self.unpack_row_length = row_length;
        }
    }

    /// `cGDriver::GetInteger`: always the row length.
    pub fn get_integer(&self, _param: u32) -> i32 {
        self.unpack_row_length
    }

    /// `cGDriver::TexEnv(target`, param, mode): the current stage's env mode.
    pub fn tex_env_mode(&mut self, _target: u32, _param: u32, mode: u32) {
        self.stages_dirty = true;
        let s = self.cur_stage();
        s.dirty = true;
        s.env_mode = mode;
    }

    /// `cGDriver::TexEnv(target`, param, values): the texture factor
    /// (`D3DRENDERSTATE_TEXTUREFACTOR`) from an RGBA colour.
    pub fn tex_env_values(&mut self, _target: u32, _param: u32, values: &[f32]) {
        self.flush_queue();
        let c = argb_from_floats(values[0], values[1], values[2], values[3]);
        let hr = d3d!(self).set_render_state(rs::TEXTUREFACTOR, c);
        self.note(hr);
    }

    /// `cGDriver::TexParameter`.
    pub fn tex_parameter(&mut self, _target: u32, pname: u32, param_value: u32) {
        if self.bound_by_bind_texture {
            let t = self.stages.get(self.stage as usize).map_or(0, |s| s.texture);
            if !self.tex.set_texture_param(t, pname, param_value) {
                self.error = 1;
                return;
            }
        }
        if pname > 3 {
            return;
        }
        let s = self.cur_stage();
        if s.params[pname as usize] == param_value {
            return;
        }
        s.params[pname as usize] = param_value;
        s.dirty = true;
        self.stages_dirty = true;
    }

    /// `cGDriver::SetCombiner(combiner`, stage).
    pub fn set_combiner(&mut self, c: &GDCombiner, stage: u32) {
        self.flush_queue();
        let st = stage as usize;
        if self.stages.len() <= st {
            self.stages.resize(st + 1, TextureStageData::default());
        }
        self.stages_dirty = true;
        let s = &mut self.stages[st];
        s.env_mode = 4;
        s.dirty = true;
        let b = c.bytes;
        if b[0] == 255 {
            return;
        }
        s.combine_mode = [u32::from(b[0]), u32::from(b[4])];
        s.color_source = [u32::from(b[1] & 0xf), u32::from(b[2] & 0xf), u32::from(b[3] & 0xf)];
        s.alpha_source = [u32::from(b[5] & 0xf), u32::from(b[6] & 0xf), u32::from(b[7] & 0xf)];
        s.color_operand = [
            OPERAND_LOOKUP[(b[1] >> 4) as usize],
            OPERAND_LOOKUP[(b[2] >> 4) as usize],
            OPERAND_LOOKUP[(b[3] >> 4) as usize],
        ];
        s.alpha_operand = [
            OPERAND_LOOKUP[(b[5] >> 4) as usize + 4],
            OPERAND_LOOKUP[(b[6] >> 4) as usize + 4],
            OPERAND_LOOKUP[(b[7] >> 4) as usize + 4],
        ];
        s.scale = [u32::from(b[8]), u32::from(b[9])];
    }

    /// `cGDriver::GenTextures`.
    pub fn gen_textures(&mut self, out: &mut [u32]) {
        for o in out {
            *o = self.tex.new_texture();
        }
    }

    /// `cGDriver::DeleteTextures` (texture 0 is never freed; nothing happens
    /// before a device exists).
    pub fn delete_textures(&mut self, textures: &[u32]) {
        if !self.viewport_ready {
            return;
        }
        for &t in textures {
            if t != 0 {
                self.tex.free_texture(t);
            }
        }
    }

    /// `cGDriver::PrioritizeTextures`.
    pub fn prioritize_textures(&mut self, textures: &[u32], priorities: &[f32]) {
        for (&t, &p) in textures.iter().zip(priorities) {
            self.tex.set_priority(t, p);
        }
    }

    /// `cGDriver::AreTexturesResident`: writes `resident[i + 1]` (one past the
    /// slot of texture i, as the original does) and always returns true.
    pub fn are_textures_resident(&mut self, textures: &[u32], resident: &mut [bool]) -> bool {
        for (i, &t) in textures.iter().enumerate() {
            if let Some(r) = resident.get_mut(i + 1) {
                *r = self.tex.is_resident(t);
            }
        }
        true
    }

    // ------------------------------------------------------------------
    // Fog, multipliers, lighting
    // ------------------------------------------------------------------

    fn fog_supported(&self) -> bool {
        self.caps.as_ref().is_some_and(|c| c.reserved2 & 4 != 0)
    }

    /// `cGDriver::Fog(param`, mode): parameter 0 sets the vertex fog mode.
    pub fn fog_mode(&mut self, pname: u32, mode: u32) {
        self.flush_queue();
        if !self.fog_supported() {
            self.error = 3;
        } else if pname.wrapping_sub(1) < 4 {
            self.error = 1;
        } else if pname == 0 {
            let hr = d3d!(self)
                .set_render_state(rs::FOGVERTEXMODE, LOOKUP_FOG_MODE.get(mode as usize).copied().unwrap_or(0));
            self.note(hr);
        }
    }

    /// `cGDriver::Fog(param`, values): 1 colour, 2 density, 3 start, 4 end
    /// (the float bits go to the render state as they are).
    pub fn fog_values(&mut self, pname: u32, values: &[f32]) {
        self.flush_queue();
        let (state, value) = match pname {
            0 => {
                self.error = 1;
                return;
            }
            1 => (rs::FOGCOLOR, argb_from_floats(values[0], values[1], values[2], values[3])),
            2 => (rs::FOGDENSITY, values[0].to_bits()),
            3 => (rs::FOGSTART, values[0].to_bits()),
            4 => (rs::FOGEND, values[0].to_bits()),
            _ => return,
        };
        let hr = d3d!(self).set_render_state(state, value);
        self.note(hr);
    }

    fn ensure_lighting(&mut self) {
        if !self.lighting {
            self.lighting = true;
            let hr = d3d!(self).set_render_state(rs::LIGHTING, 1);
            self.note(hr);
        }
    }

    /// `cGDriver::ColorMultiplier`: turns lighting on, sets the material's
    /// ambient to white and the ambient light to the colour, so the lit
    /// colour is vertex colour × multiplier.
    pub fn color_multiplier(&mut self, r: f32, g: f32, b: f32) {
        self.flush_queue();
        self.ensure_lighting();
        self.material.ambient[0] = 1.0;
        self.material.ambient[1] = 1.0;
        self.material.ambient[2] = 1.0;
        let m = self.material;
        d3d!(self).set_material(&m);
        let c = (color_byte(r) << 16) | ((color_byte(g) << 8) & 0xffff) | (color_byte(b) & 0xff) | 0xff00_0000;
        let hr = d3d!(self).set_render_state(rs::AMBIENT, c);
        self.note(hr);
    }

    /// `cGDriver::AlphaMultiplier`: the material's diffuse alpha; below 1 the
    /// diffuse alpha comes from the material instead of the vertices.
    pub fn alpha_multiplier(&mut self, a: f32) {
        self.flush_queue();
        self.ensure_lighting();
        self.material.diffuse[3] = a;
        let m = self.material;
        let hr = d3d!(self).set_material(&m);
        self.note(hr);
        if a < 1.0 {
            d3d!(self).set_render_state(rs::DIFFUSEMATERIALSOURCE, 0);
        } else if self.vertex_alpha {
            d3d!(self).set_render_state(rs::DIFFUSEMATERIALSOURCE, 1);
        }
    }

    /// `cGDriver::EnableVertexColors(color`, alpha).
    pub fn enable_vertex_colors(&mut self, color: bool, alpha: bool) {
        self.flush_queue();
        self.vertex_colors = color;
        self.vertex_alpha = alpha;
        d3d!(self).set_render_state(rs::COLORVERTEX, 1);
        d3d!(self).set_render_state(rs::AMBIENTMATERIALSOURCE, u32::from(color));
        d3d!(self).set_render_state(rs::DIFFUSEMATERIALSOURCE, u32::from(alpha));
    }

    /// `cGDriver::EnableLighting`.
    pub fn enable_lighting(&mut self, enable: bool) {
        if self.lighting == enable {
            return;
        }
        self.lighting = enable;
        let hr = self.flush_queue();
        self.note(hr);
        let hr = d3d!(self).set_render_state(rs::LIGHTING, u32::from(enable));
        self.note(hr);
    }

    /// `cGDriver::EnableLight`.
    pub fn enable_light(&mut self, index: u32, enable: bool) {
        let hr = self.flush_queue();
        self.note(hr);
        let hr = d3d!(self).light_enable(index, enable);
        self.note(hr);
    }

    /// `cGDriver::LightModelAmbient` (alpha ignored, forced to 0xff).
    pub fn light_model_ambient(&mut self, r: f32, g: f32, b: f32, _a: f32) {
        let c = (color_byte(r) << 16) | ((color_byte(g) << 8) & 0xffff) | (color_byte(b) & 0xff) | 0xff00_0000;
        let hr = self.flush_queue();
        self.note(hr);
        let hr = d3d!(self).set_render_state(rs::AMBIENT, c);
        self.note(hr);
    }

    fn light_mut(&mut self, index: u32) -> &mut D3dLight {
        if self.lights.len() <= index as usize {
            self.lights.resize(index as usize + 1, D3dLight::default());
        }
        &mut self.lights[index as usize]
    }

    fn send_light(&mut self, index: u32) {
        let hr = self.flush_queue();
        self.note(hr);
        let l = Light7(self.lights[index as usize].words);
        let hr = d3d!(self).set_light(index, &l);
        self.note(hr);
    }

    /// `cGDriver::LightColor(index`, which, rgba): 0 ambient, 1 diffuse,
    /// 2 specular.
    pub fn light_color(&mut self, index: u32, which: u32, rgba: &[f32; 4]) {
        let at = match which {
            0 => Some(9),
            2 => Some(5),
            1 => Some(1),
            _ => None,
        };
        let l = self.light_mut(index);
        if let Some(at) = at {
            for (k, c) in rgba.iter().enumerate() {
                l.words[at + k] = c.to_bits();
            }
        }
        self.send_light(index);
    }

    /// `cGDriver::LightColor(index`, ambient, diffuse, specular).
    pub fn light_colors(
        &mut self,
        index: u32,
        ambient: Option<&[f32; 4]>,
        diffuse: Option<&[f32; 4]>,
        specular: Option<&[f32; 4]>,
    ) {
        let l = self.light_mut(index);
        for (at, c) in [(9usize, ambient), (1, diffuse), (5, specular)] {
            if let Some(c) = c {
                for (k, x) in c.iter().enumerate() {
                    l.words[at + k] = x.to_bits();
                }
            }
        }
        self.send_light(index);
    }

    /// `cGDriver::MaterialColor(which`, rgba): 0 ambient, 1 diffuse,
    /// 2 specular, 3 emissive, 4 power.
    pub fn material_color(&mut self, which: u32, rgba: &[f32; 4]) {
        match which {
            0 => self.material.ambient = *rgba,
            1 => self.material.diffuse = *rgba,
            2 => self.material.specular = *rgba,
            3 => self.material.emissive = *rgba,
            4 => self.material.power = rgba[0],
            _ => {}
        }
        let hr = self.flush_queue();
        self.note(hr);
        let m = self.material;
        let hr = d3d!(self).set_material(&m);
        self.note(hr);
    }

    /// `cGDriver::MaterialColor(ambient`, diffuse, specular, emissive, power):
    /// a negative power keeps the old one.
    pub fn material_colors(
        &mut self,
        ambient: Option<&[f32; 4]>,
        diffuse: Option<&[f32; 4]>,
        specular: Option<&[f32; 4]>,
        emissive: Option<&[f32; 4]>,
        power: f32,
    ) {
        if let Some(c) = ambient {
            self.material.ambient = *c;
        }
        if let Some(c) = diffuse {
            self.material.diffuse = *c;
        }
        if let Some(c) = specular {
            self.material.specular = *c;
        }
        if let Some(c) = emissive {
            self.material.emissive = *c;
        }
        if power >= 0.0 {
            self.material.power = power;
        }
        let hr = self.flush_queue();
        self.note(hr);
        let m = self.material;
        let hr = d3d!(self).set_material(&m);
        self.note(hr);
    }

    // ------------------------------------------------------------------
    // Enable / Disable
    // ------------------------------------------------------------------

    /// `cGDriver::Enable`.
    pub fn enable(&mut self, s: u32) {
        match s {
            state::CULL_FACE => {
                self.flush_queue();
                d3d!(self).set_render_state(rs::CULLMODE, 2);
            }
            state::TEXTURE_2D => {
                self.stages_dirty = true;
                let st = self.cur_stage();
                st.enabled = true;
                st.dirty = true;
            }
            7 => {}
            state::FOG => {
                if !self.fog_supported() {
                    return;
                }
                self.flush_queue();
                d3d!(self).set_render_state(rs::FOGENABLE, 1);
            }
            _ => {
                self.flush_queue();
                d3d!(self).set_render_state(LOOKUP_DRIVER_MODE[(s & 7) as usize], 1);
            }
        }
    }

    /// `cGDriver::Disable`.
    pub fn disable(&mut self, s: u32) {
        let hr = match s {
            state::CULL_FACE => {
                self.flush_queue();
                d3d!(self).set_render_state(rs::CULLMODE, 1)
            }
            state::TEXTURE_2D => {
                self.stages_dirty = true;
                let st = self.cur_stage();
                st.enabled = false;
                st.dirty = true;
                return;
            }
            state::FOG => {
                if !self.fog_supported() {
                    return;
                }
                self.flush_queue();
                d3d!(self).set_render_state(rs::FOGENABLE, 0)
            }
            7 => return,
            _ => {
                self.flush_queue();
                d3d!(self).set_render_state(LOOKUP_DRIVER_MODE[(s & 7) as usize], 0)
            }
        };
        self.error = u32::from(hr != DDERR_SURFACELOST && hr != 0);
    }

    /// `cGDriver::IsEnabled`. Asks the device; the Mac shim only answers for
    /// z, alpha test, blend, fog and cull — the latter as "cull mode is not
    /// NONE", which `IsEnabled` then inverts. For the states it does not
    /// answer the original reads an uninitialised stack word; false here.
    pub fn is_enabled(&mut self, s: u32) -> bool {
        if self.device_lost {
            return false;
        }
        match s {
            state::TEXTURE_2D => self.stages.get(self.stage as usize).is_some_and(|st| st.enabled),
            state::CULL_FACE => {
                let mut v = 1;
                d3d!(self).get_render_state(rs::CULLMODE, &mut v);
                v != 1
            }
            7 => true,
            _ => {
                let mut v = 0;
                d3d!(self).get_render_state(LOOKUP_DRIVER_MODE[(s & 7) as usize], &mut v);
                v == 1
            }
        }
    }

    /// `cGDriver::GetError`.
    pub fn get_error(&mut self) -> u32 {
        std::mem::take(&mut self.error)
    }

    // ------------------------------------------------------------------
    // Texture stages
    // ------------------------------------------------------------------

    /// `cGDriver::TexStage`.
    pub fn tex_stage(&mut self, stage: u32) {
        if self.num_stages > stage {
            self.stage = stage;
        } else {
            self.error = 2;
        }
    }

    /// `cGDriver::TexStageCoord`: `(mode << 4) | coordinate set`, mode 0
    /// pass-through, 1 camera-space position, 2 normal, 3 reflection.
    pub fn tex_stage_coord(&mut self, source: u32) {
        let mode = source.rotate_right(4) & 0x8fff_ffff;
        if mode > 3 {
            self.error = 2;
            return;
        }
        let hr = self.flush_queue();
        self.note(hr);
        let v = LOOKUP_TEXCOORD_SOURCE[mode as usize] | (source & 7);
        let hr = d3d!(self).set_texture_stage_state(self.stage, tss::TEXCOORDINDEX, v);
        self.note(hr);
    }

    /// `cGDriver::TexStageMatrix(matrix`, a, b, flags): identity (or null)
    /// disables the texture transform; anything else sets
    /// TEXTURETRANSFORMFLAGS = b | (flags & 2) << 7 (`D3DTTFF_PROJECTED`) and
    /// the stage's matrix. `a` is not used.
    pub fn tex_stage_matrix(&mut self, m: Option<&[f32; 16]>, _a: u32, b: u32, flags: u32) {
        let hr = self.flush_queue();
        self.note(hr);
        if let Some(m) = m
            && *m != IDENTITY
        {
            let v = ((flags & 2) << 7) | b;
            d3d!(self).set_texture_stage_state(self.stage, tss::TEXTURETRANSFORMFLAGS, v);
            d3d!(self).set_transform(self.stage + d3d::ts::TEXTURE0, m);
            return;
        }
        d3d!(self).set_texture_stage_state(self.stage, tss::TEXTURETRANSFORMFLAGS, 0);
    }

    fn combine_target(&mut self) -> Option<&mut TextureStageData> {
        if self.mode_byte(0x29) == 0 {
            self.error = 2;
            return None;
        }
        self.stages_dirty = true;
        let s = self.cur_stage();
        s.dirty = true;
        s.applied_env_mode = -1;
        Some(s)
    }

    /// `cGDriver::TexStageCombine(mode` param, mode).
    pub fn tex_stage_combine_mode(&mut self, stage_param: u32, mode: u32) {
        if let Some(s) = self.combine_target()
            && stage_param <= 1
        {
            s.combine_mode[stage_param as usize] = mode;
        }
    }

    /// `cGDriver::TexStageCombine(source` param, source): params 0-2 colour,
    /// 4-6 alpha. Works without combiner support.
    pub fn tex_stage_combine_source(&mut self, stage_param: u32, source: u32) {
        self.stages_dirty = true;
        let s = self.cur_stage();
        s.dirty = true;
        s.applied_env_mode = -1;
        match stage_param {
            0..=2 => s.color_source[stage_param as usize] = source,
            4..=6 => s.alpha_source[(stage_param - 4) as usize] = source,
            _ => {}
        }
    }

    /// `cGDriver::TexStageCombine(operand` param, eGDBlend).
    pub fn tex_stage_combine_operand(&mut self, stage_param: u32, operand: u32) {
        if let Some(s) = self.combine_target() {
            match stage_param {
                0..=2 => s.color_operand[stage_param as usize] = operand,
                4..=6 => s.alpha_operand[(stage_param - 4) as usize] = operand,
                _ => {}
            }
        }
    }

    /// `cGDriver::TexStageCombine(scale` param, scale).
    pub fn tex_stage_combine_scale(&mut self, stage_param: u32, scale: u32) {
        if let Some(s) = self.combine_target()
            && stage_param <= 1
        {
            s.scale[stage_param as usize] = scale;
        }
    }

    // ------------------------------------------------------------------
    // Viewport
    // ------------------------------------------------------------------

    /// `cGDriver::SetViewport()`: the whole screen, scissor off.
    pub fn set_viewport_full(&mut self) {
        let hr = self.flush_queue();
        self.note(hr);
        let (w, h) = (self.screen_width.cast_signed(), self.screen_height.cast_signed());
        self.dev.gl_viewport(0, 0, w, h);
        self.dev.gl_scissor_test(false);
        self.viewport = [0, 0, w, h];
    }

    /// `cGDriver::SetViewport(x`, y, w, h): GL viewport and scissor (in GL's
    /// bottom-up window coordinates, as the original passes them).
    pub fn set_viewport(&mut self, x: u32, y: u32, w: u32, h: u32) {
        let hr = self.flush_queue();
        self.note(hr);
        let (x, y, w, h) = (x.cast_signed(), y.cast_signed(), w.cast_signed(), h.cast_signed());
        self.dev.gl_viewport(x, y, w, h);
        self.dev.gl_scissor(x, y, w, h);
        self.dev.gl_scissor_test(true);
        self.viewport = [x, y, w, h];
    }

    /// `cGDriver::GetViewport`: the last viewport as a rectangle
    /// {x, y, x + w, y + h} (returned in rax:rdx).
    pub fn get_viewport(&self) -> framework::math::Rect {
        let [x, y, w, h] = self.viewport;
        framework::math::Rect::new(x, y, x.wrapping_add(w), y.wrapping_add(h))
    }

    // ------------------------------------------------------------------
    // End of frame
    // ------------------------------------------------------------------

    /// `cGDriver::Flush`, by `TestCooperativeLevel`'s answer and f2ed:
    ///
    /// - fine, not lost: draws the queue (`cPrimitiveManager::FlushScene`),
    ///   ends the scene, presents (`cSGLDX7D3DX::UpdateFrame` → Flip),
    ///   restarts the primitive manager if it is stopped, begins the next
    ///   scene;
    /// - failing, not lost yet: the device is lost. `MSG_GDRIVER_DEVICE_LOST`
    ///   is posted, the texture manager drops its surfaces, the primitive
    ///   manager stops, the device stub takes f288, the z buffer, primary
    ///   and render target are released and the context's device shut
    ///   down. Nothing else happens until `TestCooperativeLevel` succeeds
    ///   (the regions keep their saved surfaces);
    /// - failing while lost: nothing;
    /// - fine while lost: the restore. `cSGLDX7D3DX::ReinitDevice` makes a
    ///   new device; if it fails the scene is ended, the device shut down
    ///   again and the restore retried at the next Flush. Otherwise the
    ///   context's device, z buffer, primary and render target are taken,
    ///   the default device state set, the primitive manager restarted,
    ///   every sized texture given a new (blank) surface, and
    ///   `MSG_FLUSH_BUFFER_CACHES` (the graphic system reloads the buffer
    ///   caches' textures) and `MSG_GDRIVER_DEVICE_RESTORED` (the 3D view
    ///   redraws everything) posted. No scene is begun: the next Flush
    ///   presents first.
    pub fn flush(&mut self)
    where
        D: ContextFactory,
    {
        if self.dev.test_cooperative_level() < 0 {
            if self.device_lost {
                return;
            }
            self.device_lost = true;
            post_message(MSG_GDRIVER_DEVICE_LOST);
            self.tex.shutdown_device();
            self.prims.stop();
            self.device_stub = true;
            for s in [self.z_buffer.take(), self.primary.take(), self.render_target.take()].into_iter().flatten() {
                self.dev.release_surface(s);
            }
            self.dev.shutdown_device();
            return;
        }
        if !self.device_lost {
            let hr = self.prims.flush(d3d!(self));
            if hr < 0 {
                self.error = u32::from(hr != DDERR_SURFACELOST);
            }
            self.end_scene();
            self.dev.present();
            if !self.prims.is_started() {
                self.restart_primitives();
            }
            self.begin_scene();
            return;
        }
        if self.dev.reinit_device() < 0 {
            self.end_scene();
            self.dev.shutdown_device();
            return;
        }
        self.device_lost = false;
        self.device_stub = false;
        self.z_buffer = self.dev.z_buffer();
        self.primary = self.dev.primary();
        if let Some(old) = self.render_target.take() {
            self.dev.release_surface(old);
        }
        self.render_target = d3d!(self).get_render_target();
        self.set_default_d3d_device_state();
        if !self.prims.is_started() {
            self.restart_primitives();
        }
        self.tex.init_device();
        post_message(MSG_FLUSH_BUFFER_CACHES);
        post_message(MSG_GDRIVER_DEVICE_RESTORED);
    }

    /// `cGDriver::IsDeviceReady`.
    pub fn is_device_ready(&self) -> bool {
        !self.device_lost
    }
}

/// Posted by `cGDriver::Flush` when the device is lost (no game code
/// subscribes to it).
pub const MSG_GDRIVER_DEVICE_LOST: u32 = 0xaacb_92a3;
/// Posted by the restore first: the graphic system flushes the draw
/// system's buffer caches (their textures are blank on the new device);
/// TextureBindingFactory, GlyphTextureManagerImpl and Render3D
/// reload theirs.
pub const MSG_FLUSH_BUFFER_CACHES: u32 = crate::simgl::graphic_system::MSG_FLUSH_BUFFER_CACHES;
/// Posted last by the device restore, which forces a full redraw.
pub const MSG_GDRIVER_DEVICE_RESTORED: u32 = 0x6acb_92a9;

/// SysServPtr<MessageServer2Interface, 1696765127, 83526747>: the framework's message server,
/// looked up through the graphic crate's `GetSystemService` stand-in (`crate::services`).
pub type MessageServer = crate::services::MessageServer;

/// What Flush does with a message type: a new StandardMessage of that
/// type, MessagePost(msg, false), the driver's reference released. No
/// server, no message.
fn post_message(msg_type: u32) {
    crate::services::post_message(msg_type);
}

/// The byte offset of vertex `first` and the end vertex of a `DrawArrays` span. `None` for a negative `first` or a span that overflows.
fn array_span(first: i32, count: i32, stride: i32) -> Option<(usize, usize)> {
    let start = usize::try_from(first).ok()?;
    let end = usize::try_from(first.checked_add(count)?).ok()?;
    let base = start.checked_mul(usize::try_from(stride.max(0)).ok()?)?;
    Some((base, end))
}

/// Bytes of a vertex array from vertex 0 through vertex `end` (exclusive).
///
/// # Safety
/// `vertices` must be null or cover those bytes for as long as the slice is used.
unsafe fn vertex_bytes<'a>(vertices: *const u8, stride: i32, end: usize) -> &'a [u8] {
    if vertices.is_null() {
        return &[];
    }
    let Some(len) = vertex_len(stride, end) else { return &[] };
    // SAFETY: `vertices` is non-null (checked) and covers `len` bytes (the function's contract).
    unsafe { std::slice::from_raw_parts(vertices, len) }
}

/// Byte length of `end` vertices of `stride` bytes; None when it overflows or exceeds `isize::MAX`.
fn vertex_len(stride: i32, end: usize) -> Option<usize> {
    end.checked_mul(stride.max(0).wrap::<usize>()).filter(|&n| n <= isize::MAX.cast_unsigned())
}

/// eGDBlend → D3DBLEND (out-of-range values read past the table; 0 here).
fn blend_value(b: u32) -> u32 {
    LOOKUP_BLEND_MODE.get(b as usize).copied().unwrap_or(0)
}

/// What cGDriver needs beyond `IDirect3DDevice7` and `DirectDraw`: its
/// cISGLDX7D3DX context. Creating it for a mode (`CreateSGLD3DXContext` →
/// `MacOpenGL::InitializeOpenGL`, which also builds a fresh `CDirect3DDevice7`
/// and the primary, z buffer and back buffer surfaces), its surfaces,
/// presenting the back buffer (`cSGLDX7D3DX::UpdateFrame` → primary Flip →
/// `MacOpenGL::Flip`), and rebuilding or dropping the device around a loss.
pub trait ContextFactory: D3dDevice + DirectDraw {
    fn create_context(&mut self, width: u32, height: u32, depth: u32, windowed: bool) -> Option<DeviceCaps>;
    fn present(&mut self);
    /// `cSGLDX7D3DX::GetPrimary`.
    fn primary(&self) -> Option<DdSurfaceRef>;
    /// `cSGLDX7D3DX::GetZBuffer`.
    fn z_buffer(&self) -> Option<DdSurfaceRef>;
    /// `cSGLDX7D3DX::ReinitDevice`: `ShutdownDevice`, then
    /// `MacOpenGL::InitializeOpenGL` again for the same mode (new device,
    /// surfaces and context) and the device's D3D viewport; 0 or the
    /// failure.
    fn reinit_device(&mut self) -> i32;
    /// `cSGLDX7D3DX::ShutdownDevice` → `MacOpenGL::ShutdownOpenGL`: the device,
    /// the surfaces and the GL context are let go of.
    fn shutdown_device(&mut self);
}

impl ContextFactory for d3d::RecordingDevice {
    fn create_context(&mut self, width: u32, height: u32, depth: u32, windowed: bool) -> Option<DeviceCaps> {
        self.calls.push(format!("createcontext {width} {height} {depth} {}", u32::from(windowed)));
        self.make_context_surfaces(width, height, depth);
        Some(DeviceCaps::mac(depth))
    }
    fn present(&mut self) {
        self.calls.push("present".into());
    }
    fn primary(&self) -> Option<DdSurfaceRef> {
        self.primary.clone()
    }
    fn z_buffer(&self) -> Option<DdSurfaceRef> {
        self.z_buffer.clone()
    }
    /// Takes the next scripted result; on success the context has new
    /// surfaces (same descriptions, the next generation's names).
    fn reinit_device(&mut self) -> i32 {
        let hr = self.reinit_results.pop_front().unwrap_or(0);
        self.calls.push(format!("reinitdevice -> {hr}"));
        if hr >= 0 {
            let desc = self.render_target.as_ref().or(self.primary.as_ref()).map(|s| s.borrow().desc);
            self.generation += 1;
            if let Some(d) = desc {
                self.make_context_surfaces(d.width, d.height, d.pf.bits);
            }
        }
        hr
    }
    fn shutdown_device(&mut self) {
        self.calls.push("shutdowndevice".into());
    }
}

#[cfg(test)]
mod tests_draw_bounds {
    use super::*;

    #[test]
    fn array_span_rejects_negative_first_and_overflow() {
        assert_eq!(array_span(2, 3, 20), Some((40, 5)));
        assert_eq!(array_span(-1, 3, 20), None);
        assert_eq!(array_span(i32::MAX, 1, 20), None);
        assert_eq!(array_span(1, i32::MAX, 20), None);
    }

    #[test]
    fn vertex_bytes_overflowing_length_is_empty() {
        assert_eq!(vertex_len(20, usize::MAX), None);
        assert_eq!(vertex_len(-5, 10), Some(0));
        assert_eq!(vertex_len(20, 3), Some(60));
    }
}
