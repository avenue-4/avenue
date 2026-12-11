//! The candidate list window: a general window with no title bar, moveable, grey fill and 16-pixel gutters, placed below the window that had focus when it opened.
//! It holds a list-box style grid with a number column and a candidate column. `setup_window` fills the grid from the candidate data and sizes and places the window within its parent.
//! The embedded base window's overridden slots forward to its base functions, which take the most derived object. This type implements its own `query_interface`, `do_message`, `init` and `shutdown`. [`WinIMECandidateListInterface`] is the interface, and derived types may override `init` and `setup_window`.
//! The type is registered with `register_derived` so `as_win_gen` can reach its general-window interface.
//! The grid is not part of this module. It is reached through [`WinGridOps`] and created by the constructor installed with [`set_grid_ctor`]. Without one, `init` creates no grid and grid calls are skipped.
//! Stored state: the list flags, six font colours, the target window, the grid and the font.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use super::data::{IMECandidateListData, convert_string_encoding_utf16};
use super::*;
use crate::controls::r#gen::{self, WinGen, WinGenInterface, gen_flag};
use crate::draw::FontInterface;
use crate::flags::{ENABLED, PRIVATE_BUFFER};
use crate::message::{Message, msg};
use crate::rz::{Cursor, MessageTarget};
use crate::services;
use crate::win::{self, WinInterface, WinRef};
use framework::cast::*;

/// Init: `new WinGrid(0x19BFF)` (`movl $0x19bff, %esi`).
pub const GRID_CTOR_FLAGS: u32 = 0x19BFF;
/// Init: SetFont(SystemFont(1754676300)) when there is no font.
pub const FONT_DEFAULT: i32 = 0x6896_3C4C;
/// Init: SetArea(10, 10, 100, 100) first.
pub const INITIAL_AREA: Rect = Rect { left: 10, top: 10, right: 100, bottom: 100 };
/// Init: MoveTo(32, 32) without a target window; with one, (0, target
/// height + 2) in the target's coordinates.
pub const DEFAULT_POSITION: (i32, i32) = (32, 32);
pub const TARGET_GAP: i32 = 2;
/// Init: the window general flags, set in call order.
pub const WIN_GEN_FLAGS: [(u32, bool); 13] = [
    (gen_flag::MOVEABLE, true),
    (gen_flag::SIZEABLE, false),
    (gen_flag::DEFAULT_KEYS, false),
    (gen_flag::CLOSE_VISIBLE, false),
    (gen_flag::GOBACK_VISIBLE, false),
    (gen_flag::MINMAX_VISIBLE, false),
    (gen_flag::CLOSE_DISABLED, true),
    (gen_flag::GOBACK_DISABLED, true),
    (gen_flag::MINMAX_DISABLED, true),
    (gen_flag::NO_TITLE_BAR, true),
    (gen_flag::NO_FILL, false),
    (gen_flag::NO_OUTLINE, true),
    (gen_flag::NO_PAINT, false),
];
/// Init: SetFillColor(128, 128, 128).
pub const FILL_GREY: u8 = 128;
/// Init: SetGutters(16, 16).
pub const GUTTERS: (u8, u8) = (16, 16);
/// Init: the grid's ActLikeAListbox(2, 1, true).
pub const LISTBOX_MODE: (i32, i32, bool) = (2, 1, true);
/// Init: the grid flags are cleared and set, in call order:
/// clear 2, clear 4, set 0x200, set 0x20, clear 0x40, set 0x1000, clear 1.
pub const GRID_FLAG_CALLS: [(u32, bool); 7] =
    [(0x2, false), (0x4, false), (0x200, true), (0x20, true), (0x40, false), (0x1000, true), (0x1, false)];
/// `SetupWindow`: DeleteRows(0, rows, 3) for the rows in use.
pub const DELETE_ROWS_FLAGS: i32 = 3;
/// `SetupWindow`: the starting width of both columns (12) and the width of
/// an empty list's columns (16).
pub const MIN_COLUMN_WIDTH: i32 = 12;
pub const EMPTY_COLUMN_WIDTH: i32 = 16;
/// `SetupWindow`: column widths are the widest text + 2, then + 4.
pub const TEXT_PAD: i32 = 2;
pub const COLUMN_PAD: i32 = 4;
/// `SetupWindow`: at most 9 rows are shown (more than 8 candidates → 9).
pub const MAX_VISIBLE_ROWS: u32 = 9;
/// `SetupWindow`: the grid at (6, 6); the window 14 wider and 12 taller than
/// the grid.
pub const GRID_POSITION: (i32, i32) = (6, 6);
pub const WINDOW_PAD: (i32, i32) = (14, 12);
/// The messages Init registers for (and Shutdown unregisters).
pub const REGISTERED_MESSAGES: [u32; 2] = [msg_type::CANDIDATE_LIST_DATA, msg_type::CANDIDATE_LIST_SELECTION];

// ---------------------------------------------------------------------------
// WinGridInterface, as the candidate list uses it
// ---------------------------------------------------------------------------

/// The slots of WinGridInterface (the primary vtable of WinGrid) the
/// candidate list calls, with their offsets. Return values the candidate
/// list drops are left out.
pub trait WinGridOps {
    fn as_igz_win(&self) -> Option<WinRef>;
    fn set_grid_flag(&self, grid_flags: u32);
    fn clear_grid_flag(&self, grid_flags: u32);
    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>);
    fn set_default_font_color(&self, color: u32, index: i32);
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32);
    fn set_cell_gutters(&self, l: i32, t: i32, r: i32, b: i32);
    fn act_like_a_listbox(&self, a: i32, b: i32, c: bool);
    fn set_selection(&self, column: i32, row: i32);
    fn get_cell_used_range(&self) -> Rect;
    fn set_column_width(&self, column: i32, count: i32, width: i32);
    fn set_default_row_height(&self, height: i32);
    fn delete_rows(&self, start: i32, count: i32, flags: i32);
    fn make_cell_visible(&self, column: i32, row: i32);
    fn set_cell_text_value(&self, column: i32, row: i32, text: &[u8], a: i32, b: bool);
}

/// `new WinGrid(flags)`.
pub type GridCtor = fn(flags: u32) -> Option<Rc<dyn WinGridOps>>;

thread_local! {
    static GRID_CTOR: Cell<Option<GridCtor>> = const { Cell::new(None) };
}

/// Installs `new WinGrid(flags)` (the grid module links it).
pub fn set_grid_ctor(f: Option<GridCtor>) {
    let _ = GRID_CTOR.try_with(|c| c.set(f));
}

fn new_grid(flags: u32) -> Option<Rc<dyn WinGridOps>> {
    let f = GRID_CTOR.try_with(std::cell::Cell::get).ok().flatten()?;
    f(flags)
}

// ---------------------------------------------------------------------------
// The data
// ---------------------------------------------------------------------------

/// The fields of WinIMECandidateList after the WinGen.
pub struct WinIMECandidateListData {
    flags: Cell<u32>,
    /// The six colours (native): the grid's default font colours 0..=5, colour 1 also its fill.
    colors: Cell<[u32; 6]>,
    /// The window with the focus at Init, held with an added reference.
    target: RefCell<Option<WinRef>>,
    /// The grid window.
    grid: RefCell<Option<Rc<dyn WinGridOps>>>,
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The MessageTarget standing for the window with `MS()`.
    message_target: RefCell<Option<Rc<dyn MessageTarget>>>,
}

impl Default for WinIMECandidateListData {
    fn default() -> Self {
        Self::new()
    }
}

impl WinIMECandidateListData {
    /// Constructor: the candidate list fields (flags, colours, target window, grid and font) start zeroed.
    pub fn new() -> Self {
        WinIMECandidateListData {
            flags: Cell::new(0),
            colors: Cell::new([0; 6]),
            target: RefCell::new(None),
            grid: RefCell::new(None),
            font: RefCell::new(None),
            message_target: RefCell::new(None),
        }
    }

    pub fn flags(&self) -> u32 {
        self.flags.get()
    }
    pub fn colors(&self) -> [u32; 6] {
        self.colors.get()
    }
    pub fn target(&self) -> Option<WinRef> {
        self.target.borrow().clone()
    }
    pub fn grid(&self) -> Option<Rc<dyn WinGridOps>> {
        self.grid.borrow().clone()
    }
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }
}

// ---------------------------------------------------------------------------
// WinIMECandidateListInterface
// ---------------------------------------------------------------------------

/// The `WinIMECandidateListInterface` interface, the primary interface of the candidate list window.
/// `as_igz_win` is [`WinGenInterface::as_igz_win`] (the same function in both
/// interfaces), Init, Shutdown and `DoMessage` are [`WinInterface`]'s; the
/// destructors are the two remaining entries.
pub trait WinIMECandidateListInterface: WinGenInterface {
    /// The candidate list's fields.
    fn ime_candidate_list(&self) -> &WinIMECandidateListData;
    /// `self` as the interface (what `base::*` take).
    fn as_ime_candidate_list_dyn(&self) -> &dyn WinIMECandidateListInterface;

    /// Gets the font (a const method).
    fn get_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.ime_candidate_list().font.borrow().clone()
    }
    /// Sets the font.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        base::set_font(self.as_ime_candidate_list_dyn(), font)
    }
    /// Gets the candidate list font colour at an index (a const method).
    fn get_candidate_list_font_color(&self, idx: i32) -> Option<u32> {
        base::get_candidate_list_font_color(self.as_ime_candidate_list_dyn(), idx)
    }
    /// Sets the candidate list font colour at an index.
    fn set_candidate_list_font_color(&self, idx: i32, color: u32) -> bool {
        base::set_candidate_list_font_color(self.as_ime_candidate_list_dyn(), idx, color)
    }
    /// Sets the candidate list flag.
    fn set_candidate_list_flag(&self, f: u32) {
        let flags = self.ime_candidate_list().flags.get();
        if flags & f != 0 {
            return;
        }
        self.set_candidate_list_flags(flags | f);
    }
    /// Sets the candidate list flags.
    fn set_candidate_list_flags(&self, f: u32) {
        base::set_candidate_list_flags(self.as_ime_candidate_list_dyn(), f);
    }
    /// Clears the candidate list flag.
    fn clear_candidate_list_flag(&self, f: u32) {
        let flags = self.ime_candidate_list().flags.get();
        if flags & f == 0 {
            return;
        }
        self.set_candidate_list_flags(flags & !f);
    }
    /// Returns whether the candidate list flag is set.
    fn is_candidate_list_flag_set(&self, f: u32) -> bool {
        self.ime_candidate_list().flags.get() & f != 0
    }
    /// Returns the candidate list flags (`get_candidate_list_flags`).
    fn get_candidate_list_flags(&self) -> u32 {
        self.ime_candidate_list().flags.get()
    }
    /// Stores the candidate data by running the setup routine with it.
    fn set_candidate_list_data(&self, candidate_data: Option<&IMECandidateListData>) {
        self.setup_window(candidate_data);
    }
    /// Stores the selection position from the data by running the setup routine with it.
    fn set_candidate_list_selection_position(&self, candidate_data: Option<&IMECandidateListData>) {
        self.setup_window(candidate_data);
    }
    /// Sets up the window from candidate list data, which may be absent.
    fn setup_window(&self, candidate_data: Option<&IMECandidateListData>) {
        base::setup_window(self.as_ime_candidate_list_dyn(), candidate_data);
    }
}
framework::interface_id!(dyn WinIMECandidateListInterface = crate::controls::ime::IID_IGZWINIMECANDIDATELIST);

/// The WinIMECandidateList implementations (`this` is the most derived
/// object).
pub mod base {
    use super::*;

    /// Returns true for this type's own interface id (`717507219`). Otherwise it defers to the base window's query.
    /// The [`win_interface_ids!`](crate::win_interface_ids) list holds this type's interface ids, for derived types whose query chains to this one.
    pub fn query_interface(iid: u32) -> bool {
        <WinIMECandidateList as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    fn message_target(this: &dyn WinIMECandidateListInterface) -> Option<Rc<dyn MessageTarget>> {
        let d = this.ime_candidate_list();
        if d.message_target.borrow().is_none() {
            let me = this.win().this()?;
            let t: Rc<dyn MessageTarget> = Rc::new(WinMessageTarget { win: Rc::downgrade(&me) });
            *d.message_target.borrow_mut() = Some(t);
        }
        d.message_target.borrow().clone()
    }

    /// Initialises the window: sets its area to 10,10 to 100,100, enables flag `0x1_0000` and sets id 0x0AC57ED7.
    /// The focus window becomes the target, and the window moves to (0, target height + 2) in the target's coordinates, converted into the parent. Otherwise it moves to (32, 32).
    /// Applies thirteen window flags, fill colour (128, 128, 128) and gutters of 16. Runs the base init.
    /// Sets the font to the system font 1754676300 if none has been set.
    /// Sets the six font colours (black, white, black, white, white, black from making fill colours).
    /// Creates a grid (id 105471) with default font, zero gutters, list-box mode, grid flags, a disabled window filled with colour 1, six default font colours, and adds it as a child.
    /// Subscribes to the `CANDIDATE_LIST_DATA` and `CANDIDATE_LIST_SELECTION` notifications. Returns true.
    pub fn init(this: &dyn WinIMECandidateListInterface) -> bool {
        if is_initialized(this.as_win()) {
            return true;
        }
        let a = INITIAL_AREA;
        this.set_area(a.left, a.top, a.right, a.bottom);
        this.set_flag(PRIVATE_BUFFER, true);
        this.set_id(ID_CANDIDATE_LIST_WIN);
        let d = this.ime_candidate_list();
        // `*(this + 0x10)`: the window manager (no check in the original).
        let focus = this.win().wm().and_then(|m| m.get_focus());
        let differs = match (&*d.target.borrow(), &focus) {
            (Some(x), Some(y)) => !Rc::ptr_eq(x, y),
            (None, None) => false,
            _ => true,
        };
        if differs {
            let old = std::mem::replace(&mut *d.target.borrow_mut(), focus);
            drop(old);
        }
        let target = d.target.borrow().clone();
        match target {
            Some(t) => {
                let (mut x, mut y) = (0, t.get_h().wrapping_add(TARGET_GAP));
                // The window's parent.
                let parent = this.win().parent();
                t.window_to_window_coordinates(parent.as_ref(), &mut x, &mut y);
                this.win_move_to(x, y);
            }
            None => this.win_move_to(DEFAULT_POSITION.0, DEFAULT_POSITION.1),
        }
        for (f, on) in WIN_GEN_FLAGS {
            this.set_win_gen_flag(f, on);
        }
        this.set_fill_color_rgb3(FILL_GREY, FILL_GREY, FILL_GREY);
        this.set_gutters2(GUTTERS.0, GUTTERS.1);
        r#gen::base::init(this.as_win_gen_dyn());
        if d.font.borrow().is_none()
            && let Some(wcm) = services::wcm()
        {
            let f = wcm.system_font(FONT_DEFAULT);
            this.set_font(f);
        }
        let mk = |r: u8, g: u8, b: u8| this.make_fill_color(r, g, b);
        this.set_candidate_list_font_color(0, mk(0, 0, 0));
        this.set_candidate_list_font_color(1, mk(255, 255, 255));
        this.set_candidate_list_font_color(2, mk(0, 0, 0));
        this.set_candidate_list_font_color(3, mk(255, 255, 255));
        this.set_candidate_list_font_color(4, mk(255, 255, 255));
        this.set_candidate_list_font_color(5, mk(0, 0, 0));
        if let Some(g) = new_grid(GRID_CTOR_FLAGS) {
            let same = d.grid.borrow().as_ref().is_some_and(|x| std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(&g)));
            if !same {
                let old = (*d.grid.borrow_mut()).replace(g);
                drop(old);
            }
        }
        let grid = d.grid.borrow().clone();
        if let Some(g) = grid {
            g.set_default_font(d.font.borrow().clone());
            g.set_gutters(0, 0, 0, 0);
            g.act_like_a_listbox(LISTBOX_MODE.0, LISTBOX_MODE.1, LISTBOX_MODE.2);
            for (f, on) in GRID_FLAG_CALLS {
                if on {
                    g.set_grid_flag(f);
                } else {
                    g.clear_grid_flag(f);
                }
            }
            if let Some(w) = g.as_igz_win() {
                w.set_flag(ENABLED, false);
            }
            let c = d.colors.get();
            if let Some(w) = g.as_igz_win() {
                w.set_fill_color_native(c[1]);
            }
            for (i, &ci) in c.iter().enumerate() {
                g.set_default_font_color(ci, i.trunc::<i32>());
            }
            if let Some(w) = g.as_igz_win() {
                this.child_add(&w);
            }
        }
        if let (Some(ms), Some(t)) = (services::ms(), message_target(this)) {
            for m in REGISTERED_MESSAGES {
                ms.add_notification(&t, m);
            }
        }
        true
    }

    /// Once initialised: releases capture if held, gives focus back to the target and releases the target, then unsubscribes from the two notifications.
    /// Always returns the base shutdown's result.
    pub fn shutdown(this: &dyn WinIMECandidateListInterface) -> bool {
        if is_initialized(this.as_win()) {
            if am_capturing(this.as_win()) {
                release_capture(this.as_win());
            }
            let d = this.ime_candidate_list();
            let target = d.target.borrow().clone();
            if let Some(t) = target {
                if let Some(wm) = this.win().wm() {
                    wm.set_focus(Some(&t));
                }
                let old = d.target.borrow_mut().take();
                drop(old);
            }
            let t = d.message_target.borrow().clone();
            if let (Some(ms), Some(t)) = (services::ms(), t) {
                for m in REGISTERED_MESSAGES {
                    ms.remove_notification(&t, m);
                }
            }
        }
        r#gen::base::shutdown(this.as_win_gen_dyn())
    }

    /// Characters go to the target's `do_message` (its result is returned) when there is a target. `CANDIDATE_LIST_SELECTION` updates the selection position and `CANDIDATE_LIST_DATA` updates the data.
    /// Other messages go to the underlying window's handler, not the general window's, so window procedures never see them.
    pub fn do_message(this: &dyn WinIMECandidateListInterface, m: &mut Message) -> bool {
        match m.msg_type {
            msg::CHARACTER => {
                let t = this.ime_candidate_list().target.borrow().clone();
                if let Some(t) = t {
                    return t.do_message(m);
                }
            }
            msg_type::CANDIDATE_LIST_SELECTION => {
                let snap = candidate_data_of(m).map(|d| d.borrow().clone());
                this.set_candidate_list_selection_position(snap.as_ref());
            }
            msg_type::CANDIDATE_LIST_DATA => {
                let snap = candidate_data_of(m).map(|d| d.borrow().clone());
                this.set_candidate_list_data(snap.as_ref());
            }
            _ => {}
        }
        win::base::do_message(this.as_win(), m)
    }

    /// Rebuilds the grid from the candidate data. Used rows are cleared and the default row height is the font's character height (0 without a font).
    /// Each candidate gets its number from 1 in column 0 and its text (converted from UTF-16) in column 1. Column widths are the widest string width + 2 (at least 12), then + 4 (16 each when there are no candidates).
    /// With gutter g = row height / 8 (signed) and row count equal to the candidate count (9 when there are more than 8): cell gutters are g, column widths grow by 2g, and the grid is sized (w0 + w1 + 2g, (h + 2g) * rows) at (6, 6). The selection is set and made visible.
    /// The window grows 14 wider and 12 taller. Its area is kept inside the parent: left and top at least 1, right and bottom ending one pixel inside the parent's width and height. `set_area` is applied when it moved right or down of 0, or was shifted (an upward shift always applies).
    /// Invalidates the window and its parents.
    /// Missing inputs are not checked: without data it stops after resetting the grid, without a font metrics are 0, without a grid its calls are skipped, and without a parent no clamp is made.
    pub fn setup_window(this: &dyn WinIMECandidateListInterface, candidate_data: Option<&IMECandidateListData>) {
        let d = this.ime_candidate_list();
        let font = d.font.borrow().clone();
        let grid = d.grid.borrow().clone();
        let h = font.as_ref().map_or(0, |f| f.char_height(&[]));
        if let Some(g) = &grid {
            let used = g.get_cell_used_range();
            let rows = used.bottom.wrapping_sub(used.top);
            if rows != 0 {
                g.delete_rows(0, rows, DELETE_ROWS_FLAGS);
            }
            g.set_default_row_height(h);
        }
        let Some(candidate_data) = candidate_data else { return };
        let width = |s: &[u8]| font.as_ref().map_or(0, |f| f.get_string_width(s));
        let (w0, w1, rows): (i32, i32, u32) = if candidate_data.count == 0 {
            (EMPTY_COLUMN_WIDTH, EMPTY_COLUMN_WIDTH, 0)
        } else {
            let mut m0 = MIN_COLUMN_WIDTH;
            let mut m1 = MIN_COLUMN_WIDTH;
            let mut i: u32 = 0;
            loop {
                let number = format!("{}", i.wrapping_add(1).cast_signed());
                if let Some(g) = &grid {
                    g.set_cell_text_value(0, i.cast_signed(), number.as_bytes(), 1, false);
                }
                let w = width(number.as_bytes()).wrapping_add(TEXT_PAD);
                if m0 < w {
                    m0 = w;
                }
                let units = candidate_data.candidate(i as usize);
                let (_, s) = convert_string_encoding_utf16(&units, units.len().trunc::<u32>());
                if let Some(g) = &grid {
                    g.set_cell_text_value(1, i.cast_signed(), &s, 1, false);
                }
                let w = width(&s).wrapping_add(TEXT_PAD);
                if m1 < w {
                    m1 = w;
                }
                i = i.wrapping_add(1);
                if candidate_data.count <= i {
                    break;
                }
            }
            let rows = if candidate_data.count > 8 { MAX_VISIBLE_ROWS } else { candidate_data.count };
            (m0.wrapping_add(COLUMN_PAD), m1.wrapping_add(COLUMN_PAD), rows)
        };
        let g8 = h / 8;
        let c1 = w1.wrapping_add(g8.wrapping_mul(2));
        let grid_w = c1.wrapping_add(w0);
        let grid_h = h.wrapping_add(g8.wrapping_mul(2)).wrapping_mul(rows.cast_signed());
        if let Some(g) = &grid {
            g.set_cell_gutters(g8, g8, g8, g8);
            g.set_column_width(0, 1, w0.wrapping_add(g8.wrapping_mul(2)));
            g.set_column_width(1, 1, c1);
            if let Some(w) = g.as_igz_win() {
                w.set_size(grid_w, grid_h);
            }
            if let Some(w) = g.as_igz_win() {
                w.win_move_to(GRID_POSITION.0, GRID_POSITION.1);
            }
            g.set_selection(0, candidate_data.selection.cast_signed());
            g.make_cell_visible(0, candidate_data.selection.cast_signed());
        }
        this.set_size(w0.wrapping_add(c1).wrapping_add(WINDOW_PAD.0), grid_h.wrapping_add(WINDOW_PAD.1));
        // The window's parent pointer.
        if let Some(p) = this.win().parent() {
            let pw = p.get_w();
            let ph = p.get_h();
            let a = this.get_area();
            let (mut l, mut t, mut r, mut b) = (a.left, a.top, a.right, a.bottom);
            let mut moved = l <= 0;
            if l <= 0 {
                l = 1;
            }
            let t_moved = t <= 0;
            if t <= 0 {
                t = 1;
            }
            if r >= pw {
                let k = !r.wrapping_sub(pw);
                l = l.wrapping_add(k);
                r = r.wrapping_add(k);
                moved = true;
            } else {
                moved |= t_moved;
            }
            if b >= ph {
                let k = !b.wrapping_sub(ph);
                t = t.wrapping_add(k);
                b = b.wrapping_add(k);
                this.set_area(l, t, r, b);
            } else if moved {
                this.set_area(l, t, r, b);
            }
        }
        this.invalidate_self_and_parents();
    }

    /// Replaces the font when it differs (the grid keeps its own font). Returns whether the window is initialised.
    pub fn set_font(this: &dyn WinIMECandidateListInterface, font: Option<Rc<dyn FontInterface>>) -> bool {
        let d = this.ime_candidate_list();
        let same = match (&*d.font.borrow(), &font) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = std::mem::replace(&mut *d.font.borrow_mut(), font);
            drop(old);
        }
        is_initialized(this.as_win())
    }

    /// Returns the font colour at `idx` for indices up to 5.
    pub fn get_candidate_list_font_color(this: &dyn WinIMECandidateListInterface, idx: i32) -> Option<u32> {
        if idx > 5 {
            return None;
        }
        // Index -1 yields the flags word. Other negative indices are not mapped here and read as 0.
        if idx == -1 {
            return Some(this.ime_candidate_list().flags.get());
        }
        if idx < 0 {
            return Some(0);
        }
        Some(this.ime_candidate_list().colors.get()[idx.wrap::<usize>()])
    }

    /// Sets the font colour at indices 0 to 5 and returns true. Other indices return false.
    /// Negative indices return true without writing anything.
    pub fn set_candidate_list_font_color(this: &dyn WinIMECandidateListInterface, idx: i32, color: u32) -> bool {
        if idx > 5 {
            return false;
        }
        if idx >= 0 {
            let d = this.ime_candidate_list();
            let mut c = d.colors.get();
            c[idx.wrap::<usize>()] = color;
            d.colors.set(c);
        } else if idx == -1 {
            // The flags word is the entry just before the colours.
            this.ime_candidate_list().flags.set(color);
        }
        true
    }

    /// Stores the flags when they change, then calls `get_init_flag` and discards its result.
    pub fn set_candidate_list_flags(this: &dyn WinIMECandidateListInterface, f: u32) {
        let d = this.ime_candidate_list();
        if d.flags.get() == f {
            return;
        }
        d.flags.set(f);
        let _ = is_initialized(this.as_win());
    }
}

// ---------------------------------------------------------------------------
// The concrete class
// ---------------------------------------------------------------------------

/// WinIMECandidateList (CLSID 717508979).
pub struct WinIMECandidateList {
    pub r#gen: WinGen,
    pub ime: WinIMECandidateListData,
}

impl WinIMECandidateList {
    /// Builds the general window base first, then the candidate list's own fields.
    pub fn new_data() -> WinIMECandidateList {
        WinIMECandidateList { r#gen: WinGen::new_data(), ime: WinIMECandidateListData::new() }
    }

    /// `new WinIMECandidateList()`.
    pub fn new() -> Rc<WinIMECandidateList> {
        win::finish_new(Self::new_data())
    }
}

impl WinInterface for WinIMECandidateList {
    // Interfaces in query order: this type's own first, then the base window's.
    crate::win_interface_ids! { WinIMECandidateList { dyn WinIMECandidateListInterface, dyn crate::controls::r#gen::WinGenInterface } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn crate::controls::r#gen::WinGenInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::IMECandidateList(self))
    }
    crate::impl_win_plumbing!(r#gen.win);

    /// The WinIMECandidateListInterface subobject the interface lookup (717507219) hands out.
    fn ime_candidate_list_face(&self) -> Option<&dyn WinIMECandidateListInterface> {
        Some(self)
    }
    fn do_message(&self, m: &mut Message) -> bool {
        base::do_message(self, m)
    }
    fn init(&self) -> bool {
        base::init(self)
    }
    fn shutdown(&self) -> bool {
        base::shutdown(self)
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        r#gen::base::set_area(self, l, t, r, b);
    }
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        r#gen::base::is_point_in_window_screen_coordinates(self, x, y)
    }
    fn set_caption(&self, caption: &str) {
        r#gen::base::set_caption(self, caption);
    }
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        r#gen::base::set_cursor(self, cursor, update)
    }
    fn on_paint(&self) -> bool {
        r#gen::base::on_paint(self)
    }
    fn is_point_in_window_window_coordinates(&self, x: i32, y: i32) -> bool {
        r#gen::base::is_point_in_window_window_coordinates(self, x, y)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        r#gen::base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        r#gen::base::on_key_up(self, key, flags)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        r#gen::base::on_mouse_down_l(self, x, y, flags)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        r#gen::base::on_mouse_up_l(self, x, y, flags)
    }
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        r#gen::base::on_mouse_move(self, x, y, flags)
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        r#gen::base::on_command(self, code, p)
    }
}

impl WinGenInterface for WinIMECandidateList {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

impl WinIMECandidateListInterface for WinIMECandidateList {
    fn ime_candidate_list(&self) -> &WinIMECandidateListData {
        &self.ime
    }
    fn as_ime_candidate_list_dyn(&self) -> &dyn WinIMECandidateListInterface {
        self
    }
}

impl Drop for WinIMECandidateList {
    /// Releases the font, the grid and the target window, then drops the embedded base window.
    fn drop(&mut self) {
        let f = self.ime.font.borrow_mut().take();
        drop(f);
        let g = self.ime.grid.borrow_mut().take();
        drop(g);
        let t = self.ime.target.borrow_mut().take();
        drop(t);
    }
}

/// The candidate-list interface of a window: the stock candidate list or a class derived
/// from it ([`WinInterface::ime_candidate_list_face`]).
pub fn as_ime_candidate_list(w: &dyn WinInterface) -> Option<&dyn WinIMECandidateListInterface> {
    w.ime_candidate_list_face()
}

/// The stock candidate-list control behind a window.
pub fn as_candidate_list(w: &dyn WinInterface) -> Option<&WinIMECandidateList> {
    crate::win_class_as!(w, IMECandidateList)
}
