//! The window's presenter: the compositor's frame (`graphic::wgpu_driver::compositor`, the UI
//! layer over the 3D) drawn into the winit window's surface. Platform plumbing of the front
//! end, in place of the game's screen buffer present done by the original's display layer.
//!
//! The device is the one the game thread's driver draws with ([`SharedGpu`], made here against
//! the window's surface and handed to the game thread), so the 3D frame never leaves the GPU.
//!
//! This exists only in Avenue, for frame pacing: the surface presents with Mailbox when the
//! platform has it (no tearing, no wait for the display), else Immediate, else Fifo;
//! `AVENUE_VSYNC=1` asks for Fifo (the display's rate, matching the original's buffer swap), which is also the Mac's
//! default unless the frame cap is off or above 120 fps ([`resolve_vsync`]). The game's simulation timing is its
//! own and is not touched by the presentation rate.
//!
//! In live play the game's screen keeps its aspect ratio on a window of another one (pillarboxed or letterboxed,
//! [`SurfaceMap`]); `AVENUE_STRETCH=1` stretches it over the whole window as automated and deterministic runs do.
//! `AVENUE_FRAME_LOG_RAW=<path>` appends one CSV row per shown present ([`RawFrameLog`]).
//!
//! In live play (the decoupled display period, never in an automated or deterministic run) the frames are presented
//! by a thread of their own ([`Presentation::start_thread`]): it waits for each commit of the game thread and
//! presents it, so a slow present never holds the window thread's input and a busy window thread never holds the
//! frames. The surface is still configured only by the window thread (its layer belongs to the window), under the
//! same lock as the presents ([`Turnstile`]), so a resize or a new device never races a present.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use avenue::platform::fps_hud::{FpsHud, HudMode, ViewInfo};
use framework::cast::*;
use graphic::wgpu_driver::compositor::{Compositor, SharedGpu};
use winit::window::Window;

/// The surface's frame latency while the present thread runs ([`live_frame_latency`]).
const LIVE_FRAME_LATENCY: u32 = live_frame_latency(cfg!(target_os = "macos"));
/// How often the raw frame log's buffered rows reach its file ([`RawFrameLog`]).
const RAW_FLUSH_PERIOD: Duration = Duration::from_secs(1);
/// The raw frame log's buffer: a second of rows at a few thousand presents a second fits, so the rows reach the
/// file once a second, not once a frame.
const RAW_BUFFER: usize = 256 * 1024;

/// The surface's `desired_maximum_frame_latency` while the present thread runs: 2 on Metal, the most wgpu's Metal
/// backend takes (the layer then keeps three drawables; asking for more was silently clamped), 3 on DX12 and
/// Vulkan, which queue up to three frames ahead of the display.
pub const fn live_frame_latency(is_macos: bool) -> u32 {
    if is_macos { 2 } else { 3 }
}

/// Whether the canvas is shown at its own aspect ratio on a surface of another one, centered with black bars
/// ([`SurfaceMap::viewport`]): in live play only (a `deterministic` or `automated` run keeps the stretch it was
/// recorded with), unless `AVENUE_STRETCH=1` (`stretch`) asks for the whole surface.
pub fn aspect_fit_wanted(stretch: Option<&str>, deterministic: bool, automated: bool) -> bool {
    !deterministic && !automated && stretch.map(str::trim) != Some("1")
}

/// Whether the window shows the canvas at its own aspect ([`aspect_fit_wanted`]): set when the presentation is
/// made, read by both the compositor's viewport and the cursor's map ([`SurfaceMap`]), so what is shown and what is
/// hit always agree. Off (the whole surface) until then.
static FIT_ASPECT: AtomicBool = AtomicBool::new(false);
/// How long the present thread waits for a commit before it looks at its stop switch again (a stop also wakes it).
const PRESENT_WAIT: Duration = Duration::from_millis(100);
/// How long a stop waits for the present thread to end.
const PRESENT_STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// Whether the present thread runs ([`Presentation::start_thread`]): the game thread's pacing reads it.
static PRESENT_THREAD: AtomicBool = AtomicBool::new(false);

/// Whether the frames are presented by the present thread now.
pub fn present_thread_running() -> bool {
    PRESENT_THREAD.load(Ordering::Acquire)
}

/// Whether the frames are presented by a thread of their own: only in live play (`decoupled`, the display period
/// that no automated run has) and never in a `deterministic` run, unless `AVENUE_PRESENT_THREAD=0` (`switch`)
/// keeps them on the window thread.
pub fn present_thread_wanted(decoupled: bool, deterministic: bool, switch: Option<&str>) -> bool {
    decoupled && !deterministic && switch.map(str::trim) != Some("0")
}

/// How many frames the game thread may run ahead of the one the window last took (`Compositor::wait_shown`): one
/// in automated and deterministic runs (the cadence their scenarios were recorded with), two in live play with the
/// presents on the window thread (a short hiccup of that thread does not stall the game thread), three with the
/// present thread (the surface queues up to three frames).
pub fn pacing_behind(decoupled: bool, present_thread: bool, deterministic: bool) -> u64 {
    match (decoupled && !deterministic, present_thread) {
        (false, _) => 1,
        (true, false) => 2,
        (true, true) => 3,
    }
}

/// What one shown present cost, phase by phase (`AVENUE_FRAME_LOG`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentPhases {
    /// Waiting for the surface's next texture.
    pub acquire: Duration,
    /// The compositor's draw of the frame, with the frame's one submission.
    pub render: Duration,
    /// The frame-rate readout over it (encoded into the frame's command encoder).
    pub hud: Duration,
    /// The queue's present of the texture.
    pub present: Duration,
}

/// How one present went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presented {
    /// The frame is on the window.
    Shown(PresentPhases),
    /// The surface gave no texture (minimized, occluded) or refused its configure; the frame was marked taken.
    Skipped,
    /// The surface must be configured first (outdated, lost, a new device), which only the window thread does
    /// ([`Presenter::maintain`]); the frame was marked taken.
    NeedsConfigure,
}

pub struct Presenter {
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    config: wgpu::SurfaceConfiguration,
    pub gpu: SharedGpu,
    pub compositor: Arc<Compositor>,
    /// A configure of `config` was refused and is retried at the next present ([`Presenter::configure`]).
    unconfigured: bool,
    /// The present thread found the surface outdated or lost; the window thread configures it again
    /// ([`Presenter::maintain`]).
    stale: bool,
    /// The window the surface is on, for the Direct-to-Display line of the log ([`Presenter::log_display`]).
    window: Arc<Window>,
    /// Whether presents wait for the vertical blank ([`resolve_vsync`]).
    vsync: bool,
}

impl Presenter {
    // The caller hands over its own `Arc` clone; the signature is shared with other call sites.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "public constructor; changing the signature would touch every caller"
    )]
    pub fn new(window: Arc<Window>) -> Presenter {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance.create_surface(window.clone()).expect("surface");
        let gpu = SharedGpu::new(instance, Some(&surface)).expect("a wgpu adapter and device");
        let size = window.inner_size();
        let mut config =
            surface.get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1)).expect("surface config");
        let caps = surface.get_capabilities(&gpu.adapter);
        if let Some(f) = caps.formats.iter().find(|f| !f.is_srgb()) {
            config.format = *f;
        }
        let vsync = resolve_vsync(
            std::env::var("AVENUE_VSYNC").ok().as_deref(),
            std::env::var("AVENUE_MAX_FPS").ok().as_deref(),
            cfg!(target_os = "macos"),
        );
        config.present_mode = present_mode(&caps.present_modes, vsync);
        // The GL window of the Mac is opaque.
        if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            config.alpha_mode = wgpu::CompositeAlphaMode::Opaque;
        }
        config.desired_maximum_frame_latency = 2;
        surface.configure(&gpu.device, &config);
        let compositor = Arc::new(Compositor::new(gpu.device.clone(), gpu.queue.clone()));
        let presenter = Presenter {
            surface,
            adapter: gpu.adapter.clone(),
            device: gpu.device.clone(),
            config,
            gpu,
            compositor,
            unconfigured: false,
            stale: false,
            window,
            vsync,
        };
        presenter.log_display();
        presenter
    }

    /// The log's line on the surface against the display: present mode, surface size, the display mode's size,
    /// how the window is full screen, and whether the surface can be scanned out directly
    /// ([`direct_to_display_eligible`]). Called by the window thread only (the window is asked how it is full screen).
    fn log_display(&self) {
        let c = &self.config;
        let (label, mode) = display_mode(&self.window);
        let surface = (c.width, c.height);
        framework::av_info!(
            "engine",
            "present mode {:?} (surface {}x{}, display mode {}, {:?}), full screen {}, direct-to-display eligible: {}",
            c.present_mode,
            c.width,
            c.height,
            mode.map_or_else(|| "unknown".to_owned(), |(w, h)| format!("{w}x{h}")),
            c.format,
            label,
            direct_to_display_eligible(c.alpha_mode, c.usage, c.present_mode, self.vsync, surface, mode)
        );
    }

    /// The surface's size in pixels: what the compositor stretches the game's screen over at every present.
    pub fn surface_size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// The GPU the presenter draws with (its name and backend for the frame-rate readout).
    pub fn adapter_info(&self) -> wgpu::AdapterInfo {
        self.adapter.get_info()
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w > 0 && h > 0 && (w, h) != (self.config.width, self.config.height) {
            self.config.width = w;
            self.config.height = h;
            self.configure();
            self.log_display();
        }
    }

    /// How many frames the surface may queue ahead of the display; the surface is configured again when it changed.
    pub fn set_frame_latency(&mut self, frames: u32) {
        if self.config.desired_maximum_frame_latency != frames {
            self.config.desired_maximum_frame_latency = frames;
            self.configure();
        }
    }

    /// Configures the surface with `config`; false when wgpu refused it. The device is shared
    /// with the game thread's driver, and wgpu's configure waits for the GPU to go idle and
    /// fails (`GpuWaitTimeout`, a validation error the default handler turns into a panic) when
    /// another thread submitted during that wait: every `AVENUE_BACKGROUND` run died that way, its
    /// minimized window reconfigured at each present (integ-11 smoke). The error is caught on
    /// this thread's error scope (wgpu's scopes are per thread, so the driver's own errors are
    /// not), and the configure is tried again at the next present; no frame is acquired before.
    fn configure(&mut self) -> bool {
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        self.surface.configure(&self.device, &self.config);
        let error = pollster::block_on(scope.pop());
        if let Some(e) = &error
            && !self.unconfigured
        {
            framework::av_error!("engine", "surface configure refused, retried at the next present: {e}");
        }
        self.unconfigured = error.is_some();
        !self.unconfigured
    }

    /// The surface follows `device` (the driver's, made anew after a loss), keeping its format when the surface
    /// still offers it. The caller configures.
    fn adopt_device(&mut self, device: wgpu::Device) {
        self.device = device;
        let caps = self.surface.get_capabilities(&self.adapter);
        if !caps.formats.contains(&self.config.format)
            && let Some(f) = caps.formats.first()
        {
            self.config.format = *f;
        }
    }

    /// The window thread, for the present thread ([`Presented::NeedsConfigure`]): the surface follows a device the
    /// driver made anew, and is configured again when it was outdated or lost or a configure was refused. True when
    /// the surface is configured.
    pub fn maintain(&mut self) -> bool {
        let (device, _) = self.compositor.device();
        let changed = device != self.device;
        if changed {
            self.adopt_device(device);
        }
        if changed || self.stale || self.unconfigured {
            self.stale = false;
            return self.configure();
        }
        true
    }

    /// Draws the compositor's last committed frame into the window, then the frame-rate readout over it (nothing
    /// when it is off), both in one command buffer submitted once. When the surface gives no texture (minimized,
    /// occluded, being reconfigured) the frame is marked taken (`Compositor::skip`) so the game thread's pacing
    /// goes on.
    ///
    /// `configure`: whether this thread configures the surface when it must (the window thread). The present
    /// thread does not (the surface's layer belongs to the window, and a configure waits for the shared device to
    /// go idle): it returns [`Presented::NeedsConfigure`] instead and the window thread calls
    /// [`Presenter::maintain`].
    ///
    /// `canvas`: the game's screen, shown in its [`SurfaceMap::viewport`] of the surface.
    pub fn present(&mut self, hud: &mut FpsHud, configure: bool, canvas: (u32, u32)) -> Presented {
        let (device, queue) = self.compositor.device();
        if configure {
            // A device made anew by the driver after a loss: the surface follows it.
            if device != self.device {
                self.adopt_device(device);
                self.configure();
            }
            if self.unconfigured && !self.configure() {
                self.compositor.skip();
                return Presented::Skipped;
            }
        } else if device != self.device || self.unconfigured || self.stale {
            self.compositor.skip();
            return Presented::NeedsConfigure;
        }
        let t0 = Instant::now();
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            other => {
                let stale = needs_configure(&other);
                if stale && configure {
                    self.configure();
                }
                self.compositor.skip();
                if stale && !configure {
                    self.stale = true;
                    return Presented::NeedsConfigure;
                }
                return Presented::Skipped;
            }
        };
        let acquired = Instant::now();
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        // The composite and the readout over it: one command encoder, one submission.
        let (format, size) = (self.config.format, (self.config.width, self.config.height));
        let viewport = SurfaceMap { surface: size, canvas }.viewport();
        let mut readout = Duration::ZERO;
        self.compositor.render_in(&view, format, size, viewport, |enc| {
            let t = Instant::now();
            hud.draw(&self.device, &queue, enc, &view, format, size);
            readout = t.elapsed();
        });
        let drawn = Instant::now();
        queue.present(frame);
        Presented::Shown(PresentPhases {
            acquire: acquired - t0,
            render: (drawn - acquired).saturating_sub(readout),
            hud: readout,
            present: drawn.elapsed(),
        })
    }
}

/// The window's presenter with what each present draws over the frame or records: the frame-rate readout, the
/// view it describes, and the present log.
pub struct Screen {
    presenter: Presenter,
    hud: FpsHud,
    /// The game's screen, in game pixels.
    canvas: (u32, u32),
    /// The window's scale factor.
    scale: f64,
    log: Option<PresentLog>,
    /// `AVENUE_FRAME_LOG_RAW`: every shown present's row.
    raw: Option<RawFrameLog<std::fs::File>>,
}

impl Screen {
    /// One present, the frame-rate readout counted and drawn over it, logged with `AVENUE_FRAME_LOG`.
    fn present(&mut self, configure: bool) -> Presented {
        let t0 = Instant::now();
        if self.hud.mode() != HudMode::Off {
            if self.hud.wants_adapter() {
                let info = self.presenter.adapter_info();
                self.hud.set_adapter(info.name, info.backend.to_str());
            }
            let view = ViewInfo { canvas: self.canvas, surface: self.presenter.surface_size(), scale: self.scale };
            self.hud.begin_frame(t0, view);
        }
        let presented = self.presenter.present(&mut self.hud, configure, self.canvas);
        if let Presented::Shown(p) = presented {
            self.hud.note_present(p.acquire, p.render + p.hud);
        }
        if let Some(raw) = self.raw.as_mut() {
            raw.add(t0, presented);
        }
        if let Some(line) = self.log.as_mut().and_then(|log| log.add(t0, Instant::now(), presented)) {
            avenue::platform::frame::frame_log_line(&line);
        }
        presented
    }
}

/// A lock the window thread always gets its turn at. The present thread takes it for each present and takes it
/// again as soon as the next frame is committed; an unfair lock could hand it back to the present thread every
/// time and hold a resize's configure for many frames. Here a window thread that waits for the lock stops the
/// present thread from starting another present, so it waits at most for the one under way.
pub struct Turnstile<T> {
    value: Mutex<T>,
    /// Window-thread callers waiting for or holding the lock.
    waiting: Mutex<u32>,
    open: Condvar,
}

impl<T> Turnstile<T> {
    pub fn new(value: T) -> Turnstile<T> {
        Turnstile { value: Mutex::new(value), waiting: Mutex::new(0), open: Condvar::new() }
    }

    fn lock_value(&self) -> MutexGuard<'_, T> {
        self.value.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The window thread: `f` on the value, ahead of the present thread's next turn.
    pub fn window<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        *self.waiting.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        // Dropped after the value's guard (reverse order), so the present thread's turn comes after the unlock; a
        // panic in `f` leaves the count too.
        let _leave = Leave(self);
        let mut value = self.lock_value();
        f(&mut value)
    }

    /// The present thread: `f` on the value once no window-thread caller waits for it.
    pub fn present<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        {
            let waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
            let _open = self.open.wait_while(waiting, |n| *n > 0).unwrap_or_else(PoisonError::into_inner);
        }
        f(&mut self.lock_value())
    }
}

/// A window-thread caller of a [`Turnstile`] leaving it: the present thread may take its next turn.
struct Leave<'a, T>(&'a Turnstile<T>);

impl<T> Drop for Leave<'_, T> {
    fn drop(&mut self) {
        *self.0.waiting.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.open.notify_all();
    }
}

/// The present thread's loop: `step` runs once for every frame committed after the last one shown
/// (`Compositor::wait_committed`) and once for each [`PresentThread::redraw`], until [`PresentThread::stop`].
pub struct PresentThread {
    compositor: Arc<Compositor>,
    stop: Arc<AtomicBool>,
    redraw: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    /// Disconnected when the loop ended, by a stop or a panic.
    ended: Receiver<()>,
}

impl PresentThread {
    pub fn spawn(
        compositor: Arc<Compositor>,
        mut step: impl FnMut() + Send + 'static,
    ) -> std::io::Result<PresentThread> {
        let stop = Arc::new(AtomicBool::new(false));
        let redraw = Arc::new(AtomicBool::new(false));
        let (ended_tx, ended) = std::sync::mpsc::channel::<()>();
        let (c, stopped, redraws) = (Arc::clone(&compositor), Arc::clone(&stop), Arc::clone(&redraw));
        let handle = std::thread::Builder::new().name("present".into()).spawn(move || {
            let _ended = ended_tx;
            let mut last = c.shown_seq();
            loop {
                let seq = c.wait_committed(last, PRESENT_WAIT);
                if stopped.load(Ordering::Acquire) {
                    break;
                }
                let redraw = redraws.swap(false, Ordering::AcqRel);
                if seq > last || redraw {
                    step();
                    // The present showed the last commit, which may be past `seq`.
                    last = seq.max(c.shown_seq());
                }
            }
        })?;
        Ok(PresentThread { compositor, stop, redraw, handle: Some(handle), ended })
    }

    /// Presents the last frame again (the window asked for a redraw, the surface was configured).
    pub fn redraw(&self) {
        self.redraw.store(true, Ordering::Release);
        self.compositor.wake();
    }

    /// Whether the loop ended (stopped, or a present panicked).
    pub fn finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Stops the loop and joins the thread, waiting at most `timeout`. True when it ended; a present that never
    /// returns is left behind (the process is ending).
    pub fn stop(&mut self, timeout: Duration) -> bool {
        let Some(handle) = self.handle.take() else { return true };
        self.stop.store(true, Ordering::Release);
        self.compositor.wake();
        let ended = !matches!(self.ended.recv_timeout(timeout), Err(RecvTimeoutError::Timeout));
        if ended {
            let _ = handle.join();
        }
        ended
    }
}

impl Drop for PresentThread {
    fn drop(&mut self) {
        self.stop(PRESENT_STOP_TIMEOUT);
    }
}

/// What the window thread and the present thread share.
struct Shared {
    screen: Turnstile<Screen>,
    /// The surface's size, `width << 32 | height`, read without the lock (the cursor's map, at every move).
    surface: AtomicU64,
    /// The present thread found the surface needing a configure, which the window thread does.
    configure: AtomicBool,
    /// A frame was shown since the last [`Presentation::take_shown`].
    shown: AtomicBool,
}

impl Shared {
    fn note_size(&self, (w, h): (u32, u32)) {
        self.surface.store((u64::from(w) << 32) | u64::from(h), Ordering::Release);
        // The live 3D scale never renders past the drawable (`frame::effective_render_scale`).
        avenue::platform::frame::note_surface(w, h);
    }

    /// One present by the window thread (`configure`) or the present thread.
    fn present(&self, configure: bool) -> Presented {
        let presented =
            if configure { self.screen.window(|s| s.present(true)) } else { self.screen.present(|s| s.present(false)) };
        match presented {
            Presented::Shown(_) => self.shown.store(true, Ordering::Release),
            Presented::NeedsConfigure => self.configure.store(true, Ordering::Release),
            Presented::Skipped => {}
        }
        presented
    }
}

/// The window's presentation: the [`Screen`], presented by the window thread (automated and deterministic runs,
/// `AVENUE_PRESENT_THREAD=0`) or by the live present thread ([`Presentation::start_thread`]).
pub struct Presentation {
    shared: Arc<Shared>,
    gpu: SharedGpu,
    compositor: Arc<Compositor>,
    thread: Option<PresentThread>,
}

impl Presentation {
    /// `canvas` and `scale`: the game's screen and the window's scale factor, for the readout
    /// ([`Presentation::set_view`]).
    pub fn new(presenter: Presenter, hud: FpsHud, log: Option<PresentLog>, canvas: (u32, u32), scale: f64) -> Self {
        let (gpu, compositor) = (presenter.gpu.clone(), Arc::clone(&presenter.compositor));
        let size = presenter.surface_size();
        let fit = aspect_fit_wanted(
            std::env::var("AVENUE_STRETCH").ok().as_deref(),
            framework::clock::deterministic(),
            avenue::platform::automated_run(),
        );
        FIT_ASPECT.store(fit, Ordering::Release);
        avenue::platform::frame::note_scale_factor(scale);
        let raw = std::env::var_os("AVENUE_FRAME_LOG_RAW").and_then(|path| {
            RawFrameLog::open(std::path::Path::new(&path), Instant::now())
                .inspect(|_| framework::av_info!("engine", "raw frame log to {}", path.display()))
                .inspect_err(|e| framework::av_error!("engine", "raw frame log {} not opened: {e}", path.display()))
                .ok()
        });
        let shared = Arc::new(Shared {
            screen: Turnstile::new(Screen { presenter, hud, canvas, scale, log, raw }),
            surface: AtomicU64::new(0),
            configure: AtomicBool::new(false),
            shown: AtomicBool::new(false),
        });
        shared.note_size(size);
        Presentation { shared, gpu, compositor, thread: None }
    }

    /// The GPU and the compositor the game thread's driver draws with.
    pub fn gpu(&self) -> (SharedGpu, Arc<Compositor>) {
        (self.gpu.clone(), Arc::clone(&self.compositor))
    }

    /// The surface's size in pixels, without waiting for a present.
    pub fn surface_size(&self) -> (u32, u32) {
        let v = self.shared.surface.load(Ordering::Acquire);
        ((v >> 32).trunc::<u32>(), (v & u64::from(u32::MAX)).trunc::<u32>())
    }

    /// The frame-rate readout (its hotkey).
    pub fn with_hud<R>(&self, f: impl FnOnce(&mut FpsHud) -> R) -> R {
        self.shared.screen.window(|s| f(&mut s.hud))
    }

    /// The game's screen and the window's scale factor, which the readout describes.
    pub fn set_view(&self, canvas: (u32, u32), scale: f64) {
        self.shared.screen.window(|s| {
            s.canvas = canvas;
            s.scale = scale;
        });
        avenue::platform::frame::note_scale_factor(scale);
    }

    /// The window's new size: the surface is configured to it, between two presents.
    pub fn resize(&self, w: u32, h: u32) {
        self.shared.screen.window(|s| {
            s.presenter.resize(w, h);
            self.shared.note_size(s.presenter.surface_size());
        });
        if let Some(t) = &self.thread {
            t.redraw();
        }
    }

    /// Whether the present thread presents the frames.
    pub fn threaded(&self) -> bool {
        self.thread.is_some()
    }

    /// Live play: the present thread presents the frames from now on and the surface may queue up to three of
    /// them. False, the presents staying on the window thread, when the thread could not start.
    pub fn start_thread(&mut self) -> bool {
        if self.thread.is_some() {
            return true;
        }
        self.shared.screen.window(|s| {
            s.presenter.set_frame_latency(LIVE_FRAME_LATENCY);
            if let Some(log) = s.log.as_mut() {
                log.threaded = true;
            }
        });
        let shared = Arc::clone(&self.shared);
        match PresentThread::spawn(Arc::clone(&self.compositor), move || {
            shared.present(false);
        }) {
            Ok(t) => {
                self.thread = Some(t);
                PRESENT_THREAD.store(true, Ordering::Release);
                framework::av_info!("engine", "present thread on (frame latency {LIVE_FRAME_LATENCY})");
                true
            }
            Err(e) => {
                framework::av_error!("engine", "present thread not started, presents stay on the window thread: {e}");
                self.shared.screen.window(|s| {
                    if let Some(log) = s.log.as_mut() {
                        log.threaded = false;
                    }
                });
                false
            }
        }
    }

    /// The window thread's present: the last frame now, true when it was shown. With the present thread it is
    /// asked to present the last frame again and this returns false.
    pub fn present_now(&self) -> bool {
        if let Some(t) = &self.thread {
            t.redraw();
            return false;
        }
        matches!(self.shared.present(true), Presented::Shown(_))
    }

    /// The window thread, at each pass of its loop: a present thread that ended on its own (a panic) is replaced by
    /// presents on the window thread, and a configure the present thread asked for is done.
    pub fn maintain(&mut self) {
        if self.thread.as_ref().is_some_and(PresentThread::finished) {
            framework::av_error!("engine", "the present thread ended, frames are presented on the window thread");
            self.stop();
        }
        if self.shared.configure.swap(false, Ordering::AcqRel) {
            self.shared.screen.window(|s| {
                s.presenter.maintain();
                self.shared.note_size(s.presenter.surface_size());
            });
            if let Some(t) = &self.thread {
                t.redraw();
            }
        }
    }

    /// Whether a frame was shown since the last call.
    pub fn take_shown(&self) -> bool {
        self.shared.shown.swap(false, Ordering::AcqRel)
    }

    /// Stops the present thread (nothing without one): the presents go back to the window thread.
    pub fn stop(&mut self) {
        let Some(mut t) = self.thread.take() else { return };
        PRESENT_THREAD.store(false, Ordering::Release);
        if !t.stop(PRESENT_STOP_TIMEOUT) {
            framework::av_error!("engine", "the present thread did not stop in {PRESENT_STOP_TIMEOUT:?}");
        }
        self.shared.screen.window(|s| {
            if let Some(log) = s.log.as_mut() {
                log.threaded = false;
            }
        });
    }
}

/// The presents' half of the frame log (`AVENUE_FRAME_LOG`): the intervals between shown frames, each present's
/// cost and its phases, and the frames skipped.
#[derive(Default)]
pub struct PresentLog {
    last: Option<Instant>,
    intervals: Vec<f64>,
    costs: Vec<f64>,
    acquire: Vec<f64>,
    render: Vec<f64>,
    hud: Vec<f64>,
    present: Vec<f64>,
    skipped: u32,
    /// The presents run on the present thread.
    threaded: bool,
}

impl PresentLog {
    /// One present that started at `t0` and returned at `end`. Every `FRAME_LOG_EVERY` intervals, the summary line;
    /// `tools/e2e_perf_gate.py` reads its frames, fps, interval, present-call and skipped fields.
    pub fn add(&mut self, t0: Instant, end: Instant, presented: Presented) -> Option<String> {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let Presented::Shown(phases) = presented else {
            self.skipped += 1;
            return None;
        };
        if let Some(l) = self.last {
            self.intervals.push(ms(t0 - l));
        }
        self.costs.push(ms(end.saturating_duration_since(t0)));
        self.acquire.push(ms(phases.acquire));
        self.render.push(ms(phases.render));
        self.hud.push(ms(phases.hud));
        self.present.push(ms(phases.present));
        self.last = Some(t0);
        if self.intervals.len() < super::FRAME_LOG_EVERY {
            return None;
        }
        let (p50, p99, max, mean) = avenue::platform::frame::percentiles(&mut self.intervals);
        let (c50, c99, _, _) = avenue::platform::frame::percentiles(&mut self.costs);
        let phase = |name: &str, v: &mut Vec<f64>| {
            let (a, b, _, _) = avenue::platform::frame::percentiles(v);
            v.clear();
            format!("{name} p50 {a:.2} p99 {b:.2} ms")
        };
        let line = format!(
            "avenue: frame-log present frames {} fps {:.1} interval p50 {p50:.2} p99 {p99:.2} max {max:.2} ms; present-call p50 {c50:.2} p99 {c99:.2} ms; {}; {}; {}; {}; on the {} thread; skipped {}",
            self.intervals.len(),
            1000.0 / mean.max(1e-9),
            phase("acquire", &mut self.acquire),
            phase("render", &mut self.render),
            phase("hud", &mut self.hud),
            phase("queue-present", &mut self.present),
            if self.threaded { "present" } else { "window" },
            self.skipped
        );
        self.intervals.clear();
        self.costs.clear();
        self.skipped = 0;
        Some(line)
    }
}

/// `AVENUE_FRAME_LOG_RAW=<path>`: one CSV row per shown present (`t0_ms,interval_ms,acquire_ms,render_ms,hud_ms,
/// present_ms`; `t0` since the log began, the interval since the last shown present, empty for the first), for perf
/// gates that compute exact whole-window statistics. The rows wait in a buffer that reaches the file once a second
/// ([`RAW_FLUSH_PERIOD`]) and when the log drops, never once a frame. A write that fails ends the log.
pub struct RawFrameLog<W: std::io::Write> {
    out: Option<std::io::BufWriter<W>>,
    start: Instant,
    last: Option<Instant>,
    flushed: Instant,
}

impl RawFrameLog<std::fs::File> {
    /// The log appended to the file at `path` (made when missing; the header only when it is empty).
    pub fn open(path: &std::path::Path, start: Instant) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
        let header = file.metadata()?.len() == 0;
        Ok(RawFrameLog::with_header(file, start, header))
    }
}

impl<W: std::io::Write> RawFrameLog<W> {
    /// The CSV's header line.
    pub const HEADER: &'static str = "t0_ms,interval_ms,acquire_ms,render_ms,hud_ms,present_ms\n";

    /// A log into `out` that began at `start`, its header first.
    #[cfg(test)]
    pub fn new(out: W, start: Instant) -> Self {
        RawFrameLog::with_header(out, start, true)
    }

    fn with_header(out: W, start: Instant, header: bool) -> Self {
        let mut log = RawFrameLog {
            out: Some(std::io::BufWriter::with_capacity(RAW_BUFFER, out)),
            start,
            last: None,
            flushed: start,
        };
        if header {
            log.write(|o| std::io::Write::write_all(o, Self::HEADER.as_bytes()));
        }
        log
    }

    /// `f` on the buffer; a failure ends the log (said once).
    fn write(&mut self, f: impl FnOnce(&mut std::io::BufWriter<W>) -> std::io::Result<()>) {
        if let Some(out) = self.out.as_mut()
            && let Err(e) = f(out)
        {
            framework::av_error!("engine", "raw frame log ended: {e}");
            self.out = None;
        }
    }

    /// One present that started at `t0`: a row when it was shown, nothing otherwise.
    pub fn add(&mut self, t0: Instant, presented: Presented) {
        use std::io::Write as _;
        let Presented::Shown(p) = presented else { return };
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let at = ms(t0.saturating_duration_since(self.start));
        let interval = self.last.map(|l| ms(t0.saturating_duration_since(l)));
        self.last = Some(t0);
        self.write(|o| {
            write!(o, "{at:.3},")?;
            if let Some(i) = interval {
                write!(o, "{i:.3}")?;
            }
            writeln!(o, ",{:.3},{:.3},{:.3},{:.3}", ms(p.acquire), ms(p.render), ms(p.hud), ms(p.present))
        });
        if t0.saturating_duration_since(self.flushed) >= RAW_FLUSH_PERIOD {
            self.flushed = t0;
            self.write(std::io::Write::flush);
        }
    }
}

/// Where the game's screen is on the window: the compositor draws the `canvas` (the game's mode, in game pixels)
/// into its viewport of the `surface` (the window's drawable, in physical pixels; [`SurfaceMap::viewport`]), and
/// the mouse must land on the game pixel drawn under it. Both directions go through this one map, built from the
/// presenter's own surface size, so what is shown and what is hit can never drift apart.
///
/// In live play the viewport keeps the canvas's aspect ratio ([`aspect_fit_wanted`]): a 4:3 screen on a 16:10
/// display is pillarboxed, centered, instead of stretched by 2.57x and 2.15x. Elsewhere (and with
/// `AVENUE_STRETCH=1`) it is the whole surface.
///
/// The surface is the window's content area as the OS gives it, which is not always the monitor: native full
/// screen on a Mac laptop with a camera housing puts the content below it (3024x1900 pixels on a 3024x1964 panel),
/// so a 1512x982 screen is squeezed vertically. Taking the monitor's size for the surface put the cursor's hit
/// up to 32 points below the button drawn under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceMap {
    /// The window's drawable, in physical pixels.
    pub surface: (u32, u32),
    /// The game's screen, in game pixels.
    pub canvas: (u32, u32),
}

impl SurfaceMap {
    /// Whether the compositor shows the canvas texel by texel in a viewport of `size` (1:1, or an exact integer
    /// multiple or divisor on both axes), as its shader decides between exact texels and a bilinear blend.
    fn integral(size: (u32, u32), canvas: (u32, u32)) -> bool {
        let ((sw, sh), (nw, nh)) = (size, canvas);
        let (sw, sh, nw, nh) = (sw.max(1), sh.max(1), nw.max(1), nh.max(1));
        let up = sw >= nw && sh >= nh && sw % nw == 0 && sh % nh == 0;
        let down = nw >= sw && nh >= sh && nw % sw == 0 && nh % sh == 0;
        up || down
    }

    /// The rectangle of the surface the canvas fills (`x, y, width, height`, physical pixels): the whole surface,
    /// or with the aspect fit ([`aspect_fit_wanted`]) the canvas's aspect ratio centered on it.
    pub fn viewport(self) -> [u32; 4] {
        self.viewport_for(FIT_ASPECT.load(Ordering::Acquire))
    }

    /// [`SurfaceMap::viewport`] with the fit given: `aspect` false is the whole surface; true is the largest
    /// rectangle of the canvas's aspect ratio (its other side rounded to the nearest pixel), centered with the bars
    /// split evenly (the odd pixel on the right or bottom). An empty surface or canvas gives the whole surface.
    pub fn viewport_for(self, aspect: bool) -> [u32; 4] {
        let ((sw, sh), (cw, ch)) = (self.surface, self.canvas);
        if !aspect || sw == 0 || sh == 0 || cw == 0 || ch == 0 {
            return [0, 0, sw, sh];
        }
        let (sw64, sh64, cw64, ch64) = (u64::from(sw), u64::from(sh), u64::from(cw), u64::from(ch));
        let round = |num: u64, den: u64| ((2 * num + den) / (2 * den)).trunc::<u32>();
        if sw64 * ch64 <= sh64 * cw64 {
            let vh = round(sw64 * ch64, cw64).clamp(1, sh);
            [0, (sh - vh) / 2, sw, vh]
        } else {
            let vw = round(sh64 * cw64, ch64).clamp(1, sw);
            [(sw - vw) / 2, 0, vw, sh]
        }
    }

    /// The game pixel shown at the surface position (`x`, `y`) in physical pixels (a cursor position), through the
    /// window's [`SurfaceMap::viewport`] ([`SurfaceMap::to_canvas_in`]).
    pub fn to_canvas(self, x: f64, y: f64) -> (i32, i32) {
        self.to_canvas_in(FIT_ASPECT.load(Ordering::Acquire), x, y)
    }

    /// [`SurfaceMap::to_canvas`] with the fit given (`aspect`, [`SurfaceMap::viewport_for`]). Within the viewport:
    /// exact texels, the compositor's own integer rule, `pixel * canvas / viewport`; blended, the texel whose area
    /// holds the pixel's centre (the one the blend weighs most). A position off the viewport (a bar, a drag that left
    /// the window) maps on along the same line, and the input's clamp keeps it on the screen.
    pub fn to_canvas_in(self, aspect: bool, x: f64, y: f64) -> (i32, i32) {
        let [vx, vy, vw, vh] = self.viewport_for(aspect);
        let integral = Self::integral((vw, vh), self.canvas);
        let axis = |p: f64, origin: u32, n: u32, s: u32| -> i32 {
            let (n, s) = (i64::from(n.max(1)), i64::from(s.max(1)));
            let pixel = p.floor().clamp(-1.0e9, 1.0e9).trunc_sat::<i64>() - i64::from(origin);
            let texel = if integral { (pixel * n).div_euclid(s) } else { ((2 * pixel + 1) * n).div_euclid(2 * s) };
            i32::from(i16::try_from(texel).unwrap_or(if texel < 0 { i16::MIN } else { i16::MAX }))
        };
        (axis(x, vx, self.canvas.0, vw), axis(y, vy, self.canvas.1, vh))
    }

    /// The surface's size in points (`scale` pixels per point): the window size the input scales its other
    /// positions (trackpad scroll deltas) by.
    pub fn surface_points(self, scale: f64) -> (f64, f64) {
        let s = if scale > 0.0 { scale } else { 1.0 };
        (f64::from(self.surface.0) / s, f64::from(self.surface.1) / s)
    }
}

/// Whether a surface that gave no texture must be configured again: Outdated and Lost (and a
/// caught validation error) do; Timeout and Occluded (a minimized or hidden window) only skip
/// the frame, as wgpu documents. Configuring on those, as before, meant a GPU idle wait at every
/// present of a minimized window, racing the game thread's submits.
pub fn needs_configure(r: &wgpu::CurrentSurfaceTexture) -> bool {
    use wgpu::CurrentSurfaceTexture as C;
    matches!(r, C::Outdated | C::Lost | C::Validation)
}

/// Whether an `AVENUE_MAX_FPS` value turns the frame cap off: `0`, `off`, `none`, `unlimited` or `uncapped`
/// (any case).
pub fn max_fps_uncapped(value: &str) -> bool {
    let v = value.trim();
    v == "0" || ["off", "none", "unlimited", "uncapped"].iter().any(|w| v.eq_ignore_ascii_case(w))
}

/// Whether the surface presents at the display's rate (Fifo).
///
/// An explicit `AVENUE_VSYNC=1` or `AVENUE_VSYNC=0` decides. Otherwise a frame cap that is off
/// ([`max_fps_uncapped`]) or above 120 fps turns VSync off, since Fifo would hold the game at the display's rate
/// (120 Hz on a ProMotion Mac) whatever the cap says. Otherwise VSync is on only on macOS: Metal has no Mailbox, and
/// Immediate there runs uncapped and beats against the 120 Hz display, which shows as judder when the view pans.
pub fn resolve_vsync(vsync_env: Option<&str>, max_fps_env: Option<&str>, is_macos: bool) -> bool {
    match vsync_env.map(str::trim) {
        Some("1") => return true,
        Some("0") => return false,
        _ => {}
    }
    let uncapped = max_fps_env.is_some_and(|v| max_fps_uncapped(v) || v.trim().parse::<u32>().is_ok_and(|n| n > 120));
    !uncapped && is_macos
}

/// Mailbox, else Immediate, else Fifo (always there); Fifo when `vsync`.
pub fn present_mode(available: &[wgpu::PresentMode], vsync: bool) -> wgpu::PresentMode {
    if vsync {
        return wgpu::PresentMode::Fifo;
    }
    [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate]
        .into_iter()
        .find(|m| available.contains(m))
        .unwrap_or(wgpu::PresentMode::Fifo)
}

/// How the window is full screen, for the presenter's log: `exclusive WxH @ Hz` (a Direct-to-Display candidate),
/// `borderless`, or `windowed`.
pub fn fullscreen_label(fullscreen: Option<&winit::window::Fullscreen>) -> String {
    match fullscreen {
        Some(winit::window::Fullscreen::Exclusive(mode)) => {
            let s = mode.size();
            exclusive_label(s.width, s.height, mode.refresh_rate_millihertz())
        }
        Some(winit::window::Fullscreen::Borderless(_)) => "borderless".to_owned(),
        None => "windowed".to_owned(),
    }
}

/// `exclusive WxH @ Hz` with the refresh rate in hertz to three decimals at most (`120`, `59.94`).
fn exclusive_label(width: u32, height: u32, millihertz: u32) -> String {
    mode_label("exclusive", width, height, millihertz)
}

/// `exclusive-simple WxH @ Hz`: a display the front end captured itself (`os::ExclusiveDisplay`).
fn simple_exclusive_label(width: u32, height: u32, hz: f64) -> String {
    mode_label("exclusive-simple", width, height, (hz * 1000.0).round().trunc_sat::<u32>())
}

fn mode_label(kind: &str, width: u32, height: u32, millihertz: u32) -> String {
    let hz = format!("{}.{:03}", millihertz / 1000, millihertz % 1000);
    let hz = hz.trim_end_matches('0').trim_end_matches('.');
    format!("{kind} {width}x{height} @ {hz} Hz")
}

/// How the window is full screen and the display mode's pixel size when the window has the display to itself: a
/// captured display (`os::exclusive_mode`) or winit's exclusive mode; `None` windowed or borderless.
fn display_mode(window: &Window) -> (String, Option<(u32, u32)>) {
    if let Some((w, h, hz)) = super::os::exclusive_mode() {
        return (simple_exclusive_label(w, h, hz), Some((w, h)));
    }
    let full = window.fullscreen();
    let mode = match &full {
        Some(winit::window::Fullscreen::Exclusive(m)) => Some((m.size().width, m.size().height)),
        _ => None,
    };
    (fullscreen_label(full.as_ref()), mode)
}

/// Whether the surface keeps what macOS needs to promote the `CAMetalLayer` to Direct-to-Display: an opaque
/// layer, render-attachment-only usage (`framebufferOnly`), no vsync wait when VSync is off (Immediate or
/// Mailbox), and a surface exactly the display mode's size (`display_mode_pixels`, `None` when the window does not
/// have the display to itself), so the one layer covers the whole display.
pub fn direct_to_display_eligible(
    alpha: wgpu::CompositeAlphaMode,
    usage: wgpu::TextureUsages,
    mode: wgpu::PresentMode,
    vsync: bool,
    surface_size: (u32, u32),
    display_mode_pixels: Option<(u32, u32)>,
) -> bool {
    alpha == wgpu::CompositeAlphaMode::Opaque
        && usage == wgpu::TextureUsages::RENDER_ATTACHMENT
        && (vsync || mode != wgpu::PresentMode::Fifo)
        && display_mode_pixels == Some(surface_size)
}

#[cfg(test)]
mod tests {
    use wgpu::PresentMode as M;

    /// Behaviour: the log names an exclusive mode's size and rate in hertz.
    #[test]
    fn exclusive_fullscreen_label_prints_size_and_hz() {
        assert_eq!(super::exclusive_label(3456, 2234, 120_000), "exclusive 3456x2234 @ 120 Hz");
        assert_eq!(super::exclusive_label(1920, 1080, 59_940), "exclusive 1920x1080 @ 59.94 Hz");
        assert_eq!(super::fullscreen_label(None), "windowed");
        assert_eq!(super::fullscreen_label(Some(&winit::window::Fullscreen::Borderless(None))), "borderless");
    }

    /// Behaviour: Direct-to-Display needs an opaque, render-attachment-only surface, and no Fifo when VSync is off.
    #[test]
    fn direct_to_display_needs_opaque_framebuffer_only_surface() {
        use super::direct_to_display_eligible as eligible;
        use wgpu::{CompositeAlphaMode as A, TextureUsages as U};
        let full = (3456, 2234);
        let on = Some(full);
        assert!(eligible(A::Opaque, U::RENDER_ATTACHMENT, M::Immediate, false, full, on));
        assert!(eligible(A::Opaque, U::RENDER_ATTACHMENT, M::Fifo, true, full, on));
        assert!(!eligible(A::Opaque, U::RENDER_ATTACHMENT, M::Fifo, false, full, on));
        assert!(!eligible(A::PostMultiplied, U::RENDER_ATTACHMENT, M::Immediate, false, full, on));
        assert!(!eligible(A::Opaque, U::RENDER_ATTACHMENT | U::COPY_SRC, M::Immediate, false, full, on));
    }

    /// Behaviour: Direct-to-Display also needs the surface to cover the display mode exactly: a notched panel's
    /// native full screen (3456x2169, below the camera housing) is short of the 3456x2234 mode and is composited;
    /// a window or an unknown mode never qualifies.
    /// Why: one opaque layer covering the whole display is what macOS promotes; anything smaller is composited, and
    /// the log must not claim otherwise.
    #[test]
    fn direct_to_display_needs_the_surface_to_cover_the_display_mode() {
        use super::direct_to_display_eligible as eligible;
        use wgpu::{CompositeAlphaMode as A, TextureUsages as U};
        let ok = |surface, mode| eligible(A::Opaque, U::RENDER_ATTACHMENT, M::Immediate, false, surface, mode);
        assert!(ok((3456, 2234), Some((3456, 2234))));
        assert!(!ok((3456, 2169), Some((3456, 2234))));
        assert!(!ok((3456, 2234), None));
        assert!(!ok((3456, 2234), Some((2234, 3456))));
    }

    /// Behaviour: the log names a captured display's mode as `exclusive-simple`, with its rate rounded to millihertz.
    #[test]
    fn simple_exclusive_label_prints_size_and_hz() {
        assert_eq!(super::simple_exclusive_label(3456, 2234, 120.0), "exclusive-simple 3456x2234 @ 120 Hz");
        assert_eq!(super::simple_exclusive_label(1920, 1080, 59.94), "exclusive-simple 1920x1080 @ 59.94 Hz");
    }

    #[test]
    fn present_mode_prefers_mailbox_then_immediate() {
        assert_eq!(super::present_mode(&[M::Fifo, M::Immediate, M::Mailbox], false), M::Mailbox);
        assert_eq!(super::present_mode(&[M::Fifo, M::Immediate], false), M::Immediate);
        assert_eq!(super::present_mode(&[M::Fifo], false), M::Fifo);
        assert_eq!(super::present_mode(&[M::Fifo, M::Mailbox], true), M::Fifo);
    }

    /// Behaviour: an explicit `AVENUE_VSYNC` always decides, whatever the frame cap says.
    /// Why: the switch is the player's own choice of presentation.
    #[test]
    fn explicit_vsync_switch_decides() {
        use super::resolve_vsync;
        for mac in [true, false] {
            assert!(resolve_vsync(Some("1"), None, mac));
            assert!(resolve_vsync(Some("1"), Some("0"), mac));
            assert!(resolve_vsync(Some("1"), Some("240"), mac));
            assert!(!resolve_vsync(Some("0"), None, mac));
            assert!(!resolve_vsync(Some("0"), Some("60"), mac));
        }
    }

    /// Behaviour: with the frame cap off (`0`, `off`, `none`, `unlimited`, `uncapped`, any case) or above 120 fps,
    /// the surface does not present with Fifo, on macOS too.
    /// Why: Fifo held a ProMotion Mac at 120 fps with the limit turned off.
    #[test]
    fn an_uncapped_or_high_fps_limit_turns_vsync_off() {
        use super::resolve_vsync;
        for v in ["0", "off", "OFF", "None", "unlimited", "Unlimited", "uncapped", " 0 ", "144", "240", "500"] {
            assert!(!resolve_vsync(None, Some(v), true), "{v}");
            assert!(!resolve_vsync(None, Some(v), false), "{v}");
        }
    }

    /// Behaviour: with no switch and a cap of 120 fps or less (or none, or one that is not a number), VSync is on
    /// on macOS only.
    /// Why: Immediate on Metal beats against the 120 Hz display and the pan judders; elsewhere Mailbox or Immediate
    /// is the default.
    #[test]
    fn default_vsync_is_on_only_on_macos() {
        use super::resolve_vsync;
        for v in [None, Some("auto"), Some("60"), Some("120"), Some(""), Some("nonsense")] {
            assert!(resolve_vsync(None, v, true), "{v:?}");
            assert!(!resolve_vsync(None, v, false), "{v:?}");
        }
        assert!(resolve_vsync(Some("maybe"), None, true));
    }

    /// Behaviour: the live surface asks Metal for a frame latency of 2 (the most wgpu's Metal backend takes, so the
    /// layer keeps three drawables) and DX12 and Vulkan for 3.
    /// Why: asking Metal for 3 was silently clamped to 2, and the log claimed a latency the surface never had.
    #[test]
    fn the_live_frame_latency_is_two_on_metal_and_three_elsewhere() {
        assert_eq!(super::live_frame_latency(true), 2);
        assert_eq!(super::live_frame_latency(false), 3);
        assert_eq!(super::LIVE_FRAME_LATENCY, super::live_frame_latency(cfg!(target_os = "macos")));
    }

    /// Behaviour: a screen of another aspect than the surface is shown at its own aspect in live play, centered with
    /// black bars (pillarbox for 4:3 on 16:10, letterbox for 16:9 on 16:10); a surface of the same aspect is filled
    /// (an exact 2x stays exact); `stretch` fills the whole surface as before.
    /// Why: 1600x1200 stretched over 4112x2580 was distorted by 2.57x and 2.15x (W401 audit).
    #[test]
    fn an_aspect_fit_is_centered_with_bars_and_stretch_fills() {
        use super::SurfaceMap;
        let map = |canvas, surface| SurfaceMap { surface, canvas };
        assert_eq!(map((1600, 1200), (4112, 2580)).viewport_for(true), [336, 0, 3440, 2580]);
        assert_eq!(map((2560, 1440), (4112, 2580)).viewport_for(true), [0, 133, 4112, 2313]);
        assert_eq!(map((1512, 982), (3024, 1964)).viewport_for(true), [0, 0, 3024, 1964]);
        assert_eq!(map((1024, 768), (2048, 1536)).viewport_for(true), [0, 0, 2048, 1536]);
        assert_eq!(map((1512, 982), (3024, 1900)).viewport_for(true), [49, 0, 2925, 1900]);
        assert_eq!(map((1600, 1200), (4112, 2580)).viewport_for(false), [0, 0, 4112, 2580]);
        assert_eq!(map((1024, 768), (0, 0)).viewport_for(true), [0, 0, 0, 0]);
        assert_eq!(map((0, 0), (800, 600)).viewport_for(true), [0, 0, 800, 600]);
    }

    /// Behaviour: the cursor maps through the same viewport the compositor fills: at exact texels (4x3 at 3x in a
    /// 16x9 surface, bars of 2 pixels) every viewport pixel hits its texel and a bar maps off the screen; blended
    /// (1600x1200 on 4112x2580), the viewport's first and last pixels are the screen's first and last. Stretch is
    /// the old whole-surface map.
    /// Why: what is hit must be what is shown, bars included.
    #[test]
    fn the_cursor_maps_through_the_aspect_viewport() {
        use super::SurfaceMap;
        let m = SurfaceMap { surface: (16, 9), canvas: (4, 3) };
        assert_eq!(m.viewport_for(true), [2, 0, 12, 9]);
        for y in 0..9i32 {
            for x in 2..14i32 {
                for d in [0.0, 0.5, 0.99] {
                    let got = m.to_canvas_in(true, f64::from(x) + d, f64::from(y) + d);
                    assert_eq!(got, ((x - 2) / 3, y / 3), "({x}+{d}, {y}+{d})");
                }
            }
        }
        assert_eq!(m.to_canvas_in(true, 1.5, 4.0), (-1, 1));
        assert_eq!(m.to_canvas_in(true, 14.5, 4.0), (4, 1));
        let m = SurfaceMap { surface: (4112, 2580), canvas: (1600, 1200) };
        assert_eq!(m.to_canvas_in(true, 336.2, 0.5), (0, 0));
        assert_eq!(m.to_canvas_in(true, 3775.9, 2579.5), (1599, 1199));
        assert_eq!(m.to_canvas_in(true, 335.5, 10.0).0, -1);
        assert_eq!(m.to_canvas_in(false, 0.5, 0.5), (0, 0));
        assert_eq!(m.to_canvas_in(false, 4111.5, 2579.5), (1599, 1199));
    }

    /// Behaviour: the aspect fit is on in live play unless `AVENUE_STRETCH=1`; deterministic and automated runs
    /// keep stretching the screen over the surface.
    /// Why: recorded runs keep the presentation they were recorded with; the player may still ask for a stretch.
    #[test]
    fn the_aspect_fit_is_live_only_and_stretch_turns_it_off() {
        use super::aspect_fit_wanted;
        assert!(aspect_fit_wanted(None, false, false));
        assert!(aspect_fit_wanted(Some("0"), false, false));
        assert!(!aspect_fit_wanted(Some("1"), false, false));
        assert!(!aspect_fit_wanted(Some(" 1 "), false, false));
        assert!(!aspect_fit_wanted(None, true, false));
        assert!(!aspect_fit_wanted(None, false, true));
    }

    /// integ-11 regression: a minimized window (`AVENUE_BACKGROUND`) gives Timeout or Occluded at
    /// every present; reconfiguring there made each present wait for the shared device to go idle
    /// and panic (`GpuWaitTimeout`) when the game thread submitted meanwhile. Only an outdated or
    /// lost surface is configured again (wgpu's `CurrentSurfaceTexture` docs).
    #[test]
    fn only_an_outdated_or_lost_surface_is_configured_again() {
        use wgpu::CurrentSurfaceTexture as C;
        assert!(!super::needs_configure(&C::Timeout));
        assert!(!super::needs_configure(&C::Occluded));
        assert!(super::needs_configure(&C::Outdated));
        assert!(super::needs_configure(&C::Lost));
        assert!(super::needs_configure(&C::Validation));
    }
}

#[cfg(test)]
mod tests_present_thread {
    use super::*;
    use std::sync::atomic::AtomicU32;

    fn compositor() -> Option<Arc<Compositor>> {
        let g = SharedGpu::headless()?;
        Some(Arc::new(Compositor::new(g.device.clone(), g.queue.clone())))
    }

    /// Polls `done` every 2 ms for at most `limit`; whether it came true.
    fn wait_until(limit: Duration, done: impl Fn() -> bool) -> bool {
        let t0 = Instant::now();
        while !done() {
            if t0.elapsed() > limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }

    /// Behaviour: the present thread runs only in live play: the decoupled display period set, not deterministic,
    /// and not switched off with `AVENUE_PRESENT_THREAD=0`.
    /// Why: automated and deterministic runs keep the window thread's presents and the cadence they were recorded
    /// with.
    #[test]
    fn the_present_thread_runs_only_in_live_play() {
        assert!(present_thread_wanted(true, false, None));
        assert!(present_thread_wanted(true, false, Some("1")));
        assert!(present_thread_wanted(true, false, Some("")));
        assert!(!present_thread_wanted(true, false, Some("0")));
        assert!(!present_thread_wanted(true, false, Some(" 0 ")));
        assert!(!present_thread_wanted(false, false, None));
        assert!(!present_thread_wanted(true, true, None));
        assert!(!present_thread_wanted(false, true, Some("1")));
    }

    /// Behaviour: the game thread runs one frame ahead in automated and deterministic runs, two in live play with
    /// the presents on the window thread, three with the present thread.
    /// Why: deterministic runs must keep the cadence their scenarios were recorded with; only live play queues more.
    #[test]
    fn pacing_runs_three_frames_ahead_only_with_the_present_thread() {
        assert_eq!(pacing_behind(false, false, false), 1);
        assert_eq!(pacing_behind(false, true, false), 1);
        assert_eq!(pacing_behind(true, false, false), 2);
        assert_eq!(pacing_behind(true, true, false), 3);
        for (decoupled, thread) in [(false, false), (false, true), (true, false), (true, true)] {
            assert_eq!(pacing_behind(decoupled, thread, true), 1, "deterministic: {decoupled} {thread}");
        }
    }

    /// Behaviour: the present log's line keeps the fields `tools/e2e_perf_gate.py` reads (frames, fps, interval,
    /// present-call, skipped last) and adds each phase of the present between them, with where the presents ran.
    /// Why: the phases show which part of a present is slow; the perf gate must keep parsing the line.
    #[test]
    fn the_present_log_splits_the_present_into_phases() {
        let mut log = PresentLog::default();
        let t = Instant::now();
        let phases = PresentPhases {
            acquire: Duration::from_millis(2),
            render: Duration::from_millis(1),
            hud: Duration::from_micros(250),
            present: Duration::from_micros(500),
        };
        let mut line = None;
        for (i, k) in (0..=super::super::FRAME_LOG_EVERY).zip(0u64..) {
            assert!(line.is_none(), "no line before {} intervals", super::super::FRAME_LOG_EVERY);
            let t0 = t + Duration::from_millis(8 * k);
            if i % 100 == 50 {
                assert!(log.add(t0, t0, Presented::Skipped).is_none());
                assert!(log.add(t0, t0, Presented::NeedsConfigure).is_none());
            }
            line = log.add(t0, t0 + Duration::from_millis(4), Presented::Shown(phases));
        }
        let line = line.expect("a line after the last interval");
        assert!(
            line.starts_with(
                "avenue: frame-log present frames 600 fps 125.0 interval p50 8.00 p99 8.00 max 8.00 ms; present-call p50 \
                 4.00 p99 4.00 ms; acquire p50 2.00 p99 2.00 ms; render p50 1.00 p99 1.00 ms; hud p50 0.25 p99 0.25 \
                 ms; queue-present p50 0.50 p99 0.50 ms; on the window thread; skipped 12"
            ),
            "{line}"
        );
        assert!(line.ends_with("skipped 12"), "{line}");
        log.threaded = true;
        let mut next = None;
        for k in 1..=600u64 {
            let t0 = t + Duration::from_millis(8 * (600 + k));
            next = log.add(t0, t0, Presented::Shown(phases));
        }
        let next = next.expect("the next line");
        assert!(next.ends_with("on the present thread; skipped 0"), "{next}");
    }

    /// A writer that counts its writes (the syscalls a file would make) and keeps the bytes.
    #[derive(Clone, Default)]
    struct Sink {
        bytes: Arc<Mutex<Vec<u8>>>,
        writes: Arc<AtomicU32>,
    }

    impl std::io::Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            self.bytes.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Behaviour: the raw frame log writes a CSV header and one row per shown present (time since the log began, the
    /// interval since the last shown present, empty for the first, and each phase, in milliseconds); skipped
    /// presents write nothing. The rows wait in a buffer and reach the file once a second and when the log drops.
    /// Why: the honest perf gate computes whole-window percentiles from every frame, and the log must not add a
    /// syscall per frame.
    #[test]
    fn the_raw_frame_log_buffers_one_csv_row_per_shown_present() {
        let sink = Sink::default();
        let start = Instant::now();
        let ms = Duration::from_millis;
        let phases = PresentPhases {
            acquire: ms(2),
            render: ms(1),
            hud: Duration::from_micros(250),
            present: Duration::from_micros(500),
        };
        let mut log = RawFrameLog::new(sink.clone(), start);
        log.add(start + ms(10), Presented::Shown(phases));
        log.add(start + ms(12), Presented::Skipped);
        log.add(start + ms(13), Presented::NeedsConfigure);
        log.add(start + ms(18), Presented::Shown(phases));
        assert_eq!(sink.writes.load(Ordering::SeqCst), 0, "the rows wait in the buffer");
        log.add(start + ms(1100), Presented::Shown(phases));
        let flushed = sink.writes.load(Ordering::SeqCst);
        assert!(flushed > 0, "a second after the log began the rows go out");
        log.add(start + ms(1108), Presented::Shown(phases));
        assert_eq!(sink.writes.load(Ordering::SeqCst), flushed, "and the next row waits again");
        drop(log);
        assert!(sink.writes.load(Ordering::SeqCst) > flushed, "the rest goes out when the log drops");
        let text = String::from_utf8(sink.bytes.lock().unwrap().clone()).unwrap();
        let row = "2.000,1.000,0.250,0.500";
        assert_eq!(
            text,
            format!(
                "t0_ms,interval_ms,acquire_ms,render_ms,hud_ms,present_ms\n10.000,,{row}\n18.000,8.000,{row}\n\
                 1100.000,1082.000,{row}\n1108.000,8.000,{row}\n"
            )
        );
    }

    /// Behaviour: on a real GPU the compositor fills exactly the viewport the cursor maps through: every surface
    /// pixel inside it shows the game pixel the cursor hits there, and the bars are black.
    /// Why: what is hit must be what is shown, bars included.
    #[test]
    fn the_compositor_shows_what_the_cursor_hits_in_the_aspect_viewport() {
        let Some(g) = SharedGpu::headless() else { return };
        let comp = Compositor::new(g.device.clone(), g.queue.clone());
        let (canvas, surface) = ((4u32, 3u32), (16u32, 9u32));
        // Each game pixel names itself: red = 40 * (x + 1), green = 60 * (y + 1) (B G R A, opaque).
        let ui: Vec<u8> = (0..canvas.1)
            .flat_map(|y| (0..canvas.0).flat_map(move |x| [0, (60 * (y + 1)) as u8, (40 * (x + 1)) as u8, 255]))
            .collect();
        let frame = graphic::wgpu_driver::compositor::UiFrame {
            width: canvas.0,
            height: canvas.1,
            stride: canvas.0 * 4,
            bytes: &ui,
            dirty: &[[0, 0, canvas.0, canvas.1]],
        };
        comp.commit(Some(&frame), false);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("aspect test"),
            size: wgpu::Extent3d { width: surface.0, height: surface.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let map = SurfaceMap { surface, canvas };
        comp.render_in(&view, format, surface, map.viewport_for(true), |_| {});
        let px = graphic::wgpu_driver::compositor::read_texture(&g.device, &g.queue, &target, surface.0, surface.1);
        for y in 0..surface.1 {
            for x in 0..surface.0 {
                let i = ((y * surface.0 + x) * 4) as usize;
                let (cx, cy) = map.to_canvas_in(true, f64::from(x) + 0.5, f64::from(y) + 0.5);
                let want = if (0..4).contains(&cx) && (0..3).contains(&cy) {
                    [(40 * (cx + 1)) as u8, (60 * (cy + 1)) as u8]
                } else {
                    [0, 0]
                };
                assert_eq!([px[i], px[i + 1]], want, "surface ({x}, {y}) hits ({cx}, {cy})");
            }
        }
    }

    /// Behaviour: the present thread presents once for each commit and once for each redraw, nothing while nothing
    /// changes, and a stop ends and joins it at once while it waits; a commit after the stop is not presented.
    /// Why: live play presents every frame the game thread commits, and the exit must never hang on the thread.
    #[test]
    fn the_present_thread_presents_commits_and_redraws_and_stops() {
        let Some(c) = compositor() else { return };
        let steps = Arc::new(AtomicU32::new(0));
        let mut t = {
            let (c2, steps) = (Arc::clone(&c), Arc::clone(&steps));
            PresentThread::spawn(Arc::clone(&c), move || {
                steps.fetch_add(1, Ordering::SeqCst);
                c2.skip();
            })
            .unwrap()
        };
        let seq = c.commit(None, false);
        assert!(c.wait_shown(seq, 0, Duration::from_secs(5)), "the commit was presented");
        assert!(wait_until(Duration::from_secs(5), || steps.load(Ordering::SeqCst) == 1));
        t.redraw();
        assert!(wait_until(Duration::from_secs(5), || steps.load(Ordering::SeqCst) == 2), "the redraw was presented");
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(steps.load(Ordering::SeqCst), 2, "nothing new, no present");
        let t0 = Instant::now();
        assert!(t.stop(Duration::from_secs(5)));
        assert!(t0.elapsed() < Duration::from_secs(1), "the stop wakes the waiting thread");
        assert!(t.finished());
        c.commit(None, false);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(steps.load(Ordering::SeqCst), 2, "no present after the stop");
    }

    /// Behaviour: a stop waits for the present under way (a vsync wait) and then ends the loop; a present that does
    /// not return in time is left behind after the stop's timeout; a present that panics ends the loop, which the
    /// window thread sees (`finished`) and a stop then returns at once.
    /// Why: the window thread falls back to presenting itself when the thread died, and never hangs at the exit.
    #[test]
    fn a_stop_waits_for_the_present_under_way_and_a_panic_ends_the_loop() {
        let Some(c) = compositor() else { return };
        let mut slow = {
            let c2 = Arc::clone(&c);
            PresentThread::spawn(Arc::clone(&c), move || {
                std::thread::sleep(Duration::from_millis(200));
                c2.skip();
            })
            .unwrap()
        };
        c.commit(None, false);
        std::thread::sleep(Duration::from_millis(50));
        let t0 = Instant::now();
        assert!(slow.stop(Duration::from_secs(5)));
        assert!(t0.elapsed() < Duration::from_secs(5));

        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let started = Arc::new(AtomicBool::new(false));
        let mut stuck = {
            let (gate, started) = (Arc::clone(&gate), Arc::clone(&started));
            PresentThread::spawn(Arc::clone(&c), move || {
                started.store(true, Ordering::SeqCst);
                let (m, cv) = &*gate;
                let open = m.lock().unwrap();
                let _open = cv.wait_while(open, |open| !*open).unwrap();
            })
            .unwrap()
        };
        c.commit(None, false);
        assert!(wait_until(Duration::from_secs(5), || started.load(Ordering::SeqCst)));
        let t0 = Instant::now();
        assert!(!stuck.stop(Duration::from_millis(100)), "a present that never returns is left behind");
        assert!(t0.elapsed() < Duration::from_secs(2));
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();

        let mut failed = PresentThread::spawn(Arc::clone(&c), || panic!("a present failed")).unwrap();
        c.commit(None, false);
        assert!(wait_until(Duration::from_secs(5), || failed.finished()), "the panic ended the loop");
        assert!(failed.stop(Duration::from_millis(100)));
    }

    /// Behaviour: a window-thread call on the turnstile waits at most for the present under way, even when the
    /// present thread takes the lock again right after each present; a window-thread call that panics does not
    /// block the present thread's next turn.
    /// Why: a resize's configure must not wait many frames behind back-to-back presents.
    #[test]
    fn the_window_thread_gets_its_turn_between_back_to_back_presents() {
        let gate = Arc::new(Turnstile::new(0u32));
        let stop = Arc::new(AtomicBool::new(false));
        let presenter = {
            let (gate, stop) = (Arc::clone(&gate), Arc::clone(&stop));
            std::thread::spawn(move || {
                let mut presents = 0u32;
                while !stop.load(Ordering::Acquire) {
                    gate.present(|v| {
                        *v += 1;
                        std::thread::sleep(Duration::from_millis(5));
                    });
                    presents += 1;
                }
                presents
            })
        };
        let mut worst = Duration::ZERO;
        for _ in 0..40 {
            let t0 = Instant::now();
            gate.window(|v| *v += 1000);
            worst = worst.max(t0.elapsed());
            std::thread::sleep(Duration::from_millis(1));
        }
        let broken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| gate.window(|_| panic!("a configure"))));
        assert!(broken.is_err());
        stop.store(true, Ordering::Release);
        let presents = presenter.join().unwrap();
        assert!(presents > 0);
        assert!(worst < Duration::from_millis(500), "the window thread waited {worst:?}");
        assert_eq!(gate.window(|v| *v), 40 * 1000 + presents);
    }

    /// Behaviour: a game thread pacing three frames ahead, the present thread presenting under the turnstile, and a
    /// window thread resizing (its configures under the turnstile) and asking for redraws run together with no
    /// pacing wait running out, the last size is the one presented with, and the stop ends the thread.
    /// Why: resizes, redraws and the exit must never deadlock with the present thread.
    #[test]
    fn resizes_redraws_and_stop_never_deadlock_with_the_present_thread() {
        let Some(c) = compositor() else { return };
        let surface = Arc::new(Turnstile::new(((1u32, 1u32), 0u32)));
        let mut thread = {
            let (c2, surface) = (Arc::clone(&c), Arc::clone(&surface));
            PresentThread::spawn(Arc::clone(&c), move || {
                surface.present(|(_, presents)| *presents += 1);
                c2.skip();
            })
            .unwrap()
        };
        let game = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || {
                let mut timeouts = 0;
                for _ in 0..300 {
                    let seq = c.commit(None, false);
                    if !c.wait_shown(seq, 3, Duration::from_millis(250)) {
                        timeouts += 1;
                    }
                }
                timeouts
            })
        };
        for i in 1..=100u32 {
            surface.window(|(size, _)| *size = (i, i));
            if i % 3 == 0 {
                thread.redraw();
            }
            std::thread::sleep(Duration::from_micros(500));
        }
        assert_eq!(game.join().unwrap(), 0, "no pacing wait ran out");
        assert!(thread.stop(Duration::from_secs(5)));
        let (size, presents) = surface.window(|v| *v);
        assert_eq!(size, (100, 100));
        assert!(presents > 0);
    }
}
