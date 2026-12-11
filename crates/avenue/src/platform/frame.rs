//! The front end's frame on the GPU. Screen composition and presentation sit below the game's interfaces; the frame path is described in [`graphic::wgpu_driver::compositor`]'s module docs.
//! The 3D view and the GUI are drawn into one back buffer: the view's renderer draws, then the view's children paint over it. With a compositor installed ([`install`], the window's front end):
//! - the av_win screen is the UI layer (`set_alpha_layer`): what the GUI draws is unchanged, and its alpha byte says how much of the 3D shows through;
//! - right after the view's renderer has drawn, [`stage_3d`] copies the driver's target into the compositor on the GPU and makes the view's area of the screen a hole (alpha 0); the children then paint over it;
//! - at the end of the frame, [`commit`] uploads the tiles of the screen that changed since the last frame and makes the staged 3D current; the window's presenter composites.
//!   The 3D never comes back to the CPU in this path.
//!   Screenshots read the frame the window shows through one function, [`shot`]: the compositor's frame at the window's physical resolution, reduced to the logical screen by the mean of each `scale`×`scale` block, the same reduction the driver's readback makes ([`graphic::wgpu_driver::render::downsample_rgba`]). Every shot (planned, a Lua `shot`, a city-input step) is taken this way, whenever it is taken.
//!   `HiDPI` (owner decision 2026-11-20; a port-only divergence, not a setting): the window is created without high-DPI support, so macOS shows each of its pixels as a 2x2 block on a Retina display. The port rasterizes the 3D at the window's physical resolution (`WgpuDriver::set_render_scale`, the window's scale factor) while the game, its camera, the mouse and the GUI keep the logical size; the GUI is the logical screen shown at the scale. Where the GUI blends over the 3D, it blends over the high-resolution 3D.
//!   Automated runs render at scale 1 ([`render_scale`]). This is a tooling switch, not a player's setting, so their saves (including the region thumbnail read back from the frame), shots and goldens do not depend on the display they ran on.

use framework::cast::*;
use framework::math::Rect;
use std::cell::RefCell;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use av_win::graphic_bind::Damage;
use graphic::wgpu_driver::compositor::{Compositor, TileRect, UiFrame};

/// Dirty tracking granularity: the screen is compared with the last frame's in tiles of this
/// many pixels (wide) by rows (high); changed tiles of a tile row are merged into runs.
pub const TILE_W: u32 = 64;
pub const TILE_H: u32 = 16;

/// What the frame path did since the last [`take_times`] (`AVENUE_FRAME_LOG`).
#[derive(Clone, Copy, Default, Debug)]
pub struct Times {
    /// Staging the 3D (the driver's flush and submit, the GPU copy, the holes).
    pub stage: Duration,
    pub stages: u32,
    /// Committing (the dirty compare, the uploads).
    pub commit: Duration,
    pub commits: u32,
    /// UI bytes uploaded.
    pub ui_bytes: u64,
    /// UI bytes compared with the last frame's (the tiles under the damage).
    pub ui_scanned: u64,
    /// UI bytes `stage_3d` cleared in the hole.
    pub ui_cleared: u64,
}

struct Path {
    comp: Arc<Compositor>,
    /// The screen as last committed (same layout as the screen: rows of `shadow_stride`).
    shadow: Vec<u8>,
    shadow_size: (u32, u32, usize),
    times: Times,
    dirty: Vec<TileRect>,
    /// The hole rectangle (pixels: x0, x1, y0, y1) `stage_3d` cleared last frame; None until one was cleared.
    last_hole: Option<(usize, usize, usize, usize)>,
    /// What the GUI wrote to the screen since the last `stage_3d` (physical pixels, the damage the commits
    /// took): the parts of the hole that may hold paint and must be cleared again.
    painted: DamageSet,
    /// What `stage_3d` itself wrote (its clear, plus the damage it took before clearing), for the next commit.
    stage_damage: DamageSet,
    /// Scratch for the screen's damage rectangles and the hole's clear list (kept: no allocation per frame).
    rects: Vec<Rect>,
    /// Scratch for the areas windows stopped covering since the last `stage_3d` (`av_win::exposed`, logical pixels).
    exposed: Vec<Rect>,
    /// Scratch for the held panels' areas (logical, then physical pixels) and for cutting them out of a clear list.
    held: Vec<Rect>,
    cut: Vec<Rect>,
    /// The render-side worker (`AVENUE_RENDER_THREAD=1`, W3.2); None runs the compositor calls inline.
    worker: Option<Worker>,
}

/// Runs below the driver line. The frame's one hand-off to the GPU blocks the game thread, so `commit`'s UI upload into the compositor runs on a separate render thread and the game thread goes on with the next frame's simulation. Opt-in with `AVENUE_RENDER_THREAD=1`; the default, 0, runs the same calls inline on the game thread. The 3D's staging copy is not sent to this thread (`stage_3d`).
struct Worker {
    tx: Option<std::sync::mpsc::SyncSender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
    shared: Arc<Shared>,
    /// The frame number the next commit will get, once the first commit told the base.
    next_seq: Option<u64>,
    /// The device changed since the last commit: the compositor's layers start empty and its first
    /// commit reads the whole screen, so the next message carries all of it.
    whole_next: bool,
}

/// What the game thread and the worker share.
#[derive(Default)]
struct Shared {
    state: Mutex<WorkerState>,
    /// Signalled whenever a job finished (or the worker died).
    idle: Condvar,
    /// Messages the worker gave back after their upload (at most [`Worker::POOL`]).
    pool: Mutex<Vec<Packed>>,
}

#[derive(Default)]
struct WorkerState {
    /// Jobs sent and not yet finished.
    inflight: usize,
    /// The worker panicked: its jobs are gone and nothing will finish.
    dead: bool,
    /// The number of the last commit the worker made.
    last_seq: u64,
}

/// One frame's UI layer for the worker: the dirty rectangles' bytes at their place in a screen-sized buffer (the
/// rest is stale and never read), and the rectangles.
#[derive(Default)]
struct Packed {
    buf: Vec<u8>,
    dirty: Vec<TileRect>,
    width: u32,
    height: u32,
    stride: usize,
}

enum Job {
    Commit {
        ui: Option<Packed>,
        show_3d: bool,
    },
    /// A job that panics: the tests' stand-in for a failing compositor call.
    #[cfg(test)]
    Panic,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Finishes one job on the worker, also when it panics (then the worker is marked dead, so the game thread
/// stops waiting and re-raises the panic instead of hanging).
struct JobDone<'a>(&'a Shared);

impl Drop for JobDone<'_> {
    fn drop(&mut self) {
        let mut s = lock(&self.0.state);
        s.inflight = s.inflight.saturating_sub(1);
        s.dead |= std::thread::panicking();
        drop(s);
        self.0.idle.notify_all();
    }
}

impl Worker {
    /// Messages the game thread may send before it blocks (back-pressure: the frame pacing of a busy GPU).
    const QUEUE: usize = 2;
    /// Screen-sized buffers kept: the queue's, the one the worker uploads and the one the game thread fills;
    /// with fewer, a busy GPU makes `commit_ui` allocate a whole screen every frame.
    const POOL: usize = Self::QUEUE + 2;

    fn new(comp: Arc<Compositor>) -> Option<Worker> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(Self::QUEUE);
        let shared = Arc::new(Shared::default());
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("sc4-render".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let _done = JobDone(&sh);
                    match job {
                        Job::Commit { ui, show_3d } => {
                            let seq = match &ui {
                                Some(p) => comp.commit(
                                    Some(&UiFrame {
                                        width: p.width,
                                        height: p.height,
                                        stride: p.stride.trunc::<u32>(),
                                        bytes: &p.buf,
                                        dirty: &p.dirty,
                                    }),
                                    show_3d,
                                ),
                                None => comp.commit(None, show_3d),
                            };
                            lock(&sh.state).last_seq = seq;
                            if let Some(p) = ui {
                                let mut pool = lock(&sh.pool);
                                if pool.len() < Self::POOL {
                                    pool.push(p);
                                }
                            }
                        }
                        #[cfg(test)]
                        Job::Panic => panic!("a failing compositor call"),
                    }
                }
            })
            .ok()?;
        Some(Worker { tx: Some(tx), thread: Some(thread), shared, next_seq: None, whole_next: false })
    }

    fn send(&mut self, job: Job) {
        {
            let mut s = lock(&self.shared.state);
            if s.dead {
                drop(s);
                self.rethrow();
            }
            s.inflight += 1;
        }
        // Bounded (QUEUE frames): back-pressure on the game thread.
        if self.tx.as_ref().is_none_or(|tx| tx.send(job).is_err()) {
            let mut s = lock(&self.shared.state);
            s.inflight -= 1;
            s.dead = true;
            drop(s);
            self.rethrow();
        }
    }

    /// Blocks until every job sent so far ran (ordered queue: what a readback or the next stage needs). A worker
    /// that died re-raises its panic here (the inline path would have panicked on the game thread).
    fn wait_idle(&mut self) {
        let s = lock(&self.shared.state);
        let s = self.shared.idle.wait_while(s, |s| s.inflight > 0 && !s.dead).unwrap_or_else(PoisonError::into_inner);
        if s.dead {
            drop(s);
            self.rethrow();
        }
    }

    fn last_seq(&self) -> u64 {
        lock(&self.shared.state).last_seq
    }

    /// The worker died: its panic goes on on the game thread.
    fn rethrow(&mut self) -> ! {
        self.tx = None;
        if let Some(t) = self.thread.take()
            && let Err(payload) = t.join()
        {
            std::panic::resume_unwind(payload);
        }
        panic!("the sc4-render worker stopped");
    }
}

impl Drop for Worker {
    /// Teardown: the queued jobs run (the channel drains before `recv` fails), then the thread ends.
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Whether `AVENUE_RENDER_THREAD=1` asks for the worker (default off).
fn render_thread() -> bool {
    std::env::var_os("AVENUE_RENDER_THREAD").is_some_and(|v| v == "1")
}

/// Waits for the worker to finish what it was given (a no-op inline); every game-thread read of the
/// compositor goes after it.
pub fn sync() {
    let _ = PATH.try_with(|p| {
        if let Some(w) = p.borrow_mut().as_mut().and_then(|p| p.worker.as_mut()) {
            w.wait_idle();
        }
    });
}

thread_local! {
    static PATH: RefCell<Option<Path>> = const { RefCell::new(None) };
}

/// The front end's compositor for this (the game's) thread; None goes back to the old path.
pub fn install(comp: Option<Arc<Compositor>>) {
    install_with(comp, render_thread());
}

/// [`install`] with the worker on or off (`AVENUE_RENDER_THREAD`), for the tests of both modes.
fn install_with(comp: Option<Arc<Compositor>>, render_thread: bool) {
    // The window shows the compositor's layers, never the 3D driver's target after the frame:
    // the screen buffer's Swap stops drawing onto it (graphic's `set_presented_by_compositor`).
    graphic::simgl::screen_buffer::set_presented_by_compositor(comp.is_some());
    // With the GUI on its own retained layer, the 3D view's paint is no write that forces the panels over it to
    // plot again, and their pixels stay on the layer while they are skipped (`stage_3d`). Live play only: a
    // deterministic or automated run composes the original's way. `AVENUE_UI_SKIP_OVER_VIEW=0` turns it off.
    av_win::win::redraw_skip::set_layered(comp.is_some() && layered_ui_allowed());
    let _ = PATH.try_with(|p| {
        *p.borrow_mut() = comp.map(|comp| Path {
            worker: if render_thread { Worker::new(comp.clone()) } else { None },
            comp,
            shadow: Vec::new(),
            shadow_size: (0, 0, 0),
            times: Times::default(),
            dirty: Vec::new(),
            last_hole: None,
            painted: DamageSet { all: true, rects: Vec::new() },
            stage_damage: DamageSet::default(),
            rects: Vec::new(),
            exposed: Vec::new(),
            held: Vec::new(),
            cut: Vec::new(),
        });
    });
}

/// Whether the GUI's skip of unchanged panels may run over the 3D view (see [`install`]).
fn layered_ui_allowed() -> bool {
    !framework::clock::deterministic()
        && !framework::vanilla::vanilla()
        && !crate::platform::automated_run()
        && std::env::var("AVENUE_UI_SKIP_OVER_VIEW").map_or(true, |v| v.trim() != "0")
}

/// Cuts the `cuts` out of every rectangle of `rects` (what is left of each, up to four pieces), through `scratch`.
pub fn subtract_rects(rects: &mut Vec<Rect>, scratch: &mut Vec<Rect>, cuts: &[Rect]) {
    for c in cuts {
        scratch.clear();
        for r in rects.iter() {
            if c.left >= r.right || c.right <= r.left || c.top >= r.bottom || c.bottom <= r.top {
                scratch.push(*r);
                continue;
            }
            if r.top < c.top {
                scratch.push(Rect::new(r.left, r.top, r.right, c.top));
            }
            if c.bottom < r.bottom {
                scratch.push(Rect::new(r.left, c.bottom, r.right, r.bottom));
            }
            let (top, bottom) = (r.top.max(c.top), r.bottom.min(c.bottom));
            if r.left < c.left {
                scratch.push(Rect::new(r.left, top, c.left, bottom));
            }
            if c.right < r.right {
                scratch.push(Rect::new(c.right, top, r.right, bottom));
            }
        }
        std::mem::swap(rects, scratch);
    }
}

/// The compositor, when installed.
pub fn compositor() -> Option<Arc<Compositor>> {
    PATH.try_with(|p| p.borrow().as_ref().map(|p| p.comp.clone())).ok().flatten()
}

/// Whether the GPU frame path is on (a compositor is installed).
pub fn active() -> bool {
    compositor().is_some()
}

/// The 3D's render scale for a window of `scale_factor` (an integer from 1 to 4): the window's
/// physical resolution (`HiDPI`, always on for players), except in an automated run
/// (`crate::platform::automated_run`), which renders at 1 so that its saves, shots and goldens
/// are the same on any display, and in vanilla mode, which renders at the original's 1.
///
/// The driver only takes whole scales, so a fractional factor is rounded with halves going down:
/// 1.25 and 1.5 render at 1 (at 2 a 1.5 window would draw 1.78 times the pixels it shows, too
/// much fill rate for an integrated GPU), 1.75 and 2.0 at 2, 2.5 at 2.
pub fn render_scale(scale_factor: f64, automated: bool) -> u32 {
    if automated || framework::vanilla::vanilla() {
        return 1;
    }
    ((scale_factor - 0.5).ceil().trunc_sat::<u32>()).clamp(1, 4)
}

/// How many more pixels than the window's drawable the 3D target may hold, as `num / den` (a quarter more): enough
/// for the notched full screen at 2x (the surface below the camera housing is 3% smaller than twice the screen),
/// never a 2560x1440 screen at 2x on a 4112x2580 drawable (1.39 times its pixels, supersampling the display does not
/// show).
const SUPERSAMPLE_LIMIT: (u64, u64) = (5, 4);

/// `AVENUE_RENDER_SCALE`: an explicit 3D scale from 1 to 4, which wins over the window's scale factor and the
/// surface cap ([`effective_render_scale`]); anything else is no override.
pub fn render_scale_override(value: Option<&str>) -> Option<u32> {
    value.and_then(|v| v.trim().parse::<u32>().ok()).filter(|s| (1..=4).contains(s))
}

/// The 3D's render scale for a `canvas` (the game's screen) shown on a `surface` (the window's drawable, physical
/// pixels) of a window of `scale_factor`: [`render_scale`], stepped down to the largest scale whose target holds at
/// most [`SUPERSAMPLE_LIMIT`] times the surface's pixels (an unknown surface, 0 pixels, caps nothing). `explicit`
/// (`AVENUE_RENDER_SCALE`, [`render_scale_override`]) wins over both. An automated run and vanilla mode render at 1.
pub fn effective_render_scale(
    canvas: (u32, u32),
    surface: (u32, u32),
    scale_factor: f64,
    automated: bool,
    explicit: Option<u32>,
) -> u32 {
    if automated || framework::vanilla::vanilla() {
        return 1;
    }
    if let Some(s) = explicit {
        return s.clamp(1, 4);
    }
    let want = render_scale(scale_factor, false);
    let canvas_px = u64::from(canvas.0) * u64::from(canvas.1);
    let surface_px = u64::from(surface.0) * u64::from(surface.1);
    if canvas_px == 0 || surface_px == 0 {
        return want;
    }
    let (num, den) = SUPERSAMPLE_LIMIT;
    (1..=want).rev().find(|&s| canvas_px * u64::from(s * s) * den <= surface_px * num).unwrap_or(1)
}

/// The live frame path's 3D scale for the driver's `canvas`: the [`effective_render_scale`] on the `window` the
/// presenter noted (its surface and scale factor); None in a `deterministic` run or before a window was noted, when
/// the front end's own scale stands.
pub fn live_render_scale_with(
    deterministic: bool,
    window: Option<((u32, u32), f64)>,
    canvas: (u32, u32),
    automated: bool,
    explicit: Option<u32>,
) -> Option<u32> {
    if deterministic {
        return None;
    }
    let (surface, factor) = window?;
    Some(effective_render_scale(canvas, surface, factor, automated, explicit))
}

/// The window's drawable (`width << 32 | height`, 0 before the presenter noted it) and scale factor (`f64` bits,
/// 0.0 before), noted by the presenter for the live 3D scale ([`note_surface`], [`note_scale_factor`]).
static WINDOW_SURFACE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static WINDOW_SCALE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The presenter: the window's drawable is now `width`×`height` physical pixels.
pub fn note_surface(width: u32, height: u32) {
    WINDOW_SURFACE.store((u64::from(width) << 32) | u64::from(height), std::sync::atomic::Ordering::Release);
}

/// The presenter: the window's scale factor is now `factor`.
pub fn note_scale_factor(factor: f64) {
    WINDOW_SCALE.store(factor.to_bits(), std::sync::atomic::Ordering::Release);
}

/// The window the presenter noted, once it noted both a drawable and a scale factor.
fn noted_window() -> Option<((u32, u32), f64)> {
    let v = WINDOW_SURFACE.load(std::sync::atomic::Ordering::Acquire);
    let factor = f64::from_bits(WINDOW_SCALE.load(std::sync::atomic::Ordering::Acquire));
    let surface = ((v >> 32).trunc::<u32>(), (v & u64::from(u32::MAX)).trunc::<u32>());
    (surface.0 > 0 && surface.1 > 0 && factor > 0.0).then_some((surface, factor))
}

/// `AVENUE_RENDER_SCALE`, read once.
fn explicit_render_scale() -> Option<u32> {
    static EXPLICIT: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *EXPLICIT.get_or_init(|| render_scale_override(std::env::var("AVENUE_RENDER_SCALE").ok().as_deref()))
}

/// The front end's screenshot: the game's logical screen (`gs.physical_size()`) as the window
/// shows it. With the GPU frame path, the compositor's last frame at `scale` times that size
/// (the driver's render scale), each `scale`×`scale` block reduced to its mean as the driver's
/// glReadPixels does; without it, the screen itself (the old path composed the 3D into it).
/// The one readback of every shot, so a shot is the same whenever and however it is asked for.
pub fn shot(gs: &av_win::graphic_bind::GGraphicSystem, scale: u32) -> Vec<u8> {
    let Some(comp) = compositor() else { return gs.screen_rgba() };
    sync();
    let (w, h) = gs.physical_size();
    let s = scale.max(1);
    let hi = comp.read_composite(w * s, h * s);
    if s == 1 { hi } else { graphic::wgpu_driver::render::downsample_rgba(&hi, w * s, w, h, s) }
}

/// Whether the top-down physical rectangle `r` (`left, top, right, bottom`) lies inside the hole `stage_3d` made
/// last frame: the GUI layer there is cleared every frame and shows the 3D.
pub fn is_under_hole(r: [i32; 4]) -> bool {
    hole_rect().is_some_and(|h| r[0].max(0) >= h[0] && r[2] <= h[2] && r[1].max(0) >= h[1] && r[3] <= h[3])
}

/// The hole `stage_3d` made last frame as a top-down physical rectangle (`left, top, right, bottom`); None when
/// there is none (no compositor, no 3D view since the last 3D-less commit).
pub fn hole_rect() -> Option<[i32; 4]> {
    let hole = PATH.try_with(|p| p.borrow().as_ref().and_then(|p| p.last_hole)).ok().flatten()?;
    let (x0, x1, y0, y1) = hole;
    Some([x0.wrap(), y0.wrap(), x1.wrap(), y1.wrap()])
}

/// Deadline-aware simulation budgeting for the live decoupled loop (never in deterministic runs).
///
/// The simulator's slice runs inside the tick, before the view paints, so it cannot be moved after the
/// GPU hand-off without reordering input and UI state. Instead the slice is capped ahead of time: each
/// frame's render cost (from [`stage_3d`] to the end of [`commit`]) feeds a moving average, and the time
/// left in the frame period after that average and a safety margin is published as the slice budget
/// for the traffic pass (`av_sim::traffic_simulator::set_live_slice_budget_us`). The budget never drops
/// below [`SIM_BUDGET_MIN_US`], so simulation always advances, even on slow machines.
pub const SIM_BUDGET_DEFAULT_US: u32 = 4000;
/// The least slice a frame leaves the simulation.
pub const SIM_BUDGET_MIN_US: u32 = 500;
/// The least slice when the frame is uncapped (a period of 1 ms or less): there is no cadence to
/// protect, so a heavy frame must not crush the simulation to [`SIM_BUDGET_MIN_US`].
pub const SIM_BUDGET_UNCAPPED_MIN_US: u32 = 2000;
/// A render cost above this (200 ms) is not a frame but a stall (a tab switch, a skipped
/// `commit`, a suspended process); [`RenderEma::note_frame`] ignores it.
pub const RENDER_OUTLIER_US: f32 = 200_000.0;
/// The most slice a frame leaves the simulation.
pub const SIM_BUDGET_MAX_US: u32 = 3500;
/// Time kept for the work the render cost does not see (the 3D walk before staging, presentation).
const SIM_BUDGET_MARGIN_US: f32 = 1500.0;
/// Weight of the newest frame in the render-cost average.
const RENDER_EMA_ALPHA: f32 = 0.2;

/// The slice budget in microseconds for a frame of `period_us` whose render costs about `render_us`.
/// `deterministic`, vanilla mode, or no frame period (`None`, the original cap), gives the full default.
/// An uncapped period (1 ms or less) keeps at least [`SIM_BUDGET_UNCAPPED_MIN_US`].
pub fn sim_budget_us(period_us: Option<u32>, render_us: f32, deterministic: bool) -> u32 {
    let Some(period) = period_us.filter(|_| !deterministic && !framework::vanilla::vanilla()) else {
        return SIM_BUDGET_DEFAULT_US;
    };
    let floor = if period <= 1000 { SIM_BUDGET_UNCAPPED_MIN_US } else { SIM_BUDGET_MIN_US };
    let spare = period.to_f32_lossy() - render_us.max(0.0) - SIM_BUDGET_MARGIN_US;
    spare.clamp(floor.to_f32_lossy(), SIM_BUDGET_MAX_US.to_f32_lossy()).trunc_sat::<u32>()
}

/// Moving average of the render cost in microseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderEma {
    us: Option<f32>,
}

impl RenderEma {
    /// Folds one frame's render cost in; the first sample is taken as is.
    pub fn note(&mut self, cost_us: f32) -> f32 {
        let v = self.us.map_or(cost_us, |e| e + (cost_us - e) * RENDER_EMA_ALPHA);
        self.us = Some(v);
        v
    }

    /// Like [`Self::note`], but a stall ([`RENDER_OUTLIER_US`] or more, or not a number) is not
    /// a frame: the average stays as it was. `None` while no frame has been taken yet.
    pub fn note_frame(&mut self, cost_us: f32) -> Option<f32> {
        if cost_us.is_nan() || cost_us >= RENDER_OUTLIER_US {
            return self.us;
        }
        Some(self.note(cost_us))
    }
}

thread_local! {
    static STAGE_START: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    static RENDER_EMA: std::cell::Cell<RenderEma> = const { std::cell::Cell::new(RenderEma { us: None }) };
}

/// Marks the start of the frame's render work (called by `stage_3d`).
fn budget_frame_start() {
    if !framework::clock::deterministic() {
        STAGE_START.with(|c| c.set(Some(Instant::now())));
    }
}

/// Ends the frame's render work (called by `commit`): its cost goes to the frame-rate readout's advanced panel
/// when that panel shows (vanilla mode too), and the next slice budget is published (live play only).
fn budget_frame_end() {
    if framework::clock::deterministic() {
        return;
    }
    let Some(t0) = STAGE_START.with(std::cell::Cell::take) else { return };
    let elapsed = t0.elapsed();
    if super::fps_hud::game_stats_wanted() {
        super::fps_hud::note_render(elapsed);
    }
    let period_us = av_ui::simulator::frame_decoupling::display_period_ms().map(|ms| ms.saturating_mul(1000));
    if framework::vanilla::vanilla() || period_us.is_none() {
        return;
    }
    let cost = elapsed.as_secs_f32() * 1.0e6;
    let mut ema = RENDER_EMA.with(std::cell::Cell::get);
    let avg = ema.note_frame(cost);
    RENDER_EMA.with(|c| c.set(ema));
    let Some(avg) = avg else { return };
    av_sim::traffic_simulator::set_live_slice_budget_us(sim_budget_us(period_us, avg, false));
}

/// The times since the last call.
pub fn take_times() -> Times {
    PATH.try_with(|p| p.borrow_mut().as_mut().map(|p| std::mem::take(&mut p.times)).unwrap_or_default())
        .unwrap_or_default()
}

/// Port plumbing (frame path): the damage a commit compares, as a short list of rectangles instead of one
/// bounding box, so distant writes (the clock at the top, a panel at the bottom) do not make the commit scan
/// everything between them. Rectangles that overlap or lie within [`DamageSet::NEAR`] pixels of each other are
/// merged; past [`DamageSet::MAX_RECTS`] the pair that grows the least is merged
/// (`av_win::graphic_bind::add_damage_rect`). Physical pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DamageSet {
    /// Everything (the first frame, a resize, a write the wrappers cannot bound).
    pub all: bool,
    pub rects: Vec<Rect>,
}

impl DamageSet {
    pub const MAX_RECTS: usize = av_win::graphic_bind::MAX_DAMAGE_RECTS;
    /// Rectangles at most this far apart are merged (one tile: a gap smaller than that scans the same tiles).
    pub const NEAR: i32 = TILE_W.cast_signed();

    /// Adds one damage to the set.
    pub fn add(&mut self, d: Damage) {
        match d {
            Damage::None => {}
            Damage::All => {
                self.all = true;
                self.rects.clear();
            }
            Damage::Rect(r) => self.add_rect(r),
        }
    }

    /// Adds one rectangle (nothing when the set is already everything).
    pub fn add_rect(&mut self, r: Rect) {
        if !self.all {
            av_win::graphic_bind::add_damage_rect(&mut self.rects, r, Self::NEAR, Self::MAX_RECTS);
        }
    }

    /// Adds what `GGraphicSystem::take_damage_rects` returned: `d`, with `rects` its rectangles.
    pub fn add_taken(&mut self, d: Damage, rects: &[Rect]) {
        match d {
            Damage::Rect(_) => rects.iter().for_each(|r| self.add_rect(*r)),
            d => self.add(d),
        }
    }

    /// Empties the set, keeping its capacity.
    pub fn clear(&mut self) {
        self.all = false;
        self.rects.clear();
    }

    /// Nothing damaged.
    pub fn is_empty(&self) -> bool {
        !self.all && self.rects.is_empty()
    }
}

/// The parts of the hole (`x0, x1, y0, y1`, physical pixels) that `stage_3d` must clear, into `out` (cleared
/// first): the whole hole when it is new (`same` false) or the paint is unknown, else each rectangle `painted`
/// (everything written to the screen since the last clear) has inside the hole; nothing when nothing was painted.
///
/// Port plumbing (the original's 3D overwrites its whole view in the GL back buffer every frame, so nothing of
/// the last frame's GUI survives under the view): a hole pixel not cleared must be exactly as the last clear left
/// it (zero). The damage bounds every write (rows and columns), so the hole pixels outside it are still zero.
/// The earlier probe (a row whose first, middle and last 16 bytes were zero counted as clear) left the tutorial
/// signpost's arrow (a window in the middle of a full-width row) in the layer, and each frame's arrow blended over
/// the last ones: the ghost trail. Clearing whole rows instead of the painted rectangles cleared (and compared)
/// most of the screen whenever two widgets far apart repainted (the clock at the bottom, a tooltip at the top).
pub fn hole_rects_to_clear(
    same: bool,
    painted: &DamageSet,
    (x0, x1, y0, y1): (usize, usize, usize, usize),
    out: &mut Vec<Rect>,
) {
    out.clear();
    let hole = Rect::new(x0.wrap(), y0.wrap(), x1.wrap(), y1.wrap());
    if hole.left >= hole.right || hole.top >= hole.bottom {
        return;
    }
    if !same || painted.all {
        out.push(hole);
        return;
    }
    for r in &painted.rects {
        let c =
            Rect::new(r.left.max(hole.left), r.top.max(hole.top), r.right.min(hole.right), r.bottom.min(hole.bottom));
        if c.left < c.right && c.top < c.bottom {
            out.push(c);
        }
    }
}

/// See the module doc: the driver's target to the compositor (GPU copy) and the screen's
/// `area` (screen coordinates) made a hole. False when the path is off (the caller composes the
/// old way).
pub fn stage_3d<S: graphic::wgpu_driver::DriverSink>(
    gs: &av_win::graphic_bind::GGraphicSystem,
    driver: &graphic::wgpu_driver::WgpuDriver<S>,
    area: Rect,
) -> bool {
    let Some(comp) = compositor() else { return false };
    budget_frame_start();
    let t0 = Instant::now();
    // Every commit sent to the worker has run: the 3D it made current is not the pending layer this copy writes.
    sync();
    let Some((target, device, queue)) = driver.submitted_target() else { return true };
    // Port plumbing (render-thread hazard, both modes run it here): the copy is recorded and submitted on the
    // game thread, right after `submitted_target` flushed this frame's draws. Sent to the worker it raced the
    // next frame: a draw the driver submits mid-frame (a texture upload flushes the batch, `sync_texture`) could
    // reach the GPU queue before the worker submitted the copy, which then read part of the next frame's 3D.
    // Here the queue orders it behind this frame's draws and ahead of the next's, as GL's one context does.
    let new_device = comp.device().0 != device;
    comp.set_device(&device, &queue);
    comp.stage_3d(&target);
    // Live only: the next frame's 3D at the scale the window's drawable can show (`effective_render_scale`); this
    // frame is already staged at the old one.
    let current = driver.render_scale().max(1);
    let canvas = (target.width() / current, target.height() / current);
    let live = live_render_scale_with(
        framework::clock::deterministic(),
        noted_window(),
        canvas,
        super::automated_run(),
        explicit_render_scale(),
    );
    if let Some(want) = live.filter(|&s| s != current) {
        driver.set_render_scale(want);
        framework::av_info!("engine", "the 3D at {want}x the screen's pixels (the window's drawable)");
    }
    let s = gs.scale.max(1).cast_signed();
    let _ = PATH.try_with(|p| {
        let mut g = p.borrow_mut();
        let Some(p) = g.as_mut() else { return };
        if new_device && let Some(w) = p.worker.as_mut() {
            w.whole_next = true;
        }
        let Path { rects, exposed, painted, stage_damage, last_hole, times, held, cut, .. } = p;
        // What was written since the last commit is painted too; it is taken here so the damage collected after
        // this point is only the GUI painting over the new hole, and handed to the next commit with the clear.
        let before = gs.take_damage_rects(rects);
        painted.add_taken(before, rects);
        stage_damage.add_taken(before, rects);
        // Port plumbing (`av_win::exposed`): the areas a window left since the last stage (hidden, removed, moved; a
        // closed submenu) may still hold its pixels on the UI layer even when nothing reported them as painted (a
        // write that bypassed the damage, a frame whose commit never saw it): they are cleared like paint. In the
        // original the 3D redraws its whole view into the shared back buffer, so a gone window leaves nothing.
        av_win::exposed::take(exposed);
        // The panels over the view that will be skipped keep their pixels: they are cut out of the clear below. Not
        // when the whole hole is cleared (a new hole, an unknown paint) and not where an area is exposed anyway:
        // those panels plot again. A panel kept last frame that plots again has its old areas added to `exposed`, so
        // it paints over a clear hole like the rest.
        held.clear();
        av_win::win::redraw_skip::held_areas(exposed, held);
        for r in exposed.iter() {
            painted.add_rect(Rect::new(r.left * s, r.top * s, r.right * s, r.bottom * s));
        }
        let mut hole = None;
        gs.with_screen_bits(|bits, stride, w, h| {
            let x0 = (area.left * s).clamp(0, w.cast_signed()).wrap::<usize>();
            let x1 = (area.right * s).clamp(0, w.cast_signed()).wrap::<usize>();
            let y0 = (area.top * s).clamp(0, h.cast_signed()).wrap::<usize>();
            let y1 = (area.bottom * s).clamp(0, h.cast_signed()).wrap::<usize>();
            if x0 < x1 {
                // Unlike the plain fill, this does not clear the whole hole every frame. This is a
                // frame-path cost saving and does not change game behaviour. When the hole is the
                // same rectangle as last frame, only what the GUI wrote since then is cleared.
                let same = *last_hole == Some((x0, x1, y0, y1));
                hole_rects_to_clear(same, painted, (x0, x1, y0, y1), rects);
                if !same || painted.all {
                    // Everything under the view is cleared: no panel keeps its pixels, all plot again.
                    av_win::win::redraw_skip::forget_all();
                } else if !held.is_empty() {
                    for r in held.iter_mut() {
                        *r = Rect::new(r.left * s, r.top * s, r.right * s, r.bottom * s);
                    }
                    subtract_rects(rects, cut, held);
                }
                for r in rects.iter() {
                    let (l, rr) = (r.left.wrap::<usize>() * 4, r.right.wrap::<usize>() * 4);
                    for y in r.top.wrap::<usize>()..r.bottom.wrap::<usize>() {
                        bits[y * stride + l..y * stride + rr].fill(0);
                    }
                    times.ui_cleared += ((rr - l) * (r.bottom - r.top).wrap::<usize>()) as u64;
                    // Written through the surface bits, outside the wrappers that report damage.
                    stage_damage.add_rect(*r);
                }
                hole = Some((x0, x1, y0, y1));
            }
        });
        *last_hole = hole;
        painted.clear();
        times.stage += t0.elapsed();
        times.stages += 1;
    });
    true
}

/// See the module doc: the screen's changed tiles uploaded, the staged 3D made current;
/// `show_3d` false shows black under the holes (no 3D view). The frame's number, None when
/// the path is off.
pub fn commit(gs: &av_win::graphic_bind::GGraphicSystem, show_3d: bool) -> Option<u64> {
    let t0 = Instant::now();
    PATH.try_with(|p| {
        let mut g = p.borrow_mut();
        let p = g.as_mut()?;
        if !show_3d {
            // No 3D view (the region, a load): the layer holds no hole any more. A stale one made the region's
            // `RestoreBackingStore` mirror (`platform::ui_backing_store_blit`) skip the canvas it must put back, and
            // the next city view's first stage must clear its whole hole (`same` false), not only the paint.
            p.last_hole = None;
        }
        // Port plumbing: only the tiles something wrote to are compared (W1.8); the first frame, a resize and
        // writes that cannot be bounded give `All`, which is the full compare.
        let after = gs.take_damage_rects(&mut p.rects);
        p.painted.add_taken(after, &p.rects);
        // Moved out and given back cleared below: the set keeps its capacity across frames.
        let mut damage = std::mem::take(&mut p.stage_damage);
        damage.add_taken(after, &p.rects);
        let check = damage_check();
        let seq = gs
            .with_screen_bits(|bits, stride, w, h| {
                let full = p.shadow_size != (w, h, stride) || p.shadow.len() != bits.len();
                p.dirty.clear();
                if full {
                    p.shadow = bits.to_vec();
                    p.shadow_size = (w, h, stride);
                    p.dirty.push([0, 0, w, h]);
                } else {
                    if damage.all {
                        dirty_tiles(&mut p.shadow, bits, stride, w, h, &mut p.dirty);
                        p.times.ui_scanned += u64::from(w) * u64::from(h) * 4;
                    } else {
                        // Only the tiles under each damaged rectangle (whole tiles covering it) are compared, so
                        // a clock at the top and a panel at the bottom do not scan the whole screen between them.
                        // A tile two rectangles share is compared twice; the second compare finds the shadow
                        // current and reports nothing, so every changed tile is reported once.
                        let tiles_x = w.div_ceil(TILE_W);
                        for r in &damage.rects {
                            let y0 = (r.top.max(0).cast_unsigned() / TILE_H * TILE_H).min(h);
                            let y1 = (r.bottom.max(0).cast_unsigned().div_ceil(TILE_H) * TILE_H).min(h);
                            let tx0 = (r.left.max(0).cast_unsigned() / TILE_W).min(tiles_x);
                            let tx1 = r.right.max(0).cast_unsigned().div_ceil(TILE_W).min(tiles_x);
                            if y0 < y1 && tx0 < tx1 {
                                dirty_tiles_rect(&mut p.shadow, bits, stride, w, (y0, y1), (tx0, tx1), &mut p.dirty);
                                let cols = (tx1 * TILE_W).min(w) - tx0 * TILE_W;
                                p.times.ui_scanned += u64::from(cols) * 4 * u64::from(y1 - y0);
                            }
                        }
                    }
                    if check {
                        // AVENUE_DAMAGE_CHECK=1: the shadow is now current; a full compare must find nothing.
                        let mut missed = Vec::new();
                        dirty_tiles(&mut p.shadow, bits, stride, w, h, &mut missed);
                        assert!(missed.is_empty(), "damage {damage:?} missed changed tiles {missed:?}");
                    }
                }
                p.times.ui_bytes += p.dirty.iter().map(|r| u64::from(r[2]) * u64::from(r[3]) * 4).sum::<u64>();
                p.commit_ui(Some((bits, w, h, stride)), show_3d, full)
            })
            .unwrap_or_else(|| p.commit_ui(None, show_3d, false));
        damage.clear();
        p.stage_damage = damage;
        p.times.commit += t0.elapsed();
        p.times.commits += 1;
        Some(seq)
    })
    .ok()
    .flatten()
    .inspect(|_| budget_frame_end())
}

/// Presentation: a load screen repaint made the window's whole UI layer, with no 3D, while the city loads and the present tick does not run. Its input is opaque B, G, R, A rows of `width * 4` bytes, and it is shown over everything in the window.
/// Returns the frame's number, or None when the path is off or `bgra` is short.
/// The UI layer then no longer holds what the last [`commit`] uploaded, so the shadow is invalidated: the next `commit` is a full one (the whole screen is compared into a new shadow and uploaded), and no pixel of the load screen survives where the GUI did not repaint. With the render worker, its queue is drained first (this upload goes after every queued frame), the next commit sends the whole screen, and the frame numbering is learnt again (this commit moved the compositor's numbering).
pub fn commit_progress(bgra: &[u8], width: u32, height: u32) -> Option<u64> {
    let stride = width as usize * 4;
    if width == 0 || height == 0 || bgra.len() < stride * height as usize {
        return None;
    }
    sync();
    PATH.try_with(|p| {
        let mut g = p.borrow_mut();
        let p = g.as_mut()?;
        // A frozen HUD (the region's, say) must never be drawn over the load screen.
        p.comp.set_hud(None);
        let seq = p.comp.commit(
            Some(&UiFrame {
                width,
                height,
                stride: stride.trunc::<u32>(),
                bytes: bgra,
                dirty: &[[0, 0, width, height]],
            }),
            false,
        );
        invalidate_ui(p);
        Some(seq)
    })
    .ok()
    .flatten()
}

/// The UI layer was written outside [`commit`]: the next commit uploads the whole screen (see [`commit_progress`]).
fn invalidate_ui(p: &mut Path) {
    p.shadow.clear();
    p.shadow_size = (0, 0, 0);
    if let Some(w) = p.worker.as_mut() {
        w.whole_next = true;
        w.next_seq = None;
    }
}

impl Path {
    /// `Compositor::commit` of this frame's UI layer: inline, or on the worker with only the dirty rectangles'
    /// bytes copied into a pooled message (the screen is the game thread's and changes under the next frame).
    fn commit_ui(&mut self, ui: Option<(&[u8], u32, u32, usize)>, show_3d: bool, full: bool) -> u64 {
        let Some(w) = self.worker.as_mut() else {
            return self.comp.commit(
                ui.map(|(bytes, width, height, stride)| UiFrame {
                    width,
                    height,
                    stride: stride.trunc::<u32>(),
                    bytes,
                    dirty: &self.dirty,
                })
                .as_ref(),
                show_3d,
            );
        };
        let whole_next = std::mem::take(&mut w.whole_next);
        let packed = ui.map(|(bits, width, height, stride)| {
            let mut p = lock(&w.shared.pool).pop().unwrap_or_default();
            if p.buf.len() != bits.len() {
                p.buf.clear();
                p.buf.resize(bits.len(), 0);
            }
            // The compositor reads only the dirty rectangles (everything when the layer is new: the first frame
            // and a resize are `full`, dirty = the whole screen; a new device is `whole_next`).
            if full || whole_next {
                p.buf.copy_from_slice(bits);
            } else {
                for &[x, y, rw, rh] in &self.dirty {
                    for row in y..(y + rh).min(height) {
                        let a = row as usize * stride + x as usize * 4;
                        let b = (a + rw as usize * 4).min(bits.len());
                        if a < b {
                            p.buf[a..b].copy_from_slice(&bits[a..b]);
                        }
                    }
                }
            }
            p.dirty.clear();
            p.dirty.extend_from_slice(&self.dirty);
            (p.width, p.height, p.stride) = (width, height, stride);
            p
        });
        let first = w.next_seq.is_none();
        w.send(Job::Commit { ui: packed, show_3d });
        if first {
            // Learn the compositor's numbering once; the later commits count on from it (only `commit` moves it).
            w.wait_idle();
            let seq = w.last_seq();
            w.next_seq = Some(seq);
            return seq;
        }
        let n = w.next_seq.map_or(0, |n| n + 1);
        w.next_seq = Some(n);
        n
    }
}

/// Whether `AVENUE_DAMAGE_CHECK=1` asks `commit` to verify the damage against a full compare every frame.
fn damage_check() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AVENUE_DAMAGE_CHECK").is_some_and(|v| v == "1"))
}

/// [`dirty_tiles`] restricted to screen rows `y0..y1` (`y0` a multiple of the tile height); the rectangles are in
/// screen coordinates, as the full compare would give them for those rows.
pub fn dirty_tiles_rows(prev: &mut [u8], cur: &[u8], stride: usize, w: u32, y0: u32, y1: u32, out: &mut Vec<TileRect>) {
    dirty_tiles_rect(prev, cur, stride, w, (y0, y1), (0, w.div_ceil(TILE_W)), out);
}

/// [`dirty_tiles_rows`] restricted further to the tile columns `tx0..tx1`: only those tiles are compared (and
/// brought up to date in `prev`); the rectangles are in screen coordinates, as the full compare would give them
/// when every change lies inside the tiles compared.
pub fn dirty_tiles_rect(
    prev: &mut [u8],
    cur: &[u8],
    stride: usize,
    w: u32,
    (y0, y1): (u32, u32),
    (tx0, tx1): (u32, u32),
    out: &mut Vec<TileRect>,
) {
    let (a, b) = (y0 as usize * stride, y1 as usize * stride);
    let b = b.min(cur.len()).min(prev.len());
    let first = out.len();
    dirty_tiles_cols(&mut prev[a..b], &cur[a..b], stride, w, y1 - y0, (tx0, tx1), out);
    for r in &mut out[first..] {
        r[1] += y0;
    }
}

/// The tiles of `cur` that differ from `prev` (both `h` rows of `stride` bytes, `w` 4-byte
/// pixels used per row), as rectangles (runs of adjacent tiles of a tile row merged); `prev`
/// is brought up to date. Pure, for the tests.
pub fn dirty_tiles(prev: &mut [u8], cur: &[u8], stride: usize, w: u32, h: u32, out: &mut Vec<TileRect>) {
    dirty_tiles_cols(prev, cur, stride, w, h, (0, w.div_ceil(TILE_W)), out);
}

/// [`dirty_tiles`] over the tile columns `tx0..tx1` only.
///
/// Port plumbing (not the original's): one serial pass on the calling thread. The banded compare on rayon's pool
/// it replaces spent more time waking the pool and waiting on its latch than comparing (live `sample` of a city
/// frame): with the damage bounded to the windows that drew, a frame compares a few hundred KB, which a single
/// core does in microseconds. The result does not depend on how the rows are split.
fn dirty_tiles_cols(
    prev: &mut [u8],
    cur: &[u8],
    stride: usize,
    w: u32,
    h: u32,
    cols: (u32, u32),
    out: &mut Vec<TileRect>,
) {
    dirty_rows(prev, cur, stride, w, 0, h, cols, out);
}

/// `dirty_tiles` for the band of `h` rows starting at screen row `y_base` (a multiple of the tile height);
/// `prev` and `cur` start at that row.
/// Only the tile columns `tx0..tx1` are compared.
///
/// Each tile row is first compared as whole row spans (`tx0..tx1` at once, one `memcmp` per row): an unchanged
/// tile row, the steady case, costs one pass over its bytes and no per-tile work. Only a tile row with a change
/// is compared tile by tile (and brought up to date), so the rectangles are the per-tile compare's.
#[allow(clippy::too_many_arguments)]
fn dirty_rows(
    prev: &mut [u8],
    cur: &[u8],
    stride: usize,
    w: u32,
    y_base: u32,
    h: u32,
    (tx0, tx1): (u32, u32),
    out: &mut Vec<TileRect>,
) {
    let tx1 = tx1.min(w.div_ceil(TILE_W));
    if tx0 >= tx1 {
        return;
    }
    let (span0, span1) = (tx0 as usize * TILE_W as usize * 4, (tx1 * TILE_W).min(w) as usize * 4);
    for ty in 0..h.div_ceil(TILE_H) {
        let (y0, y1) = (ty * TILE_H, ((ty + 1) * TILE_H).min(h));
        let same = (y0..y1).all(|y| {
            let r = y as usize * stride;
            prev[r + span0..r + span1] == cur[r + span0..r + span1]
        });
        if same {
            continue;
        }
        let mut run: Option<(u32, u32)> = None;
        for tx in tx0..=tx1 {
            let changed = tx < tx1 && {
                let (x0, x1) = (tx * TILE_W, ((tx + 1) * TILE_W).min(w));
                let mut c = false;
                for y in y0..y1 {
                    let (a, b) = (y as usize * stride + x0 as usize * 4, y as usize * stride + x1 as usize * 4);
                    if prev[a..b] != cur[a..b] {
                        prev[a..b].copy_from_slice(&cur[a..b]);
                        c = true;
                    }
                }
                c
            };
            match (changed, run) {
                (true, None) => run = Some((tx, tx + 1)),
                (true, Some((a, _))) => run = Some((a, tx + 1)),
                (false, Some((a, b))) => {
                    let (x0, x1) = (a * TILE_W, (b * TILE_W).min(w));
                    out.push([x0, y_base + y0, x1 - x0, y1 - y0]);
                    run = None;
                }
                (false, None) => {}
            }
        }
    }
}

/// `AVENUE_FRAME_LOG` set (to anything but "0" or empty): frame-time summaries (`frame-log`
/// lines) on stderr, and appended to the file it names when it is a path (contains '/' or
/// ends in ".log"/".txt").
pub fn frame_log() -> Option<&'static str> {
    static ON: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    ON.get_or_init(|| std::env::var("AVENUE_FRAME_LOG").ok().filter(|v| !v.is_empty() && v != "0")).as_deref()
}

/// Writes one frame-log line: stderr, and the log file when `AVENUE_FRAME_LOG` names one.
// The log path comes from the environment and its suffix is matched exactly as spelled.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
pub fn frame_log_line(line: &str) {
    crate::log_line!("{line}");
    if let Some(path) = frame_log().filter(|v| v.contains('/') || v.ends_with(".log") || v.ends_with(".txt")) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Percentiles of a set of samples (ms): (p50, p99, max, mean). Zeros when empty.
pub fn percentiles(v: &mut [f64]) -> (f64, f64, f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    v.sort_by(f64::total_cmp);
    let pct = |p: f64| v[((v.len() - 1).to_f64_lossy() * p).round().trunc_sat::<usize>()];
    (pct(0.5), pct(0.99), v[v.len() - 1], v.iter().sum::<f64>() / v.len().to_f64_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour (classic UI over the 3D view, live play): a panel over the view that will be skipped keeps its
    /// pixels on the UI layer, so what it painted is cut out of the hole's clear list; everything else painted since
    /// the last clear (a tooltip, a repainted clock) is still cleared, whole.
    #[test]
    fn a_held_panel_is_cut_out_of_the_clear_and_the_rest_is_still_cleared() {
        let panel = Rect::new(100, 100, 200, 160);
        let clock = Rect::new(8, 1250, 240, 1320);
        let painted = DamageSet { all: false, rects: vec![panel, clock] };
        let mut out = Vec::new();
        hole_rects_to_clear(true, &painted, (0, 2056, 20, 1300), &mut out);
        assert_eq!(out.len(), 2);
        let mut scratch = Vec::new();
        subtract_rects(&mut out, &mut scratch, &[panel]);
        assert_eq!(out, vec![Rect::new(8, 1250, 240, 1300)], "only the clock's part inside the hole is cleared");
        // A panel painted inside a larger painted rectangle leaves the four pieces around it.
        let mut out = vec![Rect::new(0, 0, 100, 100)];
        subtract_rects(&mut out, &mut scratch, &[Rect::new(40, 40, 60, 60)]);
        let area: i32 = out.iter().map(|r| (r.right - r.left) * (r.bottom - r.top)).sum();
        assert_eq!(area, 100 * 100 - 20 * 20);
        assert!(out.iter().all(|r| r.right <= 40 || r.left >= 60 || r.bottom <= 40 || r.top >= 60), "{out:?}");
        // A cut that misses leaves the list as it was; one that covers a rectangle removes it.
        let mut out = vec![Rect::new(0, 0, 10, 10)];
        subtract_rects(&mut out, &mut scratch, &[Rect::new(20, 20, 30, 30)]);
        assert_eq!(out, vec![Rect::new(0, 0, 10, 10)]);
        subtract_rects(&mut out, &mut scratch, &[Rect::new(0, 0, 10, 10)]);
        assert!(out.is_empty());
    }

    /// The skip of unchanged panels over the 3D view runs only in live play with a compositor installed.
    #[test]
    fn the_skip_over_the_view_is_off_without_a_compositor_and_in_deterministic_runs() {
        use graphic::wgpu_driver::compositor::{Compositor, SharedGpu};
        install(None);
        assert!(!av_win::win::redraw_skip::layered());
        let Some(g) = SharedGpu::headless() else { return };
        framework::clock::set_deterministic(true);
        install(Some(Arc::new(Compositor::new(g.device.clone(), g.queue.clone()))));
        assert!(!av_win::win::redraw_skip::layered(), "deterministic: the original's plots");
        framework::clock::set_deterministic(false);
        install(None);
        assert!(!av_win::win::redraw_skip::layered());
    }

    /// Region view, tutorial signpost: the arrow window bounces inside a full-width hole, away from the row's ends and middle. Everything the GUI painted since the last clear must be cleared again, or the last frame's arrow stays in the UI layer and the next one blends over it (a ghost trail).
    /// Nothing of a previous frame survives under the view: the 3D is redrawn over the whole view each frame before the children paint.
    #[test]
    fn hole_rects_painted_since_the_last_clear_are_cleared_again() {
        let hole = (0, 2056, 0, 1300);
        let whole = Rect::new(0, 0, 2056, 1300);
        let mut out = Vec::new();
        let set = |all: bool, rects: &[Rect]| DamageSet { all, rects: rects.to_vec() };
        // A new hole (or the first frame, or unknown paint): everything.
        hole_rects_to_clear(false, &set(false, &[]), hole, &mut out);
        assert_eq!(out, vec![whole]);
        hole_rects_to_clear(true, &set(true, &[]), hole, &mut out);
        assert_eq!(out, vec![whole]);
        // Nothing painted since the last clear: the hole is still zero.
        hole_rects_to_clear(true, &set(false, &[]), hole, &mut out);
        assert!(out.is_empty());
        // The arrow painted 1135..1177 x 426..585: that rectangle, not its full-width rows.
        let arrow = Rect::new(1135, 426, 1177, 585);
        hole_rects_to_clear(true, &set(false, &[arrow]), hole, &mut out);
        assert_eq!(out, vec![arrow]);
        // Two widgets far apart (the clock at the bottom, a tooltip at the top): two small rectangles, not the
        // rows between them; paint partly outside the hole is clamped to it, paint outside it is dropped.
        let painted = [Rect::new(8, 1250, 240, 1320), Rect::new(1880, 4, 2040, 44), Rect::new(2100, 0, 2200, 9)];
        hole_rects_to_clear(true, &set(false, &painted), (0, 2056, 20, 1300), &mut out);
        assert_eq!(out, vec![Rect::new(8, 1250, 240, 1300), Rect::new(1880, 20, 2040, 44)]);
    }

    /// Behaviour (frame-path plumbing): distant damage stays apart (the clock at the top and a panel at the
    /// bottom are two rectangles, not one full-screen box); touching or near rectangles merge; past
    /// `MAX_RECTS` the closest pair merges, so a far corner survives a busy frame; `All` absorbs everything.
    #[test]
    fn damage_set_keeps_distant_rects_apart_and_merges_near_ones() {
        let mut d = DamageSet::default();
        assert!(d.is_empty());
        d.add(Damage::Rect(Rect::new(1700, 0, 1900, 20)));
        d.add(Damage::Rect(Rect::new(0, 1000, 600, 1200)));
        assert_eq!(d.rects.len(), 2);
        // Within NEAR of the clock: merged into it.
        d.add(Damage::Rect(Rect::new(1600, 10, 1650, 30)));
        assert_eq!(d.rects.len(), 2);
        assert!(d.rects.contains(&Rect::new(1600, 0, 1900, 30)));
        // A rect bridging both merges all three.
        d.add(Damage::Rect(Rect::new(0, 0, 1900, 1200)));
        assert_eq!(d.rects, vec![Rect::new(0, 0, 1900, 1200)]);
        // Too many distant rects along the top plus one far corner: bounded, the corner kept apart.
        let mut d = DamageSet::default();
        for i in 0..=DamageSet::MAX_RECTS.trunc::<i32>() {
            d.add(Damage::Rect(Rect::new(i * 100, 0, i * 100 + 10, 10)));
        }
        d.add_rect(Rect::new(2000, 1100, 2010, 1110));
        assert!(d.rects.len() <= DamageSet::MAX_RECTS);
        assert!(d.rects.contains(&Rect::new(2000, 1100, 2010, 1110)), "{:?}", d.rects);
        d.add(Damage::All);
        assert!(d.all && d.rects.is_empty());
        d.add(Damage::Rect(Rect::new(0, 0, 5, 5)));
        assert!(d.rects.is_empty());
        d.clear();
        assert!(d.is_empty());
    }

    /// Behaviour: comparing only the tiles under two distant damage rectangles gives the same rectangles and
    /// shadow as the full compare when every change lies inside them (`commit` relies on damage ⊇ changes).
    #[test]
    fn dirty_tiles_rect_equals_full_compare_inside_the_damage() {
        let (w, h) = (256u32, 64u32);
        let stride = w as usize * 4;
        let base = vec![0u8; stride * h as usize];
        let mut cur = base.clone();
        cur[stride * 2 + 4 * 200] = 1; // tile (3, 0)
        cur[stride * 40 + 4 * 10] = 2; // tile (0, 2)
        let (mut a, mut b) = (base.clone(), base);
        let mut full = Vec::new();
        dirty_tiles(&mut a, &cur, stride, w, h, &mut full);
        let mut part = Vec::new();
        dirty_tiles_rect(&mut b, &cur, stride, w, (0, 16), (3, 4), &mut part);
        dirty_tiles_rect(&mut b, &cur, stride, w, (32, 48), (0, 1), &mut part);
        // An overlapping second pass over the same tiles reports nothing more.
        dirty_tiles_rect(&mut b, &cur, stride, w, (0, 16), (2, 4), &mut part);
        assert_eq!(part, full);
        assert_eq!(a, b);
    }

    /// Changed pixels give their tiles, merged along a tile row; prev follows cur.
    #[test]
    fn dirty_tiles_merge_runs_and_update_the_shadow() {
        let (w, h) = (200u32, 40u32);
        let stride = w as usize * 4 + 16;
        let mut prev = vec![0u8; stride * h as usize];
        let mut cur = prev.clone();
        let mut out = Vec::new();
        dirty_tiles(&mut prev, &cur, stride, w, h, &mut out);
        assert!(out.is_empty());
        // Tiles (0,0) and (1,0) (one run), (3,2) (the last, partial tile of both axes).
        cur[10 * 4] = 1;
        cur[5 * stride + 70 * 4 + 2] = 9;
        cur[35 * stride + 199 * 4] = 3;
        dirty_tiles(&mut prev, &cur, stride, w, h, &mut out);
        assert_eq!(out, vec![[0, 0, 128, 16], [192, 32, 8, 8]]);
        assert_eq!(prev, cur);
        out.clear();
        dirty_tiles(&mut prev, &cur, stride, w, h, &mut out);
        assert!(out.is_empty());
    }

    /// Behaviour: comparing only the tile rows of a damaged band gives the same rectangles and shadow as the full
    /// compare when every change lies inside the band (what `commit` relies on: damage ⊇ changed pixels).
    #[test]
    fn dirty_tiles_rows_equals_full_compare_when_changes_are_inside_the_band() {
        let (w, h) = (200u32, 80u32);
        let stride = w as usize * 4 + 16;
        let mut a = vec![0u8; stride * h as usize];
        let mut b = a.clone();
        let mut cur = a.clone();
        cur[20 * stride + 70 * 4] = 1;
        cur[40 * stride + 199 * 4] = 2;
        let (mut full, mut part) = (Vec::new(), Vec::new());
        dirty_tiles(&mut a, &cur, stride, w, h, &mut full);
        dirty_tiles_rows(&mut b, &cur, stride, w, 16, 48, &mut part);
        assert_eq!(full, part);
        assert_eq!(a, b);
    }

    /// The naive per-tile compare the serial scan must equal: every tile compared and copied on its own, runs of
    /// changed tiles merged per tile row (the compare `dirty_rows` did before the whole-row precheck).
    fn reference_dirty(prev: &mut [u8], cur: &[u8], stride: usize, w: u32, h: u32) -> Vec<TileRect> {
        let mut out = Vec::new();
        for ty in 0..h.div_ceil(TILE_H) {
            let (y0, y1) = (ty * TILE_H, ((ty + 1) * TILE_H).min(h));
            let mut run: Option<(u32, u32)> = None;
            let tiles = w.div_ceil(TILE_W);
            for tx in 0..=tiles {
                let changed = tx < tiles && {
                    let (x0, x1) = (tx * TILE_W, ((tx + 1) * TILE_W).min(w));
                    let mut c = false;
                    for y in y0..y1 {
                        let (a, b) = (y as usize * stride + x0 as usize * 4, y as usize * stride + x1 as usize * 4);
                        if prev[a..b] != cur[a..b] {
                            prev[a..b].copy_from_slice(&cur[a..b]);
                            c = true;
                        }
                    }
                    c
                };
                match (changed, run) {
                    (true, None) => run = Some((tx, tx + 1)),
                    (true, Some((a, _))) => run = Some((a, tx + 1)),
                    (false, Some((a, b))) => {
                        out.push([a * TILE_W, y0, (b * TILE_W).min(w) - a * TILE_W, y1 - y0]);
                        run = None;
                    }
                    (false, None) => {}
                }
            }
        }
        out
    }

    /// Port plumbing (no original counterpart): the serial compare (one whole-row `memcmp` per tile row first,
    /// no thread pool) gives exactly the rectangles and shadow of the naive per-tile compare, on pseudo-random
    /// frames of a screen above the 1 MiB the old banded path split across rayon (a city frame's `sample`
    /// showed the pool's wake and latch costing more than the compare). Unchanged frames report nothing.
    #[test]
    fn dirty_tiles_serial_equals_per_tile_compare_on_random_frames() {
        let (w, h) = (700u32, 400u32);
        let stride = w as usize * 4 + 32;
        assert!(stride * h as usize >= 1 << 20);
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut prev_a = vec![0u8; stride * h as usize];
        let mut prev_b = prev_a.clone();
        for round in 0..8 {
            let mut cur = prev_a.clone();
            // Round 3 changes nothing: the steady frame.
            let writes = if round == 3 { 0 } else { 40 };
            for _ in 0..writes {
                let (x, y) = ((next() % u64::from(w)).wrap::<usize>(), (next() % u64::from(h)).wrap::<usize>());
                cur[y * stride + x * 4 + (next() % 4) as usize] = (next() & 0xff) as u8;
            }
            // The stride's padding past `w` is not compared by either.
            cur[stride - 1] ^= 0x5a;
            let want = reference_dirty(&mut prev_a, &cur, stride, w, h);
            let mut got = Vec::new();
            dirty_tiles(&mut prev_b, &cur, stride, w, h, &mut got);
            assert_eq!(got, want, "round {round}");
            if round == 3 {
                assert!(got.is_empty());
            }
            // The padding byte differs between the shadows (neither copies it); everything compared agrees.
            for y in 0..h as usize {
                let r = y * stride;
                assert_eq!(prev_a[r..r + w as usize * 4], prev_b[r..r + w as usize * 4]);
            }
        }
    }

    /// The frame path on a real screen and driver: no GPU-to-CPU copy, and the window shows
    /// what the old path wrote into the screen (no GUI here: every pixel is a hole over the 3D).
    #[test]
    fn the_frame_path_reads_nothing_back_and_shows_the_old_frame() {
        use graphic::simgl::driver::GDriverInterface;
        use graphic::wgpu_driver::compositor::{Compositor, SharedGpu};
        use graphic::wgpu_driver::render::readback_count_on_this_thread as readback_count;
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let (w, h) = (64u32, 48u32);
        let gs = av_win::graphic_bind::GGraphicSystem::install(w, h).expect("graphic system");
        let driver = graphic::wgpu_driver::WgpuDriver::new_shared_display_ready(&g, vec![(w, h, 32)], (w, h));
        let draw = || {
            driver.clear_color(0.2, 0.4, 0.6, 1.0);
            driver.clear(0x4000);
        };
        let area = framework::math::Rect::new(0, 0, w.cast_signed(), h.cast_signed());
        install(None);
        gs.set_alpha_layer(false);
        draw();
        crate::platform::compose_driver_frame(&gs, &driver, area);
        let old = gs.screen_rgba();
        let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        install(Some(comp.clone()));
        gs.set_alpha_layer(true);
        draw();
        let before = readback_count();
        crate::platform::compose_driver_frame(&gs, &driver, area);
        commit(&gs, true);
        assert_eq!(readback_count(), before, "no readback in the frame path");
        assert!(
            gs.with_screen_bits(|b, _, _, _| b.as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 0])).unwrap(),
            "holes"
        );
        assert_eq!(comp.read_composite(w, h), old, "the window shows the old frame");
        assert_eq!(shot(&gs, 1), old, "a shot at scale 1 is the old frame");
        install(None);
    }

    /// Vertex format 10 (xyz, colour bytes R G B A, uv), as `tests/driver_hidpi.rs`.
    fn quad(x0: f32, y0: f32, x1: f32, y1: f32, rgba: [u8; 4]) -> Vec<u8> {
        let mut b = Vec::new();
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
            for f in [x, y, 0.25] {
                b.extend_from_slice(&f32::to_le_bytes(f));
            }
            b.extend_from_slice(&rgba);
            for f in [0.0f32, 0.0] {
                b.extend_from_slice(&f.to_le_bytes());
            }
        }
        b
    }

    /// Behaviour: at render scale 2 a shot shows, under the GUI's holes, the 3D the game's own
    /// glReadPixels reads (the mean of each 2x2 block, which `TakeSnapshot` puts in a save's
    /// region thumbnail), whichever way it is asked for; and the shots of one frame are equal.
    /// Why: port-only plumbing (`HiDPI`, docs/ARCHITECTURE.md "Platform divergences"). Before, a
    /// planned shot composed its frame the old way (the 2x2 mean) and a Lua `shot` read the
    /// compositor at the logical size (one sample of each block): two results for one frame. A
    /// quad edge at half a back-buffer pixel makes the blocks along it differ.
    #[test]
    fn a_shot_at_scale_2_has_one_result_the_3d_glreadpixels_reads() {
        use graphic::simgl::driver::{GDriverInterface, gd};
        use graphic::wgpu_driver::compositor::{Compositor, SharedGpu};
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let (w, h) = (64u32, 48u32);
        let gs = av_win::graphic_bind::GGraphicSystem::install(w, h).expect("graphic system");
        let driver = graphic::wgpu_driver::WgpuDriver::new_shared_display_ready(&g, vec![(w, h, 32)], (w, h));
        driver.set_render_scale(2);
        let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        install(Some(comp.clone()));
        gs.set_alpha_layer(true);
        driver.clear_color(0.0, 0.0, 0.0, 1.0);
        driver.clear(0x4000);
        driver.disable(4);
        driver.disable(0);
        driver.disable(5);
        driver.disable(1);
        driver.blend_func(gd::blend::SRC_ALPHA, gd::blend::INV_SRC_ALPHA);
        driver.matrix_mode(0);
        driver.load_identity();
        let b = quad(4.5, 4.5, 20.5, 12.5, [200, 100, 50, 255]);
        // SAFETY: `b` holds the four vertices of format 10 and outlives the draw below.
        unsafe { driver.interleaved_arrays(10, 24, b.as_ptr()) };
        driver.draw_arrays(gd::prim::QUADS, 0, 4);
        let area = framework::math::Rect::new(0, 0, w.cast_signed(), h.cast_signed());
        crate::platform::compose_driver_frame(&gs, &driver, area);
        commit(&gs, true);
        let game = driver.read_pixels();
        let a = shot(&gs, 2);
        assert_eq!(a.len(), (w * h * 4) as usize);
        assert_eq!(a, shot(&gs, 2), "the shots of one frame are equal");
        let rgb = |v: &[u8]| v.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>();
        assert_eq!(rgb(&a), rgb(&game), "the shot's 3D is glReadPixels' (every pixel a hole here)");
        assert_ne!(
            rgb(&comp.read_composite(w, h)),
            rgb(&game),
            "the logical-size composite samples one pixel of each block: not the shot"
        );
        install(None);
    }

    /// The game screen of the performance audit (physical pixels) and its bytes.
    const SW: u32 = 2056;
    const SH: u32 = 1164;
    const SCREEN_BYTES: u64 = SW as u64 * SH as u64 * 4;

    /// One frame of the city view: the 3D under a hole over the whole screen, then the clock (bottom left,
    /// `clock` its colour) and, when `tooltip`, a tooltip (top right) painted over it, then the commit.
    fn city_frame<S: graphic::wgpu_driver::DriverSink>(
        gs: &av_win::graphic_bind::GGraphicSystem,
        driver: &graphic::wgpu_driver::WgpuDriver<S>,
        tooltip: bool,
        clock: u32,
    ) -> u64 {
        use av_win::draw::BufferInterface;
        use graphic::simgl::driver::GDriverInterface;
        driver.clear_color(0.2, 0.4, 0.6, 1.0);
        driver.clear(0x4000);
        let (w, h) = gs.physical_size();
        crate::platform::compose_driver_frame(gs, driver, Rect::new(0, 0, w.cast_signed(), h.cast_signed()));
        let screen = av_win::graphic_bind::GBuf(gs.screen());
        screen.fill(0xff00_0000 | clock, &Rect::new(4, 1140, 120, 1160), None);
        if tooltip {
            screen.fill(0xff20_4060, &Rect::new(1900, 4, 2040, 30), None);
        }
        commit(gs, true).expect("the frame path is on")
    }

    /// Behaviour (frame-path plumbing, the performance audit's case): the clock at the bottom left and a tooltip
    /// at the top right repainting on one city frame clear, compare and upload a few tiles of the 2056×1164
    /// screen, not the box between them (before: the damage and the hole clear were one bounding box, rows
    /// 4..1160 over the full width, 9.5 MB cleared and 9.5 MB compared each frame). The window shows exactly
    /// the frame a fresh compositor shows after a full upload: when the tooltip goes, nothing of it is left.
    #[test]
    fn far_apart_widgets_touch_two_percent_of_the_screen_and_show_the_same_frame() {
        use graphic::wgpu_driver::compositor::SharedGpu;
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let run = |frames: &[(bool, u32)]| {
            let gs = av_win::graphic_bind::GGraphicSystem::install(SW, SH).expect("graphic system");
            let driver = graphic::wgpu_driver::WgpuDriver::new_shared_display_ready(&g, vec![(SW, SH, 32)], (SW, SH));
            let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
            install_with(Some(comp.clone()), false);
            gs.set_alpha_layer(true);
            let mut last = Times::default();
            for &(tooltip, clock) in frames {
                let _ = take_times();
                city_frame(&gs, &driver, tooltip, clock);
                last = take_times();
            }
            let shadow_current = PATH.with_borrow_mut(|p| {
                let p = p.as_mut().unwrap();
                let mut missed = Vec::new();
                gs.with_screen_bits(|b, stride, w, h| dirty_tiles(&mut p.shadow, b, stride, w, h, &mut missed));
                missed.is_empty()
            });
            assert!(shadow_current, "every changed tile was compared");
            let shown = comp.read_composite(SW, SH);
            install(None);
            (last, shown)
        };
        // Steady state: both widgets repaint, the clock changes colour.
        let (t, _) = run(&[(true, 0x10), (true, 0x10), (true, 0x20)]);
        let touched = t.ui_cleared + t.ui_scanned;
        assert!(t.ui_bytes > 0 && t.ui_bytes <= t.ui_scanned, "{t:?}");
        assert!(touched * 100 < SCREEN_BYTES * 2, "cleared + compared {touched} bytes of {SCREEN_BYTES}: {t:?}");
        // The tooltip goes: the same frame as a run that never had it.
        let (_, a) = run(&[(true, 0x10), (true, 0x20), (false, 0x30)]);
        let (_, b) = run(&[(false, 0x30)]);
        assert!(a == b, "the window shows what a full upload of the same frame shows");
    }

    /// A city frame whose panel is a private buffer is presented this way: the screen's context clip is reset to the whole canvas, origin (0, 0), then the buffer is blitted to the panel's area.
    fn present_frame<S: graphic::wgpu_driver::DriverSink>(
        gs: &av_win::graphic_bind::GGraphicSystem,
        driver: &graphic::wgpu_driver::WgpuDriver<S>,
        panel: &std::rc::Rc<dyn av_win::draw::BufferInterface>,
        at: Rect,
    ) -> u64 {
        use av_win::draw::BufferInterface;
        use graphic::simgl::driver::GDriverInterface;
        driver.clear_color(0.2, 0.4, 0.6, 1.0);
        driver.clear(0x4000);
        let (w, h) = gs.physical_size();
        crate::platform::compose_driver_frame(gs, driver, Rect::new(0, 0, w.cast_signed(), h.cast_signed()));
        let screen = av_win::graphic_bind::GBuf(gs.screen());
        let ctx = screen.lock_context().expect("the screen's context");
        ctx.clip_reset();
        ctx.offset_absolute(av_win::types::Point::new(0, 0));
        ctx.blt(panel, &panel.get_buffer_area(), &at);
        screen.unlock_context();
        commit(gs, true).expect("the frame path is on")
    }

    /// Behaviour (frame-path plumbing, the city `sample`'s case): a panel presented from its private buffer every
    /// frame (`PlotPresent` resets the clip to the whole canvas first) clears and compares about its own area of
    /// the 2056×1164 screen, not the whole hole (before: the damage was the reset clip, so each frame cleared the
    /// whole 9.5 MB hole and compared the whole screen on the thread pool). An unchanged frame uploads nothing.
    /// The window shows byte for byte what a fresh compositor shows after one full upload of the same frame, for
    /// steady frames, a panel that moves, and a full-screen present.
    #[test]
    fn a_presented_panel_touches_its_own_area_and_shows_the_same_frame() {
        use av_win::draw::BufferInterface;
        use graphic::wgpu_driver::compositor::SharedGpu;
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let run = |frames: &[Rect], full_panel: bool| {
            let gs = av_win::graphic_bind::GGraphicSystem::install(SW, SH).expect("graphic system");
            let driver = graphic::wgpu_driver::WgpuDriver::new_shared_display_ready(&g, vec![(SW, SH, 32)], (SW, SH));
            let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
            install_with(Some(comp.clone()), false);
            gs.set_alpha_layer(true);
            let (pw, ph) = if full_panel { (SW, SH) } else { (300, 200) };
            let panel: std::rc::Rc<dyn BufferInterface> = std::rc::Rc::new(av_win::graphic_bind::GBuf(
                gs.draw_system
                    .create_private_buffer_scaled(
                        pw.cast_signed(),
                        ph.cast_signed(),
                        av_win::draw::color_type::XRGB8888,
                        1,
                    )
                    .unwrap(),
            ));
            panel.fill_all(panel.convert_rgb_value_to_native(180, 120, 30), None);
            panel.fill(panel.convert_rgb_value_to_native(10, 200, 90), &Rect::new(20, 20, 60, 50), None);
            let mut times = Vec::new();
            for &at in frames {
                let _ = take_times();
                present_frame(&gs, &driver, &panel, at);
                times.push(take_times());
            }
            let shown = comp.read_composite(SW, SH);
            install(None);
            (times, shown)
        };
        let at = Rect::new(900, 700, 1200, 900);
        let steady = [at, at, at, at];
        let (t, a) = run(&steady, false);
        let panel_bytes = 302 * 202 * 4;
        for (i, t) in t.iter().enumerate().skip(1) {
            assert!(t.ui_cleared <= panel_bytes * 2, "frame {i} cleared {} bytes: {t:?}", t.ui_cleared);
            assert!(t.ui_scanned * 100 < SCREEN_BYTES * 5, "frame {i} compared {} bytes: {t:?}", t.ui_scanned);
        }
        assert_eq!(t[3].ui_bytes, 0, "an unchanged frame uploads nothing: {:?}", t[3]);
        let (_, b) = run(&[at], false);
        assert!(a == b, "steady frames show what one full upload shows");
        // The panel moves: nothing of its old place is left.
        let moved = Rect::new(100, 80, 400, 280);
        let (_, c) = run(&[at, at, moved], false);
        let (_, d) = run(&[moved], false);
        assert!(c == d, "a moved panel shows what one full upload shows");
        // A full-screen present (a modal backdrop): the whole hole is painted, then cleared, every frame.
        let full = Rect::new(0, 0, SW.cast_signed(), SH.cast_signed());
        let (_, e) = run(&[at, full, full], true);
        let (_, f) = run(&[full], true);
        assert!(e == f, "a full-screen present shows what one full upload shows");
    }

    /// Behaviour (the city's ghost of a closed submenu, e.g. the Residential zoning submenu replaced by a shorter one): a tall submenu is on the UI layer over the 3D, then hidden, and a shorter submenu opens below its old top. The tall one's pixels reached the layer without being reported as painted (the leak class behind the ghost: a write past the damage wrappers, or a backing-store restore), so only `av_win::exposed` tells `stage_3d` they must go. With it, the UI layer holds zero pixels outside the short submenu, and the window shows what a run that never had the tall submenu shows. Without it (recording off), the ghost stays.
    /// Why: the 3D is redrawn over its whole view each frame, so a hidden window leaves nothing behind.
    #[test]
    fn a_hidden_tall_submenu_leaves_no_ghost_under_a_shorter_one() {
        use av_win::draw::BufferInterface;
        use av_win::win::{WinRef, Window, finish_new};
        use graphic::simgl::driver::GDriverInterface;
        use graphic::wgpu_driver::compositor::SharedGpu;
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let (w, h) = (320u32, 200u32);
        let tall = Rect::new(40, 20, 120, 180);
        let short = Rect::new(40, 110, 120, 180);
        let run = |record: bool, with_tall: bool| {
            let gs = av_win::graphic_bind::GGraphicSystem::install(w, h).expect("graphic system");
            let driver = graphic::wgpu_driver::WgpuDriver::new_shared_display_ready(&g, vec![(w, h, 32)], (w, h));
            let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
            install_with(Some(comp.clone()), false);
            gs.set_alpha_layer(true);
            av_win::exposed::set_enabled(false);
            let submenu: WinRef = finish_new(Window::new());
            submenu.init();
            submenu.set_area(tall.left, tall.top, tall.right, tall.bottom);
            submenu.show_window();
            let whole = Rect::new(0, 0, w.cast_signed(), h.cast_signed());
            let stage = || {
                driver.clear_color(0.2, 0.4, 0.6, 1.0);
                driver.clear(0x4000);
                crate::platform::compose_driver_frame(&gs, &driver, whole);
            };
            // Frame 1: the tall submenu reaches the layer unreported (the first commit uploads the whole screen).
            stage();
            gs.with_screen_bits(|b, stride, _, _| {
                for y in (tall.top.wrap::<usize>()..tall.bottom.wrap::<usize>()).filter(|_| with_tall) {
                    b[y * stride + tall.left.wrap::<usize>() * 4..y * stride + tall.right.wrap::<usize>() * 4]
                        .fill(0xc8);
                }
            });
            commit(&gs, true).expect("the frame path is on");
            // The tall submenu closes; frame 2 opens the short one below its old top.
            if !record {
                av_win::exposed::set_enabled(false);
            }
            submenu.hide_window();
            stage();
            av_win::graphic_bind::GBuf(gs.screen()).fill(0xff20_4060, &short, None);
            commit(&gs, true).expect("the frame path is on");
            let ghosts = gs
                .with_screen_bits(|b, stride, w, h| {
                    let mut n = 0;
                    for y in 0..h.cast_signed() {
                        for x in 0..w.cast_signed() {
                            let inside = x >= short.left && x < short.right && y >= short.top && y < short.bottom;
                            let i = y.wrap::<usize>() * stride + x.wrap::<usize>() * 4;
                            n += usize::from(!inside && b[i..i + 4] != [0; 4]);
                        }
                    }
                    n
                })
                .expect("screen bits");
            let shown = comp.read_composite(w, h);
            av_win::exposed::set_enabled(false);
            install(None);
            (ghosts, shown)
        };
        let (ghosts, shown) = run(true, true);
        assert_eq!(ghosts, 0, "no pixel of the closed submenu is left on the UI layer");
        assert!(shown == run(true, false).1, "the window shows what a run that never had the tall submenu shows");
        let (ghosts, _) = run(false, true);
        assert_eq!(ghosts, 80 * 90, "without the exposed areas the tall submenu's top stays (the ghost)");
    }

    /// A panel that fills its area through its draw context every frame, as the Mayor panel's widgets do.
    struct ContextPanel {
        win: av_win::win::Window,
    }
    impl av_win::win::WinInterface for ContextPanel {
        av_win::impl_win_plumbing!(win);
        fn on_paint(&self) -> bool {
            if let Some(dc) = self.get_draw_context() {
                let a = self.get_area();
                dc.set_color(0xFF60_6878);
                dc.fill(&Rect::new(0, 0, a.right - a.left, a.bottom - a.top));
            }
            true
        }
    }

    /// Behaviour (the classic road flyout sliced at the top in a tall full screen): on a 2056×1164 city screen the
    /// road button (centre 102, 612) opens the road catalog's tertiary menu frame above the Mayor panel, at
    /// 75, 489 – 204, 730. The frame stays inside the bounds the view gives it (10 pixels below the screen's top,
    /// 10 above the bottom panel's top) and inside the screen, and every pixel of it reaches the window: the window
    /// shows what a run that had the flyout open from its first (full) upload shows.
    /// Why: the frame blits its composed image through the screen's draw context at its own coordinates. Its damage
    /// was reported there (the screen's top-left corner), so only the rows the Mayor panel's damage covered (from its
    /// top's tile row down) were uploaded, and the flyout was cut along a tile row with the 3D above it. On a 768-row
    /// screen the misplaced rectangle merged with the panels' damage, which hid the bug.
    #[test]
    fn the_road_flyout_reaches_the_window_whole_on_a_tall_screen() {
        use av_win::draw::{GraphicSystemInterface, lock_flags};
        use av_win::win::{WinRef, Window, finish_new};
        use graphic::simgl::driver::GDriverInterface;
        use graphic::wgpu_driver::compositor::SharedGpu;
        const BOTTOM_PANEL_TOP: i32 = 952;
        let mayor_panel = Rect::new(4, 546, 161, 1034);
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let run = |open_late: bool| {
            let (wm, gs) = av_win::graphic_bind::setup(SW, SH).expect("graphic setup");
            let driver = graphic::wgpu_driver::WgpuDriver::new_shared_display_ready(&g, vec![(SW, SH, 32)], (SW, SH));
            let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
            install_with(Some(comp.clone()), false);
            gs.set_alpha_layer(true);
            let main = wm.get_main_window().expect("main window");
            let panel: WinRef = finish_new(ContextPanel { win: Window::new() });
            panel.init();
            panel.set_area(mayor_panel.left, mayor_panel.top, mayor_panel.right, mayor_panel.bottom);
            main.child_add(&panel);
            panel.show_window();
            // The road menu's frame: the catalog background image's layout, 4 road items (44×191 content).
            let image = gs.create_buffer().expect("a buffer");
            assert!(image.init(160, 100, av_win::draw::color_type::XRGB8888));
            if image.lock(lock_flags::WRITE_DISCARD) {
                image.fill_all(image.convert_rgb_value_to_native(0xB0, 0x80, 0xA8), None);
                image.unlock(lock_flags::WRITE_DISCARD);
            }
            let frame = av_ui::win_catalog_view::WinTertiaryMenuFrame::new();
            let fw: WinRef = frame.as_win_ref().expect("frame window");
            frame.set_background(Some(image), 53, 25, 80, 53, 4, 27, 29);
            let (top_bound, bottom_bound) = (10, BOTTOM_PANEL_TOP - 10);
            let open = || {
                main.child_add(&fw);
                frame.position(44, 191, 102, 612, top_bound, bottom_bound);
                fw.pull_to_front();
                fw.show_window();
            };
            let whole = Rect::new(0, 0, SW.cast_signed(), SH.cast_signed());
            let city_frame = || {
                driver.clear_color(0.2, 0.4, 0.6, 1.0);
                driver.clear(0x4000);
                crate::platform::compose_driver_frame(&gs, &driver, whole);
                wm.plot();
                commit(&gs, true).expect("the frame path is on");
            };
            if !open_late {
                open();
            }
            city_frame();
            if open_late {
                open();
            }
            city_frame();
            city_frame();
            let area = fw.get_area_absolute();
            let shadow_current = PATH.with_borrow_mut(|p| {
                let p = p.as_mut().unwrap();
                let mut missed = Vec::new();
                gs.with_screen_bits(|b, stride, w, h| dirty_tiles(&mut p.shadow, b, stride, w, h, &mut missed));
                missed.is_empty()
            });
            let shown = comp.read_composite(SW, SH);
            install(None);
            (area, shadow_current, shown)
        };
        let (area, shadow_current, late) = run(true);
        assert_eq!(area, Rect::new(75, 489, 204, 730), "the road flyout's place on the 2056×1164 screen");
        assert!(area.top >= 10 && area.bottom <= BOTTOM_PANEL_TOP - 10, "inside the view's vertical bounds: {area:?}");
        assert!(area.left >= 0 && area.right <= SW.cast_signed() && area.bottom <= SH.cast_signed(), "on the screen");
        assert!(shadow_current, "every tile the flyout changed was compared and uploaded");
        let (_, _, from_start) = run(false);
        assert!(late == from_start, "the window shows the whole flyout, as a full upload of the same frame does");
    }

    /// Behaviour (B0443 check, region view: no 3D view, `show_3d` false, no hole): two far-apart repaints are
    /// compared and uploaded as their own tiles and every changed tile reaches the window, in commit order; a
    /// commit with nothing written uploads nothing. Region frames go through `commit` only.
    #[test]
    fn region_frames_upload_every_changed_tile_and_nothing_else() {
        use av_win::draw::BufferInterface;
        use graphic::wgpu_driver::compositor::SharedGpu;
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let gs = av_win::graphic_bind::GGraphicSystem::install(SW, SH).expect("graphic system");
        let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        install_with(Some(comp.clone()), false);
        gs.set_alpha_layer(true);
        let screen = av_win::graphic_bind::GBuf(gs.screen());
        screen.fill(0xff30_3030, &Rect::new(0, 0, SW.cast_signed(), SH.cast_signed()), None);
        commit(&gs, false);
        let _ = take_times();
        for i in 0..3u32 {
            screen.fill(0xff00_0000 | (i * 40), &Rect::new(10, 1100, 300, 1150), None);
            screen.fill(0xff00_4000 | (i * 40), &Rect::new(1700, 10, 2000, 40), None);
            commit(&gs, false);
            let t = take_times();
            assert!(t.ui_bytes > 0, "frame {i}: the change is uploaded");
            assert!(t.ui_scanned * 100 < SCREEN_BYTES * 2, "frame {i}: compared {} bytes", t.ui_scanned);
        }
        commit(&gs, false);
        assert_eq!(take_times().ui_bytes, 0, "nothing written, nothing uploaded");
        let shown = comp.read_composite(SW, SH);
        let fresh = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        install_with(Some(fresh.clone()), false);
        commit(&gs, false);
        assert!(shown == fresh.read_composite(SW, SH), "the incremental uploads equal one full upload");
        install(None);
    }

    /// Behaviour (render-thread plumbing, W3.2): with the worker the window shows, frame by frame, what the inline
    /// path shows (city frames, a region frame with no 3D, a resize of the screen), the frame numbers `commit`
    /// returns are the compositor's, and the steady state allocates no screen buffer (the pool is not starved
    /// by the queue).
    #[test]
    fn the_render_thread_shows_the_inline_frames() {
        use av_win::draw::BufferInterface;
        use graphic::wgpu_driver::compositor::SharedGpu;
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let run = |worker: bool| {
            let gs = av_win::graphic_bind::GGraphicSystem::install(SW, SH).expect("graphic system");
            let driver = graphic::wgpu_driver::WgpuDriver::new_shared_display_ready(&g, vec![(SW, SH, 32)], (SW, SH));
            let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
            install_with(Some(comp.clone()), worker);
            gs.set_alpha_layer(true);
            let mut out = Vec::new();
            for i in 0..6u32 {
                let seq = city_frame(&gs, &driver, i % 2 == 0, i * 30);
                out.push((seq, shot(&gs, 1)));
            }
            // A region frame (no 3D), then a smaller screen.
            av_win::graphic_bind::GBuf(gs.screen()).fill(0xff40_5060, &Rect::new(100, 100, 400, 300), None);
            let seq = commit(&gs, false).unwrap();
            out.push((seq, shot(&gs, 1)));
            assert!(gs.resize_screen(1600, 900));
            av_win::graphic_bind::GBuf(gs.screen()).fill(0xff70_2010, &Rect::new(0, 0, 1600, 900), None);
            let seq = commit(&gs, false).unwrap();
            out.push((seq, shot(&gs, 1)));
            if worker {
                let pooled =
                    PATH.with_borrow(|p| lock(&p.as_ref().unwrap().worker.as_ref().unwrap().shared.pool).len());
                assert!((1..=Worker::POOL).contains(&pooled), "{pooled} buffers kept");
            }
            install(None);
            out
        };
        let inline = run(false);
        let threaded = run(true);
        assert_eq!(inline.len(), threaded.len());
        for (i, ((sa, a), (sb, b))) in inline.iter().zip(&threaded).enumerate() {
            assert_eq!(sa, sb, "frame {i}: the frame number");
            assert!(a == b, "frame {i}: the window shows the same frame");
        }
    }

    /// Behaviour (load screen): `commit_progress` shows the repainted load screen in the window at once, as the whole UI layer with no 3D. The next normal commit, with nothing new written to the GUI screen, uploads the whole screen again, so the window shows exactly what a fresh compositor shows after a full upload: no load-screen pixel survives where the GUI did not repaint. Inline and with the render worker.
    #[test]
    fn progress_commit_shows_the_load_screen_and_the_next_commit_uploads_the_whole_ui() {
        use av_win::draw::BufferInterface;
        use graphic::wgpu_driver::compositor::SharedGpu;
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let (w, h) = (320u32, 200u32);
        for worker in [false, true] {
            let gs = av_win::graphic_bind::GGraphicSystem::install(w, h).expect("graphic system");
            let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
            install_with(Some(comp.clone()), worker);
            gs.set_alpha_layer(true);
            let screen = av_win::graphic_bind::GBuf(gs.screen());
            screen.fill(0xff30_3030, &Rect::new(0, 0, w.cast_signed(), h.cast_signed()), None);
            screen.fill(0xff00_8000, &Rect::new(10, 10, 60, 40), None);
            let first = commit(&gs, false).expect("the path is on");
            let _ = take_times();
            // The load screen: opaque blue with one white pixel.
            let mut load = [0xc0u8, 0x40, 0x10, 0xff].repeat((w * h) as usize);
            load[(5 * w as usize + 7) * 4..][..4].copy_from_slice(&[0xff; 4]);
            assert_eq!(commit_progress(&load[..10], w, h), None, "short bytes are refused");
            let seq = commit_progress(&load, w, h).expect("the path is on");
            assert!(seq > first, "worker {worker}: a new frame");
            let shown = comp.read_composite(w, h);
            let rgb = |v: &[u8], i: usize| [v[i * 4], v[i * 4 + 1], v[i * 4 + 2]];
            assert_eq!(rgb(&shown, 0), [0x10, 0x40, 0xc0], "worker {worker}: the load screen is shown");
            assert_eq!(rgb(&shown, 5 * w as usize + 7), [0xff; 3]);
            assert!(PATH.with_borrow(|p| p.as_ref().unwrap().shadow.is_empty()), "the shadow is invalidated");
            // Loading done: the present tick commits again with nothing new on the GUI screen.
            let next = commit(&gs, false).expect("the path is on");
            assert!(next > seq, "worker {worker}: the numbering follows the compositor's");
            sync();
            assert_eq!(take_times().ui_bytes, u64::from(w * h * 4), "worker {worker}: the whole UI is uploaded");
            let after = comp.read_composite(w, h);
            let fresh = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
            install_with(Some(fresh.clone()), false);
            commit(&gs, false);
            assert!(after == fresh.read_composite(w, h), "worker {worker}: nothing of the load screen is left");
            install(None);
        }
    }

    /// Behaviour (load screen): a HUD layer left up by the screen that is closing (opaque, over the UI) is dropped by
    /// `commit_progress`, so the window shows the load screen alone.
    /// Why: port-only; the region's HUD would otherwise stay frozen over the loading screen.
    #[test]
    fn progress_commit_drops_the_hud_layer() {
        use graphic::wgpu_driver::compositor::{HudFrame, SharedGpu};
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let (w, h) = (64u32, 48u32);
        let _gs = av_win::graphic_bind::GGraphicSystem::install(w, h).expect("graphic system");
        let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        install_with(Some(comp.clone()), false);
        let hud = [0x00u8, 0xff, 0x00, 0xff].repeat((w * h) as usize);
        comp.set_hud(Some(&HudFrame { width: w, height: h, rgba: &hud, dirty: None }));
        comp.set_hud_over_ui(true);
        assert!(comp.has_hud());
        let load = [0xc0u8, 0x40, 0x10, 0xff].repeat((w * h) as usize);
        commit_progress(&load, w, h).expect("the path is on");
        assert!(!comp.has_hud(), "the HUD layer is gone");
        let shown = comp.read_composite(w, h);
        assert!(shown.chunks(4).all(|px| px[..3] == [0x10, 0x40, 0xc0]), "the load screen alone is shown");
        install(None);
    }

    /// Behaviour (render-thread teardown hazard): a compositor call that panics on the worker is re-raised on the
    /// game thread at its next wait, instead of leaving the job counted forever and hanging `sync`; dropping the
    /// worker after that does not hang either.
    #[test]
    fn a_panic_on_the_render_thread_reaches_the_game_thread() {
        use graphic::wgpu_driver::compositor::SharedGpu;
        let g = SharedGpu::headless().expect("a wgpu adapter");
        let comp = Arc::new(Compositor::new(g.device.clone(), g.queue.clone()));
        let mut w = Worker::new(comp).expect("a worker");
        w.send(Job::Commit { ui: None, show_3d: false });
        w.wait_idle();
        assert_eq!(w.last_seq(), 1);
        w.send(Job::Panic);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.wait_idle()));
        assert!(r.is_err(), "the panic is re-raised");
        let r =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.send(Job::Commit { ui: None, show_3d: false })));
        assert!(r.is_err(), "a dead worker takes no more jobs");
        drop(w);
    }

    /// Behaviour: players get the window's scale; an automated run renders at 1.
    /// Why: port-only (`HiDPI` owner decision 2026-11-20; automated runs must not depend on the display).
    #[test]
    fn automated_runs_render_at_scale_1() {
        assert_eq!(render_scale(2.0, false), 2);
        assert_eq!(render_scale(1.0, false), 1);
        assert_eq!(render_scale(7.0, false), 4);
        assert_eq!(render_scale(1.25, false), 1);
        assert_eq!(render_scale(1.5, false), 1);
        assert_eq!(render_scale(1.75, false), 2);
        assert_eq!(render_scale(2.5, false), 2);
        assert_eq!(render_scale(0.5, false), 1);
        let _v = framework::vanilla::force_vanilla(true);
        assert_eq!(render_scale(2.0, false), 1);
        assert_eq!(render_scale(2.0, true), 1);
        assert_eq!(render_scale(1.0, true), 1);
    }

    /// Behaviour: the 3D target never holds more than a quarter more pixels than the window's drawable: a
    /// 2560x1440 screen on a 4112x2580 surface at 2x (5120x2880, 1.39 times the surface) renders at 1, while a
    /// 1600x1200 screen on it, a windowed Retina window and the notched full screen (2x is 3% over the surface below
    /// the camera housing) keep 2; a large factor steps down to the largest scale that fits; an unknown surface
    /// keeps the window's scale. `AVENUE_RENDER_SCALE=1..4` wins over the factor and the cap; anything else is no
    /// override. An automated run and vanilla mode stay at 1 whatever is asked.
    /// Why: supersampling past the drawable cost 4x the GPU fill rate for no pixel on the display (W401 audit).
    #[test]
    fn the_3d_is_never_supersampled_past_the_surface() {
        let fit = |canvas, surface, factor| effective_render_scale(canvas, surface, factor, false, None);
        assert_eq!(fit((2560, 1440), (4112, 2580), 2.0), 1);
        assert_eq!(fit((1600, 1200), (4112, 2580), 2.0), 2);
        assert_eq!(fit((1024, 768), (2048, 1536), 2.0), 2);
        assert_eq!(fit((1512, 982), (3024, 1900), 2.0), 2);
        assert_eq!(fit((640, 480), (1920, 1440), 7.0), 3);
        assert_eq!(fit((640, 480), (5120, 3840), 7.0), 4);
        assert_eq!(fit((2560, 1440), (0, 0), 2.0), 2);
        assert_eq!(fit((2560, 1440), (2560, 1440), 1.0), 1);
        assert_eq!(effective_render_scale((2560, 1440), (4112, 2580), 2.0, false, Some(2)), 2);
        assert_eq!(effective_render_scale((1024, 768), (2048, 1536), 2.0, false, Some(1)), 1);
        assert_eq!(effective_render_scale((1024, 768), (2048, 1536), 2.0, true, Some(2)), 1);
        assert_eq!(render_scale_override(Some("2")), Some(2));
        assert_eq!(render_scale_override(Some(" 3 ")), Some(3));
        assert_eq!(render_scale_override(Some("4")), Some(4));
        for bad in [None, Some(""), Some("0"), Some("5"), Some("auto"), Some("1.5")] {
            assert_eq!(render_scale_override(bad), None, "{bad:?}");
        }
        let _v = framework::vanilla::force_vanilla(true);
        assert_eq!(effective_render_scale((1024, 768), (4096, 3072), 2.0, false, Some(4)), 1);
    }

    /// Behaviour: the live frame path re-scales the 3D only in a non-deterministic run whose window was noted
    /// (surface and scale factor); then it is the effective scale of the driver's canvas on that surface.
    /// Why: a deterministic run keeps the scale it was recorded with; until the presenter noted the window, the
    /// front end's own scale stands.
    #[test]
    fn the_live_scale_follows_the_noted_window_only_outside_deterministic_runs() {
        let window = Some(((4112, 2580), 2.0));
        assert_eq!(live_render_scale_with(false, window, (2560, 1440), false, None), Some(1));
        assert_eq!(live_render_scale_with(false, window, (1600, 1200), false, None), Some(2));
        assert_eq!(live_render_scale_with(false, window, (2560, 1440), false, Some(2)), Some(2));
        assert_eq!(live_render_scale_with(true, window, (2560, 1440), false, None), None);
        assert_eq!(live_render_scale_with(false, None, (2560, 1440), false, None), None);
    }

    #[test]
    fn budget_is_the_full_default_when_deterministic_or_uncapped() {
        assert_eq!(sim_budget_us(Some(8333), 1000.0, true), SIM_BUDGET_DEFAULT_US);
        assert_eq!(sim_budget_us(None, 1000.0, false), SIM_BUDGET_DEFAULT_US);
    }

    #[test]
    fn budget_leaves_the_spare_time_of_a_120_fps_frame() {
        // 8333 - 4500 - 1500 = 2333
        assert_eq!(sim_budget_us(Some(8333), 4500.0, false), 2333);
        // A cheap frame is capped at the maximum.
        assert_eq!(sim_budget_us(Some(8333), 1000.0, false), SIM_BUDGET_MAX_US);
    }

    #[test]
    fn budget_never_starves_the_simulation() {
        assert_eq!(sim_budget_us(Some(8333), 20_000.0, false), SIM_BUDGET_MIN_US);
        assert_eq!(sim_budget_us(Some(2000), 0.0, false), SIM_BUDGET_MIN_US);
    }

    #[test]
    fn an_uncapped_frame_keeps_a_sane_budget_floor() {
        assert_eq!(sim_budget_us(Some(1000), 0.0, false), SIM_BUDGET_UNCAPPED_MIN_US);
        assert_eq!(sim_budget_us(Some(1000), 30_000.0, false), SIM_BUDGET_UNCAPPED_MIN_US);
        // A capped frame can still go down to the plain minimum.
        assert_eq!(sim_budget_us(Some(8333), 30_000.0, false), SIM_BUDGET_MIN_US);
    }

    #[test]
    fn vanilla_mode_bypasses_the_throttle() {
        let _v = framework::vanilla::force_vanilla(true);
        assert_eq!(sim_budget_us(Some(8333), 30_000.0, false), SIM_BUDGET_DEFAULT_US);
        assert_eq!(sim_budget_us(Some(1000), 30_000.0, false), SIM_BUDGET_DEFAULT_US);
    }

    #[test]
    fn a_stalled_frame_does_not_pin_the_budget_at_the_minimum() {
        let mut e = RenderEma::default();
        assert_eq!(e.note_frame(3000.0), Some(3000.0));
        // A tab switch: `stage_3d` ran, `commit` came a second later.
        assert_eq!(e.note_frame(1_000_000.0), Some(3000.0));
        assert_eq!(e.note_frame(f32::NAN), Some(3000.0));
        assert_eq!(sim_budget_us(Some(8333), e.note_frame(3000.0).unwrap(), false), SIM_BUDGET_MAX_US);
        // Without any earlier frame a stall gives nothing at all.
        assert_eq!(RenderEma::default().note_frame(500_000.0), None);
    }

    #[test]
    fn render_ema_starts_at_the_first_sample_and_follows_slowly() {
        let mut e = RenderEma::default();
        assert_eq!(e.note(4000.0), 4000.0);
        let v = e.note(5000.0);
        assert!((v - 4200.0).abs() < 0.01, "{v}");
    }

    #[test]
    fn percentiles_of_samples() {
        let mut v: Vec<f64> = (1..=100).map(f64::from).collect();
        let (p50, p99, max, mean) = percentiles(&mut v);
        assert_eq!((p50.round(), p99, max), (51.0, 99.0, 100.0));
        assert!((mean - 50.5).abs() < 1e-9);
    }
}
