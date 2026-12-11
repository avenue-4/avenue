//! `Window` demo: a winit window showing `Window` windows and controls, with
//! input going through the same path as the game (winit → canvas events →
//! the window manager's message targets).
//!
//! Threads: winit owns the main thread (macOS requires it); `Window` lives on a
//! game thread, like the framework does, so modal loops can pump events from
//! inside handlers. Frames are drawn by the software stand-in for the
//! Graphic module (`testing::SoftDrawContext` on a `MemBuffer`) at the
//! logical UI size and scaled to the window by the presenter.
//!
//! `cargo run -p av-win --example gzwin_demo --features winit,script`
//! Env: `GZWIN_DEMO_SECONDS=n` closes after n seconds; the window rect is
//! printed as `RECT x y w h` (points) for `screencapture -R`.

#[path = "support/font.rs"]
mod font;
#[path = "support/present.rs"]
mod present;
#[cfg(feature = "script")]
#[path = "support/res.rs"]
mod res;
#[path = "support/ui.rs"]
mod ui;
#[path = "support/ui_build.rs"]
mod ui_build;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use av_win::platform::{CanvasEventSender, WinEventQueue};
use av_win::winit_input::WinitInput;
use framework::cast::*;

const W: u32 = 800;
const H: u32 = 600;

/// Display list (`x`, `y`, `scale`) plus the primary size, sent when the displays change.
type DisplayInfo = (Vec<(u32, u32, u32)>, (u32, u32));

type Frame = Arc<Mutex<Option<(u32, u32, Vec<u8>)>>>;

struct App {
    window: Option<Arc<Window>>,
    presenter: Option<present::Presenter>,
    input: Option<WinitInput>,
    frame: Frame,
    sender: Option<CanvasEventSender>,
    scale_tx: Option<std::sync::mpsc::Sender<(u32, av_win::winit_input::MacKeyState)>>,
    display_tx: Option<std::sync::mpsc::Sender<DisplayInfo>>,
    started: Instant,
    limit: Option<Duration>,
    printed_rect: bool,
    /// The last frame, presented again when the game thread has not drawn a
    /// new one (a resize or a display change otherwise leaves the window black).
    last: Option<(u32, u32, Vec<u8>)>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("GZWin")
            .with_inner_size(winit::dpi::LogicalSize::new(f64::from(W), f64::from(H)))
            .with_resizable(false);
        let window = Arc::new(el.create_window(attrs).expect("window"));
        self.presenter = Some(present::Presenter::new(window.clone()));
        let sender = self.sender.take().expect("sender");
        let input = WinitInput::new(sender, (W, H), window.scale_factor());
        // The display's modes for MacDisplay::GetNthNativeResolution.
        if let Some(tx) = self.display_tx.take() {
            let d = match window.current_monitor() {
                Some(m) => (
                    m.video_modes().map(|v| (v.size().width, v.size().height, u32::from(v.bit_depth()))).collect(),
                    (m.size().width, m.size().height),
                ),
                None => (Vec::new(), (2560, 1600)),
            };
            let _ = tx.send(d);
        }
        // HD UI: the game draws W×H UI pixels at the display's scale; the
        // game thread also gets the key state GetKeyState reads.
        if let Some(tx) = self.scale_tx.take() {
            let _ = tx.send((window.scale_factor().round().max(1.0).trunc_sat::<u32>(), input.key_state()));
        }
        self.input = Some(input);
        self.window = Some(window);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let Some(input) = self.input.as_mut()
            && input.handle(&event)
        {
            el.exit();
            return;
        }
        match event {
            WindowEvent::Resized(sz) => {
                if let Some(p) = self.presenter.as_mut() {
                    p.resize(sz.width, sz.height);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Some(f) = self.frame.lock().unwrap().take() {
                    self.last = Some(f);
                }
                if let (Some((w, h, px)), Some(p)) = (self.last.as_ref(), self.presenter.as_mut()) {
                    p.present(*w, *h, px);
                    if !self.printed_rect
                        && let Some(win) = self.window.as_ref()
                    {
                        let s = win.scale_factor();
                        if let Ok(pos) = win.inner_position() {
                            let sz = win.inner_size();
                            println!(
                                "RECT {} {} {} {}",
                                (f64::from(pos.x) / s).round(),
                                (f64::from(pos.y) / s).round(),
                                (f64::from(sz.width) / s).round(),
                                (f64::from(sz.height) / s).round()
                            );
                            self.printed_rect = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(limit) = self.limit
            && self.started.elapsed() > limit
        {
            el.exit();
            return;
        }
        if let Some(w) = self.window.as_ref() {
            w.request_redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16)));
    }
}

fn main() {
    let limit = std::env::var("GZWIN_DEMO_SECONDS").ok().and_then(|s| s.parse::<u64>().ok()).map(Duration::from_secs);
    let frame: Frame = Arc::new(Mutex::new(None));
    let (sender_tx, sender_rx) = std::sync::mpsc::channel::<CanvasEventSender>();
    let (scale_tx, scale_rx) = std::sync::mpsc::channel::<(u32, av_win::winit_input::MacKeyState)>();
    let (display_tx, display_rx) = std::sync::mpsc::channel::<DisplayInfo>();
    let game_frame = frame.clone();
    let game = std::thread::spawn(move || {
        let (queue, sender) = WinEventQueue::new();
        sender_tx.send(sender).unwrap();
        let display = display_rx.recv().ok();
        let (scale, key_state) = scale_rx.recv().unwrap_or((1, av_win::winit_input::MacKeyState::default()));
        if let Some(d) = display {
            ui_build::DISPLAY.with(|x| *x.borrow_mut() = d);
        }
        ui::run(&queue, W, H, scale, key_state, game_frame);
    });
    let sender = sender_rx.recv().unwrap();
    let el = EventLoop::new().expect("event loop");
    let mut app = App {
        window: None,
        presenter: None,
        input: None,
        frame,
        sender: Some(sender.clone()),
        scale_tx: Some(scale_tx),
        display_tx: Some(display_tx),
        started: Instant::now(),
        limit,
        printed_rect: false,
        last: None,
    };
    el.run_app(&mut app).expect("run");
    sender.send(av_win::platform::CanvasEvent::Quit);
    let _ = game.join();
}
