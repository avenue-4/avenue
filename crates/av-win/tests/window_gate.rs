//! The window gate: while a front end draws its own interface over the game, only the windows the gate lets through
//! draw and take input; without a gate every window draws and takes input as before.

use std::cell::RefCell;
use std::rc::Rc;

use av_win::flags::*;
use av_win::message::{Message, msg};
use av_win::mgr::{WindowGate, WindowManager};
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::testing::{self, TestGraphicSystem};
use av_win::win::{WinInterface, WinMessageFilter, WinRef, Window, finish_new};
use framework::math::Rect;

type Log = Rc<RefCell<Vec<String>>>;

/// A window that fills its area with one colour and logs its paints, clicks, mouse enters and keys.
struct Pane {
    win: Window,
    name: &'static str,
    color: u32,
    log: Log,
}

impl Pane {
    fn push(&self, s: &str) {
        self.log.borrow_mut().push(format!("{}:{s}", self.name));
    }
}

impl WinInterface for Pane {
    av_win::impl_win_plumbing!(win);

    fn on_paint(&self) -> bool {
        self.push("paint");
        if self.color != 0
            && let Some(dc) = self.get_draw_context()
        {
            dc.set_color(self.color);
            dc.fill(&Rect::new(0, 0, self.get_w(), self.get_h()));
        }
        true
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, _f: u32) -> bool {
        self.push(&format!("downL({x},{y})"));
        true
    }
    fn on_mouse_enter(&self, _prev: Option<&WinRef>) -> bool {
        self.push("enter");
        false
    }
    fn on_key_down(&self, key: u32, _f: u32) -> bool {
        self.push(&format!("keydown({key})"));
        true
    }
}

/// A key filter that logs the keys it sees.
struct KeySpy(Log);

impl WinMessageFilter for KeySpy {
    fn do_message(&self, _w: Option<&WinRef>, m: &mut Message) -> bool {
        if m.msg_type == msg::KEY_FILTER_PRE && m.p2 == u64::from(msg::KEY_DOWN) {
            let key = m.envelope().map_or(0, |k| k.borrow().p1);
            self.0.borrow_mut().push(format!("filter:keydown({key})"));
        }
        false
    }
}

const GREEN: u32 = 0x00_ff00;
const RED: u32 = 0xff_0000;
const BLUE: u32 = 0x00_00ff;
const GREY: u32 = 0x40_4040;
const WHITE: u32 = 0xff_ffff;

/// The game's tree in small: an app window holding a screen; on the screen a world window and a private-buffer
/// world window, and in front of them a classic panel with a button. The overlay sits in a corner of the screen.
struct Game {
    wm: Rc<WindowManager>,
    gs: Rc<TestGraphicSystem>,
    log: Log,
    screen: WinRef,
    world: WinRef,
    buffered: WinRef,
    panel: WinRef,
    button: WinRef,
    overlay: WinRef,
}

fn pane(parent: &WinRef, name: &'static str, color: u32, log: &Log, area: (i32, i32, i32, i32)) -> WinRef {
    let w: WinRef = finish_new(Pane { win: Window::new(), name, color, log: log.clone() });
    w.set_area(area.0, area.1, area.2, area.3);
    assert!(parent.child_add(&w));
    w
}

fn game() -> Game {
    let (wm, gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let app = pane(&main, "app", 0, &log, (0, 0, 800, 600));
    let screen = pane(&app, "screen", GREY, &log, (0, 0, 800, 600));
    let world = pane(&screen, "world", GREEN, &log, (0, 0, 400, 600));
    let buffered = pane(&screen, "buffered", BLUE, &log, (500, 300, 600, 400));
    buffered.set_flag(PRIVATE_BUFFER, true);
    let panel = pane(&screen, "panel", RED, &log, (300, 0, 800, 200));
    let button = pane(&panel, "button", WHITE, &log, (50, 10, 150, 60));
    let overlay = pane(&screen, "overlay", 0, &log, (700, 500, 800, 600));
    wm.set_overlay(Some(&overlay));
    log.borrow_mut().clear();
    Game { wm, gs, log, screen, world, buffered, panel, button, overlay }
}

impl Game {
    /// Lets through the app, the screen, both world windows and the button (which still sits in the gated panel).
    fn gate(&self) {
        let allowed: Vec<u64> = [&self.screen, &self.world, &self.buffered, &self.button]
            .iter()
            .map(|w| w.win().handle())
            .chain(self.screen.get_parent_win().map(|a| a.win().handle()))
            .collect();
        let gate: Rc<WindowGate> = Rc::new(move |w: &WinRef| allowed.contains(&w.win().handle()));
        self.wm.set_window_gate(Some(gate));
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }

    fn pixel(&self, x: u32, y: u32) -> u32 {
        self.gs.screen.pixel(x, y) & 0xff_ffff
    }

    fn click(&self, x: i32, y: i32) {
        let mut m = Message::mouse(msg::MOUSE_DOWN_L, x, y, 0, 0);
        self.wm.process_mouse_message(&mut m);
    }

    fn key(&self, key: u32) {
        let mut m = Message::new(msg::KEY_DOWN, u64::from(key), 0, 0);
        self.wm.process_keyboard_message(&mut m);
    }
}

#[test]
fn with_a_gate_only_the_windows_it_lets_through_paint() {
    let g = game();
    g.gate();
    assert!(g.wm.plot());
    assert_eq!(g.take(), ["app:paint", "screen:paint", "world:paint", "buffered:paint"]);
    // The world shows where the classic panel stands, the private buffer is presented, the panel and its button
    // (let through itself, but inside the gated panel) never reach the screen.
    assert_eq!(g.pixel(350, 100), GREEN);
    assert_eq!(g.pixel(360, 20), GREEN);
    assert_eq!(g.pixel(600, 100), GREY);
    assert_eq!(g.pixel(550, 350), BLUE);
    assert!(g.wm.lets_through(&g.world) && g.wm.lets_through(&g.overlay));
    assert!(!g.wm.lets_through(&g.panel) && !g.wm.lets_through(&g.button));
    // A clean private buffer is not painted again, only presented.
    assert!(g.wm.plot());
    assert_eq!(g.take(), ["app:paint", "screen:paint", "world:paint"]);
    assert_eq!(g.pixel(550, 350), BLUE);
}

#[test]
fn without_a_gate_every_window_paints_as_before() {
    let g = game();
    assert!(g.wm.plot());
    let before = g.take();
    assert_eq!(
        before,
        ["app:paint", "screen:paint", "world:paint", "buffered:paint", "panel:paint", "button:paint", "overlay:paint"]
    );
    assert_eq!((g.pixel(350, 100), g.pixel(360, 20), g.pixel(550, 350)), (RED, WHITE, BLUE));
    // A gate taken away leaves the plot as it was.
    g.gate();
    g.wm.set_window_gate(None);
    g.buffered.invalidate_self();
    assert!(g.wm.plot());
    assert_eq!(g.take(), before);
    assert!(g.wm.lets_through(&g.panel));
}

#[test]
fn gated_windows_get_no_mouse_and_the_overlay_keeps_it() {
    let g = game();
    // Without a gate the button in the panel is hit.
    g.click(360, 20);
    assert_eq!(g.take(), ["button:enter", "button:downL(10,10)"]);
    g.gate();
    // On the panel and on its button the click goes to the world underneath, in the world's coordinates.
    g.click(350, 100);
    g.click(360, 20);
    assert_eq!(g.take(), ["world:enter", "world:downL(350,100)", "world:downL(360,20)"]);
    // Off the world, the screen takes it; the overlay keeps its corner.
    g.click(650, 100);
    g.click(710, 510);
    assert_eq!(g.take(), ["screen:enter", "screen:downL(650,100)", "overlay:enter", "overlay:downL(10,10)"]);
    assert!(Rc::ptr_eq(&g.wm.window_at(360, 20).unwrap(), &g.world));
    assert!(Rc::ptr_eq(&g.wm.window_at(710, 510).unwrap(), &g.overlay));
}

#[test]
fn a_gated_modal_window_leaves_only_the_overlay_clickable() {
    let g = game();
    g.gate();
    let (canvas, _sender) = WinEventQueue::new();
    g.wm.set_canvas(Some(canvas.clone()));
    let dlg = pane(&g.wm.get_main_window().unwrap(), "dlg", RED, &g.log, (200, 200, 300, 300));
    // A click on the dialog, one on the world, one on the overlay.
    for (x, y) in [(210, 220), (100, 100), (710, 510)] {
        canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x, y, key_flags: 0, wheel: 0 });
    }
    {
        let wm = g.wm.clone();
        let d = dlg.clone();
        testing::framework_with_idle(&g.wm, &canvas, move || {
            wm.end_modal(&d, 1);
        });
    }
    assert_eq!(g.wm.do_modal_win(&dlg), 1);
    let l: Vec<String> = g.take().into_iter().filter(|s| s.contains("downL")).collect();
    assert_eq!(l, ["overlay:downL(10,10)"]);
}

#[test]
fn keys_for_a_gated_window_go_to_its_nearest_window_let_through() {
    let g = game();
    let spy: Rc<dyn WinMessageFilter> = Rc::new(KeySpy(g.log.clone()));
    g.wm.register_key_filter(spy);
    g.wm.set_focus(Some(&g.button));
    g.key(65);
    assert_eq!(g.take(), ["filter:keydown(65)", "button:keydown(65)"]);
    g.gate();
    g.key(66);
    assert_eq!(g.take(), ["filter:keydown(66)", "screen:keydown(66)"]);
}
