//! `AVENUE_CITY_INPUT=step,step,...`: a developer hook that drives the city view with synthetic input through the window manager, the way the platform event pump does, so the events follow the normal route: hit test or capture, window message dispatch, the view window's message slots, its view input controls, the key envelope 27 and the accelerator, the command server and the view's command processing.
//! Steps, one every `STEP` frames from `AVENUE_CITY_INPUT_FRAME` (default 40):
//! `wheel` (wheel up at the view's center), `zoomin` / `zoomout` (the view's `ZoomIn` / `ZoomOut`), `zoomkey` / `rotate` / `rotatel` (the keys the accelerator maps to `ZoomIn` / `RotateRight` / `RotateLeft`), `save` (the save command's key), `scroll` (the key of the up-arrow scroll command held for 10 frames), `rdrag` (right button down, a 120 px drag, up), `rclick` / `rclick=x:y` (right click, by default up-right of the center: centers the camera on the picked point, using the view's model picking), `lclick` / `lclick=x:y` (left button down there, up 6 frames later, so the active tool draws while it is held), `ldrag` (left button down at the center, a 120 px drag over 12 frames, up), `cmd=0xID` (the key the view's accelerator maps to that command, e.g. `cmd=0x6a935d36` `DemolishTool`), `pause`, `speed3` (click on the main panel's buttons), `dataview[=0x50NN]` (a data view button of the map view, default 0x5002), `click=0xID` (a button anywhere under the main window), `dump` (the shown windows).
//! Every mouse event carries the key flags of the buttons then held (0x10 left, 0x20 right), as the canvas sends them. Before the first step and after each one the camera, the simulator and the view state go to stderr as a `city-input` line; with `AVENUE_CITY_INPUT_SHOT=<prefix>` the screen too, as `<prefix>-<n>.png`.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_win::Message;
use av_win::message::msg;

pub const STEP: u32 = 20;

/// The commands the steps look up in the accelerator: `ZoomIn`, `RotateRight`, `RotateLeft`, the up-arrow key scroll.
const CMD_ZOOM_IN: u32 = 1788042423;
const CMD_ROTATE_RIGHT: u32 = 1788042444;
const CMD_ROTATE_LEFT: u32 = 1788042441;
const CMD_KEY_SCROLL_UP: u32 = 1788042461;
/// The save command, which requests a city save.
const CMD_SAVE_CITY: u32 = 1788042806;
/// The main panel's pause button and the 3rd speed button (`view3_d_win.rs` `PAUSE_BUTTON`,
/// `SPEED_BUTTONS`).
const PAUSE_BUTTON: u32 = avenue::view3_d_win::PAUSE_BUTTON;
const SPEED3_BUTTON: u32 = 0x8998_bbdf;

/// A mouse event due at a frame: (frame, kind, x, y, modifiers).
type PendingMouse = (u32, u32, i32, i32, u32);

pub struct CityInput {
    pub steps: Vec<String>,
    pub start: u32,
    pub shot: Option<String>,
    /// A key to release at a frame (the held scroll key).
    pending_up: std::cell::Cell<Option<(u32, u32, u32)>>,
    /// Mouse events due at a frame: (frame, kind, x, y, modifiers) (the right-button drag spreads
    /// over frames, as a hand does, so the scroll control sees the button held across ticks).
    pending_mouse: std::cell::RefCell<Vec<PendingMouse>>,
    /// The SDL mouse state `GetAsyncKeyState` reads (the OS pump updates it on real events; here
    /// each synthetic button event does, before the message goes out, as SDL's pump would).
    key_state: av_win::winit_input::MacKeyState,
    /// The synthetic button mask (`SDL_BUTTON_LMASK` / RMASK).
    buttons: std::cell::Cell<u32>,
}

impl CityInput {
    pub fn from_env(key_state: av_win::winit_input::MacKeyState) -> Option<Self> {
        let s = std::env::var("AVENUE_CITY_INPUT").ok()?;
        Some(Self {
            steps: s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
            start: std::env::var("AVENUE_CITY_INPUT_FRAME").ok().and_then(|s| s.parse().ok()).unwrap_or(40),
            shot: std::env::var("AVENUE_CITY_INPUT_SHOT").ok(),
            pending_up: std::cell::Cell::new(None),
            pending_mouse: std::cell::RefCell::new(Vec::new()),
            key_state,
            buttons: std::cell::Cell::new(0),
        })
    }

    /// Called on every city frame `n` with the screen; returns the PNG path to write, if any.
    pub fn on_frame(&self, n: u32) -> Option<String> {
        if n < self.start {
            return None;
        }
        if let Some((frame, vkey, mods)) = self.pending_up.get()
            && n == frame
        {
            self.pending_up.set(None);
            key(msg::KEY_UP, vkey, mods);
        }
        let due: Vec<_> = {
            let mut p = self.pending_mouse.borrow_mut();
            let due = p.iter().copied().filter(|e| e.0 == n).collect();
            p.retain(|e| e.0 != n);
            due
        };
        for (_, kind, x, y, mods) in due {
            self.mouse(kind, x, y, mods, 0);
        }
        let rel = n - self.start;
        let k = (rel / STEP) as usize;
        if rel.is_multiple_of(STEP) && k <= self.steps.len() {
            let label = if k == 0 { "before".to_string() } else { self.steps[k - 1].clone() };
            avenue::log_line!("avenue: city-input {k} {label}: {}", state());
            if k < self.steps.len() {
                self.run(&self.steps[k], n);
            }
            return self.shot.as_ref().map(|p| format!("{p}-{k}.png"));
        }
        None
    }

    fn run(&self, step: &str, n: u32) {
        let Some(view) = view() else {
            avenue::log_line!("avenue: city-input: no view");
            return;
        };
        let w = av_iface::View3DWinInterface::as_igz_win(&*view).expect("view win");
        let (mut cx, mut cy) = (w.get_w() / 2, w.get_h() / 2);
        w.window_to_screen_coordinates(&mut cx, &mut cy);
        let focus = av_win::services::wm().and_then(|m| m.get_focus()).map(|f| f.get_id());
        avenue::log_line!("avenue: city-input step {step} (view center {cx},{cy}; focus {focus:x?})");
        match step {
            "wheel" => {
                self.mouse(msg::MOUSE_MOVE, cx, cy, 0, 0);
                self.mouse(msg::MOUSE_WHEEL, cx, cy, 0, 120);
            }
            // The view's own ZoomIn / ZoomOut, as a trackpad pinch.
            "zoomin" => {
                view.zoom_in();
            }
            "zoomout" => {
                view.zoom_out();
            }
            "zoomkey" => self.press_cmd(&view, CMD_ZOOM_IN, None, n),
            "rotate" => self.press_cmd(&view, CMD_ROTATE_RIGHT, None, n),
            "rotatel" => self.press_cmd(&view, CMD_ROTATE_LEFT, None, n),
            "scroll" => self.press_cmd(&view, CMD_KEY_SCROLL_UP, Some(10), n),
            "save" => self.press_cmd(&view, CMD_SAVE_CITY, None, n),
            "rdrag" => {
                self.mouse(msg::MOUSE_MOVE, cx, cy, 0, 0);
                self.mouse(msg::MOUSE_DOWN_R, cx, cy, 0, 0);
                let mut p = self.pending_mouse.borrow_mut();
                for i in 1..=12u32 {
                    p.push((n + i, msg::MOUSE_MOVE, cx + 10 * i.cast_signed(), cy, 0));
                }
                p.push((n + 14, msg::MOUSE_UP_R, cx + 120, cy, 0));
            }
            rc if rc == "rclick" || rc.starts_with("rclick=") => {
                // `rclick=x:y`: the right click at that point of the view instead of the default.
                let at = rc
                    .strip_prefix("rclick=")
                    .and_then(|v| v.split_once(':'))
                    .and_then(|(a, b)| Some((a.parse::<i32>().ok()?, b.parse::<i32>().ok()?)));
                let (x, y) = at.unwrap_or((cx + w.get_w() / 5, cy - w.get_h() / 6));
                self.mouse(msg::MOUSE_MOVE, x, y, 0, 0);
                self.mouse(msg::MOUSE_DOWN_R, x, y, 0, 0);
                self.mouse(msg::MOUSE_UP_R, x, y, 0, 0);
            }
            lc if lc == "lclick" || lc.starts_with("lclick=") => {
                // `lclick=x:y`: the left click at that point instead of the view's center.
                let at = lc
                    .strip_prefix("lclick=")
                    .and_then(|v| v.split_once(':'))
                    .and_then(|(a, b)| Some((a.parse::<i32>().ok()?, b.parse::<i32>().ok()?)));
                let (x, y) = at.unwrap_or((cx, cy));
                self.mouse(msg::MOUSE_MOVE, x, y, 0, 0);
                self.mouse(msg::MOUSE_DOWN_L, x, y, 0, 0);
                self.pending_mouse.borrow_mut().push((n + 6, msg::MOUSE_UP_L, x, y, 0));
            }
            // `ldown[=x:y]` / `lmove=x:y` / `lup[=x:y]`: the left button pressed, the mouse
            // moved with it held, and released, each as its own step, so the screen of the step
            // after shows the active tool's preview while the button is still down.
            ld if ld == "ldown"
                || ld.starts_with("ldown=")
                || ld.starts_with("lmove=")
                || ld == "lup"
                || ld.starts_with("lup=") =>
            {
                let at = ld
                    .split_once('=')
                    .and_then(|(_, v)| v.split_once(':'))
                    .and_then(|(a, b)| Some((a.parse::<i32>().ok()?, b.parse::<i32>().ok()?)));
                let (x, y) = at.unwrap_or((cx, cy));
                if ld.starts_with("ldown") {
                    self.mouse(msg::MOUSE_MOVE, x, y, 0, 0);
                    self.mouse(msg::MOUSE_DOWN_L, x, y, 0, 0);
                } else if ld.starts_with("lmove") {
                    self.mouse(msg::MOUSE_MOVE, x, y, 0, 0);
                } else {
                    self.mouse(msg::MOUSE_UP_L, x, y, 0, 0);
                }
            }
            "ldrag" => {
                self.mouse(msg::MOUSE_MOVE, cx, cy, 0, 0);
                self.mouse(msg::MOUSE_DOWN_L, cx, cy, 0, 0);
                let mut p = self.pending_mouse.borrow_mut();
                for i in 1..=12u32 {
                    p.push((n + i, msg::MOUSE_MOVE, cx + 10 * i.cast_signed(), cy, 0));
                }
                p.push((n + 14, msg::MOUSE_UP_L, cx + 120, cy, 0));
            }
            c if c.starts_with("cmd=") => {
                let id = u32::from_str_radix(c[4..].trim_start_matches("0x"), 16).unwrap_or(0);
                self.press_cmd(&view, id, None, n);
            }
            "pause" => self.click_button(&view, PAUSE_BUTTON),
            "speed3" => self.click_button(&view, SPEED3_BUTTON),
            dv if dv.starts_with("dataview") => {
                // `dataview` or `dataview=0x5002`: a data view button (0x5001..0x5011) of the map view.
                let id = dv
                    .split_once('=')
                    .and_then(|(_, v)| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
                    .unwrap_or(0x5002);
                // The buttons are siblings of the map view (0x4200), under its parent, and stay hidden until the main panel's data view button (0x99887755) shows the panel.
                let mv = view.map_view.borrow().clone();
                let parent = mv.as_ref().and_then(|r| r.get_parent_win());
                let shown = mv.as_ref().is_some_and(|m| m.is_visible());
                if !shown {
                    // The panel's button lives in the mayor mode panel, which is closed here: the sub panel is shown the same way that button shows it.
                    view.show_mayor_sub_panel(avenue::view3_d_win::PANEL_498);
                }
                match parent {
                    Some(p) => self.click_button_in(&p, id),
                    None => self.click_button(&view, id),
                }
            }
            c if c.starts_with("click=") => {
                // `click=0xID`: a left click on the button `id` anywhere under the main window
                // (the sidebar menus and their tool buttons).
                let id = u32::from_str_radix(c[6..].trim_start_matches("0x"), 16).unwrap_or(0);
                match av_win::services::wm().and_then(|m| m.get_main_window()) {
                    Some(main) => self.click_button_in(&main, id),
                    None => avenue::log_line!("avenue: city-input: no main window"),
                }
            }
            "dump" => {
                // The shown windows under the main window, with id, type and screen rect.
                fn dump(w: &av_win::win::WinRef, d: usize, ox: i32, oy: i32) {
                    if !w.is_visible() {
                        return;
                    }
                    let (x, y) = (ox + w.get_l(), oy + w.get_t());
                    avenue::log_line!(
                        "avenue: city-input: win {:indent$}{:#010x} ({x},{y},{}x{})",
                        "",
                        w.get_id(),
                        w.get_w(),
                        w.get_h(),
                        indent = d * 2
                    );
                    for c in w.win().children().iter() {
                        dump(c, d + 1, x, y);
                    }
                }
                if let Some(main) = av_win::services::wm().and_then(|m| m.get_main_window()) {
                    dump(&main, 0, 0, 0);
                }
            }
            other => avenue::log_line!("avenue: city-input: unknown step {other}"),
        }
    }

    /// One synthetic mouse event; `mods` is the modifier part of the key flags (0x1/0x2/0x4),
    /// the button part comes from the buttons held after it ([`synthetic_mouse`]).
    fn mouse(&self, kind: u32, x: i32, y: i32, mods: u32, wheel: i32) {
        let (b, flags) = synthetic_mouse(self.buttons.get(), kind, mods);
        self.buttons.set(b);
        self.key_state.set_mouse_buttons(b);
        let Some(wm) = av_win::services::wm() else { return };
        let mut m = Message::mouse(kind, x, y, flags, wheel);
        let r = wm.process_mouse_message(&mut m);
        if kind != msg::MOUSE_MOVE && std::env::var_os("AVENUE_CITY_INPUT_TRACE").is_some() {
            let id = |w: Option<av_win::win::WinRef>| w.map(|w| format!("{:#x}", w.get_id()));
            avenue::log_line!(
                "avenue: city-input: mouse {kind} at {x},{y} -> {r}; mouse win {:?}; capture {:?}",
                id(wm.get_current_mouse_win()),
                id(wm.get_capture())
            );
        }
    }

    /// Left click at the center of the main panel's button `id` (screen coordinates).
    fn click_button(&self, view: &avenue::view3_d_win::View3DWin, id: u32) {
        let Some(panel) = view.main_panel.borrow().clone() else {
            avenue::log_line!("avenue: city-input: no main panel");
            return;
        };
        self.click_button_in(&panel, id);
    }

    /// Left click at the center of the button `id` under `panel` (screen coordinates).
    fn click_button_in(&self, panel: &av_win::win::WinRef, id: u32) {
        let Some(b) = panel.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN) else {
            avenue::log_line!("avenue: city-input: no button {id:#x}");
            return;
        };
        let (mut x, mut y) = (b.get_w() / 2, b.get_h() / 2);
        b.window_to_screen_coordinates(&mut x, &mut y);
        avenue::log_line!(
            "avenue: city-input: button {id:#x} at {x},{y} visible={} enabled={}",
            b.is_visible(),
            b.is_enabled()
        );
        self.mouse(msg::MOUSE_MOVE, x, y, 0, 0);
        self.mouse(msg::MOUSE_DOWN_L, x, y, 0, 0);
        self.mouse(msg::MOUSE_UP_L, x, y, 0, 0);
    }

    /// Presses the key the view's accelerator (`key_accelerator`) maps to `cmd`, released at once
    /// or `hold` frames later.
    fn press_cmd(&self, view: &avenue::view3_d_win::View3DWin, cmd: u32, hold: Option<u32>, n: u32) {
        let Some(acc) = view.key_accelerator.borrow().clone() else {
            avenue::log_line!("avenue: city-input: no key accelerator");
            return;
        };
        let mut keys = Vec::new();
        acc.get_keys_for_accelerator(cmd, &mut keys, 8);
        // pack_key: vkey in the low 16 bits, the modifiers above, bit 28 = key up.
        let Some(&k) = keys.iter().find(|k| *k >> 28 == 0) else {
            avenue::log_line!("avenue: city-input: no key for command {cmd:#x} ({keys:x?})");
            return;
        };
        let (vkey, mods) = (k & 0xffff, (k >> 16) & 0xfff);
        avenue::log_line!("avenue: city-input: command {cmd:#x} is key {vkey:#x} mods {mods:#x}");
        key(msg::KEY_DOWN, vkey, mods);
        match hold {
            Some(h) => self.pending_up.set(Some((n + h, vkey, mods))),
            None => key(msg::KEY_UP, vkey, mods),
        }
    }
}

/// The SDL button mask after the synthetic mouse event `kind` from the mask `b`, and the key flags sent with it: `mods` plus the held buttons' state (`av_win::winit_input::button_key_flags`, as `WinitInput::key_flags` / `move_flags` build them), so a down and every move with the left button held carry 0x10 and the up none, as a real drag. The zone tool ends its drag on a move without 0x10, so the earlier `ldrag` (moves with 1, the shift bit) zoned nothing past the mouse-down cell.
fn synthetic_mouse(b: u32, kind: u32, mods: u32) -> (u32, u32) {
    use av_win::winit_input::mouse_mask;
    let b = match kind {
        msg::MOUSE_DOWN_L => b | mouse_mask::LEFT,
        msg::MOUSE_UP_L => b & !mouse_mask::LEFT,
        msg::MOUSE_DOWN_R => b | mouse_mask::RIGHT,
        msg::MOUSE_UP_R => b & !mouse_mask::RIGHT,
        _ => b,
    };
    (b, mods | av_win::winit_input::button_key_flags(b))
}

fn view() -> Option<Rc<avenue::view3_d_win::View3DWin>> {
    avenue::view3_d_win::View3DWin::concrete(&ctx().try_view3d()?)
}

fn key(kind: u32, vkey: u32, mods: u32) {
    let Some(wm) = av_win::services::wm() else { return };
    let mut m = Message::key(kind, vkey, mods, 1);
    wm.process_keyboard_message(&mut m);
}

/// The camera (zoom, rotation, target), the simulator (paused, speed) and the view's current
/// input control, as one line.
fn state() -> String {
    let Some(view) = view() else { return "no view".into() };
    let cam = view.camera.borrow().clone();
    let cam = cam.as_ref().and_then(|c| {
        avenue::camera_control::CameraControlImpl::concrete(c).map(|c| {
            let t = c.view_target_position.get();
            let poly: Vec<String> =
                c.scroll_bounds_polygon.borrow().iter().map(|p| format!("({:.0},{:.0})", p.x, p.y)).collect();
            format!(
                "zoom {} rot {} view target ({:.1}, {:.1}, {:.1}) city ({}, {}) bounds {} [{}]",
                c.zoom.get(),
                c.rotation.get(),
                t[0],
                t[1],
                t[2],
                c.city_width.get(),
                c.city_depth.get(),
                c.scroll_bounds_enabled.get(),
                poly.join(" ")
            )
        })
    });
    let sim = view.simulator.borrow().clone().map(|s| format!("paused {} speed {}", s.is_paused(), s.get_sim_speed()));
    let ctl = view.view_input_controls.borrow().len();
    let vu = ctx().try_view_utilities().map_or("no vu".to_string(), |v| {
        avenue::view_utilities::with_view_utilities(&v, |v| format!("vu city ({}, {})", v.city_width, v.city_depth))
    });
    let dv = view.map_view.borrow().clone().map_or("no map view".to_string(), |w| {
        match av_ui::win_map_view::WinMapView::concrete(&w) {
            Some(m) => format!("data view {:#x} mode {}", m.current_view_instance(), m.large_view()),
            None => format!("map view? {:#x}", w.get_id()),
        }
    });
    let scroll =
        format!("scrolling {} key ({}, {})", view.scrolling.get(), view.key_scroll_x.get(), view.key_scroll_y.get());
    format!(
        "{} | {} | {scroll} | controls {} | {dv} | {vu}",
        cam.unwrap_or_else(|| "no camera".into()),
        sim.unwrap_or_else(|| "no sim".into()),
        ctl
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use av_win::message::key_flags::{LBUTTON, RBUTTON, SHIFT};

    /// A synthetic left drag gives the flags of a real one (the winit path's
    /// `public_steps_give_the_canvas_events_of_a_click_and_a_key`): down and moves 0x10, up 0;
    /// the right button 0x20; modifiers pass through.
    #[test]
    fn synthetic_drag_carries_the_held_button() {
        let (b, f) = synthetic_mouse(0, msg::MOUSE_MOVE, 0);
        assert_eq!(f, 0);
        let (b, f) = synthetic_mouse(b, msg::MOUSE_DOWN_L, 0);
        assert_eq!(f, LBUTTON);
        let (b, f) = synthetic_mouse(b, msg::MOUSE_MOVE, 0);
        assert_eq!(f, LBUTTON, "a move with the left button held must carry 0x10 (zone OnMouseMove)");
        let (b, f) = synthetic_mouse(b, msg::MOUSE_MOVE, SHIFT);
        assert_eq!(f, LBUTTON | SHIFT);
        let (b, f) = synthetic_mouse(b, msg::MOUSE_UP_L, 0);
        assert_eq!((b, f), (0, 0));
        let (b, f) = synthetic_mouse(b, msg::MOUSE_DOWN_R, 0);
        assert_eq!(f, RBUTTON);
        let (b, f) = synthetic_mouse(b, msg::MOUSE_MOVE, 0);
        assert_eq!(f, RBUTTON);
        assert_eq!(synthetic_mouse(b, msg::MOUSE_UP_R, 0), (0, 0));
    }
}
