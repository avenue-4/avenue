//! Direct3D 7 device implemented on top of `GlState`.
//! The device caches every render state and texture stage state and only acts on changes, mapping each to its OpenGL counterpart; blending, alpha test, matrices, materials and texture uploads wait until the next draw (`UpdateRenderingState`).
//! Draws go to a `RenderSink` with the GL state of the moment and the vertices they reference, so the sink can render them in order.
//! What the shim does not implement does not happen here either: stencil and the other render states it ignores, D3D lights (`SetLight` and `LightEnable` are empty, so GL lighting only ever sees the ambient term), the D3D view matrix, texture argument modifiers (COMPLEMENT, ALPHAREPLICATE), and every draw call but the vertex-buffer ones.
//! The `DirectDraw` side for the context's primary, z buffer and back buffer and the buffer regions' saved surfaces is here too: Blt and the back buffer's Lock move pixels with glReadPixels / glDrawPixels (transfer method 2), which the sink carries out. Only `GL_ARB_window_pos` contexts are modelled (Blt's glRasterPos fallback is not), as on every Mac the Steam build runs on.

use framework::math::Rect;
use std::sync::Arc;

use super::d3d::{
    self, D3dDevice, DDPF_ZBUFFER, DdSurface, DdSurfaceRef, DirectDraw, Light7, Material7, SurfaceDesc2, SurfaceKind,
    SurfaceRef, ddscaps, ddsd, rs, tss,
};
use super::gdriver::{ContextFactory, DeviceCaps};
use super::gl_pixels::{self, PixelStore};
use super::gl_state::{DrawCall, GlState, IDENTITY, SharedGl, gl};
use super::surface::{self, gl as tgl};
use super::tex_convert::DdPixelFormat;
use super::vertex::CanonicalVertex;
use framework::cast::*;

/// The fill value the shim's constructor memsets its caches with.
const UNSET: u32 = 0xcccc_cccc;

/// aOpenGLBlends: D3DBLEND → GL blend factor.
pub const OPENGL_BLENDS: [u32; 16] = [0, 0, 1, 768, 769, 770, 771, 772, 773, 774, 775, 776, 0, 0, 0, 0];
/// aOpenGLCmpFuncs: D3DCMPFUNC → GL comparison.
pub const OPENGL_CMP_FUNCS: [u32; 10] = [0, 512, 513, 514, 515, 516, 517, 518, 519, 0];
/// aOpenGLPrimitives: D3DPRIMITIVETYPE → GL primitive.
pub const OPENGL_PRIMITIVES: [u32; 8] = [0, 0, 1, 3, 4, 5, 6, 0];

/// Where the device's work goes: the wgpu renderer, or a recorder in tests.
pub trait RenderSink {
    /// A draw, to be rendered before anything that follows.
    fn draw(&mut self, call: DrawCall);
    /// The same draw with borrowed geometry (what the device gathered out of its ring buffer and
    /// scratch index list). A sink that consumes the geometry at once (the renderer, the
    /// recorder, the null sink) overrides this and so costs no per-draw allocation; the default
    /// copies into an owned [`DrawCall`] (a sink that sends it to another thread).
    fn draw_slices(&mut self, state: &Arc<GlState>, prim: u32, vertices: &[CanonicalVertex], indices: Option<&[u32]>) {
        self.draw(DrawCall {
            state: Arc::clone(state),
            prim,
            vertices: vertices.to_vec(),
            indices: indices.map(<[u32]>::to_vec),
        });
    }
    /// glClear with the device's clear values (None = buffer not cleared),
    /// limited to the scissor box when the scissor test is on.
    fn clear(&mut self, state: &GlState, color: Option<[f32; 4]>, depth: Option<f32>);
    /// `MacOpenGL::Flip` (`SwapContext`).
    fn present(&mut self);
    /// A new context of this size (`MacOpenGL::InitializeOpenGL`).
    fn resize(&mut self, width: u32, height: u32);
    /// glReadPixels of the colour buffer (`GL_BGRA` / `GL_RGBA` formats) or
    /// the depth buffer (`GL_DEPTH_COMPONENT)`: the `w`×`h` rectangle at
    /// window (x, y) (origin bottom left) into `dst`, bottom row first,
    /// rows `stride` bytes apart. Pixels outside the buffer read as 0.
    #[allow(clippy::too_many_arguments)]
    fn read_pixels(&mut self, x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, dst: &mut [u8], stride: usize);
    /// glDrawPixels of `src` (bottom row first, rows `stride` bytes apart)
    /// with its lower left corner at window `pos`: colour formats write
    /// the colour buffer, `GL_DEPTH_COMPONENT` the depth buffer. Clipped to
    /// the buffer and, with the scissor test on, to `state`'s scissor box.
    #[allow(clippy::too_many_arguments)]
    fn draw_pixels(
        &mut self,
        state: &GlState,
        pos: (i32, i32),
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        src: &[u8],
        stride: usize,
    );
    /// Whether the GPU device or the window surface is lost (until
    /// `reinit` replaces them). The Mac's GL context is never lost; on
    /// wgpu this is what `TestCooperativeLevel` reports for a context.
    fn lost(&mut self) -> bool;
    /// A new GPU device (and surface) after a loss; false when none can be
    /// had.
    fn reinit(&mut self) -> bool;
    /// `MacOpenGL::ShutdownOpenGL`'s `MacDisplay::ReleaseContext`: the
    /// context's GPU work and objects are dropped.
    fn release_context(&mut self);

    // These GL_EXT_framebuffer_object / GL_EXT_framebuffer_blit calls are made directly by the renderer, bypassing the D3D shim, for its backing store: creating, saving, restoring and updating it for translated views.
    // Sinks without framebuffer objects keep the defaults: no framebuffer is made, so the renderer never enables its backing store.

    /// glGenFramebuffersEXT, then an RGBA (0x1908) and a `DEPTH_COMPONENT24`
    /// (0x81a6) renderbuffer of `width`×`height` attached as colour and
    /// depth: the framebuffer's name (never 0) and whether
    /// glCheckFramebufferStatusEXT answered `GL_FRAMEBUFFER_COMPLETE_EXT`.
    /// None: this sink has no framebuffer objects.
    fn create_framebuffer(&mut self, _width: i32, _height: i32) -> Option<(u32, bool)> {
        None
    }
    /// `glBindFramebufferEXT(GL_READ_FRAMEBUFFER_EXT`, read),
    /// (`GL_DRAW_FRAMEBUFFER_EXT`, draw), glBlitFramebufferEXT(src, dst,
    /// mask, filter) with the rectangles as (x0, y0, x1, y1) in each
    /// framebuffer's window coordinates (origin bottom left); 0 is the
    /// context's back buffer. Clipped by `state`'s scissor box when the
    /// scissor test is on, as GL clips blits.
    #[allow(clippy::too_many_arguments)]
    fn blit_framebuffer(
        &mut self,
        _state: &GlState,
        _read: u32,
        _draw: u32,
        _src: [i32; 4],
        _dst: [i32; 4],
        _mask: u32,
        _filter: u32,
    ) {
    }
    /// glDeleteFramebuffersEXT(1, &fbo).
    fn delete_framebuffer(&mut self, _fbo: u32) {}
}

/// The surfaces `MacOpenGL::InitializeOpenGL` creates for a `width`×`height`
/// context of `depth` bits: the primary (3D device + primary), the z
/// buffer (32-bit, mask 0xFFFFFFFF) and the back buffer (one back buffer,
/// with memory), in that order. Both colour surfaces have A, R, G, B masks
/// 0x8000/0x7C00/0x3E0/0x1F at 16 bits and 0xFF000000/0xFF/0xFF00/0xFF0000
/// at 32.
pub fn context_surface_descs(width: u32, height: u32, depth: u32) -> [SurfaceDesc2; 3] {
    let sixteen = depth == 16;
    let color = DdPixelFormat {
        size: 32,
        flags: 0x41,
        fourcc: 0,
        bits: depth,
        r: if sixteen { 0x7c00 } else { 0xff },
        g: if sixteen { 0x3e0 } else { 0xff00 },
        b: if sixteen { 0x1f } else { 0xff_0000 },
        a: if sixteen { 0x8000 } else { 0xff00_0000 },
    };
    let flags = ddsd::CAPS | ddsd::HEIGHT | ddsd::WIDTH | ddsd::PITCH | ddsd::PIXELFORMAT;
    let base = SurfaceDesc2 { size: 136, flags, height, width, ..SurfaceDesc2::default() };
    let primary = SurfaceDesc2 {
        pitch: ((depth * width) >> 3).cast_signed(),
        pf: color,
        caps: ddscaps::PRIMARYSURFACE | ddscaps::DEVICE_3D,
        ..base
    };
    let z = SurfaceDesc2 {
        pitch: ((width * 4) & 0x1fff_fffc).cast_signed(),
        pf: DdPixelFormat { size: 32, flags: DDPF_ZBUFFER, bits: 32, g: 0xffff_ffff, ..DdPixelFormat::default() },
        caps: ddscaps::ZBUFFER | ddscaps::DEVICE_3D,
        ..base
    };
    let back = SurfaceDesc2 {
        pitch: ((depth * width) >> 3).cast_signed(),
        back_buffer_count: 1,
        pf: color,
        caps: ddscaps::BACKBUFFER | ddscaps::DEVICE_3D,
        ..base
    };
    [primary, z, back]
}

/// FNV-1a over the rows a glDrawPixels reads (the GL call log's hash).
fn rows_hash(pixels: &[u8], rows: i32, row_bytes: usize, stride: usize) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for r in 0..rows.max(0).wrap::<usize>() {
        let at = r * stride;
        for &b in pixels.get(at..(at + row_bytes).min(pixels.len())).unwrap_or(&[]) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

/// Per-stage state of the shim (one 0x218-byte block per stage).
#[derive(Clone)]
struct Stage {
    /// a39c: the cached texture stage states.
    tss: [u32; 32],
    /// f208 (`CTextureStage::f0)`: `GL_TEXTURE_2D` enabled on the unit.
    enabled: u32,
    /// f210 (`CTextureStage::f8)`: the surface `SetTexture` gave.
    surface: Option<SurfaceRef>,
    /// f218: texture coordinates come from the position.
    coord_from_position: bool,
    /// f21c: the texture matrix must be reloaded.
    matrix_dirty: bool,
    /// f220: the texture matrix (SetTransform(TEXTURE0 + stage)).
    matrix: [f32; 16],
    /// f280, f284: the RGB / alpha scale last given to GL.
    rgb_scale: f32,
    alpha_scale: f32,
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            tss: [UNSET; 32],
            enabled: UNSET,
            surface: None,
            coord_from_position: false,
            matrix_dirty: false,
            matrix: [f32::from_bits(UNSET); 16],
            rgb_scale: f32::from_bits(UNSET),
            alpha_scale: f32::from_bits(UNSET),
        }
    }
}

/// `CDirect3DDevice7` (Mac).
pub struct MacDevice<S: RenderSink> {
    pub sink: S,
    pub gl: SharedGl,
    /// a830: cached render states.
    rs: Vec<u32>,
    /// The widened index list of the draw in progress, kept between draws (no per-draw vector).
    index_scratch: Vec<u32>,
    stages: [Stage; 2],
    /// f178 / f174: world matrix and its dirty flag.
    world: [f32; 16],
    world_dirty: bool,
    /// f1bc / f1b8: projection matrix and its dirty flag.
    projection: [f32; 16],
    projection_dirty: bool,
    /// f130, f140: material diffuse and ambient last given to GL.
    material_diffuse: [f32; 4],
    material_ambient: [f32; 4],
    /// f828, f82c: blending / alpha test must be re-sent.
    blend_dirty: bool,
    alpha_dirty: bool,
    /// The context's size and colour depth.
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// cSGLDX7D3DX's primary, z buffer and back buffer (f38) surfaces.
    pub primary: Option<DdSurfaceRef>,
    pub z_buffer: Option<DdSurfaceRef>,
    pub back_buffer: Option<DdSurfaceRef>,
    /// The GL context's pixel store state.
    pub pixel_store: PixelStore,
    /// The current raster position (glWindowPos2iARB); `GL_CURRENT_BIT` is
    /// not among the attributes Blt pushes, so it stays set after a Blt.
    pub raster_pos: (i32, i32),
    /// When set, the pixel GL calls of Blt and Lock are recorded here
    /// (glPixelStorei, glWindowPos2iARB, `glEnable(GL_DEPTH_TEST)`,
    /// glReadPixels, glDrawPixels), as `orig_runner` prints them.
    pub gl_log: Option<Vec<String>>,
    /// Surfaces `CreateSurface` made (they are named s1, s2, …).
    created: u32,
}

impl<S: RenderSink> MacDevice<S> {
    /// A device without a context (no GL state until `create_context`).
    pub fn new(sink: S) -> Self {
        Self {
            sink,
            gl: SharedGl::new(GlState::new(0, 0)),
            rs: vec![UNSET; 256],
            index_scratch: Vec::new(),
            stages: [Stage::default(), Stage::default()],
            world: [f32::from_bits(UNSET); 16],
            world_dirty: false,
            projection: [f32::from_bits(UNSET); 16],
            projection_dirty: false,
            material_diffuse: [-1.0; 4],
            material_ambient: [-1.0; 4],
            blend_dirty: true,
            alpha_dirty: true,
            width: 0,
            height: 0,
            depth: 32,
            primary: None,
            z_buffer: None,
            back_buffer: None,
            pixel_store: PixelStore::default(),
            raster_pos: (0, 0),
            gl_log: None,
            created: 0,
        }
    }

    /// `MacOpenGL::InitializeOpenGL`'s part before the device: a new GL
    /// context (pixel store and raster position at their defaults) and its
    /// primary, z buffer and back buffer surfaces.
    fn new_context_surfaces(&mut self, width: u32, height: u32, depth: u32) {
        self.pixel_store = PixelStore::default();
        self.raster_pos = (0, 0);
        let [pri, zb, back] = context_surface_descs(width, height, depth);
        self.primary = Some(DdSurface::new_ref("pri", &pri));
        self.z_buffer = Some(DdSurface::new_ref("zb", &zb));
        self.back_buffer = Some(DdSurface::new_ref("rt", &back));
    }

    fn log_gl(&mut self, line: impl FnOnce() -> String) {
        if let Some(log) = self.gl_log.as_mut() {
            log.push(line());
        }
    }

    /// glPixelStorei.
    fn pixel_store_i(&mut self, pname: u32, value: i32) {
        self.pixel_store.set(pname, value);
        self.log_gl(|| format!("glpixelstorei {pname:#x} {value}"));
    }

    /// glReadPixels into `surface`'s memory at `offset` (pack state rows).
    #[allow(clippy::too_many_arguments)]
    fn read_pixels_into(
        &mut self,
        surface: &DdSurfaceRef,
        offset: usize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
    ) {
        let name = surface.borrow().name.clone();
        self.log_gl(|| format!("glreadpixels {x} {y} {w} {h} {format:#x} {ty:#x} {name}+{offset}"));
        let bpp = gl_pixels::bytes_per_pixel(format, ty);
        if w <= 0 || h <= 0 || bpp == 0 {
            return;
        }
        let stride = self.pixel_store.pack_stride(w, bpp);
        let need = stride * (h.wrap::<usize>() - 1) + w.wrap::<usize>() * bpp;
        let mut s = surface.borrow_mut();
        // A destination past the memory would be written through a wild
        // pointer in the original; nothing is read here.
        if offset.checked_add(need).is_none_or(|end| end > s.memory.len()) {
            return;
        }
        self.sink.read_pixels(x, y, w, h, format, ty, &mut s.memory[offset..], stride);
    }

    /// glDrawPixels from `surface`'s memory at `offset` (unpack state rows)
    /// at the raster position.
    #[allow(clippy::too_many_arguments)]
    fn draw_pixels_from(&mut self, surface: &DdSurfaceRef, offset: usize, w: i32, h: i32, format: u32, ty: u32) {
        let bpp = gl_pixels::bytes_per_pixel(format, ty);
        let stride = self.pixel_store.unpack_stride(w, bpp);
        let s = surface.borrow();
        let data = s.memory.get(offset..).unwrap_or(&[]);
        if self.gl_log.is_some() {
            let hash = rows_hash(data, h, w.max(0).wrap::<usize>() * bpp, stride);
            let name = s.name.clone();
            self.log_gl(|| format!("gldrawpixels {w} {h} {format:#x} {ty:#x} {name}+{offset} {hash:016x}"));
        }
        if w <= 0 || h <= 0 || bpp == 0 {
            return;
        }
        let need = stride * (h.wrap::<usize>() - 1) + w.wrap::<usize>() * bpp;
        // A source past the memory would be read through a wild pointer.
        if need > data.len() {
            return;
        }
        let pos = self.raster_pos;
        self.sink.draw_pixels(&self.gl, pos, w, h, format, ty, data, stride);
    }

    /// `CDirectDrawSurface7::Lock`'s description part: a copy of the
    /// surface's description with the level's pitch (linear size for
    /// `FourCC` formats) and the offset of the locked pixels (`rect` inside
    /// the level, whose width the rows use). Returns the (width, height)
    /// the walk to the level ends on, which the back-buffer read uses for
    /// a whole-surface lock (halved once more when the chain runs out
    /// before the level).
    fn lock_desc(s: &DdSurface, rect: Option<&Rect>, desc: &mut SurfaceDesc2) -> (u32, u32) {
        *desc = s.desc;
        let flags = desc.flags;
        desc.flags |= ddsd::LPSURFACE;
        let pf = s.desc.pf;
        let (mut w, mut h) = (s.desc.width, s.desc.height);
        let mut remaining = s.level.wrapping_add(1);
        let mut offset = 0usize;
        let (level_w, size) = loop {
            let lw = if w == 0 { 1 } else { w };
            h = if h == 0 { 1 } else { h };
            let size = surface::level_size_in_bytes(lw, h, &pf);
            remaining = remaining.wrapping_sub(1);
            if remaining == 0 {
                w = lw;
                break (lw, size);
            }
            offset += size;
            let more = (lw | h) & !1 != 0;
            w = lw >> 1;
            h >>= 1;
            if !more {
                break (lw, size);
            }
        };
        let rect_offset = if pf.flags & super::tex_convert::DDPF_FOURCC == 0 {
            desc.flags = flags | ddsd::PITCH | ddsd::LPSURFACE;
            let bits = if pf.flags & 0x442 != 0 { pf.bits } else { 0 };
            desc.pitch = (bits.wrapping_mul(level_w) >> 3).cast_signed();
            match rect {
                Some(r) => {
                    let bits = if pf.flags & 0x442 != 0 { pf.bits } else { 0 };
                    let rows = level_w.wrapping_mul(r.top.cast_unsigned()).wrapping_mul(bits) >> 3;
                    (bits.wrapping_mul(r.left.cast_unsigned()) >> 3).wrapping_add(rows) as usize
                }
                None => 0,
            }
        } else {
            desc.flags = flags | ddsd::LINEARSIZE | ddsd::LPSURFACE;
            desc.pitch = size.trunc::<i32>();
            0
        };
        desc.surface = offset + rect_offset;
        (w, h)
    }

    /// `CDirect3DDevice7::CDirect3DDevice7`: a fresh GL context's state, then
    /// the device's own initial matrices, stage and render states.
    fn construct(&mut self, width: u32, height: u32, depth: u32) {
        let sink_w = width;
        self.gl = SharedGl::new(GlState::new(width.cast_signed(), height.cast_signed()));
        self.rs = vec![UNSET; 256];
        self.stages = [Stage::default(), Stage::default()];
        self.world = [f32::from_bits(UNSET); 16];
        self.projection = [f32::from_bits(UNSET); 16];
        self.world_dirty = false;
        self.projection_dirty = false;
        self.material_diffuse = [-1.0; 4];
        self.material_ambient = [-1.0; 4];
        self.blend_dirty = true;
        self.alpha_dirty = true;
        self.width = sink_w;
        self.height = height;
        self.depth = depth;
        self.set_transform(d3d::ts::WORLD, &IDENTITY);
        self.set_transform(d3d::ts::PROJECTION, &IDENTITY);
        for unit in [1u32, 0] {
            let st = &mut self.stages[unit as usize];
            st.matrix = IDENTITY;
            st.matrix_dirty = true;
            let first = unit == 0;
            self.set_texture_stage_state(unit, tss::COLOROP, if first { 4 } else { 1 });
            self.set_texture_stage_state(unit, tss::COLORARG1, 2);
            self.set_texture_stage_state(unit, tss::COLORARG2, 1);
            self.set_texture_stage_state(unit, tss::ALPHAOP, if first { 2 } else { 1 });
            self.set_texture_stage_state(unit, tss::ALPHAARG1, 2);
            self.set_texture_stage_state(unit, tss::ALPHAARG2, 1);
            self.set_texture_stage_state(unit, tss::TEXCOORDINDEX, 0);
            self.set_texture_stage_state(unit, tss::ADDRESS, 1);
            self.set_texture_stage_state(unit, tss::MAGFILTER, 1);
            self.set_texture_stage_state(unit, tss::MINFILTER, 1);
            self.set_texture_stage_state(unit, tss::MIPFILTER, 1);
            self.set_texture_stage_state(unit, tss::TEXTURETRANSFORMFLAGS, 0);
            let st = &mut self.stages[unit as usize];
            if st.enabled != 0 {
                st.enabled = 0;
                self.gl.units[unit as usize].enabled = false;
            }
        }
        for (s, v) in [
            (rs::ZFUNC, 4),
            (rs::SRCBLEND, 2),
            (rs::DESTBLEND, 1),
            (rs::ZWRITEENABLE, 1),
            (rs::ALPHAFUNC, 8),
            (rs::ALPHAREF, 128),
            (rs::SHADEMODE, 2),
            (rs::TEXTUREFACTOR, 0xffff_ffff),
            (rs::FOGVERTEXMODE, 3),
            (rs::FOGCOLOR, 0),
            (rs::FOGDENSITY, 1.0f32.to_bits()),
            (rs::FOGSTART, 0),
            (rs::FOGEND, 1.0f32.to_bits()),
            (rs::LIGHTING, 1),
            (rs::AMBIENT, 0),
            (rs::DIFFUSEMATERIALSOURCE, 1),
            (rs::AMBIENTMATERIALSOURCE, 1),
            (rs::CULLMODE, 3),
            (rs::FOGENABLE, 0),
            (rs::ZENABLE, 1),
            (rs::ZBIAS, 0),
            (rs::DITHERENABLE, 0),
            (rs::ALPHABLENDENABLE, 0),
            (rs::ALPHATESTENABLE, 0),
            (rs::FILLMODE, 3),
        ] {
            self.set_render_state(s, v);
        }
    }

    /// The cached render state `s`.
    pub fn render_state(&self, s: u32) -> u32 {
        self.rs[s as usize]
    }

    /// The cached texture stage state.
    pub fn stage_state(&self, stage: u32, s: u32) -> u32 {
        self.stages[stage as usize].tss[s as usize]
    }

    /// `CTextureStage::SetEnabled`.
    fn set_unit_enabled(&mut self, unit: usize, on: bool) {
        let st = &mut self.stages[unit];
        let v = u32::from(on);
        if st.enabled != UNSET && st.enabled == v {
            return;
        }
        st.enabled = v;
        self.gl.units[unit].enabled = on;
    }

    /// glTexParameteri for a stage-driven parameter, as
    /// `SetTextureStageState` issues it: with a surface on the stage, only
    /// when the shim's record differs (GL and the record both change);
    /// without one, straight to whatever object is bound on the unit, the
    /// record left alone.
    fn tex_param(&mut self, unit: usize, k: Param, v: u32) {
        if let Some(sref) = self.stages[unit].surface.clone() {
            let mut t = sref.borrow_mut();
            if *k.field(&mut t.shim.params) == v {
                return;
            }
            *k.field(&mut t.gl) = v;
            *k.field(&mut t.shim.params) = v;
        } else if let Some(t) = self.gl.units[unit].texture.clone() {
            *k.field(&mut t.borrow_mut().gl) = v;
        }
    }

    /// GL min filter for (MINFILTER, MIPFILTER), as `SetTextureStageState`
    /// and `CTextureStage::SetTexture` compute it.
    fn min_filter(min: u32, mip: u32) -> Option<u32> {
        let mip = if mip == UNSET { 1 } else { mip };
        match mip {
            1 => Some(if min == 2 { tgl::LINEAR } else { tgl::NEAREST }),
            3 => Some(if min == 2 { tgl::LINEAR_MIPMAP_LINEAR } else { tgl::NEAREST_MIPMAP_LINEAR }),
            2 => Some(if min == 2 { tgl::LINEAR_MIPMAP_NEAREST } else { tgl::NEAREST_MIPMAP_NEAREST }),
            _ => None,
        }
    }

    /// `CDirect3DDevice7::UpdateRenderingState`.
    fn update_rendering_state(&mut self) {
        self.gl.material_ambient = self.material_ambient;
        self.gl.material_diffuse = self.material_diffuse;
        if self.world_dirty {
            self.gl.modelview = self.world;
            self.world_dirty = false;
        }
        if self.projection_dirty {
            self.gl.projection = self.projection;
            self.projection_dirty = false;
        }
        if self.blend_dirty {
            if self.rs[rs::ALPHABLENDENABLE as usize] == 0 {
                self.gl.blend = false;
            } else {
                let src = OPENGL_BLENDS.get(self.rs[rs::SRCBLEND as usize] as usize).copied().unwrap_or(0);
                let d = self.rs[rs::DESTBLEND as usize];
                let dst = if d == UNSET { 0 } else { OPENGL_BLENDS.get(d as usize).copied().unwrap_or(0) };
                self.gl.blend_src = src;
                self.gl.blend_dst = dst;
                self.gl.blend = true;
            }
            self.blend_dirty = false;
        }
        if self.alpha_dirty {
            if self.rs[rs::ALPHATESTENABLE as usize] == 0 {
                self.gl.alpha_test = false;
            } else {
                let r = self.rs[rs::ALPHAREF as usize];
                self.gl.alpha_func =
                    OPENGL_CMP_FUNCS.get(self.rs[rs::ALPHAFUNC as usize] as usize).copied().unwrap_or(0);
                self.gl.alpha_ref = if r == UNSET { 0.0 } else { r.to_f32_lossy() / 255.0 };
                self.gl.alpha_test = true;
            }
            self.alpha_dirty = false;
        }
        for unit in 0..2usize {
            if self.stages[unit].enabled == 0 {
                continue;
            }
            let Some(tex) = self.stages[unit].surface.clone() else { continue };
            let mip_filter = self.stages[unit].tss[tss::MIPFILTER as usize];
            // Levels to upload and whether the LOD range needs fixing.
            let (levels, lod_fix) = if mip_filter == 1 {
                (1, false)
            } else {
                let t = tex.borrow();
                let (mut w, mut h) = (t.width, t.height);
                let mut to4 = 0;
                if w | h != 0 {
                    while h >= 4 && w >= 4 {
                        h >>= 1;
                        w >>= 1;
                        to4 += 1;
                    }
                }
                match t.mip_count {
                    1 => (1, true),
                    n if n == to4 => (1, false),
                    n => (n, true),
                }
            };
            let dirty = tex.borrow().shim.dirty;
            if !(self.stages[unit].matrix_dirty || dirty || lod_fix) {
                continue;
            }
            if lod_fix {
                // GL_SGIS_texture_lod is present on every Mac this runs on.
                let want_min = if mip_filter == 2 { tgl::NEAREST } else { tgl::LINEAR };
                let mut t = tex.borrow_mut();
                if levels == 1 && t.shim.params.min_filter != want_min {
                    t.gl.min_filter = want_min;
                    t.shim.params.min_filter = want_min;
                }
                if t.shim.params.max_level != levels - 1 {
                    t.gl.max_level = levels - 1;
                    t.shim.params.max_level = levels - 1;
                }
            }
            if self.stages[unit].matrix_dirty {
                let st = &mut self.stages[unit];
                let mut m = st.matrix;
                st.matrix_dirty = false;
                if st.coord_from_position {
                    m = mat_mul(&m, &self.world);
                }
                self.gl.units[unit].matrix = m;
            }
            let mut t = tex.borrow_mut();
            if t.shim.dirty {
                // glTexImage2D defines the levels once; later uploads are
                // glTexSubImage2D, which cannot add levels.
                if !t.shim.defined {
                    t.uploaded_levels = levels;
                    t.shim.defined = true;
                }
                t.refresh_levels = levels.min(t.uploaded_levels);
                t.shim.dirty = false;
                t.generation += 1;
            }
        }
    }

    /// Texture coordinate pointers of `UpdateNonVarPtrs`: each unit with
    /// `GL_TEXTURE_2D` on reads its coordinate set (or the position).
    fn update_pointers(&mut self) {
        for unit in 0..2usize {
            let st = &self.stages[unit];
            let on = st.enabled != 0 && st.enabled != UNSET;
            let u = &mut self.gl.units[unit];
            u.coord_array = on;
            u.coord_from_position = st.coord_from_position;
            let tci = st.tss[tss::TEXCOORDINDEX as usize];
            u.coord_set = if tci == UNSET { 0 } else { tci & 0xffff };
        }
    }

    fn draw(&mut self, prim: u32, vb: &[CanonicalVertex], start: u32, count: u32, indices: Option<&[u16]>) {
        self.update_rendering_state();
        self.update_pointers();
        let gl_prim = OPENGL_PRIMITIVES.get(prim as usize).copied().unwrap_or(0);
        let cap = vb.len().trunc::<u32>();
        let state = self.gl.snapshot();
        match indices {
            None => {
                let end = (start + count).min(cap);
                let vertices = &vb[start.min(cap) as usize..end as usize];
                if !vertices.is_empty() {
                    self.sink.draw_slices(&state, gl_prim, vertices, None);
                }
            }
            Some(ix) => {
                let max = u32::from(ix.iter().copied().max().unwrap_or(0));
                let end = (start + max + 1).min(cap);
                let vertices = &vb[start.min(cap) as usize..end as usize];
                if vertices.is_empty() {
                    return;
                }
                let n = vertices.len().trunc::<u32>();
                // The index list is widened into a buffer the device keeps between draws.
                let mut scratch = std::mem::take(&mut self.index_scratch);
                scratch.clear();
                scratch.extend(ix.iter().map(|&i| u32::from(i).min(n.saturating_sub(1))));
                self.sink.draw_slices(&state, gl_prim, vertices, Some(&scratch));
                self.index_scratch = scratch;
            }
        }
    }
}

/// A texture object parameter the stage states drive.
#[derive(Clone, Copy)]
enum Param {
    WrapS,
    WrapT,
    Mag,
    Min,
}

impl Param {
    fn field(self, p: &mut surface::GlTexParams) -> &mut u32 {
        match self {
            Param::WrapS => &mut p.wrap_s,
            Param::WrapT => &mut p.wrap_t,
            Param::Mag => &mut p.mag_filter,
            Param::Min => &mut p.min_filter,
        }
    }
}

/// Column-major 4×4 product a·b (glMultMatrixf on a loaded matrix).
pub fn mat_mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut r = [0.0f32; 16];
    for c in 0..4 {
        for row in 0..4 {
            let mut s = 0.0;
            for k in 0..4 {
                s += a[k * 4 + row] * b[c * 4 + k];
            }
            r[c * 4 + row] = s;
        }
    }
    r
}

fn rgba_from_argb(c: u32) -> [f32; 4] {
    [
        ((c >> 16) & 0xff).to_f32_lossy() / 255.0,
        ((c >> 8) & 0xff).to_f32_lossy() / 255.0,
        (c & 0xff).to_f32_lossy() / 255.0,
        (c >> 24).to_f32_lossy() / 255.0,
    ]
}

impl<S: RenderSink> D3dDevice for MacDevice<S> {
    /// `CDirect3DDevice7::SetRenderState`.
    fn set_render_state(&mut self, state: u32, value: u32) -> i32 {
        let Some(slot) = self.rs.get_mut(state as usize) else { return 0 };
        if *slot == value {
            return 0;
        }
        *slot = value;
        let g = &mut self.gl;
        match state {
            rs::SRCBLEND | rs::DESTBLEND | rs::ALPHABLENDENABLE => self.blend_dirty = true,
            rs::ALPHATESTENABLE | rs::ALPHAREF | rs::ALPHAFUNC => self.alpha_dirty = true,
            rs::LIGHTING => g.lighting = value != 0,
            rs::TEXTUREFACTOR => {
                let c = rgba_from_argb(value);
                g.units[1].env.color = c;
                g.units[0].env.color = c;
            }
            rs::ZENABLE => g.depth_test = value != 0,
            rs::FILLMODE => {
                g.polygon_mode = if value == 3 { gl::FILL } else { 0x1b00 | u32::from(value == 2) };
            }
            rs::SHADEMODE => g.shade_model = if value == 1 { gl::FLAT } else { gl::SMOOTH },
            rs::ZWRITEENABLE => g.depth_mask = value != 0,
            rs::CULLMODE => {
                if value == 1 {
                    g.cull_face = false;
                } else {
                    g.cull_face = true;
                    g.front_face = if value == 2 { gl::CCW } else { gl::CW };
                }
            }
            rs::ZBIAS => {
                if value == 0 {
                    g.polygon_offset_fill = false;
                }
            }
            rs::ZFUNC => g.depth_func = OPENGL_CMP_FUNCS.get(value as usize).copied().unwrap_or(0),
            rs::DITHERENABLE => g.dither = value != 0,
            rs::FOGENABLE => g.fog = value != 0,
            rs::FOGCOLOR => g.fog_color = rgba_from_argb(value),
            rs::FOGSTART => g.fog_start = f32::from_bits(value),
            rs::FOGEND => g.fog_end = f32::from_bits(value),
            rs::FOGDENSITY => g.fog_density = f32::from_bits(value),
            rs::AMBIENT => g.light_model_ambient = rgba_from_argb(value),
            rs::FOGVERTEXMODE => g.fog_mode = gl::LINEAR,
            rs::AMBIENTMATERIALSOURCE | rs::DIFFUSEMATERIALSOURCE => {
                // The other source decides whether GL tracks ambient,
                // diffuse or both.
                let other = if state == rs::AMBIENTMATERIALSOURCE {
                    self.rs[rs::DIFFUSEMATERIALSOURCE as usize]
                } else {
                    self.rs[rs::AMBIENTMATERIALSOURCE as usize]
                };
                let this_mode = if state == rs::AMBIENTMATERIALSOURCE { gl::AMBIENT } else { gl::DIFFUSE };
                let other_mode = if state == rs::AMBIENTMATERIALSOURCE { gl::DIFFUSE } else { gl::AMBIENT };
                let g = &mut self.gl;
                if value == 1 {
                    if other == 0 || other == UNSET {
                        g.color_material_mode = this_mode;
                    } else if other == 1 {
                        g.color_material_mode = gl::AMBIENT_AND_DIFFUSE;
                    }
                    g.color_material = true;
                } else if other == 1 {
                    g.color_material_mode = other_mode;
                    g.color_material = true;
                } else if other == UNSET || other == 0 {
                    g.color_material = false;
                }
            }
            _ => {}
        }
        0
    }

    /// `CDirect3DDevice7::GetRenderState`: answers only for z, alpha test,
    /// blend and fog (enabled or not) and the cull mode (1 when culling).
    fn get_render_state(&mut self, state: u32, value: &mut u32) -> i32 {
        if state <= 28 {
            let v = self.rs[state as usize];
            if (0x1800_8080u32 >> state) & 1 != 0 {
                *value = u32::from(v != 0);
            } else if state == rs::CULLMODE {
                *value = u32::from(v != 1);
            }
        }
        0
    }

    /// `CDirect3DDevice7::SetTextureStageState` (two stages).
    fn set_texture_stage_state(&mut self, stage: u32, state: u32, value: u32) -> i32 {
        if stage > 1 || state >= 32 || self.stages[stage as usize].tss[state as usize] == value {
            return 0;
        }
        let unit = stage as usize;
        self.stages[unit].tss[state as usize] = value;
        match state {
            tss::MINFILTER | tss::MIPFILTER => {
                let st = &self.stages[unit];
                if let Some(f) = Self::min_filter(st.tss[tss::MINFILTER as usize], st.tss[tss::MIPFILTER as usize]) {
                    self.tex_param(unit, Param::Min, f);
                }
            }
            tss::COLOROP | tss::ALPHAOP => {
                let alpha = state == tss::ALPHAOP;
                if !alpha {
                    self.set_unit_enabled(unit, value != 1);
                }
                let st = &mut self.stages[unit];
                let env = &mut self.gl.units[unit].env;
                if alpha {
                    if st.alpha_scale != 1.0 {
                        st.alpha_scale = 1.0;
                        env.alpha_scale = 1.0;
                    }
                } else if st.rgb_scale != 1.0 {
                    st.rgb_scale = 1.0;
                    env.rgb_scale = 1.0;
                }
                let (func, scale) = match value {
                    2 => (Some(gl::REPLACE), None),
                    4 => (Some(gl::MODULATE), None),
                    5 => (Some(gl::MODULATE), Some(2.0)),
                    6 => (Some(gl::MODULATE), Some(4.0)),
                    7 => (Some(gl::ADD), None),
                    8 => (Some(gl::ADD_SIGNED), None),
                    9 => (Some(gl::ADD_SIGNED), Some(2.0)),
                    12 | 13 | 14 | 16 => (Some(gl::INTERPOLATE), None),
                    24 => (Some(gl::DOT3_RGB), None),
                    _ => (None, None),
                };
                if let Some(f) = func {
                    if alpha {
                        // GL_DOT3_RGB is not a valid alpha combiner: GL
                        // rejects the call.
                        if f != gl::DOT3_RGB {
                            env.combine_alpha = f;
                        }
                    } else {
                        env.combine_rgb = f;
                    }
                }
                if let Some(sc) = scale {
                    if alpha {
                        if st.alpha_scale != sc {
                            st.alpha_scale = sc;
                            env.alpha_scale = sc;
                        }
                    } else if st.rgb_scale != sc {
                        st.rgb_scale = sc;
                        env.rgb_scale = sc;
                    }
                }
                if !alpha && value == 13 {
                    env.src_rgb[2] = gl::TEXTURE;
                    env.operand_rgb[2] = gl::SRC_ALPHA;
                }
            }
            tss::COLORARG1 | tss::COLORARG2 | tss::ALPHAARG1 | tss::ALPHAARG2 => {
                if value & 0xf <= 3 {
                    let src = match value & 0xf {
                        0 => gl::PRIMARY_COLOR,
                        1 => gl::PREVIOUS,
                        2 => gl::TEXTURE,
                        _ => gl::CONSTANT,
                    };
                    let env = &mut self.gl.units[unit].env;
                    match state {
                        tss::COLORARG1 => env.src_rgb[0] = src,
                        tss::COLORARG2 => env.src_rgb[1] = src,
                        tss::ALPHAARG1 => env.src_alpha[0] = src,
                        _ => env.src_alpha[1] = src,
                    }
                }
            }
            tss::TEXCOORDINDEX => match value & 0xffff_0000 {
                0 => {
                    self.stages[unit].coord_from_position = false;
                    self.stages[unit].matrix_dirty = true;
                }
                0x20000 => {
                    self.stages[unit].coord_from_position = true;
                    self.stages[unit].matrix_dirty = true;
                }
                _ => {}
            },
            tss::ADDRESS => {
                self.set_texture_stage_state(stage, tss::ADDRESSU, value);
                self.set_texture_stage_state(stage, tss::ADDRESSV, value);
            }
            tss::ADDRESSU => self.tex_param(unit, Param::WrapS, if value == 1 { tgl::REPEAT } else { tgl::CLAMP }),
            tss::ADDRESSV => self.tex_param(unit, Param::WrapT, if value == 1 { tgl::REPEAT } else { tgl::CLAMP }),
            tss::MAGFILTER => self.tex_param(unit, Param::Mag, if value == 1 { tgl::NEAREST } else { tgl::LINEAR }),
            tss::TEXTURETRANSFORMFLAGS if value == 0 => {
                let st = &mut self.stages[unit];
                st.matrix = IDENTITY;
                st.matrix_dirty = true;
            }
            _ => {}
        }
        0
    }

    /// `CDirect3DDevice7::SetTexture` + `CTextureStage::SetTexture`: binds the
    /// surface's GL texture (creating it the first time) and applies the
    /// stage's filter and wrap states to it; NULL disables `GL_TEXTURE_2D`
    /// but leaves the old texture bound.
    fn set_texture(&mut self, stage: u32, surface: Option<&SurfaceRef>) -> i32 {
        if stage > 1 {
            return 0;
        }
        let unit = stage as usize;
        let st = &mut self.stages[unit];
        st.surface = None;
        match surface {
            None => {
                if st.enabled != 0 {
                    st.enabled = 0;
                    self.gl.units[unit].enabled = false;
                }
                return 0;
            }
            Some(s) => {
                if st.enabled != 1 {
                    st.enabled = 1;
                    self.gl.units[unit].enabled = true;
                }
                st.surface = Some(s.clone());
                let mut t = s.borrow_mut();
                if !t.shim.created {
                    // glGenTextures for a surface seen the first time: the
                    // shim marks it dirty, so the next draw uploads the
                    // surface memory even if nothing was ever loaded.
                    t.shim.created = true;
                    t.shim.dirty = true;
                }
                // CTextureStage::SetTexture: each parameter goes to GL when
                // the shim's record differs.
                let mag = if st.tss[tss::MAGFILTER as usize] == 1 { tgl::NEAREST } else { tgl::LINEAR };
                let ws = if st.tss[tss::ADDRESSU as usize] == 1 { tgl::REPEAT } else { tgl::CLAMP };
                let wt = if st.tss[tss::ADDRESSV as usize] == 1 { tgl::REPEAT } else { tgl::CLAMP };
                for (k, v) in [(Param::Mag, mag), (Param::WrapS, ws), (Param::WrapT, wt)] {
                    if *k.field(&mut t.shim.params) != v {
                        *k.field(&mut t.gl) = v;
                        *k.field(&mut t.shim.params) = v;
                    }
                }
                let min = st.tss[tss::MINFILTER as usize];
                let pick = |lin: u32, near: u32| {
                    if min == 2 {
                        lin
                    } else if min == 1 {
                        near
                    } else {
                        0
                    }
                };
                let f = match st.tss[tss::MIPFILTER as usize] {
                    1 => pick(tgl::LINEAR, tgl::NEAREST),
                    3 => pick(tgl::LINEAR_MIPMAP_LINEAR, tgl::NEAREST_MIPMAP_LINEAR),
                    2 => pick(tgl::LINEAR_MIPMAP_NEAREST, tgl::NEAREST_MIPMAP_NEAREST),
                    _ => 0,
                };
                if f != t.shim.params.min_filter {
                    // GL rejects 0; the record still takes it.
                    if f != 0 {
                        t.gl.min_filter = f;
                    }
                    t.shim.params.min_filter = f;
                }
            }
        }
        self.gl.units[unit].texture = surface.cloned();
        0
    }

    /// `CDirect3DDevice7::SetTransform`: world, projection and the two
    /// texture matrices (others, the view matrix included, are ignored).
    fn set_transform(&mut self, which: u32, m: &[f32; 16]) -> i32 {
        let same = |a: &[f32; 16]| a.iter().zip(m).all(|(x, y)| x.to_bits() == y.to_bits());
        match which {
            d3d::ts::PROJECTION => {
                if !same(&self.projection) {
                    self.projection = *m;
                    self.projection_dirty = true;
                }
            }
            d3d::ts::WORLD => {
                if !same(&self.world) {
                    self.world = *m;
                    self.world_dirty = true;
                }
            }
            16 | 17 => {
                let st = &mut self.stages[(which - 16) as usize];
                if !same(&st.matrix) {
                    st.matrix = *m;
                    st.matrix_dirty = true;
                }
            }
            _ => {}
        }
        0
    }

    /// `CDirect3DDevice7::SetMaterial`: ambient and diffuse go to GL.
    fn set_material(&mut self, m: &Material7) -> i32 {
        self.material_ambient = m.ambient;
        self.material_diffuse = m.diffuse;
        0
    }

    /// `SetLight` is empty in the shim.
    fn set_light(&mut self, _index: u32, _light: &Light7) -> i32 {
        0
    }

    /// `LightEnable` is empty in the shim.
    fn light_enable(&mut self, _index: u32, _enable: bool) -> i32 {
        0
    }

    /// `CDirect3DDevice7::Clear`: the whole buffers (rectangles are ignored),
    /// within the scissor box when the scissor test is on.
    fn clear(&mut self, flags: u32, color: u32, z: f32, _stencil: u32) -> i32 {
        let c = if flags & d3d::clear::TARGET != 0 {
            Some([
                ((color >> 16) & 0xff).to_f32_lossy() / 255.0,
                ((color >> 8) & 0xff).to_f32_lossy() / 255.0,
                (color & 0xff).to_f32_lossy() / 255.0,
                (color >> 24).to_f32_lossy() / 255.0,
            ])
        } else {
            None
        };
        let d = if flags & d3d::clear::ZBUFFER != 0 { Some(z) } else { None };
        if c.is_some() || d.is_some() {
            self.sink.clear(&self.gl, c, d);
        }
        0
    }

    fn draw_primitive_vb(&mut self, prim: u32, vb: &[CanonicalVertex], start: u32, count: u32) -> i32 {
        self.draw(prim, vb, start, count, None);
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
        self.draw(prim, vb, start, count, Some(indices));
        0
    }

    fn begin_scene(&mut self) -> i32 {
        0
    }

    fn end_scene(&mut self) -> i32 {
        0
    }

    /// `CDirect3DDevice7::GetRenderTarget`: the back buffer the device was
    /// made with.
    fn get_render_target(&mut self) -> Option<DdSurfaceRef> {
        self.back_buffer.clone()
    }

    fn gl_viewport(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.gl.viewport = [x, y, w, h];
    }

    fn gl_scissor(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.gl.scissor = [x, y, w, h];
    }

    fn gl_scissor_test(&mut self, enable: bool) {
        self.gl.scissor_test = enable;
    }
}

/// The framebuffer-object GL calls Render3D makes on the context
/// directly (see [`RenderSink::create_framebuffer`]): they reach the sink
/// with the GL state of the moment and skip the D3D shim, as on the Mac.
impl<S: RenderSink> MacDevice<S> {
    /// Creates the GL framebuffer for the backing store.
    pub fn gl_create_framebuffer(&mut self, width: i32, height: i32) -> Option<(u32, bool)> {
        self.sink.create_framebuffer(width, height)
    }

    /// Blits between `read` and `draw` with glBlitFramebufferEXT, used when saving and restoring the backing store.
    #[allow(clippy::too_many_arguments)]
    pub fn gl_blit_framebuffer(&mut self, read: u32, draw: u32, src: [i32; 4], dst: [i32; 4], mask: u32, filter: u32) {
        self.sink.blit_framebuffer(&self.gl, read, draw, src, dst, mask, filter);
    }

    /// Deletes a framebuffer object with glDeleteFramebuffersEXT, called when the driver is set up and shut down.
    pub fn gl_delete_framebuffer(&mut self, fbo: u32) {
        self.sink.delete_framebuffer(fbo);
    }
}

impl<S: RenderSink> ContextFactory for MacDevice<S> {
    /// `MacOpenGL::InitializeOpenGL`: a new context of the mode's size, its
    /// primary, z buffer and back buffer surfaces, and a new device (whose
    /// constructor sets the initial state).
    fn create_context(&mut self, width: u32, height: u32, depth: u32, _windowed: bool) -> Option<DeviceCaps> {
        // A context made on a lost GPU device (a mode set between
        // cGDriver::Flush's loss and its restore) needs a new device
        // first; failing that, the mode set fails.
        if self.sink.lost() && !self.sink.reinit() {
            return None;
        }
        self.sink.resize(width, height);
        self.new_context_surfaces(width, height, depth);
        self.construct(width, height, depth);
        Some(DeviceCaps::mac(depth))
    }

    fn present(&mut self) {
        self.sink.present();
    }

    fn primary(&self) -> Option<DdSurfaceRef> {
        self.primary.clone()
    }

    fn z_buffer(&self) -> Option<DdSurfaceRef> {
        self.z_buffer.clone()
    }

    /// `cSGLDX7D3DX::ReinitDevice`: `ShutdownDevice`, then
    /// `MacOpenGL::InitializeOpenGL` for the same mode — here a new GPU
    /// device first (`RenderSink::reinit`), then the context's surfaces
    /// and a fresh `CDirect3DDevice7`. The D3D viewport `ReinitDevice` sets
    /// afterwards is only stored by the shim (`SetViewport` has no GL call).
    fn reinit_device(&mut self) -> i32 {
        self.shutdown_device();
        if !self.sink.reinit() {
            return d3d::E_FAIL_INIT;
        }
        let (w, h, depth) = (self.width, self.height, self.depth);
        self.sink.resize(w, h);
        self.new_context_surfaces(w, h, depth);
        self.construct(w, h, depth);
        0
    }

    /// `cSGLDX7D3DX::ShutdownDevice` → `MacOpenGL::ShutdownOpenGL`: the device
    /// (with its texture bindings), the z buffer, primary and back buffer
    /// are released, then the context.
    fn shutdown_device(&mut self) {
        for (st, unit) in self.stages.iter_mut().zip(self.gl.units.iter_mut()) {
            st.surface = None;
            unit.texture = None;
        }
        self.z_buffer = None;
        self.primary = None;
        self.back_buffer = None;
        self.sink.release_context();
    }
}

impl<S: RenderSink> DirectDraw for MacDevice<S> {
    /// `CDirectDraw7::TestCooperativeLevel` always answers 0 on the Mac. On
    /// wgpu the device and the surface can be lost: while a context (its
    /// back buffer) is up on a lost one the answer is
    /// `DDERR_NOEXCLUSIVEMODE` — `cGDriver::Flush` then runs its loss branch,
    /// which shuts the context down — and once it is shut down 0 again, as
    /// D3D answers once a lost device can be reset, so the next Flush runs
    /// the restore (`ReinitDevice`, on a new GPU device).
    fn test_cooperative_level(&mut self) -> i32 {
        if self.back_buffer.is_some() && self.sink.lost() { d3d::DDERR_NOEXCLUSIVEMODE } else { 0 }
    }

    /// `CDirectDraw7::CreateSurface`: `new CDirectDrawSurface7(desc)`.
    fn create_surface(&mut self, desc: &SurfaceDesc2) -> Result<DdSurfaceRef, i32> {
        self.created += 1;
        Ok(DdSurface::new_ref(format!("s{}", self.created), desc))
    }

    /// `CDirect3D7::EvictManagedTextures` is empty.
    fn evict_managed_textures(&mut self) -> i32 {
        0
    }

    /// `CDirectDrawSurface7::GetPixelFormat`.
    fn get_pixel_format(&mut self, s: &DdSurfaceRef, pf: &mut DdPixelFormat) -> i32 {
        *pf = s.borrow().desc.pf;
        0
    }

    /// `CDirectDrawSurface7::GetSurfaceDesc`.
    fn get_surface_desc(&mut self, s: &DdSurfaceRef, desc: &mut SurfaceDesc2) -> i32 {
        *desc = s.borrow().desc;
        0
    }

    /// `CDirectDrawSurface7::Lock`: the description of the locked level; a
    /// back buffer is first read from the frame buffer (glReadPixels of the
    /// rectangle with the surface format's GL format, pack row length the
    /// level width, every per-fragment state off meanwhile), and its rows
    /// are then swapped top for bottom, GL's rows being bottom-up.
    fn lock_surface(&mut self, s: &DdSurfaceRef, rect: Option<&Rect>, desc: &mut SurfaceDesc2, _flags: u32) -> i32 {
        let (level_w, level_h) = Self::lock_desc(&s.borrow(), rect, desc);
        if s.borrow().kind != SurfaceKind::BackBuffer {
            return 0;
        }
        let pf = s.borrow().desc.pf;
        let (_, format, ty) = gl_pixels::gl_format(&pf);
        let (left, top, right, bottom) = match rect {
            Some(r) => (r.left, r.top, r.right, r.bottom),
            None => (0, 0, level_w.cast_signed(), level_h.cast_signed()),
        };
        self.pixel_store_i(gl_pixels::gl::PACK_ROW_LENGTH, level_w.cast_signed());
        let (w, h) = (right.wrapping_sub(left), bottom.wrapping_sub(top));
        self.read_pixels_into(s, desc.surface, left, (level_h.cast_signed()).wrapping_sub(bottom), w, h, format, ty);
        self.pixel_store_i(gl_pixels::gl::PACK_ROW_LENGTH, 0);
        let bits = if pf.flags & 0x442 != 0 { pf.bits } else { 0 };
        let row = (bits.wrapping_mul(w.cast_unsigned()) >> 3) as usize;
        if (h.wrapping_add(1).cast_unsigned()) >= 3 {
            let pitch = desc.pitch as isize;
            let mut sm = s.borrow_mut();
            let mem = &mut sm.memory;
            let mut top_at = desc.surface.cast_signed();
            let mut bottom_at = desc.surface.cast_signed() + (h as isize - 1) * pitch;
            for _ in 0..h / 2 {
                let (a, b) = (top_at.cast_unsigned(), bottom_at.cast_unsigned());
                if top_at < 0 || bottom_at < 0 || a + row > mem.len() || b + row > mem.len() {
                    break;
                }
                for k in 0..row {
                    mem.swap(a + k, b + k);
                }
                top_at += pitch;
                bottom_at -= pitch;
            }
        }
        0
    }

    /// `CDirectDrawSurface7::Unlock`: back to the first level.
    fn unlock_surface(&mut self, s: &DdSurfaceRef) -> i32 {
        s.borrow_mut().level = 0;
        0
    }

    /// `CDirectDrawSurface7::Blt` with frame-buffer transfer method 2 (what
    /// `InitializeOpenGL` picks on a context without auxiliary buffers, the
    /// SDL context of the Steam build): pixels move between the frame
    /// buffer and the saved surface's memory with glReadPixels /
    /// glDrawPixels, row length the saved surface's width, alignments 8
    /// (1 afterwards), the raster position at (dst.left, viewport height −
    /// dst.bottom). By the destination's kind: the device z buffer draws
    /// the source's floats (depth test on, `GL_ALWAYS`, colour writes off);
    /// the back buffer draws its pixels (twice locked, depth writes off);
    /// an off-screen plain surface reads the colour buffer; a plain z
    /// buffer reads depth. Saved surfaces hold GL's bottom-up rows at
    /// `(height − bottom) × pitch + left × bpp`.
    fn blt_surface(
        &mut self,
        dst: &DdSurfaceRef,
        dst_rect: &Rect,
        src: &DdSurfaceRef,
        src_rect: &Rect,
        _flags: u32,
    ) -> i32 {
        use gl_pixels::gl as g;
        let sw = src_rect.right.wrapping_sub(src_rect.left);
        let sh = src_rect.bottom.wrapping_sub(src_rect.top);
        let dw = dst_rect.right.wrapping_sub(dst_rect.left);
        let dh = dst_rect.bottom.wrapping_sub(dst_rect.top);
        let y = self.gl.viewport[3].wrapping_sub(dst_rect.bottom);
        self.raster_pos = (dst_rect.left, y);
        self.log_gl(|| format!("glwindowpos {} {y}", dst_rect.left));
        self.pixel_store_i(g::UNPACK_ALIGNMENT, 8);
        self.pixel_store_i(g::PACK_ALIGNMENT, 8);
        let kind = dst.borrow().kind;
        // The state changes between glPushAttrib(0x479C8) and glPopAttrib
        // (texture units, lighting, fog, alpha and depth test, blending,
        // dithering off; colour mask, depth function and mask per kind)
        // only shape the transfer itself: the sink writes depth for
        // GL_DEPTH_COMPONENT draws and colour otherwise, within the
        // scissor box.
        let at = |height: u32, bottom: i32, pitch: i32, left: i32, bpp: i32| -> usize {
            (height.cast_signed())
                .wrapping_sub(bottom)
                .wrapping_mul(pitch)
                .wrapping_add(left.wrapping_mul(bpp))
                .cast_unsigned() as usize
        };
        match kind {
            SurfaceKind::DeviceZBuffer => {
                let mut desc = SurfaceDesc2::default();
                self.lock_surface(src, None, &mut desc, d3d::DDLOCK_WAIT);
                self.pixel_store_i(g::UNPACK_ROW_LENGTH, desc.width.cast_signed());
                self.pixel_store_i(g::PACK_ROW_LENGTH, desc.width.cast_signed());
                self.log_gl(|| format!("glenable {:#x}", g::DEPTH_TEST));
                let off = desc.surface
                    + (desc
                        .height
                        .wrapping_sub(src_rect.bottom.cast_unsigned())
                        .wrapping_mul(desc.pitch.cast_unsigned()) as usize)
                    + (src_rect.left as isize * 4).cast_unsigned();
                self.draw_pixels_from(src, off, dw, dh, g::DEPTH_COMPONENT, g::FLOAT);
                self.pixel_store_i(g::UNPACK_ROW_LENGTH, 0);
                self.pixel_store_i(g::PACK_ROW_LENGTH, 0);
                self.unlock_surface(src);
            }
            SurfaceKind::BackBuffer => {
                let mut desc = SurfaceDesc2::default();
                self.lock_surface(src, None, &mut desc, d3d::DDLOCK_WAIT);
                self.pixel_store_i(g::UNPACK_ROW_LENGTH, desc.width.cast_signed());
                self.pixel_store_i(g::PACK_ROW_LENGTH, desc.width.cast_signed());
                self.lock_surface(src, None, &mut desc, d3d::DDLOCK_WAIT);
                let bpp = (desc.pf.bits >> 3).cast_signed();
                let off = desc.surface + at(desc.height, src_rect.bottom, desc.pitch, src_rect.left, bpp);
                let ty = if bpp == 4 { g::UNSIGNED_INT_8_8_8_8_REV } else { g::UNSIGNED_SHORT_1_5_5_5_REV };
                self.draw_pixels_from(src, off, dw, dh, g::BGRA, ty);
                self.pixel_store_i(g::UNPACK_ROW_LENGTH, 0);
                self.pixel_store_i(g::PACK_ROW_LENGTH, 0);
                self.unlock_surface(src);
            }
            SurfaceKind::OffscreenPlain => {
                let mut desc = SurfaceDesc2::default();
                self.lock_surface(dst, None, &mut desc, d3d::DDLOCK_WAIT);
                self.pixel_store_i(g::UNPACK_ROW_LENGTH, desc.width.cast_signed());
                self.pixel_store_i(g::PACK_ROW_LENGTH, desc.width.cast_signed());
                self.pixel_store_i(g::PACK_ROW_LENGTH, desc.width.cast_signed());
                let bpp = (desc.pf.bits >> 3).cast_signed();
                let off = desc.surface + at(desc.height, dst_rect.bottom, desc.pitch, dst_rect.left, bpp);
                let ty = if bpp == 4 { g::UNSIGNED_INT_8_8_8_8_REV } else { g::UNSIGNED_SHORT_1_5_5_5_REV };
                let ry = (desc.height.cast_signed()).wrapping_sub(src_rect.bottom);
                self.read_pixels_into(dst, off, src_rect.left, ry, sw, sh, g::BGRA, ty);
                self.pixel_store_i(g::UNPACK_ROW_LENGTH, 0);
                self.pixel_store_i(g::PACK_ROW_LENGTH, 0);
                self.unlock_surface(dst);
            }
            SurfaceKind::ZBuffer => {
                let mut desc = SurfaceDesc2::default();
                self.lock_surface(dst, None, &mut desc, d3d::DDLOCK_WAIT);
                self.pixel_store_i(g::UNPACK_ROW_LENGTH, desc.width.cast_signed());
                self.pixel_store_i(g::PACK_ROW_LENGTH, desc.width.cast_signed());
                self.log_gl(|| format!("glenable {:#x}", g::DEPTH_TEST));
                let off = desc.surface
                    + (desc
                        .height
                        .wrapping_sub(dst_rect.bottom.cast_unsigned())
                        .wrapping_mul(desc.pitch.cast_unsigned()) as usize)
                    + (dst_rect.left as isize * 4).cast_unsigned();
                let ry = (desc.height.cast_signed()).wrapping_sub(src_rect.bottom);
                self.read_pixels_into(dst, off, src_rect.left, ry, sw, sh, g::DEPTH_COMPONENT, g::FLOAT);
                self.pixel_store_i(g::UNPACK_ROW_LENGTH, 0);
                self.pixel_store_i(g::PACK_ROW_LENGTH, 0);
                self.unlock_surface(dst);
            }
            _ => {}
        }
        self.pixel_store_i(g::UNPACK_ALIGNMENT, 1);
        self.pixel_store_i(g::PACK_ALIGNMENT, 1);
        0
    }

    /// Release: the last reference goes with the handle.
    fn release_surface(&mut self, _s: DdSurfaceRef) {}
}
