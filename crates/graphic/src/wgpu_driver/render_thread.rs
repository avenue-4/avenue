//! Port (speed, multithread plan W3.1): the wgpu `Renderer` on its own thread. No original
//! counterpart: `MacOpenGL` runs its GL calls inline on the game thread; this is plumbing below
//! `GDriverInterface`, and the picture it makes is the inline one's (the commands reach the `Renderer`
//! in the order the game made them, with the texture bytes as of each call).
//!
//! [`RenderBackend`] is a [`DriverSink`] that is either the `Renderer` itself (default) or a
//! [`ThreadedSink`] (`AVENUE_RENDER_THREAD=1`). The threaded sink records what the device hands
//! it and sends a whole frame at `present` (`MacOpenGL::Flip`, `MacDevice::present`) over a
//! channel of two frames; the game thread only waits when the channel is full (the frame pacing
//! of the original's swap) or when a call needs an answer (`glReadPixels`, framebuffer creation,
//! the colour target for the compositor), which sends what is pending and blocks on the reply.
//! The queue is ordered, so such a call sees every earlier draw, as GL's would.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::DriverSink;
use super::d3d::SurfaceRef;
use super::depth_ao::DepthReliefParams;
use super::gl_state::{DrawCall, GlState, GlStateSnap};
use super::mac_device::RenderSink;
use super::render::retained::{DEFAULT_SLOT, SceneResidency, StaticSlotReplay};
use super::render::{DxtPath, Renderer};
use super::shaders::{FrameBlock, ModShaderSpec, ShaderError};
use super::surface::{ShimTexState, TexSnap, TextureSurface};
use super::vertex::CanonicalVertex;

/// Whether the renderer runs on its own thread: `AVENUE_RENDER_THREAD=1` / `0` decide; without
/// it, a player's live session ([`super::render::live_play`]) gets the thread and automated and
/// deterministic runs stay inline.
pub fn render_thread_enabled() -> bool {
    render_thread_wanted(std::env::var("AVENUE_RENDER_THREAD").ok().as_deref(), super::render::live_play())
}

/// [`render_thread_enabled`] with the switch's value and the session kind given.
pub fn render_thread_wanted(switch: Option<&str>, live: bool) -> bool {
    match switch {
        Some("1") => true,
        Some("0") => false,
        _ => live,
    }
}

/// The sink the front end's driver draws into: the renderer inline, or on its thread.
pub enum RenderBackend {
    Inline(Box<Renderer>),
    Threaded(ThreadedSink),
}

impl RenderBackend {
    /// The backend `AVENUE_RENDER_THREAD` selects around `r`.
    pub fn new(r: Renderer) -> Self {
        if render_thread_enabled() { Self::Threaded(ThreadedSink::spawn(r)) } else { Self::Inline(Box::new(r)) }
    }

    /// Whether the renderer runs on its own thread.
    pub fn is_threaded(&self) -> bool {
        matches!(self, Self::Threaded(_))
    }
}

macro_rules! backend {
    ($self:ident, $s:ident => $e:expr) => {
        match $self {
            RenderBackend::Inline($s) => {
                let $s: &mut Renderer = &mut **$s;
                $e
            }
            RenderBackend::Threaded($s) => {
                let $s: &mut ThreadedSink = $s;
                $e
            }
        }
    };
}

/// [`backend!`] for `&self` methods.
macro_rules! backend_ref {
    ($self:ident, $s:ident => $e:expr) => {
        match $self {
            RenderBackend::Inline($s) => {
                let $s: &Renderer = &**$s;
                $e
            }
            RenderBackend::Threaded($s) => {
                let $s: &ThreadedSink = $s;
                $e
            }
        }
    };
}

impl RenderSink for RenderBackend {
    fn draw(&mut self, call: DrawCall) {
        backend!(self, s => RenderSink::draw(s, call));
    }
    fn draw_slices(&mut self, state: &Arc<GlState>, prim: u32, vertices: &[CanonicalVertex], indices: Option<&[u32]>) {
        backend!(self, s => RenderSink::draw_slices(s, state, prim, vertices, indices));
    }
    fn clear(&mut self, state: &GlState, color: Option<[f32; 4]>, depth: Option<f32>) {
        backend!(self, s => RenderSink::clear(s, state, color, depth));
    }
    fn present(&mut self) {
        backend!(self, s => RenderSink::present(s));
    }
    fn resize(&mut self, width: u32, height: u32) {
        backend!(self, s => RenderSink::resize(s, width, height));
    }
    fn read_pixels(&mut self, x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, dst: &mut [u8], stride: usize) {
        backend!(self, s => RenderSink::read_pixels(s, x, y, w, h, format, ty, dst, stride));
    }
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
        backend!(self, s => RenderSink::draw_pixels(s, state, pos, w, h, format, ty, src, stride));
    }
    fn lost(&mut self) -> bool {
        backend!(self, s => RenderSink::lost(s))
    }
    fn reinit(&mut self) -> bool {
        backend!(self, s => RenderSink::reinit(s))
    }
    fn release_context(&mut self) {
        backend!(self, s => RenderSink::release_context(s));
    }
    fn create_framebuffer(&mut self, width: i32, height: i32) -> Option<(u32, bool)> {
        backend!(self, s => RenderSink::create_framebuffer(s, width, height))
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
        backend!(self, s => RenderSink::blit_framebuffer(s, state, read, draw, src, dst, mask, filter));
    }
    fn delete_framebuffer(&mut self, fbo: u32) {
        backend!(self, s => RenderSink::delete_framebuffer(s, fbo));
    }
}

impl DriverSink for RenderBackend {
    fn resize_window(&mut self, width: u32, height: u32) {
        backend!(self, s => DriverSink::resize_window(s, width, height));
    }
    fn read_back(&mut self) -> Vec<u8> {
        backend!(self, s => DriverSink::read_back(s))
    }
    fn size(&self) -> (u32, u32) {
        backend_ref!(self, s => DriverSink::size(s))
    }
    fn dxt_path(&self) -> DxtPath {
        backend_ref!(self, s => DriverSink::dxt_path(s))
    }
    fn force_cpu_dxt(&mut self) {
        backend!(self, s => DriverSink::force_cpu_dxt(s));
    }
    fn begin_readback_scale1(&mut self) {
        backend!(self, s => DriverSink::begin_readback_scale1(s));
    }
    fn end_readback_scale1(&mut self) {
        backend!(self, s => DriverSink::end_readback_scale1(s));
    }
    fn in_readback_scale1(&self) -> bool {
        backend_ref!(self, s => DriverSink::in_readback_scale1(s))
    }
    fn frame_scale(&self) -> u32 {
        backend_ref!(self, s => DriverSink::frame_scale(s))
    }
    fn set_render_scale(&mut self, scale: u32) {
        backend!(self, s => DriverSink::set_render_scale(s, scale));
    }
    fn render_scale(&self) -> u32 {
        backend_ref!(self, s => DriverSink::render_scale(s))
    }
    fn target_size(&self) -> (u32, u32) {
        backend_ref!(self, s => DriverSink::target_size(s))
    }
    fn read_target_pixels(&mut self) -> Vec<u8> {
        backend!(self, s => DriverSink::read_target_pixels(s))
    }
    fn submitted_target(&mut self) -> Option<(wgpu::Texture, wgpu::Device, wgpu::Queue)> {
        backend!(self, s => DriverSink::submitted_target(s))
    }
    fn set_frame_block(&mut self, block: FrameBlock) {
        backend!(self, s => DriverSink::set_frame_block(s, block));
    }
    fn install_mod_shaders(&mut self, spec: ModShaderSpec) -> Result<(), ShaderError> {
        backend!(self, s => DriverSink::install_mod_shaders(s, spec))
    }
    fn clear_mod_shaders(&mut self) {
        backend!(self, s => DriverSink::clear_mod_shaders(s));
    }
    fn set_shadow_light_vp(&mut self, light_vp: Option<[[f32; 4]; 4]>) {
        backend!(self, s => DriverSink::set_shadow_light_vp(s, light_vp));
    }
    fn read_presented_pixels(&mut self) -> Vec<u8> {
        backend!(self, s => DriverSink::read_presented_pixels(s))
    }
    fn begin_static_scene_capture(&mut self, capture_view: [[f32; 4]; 4]) {
        backend!(self, s => DriverSink::begin_static_scene_capture(s, capture_view));
    }
    fn end_static_scene_capture(&mut self) -> bool {
        backend!(self, s => DriverSink::end_static_scene_capture(s))
    }
    fn has_retained_static_scene(&self) -> bool {
        backend_ref!(self, s => DriverSink::has_retained_static_scene(s))
    }
    fn invalidate_static_scene(&mut self) {
        backend!(self, s => DriverSink::invalidate_static_scene(s));
    }
    fn replay_static_scene(&mut self, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        backend!(self, s => DriverSink::replay_static_scene(s, new_view, new_proj))
    }
    fn begin_static_scene_capture_slot(&mut self, slot: u64, capture_view: [[f32; 4]; 4]) {
        backend!(self, s => DriverSink::begin_static_scene_capture_slot(s, slot, capture_view));
    }
    fn begin_static_scene_capture_slot_with(
        &mut self,
        slot: u64,
        capture_view: [[f32; 4]; 4],
        opts: super::render::retained::StaticCaptureOptions,
    ) {
        backend!(self, s => DriverSink::begin_static_scene_capture_slot_with(s, slot, capture_view, opts));
    }
    fn end_static_scene_capture_slot(&mut self) -> bool {
        backend!(self, s => DriverSink::end_static_scene_capture_slot(s))
    }
    fn has_retained_static_scene_slot(&self, slot: u64) -> bool {
        backend_ref!(self, s => DriverSink::has_retained_static_scene_slot(s, slot))
    }
    fn retained_static_scene_bytes(&self) -> u64 {
        backend_ref!(self, s => DriverSink::retained_static_scene_bytes(s))
    }
    fn invalidate_static_scene_slot(&mut self, slot: u64) {
        backend!(self, s => DriverSink::invalidate_static_scene_slot(s, slot));
    }
    fn replay_static_scene_slot(&mut self, slot: u64, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        backend!(self, s => DriverSink::replay_static_scene_slot(s, slot, new_view, new_proj))
    }
    fn set_static_scene_light(&mut self, light: Option<[f32; 3]>) {
        backend!(self, s => DriverSink::set_static_scene_light(s, light));
    }
    fn set_static_scene_projection(&mut self, proj: Option<[[f32; 4]; 4]>) {
        backend!(self, s => DriverSink::set_static_scene_projection(s, proj));
    }
    fn replay_static_scene_slots(&mut self, slots: &[StaticSlotReplay]) -> Vec<bool> {
        backend!(self, s => DriverSink::replay_static_scene_slots(s, slots))
    }
    fn set_static_scene_max_distance(&mut self, max_dist: Option<f32>) {
        backend!(self, s => DriverSink::set_static_scene_max_distance(s, max_dist));
    }
    fn set_depth_relief_params(&mut self, params: DepthReliefParams) {
        backend!(self, s => DriverSink::set_depth_relief_params(s, params));
    }
}

/// A closure the render thread runs on its renderer, in order with the draws.
type Job = Box<dyn FnOnce(&mut Renderer) + Send>;

/// One recorded command. Draws are the hot path and carry their data; everything else is a job.
enum Cmd {
    Draw {
        state: Arc<GlStateSnap>,
        prim: u32,
        vertices: Vec<CanonicalVertex>,
        indices: Option<Vec<u32>>,
    },
    Run(Job),
    /// Ends the thread (after everything before it ran).
    Stop,
}

/// The render thread's channel end and join handle.
type LiveThread = (SyncSender<Vec<Cmd>>, JoinHandle<()>);

/// Process-wide: the render thread's channel end and handle, for [`shutdown`] from any thread
/// (the driver is an `Rc` on the game thread, the process exits from the main one).
static LIVE: Mutex<Option<LiveThread>> = Mutex::new(None);
/// Nanoseconds the render thread spent applying frames since the last [`render_thread_stats`].
static BUSY_NS: AtomicU64 = AtomicU64::new(0);
/// Frames sent and not yet applied.
static DEPTH: AtomicUsize = AtomicUsize::new(0);

/// Exists only in Avenue, for the frame log: the render thread's busy time since the last call and
/// the frames queued for it; None when it is not running.
pub fn render_thread_stats() -> Option<(Duration, usize)> {
    let live = LIVE.lock().ok()?.is_some();
    live.then(|| (Duration::from_nanos(BUSY_NS.swap(0, Ordering::Relaxed)), DEPTH.load(Ordering::Relaxed)))
}

/// Ends the render thread and joins it (the renderer drops there). Frames already sent run
/// first; the game thread must not draw afterwards. No-op when it is not running.
pub fn shutdown() {
    let entry = LIVE.lock().ok().and_then(|mut g| g.take());
    if let Some((tx, t)) = entry {
        let _ = tx.send(vec![Cmd::Stop]);
        let _ = t.join();
    }
}

/// A recording is sent as a partial frame at this many commands (port-only back-pressure).
const MAX_PENDING_CMDS: usize = 4096;
/// ... or at this many vertex/index bytes.
const MAX_PENDING_BYTES: usize = 32 << 20;

/// Sends `frames` through a channel of `bound` frames to a consumer that takes `delay` per frame
/// and returns the deepest the queue got (frames sent and not yet taken). This exists only in
/// Avenue: it is the producer-side model of [`ThreadedSink::send`].
#[cfg(test)]
fn max_depth_with_slow_consumer(frames: usize, bound: usize, delay: Duration) -> usize {
    let depth = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(bound);
    let d = Arc::clone(&depth);
    let t = std::thread::spawn(move || {
        while let Ok(f) = rx.recv() {
            std::thread::sleep(delay);
            drop(f);
            d.fetch_sub(1, Ordering::SeqCst);
        }
    });
    for _ in 0..frames {
        let now = depth.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(now, Ordering::SeqCst);
        tx.send(vec![0u8; 1024]).unwrap();
    }
    drop(tx);
    t.join().unwrap();
    peak.load(Ordering::SeqCst)
}

/// The uid a surface rebuilt on the render thread takes before it is dropped, so that its drop
/// does not report the real surface (same uid) as dead (`render::DEAD_SURFACES`).
const DEFUSED_UID: u64 = u64::MAX;

/// The renderer's view of a snapshot: a surface with the snapshot's fields and shared bytes.
/// Only the render thread holds these (`Renderer` reads textures through `SurfaceRef`).
fn surface_from_snap(t: &TexSnap) -> SurfaceRef {
    Rc::new(RefCell::new(TextureSurface {
        uid: t.uid,
        debug_id: 0,
        width: t.width,
        height: t.height,
        mip_count: t.mip_count,
        format: t.format,
        memory: Arc::clone(&t.memory),
        gl: t.gl,
        uploaded_levels: t.uploaded_levels,
        refresh_levels: t.refresh_levels,
        shim: ShimTexState::default(),
        generation: t.generation,
    }))
}

/// Marks the rebuilt surfaces so that dropping them leaves the renderer's GPU copies alone.
fn defuse(state: &GlState) {
    for u in &state.units {
        if let Some(s) = &u.texture {
            s.borrow_mut().uid = DEFUSED_UID;
        }
    }
}

/// Runs `f` on a live state rebuilt from `snap`.
fn with_live<R>(snap: &GlStateSnap, f: impl FnOnce(&GlState) -> R) -> R {
    let live = snap.map_textures(surface_from_snap);
    let r = f(&live);
    defuse(&live);
    r
}

/// The render thread: applies frames in order until the sender is dropped.
fn run(mut r: Renderer, rx: &Receiver<Vec<Cmd>>, lost: &AtomicBool) {
    while let Ok(frame) = rx.recv() {
        let t0 = Instant::now();
        for cmd in frame {
            match cmd {
                Cmd::Draw { state, prim, vertices, indices } => {
                    // The snapshot never leaves the render thread; the `Arc` only matches the sink's signature.
                    #[allow(clippy::arc_with_non_send_sync)]
                    let live = Arc::new(state.map_textures(surface_from_snap));
                    RenderSink::draw(&mut r, DrawCall { state: Arc::clone(&live), prim, vertices, indices });
                    defuse(&live);
                }
                Cmd::Run(job) => job(&mut r),
                Cmd::Stop => return,
            }
        }
        lost.store(RenderSink::lost(&mut r), Ordering::SeqCst);
        BUSY_NS.fetch_add(u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX), Ordering::Relaxed);
        DEPTH.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The game-thread end of the render thread (see the module docs).
pub struct ThreadedSink {
    /// None once dropped (the thread then ends).
    tx: Option<SyncSender<Vec<Cmd>>>,
    pending: RefCell<Vec<Cmd>>,
    /// Vertex and index bytes in `pending`.
    pending_bytes: Cell<usize>,
    /// Texture memories (`Arc<[u8]>` addresses) already counted in `pending_bytes`: a recorded
    /// snapshot keeps its bytes alive, and every Lock write after it copies the whole texture
    /// (`TextureSurface::memory_mut`), so queued draws pin one full copy per texture version.
    pinned: RefCell<HashSet<usize>>,
    /// Device or surface lost, as of the last executed frame (the original's `lost` is polled
    /// every Flush; asking the thread each time would stall the pipeline).
    lost: Arc<AtomicBool>,
    /// Mirrors of the renderer's back buffer size and DXT path, which only these calls change.
    size: Cell<(u32, u32)>,
    dxt: Cell<DxtPath>,
    /// The compositor's frame is handed over one frame late (see [`ThreadedSink::submitted_target`]):
    /// the previous frame's pending answer.
    handout: RefCell<Option<Receiver<HandOut>>>,
    /// Whether the renderer hands out ping-pong slots (without them the answer must be waited for).
    pipelined: bool,
    /// The renderer's retained scenes as it last published them: asking costs no round trip. A
    /// scene it dropped on its own may be reported for a moment; its replay then answers false.
    residency: Arc<SceneResidency>,
    /// When a replay may be answered without waiting for the renderer.
    gate: ReplayGate,
    /// Replay entries answered ahead that the renderer then refused, counted by the render thread
    /// and read by the next replay, which then waits for the renderer's answer.
    missed: Arc<AtomicUsize>,
}

/// What the game thread knows, between the renderer's publications of its resident scenes, about
/// whether the renderer could still refuse to replay one: a replay is answered ahead (drawn, the
/// renderer drawing it when it gets there) only while none of it holds.
#[derive(Default)]
struct ReplayGate {
    /// Readback scopes open: the renderer refuses replays inside one.
    readback: Cell<u32>,
    /// A capture is in progress: the renderer refuses replays during one.
    capturing: Cell<bool>,
    /// The context was released and no new one made yet: the renderer refuses replays.
    released: Cell<bool>,
    /// A call queued since the renderer last answered may change its target or drop its scenes
    /// before it publishes again (a resize, a new render scale, a closed readback scope, a
    /// shader set or DXT path change).
    resync: Cell<bool>,
    /// Slots whose scenes sample a texture the game dropped: the renderer drops them when it
    /// collects that texture, so they no longer count as resident.
    doomed: RefCell<HashSet<u64>>,
}

impl ReplayGate {
    /// Whether nothing queued can make the renderer refuse a resident scene.
    fn open(&self) -> bool {
        self.readback.get() == 0 && !self.capturing.get() && !self.released.get() && !self.resync.get()
    }

    /// A capture into `slot` begins: the scene it replaces goes with it.
    fn begin_capture(&self, slot: u64) {
        self.capturing.set(true);
        self.doomed.borrow_mut().remove(&slot);
    }
}

/// What `Renderer::submitted_target` answers.
type HandOut = Option<(wgpu::Texture, wgpu::Device, wgpu::Queue)>;

impl ThreadedSink {
    /// Moves `r` to a new "av-render" thread.
    pub fn spawn(mut r: Renderer) -> Self {
        r.dead_in_stream = true;
        // The frame is shown one frame late, so one more slot than the inline path's three is in flight.
        r.set_ping_pong_slots(4);
        let pipelined = r.ping_pong_enabled();
        let residency = Arc::new(SceneResidency::default());
        r.set_scene_residency(Arc::clone(&residency));
        let (tx, rx) = mpsc::sync_channel::<Vec<Cmd>>(2);
        let lost = Arc::new(AtomicBool::new(false));
        let size = Cell::new((r.width, r.height));
        let dxt = Cell::new(r.dxt_path);
        let flag = Arc::clone(&lost);
        let thread = std::thread::Builder::new()
            .name("av-render".into())
            .spawn(move || run(r, &rx, &flag))
            .expect("spawn the render thread");
        shutdown();
        DEPTH.store(0, Ordering::Relaxed);
        BUSY_NS.store(0, Ordering::Relaxed);
        *LIVE.lock().expect("render thread registry") = Some((tx.clone(), thread));
        Self {
            tx: Some(tx),
            pending: RefCell::new(Vec::new()),
            pending_bytes: Cell::new(0),
            pinned: RefCell::new(HashSet::new()),
            lost,
            size,
            dxt,
            handout: RefCell::new(None),
            pipelined,
            residency,
            gate: ReplayGate::default(),
            missed: Arc::default(),
        }
    }

    /// Records `cmd`; a recording that outgrows [`MAX_PENDING_CMDS`] / [`MAX_PENDING_BYTES`] is
    /// sent as a partial frame (the queue is ordered, so the picture is the same), which blocks
    /// while the bounded channel is full. Without this a loop that draws without `Flip` (the
    /// decoupled loop) grows `pending` without limit.
    fn push(&self, cmd: Cmd) {
        let bytes = match &cmd {
            Cmd::Draw { vertices, indices, .. } => {
                vertices.len() * std::mem::size_of::<CanonicalVertex>() + indices.as_ref().map_or(0, |i| i.len() * 4)
            }
            _ => 0,
        };
        let full = {
            let mut p = self.pending.borrow_mut();
            p.push(cmd);
            let total = self.pending_bytes.get() + bytes;
            self.pending_bytes.set(total);
            p.len() >= MAX_PENDING_CMDS || total >= MAX_PENDING_BYTES
        };
        if full {
            self.send();
        }
    }

    /// Counts the texture bytes `st` keeps alive (each distinct memory once) toward the cap: a
    /// recording of up to [`MAX_PENDING_CMDS`] draws can pin one copy per version of a rewritten
    /// dynamic texture, which the vertex/index byte count misses.
    fn pin(&self, st: &GlStateSnap) {
        let mut pinned = self.pinned.borrow_mut();
        for u in &st.units {
            if let Some(t) = &u.texture
                && pinned.insert(Arc::as_ptr(&t.memory).cast::<u8>() as usize)
            {
                self.pending_bytes.set(self.pending_bytes.get() + t.memory.len());
            }
        }
    }

    fn job(&self, f: impl FnOnce(&mut Renderer) + Send + 'static) {
        self.push(Cmd::Run(Box::new(f)));
    }

    /// Queues the surfaces the game dropped so far behind the draws recorded before the drops.
    /// The renderer reading `DEAD_SURFACES` itself would see a drop before it runs the queued
    /// draws that still bind that surface, and they would upload a GPU copy for a uid that never
    /// dies again: ~37 leaked textures per frame, 4.8 GB in 20 s at 240 fps.
    fn queue_dead(&self) {
        let mut dead = super::render::take_dead_surfaces();
        dead.retain(|&u| u != DEFUSED_UID);
        if !dead.is_empty() {
            self.doom_sampling(&dead);
            self.pending.borrow_mut().push(Cmd::Run(Box::new(move |r| r.queue_dead(dead))));
        }
    }

    /// The resident scenes that sample one of the dropped surfaces `dead` stop counting as
    /// resident: the renderer drops them when it collects those surfaces.
    fn doom_sampling(&self, dead: &[u64]) {
        let slots = self.residency.slots_sampling(dead);
        if !slots.is_empty() {
            self.gate.doomed.borrow_mut().extend(slots);
        }
    }

    /// Whether slot `slot` holds a scene the renderer still has when it runs what is queued now.
    fn resident(&self, slot: u64) -> bool {
        self.residency.contains(slot) && !self.gate.doomed.borrow().contains(&slot)
    }

    /// Whether a replay of `slots` can be answered "drawn" at once, the renderer drawing it when
    /// it gets there: in live play only, outside readback scopes and captures, nothing queued
    /// that may drop scenes, every slot resident, and no replay answered ahead refused since the
    /// last replay. Otherwise the replay waits for the renderer's answer.
    fn answers_ahead(&self, slots: impl IntoIterator<Item = u64>) -> bool {
        let refused = self.missed.swap(0, Ordering::AcqRel) > 0;
        !refused
            && !framework::clock::deterministic()
            && self.gate.open()
            && slots.into_iter().all(|slot| self.resident(slot))
    }

    /// Queues a replay answered ahead: `replay` answers how many of its entries the renderer
    /// refused, counted for the next replay. The replay goes to an idle render thread at once.
    fn replay_ahead(&self, replay: impl FnOnce(&mut Renderer) -> usize + Send + 'static) {
        let missed = Arc::clone(&self.missed);
        self.job(move |r| {
            let refused = replay(r);
            if refused > 0 {
                missed.fetch_add(refused, Ordering::AcqRel);
            }
        });
        self.offer();
    }

    /// Hands what is pending to the render thread when it has nothing else to do, without
    /// waiting: it encodes while the game thread goes on. Otherwise it goes with the next send.
    fn offer(&self) {
        let Some(tx) = self.tx.as_ref() else { return };
        if DEPTH.load(Ordering::Relaxed) != 0 {
            return;
        }
        // The surfaces dropped so far go with the next send, still ahead of the present that
        // collects them.
        let frame = std::mem::take(&mut *self.pending.borrow_mut());
        if frame.is_empty() {
            return;
        }
        DEPTH.fetch_add(1, Ordering::Relaxed);
        match tx.try_send(frame) {
            Ok(()) => {
                self.pending_bytes.set(0);
                self.pinned.borrow_mut().clear();
            }
            Err(TrySendError::Full(frame) | TrySendError::Disconnected(frame)) => {
                DEPTH.fetch_sub(1, Ordering::Relaxed);
                *self.pending.borrow_mut() = frame;
            }
        }
    }

    /// Sends what is pending as one frame (blocks while two frames are already queued).
    fn send(&self) {
        self.queue_dead();
        let frame = std::mem::take(&mut *self.pending.borrow_mut());
        self.pending_bytes.set(0);
        self.pinned.borrow_mut().clear();
        if frame.is_empty() {
            return;
        }
        DEPTH.fetch_add(1, Ordering::Relaxed);
        self.tx.as_ref().expect("render thread alive").send(frame).expect("the render thread died");
    }

    /// Runs `f` on the renderer after everything recorded so far and returns its answer.
    fn call<R: Send + 'static>(&self, f: impl FnOnce(&mut Renderer) -> R + Send + 'static) -> R {
        self.early(move |r, report| report(f(r)))
    }

    /// [`Self::call`] for a job that reports its yes or no before it finishes: returns at the
    /// report.
    fn verdict(&self, f: impl FnOnce(&mut Renderer, Box<dyn FnOnce(bool)>) + Send + 'static) -> bool {
        self.early(f)
    }

    /// [`Self::call`] for a job that reports its answer before it finishes: returns at the report.
    /// Everything recorded before it has run by then, so the published residency is up to date.
    fn early<R: Send + 'static>(&self, f: impl FnOnce(&mut Renderer, Box<dyn FnOnce(R)>) + Send + 'static) -> R {
        let (rtx, rrx) = mpsc::channel();
        self.job(move |r| {
            f(
                r,
                Box::new(move |answer| {
                    let _ = rtx.send(answer);
                }),
            );
        });
        self.send();
        let answer = rrx.recv().expect("the render thread died");
        self.gate.resync.set(false);
        answer
    }
}

impl Drop for ThreadedSink {
    /// The thread ends when its channel closes; the renderer drops there, before this returns.
    fn drop(&mut self) {
        let frame = std::mem::take(&mut *self.pending.borrow_mut());
        if let (false, Some(tx)) = (frame.is_empty(), &self.tx) {
            DEPTH.fetch_add(1, Ordering::Relaxed);
            let _ = tx.send(frame);
        }
        self.tx = None;
        shutdown();
    }
}

impl RenderSink for ThreadedSink {
    fn draw(&mut self, call: DrawCall) {
        let state = Arc::new(call.state.snap());
        self.pin(&state);
        self.push(Cmd::Draw { state, prim: call.prim, vertices: call.vertices, indices: call.indices });
    }
    fn clear(&mut self, state: &GlState, color: Option<[f32; 4]>, depth: Option<f32>) {
        let st = state.snap();
        self.pin(&st);
        self.job(move |r| with_live(&st, |s| RenderSink::clear(r, s, color, depth)));
    }
    /// `MacOpenGL::Flip`: the frame so far goes to the render thread.
    fn present(&mut self) {
        // Before the Flip, so its `collect_textures` drops them as the inline one does.
        self.queue_dead();
        self.job(RenderSink::present);
        self.send();
    }
    fn resize(&mut self, width: u32, height: u32) {
        // `Renderer::resize` clamps to 1 and takes the size as is.
        self.size.set((width.max(1), height.max(1)));
        // A new context, whose retained scenes are dropped.
        self.gate.released.set(false);
        self.gate.resync.set(true);
        self.job(move |r| RenderSink::resize(r, width, height));
    }
    fn read_pixels(&mut self, x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, dst: &mut [u8], stride: usize) {
        let len = dst.len();
        let bytes = self.call(move |r| {
            let mut v = vec![0u8; len];
            RenderSink::read_pixels(r, x, y, w, h, format, ty, &mut v, stride);
            v
        });
        dst.copy_from_slice(&bytes);
    }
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
        let st = state.snap();
        self.pin(&st);
        let bytes = src.to_vec();
        self.job(move |r| with_live(&st, |s| RenderSink::draw_pixels(r, s, pos, w, h, format, ty, &bytes, stride)));
    }
    fn lost(&mut self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }
    fn reinit(&mut self) -> bool {
        let residency = Arc::clone(&self.residency);
        let (ok, dxt) = self.call(move |r| {
            let ok = RenderSink::reinit(r);
            // A re-created renderer starts without the mirror.
            r.set_scene_residency(residency);
            (ok, r.dxt_path)
        });
        self.dxt.set(dxt);
        if ok {
            self.gate.released.set(false);
            // The frame still waiting to be handed out belongs to the lost device.
            self.handout.borrow_mut().take();
            self.lost.store(false, Ordering::SeqCst);
        }
        ok
    }
    fn release_context(&mut self) {
        self.gate.released.set(true);
        self.job(RenderSink::release_context);
    }
    fn create_framebuffer(&mut self, width: i32, height: i32) -> Option<(u32, bool)> {
        self.call(move |r| RenderSink::create_framebuffer(r, width, height))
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
        let st = state.snap();
        self.pin(&st);
        self.job(move |r| {
            with_live(&st, |s| RenderSink::blit_framebuffer(r, s, read, draw, src, dst, mask, filter));
        });
    }
    fn delete_framebuffer(&mut self, fbo: u32) {
        self.job(move |r| RenderSink::delete_framebuffer(r, fbo));
    }
}

impl DriverSink for ThreadedSink {
    fn resize_window(&mut self, width: u32, height: u32) {
        self.job(move |r| r.resize_window(width, height));
    }
    fn read_back(&mut self) -> Vec<u8> {
        self.call(super::render::Renderer::read_pixels)
    }
    fn size(&self) -> (u32, u32) {
        self.size.get()
    }
    fn dxt_path(&self) -> DxtPath {
        self.dxt.get()
    }
    fn force_cpu_dxt(&mut self) {
        self.dxt.set(DxtPath::Cpu);
        self.gate.resync.set(true);
        self.job(Renderer::force_cpu_dxt);
    }
    fn begin_readback_scale1(&mut self) {
        self.gate.readback.set(self.gate.readback.get() + 1);
        self.job(Renderer::begin_readback_scale1);
    }
    /// Closing the outermost scope may apply a render scale asked for inside it.
    fn end_readback_scale1(&mut self) {
        self.gate.readback.set(self.gate.readback.get().saturating_sub(1));
        self.gate.resync.set(true);
        self.job(Renderer::end_readback_scale1);
    }
    fn in_readback_scale1(&self) -> bool {
        self.call(|r| r.in_readback_scale1())
    }
    fn frame_scale(&self) -> u32 {
        self.call(|r| r.frame_scale())
    }
    fn set_render_scale(&mut self, scale: u32) {
        self.gate.resync.set(true);
        self.job(move |r| r.set_render_scale(scale));
    }
    fn render_scale(&self) -> u32 {
        self.call(|r| r.render_scale())
    }
    fn target_size(&self) -> (u32, u32) {
        self.call(|r| r.target_size())
    }
    fn read_target_pixels(&mut self) -> Vec<u8> {
        self.call(Renderer::read_target_pixels)
    }
    /// Pipelined: this frame's hand-out is queued behind its draws and the game thread goes on
    /// with the answer of the frame before (the render thread has long finished it), so the CPU
    /// work of the next frame overlaps this frame's GPU encoding. The game thread waits only for
    /// the first frame, or when the render thread is a frame behind. The renderer's slot ring
    /// keeps the slot shown by the compositor away from the draws still to come.
    fn submitted_target(&mut self) -> Option<(wgpu::Texture, wgpu::Device, wgpu::Queue)> {
        if !self.pipelined {
            return self.call(Renderer::submitted_target);
        }
        let (rtx, rrx) = mpsc::channel();
        self.job(move |r| {
            let _ = rtx.send(r.submitted_target());
        });
        self.send();
        let prev = self.handout.borrow_mut().replace(rrx);
        match prev {
            Some(prev) => prev.recv().expect("the render thread died"),
            None => {
                // The first frame: nothing earlier to show, so wait for this one and keep it as the
                // "previous" answer of the next call.
                let first = self.handout.borrow_mut().take()?.recv().expect("the render thread died");
                let (tx, rx) = mpsc::channel();
                let _ = tx.send(first.clone());
                *self.handout.borrow_mut() = Some(rx);
                first
            }
        }
    }
    fn set_frame_block(&mut self, block: FrameBlock) {
        self.job(move |r| r.set_frame_block(block));
    }
    fn install_mod_shaders(&mut self, spec: ModShaderSpec) -> Result<(), ShaderError> {
        self.call(move |r| r.install_mod_shaders(&spec))
    }
    fn clear_mod_shaders(&mut self) {
        self.gate.resync.set(true);
        self.job(Renderer::clear_mod_shaders);
    }
    fn set_shadow_light_vp(&mut self, light_vp: Option<[[f32; 4]; 4]>) {
        self.job(move |r| r.set_shadow_light_vp(light_vp));
    }
    fn read_presented_pixels(&mut self) -> Vec<u8> {
        self.call(Renderer::read_presented_pixels)
    }
    fn begin_static_scene_capture(&mut self, capture_view: [[f32; 4]; 4]) {
        self.gate.begin_capture(DEFAULT_SLOT);
        self.job(move |r| r.begin_static_scene_capture(capture_view));
    }
    fn end_static_scene_capture(&mut self) -> bool {
        self.gate.capturing.set(false);
        self.call(Renderer::end_static_scene_capture)
    }
    fn has_retained_static_scene(&self) -> bool {
        self.resident(DEFAULT_SLOT)
    }
    fn invalidate_static_scene(&mut self) {
        self.residency.forget_all();
        self.gate.doomed.borrow_mut().clear();
        self.job(Renderer::invalidate_static_scene);
    }
    fn replay_static_scene(&mut self, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        self.call(move |r| r.replay_static_scene(new_view, new_proj))
    }
    fn begin_static_scene_capture_slot(&mut self, slot: u64, capture_view: [[f32; 4]; 4]) {
        self.gate.begin_capture(slot);
        self.job(move |r| r.begin_static_scene_capture_slot(slot, capture_view));
    }
    fn begin_static_scene_capture_slot_with(
        &mut self,
        slot: u64,
        capture_view: [[f32; 4]; 4],
        opts: super::render::retained::StaticCaptureOptions,
    ) {
        self.gate.begin_capture(slot);
        self.job(move |r| r.begin_static_scene_capture_slot_with(slot, capture_view, opts));
    }
    /// Waits for the verdict only: the accepted scene is packed while the game thread goes on.
    fn end_static_scene_capture_slot(&mut self) -> bool {
        self.gate.capturing.set(false);
        self.verdict(|r, v| {
            r.end_static_scene_capture_slot_with_verdict(v);
        })
    }
    fn has_retained_static_scene_slot(&self, slot: u64) -> bool {
        self.resident(slot)
    }
    fn retained_static_scene_bytes(&self) -> u64 {
        self.residency.bytes()
    }
    fn invalidate_static_scene_slot(&mut self, slot: u64) {
        self.residency.forget(slot);
        self.gate.doomed.borrow_mut().remove(&slot);
        self.job(move |r| r.invalidate_static_scene_slot(slot));
    }
    /// A resident scene in live play is answered drawn at once ([`ThreadedSink::answers_ahead`]);
    /// otherwise waits for the verdict only: the replay is culled and encoded while the game
    /// thread goes on.
    fn replay_static_scene_slot(&mut self, slot: u64, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        if self.answers_ahead([slot]) {
            self.replay_ahead(move |r| usize::from(!r.replay_static_scene_slot(slot, new_view, new_proj)));
            return true;
        }
        self.verdict(move |r, v| {
            r.replay_static_scene_slot_with_verdict(slot, new_view, new_proj, v);
        })
    }
    fn set_static_scene_light(&mut self, light: Option<[f32; 3]>) {
        self.job(move |r| r.set_static_scene_light(light));
    }
    fn set_static_scene_projection(&mut self, proj: Option<[[f32; 4]; 4]>) {
        self.job(move |r| r.set_static_scene_projection(proj));
    }
    /// A batch of resident scenes in live play is answered drawn at once
    /// ([`ThreadedSink::answers_ahead`]): the game thread draws on while the render thread culls
    /// and encodes it, and an entry the renderer refuses anyway makes the next replay wait.
    /// Otherwise waits for the answers only, which the renderer gives before it encodes (still one
    /// submission for every slot).
    fn replay_static_scene_slots(&mut self, slots: &[StaticSlotReplay]) -> Vec<bool> {
        if slots.is_empty() {
            return Vec::new();
        }
        let ahead = self.answers_ahead(slots.iter().map(|p| p.slot));
        let slots = slots.to_vec();
        if ahead {
            let n = slots.len();
            self.replay_ahead(move |r| r.replay_static_scene_slots(&slots).iter().filter(|&&ok| !ok).count());
            return vec![true; n];
        }
        self.early(move |r, report| r.replay_static_scene_slots_with_verdict(&slots, report))
    }
    fn set_static_scene_max_distance(&mut self, max_dist: Option<f32>) {
        self.job(move |r| r.set_static_scene_max_distance(max_dist));
    }
    fn set_depth_relief_params(&mut self, params: DepthReliefParams) {
        self.job(move |r| r.set_depth_relief_params(params));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thread is the default in a player's live session; the switch decides either way, and
    /// automated or deterministic runs (not live) stay inline unless it is asked for.
    #[test]
    fn render_thread_is_default_on_only_in_live_play() {
        assert!(render_thread_wanted(None, true));
        assert!(!render_thread_wanted(None, false));
        assert!(!render_thread_wanted(Some("0"), true));
        assert!(render_thread_wanted(Some("1"), false));
        assert!(render_thread_wanted(Some("yes"), true));
    }

    /// The game side keeps `Rc`s, but what it sends must be `Send` (port-only plumbing).
    #[test]
    fn cmd_and_sink_pieces_are_send() {
        fn send<T: Send>() {}
        send::<Cmd>();
        send::<Vec<Cmd>>();
    }

    /// Many frames into a slow consumer: the queue never holds more than the bound plus the one
    /// the producer is blocked on (the memory guard kill at 240 fps came from unbounded growth;
    /// port-only plumbing, the original's swap blocks the same way).
    #[test]
    fn slow_consumer_keeps_queue_bounded() {
        let peak = max_depth_with_slow_consumer(200, 2, Duration::from_millis(1));
        // 2 queued + 1 being applied + 1 the producer counted before it blocked.
        assert!(peak <= 4, "peak depth {peak}");
    }

    /// A recording over the cap is flushed as a partial frame instead of growing.
    #[test]
    #[allow(clippy::assertions_on_constants, reason = "pins the constants against being zeroed")]
    fn caps_are_finite() {
        assert!(MAX_PENDING_CMDS > 0 && MAX_PENDING_BYTES > 0);
    }

    /// Draws that each bind a different version of one texture (a Lock write between draws copies
    /// the bytes while the queued snapshot holds the old ones) count every version toward the cap,
    /// and the same version only once; the recording is flushed once the pinned bytes pass it.
    #[test]
    fn pinned_texture_versions_count_toward_cap() {
        use super::super::surface::TextureSurface;
        let pf = super::super::tex_convert::DdPixelFormat { flags: 0x41, bits: 32, ..Default::default() };
        let mut tex = TextureSurface::new(1, 256, 256, 1, pf);
        let (tx, _rx) = mpsc::sync_channel::<Vec<Cmd>>(2);
        let sink = sink_on(tx);
        let mut snap = GlState::new(64, 48).snap();
        snap.units[0].texture = Some(tex.snap());
        sink.pin(&snap);
        sink.pin(&snap);
        assert_eq!(sink.pending_bytes.get(), tex.memory.len(), "same version counted once");
        tex.memory_mut()[0] = 1; // the snapshot still holds the old bytes: a copy
        snap.units[0].texture = Some(tex.snap());
        sink.pin(&snap);
        assert_eq!(sink.pending_bytes.get(), 2 * tex.memory.len(), "a new version counts again");
    }

    /// A sink whose render thread end is `tx`: nothing runs what it sends unless the test reads it.
    fn sink_on(tx: SyncSender<Vec<Cmd>>) -> ThreadedSink {
        ThreadedSink {
            tx: Some(tx),
            pending: RefCell::new(Vec::new()),
            pending_bytes: Cell::new(0),
            pinned: RefCell::new(HashSet::new()),
            lost: Arc::new(AtomicBool::new(false)),
            size: Cell::new((64, 48)),
            dxt: Cell::new(DxtPath::Cpu),
            handout: RefCell::new(None),
            pipelined: false,
            residency: Arc::default(),
            gate: ReplayGate::default(),
            missed: Arc::default(),
        }
    }

    /// Dropping a sink ends the process-wide render thread, which another test may be using.
    fn leave(sink: ThreadedSink) {
        std::mem::forget(sink);
    }

    /// Publishes `slots` as resident, each scene sampling `textures` (sorted), as the renderer does.
    fn publish(sink: &ThreadedSink, slots: &[u64], textures: &[u64]) {
        sink.residency.set(slots.iter().map(|&k| (k, Arc::from(textures))), 0);
    }

    fn replays_of(slots: &[u64]) -> Vec<StaticSlotReplay> {
        slots.iter().map(|&slot| StaticSlotReplay { slot, view: [[0.0; 4]; 4], proj: [[0.0; 4]; 4] }).collect()
    }

    /// Behaviour: in live play a replay of scenes the renderer last published as resident (a
    /// batch, or one slot) is answered drawn at once and queued for the render thread, without
    /// waiting for it to get there. Why: waiting for the frames queued ahead of the replay cost the
    /// game thread about a fifth of its time, and the renderer refuses a resident scene only in
    /// cases the game thread knows of ([`ThreadedSink::answers_ahead`]).
    #[test]
    fn a_replay_of_resident_scenes_is_answered_without_waiting_for_the_renderer() {
        let (tx, rx) = mpsc::sync_channel::<Vec<Cmd>>(2);
        let (done, answers) = mpsc::channel();
        // Nothing reads `rx`: a replay that waits for the renderer's answer never returns.
        std::thread::spawn(move || {
            let _live = framework::clock::deterministic_on_this_thread(false);
            let mut sink = sink_on(tx);
            publish(&sink, &[40, 41, 42], &[]);
            let batch = DriverSink::replay_static_scene_slots(&mut sink, &replays_of(&[40, 41, 42]));
            let one = DriverSink::replay_static_scene_slot(&mut sink, 41, [[0.0; 4]; 4], [[0.0; 4]; 4]);
            let queued = sink.pending.borrow().len();
            let _ = done.send((batch, one, queued));
            leave(sink);
        });
        let (batch, one, queued) =
            answers.recv_timeout(Duration::from_secs(20)).expect("the replay waited for the renderer");
        assert_eq!(batch, vec![true; 3]);
        assert!(one);
        let sent: usize = rx.try_iter().map(|frame| frame.len()).sum();
        assert_eq!(sent + queued, 2, "both replays are queued for the render thread");
    }

    /// Behaviour: a replay waits for the renderer's answer wherever the renderer may refuse a
    /// scene the game thread counts as resident: a slot not published, deterministic runs,
    /// readback scopes, a released context, a queued call that may drop scenes or change the
    /// target (until an answer shows the renderer ran it), and the replay right after one
    /// answered ahead was refused. Why: a replay answered ahead that the renderer refuses leaves
    /// the scene undrawn for a frame, since the game draws it itself only on a "no"; and
    /// deterministic runs must keep the renderer's exact answers.
    #[test]
    fn a_replay_waits_for_the_renderer_wherever_it_may_refuse() {
        let (tx, _rx) = mpsc::sync_channel::<Vec<Cmd>>(2);
        let _live = framework::clock::deterministic_on_this_thread(false);
        let mut sink = sink_on(tx);
        publish(&sink, &[7, 8], &[]);
        assert!(sink.answers_ahead([7, 8]));
        assert!(!sink.answers_ahead([7, 5]), "a slot not published");
        {
            let _deterministic = framework::clock::deterministic_on_this_thread(true);
            assert!(!sink.answers_ahead([7]), "deterministic");
        }
        // The renderer's next answer shows it ran what was queued before it.
        let answered = |sink: &ThreadedSink| sink.gate.resync.set(false);

        DriverSink::begin_readback_scale1(&mut sink);
        DriverSink::begin_readback_scale1(&mut sink);
        DriverSink::end_readback_scale1(&mut sink);
        answered(&sink);
        assert!(!sink.answers_ahead([7]), "inside a readback scope");
        DriverSink::end_readback_scale1(&mut sink);
        assert!(!sink.answers_ahead([7]), "a closed scope may apply a new scale");
        answered(&sink);
        assert!(sink.answers_ahead([7]));

        RenderSink::release_context(&mut sink);
        assert!(!sink.answers_ahead([7]), "a released context");
        RenderSink::resize(&mut sink, 64, 48);
        assert!(!sink.answers_ahead([7]), "a new context drops its scenes");
        answered(&sink);
        assert!(sink.answers_ahead([7]));

        for (what, call) in [
            (
                "a new render scale",
                (|s: &mut ThreadedSink| DriverSink::set_render_scale(s, 2)) as fn(&mut ThreadedSink),
            ),
            ("the base shader set", |s| DriverSink::clear_mod_shaders(s)),
            ("the CPU DXT path", |s| DriverSink::force_cpu_dxt(s)),
        ] {
            call(&mut sink);
            assert!(!sink.answers_ahead([7]), "{what}");
            answered(&sink);
            assert!(sink.answers_ahead([7]), "{what}: answered");
        }

        sink.missed.store(2, Ordering::Release);
        assert!(!sink.answers_ahead([7]), "right after a refused answer");
        assert!(sink.answers_ahead([7]), "only the next replay waits");
        leave(sink);
    }

    /// Behaviour: a scene sampling a texture the game dropped stops counting as resident at once
    /// (its replay waits for the renderer, which then refuses it), the other scenes stay, and its
    /// slot counts again once a capture replaces it. A capture in progress makes replays wait.
    /// Why: the renderer drops such a scene when it collects the texture at its next present, so
    /// a replay answered ahead would draw nothing; the game draws or captures it again instead.
    #[test]
    fn a_scene_sampling_a_dropped_texture_stops_counting_as_resident() {
        let (tx, _rx) = mpsc::sync_channel::<Vec<Cmd>>(2);
        let _live = framework::clock::deterministic_on_this_thread(false);
        let mut sink = sink_on(tx);
        sink.residency.set([(7, Arc::from([3, 9])), (8, Arc::from([4]))], 0);
        sink.doom_sampling(&[9, 11]);
        assert!(!DriverSink::has_retained_static_scene_slot(&sink, 7));
        assert!(DriverSink::has_retained_static_scene_slot(&sink, 8));
        assert!(!sink.answers_ahead([8, 7]));
        assert!(sink.answers_ahead([8]));

        DriverSink::begin_static_scene_capture_slot(&mut sink, 7, [[0.0; 4]; 4]);
        assert!(!sink.answers_ahead([8]), "during a capture");
        // `end_static_scene_capture_slot` closes it before it waits for the verdict.
        sink.gate.capturing.set(false);
        assert!(DriverSink::has_retained_static_scene_slot(&sink, 7), "captured anew");
        assert!(sink.answers_ahead([7, 8]));

        sink.doom_sampling(&[4]);
        DriverSink::invalidate_static_scene_slot(&mut sink, 8);
        assert!(sink.gate.doomed.borrow().is_empty(), "a forgotten slot is no longer doomed");
        leave(sink);
    }

    /// Tests are not a player's live session (the test kernel's clock is deterministic or the run
    /// is automated), so without a switch the renderer stays inline.
    #[test]
    fn default_is_inline_outside_live_play() {
        assert!(!render_thread_wanted(None, false));
    }

    /// A frame drawn through the render thread reads back the same pixels as the inline renderer
    /// (the recorded commands execute in order, texture bytes as of each draw).
    #[test]
    fn threaded_matches_inline_pixels() {
        let draw = |threaded: bool| -> Option<Vec<u8>> {
            let r = Renderer::new_headless(64, 48)?;
            let mut b = if threaded {
                RenderBackend::Threaded(ThreadedSink::spawn(r))
            } else {
                RenderBackend::Inline(Box::new(r))
            };
            let state = GlState::new(64, 48);
            RenderSink::clear(&mut b, &state, Some([0.2, 0.4, 0.6, 1.0]), Some(1.0));
            RenderSink::present(&mut b);
            Some(DriverSink::read_back(&mut b))
        };
        let (Some(a), Some(b)) = (draw(false), draw(true)) else { return };
        assert_eq!(a, b);

        // A verdict is returned as soon as the job reports it, while the job is still running.
        // (Here and not in its own test: a second sink ends the first one's thread.)
        let Some(r) = Renderer::new_headless(16, 16) else { return };
        let sink = ThreadedSink::spawn(r);
        let (release, held) = mpsc::channel::<()>();
        assert!(sink.verdict(move |_, v| {
            v(true);
            // Blocks the render thread until the game thread shows it moved on.
            let _ = held.recv_timeout(Duration::from_secs(30));
        }));
        release.send(()).expect("the job is still waiting");

        // The depth relief settings, the replay distance and a batched replay reach the renderer in order
        // with the draws: a batch of slots no scene holds answers false for each, in order.
        let mut sink = sink;
        let relief = DepthReliefParams { ao_strength: 0.5, filmic_strength: 2.0, ..Default::default() };
        DriverSink::set_depth_relief_params(&mut sink, relief);
        DriverSink::set_static_scene_max_distance(&mut sink, Some(900.0));
        let slots: Vec<StaticSlotReplay> = (0..3u64)
            .map(|slot| StaticSlotReplay { slot: 40 + slot, view: [[0.0; 4]; 4], proj: [[0.0; 4]; 4] })
            .collect();
        assert_eq!(DriverSink::replay_static_scene_slots(&mut sink, &slots), vec![false; 3]);
        assert!(DriverSink::replay_static_scene_slots(&mut sink, &[]).is_empty());
        assert_eq!(sink.call(|r| r.depth_relief_params()), relief.sanitized());

        // Slots published as resident are answered drawn at once; the renderer, holding none of
        // them, refuses them when it gets there, so the next replay waits for its answers.
        let _live = framework::clock::deterministic_on_this_thread(false);
        publish(&sink, &[40, 41, 42], &[]);
        assert_eq!(DriverSink::replay_static_scene_slots(&mut sink, &slots), vec![true; 3]);
        sink.call(|_| ());
        assert_eq!(sink.missed.load(Ordering::Acquire), 3);
        assert_eq!(DriverSink::replay_static_scene_slots(&mut sink, &slots), vec![false; 3]);
        // A new render scale makes replays wait until an answer shows the renderer ran it.
        DriverSink::set_render_scale(&mut sink, 1);
        assert!(!sink.answers_ahead([40]));
        sink.call(|_| ());
        assert!(sink.answers_ahead([40]));
    }
}
