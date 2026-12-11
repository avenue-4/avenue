//! The game-thread side of the demo: `Window` services, the window tree, the
//! Framework loop (`Run`: pump the canvas queue, `OnIdle`: the window
//! manager's tick, then a draw tick that plots) and frame hand-off.
//!
//! Drawing: with the `graphic` feature the windows draw through the Graphic
//! crate (DrawContext on a DrawContextAsBuffer screen, DrawSystemImpl
//! private buffers) at the display's scale (HD: the logical UI layout with
//! `scale` physical pixels per UI pixel). `GZWIN_DEMO_DRAW=soft` (or no
//! `graphic` feature) uses `Window`'s test rasteriser instead, at the same
//! scale.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use av_base::{Framework, Service, ServiceRef};
use av_win::WindowManager;
use av_win::platform::{self, WinEventQueue};
use av_win::testing;

pub type Frame = Arc<Mutex<Option<(u32, u32, Vec<u8>)>>>;

enum Screen {
    Soft(Rc<testing::TestGraphicSystem>),
    #[cfg(feature = "graphic")]
    Graphic(Rc<av_win::graphic_bind::GGraphicSystem>),
}

impl Screen {
    fn frame(&self) -> (u32, u32, Vec<u8>) {
        match self {
            Screen::Soft(gs) => {
                let (pw, ph) = gs.screen.physical_size();
                (pw, ph, gs.screen.to_rgba())
            }
            #[cfg(feature = "graphic")]
            Screen::Graphic(gs) => {
                let (pw, ph) = gs.physical_size();
                (pw, ph, gs.screen_rgba())
            }
        }
    }
}

fn setup(w: u32, h: u32, scale: u32) -> (Rc<WindowManager>, Screen) {
    let soft = std::env::var("GZWIN_DEMO_DRAW").is_ok_and(|v| v == "soft");
    #[cfg(feature = "graphic")]
    if !soft {
        let (wm, gs) = av_win::graphic_bind::setup_scaled(w, h, scale).expect("Graphic draw system");
        eprintln!("drawing through the Graphic crate ({w}x{h} at {scale}x)");
        return (wm, Screen::Graphic(gs));
    }
    let _ = soft;
    let (wm, gs) = testing::setup_scaled(w, h, scale);
    eprintln!("drawing through the test rasteriser ({w}x{h} at {scale}x)");
    (wm, Screen::Soft(gs))
}

pub fn run(
    queue: &Rc<WinEventQueue>,
    w: u32,
    h: u32,
    scale: u32,
    key_state: av_win::winit_input::MacKeyState,
    frame: Frame,
) {
    // Framework first: the window manager's Init reads it (fb0), the Window
    // director adds the manager to it as a system service and Init adds it
    // to the tick list.
    let fw = Framework::new();
    let (wm, screen) = setup(w, h, scale);
    let screen = Rc::new(screen);
    wm.keyboard().set_key_state_source(Some(Rc::new(key_state)));
    // MacRequestQuit for the demo: the framework's Quit(0), and the end of
    // the current modal window so the loops unwind (the queue is already
    // marked closed; the draw tick ends any outer modal on the following
    // idles).
    {
        let wm2 = wm.clone();
        let fw2 = Rc::downgrade(&fw);
        queue.set_quit_handler(Some(Box::new(move || {
            if let Some(m) = wm2.get_modal_win() {
                wm2.end_modal(&m, 0);
            }
            if let Some(fw) = fw2.upgrade() {
                fw.quit(0);
            }
        })));
    }
    queue.wait.set(Duration::from_millis(15));
    queue.set_canvas_rect(framework::math::Rect::new(0, 0, w.cast_signed(), h.cast_signed()));
    wm.set_canvas(Some(queue.clone()));
    // The canvas is Run's event pump (and the modal loops').
    platform::install_event_pump(&fw, queue);
    let _built = super::ui_build::build(&wm);
    // GZWIN_DEMO_CLICKS="x,y;x,y": left clicks pushed into the canvas
    // queue after the first frames (they take the same path as the OS's).
    let clicks: Vec<(i32, i32)> = std::env::var("GZWIN_DEMO_CLICKS").ok().map_or_default(|v| {
        v.split(';')
            .filter_map(|p| {
                let (x, y) = p.split_once(',')?;
                Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
            })
            .collect()
    });
    // Drawing is a tick service after the window manager (the demo's
    // stand-in for the message server's and the renderer's services).
    let draw: ServiceRef =
        Rc::new(DrawTick { wm: wm.clone(), queue: queue.clone(), screen, frame, clicks, frame_no: Cell::new(0) });
    fw.add_to_tick(draw);
    fw.run();
}

struct DrawTick {
    wm: Rc<WindowManager>,
    queue: Rc<WinEventQueue>,
    screen: Rc<Screen>,
    frame: Frame,
    clicks: Vec<(i32, i32)>,
    frame_no: Cell<u32>,
}

impl Service for DrawTick {
    fn service_id(&self) -> u32 {
        0x0DE0_0001
    }
    fn set_service_id(&self, _id: u32) {}
    fn service_priority(&self) -> i32 {
        0
    }
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        true
    }
    fn set_service_running(&self, _running: bool) {}
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn on_tick(&self, _n: u32) -> bool {
        let n = self.frame_no.get() + 1;
        self.frame_no.set(n);
        if n == 30 {
            use av_win::message::{key_flags, msg};
            use av_win::platform::CanvasEvent;
            for &(x, y) in &self.clicks {
                self.queue.push(CanvasEvent::Mouse { kind: msg::MOUSE_MOVE, x, y, key_flags: 0, wheel: 0 });
                self.queue.push(CanvasEvent::Mouse {
                    kind: msg::MOUSE_DOWN_L,
                    x,
                    y,
                    key_flags: key_flags::LBUTTON,
                    wheel: 0,
                });
                self.queue.push(CanvasEvent::Mouse { kind: msg::MOUSE_UP_L, x, y, key_flags: 0, wheel: 0 });
            }
        }
        draw(&self.wm, &self.screen, &self.frame);
        true
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

fn draw(wm: &Rc<WindowManager>, screen: &Screen, frame: &Frame) {
    if let (Some(c), Some(m)) = (wm.get_canvas(), wm.get_modal_win())
        && c.is_closed()
    {
        wm.end_modal(&m, 0);
    }
    if let Some(ms) = av_win::services::ms() {
        ms.on_tick();
    }
    wm.invalidate_all_windows();
    wm.plot();
    *frame.lock().unwrap() = Some(screen.frame());
}
