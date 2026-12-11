//! The Direct3D 7 boundary between the driver port (`nSGLDX7::cGDriver`) and
//! the Mac shim port: D3D7 constants as the two sides use them, and the
//! subset of `IDirect3DDevice7` the driver calls, as a trait. Splitting here,
//! where the original splits, lets the driver be checked call for call
//! against the original cGDriver driving a recording device in `orig_runner`.
//!
//! The `DirectDraw` side (`IDirectDraw7`, `IDirectDrawSurface7` for the
//! context's surfaces and the buffer regions' saved surfaces) is the
//! [`DirectDraw`] trait; surfaces are [`DdSurface`] data the device
//! operates on, as the shim's `CDirectDrawSurface7` does with its GL context.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use framework::math::Rect;

use super::surface::{TextureSurface, level_size_in_bytes};
use super::tex_convert::DdPixelFormat;
use super::vertex::CanonicalVertex;

/// D3DRENDERSTATETYPE values the driver and the Mac shim use.
pub mod rs {
    pub const TEXTUREPERSPECTIVE: u32 = 4;
    pub const ZENABLE: u32 = 7;
    pub const FILLMODE: u32 = 8;
    pub const SHADEMODE: u32 = 9;
    pub const ZWRITEENABLE: u32 = 14;
    pub const ALPHATESTENABLE: u32 = 15;
    pub const SRCBLEND: u32 = 19;
    pub const DESTBLEND: u32 = 20;
    pub const CULLMODE: u32 = 22;
    pub const ZFUNC: u32 = 23;
    pub const ALPHAREF: u32 = 24;
    pub const ALPHAFUNC: u32 = 25;
    pub const DITHERENABLE: u32 = 26;
    pub const ALPHABLENDENABLE: u32 = 27;
    pub const FOGENABLE: u32 = 28;
    pub const SPECULARENABLE: u32 = 29;
    pub const FOGCOLOR: u32 = 34;
    pub const FOGSTART: u32 = 36;
    pub const FOGEND: u32 = 37;
    pub const FOGDENSITY: u32 = 38;
    pub const COLORKEYENABLE: u32 = 41;
    pub const ZBIAS: u32 = 47;
    pub const STENCILENABLE: u32 = 52;
    pub const STENCILFAIL: u32 = 53;
    pub const STENCILZFAIL: u32 = 54;
    pub const STENCILPASS: u32 = 55;
    pub const STENCILFUNC: u32 = 56;
    pub const STENCILREF: u32 = 57;
    pub const STENCILMASK: u32 = 58;
    pub const STENCILWRITEMASK: u32 = 59;
    pub const TEXTUREFACTOR: u32 = 60;
    pub const LIGHTING: u32 = 137;
    pub const AMBIENT: u32 = 139;
    pub const FOGVERTEXMODE: u32 = 140;
    pub const COLORVERTEX: u32 = 141;
    pub const DIFFUSEMATERIALSOURCE: u32 = 145;
    pub const SPECULARMATERIALSOURCE: u32 = 146;
    pub const AMBIENTMATERIALSOURCE: u32 = 147;
}

/// D3DTEXTURESTAGESTATETYPE values.
pub mod tss {
    pub const COLOROP: u32 = 1;
    pub const COLORARG1: u32 = 2;
    pub const COLORARG2: u32 = 3;
    pub const ALPHAOP: u32 = 4;
    pub const ALPHAARG1: u32 = 5;
    pub const ALPHAARG2: u32 = 6;
    pub const TEXCOORDINDEX: u32 = 11;
    pub const ADDRESS: u32 = 12;
    pub const ADDRESSU: u32 = 13;
    pub const ADDRESSV: u32 = 14;
    pub const MAGFILTER: u32 = 16;
    pub const MINFILTER: u32 = 17;
    pub const MIPFILTER: u32 = 18;
    pub const TEXTURETRANSFORMFLAGS: u32 = 24;
}

/// D3DTEXTUREOP values.
pub mod top {
    pub const DISABLE: u32 = 1;
    pub const SELECTARG1: u32 = 2;
    pub const SELECTARG2: u32 = 3;
    pub const MODULATE: u32 = 4;
    pub const MODULATE2X: u32 = 5;
    pub const MODULATE4X: u32 = 6;
    pub const ADD: u32 = 7;
    pub const ADDSIGNED: u32 = 8;
    pub const ADDSIGNED2X: u32 = 9;
    pub const BLENDDIFFUSEALPHA: u32 = 12;
    pub const BLENDTEXTUREALPHA: u32 = 13;
    pub const BLENDFACTORALPHA: u32 = 14;
    pub const BLENDCURRENTALPHA: u32 = 16;
    pub const DOTPRODUCT3: u32 = 24;
}

/// D3DTA_* texture arguments.
pub mod ta {
    pub const DIFFUSE: u32 = 0;
    pub const CURRENT: u32 = 1;
    pub const TEXTURE: u32 = 2;
    pub const TFACTOR: u32 = 3;
    pub const COMPLEMENT: u32 = 0x10;
    pub const ALPHAREPLICATE: u32 = 0x20;
}

/// D3DPRIMITIVETYPE values.
pub mod pt {
    pub const POINTLIST: u32 = 1;
    pub const LINELIST: u32 = 2;
    pub const LINESTRIP: u32 = 3;
    pub const TRIANGLELIST: u32 = 4;
    pub const TRIANGLESTRIP: u32 = 5;
    pub const TRIANGLEFAN: u32 = 6;
}

/// D3DTRANSFORMSTATETYPE values.
pub mod ts {
    pub const WORLD: u32 = 1;
    pub const VIEW: u32 = 2;
    pub const PROJECTION: u32 = 3;
    pub const TEXTURE0: u32 = 16;
}

/// D3DCLEAR_* flags.
pub mod clear {
    pub const TARGET: u32 = 1;
    pub const ZBUFFER: u32 = 2;
    pub const STENCIL: u32 = 4;
}

/// `DDERR_SURFACELOST`, the one HRESULT the driver tells apart in its error
/// bookkeeping.
pub const DDERR_SURFACELOST: i32 = -2005532222;
/// `DDERR_WASSTILLDRAWING`: `CopyColorBuffer` locks again while it comes back.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const DDERR_WASSTILLDRAWING: i32 = 0x8876_021c_u32 as i32;
/// `DDERR_OUTOFVIDEOMEMORY`: `NewBufferRegion` evicts managed textures and
/// retries `CreateSurface` once.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const DDERR_OUTOFVIDEOMEMORY: i32 = 0x8876_017c_u32 as i32;
/// `DDERR_NOEXCLUSIVEMODE`: what `TestCooperativeLevel` reports for a lost
/// wgpu device or surface (`cGDriver::Flush` only looks at the sign).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const DDERR_NOEXCLUSIVEMODE: i32 = 0x8876_00e1_u32 as i32;
/// The failure `MacOpenGL::InitializeOpenGL` returns without a context.
pub const E_FAIL_INIT: i32 = -2147483640;

/// `DDLOCK_WAIT`
pub const DDLOCK_WAIT: u32 = 0x1;
/// `DDBLT_WAIT`
pub const DDBLT_WAIT: u32 = 0x0100_0000;

/// DDSURFACEDESC2 dwFlags bits.
pub mod ddsd {
    pub const CAPS: u32 = 0x1;
    pub const HEIGHT: u32 = 0x2;
    pub const WIDTH: u32 = 0x4;
    pub const PITCH: u32 = 0x8;
    pub const BACKBUFFERCOUNT: u32 = 0x20;
    pub const LPSURFACE: u32 = 0x800;
    pub const PIXELFORMAT: u32 = 0x1000;
    pub const MIPMAPCOUNT: u32 = 0x20000;
    pub const LINEARSIZE: u32 = 0x80000;
}

/// DDSCAPS2 dwCaps bits.
pub mod ddscaps {
    pub const BACKBUFFER: u32 = 0x4;
    pub const OFFSCREENPLAIN: u32 = 0x40;
    pub const PRIMARYSURFACE: u32 = 0x200;
    pub const SYSTEMMEMORY: u32 = 0x800;
    pub const TEXTURE: u32 = 0x1000;
    pub const DEVICE_3D: u32 = 0x2000;
    pub const VIDEOMEMORY: u32 = 0x4000;
    pub const ZBUFFER: u32 = 0x20000;
}

/// `DDPF_ZBUFFER`
pub const DDPF_ZBUFFER: u32 = 0x400;

/// DDSURFACEDESC2 (136 bytes in the 64-bit Mac build): the fields the
/// driver and the shim read or write.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurfaceDesc2 {
    /// dwSize
    pub size: u32,
    /// dwFlags (DDSD_*)
    pub flags: u32,
    pub height: u32,
    pub width: u32,
    /// lPitch (dwLinearSize for `FourCC` formats).
    pub pitch: i32,
    pub back_buffer_count: u32,
    pub mip_count: u32,
    /// lpSurface, as a byte offset into the surface's memory.
    pub surface: usize,
    pub pf: DdPixelFormat,
    /// ddsCaps.dwCaps (DDSCAPS_*).
    pub caps: u32,
}

/// What the shim's `CDirectDrawSurface7` constructor makes of a description
/// (its fc field, which Blt and Lock switch on).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind {
    /// None of the caps below: memory, no behaviour.
    Plain = 0,
    /// 3D device + primary: the window (no memory; Flip presents).
    Primary = 1,
    /// 3D device + z buffer: the context's depth buffer (no memory).
    DeviceZBuffer = 2,
    /// 3D device + back buffer: the context's colour buffer, with memory
    /// Lock reads the frame buffer into.
    BackBuffer = 3,
    /// A texture (`TextureSurface`, not a `DdSurface`).
    Texture = 4,
    /// Off-screen plain memory: a saved colour region.
    OffscreenPlain = 5,
    /// A z buffer of plain memory: a saved depth region.
    ZBuffer = 6,
}

impl SurfaceKind {
    /// `CDirectDrawSurface7::CDirectDrawSurface7`: the kind for `caps`, and
    /// whether the surface gets memory (`GetImageSizeInBytes` of the
    /// description).
    pub fn for_caps(caps: u32) -> (SurfaceKind, bool) {
        if caps & ddscaps::DEVICE_3D != 0 {
            if caps & ddscaps::PRIMARYSURFACE != 0 {
                (SurfaceKind::Primary, false)
            } else if caps & ddscaps::ZBUFFER != 0 {
                (SurfaceKind::DeviceZBuffer, false)
            } else if caps & ddscaps::BACKBUFFER != 0 {
                (SurfaceKind::BackBuffer, true)
            } else {
                (SurfaceKind::Plain, false)
            }
        } else if caps & ddscaps::TEXTURE != 0 {
            (SurfaceKind::Texture, true)
        } else if caps & ddscaps::OFFSCREENPLAIN != 0 {
            (SurfaceKind::OffscreenPlain, true)
        } else if caps & ddscaps::ZBUFFER != 0 {
            (SurfaceKind::ZBuffer, true)
        } else {
            (SurfaceKind::Plain, true)
        }
    }
}

/// A `DirectDraw` surface that is not a texture: the context's primary,
/// back buffer and z buffer, and the buffer regions' saved surfaces.
#[derive(Clone, Debug)]
pub struct DdSurface {
    /// Names the surface in call recordings.
    pub name: String,
    /// f18: the description the constructor copied.
    pub desc: SurfaceDesc2,
    /// fc
    pub kind: SurfaceKind,
    /// fa8: the image (all levels), empty for the kinds without memory.
    /// The shim's new[] leaves it uninitialised; zero here.
    pub memory: Vec<u8>,
    /// f10: the level `GetAttachedSurface` advanced to (Unlock resets it).
    pub level: u32,
}

/// A surface as the driver holds it (an `IDirectDrawSurface7`*).
pub type DdSurfaceRef = Rc<RefCell<DdSurface>>;

impl DdSurface {
    /// `CDirectDrawSurface7::CDirectDrawSurface7` for a non-texture surface.
    pub fn new(name: impl Into<String>, desc: &SurfaceDesc2) -> DdSurface {
        let (kind, has_memory) = SurfaceKind::for_caps(desc.caps);
        let size = if has_memory { image_size_in_bytes(desc) } else { 0 };
        DdSurface { name: name.into(), desc: *desc, kind, memory: vec![0; size], level: 0 }
    }

    /// The same, as the shared handle.
    pub fn new_ref(name: impl Into<String>, desc: &SurfaceDesc2) -> DdSurfaceRef {
        Rc::new(RefCell::new(DdSurface::new(name, desc)))
    }
}

/// `CDirectDrawSurface7::GetImageSizeInBytes`: every level the description
/// holds (one without `DDSD_MIPMAPCOUNT`), each at least 1×1.
pub fn image_size_in_bytes(desc: &SurfaceDesc2) -> usize {
    let levels = if desc.flags & ddsd::MIPMAPCOUNT != 0 { desc.mip_count } else { 1 };
    if levels == 0 {
        return 0;
    }
    let (mut w, mut h) = (desc.width, desc.height);
    let mut total = 0;
    let mut level = 1;
    while w | h != 0 {
        let (lw, lh) = (w.max(1), h.max(1));
        total += level_size_in_bytes(lw, lh, &desc.pf);
        if level >= levels {
            break;
        }
        w = lw >> 1;
        h = lh >> 1;
        level += 1;
    }
    total
}

/// D3DMATERIAL7: diffuse, ambient, specular, emissive (RGBA each), power.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Material7 {
    pub diffuse: [f32; 4],
    pub ambient: [f32; 4],
    pub specular: [f32; 4],
    pub emissive: [f32; 4],
    pub power: f32,
}

impl Material7 {
    /// The 17 floats in memory order.
    pub fn floats(&self) -> [f32; 17] {
        let mut f = [0.0; 17];
        f[0..4].copy_from_slice(&self.diffuse);
        f[4..8].copy_from_slice(&self.ambient);
        f[8..12].copy_from_slice(&self.specular);
        f[12..16].copy_from_slice(&self.emissive);
        f[16] = self.power;
        f
    }
}

/// D3DLIGHT7 (104 bytes) as 26 32-bit words: type, diffuse[4], specular[4],
/// ambient[4], position[3], direction[3], range, falloff, attenuation[3],
/// theta, phi.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Light7(pub [u32; 26]);

/// A texture surface as the device sees it (`IDirectDrawSurface7` of a
/// texture).
pub type SurfaceRef = Rc<RefCell<TextureSurface>>;

/// The `IDirect3DDevice7` methods `nSGLDX7::cGDriver` calls, plus the GL calls
/// it makes directly on the Mac (`cGDriver::SetViewport`). Return values are
/// HRESULTs; the Mac device always returns 0.
pub trait D3dDevice {
    fn set_render_state(&mut self, state: u32, value: u32) -> i32;
    /// The Mac shim only writes `value` for the states it knows
    /// (`CDirect3DDevice7::GetRenderState`); others leave it untouched.
    fn get_render_state(&mut self, state: u32, value: &mut u32) -> i32;
    fn set_texture_stage_state(&mut self, stage: u32, state: u32, value: u32) -> i32;
    fn set_texture(&mut self, stage: u32, surface: Option<&SurfaceRef>) -> i32;
    fn set_transform(&mut self, which: u32, m: &[f32; 16]) -> i32;
    fn set_material(&mut self, m: &Material7) -> i32;
    fn set_light(&mut self, index: u32, light: &Light7) -> i32;
    fn light_enable(&mut self, index: u32, enable: bool) -> i32;
    fn clear(&mut self, flags: u32, color: u32, z: f32, stencil: u32) -> i32;
    fn draw_primitive_vb(&mut self, prim: u32, vb: &[CanonicalVertex], start: u32, count: u32) -> i32;
    fn draw_indexed_primitive_vb(
        &mut self,
        prim: u32,
        vb: &[CanonicalVertex],
        start: u32,
        count: u32,
        indices: &[u16],
    ) -> i32;
    fn begin_scene(&mut self) -> i32;
    fn end_scene(&mut self) -> i32;
    /// `GetRenderTarget`: the colour surface the device draws to (`AddRef`'d
    /// in the original).
    fn get_render_target(&mut self) -> Option<DdSurfaceRef>;
    /// glViewport, called by `cGDriver::SetViewport`.
    fn gl_viewport(&mut self, x: i32, y: i32, w: i32, h: i32);
    /// glScissor, called by `cGDriver::SetViewport(x`, y, w, h).
    fn gl_scissor(&mut self, x: i32, y: i32, w: i32, h: i32);
    /// `glEnable/glDisable(GL_SCISSOR_TEST)`, called by `cGDriver::SetViewport`.
    fn gl_scissor_test(&mut self, enable: bool);
}

/// The `DirectDraw` calls cGDriver makes besides the device's: on its
/// `IDirectDraw7` (f278: `TestCooperativeLevel`, `CreateSurface`), its
/// `IDirect3D7` (f280: `EvictManagedTextures`) and the `IDirectDrawSurface7s` it
/// holds (the context's surfaces and the buffer regions' saved ones).
/// Surface methods take the surface they are called on.
pub trait DirectDraw {
    /// `IDirectDraw7::TestCooperativeLevel` (negative: the device is lost).
    fn test_cooperative_level(&mut self) -> i32;
    /// `IDirectDraw7::CreateSurface`.
    fn create_surface(&mut self, desc: &SurfaceDesc2) -> Result<DdSurfaceRef, i32>;
    /// `IDirect3D7::EvictManagedTextures`.
    fn evict_managed_textures(&mut self) -> i32;
    /// `IDirectDrawSurface7::GetPixelFormat`.
    fn get_pixel_format(&mut self, surface: &DdSurfaceRef, pf: &mut DdPixelFormat) -> i32;
    /// `IDirectDrawSurface7::GetSurfaceDesc`.
    fn get_surface_desc(&mut self, surface: &DdSurfaceRef, desc: &mut SurfaceDesc2) -> i32;
    /// `IDirectDrawSurface7::Lock(rect`, desc, flags, NULL); `desc.surface`
    /// is set to the offset of the locked pixels in the surface's memory.
    fn lock_surface(&mut self, surface: &DdSurfaceRef, rect: Option<&Rect>, desc: &mut SurfaceDesc2, flags: u32)
    -> i32;
    /// `IDirectDrawSurface7::Unlock(NULL)`.
    fn unlock_surface(&mut self, surface: &DdSurfaceRef) -> i32;
    /// `IDirectDrawSurface7::Blt(dstRect`, src, srcRect, flags, NULL) on `dst`.
    fn blt_surface(
        &mut self,
        dst: &DdSurfaceRef,
        dst_rect: &Rect,
        src: &DdSurfaceRef,
        src_rect: &Rect,
        flags: u32,
    ) -> i32;
    /// `IUnknown::Release` of a surface the driver lets go of.
    fn release_surface(&mut self, surface: DdSurfaceRef);
}

/// What cSGLDX7Direct3DDevice7Stub's getters answer (`movl $0x80000001`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const STUB_NOT_IMPLEMENTED: i32 = 0x8000_0001u32 as i32;

/// Stub Direct3D device swapped in while the real device is lost; the flush path installs it.
/// Every method does nothing.
/// `GetRenderState` returns 0x80000001, as do `GetMaterial`, `GetLight`, `GetClipStatus`, `GetTexture`, `GetTextureStageState`, `GetClipPlane`, `GetInfo`, and Create / Capture / `DeleteStateBlock`. Only `GetRenderState` is actually called through this stub.
/// Every other method returns 0, including `GetRenderTarget`, `GetTransform`, `GetViewport`, `GetLightEnable`, and Begin / End / `ApplyStateBlock`.
/// The getters leave their out parameters untouched.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceStub;

impl D3dDevice for DeviceStub {
    fn set_render_state(&mut self, _state: u32, _value: u32) -> i32 {
        0
    }
    fn get_render_state(&mut self, _state: u32, _value: &mut u32) -> i32 {
        STUB_NOT_IMPLEMENTED
    }
    fn set_texture_stage_state(&mut self, _stage: u32, _state: u32, _value: u32) -> i32 {
        0
    }
    fn set_texture(&mut self, _stage: u32, _surface: Option<&SurfaceRef>) -> i32 {
        0
    }
    fn set_transform(&mut self, _which: u32, _m: &[f32; 16]) -> i32 {
        0
    }
    fn set_material(&mut self, _m: &Material7) -> i32 {
        0
    }
    fn set_light(&mut self, _index: u32, _light: &Light7) -> i32 {
        0
    }
    fn light_enable(&mut self, _index: u32, _enable: bool) -> i32 {
        0
    }
    fn clear(&mut self, _flags: u32, _color: u32, _z: f32, _stencil: u32) -> i32 {
        0
    }
    fn draw_primitive_vb(&mut self, _prim: u32, _vb: &[CanonicalVertex], _start: u32, _count: u32) -> i32 {
        0
    }
    fn draw_indexed_primitive_vb(
        &mut self,
        _prim: u32,
        _vb: &[CanonicalVertex],
        _start: u32,
        _count: u32,
        _indices: &[u16],
    ) -> i32 {
        0
    }
    fn begin_scene(&mut self) -> i32 {
        0
    }
    fn end_scene(&mut self) -> i32 {
        0
    }
    fn get_render_target(&mut self) -> Option<DdSurfaceRef> {
        None
    }
    /// The GL calls are cGDriver's own, made on the GL context whatever
    /// f288 holds; they never reach the stub.
    fn gl_viewport(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}
    fn gl_scissor(&mut self, _x: i32, _y: i32, _w: i32, _h: i32) {}
    fn gl_scissor_test(&mut self, _enable: bool) {}
}

/// One recorded device call, in the textual form the `orig_runner` prints.
pub fn hex_f32(v: f32) -> String {
    format!("{:08x}", v.to_bits())
}

/// FNV-1a over bytes.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// A device that records every call as a line of text. `GetRenderState`
/// answers like the Mac shim (enabled-or-not for z, alpha test, blend and
/// fog; culling-or-not for the cull mode; nothing for other states).
/// Texture surfaces are identified by the texture handle they were created
/// for, `DirectDraw` surfaces by their name.
///
/// The `DirectDraw` side mirrors the fake objects of `orig_runner`'s
/// `drv_driver.c`: the context's surfaces are whatever `primary`, `z_buffer`
/// and `render_target` hold (`ReinitDevice` makes fresh ones, named with a
/// generation suffix), created surfaces are named s1, s2, …, and the
/// HRESULTs of Lock, `CreateSurface`, `TestCooperativeLevel` and `ReinitDevice`
/// come from the scripts (0 once a script is empty).
#[derive(Default)]
pub struct RecordingDevice {
    pub calls: Vec<String>,
    /// The render states set so far.
    pub render_states: framework::collections::HashMap<u32, u32>,
    /// `cISGLDX7D3DX::GetPrimary` / `GetZBuffer` and the device's render target.
    pub primary: Option<DdSurfaceRef>,
    pub z_buffer: Option<DdSurfaceRef>,
    pub render_target: Option<DdSurfaceRef>,
    pub lock_results: VecDeque<i32>,
    pub create_results: VecDeque<i32>,
    pub cooperative_levels: VecDeque<i32>,
    pub reinit_results: VecDeque<i32>,
    /// Surfaces `CreateSurface` made so far.
    pub created: u32,
    /// Successful `ReinitDevice` calls so far.
    pub generation: u32,
}

impl RecordingDevice {
    fn rec(&mut self, s: String) {
        self.calls.push(s);
    }

    /// Gives the device the context surfaces `MacOpenGL::InitializeOpenGL`
    /// makes for a `width`×`height` mode of `depth` bits (named pri, zb and
    /// rt, plus the generation from the second set on).
    pub fn make_context_surfaces(&mut self, width: u32, height: u32, depth: u32) {
        let [pri, zb, rt] = super::mac_device::context_surface_descs(width, height, depth);
        let suffix = if self.generation == 0 { String::new() } else { (self.generation + 1).to_string() };
        self.primary = Some(DdSurface::new_ref(format!("pri{suffix}"), &pri));
        self.z_buffer = Some(DdSurface::new_ref(format!("zb{suffix}"), &zb));
        self.render_target = Some(DdSurface::new_ref(format!("rt{suffix}"), &rt));
    }
}

fn name_of(s: &DdSurfaceRef) -> String {
    s.borrow().name.clone()
}

fn rect_str(r: &Rect) -> String {
    format!("{} {} {} {}", r.left, r.top, r.right, r.bottom)
}

impl DirectDraw for RecordingDevice {
    fn test_cooperative_level(&mut self) -> i32 {
        let hr = self.cooperative_levels.pop_front().unwrap_or(0);
        self.rec(format!("testcooperativelevel -> {hr}"));
        hr
    }
    fn create_surface(&mut self, d: &SurfaceDesc2) -> Result<DdSurfaceRef, i32> {
        let hr = self.create_results.pop_front().unwrap_or(0);
        let pf = &d.pf;
        let head = format!(
            "createsurface {:08x} {} {} {:08x} pf {} {:08x} {:08x} {} {:08x} {:08x} {:08x} {:08x}",
            d.flags, d.height, d.width, d.caps, pf.size, pf.flags, pf.fourcc, pf.bits, pf.r, pf.g, pf.b, pf.a
        );
        if hr < 0 {
            self.rec(format!("{head} -> {hr}"));
            return Err(hr);
        }
        self.created += 1;
        let name = format!("s{}", self.created);
        self.rec(format!("{head} -> {name}"));
        Ok(DdSurface::new_ref(name, d))
    }
    fn evict_managed_textures(&mut self) -> i32 {
        self.rec("evictmanagedtextures".into());
        0
    }
    fn get_pixel_format(&mut self, s: &DdSurfaceRef, pf: &mut DdPixelFormat) -> i32 {
        self.rec(format!("getpixelformat {}", name_of(s)));
        *pf = s.borrow().desc.pf;
        0
    }
    fn get_surface_desc(&mut self, s: &DdSurfaceRef, desc: &mut SurfaceDesc2) -> i32 {
        self.rec(format!("getsurfacedesc {}", name_of(s)));
        *desc = s.borrow().desc;
        0
    }
    /// Lock: the surface's whole memory, pitch from the pixel format (the
    /// shim's rule); the rectangle is not used by the driver's locks.
    fn lock_surface(&mut self, s: &DdSurfaceRef, _rect: Option<&Rect>, desc: &mut SurfaceDesc2, flags: u32) -> i32 {
        let hr = self.lock_results.pop_front().unwrap_or(0);
        self.rec(format!("lock {} {flags} -> {hr}", name_of(s)));
        if hr >= 0 {
            let d = s.borrow().desc;
            *desc = d;
            desc.flags |= ddsd::PITCH | ddsd::LPSURFACE;
            desc.pitch = ((d.pf.bits * d.width) >> 3).cast_signed();
            desc.surface = 0;
        }
        hr
    }
    fn unlock_surface(&mut self, s: &DdSurfaceRef) -> i32 {
        self.rec(format!("unlock {}", name_of(s)));
        s.borrow_mut().level = 0;
        0
    }
    fn blt_surface(
        &mut self,
        dst: &DdSurfaceRef,
        dst_rect: &Rect,
        src: &DdSurfaceRef,
        src_rect: &Rect,
        flags: u32,
    ) -> i32 {
        let line =
            format!("blt {} {} {} {} {flags:08x}", name_of(dst), rect_str(dst_rect), name_of(src), rect_str(src_rect));
        self.rec(line);
        0
    }
    fn release_surface(&mut self, s: DdSurfaceRef) {
        self.rec(format!("release {}", name_of(&s)));
    }
}

impl D3dDevice for RecordingDevice {
    fn set_render_state(&mut self, state: u32, value: u32) -> i32 {
        self.render_states.insert(state, value);
        self.rec(format!("rs {state} {value}"));
        0
    }
    fn get_render_state(&mut self, state: u32, value: &mut u32) -> i32 {
        self.rec(format!("getrs {state}"));
        if state <= 28 {
            let v = self.render_states.get(&state).copied().unwrap_or(0xcccc_cccc);
            if (0x1800_8080u32 >> state) & 1 != 0 {
                *value = u32::from(v != 0);
            } else if state == rs::CULLMODE {
                *value = u32::from(v != 1);
            }
        }
        0
    }
    fn set_texture_stage_state(&mut self, stage: u32, state: u32, value: u32) -> i32 {
        self.rec(format!("tss {stage} {state} {value}"));
        0
    }
    fn set_texture(&mut self, stage: u32, surface: Option<&SurfaceRef>) -> i32 {
        let id = surface.map_or(-1i64, |s| i64::from(s.borrow().debug_id));
        self.rec(format!("settex {stage} {id}"));
        0
    }
    fn set_transform(&mut self, which: u32, m: &[f32; 16]) -> i32 {
        let v: Vec<String> = m.iter().map(|&f| hex_f32(f)).collect();
        self.rec(format!("xform {which} {}", v.join(" ")));
        0
    }
    fn set_material(&mut self, m: &Material7) -> i32 {
        let v: Vec<String> = m.floats().iter().map(|&f| hex_f32(f)).collect();
        self.rec(format!("material {}", v.join(" ")));
        0
    }
    fn set_light(&mut self, index: u32, light: &Light7) -> i32 {
        let v: Vec<String> = light.0.iter().map(|w| format!("{w:08x}")).collect();
        self.rec(format!("light {index} {}", v.join(" ")));
        0
    }
    fn light_enable(&mut self, index: u32, enable: bool) -> i32 {
        self.rec(format!("lightenable {index} {}", u32::from(enable)));
        0
    }
    fn clear(&mut self, flags: u32, color: u32, z: f32, stencil: u32) -> i32 {
        self.rec(format!("clear {flags} {color:08x} {} {stencil}", hex_f32(z)));
        0
    }
    fn draw_primitive_vb(&mut self, prim: u32, vb: &[CanonicalVertex], start: u32, count: u32) -> i32 {
        let end = (start + count) as usize;
        let h = fnv1a(bytemuck::cast_slice(&vb[start as usize..end.min(vb.len())]));
        self.rec(format!("draw {prim} {start} {count} {h:016x}"));
        0
    }
    fn draw_indexed_primitive_vb(
        &mut self,
        prim: u32,
        vb: &[CanonicalVertex],
        start: u32,
        count: u32,
        indices: &[u16],
    ) -> i32 {
        let end = (start + count) as usize;
        let hv = fnv1a(bytemuck::cast_slice(&vb[start as usize..end.min(vb.len())]));
        let hi = fnv1a(bytemuck::cast_slice(indices));
        self.rec(format!("drawi {prim} {start} {count} {} {hi:016x} {hv:016x}", indices.len()));
        0
    }
    fn begin_scene(&mut self) -> i32 {
        self.rec("beginscene".into());
        0
    }
    fn end_scene(&mut self) -> i32 {
        self.rec("endscene".into());
        0
    }
    fn get_render_target(&mut self) -> Option<DdSurfaceRef> {
        self.rec("getrendertarget".into());
        self.render_target.clone()
    }
    fn gl_viewport(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.rec(format!("glviewport {x} {y} {w} {h}"));
    }
    fn gl_scissor(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.rec(format!("glscissor {x} {y} {w} {h}"));
    }
    fn gl_scissor_test(&mut self, enable: bool) {
        self.rec(format!("glscissortest {}", u32::from(enable)));
    }
}
