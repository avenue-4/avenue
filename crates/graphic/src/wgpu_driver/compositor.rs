//! Presentation plumbing below the game's interfaces: the front end's frame on the GPU.
//! The 3D and the GUI are drawn into one back buffer: the 3D first, then the view's child windows over it. This module draws the GUI on the software screen and the 3D with the wgpu driver. Previously the driver's frame was read back to the CPU every frame, composited into the software screen under the 3D view, and the whole screen re-uploaded (3-15 ms a frame on an M1 Max for about 1.5 ms of GPU work). Now:
//! - one wgpu device ([`SharedGpu`]) serves both the driver and the window's presenter;
//! - after the 3D view's renderer has drawn, its target is copied on the GPU into the compositor's pending 3D layer ([`Compositor::stage_3d`]), and the screen under the view becomes a hole (alpha 0), since the software screen is the UI layer;
//! - at the end of the frame the screen's changed tiles are uploaded into the UI layer, a premultiplied BGRA texture, and the pending 3D becomes current ([`Compositor::commit`]);
//! - the presenter draws `ui.rgb + 3d.rgb * (1 - ui.a)` into the window ([`Compositor::render`]).
//!   Where the GUI is opaque or absent the result matches the old CPU composite bit for bit; where it blends over the 3D the blend is the premultiplied "over" rule on the GPU (within a rounding step of the old integer blend), and at a render scale above 1 the translucent GUI shows the high-resolution 3D under it. The game never reads the composite: its readbacks (glReadPixels, the backing store, the 3D in window previews) go to the driver as before.
//!   The game thread writes (stage, commit) and the main thread renders, each under the one lock, so a present sees all of a frame's uploads or none (wgpu runs a queue's work in submission order and flushes pending writes at the next submit, whoever makes it).
//!   The lock is never held across `queue.submit`: each submission takes the submission gate before it lets the lock go, so the submissions reach the queue in the order their work was recorded under the lock, and a game-thread commit never waits for the present thread's submit. In live play (never in a deterministic run) a commit's UI upload is not submitted alone: it travels in the next submission the compositor makes (the present's, ahead of the composite), so a game frame costs one queue submission.

use framework::cast::*;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// The instance, adapter, device and queue the driver and the presenter share.
#[derive(Clone)]
pub struct SharedGpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl SharedGpu {
    /// A device for the driver's needs (`Renderer::device_descriptor`) from an adapter that can
    /// present to `surface` (any adapter without one).
    pub fn new(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Option<SharedGpu> {
        let adapter = pollster::block_on(
            instance
                .request_adapter(&wgpu::RequestAdapterOptions { compatible_surface: surface, ..Default::default() }),
        )
        .ok()?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&super::render::Renderer::device_descriptor(&adapter))).ok()?;
        Some(SharedGpu { instance, adapter, device, queue })
    }

    /// Without a window (tests). Every call in a process shares one instance: the driver's slot registry
    /// recognises textures by their id, which is only unique within one instance (as in the game, which has one).
    pub fn headless() -> Option<SharedGpu> {
        static INSTANCE: std::sync::OnceLock<wgpu::Instance> = std::sync::OnceLock::new();
        let instance = INSTANCE
            .get_or_init(|| wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env()));
        SharedGpu::new(instance.clone(), None)
    }
}

/// The UI layer's texel format: the X8R8G8B8 screen's bytes in memory (B, G, R, A), uploaded
/// as they are.
pub const UI_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
/// The 3D layer's format: the driver's colour target's.
pub const D3_FORMAT: wgpu::TextureFormat = super::render::COLOR_FORMAT;

/// A rectangle of the UI layer in its pixels: x, y, width, height.
pub type TileRect = [u32; 4];

/// One frame's UI layer, as the game thread hands it to [`Compositor::commit`]: the screen's
/// bytes (rows of `stride` bytes, B G R A per pixel, premultiplied), its size and the
/// rectangles that changed (all of it when the layer's size changed).
pub struct UiFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub bytes: &'a [u8],
    pub dirty: &'a [TileRect],
}

/// The optional HUD layer's texel format: R, G, B, A in memory, premultiplied.
pub const HUD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The optional HUD layer, as the game thread hands it to [`Compositor::set_hud`]: rows of `width * 4` bytes
/// (R G B A per pixel, premultiplied) and the rectangle that changed since the last call (None: all of it).
pub struct HudFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
    pub dirty: Option<TileRect>,
}

/// What the frames cost, since the last [`Compositor::take_stats`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub commits: u64,
    pub renders: u64,
    pub stages: u64,
    /// Stages that showed the driver's slot as is (no full-screen copy).
    pub shared_stages: u64,
    pub ui_bytes: u64,
    pub ui_rects: u64,
    /// UI staging buffers created (0 in steady state: commits reuse the pool's buffers).
    pub staging_allocs: u64,
    /// Queue submissions: 3D stage copies, UI uploads and composites (one per presented frame, with what the
    /// window draws over it).
    pub submits: u64,
}

/// A staging buffer's mapping, set by its `map_async` callback.
const STAGING_PENDING: u8 = 0;
const STAGING_READY: u8 = 1;
const STAGING_FAILED: u8 = 2;
/// The smallest staging buffer made (a few dirty tiles of a frame fit).
const STAGING_MIN: u64 = 1 << 20;
/// The most live UI uploads that wait for the next submission ([`Compositor::commit`]); one more is submitted at
/// once with them, so a window that presents nothing for a while never piles up staging buffers.
const MAX_DEFERRED: usize = 4;

/// Port (speed): one `MAP_WRITE | COPY_SRC` buffer of the UI staging pool. After a commit's
/// copies are submitted it is mapped again (`map_async`); once the GPU is done with it the
/// callback marks it ready and a later commit writes into it, so steady-state frames create no
/// buffer. wgpu runs the callbacks at the next `submit` or `poll` on the device.
struct StagingBuf {
    buffer: wgpu::Buffer,
    size: u64,
    state: Arc<AtomicU8>,
}

impl StagingBuf {
    fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }
}

/// Maps a staging buffer again for a later commit, once the copies reading it were submitted.
fn remap(buffer: &wgpu::Buffer, state: Arc<AtomicU8>) {
    state.store(STAGING_PENDING, Ordering::Release);
    buffer.slice(..).map_async(wgpu::MapMode::Write, move |r| {
        let v = if r.is_ok() { STAGING_READY } else { STAGING_FAILED };
        state.store(v, Ordering::Release);
    });
}

/// The pool's buffer to stage `total` bytes in: a mapped one large enough, or a new one (counted
/// in `stats.staging_allocs`). Failed buffers and mapped ones too small are dropped on the way, so
/// the pool holds at most the buffers in flight plus one.
fn take_staging(pool: &mut Vec<StagingBuf>, device: &wgpu::Device, total: u64, stats: &mut Stats) -> StagingBuf {
    take_staging_by(pool, device, total, stats, StagingBuf::state)
}

/// [`take_staging`] with the state read through `state`. Each buffer's state is read once: the
/// `map_async` callback flips a buffer from pending to ready on whichever thread polls the device,
/// so a buffer seen pending by a size check and ready by a later pick could be a small one handed
/// out for a larger upload (`slice(..total)` then panics: "slice offset 0 size N is out of range").
fn take_staging_by(
    pool: &mut Vec<StagingBuf>,
    device: &wgpu::Device,
    total: u64,
    stats: &mut Stats,
    state: impl Fn(&StagingBuf) -> u8,
) -> StagingBuf {
    let mut i = 0;
    while i < pool.len() {
        match state(&pool[i]) {
            STAGING_READY if pool[i].size >= total => return pool.swap_remove(i),
            STAGING_READY | STAGING_FAILED => drop(pool.swap_remove(i)),
            _ => i += 1,
        }
    }
    let size = total.max(STAGING_MIN).next_power_of_two();
    stats.staging_allocs += 1;
    StagingBuf {
        buffer: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui staging"),
            size,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        }),
        size,
        state: Arc::new(AtomicU8::new(STAGING_READY)),
    }
}

struct Layer {
    /// Whether the texture belongs to the driver (a ping-pong slot shown as is): never a copy target.
    external: bool,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

/// The optional HUD layer between the 3D and the UI layer, with the pipeline that draws the three. It exists only
/// while a HUD is set ([`Compositor::set_hud`]); without it the composite runs the two-layer pipeline alone.
struct Hud {
    layer: Layer,
    layout: wgpu::BindGroupLayout,
    shader: wgpu::ShaderModule,
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    bind: Option<wgpu::BindGroup>,
}

struct State {
    device: wgpu::Device,
    queue: wgpu::Queue,
    ui: Option<Layer>,
    d3: Option<Layer>,
    pending: Option<Layer>,
    pending_fresh: bool,
    show_3d: bool,
    black: Layer,
    layout: wgpu::BindGroupLayout,
    shader: wgpu::ShaderModule,
    uniform: wgpu::Buffer,
    /// Bilinear sampler for layers the target is no integer multiple of (`SHADER`'s `layer_px`).
    sampler: wgpu::Sampler,
    pipelines: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    bind: Option<wgpu::BindGroup>,
    seq: u64,
    shown: u64,
    /// [`Compositor::wake`] was called and no [`Compositor::wait_committed`] returned since.
    woken: bool,
    stats: Stats,
    /// The UI staging pool (`StagingBuf`).
    staging: Vec<StagingBuf>,
    /// Live UI uploads not submitted yet: they go out ahead of the next submission ([`Compositor::commit`]).
    deferred: Vec<wgpu::CommandBuffer>,
    /// The staging buffers those uploads read, mapped again once they are submitted.
    remaps: Vec<(wgpu::Buffer, Arc<AtomicU8>)>,
    hud: Option<Hud>,
    /// The HUD is drawn over the UI layer instead of under it ([`Compositor::set_hud_over_ui`]).
    hud_over: bool,
    /// Built-in sharpening of the 3D layer inside the composite pass (0 = off), see [`Compositor::set_cas_strength`].
    cas: f32,
}

/// See the module doc. `Send + Sync`: shared by the game thread, the main thread and the present thread.
pub struct Compositor {
    state: Mutex<State>,
    /// Held from the moment a submission's work is recorded (with the lock) until its `queue.submit` returned
    /// (without the lock): submissions keep the order of their recording, and the lock is free while one submits.
    gate: Mutex<()>,
    shown: Condvar,
    /// Notified at each commit and [`Compositor::wake`]: the present thread waits on it.
    committed: Condvar,
}

/// A sharpening strength as the shader reads it: finite, within `0.0..=1.0`.
fn clean_cas(strength: f32) -> f32 {
    if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.0 }
}

const SHADER: &str = r"
struct P { size: vec2<f32>, show_3d: u32, hud_over: u32, cas: f32, origin: vec2<f32> };
@group(0) @binding(0) var ui: texture_2d<f32>;
@group(0) @binding(1) var d3: texture_2d<f32>;
@group(0) @binding(2) var<uniform> p: P;
@group(0) @binding(3) var smp: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var c = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    return vec4<f32>(c[i], 0.0, 1.0);
}
// The texel of a layer of size `n` under the target pixel at `pos` (nearest: an integer scale
// repeats each texel), `pixel * n / size` in integers: a float divide may be a reciprocal
// multiply on the GPU (DX12, Vulkan), which can put 28.0 / 28.0 just under 1.0 and pick the
// texel before. The same integer rule as `composite_cpu`.
fn texel(pos: vec2<f32>, n: vec2<u32>) -> vec2<i32> {
    let s = max(vec2<u32>(p.size), vec2<u32>(1u));
    let t = vec2<u32>(floor(pos)) * n / s;
    return vec2<i32>(min(t, n - vec2<u32>(1u)));
}
// Whether the target is the layer at 1:1 or an exact integer multiple or divisor of it on both
// axes (the explicit logical-size readback of a 2x layer keeps reading one texel of each block).
fn integral(n: vec2<u32>) -> bool {
    let s = max(vec2<u32>(p.size), vec2<u32>(1u));
    let up = all(s >= n) && all(s % n == vec2<u32>(0u));
    let down = all(n >= s) && all(n % s == vec2<u32>(0u));
    return up || down;
}
// A layer's colour under `pos`: exact texels at 1:1 and integer scales (each texel repeated, the
// UI's text stays pixel-sharp on a Retina window), bilinear in between (a window size that is no
// multiple of the layer: windowed resizes, custom resolutions, fractional scale factors).
fn layer_px(t: texture_2d<f32>, pos: vec2<f32>) -> vec4<f32> {
    let n = textureDimensions(t);
    if integral(n) {
        return textureLoad(t, texel(pos, n), 0);
    }
    return textureSampleLevel(t, smp, pos / p.size, 0.0);
}
// The 3D layer's colour under `pos`. With `p.cas > 0` it is sharpened by contrast adaptive sharpening on the
// cross of four neighbours (one target pixel apart), the same filter as the driver's built-in post preset: the
// weight shrinks where the local range already reaches 0 or 1, so edges gain contrast without clipping.
fn d3_px(pos: vec2<f32>) -> vec3<f32> {
    let c = layer_px(d3, pos).rgb;
    let strength = clamp(p.cas, 0.0, 1.0);
    if strength <= 0.0 {
        return c;
    }
    let n = layer_px(d3, pos + vec2<f32>(0.0, -1.0)).rgb;
    let w = layer_px(d3, pos + vec2<f32>(-1.0, 0.0)).rgb;
    let e = layer_px(d3, pos + vec2<f32>(1.0, 0.0)).rgb;
    let s = layer_px(d3, pos + vec2<f32>(0.0, 1.0)).rgb;
    let lo = min(c, min(min(n, w), min(e, s)));
    let hi = max(c, max(max(n, w), max(e, s)));
    let amp = sqrt(clamp(min(lo, vec3<f32>(1.0) - hi) / max(hi, vec3<f32>(1.0e-5)), vec3<f32>(0.0), vec3<f32>(1.0)));
    let k = -amp / mix(8.0, 5.0, strength);
    let sharp = (c + (n + w + e + s) * k) / (vec3<f32>(1.0) + 4.0 * k);
    return clamp(sharp, vec3<f32>(0.0), vec3<f32>(1.0));
}
// The 8-bit value of a texel channel (exact: an 8-bit texel reads as value / 255).
fn byte(x: f32) -> u32 {
    return u32(round(clamp(x, 0.0, 1.0) * 255.0));
}
// Exact texels (1:1 and integer scales) blend in integers on 0..255, the same rule as
// `composite_cpu`: `ui + round(d3 * (255 - ui.a) / 255)`, clamped to 255. The result is written
// as `n / 255`, which every backend stores as `n`; a float blend can land a hair from a rounding
// boundary (134.502), and DX12 and Vulkan may store such a value as the byte below. The bilinear
// path blends the filtered values in floats.
// `pos` is the target pixel; `q` the same pixel in the viewport the layers fill (`p.origin` its top left corner).
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pos.xy - p.origin;
    let u = layer_px(ui, q);
    var d = vec3<f32>(0.0);
    var exact = integral(textureDimensions(ui));
    if p.show_3d != 0u {
        d = d3_px(q);
        exact = exact && integral(textureDimensions(d3));
    }
    if exact {
        let a = byte(u.a);
        let c = vec3<u32>(byte(u.r), byte(u.g), byte(u.b));
        let under = vec3<u32>(byte(d.r), byte(d.g), byte(d.b));
        let n = min(c + (under * (255u - a) + vec3<u32>(127u)) / 255u, vec3<u32>(255u));
        return vec4<f32>(vec3<f32>(n) / 255.0, 1.0);
    }
    return vec4<f32>(u.rgb + d * (1.0 - u.a), 1.0);
}
";

/// The three-layer composite's fragment stage: the HUD between the 3D and the UI layer, each premultiplied "over"
/// the one below; or, with `hud_over` ([`Compositor::set_hud_over_ui`]), the HUD over the UI layer. It replaces
/// `fs` of [`SHADER`] and adds the HUD texture's binding.
const HUD_FS: &str = r"
@group(0) @binding(4) var hud: texture_2d<f32>;
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = pos.xy - p.origin;
    let u = layer_px(ui, q);
    let h = layer_px(hud, q);
    var d = vec3<f32>(0.0);
    if p.show_3d != 0u {
        d = d3_px(q);
    }
    if p.hud_over != 0u {
        return vec4<f32>(h.rgb + (u.rgb + d * (1.0 - u.a)) * (1.0 - h.a), 1.0);
    }
    return vec4<f32>(u.rgb + (h.rgb + d * (1.0 - h.a)) * (1.0 - u.a), 1.0);
}
";

fn layer(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    extra: wgpu::TextureUsages,
) -> Layer {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC
            | extra,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Layer { external: false, texture, view, width: width.max(1), height: height.max(1) }
}

/// The composite's bind group layout: the UI and 3D textures, the uniform, the sampler, and with `hud` the HUD
/// texture at binding 4.
fn bind_layout(device: &wgpu::Device, hud: bool) -> wgpu::BindGroupLayout {
    let tex = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let mut entries = vec![
        tex(0),
        tex(1),
        wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ];
    if hud {
        entries.push(tex(4));
    }
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("compositor"), entries: &entries })
}

fn composite_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("compositor"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("compositor"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

impl State {
    fn new(device: wgpu::Device, queue: wgpu::Queue) -> State {
        let layout = bind_layout(&device, false);
        // The non-integer scale's filter (`layer_px` in SHADER): bilinear, clamped at the edges.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("compositor"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("compositor"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("compositor"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let black = layer(&device, "no 3d", D3_FORMAT, 1, 1, wgpu::TextureUsages::empty());
        queue.write_texture(
            black.texture.as_image_copy(),
            &[0, 0, 0, 255],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: None },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        // A transparent 1x1 UI until the first commit: the 3D (or black) shows.
        State {
            device,
            queue,
            ui: None,
            d3: None,
            pending: None,
            pending_fresh: false,
            show_3d: false,
            black,
            layout,
            shader,
            uniform,
            sampler,
            pipelines: Vec::new(),
            bind: None,
            seq: 0,
            shown: 0,
            woken: false,
            stats: Stats::default(),
            staging: Vec::new(),
            deferred: Vec::new(),
            remaps: Vec::new(),
            hud: None,
            hud_over: false,
            cas: 0.0,
        }
    }

    fn pipeline(&mut self, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        if let Some((_, p)) = self.pipelines.iter().find(|(f, _)| *f == format) {
            return p.clone();
        }
        let p = composite_pipeline(&self.device, &self.layout, &self.shader, format);
        self.pipelines.push((format, p.clone()));
        p
    }

    fn ui_layer(&mut self) -> &Layer {
        if self.ui.is_none() {
            let l = layer(&self.device, "ui layer", UI_FORMAT, 1, 1, wgpu::TextureUsages::empty());
            self.queue.write_texture(
                l.texture.as_image_copy(),
                &[0, 0, 0, 0],
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: None },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
            self.ui = Some(l);
            self.bind = None;
        }
        self.ui.as_ref().unwrap()
    }

    fn bind_group(&mut self) -> wgpu::BindGroup {
        if let Some(b) = &self.bind {
            return b.clone();
        }
        self.ui_layer();
        let ui = &self.ui.as_ref().unwrap().view;
        let d3 = self.d3.as_ref().map_or(&self.black.view, |l| &l.view);
        let b = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("compositor"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(ui) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(d3) },
                wgpu::BindGroupEntry { binding: 2, resource: self.uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        self.bind = Some(b.clone());
        // The HUD's bind group names the same layers.
        if let Some(hud) = &mut self.hud {
            hud.bind = None;
        }
        b
    }

    /// The three-layer pipeline and bind group, when a HUD is set. Call after [`State::bind_group`], which drops
    /// the HUD's bind group whenever a layer it names was replaced.
    fn hud_pass(&mut self, format: wgpu::TextureFormat) -> Option<(wgpu::RenderPipeline, wgpu::BindGroup)> {
        let ui = self.ui.as_ref()?.view.clone();
        let d3 = self.d3.as_ref().map_or(&self.black.view, |l| &l.view).clone();
        let hud = self.hud.as_mut()?;
        let pipeline = match hud.pipelines.iter().find(|(f, _)| *f == format) {
            Some((_, p)) => p.clone(),
            None => {
                let p = composite_pipeline(&self.device, &hud.layout, &hud.shader, format);
                hud.pipelines.push((format, p.clone()));
                p
            }
        };
        let bind = hud.bind.get_or_insert_with(|| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("compositor hud"),
                layout: &hud.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&ui) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&d3) },
                    wgpu::BindGroupEntry { binding: 2, resource: self.uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&hud.layer.view) },
                ],
            })
        });
        Some((pipeline, bind.clone()))
    }
}

impl Compositor {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Compositor {
        Compositor {
            state: Mutex::new(State::new(device, queue)),
            gate: Mutex::new(()),
            shown: Condvar::new(),
            committed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The submission gate; taken while the lock is held, so the lock is always taken first.
    fn gate(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The deferred UI uploads, then `last`, handed to the queue in one submission (nothing when there is neither);
    /// their staging buffers are mapped again after it. The gate is taken before the lock `s` is let go, so no
    /// later recording overtakes this one, and the lock is free while the queue takes the work.
    fn submit_after(&self, mut s: MutexGuard<'_, State>, last: Option<wgpu::CommandBuffer>) {
        if s.deferred.is_empty() && last.is_none() {
            return;
        }
        let gate = self.gate();
        let mut cmds = std::mem::take(&mut s.deferred);
        cmds.extend(last);
        let remaps = std::mem::take(&mut s.remaps);
        let queue = s.queue.clone();
        s.stats.submits += 1;
        drop(s);
        queue.submit(cmds);
        for (buffer, state) in remaps {
            remap(&buffer, state);
        }
        drop(gate);
    }

    /// The device the layers live on (the presenter configures its surface with it).
    pub fn device(&self) -> (wgpu::Device, wgpu::Queue) {
        let s = self.lock();
        (s.device.clone(), s.queue.clone())
    }

    /// The driver made a new device (after a loss): the layers are made again on it, starting
    /// empty. Nothing for the same device.
    pub fn set_device(&self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let mut s = self.lock();
        if s.device == *device {
            return;
        }
        let (seq, shown, woken) = (s.seq, s.shown, s.woken);
        *s = State::new(device.clone(), queue.clone());
        s.seq = seq;
        s.shown = shown;
        s.woken = woken;
    }

    /// The game thread, right after the 3D view's renderer drew: `target` (the driver's colour
    /// target, submitted on this device) copied on the GPU into the pending 3D layer, which
    /// becomes the one shown at the next [`Compositor::commit`].
    pub fn stage_3d(&self, target: &wgpu::Texture) {
        let mut s = self.lock();
        let (w, h) = (target.width(), target.height());
        if super::render::is_ping_pong_slot(target) {
            // The driver draws the next frame in its other slot, so this one is shown as it is.
            // Not while it is the layer on show: the driver would be drawing into it.
            if s.d3.as_ref().is_none_or(|l| l.texture != *target) {
                let view = target.create_view(&wgpu::TextureViewDescriptor::default());
                s.pending = Some(Layer { external: true, texture: target.clone(), view, width: w, height: h });
                s.pending_fresh = true;
                s.stats.stages += 1;
                s.stats.shared_stages += 1;
                return;
            }
            // The showing layer was handed out again (no frame was drawn): nothing new to show.
            return;
        }
        if s.pending.as_ref().is_none_or(|l| l.external || (l.width, l.height) != (w, h)) {
            s.pending = Some(layer(&s.device, "3d layer", D3_FORMAT, w, h, wgpu::TextureUsages::empty()));
        }
        let mut enc = s.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("stage 3d") });
        enc.copy_texture_to_texture(
            target.as_image_copy(),
            s.pending.as_ref().unwrap().texture.as_image_copy(),
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        s.pending_fresh = true;
        s.stats.stages += 1;
        // The copy goes out now, behind the frame's draws and ahead of the next frame's (the deferred UI uploads
        // with it).
        self.submit_after(s, Some(enc.finish()));
    }

    /// The game thread, at the end of a frame: the UI layer's changed rectangles uploaded (the
    /// whole layer when its size changed), the staged 3D made current, `show_3d` (false: the
    /// 3D layer is black, e.g. no city view) recorded. Returns the frame's number.
    pub fn commit(&self, ui: Option<&UiFrame<'_>>, show_3d: bool) -> u64 {
        let mut s = self.lock();
        if let Some(f) = ui {
            let fresh = s.ui.as_ref().is_none_or(|l| (l.width, l.height) != (f.width, f.height));
            if fresh {
                s.ui = Some(layer(&s.device, "ui layer", UI_FORMAT, f.width, f.height, wgpu::TextureUsages::empty()));
                s.bind = None;
            }
            let full = [[0, 0, f.width, f.height]];
            let rects: &[TileRect] = if fresh { &full } else { f.dirty };
            let tex = s.ui.as_ref().unwrap().texture.clone();
            let mut bytes = 0u64;
            // Port (speed): below the driver line. One staging buffer holds every dirty rect of the
            // frame (rows padded to wgpu's 256-byte copy pitch) and one encoder copies each rect,
            // instead of one `write_texture` (its own staging allocation) per rect. The buffer comes
            // from a recycled pool (`take_staging`), not a new allocation per commit. Same texels.
            let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let valid = |r: &&TileRect| {
                let [x, y, w, h] = **r;
                !(w == 0 || h == 0 || x + w > f.width || y + h > f.height)
            };
            let pitch = |w: u32| (u64::from(w) * 4).div_ceil(align) * align;
            let total: u64 = rects.iter().filter(valid).map(|r| pitch(r[2]) * u64::from(r[3])).sum();
            if total > 0 {
                let st = &mut *s;
                let staging_buf = take_staging(&mut st.staging, &st.device, total, &mut st.stats);
                let staging = &staging_buf.buffer;
                let mut copies: Vec<(u64, TileRect)> = Vec::with_capacity(rects.len());
                {
                    let mut view =
                        staging.slice(..total).get_mapped_range_mut().expect("staging buffers are taken mapped");
                    let mut at = 0u64;
                    for r in rects.iter().filter(valid) {
                        let [x, y, w, h] = *r;
                        let row = w as usize * 4;
                        let p = pitch(w);
                        for j in 0..u64::from(h) {
                            let src = (u64::from(y) + j) * u64::from(f.stride) + u64::from(x) * 4;
                            let dst = at + j * p;
                            view.slice(dst.wrap::<usize>()..dst.wrap::<usize>() + row)
                                .copy_from_slice(&f.bytes[src.wrap::<usize>()..src.wrap::<usize>() + row]);
                        }
                        copies.push((at, *r));
                        at += p * u64::from(h);
                        bytes += u64::from(w) * u64::from(h) * 4;
                    }
                }
                staging.unmap();
                let mut enc =
                    s.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ui upload") });
                for (offset, [x, y, w, h]) in copies {
                    enc.copy_buffer_to_texture(
                        wgpu::TexelCopyBufferInfo {
                            buffer: staging,
                            layout: wgpu::TexelCopyBufferLayout {
                                offset,
                                bytes_per_row: Some(pitch(w).trunc::<u32>()),
                                rows_per_image: Some(h),
                            },
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: &tex,
                            mip_level: 0,
                            origin: wgpu::Origin3d { x, y, z: 0 },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    );
                }
                // Live play: the upload waits for the next submission (the present's, ahead of its composite), up to
                // `MAX_DEFERRED` of them. A deterministic run submits it at once, as the original's frame did.
                staging_buf.state.store(STAGING_PENDING, Ordering::Release);
                s.remaps.push((staging_buf.buffer.clone(), Arc::clone(&staging_buf.state)));
                s.staging.push(staging_buf);
                s.deferred.push(enc.finish());
            }
            s.stats.ui_bytes += bytes;
            s.stats.ui_rects += rects.len() as u64;
        }
        if s.pending_fresh {
            // The staged copy becomes current; the old current is staged into next time.
            let st = &mut *s;
            std::mem::swap(&mut st.d3, &mut st.pending);
            st.pending_fresh = false;
            st.bind = None;
        }
        s.show_3d = show_3d;
        s.seq += 1;
        s.stats.commits += 1;
        let seq = s.seq;
        if framework::clock::deterministic() || s.deferred.len() > MAX_DEFERRED {
            self.submit_after(s, None);
        } else {
            drop(s);
        }
        self.committed.notify_all();
        seq
    }

    /// The game thread, before [`Compositor::commit`]: the optional HUD layer, drawn between the 3D and the UI
    /// layer (the UI's windows stay above it, the 3D shows where it is transparent). `Some` uploads the changed
    /// rectangle (the whole layer when its size changed); `None` removes the layer, its texture and its pipeline,
    /// and the composite is the two-layer one again.
    pub fn set_hud(&self, frame: Option<&HudFrame<'_>>) {
        let mut s = self.lock();
        let Some(f) = frame else {
            s.hud = None;
            return;
        };
        if f.width == 0 || f.height == 0 || f.rgba.len() < f.width as usize * f.height as usize * 4 {
            return;
        }
        let fresh = s.hud.as_ref().is_none_or(|h| (h.layer.width, h.layer.height) != (f.width, f.height));
        if fresh {
            let l = layer(&s.device, "hud layer", HUD_FORMAT, f.width, f.height, wgpu::TextureUsages::empty());
            match &mut s.hud {
                Some(h) => {
                    h.layer = l;
                    h.bind = None;
                }
                None => {
                    let common = SHADER.split("@fragment").next().unwrap_or(SHADER);
                    let shader = s.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("compositor hud"),
                        source: wgpu::ShaderSource::Wgsl(format!("{common}{HUD_FS}").into()),
                    });
                    let layout = bind_layout(&s.device, true);
                    s.hud = Some(Hud { layer: l, layout, shader, pipelines: Vec::new(), bind: None });
                }
            }
        }
        let [x, y, w, h] = match f.dirty {
            Some(r) if !fresh => r,
            _ => [0, 0, f.width, f.height],
        };
        if w == 0 || h == 0 || x + w > f.width || y + h > f.height {
            return;
        }
        let Some(hud) = &s.hud else { return };
        s.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &hud.layer.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            f.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: (u64::from(y) * u64::from(f.width) + u64::from(x)) * 4,
                bytes_per_row: Some(f.width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }

    /// Where the HUD layer goes: over the UI layer (`true`) or between the 3D and the UI layer (`false`, the
    /// default). A screen with no 3D view is the UI layer alone, opaque, so a HUD over it must be drawn on top;
    /// over the 3D view the UI's windows stay above the HUD.
    pub fn set_hud_over_ui(&self, over: bool) {
        self.lock().hud_over = over;
    }

    /// Whether a HUD layer is set.
    /// Sets the built-in contrast adaptive sharpening of the 3D layer, applied inside the composite pass
    /// (`strength` is clamped to `0.0..=1.0`; 0 is off and non-finite counts as 0). It replaces a separate
    /// full-screen post pass: the driver's target is read as it is, so the ping-pong slots need no stage copy.
    pub fn set_cas_strength(&self, strength: f32) {
        self.lock().cas = clean_cas(strength);
    }

    /// The sharpening strength last set ([`Compositor::set_cas_strength`]).
    pub fn cas_strength(&self) -> f32 {
        self.lock().cas
    }

    pub fn has_hud(&self) -> bool {
        self.lock().hud.is_some()
    }

    /// The main thread: the composite of the last commit drawn into `view` (a `format` target
    /// of `width`×`height` pixels), submitted. The caller presents.
    pub fn render(&self, view: &wgpu::TextureView, format: wgpu::TextureFormat, width: u32, height: u32) {
        self.render_with(view, format, width, height, |_| {});
    }

    /// [`Compositor::render`] with `over` encoding the caller's own passes over `view` (the frame-rate readout)
    /// into the same command encoder after the composite: one command buffer and one queue submission for the
    /// window's whole frame. `over` runs after the compositor's lock was let go (a commit may land meanwhile; its GPU
    /// work goes after this frame's), holding the submission gate: it must not call the compositor.
    pub fn render_with(
        &self,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        over: impl FnOnce(&mut wgpu::CommandEncoder),
    ) {
        self.render_in(view, format, (width, height), [0, 0, width, height], over);
    }

    /// [`Compositor::render_with`] into `viewport` (`x, y, width, height` pixels of the `target`-sized `view`): the
    /// layers fill the viewport, and the rest of the target is cleared to black (the bars of a screen shown at its
    /// own aspect). A viewport off the target is the whole target.
    ///
    /// The frame is recorded under the lock, which is let go before the submission (the gate keeps the order), so a
    /// game-thread stage or commit never waits for this thread's `queue.submit`. The deferred UI uploads go out in
    /// the same submission, ahead of the composite. The frame shown is the last commit when the recording began.
    pub fn render_in(
        &self,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        target: (u32, u32),
        viewport: [u32; 4],
        over: impl FnOnce(&mut wgpu::CommandEncoder),
    ) {
        let mut s = self.lock();
        let pipeline = s.pipeline(format);
        let bind = s.bind_group();
        let (pipeline, bind) = s.hud_pass(format).unwrap_or((pipeline, bind));
        let [x, y, w, h] = fit_viewport(viewport, target);
        let mut u = [0u8; 32];
        u[0..4].copy_from_slice(&(w.to_f32_lossy()).to_le_bytes());
        u[4..8].copy_from_slice(&(h.to_f32_lossy()).to_le_bytes());
        u[8..12].copy_from_slice(&u32::from(s.show_3d && s.d3.is_some()).to_le_bytes());
        u[12..16].copy_from_slice(&u32::from(s.hud_over && s.hud.is_some()).to_le_bytes());
        u[16..20].copy_from_slice(&s.cas.to_le_bytes());
        u[24..28].copy_from_slice(&(x.to_f32_lossy()).to_le_bytes());
        u[28..32].copy_from_slice(&(y.to_f32_lossy()).to_le_bytes());
        let mut enc = s.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("composite") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_viewport(x.to_f32_lossy(), y.to_f32_lossy(), w.to_f32_lossy(), h.to_f32_lossy(), 0.0, 1.0);
            pass.set_scissor_rect(x, y, w, h);
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        let seq = s.seq;
        let gate = self.gate();
        let mut cmds = std::mem::take(&mut s.deferred);
        let remaps = std::mem::take(&mut s.remaps);
        let (queue, uniform) = (s.queue.clone(), s.uniform.clone());
        s.stats.submits += 1;
        s.stats.renders += 1;
        drop(s);
        // Under the gate: no other submission's uniform write can land between this one and its submission.
        queue.write_buffer(&uniform, 0, &u);
        over(&mut enc);
        cmds.push(enc.finish());
        queue.submit(cmds);
        for (buffer, state) in remaps {
            remap(&buffer, state);
        }
        drop(gate);
        let mut s = self.lock();
        s.shown = s.shown.max(seq);
        drop(s);
        self.shown.notify_all();
    }

    /// Marks the last commit as taken without drawing it (the window cannot present: minimized,
    /// occluded), so a game thread pacing on [`Compositor::wait_shown`] goes on.
    pub fn skip(&self) {
        let mut s = self.lock();
        s.shown = s.seq;
        // The UI uploads the skipped frames deferred still go out (their staging buffers return to the pool).
        self.submit_after(s, None);
        self.shown.notify_all();
    }

    /// The game thread's frame pacing: waits until frame `seq - behind` was rendered (or
    /// skipped), at most `timeout`. True when it was.
    pub fn wait_shown(&self, seq: u64, behind: u64, timeout: Duration) -> bool {
        let s = self.lock();
        let want = seq.saturating_sub(behind);
        let (s, r) = self
            .shown
            .wait_timeout_while(s, timeout, |s| s.shown < want)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(s);
        !r.timed_out()
    }

    /// The present thread: waits until a frame after `after` was committed, [`Compositor::wake`] was called, or
    /// `timeout` passed, whichever comes first. Returns the last commit's number (`after` or less when it woke for
    /// another reason). A wake that came while nobody waited ends the next wait at once, so none is lost.
    pub fn wait_committed(&self, after: u64, timeout: Duration) -> u64 {
        let s = self.lock();
        let (mut s, _) = self
            .committed
            .wait_timeout_while(s, timeout, |s| s.seq <= after && !s.woken)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.woken = false;
        s.seq
    }

    /// Ends the present thread's [`Compositor::wait_committed`] without a commit (a redraw asked for, a stop).
    pub fn wake(&self) {
        self.lock().woken = true;
        self.committed.notify_all();
    }

    /// The number of the last frame rendered or skipped.
    pub fn shown_seq(&self) -> u64 {
        self.lock().shown
    }

    /// The composite of the last commit at `width`×`height`, read back (RGBA8, rows top to
    /// bottom): an explicit readback for screenshots and tests, never in the frame path.
    pub fn read_composite(&self, width: u32, height: u32) -> Vec<u8> {
        let (device, queue) = self.device();
        let target = layer(
            &device,
            "composite readback",
            wgpu::TextureFormat::Rgba8Unorm,
            width,
            height,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        // `render` would mark the frame shown; the readback does not.
        {
            let mut s = self.lock();
            let shown = s.shown;
            drop(s);
            self.render(&target.view, wgpu::TextureFormat::Rgba8Unorm, width, height);
            s = self.lock();
            s.shown = shown;
            s.stats.renders -= 1;
            s.stats.submits = s.stats.submits.saturating_sub(1);
        }
        read_texture(&device, &queue, &target.texture, width, height)
    }

    /// The counters since the last call.
    pub fn take_stats(&self) -> Stats {
        std::mem::take(&mut self.lock().stats)
    }
}

/// `viewport` (`x, y, width, height`) held inside a `target`-sized texture, at least one pixel; the whole target
/// when it lies outside it.
fn fit_viewport([x, y, w, h]: [u32; 4], (tw, th): (u32, u32)) -> [u32; 4] {
    let (tw, th) = (tw.max(1), th.max(1));
    if x >= tw || y >= th || w == 0 || h == 0 {
        return [0, 0, tw, th];
    }
    [x, y, w.min(tw - x), h.min(th - y)]
}

/// RGBA8 rows of an `Rgba8Unorm`/`Bgra8Unorm` texture (as stored), top to bottom.
pub fn read_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let row = (width * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(height) },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let Ok(data) = buf.slice(..).get_mapped_range() else { return vec![0; (width * height * 4) as usize] };
    (0..height as usize).flat_map(|y| data[y * row as usize..y * row as usize + width as usize * 4].to_vec()).collect()
}

/// The composite on the CPU, as the shader computes it at 1:1 and integer scales (the shader's
/// bilinear path for other sizes is not modelled here): per channel, in integers on 0..255,
/// `ui + round(d3 * (255 - ui.a) / 255)` clamped to 255 (the exact value of the premultiplied
/// "over" rule rounded to 8 bits; the quotient is never a tie): the UI layer `ui` (B G R A rows of `ui_w`×`ui_h`, premultiplied) over
/// `d3` (RGBA8 of `d3_w`×`d3_h`, or black), at `w`×`h`. RGBA8 out, alpha 255. For screenshots
/// of frames composed on the GPU (with an explicit 3D readback) and for the tests.
#[allow(clippy::too_many_arguments)]
pub fn composite_cpu(ui: &[u8], ui_w: u32, ui_h: u32, d3: Option<(&[u8], u32, u32)>, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    let tex =
        |p: u32, n: u32, t: u32| ((u64::from(p) * u64::from(n)) / u64::from(t)).min(u64::from(n) - 1).wrap::<usize>();
    for y in 0..h {
        for x in 0..w {
            let ui_i = (tex(y, ui_h, h) * ui_w as usize + tex(x, ui_w, w)) * 4;
            let (b, g, r, a) = (ui[ui_i], ui[ui_i + 1], ui[ui_i + 2], ui[ui_i + 3]);
            let d = d3.map_or([0u8; 3], |(px, dw, dh)| {
                let i = (tex(y, dh, h) * dw as usize + tex(x, dw, w)) * 4;
                [px[i], px[i + 1], px[i + 2]]
            });
            let inv = 255 - u32::from(a);
            let o = ((y * w + x) * 4) as usize;
            for (k, c) in [r, g, b].into_iter().enumerate() {
                let v = u32::from(c) + (u32::from(d[k]) * inv + 127) / 255;
                out[o + k] = u8::try_from(v).unwrap_or(u8::MAX);
            }
            out[o + 3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit_ui(comp: &Compositor, bgra: &[u8], w: u32, h: u32) {
        comp.commit(Some(&UiFrame { width: w, height: h, stride: w * 4, bytes: bgra, dirty: &[[0, 0, w, h]] }), false);
    }

    fn show_3d(comp: &Compositor) {
        let holes = [0u8; 16];
        comp.commit(Some(&UiFrame { width: 2, height: 2, stride: 8, bytes: &holes, dirty: &[[0, 0, 2, 2]] }), true);
    }

    fn paint(r: &mut super::super::render::Renderer, color: [f32; 4]) {
        use super::super::mac_device::RenderSink;
        RenderSink::clear(r, &super::super::gl_state::GlState::new(2, 2), Some(color), None);
    }

    /// Behaviour: a staging buffer smaller than the upload is never handed out, even when its mapping lands (its
    /// `map_async` callback, run by whichever thread polls the device) between two looks at its state.
    /// Why: the pool was filtered by size and then searched for a ready buffer, reading each state twice; a small
    /// buffer still pending at the filter and ready at the search was taken for a full-window upload, and
    /// `slice(..total)` panicked ("slice offset 0 size 5206016 is out of range for buffer of size 1048576").
    #[test]
    fn a_staging_buffer_that_becomes_ready_mid_pick_is_still_sized() {
        let Some(g) = SharedGpu::headless() else { return };
        let mut stats = Stats::default();
        let small = take_staging(&mut Vec::new(), &g.device, 1, &mut stats);
        assert_eq!(small.size, STAGING_MIN);
        small.buffer.unmap();
        small.state.store(STAGING_PENDING, Ordering::Release);
        let mut pool = vec![small];
        // The callback lands right after the first read: pending, then ready on every later read.
        let reads = std::cell::Cell::new(0u32);
        let state = |b: &StagingBuf| {
            reads.set(reads.get() + 1);
            if reads.get() == 1 { b.state() } else { STAGING_READY }
        };
        let total = 5_206_016;
        let got = take_staging_by(&mut pool, &g.device, total, &mut stats, state);
        assert!(got.size >= total, "a {}-byte buffer for a {total}-byte upload", got.size);
        assert_eq!(stats.staging_allocs, 2, "the small buffer is not reused for the large upload");
        assert_eq!(pool.len(), 1, "the in-flight buffer stays in the pool");
        // Its mapped range covers the whole upload.
        drop(got.buffer.slice(..total).get_mapped_range_mut());
    }

    /// The window's frame is one command buffer and one queue submission: `render_with` encodes the composite and
    /// then the caller's passes over it (the frame-rate readout) into the same encoder, and submits once. The
    /// caller's pass runs after the composite: its clear is what the window shows.
    #[test]
    fn render_with_encodes_the_callers_passes_after_the_composite_in_one_submission() {
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        let (w, h) = (4u32, 2u32);
        // An opaque blue UI layer (BGRA).
        commit_ui(&comp, &[255, 0, 0, 255].repeat((w * h) as usize), w, h);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = layer(&g.device, "render_with test", format, w, h, wgpu::TextureUsages::RENDER_ATTACHMENT);
        assert!(comp.read_composite(w, h).chunks(4).all(|p| p[2] > 200 && p[0] < 50), "the composite is blue");
        let before = comp.take_stats();
        assert_eq!(before.renders, 0, "a readback is not a render");
        let mut calls = 0;
        comp.render_with(&target.view, format, w, h, |enc| {
            calls += 1;
            drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("over"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::RED), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            }));
        });
        assert_eq!(calls, 1);
        let stats = comp.take_stats();
        assert_eq!((stats.renders, stats.submits), (1, 1), "one render, one submission");
        assert_eq!(comp.shown_seq(), 1, "the commit is shown");
        let px = read_texture(&g.device, &g.queue, &target.texture, w, h);
        assert!(px.chunks(4).all(|p| p[0] > 200 && p[2] < 50), "the caller's pass is over the composite: {px:?}");
    }

    /// Behaviour: in live play a commit's UI upload is not submitted on its own; it travels in the next present's
    /// one submission, ahead of the composite, so a game frame costs one queue submission. A deterministic run
    /// keeps submitting the upload at its commit. Either way the window shows the committed UI.
    /// Why: two submissions per frame (stage, upload) plus the present's own serialised the game thread behind the
    /// present thread inside wgpu's queue.
    #[test]
    fn live_commits_travel_in_the_present_submission() {
        let Some(g) = SharedGpu::headless() else { return };
        let (w, h) = (4u32, 2u32);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let blue = [255, 0, 0, 255].repeat((w * h) as usize);
        for deterministic in [false, true] {
            let _mode = framework::clock::deterministic_on_this_thread(deterministic);
            let comp = Compositor::new(g.device.clone(), g.queue.clone());
            let target = layer(&g.device, "live submit test", format, w, h, wgpu::TextureUsages::RENDER_ATTACHMENT);
            commit_ui(&comp, &blue, w, h);
            let after_commit = comp.take_stats().submits;
            comp.render(&target.view, format, w, h);
            let after_render = comp.take_stats().submits;
            if deterministic {
                assert_eq!((after_commit, after_render), (1, 1), "deterministic: the upload is submitted at once");
            } else {
                assert_eq!((after_commit, after_render), (0, 1), "live: the upload rides the present's submission");
            }
            let px = read_texture(&g.device, &g.queue, &target.texture, w, h);
            assert!(px.chunks(4).all(|p| p[2] > 200 && p[0] < 50), "{deterministic}: the window shows the UI: {px:?}");
        }
    }

    /// Behaviour: while the present thread submits its frame (`render_with`'s `over` runs there, after the encode),
    /// the game thread's commit does not wait for it; the present marks shown the frame it drew, not the commit that
    /// landed meanwhile, which the next present draws.
    /// Why: the compositor's lock held across `queue.submit` made every game-thread stage and commit wait for the
    /// present thread's submission.
    #[test]
    fn a_commit_does_not_wait_for_the_present_submission() {
        use std::sync::Arc;
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        let (w, h) = (2u32, 2u32);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = layer(&g.device, "lock test", format, w, h, wgpu::TextureUsages::RENDER_ATTACHMENT);
        assert_eq!(comp.commit(None, false), 1);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut game = None;
        comp.render_with(&target.view, format, w, h, |_| {
            let (c, tx) = (Arc::clone(&comp), tx.clone());
            game = Some(std::thread::spawn(move || {
                let _ = tx.send(c.commit(None, false));
            }));
            let landed = rx.recv_timeout(Duration::from_secs(2));
            assert_eq!(landed, Ok(2), "the commit landed while the present submitted");
        });
        game.unwrap().join().unwrap();
        assert_eq!(comp.shown_seq(), 1, "the present showed the frame it drew");
        assert_eq!(comp.wait_committed(1, Duration::ZERO), 2, "the later commit waits for the next present");
    }

    /// Behaviour: `render_in` draws the composite into its viewport only (a 2x2 UI at 2x into the middle 4x4 of an
    /// 8x4 target) and clears the bars beside it to black; the whole-target viewport is `render`'s frame.
    /// Why: a 4:3 screen on a 16:10 surface is shown at its own aspect (pillarboxed), not stretched.
    #[test]
    fn render_in_draws_into_its_viewport_and_clears_the_bars() {
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        // UI (B G R A): red, green / blue, white.
        let ui = [0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255];
        commit_ui(&comp, &ui, 2, 2);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = layer(&g.device, "viewport test", format, 8, 4, wgpu::TextureUsages::RENDER_ATTACHMENT);
        comp.render_in(&target.view, format, (8, 4), [2, 0, 4, 4], |_| {});
        let px = read_texture(&g.device, &g.queue, &target.texture, 8, 4);
        let at = |x: usize, y: usize| [px[(y * 8 + x) * 4], px[(y * 8 + x) * 4 + 1], px[(y * 8 + x) * 4 + 2]];
        for y in 0..4 {
            for x in [0, 1, 6, 7] {
                assert_eq!(at(x, y), [0, 0, 0], "({x}, {y}) is a black bar");
            }
        }
        assert_eq!(at(2, 0), [255, 0, 0]);
        assert_eq!(at(3, 1), [255, 0, 0]);
        assert_eq!(at(4, 0), [0, 255, 0]);
        assert_eq!(at(5, 1), [0, 255, 0]);
        assert_eq!(at(2, 2), [0, 0, 255]);
        assert_eq!(at(5, 3), [255, 255, 255]);
        comp.render_in(&target.view, format, (8, 4), [0, 0, 8, 4], |_| {});
        let whole = read_texture(&g.device, &g.queue, &target.texture, 8, 4);
        comp.render(&target.view, format, 8, 4);
        assert_eq!(read_texture(&g.device, &g.queue, &target.texture, 8, 4), whole);
    }

    /// The zero-copy hand-over: the compositor shows the driver's slot as it is (no full-screen
    /// copy), the driver draws the next frame in another slot so the picture on show does not
    /// change until that frame is staged and committed, and an idle frame hands out the same slot.
    #[test]
    fn ping_pong_shows_the_finished_slot_without_a_copy() {
        use super::super::render::{Renderer, is_ping_pong_slot};
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        let mut r = Renderer::new_shared(&g, 2, 2);
        r.set_ping_pong(true);
        paint(&mut r, [1.0, 0.0, 0.0, 1.0]);
        let (a, _, _) = r.submitted_target().unwrap();
        assert!(is_ping_pong_slot(&a));
        comp.stage_3d(&a);
        show_3d(&comp);
        let red = comp.read_composite(2, 2);
        assert!(red.chunks(4).all(|p| p[0] > 200 && p[1] < 50 && p[2] < 50), "{red:?}");

        // The next frame is drawn and submitted, but not shown yet: the picture on show is the old one.
        paint(&mut r, [0.0, 1.0, 0.0, 1.0]);
        r.submit();
        assert_eq!(comp.read_composite(2, 2), red, "the slot on show is not drawn into");

        let (b, _, _) = r.submitted_target().unwrap();
        assert!(b != a, "the next frame is another slot");
        comp.stage_3d(&b);
        show_3d(&comp);
        let green = comp.read_composite(2, 2);
        assert!(green.chunks(4).all(|p| p[1] > 200 && p[0] < 50 && p[2] < 50), "{green:?}");

        // An idle frame (nothing drawn) hands out the slot that is on show: nothing to copy or stage.
        let (c, _, _) = r.submitted_target().unwrap();
        assert!(c == b);
        comp.stage_3d(&c);
        show_3d(&comp);
        assert_eq!(comp.read_composite(2, 2), green);
        let stats = comp.take_stats();
        assert_eq!(stats.shared_stages, 2, "the idle frame staged nothing");
        let (flips, ..) = r.ping_pong_counts();
        assert_eq!(flips, 2);
    }

    /// The built-in sharpening inside the composite pass: off (0), the 3D layer shows as drawn; on, a dark pixel
    /// next to a bright edge gets darker, a flat area stays as it is, and strengths outside `0.0..=1.0` or not
    /// finite are cleaned.
    #[test]
    fn the_cas_strength_sharpens_the_3d_layer_in_the_composite() {
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        let tex = g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test 3d"),
            size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: D3_FORMAT,
            usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        // Columns 0..2 are dark grey, columns 2..4 light grey: a vertical edge between x = 1 and x = 2.
        let px: Vec<u8> =
            (0..16).flat_map(|i| if i % 4 < 2 { [64, 64, 64, 255] } else { [191, 191, 191, 255] }).collect();
        g.queue.write_texture(
            tex.as_image_copy(),
            &px,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(16), rows_per_image: None },
            wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
        );
        comp.stage_3d(&tex);
        let holes = [0u8; 64];
        comp.commit(Some(&UiFrame { width: 4, height: 4, stride: 16, bytes: &holes, dirty: &[[0, 0, 4, 4]] }), true);
        let at = |img: &[u8], x: usize, y: usize| img[(y * 4 + x) * 4];

        let plain = comp.read_composite(4, 4);
        assert_eq!(at(&plain, 1, 1), 64);
        assert_eq!(at(&plain, 2, 1), 191);

        comp.set_cas_strength(1.0);
        assert_eq!(comp.cas_strength(), 1.0);
        let sharp = comp.read_composite(4, 4);
        assert!(at(&sharp, 1, 1) < 64, "the dark side of the edge gets darker: {}", at(&sharp, 1, 1));
        assert!(at(&sharp, 2, 1) > 191, "the light side gets lighter: {}", at(&sharp, 2, 1));
        assert_eq!(at(&sharp, 1, 1), at(&sharp, 1, 2), "interior rows of the edge agree");

        comp.set_cas_strength(f32::NAN);
        assert_eq!(comp.cas_strength(), 0.0);
        assert_eq!(comp.read_composite(4, 4), plain, "a non-finite strength is off");
        comp.set_cas_strength(7.0);
        assert_eq!(comp.cas_strength(), 1.0);
        comp.set_cas_strength(0.0);
        assert_eq!(comp.read_composite(4, 4), plain);
    }

    /// A resize drops both slots: the old textures stop being slots, the new frame is drawn at the
    /// new size, and the hand-over starts over (no copy from a slot of the old size).
    #[test]
    fn a_resize_recreates_the_slots() {
        use super::super::mac_device::RenderSink;
        use super::super::render::{Renderer, is_ping_pong_slot};
        let Some(g) = SharedGpu::headless() else { return };
        let mut r = Renderer::new_shared(&g, 2, 2);
        r.set_ping_pong(true);
        paint(&mut r, [1.0, 0.0, 0.0, 1.0]);
        let (a, _, _) = r.submitted_target().unwrap();
        paint(&mut r, [0.0, 1.0, 0.0, 1.0]);
        let (b, _, _) = r.submitted_target().unwrap();
        assert!(is_ping_pong_slot(&a) && is_ping_pong_slot(&b));
        RenderSink::resize(&mut r, 4, 4);
        assert!(!is_ping_pong_slot(&a) && !is_ping_pong_slot(&b), "old slots are forgotten");
        paint(&mut r, [0.0, 0.0, 1.0, 1.0]);
        let (c, _, _) = r.submitted_target().unwrap();
        assert_eq!((c.width(), c.height()), (4, 4));
        assert!(is_ping_pong_slot(&c));
        let (flips, syncs, _) = r.ping_pong_counts();
        assert_eq!(flips, 3);
        assert_eq!(syncs, 1, "only the second frame needed a catch-up copy (the clear's first touch of a stale slot)");
    }

    /// Two headless GPUs in one process are one instance, so a texture of the second never has the id of a slot of
    /// the first (ids repeat between instances, and a repeat made foreign textures look like slots).
    #[test]
    fn headless_gpus_do_not_share_texture_ids_with_slots() {
        use super::super::render::{Renderer, is_ping_pong_slot};
        let (Some(g1), Some(g2)) = (SharedGpu::headless(), SharedGpu::headless()) else { return };
        let mut r = Renderer::new_shared(&g1, 2, 2);
        r.set_ping_pong(true);
        paint(&mut r, [1.0, 0.0, 0.0, 1.0]);
        let (a, _, _) = r.submitted_target().unwrap();
        assert!(is_ping_pong_slot(&a));
        let desc = wgpu::TextureDescriptor {
            label: Some("probe"),
            size: wgpu::Extent3d { width: 2, height: 2, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: D3_FORMAT,
            usage: wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        };
        let probes: Vec<wgpu::Texture> = (0..300).map(|_| g2.device.create_texture(&desc)).collect();
        let hits = probes.iter().filter(|t| is_ping_pong_slot(t)).count();
        assert_eq!(hits, 0, "textures of an unrelated renderer are not slots");
    }

    /// A slot that is not the driver's (any other texture, e.g. the post chain's output) is still
    /// copied into the compositor's own layer, which the driver's slots are never written through.
    #[test]
    fn foreign_targets_are_still_copied() {
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        let mut r = super::super::render::Renderer::new_shared(&g, 2, 2);
        r.set_ping_pong(false);
        paint(&mut r, [1.0, 0.0, 0.0, 1.0]);
        let (t, _, _) = r.submitted_target().unwrap();
        comp.stage_3d(&t);
        assert_eq!(comp.take_stats().shared_stages, 0);
    }

    /// The optional HUD layer sits between the 3D and the UI layer: where the UI is a hole the HUD shows (its
    /// translucent pixels over the 3D, here black), where the UI is opaque it covers the HUD, and a partial upload
    /// changes only its rectangle. Removing the layer gives back, byte for byte, the frame a compositor that never
    /// had a HUD shows, which is what keeps the classic frame path unchanged when no HUD is in use.
    #[test]
    fn the_hud_layer_composites_between_3d_and_ui() {
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        // UI: three holes and one opaque blue pixel (B G R A).
        let ui = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 255];
        commit_ui(&comp, &ui, 2, 2);
        let plain = comp.read_composite(2, 2);
        assert_eq!(plain, [0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 255, 255]);

        // HUD: opaque red, half white (premultiplied), transparent, opaque green (under the UI's blue).
        let mut hud = vec![255, 0, 0, 255, 128, 128, 128, 128, 0, 0, 0, 0, 0, 255, 0, 255];
        comp.set_hud(Some(&HudFrame { width: 2, height: 2, rgba: &hud, dirty: None }));
        assert!(comp.has_hud());
        let shown = comp.read_composite(2, 2);
        assert_eq!(shown, [255, 0, 0, 255, 128, 128, 128, 255, 0, 0, 0, 255, 0, 0, 255, 255]);

        // Only the dirty rectangle is uploaded: the first pixel's change is outside it.
        hud[0..4].copy_from_slice(&[0, 0, 0, 0]);
        hud[8..12].copy_from_slice(&[0, 255, 0, 255]);
        comp.set_hud(Some(&HudFrame { width: 2, height: 2, rgba: &hud, dirty: Some([0, 1, 1, 1]) }));
        let shown = comp.read_composite(2, 2);
        assert_eq!(shown, [255, 0, 0, 255, 128, 128, 128, 255, 0, 255, 0, 255, 0, 0, 255, 255]);

        comp.set_hud(None);
        assert!(!comp.has_hud());
        assert_eq!(comp.read_composite(2, 2), plain);
    }

    /// A screen with no 3D view (the region) is the UI layer alone, opaque: there the HUD is drawn over the UI
    /// layer instead of under it, so its opaque pixels cover the UI and its transparent ones show it. Putting it
    /// back under the UI gives the frame of the first order again.
    #[test]
    fn the_hud_layer_can_be_drawn_over_the_ui() {
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        // UI: opaque blue everywhere (B G R A).
        let ui = [255, 0, 0, 255].repeat(4);
        commit_ui(&comp, &ui, 2, 2);
        // HUD: opaque red, half white (premultiplied), transparent, opaque green.
        let hud = [255, 0, 0, 255, 128, 128, 128, 128, 0, 0, 0, 0, 0, 255, 0, 255];
        comp.set_hud(Some(&HudFrame { width: 2, height: 2, rgba: &hud, dirty: None }));
        let under = comp.read_composite(2, 2);
        assert_eq!(under, [0, 0, 255, 255].repeat(4), "under an opaque UI the HUD does not show");

        comp.set_hud_over_ui(true);
        assert_eq!(comp.read_composite(2, 2), [255, 0, 0, 255, 128, 128, 255, 255, 0, 0, 255, 255, 0, 255, 0, 255]);

        comp.set_hud_over_ui(false);
        assert_eq!(comp.read_composite(2, 2), under);
    }

    /// The present thread's wait: a frame already committed after the one asked for returns at once; a commit or a
    /// wake from another thread ends the wait long before its timeout; a wake sent while nobody waits is kept for
    /// the next wait and then used up. Nothing else ends it early.
    #[test]
    fn a_commit_or_a_wake_ends_the_present_thread_wait() {
        use std::sync::Arc;
        use std::time::Instant;
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        let long = Duration::from_secs(10);
        let waiter = |after: u64| {
            let c = Arc::clone(&comp);
            std::thread::spawn(move || {
                let t = Instant::now();
                (c.wait_committed(after, long), t.elapsed())
            })
        };

        assert_eq!(comp.commit(None, false), 1);
        let t = Instant::now();
        assert_eq!(comp.wait_committed(0, long), 1);
        assert!(t.elapsed() < Duration::from_secs(2), "a frame already committed is not waited for");
        let t = Instant::now();
        assert_eq!(comp.wait_committed(1, Duration::from_millis(30)), 1);
        assert!(t.elapsed() >= Duration::from_millis(30), "nothing new: the wait runs out");

        let w = waiter(1);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(comp.commit(None, false), 2);
        let (seq, took) = w.join().unwrap();
        assert_eq!(seq, 2);
        assert!(took < Duration::from_secs(5), "a commit ends the wait: {took:?}");

        let w = waiter(2);
        std::thread::sleep(Duration::from_millis(20));
        comp.wake();
        let (seq, took) = w.join().unwrap();
        assert_eq!(seq, 2, "a wake reports the same last frame");
        assert!(took < Duration::from_secs(5), "a wake ends the wait: {took:?}");

        comp.wake();
        let t = Instant::now();
        assert_eq!(comp.wait_committed(2, long), 2);
        assert!(t.elapsed() < Duration::from_secs(2), "a wake with nobody waiting is kept");
        let t = Instant::now();
        assert_eq!(comp.wait_committed(2, Duration::from_millis(30)), 2);
        assert!(t.elapsed() >= Duration::from_millis(30), "and used up by the wait it ended");
    }

    /// Decoupled live pacing: with `behind` 3 the game thread commits three frames while none was shown yet without
    /// waiting, and the fourth waits until the window took one (here a skip, as a minimized window's present does).
    /// `behind` 1, the paced automated runs' cadence, waits for the frame itself.
    #[test]
    fn decoupled_pacing_runs_three_frames_ahead() {
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        for want in 1..=3 {
            let seq = comp.commit(None, false);
            assert_eq!(seq, want);
            assert!(comp.wait_shown(seq, 3, Duration::ZERO), "frame {seq} waits for nothing");
        }
        let seq = comp.commit(None, false);
        assert!(!comp.wait_shown(seq, 3, Duration::from_millis(20)), "the fourth frame waits for one to be shown");
        assert!(!comp.wait_shown(seq, 1, Duration::ZERO));
        comp.skip();
        assert_eq!(comp.shown_seq(), seq);
        assert!(comp.wait_shown(seq, 3, Duration::ZERO));
        assert!(comp.wait_shown(seq, 1, Duration::ZERO));
    }

    /// A present thread (wait for a commit, take the frame) and a game thread pacing three frames ahead run a few
    /// hundred frames with no pacing wait running out, the present thread sees the last frame, and a stop (flag
    /// and wake) ends its loop at once: the pair can neither stall nor deadlock.
    #[test]
    fn a_present_thread_and_a_paced_game_thread_never_stall() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Instant;
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        let stop = Arc::new(AtomicBool::new(false));
        let present = {
            let (c, stop) = (Arc::clone(&comp), Arc::clone(&stop));
            std::thread::spawn(move || {
                let (mut last, mut presents) = (0u64, 0u32);
                while !stop.load(Ordering::Acquire) {
                    let seq = c.wait_committed(last, Duration::from_secs(10));
                    if seq > last {
                        c.skip();
                        last = seq;
                        presents += 1;
                    }
                }
                (last, presents)
            })
        };
        let frames = 400u64;
        let mut timeouts = 0;
        for _ in 0..frames {
            let seq = comp.commit(None, false);
            if !comp.wait_shown(seq, 3, Duration::from_millis(250)) {
                timeouts += 1;
            }
        }
        assert_eq!(timeouts, 0, "no pacing wait ran out");
        assert!(comp.wait_shown(frames, 0, Duration::from_secs(5)), "the last frame is taken");
        let t = Instant::now();
        stop.store(true, Ordering::Release);
        comp.wake();
        let (last, presents) = present.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(5), "the stop ends the wait at once");
        assert_eq!(last, frames);
        assert!(presents > 0 && u64::from(presents) <= frames);
    }
}
