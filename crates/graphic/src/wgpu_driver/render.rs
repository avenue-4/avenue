//! The wgpu side: renders the draws and clears the Mac device produces
//! into a persistent back buffer, presents it, and reads it back.
//!
//! Draws are batched into one render pass until something needs the GPU
//! work done in order (a texture used by the batch changes, a present, a
//! read-back); clears are drawn in the pass as full-target triangles so
//! they keep their place among the draws and honour the scissor box, as
//! glClear does. The GL viewport is applied in the vertex shader (with the
//! scissor clipping to it), so viewports reaching past the target behave
//! as in GL.

// Renderer-private caches (textures, pipelines, samplers, bind groups) are looked up on every draw and never
// iterated for output, so ARCHITECTURE's fixed-SipHash rule (deterministic iteration order) does not apply: they
// sit below the driver line and use a cheap multiplicative (Fx-style) hasher instead.
type HashMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FxHasher>>;
type HashSet<K> = std::collections::HashSet<K, std::hash::BuildHasherDefault<FxHasher>>;

/// Fx-style hasher (rotate, xor, multiply) for small integer-like keys.
#[derive(Default, Clone, Copy)]
struct FxHasher(u64);

impl FxHasher {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    #[inline]
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(Self::K);
    }
}

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.add(u64::from(*b));
        }
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }
    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add(u64::from(i));
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::d3d::SurfaceRef;
use super::depth_ao::{DepthRelief, DepthReliefParams, ReliefInputs};
use super::gl_pixels;
use super::gl_state::{DrawCall, GlState, gl};
use super::mac_device::RenderSink;
use super::shaders::{DrawClass, FrameBlock, ModShaderSpec, ShaderError, ShaderRegistry, ShaderSet};
use super::surface::{self, TextureSurface, gl as tgl};
use super::vertex::CanonicalVertex;
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

mod fbo;
mod readback;
pub mod retained;
mod tex_groups;

/// State block size per draw: `Uniforms` in shader.wgsl, whose stride in the batch's storage
/// array (`draws`) is its size (608 bytes, a multiple of its 16-byte alignment).
const BLOCK_SIZE: usize = 608;
/// The block in 32-bit words.
const BLOCK_WORDS: usize = BLOCK_SIZE / 4;
/// Draws per batch before it is submitted anyway.
const MAX_BATCH: usize = 4096;
/// Bytes one batch vertex takes in the batch's vertex buffer (`vb`): the canonical vertex. Its
/// state block index (`db`, 4 bytes) is smaller, so `vb` is the vertex-sized buffer that fills first.
const BATCH_VERTEX_BYTES: u64 = std::mem::size_of::<CanonicalVertex>() as u64;
/// Bytes one batch index takes in the batch's index buffer at most (`u32` indices).
const BATCH_INDEX_BYTES: u64 = 4;
/// Port (speed): a batch with at most this many vertices uploads its index list as `u16` (its
/// indices are absolute, so the largest is `verts - 1`; one below 0xFFFF keeps clear of the
/// strip-restart value even though every pipeline draws lists).
const MAX_U16_VERTS: usize = 0xFFFF;

/// Counters of the renderer's GPU work, which exist only in Avenue (the original game's GL draws
/// immediately), since the last [`Renderer::take_draw_stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawStats {
    /// Draws the device handed in that produced geometry (`RenderSink::draw`).
    pub recorded_draws: u64,
    /// `draw_indexed` calls issued to wgpu for them.
    pub gpu_draws: u64,
    /// Recorded draws folded into the previous GPU draw (`recorded_draws - gpu_draws` per batch).
    pub merged_draws: u64,
    /// Batches submitted.
    pub submits: u64,
    /// Of `submits`, the batches drawn early because the next draw would have taken one of their
    /// buffers past the device's largest buffer (`batch_would_overflow`).
    pub byte_budget_submits: u64,
    /// Batches whose index list went to the GPU as `u16`.
    pub u16_submits: u64,
    /// Vertex, index and uniform buffers (re)allocated.
    pub buffer_allocs: u64,
    /// `set_bind_group(0, ..)` calls for draws (the per-draw uniform block).
    pub uniform_binds: u64,
    /// `set_bind_group(1, ..)` calls for draws (textures and samplers).
    pub tex_binds: u64,
    /// CPU time spent in [`Renderer::submit`] (buffer uploads, pass encoding, `queue.submit`).
    pub submit_ns: u64,
    /// Command buffers of batches, framebuffer blits and replays handed to the queue (a blit shares the
    /// batch's); in live play several may reach the GPU in one `queue.submit` ([`Self::gpu_submits`]).
    pub queue_submits: u64,
    /// Framebuffer blits made as texture copies (same size, not flipped, nothing clipped).
    pub fbo_copies: u64,
    /// Framebuffer blits drawn by the nearest-texel pass.
    pub fbo_draws: u64,
    /// Exists only in Avenue, for mod shaders: shadow-map passes encoded, and the caster draws in
    /// them.
    pub shadow_passes: u64,
    pub shadow_casters: u64,
    /// Exists only in Avenue, for mod shaders: post passes run on frames leaving the renderer (one per
    /// active post shader per frame; none inside a readback scope).
    pub post_passes: u64,
    /// Exists only in Avenue (live play): backing-store restores done as dirty tiles, and the tiles
    /// they copied (`dirty`).
    pub partial_restores: u64,
    pub restored_tiles: u64,
    /// Queue writes of the framebuffer blit pass's rectangles (none while they are unchanged).
    pub fbo_uniform_writes: u64,
    /// `queue.submit` calls: command buffers that waited for a submission point go out together.
    pub gpu_submits: u64,
}

thread_local! {
    /// Registered after wgpu's first calls on the thread, so its destructor
    /// runs before those of the thread-locals wgpu registered (destructors
    /// run in reverse order of registration).
    static TEARDOWN_GUARD: TeardownGuard = const { TeardownGuard };
}

struct TeardownGuard;

impl Drop for TeardownGuard {
    fn drop(&mut self) {
        THREAD_STATE.with(|tls| tls.tearing_down.set(true));
    }
}

/// Whether the thread's thread-local destructors are running: wgpu's Metal
/// backend cannot be torn down then (its queue waits inside an autorelease
/// pool, whose debug bookkeeping is a thread-local that may be gone).
pub(crate) fn thread_teardown_started() -> bool {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.tearing_down))
}

/// How DXT textures reach the GPU.
///
/// On the Mac the driver's DXT textures stay compressed up to the GPU:
/// `MacOpenGL` enumerates the `FourCC` formats DXT1/2/3/5 when the renderer has
/// `GL_ARB_texture_compression`; `SurfaceFormatEnumerator` keeps them (dest
/// formats 9..13) and `Init_PopulateInternalFormatTable` gives internal
/// formats 5/6/7 the DXT1/DXT3/DXT5 surfaces; `cTextureManager::`
/// `CreateD3DTexture` makes `FourCC` surfaces of them, `LoadTextureLevel` copies
/// the blocks in with `nsTexelOp::Copy_1UB`, and `CDirect3DDevice7::`
/// `UpdateRenderingState` uploads them with glCompressedTexImage2DARB /
/// glCompressedTexSubImage2DARB. `DXTTools`, the Mac's CPU DXT
/// decoder, is only reached through the image layer's FSH reader, not the driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DxtPath {
    /// BC1/BC2/BC3 textures, decoded by the GPU like the Mac's
    /// glCompressedTexImage2DARB uploads.
    Compressed,
    /// `av_image::dxt` (the `DXTTools` port) on the CPU, for adapters without
    /// BC compression, or levels whose size is not a multiple of 4.
    Cpu,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct PipelineKey {
    topology: u8,
    blend: Option<(u32, u32)>,
    depth_test: bool,
    depth_func: u32,
    depth_write: bool,
    cull: Option<u32>,
    polygon_mode: u32,
    /// Exists only in Avenue: set when the draw uses the mod scene shader (`shaders`). Never inside
    /// a readback scope.
    modded: bool,
    /// Exists only in Avenue (`retained`): reads 24-byte vertices without uv1 (a retained scene
    /// none of whose vertices uses it); uv1 then comes from a zero instance buffer.
    compact: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct SamplerKey {
    wrap_s: u32,
    wrap_t: u32,
    mag: u32,
    min: u32,
    max_level: u32,
    /// Exists only in Avenue (visual quality; the original's Mac GL driver never sets the texture
    /// anisotropy setting): the sampler's `anisotropy_clamp`. 1 (off) unless
    /// [`Renderer::anisotropy_for`] allows it; deterministic runs and readback scopes always get 1
    /// so their pixels stay the original's.
    anisotropy: u16,
}

/// Exists only in Avenue: the anisotropy live play asks for on fully trilinear samplers. 1 (off) until a mod's
/// `Anisotropy` render hint raises it (and 1 again once that mod goes away), as the original's Mac GL driver never
/// sets the texture anisotropy.
static LIVE_ANISOTROPY: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(1);

/// Exists only in Avenue: sets the anisotropy live play asks for, snapped down to a valid level (1, 2, 4, 8 or 16).
/// Samplers are cached per level, so the change shows from the next draw.
pub fn set_live_anisotropy(level: u16) {
    let snapped = match level {
        0 | 1 => 1,
        2..=3 => 2,
        4..=7 => 4,
        8..=15 => 8,
        _ => 16,
    };
    LIVE_ANISOTROPY.store(snapped, std::sync::atomic::Ordering::Relaxed);
}

/// Exists only in Avenue: the anisotropy live play asks for (1, 2, 4, 8 or 16; 1 by default).
#[must_use]
pub fn live_anisotropy() -> u16 {
    LIVE_ANISOTROPY.load(std::sync::atomic::Ordering::Relaxed)
}

struct GpuTex {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    generation: u64,
    levels: u32,
}

enum Op {
    /// The draw's state block is not part of it: every vertex carries its block's index
    /// (`Renderer::vert_blocks`), so draws with different blocks can share one GPU draw.
    Draw {
        pipeline: PipelineKey,
        textures: [Option<u64>; 2],
        samplers: [SamplerKey; 2],
        scissor: [u32; 4],
        /// Exists only in Avenue (mod shaders): the draw's class; with `casts`, it goes into the
        /// shadow map.
        class: DrawClass,
        /// Range of the batch's index list; indices are absolute (into the batch's vertices), so a
        /// draw needs no base vertex and consecutive compatible draws are one contiguous range.
        first_index: u32,
        index_count: u32,
    },
    Clear {
        color: Option<[f32; 4]>,
        depth: Option<f32>,
        scissor: [u32; 4],
    },
}

/// The colour target's second slot and the hand-over bookkeeping of the zero-copy frame path.
///
/// The compositor shows the texture [`Renderer::submitted_target`] hands out for several frames
/// while the driver goes on drawing, so the driver draws into the other slot after every
/// hand-out. The new drawing slot holds the frame before the one handed out; it is brought up to
/// date (`stale`) with one GPU copy the first time something touches the colour target, unless
/// that first touch overwrites the whole target (the game's backing-store restore), in which case
/// nothing is copied at all. Only used in live play (never in deterministic runs).
#[derive(Default)]
struct PingPong {
    /// Whether the driver hands out its slots instead of asking the compositor for a copy.
    enabled: bool,
    /// Slots in the ring (the drawing one included): 3 by default, which stays safe when the
    /// compositor applies a commit on another thread; the render thread asks for 4 (its frame is
    /// handed over one frame late).
    slots: usize,
    /// The slots not being drawn into, oldest hand-out first.
    spare: Vec<(wgpu::Texture, wgpu::TextureView)>,
    /// The slot last handed out: what the drawing slot must equal before it is touched.
    stale: Option<wgpu::Texture>,
    /// Hand-outs made without a copy.
    flips: u64,
    /// Catch-up copies the drawing slot needed (a touch that did not overwrite everything).
    syncs: u64,
    /// Catch-up copies avoided because the first touch overwrote the whole target.
    skipped_syncs: u64,
}

/// The textures that are ping-pong slots of some renderer: the compositor shows these without
/// copying them (the driver never draws into a slot it handed out until a newer one replaced it).
static PING_PONG_SLOTS: std::sync::Mutex<Vec<wgpu::Texture>> = std::sync::Mutex::new(Vec::new());

fn slots() -> std::sync::MutexGuard<'static, Vec<wgpu::Texture>> {
    PING_PONG_SLOTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether `texture` is a [`Renderer`] ping-pong slot, which the driver leaves untouched while it
/// is the latest handed out and the next frame is drawn in the other slot.
pub fn is_ping_pong_slot(texture: &wgpu::Texture) -> bool {
    slots().iter().any(|t| t == texture)
}

/// Whether this process is a player's live session: not a deterministic run and not an
/// automated one (`AVENUE_BACKGROUND` / `AVENUE_AUTOMATED`, set by the test tooling), which keep
/// the synchronous frame path so their readbacks stay exact.
pub fn live_play() -> bool {
    !framework::clock::deterministic()
        && ["AVENUE_BACKGROUND", "AVENUE_AUTOMATED"].iter().all(|k| std::env::var_os(k).is_none())
}

struct WindowTarget {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    blit: wgpu::RenderPipeline,
}

/// The ticks between a timestamp pair in milliseconds, given the queue's tick period in nanoseconds; None when the
/// pair is not increasing (a wrapped or unwritten counter) or the period is not a usable number.
pub fn timestamp_ms(begin: u64, end: u64, period_ns: f32) -> Option<f32> {
    if end <= begin || !period_ns.is_finite() || period_ns <= 0.0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    Some((end - begin) as f32 * period_ns / 1.0e6)
}

/// Exists only in Avenue, for the frame-rate readout: the last frame pass time on the GPU any renderer read back,
/// in nanoseconds (`u64::MAX`: none yet). Written by the game thread's renderer, read by the present thread.
static LATEST_GPU_PASS_NS: AtomicU64 = AtomicU64::new(u64::MAX);
/// Whether the readout shows the GPU's pass time: live renderers then read it back at every frame they hand out.
static GPU_TIMING_WANTED: AtomicBool = AtomicBool::new(false);

/// Exists only in Avenue: the frame-rate readout asks (`true`) or stops asking for the GPU's pass time
/// ([`latest_gpu_pass_ms`]). Read only in live play; a deterministic run never reads it back.
pub fn set_gpu_timing_wanted(on: bool) {
    GPU_TIMING_WANTED.store(on, Ordering::Relaxed);
}

/// Exists only in Avenue: the last frame pass time on the GPU a renderer read back, in milliseconds; None before
/// one was read (no timestamp queries, or the readout never asked).
pub fn latest_gpu_pass_ms() -> Option<f32> {
    let ns = LATEST_GPU_PASS_NS.load(Ordering::Relaxed);
    (ns != u64::MAX).then(|| ns.to_f32_lossy() / 1.0e6)
}

/// Publishes a pass time read back (`None`, nothing new, keeps the last).
fn publish_gpu_pass_ms(ms: Option<f32>) {
    if let Some(ms) = ms.filter(|ms| ms.is_finite()) {
        let ns = (f64::from(ms) * 1.0e6).round().clamp(0.0, (u64::MAX - 1).to_f64_lossy());
        LATEST_GPU_PASS_NS.store(ns.trunc_sat::<u64>(), Ordering::Relaxed);
    }
}

/// Times one render pass on the GPU with a pair of timestamp queries, read back without waiting.
struct GpuTimer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    period_ns: f32,
    /// A pair was copied to `read` by a pass that is (or was) submitted, and `read` is not mapped yet.
    copied: bool,
    /// `read` is being mapped; set once the mapping finished.
    pending: Option<Arc<AtomicBool>>,
    /// The last pair read back.
    last_ms: Option<f32>,
}

impl GpuTimer {
    /// A timer; None when the device was made without timestamp queries.
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("frame pass timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        });
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            set,
            resolve: buffer("timestamps resolve", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buffer("timestamps read", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            period_ns: queue.get_timestamp_period(),
            copied: false,
            pending: None,
            last_ms: None,
        })
    }

    /// The timestamp writes of the pass to time (a pair is written only while no readback is in flight).
    fn writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }
    }

    /// Whether a new pair can be captured: no pair is waiting to be read back.
    fn idle(&self) -> bool {
        self.pending.is_none() && !self.copied
    }

    /// A pass in `enc` clearing `mark` (a 1x1 target) that writes the first timestamp of the pair (`end`: the
    /// second): the bracket around work another encoder records, for a stage whose passes are not encoded here.
    /// A pass with no work may be dropped by the backend before its timestamps are written, so the mark clears.
    fn mark(&self, enc: &mut wgpu::CommandEncoder, mark: &wgpu::TextureView, end: bool) {
        let index = Some(u32::from(end));
        let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("timestamp mark"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: mark,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: Some(wgpu::RenderPassTimestampWrites {
                query_set: &self.set,
                beginning_of_pass_write_index: if end { None } else { index },
                end_of_pass_write_index: if end { index } else { None },
            }),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }

    /// Copies the pair the pass wrote to the readback buffer (skipped while the last readback is not done).
    fn resolve(&mut self, enc: &mut wgpu::CommandEncoder) {
        if self.pending.is_some() || self.copied {
            return;
        }
        enc.resolve_query_set(&self.set, 0..2, &self.resolve, 0);
        enc.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, 16);
        self.copied = true;
    }

    /// Reads the pair once its mapping finished; the last time otherwise.
    fn poll(&mut self, device: &wgpu::Device) -> Option<f32> {
        // The copy was submitted with its batch (a batch is encoded and submitted together): map the result now.
        if std::mem::take(&mut self.copied) {
            let done = Arc::new(AtomicBool::new(false));
            let flag = done.clone();
            self.read.slice(..).map_async(wgpu::MapMode::Read, move |r| flag.store(r.is_ok(), Ordering::SeqCst));
            self.pending = Some(done);
        }
        if let Some(done) = &self.pending {
            let _ = device.poll(wgpu::PollType::Poll);
            if done.load(Ordering::SeqCst) {
                let ticks = {
                    let data = self.read.slice(..).get_mapped_range().ok();
                    data.map(|d| {
                        let word = |i: usize| u64::from_le_bytes(d[i..i + 8].try_into().unwrap_or([0; 8]));
                        (word(0), word(8))
                    })
                };
                self.read.unmap();
                self.pending = None;
                if let Some((begin, end)) = ticks {
                    self.last_ms = timestamp_ms(begin, end, self.period_ns).or(self.last_ms);
                }
            }
        }
        self.last_ms
    }
}

/// The renderer.
pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub dxt_path: DxtPath,
    /// `force_cpu_dxt` was called (kept across a new device).
    cpu_dxt_forced: bool,
    polygon_line: bool,
    polygon_point: bool,
    window: Option<WindowTarget>,
    /// What a new device after a loss is made from: the instance, the
    /// adapter, and the window a lost surface is recreated for.
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    window_handle: Option<Arc<winit::window::Window>>,
    /// Set by the device's lost callback.
    device_lost: Arc<AtomicBool>,
    /// `get_current_texture` reported the surface lost.
    surface_lost: bool,
    /// `MacOpenGL::ShutdownOpenGL` ran: no context until the next one
    /// (`resize`) or `reinit`.
    released: bool,
    pub width: u32,
    pub height: u32,
    /// Exists only in Avenue, for `HiDPI` (see [`Renderer::set_render_scale`]): target pixels per
    /// back-buffer pixel; the front end sets the window's scale factor, 1 (the original) elsewhere.
    scale: u32,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    /// The 2-slot colour target handed to the compositor without a copy ([`PingPong`]).
    pp: PingPong,
    /// Times the frame pass on the GPU; None when the device lacks timestamp queries.
    gpu_timer: Option<GpuTimer>,
    /// glDrawPixels of depth: pipeline and bind group layout, made on
    /// first use.
    depth_pixels: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    module: wgpu::ShaderModule,
    clear_module: wgpu::ShaderModule,
    uniform_bgl: wgpu::BindGroupLayout,
    tex_bgl: wgpu::BindGroupLayout,
    clear_bgl: wgpu::BindGroupLayout,
    blit_bgl: wgpu::BindGroupLayout,
    main_layout: wgpu::PipelineLayout,
    clear_layout: wgpu::PipelineLayout,
    /// Mod shader slots, frame block and post chain, which exist only in Avenue; the base set by
    /// default.
    shaders: ShaderRegistry,
    pipelines: HashMap<PipelineKey, wgpu::RenderPipeline>,
    clear_pipelines: HashMap<(bool, bool), wgpu::RenderPipeline>,
    samplers: HashMap<SamplerKey, wgpu::Sampler>,
    textures: HashMap<u64, GpuTex>,
    white_view: wgpu::TextureView,
    // The batch being built.
    ops: Vec<Op>,
    verts: Vec<CanonicalVertex>,
    /// Per vertex of `verts`: the index of its draw's state block in `uniforms` (vertex buffer 1).
    vert_blocks: Vec<u32>,
    indices: Vec<u32>,
    /// The batch's state blocks, `BLOCK_WORDS` words each (the storage array `draws`).
    uniforms: Vec<u32>,
    clear_uniforms: Vec<u8>,
    batch_textures: HashSet<u64>,
    /// The pipeline, samplers and textures of the batch's last draw, already in `pipelines`,
    /// `samplers` and `batch_textures` (None at the start of a batch).
    last_keys: Option<(PipelineKey, [SamplerKey; 2], [Option<u64>; 2])>,
    /// Draws recorded into the batch (the `MAX_BATCH` cadence; merged draws count too).
    batch_draws: usize,
    /// The most bytes one buffer of a batch may take (the device's largest buffer): a draw that
    /// would take the batch's vertices or indices past it draws the batch first
    /// ([`batch_would_overflow`]).
    batch_byte_limit: u64,
    /// Port (speed): consecutive compatible draws are merged into one GPU draw
    /// ([`Renderer::set_draw_merging`]); on by default.
    merge_draws: bool,
    /// The batch's index list narrowed to `u16` at submit (capacity kept between submits).
    indices16: Vec<u16>,
    stats: DrawStats,
    /// Persistent GPU buffers of the batch, grown by doubling and refilled at every submit
    /// ([`Upload`]) instead of allocating new buffers (port plumbing, the pixels are the same).
    vb: Option<GrowBuf>,
    /// `vert_blocks` on the GPU.
    db: Option<GrowBuf>,
    ib: Option<GrowBuf>,
    /// Exists only in Avenue (live play): the reused staging chunks of the batch writes.
    belt: wgpu::util::StagingBelt,
    /// Whether live batches use `belt`; tests turn it off for the reference picture.
    staged_uploads: bool,
    /// Exists only in Avenue (live play): finished command buffers waiting for the next submission point
    /// ([`Renderer::flush_pending`]), in the order they were finished.
    pending_cmds: Vec<wgpu::CommandBuffer>,
    /// Whether every command buffer goes to the queue alone; tests turn it on for the reference picture.
    coalesce_off: bool,
    /// State-block storage buffer and its bind group (rebuilt only when the buffer is reallocated), same for clears.
    ub: Option<(GrowBuf, wgpu::BindGroup)>,
    cub: Option<(GrowBuf, wgpu::BindGroup)>,
    /// Texture bind groups by (texture uids, samplers). A GPU texture's view changes only when its entry
    /// of `textures` is replaced or dropped, and those places drop the groups that bind it. Past its limit
    /// the cache drops only groups no resident retained scene uses and no recent draw asked for.
    tex_groups: tex_groups::TexGroups<([Option<u64>; 2], [SamplerKey; 2]), wgpu::BindGroup>,
    /// The framebuffer objects Render3D makes for its backing store
    /// (`fbo`).
    fbos: fbo::Framebuffers,
    /// The game's readbacks at scale 1 (`readback`): the targets of the other scale, kept
    /// between readbacks, and the open scope.
    spare: Option<readback::Spare>,
    readback: Option<readback::Scope>,
    /// Port (speed): the mappable buffer of the last `read_texture`, reused by the next one
    /// that fits in it (the advisor heads read their window every frame).
    readback_buf: Option<wgpu::Buffer>,
    /// Exists only in Avenue (render thread): dead surface uids come through the command queue
    /// ([`Renderer::queue_dead`]) instead of [`DEAD_SURFACES`], so they reach the renderer after
    /// the queued draws that still bind them.
    pub(super) dead_in_stream: bool,
    /// Uids queued by [`Renderer::queue_dead`], dropped at the next `collect_textures`.
    dead_queued: Vec<u64>,
    /// Exists only in Avenue (speed): the camera override every normal batch binds in deterministic
    /// runs and readback scopes (all zeros: replay camera off, exact `textureSample`).
    camera_off: wgpu::Buffer,
    /// Exists only in Avenue (live play): the camera override of every other normal batch: replay
    /// camera off, sharp mip bias on (`on = (0, 1, 0, 0)`, shader.wgsl `fs_main`).
    camera_live: wgpu::Buffer,
    /// Exists only in Avenue: whether the cached `ub` bind group binds `camera_live` (else
    /// `camera_off`).
    ub_camera_live: bool,
    /// Exists only in Avenue (speed): the static scene and its capture.
    retained: retained::Retained,
    /// Exists only in Avenue (live play): what each colour slot and the depth buffer differ in from the
    /// backing store ([`dirty`]).
    dirty: dirty::Dirty,
    /// The next `queue_submit` is one whose writes `dirty` already knows; any other writes unknown
    /// places.
    tracked_submit: bool,
    /// Exists only in Avenue (visual quality): the built-in depth relief stage after the post chain
    /// ([`super::depth_ao`]); off, with nothing on the GPU, by default.
    relief: DepthRelief,
    /// Times the relief stage's passes; made on its first active frame, None without timestamp queries.
    relief_timer: Option<GpuTimer>,
    /// Times the post chain (live only); made on its first live frame with post passes, None without timestamp
    /// queries.
    post_timer: Option<GpuTimer>,
    /// The 1x1 target the post timer's marks clear ([`GpuTimer::mark`]); made with the timer.
    post_mark: Option<wgpu::TextureView>,
}

/// One state block being packed (`Renderer::push_uniforms`): its words and how many are written.
struct BlockWriter {
    w: [u32; BLOCK_WORDS],
    n: usize,
}

impl BlockWriter {
    fn u(&mut self, v: u32) {
        self.w[self.n] = v;
        self.n += 1;
    }

    fn f(&mut self, vs: &[f32]) {
        for v in vs {
            self.u(v.to_bits());
        }
    }
}

/// Size of a staging chunk; larger writes get a chunk of their own.
const STAGING_CHUNK: u64 = 512 * 1024;
/// Writes above this go through the queue, so that a one-off giant batch does not leave a
/// staging chunk of its size behind.
const STAGING_MAX_WRITE: usize = 16 * 1024 * 1024;

/// The most finished command buffers that wait for a submission point together ([`Renderer::flush_pending`]);
/// the next one sends them all.
const MAX_PENDING_CMDS: usize = 16;

/// Where a batch's buffer writes go. `queue.write_buffer` makes a new staging buffer at every
/// call; the belt reuses mapped chunks, and its copies run in `enc` ahead of the passes that
/// read the targets.
struct Upload<'a> {
    queue: &'a wgpu::Queue,
    belt: Option<&'a mut wgpu::util::StagingBelt>,
    enc: &'a mut wgpu::CommandEncoder,
}

impl Upload<'_> {
    /// Writes `contents` (whole words) at the start of `target`.
    fn write(&mut self, target: &wgpu::Buffer, contents: &[u8]) {
        let len = contents.len() as u64;
        if let Some(belt) = self.belt.as_mut()
            && contents.len() <= STAGING_MAX_WRITE
            // Power-of-two sizes keep the oversized chunks few and reusable.
            && let Some(size) = wgpu::BufferSize::new(len.next_power_of_two())
        {
            let staging = belt.allocate(size, wgpu::BufferSize::new(4).expect("non-zero"));
            // The view cannot be had on a lost device: the queue write below then stands in.
            if let Ok(mut view) = staging.slice(..len).get_mapped_range_mut() {
                view.copy_from_slice(contents);
                drop(view);
                self.enc.copy_buffer_to_buffer(staging.buffer(), staging.offset(), target, 0, len);
                return;
            }
        }
        self.queue.write_buffer(target, 0, contents);
    }
}

/// A GPU buffer that is refilled through [`Upload`] and reallocated (doubling) only when too small.
struct GrowBuf {
    buffer: wgpu::Buffer,
    size: u64,
}

/// The size a [`GrowBuf`] is (re)allocated to when it must hold `need` bytes and now holds `old`:
/// twice the old size or `need`, whichever is larger, at least 4 KiB, rounded up to a power of two
/// so that a growing batch reallocates rarely. The doubling never goes past `max` (the device's
/// largest buffer) while `need` itself fits in it: a 300 MiB need after a 256 MiB buffer gets
/// 512 MiB on a 1 GiB device but 384 MiB on a 384 MiB one, where plain doubling asked for 512 MiB.
/// A `need` past `max` is returned rounded as before; the batch byte budget
/// ([`batch_would_overflow`]) keeps every batch below that.
fn grow_size(need: u64, old: u64, max: u64) -> u64 {
    let doubled = need.max(old.saturating_mul(2)).max(4096);
    let size = doubled.checked_next_power_of_two().unwrap_or(doubled);
    let max = max & !3;
    if need <= max { size.min(max) } else { size }
}

/// Whether a draw adding `add_verts` vertices and at most `add_indices` indices to a batch that
/// holds `verts` vertices and `indices` indices would take the batch's vertex buffer or index buffer
/// past `limit` bytes (the device's largest buffer). The batch is then drawn first, so that no
/// buffer of it is ever asked for more than the device holds.
///
/// [`MAX_BATCH`] bounds a batch's draws, not its bytes: a draw carries up to a whole ring of the
/// primitive manager (32768 vertices, 1 MiB), so 4096 of them can reach 4 GiB. A city of the
/// original's sizes never comes near the limit, so its batches are split exactly as before.
fn batch_would_overflow(verts: usize, indices: usize, add_verts: usize, add_indices: usize, limit: u64) -> bool {
    let vert_bytes = (verts as u64).saturating_add(add_verts as u64).saturating_mul(BATCH_VERTEX_BYTES);
    let index_bytes = (indices as u64).saturating_add(add_indices as u64).saturating_mul(BATCH_INDEX_BYTES);
    vert_bytes > limit || index_bytes > limit
}

impl GrowBuf {
    fn fill(
        slot: &mut Option<GrowBuf>,
        dev: &wgpu::Device,
        upload: &mut Upload<'_>,
        usage: wgpu::BufferUsages,
        contents: &[u8],
    ) -> bool {
        Self::fill_min(slot, dev, upload, usage, contents, 0)
    }

    /// Writes `data` at offset 0, growing the buffer to hold at least `max(data, min)` bytes; true when it was
    /// (re)allocated.
    fn fill_min(
        slot: &mut Option<GrowBuf>,
        dev: &wgpu::Device,
        upload: &mut Upload<'_>,
        usage: wgpu::BufferUsages,
        contents: &[u8],
        min: u64,
    ) -> bool {
        let need = (contents.len() as u64).max(min).next_multiple_of(4);
        let realloc = slot.as_ref().is_none_or(|g| g.size < need);
        if realloc {
            let size = grow_size(need, slot.as_ref().map_or(0, |g| g.size), dev.limits().max_buffer_size);
            let buffer = dev.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            *slot = Some(GrowBuf { buffer, size });
        }
        if !contents.is_empty() {
            debug_assert!(contents.len().is_multiple_of(4));
            upload.write(&slot.as_ref().expect("allocated").buffer, contents);
        }
        realloc
    }
}

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// `Depth32Float` rather than the Mac's 24-bit depth buffer: depth must be
/// copied out (glReadPixels of `GL_DEPTH_COMPONENT` for depth regions),
/// which wgpu allows for this format only. Apple GPUs store `Depth24Plus` as
/// 32-bit floats anyway.
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

fn gl_compare(f: u32) -> wgpu::CompareFunction {
    match f {
        gl::NEVER => wgpu::CompareFunction::Never,
        gl::LESS => wgpu::CompareFunction::Less,
        gl::EQUAL => wgpu::CompareFunction::Equal,
        gl::LEQUAL => wgpu::CompareFunction::LessEqual,
        gl::GREATER => wgpu::CompareFunction::Greater,
        gl::NOTEQUAL => wgpu::CompareFunction::NotEqual,
        gl::GEQUAL => wgpu::CompareFunction::GreaterEqual,
        _ => wgpu::CompareFunction::Always,
    }
}

fn gl_blend(f: u32) -> wgpu::BlendFactor {
    use wgpu::BlendFactor as B;
    match f {
        // `gl::ZERO` and anything unknown both map to `Zero` (the last arm).
        gl::ONE => B::One,
        gl::SRC_COLOR => B::Src,
        gl::ONE_MINUS_SRC_COLOR => B::OneMinusSrc,
        gl::SRC_ALPHA => B::SrcAlpha,
        gl::ONE_MINUS_SRC_ALPHA => B::OneMinusSrcAlpha,
        gl::DST_ALPHA => B::DstAlpha,
        gl::ONE_MINUS_DST_ALPHA => B::OneMinusDstAlpha,
        gl::DST_COLOR => B::Dst,
        gl::ONE_MINUS_DST_COLOR => B::OneMinusDst,
        gl::SRC_ALPHA_SATURATE => B::SrcAlphaSaturated,
        _ => B::Zero,
    }
}

/// Expands a 5-bit channel by bit replication.
#[inline]
fn x5(c: u32) -> u8 {
    ((c << 3) | (c >> 2)).trunc::<u8>()
}

/// Appends the draw's `len` source indices (`src(i)`) to `out` as a list: triangle fans and strips become
/// triangle lists, line strips line lists. Returns the topology (0 points, 1 lines, 2 triangles).
fn expand_indices(prim: u32, len: usize, src: impl Fn(usize) -> u32, out: &mut Vec<u32>) -> u8 {
    match prim {
        gl::POINTS => {
            out.extend((0..len).map(src));
            0
        }
        gl::LINES => {
            out.extend((0..len).map(src));
            1
        }
        gl::LINE_STRIP => {
            out.reserve(len.saturating_sub(1) * 2);
            for i in 0..len.saturating_sub(1) {
                out.extend([src(i), src(i + 1)]);
            }
            1
        }
        gl::TRIANGLE_STRIP => {
            out.reserve(len.saturating_sub(2) * 3);
            for i in 0..len.saturating_sub(2) {
                if i % 2 == 0 {
                    out.extend([src(i), src(i + 1), src(i + 2)]);
                } else {
                    out.extend([src(i + 1), src(i), src(i + 2)]);
                }
            }
            2
        }
        gl::TRIANGLE_FAN => {
            out.reserve(len.saturating_sub(2) * 3);
            for i in 1..len.saturating_sub(1) {
                out.extend([src(0), src(i), src(i + 1)]);
            }
            2
        }
        _ => {
            out.extend((0..len).map(src));
            2
        }
    }
}

/// A draw's indices appended to `out`, rebased by `base` onto the batch's vertex list, as
/// [`expand_indices`] lists them: the draw's own `indices`, or its `count` vertices in order. List
/// primitives (points, lines, triangles and anything unknown) are copied straight through, one
/// pass with no per-index call; strips and fans go through the expansion. Returns the topology.
fn expand_draw_indices(prim: u32, indices: Option<&[u32]>, count: usize, base: u32, out: &mut Vec<u32>) -> u8 {
    let list = match prim {
        gl::POINTS => Some(0),
        gl::LINES => Some(1),
        gl::LINE_STRIP | gl::TRIANGLE_STRIP | gl::TRIANGLE_FAN => None,
        _ => Some(2),
    };
    match (list, indices) {
        (Some(topology), Some(ix)) => {
            out.extend(ix.iter().map(|&i| base + i));
            topology
        }
        (Some(topology), None) => {
            out.extend((0..count).map(|i| base + i.trunc::<u32>()));
            topology
        }
        (None, Some(ix)) => expand_indices(prim, ix.len(), |i| base + ix[i], out),
        (None, None) => expand_indices(prim, count, |i| base + i.trunc::<u32>(), out),
    }
}

/// The level's texels as RGBA8, from the surface's pixel format.
fn decode_level(s: &TextureSurface, level: u32, offset: usize) -> Vec<u8> {
    let (w, h) = s.level_dims(level);
    let n = (w * h) as usize;
    let mem = &s.memory[offset.min(s.memory.len())..];
    let mut out = vec![0u8; n * 4];
    let internal = surface::gl_internal_format(&s.format);
    let rd16 = |i: usize| mem.get(i * 2..i * 2 + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])));
    let rd32 = |i: usize| mem.get(i * 4..i * 4 + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    for i in 0..n {
        let px = match internal {
            tgl::RGB8 => {
                let v = rd32(i);
                [(v >> 16).trunc::<u8>(), (v >> 8).trunc::<u8>(), v.trunc::<u8>(), 255]
            }
            tgl::RGBA8 => {
                let v = rd32(i);
                [(v >> 16).trunc::<u8>(), (v >> 8).trunc::<u8>(), v.trunc::<u8>(), (v >> 24) as u8]
            }
            tgl::RGBA4 => {
                let v = rd16(i);
                [
                    ((v >> 8) & 0xf) as u8 * 17,
                    ((v >> 4) & 0xf) as u8 * 17,
                    (v & 0xf) as u8 * 17,
                    ((v >> 12) & 0xf) as u8 * 17,
                ]
            }
            tgl::RGB5_A1 => {
                let v = rd16(i);
                [x5((v >> 10) & 0x1f), x5((v >> 5) & 0x1f), x5(v & 0x1f), if v & 0x8000 != 0 { 255 } else { 0 }]
            }
            _ => {
                let v = rd32(i);
                v.to_le_bytes()
            }
        };
        out[i * 4..i * 4 + 4].copy_from_slice(&px);
    }
    out
}

/// `HiDPI` ([`Renderer::set_render_scale`]): `w`×`h` pixels of `bpp` values, each
/// repeated over an `s`×`s` block.
fn upsample<T: Copy>(src: &[T], w: usize, h: usize, s: usize, bpp: usize) -> Vec<T> {
    if src.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(src.len() * s * s);
    for y in 0..h {
        let row = &src[y * w * bpp..(y + 1) * w * bpp];
        let start = out.len();
        for px in row.chunks_exact(bpp) {
            for _ in 0..s {
                out.extend_from_slice(px);
            }
        }
        for _ in 1..s {
            out.extend_from_within(start..start + w * s * bpp);
        }
    }
    out
}

/// `HiDPI` ([`Renderer::set_render_scale`]): an RGBA8 image whose rows are `stride`
/// pixels wide, reduced to `w`×`h` pixels each the rounded mean of its `s`×`s` block.
pub fn downsample_rgba(src: &[u8], stride: u32, w: u32, h: u32, s: u32) -> Vec<u8> {
    let (stride, w, h, s) = (stride as usize, w as usize, h as usize, s as usize);
    let n = (s * s).trunc::<u32>();
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for by in 0..s {
                let at = ((y * s + by) * stride + x * s) * 4;
                for q in src[at..at + s * 4].as_chunks::<4>().0 {
                    for c in 0..4 {
                        sum[c] += u32::from(q[c]);
                    }
                }
            }
            let o = (y * w + x) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + n / 2) / n).trunc::<u8>();
            }
        }
    }
    out
}

/// GPU-to-CPU copies made by the renderers ([`readback_count`]). Port (speed): a process-wide atomic
/// instead of a thread-local so a renderer running on its own thread is counted too.
static READBACKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Uids of surfaces dropped since the renderer last looked (see `collect_textures`).
static DEAD_SURFACES: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Exists only in Avenue (render thread): takes the uids of the surfaces dropped so far, for the
/// game thread to queue them in order with its draws ([`Renderer::queue_dead`]).
pub(super) fn take_dead_surfaces() -> Vec<u64> {
    std::mem::take(&mut *DEAD_SURFACES.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// Port (speed): replaces the renderer's `Rc::Weak` liveness check (see `collect_textures`).
impl Drop for TextureSurface {
    fn drop(&mut self) {
        DEAD_SURFACES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(self.uid);
    }
}

/// Exists only in Avenue, as instrumentation: how many GPU-to-CPU copies (glReadPixels, the back
/// buffer read, the backing store's reads) the renderers of this thread made so far. The front
/// end's normal frame path makes none (the 3D stays on the GPU, `compositor`); its tests check the
/// count.
pub fn readback_count() -> u64 {
    READBACKS.load(Ordering::Relaxed)
}

thread_local! {
    /// [`READBACKS`] of the calling thread alone ([`readback_count_on_this_thread`]).
    static THREAD_READBACKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Exists only in Avenue, as instrumentation: [`readback_count`] for the copies made on the calling
/// thread only, which other threads' renderers (tests running side by side) do not move.
pub fn readback_count_on_this_thread() -> u64 {
    THREAD_READBACKS.with(std::cell::Cell::get)
}

impl Renderer {
    /// A renderer on a device it shares with the front end's presenter (one wgpu device for
    /// the driver and the window: the 3D frame never leaves the GPU, see `compositor`).
    pub fn new_shared(gpu: &super::compositor::SharedGpu, width: u32, height: u32) -> Self {
        let mut r = Self::build(
            gpu.instance.clone(),
            gpu.adapter.clone(),
            gpu.device.clone(),
            gpu.queue.clone(),
            None,
            None,
            width,
            height,
        );
        // Live play hands the compositor the driver's slots; deterministic runs keep the plain path.
        r.set_ping_pong(live_play() && std::env::var_os("AVENUE_PING_PONG").is_none_or(|v| v != "0"));
        r
    }

    /// Turns the zero-copy frame hand-over on or off ([`PingPong`]). Off at once: the drawing slot
    /// is made current and the spare is dropped.
    pub fn set_ping_pong(&mut self, on: bool) {
        if !on {
            self.pp_sync();
            self.pp_reset();
        }
        self.pp.enabled = on;
    }

    /// How many colour slots the hand-over rotates through (2 at least; 3 by default).
    pub fn set_ping_pong_slots(&mut self, slots: usize) {
        self.pp.slots = slots.clamp(2, 6);
        self.pp_sync();
        self.pp_reset();
    }

    /// Whether the zero-copy frame hand-over is on.
    pub fn ping_pong_enabled(&self) -> bool {
        self.pp.enabled
    }

    /// `(hand-outs made without a copy, catch-up copies, catch-up copies avoided)` since the start.
    pub fn ping_pong_counts(&self) -> (u64, u64, u64) {
        (self.pp.flips, self.pp.syncs, self.pp.skipped_syncs)
    }

    /// Forgets the spare slot and what is owed to the drawing slot (the targets were replaced).
    fn pp_reset(&mut self) {
        self.pp.stale = None;
        let mut reg = slots();
        for (t, _) in self.pp.spare.drain(..) {
            reg.retain(|s| *s != t);
        }
        let own = self.color.clone();
        reg.retain(|s| *s != own);
        drop(reg);
        self.dirty_forget_spares();
    }

    /// Brings the drawing slot up to date with the slot last handed out, when it is owed that:
    /// one full-target GPU copy, before anything reads or writes the colour target.
    fn pp_sync(&mut self) {
        let Some(front) = self.pp.stale.take() else { return };
        if front.size() != self.color.size() {
            return;
        }
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("slot sync") });
        enc.copy_texture_to_texture(front.as_image_copy(), self.color.as_image_copy(), front.size());
        self.tracked_submit = true;
        self.queue_submit(enc);
        self.pp.syncs += 1;
        self.dirty_after_sync(&front);
    }

    /// Hands out the finished colour target: it stays untouched until the next hand-out, and the
    /// driver goes on in the other slot. None when the zero-copy path cannot serve (off, a
    /// readback scope is open).
    fn pp_hand_out(&mut self) -> Option<wgpu::Texture> {
        if !self.pp.enabled || self.readback.is_some() {
            return None;
        }
        // Nothing touched the drawing slot since the last hand-out: that frame is still the picture.
        if self.ops.is_empty()
            && let Some(front) = self.pp.stale.clone()
        {
            return Some(front);
        }
        let (w, h) = (self.color.width(), self.color.height());
        let want = if self.pp.slots == 0 { 2 } else { self.pp.slots.max(2) - 1 };
        if self.pp.spare.len() != want || self.pp.spare.iter().any(|(t, _)| (t.width(), t.height()) != (w, h)) {
            self.pp_reset();
            let mut reg = slots();
            reg.push(self.color.clone());
            for _ in 0..want {
                let (t, v) = Self::make_color(&self.device, w, h);
                reg.push(t.clone());
                self.pp.spare.push((t, v));
            }
        }
        let (next, next_view) = self.pp.spare.remove(0);
        let front = std::mem::replace(&mut self.color, next);
        let front_view = std::mem::replace(&mut self.color_view, next_view);
        self.pp.spare.push((front.clone(), front_view));
        self.pp.stale = Some(front.clone());
        self.pp.flips += 1;
        Some(front)
    }

    /// The device features the renderer asks for (BC compression, line and point polygon
    /// modes) that `adapter` has, and its resolution limits: a shared device is made with them.
    pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
        let wanted = wgpu::Features::TEXTURE_COMPRESSION_BC
            | wgpu::Features::POLYGON_MODE_LINE
            | wgpu::Features::POLYGON_MODE_POINT
            | wgpu::Features::TIMESTAMP_QUERY;
        wgpu::DeviceDescriptor {
            label: Some("sglwgpu"),
            required_features: adapter.features() & wanted,
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }
    }

    /// The colour target (the back buffer at the render scale) after what is queued was
    /// submitted, with the device it lives on; None while there is no context.
    pub fn submitted_target(&mut self) -> Option<(wgpu::Texture, wgpu::Device, wgpu::Queue)> {
        // Whoever takes the target reads it after every command buffer that draws it.
        self.flush_pending();
        if self.pp.stale.is_some()
            && self.ops.is_empty()
            && !self.released
            && !self.shaders.has_post()
            && !self.depth_relief_live()
        {
            // Idle frame: the slot last handed out is still the picture; no catch-up copy for it.
            let front = self.pp.stale.clone()?;
            return Some((front, self.device.clone(), self.queue.clone()));
        }
        self.submit();
        if self.released {
            return None;
        }
        let target = match self.run_post_chain() {
            Some(t) => t,
            None => self.pp_hand_out().unwrap_or_else(|| self.color.clone()),
        };
        // Live only, while the advanced readout shows it: the pass time is read back (never waiting for the GPU).
        if GPU_TIMING_WANTED.load(Ordering::Relaxed) && !framework::clock::deterministic() {
            let _ = self.last_gpu_pass_ms();
        }
        Some((target, self.device.clone(), self.queue.clone()))
    }

    /// The instance a renderer without a window asks for: wgpu's defaults without debug labels (`WGPU_DEBUG=1` puts
    /// them back). Labels only help a GPU capture of a window. With them, debug builds name every object through the
    /// Vulkan loader's debug-utils entry points, and on Linux the loader crashed there (SIGSEGV in `libvulkan.so.1`)
    /// while several headless renderers ran at once, as the tests do on lavapipe.
    #[must_use]
    pub fn headless_instance_descriptor() -> wgpu::InstanceDescriptor {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.flags.remove(wgpu::InstanceFlags::DEBUG);
        descriptor.with_env()
    }

    /// A renderer with an offscreen back buffer of `width`×`height`.
    pub fn new_headless(width: u32, height: u32) -> Option<Self> {
        let instance = wgpu::Instance::new(Self::headless_instance_descriptor());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        let (device, queue) = Self::request_device(&adapter)?;
        Some(Self::build(instance, adapter, device, queue, None, None, width, height))
    }

    /// A renderer presenting to `window`.
    pub fn new_for_window(window: Arc<winit::window::Window>, width: u32, height: u32) -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance.create_surface(window.clone()).ok()?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .ok()?;
        let (device, queue) = Self::request_device(&adapter)?;
        Some(Self::build(instance, adapter, device, queue, Some(window), Some(surface), width, height))
    }

    /// The device the renderer asks for: BC compression and line/point
    /// polygon modes when the adapter has them.
    fn request_device(adapter: &wgpu::Adapter) -> Option<(wgpu::Device, wgpu::Queue)> {
        pollster::block_on(adapter.request_device(&Self::device_descriptor(adapter))).ok()
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        window_handle: Option<Arc<winit::window::Window>>,
        surface: Option<wgpu::Surface<'static>>,
        width: u32,
        height: u32,
    ) -> Self {
        let features = device.features();
        let gpu_timer = GpuTimer::new(&device, &queue);
        TEARDOWN_GUARD.with(|_| {});
        let device_lost = Arc::new(AtomicBool::new(false));
        let flag = device_lost.clone();
        device.set_device_lost_callback(move |_reason, _message| flag.store(true, Ordering::SeqCst));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fixed function"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let clear_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clear"),
            source: wgpu::ShaderSource::Wgsl(include_str!("clear.wgsl").into()),
        });
        let blit_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blit"),
            source: wgpu::ShaderSource::Wgsl(include_str!("blit.wgsl").into()),
        });
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            count: None,
        };
        // The draws' state blocks: one read-only storage array per batch (shader.wgsl `draws`).
        let blocks_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(BLOCK_SIZE as u64),
            },
            count: None,
        };
        // Exists only in Avenue (`retained`): the replay camera (shader.wgsl `camera_override`);
        // every normal batch binds `camera_off` (`on` all 0) or, in live play, `camera_live` (only
        // the fragment stage's sharp mip flag `on.y` set).
        let camera_entry = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(retained::CAMERA_OVERRIDE_SIZE),
            },
            count: None,
        };
        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[blocks_entry, camera_entry],
        });
        let camera_off = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera override off"),
            size: retained::CAMERA_OVERRIDE_SIZE,
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let camera_live = {
            use wgpu::util::DeviceExt;
            let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("camera override live"),
                contents: &retained::camera_bytes(&identity, &identity, false, true, None),
                usage: wgpu::BufferUsages::UNIFORM,
            })
        };
        let clear_bgl = device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[uniform_entry] });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let samp_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[tex_entry(0), samp_entry(1), tex_entry(2), samp_entry(3)],
        });
        let blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[tex_entry(0), samp_entry(1)],
        });
        let main_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&uniform_bgl), Some(&tex_bgl)],
            immediate_size: 0,
        });
        let clear_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&clear_bgl)],
            immediate_size: 0,
        });
        let shaders = ShaderRegistry::new(&device, &uniform_bgl, &tex_bgl);
        let white = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("unbound unit"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            white.as_image_copy(),
            &[255, 255, 255, 255],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: None },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let white_view = white.create_view(&wgpu::TextureViewDescriptor::default());
        let (color, color_view, depth, depth_view) = Self::make_targets(&device, width.max(1), height.max(1));
        let window = surface.map(|surface| {
            let caps = surface.get_capabilities(&adapter);
            let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(caps.formats[0]);
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                width: width.max(1),
                height: height.max(1),
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                // The GL window of the Mac is opaque.
                alpha_mode: if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
                    wgpu::CompositeAlphaMode::Opaque
                } else {
                    caps.alpha_modes[0]
                },
                view_formats: vec![],
                color_space: wgpu::SurfaceColorSpace::default(),
            };
            surface.configure(&device, &config);
            let blit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&blit_bgl)],
                immediate_size: 0,
            });
            let blit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("present"),
                layout: Some(&blit_layout),
                vertex: wgpu::VertexState {
                    module: &blit_module,
                    entry_point: Some("vs_blit"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &blit_module,
                    entry_point: Some("fs_blit"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            WindowTarget { surface, config, blit }
        });
        let belt = wgpu::util::StagingBelt::new(device.clone(), STAGING_CHUNK);
        let batch_byte_limit = device.limits().max_buffer_size;
        Self {
            dxt_path: if features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
                DxtPath::Compressed
            } else {
                DxtPath::Cpu
            },
            cpu_dxt_forced: false,
            polygon_line: features.contains(wgpu::Features::POLYGON_MODE_LINE),
            polygon_point: features.contains(wgpu::Features::POLYGON_MODE_POINT),
            device,
            queue,
            window,
            instance,
            adapter,
            window_handle,
            device_lost,
            surface_lost: false,
            released: false,
            width: width.max(1),
            height: height.max(1),
            scale: 1,
            color,
            color_view,
            depth,
            depth_view,
            pp: PingPong::default(),
            gpu_timer,
            depth_pixels: None,
            module,
            clear_module,
            uniform_bgl,
            tex_bgl,
            clear_bgl,
            blit_bgl,
            main_layout,
            clear_layout,
            shaders,
            pipelines: HashMap::default(),
            clear_pipelines: HashMap::default(),
            samplers: HashMap::default(),
            textures: HashMap::default(),
            white_view,
            ops: Vec::new(),
            verts: Vec::new(),
            vert_blocks: Vec::new(),
            indices: Vec::new(),
            uniforms: Vec::new(),
            clear_uniforms: Vec::new(),
            batch_textures: HashSet::default(),
            last_keys: None,
            batch_draws: 0,
            batch_byte_limit,
            merge_draws: true,
            indices16: Vec::new(),
            stats: DrawStats::default(),
            vb: None,
            db: None,
            ib: None,
            ub: None,
            cub: None,
            tex_groups: tex_groups::TexGroups::default(),
            dead_in_stream: false,
            dead_queued: Vec::new(),
            fbos: crate::wgpu_driver::render::fbo::Framebuffers::default(),
            spare: None,
            readback: None,
            readback_buf: None,
            belt,
            staged_uploads: true,
            pending_cmds: Vec::new(),
            coalesce_off: false,
            camera_off,
            camera_live,
            ub_camera_live: false,
            retained: crate::wgpu_driver::render::retained::Retained::default(),
            dirty: dirty::Dirty::new(),
            tracked_submit: false,
            relief: DepthRelief::new(),
            relief_timer: None,
            post_timer: None,
            post_mark: None,
        }
    }

    /// A colour target of `w`×`h` (clamped to the device's limit) and its view.
    fn make_color(device: &wgpu::Device, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let (w, h) = clamp_target_size(w, h, device.limits().max_texture_dimension_2d);
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("back buffer"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = color.create_view(&wgpu::TextureViewDescriptor::default());
        (color, view)
    }

    fn make_targets(
        device: &wgpu::Device,
        w: u32,
        h: u32,
    ) -> (wgpu::Texture, wgpu::TextureView, wgpu::Texture, wgpu::TextureView) {
        let (w, h) = clamp_target_size(w, h, device.limits().max_texture_dimension_2d);
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let (color, cv) = Self::make_color(device, w, h);
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            // Sampled and written by framebuffer blits (`fbo`).
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let dv = depth.create_view(&wgpu::TextureViewDescriptor::default());
        (color, cv, depth, dv)
    }

    /// Selects DXT decoding on the CPU even when the adapter has BC.
    pub fn force_cpu_dxt(&mut self) {
        self.dxt_path = DxtPath::Cpu;
        self.cpu_dxt_forced = true;
        self.textures.clear();
        self.tex_groups.clear();
        self.forget_replay_bindings();
        self.invalidate_static_scene();
    }

    /// The window surface size changed.
    pub fn resize_window(&mut self, width: u32, height: u32) {
        if let Some(w) = self.window.as_mut() {
            w.config.width = width.max(1);
            w.config.height = height.max(1);
            w.surface.configure(&self.device, &w.config);
        }
    }

    /// Always on in the front end, not a setting (see `avenue::platform::frame`): the colour and depth targets, and the backing store's framebuffer objects, get
    /// `scale` pixels per back-buffer pixel, so the 3D is rasterized at the window's physical resolution on a Retina display. The game's window is created without high-DPI support (OpenGL flag only), so it renders at point size and macOS shows each pixel as a 2x2 block.
    /// The game keeps seeing a back buffer of `width`×`height`: GL viewports, scissor boxes, clears and framebuffer blits are given in those pixels and scaled here, and glReadPixels / glDrawPixels move back-buffer pixels (a read averages the colour of each `scale`×`scale` block and takes its first depth sample; a write fills the block). The projection and every other piece of game state are untouched.
    pub fn set_render_scale(&mut self, scale: u32) {
        let scale = scale.clamp(1, 4);
        if self.defer_scale_in_readback(scale) {
            return;
        }
        if scale == self.scale {
            return;
        }
        self.pp.stale = None;
        self.submit();
        self.invalidate_static_scene();
        self.pp_reset();
        self.scale = scale;
        let (c, cv, d, dv) = Self::make_targets(&self.device, self.width * scale, self.height * scale);
        self.color = c;
        self.color_view = cv;
        self.depth = d;
        self.depth_view = dv;
        let fbos = std::mem::take(&mut self.fbos);
        self.fbo_carry_over(fbos);
    }

    /// See [`Renderer::set_render_scale`].
    pub fn render_scale(&self) -> u32 {
        self.scale
    }

    /// The colour target's size in its own pixels (the back buffer's size times the scale, held to the device's limit as the target itself is).
    pub fn target_size(&self) -> (u32, u32) {
        let (w, h) = (self.width.saturating_mul(self.scale), self.height.saturating_mul(self.scale));
        clamp_target_size(w, h, self.device.limits().max_texture_dimension_2d)
    }

    /// Exists only in Avenue (diagnostics, tests): how many texture bind groups are cached.
    pub fn texture_group_count(&self) -> usize {
        self.tex_groups.len()
    }

    /// RGBA8 of the whole colour target at its own resolution (rows top to bottom; zeros when
    /// the device is gone): the high-resolution frame ([`Renderer::set_render_scale`]).
    pub fn read_target_pixels(&mut self) -> Vec<u8> {
        let (w, h) = self.target_size();
        let color = self.color.clone();
        self.read_texture(&color, wgpu::TextureAspect::All, [0, 0, w, h], 4)
            .unwrap_or_else(|| vec![0; (w * h * 4) as usize])
    }

    // ------------------------------------------------------------------
    // Mod shaders (port-only, `shaders`)
    // ------------------------------------------------------------------

    /// The per-frame values the mod shaders read (`shaders::FrameBlock`); `resolution` is filled
    /// here with the target's size. Without mod shaders nothing reads it.
    pub fn set_frame_block(&mut self, block: FrameBlock) {
        let size = self.target_size();
        self.flush_pending();
        self.shaders.set_frame_block(&self.queue, block, size);
    }

    /// Exists only in Avenue (mod shaders): the directional light's view-projection for the shadow
    /// pass (world to wgpu clip space, depth 0..1; world is the camera's eye space through
    /// `FrameBlock::inv_view`). None stops the pass (`avenue_sample_shadow` answers 1.0). Only a
    /// set with a Lighting or Shadow slot has a shadow map; a new matrix clears it. What was queued
    /// is drawn with the previous matrix first.
    pub fn set_shadow_light_vp(&mut self, light_vp: Option<[[f32; 4]; 4]>) {
        if self.shaders.light_vp() != light_vp {
            self.submit();
            self.forget_retained_shadow_casters();
        }
        self.flush_pending();
        self.shaders.set_light_vp(&self.queue, light_vp);
    }

    /// Exists only in Avenue: the side of the shadow map; None while there is none (vanilla play,
    /// or no mod Lighting/Shadow slot), so it costs no GPU memory.
    pub fn shadow_map_size(&self) -> Option<u32> {
        self.shaders.shadow_map_size()
    }

    /// The active shader set (the base one unless a mod installed shaders).
    pub fn shader_set(&self) -> Arc<ShaderSet> {
        self.shaders.active().clone()
    }

    /// Validates `spec` with naga, makes its GPU objects inside a wgpu validation error scope,
    /// pre-warms the modded variants of every scene pipeline made so far, and only then swaps the
    /// active set (what was queued is drawn with the old one first). On any error the active set
    /// is left as it was and the error is returned; an empty spec is [`Renderer::clear_mod_shaders`].
    pub fn install_mod_shaders(&mut self, spec: &ModShaderSpec) -> Result<(), ShaderError> {
        let set = ShaderSet::compose(spec)?;
        if set.is_base() {
            self.clear_mod_shaders();
            return Ok(());
        }
        let keys: Vec<PipelineKey> =
            // order-free: each key builds its own pipeline into a keyed map; the order is only the GPU compile order.
            self.pipelines.keys().filter(|k| !k.modded).map(|&k| PipelineKey { modded: true, ..k }).collect();
        let prepared = self.shaders.build(&self.device, set, |module, layout| {
            keys.iter().map(|&k| (k, self.make_pipeline(k, module, layout))).collect::<Vec<_>>()
        })?;
        self.submit();
        self.invalidate_static_scene();
        // order-free: retain by a per-entry predicate; which entries stay does not depend on the visit order.
        self.pipelines.retain(|k, _| !k.modded);
        self.forget_replay_bindings();
        self.last_keys = None;
        self.flush_pending();
        if let Some(warmed) = self.shaders.swap(&self.queue, prepared) {
            self.pipelines.extend(warmed);
        }
        Ok(())
    }

    /// Back to the base set at once (`shader.wgsl` verbatim, no post pass); what was queued is
    /// drawn with the old set first.
    pub fn clear_mod_shaders(&mut self) {
        self.submit();
        self.invalidate_static_scene();
        // order-free: retain by a per-entry predicate; which entries stay does not depend on the visit order.
        self.pipelines.retain(|k, _| !k.modded);
        self.forget_replay_bindings();
        self.last_keys = None;
        self.shaders.clear();
    }

    /// The active post chain run on the current colour and depth targets (submitted), then the
    /// built-in depth relief stage when it is on ([`Self::set_depth_relief_params`]); the texture the
    /// last pass wrote. None without post passes or relief, without a context, or inside a readback
    /// scope (F5: the game's readbacks and the region thumbnails never see a post pass). The colour
    /// target itself is never written, so the back buffer the game reads stays the base pipeline's.
    fn run_post_chain(&mut self) -> Option<wgpu::Texture> {
        if self.readback.is_some() || self.released {
            return None;
        }
        // The chain reads the targets and submits on its own.
        self.flush_pending();
        let relief = self.depth_relief_live();
        if !self.shaders.has_post() && !relief {
            return None;
        }
        let size = self.target_size();
        let chain = if self.shaders.has_post() {
            let timed = self.begin_post_timing();
            let out = self.shaders.run_post(&self.device, &self.queue, &self.color_view, &self.depth, size);
            if out.is_some() {
                let passes = self.shaders.active().post_sources().len();
                self.stats.post_passes += u64::try_from(passes).unwrap_or(u64::MAX);
            }
            if timed {
                self.end_post_timing(out.is_some());
            }
            out
        } else {
            None
        };
        if !relief {
            return chain;
        }
        self.run_depth_relief(chain.as_ref(), size).or(chain)
    }

    /// Live only: submits the first timestamp of the post chain's pair ahead of the chain, when the device has
    /// timestamp queries and the last pair was read back; whether it did.
    fn begin_post_timing(&mut self) -> bool {
        if framework::clock::deterministic() {
            return false;
        }
        if self.post_timer.is_none() {
            self.post_timer = GpuTimer::new(&self.device, &self.queue);
            self.post_mark = self.post_timer.as_ref().map(|_| {
                let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("post timing mark"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: COLOR_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                });
                tex.create_view(&wgpu::TextureViewDescriptor::default())
            });
        }
        let (Some(timer), Some(mark)) = (self.post_timer.as_ref().filter(|t| t.idle()), &self.post_mark) else {
            return false;
        };
        let mut enc =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("post chain start") });
        timer.mark(&mut enc, mark, false);
        self.submit_now(enc.finish());
        true
    }

    /// Submits the second timestamp after the chain and, when the chain ran (`ran`), the copy of the pair.
    fn end_post_timing(&mut self, ran: bool) {
        let (Some(timer), Some(mark)) = (&mut self.post_timer, &self.post_mark) else {
            return;
        };
        let mut enc =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("post chain end") });
        timer.mark(&mut enc, mark, true);
        if ran {
            timer.resolve(&mut enc);
        }
        self.submit_now(enc.finish());
    }

    /// Exists only in Avenue: the relief stage on `chain` (the post chain's output) or the colour
    /// target, with the depth target and the frame block's camera; submitted with its own encoder.
    fn run_depth_relief(&mut self, chain: Option<&wgpu::Texture>, size: (u32, u32)) -> Option<wgpu::Texture> {
        if self.relief_timer.is_none() {
            self.relief_timer = GpuTimer::new(&self.device, &self.queue);
        }
        self.flush_pending();
        let src = chain.cloned().unwrap_or_else(|| self.color.clone());
        let frame = self.shaders.frame_block();
        let mut enc =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("depth relief") });
        let inputs = ReliefInputs { src: &src, depth: &self.depth, size, frame: &frame };
        let timestamps = self.relief_timer.as_ref().map(|t| &t.set);
        let out = self.relief.encode(&self.device, &self.queue, &mut enc, &inputs, timestamps);
        if out.is_some()
            && let Some(timer) = &mut self.relief_timer
        {
            timer.resolve(&mut enc);
        }
        self.submit_now(enc.finish());
        out
    }

    /// Whether the relief stage runs on the next frame that leaves the renderer: its settings turn
    /// something on, the run is not deterministic, no readback scope is open and there is a context.
    fn depth_relief_live(&self) -> bool {
        self.relief.is_active() && !framework::clock::deterministic() && self.readback.is_none() && !self.released
    }

    /// Exists only in Avenue (visual quality): the built-in depth relief stage's settings
    /// ([`super::depth_ao`]), sanitized. Turning the AO off drops its half-resolution target;
    /// turning everything off drops every texture of the stage. It only changes what leaves the
    /// renderer for the window: the back buffer the game reads, deterministic runs and readback
    /// scopes never see it.
    pub fn set_depth_relief_params(&mut self, params: DepthReliefParams) {
        self.relief.set_params(params);
    }

    /// The relief settings, sanitized (all zero by default).
    pub fn depth_relief_params(&self) -> DepthReliefParams {
        self.relief.params()
    }

    /// The relief stage's half-resolution AO target size while it exists (made by the first frame
    /// with the AO on, remade at the next frame after a resize, dropped when the AO turns off).
    pub fn depth_relief_half_size(&self) -> Option<(u32, u32)> {
        self.relief.half_target_size()
    }

    /// The relief stage's output size while its output textures exist.
    pub fn depth_relief_output_size(&self) -> Option<(u32, u32)> {
        self.relief.output_size()
    }

    /// Exists only in Avenue: how long the GPU took for the relief stage's passes the last time their
    /// timestamps arrived, in milliseconds; None without timestamp queries or before a timed run.
    /// Never waits for the GPU.
    pub fn last_depth_relief_gpu_ms(&mut self) -> Option<f32> {
        // The timestamps' copy may be in a command buffer still waiting: it goes out before the mapping.
        self.flush_pending();
        self.relief_timer.as_mut()?.poll(&self.device)
    }

    /// Exists only in Avenue: how long the GPU took for the post chain the last time its timestamps
    /// arrived, in milliseconds; None without timestamp queries, in deterministic runs or before a timed run.
    /// Never waits for the GPU.
    pub fn last_post_gpu_ms(&mut self) -> Option<f32> {
        // The timestamps' copy may be in a command buffer still waiting: it goes out before the mapping.
        self.flush_pending();
        self.post_timer.as_mut()?.poll(&self.device)
    }

    /// RGBA8 of what leaves the renderer for the window (the colour target after the post chain,
    /// at the target's resolution; rows top to bottom), after drawing what is queued.
    pub fn read_presented_pixels(&mut self) -> Vec<u8> {
        self.submit();
        let (w, h) = self.target_size();
        let tex = self.run_post_chain().unwrap_or_else(|| self.color.clone());
        self.read_texture(&tex, wgpu::TextureAspect::All, [0, 0, w, h], 4)
            .unwrap_or_else(|| vec![0; (w * h * 4) as usize])
    }

    // ------------------------------------------------------------------
    // Textures
    // ------------------------------------------------------------------

    /// Brings the GPU copy of a surface up to date (the texture object's
    /// defined levels, refreshed from memory as the last upload did).
    fn sync_texture(&mut self, s: &SurfaceRef) -> Option<u64> {
        // A loop, not recursion: after the batch is drawn the checks run again on the same surface.
        let (t, uid) = loop {
            let t = s.borrow();
            if t.uploaded_levels == 0 {
                return None;
            }
            let uid = t.uid;
            if let Some(g) = self.textures.get(&uid)
                && g.generation == t.generation
            {
                return Some(uid);
            }
            // The batch may sample the old contents: draw it first.
            if self.batch_textures.contains(&uid) {
                drop(t);
                self.submit();
                continue;
            }
            break (t, uid);
        };
        let internal = surface::gl_internal_format(&t.format);
        let compressed = matches!(
            internal,
            tgl::COMPRESSED_RGBA_S3TC_DXT1 | tgl::COMPRESSED_RGBA_S3TC_DXT3 | tgl::COMPRESSED_RGBA_S3TC_DXT5
        );
        let bc_ok = compressed
            && self.dxt_path == DxtPath::Compressed
            && t.width.is_multiple_of(4)
            && t.height.is_multiple_of(4);
        let format = if bc_ok {
            match internal {
                tgl::COMPRESSED_RGBA_S3TC_DXT1 => wgpu::TextureFormat::Bc1RgbaUnorm,
                tgl::COMPRESSED_RGBA_S3TC_DXT3 => wgpu::TextureFormat::Bc2RgbaUnorm,
                _ => wgpu::TextureFormat::Bc3RgbaUnorm,
            }
        } else if compressed {
            wgpu::TextureFormat::Bgra8Unorm
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let levels = t.uploaded_levels;
        let recreate = match self.textures.get(&uid) {
            Some(g) => g.levels != levels || g.texture.format() != format,
            None => true,
        };
        if recreate {
            // A replaced view invalidates the cached bind groups that hold the old one; the others (other
            // textures' views, the white view) are still valid and are kept.
            self.forget_tex_groups_of(&[uid]);
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("surface"),
                size: wgpu::Extent3d { width: t.width, height: t.height, depth_or_array_layers: 1 },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.textures.insert(uid, GpuTex { texture, view, generation: 0, levels });
        }
        // The writes below run before any command buffer still waiting, which may sample the old contents of a
        // texture written in place (a new texture is not in any of them).
        if !recreate {
            self.flush_pending();
        }
        let g = self.textures.get_mut(&uid).unwrap();
        let mut offset = 0usize;
        for level in 0..t.refresh_levels.min(levels) {
            let (w, h) = t.level_dims(level);
            let size = surface::level_size_in_bytes(w, h, &t.format);
            let data = &t.memory[offset.min(t.memory.len())..(offset + size).min(t.memory.len())];
            let extent = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
            let dst = wgpu::TexelCopyTextureInfo {
                texture: &g.texture,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            };
            if bc_ok {
                let block = if internal == tgl::COMPRESSED_RGBA_S3TC_DXT1 { 8 } else { 16 };
                let bw = w.div_ceil(4);
                let bh = h.div_ceil(4);
                let physical = wgpu::Extent3d { width: bw * 4, height: bh * 4, depth_or_array_layers: 1 };
                let need = (bw * bh * block) as usize;
                // The level's blocks straight from the surface memory; a zero-padded copy only when the memory
                // ends short of the level (`queue.write_texture` repacks rows itself, no 256-byte pitch needed).
                let padded;
                let blocks: &[u8] = if data.len() >= need {
                    &data[..need]
                } else {
                    let mut p = data.to_vec();
                    p.resize(need, 0);
                    padded = p;
                    &padded
                };
                let _ = extent;
                self.queue.write_texture(
                    dst,
                    blocks,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bw * block),
                        rows_per_image: Some(bh),
                    },
                    physical,
                );
            } else if compressed {
                let bgra = match internal {
                    tgl::COMPRESSED_RGBA_S3TC_DXT1 => av_image::dxt::decompress_dxt1(data, w, h, 0),
                    tgl::COMPRESSED_RGBA_S3TC_DXT3 => av_image::dxt::decompress_dxt3(data, w, h, 0),
                    _ => av_image::dxt::decompress_dxt5(data, w, h, 0),
                };
                self.queue.write_texture(
                    dst,
                    &bgra,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                    extent,
                );
            } else {
                let rgba = decode_level(&t, level, offset);
                self.queue.write_texture(
                    dst,
                    &rgba,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                    extent,
                );
            }
            offset += size;
        }
        g.generation = t.generation;
        Some(uid)
    }

    /// GL texture completeness: with a mipmapping min filter every level up
    /// to min(max level, last level of a full chain) must exist; otherwise
    /// GL behaves as if the unit were off.
    fn complete(t: &TextureSurface) -> bool {
        if t.uploaded_levels == 0 {
            return false;
        }
        let mip = !matches!(t.gl.min_filter, tgl::NEAREST | tgl::LINEAR);
        if !mip {
            return true;
        }
        let full = 32 - t.width.max(t.height).max(1).leading_zeros();
        let needed = (t.gl.max_level + 1).min(full);
        t.uploaded_levels >= needed
    }

    /// Exists only in Avenue: the `anisotropy_clamp` for a sampler with GL filters `mag` / `min`. 1
    /// in the test kernel's deterministic mode, inside a readback scope (F5: the game's readbacks
    /// keep the original's pixels), and for any sampler that is not linear on all three filters
    /// (wgpu rejects anisotropy otherwise); [`live_anisotropy`] in live play.
    fn anisotropy_for(&self, mag: u32, min: u32) -> u16 {
        let trilinear = mag == tgl::LINEAR && min == tgl::LINEAR_MIPMAP_LINEAR;
        if trilinear && self.readback.is_none() && !framework::clock::deterministic() {
            live_anisotropy().clamp(1, 16)
        } else {
            1
        }
    }

    /// Exists only in Avenue (test hook): the distinct `anisotropy_clamp` values of the samplers
    /// made so far, ascending.
    #[doc(hidden)]
    pub fn sampler_anisotropies(&self) -> Vec<u16> {
        // order-free: sorted and deduplicated right after.
        let mut v: Vec<u16> = self.samplers.keys().map(|k| k.anisotropy).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Exists only in Avenue: the descriptor's `anisotropy_clamp` for a key's anisotropy: 1 stays 1
    /// (the deterministic, readback and non-trilinear samplers, so their pixels are untouched); a
    /// live key keeps its own level (the hardware clamps to its maximum).
    ///
    /// Mip-0 sharpness: `lod_min_clamp` is 0 on every sampler (no level is excluded), and WebGPU
    /// samplers have no LOD bias, so the softness on angled facades is the isotropic LOD choice,
    /// which the anisotropic footprint is what corrects.
    fn sampler_anisotropy(&self, key: u16) -> u16 {
        if key <= 1 {
            return 1;
        }
        key.clamp(1, 16)
    }

    fn sampler(&mut self, k: SamplerKey) -> &wgpu::Sampler {
        let live_aniso = self.sampler_anisotropy(k.anisotropy);
        let device = &self.device;
        self.samplers.entry(k).or_insert_with(|| {
            let wrap = |w| if w == tgl::REPEAT { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
            let filt = |f| if f == tgl::NEAREST { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear };
            let (min, mip, lod_max) = match k.min {
                tgl::NEAREST => (wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Nearest, 0.0),
                tgl::LINEAR => (wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest, 0.0),
                tgl::NEAREST_MIPMAP_NEAREST => {
                    (wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Nearest, k.max_level.to_f32_lossy())
                }
                tgl::LINEAR_MIPMAP_NEAREST => {
                    (wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Nearest, k.max_level.to_f32_lossy())
                }
                tgl::NEAREST_MIPMAP_LINEAR => {
                    (wgpu::FilterMode::Nearest, wgpu::MipmapFilterMode::Linear, k.max_level.to_f32_lossy())
                }
                _ => (wgpu::FilterMode::Linear, wgpu::MipmapFilterMode::Linear, k.max_level.to_f32_lossy()),
            };
            let mag = filt(k.mag);
            // wgpu validation: anisotropy > 1 needs Linear mag, min and mipmap filters.
            let all_linear = mag == wgpu::FilterMode::Linear
                && min == wgpu::FilterMode::Linear
                && mip == wgpu::MipmapFilterMode::Linear;
            let anisotropy_clamp = if all_linear { live_aniso } else { 1 };
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: None,
                address_mode_u: wrap(k.wrap_s),
                address_mode_v: wrap(k.wrap_t),
                address_mode_w: wgpu::AddressMode::Repeat,
                mag_filter: mag,
                min_filter: min,
                mipmap_filter: mip,
                lod_min_clamp: 0.0,
                lod_max_clamp: lod_max.min(32.0),
                anisotropy_clamp,
                ..Default::default()
            })
        })
    }

    // ------------------------------------------------------------------
    // Pipelines
    // ------------------------------------------------------------------

    fn pipeline(&mut self, k: PipelineKey) {
        if self.pipelines.contains_key(&k) {
            return;
        }
        let p = match (k.modded, self.shaders.scene_module()) {
            (true, Some(m)) => self.make_pipeline(k, m, self.shaders.scene_layout()),
            _ => self.make_pipeline(k, &self.module, &self.main_layout),
        };
        self.pipelines.insert(k, p);
    }

    /// The fixed-function pipeline of `k` with `module` (`shader.wgsl`, or the mod scene shader
    /// composed from it) on `layout`.
    fn make_pipeline(
        &self,
        k: PipelineKey,
        module: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> wgpu::RenderPipeline {
        let topology = match k.topology {
            0 => wgpu::PrimitiveTopology::PointList,
            1 => wgpu::PrimitiveTopology::LineList,
            _ => wgpu::PrimitiveTopology::TriangleList,
        };
        let polygon_mode = match k.polygon_mode {
            gl::LINE if self.polygon_line => wgpu::PolygonMode::Line,
            gl::POINT if self.polygon_point => wgpu::PolygonMode::Point,
            _ => wgpu::PolygonMode::Fill,
        };
        let (cull_mode, front_face) = match k.cull {
            Some(f) => (Some(wgpu::Face::Back), if f == gl::CW { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw }),
            None => (None, wgpu::FrontFace::Ccw),
        };
        let blend = k.blend.map(|(s, d)| {
            let c = wgpu::BlendComponent {
                src_factor: gl_blend(s),
                dst_factor: gl_blend(d),
                operation: wgpu::BlendOperation::Add,
            };
            wgpu::BlendState { color: c, alpha: c }
        });
        let attrs = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 12, shader_location: 1 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 16, shader_location: 2 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 24, shader_location: 3 },
        ];
        let uv1 = [wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 0, shader_location: 3 }];
        let blocks = [wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32, offset: 0, shader_location: 4 }];
        let (stride, attrs) = if k.compact { (24, &attrs[..3]) } else { (32, &attrs[..]) };
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fixed function"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: stride,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: attrs,
                    }),
                    // Each vertex's draw: the index of its state block (shader.wgsl `draws`).
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 4,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &blocks,
                    }),
                    // Compact vertices: uv1 is the one zero pair of the scene's instance buffer.
                    k.compact.then_some(wgpu::VertexBufferLayout {
                        array_stride: 8,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &uv1,
                    }),
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState { topology, cull_mode, front_face, polygon_mode, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(k.depth_test && k.depth_write),
                depth_compare: Some(if k.depth_test {
                    gl_compare(k.depth_func)
                } else {
                    wgpu::CompareFunction::Always
                }),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    fn clear_pipeline(&mut self, color: bool, depth: bool) {
        if self.clear_pipelines.contains_key(&(color, depth)) {
            return;
        }
        let p = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("clear"),
            layout: Some(&self.clear_layout),
            vertex: wgpu::VertexState {
                module: &self.clear_module,
                entry_point: Some("vs_clear"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.clear_module,
                entry_point: Some("fs_clear"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
                    write_mask: if color { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() },
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(depth),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        self.clear_pipelines.insert((color, depth), p);
    }

    // ------------------------------------------------------------------
    // Recording
    // ------------------------------------------------------------------

    /// GL window rectangle (bottom-left origin) → target rectangle (top-left),
    /// clipped to the target; None when empty.
    fn rect_to_target(&self, r: [i32; 4]) -> Option<[i32; 4]> {
        let (w, h) = (self.width.cast_signed(), self.height.cast_signed());
        let x0 = r[0].max(0);
        let x1 = (r[0] + r[2]).min(w);
        let top = h - (r[1] + r[3]);
        let y0 = top.max(0);
        let y1 = (h - r[1]).min(h);
        if x1 <= x0 || y1 <= y0 { None } else { Some([x0, y0, x1, y1]) }
    }

    fn intersect(a: [i32; 4], b: [i32; 4]) -> Option<[i32; 4]> {
        let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
        if r[2] <= r[0] || r[3] <= r[1] { None } else { Some(r) }
    }

    fn scissor_for(&self, st: &GlState, with_viewport: bool) -> Option<[u32; 4]> {
        let mut r = [0, 0, self.width.cast_signed(), self.height.cast_signed()];
        if with_viewport {
            r = Self::intersect(r, self.rect_to_target(st.viewport)?)?;
        }
        if st.scissor_test {
            r = Self::intersect(r, self.rect_to_target(st.scissor)?)?;
        }
        // HiDPI: back-buffer pixels to target pixels (`set_render_scale`).
        // Held to the target, which the device limit may have made smaller than `back buffer * scale`.
        Some(scale_rect_to_target(
            [r[0].cast_unsigned(), r[1].cast_unsigned(), (r[2] - r[0]).cast_unsigned(), (r[3] - r[1]).cast_unsigned()],
            self.scale,
            self.target_size(),
        ))
    }

    /// The draw's state block (`Uniforms` in shader.wgsl), packed on the stack and appended to the
    /// batch's blocks; its index there. A block equal to the previous draw's is not stored twice: the
    /// draw reuses that index (same words, so the same values reach the shader).
    fn push_uniforms(&mut self, st: &GlState, units: [bool; 2], flora: FloraBox) -> u32 {
        let mut b = BlockWriter { w: [0; BLOCK_WORDS], n: 0 };
        // Viewport remap onto the whole target.
        let (tw, th) = (self.width.to_f32_lossy(), self.height.to_f32_lossy());
        b.f(&st.projection);
        b.f(&st.modelview);
        b.f(&st.light_model_ambient);
        b.f(&st.material_ambient);
        b.f(&st.material_diffuse);
        let cm = if st.color_material {
            match st.color_material_mode {
                gl::AMBIENT => 1,
                gl::DIFFUSE => 2,
                _ => 3,
            }
        } else {
            0
        };
        for v in [u32::from(st.lighting), cm, u32::from(st.shade_model == gl::FLAT), u32::from(st.fog)] {
            b.u(v);
        }
        // w: port-only, a flora draw's model height (`flora_model_box`; the base shader never reads it).
        b.f(&[st.fog_start, fog_end_for_shader(st.fog_start, st.fog_end), st.fog_density, flora.top]);
        b.f(&st.fog_color);
        let func = st.alpha_func.wrapping_sub(gl::NEVER).min(7).to_f32_lossy();
        // w: port-only, the draw's class for mod shaders (`avenue_draw_class`; the base shader
        // never reads it). A small integer, exact as a float.
        b.f(&[func, u32::from(st.alpha_test).to_f32_lossy(), st.alpha_ref, st.draw_class.id().to_f32_lossy()]);
        let [vx, vy, vw, vh] = st.viewport.map(framework::cast::ToFloat::to_f32_lossy);
        b.f(&[vw / tw, vh / th, (2.0 * vx + vw) / tw - 1.0, (2.0 * vy + vh) / th - 1.0]);
        for (i, unit) in st.units.iter().enumerate() {
            let src = if !unit.coord_array {
                3
            } else if unit.coord_from_position {
                2
            } else {
                unit.coord_set.min(1)
            };
            let e = &unit.env;
            for v in [u32::from(units[i]), src, e.combine_rgb, e.combine_alpha] {
                b.u(v);
            }
            for a in [e.src_rgb, e.src_alpha, e.operand_rgb, e.operand_alpha] {
                for v in [a[0], a[1], a[2], 0] {
                    b.u(v);
                }
            }
            // z of the first unit: port-only, a flora draw's model radius (`flora_model_box`; the base shader never
            // reads it).
            let radius = if i == 0 { flora.radius } else { 0.0 };
            b.f(&[e.rgb_scale, e.alpha_scale, radius, 0.0]);
            b.f(&e.color);
            b.f(&unit.matrix);
        }
        debug_assert_eq!(b.n, BLOCK_WORDS);
        let blocks = &mut self.uniforms;
        let at = blocks.len();
        if let Some(prev) = at.checked_sub(BLOCK_WORDS)
            && blocks[prev..] == b.w
        {
            return (prev / BLOCK_WORDS).trunc::<u32>();
        }
        blocks.extend_from_slice(&b.w);
        (at / BLOCK_WORDS).trunc::<u32>()
    }

    fn record_draw(&mut self, st: &GlState, prim: u32, vertices: &[CanonicalVertex], indices: Option<&[u32]>) {
        // A batch's buffers must fit the device: the batch so far is drawn first when this draw
        // would take them past it. Expanding fans and strips into lists gives at most three
        // indices per source index or vertex.
        let add_indices = indices.map_or(vertices.len(), <[u32]>::len).saturating_mul(3);
        if !self.verts.is_empty()
            && batch_would_overflow(
                self.verts.len(),
                self.indices.len(),
                vertices.len(),
                add_indices,
                self.batch_byte_limit,
            )
        {
            self.stats.byte_budget_submits += 1;
            self.submit();
        }
        let Some(scissor) = self.scissor_for(st, true) else { return };
        // Texture units: on, bound and complete.
        let mut textures = [None, None];
        let mut samplers = [SamplerKey {
            wrap_s: tgl::REPEAT,
            wrap_t: tgl::REPEAT,
            mag: tgl::NEAREST,
            min: tgl::NEAREST,
            max_level: 0,
            anisotropy: 1,
        }; 2];
        let mut units = [false; 2];
        for i in 0..2 {
            let unit = &st.units[i];
            if !unit.enabled {
                continue;
            }
            // Borrowed, not cloned: the unit's surface outlives the draw.
            let Some(s) = unit.texture.as_ref() else { continue };
            if !Self::complete(&s.borrow()) {
                continue;
            }
            let Some(uid) = self.sync_texture(s) else { continue };
            let t = s.borrow();
            textures[i] = Some(uid);
            samplers[i] = SamplerKey {
                wrap_s: t.gl.wrap_s,
                wrap_t: t.gl.wrap_t,
                mag: t.gl.mag_filter,
                min: t.gl.min_filter,
                max_level: t.gl.max_level,
                anisotropy: self.anisotropy_for(t.gl.mag_filter, t.gl.min_filter),
            };
            units[i] = true;
        }
        // Triangle fans and strips become lists; with flat shading each
        // primitive is rotated so its last vertex (GL's provoking vertex)
        // comes first.
        // Expanded straight onto the end of the batch's index list (no per-draw vector); taken back off
        // below when the draw turns out empty.
        // Port (speed): indices are rebased onto the batch's vertex list here (absolute), instead of a
        // per-draw base vertex, so compatible neighbours can share one `draw_indexed` (below).
        let first = self.indices.len();
        let base = self.verts.len().trunc::<u32>();
        let topology = expand_draw_indices(prim, indices, vertices.len(), base, &mut self.indices);
        let list = &mut self.indices[first..];
        if st.shade_model == gl::FLAT {
            match topology {
                1 => list.as_chunks_mut::<2>().0.iter_mut().for_each(|c| c.swap(0, 1)),
                2 => list.as_chunks_mut::<3>().0.iter_mut().for_each(|c| c.rotate_right(1)),
                _ => {}
            }
        }
        let per = match topology {
            0 => 1,
            1 => 2,
            _ => 3,
        };
        let index_count = list.len() / per * per;
        self.indices.truncate(first + index_count);
        if index_count == 0 {
            return;
        }
        if self.dirty_tracking() {
            // Rectangles no track keeps (or a readback scope widens to the whole target) are not
            // worth projecting the draw for.
            let b = if self.dirty_keeps_bounds() {
                self.draw_bounds(st, prim, vertices, indices, scissor)
            } else {
                [scissor[0], scissor[1], scissor[0] + scissor[2], scissor[1] + scissor[3]]
            };
            self.mark_dirty(Some(b), Some(b));
        }
        let pipeline = PipelineKey {
            topology,
            blend: st.blend.then_some((st.blend_src, st.blend_dst)),
            depth_test: st.depth_test,
            depth_func: st.depth_func,
            depth_write: st.depth_mask,
            cull: if st.cull_face && topology == 2 { Some(st.front_face) } else { None },
            polygon_mode: st.polygon_mode,
            // F5: a readback scope always reads the base shader's pixels.
            modded: self.shaders.scene_modded() && self.readback.is_none(),
            compact: false,
        };
        // Port (speed): the pipeline and sampler caches and the batch's texture set are only
        // consulted when the keys differ from the previous draw's in this batch (a zoomed-out city
        // frame is thousands of draws in a few such states); the maps end up the same.
        let keys = (pipeline, samplers, textures);
        if self.last_keys != Some(keys) {
            self.pipeline(pipeline);
            for s in samplers {
                self.sampler(s);
            }
            for t in textures.iter().flatten() {
                self.batch_textures.insert(*t);
            }
            self.last_keys = Some(keys);
        }
        let flora = if st.draw_class == DrawClass::Flora { flora_model_box(vertices) } else { FloraBox::default() };
        let block = self.push_uniforms(st, units, flora);
        self.verts.extend_from_slice(vertices);
        self.vert_blocks.resize(self.verts.len(), block);
        let first_index = first.trunc::<u32>();
        let index_count = index_count.trunc::<u32>();
        self.stats.recorded_draws += 1;
        self.batch_draws += 1;
        let draw = Op::Draw { pipeline, textures, samplers, scissor, class: st.draw_class, first_index, index_count };
        if self.merge_draws && Self::merge_into(self.ops.last_mut(), &draw) {
            self.stats.merged_draws += 1;
        } else {
            self.ops.push(draw);
        }
        if self.batch_draws >= MAX_BATCH {
            self.submit();
        }
    }

    /// Port (speed): folds `next` into `last` when the GPU would draw them with the same pipeline,
    /// texture bind group and scissor box and `next`'s indices follow `last`'s in the batch's index
    /// list. One `draw_indexed` over both ranges rasterizes the same primitives in the same order
    /// (the API orders primitives within a draw as across draws), so depth and blending give the
    /// same pixels. Their state blocks may differ (each object's model matrix, colours): every
    /// vertex names its own draw's block (`vert_blocks`), and a primitive's vertices are all of one
    /// draw. A clear in between is an `Op::Clear`, so it never merges.
    fn merge_into(last: Option<&mut Op>, next: &Op) -> bool {
        let (
            Some(Op::Draw {
                pipeline: p0,
                textures: t0,
                samplers: s0,
                scissor: c0,
                class: k0,
                first_index: f0,
                index_count: n0,
            }),
            Op::Draw { pipeline, textures, samplers, scissor, class, first_index, index_count },
        ) = (last, next)
        else {
            return false;
        };
        // The class picks the shadow pass's casters, so draws of two classes stay apart.
        let same = p0 == pipeline && t0 == textures && s0 == samplers && c0 == scissor && k0 == class;
        if !same || *f0 + *n0 != *first_index {
            return false;
        }
        *n0 += index_count;
        true
    }

    /// Exists only in Avenue: turns the merging of consecutive compatible draws on or off (tests
    /// compare both).
    pub fn set_draw_merging(&mut self, on: bool) {
        self.submit();
        self.merge_draws = on;
    }

    /// Exists only in Avenue: how long the GPU took for the last frame pass whose timestamps have arrived, in
    /// milliseconds; None when the device has no timestamp queries or no pass has been timed yet. Never waits
    /// for the GPU.
    pub fn last_gpu_pass_ms(&mut self) -> Option<f32> {
        // The timestamps' copy may be in a command buffer still waiting: it goes out before the mapping.
        self.flush_pending();
        let ms = self.gpu_timer.as_mut()?.poll(&self.device);
        publish_gpu_pass_ms(ms);
        ms
    }

    /// Whether the device times the frame pass (it has timestamp queries).
    pub fn gpu_timing_supported(&self) -> bool {
        self.gpu_timer.is_some()
    }

    /// Exists only in Avenue: the counters since the last call ([`DrawStats`]).
    pub fn take_draw_stats(&mut self) -> DrawStats {
        std::mem::take(&mut self.stats)
    }

    /// Draws the batch.
    pub fn submit(&mut self) {
        self.pp_sync();
        if let Some((enc, t0)) = self.encode_batch() {
            self.tracked_submit = true;
            self.queue_submit(enc);
            self.stats.submit_ns += u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
        }
    }

    /// One command buffer handed to the queue, counted ([`DrawStats::queue_submits`]): in live play it waits for
    /// the next submission point with the ones before it ([`Self::flush_pending`]), otherwise it goes out at once.
    pub(super) fn queue_submit(&mut self, enc: wgpu::CommandEncoder) {
        // A submit nobody announced (the static scene's replay) wrote the targets anywhere.
        if !std::mem::take(&mut self.tracked_submit) {
            self.mark_all_dirty();
        }
        self.stats.queue_submits += 1;
        let cmds = enc.finish();
        if self.coalescing() {
            self.pending_cmds.push(cmds);
        } else {
            self.submit_now(cmds);
        }
    }

    /// Whether a finished command buffer may wait for the next submission point instead of going to the queue
    /// alone: live only (never in deterministic runs or inside a readback scope), with staged uploads (a batch's
    /// buffer writes then travel inside its own command buffer), and while fewer than [`MAX_PENDING_CMDS`] wait.
    fn coalescing(&self) -> bool {
        !self.coalesce_off
            && self.staged_uploads
            && self.readback.is_none()
            && !framework::clock::deterministic()
            && self.pending_cmds.len() < MAX_PENDING_CMDS
    }

    /// Hands the command buffers waiting for a submission point to the queue in one `queue.submit`, in the order
    /// they were finished. Every queue write, buffer mapping, other submission and hand-out of the target comes
    /// after this: a queue write runs before the next `queue.submit`'s command buffers, so one made while command
    /// buffers wait would overtake work recorded before it.
    pub(super) fn flush_pending(&mut self) {
        if self.pending_cmds.is_empty() {
            return;
        }
        self.stats.gpu_submits += 1;
        self.queue.submit(self.pending_cmds.drain(..));
    }

    /// `cmds` sent to the queue now, after the command buffers waiting, in one `queue.submit`.
    fn submit_now(&mut self, cmds: wgpu::CommandBuffer) {
        self.pending_cmds.push(cmds);
        self.flush_pending();
    }

    /// Whether live command buffers may wait and reach the queue together (on by default). Off, every command
    /// buffer goes out alone: the reference the coalesced frames must match byte for byte.
    pub fn set_coalesced_submits(&mut self, on: bool) {
        self.coalesce_off = !on;
        if !on {
            self.flush_pending();
        }
    }

    /// The batch encoded into a new command encoder, not submitted (None when it is empty):
    /// [`Self::submit`] submits it alone, a framebuffer blit appends its copy to it first
    /// (`fbo_blit`), so both reach the GPU in one `queue.submit`, in the same order. With the
    /// time the encoding started, for [`DrawStats::submit_ns`].
    pub(super) fn encode_batch(&mut self) -> Option<(wgpu::CommandEncoder, std::time::Instant)> {
        if self.ops.is_empty() {
            return None;
        }
        self.pp_sync();
        let _perf = framework::perf::span(framework::perf::Phase::DriverSubmit); // port-only frame-log phase
        let t0 = std::time::Instant::now();
        let ops = std::mem::take(&mut self.ops);
        let verts = std::mem::take(&mut self.verts);
        let vert_blocks = std::mem::take(&mut self.vert_blocks);
        let indices = std::mem::take(&mut self.indices);
        let uniforms = std::mem::take(&mut self.uniforms);
        let clear_uniforms = std::mem::take(&mut self.clear_uniforms);
        self.capture_batch(&ops, &verts, &vert_blocks, &indices, &uniforms);
        self.batch_textures.clear();
        self.last_keys = None;
        self.batch_draws = 0;
        self.stats.submits += 1;
        // Exists only in Avenue: an offscreen capture keeps the batch (above) and draws none of it.
        if self.capturing_offscreen() {
            let (mut verts, mut vert_blocks, mut indices, mut uniforms) = (verts, vert_blocks, indices, uniforms);
            verts.clear();
            vert_blocks.clear();
            indices.clear();
            uniforms.clear();
            (self.verts, self.vert_blocks, self.indices, self.uniforms) = (verts, vert_blocks, indices, uniforms);
            self.clear_uniforms = clear_uniforms;
            self.clear_uniforms.clear();
            return None;
        }
        let live = self.live_sharp_mip();
        let staged = self.staged_uploads && !framework::clock::deterministic();
        // A write the belt does not take goes through the queue and would overtake the command buffers
        // still waiting, which read the same buffers: they go out first.
        let queue_written = [verts.len() * 32, vert_blocks.len() * 4, indices.len() * 4, uniforms.len() * 4]
            .into_iter()
            .chain([clear_uniforms.len()])
            .any(|bytes| bytes > STAGING_MAX_WRITE);
        if !staged || queue_written {
            self.flush_pending();
        }
        let dev = &self.device;
        let mut enc = dev.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut upload = Upload { queue: &self.queue, belt: staged.then_some(&mut self.belt), enc: &mut enc };
        let mut allocs = 0u64;
        if !verts.is_empty() {
            allocs += u64::from(GrowBuf::fill(
                &mut self.vb,
                dev,
                &mut upload,
                wgpu::BufferUsages::VERTEX,
                bytemuck::cast_slice(&verts),
            ));
            allocs += u64::from(GrowBuf::fill(
                &mut self.db,
                dev,
                &mut upload,
                wgpu::BufferUsages::VERTEX,
                bytemuck::cast_slice(&vert_blocks),
            ));
        }
        // Port (speed): a batch whose vertices fit 16-bit indices uploads them as u16 (half the
        // bytes); the values are the same, so the GPU fetches the same vertices.
        let index_format =
            if verts.len() <= MAX_U16_VERTS { wgpu::IndexFormat::Uint16 } else { wgpu::IndexFormat::Uint32 };
        if !indices.is_empty() {
            let data: &[u8] = if index_format == wgpu::IndexFormat::Uint16 {
                self.stats.u16_submits += 1;
                self.indices16.clear();
                self.indices16.extend(indices.iter().map(|&i| i.trunc::<u16>()));
                // Buffer writes take whole words: an odd count gets one unused index of padding.
                if self.indices16.len() % 2 == 1 {
                    self.indices16.push(0);
                }
                bytemuck::cast_slice(&self.indices16)
            } else {
                bytemuck::cast_slice(&indices)
            };
            allocs += u64::from(GrowBuf::fill(&mut self.ib, dev, &mut upload, wgpu::BufferUsages::INDEX, data));
        }
        // The draws' state blocks (bound whole, a storage array) and the clears' colours (bound
        // 32 bytes at a dynamic offset per clear). Exists only in Avenue: live play binds the
        // sharp-mip camera block; a switch (into or out of a readback scope) makes the group again.
        let camera_switched = live != self.ub_camera_live;
        self.ub_camera_live = live;
        for (slot, data, layout, bind, usage, camera) in [
            (
                &mut self.ub,
                bytemuck::cast_slice(&uniforms),
                &self.uniform_bgl,
                None,
                wgpu::BufferUsages::STORAGE,
                Some(if live { &self.camera_live } else { &self.camera_off }),
            ),
            (
                &mut self.cub,
                &clear_uniforms[..],
                &self.clear_bgl,
                wgpu::BufferSize::new(32),
                wgpu::BufferUsages::UNIFORM,
                None,
            ),
        ] {
            let mut slot_buf = slot.take().map_or((None, None), |(b, g)| (Some(b), Some(g)));
            let min = if data.is_empty() { BLOCK_SIZE as u64 } else { 0 };
            let realloc = GrowBuf::fill_min(&mut slot_buf.0, dev, &mut upload, usage, data, min);
            allocs += u64::from(realloc);
            let buf = slot_buf.0.expect("filled");
            let group = match slot_buf.1 {
                Some(g) if !realloc && (!camera_switched || camera.is_none()) => g,
                _ => {
                    let blocks = wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &buf.buffer,
                            offset: 0,
                            size: bind,
                        }),
                    };
                    let entries = match camera {
                        Some(c) => vec![blocks, wgpu::BindGroupEntry { binding: 1, resource: c.as_entire_binding() }],
                        None => vec![blocks],
                    };
                    dev.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
                }
            };
            *slot = Some((buf, group));
        }
        self.stats.buffer_allocs += allocs;
        // Texture bind groups, one per distinct (textures, samplers), kept between submits.
        self.trim_tex_groups();
        for op in &ops {
            if let Op::Draw { textures, samplers, .. } = op {
                self.ensure_tex_group((*textures, *samplers));
            }
        }
        let vb = (!verts.is_empty()).then(|| self.vb.as_ref().expect("filled"));
        let db = (!verts.is_empty()).then(|| self.db.as_ref().expect("filled"));
        let ib = (!indices.is_empty()).then(|| self.ib.as_ref().expect("filled"));
        let ubg = &self.ub.as_ref().expect("filled").1;
        let cbg = &self.cub.as_ref().expect("filled").1;
        // Exists only in Avenue (mod shaders): the batch's shadow casters into the shadow map
        // first, so the frame pass below reads them. Never inside a readback scope (F5), never
        // without a mod Lighting/Shadow slot and a light matrix (`shadow_caster` is None then).
        if self.readback.is_none()
            && let Some((caster, caster_group, map)) = self.shaders.shadow_caster(false)
        {
            let casts = |op: &&Op| {
                matches!(op, Op::Draw { pipeline, class, .. }
                    if pipeline.modded && pipeline.topology == 2 && pipeline.depth_test && pipeline.depth_write
                        && class.casts_shadow())
            };
            let casters = ops.iter().filter(casts).count() as u64;
            let clear = self.shaders.shadow_needs_clear();
            if casters > 0 || clear {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("shadow map"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: map,
                        depth_ops: Some(wgpu::Operations {
                            load: if clear { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                if let (Some(vb), Some(db), Some(ib)) = (&vb, &db, &ib)
                    && casters > 0
                {
                    pass.set_pipeline(caster);
                    pass.set_bind_group(0, ubg, &[]);
                    pass.set_bind_group(2, caster_group, &[]);
                    pass.set_vertex_buffer(0, vb.buffer.slice(..));
                    pass.set_vertex_buffer(1, db.buffer.slice(..));
                    pass.set_index_buffer(ib.buffer.slice(..), index_format);
                    // Each caster's textures, for its alpha test.
                    let mut bound_tex = None;
                    for op in ops.iter().filter(casts) {
                        if let Op::Draw { textures, samplers, first_index, index_count, .. } = op {
                            let tex_key = (*textures, *samplers);
                            if bound_tex != Some(tex_key) {
                                pass.set_bind_group(1, &self.tex_groups[&tex_key], &[]);
                                bound_tex = Some(tex_key);
                            }
                            pass.draw_indexed(*first_index..first_index + index_count, 0, 0..1);
                        }
                    }
                }
                drop(pass);
                self.stats.shadow_passes += 1;
                self.stats.shadow_casters += casters;
                if clear {
                    self.shaders.take_shadow_clear();
                }
            }
        }
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.gpu_timer.as_ref().map(GpuTimer::writes),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(vb) = &vb {
                pass.set_vertex_buffer(0, vb.buffer.slice(..));
            }
            if let Some(db) = &db {
                pass.set_vertex_buffer(1, db.buffer.slice(..));
            }
            if let Some(ib) = &ib {
                pass.set_index_buffer(ib.buffer.slice(..), index_format);
            }
            let mut clear_at = 0u32;
            let mut gpu_draws = 0u64;
            // What the pass has bound for draws, so consecutive draws sharing a pipeline, texture bind
            // group or scissor box do not set it again (pass state persists between draws, so the GPU
            // sees the same state). The state blocks are one bind group for the whole batch, set once.
            // A clear binds its own pipeline layout, so after one everything is set anew.
            let mut bound_pipeline: Option<PipelineKey> = None;
            let mut bound_blocks = false;
            let mut bound_tex: Option<([Option<u64>; 2], [SamplerKey; 2])> = None;
            let mut bound_scissor: Option<[u32; 4]> = None;
            // Group 2 (the frame block) of the modded scene pipelines, set at the first modded draw.
            let mut bound_frame = false;
            for op in &ops {
                match op {
                    Op::Draw { pipeline, textures, samplers, scissor, first_index, index_count, .. } => {
                        if bound_pipeline != Some(*pipeline) {
                            pass.set_pipeline(&self.pipelines[pipeline]);
                            bound_pipeline = Some(*pipeline);
                        }
                        if pipeline.modded && !bound_frame {
                            pass.set_bind_group(2, self.shaders.frame_bind_group(), &[]);
                            bound_frame = true;
                        }
                        if !bound_blocks {
                            pass.set_bind_group(0, ubg, &[]);
                            bound_blocks = true;
                            self.stats.uniform_binds += 1;
                        }
                        let tex_key = (*textures, *samplers);
                        if bound_tex != Some(tex_key) {
                            pass.set_bind_group(1, &self.tex_groups[&tex_key], &[]);
                            bound_tex = Some(tex_key);
                            self.stats.tex_binds += 1;
                        }
                        if bound_scissor != Some(*scissor) {
                            pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                            bound_scissor = Some(*scissor);
                        }
                        pass.draw_indexed(*first_index..first_index + index_count, 0, 0..1);
                        gpu_draws += 1;
                    }
                    Op::Clear { color, depth, scissor } => {
                        let p = &self.clear_pipelines[&(color.is_some(), depth.is_some())];
                        pass.set_pipeline(p);
                        pass.set_bind_group(0, cbg, &[clear_at]);
                        clear_at += 256;
                        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                        pass.draw(0..3, 0..1);
                        (bound_pipeline, bound_blocks, bound_tex, bound_scissor) = (None, false, None, None);
                        bound_frame = false;
                    }
                }
            }
            self.stats.gpu_draws += gpu_draws;
        }
        if let Some(timer) = &mut self.gpu_timer {
            timer.resolve(&mut enc);
        }
        // The batch vectors go back emptied, their capacity kept: taken anew at every submit they
        // were regrown by doubling, a churn of large blocks the allocator kept as dirty pages.
        let mut ops = ops;
        let (mut verts, mut vert_blocks, mut indices, mut uniforms, mut clear_uniforms) =
            (verts, vert_blocks, indices, uniforms, clear_uniforms);
        ops.clear();
        verts.clear();
        vert_blocks.clear();
        indices.clear();
        uniforms.clear();
        clear_uniforms.clear();
        self.ops = ops;
        self.verts = verts;
        self.vert_blocks = vert_blocks;
        self.indices = indices;
        self.uniforms = uniforms;
        self.clear_uniforms = clear_uniforms;
        // Every caller submits `enc`, which returns the chunks to the belt.
        self.belt.finish_and_recall_on_submit(&enc);
        Some((enc, t0))
    }

    /// RGBA8 of the back buffer, rows top to bottom (zeros when the device
    /// is gone).
    pub fn read_pixels(&mut self) -> Vec<u8> {
        let (w, h) = (self.width, self.height);
        let s = self.scale;
        let size = self.target_size();
        if size != (w.saturating_mul(s), h.saturating_mul(s)) {
            // The device limit made the target smaller than the back buffer: the blocks past it repeat its edge.
            let hi = self.read_target_pixels();
            return downsample_rgba_clamped(&hi, size.0, size.1, w, h, s);
        }
        if s > 1 {
            // HiDPI: each back-buffer pixel is the mean of its block of the target.
            let hi = self.read_target_pixels();
            return downsample_rgba(&hi, w * s, w, h, s);
        }
        let color = self.color.clone();
        self.read_texture(&color, wgpu::TextureAspect::All, [0, 0, w, h], 4)
            .unwrap_or_else(|| vec![0; (w * h * 4) as usize])
    }

    /// Copies the `r` = (x, y, w, h) rectangle of `texture` (top-left
    /// origin) into CPU memory, rows of `w × bpp` bytes top to bottom.
    /// None when the copy cannot be made (a lost device).
    fn read_texture(
        &mut self,
        texture: &wgpu::Texture,
        aspect: wgpu::TextureAspect,
        r: [u32; 4],
        bpp: u32,
    ) -> Option<Vec<u8>> {
        READBACKS.fetch_add(1, Ordering::Relaxed);
        THREAD_READBACKS.with(|c| c.set(c.get() + 1));
        self.submit();
        let [x, y, w, h] = r;
        if self.released || w == 0 || h == 0 {
            return None;
        }
        let row = (w * bpp).div_ceil(256) * 256;
        let size = u64::from(row * h);
        // The last readback's buffer when it is large enough (unmapped after its read below);
        // only the first `size` bytes are copied into and mapped.
        let buf = match self.readback_buf.take() {
            Some(b) if b.size() >= size => b,
            _ => self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
        };
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.submit_now(enc.finish());
        let slice = buf.slice(..size);
        let mapped = Arc::new(AtomicBool::new(false));
        let done = mapped.clone();
        slice.map_async(wgpu::MapMode::Read, move |r| done.store(r.is_ok(), Ordering::SeqCst));
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        if !mapped.load(Ordering::SeqCst) {
            return None;
        }
        let out = {
            let data = slice.get_mapped_range().ok()?;
            let mut out = Vec::with_capacity((w * h * bpp) as usize);
            for yy in 0..h as usize {
                out.extend_from_slice(&data[yy * row as usize..yy * row as usize + (w * bpp) as usize]);
            }
            out
        };
        buf.unmap();
        self.readback_buf = Some(buf);
        Some(out)
    }

    /// GL window rectangle (x, y, w, h; origin bottom left) clipped to the
    /// target and, when given, to `scissor` (also GL coordinates): the
    /// part in target pixels (x0, y0, x1, y1; origin top left).
    fn window_rect_on_target(&self, r: [i32; 4], scissor: Option<[i32; 4]>) -> Option<[i32; 4]> {
        let mut t = self.rect_to_target(r)?;
        if let Some(sc) = scissor {
            t = Self::intersect(t, self.rect_to_target(sc)?)?;
        }
        Some(t)
    }

    /// The pipeline drawing depth pixels.
    fn depth_pixels_pipeline(&mut self) -> &(wgpu::RenderPipeline, wgpu::BindGroupLayout) {
        if self.depth_pixels.is_none() {
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("depth pixels"),
                source: wgpu::ShaderSource::Wgsl(include_str!("pixels.wgsl").into()),
            });
            let bgl = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });
            let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("depth pixels"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_full"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_depth"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            self.depth_pixels = Some((pipeline, bgl));
        }
        self.depth_pixels.as_ref().unwrap()
    }

    /// Writes depth values (rows top to bottom) into the `t` rectangle of
    /// the depth buffer (target pixels).
    fn write_depth(&mut self, t: [i32; 4], values: &[f32]) {
        use wgpu::util::DeviceExt;
        let (w, h) = ((t[2] - t[0]).cast_unsigned(), (t[3] - t[1]).cast_unsigned());
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth pixels"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.flush_pending();
        self.queue.write_texture(
            tex.as_image_copy(),
            bytemuck::cast_slice(values),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let origin: [i32; 4] = [t[0], t[1], 0, 0];
        let ub = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&origin),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let (pipeline, bgl) = self.depth_pixels_pipeline();
        let (pipeline, bgl) = (pipeline.clone(), bgl.clone());
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
            ],
        });
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth pixels"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.set_scissor_rect(t[0].cast_unsigned(), t[1].cast_unsigned(), w, h);
            pass.draw(0..3, 0..1);
        }
        self.submit_now(enc.finish());
    }

    /// Whether the device or the presentation surface is lost (the device
    /// is polled for its lost callback), until `reinit` replaces them.
    pub fn lost(&mut self) -> bool {
        let _ = self.device.poll(wgpu::PollType::Poll);
        self.device_lost.load(Ordering::SeqCst) || self.surface_lost
    }

    /// A new device after a loss: from the same adapter, or a new adapter
    /// when that one has none to give, with the window surface recreated
    /// when it was lost (or configured again for the new device). Every
    /// GPU object is made anew; the back buffer starts cleared. False when
    /// no device can be had (the renderer stays as it was).
    pub fn reinit(&mut self) -> bool {
        let (device, queue, adapter) = if let Some((d, q)) = Self::request_device(&self.adapter) {
            (d, q, self.adapter.clone())
        } else {
            let surface = self.window.as_ref().map(|w| &w.surface);
            let options = wgpu::RequestAdapterOptions { compatible_surface: surface, ..Default::default() };
            let Ok(adapter) = pollster::block_on(self.instance.request_adapter(&options)) else { return false };
            let Some((d, q)) = Self::request_device(&adapter) else { return false };
            (d, q, adapter)
        };
        let size = self.window.as_ref().map(|w| (w.config.width, w.config.height));
        // A lost surface is dropped and made again for the window; when
        // that fails the restore fails (and is tried again at the next
        // Flush, the window target gone).
        let surface = match &self.window_handle {
            Some(handle) if self.surface_lost || self.window.is_none() => {
                self.window = None;
                match self.instance.create_surface(handle.clone()) {
                    Ok(s) => Some(s),
                    Err(_) => return false,
                }
            }
            _ => self.window.take().map(|w| w.surface),
        };
        let (w, h) = (self.width, self.height);
        let mut fresh =
            Self::build(self.instance.clone(), adapter, device, queue, self.window_handle.clone(), surface, w, h);
        if let (Some((ww, wh)), Some(_)) = (size, fresh.window.as_ref()) {
            fresh.resize_window(ww, wh);
        }
        if self.cpu_dxt_forced {
            fresh.force_cpu_dxt();
        }
        // How frames are handed over and textures freed is the owner's choice, not the device's.
        fresh.dead_in_stream = self.dead_in_stream;
        fresh.pp.slots = self.pp.slots;
        fresh.set_ping_pong(self.pp.enabled);
        // A loss inside a readback scope (`readback`) comes back at the player's scale.
        fresh.set_render_scale(self.readback.as_ref().map_or(self.scale, readback::Scope::saved_scale));
        fresh.fbo_carry_over(std::mem::take(&mut self.fbos));
        // Exists only in Avenue: the mod shaders and frame block survive the new device (a set that
        // was valid on the old one is valid here; should it fail anyway, the base set stays).
        let spec = self.shaders.active().spec().clone();
        if !spec.is_empty() {
            let _ = fresh.install_mod_shaders(&spec);
        }
        fresh.set_frame_block(self.shaders.frame_block());
        fresh.set_shadow_light_vp(self.shaders.light_vp());
        fresh.set_depth_relief_params(self.relief.params());
        // The old device's slots leave the registry before their renderer goes.
        self.pp_reset();
        *self = fresh;
        true
    }

    /// `MacOpenGL::ShutdownOpenGL` (`MacDisplay::ReleaseContext)`: what was
    /// queued is dropped with the GPU copies of the textures; nothing is
    /// drawn, read or presented until the next context (`resize`, on a
    /// device made anew by `reinit` when this one was lost).
    /// The framebuffer objects (`fbo`) are kept: Render3D keeps its
    /// sMacBackingStoreFBO name until `StaticSetGDriver` / `StaticShutdown`
    /// delete it, and the next context blits with it again.
    pub fn release_context(&mut self) {
        self.flush_pending();
        self.ops.clear();
        self.verts.clear();
        self.vert_blocks.clear();
        self.indices.clear();
        self.uniforms.clear();
        self.clear_uniforms.clear();
        self.batch_textures.clear();
        self.last_keys = None;
        self.batch_draws = 0;
        self.textures.clear();
        self.tex_groups.clear();
        self.forget_replay_bindings();
        self.invalidate_static_scene();
        self.released = true;
    }

    /// Exists only in Avenue (render thread): surfaces the game thread dropped before this point
    /// of the queue; their GPU copies go at the next `collect_textures`, as the inline renderer's
    /// do.
    pub(super) fn queue_dead(&mut self, uids: Vec<u64>) {
        self.dead_queued.extend(uids);
    }

    /// Drops GPU copies of surfaces that no longer exist.
    fn collect_textures(&mut self) {
        // order-free: a pure predicate; dropping GPU copies has no output
        let before = self.textures.len();
        // Port (speed): the GPU copy used to watch its surface with an `Rc::Weak` (`!Send`, so the
        // `Renderer` could not leave its thread). `TextureSurface::drop` now reports the uid, and the
        // renderer drops those copies here; same set of copies dropped at the same point.
        let dead = if self.dead_in_stream {
            std::mem::take(&mut self.dead_queued)
        } else {
            std::mem::take(&mut *DEAD_SURFACES.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
        };
        for &uid in &dead {
            self.textures.remove(&uid);
        }
        if self.textures.len() != before {
            self.forget_tex_groups_of(&dead);
        }
        self.retained_forget_textures(&dead);
    }

    /// Drops the cached texture bind groups that bind any of `uids` (their GPU copy was replaced or
    /// dropped); bind groups of other textures keep valid views and stay cached.
    fn forget_tex_groups_of(&mut self, uids: &[u64]) {
        if uids.is_empty() || self.tex_groups.is_empty() {
            return;
        }
        let before = self.tex_groups.len();
        if let [uid] = uids {
            self.tex_groups.retain(|(textures, _)| !textures.contains(&Some(*uid)));
        } else {
            let dead: HashSet<u64> = uids.iter().copied().collect();
            self.tex_groups.retain(|(textures, _)| !textures.iter().flatten().any(|t| dead.contains(t)));
        }
        if self.tex_groups.len() != before {
            self.forget_replay_bindings();
        }
    }
}

impl RenderSink for Renderer {
    fn draw(&mut self, call: DrawCall) {
        self.record_draw(&call.state, call.prim, &call.vertices, call.indices.as_deref());
    }

    fn draw_slices(&mut self, state: &Arc<GlState>, prim: u32, vertices: &[CanonicalVertex], indices: Option<&[u32]>) {
        self.record_draw(state, prim, vertices, indices);
    }

    /// glReadPixels: the rectangle's rows from the back buffer or the
    /// depth buffer, converted to the client format; pixels off the target
    /// read as 0.
    ///
    /// Open question, the colour's alpha: the Mac window's GL context is requested without an alpha channel size, so SDL's default of 0 applies. The Mac's window may then have no alpha channel, and its glReadPixels would answer A = 255 for every pixel, including in the colour-buffer copy snapshots and the colour regions. The wgpu back buffer has an alpha channel, blended like the colour (the pipelines' blend state), and it is read as stored. Not settled on a real Mac; left as stored.
    fn read_pixels(&mut self, x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, dst: &mut [u8], stride: usize) {
        let bpp = gl_pixels::bytes_per_pixel(format, ty);
        if w <= 0 || h <= 0 || bpp == 0 {
            return;
        }
        for r in 0..h.wrap::<usize>() {
            let at = r * stride;
            let end = (at + w.wrap::<usize>() * bpp).min(dst.len());
            if at < end {
                dst[at..end].fill(0);
            }
        }
        let Some(t) = self.window_rect_on_target([x, y, w, h], None) else { return };
        let depth = format == gl_pixels::gl::DEPTH_COMPONENT;
        let (tex, aspect) = if depth {
            (self.depth.clone(), wgpu::TextureAspect::DepthOnly)
        } else {
            (self.color.clone(), wgpu::TextureAspect::All)
        };
        let (tw, th) = ((t[2] - t[0]).cast_unsigned(), (t[3] - t[1]).cast_unsigned());
        // HiDPI (`set_render_scale`): `t` is in back-buffer pixels, the textures hold
        // `s`×`s` target pixels for each.
        let s = self.scale;
        // wgpu copies a depth texture only whole (a partial copy of a depth aspect is a
        // validation error): depth reads the whole texture and keeps the rectangle.
        let (data, dx, dy, dw) = if depth {
            let (pw, ph) = self.target_size();
            let Some(d) = self.read_texture(&tex, aspect, [0, 0, pw, ph], 4) else { return };
            (d, t[0].wrap::<usize>() * s as usize, t[1].wrap::<usize>() * s as usize, pw as usize)
        } else {
            let rect =
                scale_rect_to_target([t[0].cast_unsigned(), t[1].cast_unsigned(), tw, th], s, self.target_size());
            if rect[2] == 0 || rect[3] == 0 {
                return;
            }
            let Some(d) = self.read_texture(&tex, aspect, rect, 4) else {
                return;
            };
            (d, 0, 0, rect[2] as usize)
        };
        let su = s as usize;
        let target_h = self.height.cast_signed();
        for ty_row in 0..th.cast_signed() {
            // Target row t[1] + ty_row is window row target_h - 1 - that.
            let wy = target_h - 1 - (t[1] + ty_row);
            let r = (wy - y).wrap::<usize>();
            // The target the device limit shrank holds fewer rows and columns than the rectangle asks for.
            if (dy + (ty_row.wrap::<usize>() + 1) * su) * dw * 4 > data.len() {
                break;
            }
            for k in 0..tw as usize {
                if dx + (k + 1) * su > dw {
                    break;
                }
                let wx = t[0] + k.trunc::<i32>();
                let at = r * stride + (wx - x).wrap::<usize>() * bpp;
                if at + bpp > dst.len() {
                    continue;
                }
                let base = ((dy + ty_row.wrap::<usize>() * su) * dw + dx + k * su) * 4;
                let px = &data[base..][..4];
                if depth {
                    dst[at..at + 4].copy_from_slice(px);
                } else if su == 1 {
                    gl_pixels::encode_color([px[0], px[1], px[2], px[3]], format, ty, &mut dst[at..at + bpp]);
                } else {
                    let mut sum = [0u32; 4];
                    for by in 0..su {
                        for bx in 0..su {
                            let q = &data[base + (by * dw + bx) * 4..][..4];
                            for c in 0..4 {
                                sum[c] += u32::from(q[c]);
                            }
                        }
                    }
                    let n = (su * su).trunc::<u32>();
                    let m = sum.map(|v| ((v + n / 2) / n).trunc::<u8>());
                    gl_pixels::encode_color(m, format, ty, &mut dst[at..at + bpp]);
                }
            }
        }
    }

    /// glDrawPixels: the client rows converted and written into the
    /// rectangle at `pos` (clipped to the target and the scissor box);
    /// colour goes to the back buffer as is (blending, alpha test and
    /// dithering are off in the shim's transfers), depth through a pass
    /// writing the clamped values.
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
    ) {
        let bpp = gl_pixels::bytes_per_pixel(format, ty);
        if w <= 0 || h <= 0 || bpp == 0 || self.released {
            return;
        }
        let scissor = state.scissor_test.then_some(state.scissor);
        let Some(t) = self.window_rect_on_target([pos.0, pos.1, w, h], scissor) else { return };
        self.submit();
        let (tw, th) = ((t[2] - t[0]).wrap::<usize>(), (t[3] - t[1]).wrap::<usize>());
        let target_h = self.height.cast_signed();
        let depth = format == gl_pixels::gl::DEPTH_COMPONENT;
        let mut colors = if depth { Vec::new() } else { vec![0u8; tw * th * 4] };
        let mut depths = if depth { vec![0f32; tw * th] } else { Vec::new() };
        for row in 0..th {
            let wy = target_h - 1 - (t[1] + row.trunc::<i32>());
            let r = (wy - pos.1).wrap::<usize>();
            for k in 0..tw {
                let c = (t[0] + k.trunc::<i32>() - pos.0).wrap::<usize>();
                let at = r * stride + c * bpp;
                let Some(px) = src.get(at..at + bpp) else { continue };
                if depth {
                    depths[row * tw + k] = f32::from_le_bytes([px[0], px[1], px[2], px[3]]).clamp(0.0, 1.0);
                } else {
                    colors[(row * tw + k) * 4..][..4].copy_from_slice(&gl_pixels::decode_color(px, format, ty));
                }
            }
        }
        // HiDPI (`set_render_scale`): each back-buffer pixel fills its `s`×`s` block.
        let s = self.scale as usize;
        let (t, tw, th) = if s > 1 {
            colors = upsample(&colors, tw, th, s, 4);
            depths = upsample(&depths, tw, th, s, 1);
            (t.map(|v| v * s.trunc::<i32>()), tw * s, th * s)
        } else {
            (t, tw, th)
        };
        // The target the device limit shrank may end before the scaled rectangle does: keep what fits.
        let (pw, ph) = self.target_size();
        let (px, py) = (t[0].clamp(0, i32::MAX).cast_unsigned(), t[1].clamp(0, i32::MAX).cast_unsigned());
        if px >= pw || py >= ph {
            return;
        }
        let (cw, ch) = (tw.min((pw - px) as usize), th.min((ph - py) as usize));
        let (t, tw, th) = if cw < tw || ch < th {
            colors = if depth { colors } else { crop_image(&colors, tw, cw, ch, 4) };
            depths = if depth { crop_image(&depths, tw, cw, ch, 1) } else { depths };
            ([t[0], t[1], t[0] + cw.trunc::<i32>(), t[1] + ch.trunc::<i32>()], cw, ch)
        } else {
            (t, tw, th)
        };
        let written = t.map(i32::cast_unsigned);
        self.mark_dirty((!depth).then_some(written), depth.then_some(written));
        if depth {
            self.write_depth(t, &depths);
        } else {
            self.flush_pending();
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.color,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: t[0].cast_unsigned(), y: t[1].cast_unsigned(), z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &colors,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(tw.trunc::<u32>() * 4),
                    rows_per_image: Some(th.trunc::<u32>()),
                },
                wgpu::Extent3d { width: tw.trunc::<u32>(), height: th.trunc::<u32>(), depth_or_array_layers: 1 },
            );
        }
    }

    fn clear(&mut self, state: &GlState, color: Option<[f32; 4]>, depth: Option<f32>) {
        let Some(scissor) = self.scissor_for(state, false) else { return };
        let area = [scissor[0], scissor[1], scissor[0] + scissor[2], scissor[1] + scissor[3]];
        self.mark_dirty(color.map(|_| area), depth.map(|_| area));
        self.clear_pipeline(color.is_some(), depth.is_some());
        // Written straight onto the batch's clear blocks, 256 bytes apart (the dynamic-offset alignment).
        let b = &mut self.clear_uniforms;
        let at = b.len();
        for v in color.unwrap_or([0.0; 4]) {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in [depth.unwrap_or(1.0).clamp(0.0, 1.0), 0.0, 0.0, 0.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.resize(at + 256, 0);
        self.ops.push(Op::Clear { color, depth, scissor });
    }

    /// `MacOpenGL::Flip`: the back buffer goes to the window; its contents
    /// stay as they are.
    fn present(&mut self) {
        self.submit();
        // Port (speed): the guard belongs to the thread that runs the renderer, which may not be
        // the one that built it; registering is idempotent.
        TEARDOWN_GUARD.with(|_| {});
        self.collect_textures();
        self.tex_groups.next_frame();
        if self.released || self.window.is_none() {
            return;
        }
        let post = self.run_post_chain();
        let Some(w) = self.window.as_ref() else { return };
        let frame = match w.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated => {
                // The window changed under the configuration: this frame is
                // skipped, the next one goes out.
                w.surface.configure(&self.device, &w.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                // Reported by the next TestCooperativeLevel; the restore
                // makes the surface again.
                self.surface_lost = true;
                return;
            }
            _ => return,
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let post_view = post.map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()));
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor::default());
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.blit_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(post_view.as_ref().unwrap_or(&self.color_view)),
                },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&w.blit);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        self.submit_now(enc.finish());
        self.queue.present(frame);
    }

    fn lost(&mut self) -> bool {
        Renderer::lost(self)
    }

    fn reinit(&mut self) -> bool {
        Renderer::reinit(self)
    }

    fn release_context(&mut self) {
        Renderer::release_context(self);
    }

    fn create_framebuffer(&mut self, width: i32, height: i32) -> Option<(u32, bool)> {
        Some(self.fbo_create(width, height))
    }

    fn blit_framebuffer(
        &mut self,
        state: &GlState,
        read: u32,
        draw: u32,
        src: [i32; 4],
        dst: [i32; 4],
        mask: u32,
        filter: u32,
    ) {
        // The whole-viewport restore of the backing store copies only the tiles drawn into since
        // the slot last equalled the store, when it can (`dirty`).
        let whole = match self.try_tracked_restore(state, read, draw, src, dst, mask) {
            dirty::TrackedRestore::Done => return,
            dirty::TrackedRestore::Whole(sc, sd) => Some((sc, sd)),
            dirty::TrackedRestore::NotApplicable => None,
        };
        let before = self.stats.fbo_copies + self.stats.fbo_draws;
        // The game's backing-store restore overwrites the whole back buffer: the drawing slot
        // then needs no catch-up copy. Anything else brings the slot up to date first.
        let covers = self.pp.stale.is_some() && self.blit_covers_back_buffer(state, draw, dst, mask);
        if !covers {
            self.pp_sync();
            self.fbo_blit(state, read, draw, src, dst, mask, filter);
        } else {
            let owed = self.pp.stale.take();
            self.fbo_blit(state, read, draw, src, dst, mask, filter);
            if self.stats.fbo_copies + self.stats.fbo_draws > before {
                self.pp.skipped_syncs += 1;
            } else {
                // The blit did not run: the slot is still owed.
                self.pp.stale = owed;
                self.pp_sync();
            }
        }
        if let Some((sc, sd)) = whole
            && self.stats.fbo_copies + self.stats.fbo_draws > before
        {
            self.note_whole_restore(&sc, &sd);
        }
    }

    fn delete_framebuffer(&mut self, fbo: u32) {
        self.fbo_delete(fbo);
    }

    /// A new context: back buffer and depth buffer of the new size.
    fn resize(&mut self, width: u32, height: u32) {
        self.released = false;
        let (w, h) = (width.max(1), height.max(1));
        if (w, h) != (self.width, self.height) {
            // The targets are replaced below: nothing is owed to the old drawing slot.
            self.pp.stale = None;
        }
        self.submit();
        // A new context (`SetVideoMode`): the retained scene's targets and scissors are gone.
        self.invalidate_static_scene();
        if (w, h) != (self.width, self.height) {
            self.pp_reset();
            let (c, cv, d, dv) = Self::make_targets(&self.device, w * self.scale, h * self.scale);
            self.color = c;
            self.color_view = cv;
            self.depth = d;
            self.depth_view = dv;
            self.width = w;
            self.height = h;
        }
    }
}

impl Renderer {
    /// Whether a framebuffer blit writes every colour pixel of the back buffer: colour in the
    /// mask, the default framebuffer as the destination, no scissor, and a destination rectangle
    /// covering the whole back buffer.
    fn blit_covers_back_buffer(&self, state: &GlState, draw: u32, dst: [i32; 4], mask: u32) -> bool {
        if draw != 0 || mask & fbo::COLOR_BUFFER_BIT == 0 || state.scissor_test {
            return false;
        }
        let (x0, x1) = (dst[0].min(dst[2]), dst[0].max(dst[2]));
        let (y0, y1) = (dst[1].min(dst[3]), dst[1].max(dst[3]));
        x0 <= 0 && y0 <= 0 && x1 >= self.width.cast_signed() && y1 >= self.height.cast_signed()
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.flush_pending();
        self.pp_reset();
    }
}

/// The size of a flora model's box, in the model's units, for the mod shaders' plant shadows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct FloraBox {
    /// Height above the model's origin (the plant's foot): the highest vertex.
    top: f32,
    /// Half the box's mean width across x and z.
    radius: f32,
}

/// The box of a flora model: the picture on it shows the plant drawn about the box's vertical axis, so the top of
/// its crown is the box's lid and the crown is about as wide as the box. The mod shaders' `avenue_flora_card` turns
/// the plant's shadow about the middle of the crown found from the height, and squashes it so that a high sun sees a
/// crown as wide as the box. Zero for no vertices.
fn flora_model_box(vertices: &[super::vertex::CanonicalVertex]) -> FloraBox {
    let mut points = vertices.iter().map(|v| v.0.map(f32::from_bits));
    let Some(first) = points.next() else {
        return FloraBox::default();
    };
    let (low, high) = points.fold((first, first), |(low, high), p| {
        (std::array::from_fn(|i| low[i].min(p[i])), std::array::from_fn(|i| high[i].max(p[i])))
    });
    FloraBox { top: high[1], radius: (high[0] - low[0] + high[2] - low[2]) / 4.0 }
}

/// The fog end the shader divides by `end - start` with: an end equal to the start (a zero-width
/// fog ramp) is nudged up so the division gives a hard step instead of NaN on some backends.
fn fog_end_for_shader(start: f32, end: f32) -> f32 {
    if end == start { start + start.abs().max(1.0) * 1e-4 } else { end }
}

/// A back-buffer rectangle (x, y, width, height), scaled by the `HiDPI` factor `s` and held inside a
/// target of `size`: an origin past the target lands on its edge and the extent keeps what is left,
/// so a target the device limit made smaller than `back buffer * s` never sees a rectangle past it.
fn scale_rect_to_target(r: [u32; 4], s: u32, size: (u32, u32)) -> [u32; 4] {
    let x = r[0].saturating_mul(s).min(size.0);
    let y = r[1].saturating_mul(s).min(size.1);
    [x, y, r[2].saturating_mul(s).min(size.0 - x), r[3].saturating_mul(s).min(size.1 - y)]
}

/// The corners (x0, y0, x1, y1) of a back-buffer rectangle scaled by `s`, no corner past the far
/// edge of a target of `size` (a corner before the origin is kept: a blit may start outside).
fn scale_corners_to_target(r: [i32; 4], s: i32, size: (u32, u32)) -> [i32; 4] {
    let (mw, mh) = (i32::try_from(size.0).unwrap_or(i32::MAX), i32::try_from(size.1).unwrap_or(i32::MAX));
    [
        r[0].saturating_mul(s).min(mw),
        r[1].saturating_mul(s).min(mh),
        r[2].saturating_mul(s).min(mw),
        r[3].saturating_mul(s).min(mh),
    ]
}

/// Like [`downsample_rgba`] for a target of `tw`×`th` pixels that may be smaller than `w*s`×`h*s`:
/// a block's samples past the target repeat its last row and column.
fn downsample_rgba_clamped(src: &[u8], tw: u32, th: u32, w: u32, h: u32, s: u32) -> Vec<u8> {
    let (tw, th, w, h, s) = (tw as usize, th as usize, w as usize, h as usize, s as usize);
    let n = (s * s).trunc::<u32>();
    let mut out = vec![0u8; w * h * 4];
    if tw == 0 || th == 0 {
        return out;
    }
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for by in 0..s {
                for bx in 0..s {
                    let (sy, sx) = ((y * s + by).min(th - 1), (x * s + bx).min(tw - 1));
                    let Some(q) = src.get((sy * tw + sx) * 4..).and_then(|q| q.get(..4)) else { continue };
                    for c in 0..4 {
                        sum[c] += u32::from(q[c]);
                    }
                }
            }
            let o = (y * w + x) * 4;
            for c in 0..4 {
                out[o + c] = ((sum[c] + n / 2) / n).trunc::<u8>();
            }
        }
    }
    out
}

/// The `cw`×`ch` top-left part of a `tw`×`th` image of `per` values per pixel.
fn crop_image<T: Copy>(img: &[T], tw: usize, cw: usize, ch: usize, per: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(cw * ch * per);
    for row in 0..ch {
        out.extend_from_slice(&img[row * tw * per..][..cw * per]);
    }
    out
}

/// A render target size held to `1..=max_dim` per side, so a huge window or render scale never
/// asks the device for a texture it cannot make.
fn clamp_target_size(w: u32, h: u32, max_dim: u32) -> (u32, u32) {
    (w.clamp(1, max_dim.max(1)), h.clamp(1, max_dim.max(1)))
}

#[cfg(test)]
mod target_size_tests {
    use super::{clamp_target_size, fog_end_for_shader};

    #[test]
    fn zero_width_fog_ramp_has_a_nonzero_span() {
        assert!(fog_end_for_shader(100.0, 100.0) > 100.0);
        assert!(fog_end_for_shader(0.0, 0.0) > 0.0);
        assert_eq!(fog_end_for_shader(10.0, 500.0), 500.0);
    }

    #[test]
    fn scaled_rects_stay_inside_a_limited_target() {
        use super::{crop_image, downsample_rgba_clamped, scale_corners_to_target, scale_rect_to_target};
        // 4096-wide window at scale 4 on an 8192 device: the target is 8192 wide, not 16384.
        let size = (8192, 3072);
        assert_eq!(scale_rect_to_target([0, 0, 4096, 768], 4, size), [0, 0, 8192, 3072]);
        assert_eq!(scale_rect_to_target([3000, 700, 1096, 68], 4, size), [8192, 2800, 0, 272]);
        assert_eq!(scale_rect_to_target([1000, 100, 500, 50], 4, size), [4000, 400, 2000, 200]);
        assert_eq!(scale_rect_to_target([u32::MAX, u32::MAX, u32::MAX, u32::MAX], 4, size), [8192, 3072, 0, 0]);
        assert_eq!(scale_corners_to_target([-10, 5, 5000, 900], 4, size), [-40, 20, 8192, 3072]);
        assert_eq!(scale_corners_to_target([0, 0, i32::MAX, i32::MAX], 4, size), [0, 0, 8192, 3072]);
        // The readback of a shrunk target fills the whole back buffer, repeating the edge.
        let img: Vec<u8> = (0..4u8).flat_map(|v| [v, v, v, 255]).collect(); // 2x2 target
        let out = downsample_rgba_clamped(&img, 2, 2, 4, 4, 1);
        assert_eq!(out.len(), 4 * 4 * 4);
        assert_eq!(&out[(3 * 4 + 3) * 4..][..4], &[3, 3, 3, 255]);
        assert_eq!(&out[..4], &[0, 0, 0, 255]);
        // A crop keeps the top-left part.
        assert_eq!(crop_image(&[1, 2, 3, 4, 5, 6], 3, 2, 2, 1), vec![1, 2, 4, 5]);
    }

    #[test]
    fn target_size_is_held_to_the_device_limit() {
        assert_eq!(clamp_target_size(1920, 1080, 8192), (1920, 1080));
        assert_eq!(clamp_target_size(20000, 0, 8192), (8192, 1));
    }
}

#[cfg(test)]
mod send_tests {
    /// The renderer must be movable to a render thread (docs/PLAN multithread W2.4): nothing in it
    /// may hold an `Rc`. The original has no such thread; this is port-only plumbing below
    /// GDriverInterface, so the check is that the type is `Send`.
    #[test]
    fn renderer_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<super::Renderer>();
    }
}

#[cfg(test)]
mod merge_tests {
    //! Exists only in Avenue (the original's GL issues every draw as it comes): which
    //! recorded draws `Renderer::merge_into` folds into the previous GPU draw.
    use super::{DrawClass, Op, PipelineKey, Renderer, SamplerKey};

    fn draw(first_index: u32, index_count: u32, texture: u64) -> Op {
        let s = SamplerKey { wrap_s: 0, wrap_t: 0, mag: 0, min: 0, max_level: 0, anisotropy: 1 };
        Op::Draw {
            pipeline: PipelineKey {
                topology: 2,
                blend: None,
                depth_test: false,
                depth_func: 0,
                depth_write: true,
                cull: None,
                polygon_mode: 0,
                modded: false,
                compact: false,
            },
            textures: [Some(texture), None],
            samplers: [s; 2],
            scissor: [0, 0, 64, 48],
            class: DrawClass::Unknown,
            first_index,
            index_count,
        }
    }

    fn count(op: &Op) -> u32 {
        match op {
            Op::Draw { index_count, .. } => *index_count,
            Op::Clear { .. } => 0,
        }
    }

    /// Same pipeline, textures and scissor and adjacent index ranges: one draw over both (whatever
    /// their state blocks, which every vertex names itself).
    #[test]
    fn adjacent_same_state_merges() {
        let mut last = draw(0, 6, 7);
        assert!(Renderer::merge_into(Some(&mut last), &draw(6, 3, 7)));
        assert_eq!(count(&last), 9);
    }

    /// Exists only in Avenue (mod shaders): draws of two classes are kept apart, as the shadow pass
    /// picks its casters per recorded draw's class.
    #[test]
    fn draw_classes_stay_apart() {
        let mut last = draw(0, 6, 7);
        let mut next = draw(6, 3, 7);
        if let Op::Draw { class, .. } = &mut next {
            *class = DrawClass::Building;
        }
        assert!(!Renderer::merge_into(Some(&mut last), &next));
    }

    /// A different texture bind group, a gap in the index list, a clear or no previous op: kept apart.
    #[test]
    fn anything_else_stays_apart() {
        let mut last = draw(0, 6, 7);
        assert!(!Renderer::merge_into(Some(&mut last), &draw(6, 3, 8)));
        assert!(!Renderer::merge_into(Some(&mut last), &draw(9, 3, 7)));
        let mut clear = Op::Clear { color: None, depth: Some(1.0), scissor: [0; 4] };
        assert!(!Renderer::merge_into(Some(&mut clear), &draw(6, 3, 7)));
        assert!(!Renderer::merge_into(None, &draw(6, 3, 7)));
        assert_eq!(count(&last), 6);
    }
}

#[cfg(test)]
mod expand_tests {
    //! Exists only in Avenue (speed): a draw's indices rebased onto the batch's vertex list. Why:
    //! list primitives, almost every draw of a frame, are copied straight through instead of one
    //! closure call per index; the list must be exactly what the per-index expansion gives.
    use super::*;

    const PRIMS: [u32; 8] =
        [gl::POINTS, gl::LINES, gl::LINE_STRIP, gl::TRIANGLES, gl::TRIANGLE_STRIP, gl::TRIANGLE_FAN, 0x7, 0x9];

    #[test]
    fn draw_indices_match_the_per_index_expansion() {
        let mut seed = 0x9e37_79b9_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for round in 0..2000 {
            let prim = PRIMS[(next() % 8) as usize];
            let base = next() % 70_000;
            let count = (next() % 40) as usize;
            let ix: Vec<u32> = (0..count).map(|_| next() % 500).collect();
            let start: Vec<u32> = (0..next() % 5).collect();
            for indices in [Some(&ix[..]), None] {
                let mut want = start.clone();
                let t0 = match indices {
                    Some(ix) => expand_indices(prim, ix.len(), |i| base + ix[i], &mut want),
                    None => expand_indices(prim, count, |i| base + i.trunc::<u32>(), &mut want),
                };
                let mut got = start.clone();
                let t1 = expand_draw_indices(prim, indices, count, base, &mut got);
                assert_eq!((t1, &got), (t0, &want), "round {round}: prim {prim:#x} indexed {}", indices.is_some());
            }
        }
    }
}

#[cfg(test)]
mod flora_tests {
    //! Exists only in Avenue (mod shaders): the crown a flora draw's shadow card is shaped from.
    use super::{FloraBox, flora_model_box};
    use crate::wgpu_driver::vertex::CanonicalVertex;

    /// Behaviour: a flora model's height is its highest vertex above its origin and its radius half its mean
    /// width across x and z; both 0.0 with no vertices.
    /// Why: the tree's shadow is cast from a card turned about the middle of its crown, found from the height, and
    /// squashed so that a high sun sees a crown as wide as the box from above.
    #[test]
    fn a_flora_model_box_is_its_highest_vertex_and_half_its_width() {
        let corner = |x: f32, y: f32, z: f32| CanonicalVertex([x.to_bits(), y.to_bits(), z.to_bits(), 0, 0, 0, 0, 0]);
        let box_ = [corner(-4.0, 0.0, -2.0), corner(4.0, 13.25, 4.0), corner(-4.0, 13.25, 4.0), corner(4.0, 0.0, -2.0)];
        assert_eq!(flora_model_box(&box_), FloraBox { top: 13.25, radius: 3.5 });
        assert_eq!(flora_model_box(&[]), FloraBox::default());
    }
}

/// Exists only in Avenue (live play): which parts of each colour slot, and of the depth buffer,
/// differ from the backing store since they were last restored from it, so the next restore of a
/// mostly still frame copies a few 64×64 tiles instead of the whole viewport.
///
/// A slot (colour) or the depth buffer remembers the store texture and the store's generation it
/// was last made equal to (`src`), and a mask of the tiles drawn into since. Every write to the
/// targets marks its screen bounds in the masks; a write whose bounds cannot be known marks
/// everything. A save into the store bumps the generation, so every slot and the depth buffer
/// go back to a full restore once.
mod dirty {
    use super::{CanonicalVertex, GlState, Renderer, fbo, gl};
    use framework::cast::*;

    /// Side of a tile in target pixels.
    pub(super) const TILE: u32 = 64;
    /// A restore whose dirty tiles are more than this share (1 / `MAX_PARTIAL_SHARE`) of the
    /// tiles is done whole: many small copies cost more than one big one.
    const MAX_PARTIAL_SHARE: u32 = 2;
    /// Slots kept (the colour ring is at most 6 long, plus the readback scope's targets).
    const MAX_SLOTS: usize = 8;

    /// A bit per tile of a `w`×`h` target.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(super) struct Tiles {
        w: u32,
        h: u32,
        cols: u32,
        rows: u32,
        bits: Vec<u64>,
    }

    impl Tiles {
        pub(super) fn new(w: u32, h: u32) -> Self {
            let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
            let words = (cols * rows).div_ceil(64).trunc::<usize>();
            Self { w, h, cols, rows, bits: vec![0; words] }
        }

        pub(super) fn total(&self) -> u32 {
            self.cols * self.rows
        }

        pub(super) fn count(&self) -> u32 {
            self.bits.iter().map(|b| b.count_ones()).sum()
        }

        pub(super) fn clear(&mut self) {
            self.bits.fill(0);
        }

        /// Marks every tile touched by the pixel rectangle `[x0, y0, x1, y1)` (clipped to the target).
        pub(super) fn mark(&mut self, r: [u32; 4]) {
            let (x1, y1) = (r[2].min(self.w), r[3].min(self.h));
            if r[0] >= x1 || r[1] >= y1 {
                return;
            }
            let (c0, c1) = (r[0] / TILE, (x1 - 1) / TILE);
            for row in r[1] / TILE..=(y1 - 1) / TILE {
                for col in c0..=c1 {
                    let i = (row * self.cols + col).trunc::<usize>();
                    self.bits[i / 64] |= 1 << (i % 64);
                }
            }
        }

        pub(super) fn mark_all(&mut self) {
            self.mark([0, 0, self.w, self.h]);
        }

        /// Whether more than the allowed share of the tiles is marked (a whole restore is cheaper).
        pub(super) fn too_dirty(&self) -> bool {
            self.count() > self.total() / MAX_PARTIAL_SHARE
        }

        pub(super) fn union(&mut self, other: &Self) {
            if self.bits.len() == other.bits.len() && (self.w, self.h) == (other.w, other.h) {
                for (a, b) in self.bits.iter_mut().zip(&other.bits) {
                    *a |= b;
                }
            } else {
                self.mark_all();
            }
        }

        fn is_set(&self, col: u32, row: u32) -> bool {
            let i = (row * self.cols + col).trunc::<usize>();
            self.bits[i / 64] >> (i % 64) & 1 != 0
        }

        /// The marked tiles as pixel rectangles `[x0, y0, x1, y1)` (rows from the top), horizontal
        /// runs merged and equal runs of consecutive rows stacked into one rectangle.
        pub(super) fn rects(&self, out: &mut Vec<[i32; 4]>) {
            // (first column, end column, first row, end row) in tiles.
            let mut open: Vec<(u32, u32, u32, u32)> = Vec::new();
            for row in 0..self.rows {
                let mut col = 0;
                while col < self.cols {
                    if !self.is_set(col, row) {
                        col += 1;
                        continue;
                    }
                    let start = col;
                    while col < self.cols && self.is_set(col, row) {
                        col += 1;
                    }
                    match open.iter_mut().find(|o| (o.0, o.1, o.3) == (start, col, row)) {
                        Some(o) => o.3 = row + 1,
                        None => open.push((start, col, row, row + 1)),
                    }
                }
            }
            out.extend(open.iter().map(|&(c0, c1, r0, r1)| {
                [
                    (c0 * TILE).cast_signed(),
                    (r0 * TILE).cast_signed(),
                    (c1 * TILE).min(self.w).cast_signed(),
                    (r1 * TILE).min(self.h).cast_signed(),
                ]
            }));
        }
    }

    /// What one colour slot holds relative to the backing store.
    #[derive(Clone)]
    pub(super) struct SlotTrack {
        /// The slot's texture.
        pub(super) tex: wgpu::Texture,
        /// The store colour texture and generation the slot was last made equal to; None: unknown.
        pub(super) src: Option<(wgpu::Texture, u64)>,
        /// The tiles that may differ from `src` since.
        pub(super) dirty: Tiles,
    }

    /// The same for the one depth buffer, which every colour slot shares.
    pub(super) struct DepthTrack {
        pub(super) tex: wgpu::Texture,
        pub(super) src: Option<(wgpu::Texture, u64)>,
        pub(super) dirty: Tiles,
    }

    /// The renderer's dirty-tile state.
    pub(super) struct Dirty {
        /// Tracking is on: live play with `AVENUE_PARTIAL_RESTORE` not `0`.
        pub(super) enabled: bool,
        /// Bumped by every write into a framebuffer object (the backing store).
        pub(super) generation: u64,
        pub(super) slots: Vec<SlotTrack>,
        /// Index of the current colour slot's entry in `slots` (checked before use).
        cur: usize,
        pub(super) depth: Option<DepthTrack>,
        colour_rects: Vec<[i32; 4]>,
        depth_rects: Vec<[i32; 4]>,
        /// Draw-bounds scratch: one bit per vertex of the indexed draw being bounded, set once the
        /// vertex is projected and folded into the bounds.
        pub(super) seen: std::cell::Cell<Vec<u64>>,
    }

    impl Dirty {
        pub(super) fn new() -> Self {
            let off = std::env::var_os("AVENUE_PARTIAL_RESTORE").is_some_and(|v| v == "0");
            Self {
                enabled: !framework::clock::deterministic() && !off,
                generation: 0,
                slots: Vec::new(),
                cur: 0,
                depth: None,
                colour_rects: Vec::new(),
                depth_rects: Vec::new(),
                seen: std::cell::Cell::default(),
            }
        }
    }

    #[cfg(test)]
    thread_local! {
        /// Vertices projected for draw bounds on this thread.
        pub(super) static PROJECTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Where vertex `v` lands, in back-buffer pixels from the top left, through the clip matrix
    /// `c` (column-major), the viewport `[x, y, w, h]` and a back buffer `th` pixels high. None
    /// when it lies at or behind the eye plane or lands on no finite point.
    fn project(c: &[f32; 16], viewport: [f32; 4], th: f32, v: &CanonicalVertex) -> Option<[f32; 2]> {
        #[cfg(test)]
        PROJECTED.with(|n| n.set(n.get() + 1));
        let [vx, vy, vw, vh] = viewport;
        let [x, y, z] = [0, 1, 2].map(|i| f32::from_bits(v.0[i]));
        let at = |row: usize| c[row] * x + c[4 + row] * y + c[8 + row] * z + c[12 + row];
        let w = at(3);
        if w.partial_cmp(&1e-6) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        let px = (at(0) / w * 0.5 + 0.5) * vw + vx;
        let py = th - ((at(1) / w * 0.5 + 0.5) * vh + vy);
        (px.is_finite() && py.is_finite()).then_some([px, py])
    }

    /// The unit square's worth of margin, in back-buffer pixels, around a draw's projected
    /// vertices: antialiased edges and rasterization rounding.
    const TRIANGLE_PAD: f32 = 2.0;
    /// Lines and polygon modes with a width the state does not tell.
    const LINE_PAD: f32 = 16.0;

    impl Renderer {
        /// Whether partial restores may run now.
        fn partial_allowed(&self) -> bool {
            self.dirty.enabled && !framework::clock::deterministic() && self.readback.is_none() && !self.released
        }

        /// Turns tracking and partial restores on or off (tests; `AVENUE_PARTIAL_RESTORE=0` at start).
        pub fn set_partial_restore(&mut self, on: bool) {
            self.dirty.enabled = on;
            if !on {
                self.dirty.slots.clear();
                self.dirty.depth = None;
            }
        }

        /// The entry of the current colour slot.
        pub(super) fn dirty_cur(&mut self) -> Option<usize> {
            let d = &mut self.dirty;
            if d.slots.get(d.cur).is_some_and(|s| s.tex == self.color) {
                return Some(d.cur);
            }
            d.cur = d.slots.iter().position(|s| s.tex == self.color)?;
            Some(d.cur)
        }

        /// The entry of the current colour slot, made when it has none.
        fn dirty_cur_or_new(&mut self) -> usize {
            if let Some(i) = self.dirty_cur() {
                return i;
            }
            if self.dirty.slots.len() >= MAX_SLOTS {
                self.dirty.slots.remove(0);
            }
            let tiles = Tiles::new(self.color.width(), self.color.height());
            self.dirty.slots.push(SlotTrack { tex: self.color.clone(), src: None, dirty: tiles });
            self.dirty.cur = self.dirty.slots.len() - 1;
            self.dirty.cur
        }

        fn dirty_depth_or_new(&mut self) -> &mut DepthTrack {
            let stale = self.dirty.depth.as_ref().is_none_or(|d| d.tex != self.depth);
            if stale {
                let tiles = Tiles::new(self.depth.width(), self.depth.height());
                self.dirty.depth = Some(DepthTrack { tex: self.depth.clone(), src: None, dirty: tiles });
            }
            self.dirty.depth.as_mut().expect("just made")
        }

        /// Records that the colour target (and the depth buffer) is written inside the given
        /// rectangles `[x0, y0, x1, y1)` of target pixels. Inside a readback scope everything counts.
        pub(super) fn mark_dirty(&mut self, color: Option<[u32; 4]>, depth: Option<[u32; 4]>) {
            if !self.dirty.enabled {
                return;
            }
            let all = [0, 0, u32::MAX, u32::MAX];
            let in_scope = self.readback.is_some();
            let pick = |r: [u32; 4]| if in_scope { all } else { r };
            if let Some(r) = color
                && let Some(i) = self.dirty_cur()
            {
                let s = &mut self.dirty.slots[i];
                if s.src.is_some() {
                    s.dirty.mark(pick(r));
                }
            }
            if let Some(r) = depth
                && let Some(d) = self.dirty.depth.as_mut()
                && d.tex == self.depth
                && d.src.is_some()
            {
                d.dirty.mark(pick(r));
            }
        }

        /// Something wrote the targets and nothing knows where.
        pub(super) fn mark_all_dirty(&mut self) {
            let all = [0, 0, u32::MAX, u32::MAX];
            self.mark_dirty(Some(all), Some(all));
        }

        /// Whether a draw's bounds are worth computing: some track is live.
        pub(super) fn dirty_tracking(&self) -> bool {
            self.dirty.enabled && (!self.dirty.slots.is_empty() || self.dirty.depth.is_some())
        }

        /// Whether [`Self::mark_dirty`] keeps the rectangles it is given: the colour slot or the
        /// depth buffer is tracked against the store, outside a readback scope (where every
        /// write counts as the whole target).
        pub(super) fn dirty_keeps_bounds(&mut self) -> bool {
            if !self.dirty.enabled || self.readback.is_some() {
                return false;
            }
            let colour = self.dirty_cur().is_some_and(|i| self.dirty.slots[i].src.is_some());
            colour || self.dirty.depth.as_ref().is_some_and(|d| d.tex == self.depth && d.src.is_some())
        }

        /// The screen rectangle `[x0, y0, x1, y1)` (target pixels) a draw can write: its vertices
        /// projected through the state's matrices and viewport, padded, inside the scissor box
        /// `scissor` (`[x, y, w, h]`). The scissor box itself whenever the projection cannot vouch
        /// for it (mod shaders, points, a vertex at or behind the eye plane, non-finite values).
        pub(super) fn draw_bounds(
            &self,
            st: &GlState,
            prim: u32,
            vertices: &[CanonicalVertex],
            indices: Option<&[u32]>,
            scissor: [u32; 4],
        ) -> [u32; 4] {
            let sc = [scissor[0], scissor[1], scissor[0] + scissor[2], scissor[1] + scissor[3]];
            if prim == gl::POINTS || self.shaders.scene_modded() {
                return sc;
            }
            // clip = projection * modelview (column-major).
            let (p, m) = (&st.projection, &st.modelview);
            let mut c = [0f32; 16];
            for col in 0..4 {
                for row in 0..4 {
                    c[col * 4 + row] = (0..4).map(|k| p[k * 4 + row] * m[col * 4 + k]).sum();
                }
            }
            let viewport = st.viewport.map(ToFloat::to_f32_lossy);
            let (th, scale) = (self.height.to_f32_lossy(), self.scale.to_f32_lossy());
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            let mut fold = |px: f32, py: f32| {
                lo = [lo[0].min(px), lo[1].min(py)];
                hi = [hi[0].max(px), hi[1].max(py)];
            };
            let bad = match indices {
                // Each vertex is projected and folded the first time an index names it; folding the
                // same point again leaves the bounds as they are, and the first vertex that cannot
                // be projected ends the draw's bounding, so a bit per vertex is all the scratch
                // needed: the bounds are the same as projecting per index.
                Some(ix) => {
                    let mut seen = self.dirty.seen.take();
                    seen.clear();
                    seen.resize(vertices.len().div_ceil(64), 0);
                    let bad = !ix.iter().all(|&i| {
                        let i = i.trunc::<usize>();
                        let Some(v) = vertices.get(i) else { return false };
                        let (word, bit) = (i / 64, 1u64 << (i % 64));
                        if seen[word] & bit != 0 {
                            return true;
                        }
                        let Some([px, py]) = project(&c, viewport, th, v) else { return false };
                        seen[word] |= bit;
                        fold(px, py);
                        true
                    });
                    self.dirty.seen.set(seen);
                    bad
                }
                None => !vertices.iter().all(|v| {
                    let Some([px, py]) = project(&c, viewport, th, v) else { return false };
                    fold(px, py);
                    true
                }),
            };
            if bad || lo[0] > hi[0] {
                return sc;
            }
            let wide = matches!(prim, gl::LINES | gl::LINE_STRIP) || st.polygon_mode != gl::FILL;
            let pad = if wide { LINE_PAD } else { TRIANGLE_PAD };
            let to = |v: f32, lo_bound: u32, hi_bound: u32| {
                (v * scale).clamp(lo_bound.to_f32_lossy(), hi_bound.to_f32_lossy())
            };
            let x0 = to((lo[0] - pad).floor(), sc[0], sc[2]).trunc_sat::<u32>();
            let y0 = to((lo[1] - pad).floor(), sc[1], sc[3]).trunc_sat::<u32>();
            let x1 = to((hi[0] + pad).ceil() + 1.0, sc[0], sc[2]).ceil().trunc_sat::<u32>();
            let y1 = to((hi[1] + pad).ceil() + 1.0, sc[1], sc[3]).ceil().trunc_sat::<u32>();
            [x0, y0, x1, y1]
        }

        /// The store textures a restore from framebuffer `read` into the back buffer reads, when
        /// the blit is the game's whole-viewport restore (colour and depth, one to one, no
        /// scissor) and tracking is on.
        fn tracked_restore_shape(
            &self,
            state: &GlState,
            read: u32,
            draw: u32,
            src: [i32; 4],
            dst: [i32; 4],
            mask: u32,
        ) -> Option<(wgpu::Texture, wgpu::Texture)> {
            if !self.partial_allowed() || read == 0 || draw != 0 || state.scissor_test {
                return None;
            }
            if mask & (fbo::COLOR_BUFFER_BIT | fbo::DEPTH_BUFFER_BIT) != fbo::COLOR_BUFFER_BIT | fbo::DEPTH_BUFFER_BIT {
                return None;
            }
            let whole = [0, 0, self.width.cast_signed(), self.height.cast_signed()];
            if src != whole || dst != whole {
                return None;
            }
            self.fbo_store_textures(read)
        }

        /// A tracked restore of the colour slot and the depth buffer from `read`, when at least one
        /// of the two can be done as a few tiles. False: nothing was done, the caller restores whole.
        fn partial_restore(&mut self, read: u32, sc: &wgpu::Texture, sd: &wgpu::Texture) -> bool {
            let generation = self.dirty.generation;
            let matches = |src: &Option<(wgpu::Texture, u64)>, t: &wgpu::Texture| {
                src.as_ref().is_some_and(|(s, g)| s == t && *g == generation)
            };
            let ci = self.dirty_cur_or_new();
            let colour_ok = matches(&self.dirty.slots[ci].src, sc) && !self.dirty.slots[ci].dirty.too_dirty();
            let depth_ok = {
                let d = self.dirty_depth_or_new();
                matches(&d.src, sd) && !d.dirty.too_dirty()
            };
            if !colour_ok && !depth_ok {
                return false;
            }
            let whole = [0, 0, self.color.width().cast_signed(), self.color.height().cast_signed()];
            let mut colour_rects = std::mem::take(&mut self.dirty.colour_rects);
            let mut depth_rects = std::mem::take(&mut self.dirty.depth_rects);
            colour_rects.clear();
            depth_rects.clear();
            let mut tiles = 0u64;
            if colour_ok {
                self.dirty.slots[ci].dirty.rects(&mut colour_rects);
                tiles += u64::from(self.dirty.slots[ci].dirty.count());
            } else {
                colour_rects.push(whole);
            }
            let d = self.dirty.depth.as_mut().expect("made above");
            if depth_ok {
                d.dirty.rects(&mut depth_rects);
                tiles += u64::from(d.dirty.count());
            } else {
                depth_rects.push(whole);
            }
            // The slot is made equal to the store by this restore: nothing is owed to it.
            let owed = self.pp.stale.take();
            self.fbo_restore_rects(read, &colour_rects, &depth_rects);
            self.stats.partial_restores += 1;
            self.stats.restored_tiles += tiles;
            if owed.is_some() {
                self.pp.skipped_syncs += 1;
            }
            self.dirty.colour_rects = colour_rects;
            self.dirty.depth_rects = depth_rects;
            self.note_restored(sc, sd);
            true
        }

        /// The colour slot and the depth buffer now equal the store (`sc`, `sd`) at its current
        /// generation.
        fn note_restored(&mut self, sc: &wgpu::Texture, sd: &wgpu::Texture) {
            let generation = self.dirty.generation;
            let ci = self.dirty_cur_or_new();
            let s = &mut self.dirty.slots[ci];
            s.src = Some((sc.clone(), generation));
            s.dirty.clear();
            let d = self.dirty_depth_or_new();
            d.src = Some((sd.clone(), generation));
            d.dirty.clear();
        }

        /// A framebuffer blit from `read` into the back buffer ([`RenderSink::blit_framebuffer`]):
        /// the whole-viewport restore of the backing store goes through the dirty tiles when it
        /// can. True when it was done here.
        pub(super) fn try_tracked_restore(
            &mut self,
            state: &GlState,
            read: u32,
            draw: u32,
            src: [i32; 4],
            dst: [i32; 4],
            mask: u32,
        ) -> TrackedRestore {
            let Some((sc, sd)) = self.tracked_restore_shape(state, read, draw, src, dst, mask) else {
                return TrackedRestore::NotApplicable;
            };
            if self.partial_restore(read, &sc, &sd) { TrackedRestore::Done } else { TrackedRestore::Whole(sc, sd) }
        }

        /// The slot lost track of what it holds (a catch-up copy brought it to the last handed-out
        /// slot's picture): it now holds what that slot held, plus whatever was drawn since.
        pub(super) fn dirty_after_sync(&mut self, front: &wgpu::Texture) {
            if !self.dirty.enabled {
                return;
            }
            let Some(ci) = self.dirty_cur() else { return };
            let front_track = self.dirty.slots.iter().find(|s| s.tex == *front).cloned();
            let cur = &mut self.dirty.slots[ci];
            match front_track {
                // Draws recorded before the copy were marked only when this slot was tracked.
                Some(f) if cur.src.is_some() => {
                    cur.src = f.src;
                    cur.dirty.union(&f.dirty);
                }
                _ => {
                    cur.src = None;
                    cur.dirty.clear();
                }
            }
        }

        /// The textures of the old slots are gone (targets replaced): forget the tracks of every
        /// texture that is not the current colour target.
        pub(super) fn dirty_forget_spares(&mut self) {
            let color = self.color.clone();
            self.dirty.slots.retain(|s| s.tex == color);
        }

        /// A write into the backing store: every slot's picture of it is out of date.
        pub(super) fn dirty_store_written(&mut self) {
            self.dirty.generation += 1;
        }
    }

    /// What [`Renderer::try_tracked_restore`] did.
    pub(super) enum TrackedRestore {
        /// Not the whole-viewport restore, or tracking is off.
        NotApplicable,
        /// Restored as tiles.
        Done,
        /// A whole restore is needed; afterwards the slot is known to equal this store.
        Whole(wgpu::Texture, wgpu::Texture),
    }

    impl Renderer {
        /// After a whole restore of `Whole(sc, sd)` ran.
        pub(super) fn note_whole_restore(&mut self, sc: &wgpu::Texture, sd: &wgpu::Texture) {
            self.note_restored(sc, sd);
        }
    }
}

#[cfg(test)]
mod dirty_tests {
    //! Exists only in Avenue (live play): the backing-store restore that copies only the tiles
    //! drawn into since the slot last equalled the store. Why: a mostly still frame restores a few
    //! tiles instead of the whole viewport, and a tile that was not restored would leave a ghost.
    use super::dirty::Tiles;
    use super::*;
    use crate::wgpu_driver::gl_pixels::gl as px;

    const W: i32 = 200;
    const H: i32 = 150;
    const MASK: u32 = 0x4100;
    const NEAREST: u32 = 0x2600;

    fn renderer() -> Renderer {
        let mut r = Renderer::new_headless(W as u32, H as u32).expect("a wgpu adapter");
        r.set_partial_restore(true);
        r
    }

    /// Colour and depth of the whole buffer, GL rows.
    #[derive(PartialEq)]
    struct Img {
        color: Vec<u8>,
        depth: Vec<f32>,
    }

    fn fill(r: &mut Renderer, seed: u32) {
        let (mut color, mut depth) = (Vec::new(), Vec::new());
        for y in 0..H as u32 {
            for x in 0..W as u32 {
                color.extend_from_slice(&[
                    (x + seed).trunc::<u8>(),
                    (y * 3 + seed).trunc::<u8>(),
                    (x ^ y).trunc::<u8>(),
                    255,
                ]);
                depth.push(((x + y * W as u32 + seed) % 997).to_f32_lossy() / 997.0);
            }
        }
        let st = GlState::new(W, H);
        r.draw_pixels(&st, (0, 0), W, H, px::RGBA, px::UNSIGNED_BYTE, &color, W as usize * 4);
        r.draw_pixels(&st, (0, 0), W, H, px::DEPTH_COMPONENT, px::FLOAT, bytemuck::cast_slice(&depth), W as usize * 4);
    }

    fn get(r: &mut Renderer) -> Img {
        let mut color = vec![0u8; (W * H * 4) as usize];
        let mut d = vec![0u8; (W * H * 4) as usize];
        RenderSink::read_pixels(r, 0, 0, W, H, px::RGBA, px::UNSIGNED_BYTE, &mut color, W as usize * 4);
        RenderSink::read_pixels(r, 0, 0, W, H, px::DEPTH_COMPONENT, px::FLOAT, &mut d, W as usize * 4);
        Img { color, depth: bytemuck::cast_slice(&d).to_vec() }
    }

    fn save(r: &mut Renderer, fbo: u32) {
        let st = GlState::new(W, H);
        r.blit_framebuffer(&st, 0, fbo, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    }

    fn restore(r: &mut Renderer, fbo: u32) {
        let st = GlState::new(W, H);
        r.blit_framebuffer(&st, fbo, 0, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    }

    /// Clears colour and depth inside a GL scissor box `[x, y, w, h]`.
    fn scribble(r: &mut Renderer, area: [i32; 4]) {
        let mut st = GlState::new(W, H);
        st.scissor_test = true;
        st.scissor = area;
        RenderSink::clear(r, &st, Some([1.0, 0.0, 0.0, 1.0]), Some(0.25));
    }

    /// Two small boxes in different tiles: bottom-left corner (tile column 0) and one at x = 130
    /// (tile column 2), both in the bottom tile row.
    const TILE_A: [i32; 4] = [0, 0, 10, 10];
    const TILE_B: [i32; 4] = [130, 0, 10, 10];

    /// A store holding `fill(0)`, restored once whole so the slot is tracked.
    fn tracked() -> (Renderer, u32, Img) {
        let mut r = renderer();
        let (fbo, _) = r.create_framebuffer(W, H).unwrap();
        fill(&mut r, 0);
        let reference = get(&mut r);
        save(&mut r, fbo);
        restore(&mut r, fbo);
        let _ = r.take_draw_stats();
        (r, fbo, reference)
    }

    /// Behaviour: the mask marks the tiles a rectangle touches, clipped to the target, and lists
    /// them as stacked rectangles. Why: the restore copies exactly those rectangles.
    #[test]
    fn tiles_mark_and_list_rectangles() {
        let mut t = Tiles::new(200, 150);
        assert_eq!((t.total(), t.count()), (12, 0));
        t.mark([0, 140, 10, 150]);
        t.mark([130, 140, 140, 150]);
        t.mark([70, 70, 71, 71]);
        t.mark([500, 500, 600, 600]);
        assert_eq!(t.count(), 3);
        let mut out = Vec::new();
        t.rects(&mut out);
        out.sort_unstable();
        assert_eq!(out, vec![[0, 128, 64, 150], [64, 64, 128, 128], [128, 128, 192, 150]]);
        // A column of tiles is one rectangle; the last tiles are cut at the target's edge.
        let mut t = Tiles::new(200, 150);
        t.mark([192, 0, 200, 150]);
        let mut out = Vec::new();
        t.rects(&mut out);
        assert_eq!(out, vec![[192, 0, 200, 150]]);
        t.mark_all();
        assert_eq!(t.count(), 12);
        assert!(t.too_dirty());
        t.clear();
        assert_eq!(t.count(), 0);
    }

    /// Behaviour: a fresh slot restores whole, then a clean slot with two small clears restores
    /// only those tiles, and the picture equals the store's. Why: an untracked slot may hold
    /// anything; a tracked one differs from the store only where something was drawn.
    #[test]
    fn small_dirty_set_restores_only_its_tiles() {
        let (mut r, fbo, reference) = tracked();
        scribble(&mut r, TILE_A);
        scribble(&mut r, TILE_B);
        assert!(get(&mut r) != reference);
        let _ = r.take_draw_stats();
        restore(&mut r, fbo);
        let s = r.take_draw_stats();
        // Two colour tiles and two depth tiles.
        assert_eq!((s.partial_restores, s.restored_tiles), (1, 4));
        assert!(get(&mut r) == reference, "a tile was left as drawn");
        // Clean now: nothing to restore, still partial, no ghost.
        restore(&mut r, fbo);
        let s = r.take_draw_stats();
        assert_eq!((s.partial_restores, s.restored_tiles), (1, 0));
        assert!(get(&mut r) == reference);
    }

    /// Behaviour: the first restore of a slot is whole, and so is the first after the store was
    /// saved again. Why: the slot has no known relation to the store, or to its new contents.
    #[test]
    fn fresh_slot_or_new_save_restores_whole() {
        let mut r = renderer();
        let (fbo, _) = r.create_framebuffer(W, H).unwrap();
        fill(&mut r, 0);
        save(&mut r, fbo);
        let _ = r.take_draw_stats();
        restore(&mut r, fbo);
        assert_eq!(r.take_draw_stats().partial_restores, 0);
        scribble(&mut r, TILE_A);
        // The game saves the (scribbled) picture as the new store.
        save(&mut r, fbo);
        let reference = get(&mut r);
        restore(&mut r, fbo);
        assert_eq!(r.take_draw_stats().partial_restores, 0, "stale generation");
        assert!(get(&mut r) == reference);
        scribble(&mut r, TILE_B);
        restore(&mut r, fbo);
        assert_eq!(r.take_draw_stats().partial_restores, 1);
        assert!(get(&mut r) == reference);
    }

    /// Behaviour: more than half of the tiles dirty restores whole. Why: one big copy beats many
    /// small ones.
    #[test]
    fn mostly_dirty_restores_whole() {
        let (mut r, fbo, reference) = tracked();
        scribble(&mut r, [0, 0, W, 100]);
        restore(&mut r, fbo);
        assert_eq!(r.take_draw_stats().partial_restores, 0);
        assert!(get(&mut r) == reference);
        // Whole restore made the slot clean again: a small change is partial once more.
        scribble(&mut r, TILE_A);
        restore(&mut r, fbo);
        assert_eq!(r.take_draw_stats().partial_restores, 1);
        assert!(get(&mut r) == reference);
    }

    /// Behaviour: deterministic runs and `AVENUE_PARTIAL_RESTORE=0` (`set_partial_restore(false)`)
    /// always restore whole. Why: the bit-exact runs and the opt-out never take the shortcut.
    #[test]
    fn deterministic_and_opt_out_restore_whole() {
        let (mut r, fbo, reference) = tracked();
        scribble(&mut r, TILE_A);
        {
            let _guard = framework::clock::deterministic_on_this_thread(true);
            restore(&mut r, fbo);
            assert_eq!(r.take_draw_stats().partial_restores, 0);
        }
        assert!(get(&mut r) == reference);
        scribble(&mut r, TILE_A);
        r.set_partial_restore(false);
        restore(&mut r, fbo);
        assert_eq!(r.take_draw_stats().partial_restores, 0);
        assert!(get(&mut r) == reference);
    }

    /// Behaviour: a readback scope restores whole. Why: its targets are not the player's slots.
    #[test]
    fn readback_scope_restores_whole() {
        let (mut r, fbo, reference) = tracked();
        scribble(&mut r, TILE_A);
        r.begin_readback_scale1();
        restore(&mut r, fbo);
        assert_eq!(r.take_draw_stats().partial_restores, 0);
        assert!(get(&mut r) == reference);
        r.end_readback_scale1();
    }

    /// Behaviour: a draw's tiles are the ones its projected vertices cover; a vertex behind the eye
    /// or a mod shader falls back to the scissor box. Why: an unbounded draw must dirty everything
    /// it may touch.
    #[test]
    fn draw_bounds_follow_the_projection() {
        let r = renderer();
        let st = GlState::new(W, H);
        let v = |x: f32, y: f32| CanonicalVertex([x.to_bits(), y.to_bits(), 0f32.to_bits(), 0, 0, 0, 0, 0]);
        let scissor = r.scissor_for(&st, true).unwrap();
        // NDC (-1,-1)..(-0.9,-0.9) is the bottom-left corner: pixels 0..10 across, rows 140..150.
        let tri = [v(-1.0, -1.0), v(-0.9, -1.0), v(-1.0, -0.9)];
        let b = r.draw_bounds(&st, gl::TRIANGLES, &tri, None, scissor);
        assert!(b[0] == 0 && b[1] >= 130 && b[1] <= 140 && b[2] <= 16 && b[3] == 150, "{b:?}");
        // Indices select the vertices that count.
        let far = [v(-1.0, -1.0), v(1.0, 1.0)];
        let b = r.draw_bounds(&st, gl::POINTS, &far, Some(&[0]), scissor);
        assert_eq!(b, [0, 0, W.cast_unsigned(), H.cast_unsigned()], "points are not bounded");
        let b = r.draw_bounds(&st, gl::TRIANGLES, &far, Some(&[0, 0, 0]), scissor);
        assert!(b[2] <= 8 && b[1] >= 140, "{b:?}");
        // An index outside the vertices cannot be bounded.
        let b = r.draw_bounds(&st, gl::TRIANGLES, &far, Some(&[0, 1, 7]), scissor);
        assert_eq!(b, [0, 0, W.cast_unsigned(), H.cast_unsigned()]);
        // The scissor box clips the bounds.
        let mut small = GlState::new(W, H);
        small.scissor_test = true;
        small.scissor = [0, 0, 5, 5];
        let sc = r.scissor_for(&small, true).unwrap();
        let b = r.draw_bounds(&small, gl::TRIANGLES, &tri, None, sc);
        assert!(b[2] <= 5 && b[0] == 0, "{b:?}");
    }

    /// A vertex at `x, y, z` (the rest zero).
    fn vertex(x: f32, y: f32, z: f32) -> CanonicalVertex {
        CanonicalVertex([x.to_bits(), y.to_bits(), z.to_bits(), 0, 0, 0, 0, 0])
    }

    /// The vertices projected for draw bounds while `f` runs on this thread.
    fn projections(f: impl FnOnce()) -> usize {
        super::dirty::PROJECTED.with(|n| n.set(0));
        f();
        super::dirty::PROJECTED.with(std::cell::Cell::get)
    }

    /// Behaviour: an indexed draw's bounds project each vertex once, however many indices name it,
    /// and come out as they do for the same vertices listed one per index. Why: a mesh names each
    /// vertex several times, and projecting it again per index was most of the render thread's
    /// time spent bounding draws; the bounds (the tiles a restore copies) must not change.
    #[test]
    fn an_indexed_draw_projects_each_vertex_once() {
        let r = renderer();
        let st = GlState::new(W, H);
        let scissor = r.scissor_for(&st, true).unwrap();
        let quad = [vertex(-0.5, -0.5, 0.0), vertex(0.3, -0.5, 0.0), vertex(0.3, 0.2, 0.0), vertex(-0.5, 0.2, 0.0)];
        let ix: Vec<u32> = (0..100).flat_map(|_| [0, 1, 2, 0, 2, 3]).collect();
        let mut b = [0; 4];
        let n = projections(|| b = r.draw_bounds(&st, gl::TRIANGLES, &quad, Some(&ix), scissor));
        assert!(n <= quad.len(), "{n} projections for {} vertices", quad.len());
        let listed: Vec<CanonicalVertex> = ix.iter().map(|&i| quad[i as usize]).collect();
        assert_eq!(b, r.draw_bounds(&st, gl::TRIANGLES, &listed, None, scissor));
    }

    /// Behaviour: under a perspective projection, with vertices behind the eye and indices past
    /// the vertices, an indexed draw's bounds are those of its vertices listed one per index
    /// (the scissor box once one cannot be bounded). Why: projecting each vertex once must leave
    /// every bound as it was.
    #[test]
    fn indexed_bounds_match_the_vertices_listed_per_index() {
        let r = renderer();
        let mut st = GlState::new(W, H);
        // Looking down -z: w = -z, so a vertex at z >= 0 is at or behind the eye.
        st.projection = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0, -1.0, 0.0, 0.0, -0.1, 0.0];
        let scissor = r.scissor_for(&st, true).unwrap();
        let whole = [scissor[0], scissor[1], scissor[0] + scissor[2], scissor[1] + scissor[3]];
        let mut seed = 0x2545_f491_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for case in 0..400 {
            let n = 1 + (next() % 24) as usize;
            let behind = case % 3 == 0;
            let vertices: Vec<CanonicalVertex> = (0..n)
                .map(|_| {
                    let f = |v: u32| (v % 2001).to_f32_lossy() / 1000.0 - 1.0;
                    let z = if behind && next() % 8 == 0 { 0.5 } else { -0.2 - f(next()).abs() * 4.0 };
                    vertex(f(next()) * 3.0, f(next()) * 3.0, z)
                })
                .collect();
            let past = case % 5 == 0;
            let names = n.trunc::<u32>() + u32::from(past) * 2;
            let ix: Vec<u32> = (0..3 * (1 + next() % 40)).map(|_| next() % names).collect();
            for prim in [gl::TRIANGLES, gl::TRIANGLE_STRIP, gl::LINES] {
                let got = r.draw_bounds(&st, prim, &vertices, Some(&ix), scissor);
                // An index past the vertices cannot be bounded.
                let want = if ix.iter().any(|&i| i as usize >= n) {
                    whole
                } else {
                    let listed: Vec<CanonicalVertex> = ix.iter().map(|&i| vertices[i as usize]).collect();
                    r.draw_bounds(&st, prim, &listed, None, scissor)
                };
                assert_eq!(got, want, "case {case}, prim {prim:#x}");
            }
        }
    }

    /// Behaviour: bounding an indexed draw keeps one bit per vertex as its scratch (which vertices
    /// were already projected and folded), not a projected point per vertex refilled for every
    /// draw. Why: the per-vertex scratch was resized and refilled for each draw of the frame, a
    /// visible share of the render thread's time; the bounds stay those of the vertices listed one
    /// per index (`indexed_bounds_match_the_vertices_listed_per_index`).
    #[test]
    fn indexed_bounds_keep_one_bit_per_vertex_of_scratch() {
        let r = renderer();
        let st = GlState::new(W, H);
        let scissor = r.scissor_for(&st, true).unwrap();
        let grid: Vec<CanonicalVertex> = (0..6400)
            .map(|i| vertex((i % 80).to_f32_lossy() / 80.0 - 0.5, (i / 80).to_f32_lossy() / 80.0 - 0.5, 0.0))
            .collect();
        let ix: Vec<u32> = (0..6399).flat_map(|i| [i, i + 1, 6399 - i]).collect();
        let listed: Vec<CanonicalVertex> = ix.iter().map(|&i| grid[i as usize]).collect();
        let b = r.draw_bounds(&st, gl::TRIANGLES, &grid, Some(&ix), scissor);
        assert_eq!(b, r.draw_bounds(&st, gl::TRIANGLES, &listed, None, scissor));
        let seen = r.dirty.seen.take();
        assert!(seen.len() <= 6400usize.div_ceil(64), "{} words of scratch for 6400 vertices", seen.len());
    }

    /// Behaviour: a draw recorded while neither the colour slot nor the depth buffer is tracked
    /// against the store projects none of its vertices; once they are tracked it is bounded
    /// again. Why: the bounds are only kept by a track with a source, so computing them for none
    /// is wasted render-thread time.
    #[test]
    fn a_draw_no_track_keeps_is_not_bounded() {
        let (mut r, _fbo, _) = tracked();
        let st = GlState::new(W, H);
        let tri = [vertex(-1.0, -1.0, 0.0), vertex(-0.8, -1.0, 0.0), vertex(-1.0, -0.8, 0.0)];
        assert_eq!(projections(|| r.record_draw(&st, gl::TRIANGLES, &tri, None)), 3, "tracked: bounded");
        let colour = r.dirty.slots.iter().position(|s| s.tex == r.color).expect("the slot is tracked");
        let src = r.dirty.slots[colour].src.take();
        let depth_src = r.dirty.depth.as_mut().and_then(|d| d.src.take());
        assert_eq!(projections(|| r.record_draw(&st, gl::TRIANGLES, &tri, None)), 0, "nothing keeps the bounds");
        r.dirty.slots[colour].src = src;
        assert_eq!(projections(|| r.record_draw(&st, gl::TRIANGLES, &tri, None)), 3, "the colour slot keeps them");
        r.dirty.slots[colour].src = None;
        r.dirty.depth.as_mut().expect("the depth buffer is tracked").src = depth_src;
        assert_eq!(projections(|| r.record_draw(&st, gl::TRIANGLES, &tri, None)), 3, "the depth buffer keeps them");
    }

    /// Behaviour: restoring the same tiles frame after frame writes the blit pass's rectangles
    /// once, and every restore still gives back the store's pixels. Why: the 48 bytes of
    /// rectangles are the same at every partial depth restore, and each queue write of them made
    /// a new staging buffer, a visible share of the restore's time.
    #[test]
    fn repeated_partial_restores_write_the_blit_rectangles_once() {
        let (mut r, fbo, reference) = tracked();
        let mut writes = 0;
        for frame in 0..4 {
            scribble(&mut r, TILE_A);
            restore(&mut r, fbo);
            let s = r.take_draw_stats();
            assert_eq!(s.partial_restores, 1, "frame {frame}");
            writes += s.fbo_uniform_writes;
            assert!(get(&mut r) == reference, "frame {frame}: ghost of the scribble");
        }
        assert_eq!(writes, 1, "the unchanged rectangles are written once");
    }

    /// Behaviour: two partial restores of different tiles in one frame, nothing read in between, restore both
    /// tiles, the blits' command buffers going to the queue together.
    /// Why: live command buffers wait to go to the queue together; each restore must still see the scribble
    /// drawn before it and nothing drawn after it.
    #[test]
    fn two_partial_restores_in_one_frame_restore_both_tiles() {
        let (mut r, fbo, reference) = tracked();
        scribble(&mut r, TILE_A);
        restore(&mut r, fbo);
        scribble(&mut r, TILE_B);
        restore(&mut r, fbo);
        let s = r.take_draw_stats();
        assert_eq!(s.partial_restores, 2, "two partial restores");
        assert!(s.gpu_submits < s.queue_submits, "the command buffers went out together: {s:?}");
        assert!(get(&mut r) == reference, "ghost of a scribble");
    }

    /// Behaviour: a recorded draw dirties its tiles, so the next restore takes it away.
    /// Why: ghosts (a car left behind) come from a drawn tile that the restore skipped.
    #[test]
    fn a_recorded_draw_is_restored_away() {
        let (mut r, fbo, reference) = tracked();
        let mut st = GlState::new(W, H);
        st.color_material = false;
        let v = |x: f32, y: f32| CanonicalVertex([x.to_bits(), y.to_bits(), 0f32.to_bits(), 0xff00_00ff, 0, 0, 0, 0]);
        r.record_draw(&st, gl::TRIANGLES, &[v(-1.0, -1.0), v(-0.8, -1.0), v(-1.0, -0.8)], None);
        r.submit();
        assert!(get(&mut r) != reference, "the draw reached the target");
        let _ = r.take_draw_stats();
        restore(&mut r, fbo);
        let s = r.take_draw_stats();
        assert_eq!(s.partial_restores, 1);
        assert!(s.restored_tiles >= 2 && s.restored_tiles <= 4, "{}", s.restored_tiles);
        assert!(get(&mut r) == reference, "ghost of the draw");
    }

    /// One frame of the ping-pong loop: restore, scribble, hand the picture out.
    fn frame(r: &mut Renderer, fbo: u32, area: Option<[i32; 4]>) -> DrawStats {
        restore(r, fbo);
        let restored = r.take_draw_stats();
        if let Some(a) = area {
            scribble(r, a);
        }
        let _ = r.submitted_target();
        let _ = r.take_draw_stats();
        restored
    }

    /// Behaviour: staging the batch writes through the reused chunks gives the same pixels as
    /// queue writes, and once warm no further chunk is made.
    /// Why: a new staging buffer per write cost an allocation in every frame.
    #[test]
    fn staged_uploads_draw_the_same_and_reuse_their_chunks() {
        let v = |x: f32, y: f32, c: u32| CanonicalVertex([x.to_bits(), y.to_bits(), 0f32.to_bits(), c, 0, 0, 0, 0]);
        let draw = |r: &mut Renderer, step: u16| {
            let mut st = GlState::new(W, H);
            st.color_material = false;
            scribble(r, [0, 0, W, H]);
            let x = f32::from(step % 8) / 8.0 - 1.0;
            let tri = [v(x, -1.0, 0xff00_ff00), v(x + 0.5, -1.0, 0xffff_0000), v(x, 1.0, 0xff00_00ff)];
            r.record_draw(&st, gl::TRIANGLES, &tri, Some(&[0, 1, 2]));
            r.submit();
        };
        let (mut staged, mut queued) = (renderer(), renderer());
        queued.staged_uploads = false;
        for step in 0..8 {
            draw(&mut staged, step);
            draw(&mut queued, step);
            assert!(get(&mut staged) == get(&mut queued), "frame {step}");
        }
        let mut free_after = |frames: u16| {
            for step in 0..frames {
                draw(&mut staged, step);
                // The frame's submission point (live command buffers wait for it), then the GPU done with it.
                staged.flush_pending();
                let _ = staged.device.poll(wgpu::PollType::wait_indefinitely());
            }
            staged.belt.recall();
            format!("{:?}", staged.belt).split("free_chunks: ").nth(1).expect("the belt lists its chunks").to_owned()
        };
        let warm = free_after(4);
        assert!(!warm.starts_with('0'), "the belt is in use: {warm}");
        assert_eq!(free_after(32), warm, "no chunk was added in steady state");
    }

    /// Behaviour: every ping-pong slot restores the tiles drawn into it, not another slot's; after
    /// a new save each slot (and the depth buffer) restores whole once, then tiles again.
    /// Why: a slot returning after two other frames holds its own old drawing, not theirs.
    #[test]
    fn ping_pong_slots_track_their_own_tiles() {
        let mut r = renderer();
        r.set_ping_pong(true);
        let (fbo, _) = r.create_framebuffer(W, H).unwrap();
        fill(&mut r, 0);
        let reference = get(&mut r);
        save(&mut r, fbo);
        let _ = r.take_draw_stats();
        // Three fresh slots: slot 0 gets tile A, slot 1 tile B, slot 2 nothing.
        frame(&mut r, fbo, Some(TILE_A));
        frame(&mut r, fbo, Some(TILE_B));
        frame(&mut r, fbo, None);
        // Slot 0 again: only tile A of colour (tile B of depth was restored by slot 2's frame).
        restore(&mut r, fbo);
        let s = r.take_draw_stats();
        assert_eq!((s.partial_restores, s.restored_tiles), (1, 1));
        assert!(get(&mut r) == reference, "slot 0 kept tile A or got tile B's");
        let _ = r.submitted_target();
        // A new save: every slot is out of date once.
        save(&mut r, fbo);
        let generation = r.dirty.generation;
        for _ in 0..3 {
            let i = r.dirty_cur().expect("tracked slot");
            assert_ne!(r.dirty.slots[i].src.as_ref().map(|s| s.1), Some(generation));
            restore(&mut r, fbo);
            let i = r.dirty_cur().unwrap();
            assert_eq!(r.dirty.slots[i].src.as_ref().map(|s| s.1), Some(generation));
            assert!(get(&mut r) == reference);
            scribble(&mut r, TILE_A);
            let _ = r.submitted_target();
            let _ = r.take_draw_stats();
        }
        // Back to tiles on every slot.
        for _ in 0..3 {
            restore(&mut r, fbo);
            let s = r.take_draw_stats();
            assert_eq!(s.partial_restores, 1);
            assert!(get(&mut r) == reference);
            scribble(&mut r, TILE_B);
            let _ = r.submitted_target();
            let _ = r.take_draw_stats();
        }
    }
}

#[cfg(test)]
mod reinit_tests {
    use super::Renderer;

    /// Behaviour: a renderer made anew after a device loss keeps the render thread's settings.
    /// Why: without in-stream texture frees VRAM grows every frame, and with fewer slots the late hand-over tears.
    #[test]
    fn reinit_keeps_ping_pong_and_dead_in_stream() {
        let mut r = Renderer::new_headless(64, 48).expect("a wgpu adapter");
        r.dead_in_stream = true;
        r.set_ping_pong(true);
        r.set_ping_pong_slots(4);
        assert!(r.reinit());
        assert!(r.dead_in_stream);
        assert!(r.ping_pong_enabled());
        assert_eq!(r.pp.slots, 4);
    }

    #[test]
    fn target_size_never_passes_the_device_limit() {
        let mut r = Renderer::new_headless(64, 48).expect("a wgpu adapter");
        let max = r.device.limits().max_texture_dimension_2d;
        r.width = u32::MAX;
        r.scale = 4;
        assert_eq!(r.target_size(), (max, 48 * 4));
    }

    #[test]
    fn scissor_never_passes_the_target() {
        let mut r = Renderer::new_headless(64, 48).expect("a wgpu adapter");
        let max = r.device.limits().max_texture_dimension_2d;
        r.width = max;
        r.scale = 4;
        let st = crate::wgpu_driver::gl_state::GlState::new(r.width.cast_signed(), r.height.cast_signed());
        let sc = r.scissor_for(&st, false).expect("a full-window scissor");
        let (tw, th) = r.target_size();
        assert!(sc[0] + sc[2] <= tw && sc[1] + sc[3] <= th, "{sc:?} past {tw}x{th}");
        assert_eq!((sc[2], sc[3]), (tw, th));
    }
}

#[cfg(test)]
mod gpu_timer_tests {
    use super::{Renderer, latest_gpu_pass_ms, publish_gpu_pass_ms, set_gpu_timing_wanted, timestamp_ms};

    /// Behaviour: a published GPU pass time is what the readout reads (a missing one keeps the last); with the
    /// readout asking for it, a live renderer that hands out its frames publishes its own pass time without anyone
    /// calling `last_gpu_pass_ms`. Why: port-only; the advanced readout shows the GPU's frame time, read on the
    /// present thread while the renderer lives on the game thread.
    #[test]
    fn the_gpu_pass_time_reaches_the_readout() {
        use super::super::mac_device::RenderSink;
        let _live = framework::clock::deterministic_on_this_thread(false);
        publish_gpu_pass_ms(Some(2.5));
        assert_eq!(latest_gpu_pass_ms(), Some(2.5));
        publish_gpu_pass_ms(None);
        assert_eq!(latest_gpu_pass_ms(), Some(2.5), "no new time keeps the last");
        publish_gpu_pass_ms(Some(0.75));
        assert_eq!(latest_gpu_pass_ms(), Some(0.75));
        let Some(mut r) = Renderer::new_headless(8, 8) else { return };
        if !r.gpu_timing_supported() {
            return;
        }
        // A time no 8x8 clear takes: only a pass read back after it replaces it.
        let sentinel = 1.0e6;
        publish_gpu_pass_ms(Some(sentinel));
        set_gpu_timing_wanted(true);
        let mut seen = None;
        for _ in 0..50 {
            RenderSink::clear(&mut r, &super::GlState::new(8, 8), Some([1.0, 0.0, 0.0, 1.0]), None);
            let _ = r.submitted_target();
            let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
            seen = latest_gpu_pass_ms().filter(|ms| *ms < sentinel);
            if seen.is_some() {
                break;
            }
        }
        set_gpu_timing_wanted(false);
        assert!(seen.is_some(), "the renderer published its pass time");
    }

    /// Behaviour: timestamp ticks become milliseconds through the queue's period; an unwritten or wrapped pair and
    /// an unusable period give nothing. Why: port-only; the GPU timer reports real time or none.
    #[test]
    fn ticks_become_milliseconds_or_nothing() {
        assert_eq!(timestamp_ms(1_000, 1_000 + 2_000_000, 1.0), Some(2.0));
        assert_eq!(timestamp_ms(0, 1_000_000, 40.0), Some(40.0));
        assert_eq!(timestamp_ms(5, 5, 1.0), None);
        assert_eq!(timestamp_ms(9, 5, 1.0), None);
        for period in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(timestamp_ms(0, 10, period), None, "{period}");
        }
    }

    /// Behaviour: a device without timestamp queries has no timer and reports no time; one with them reports none
    /// before a pass was timed. Why: port-only; adapters without the feature must degrade cleanly.
    #[test]
    fn timer_degrades_to_none() {
        let Some(mut r) = Renderer::new_headless(8, 8) else { return };
        assert_eq!(r.gpu_timing_supported(), r.device.features().contains(wgpu::Features::TIMESTAMP_QUERY));
        assert_eq!(r.last_gpu_pass_ms(), None);
        if !r.gpu_timing_supported() {
            r.submit();
            assert_eq!(r.last_gpu_pass_ms(), None);
        }
    }
}

#[cfg(test)]
mod batch_budget_tests {
    //! Exists only in Avenue: a batch never asks the device for a buffer larger than it holds. A
    //! city of 1024 x 1024 cells streams more than 1 GiB of vertices into the 4096 draws of one
    //! batch, and the vertex buffer's power-of-two growth then asked wgpu for 2 GiB (the device holds
    //! 256 MiB), which panicked the render thread on entering the city.
    use super::*;
    use crate::wgpu_driver::gl_pixels::gl as px;

    const MIB: u64 = 1 << 20;
    /// Vertices in one full ring of the primitive manager: the most one recorded draw carries.
    const RING: usize = 32768;

    /// Behaviour: a buffer grows by doubling to a power of two, but never past the device's
    /// largest buffer while the need fits in it; the 4-byte rounding of the limit is kept.
    /// Why: doubling a 256 MiB buffer for a 300 MiB need on a 384 MiB device asked for 512 MiB.
    #[test]
    fn growth_never_doubles_past_the_device_limit() {
        assert_eq!(grow_size(100, 0, 256 * MIB), 4096);
        assert_eq!(grow_size(5000, 4096, 256 * MIB), 8192);
        // The original growth wherever it stays within the device.
        assert_eq!(grow_size(130 * MIB, 128 * MIB, 256 * MIB), 256 * MIB);
        assert_eq!(grow_size(300 * MIB, 256 * MIB, 1024 * MIB), 512 * MIB);
        // Clamped to a device limit that is not a power of two.
        assert_eq!(grow_size(300 * MIB, 256 * MIB, 384 * MIB), 384 * MIB);
        assert_eq!(grow_size(384 * MIB, 256 * MIB, 384 * MIB), 384 * MIB);
        assert_eq!(grow_size(1_000_000, 0, 1_000_003), 1_000_000);
        // A need past the device stays past it: the batch budget is what keeps needs below.
        assert_eq!(grow_size(1100 * RING as u64 * BATCH_VERTEX_BYTES, 0, 256 * MIB), 2048 * MIB);
    }

    /// Behaviour: a draw that would take the batch's vertices or indices past the limit overflows
    /// it; a batch of a 256-cell city's terrain rows never does, while 1100 ring-sized draws of a
    /// 1024-cell city did, needing the 2 GiB vertex buffer the GPU run failed on. Split by the budget,
    /// no batch of them needs a buffer past the device.
    /// Why: `MAX_BATCH` bounds draws (4096), not bytes, and one draw carries up to 1 MiB.
    #[test]
    fn the_byte_budget_keeps_every_batch_within_the_device() {
        let limit = 256 * MIB;
        let at_limit = (limit / BATCH_VERTEX_BYTES) as usize;
        assert!(!batch_would_overflow(at_limit - 10, 0, 10, 0, limit));
        assert!(batch_would_overflow(at_limit - 10, 0, 11, 0, limit));
        let index_limit = (limit / BATCH_INDEX_BYTES) as usize;
        assert!(!batch_would_overflow(0, index_limit - 30, 0, 30, limit));
        assert!(batch_would_overflow(0, index_limit - 30, 0, 31, limit));

        // A 256-cell city: 4096 draws of one row pair (2 x 257 vertices, 3 indices per vertex).
        let row = 2 * 257;
        assert!(!batch_would_overflow((MAX_BATCH - 1) * row, (MAX_BATCH - 1) * row * 3, row, row * 3, limit));

        // A 1024-cell city: 1100 merged ring-sized draws of terrain rows in one frame.
        let draws = 1100;
        assert!(draws < MAX_BATCH);
        let unsplit = (draws * RING) as u64 * BATCH_VERTEX_BYTES;
        assert_eq!(grow_size(unsplit, 0, limit), 2048 * MIB, "the 2 GiB of the GPU run");
        let (mut verts, mut indices, mut batches, mut largest) = (0usize, 0usize, 1, 0u64);
        for _ in 0..draws {
            if verts > 0 && batch_would_overflow(verts, indices, RING, RING * 3, limit) {
                batches += 1;
                verts = 0;
                indices = 0;
            }
            verts += RING;
            indices += RING * 3;
            largest = largest.max(grow_size(verts as u64 * BATCH_VERTEX_BYTES, 0, limit));
        }
        assert!(largest <= limit, "{largest}");
        assert_eq!(batches, draws.div_ceil(at_limit / RING));
    }

    const W: i32 = 64;
    const H: i32 = 48;
    const BANDS: u16 = 24;
    const BAND_TRIANGLES: u16 = 200;

    /// The vertices of band `b`: a row of thin triangles across the target, one colour per band.
    fn band(b: u16) -> Vec<CanonicalVertex> {
        let colour = 0xff00_0000 | u32::from(b) * 0x0a_0503;
        let v = |x: f32, y: f32| CanonicalVertex([x.to_bits(), y.to_bits(), 0f32.to_bits(), colour, 0, 0, 0, 0]);
        let (h, w) = (2.0 / f32::from(BANDS), 2.0 / f32::from(BAND_TRIANGLES));
        let y0 = -1.0 + f32::from(b) * h;
        (0..BAND_TRIANGLES)
            .flat_map(|i| {
                let x0 = -1.0 + f32::from(i) * w;
                [v(x0, y0), v(x0 + w, y0), v(x0, y0 + h)]
            })
            .collect()
    }

    /// Draws every band into a renderer whose batch byte limit is `limit` (the device's when
    /// None): the picture, the counters and the size of the batch vertex buffer.
    fn draw_bands(limit: Option<u64>) -> (Vec<u8>, DrawStats, u64) {
        let mut r = Renderer::new_headless(W as u32, H as u32).expect("a wgpu adapter");
        if let Some(l) = limit {
            r.batch_byte_limit = l;
        }
        let mut st = GlState::new(W, H);
        st.color_material = false;
        for b in 0..BANDS {
            r.record_draw(&st, gl::TRIANGLES, &band(b), None);
        }
        r.submit();
        let stats = r.take_draw_stats();
        let vb = r.vb.as_ref().map_or(0, |g| g.size);
        let mut color = vec![0u8; (W * H * 4) as usize];
        RenderSink::read_pixels(&mut r, 0, 0, W, H, px::RGBA, px::UNSIGNED_BYTE, &mut color, W as usize * 4);
        (color, stats, vb)
    }

    /// Behaviour: draws that would take a batch past its byte limit are drawn in several batches
    /// whose vertex buffer stays within the limit, giving the same picture as one batch; under the
    /// device's own limit the same draws stay one batch.
    /// Why: the budget only splits batches that would otherwise ask for a buffer the device lacks.
    #[test]
    fn a_batch_past_its_byte_limit_is_drawn_in_parts_with_the_same_picture() {
        let limit = 64 * 1024;
        let (whole, whole_stats, whole_vb) = draw_bands(None);
        let (parts, parts_stats, parts_vb) = draw_bands(Some(limit));
        assert_eq!(whole_stats.submits, 1);
        assert_eq!(whole_stats.byte_budget_submits, 0);
        assert!(whole_vb > limit, "{whole_vb}");
        // 600 vertices (19 200 bytes) per band: three bands fill a 64 KiB batch.
        assert_eq!(parts_stats.byte_budget_submits, u64::from(BANDS / 3 - 1));
        assert_eq!(parts_stats.submits, u64::from(BANDS / 3));
        assert!(parts_vb <= limit, "{parts_vb}");
        assert_eq!(parts_stats.recorded_draws, whole_stats.recorded_draws);
        assert!(parts == whole, "the split batches drew another picture");
        assert!(whole.chunks(4).any(|p| p[..3] != [0, 0, 0]), "the bands reached the target");
    }
}
