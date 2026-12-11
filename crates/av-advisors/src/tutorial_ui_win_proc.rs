//! Initialiser: builds this module's own copies of the tutorial task string constants (same texts as `tutorial_task::TASK_STRING_CONSTANTS`), four more strings, an empty map, and the header constants (`kPercentageZero`/`kPercentageOneHundred`, `k_zero`/`k_one`), which are kept once where their types live.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use framework::message2::MessageServer2Ext;
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};

pub const K_TUTORIAL_HTML_PREFIX: &str = "sc4://html/";
pub const K_TUTORIAL_HTML_EXT: &str = ".html";
pub const K_TUTORIAL_ADDR: &str = "sc4://tutorial";
/// The longest of these constants.
pub const K_TUTORIAL_DEFAULT_DECAL_COLOR_NAME: &str = "tutorial_default_decal_color";

/// Strings used only by this window proc, listed in initialiser order after the copied task string constants.
pub const UI_STRING_CONSTANTS: [(&str, &str); 4] = [
    ("kTutorialHTMLPrefix", K_TUTORIAL_HTML_PREFIX),
    ("kTutorialHTMLExt", K_TUTORIAL_HTML_EXT),
    ("kTutorialAddr", K_TUTORIAL_ADDR),
    ("kTutorialDefaultDecalColorName", K_TUTORIAL_DEFAULT_DECAL_COLOR_NAME),
];

/// `S_ENUMERATED_FOR_AVAILABILITY`: a map from u32 to u32, empty at start and dropped at exit. Like `BTreeMap`, it is ordered by key.
pub static ENUMERATED_FOR_AVAILABILITY: LazyLock<Mutex<BTreeMap<u32, u32>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// Global initialiser: the string constants are compile-time here, and the map is built empty here.
pub fn global_init() {
    LazyLock::force(&ENUMERATED_FOR_AVAILABILITY);
}

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::{LuaInterface, PersistResourceKey, WinCatalogViewInterface};
use av_win::win::{WinInterface, WinRef};
use framework::Object;

use crate::tutorial_task::TutorialTask;

/// Interface ID for the base unknown interface.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Interface ID for the message-target-2 interface.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
/// Interface ID for the win-proc interface.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// Interface ID that `load_arrow` requests when creating the arrow window from its script. The child enumeration in `s_enum_func_enable_buttons` searches for the same ID.
pub const IID_ARROW_WIN: u32 = 0x22ba_0121;
/// Resource group of the tutorial UI scripts. The script key's type is 0.
pub const UI_SCRIPT_TYPE: u32 = 0x96a0_06b0;
/// Flag that `load_arrow` sets on the arrow window.
pub const ARROW_WIN_FLAG: u32 = 0x0020_0000;
/// Param ID that the `href` comment attribute sets on a window, and that the window-proc message handling reads back.
pub const HREF_PARAM_ID: u32 = 0x0a8f_e6cb;
/// Window flag values: 1 means visible and 2 means enabled, as the special-document processing uses them.
pub const WIN_FLAG_VISIBLE: u32 = 1;
pub const WIN_FLAG_ENABLED: u32 = 2;

/// UI script service, looked up from the system services on every call.
fn ui_script() -> Option<Rc<dyn ::av_lib::utility::UIScriptService>> {
    ::av_lib::utility::ui_script_service()
}

/// Window proc object. Fields are declared in the reverse of the order they are released, so Rust's drop order (declaration order) matches the required release order.
pub struct TutorialUIWinProc {
    pub me: Weak<Self>,
    /// The panel a front end shows in place of the panel window while it hosts the game's questions
    /// ([`av_win::question::hosted`]); `None` when the panel is a window.
    pub(crate) hosted: RefCell<Option<HostedPanel>>,
    /// A byte vector, only freed by the destructor.
    // Only dropped: the field keeps the destructor's release order.
    #[allow(dead_code, reason = "only dropped: the field keeps the destructor's release order")]
    pub(crate) unused_vector_a8: RefCell<Vec<u8>>,
    /// An interface pointer only released by the destructor.
    // Only dropped: the field keeps the destructor's release order.
    #[allow(dead_code, reason = "only dropped: the field keeps the destructor's release order")]
    pub(crate) unknown_a0: RefCell<Option<Rc<dyn framework::Object>>>,
    /// A list of tutorial tasks, filled in by `load_task_script`.
    pub(crate) tasks: RefCell<Vec<Rc<TutorialTask>>>,
    /// The tutorial's Lua scripting context, obtained from the tutorial system during init.
    pub(crate) lua: RefCell<Option<Rc<dyn LuaInterface>>>,
    /// Plain scalar state, kept in one `Send + Sync` struct behind a single borrow cell.
    st: RefCell<TutorialUiWinProcState>,
    /// The highlighted window (the catalog view's `AsWin` in `HandleCatalogView`,
    /// the task's target window in `ShowUIHintsForUsers`; Shutdown).
    pub(crate) highlighted_win: RefCell<Option<WinRef>>,
    /// The catalog view whose item flashes (`DoMessage` tick 3, `HandleCatalogView`, moveToNext).
    pub(crate) flashing_catalog_view: RefCell<Option<Rc<dyn WinCatalogViewInterface>>>,
    /// Only released by the destructor.
    // Only dropped: the field keeps the destructor's release order.
    #[allow(dead_code, reason = "only dropped: the field keeps the destructor's release order")]
    pub(crate) unknown_50: RefCell<Option<Rc<dyn framework::Object>>>,
    /// The exit-to-region dialog (`exit_to_region`).
    pub(crate) exit_dialog: RefCell<Option<WinRef>>,
    /// The second arrow (`LoadArrow` 0xa41be3f/0xa41c7b3).
    pub(crate) second_arrow: RefCell<Option<WinRef>>,
    /// The first arrow (`LoadArrow` 0xa41be3e/0xa41c7b2).
    pub(crate) first_arrow: RefCell<Option<WinRef>>,
    /// The arrow being drawn (`DrawArrow`).
    pub(crate) current_arrow: RefCell<Option<WinRef>>,
    /// The HTML control (COM `CreateInstance` 0xaa12e5f5 for an HTML window, Init).
    /// This port keeps the window itself; its HTML interface is `av_win::html::WinHTML`,
    /// found through the interface lookup.
    pub(crate) html_control: RefCell<Option<WinRef>>,
    /// The tutorial panel (a window generator; in this port the window itself).
    pub(crate) panel: RefCell<Option<WinRef>>,
    /// The reference count kept by the base object type.
    pub(crate) ref_count: Cell<u32>,
}

/// Plain-data members of [`TutorialUIWinProc`].
#[derive(Clone, Debug)]
pub(crate) struct TutorialUiWinProcState {
    /// The top edge of the window (set in Init; moveToNext adds the task's y offset).
    pub(crate) window_top: i32,
    /// The left edge of the window (set in Init; `ReStartCurrentTask` recomputes it).
    pub(crate) window_left: i32,
    /// Whether the current task is the last one (set in moveToNext).
    pub(crate) is_last_task: u8,
    /// Used in `DoMessage` and Shutdown.
    pub(crate) flag_72: u8,
    /// A click on the task region is pending (`FilterLeftMouseClick`).
    pub(crate) click_pending: u8,
    /// Used in `ShowUIHintsForUsers` and `HandleCatalogView`; the constructor zeroes this field,
    /// along with `click_pending`, `flag_72` and `is_last_task`.
    pub(crate) flag_70: u8,
    /// The current task index (Init, moveToNext, `ResetTutorialNumAndIndex`).
    pub(crate) current_task_index: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<TutorialUiWinProcState>();
};

plain_state_accessors!(TutorialUIWinProc, st, {
    /// The top edge of the window (set in Init; moveToNext adds the task's y offset).
    window_top / put_window_top: i32,
    /// The left edge of the window (set in Init; `ReStartCurrentTask` recomputes it).
    window_left / put_window_left: i32,
    /// Whether the current task is the last one (set in moveToNext).
    is_last_task / put_is_last_task: u8,
    /// Used in `DoMessage` and Shutdown.
    flag_72 / put_flag_72: u8,
    /// A click on the task region is pending (`FilterLeftMouseClick`).
    click_pending / put_click_pending: u8,
    /// Used in `ShowUIHintsForUsers` and `HandleCatalogView`; the constructor zeroes this field,
    /// along with `click_pending`, `flag_72` and `is_last_task`.
    flag_70 / put_flag_70: u8,
    /// The current task index (Init, moveToNext, `ResetTutorialNumAndIndex`).
    current_task_index / put_current_task_index: i32,
});

impl TutorialUIWinProc {
    /// Constructor: the reference count starts at 0, all fields start zeroed or null, and the two vectors start empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            hosted: RefCell::new(None),
            unused_vector_a8: RefCell::new(Vec::new()),
            unknown_a0: RefCell::new(None),
            tasks: RefCell::new(Vec::new()),
            lua: RefCell::new(None),
            st: RefCell::new(TutorialUiWinProcState {
                window_top: 0,
                window_left: 0,
                is_last_task: 0,
                flag_72: 0,
                click_pending: 0,
                flag_70: 0,
                current_task_index: 0,
            }),
            highlighted_win: RefCell::new(None),
            flashing_catalog_view: RefCell::new(None),
            unknown_50: RefCell::new(None),
            exit_dialog: RefCell::new(None),
            second_arrow: RefCell::new(None),
            first_arrow: RefCell::new(None),
            current_arrow: RefCell::new(None),
            html_control: RefCell::new(None),
            panel: RefCell::new(None),
            ref_count: Cell::new(0),
        })
    }

    /// Answers the message-target-2 and win-proc interfaces with their respective views of this object. Other IDs go to the base unknown implementation, which answers only the base unknown interface. Adds a reference on success.
    pub fn query_interface(&self, iid: u32) -> bool {
        let ok = iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC || iid == IID_IGZUNKNOWN;
        if ok {
            self.add_ref();
        }
        ok
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count. At the release threshold it returns 0, and the owning `Rc` is what frees the object.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n < 2 {
            self.ref_count.set(0);
            return 0;
        }
        self.ref_count.set(n - 1);
        n - 1
    }

    /// Creates the arrow window from the tutorial UI script for `instance`, with no parent and the given id. On success it hides the window, sets the arrow flag, and returns it. Returns `None` when the script or window is missing. Effectively static: it uses no instance state.
    pub fn load_arrow(instance: u32, id: u32) -> Option<WinRef> {
        let key = PersistResourceKey { type_id: 0, group_id: UI_SCRIPT_TYPE, instance_id: instance };
        let ui = ui_script()?;
        // riid 0x22ba0121: the script's root must answer the arrow interface.
        let w = ui.create_window_from_script(&key, None, id).filter(|w| w.query_interface(IID_ARROW_WIN))?;
        w.hide_window();
        w.set_flag(ARROW_WIN_FLAG, true);
        Some(w)
    }

    /// Drops the arrow reference, then for each of the two remaining held windows, removes it from its parent's children and releases it.
    pub fn kill_arrow(&self) {
        self.current_arrow.borrow_mut().take();
        for slot in [&self.first_arrow, &self.second_arrow] {
            let w = slot.borrow().clone();
            if let Some(w) = w {
                if let Some(parent) = w.get_parent_win() {
                    parent.child_remove(&w);
                }
                slot.borrow_mut().take();
            }
        }
    }

    /// Does nothing without the panel. Otherwise runs the comment directives against the panel's children: `id` finds the child window recursively, `winflag_visible` and `winflag_enabled` set the matching flags, and `href` sets a string parameter. The parser is [`process_special_document`].
    pub fn do_special_document_processing(&self, doc: &str) {
        let Some(panel) = self.panel.borrow().clone() else { return };
        process_special_document(doc.as_bytes(), &PanelDocWindows(panel));
    }

    /// Returns the task at the current index, or `None` if the index is past the end of the task list.
    pub fn get_current_task(&self) -> Option<Rc<TutorialTask>> {
        self.tasks.borrow().get(self.current_task_index().cast_unsigned() as usize).cloned()
    }
}

/// Window operations that the special-document parser calls, in the order the parser uses them.
pub trait SpecialDocWindows {
    type W;
    /// Finds a child window of `panel` by id, searching recursively through all levels below it.
    fn find_child(&self, id: u32) -> Option<Self::W>;
    /// Sets or clears a flag on a window.
    fn set_flag(&self, w: &Self::W, win_flag: u32, on: bool);
    /// Sets the href parameter on a window (`SetParam` with 0xa8fe2cb).
    fn set_href(&self, w: &Self::W, href: &[u8]);
}

struct PanelDocWindows(WinRef);

impl SpecialDocWindows for PanelDocWindows {
    type W = WinRef;
    fn find_child(&self, id: u32) -> Option<WinRef> {
        self.0.get_child_window_from_id_recursive(id)
    }
    fn set_flag(&self, w: &WinRef, win_flag: u32, on: bool) {
        w.set_flag(win_flag, on);
    }
    fn set_href(&self, w: &WinRef, href: &[u8]) {
        let v = framework::variant::VariantValue::String(String::from_utf8_lossy(href).into_owned());
        w.set_param(HREF_PARAM_ID, Some(Rc::new(RefCell::new(v))));
    }
}

/// One button of the tutorial panel as a front end shows it: the label, whether the instruction texts' directives
/// leave it shown and enabled, and the link they gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelButton {
    pub id: u32,
    pub label: String,
    pub visible: bool,
    pub enabled: bool,
    pub href: String,
}

/// The tutorial panel without its window: the text it shows now and its buttons, left to right.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostedPanel {
    pub text: String,
    pub buttons: Vec<PanelButton>,
}

impl HostedPanel {
    /// The panel's buttons as its UI script lays them out, before any text was shown.
    fn from_layout(layout: &av_win::question::Layout) -> HostedPanel {
        let mut buttons: Vec<&av_win::question::Item> =
            layout.items.iter().filter(|i| i.kind == av_win::question::ItemKind::Button).collect();
        buttons.sort_by_key(|i| (i.area[1] / 8, i.area[0]));
        let buttons = buttons
            .into_iter()
            .map(|i| PanelButton {
                id: i.id,
                label: i.caption.trim().to_owned(),
                visible: true,
                enabled: true,
                href: String::new(),
            })
            .collect();
        HostedPanel { text: String::new(), buttons }
    }
}

/// The special-document directives applied to the buttons of a panel without a window.
impl SpecialDocWindows for RefCell<HostedPanel> {
    type W = u32;
    fn find_child(&self, id: u32) -> Option<u32> {
        self.borrow().buttons.iter().any(|b| b.id == id).then_some(id)
    }
    fn set_flag(&self, id: &u32, flag: u32, on: bool) {
        for b in self.borrow_mut().buttons.iter_mut().filter(|b| b.id == *id) {
            if flag == WIN_FLAG_VISIBLE {
                b.visible = on;
            } else if flag == WIN_FLAG_ENABLED {
                b.enabled = on;
            }
        }
    }
    fn set_href(&self, id: &u32, href: &[u8]) {
        for b in self.borrow_mut().buttons.iter_mut().filter(|b| b.id == *id) {
            b.href = String::from_utf8_lossy(href).into_owned();
        }
    }
}

/// Finds the first occurrence of `pat` in `s` at or after `pos`.
fn find_from(s: &[u8], pos: usize, pat: &[u8]) -> Option<usize> {
    if pos > s.len() || s.len() - pos < pat.len() {
        return None;
    }
    s[pos..].windows(pat.len()).position(|w| w == pat).map(|i| i + pos)
}

/// Trims leading and trailing spaces and tabs only.
fn trim(s: &mut Vec<u8>) {
    let l = s.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(s.len());
    s.drain(..l);
    let r = s.iter().rposition(|&c| c != b' ' && c != b'\t').map_or(0, |i| i + 1);
    s.truncate(r);
}

/// Lowercases bytes below 127 in place. Higher bytes are left alone, which is fine because directives are ASCII.
fn make_lower(s: &mut [u8]) {
    for c in s.iter_mut() {
        if *c < 127 {
            *c = c.to_ascii_lowercase();
        }
    }
}

/// Skips leading separators, moves the first token into `out`, and leaves the rest of `s` after the separator run. If no separator remains, returns false when `s` is empty. Otherwise `out` takes all of `s`, which is emptied.
pub fn split_token_separated(s: &mut Vec<u8>, sep: u8, out: &mut Vec<u8>) -> bool {
    while let Some(pos) = s.iter().position(|&c| c == sep) {
        let next = s[pos..].iter().position(|&c| c != sep).map(|i| i + pos);
        if pos != 0 {
            *out = s[..pos].to_vec();
            match next {
                Some(n) => drop(s.drain(..n)),
                None => s.clear(),
            }
            return true;
        }
        match next {
            Some(n) => drop(s.drain(..n)),
            None => s.clear(),
        }
    }
    if s.is_empty() {
        return false;
    }
    out.clear();
    std::mem::swap(out, s);
    true
}

/// Parses a hex number: skips leading whitespace, an optional `0x`/`0X` prefix, then up to 8 hex digits.
pub fn ato_uint32_hex_a(s: &[u8]) -> u32 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while matches!(at(i), b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    if at(i) == b'0' && (at(i + 1) | 0x20) == b'x' {
        i += 2;
    }
    let mut v: u32 = 0;
    for k in 0..8 {
        let c = at(i + k);
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => break,
        };
        v = v.wrapping_mul(16).wrapping_add(u32::from(d));
    }
    v
}

/// Parses each `<!-- legacy key=value ... -->` comment. The first token after the opening must be `legacy` (any case). Then `id=<hex>` selects the window, `winflag_visible` and `winflag_enabled` set flags when the value is `yes` (anything else is false), and `href="..."` sets a parameter on it. Each comment's closing `-->` is searched from its own `<!--`, the comment text is taken as `substr(start, end - 1)`, and the next `<!--` is searched from that `-->`, so every comment is read once.
pub fn process_special_document<D: SpecialDocWindows>(s: &[u8], d: &D) {
    let Some(mut start) = find_from(s, 0, b"<!--") else { return };
    loop {
        let Some(end) = find_from(s, start, b"-->") else { return };
        let n = end.wrapping_sub(1).min(s.len() - start);
        let mut text = s[start..start + n].to_vec();
        trim(&mut text);
        let mut tok: Vec<u8> = Vec::new();
        let mut win: Option<D::W> = None;
        let mut count = 0;
        while split_token_separated(&mut text, b' ', &mut tok) {
            if tok == b"<!--" || tok == b"-->" {
                continue;
            }
            if count == 0 {
                make_lower(&mut tok);
                if tok == b"legacy" {
                    count = 1;
                    continue;
                }
                break;
            }
            let mut key: Vec<u8> = Vec::new();
            if !split_token_separated(&mut tok, b'=', &mut key) {
                continue;
            }
            trim(&mut key);
            make_lower(&mut key);
            trim(&mut tok);
            make_lower(&mut tok);
            match key.as_slice() {
                b"id" => win = d.find_child(ato_uint32_hex_a(&tok)),
                b"winflag_visible" | b"winflag_enabled" => {
                    if let Some(w) = &win {
                        let flag = if key == b"winflag_visible" { WIN_FLAG_VISIBLE } else { WIN_FLAG_ENABLED };
                        d.set_flag(w, flag, tok == b"yes");
                    }
                }
                b"href" => {
                    if let Some(w) = &win {
                        if tok.first() == Some(&b'"') {
                            tok.remove(0);
                        }
                        if tok.last() == Some(&b'"') {
                            tok.pop();
                        }
                        if !tok.is_empty() {
                            d.set_href(w, &tok);
                        }
                    }
                }
                _ => {}
            }
            count += 1;
        }
        drop(win);
        let Some(next) = find_from(s, end, b"<!--") else { return };
        start = next;
    }
}

/// Enables each window at most twice per availability round (`S_ENUMERATED_FOR_AVAILABILITY`), keyed by window id. A window with id 0x8810 gets the enabled flag set. A window with id 0x49d98264 (a win catalog view) is passed to `flash`. Then the children with id 0x22ba0121 are visited with this same function. Always returns true.
pub fn s_enum_func_enable_buttons(win: &WinRef, flash: &mut dyn FnMut(&WinRef)) -> bool {
    let id = win.get_id();
    let act = {
        let mut m = ENUMERATED_FOR_AVAILABILITY.lock().unwrap();
        let c = m.entry(id).or_insert(0);
        if *c <= 1 {
            *c += 1;
            true
        } else {
            false
        }
    };
    if act {
        if win.query_interface(0x8810) {
            win.set_flag(WIN_FLAG_ENABLED, true);
        }
        if win.query_interface(IID_TUTORIAL_CATALOG_WIN) {
            flash(win);
        }
    }
    let mut kids: Vec<WinRef> = Vec::new();
    win.enum_children(IID_ARROW_WIN, &mut |_, _, w| {
        kids.push(w.clone());
        true
    });
    for k in &kids {
        s_enum_func_enable_buttons(k, flash);
    }
    true
}

/// Decides whether a left mouse click is let through, after the view has picked the terrain under the cursor and converted it to a city cell. `task` is the current task's kind and region (left, top, right, bottom), or None without a task. Only kinds 1, 2, 3, 5 and 17 filter. Mode 1 (button up) clears the pending click and, when the cell is outside the region, moves the click to (r - 1, b - 1). Mode 0 (drag) answers 'inside' while a click is pending, except for kind 3. Mode -1 (button down) stores 'inside' as the pending click. Anything else lets the click through (true).
pub fn filter_left_mouse_click_decide(
    pending: &Cell<u8>,
    picked: Option<(i32, i32)>,
    task: Option<(u32, [i32; 4])>,
    x: &mut i32,
    z: &mut i32,
    mode: i32,
) -> bool {
    let Some((cx, cz)) = picked else {
        if mode == 1 && pending.get() != 0 {
            pending.set(0);
        }
        return true;
    };
    let Some((kind, [l, t, r, b])) = task else { return true };
    if !(kind <= 17 && (0x2002e_u32 >> kind) & 1 != 0) {
        return true;
    }
    let inside = l <= cx && t <= cz && r >= cx && b >= cz;
    match mode {
        1 => {
            if pending.get() != 0 {
                pending.set(0);
                if b < cz || r < cx || l > cx || t > cz {
                    *x = r - 1;
                    *z = b - 1;
                }
            }
            true
        }
        0 => {
            if kind != 3 && pending.get() != 0 {
                inside
            } else {
                true
            }
        }
        -1 if pending.get() == 0 => {
            pending.set(u8::from(inside));
            inside
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests_special_document;

// =============================================================================================
// TutorialUIWinProc (sheet R-O1-03b): DoMessage and the arrow/hint/catalog helpers.
// =============================================================================================

use av_iface::TutorialTaskInterface;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::ids::IID_IGZWINBTN;
use framework::math::Rect;
use framework::message2::MessageRef;

/// Message types the window's message handler responds to.
pub const MSG_AREA_SELECTED: u32 = <msg::ZoneChange as MessageId>::ID;
pub const MSG_LOT_PLACED: u32 = <msg::LotStateChanged as MessageId>::ID;
pub const MSG_RESIDENTIAL_GROWTH: u32 = <msg::GraphsView as MessageId>::ID;
pub const MSG_DISPATCH_DONE: u32 = <msg::DispatchEnded as MessageId>::ID;
pub const MSG_DISPATCH: u32 = <msg::DispatchBegun as MessageId>::ID;
/// Message that the self-tick posts to this window proc.
pub const MSG_TICK_SELF: u32 = 0x4c05_a5e6;
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
/// The interface lookup ids `DoMessage` asks the message objects for.
pub const IID_TUTORIAL_LOT: u32 = 0xe818_fced;
pub const IID_TUTORIAL_NETWORK: u32 = 0xa821_ef94;
/// PowerLineOccupantInterface (av_iface `IID_ISC4_POWER_LINE_OCCUPANT`).
pub const IID_TUTORIAL_POWER_LINE: u32 = 0xc98f_3b24;
/// PowerPoleOccupantInterface (QI 0xa8c86142, `power_simulator.rs` `IID_ISC4_POWER_POLE_OCCUPANT`).
pub const IID_TUTORIAL_POWER_POLE: u32 = 0xa8c8_6142;
pub const IID_TUTORIAL_BUILDING: u32 = 0x87dd_a3a9;
/// The disaster layer, requested in tick 1 (0x621cda33).
pub const TUTORIAL_DISASTER_ID: u32 = 0x621c_da33;
/// Message types the window-proc message handler handles: the win-proc-attached message, and window command 3.
pub const MSG_WIN_PROC_ATTACHED: u32 = 0xa2bf_8ad5;
pub const WIN_MSG_COMMAND: u32 = 3;
/// The command code of a button click.
pub const COMMAND_BUTTON_CLICK: u64 = 0x2872_59f6;
/// The `WinMsgPost` type that ends the dialog's modal loop, as the other dialog procs post it.
pub const WIN_MSG_END_MODAL: u32 = 15;
/// The panel's exit button.
pub const EXIT_BUTTON_ID: u32 = 0x4a38_3da6;
/// The link that moves to the next task.
pub const NEXT_TUTORIAL_URL: &str = "sc4://action/next_tutorial";
/// The exit dialog: script key (`0x96a006b000000000`, instance -357635045), id 1789848650, the position (50, 120), the three buttons (go to the region, cancel, finish the tutorial) and the two text edits whose flag 1 is cleared.
pub const EXIT_DIALOG_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0, group_id: UI_SCRIPT_TYPE, instance_id: 0xeaae_ec1b };
pub const EXIT_DIALOG_ID: u32 = 0x6aae_ec4a;
pub const EXIT_DIALOG_X: i32 = 50;
pub const EXIT_DIALOG_Y: i32 = 120;
pub const EXIT_DIALOG_REGION_ID: u32 = 0x6aae_ec41;
pub const EXIT_DIALOG_FINISH_ID: u32 = 0x6aae_ec42;
pub const EXIT_DIALOG_CANCEL_ID: u32 = 0x6aae_ec43;
pub const EXIT_DIALOG_TEXT_IDS: [u32; 2] = [0xca62_395f, 0xca62_3979];

/// The HTML control flag that initialisation clears on the new control (ClearFlag(64)).
pub const HTML_CLEARED_FLAG: i32 = 64;
/// The window that selects the catalog item (QI 0x49d98264).
pub const IID_TUTORIAL_CATALOG_WIN: u32 = 0x49d9_8264;
/// The arrow's flashing button (found with `GetChildAsRecursive` in `draw_arrow_at`): one per arrow.
pub const ARROW_BTN_FIRST: u32 = 0xea49_6354;
pub const ARROW_BTN_SECOND: u32 = 0xea49_6355;

fn same_win(a: &WinRef, b: &WinRef) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// The interface lookup (0x8810, for a button window) then Flash(count, period).
fn btn_flash(w: &WinRef, count: u32, period: u32) {
    if let Some(b) = as_btn(&**w) {
        b.flash(count, period);
    }
}

/// The window `tick_self` (kind 4) carries in its message's unknown slot. A window is not itself an Object, so this stands in for it and is recorded as the handle of the window, which the receiver finds again from it.
struct WindowUnknown;

impl WindowUnknown {
    fn of(win: &WinRef) -> Rc<dyn Object> {
        let handle: Rc<dyn Object> = Rc::new(WindowUnknown);
        framework::concrete_slot::publish_role_as(&handle, win);
        handle
    }
}

impl Object for WindowUnknown {}

/// Reads a catalog item's screen position by id. The tutorial does not test the result.
fn catalog_item_position(view: &dyn WinCatalogViewInterface, id: i32) -> (i32, i32) {
    let (mut x, mut y) = (0, 0);
    view.get_item_position_by_id(id.cast_unsigned(), &mut x, &mut y);
    (x, y)
}

/// Flashes a catalog item by id, `count` times with the given `period`; (-1, 0, 0) stops the flash. The ints are passed as unsigned values.
fn catalog_flash_item(view: &dyn WinCatalogViewInterface, id: i32, count: i32, period: i32) {
    view.flash_item_by_id(id.cast_unsigned(), count.cast_unsigned(), period.cast_unsigned());
}

/// The objects `DoMessage`'s messages carry (`GetVoid1` / `GetUnknown`) and the interfaces it
/// asks them for. The methods of each interface are only called after `query` said yes.
pub trait TutorialMsgObject {
    /// The interface lookup (the AddRef/Release of the AutoRefCount are the Rc's).
    fn query(&self, iid: u32) -> bool;
    /// Whether the network has the given flag.
    fn network_has_flag(&self, net_flag: u32) -> bool;
    /// Whether the network is of the given type.
    fn network_is_type(&self, t: i32) -> bool;
    /// Whether the network connects to a neighbor in the given direction, of the given type.
    fn network_connects(&self, dir: i32, t: i32) -> bool;
    /// Reads the occupied cell of a network occupant as two ints. Both coordinates are integers; no float conversion applies to the z.
    fn network_cell(&self) -> (i32, i32);
    /// Whether this power line is a preview.
    fn power_line_preview(&self) -> bool;
    /// Reads the cell of a power line as two ints.
    fn power_line_cell(&self) -> (i32, i32);
    /// Whether this power pole is a preview.
    fn power_pole_preview(&self) -> bool;
    /// Reads the cell of a power pole as two ints.
    fn power_pole_cell(&self) -> (i32, i32);
    /// The building type.
    fn building_type(&self) -> u32;
    /// The occupant's position, as x and z.
    fn position(&self) -> (f32, f32);
    /// The occupant itself, its bounding rectangle (an integer rectangle).
    fn bounding_rect(&self) -> Rect;
    /// The lot's bounding rectangle (an integer rectangle).
    fn lot_bounding_rect(&self) -> Rect;
}

/// The cell mask `DoMessage` gives the demolition for a misplaced building: a cell region of ints
/// whose bounds are the occupant's rectangle, with every bit set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellMask {
    /// The bounding rect (copied from the city's bounding cells).
    pub bounds: Rect,
    pub rows: u32,
    pub bits: u32,
    pub words: u32,
    pub data: Vec<Vec<u32>>,
}

impl CellMask {
    /// Builds the mask for a building-case rect: rows = r - l + 1, bits = b - t + 1, words = bits / 32 + (bits % 32 != 0), all words set to 0xffffffff.
    pub fn for_rect(r: &Rect) -> Self {
        let rows = (r.right.wrapping_add(1).wrapping_sub(r.left)).cast_unsigned();
        let bits = (r.bottom.wrapping_add(1).wrapping_sub(r.top)).cast_unsigned();
        let words = (bits >> 5) + 1 - u32::from((bits & 0x1f) < 1);
        let data = (0..rows).map(|_| vec![u32::MAX; words as usize]).collect();
        Self { bounds: *r, rows, bits, words, data }
    }

    /// The same mask that `DemolishRegion` reads, as a cell region of ints.
    pub fn to_cell_region(&self) -> av_iface::CellRegion<i32> {
        let b = &self.bounds;
        av_iface::CellRegion {
            bounds: av_iface::GridRect { x1: b.left, y1: b.top, x2: b.right, y2: b.bottom },
            unused_10: 0,
            width: self.rows,
            height: self.bits,
            row_word_count: self.words,
            rows: self.data.clone(),
        }
    }
}

/// Reads the rect from a 0x07699455 message's void2 slot, which is the sender's cell region (`av_api::zone_change_region`), with the rect at its start. A null void2 panics.
pub fn message_void2_rect(msg: &MessageRef) -> Rect {
    let holder = av_iface::zone_change_region(av_iface::msg::AsMessage2::as_message2(&**msg))
        .expect("GetVoid2 null (the original crashes)");
    let r = holder.region().bounds;
    Rect::new(r.x1, r.y1, r.x2, r.y2)
}

/// The [`TutorialMsgObject`] over the game's COM objects: the occupant in the void1 slot, or the object in the unknown slot. Senders put either an `Rc<dyn OccupantInterface>` (occupant messages), an `Rc<dyn LotInterface>` (lot messages) or an `Rc<dyn Object>` in the `Object` slot; [`ComMsgObject::from_unknown`] takes any of them. `query` asks for an interface (via `framework::qi`) and keeps it alive for the calls that follow, as each `TutorialMsgObject` method is only called after its `query`.
pub struct ComMsgObject {
    unk: Rc<dyn framework::Object>,
    occupant: Option<Rc<dyn av_iface::OccupantInterface>>,
    lot: RefCell<Option<Rc<dyn av_iface::LotInterface>>>,
    network: RefCell<Option<Rc<dyn av_iface::NetworkOccupantInterface>>>,
    power_line: RefCell<Option<Rc<dyn av_iface::PowerLineOccupantInterface>>>,
    power_pole: RefCell<Option<Rc<dyn av_iface::PowerPoleOccupantInterface>>>,
    building: RefCell<Option<Rc<dyn av_iface::BuildingOccupantInterface>>>,
}

impl ComMsgObject {
    /// The object in a message's `Object` slot: an occupant, a lot, or another Object. Every interface is queried from it when `DoMessage` asks for it.
    pub fn from_unknown(object: Rc<dyn Object>) -> Rc<dyn TutorialMsgObject> {
        Rc::new(ComMsgObject {
            unk: object,
            occupant: None,
            lot: RefCell::new(None),
            network: RefCell::new(None),
            power_line: RefCell::new(None),
            power_pole: RefCell::new(None),
            building: RefCell::new(None),
        })
    }

    /// The occupant of an occupant message; the handle the other interfaces are asked from is the occupant itself.
    pub fn from_occupant(occupant: Rc<dyn av_iface::OccupantInterface>) -> Rc<dyn TutorialMsgObject> {
        Rc::new(ComMsgObject {
            unk: av_iface::occupant_handle(occupant.clone()),
            occupant: Some(occupant),
            lot: RefCell::new(None),
            network: RefCell::new(None),
            power_line: RefCell::new(None),
            power_pole: RefCell::new(None),
            building: RefCell::new(None),
        })
    }

    /// The OccupantInterface itself. `GetVoid1` is the occupant pointer and the original calls its
    /// vtable directly; the port's message carries a Object, so the occupant face is
    /// looked up once (divergence of structure: one interface lookup the original does not
    /// make, kept for the calls that follow).
    fn occupant(&self) -> Rc<dyn av_iface::OccupantInterface> {
        self.occupant.clone().or_else(|| av_iface::handle_occupant(&self.unk)).expect("GetVoid1 is not a cISC4Occupant")
    }

    fn get<T: ?Sized>(c: &RefCell<Option<Rc<T>>>, what: &str) -> Rc<T> {
        c.borrow().clone().unwrap_or_else(|| panic!("{what} called before its InterfaceLookup"))
    }

    /// Looks the interface `T` up on the message object into `slot`, kept when found.
    fn qi_into<T: framework::object::InterfaceId + ?Sized>(&self, slot: &RefCell<Option<Rc<T>>>) -> bool {
        if slot.borrow().is_some() {
            return true;
        }
        let r = framework::object::role::<T, _>(&self.unk);
        let hit = r.is_some();
        *slot.borrow_mut() = r;
        hit
    }
}

impl TutorialMsgObject for ComMsgObject {
    fn query(&self, iid: u32) -> bool {
        match iid {
            IID_TUTORIAL_LOT => self.qi_into(&self.lot),
            IID_TUTORIAL_NETWORK => self.qi_into(&self.network),
            IID_TUTORIAL_POWER_LINE => self.qi_into(&self.power_line),
            IID_TUTORIAL_POWER_POLE => self.qi_into(&self.power_pole),
            IID_TUTORIAL_BUILDING => self.qi_into(&self.building),
            // `DoMessage` only ever asks for the five interfaces above.
            _ => false,
        }
    }
    /// Whether the network has the given flag.
    fn network_has_flag(&self, net_flag: u32) -> bool {
        Self::get(&self.network, "HasNetworkFlag").has_network_flag(net_flag)
    }
    /// Whether the network is of the given type.
    fn network_is_type(&self, t: i32) -> bool {
        Self::get(&self.network, "IsOfType").is_of_type(av_iface::NetworkManager_eNetworkType(t.cast_unsigned()))
    }
    /// Whether the network connects to a neighbor in the given direction, of the given type.
    fn network_connects(&self, dir: i32, t: i32) -> bool {
        Self::get(&self.network, "ConnectsToNeighbor")
            .connects_to_neighbor(dir, av_iface::NetworkManager_eNetworkType(t.cast_unsigned()))
    }
    /// Reads the occupied cell of a network occupant; both outputs are zeroed first.
    fn network_cell(&self) -> (i32, i32) {
        let (mut x, mut z) = (0u32, 0u32);
        Self::get(&self.network, "GetOccupiedCell").get_occupied_cell(&mut x, &mut z);
        (x.cast_signed(), z.cast_signed())
    }
    fn power_line_preview(&self) -> bool {
        Self::get(&self.power_line, "IsPreview").is_preview()
    }
    /// Reads the cell of a power line; both outputs are zeroed first.
    fn power_line_cell(&self) -> (i32, i32) {
        let (mut x, mut z) = (0u32, 0u32);
        Self::get(&self.power_line, "GetCell").get_cell(&mut x, &mut z);
        (x.cast_signed(), z.cast_signed())
    }
    fn power_pole_preview(&self) -> bool {
        Self::get(&self.power_pole, "IsPreview").is_preview()
    }
    /// Reads the cell of a power pole; both outputs are zeroed first.
    fn power_pole_cell(&self) -> (i32, i32) {
        let (mut x, mut z) = (0, 0);
        Self::get(&self.power_pole, "GetCell").get_cell(&mut x, &mut z);
        (x, z)
    }
    fn building_type(&self) -> u32 {
        Self::get(&self.building, "GetBuildingType").get_building_type().cast_unsigned()
    }
    /// Reads the occupant's position: the x and z components.
    fn position(&self) -> (f32, f32) {
        let mut p = [0f32; 3];
        self.occupant().get_position(&mut p);
        (p[0], p[2])
    }
    /// The occupant's bounding city cells.
    fn bounding_rect(&self) -> Rect {
        let mut r = av_iface::GridRect::<i32>::default();
        self.occupant().get_bounding_city_cells(&mut r);
        Rect::new(r.x1, r.y1, r.x2, r.y2)
    }
    fn lot_bounding_rect(&self) -> Rect {
        let mut r = av_iface::GridRect::<i32>::default();
        Self::get(&self.lot, "GetBoundingRect").get_bounding_rect(&mut r);
        Rect::new(r.x1, r.y1, r.x2, r.y2)
    }
}

// The game services the window proc reaches through SL:: (`ctx()`), the message and the HTML
// control: one function per access, named `env_*`.

/// Sets the HTML control's document to the given text and address.
fn env_html_set_text(html: &WinRef, text: &str, addr: &str) {
    #[cfg(test)]
    SHOWN_TEXTS.with(|v| v.borrow_mut().push(text.to_string()));
    let h = av_win::html::as_html(&**html).expect("+0x28 is a cGZWinHTML");
    h.set_document(text.as_bytes(), addr);
}

#[cfg(test)]
thread_local! {
    /// Every text handed to the HTML control's document setter, in order: unit tests only. A
    /// document parsed from the text keeps no copy of it, so the tests read what was shown here
    /// (the count and the bytes of each SetDocument call).
    static SHOWN_TEXTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Reads the rect from a 0x07699455 message's second data pointer. The only sender, the zone manager's zone placement (`Message2ZoneChange::set_region`), stores a pointer to its cell region there; the rect is at the start of that region.
fn env_message_rect(msg: &MessageRef) -> Rect {
    message_void2_rect(msg)
}

/// Reads the occupant from a 0x99ef1142 message's void1 slot. Occupant senders put it in the unknown slot instead (see [`ComMsgObject`]).
fn env_message_object(msg: &MessageRef) -> Option<Rc<dyn TutorialMsgObject>> {
    let inserted = <msg::OccupantInserted as av_api::msg::MessageId>::take(av_api::msg::AsMessage2::as_message2(msg))?;
    Some(ComMsgObject::from_occupant(inserted.occupant?))
}

/// Queries the message's unknown-slot object for a 0xe8bda2e7 message.
fn env_unknown_object(u: &Rc<dyn Object>) -> Rc<dyn TutorialMsgObject> {
    ComMsgObject::from_unknown(u.clone())
}

/// Position-to-cell lookup on the city; None without the city.
fn env_city_position_to_cell(x: f32, z: f32) -> Option<(i32, i32)> {
    let c = ctx().try_city()?;
    let (mut cx, mut cz) = (0, 0);
    c.position_to_cell(x, z, &mut cx, &mut cz);
    Some((cx, cz))
}

/// Looks up the lot at (x, z) through the lot manager (None if there is no manager); a lot gives its bounding rect (Some(None) when there is no lot).
// The outer `None` (no lot manager) and the inner `None` (no lot) mean different things to the caller.
#[allow(clippy::option_option)]
fn env_lot_rect_at(x: i32, z: i32) -> Option<Option<Rect>> {
    let lm = ctx().try_lot_manager()?;
    Some(lm.get_lot(x, z, false).map(|lot| {
        let mut r = av_iface::GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        Rect::new(r.x1, r.y1, r.x2, r.y2)
    }))
}

/// Used by reset, init and move-to-next: looks up the tutorial registry item for `num`, giving its first task (1-based) and task count as the low and high halves. No null checks are made.
fn env_tutorial_registry_item(num: i32, _index: i32) -> (i32, i32) {
    let app = ctx().sc4();
    let reg = app.get_tutorial_registry();
    // Only the value leaves: the RefMut on the registry's map drops here.
    let f8 = reg.get_item(num).map(|i| i.f8).expect("cSC4TutorialRegistry::GetItem null (the original does not check)");
    ((f8.trunc::<u32>()).cast_signed(), ((f8 >> 32) as u32).cast_signed())
}

/// The population reported by the residential simulator.
fn env_residential_population() -> i32 {
    ctx().residential_sim().get_population()
}

/// Maps a dispatch id to a cell: the dispatch manager fills in the dispatch info (result ignored), then the city converts its position to a cell. Neither manager is null-checked. If the info lookup fails, the info is the default (zeros).
fn env_dispatch_cell(id: i32) -> (i32, i32) {
    let dm = ctx().dispatch_manager();
    let mut info = av_iface::DispatchManager_DispatchInfo::default();
    dm.get_dispatch_info(id.cast_unsigned(), &mut info);
    let city = ctx().city();
    let (mut cx, mut cz) = (0, 0);
    city.position_to_cell(info.target_x, info.target_z, &mut cx, &mut cz);
    (cx, cz)
}

/// Returns the active disaster instance count from the disaster layer's manager (id 0x621cda33), or None if the layer or manager is missing.
fn env_disaster_state() -> Option<i32> {
    let layer = ctx().try_disaster_layer()?;
    let mgr = layer.get_disaster_manager(TUTORIAL_DISASTER_ID)?;
    Some(mgr.get_active_instance_count())
}

/// Posts the message to the target through the message system, with no null check.
fn env_post_message(msg: &MessageRef, target: &TutorialUIWinProc) {
    let ms2 = tutorial_ms2().expect("SL::spMS2 (the original does not check)");
    let t = target.target().expect("this+0x18");
    ms2.general_message_post_to_target(msg, &t);
}

/// Demolishes the mask's region through the demolition manager (not null-checked), with privilege 0 and the other arguments fixed. The mask is passed as a cell region.
fn env_demolish(mask: &CellMask) {
    let region = mask.to_cell_region();
    let dem = ctx().demolition();
    dem.demolish_region(true, &region, av_iface::Demolition_PrivilegeType(0), 1, false, None, None, None, None, 0, 0);
}

/// The 3D view as a window, which is set up together with the view itself; None without the view.
fn env_view3d_win() -> Option<WinRef> {
    ctx().try_view3d_win()
}

/// Sets the panel's window procedure to this proc during init; the call goes through the generator interface without a null check.
fn env_panel_set_win_proc(panel: &WinRef, proc: &TutorialUIWinProc) {
    let g =
        av_win::controls::r#gen::as_win_gen(&**panel).expect("cIGZWinGen (QI 0x5386d516): the original does not check");
    let me: Rc<dyn av_win::win::WinProcInterface> = proc.me.upgrade().expect("cSC4TutorialUIWinProc outside its Rc");
    g.set_win_proc(Some(me));
}

/// Creates the HTML control during init: it is sized to fill the host, has flag 64 cleared, is added as a child of the host and gets the panel as its notification target. Returns None if it cannot be created.
fn env_create_html_control(host: &WinRef, panel: &WinRef) -> Option<WinRef> {
    let w = av_win::com::get_class_object(av_win::html::CLSID_GZ_WIN_HTML, av_win::html::IID_IGZ_WIN_HTML)?.as_win()?;
    let html = av_win::html::as_html(&*w)?;
    w.set_area(0, 0, host.get_w(), host.get_h());
    html.clear_html_flag(HTML_CLEARED_FLAG);
    host.child_add(&w);
    w.set_notification_target(Some(panel));
    Some(w)
}

/// Sets the 24-hour clock's visual time mode, restarting the current task. No null check is made.
fn env_set_visual_time_mode(mode: u32) {
    ctx().clock_24_hour().set_visual_time_mode(av_iface::VisualTimeMode(mode));
}

/// Selects the window's catalog view and sets all its items except the given id enabled or disabled. Callers only pass windows that answered the query.
fn env_select_catalog_item(w: &WinRef, id: i32, on: bool) {
    let v = framework::concrete_slot::role_of::<dyn av_iface::WinCatalogViewInterface, _>(w)
        .expect("InterfaceLookup(0x49d98264) checked by the caller");
    v.set_enabled_all_items_except_item_with_id(id.cast_unsigned(), on);
}

/// Enumeration callback that disables buttons. The window's count in the enumerated-for-availability map (new entries start at 0) increases while it is at most 1. A button (id 0x8810) has its enabled flag set according to whether the task has its GUID; a window the task has gets its children enabled; a catalog-view window selects the task's catalog item (`GetCatalogButtonItemID`, 0). Children that answer the window query then get this same function. Always returns true.
pub fn s_enum_func_disable_buttons(
    win: &WinRef,
    task: &TutorialTask,
    select: &mut dyn FnMut(&WinRef, i32, bool),
) -> bool {
    let id = win.get_id();
    let act = {
        let mut m = ENUMERATED_FOR_AVAILABILITY.lock().unwrap();
        let c = m.entry(id).or_insert(0);
        if *c <= 1 {
            *c += 1;
            true
        } else {
            false
        }
    };
    if act {
        let has = task.has_button_guid(id);
        if win.query_interface(IID_IGZWINBTN) {
            win.set_flag(WIN_FLAG_ENABLED, has);
        }
        if has {
            let mut kids: Vec<WinRef> = Vec::new();
            win.enum_children(IID_ARROW_WIN, &mut |_, _, w| {
                kids.push(w.clone());
                true
            });
            for k in &kids {
                s_enum_func_enable_buttons(k, &mut |w| select(w, -1, true));
            }
        }
        if win.query_interface(IID_TUTORIAL_CATALOG_WIN) {
            select(win, task.get_catalog_button_item_id().cast_signed(), false);
        }
    }
    let mut kids: Vec<WinRef> = Vec::new();
    win.enum_children(IID_ARROW_WIN, &mut |_, _, w| {
        kids.push(w.clone());
        true
    });
    for k in &kids {
        s_enum_func_disable_buttons(k, task, select);
    }
    true
}

impl TutorialUIWinProc {
    /// The block the message handlers inline for every message they show: the tutorial string's
    /// text copied into a string; with the HTML control (`html_control`): its document setter
    /// (text), then special document processing.
    ///
    /// With the panel hosted by a front end, the text and the directives' effect on the buttons are kept for it.
    fn show_text(&self, text: &str) {
        if self.hosted.borrow().is_some() {
            let panel = self.hosted.borrow().clone().map(|mut p| {
                text.clone_into(&mut p.text);
                RefCell::new(p)
            });
            if let Some(panel) = panel {
                process_special_document(text.as_bytes(), &panel);
                *self.hosted.borrow_mut() = Some(panel.into_inner());
            }
            return;
        }
        let html = self.html_control.borrow().clone();
        if let Some(h) = html {
            env_html_set_text(&h, text, K_TUTORIAL_ADDR);
            self.do_special_document_processing(text);
        }
    }

    fn show_try_again(&self, task: &TutorialTask) {
        let t = task.get_try_again_msg().base.string.to_char().to_string();
        self.show_text(&t);
    }

    /// Handles a tutorial event: event 1 on a function-1 task shows the hints and the try-again message. Always returns true.
    pub fn on_tutorial_event(&self, event: i32) -> bool {
        let Some(task) = self.get_current_task() else { return true };
        if event == 1 && task.get_which_function() == 1 {
            task.show_hints_for_users();
            self.show_try_again(&task);
        }
        true
    }

    /// Checks that the lot at the position's cell has exactly the task's region. Without a task, false.
    pub fn is_right_building_position(&self, x: f32, z: f32) -> bool {
        let task = self.get_current_task();
        let Some((cx, cz)) = env_city_position_to_cell(x, z) else { return false };
        let Some(lot) = env_lot_rect_at(cx, cz) else { return false };
        let Some(lr) = lot else { return false };
        let Some(task) = task else { return false };
        let r = task.get_region();
        lr.left == r.x1 && lr.top == r.y1 && lr.right == r.x2 && lr.bottom == r.y2
    }

    /// Places and shows the arrow at the given position, hiding and dropping the current arrow first. With both arrows loaded and a task of function 16, or function 4 with extra data, the first arrow is used if the target's right plus left is left of the main window's absolute area; otherwise the second arrow, moved left by its width, is used. The arrow's button flashes (ids 0xea496354 / 0xea496355, count 0x7fffffff, period 200), the arrow moves to (left, top - height), comes to front and shows. With no task, nothing happens.
    pub fn draw_arrow_at(&self, left: i32, top: i32, right: i32) {
        let cur = self.current_arrow.borrow_mut().take();
        if let Some(c) = cur {
            c.hide_window();
        }
        let (Some(a), Some(b)) = (self.first_arrow.borrow().clone(), self.second_arrow.borrow().clone()) else {
            return;
        };
        let Some(task) = self.get_current_task() else { return };
        let go = match task.get_which_function() {
            4 => task.get_extra_data() != 0,
            16 => true,
            _ => false,
        };
        if !go {
            return;
        }
        let area = a.get_main_window().map_or_default(|m| m.get_area_absolute());
        let mut x = right;
        let arrow = if right.wrapping_add(left) < area.right.wrapping_add(area.left) {
            a.clone()
        } else {
            x = left.wrapping_sub(b.get_w());
            b
        };
        *self.current_arrow.borrow_mut() = Some(arrow.clone());
        let h = arrow.get_h();
        let id = if same_win(&arrow, &a) { ARROW_BTN_FIRST } else { ARROW_BTN_SECOND };
        if let Some(btn) = arrow.get_child_as_recursive(id, IID_IGZWINBTN) {
            btn_flash(&btn, 0x7fff_ffff, 200);
            arrow.win_move_to(x, top.wrapping_sub(h));
        }
        arrow.pull_to_front();
        arrow.show_window();
    }

    /// Takes the window's corners (0, 0) and (w - 1, h - 1) in screen coordinates, then draws the arrow between them.
    pub fn draw_arrow(&self, win: Option<&WinRef>) {
        let Some(w) = win else { return };
        let (mut x0, mut y0) = (0, 0);
        let (mut x1, mut y1) = (w.get_w() - 1, w.get_h() - 1);
        w.window_to_screen_coordinates(&mut x0, &mut y0);
        w.window_to_screen_coordinates(&mut x1, &mut y1);
        self.draw_arrow_at(x0, y0, x1);
    }

    /// Jumps to task `index` (1-based) of tutorial `num`. Returns -1 when the index is outside the tasks or the tutorial, or when there is no current task.
    /// Ends the current task (hiding the arrow), restarts, and returns the index within the tutorial.
    pub fn reset_tutorial_num_and_index(&self, num: i32, index: i32) -> i32 {
        let (first, count) = env_tutorial_registry_item(num, index);
        let n = first.wrapping_add(index).wrapping_sub(1);
        if n < 0 || n.wrap::<usize>() >= self.tasks.borrow().len() {
            return -1;
        }
        let base = first.wrapping_sub(1);
        if n >= count.wrapping_add(base) {
            return -1;
        }
        let Some(task) = self.get_current_task() else { return -1 };
        let arrow = self.current_arrow.borrow().clone();
        if let Some(a) = arrow {
            a.hide_window();
        }
        task.end_task();
        self.put_current_task_index(n);
        self.re_start_current_task();
        self.current_task_index().wrapping_sub(base)
    }

    /// Clears the pending click. A function-4 task whose `handle_buttons` takes the button moves to the next task.
    /// Early exits return 0 without a task, the function number when it is not 4, and 0 when the task does not take the button.
    pub fn handle_buttons(&self, guid: u32) -> u64 {
        self.put_click_pending(0);
        let task = self.get_current_task();
        let Some(task) = task else { return 0 };
        if self.tasks.borrow().is_empty() {
            return 0;
        }
        let wf = task.get_which_function();
        if wf != 4 {
            return u64::from(wf.cast_unsigned());
        }
        if !task.handle_buttons(guid) {
            return 0;
        }
        u64::from(self.move_to_next())
    }

    /// A new view stops the old highlight (Flash(0, 200) of the highlighted button) and becomes the highlighted view. The current task's catalog item is shown, the old view's item flash stops (FlashItem(-1, 0, 0)), the related field is set, and tick 3 is posted.
    /// The task is `tasks[current_task_index]` with no bounds check.
    pub fn handle_catalog_view(&self, view: &Rc<dyn WinCatalogViewInterface>) {
        self.put_click_pending(0);
        let w = view.as_igz_win();
        let old = self.highlighted_win.borrow().clone();
        if let (Some(o), Some(n)) = (&old, &w) {
            if same_win(o, n) {
                return;
            }
        } else if old.is_none() && w.is_none() {
            return;
        }
        if let Some(o) = old {
            btn_flash(&o, 0, 200);
            self.highlighted_win.borrow_mut().take();
        }
        *self.highlighted_win.borrow_mut() = w;
        let item = {
            let tasks = self.tasks.borrow();
            tasks[self.current_task_index().cast_unsigned() as usize].get_catalog_button_item_id()
        };
        let f58 = self.flashing_catalog_view.borrow().clone();
        if let Some(v) = f58 {
            catalog_flash_item(&*v, -1, 0, 0);
        }
        self.put_flag_70(1);
        view.make_item_visible(item);
        self.tick_self(3, item.cast_signed(), 1, Some(view.clone() as Rc<dyn Object>));
    }

    /// With a task and the 3D view, the availability enumeration is cleared and the view's 0x22ba0121 children get the disable-buttons enumerator. A pending flag is just cleared.
    /// Functions 11, 12 and 13 stop the highlight. Function 16 shows the target-GUID child (tick 4 and enable). The others highlight the task's target window (tick 4, enable, Flash(0x7fffffff, 200) of its button, and it becomes the highlighted button).
    pub fn show_ui_hints_for_users(&self, select: &mut dyn FnMut(&WinRef, i32, bool)) {
        let Some(task) = self.get_current_task() else { return };
        let Some(view) = env_view3d_win() else { return };
        ENUMERATED_FOR_AVAILABILITY.lock().unwrap().clear();
        let mut kids: Vec<WinRef> = Vec::new();
        view.enum_children(IID_ARROW_WIN, &mut |_, _, w| {
            kids.push(w.clone());
            true
        });
        for k in &kids {
            s_enum_func_disable_buttons(k, &task, select);
        }
        if self.flag_70() != 0 {
            self.put_flag_70(0);
            return;
        }
        let wf = task.get_which_function();
        if matches!(wf, 11..=13) {
            let old = self.highlighted_win.borrow_mut().take();
            if let Some(o) = old {
                btn_flash(&o, 0, 200);
            }
            return;
        }
        if wf == 16 {
            let guid = task.get_target_guid();
            if let Some(w) = view.get_child_as_recursive(guid, IID_ARROW_WIN) {
                let _ = task.get_region();
                self.tick_self(4, 0, 0, Some(WindowUnknown::of(&w)));
                w.set_flag(WIN_FLAG_ENABLED, true);
            }
            return;
        }
        let Some(w) = task.get_target_window() else { return };
        self.tick_self(4, 0, 0, Some(WindowUnknown::of(&w)));
        w.set_flag(WIN_FLAG_ENABLED, true);
        let old = self.highlighted_win.borrow().clone();
        if old.as_ref().is_some_and(|o| same_win(o, &w)) {
            return;
        }
        if let Some(o) = old {
            btn_flash(&o, 0, 200);
            self.highlighted_win.borrow_mut().take();
        }
        btn_flash(&w, 0x7fff_ffff, 200);
        *self.highlighted_win.borrow_mut() = Some(w);
    }

    /// Checks the current task against the game's messages and moves to the next one or shows the try-again text. Always returns true.
    /// The objects passed by `tick_self` (tick 3: the catalog view, tick 4: the window) are taken via the unknown-interface accessor, not the void accessor. `tick_self` always passes the same pointer as both.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let ty = msg.get_type();
        let Some(task) = self.get_current_task() else { return true };
        let wf = || task.get_which_function();
        let region = || {
            let r = task.get_region();
            Rect::new(r.x1, r.y1, r.x2, r.y2)
        };
        match ty {
            MSG_AREA_SELECTED => {
                // GetVoid2 is read first in the original but only dereferenced here; the port
                // reads it at the dereference so a null Void2 fails where the original does.
                let n = msg.get_data(3).trunc::<i32>();
                if n > 0 && wf() == 1 {
                    let m = env_message_rect(msg);
                    let r = region();
                    if r.left >= m.left
                        && r.right <= m.right
                        && r.bottom <= m.bottom
                        && r.top >= m.top
                        && task.get_extra_data() == n
                    {
                        self.move_to_next();
                    } else if n != 15 {
                        task.show_hints_for_users();
                        self.show_try_again(&task);
                    }
                }
            }
            MSG_LOT_PLACED => {
                if wf() == 5 {
                    // The original calls the interface lookup on the unknown without a null check.
                    let Some(u) = msg.get_unknown() else { return true };
                    let lot = Some(env_unknown_object(&u)).filter(|o| o.query(IID_TUTORIAL_LOT));
                    if let Some(lot) = lot
                        && msg.get_data(2).trunc::<i32>() == 6
                    {
                        if lot.lot_bounding_rect() == region() {
                            self.move_to_next();
                        } else {
                            self.show_try_again(&task);
                        }
                    }
                }
            }
            MSG_RESIDENTIAL_GROWTH => {
                if wf() == 13 && env_residential_population() > task.get_extra_data() {
                    self.move_to_next();
                }
            }
            MSG_DISPATCH_DONE => {
                if self.flag_72() != 0 {
                    let d1 = msg.get_data(1).trunc::<i32>();
                    let _ = msg.get_data(2);
                    if d1 == 1 {
                        if wf() == 12 {
                            self.move_to_next();
                        }
                        self.put_flag_72(0);
                    }
                }
            }
            MSG_DISPATCH => {
                let d1 = msg.get_data(1).trunc::<i32>();
                let d2 = msg.get_data(2).trunc::<i32>();
                if d1 == 1 {
                    let (cx, cz) = env_dispatch_cell(d2);
                    let r = region();
                    if r.left <= cx && r.top <= cz && r.right >= cx && r.bottom >= cz {
                        self.put_flag_72(1);
                        self.tick_self(1, 0, 0, None);
                        self.move_to_next();
                    } else {
                        task.show_hints_for_users();
                        self.show_try_again(&task);
                    }
                }
                let t = task.get_instruction_msg().base.string.to_char().to_string();
                self.show_text(&t);
            }
            MSG_TICK_SELF => self.do_tick(msg, &task),
            MSG_OCCUPANT_INSERTED => self.do_occupant_inserted(msg, &task),
            _ => {}
        }
        true
    }

    /// In the `MSG_TICK_SELF` case, data1 is the kind (1..4).
    fn do_tick(&self, msg: &MessageRef, task: &TutorialTask) {
        match msg.get_data(1).trunc::<i32>() {
            1 => {
                if self.flag_72() != 0 && task.get_which_function() == 12 {
                    match env_disaster_state() {
                        Some(v) if v != 0 => self.tick_self(1, 0, 0, None),
                        _ => {
                            self.put_flag_72(0);
                            self.move_to_next();
                        }
                    }
                }
            }
            3 => {
                let n = msg.get_data(3);
                if n.trunc::<i32>() == 0 {
                    let view = msg
                        .get_unknown()
                        .and_then(|u| framework::concrete_slot::role_of::<dyn WinCatalogViewInterface, _>(&u));
                    // The original dereferences the void pointer unconditionally.
                    let Some(view) = view else { return };
                    let id = msg.get_data(2).trunc::<i32>();
                    let (x, y) = catalog_item_position(&*view, id);
                    catalog_flash_item(&*view, id, 0x7fff_ffff, 200);
                    let old = self.flashing_catalog_view.borrow().clone();
                    if !old.as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&view))) {
                        *self.flashing_catalog_view.borrow_mut() = Some(view);
                    }
                    self.draw_arrow_at(x, y, x);
                } else {
                    msg.set_data(3, i64::from((n.trunc::<i32>()).wrapping_sub(1)).cast_unsigned());
                    env_post_message(msg, self);
                }
            }
            4 => {
                let w = msg.get_unknown().and_then(|u| framework::concrete_slot::role_of::<dyn WinInterface, _>(&u));
                self.draw_arrow(w.as_ref());
            }
            2 => {
                self.show_ui_hints_for_users(&mut |_, _, _| {});
            }
            _ => {}
        }
    }

    /// In the `MSG_OCCUPANT_INSERTED` case, functions 2 (network), 17 (flora / prop) and 3 (building) are handled.
    fn do_occupant_inserted(&self, msg: &MessageRef, task: &TutorialTask) {
        let wf = task.get_which_function();
        if wf == 2 {
            let Some(o) = env_message_object(msg).filter(|o| o.query(IID_TUTORIAL_NETWORK)) else { return };
            if o.network_has_flag(0x8000_0000) {
                return;
            }
            let t = task.get_extra_data();
            if !o.network_is_type(t) || o.network_has_flag(0x0020_0000) {
                return;
            }
            let (x, z) = o.network_cell();
            let dirs = if task.region_taller_than_wide() { [1, 3] } else { [0, 2] };
            if o.network_connects(dirs[0], t)
                && o.network_connects(dirs[1], t)
                && task.check_grid_data_job_finished(x, z)
            {
                self.move_to_next();
            } else {
                self.show_try_again(task);
            }
        } else if wf == 17 {
            let Some(o) = env_message_object(msg) else { return };
            let cell = if o.query(IID_TUTORIAL_POWER_LINE) && !o.power_line_preview() {
                Some(o.power_line_cell())
            } else if o.query(IID_TUTORIAL_POWER_POLE) && !o.power_pole_preview() {
                Some(o.power_pole_cell())
            } else {
                None
            };
            if let Some((x, z)) = cell {
                // Both arms of `task->f164` are the same in the original.
                if task.check_grid_data_job_finished(x, z) {
                    self.move_to_next();
                } else {
                    self.show_try_again(task);
                }
            }
        } else if wf == 3 {
            let Some(o) = env_message_object(msg) else { return };
            let guid = task.get_target_guid();
            if !o.query(IID_TUTORIAL_BUILDING) || o.building_type() != guid {
                return;
            }
            let (x, z) = o.position();
            if self.is_right_building_position(x, z) {
                self.move_to_next();
            } else {
                let mask = CellMask::for_rect(&o.bounding_rect());
                env_demolish(&mask);
                self.show_try_again(task);
            }
        }
    }
}

/// The tutorial panel script key: type 0, group 0x96a006b0, instance 0x0a2dd355. Also its window id and the riid requested.
pub const PANEL_SCRIPT_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0x0a2d_d355 };
pub const PANEL_WIN_ID: u32 = 0x4a35_b0f2;
pub const PANEL_RIID: u32 = 0x5386_d516;
/// The panel child that hosts the HTML control (`GetChildWindowFromIDRecursive`, Init).
pub const PANEL_HTML_HOST_ID: u32 = 0x0a35_f767;
/// The seven messages Init subscribes and Shutdown unsubscribes, in the original's order.
pub const TUTORIAL_UI_MESSAGES: framework::message2::Subscriptions = framework::subscriptions![
    msg::ZoneChange,
    msg::OccupantInserted,
    msg::DispatchBegun,
    msg::DispatchEnded,
    msg::GraphsView,
    msg::OccupantRemoved,
    msg::LotStateChanged,
];

use av_iface::TutorialSystemInterface as _;
use framework::cast::*;
use framework::message2::Message2 as _;

/// `SL::spMS2` as the message server (the global is `dyn Any` in av_iface).
fn tutorial_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Win-proc interface: `DoWinProcMessage` is implemented here. The base `DoWinMsg` uses the trait default, which returns false.
impl av_win::win::WinProcInterface for TutorialUIWinProc {
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut av_win::Message) -> bool {
        TutorialUIWinProc::do_win_proc_message(self, win, msg)
    }
    /// Only in Avenue (live play, the redraw skip): only the attach message, links and button commands are
    /// handled, so the paint messages are left unanswered and the panel paints its default look; there is nothing
    /// of its own to hash.
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        true
    }
}

/// The message-target interface's `DoMessage` is this type's `do_message`.
impl framework::message2::MessageTarget2Interface for TutorialUIWinProc {
    fn do_message(&self, msg: &MessageRef) -> bool {
        TutorialUIWinProc::do_message(self, msg)
    }
}

impl TutorialUIWinProc {
    fn target(&self) -> Option<framework::message2::TargetRef> {
        Some(self.me.upgrade()? as framework::message2::TargetRef)
    }

    /// Selects a catalog item in a window; the work is done by `env_select_catalog_item`.
    pub(crate) fn select_catalog_item(w: &WinRef, id: i32, on: bool) {
        env_select_catalog_item(w, id, on);
    }

    /// Init uses the main window as parent. Any previous panel window is released first, then the panel is created from `PANEL_SCRIPT_KEY` under that parent with id 0x4a35b0f2 and riid 0x5386d516.
    /// The panel's win proc is this type. The panel's scripting context comes from the tutorial system, and its left and top are saved. The current task index is the tutorial's first index plus the task number minus one.
    /// `load_task_script` runs. The child with id 0x0a35f767 hosts a new HTML control, created through the scripting environment.
    /// Both arrows are loaded into their slots, each old one released first. The seven messages are registered for notification with the message service, targeting this type's message-target interface, and then `ReStartCurrentTask` runs.
    ///
    /// While a front end hosts the game's questions, neither the panel, its HTML control nor the arrows are created:
    /// the panel's buttons come from its script's description and the front end shows the panel ([`Self::hosted_panel`]).
    pub fn init(&self) -> bool {
        let hosted = av_win::question::hosted();
        if hosted {
            let layout = ui_script().and_then(|ui| ui.describe_window_from_script(&PANEL_SCRIPT_KEY, PANEL_WIN_ID));
            *self.hosted.borrow_mut() = Some(layout.as_ref().map(HostedPanel::from_layout).unwrap_or_default());
        } else {
            let parent = av_win::services::wm().and_then(|wm| wm.get_main_window());
            let old = self.panel.borrow_mut().take();
            drop(old);
            let win = ui_script()
                .and_then(|ui| ui.create_window_from_script(&PANEL_SCRIPT_KEY, parent.as_ref(), PANEL_WIN_ID))
                .filter(|w| w.query_interface(PANEL_RIID));
            *self.panel.borrow_mut() = win;
        }
        // The panel is copied out: setting its window proc runs the attach message at once, and no
        // borrow of `panel` may be held while the panel's messages come back here.
        let panel = self.panel.borrow().clone();
        if panel.is_some() || hosted {
            if let Some(panel) = &panel {
                env_panel_set_win_proc(panel, self);
            }
            let sys = crate::tutorial_system::instance()
                .expect("cSC4TutorialSystem::spInstance: the original does not check");
            *self.lua.borrow_mut() = sys.get_scripting_context();
            if let Some(panel) = &panel {
                self.put_window_left(panel.get_l());
                self.put_window_top(panel.get_t());
            }
            let guid = sys.get_tutorial_guid();
            let (first, _) = env_tutorial_registry_item(guid, 0);
            let n = sys.get_tutorial_task_number();
            self.put_current_task_index(first.wrapping_add(n).wrapping_sub(1));
            if self.load_task_script() {
                let panel = self.panel.borrow().clone();
                if let Some(panel) = panel
                    && let Some(host) = panel.get_child_window_from_id_recursive(PANEL_HTML_HOST_ID)
                {
                    let old = self.html_control.borrow_mut().take();
                    drop(old);
                    *self.html_control.borrow_mut() = env_create_html_control(&host, &panel);
                }
            }
        }
        if !hosted {
            self.first_arrow.borrow_mut().take();
            let a = Self::load_arrow(0x0a41_be3e, 0x0a41_c7b2);
            *self.first_arrow.borrow_mut() = a;
            self.second_arrow.borrow_mut().take();
            let b = Self::load_arrow(0x0a41_be3f, 0x0a41_c7b3);
            *self.second_arrow.borrow_mut() = b;
        }
        if let Some(ms2) = tutorial_ms2() {
            let t = self.target().expect("this+0x18");
            TUTORIAL_UI_MESSAGES.add(&*ms2, &t);
        }
        self.re_start_current_task()
    }

    /// With no task, returns false. Otherwise the instruction text goes to the HTML control with the tutorial address flag, then special document processing runs, the task executes, and UI hints are shown for users.
    /// The Resume control is set from the simulator's paused state. With the 3D view, the zoom is set to the current zoom level, and the panel's left becomes the view width minus the panel width. The panel then moves to its saved left and top. The 24-hour clock's visual time mode is set to 1. Returns true.
    pub fn re_start_current_task(&self) -> bool {
        let Some(task) = self.get_current_task() else { return false };
        let t = task.get_instruction_msg().base.string.to_char().to_string();
        self.show_text(&t);
        task.execute_task();
        self.show_ui_hints_for_users(&mut Self::select_catalog_item);
        let sim = ctx().simulator();
        if sim.is_paused() {
            sim.resume();
        }
        if let Some(view) = crate::advice_apiui::view3d() {
            view.set_zoom(task.get_zoom_level());
            if !self.is_hosted() {
                let vw = env_view3d_win().expect("spView3D->AsIGZWin");
                let panel = self.panel.borrow().clone().expect("+0x20: the original does not check");
                self.put_window_left(vw.get_w().wrapping_sub(panel.get_w()));
                panel.win_move_to(self.window_left(), self.window_top());
            }
        }
        env_set_visual_time_mode(1);
        true
    }

    /// Shutdown: with the 3D view, the availability enumeration is cleared and the view's 0x22ba0121 children get the enable-buttons enumerator.
    /// The current task ends, the seven notification registrations are removed, and the panel's window is destroyed through its window manager and its slot released. The arrow is killed, the highlight flash stops (Flash(0, 200)) and the highlighted button is released. A state field is reset to 0.
    pub fn shutdown(&self) -> bool {
        let ms2 = tutorial_ms2();
        if let Some(view) = env_view3d_win() {
            ENUMERATED_FOR_AVAILABILITY.lock().unwrap().clear();
            let mut kids: Vec<WinRef> = Vec::new();
            view.enum_children(IID_ARROW_WIN, &mut |_, _, w| {
                kids.push(w.clone());
                true
            });
            for k in &kids {
                s_enum_func_enable_buttons(k, &mut |w| Self::select_catalog_item(w, -1, true));
            }
        }
        let task = self.get_current_task();
        if let Some(t) = &task {
            t.end_task();
        }
        if let Some(ms2) = ms2 {
            let t = self.target().expect("this+0x18");
            TUTORIAL_UI_MESSAGES.remove(&*ms2, &t);
        }
        let panel = self.panel.borrow().clone();
        if let Some(p) = panel {
            // Destroy the window, not just remove it from its parent: a removed panel stayed a
            // valid window with this win proc, and the next broadcast to it read the null `panel`
            // (B0010).
            if let Some(wm) = p.get_window_manager() {
                wm.destroy_window(&p);
            }
            self.panel.borrow_mut().take();
        }
        self.hosted.borrow_mut().take();
        self.kill_arrow();
        let hl = self.highlighted_win.borrow().clone();
        if let Some(h) = hl {
            btn_flash(&h, 0, 200);
            self.highlighted_win.borrow_mut().take();
        }
        self.put_flag_72(0);
        drop(task);
        true
    }

    /// Returns false with no task. The drawn arrow hides. With the tutorial system, the next task number is the task number plus the tutorial's first index. The next index must lie inside the tutorial and the task vector.
    /// If the task is not function 8, the 3D view's current input control is removed. The flashing catalog view gets FlashItem(-1, 0, 0) and is released. The task ends, and function 4 hides the arrow again. The tutorial number is increased, and the current task index becomes the first index minus one plus the task number.
    /// The new current task's instruction text is shown, the zoom is set and the task executes. The panel moves to its left and top plus the offset, each clamped at 0. `tick_self(2)` is sent, and the is-last flag is set to whether the new index is the last.
    /// Outside the tutorial, `finish_tutorial(true)` runs.
    pub fn move_to_next(&self) -> bool {
        let Some(task) = self.get_current_task() else { return false };
        if let Some(a) = self.current_arrow.borrow().clone() {
            a.hide_window();
        }
        let Some(sys) = crate::tutorial_system::instance() else { return true };
        let guid = sys.get_tutorial_guid();
        let (first, count) = env_tutorial_registry_item(guid, 0);
        let base = first.wrapping_sub(1);
        let end = count.wrapping_add(base);
        let next = sys.get_tutorial_task_number().wrapping_add(first);
        let size = self.tasks.borrow().len().trunc::<u32>();
        if next < end && next > 0 && (next.cast_unsigned()) < size {
            if task.get_which_function() != 8 {
                let view = crate::advice_apiui::view3d().expect("SL::spView3D: the original does not check");
                view.remove_current_view_input_control(false);
            }
            let cv = self.flashing_catalog_view.borrow().clone();
            if let Some(cv) = cv {
                catalog_flash_item(&*cv, -1, 0, 0);
                self.flashing_catalog_view.borrow_mut().take();
            }
            task.end_task();
            if task.get_which_function() == 4
                && let Some(a) = self.current_arrow.borrow().clone()
            {
                a.hide_window();
            }
            sys.increase_tutorial_number();
            self.put_current_task_index(base.wrapping_add(sys.get_tutorial_task_number()));
            let cur = self.get_current_task();
            if let Some(c) = &cur {
                let t = c.get_instruction_msg().base.string.to_char().to_string();
                self.show_text(&t);
                let view = crate::advice_apiui::view3d().expect("SL::spView3D: the original does not check");
                view.set_zoom(c.get_zoom_level());
                c.execute_task();
            }
            let c = cur.expect("moveToNext: null task after IncreaseTutorialNumber (the original crashes)");
            if !self.is_hosted() {
                let x = self.window_left().wrapping_add(c.get_window_offset_x());
                let y = self.window_top().wrapping_add(c.get_window_offset_y());
                let panel = self.panel.borrow().clone().expect("+0x20: the original does not check");
                panel.win_move_to(x.max(0), y.max(0));
            }
            self.tick_self(2, 0, 0, None);
            let n = next.wrapping_add(1);
            self.put_is_last_task(u8::from((n.cast_unsigned() >= size) || (n >= end)));
        } else {
            self.finish_tutorial(true);
        }
        true
    }

    /// Posts a new standard message of type 0x4c05a5e6 with data1, data2 and data3 set (the ints sign-extended). Both the void and unknown object slots are set to obj, and the message goes to the message target without a null check.
    /// obj is the catalog view for kind 3 and the window for kind 4. The void slot carries its address.
    pub fn tick_self(&self, kind: i32, second: i32, third: i32, obj: Option<Rc<dyn Object>>) {
        let msg = framework::message2::StandardMessage::new();
        msg.set_type(MSG_TICK_SELF);
        msg.set_data(1, i64::from(kind).cast_unsigned());
        msg.set_data(2, i64::from(second).cast_unsigned());
        msg.set_data(3, i64::from(third).cast_unsigned());
        msg.set_data(4, obj.as_ref().map_or(0, |o| Rc::as_ptr(o).cast::<u8>() as u64));
        msg.set_unknown(obj);
        let msg: MessageRef = msg;
        env_post_message(&msg, self);
    }

    /// With no Lua state, returns false. Reads the global task table. If it is not a table, pops it and returns false.
    /// Otherwise n is its length, and the table is popped. The task vector reserves n, then for i in 1..=n a new task is created and initialized from the Lua state at index i, and appended to the tasks already there. Each task is initialized before the vector is borrowed, because init runs Lua.
    /// Returns true when at least one task was made, false for n <= 0.
    pub fn load_task_script(&self) -> bool {
        let Some(lua) = self.lua.borrow().clone() else { return false };
        let _ = lua.get_top();
        lua.get_global(crate::tutorial_task::K_TUTORIAL_TASK_TABLE_NAME);
        if !lua.is_table(-1) {
            lua.pop(1);
            return false;
        }
        let n = lua.get_n(-1);
        lua.pop(1);
        // reserve(n) with n a sign-extended int: Lua's getn is never negative.
        self.tasks.borrow_mut().reserve(n.max(0).wrap::<usize>());
        if n <= 0 {
            return false;
        }
        for i in 1..=n {
            let task = TutorialTask::new().into_rc();
            TutorialTaskInterface::init(&*task, Some(&lua), i);
            self.tasks.borrow_mut().push(task);
        }
        true
    }

    /// Only handles messages for the panel's own window. Returns false for anything else.
    /// Attached win-proc message (0xa2bf8ad5): the panel's exit button child gets the panel as its notification target. Returns false.
    /// HTML link message (0xe4a85d91, URL as p2): the URL `sc4://action/next_tutorial` (case-insensitive) runs `move_to_next` and returns false. Any other URL goes to the HTML link handler's `DoURL`, and the result is its negation.
    /// Command 3 with a current task (else false) and p1 0x287259f6 (else false). Ids 0x6aaeec41..43 are the exit dialog's buttons and close the dialog: its window manager posts message 15 with the dialog and 1, then hides it.
    /// 0x6aaeec41 also ends the task, sends a standard message of type 0xaa3840e6 with data1 set to the negation of the is-last flag, pauses the simulator, and requests the go-to-region-view with false. 0x6aaeec42 runs `finish_tutorial` with the is-last flag. 0x4a383da6 runs `exit_to_region`.
    /// Any other id: the panel's child with that id, with the HTML control, whose param 0x0a8fe6cb is a link. `DoLinkJump` runs on the control. Returns true.
    pub fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &av_win::Message) -> bool {
        let Some(panel) = self.panel.borrow().clone() else { return false };
        if !std::ptr::addr_eq(Rc::as_ptr(&panel), std::ptr::from_ref::<dyn WinInterface>(win)) {
            return false;
        }
        match msg.msg_type {
            MSG_WIN_PROC_ATTACHED => {
                if let Some(b) = panel.get_child_window_from_id_recursive(EXIT_BUTTON_ID) {
                    b.set_notification_target(Some(&panel));
                }
                false
            }
            av_win::html::MSG_LINK => {
                let url = &*msg.text().expect("cIGZString* of the link (p2)");
                if url.as_str().eq_ignore_ascii_case(NEXT_TUTORIAL_URL) {
                    self.move_to_next();
                    return false;
                }
                !::av_automata::html_link_handler::HTMLLinkHandler.do_url(url, std::ptr::null_mut())
            }
            WIN_MSG_COMMAND => {
                let Some(task) = self.get_current_task() else { return false };
                if msg.p1 != COMMAND_BUTTON_CLICK {
                    return false;
                }
                let id = msg.p2;
                if id.wrapping_sub(u64::from(EXIT_DIALOG_REGION_ID)) < 3 {
                    let dlg = self.exit_dialog.borrow().clone().expect("+0x48: the original does not check");
                    let wm = dlg.get_window_manager().expect("GetWindowManager: the original does not check");
                    wm.win_msg_post(WIN_MSG_END_MODAL, dlg.win().handle(), 1);
                    dlg.hide_window();
                    self.exit_answered(&task, id.trunc::<u32>());
                } else if id == u64::from(EXIT_BUTTON_ID) {
                    self.exit_to_region();
                } else if let Some(child) = panel.get_child_window_from_id_recursive(id.trunc::<u32>()) {
                    let html = self.html_control.borrow().clone();
                    if let Some(html) = html
                        && let Some(v) = child.get_param(HREF_PARAM_ID)
                    {
                        let (ok, link) = v.borrow().get_val_string();
                        if ok {
                            let h = av_win::html::as_html(&*html).expect("+0x28 is a cGZWinHTML");
                            h.do_link_jump(link.as_bytes());
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// With the panel, the exit dialog is created the first time from the script key {0, 0x96a006b0, 0xeaaeec1b} under the panel with id 0x6aaeec4a. It is brought to front and moved to (50, 120).
    /// The panel is the notification target of the dialog and of its 0x6aaeec41, 0x6aaeec43 and 0x6aaeec42 children. The two text-edit children, found recursively by their ids, have flag 1 cleared.
    /// Then the dialog is shown and run as a modal window through its window manager. The current task is only borrowed, and nothing is returned.
    ///
    /// With the panel hosted by a front end, the same question is asked through the window manager instead (no
    /// dialog window; Escape answers Cancel), and the answer does what the dialog's button does.
    pub fn exit_to_region(&self) {
        let task = self.get_current_task();
        if self.is_hosted() {
            self.ask_exit();
            drop(task);
            return;
        }
        let panel = self.panel.borrow().clone();
        if let Some(panel) = panel {
            let existing = self.exit_dialog.borrow().clone();
            let dlg = if let Some(d) = existing {
                d
            } else {
                let made = ui_script()
                    .and_then(|ui| ui.create_window_from_script(&EXIT_DIALOG_KEY, Some(&panel), EXIT_DIALOG_ID));
                *self.exit_dialog.borrow_mut() = made.clone();
                let d = made.expect("SC4CreateWindowFromScript: the original does not check");
                d.pull_to_front();
                d.win_move_to(EXIT_DIALOG_X, EXIT_DIALOG_Y);
                d.set_notification_target(Some(&panel));
                for id in [EXIT_DIALOG_REGION_ID, EXIT_DIALOG_CANCEL_ID, EXIT_DIALOG_FINISH_ID] {
                    if let Some(c) = d.get_child_window_from_id_recursive(id) {
                        c.set_notification_target(Some(&panel));
                    }
                }
                for id in EXIT_DIALOG_TEXT_IDS {
                    if let Some(c) = d.get_child_as_recursive(id, av_win::controls::text_edit::IID_IGZWINTEXTEDIT)
                        && let Some(t) = av_win::controls::text_edit::query_text_edit(&*c)
                    {
                        t.clear_edit_flag(1);
                    }
                }
                d
            };
            dlg.show_window();
            // No borrow is held: the modal loop sends the dialog's buttons back to
            // do_win_proc_message, which
            // reads `exit_dialog` and `panel` again.
            let wm = dlg.get_window_manager().expect("GetWindowManager: the original does not check");
            wm.do_modal_win(&dlg);
        }
        drop(task);
    }

    /// What an answer to the exit question does: Exit and Play City finishes the tutorial; Exit to Region ends the
    /// task, announces the tutorial's end (the last task or not), pauses the simulator and asks for the region
    /// view; Cancel does nothing.
    fn exit_answered(&self, task: &TutorialTask, id: u32) {
        if id == EXIT_DIALOG_FINISH_ID {
            self.finish_tutorial(self.is_last_task() != 0);
        } else if id == EXIT_DIALOG_REGION_ID {
            task.end_task();
            let m = msg::EndTutorial { completed: self.is_last_task() == 0 };
            tutorial_ms2().expect("SL::spMS2 (the original does not check)").send(&m);
            ctx().simulator().pause();
            ctx().sc4().request_go_to_region_view(false);
        }
    }

    /// The exit question asked through the window manager while a front end hosts it. The answer counts, as the
    /// dialog's buttons do, only while there is a current task.
    fn ask_exit(&self) {
        let Some(layout) = ui_script().and_then(|ui| ui.describe_window_from_script(&EXIT_DIALOG_KEY, EXIT_DIALOG_ID))
        else {
            return;
        };
        let mut question = av_win::question::Question::from_layout(&layout);
        question.escape = Some(EXIT_DIALOG_CANCEL_ID);
        let Some(wm) = av_win::services::wm() else { return };
        let reply = wm.ask(question);
        if let Some(task) = self.get_current_task() {
            self.exit_answered(&task, reply.code);
        }
    }

    /// Whether a front end shows the panel in place of its window.
    pub fn is_hosted(&self) -> bool {
        self.hosted.borrow().is_some()
    }

    /// The panel a front end shows: the text shown now and the panel's buttons. `None` when the panel is a window.
    pub fn hosted_panel(&self) -> Option<HostedPanel> {
        self.hosted.borrow().clone()
    }

    /// A click on the hosted panel's button `id`, as the panel window handles its buttons: only while there is a
    /// current task; Exit Tutorial asks the exit question, any other button follows the link the instruction text
    /// gave it. False when nothing was done.
    pub fn press(&self, id: u32) -> bool {
        if self.get_current_task().is_none() {
            return false;
        }
        if id == EXIT_BUTTON_ID {
            self.exit_to_region();
            return true;
        }
        let href =
            self.hosted.borrow().as_ref().and_then(|p| p.buttons.iter().find(|b| b.id == id)).map(|b| b.href.clone());
        match href.filter(|h| !h.is_empty()) {
            Some(href) => {
                self.follow_link(&href);
                true
            }
            None => false,
        }
    }

    /// Follows a link of the tutorial's text: the next-tutorial link moves to the next task, any other goes to the
    /// game's link handler. Returns the handler's answer (true for the next-tutorial link).
    pub fn follow_link(&self, url: &str) -> bool {
        if url.eq_ignore_ascii_case(NEXT_TUTORIAL_URL) {
            self.move_to_next();
            return true;
        }
        ::av_automata::html_link_handler::HTMLLinkHandler
            .do_url(&framework::EngineString::from_str(url), std::ptr::null_mut())
    }

    /// Gets the current task. With none, does nothing.
    /// Otherwise the task ends before and after the message is made. A standard message of type 0xaa3840e6 with data1 set to !ok goes to the message service's post, without a null check, because the tutorial system ends the tutorial on it.
    pub fn finish_tutorial(&self, ok: bool) {
        let Some(task) = self.get_current_task() else { return };
        task.end_task();
        task.end_task();
        let ms2 = tutorial_ms2().expect("SL::spMS2 (the original does not check)");
        ms2.post(&msg::EndTutorial { completed: !ok }, false);
    }
}

#[cfg(test)]
mod tests_load_task_script_and_finish;

#[cfg(test)]
mod tests_paint;
#[cfg(test)]
mod tests_window_side;

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of the tutorial window proc can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<TutorialUiWinProcState>();
    }

    /// Behaviour: a new window proc has no pending click and no last-task flag.
    #[test]
    fn new_proc_has_constructor_defaults() {
        let p = TutorialUIWinProc::new();
        assert_eq!((p.window_top(), p.window_left()), (0, 0));
        assert_eq!((p.is_last_task(), p.click_pending(), p.flag_72()), (0, 0, 0));
    }

    /// Behaviour: setters read back and nested read-in-write arguments do not panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let p = TutorialUIWinProc::new();
        p.put_window_top(12);
        p.put_window_top(p.window_top() + 1);
        assert_eq!(p.window_top(), 13);
        p.put_click_pending(1);
        assert_eq!(p.click_pending(), 1);
    }
}
