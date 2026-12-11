//! The UI crawler's half of the kernel (design: `.tasks/drafts/ui-crawler.md`): player input through the platform path and the window-tree trace, as `av_test.*` Lua entries.
//! Input. The kernel's queue has no OS window behind it; this module is that OS. It owns a [`WinitInput`] on the kernel's [`CanvasEventSender`], the translator the game uses for winit events, so a synthetic click becomes exactly the canvas events of a real one (kinds, key flags, button bits, pseudo modifier keys).
//! The events are scheduled in pump turns and released by [`on_pump`], which the kernel's event pump calls before each `WinEventQueue::pump_turn` (one turn = one OS frame).
//! The modal loop pumps through the same framework pump (`modal_message_loop` in av-win/src/mgr.rs), so input reaches an open modal dialog too. Nothing here calls a handler: the window manager does the hit test, the capture, message dispatch, the view input controls and the accelerators.
//! Targets are windows by id, never pixels: `click(0x1234)` presses the centre of the front-most visible window with that id; "0xa/0xb/0x1234" also names its ancestors (a suffix of the id chain from the main window).
//! A target outside the open modal window, or covered at its centre by another window, is refused (`nil, why`): a player could not click it.
//! Trace block (`ui_tree`), in this format:
//! ```text
//! ui tool=<class|-> modal=<nest>:<id|-> capture=<id|-> focus=<id|-> | frame=<n>
//! w <depth> <id> <kind> e=<0|1> <x> <y> <w> <h>
//! ```
//! Visible windows only (a hidden window hides its subtree), depth-first in child order (the front-most child first, as the hit test walks them). `kind` is the first interface the window answers among [`KINDS`]. Ids are `0x%08x`. The part after ` | ` is the schedule position.
//! This is the test kernel's fake OS and its probe.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_int;
use std::fmt::Write as _;

use av_win::ids;
use av_win::platform::CanvasEventSender;
use av_win::win::{WinInterface, WinRef};
use av_win::winit_input::{MacKeyState, MouseButton, WinitInput};
use framework::cast::*;
use lua50_sys::*;

use crate::lua::{Ret, arg_num, arg_str, guarded, nil_msg};

// ---------------------------------------------------------------------------------------------
// Input schedule.

/// One OS input event.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Move(i32, i32),
    Button(Btn, bool),
    /// SDL scancode, down, text (`SDL_TEXTINPUT`) when down.
    Key(u32, bool, Option<String>),
    Wheel(f64),
    /// A trackpad two-finger scroll of (dx, dy) logical points (winit `PixelDelta`, phase Moved).
    TrackpadScroll(f64, f64),
    /// A cursor move to the centre of the window `target` (ids from the root, `parse_target`),
    /// resolved when the op runs: a click inside a modal dialog the scheduling click opens, whose
    /// windows do not exist yet when the input is queued. Nothing moves when it is not clickable.
    MoveTo(Vec<u32>),
    /// Only while a modal window is on top (else nothing): Esc down and up. For a crawler that
    /// schedules it behind every click, not knowing which clicks open a dialog.
    EscIfModal,
    /// Only while a modal window is on top (else nothing): a click on its button that reads like
    /// a way out (Cancel, Close, No, OK, Done, in that order; `any` also takes its last enabled
    /// button), or Esc when it has none.
    CloseModal {
        any: bool,
    },
}

/// A mouse button by name (`left`, `right`, `middle`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Btn {
    Left,
    Right,
    Middle,
}

impl Btn {
    pub fn parse(s: Option<&str>) -> Result<Btn, String> {
        match s.unwrap_or("left") {
            "left" | "l" | "L" => Ok(Btn::Left),
            "right" | "r" | "R" => Ok(Btn::Right),
            "middle" | "m" | "M" => Ok(Btn::Middle),
            o => Err(format!("unknown button {o:?} (left, right, middle)")),
        }
    }
    fn winit(self) -> MouseButton {
        match self {
            Btn::Left => MouseButton::Left,
            Btn::Right => MouseButton::Right,
            Btn::Middle => MouseButton::Middle,
        }
    }
}

/// Events due at pump turns. `turn` counts [`Schedule::advance`] calls; an event scheduled with
/// gap `g` is due `g` turns after the previous one (or after the next turn, when none is pending).
#[derive(Default)]
pub struct Schedule {
    turn: u64,
    last_due: u64,
    queue: VecDeque<(u64, Op)>,
}

impl Schedule {
    pub fn push(&mut self, gap: u64, op: Op) {
        // The first event of a burst goes to the next turn; the others follow the previous one.
        let base = if self.last_due > self.turn { self.last_due } else { self.turn + 1 };
        let due = base + gap;
        self.last_due = due;
        self.queue.push_back((due, op));
    }
    /// The next turn: the events now due, in order.
    pub fn advance(&mut self) -> Vec<Op> {
        self.turn += 1;
        let mut out = Vec::new();
        while self.queue.front().is_some_and(|(d, _)| *d <= self.turn) {
            out.push(self.queue.pop_front().unwrap().1);
        }
        out
    }
    pub fn pending(&self) -> usize {
        self.queue.len()
    }
}

struct Input {
    win: WinitInput,
    sched: Schedule,
}

thread_local! {
    static INPUT: RefCell<Option<Input>> = const { RefCell::new(None) };
}

/// Makes this module the OS end of `sender` (a `w` x `h` canvas at scale 1); returns the SDL
/// key/mouse state the game's `GetKeyState` / `GetAsyncKeyState` must read.
pub fn install_input(sender: CanvasEventSender, w: u32, h: u32) -> MacKeyState {
    let win = WinitInput::new(sender, (w, h), 1.0);
    let ks = win.key_state();
    INPUT.with(|i| *i.borrow_mut() = Some(Input { win, sched: Schedule::default() }));
    ks
}

/// One pump turn: the scheduled events now due go into the OS queue (the pump reads them next).
pub fn on_pump() {
    INPUT.with(|i| {
        let mut g = i.borrow_mut();
        let Some(inp) = g.as_mut() else { return };
        for op in inp.sched.advance() {
            match op {
                Op::Move(x, y) => move_cursor(&mut inp.win, x, y),
                Op::Button(b, down) => inp.win.mouse_input(b.winit(), down),
                Op::Key(sc, down, text) => inp.win.keyboard_input(sc, down, text.as_deref()),
                Op::Wheel(l) => inp.win.mouse_wheel_lines(0.0, l),
                Op::TrackpadScroll(dx, dy) => inp.win.trackpad_scroll(dx, dy, av_win::platform::GesturePhase::Moved),
                Op::MoveTo(target) => match clickable_centre(&target) {
                    Ok((x, y)) => inp.win.cursor_moved_logical(x, y),
                    Err(e) => eprintln!("av_test::ui MoveTo {target:x?}: {e}"),
                },
                Op::EscIfModal => {
                    if modal_id().is_some() {
                        inp.win.keyboard_input(ESC_SCANCODE, true, None);
                        inp.win.keyboard_input(ESC_SCANCODE, false, None);
                    }
                }
                Op::CloseModal { any } => {
                    let Some(mid) = modal_id() else { continue };
                    if let Some((x, y)) = modal_way_out(mid, any) {
                        eprintln!("av_test::ui CloseModal {mid:#010x}: click at {x},{y}");
                        inp.win.cursor_moved_logical(x, y);
                        inp.win.mouse_input(Btn::Left.winit(), true);
                        inp.win.mouse_input(Btn::Left.winit(), false);
                    } else {
                        eprintln!("av_test::ui CloseModal {mid:#010x}: no button, Esc");
                        inp.win.keyboard_input(ESC_SCANCODE, true, None);
                        inp.win.keyboard_input(ESC_SCANCODE, false, None);
                    }
                }
            }
        }
    });
}

/// Moves the cursor to (x, y) in logical canvas pixels. A move to where the cursor already is delivers nothing: SDL
/// drops a mouse motion of zero, so the game gets no move event (and no hover redraw) there.
fn move_cursor(win: &mut WinitInput, x: i32, y: i32) {
    if win.cursor() != (x, y) {
        win.cursor_moved_logical(x, y);
    }
}

/// SDL scancode of Esc (`key_scancode("esc")`).
const ESC_SCANCODE: u32 = 41;

/// The id of the modal window on top, if one runs.
fn modal_id() -> Option<u32> {
    av_win::services::wm().and_then(|m| m.get_modal_win()).map(|w| w.get_id())
}

/// The centre of the modal window `mid`'s button that leaves it (see [`Op::CloseModal`]).
fn modal_way_out(mid: u32, any: bool) -> Option<(i32, i32)> {
    let rows = rows();
    let buttons: Vec<&Row> = rows
        .iter()
        .filter(|r| r.kind == "btn" && r.enabled && r.id != mid && r.chain.iter().rev().skip(1).any(|&c| c == mid))
        .collect();
    let caption = |r: &Row| r.win.as_ref().map(|w| w.get_caption().to_lowercase()).unwrap_or_default();
    let pick = ["cancel", "close", "no", "ok", "done"]
        .iter()
        .find_map(|word| buttons.iter().find(|r| caption(r).split(|c: char| !c.is_alphanumeric()).any(|w| w == *word)))
        .or_else(|| if any { buttons.last() } else { None })?;
    let (x, y, w, h) = pick.rect;
    Some((x + w / 2, y + h / 2))
}

/// Queues `ops` (each with its gap in pump turns) for [`on_pump`].
pub fn schedule(ops: impl IntoIterator<Item = (u64, Op)>) -> Result<(), String> {
    INPUT.with(|i| {
        let mut g = i.borrow_mut();
        let inp = g.as_mut().ok_or("no synthetic input (the kernel did not install it)")?;
        for (gap, op) in ops {
            inp.sched.push(gap, op);
        }
        Ok(())
    })
}

pub fn pending() -> usize {
    INPUT.with(|i| i.borrow().as_ref().map_or(0, |inp| inp.sched.pending()))
}

/// A click: move there, the button down on the same turn, up one turn later.
pub fn click_ops(x: i32, y: i32, b: Btn) -> Vec<(u64, Op)> {
    vec![(0, Op::Move(x, y)), (0, Op::Button(b, true)), (1, Op::Button(b, false))]
}

/// A drag: down at the start, `steps` moves one turn apart, up one turn after the last.
pub fn drag_ops(from: (i32, i32), to: (i32, i32), b: Btn, steps: u32) -> Vec<(u64, Op)> {
    let steps = steps.max(1);
    let mut v = vec![(0, Op::Move(from.0, from.1)), (0, Op::Button(b, true))];
    for i in 1..=steps {
        let t = f64::from(i) / f64::from(steps);
        let x = from.0 + (f64::from(to.0 - from.0) * t).round().trunc_sat::<i32>();
        let y = from.1 + (f64::from(to.1 - from.1) * t).round().trunc_sat::<i32>();
        v.push((1, Op::Move(x, y)));
    }
    v.push((1, Op::Button(b, false)));
    v
}

/// SDL scancodes (USB HID usages) of the key names; `mods` are held around the key.
pub fn key_scancode(name: &str) -> Option<u32> {
    let n = name.to_ascii_lowercase();
    let sc = match n.as_str() {
        "esc" | "escape" => 41,
        "enter" | "return" => 40,
        "backspace" => 42,
        "tab" => 43,
        "space" => 44,
        "minus" | "-" => 45,
        "equal" | "=" => 46,
        "period" | "." => 55,
        "delete" | "del" => 76,
        "insert" => 73,
        "home" => 74,
        "end" => 77,
        "pageup" => 75,
        "pagedown" => 78,
        "right" => 79,
        "left" => 80,
        "down" => 81,
        "up" => 82,
        "shift" => 225,
        "ctrl" | "control" => 224,
        "alt" | "option" => 226,
        "cmd" | "command" => 227,
        _ => {
            let b = n.as_bytes();
            if b.len() == 1 && b[0].is_ascii_lowercase() {
                u32::from(b[0] - b'a') + 4
            } else if b.len() == 1 && b[0].is_ascii_digit() {
                if b[0] == b'0' { 39 } else { u32::from(b[0] - b'1') + 30 }
            } else {
                let f = n.strip_prefix('f').and_then(|d| d.parse::<u32>().ok()).filter(|f| (1..=12).contains(f))?;
                57 + f
            }
        }
    };
    Some(sc)
}

/// `"ctrl+shift+s"` -> the key events: modifiers down, the key down (with its text when it is a
/// printable key and no control/command is held), the key up, the modifiers up in reverse.
pub fn key_ops(spec: &str) -> Result<Vec<(u64, Op)>, String> {
    let parts: Vec<&str> = spec.split('+').filter(|p| !p.is_empty()).collect();
    let (key, mods) = parts.split_last().ok_or("empty key")?;
    let mut ops = Vec::new();
    let mut held = Vec::new();
    for m in mods {
        let sc = key_scancode(m).filter(|s| *s >= 224).ok_or_else(|| format!("unknown modifier {m:?}"))?;
        held.push(sc);
        ops.push((0, Op::Key(sc, true, None)));
    }
    let sc = key_scancode(key).ok_or_else(|| format!("unknown key {key:?}"))?;
    let shift = held.contains(&225);
    let ctl = held.iter().any(|s| *s == 224 || *s == 227);
    let text = match key.len() {
        1 if !ctl && key.as_bytes()[0].is_ascii_alphanumeric() => {
            Some(if shift { key.to_ascii_uppercase() } else { key.to_ascii_lowercase() })
        }
        _ if !ctl && sc == 44 => Some(" ".to_string()),
        _ if !ctl && sc == 55 => Some(".".to_string()),
        _ => None,
    };
    ops.push((0, Op::Key(sc, true, text)));
    ops.push((1, Op::Key(sc, false, None)));
    for sc in held.into_iter().rev() {
        ops.push((0, Op::Key(sc, false, None)));
    }
    Ok(ops)
}

// ---------------------------------------------------------------------------------------------
// The window tree.

/// Interface kinds, in the order a window is asked (the interface lookup); the first answer names it.
pub const KINDS: [(&str, u32); 11] = [
    ("btn", ids::IID_IGZWINBTN),
    ("edit", ids::IID_IGZWINTEXTEDIT),
    ("line", ids::IID_IGZWINLINEINPUT),
    ("list", ids::IID_IGZWINLISTBOX),
    ("combo", ids::IID_IGZWINCOMBO),
    ("slider", ids::IID_IGZWINSLIDER),
    ("scroll", ids::IID_IGZWINSCROLLBAR),
    ("tree", ids::IID_IGZWINTREEVIEW),
    ("text", ids::IID_IGZWINTEXT),
    ("gen", ids::IID_IGZWINGEN),
    ("win", ids::IID_IGZWIN),
];

/// One visible window.
#[derive(Clone)]
pub struct Row {
    pub depth: usize,
    pub id: u32,
    pub kind: &'static str,
    pub enabled: bool,
    /// Screen rectangle.
    pub rect: (i32, i32, i32, i32),
    /// Ids from the main window down to this one (inclusive).
    pub chain: Vec<u32>,
    pub win: Option<WinRef>,
}

fn kind_of(w: &dyn WinInterface) -> &'static str {
    KINDS.iter().find(|(_, iid)| w.query_interface(*iid)).map_or("?", |(k, _)| k)
}

fn screen_rect(w: &dyn WinInterface) -> (i32, i32, i32, i32) {
    let (mut x, mut y) = (0, 0);
    w.window_to_screen_coordinates(&mut x, &mut y);
    (x, y, w.get_w(), w.get_h())
}

fn walk(w: &WinRef, depth: usize, chain: &mut Vec<u32>, out: &mut Vec<Row>) {
    if !w.is_visible() {
        return;
    }
    chain.push(w.get_id());
    out.push(Row {
        depth,
        id: w.get_id(),
        kind: kind_of(&**w),
        enabled: w.is_enabled(),
        rect: screen_rect(&**w),
        chain: chain.clone(),
        win: Some(w.clone()),
    });
    for c in w.win().children().iter() {
        walk(c, depth + 1, chain, out);
    }
    chain.pop();
}

/// Every visible window under the main window.
pub fn rows() -> Vec<Row> {
    let mut out = Vec::new();
    if let Some(main) = av_win::services::wm().and_then(|m| m.get_main_window()) {
        walk(&main, 0, &mut Vec::new(), &mut out);
    }
    out
}

fn hex(id: Option<u32>) -> String {
    id.map_or("-".to_string(), |i| format!("0x{i:08x}"))
}

/// The header fields of a block.
pub struct Header {
    pub tool: Option<String>,
    pub modal_nest: u32,
    pub modal: Option<u32>,
    pub capture: Option<u32>,
    pub focus: Option<u32>,
    pub frame: u64,
}

/// The trace block of `rows` (format in the module doc).
pub fn format_block(h: &Header, rows: &[Row]) -> String {
    let mut s = format!(
        "ui tool={} modal={}:{} capture={} focus={} | frame={}\n",
        h.tool.as_deref().unwrap_or("-"),
        h.modal_nest,
        hex(h.modal),
        hex(h.capture),
        hex(h.focus),
        h.frame
    );
    for r in rows {
        let (x, y, w, hh) = r.rect;
        let _ = writeln!(s, "w {} 0x{:08x} {} e={} {x} {y} {w} {hh}", r.depth, r.id, r.kind, u8::from(r.enabled));
    }
    s
}

fn header() -> Header {
    let wm = av_win::services::wm();
    let id = |w: Option<WinRef>| w.map(|w| w.get_id());
    Header {
        tool: crate::lua::current_tool(),
        modal_nest: wm.as_ref().map_or(0, |m| m.get_modal_nest_count()),
        modal: id(wm.as_ref().and_then(|m| m.get_modal_win())),
        capture: id(wm.as_ref().and_then(|m| m.get_capture())),
        focus: id(wm.as_ref().and_then(|m| m.get_focus())),
        frame: crate::lua::frame_now(),
    }
}

pub fn tree_text() -> String {
    format_block(&header(), &rows())
}

/// A target: a window id, or ids `a/b/c` (decimal or 0x hex) naming its ancestors too.
pub fn parse_target(s: &str) -> Result<Vec<u32>, String> {
    let ids: Result<Vec<u32>, String> = s
        .split('/')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let p = p.trim();
            match p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
                Some(h) => u32::from_str_radix(h, 16),
                None => p.parse::<u32>(),
            }
            .map_err(|_| format!("bad window id {p:?}"))
        })
        .collect();
    let ids = ids?;
    if ids.is_empty() { Err("empty target".into()) } else { Ok(ids) }
}

/// The first row (front-most in walk order) whose id chain ends with `target`.
pub fn find<'a>(rows: &'a [Row], target: &[u32]) -> Option<&'a Row> {
    rows.iter().find(|r| r.chain.ends_with(target))
}

fn is_self_or_ancestor(anc: &WinRef, w: &WinRef) -> bool {
    let h = anc.win().handle();
    let mut cur = Some(w.clone());
    while let Some(c) = cur {
        if c.win().handle() == h {
            return true;
        }
        cur = c.get_parent_win();
    }
    false
}

/// The centre of `target` if a player could click it there.
pub fn clickable_centre(target: &[u32]) -> Result<(i32, i32), String> {
    clickable_point(target, 0.5, 0.5)
}

/// The point of `target` at fractions (fx, fy) of its rect (0.5, 0.5 the centre; a spinner's up arrow is its upper half), if a player could click it there.
pub fn rect_point(rect: (i32, i32, i32, i32), fx: f64, fy: f64) -> (i32, i32) {
    let (x, y, ww, hh) = rect;
    let f = |v: f64| v.clamp(0.0, 1.0);
    let px = x + ((f64::from(ww) * f(fx)).trunc_sat::<i32>()).min((ww - 1).max(0));
    let py = y + ((f64::from(hh) * f(fy)).trunc_sat::<i32>()).min((hh - 1).max(0));
    (px, py)
}

pub fn clickable_point(target: &[u32], fx: f64, fy: f64) -> Result<(i32, i32), String> {
    let rows = rows();
    let r = find(&rows, target).ok_or_else(|| {
        format!("no visible window {}", target.iter().map(|i| format!("0x{i:08x}")).collect::<Vec<_>>().join("/"))
    })?;
    let w = r.win.clone().expect("walked rows carry their window");
    let (cx, cy) = rect_point(r.rect, fx, fy);
    let wm = av_win::services::wm().ok_or("no window manager")?;
    if let Some(m) = wm.get_modal_win()
        && !is_self_or_ancestor(&m, &w)
    {
        return Err(format!("outside the modal window 0x{:08x}", m.get_id()));
    }
    let main = wm.get_main_window().ok_or("no main window")?;
    match main.get_child_window_from_cursor_point(cx, cy) {
        Some(hit) if is_self_or_ancestor(&w, &hit) => Ok((cx, cy)),
        Some(hit) => Err(format!("covered by 0x{:08x} at {cx},{cy}", hit.get_id())),
        None => Err(format!("nothing under {cx},{cy}")),
    }
}

// Catalog views: the items of a menu are not windows.
// The tool menus (roads, rails, pipes, zones, civic buildings...) are catalog views (interface id 0x49d98264) whose items are drawn rows, not child windows: the view picks the row under the cursor on mouse move (`row = (y - gap/2) / (h + gap)` plus the scroll position) and posts the click of the highlighted one on mouse-up. So a player's click on "Road" is a click at that row's point, which this finds by item id.

/// One item of a visible catalog view: its id, type, enabled flag, name, and the screen point of
/// its row (None when scrolled out of the view).
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogItem {
    pub view: u32,
    pub index: i32,
    pub id: u32,
    pub item_type: u32,
    pub enabled: bool,
    pub name: String,
    pub point: Option<(i32, i32)>,
    /// The view's first visible row (`scroll`) and the centre of the view on screen.
    pub scroll: i32,
    pub centre: (i32, i32),
}

/// The window point of row `index` of a catalog view: the centre of the item, the inverse of the mouse-move row pick: `y = (index - scroll) * (h + gap) + gap/2 + h/2`. None when the row is above the scroll position or below the window's height `win_h`.
pub fn catalog_row_point(
    index: i32,
    scroll: i32,
    item_w: i32,
    item_h: i32,
    gap: i32,
    win_w: i32,
    win_h: i32,
) -> Option<(i32, i32)> {
    let r = index - scroll;
    if r < 0 || item_h <= 0 {
        return None;
    }
    let y = r * (item_h + gap) + gap / 2 + item_h / 2;
    if y >= win_h {
        return None;
    }
    let x = (if item_w > 0 { item_w } else { win_w }).min(win_w) / 2;
    Some((x, y))
}

/// Every item of every visible catalog view, front-most first (walk order).
pub fn catalog_items() -> Vec<CatalogItem> {
    use av_advisors::win_catalog_view::WinCatalogView;
    let mut out = Vec::new();
    for r in rows() {
        let Some(w) = r.win.as_ref() else { continue };
        let Some(cv) = WinCatalogView::concrete(w) else { continue };
        let items = cv.items.borrow().clone();
        let (x, y, ww, hh) = r.rect;
        let centre = (x + ww / 2, y + hh / 2);
        for (i, it) in items.iter().enumerate() {
            let p = catalog_row_point(
                i.trunc::<i32>(),
                cv.scroll_position.get(),
                cv.item_width.get(),
                cv.item_height.get(),
                cv.item_gap.get(),
                w.get_w(),
                w.get_h(),
            )
            .map(|(mut x, mut y)| {
                w.window_to_screen_coordinates(&mut x, &mut y);
                (x, y)
            });
            out.push(CatalogItem {
                view: r.id,
                index: i.trunc::<i32>(),
                id: it.get_item_id().cast_unsigned(),
                item_type: it.get_item_type().cast_unsigned(),
                enabled: it.get_enabled(),
                name: it.get_name().as_str().to_string(),
                point: p,
                scroll: cv.scroll_position.get(),
                centre,
            });
        }
    }
    out
}

/// The screen point of catalog item `id` if a player could click it there.
pub fn catalog_item_point(id: u32) -> Result<(i32, i32), String> {
    let items = catalog_items();
    let it = items
        .iter()
        .find(|i| i.id == id)
        .ok_or_else(|| format!("no visible catalog item 0x{id:08x} ({} items shown)", items.len()))?;
    if !it.enabled {
        return Err(format!("catalog item 0x{id:08x} is disabled"));
    }
    let (x, y) =
        it.point.ok_or_else(|| format!("catalog item 0x{id:08x} is scrolled out of view 0x{:08x}", it.view))?;
    let wm = av_win::services::wm().ok_or("no window manager")?;
    let main = wm.get_main_window().ok_or("no main window")?;
    match main.get_child_window_from_cursor_point(x, y) {
        Some(hit) if hit.get_id() == it.view => Ok((x, y)),
        Some(hit) => Err(format!("catalog item 0x{id:08x} at {x},{y} is covered by 0x{:08x}", hit.get_id())),
        None => Err(format!("nothing under {x},{y}")),
    }
}

/// One wheel turn scrolls the catalog view by a row: Cocoa's lines become `lines * 120 * 100 / 120` (`winit_input.rs` `mouse_wheel_lines`, capped at 100 upward) and the wheel handler scrolls `delta / -300` rows, so -3 lines is one row down. Upward the cap keeps |delta| below 300: a wheel never scrolls a catalog back up (the menus open at row 0).
pub const CATALOG_WHEEL_LINES: f64 = -3.0;

/// The input that scrolls the view of item `id` until its row is visible: the cursor on the
/// view, then one wheel turn per row, one turn apart. (0, none) when it is visible already.
pub fn scroll_item_ops(id: u32) -> Result<(u32, Vec<(u64, Op)>), String> {
    let items = catalog_items();
    let it = items.iter().find(|i| i.id == id).ok_or_else(|| format!("no visible catalog item 0x{id:08x}"))?;
    if it.point.is_some() {
        return Ok((0, vec![]));
    }
    if it.index < it.scroll {
        return Err(format!(
            "catalog item 0x{id:08x} is above the scroll position {} (a wheel cannot scroll up)",
            it.scroll
        ));
    }
    let visible = items.iter().filter(|i| i.view == it.view && i.point.is_some()).count().trunc::<i32>();
    Ok(scroll_ops(it.index, it.scroll, visible, it.centre))
}

/// The wheel turns that bring row `index` into a view showing `visible` rows from `scroll`.
pub fn scroll_ops(index: i32, scroll: i32, visible: i32, centre: (i32, i32)) -> (u32, Vec<(u64, Op)>) {
    let rows = (index - scroll - visible + 1).max(0).cast_unsigned();
    if rows == 0 {
        return (0, vec![]);
    }
    let mut ops = vec![(0, Op::Move(centre.0, centre.1))];
    for _ in 0..rows {
        ops.push((1, Op::Wheel(CATALOG_WHEEL_LINES)));
    }
    (rows, ops)
}

/// A click at an item's row: the cursor moves there first (a turn for `OnMouseMove` to
/// highlight the row), then the button goes down and up.
pub fn item_click_ops(x: i32, y: i32) -> Vec<(u64, Op)> {
    vec![(0, Op::Move(x, y)), (1, Op::Move(x, y)), (1, Op::Button(Btn::Left, true)), (1, Op::Button(Btn::Left, false))]
}

// ---------------------------------------------------------------------------------------------
// The city map: cell -> screen.

/// The screen point of the centre of cell (x, z): world (16x + 8, altitude, 16z + 8) through the view camera's projection (`camera_control.rs` `ControlCamera::project`), then the 3D view window's `WindowToScreenCoordinates`. Errors when it is off the view or covered.
pub fn cell_to_screen(x: f64, z: f64) -> Result<(i32, i32), String> {
    let p = Projector::new()?;
    let (wx, wy) = p.project(x, z).ok_or_else(|| format!("cell {x},{z} does not project"))?;
    let (mut sx, mut sy) = (wx.round().trunc_sat::<i32>(), wy.round().trunc_sat::<i32>());
    if sx < 0 || sy < 0 || sx >= p.vw.get_w() || sy >= p.vw.get_h() {
        return Err(format!("cell {x},{z} is off the view ({sx},{sy})"));
    }
    p.vw.window_to_screen_coordinates(&mut sx, &mut sy);
    let main = av_win::services::wm().and_then(|m| m.get_main_window()).ok_or("no main window")?;
    match main.get_child_window_from_cursor_point(sx, sy) {
        Some(hit) if hit.win().handle() == p.vw.win().handle() => Ok((sx, sy)),
        Some(hit) => Err(format!("cell {x},{z} at {sx},{sy} is covered by 0x{:08x}", hit.get_id())),
        None => Err(format!("nothing under {sx},{sy}")),
    }
}

/// Where cell (x, z)'s centre projects in the 3D view's own coordinates, on or off the view
/// (for checking that the camera moved).
pub fn project_cell(x: f64, z: f64) -> Result<(f32, f32), String> {
    Projector::new()?.project(x, z).ok_or_else(|| format!("cell {x},{z} does not project"))
}

/// The cell of a `w` x `h` city whose centre projects nearest the centre of the 3D view (the
/// map actions' origin, so they land where the camera looks).
pub fn map_center(w: u32, h: u32) -> Result<(u32, u32), String> {
    let p = Projector::new()?;
    let (cx, cy) = (p.vw.get_w().to_f32_lossy() / 2.0, p.vw.get_h().to_f32_lossy() / 2.0);
    let mut best: Option<(f32, u32, u32)> = None;
    for x in 0..w {
        for z in 0..h {
            if let Some((px, py)) = p.project(f64::from(x), f64::from(z)) {
                let d = (px - cx) * (px - cx) + (py - cy) * (py - cy);
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, x, z));
                }
            }
        }
    }
    best.map(|b| (b.1, b.2)).ok_or_else(|| "no cell projects".to_string())
}

/// The view camera and window of the open city.
struct Projector {
    cam: std::rc::Rc<dyn avenue::camera_control::ControlCamera>,
    terrain: Option<std::rc::Rc<dyn av_iface::TerrainMapInterface>>,
    vw: WinRef,
}

impl Projector {
    fn new() -> Result<Projector, String> {
        let v = ctx().try_view3d().ok_or("no city view")?;
        let view = avenue::view3_d_win::View3DWin::concrete(&v).ok_or("the city view is not an SC4View3DWin")?;
        let cam = view.camera.borrow().clone().ok_or("the view has no camera control")?;
        let u = cam.clone().as_unknown_rc().ok_or("camera control without Object")?;
        let cc = avenue::camera_control::CameraControlImpl::concrete(&u).ok_or("not an SC4CameraControl")?;
        let s3d = cc.camera.borrow().clone().ok_or("no cS3DCamera")?;
        let vw = ctx().try_view3d_win().ok_or("no view window")?;
        Ok(Projector { cam: s3d, terrain: ctx().try_terrain_map(), vw })
    }

    /// Window coordinates of the centre of cell (x, z), or None when the projection's |w| test fails.
    fn project(&self, x: f64, z: f64) -> Option<(f32, f32)> {
        let (wx, wz) = (x.to_f32_lossy() * 16.0 + 8.0, z.to_f32_lossy() * 16.0 + 8.0);
        let alt = self.terrain.as_ref().map_or(0.0, |t| t.get_altitude(wx, wz));
        let mut out = [f32::NAN; 3];
        self.cam.project(&[wx, alt, wz], &mut out);
        (out[0].is_finite() && out[1].is_finite()).then_some((out[0], out[1]))
    }
}

// ---------------------------------------------------------------------------------------------
// The Lua entries (registered by crate::lua::install_into).

unsafe fn arg_target(l: *mut lua_State, i: c_int) -> Result<Vec<u32>, String> {
    // SAFETY: `l` is a valid Lua state (caller contract).
    if let Some(n) = unsafe { arg_num(l, i) } {
        return Ok(vec![n.trunc_sat::<u32>()]);
    }
    // SAFETY: `l` is a valid Lua state (caller contract).
    match unsafe { arg_str(l, i) } {
        Some(s) => parse_target(&s),
        None => Err("target: a window id or an id path".into()),
    }
}

fn ok_xy(r: Result<(i32, i32), String>) -> Vec<Ret> {
    match r {
        Ok((x, y)) => vec![Ret::Bool(true), Ret::Num(f64::from(x)), Ret::Num(f64::from(y))],
        Err(e) => nil_msg(e),
    }
}

/// The whole window tree as text.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_ui_tree(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe { guarded(l, || vec![Ret::Str(tree_text())]) }
}

/// The geometry of a visible window.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_ui_find(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let t = unsafe { arg_target(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            let t = match t {
                Ok(t) => t,
                Err(e) => return nil_msg(e),
            };
            let rows = rows();
            match find(&rows, &t) {
                Some(r) => {
                    let (x, y, w, h) = r.rect;
                    vec![
                        Ret::Num(f64::from(x)),
                        Ret::Num(f64::from(y)),
                        Ret::Num(f64::from(w)),
                        Ret::Num(f64::from(h)),
                        Ret::Bool(true),
                        Ret::Bool(r.enabled),
                    ]
                }
                None => nil_msg("no visible window"),
            }
        })
    }
}

/// A click on a window.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_click(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let t = unsafe { arg_target(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let b = Btn::parse(unsafe { arg_str(l, 2) }.as_deref());
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            ok_xy((|| {
                let (t, b) = (t?, b?);
                let (x, y) = clickable_centre(&t)?;
                schedule(click_ops(x, y, b))?;
                Ok((x, y))
            })())
        })
    }
}

/// `click_at(target, fx, fy [, button])`: a click at fractions of the window's rect (a part of a
/// control: a spinner arrow, a slider end). true, x, y; or nil, why.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_click_at(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let t = unsafe { arg_target(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let fx = unsafe { arg_num(l, 2) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let fy = unsafe { arg_num(l, 3) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let b = Btn::parse(unsafe { arg_str(l, 4) }.as_deref());
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            ok_xy((|| {
                let (t, b) = (t?, b?);
                let (x, y) =
                    clickable_point(&t, fx.ok_or("click_at(target, fx, fy)")?, fy.ok_or("click_at(target, fx, fy)")?)?;
                schedule(click_ops(x, y, b))?;
                Ok((x, y))
            })())
        })
    }
}

/// `text(target)`: the caption of a visible window (what a player reads on it), or nil, why.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_text(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let t = unsafe { arg_target(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            let t = match t {
                Ok(t) => t,
                Err(e) => return nil_msg(e),
            };
            let rows = rows();
            match find(&rows, &t).and_then(|r| r.win.clone()) {
                Some(w) => vec![Ret::Str(w.get_caption())],
                None => nil_msg("no visible window"),
            }
        })
    }
}

/// A mouse drag between two window points.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_drag(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let n: Vec<Option<f64>> = (1..=4).map(|i| unsafe { arg_num(l, i) }).collect();
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let b = Btn::parse(unsafe { arg_str(l, 5) }.as_deref());
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let steps = unsafe { arg_num(l, 6) }.unwrap_or(8.0).trunc_sat::<u32>();
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            ok_xy((|| {
                let v: Option<Vec<f64>> = n.into_iter().collect();
                let v = v.ok_or("drag(x0, y0, x1, y1 [, button [, steps]])")?;
                let (from, to) = (
                    (v[0].trunc_sat::<i32>(), v[1].trunc_sat::<i32>()),
                    (v[2].trunc_sat::<i32>(), v[3].trunc_sat::<i32>()),
                );
                schedule(drag_ops(from, to, b?, steps))?;
                Ok(to)
            })())
        })
    }
}

/// A key press by name.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_key(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let k = unsafe { arg_str(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            match k.ok_or_else(|| "key(name)".to_string()).and_then(|k| key_ops(&k)).and_then(schedule) {
                Ok(()) => vec![Ret::Bool(true)],
                Err(e) => nil_msg(e),
            }
        })
    }
}

/// A click on a map cell.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_map_click(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let x = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let z = unsafe { arg_num(l, 2) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let b = Btn::parse(unsafe { arg_str(l, 3) }.as_deref());
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            ok_xy((|| {
                let (x, z) = (x.ok_or("map_click(x, z [, button])")?, z.ok_or("map_click(x, z [, button])")?);
                let p = cell_to_screen(x, z)?;
                schedule(click_ops(p.0, p.1, b?))?;
                Ok(p)
            })())
        })
    }
}

/// A drag between two map cells.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_map_drag(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let n: Vec<Option<f64>> = (1..=4).map(|i| unsafe { arg_num(l, i) }).collect();
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let b = Btn::parse(unsafe { arg_str(l, 5) }.as_deref());
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let steps = unsafe { arg_num(l, 6) }.unwrap_or(8.0).trunc_sat::<u32>();
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            ok_xy((|| {
                let v: Option<Vec<f64>> = n.into_iter().collect();
                let v = v.ok_or("map_drag(x0, z0, x1, z1 [, button [, steps]])")?;
                let from = cell_to_screen(v[0], v[1])?;
                let to = cell_to_screen(v[2], v[3])?;
                schedule(drag_ops(from, to, b?, steps))?;
                Ok(to)
            })())
        })
    }
}

/// `map_point(x, z)`: the screen point of cell (x, z) (true, x, y; or nil, why: off the view or
/// covered), for a hover (`mouse`) before a click, as a player points before pressing.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_map_point(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let x = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let z = unsafe { arg_num(l, 2) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            ok_xy((|| {
                let (x, z) = (x.ok_or("map_point(x, z)")?, z.ok_or("map_point(x, z)")?);
                cell_to_screen(x, z)
            })())
        })
    }
}

/// `altitude(x, z)`: the terrain height at the centre of cell (x, z) (TerrainMapInterface
/// `GetAltitude` at (16x + 8, 16z + 8), what the map projection uses), for checking a terrain
/// brush's effect; nil, why without a city.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_altitude(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let x = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let z = unsafe { arg_num(l, 2) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            let (Some(x), Some(z)) = (x, z) else { return nil_msg("altitude(x, z)") };
            match ctx().try_terrain_map() {
                Some(t) => vec![Ret::Num(f64::from(
                    t.get_altitude(x.to_f32_lossy() * 16.0 + 8.0, z.to_f32_lossy() * 16.0 + 8.0),
                ))],
                None => nil_msg("no city"),
            }
        })
    }
}

/// The map's centre for a width and depth.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_map_center(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let w = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let h = unsafe { arg_num(l, 2) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || match (w, h) {
            (Some(w), Some(h)) if w >= 1.0 && h >= 1.0 => {
                match map_center(w.trunc_sat::<u32>(), h.trunc_sat::<u32>()) {
                    Ok((x, z)) => vec![Ret::Num(f64::from(x)), Ret::Num(f64::from(z))],
                    Err(e) => nil_msg(e),
                }
            }
            _ => nil_msg("map_center(width, depth)"),
        })
    }
}

/// Moves the mouse to a window point.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_mouse(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let x = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let y = unsafe { arg_num(l, 2) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            ok_xy((|| {
                let (x, y) = (x.ok_or("mouse(x, y)")?.trunc_sat::<i32>(), y.ok_or("mouse(x, y)")?.trunc_sat::<i32>());
                schedule([(0, Op::Move(x, y))])?;
                Ok((x, y))
            })())
        })
    }
}

/// `catalog()`: one line per item of the visible catalog views,
/// `<view id> <index> <item id> <type> e=<0|1> <x|-> <y|-> <name>` (ids 0x%08x).
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_catalog(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, || {
            let mut s = String::new();
            for it in catalog_items() {
                let (x, y) =
                    it.point.map_or(("-".to_string(), "-".to_string()), |(x, y)| (x.to_string(), y.to_string()));
                let _ = writeln!(
                    s,
                    "0x{:08x} {} 0x{:08x} 0x{:08x} e={} {x} {y} {}",
                    it.view,
                    it.index,
                    it.id,
                    it.item_type,
                    u8::from(it.enabled),
                    it.name
                );
            }
            vec![Ret::Str(s)]
        })
    }
}

/// `click_item(item id)`: a left click on that catalog item's row (true, x, y; or nil, why).
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_click_item(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let id = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            ok_xy((|| {
                let id = id.ok_or("click_item(item id)")?.trunc_sat::<u32>();
                let (x, y) = catalog_item_point(id)?;
                schedule(item_click_ops(x, y))?;
                Ok((x, y))
            })())
        })
    }
}

/// `scroll_item(item id)`: wheel turns over its catalog view until the row shows (true, rows;
/// or nil, why).
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_scroll_item(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    let id = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            match id
                .ok_or_else(|| "scroll_item(item id)".to_string())
                .and_then(|id| scroll_item_ops(id.trunc_sat::<u32>()))
                .and_then(|(n, ops)| schedule(ops).map(|()| n))
            {
                Ok(n) => vec![Ret::Bool(true), Ret::Num(f64::from(n))],
                Err(e) => nil_msg(e),
            }
        })
    }
}

/// The number of scheduled input operations still pending.
///
/// # Safety
/// Must be called by Lua with its valid state `l`.
pub unsafe extern "C" fn l_input_pending(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the valid Lua state this entry was called with.
    unsafe { guarded(l, || vec![Ret::Num(pending().to_f64_lossy())]) }
}

#[cfg(test)]
mod tests;
