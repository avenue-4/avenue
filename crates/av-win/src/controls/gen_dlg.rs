//! Dialog frame: a window with a bitmap edge, a bitmap or solid fill, a caption strip, mouse dragging, a command callback, and Add* helpers that create controls inside it. Its interface is `WinGenDlgInterface` (IID 553573030). It is not registered with the COM director.
//! Derived dialogs such as the cheat code entry dialog build on it: the behaviour lives in [`base`] (`this: &dyn WinGenDlgInterface`), and derived classes call [`register_derived`].
//! Controls from other modules are created through [`set_ctor`], which classes built identically by a class factory use by default. Their methods are reached through one-method traits found by the control's IID and a caster the owning module registers.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use crate::com;
use crate::controls::btn::NOTIFY_ACTIVATED;
use crate::controls::text;
use crate::draw::{BufferInterface, FontInterface};
use crate::draw_support;
use crate::flags::*;
use crate::ids;
use crate::message::msg;
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// The interface lookup: IIDs 1 and 553573030 return this interface; anything else defers to the base window.
pub const IID_IGZWINGENDLG: u32 = 0x20FE_DAA6;

/// Background style of the dialog (`tWindowBackgroundStyle`).
pub mod style {
    /// `DrawBltEdge` of the background with `DIALOG_EDGE_RECT` tiles, a
    /// private buffer, the default border widths and the caption strip.
    pub const EDGE: u32 = 0;
    /// Blt of the background into the window.
    pub const BITMAP: u32 = 1;
    /// A fill with the fill colour (no background needed).
    pub const FILL: u32 = 2;
}

/// Init: `WCM()->SystemBMP(-929677613)` (0xC8963ED3), the background of
/// style EDGE when none is set.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const BMP_DIALOG: i32 = 0xC896_3ED3u32 as i32;
/// Init: SystemFont(1754676300) (0x68963C4C), the font of the controls.
pub const FONT_CONTROLS: i32 = 1754676300;
/// Init: SystemFont(680934512) (0x28963C70), the caption font.
pub const FONT_CAPTION: i32 = 680934512;
/// The Add* helpers: DefaultColor(1754677103) (0x68963F6F), the fill of
/// list boxes, combos, line inputs, texts and text edits.
pub const COLOR_CONTROL_FILL: i32 = 1754677103;
/// Default border widths: left 6, top 23, right 6, bottom 8.
pub const DEFAULT_BORDER_WIDTHS: Rect = Rect { left: 6, top: 23, right: 6, bottom: 8 };
/// The 24x24 tile used when drawing the dialog edge.
pub const DIALOG_EDGE_RECT: Rect = Rect { left: 0, top: 0, right: 24, bottom: 24 };
/// `Paint`: the caption strip is 23 pixels high.
pub const CAPTION_HEIGHT: i32 = 23;
/// `Paint`: the colour and flags arguments of `DrawTextParagraph`.
pub const FONT_OWN_COLOR: u32 = 0x0800_0000;
/// `AddTextEdit`: `new WinTextEdit(0x11FF)`.
pub const TEXT_EDIT_STYLE: u32 = 0x11FF;
/// `OnMouseDownL` / Up / Move: the window flag `GenDlg` sets while dragged
/// (`flags::FLAG_0X400`).
pub const DRAGGING: u32 = FLAG_0X400;

/// SetCommandCallback(void (*)(unsigned code, unsigned param, void* ctx),
/// void* ctx): called by `OnCommand`. The closure holds what the original passes as `ctx`.
pub type CommandCallback = Rc<dyn Fn(u32, u32)>;

/// The low 32 bits of the control's address: what the Add* helpers give
/// `SetID` (`(long)ptr` truncated to the int argument). On the 64-bit Mac
/// this never matches the window pointer `OnCommand` expects.
fn address_id(w: &WinRef) -> u32 {
    (Rc::as_ptr(w).cast::<()>() as usize).trunc::<u32>()
}

// ---------------------------------------------------------------------------
// Constructions and slots of classes outside this module
// ---------------------------------------------------------------------------

/// The `new cXxx(arg)` constructions of the Add* helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ctor {
    /// `AddListBox`: `new WinListBox(false)` (arg 0).
    ListBox,
    /// `AddCombo`: `new WinCombo(editable)` (arg 0 / 1).
    Combo,
    /// `AddTextEdit`: `new WinTextEdit(0x11FF)`.
    TextEdit,
    /// `AddLineGraph`: `new WinLineGraph()`.
    LineGraph,
    /// `AddBarGraph`: `new WinBarGraph()`.
    BarGraph,
    /// `AddScatterGraph`: `new WinScatterGraph()`.
    ScatterGraph,
}

/// A construction: the ctor argument → the new window.
pub type CtorFn = fn(arg: u32) -> Option<WinRef>;

thread_local! {
    static CTORS: RefCell<Vec<(Ctor, CtorFn)>> = const { RefCell::new(Vec::new()) };
}

/// Installs the construction of a class (its module calls this).
pub fn set_ctor(kind: Ctor, f: CtorFn) {
    let _ = CTORS.try_with(|c| {
        let mut c = c.borrow_mut();
        c.retain(|(k, _)| *k != kind);
        c.push((kind, f));
    });
}

/// `new cXxx(arg)`: the installed construction, else the COM class that
/// builds the same object (WinCOMDirector: `CreateWinListBox` = `new
/// WinListBox(0)`, `CreateWinTextEdit` = `new WinTextEdit(4607)`,
/// `CreateWinCombo` = `new WinCombo(1)`), else nothing.
pub fn construct(kind: Ctor, style: u32) -> Option<WinRef> {
    let f = CTORS.try_with(|c| c.borrow().iter().find(|(k, _)| *k == kind).map(|(_, f)| *f)).ok().flatten();
    if let Some(f) = f {
        return f(style);
    }
    match (kind, style) {
        (Ctor::ListBox, 0) => com::create_window(ids::CLSID_GZWIN_LIST_BOX),
        (Ctor::TextEdit, TEXT_EDIT_STYLE) => com::create_window(ids::CLSID_GZWIN_TEXT_EDIT),
        (Ctor::Combo, 1) => com::create_window(ids::CLSID_GZWIN_COMBO),
        _ => None,
    }
}

/// The set-font call (`set_font`) that the Add* helpers make on the controls they create:
/// list boxes, combo boxes, text edits and line inputs.
pub trait ControlSetFont {
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>);
}

/// Sets the text of a text edit control from a byte buffer and a notify flag
/// (`set_text_bytes`).
pub trait TextEditSetTextBytes {
    fn set_text_bytes(&self, text: &[u8], notify: bool);
}

/// Sets the font of a control that has one of its own ([`WinInterface::set_font_face`]): list box,
/// combo, line input, text edit. Other windows are left alone.
fn set_font_of(w: &WinRef, font: Option<Rc<dyn FontInterface>>) {
    if let Some(t) = w.set_font_face() {
        t.set_font(font);
    }
}

/// Sets the text of a text edit from raw bytes ([`WinInterface::text_edit_set_text_bytes_face`]); any
/// other window is left alone.
fn set_text_of(w: &WinRef, text: &[u8], notify: bool) {
    if let Some(t) = w.text_edit_set_text_bytes_face() {
        t.set_text_bytes(text, notify);
    }
}

// ---------------------------------------------------------------------------
// WinGenDlg
// ---------------------------------------------------------------------------

/// The WinGenDlg object.
pub struct WinGenDlg {
    pub win: Window,
    /// The font the controls use; the field holds a shared reference to it.
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The font used for captions.
    caption_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The buffer used as the background.
    background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The widths of the border as left, top, right, bottom; set by Init for
    /// style EDGE, uninitialised otherwise (0 here)
    border_widths: Cell<Rect>,
    /// The command callback and its context.
    callback: RefCell<Option<CommandCallback>>,
    /// Kind of background, stored as a u32.
    style: Cell<u32>,
}

impl WinGenDlg {
    /// Constructs the dialog for the given background style without the registration step, for derived classes.
    pub fn new_data(style: u32) -> WinGenDlg {
        WinGenDlg {
            win: Window::new(),
            font: RefCell::new(None),
            caption_font: RefCell::new(None),
            background: RefCell::new(None),
            border_widths: Cell::new(Rect::new(0, 0, 0, 0)),
            callback: RefCell::new(None),
            style: Cell::new(style),
        }
    }

    /// `new WinGenDlg(style)`.
    pub fn new(style: u32) -> Rc<WinGenDlg> {
        win::finish_new(Self::new_data(style))
    }

    /// The font.
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }
    /// The caption font.
    pub fn caption_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.caption_font.borrow().clone()
    }
    /// The background.
    pub fn background(&self) -> Option<Rc<dyn BufferInterface>> {
        self.background.borrow().clone()
    }
}

/// WinGenDlgInterface. Offsets are those of the interface, the main-vtable slot
/// second. The Add* helpers return the window they made (the original
/// returns the control's interface or object pointer).
pub trait WinGenDlgInterface: WinInterface {
    /// The WinGenDlg data.
    fn gen_dlg(&self) -> &WinGenDlg;
    /// `self` as the interface.
    fn as_gen_dlg_dyn(&self) -> &dyn WinGenDlgInterface;

    /// Sets the background buffer, via `base::set_background`.
    fn set_background(&self, b: Option<Rc<dyn BufferInterface>>) -> bool {
        base::set_background(self.as_gen_dlg_dyn(), b)
    }
    /// Adds a list box at the given rectangle (`add_list_box`).
    fn add_list_box(&self, r: &Rect) -> Option<WinRef> {
        base::add_list_box(self.as_gen_dlg_dyn(), r)
    }
    /// Adds a bitmap at the given rectangle, showing the image buffer (`add_bmp`).
    fn add_bmp(&self, r: &Rect, image: Option<Rc<dyn BufferInterface>>) -> Option<WinRef> {
        base::add_bmp(self.as_gen_dlg_dyn(), r, image)
    }
    /// Adds a button at the given rectangle with the given caption (`add_btn`).
    fn add_btn(&self, r: &Rect, caption: &str) -> Option<WinRef> {
        base::add_btn(self.as_gen_dlg_dyn(), r, caption)
    }
    /// Adds a combo box at the given rectangle, editable or not (`add_combo`).
    fn add_combo(&self, r: &Rect, editable: bool) -> Option<WinRef> {
        base::add_combo(self.as_gen_dlg_dyn(), r, editable)
    }
    /// Adds a line input at the given rectangle (`add_line_input`).
    fn add_line_input(&self, r: &Rect) -> Option<WinRef> {
        base::add_line_input(self.as_gen_dlg_dyn(), r)
    }
    /// Adds a slider at the given rectangle with four integer parameters (`add_slider`).
    fn add_slider(&self, r: &Rect, a: i32, b: i32, c: i32, d: i32) -> Option<WinRef> {
        base::add_slider(self.as_gen_dlg_dyn(), r, a, b, c, d)
    }
    /// Adds a scrollbar at the given rectangle with four integer parameters (`scrollbar`).
    fn scrollbar(&self, r: &Rect, a: i32, b: i32, c: i32, d: i32) -> Option<WinRef> {
        base::scrollbar(self.as_gen_dlg_dyn(), r, a, b, c, d)
    }
    /// Adds a spinner at the given rectangle with three integer parameters (`add_spinner`).
    fn add_spinner(&self, r: &Rect, a: i32, b: i32, c: i32) -> Option<WinRef> {
        base::add_spinner(self.as_gen_dlg_dyn(), r, a, b, c)
    }
    /// Adds a text control at the given rectangle with the given caption, alignment and
    /// transparency (`add_text`).
    fn add_text(&self, r: &Rect, caption: &str, align: u32, transparent: bool) -> Option<WinRef> {
        base::add_text(self.as_gen_dlg_dyn(), r, caption, align, transparent)
    }
    /// Adds a text edit control at the given rectangle with the given caption (`add_text_edit`).
    fn add_text_edit(&self, r: &Rect, caption: &str) -> Option<WinRef> {
        base::add_text_edit(self.as_gen_dlg_dyn(), r, caption)
    }
    /// Adds a check box at the given rectangle with the given caption (`add_check`).
    fn add_check(&self, r: &Rect, caption: &str) -> Option<WinRef> {
        base::add_check(self.as_gen_dlg_dyn(), r, caption)
    }
    /// Adds an option group at the given rectangle with the given caption (`add_option_group`).
    fn add_option_group(&self, r: &Rect, caption: &str) -> Option<WinRef> {
        base::add_option_group(self.as_gen_dlg_dyn(), r, caption)
    }
    /// Adds a line graph at the given rectangle (`add_line_graph`).
    fn add_line_graph(&self, r: &Rect) -> Option<WinRef> {
        base::add_graph(self.as_gen_dlg_dyn(), Ctor::LineGraph, r)
    }
    /// Adds a bar graph at the given rectangle (`add_bar_graph`).
    fn add_bar_graph(&self, r: &Rect) -> Option<WinRef> {
        base::add_graph(self.as_gen_dlg_dyn(), Ctor::BarGraph, r)
    }
    /// Adds a scatter graph at the given rectangle (`add_scatter_graph`).
    fn add_scatter_graph(&self, r: &Rect) -> Option<WinRef> {
        base::add_graph(self.as_gen_dlg_dyn(), Ctor::ScatterGraph, r)
    }
    /// Returns the 16 bytes of border widths held in `border_widths`.
    fn get_border_widths(&self) -> Rect {
        self.gen_dlg().border_widths.get()
    }
    /// Returns the style held in `style`.
    fn get_style(&self) -> u32 {
        self.gen_dlg().style.get()
    }
    /// Stores the command callback and its context; together they form the closure.
    fn set_command_callback(&self, f: Option<CommandCallback>) {
        *self.gen_dlg().callback.borrow_mut() = f;
    }
}
framework::interface_id!(dyn WinGenDlgInterface = IID_IGZWINGENDLG);

/// The WinGenDlg implementations (`this` is the most derived object).
pub mod base {
    use super::*;

    /// The interface lookup: IIDs 1 and 553573030 give this interface; anything else falls through to the base.
    /// The IID table of the class's [`win_interface_ids!`](crate::win_interface_ids) list, for derived classes whose interface chains to this one.
    pub fn query_interface(iid: u32) -> bool {
        <WinGenDlg as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    /// Initialises the dialog; returns true without a WCM.
    /// For EDGE style without a background, uses SystemBMP(-929677613) and PrivateBuffer(true); sets the default border widths.
    /// No background and not FILL style: false.
    /// Loads the fonts from SystemFont(1754676300) and SystemFont(680934512) when unset.
    /// Returns the base window's init result.
    pub fn init(this: &dyn WinGenDlgInterface) -> bool {
        let d = this.gen_dlg();
        if this.get_flag(INITIALIZED) {
            return true;
        }
        let Some(wcm) = services::wcm() else { return true };
        if d.style.get() == style::EDGE {
            if d.background.borrow().is_none() {
                *d.background.borrow_mut() = wcm.system_bmp(BMP_DIALOG);
                this.private_buffer(true);
            }
            d.border_widths.set(DEFAULT_BORDER_WIDTHS);
        }
        if d.background.borrow().is_none() && d.style.get() != style::FILL {
            return false;
        }
        if d.font.borrow().is_none() {
            *d.font.borrow_mut() = wcm.system_font(FONT_CONTROLS);
        }
        if d.caption_font.borrow().is_none() {
            *d.caption_font.borrow_mut() = wcm.system_font(FONT_CAPTION);
        }
        win::base::init(this.as_win())
    }

    /// Clears flag 1. EDGE style drops the private buffer; releases the background and fonts; returns the base window's shutdown result.
    /// Does not check whether it was initialised.
    pub fn shutdown(this: &dyn WinGenDlgInterface) -> bool {
        let d = this.gen_dlg();
        this.set_flag(VISIBLE, false);
        if d.style.get() == style::EDGE {
            this.private_buffer(false);
        }
        let b = d.background.borrow_mut().take();
        drop(b);
        let f = d.font.borrow_mut().take();
        drop(f);
        let f = d.caption_font.borrow_mut().take();
        drop(f);
        win::base::shutdown(this.as_win())
    }

    /// Only in Avenue (live play): [`on_paint`] is pure. Hashes everything it reads: the style, the fill colour,
    /// the background bitmap, the caption and the caption font (and the controls' font and border widths, kept
    /// with them).
    pub fn paint_state(this: &dyn WinGenDlgInterface, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        let d = this.gen_dlg();
        d.style.get().hash(h);
        paint_hash::rect(&d.border_widths.get(), h);
        paint_hash::buffer(d.background.borrow().as_ref(), h);
        paint_hash::font(d.caption_font.borrow().as_ref(), h);
        paint_hash::font(d.font.borrow().as_ref(), h);
        this.get_fill_color_rgb().hash(h);
        this.win().caption_string().hash(h);
        true
    }

    /// Paints by style: FILL sets the fill colour and fills the area to draw to; EDGE draws the edge with DrawBltEdge(background, `DIALOG_EDGE_RECT`, area, true); BITMAP blits the background into the area; other styles return true.
    /// EDGE style with a caption: draws the caption centred in (0, (23 - char height) / 2, w, 23) with the caption font's `DrawTextParagraph`, colour 0x8000000, and returns its result. Otherwise true.
    pub fn on_paint(this: &dyn WinGenDlgInterface) -> bool {
        let d = this.gen_dlg();
        let dc = this.win().draw_context_ref();
        let area = this.win().area_to_draw_to();
        match d.style.get() {
            style::FILL => {
                if let Some(dc) = dc.as_ref() {
                    dc.set_color(this.get_fill_color_rgb());
                    dc.fill(&area);
                }
            }
            style::EDGE => {
                let bg = d.background.borrow().clone();
                if let (Some(dc), Some(bg)) = (dc.as_ref(), bg) {
                    draw_support::draw_blt_edge(dc.as_ref(), &bg, &DIALOG_EDGE_RECT, &area, true);
                }
            }
            style::BITMAP => {
                let bg = d.background.borrow().clone();
                if let (Some(dc), Some(bg)) = (dc.as_ref(), bg) {
                    let src = bg.get_buffer_area();
                    dc.blt(&bg, &src, &area);
                }
            }
            _ => return true,
        }
        if d.style.get() != style::EDGE {
            return true;
        }
        let caption = this.get_caption();
        if caption.is_empty() {
            return true;
        }
        // The binary uses the caption font without checking it.
        let font = d.caption_font.borrow().clone();
        let Some(font) = font else { return true };
        let ch = font.char_height(&[]);
        let top = (CAPTION_HEIGHT - ch) / 2;
        let r = Rect::new(0, top, this.get_w(), CAPTION_HEIGHT);
        // The caption's own buffer (`GetCaption()->Data()`) is passed to DrawTextParagraph, which rewrites the copyright notice in place.
        let target = this.win().buffer_to_draw_to_ref();
        let mut bytes = caption.clone().into_bytes();
        let drawn = font.draw_text_paragraph_in_place(
            target.as_ref(),
            &r,
            &mut bytes,
            1,
            FONT_OWN_COLOR,
            FONT_OWN_COLOR,
            None,
            None,
        );
        if bytes != caption.as_bytes()
            && let Ok(s) = String::from_utf8(bytes)
        {
            win::base::set_caption(this.as_win(), &s);
        }
        // Called with the buffer even when it is null; its result is the paint result.
        drawn
    }

    /// A button activation reads its parameter as a window pointer: if it is not a child, returns false; a child with ID 0 posts a close message (EndModal(this, 0)) and returns false; otherwise the callback is called with the button-activation code, p and ctx.
    /// Other codes: the callback is called with (code, p, ctx). Always returns false.
    /// Buttons post their ID rather than a pointer, so on macOS only direct calls with a window reach the callback here.
    pub fn on_command(this: &dyn WinGenDlgInterface, code: u32, p: u64) -> bool {
        let d = this.gen_dlg();
        if code == NOTIFY_ACTIVATED {
            let child = win::from_handle(p).filter(|c| this.child_exists(c));
            let Some(c) = child else { return false };
            if c.get_id() == 0 {
                if let Some(m) = this.win().wm() {
                    m.win_msg_post(msg::END_MODAL, this.win().handle(), 0);
                }
                return false;
            }
        }
        let cb = d.callback.borrow().clone();
        if let Some(cb) = cb {
            cb(code, p.trunc::<u32>());
        }
        false
    }

    /// Mouse down records the offset of the pointer. If MOVEABLE, sets the DRAGGING flag and captures the mouse. Returns true.
    pub fn on_mouse_down_l(this: &dyn WinGenDlgInterface, x: i32, y: i32, _flags: u32) -> bool {
        this.win().set_mouse_down_offset(x, y);
        if this.get_flag(MOVEABLE) {
            this.set_flag(DRAGGING, true);
        }
        if let (Some(m), Some(me)) = (this.win().wm(), this.win().this()) {
            m.set_capture(Some(&me));
        }
        true
    }

    /// Mouse up clears DRAGGING and releases mouse capture. Returns true.
    pub fn on_mouse_up_l(this: &dyn WinGenDlgInterface, _x: i32, _y: i32, _flags: u32) -> bool {
        if this.get_flag(DRAGGING) {
            this.set_flag(DRAGGING, false);
        }
        if let (Some(m), Some(me)) = (this.win().wm(), this.win().this()) {
            m.release_capture(Some(&me));
        }
        true
    }

    /// Mouse move: if MOVEABLE, moves the window by the pointer's movement from the down offset while DRAGGING; returns true.
    /// Otherwise converts the point to the parent's coordinates and sends it to the parent as message 13 (x, y, flags). Flags are passed as the third parameter, not shifted into the high half as mouse messages carry them; returns the parent's result.
    pub fn on_mouse_move(this: &dyn WinGenDlgInterface, x: i32, y: i32, flags: u32) -> bool {
        if this.get_flag(MOVEABLE) {
            if this.get_flag(DRAGGING) {
                let (ox, oy) = this.win().mouse_down_offset();
                this.win_offset(x.wrapping_sub(ox), y.wrapping_sub(oy));
            }
            return true;
        }
        let (mut px, mut py) = (x, y);
        let parent = this.get_parent_win();
        this.window_to_window_coordinates(parent.as_ref(), &mut px, &mut py);
        match this.get_parent_win() {
            Some(p) => this.send_msg5(
                &p,
                msg::MOUSE_MOVE,
                i64::from(px).cast_unsigned(),
                i64::from(py).cast_unsigned(),
                u64::from(flags),
            ),
            None => false,
        }
    }

    /// Releases the old background and stores the new one, taking a reference to it without a null check. Returns true.
    pub fn set_background(this: &dyn WinGenDlgInterface, b: Option<Rc<dyn BufferInterface>>) -> bool {
        let old = std::mem::replace(&mut *this.gen_dlg().background.borrow_mut(), b);
        drop(old);
        true
    }

    fn control_fill() -> u32 {
        // WCM() is called without a null check in AddListBox / AddCombo
        // / AddLineInput.
        services::wcm().map_or(0, |w| w.default_color(COLOR_CONTROL_FILL))
    }

    /// `ChildAdd`, else windowManager->DestroyWindow and nothing.
    fn add_or_destroy(this: &dyn WinGenDlgInterface, w: WinRef) -> Option<WinRef> {
        if this.child_add(&w) {
            return Some(w);
        }
        if let Some(m) = this.win().wm() {
            m.destroy_window(&w);
        }
        None
    }

    /// Creates a list box with `false`, sets its ID to its own address, its area and the dialog's font, fill colour DefaultColor(1754677103), and adds it as a child (result ignored).
    pub fn add_list_box(this: &dyn WinGenDlgInterface, r: &Rect) -> Option<WinRef> {
        let w = construct(Ctor::ListBox, 0)?;
        w.set_id(address_id(&w));
        w.set_area(r.left, r.top, r.right, r.bottom);
        let font = this.gen_dlg().font.borrow().clone();
        set_font_of(&w, font);
        w.set_fill_color_native(control_fill());
        this.child_add(&w);
        Some(w)
    }

    /// Creates a BMP window through the WCM from the image (not as a copy); sets its ID to its own address and its area; adds it as a child, otherwise destroys it and returns nothing.
    pub fn add_bmp(this: &dyn WinGenDlgInterface, r: &Rect, image: Option<Rc<dyn BufferInterface>>) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_win_bmp(0, image, false)?;
        w.set_id(address_id(&w));
        w.set_area(r.left, r.top, r.right, r.bottom);
        add_or_destroy(this, w)
    }

    /// Creates a button through the WCM with the caption; sets its ID to its own address and its area; adds it as a child, otherwise destroys it and returns nothing.
    pub fn add_btn(this: &dyn WinGenDlgInterface, r: &Rect, caption: &str) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_button(0, caption, None, None, 0)?;
        w.set_id(address_id(&w));
        w.set_area(r.left, r.top, r.right, r.bottom);
        add_or_destroy(this, w)
    }

    /// Creates a combo box with the given editable flag; sets its ID to its own address, the dialog's font, its area and fill colour DefaultColor(1754677103); adds it as a child (result ignored).
    pub fn add_combo(this: &dyn WinGenDlgInterface, r: &Rect, editable: bool) -> Option<WinRef> {
        let w = construct(Ctor::Combo, u32::from(editable))?;
        w.set_id(address_id(&w));
        let font = this.gen_dlg().font.borrow().clone();
        set_font_of(&w, font);
        w.set_area(r.left, r.top, r.right, r.bottom);
        w.set_fill_color_native(control_fill());
        this.child_add(&w);
        Some(w)
    }

    /// Creates a line input through the WCM with true; sets its font to the dialog's font and fill colour DefaultColor(1754677103); sets its ID to its own address and its area; adds it as a child, otherwise destroys it and returns nothing.
    pub fn add_line_input(this: &dyn WinGenDlgInterface, r: &Rect) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_line_input(0, true)?;
        let font = this.gen_dlg().font.borrow().clone();
        set_font_of(&w, font);
        w.set_fill_color_native(control_fill());
        w.set_id(address_id(&w));
        w.set_area(r.left, r.top, r.right, r.bottom);
        add_or_destroy(this, w)
    }

    /// Creates a slider through the WCM with arguments (0, d, a, b, c); sets its area and ID to its own address; adds it as a child, otherwise destroys it and returns nothing.
    pub fn add_slider(this: &dyn WinGenDlgInterface, r: &Rect, a: i32, b: i32, c: i32, d: i32) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_slider(0, d, a, b, c)?;
        w.set_area(r.left, r.top, r.right, r.bottom);
        w.set_id(address_id(&w));
        add_or_destroy(this, w)
    }

    /// Creates a scrollbar through the WCM with arguments (0, d, a, b, c); sets its area and ID to its own address; adds it as a child, otherwise destroys it and returns nothing.
    pub fn scrollbar(this: &dyn WinGenDlgInterface, r: &Rect, a: i32, b: i32, c: i32, d: i32) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_scrollbar(0, d, a, b, c)?;
        w.set_area(r.left, r.top, r.right, r.bottom);
        w.set_id(address_id(&w));
        add_or_destroy(this, w)
    }

    /// Creates a spinner through the WCM with arguments (0, 2, a, b, 1, c), without checking the WCM for null; sets its area and ID to its own address; adds it as a child (result ignored).
    pub fn add_spinner(this: &dyn WinGenDlgInterface, r: &Rect, a: i32, b: i32, c: i32) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_spinner(0, 2, a, b, 1, c)?;
        w.set_area(r.left, r.top, r.right, r.bottom);
        w.set_id(address_id(&w));
        this.child_add(&w);
        Some(w)
    }

    /// Does nothing without a WCM. Otherwise creates a label with the caption; sets its area, font, alignment, text flag 1 (true), background opaque unless transparent, and fill colour DefaultColor(1754677103).
    /// Adds it as a child, then sends it to the back (flag 0x800 is set around that call). If adding fails, destroys it and returns nothing.
    pub fn add_text(
        this: &dyn WinGenDlgInterface,
        r: &Rect,
        caption: &str,
        align: u32,
        transparent: bool,
    ) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_label(0, caption)?;
        let t = text::query_text(&*w)?;
        w.set_area(r.left, r.top, r.right, r.bottom);
        let font = this.gen_dlg().font.borrow().clone();
        t.set_font(font);
        t.set_alignment(align);
        t.set_win_text_flag(text::text_flag::NOTIFY_PARENT, true);
        t.set_background_opaque(!transparent);
        w.set_fill_color_native(wcm.default_color(COLOR_CONTROL_FILL));
        if !this.child_add(&w) {
            if let Some(m) = this.win().wm() {
                m.destroy_window(&w);
            }
            return None;
        }
        w.set_flag(SORTABLE, true);
        this.child_to_back(&w);
        w.set_flag(SORTABLE, false);
        Some(w)
    }

    /// Creates a text edit with flags 0x11FF; sets its area, caption and the dialog's font.
    /// When a WCM is present, sets its fill colour and its text to the caption bytes with the flag false.
    /// Adds it as a child (result ignored).
    pub fn add_text_edit(this: &dyn WinGenDlgInterface, r: &Rect, caption: &str) -> Option<WinRef> {
        let wcm = services::wcm();
        let w = construct(Ctor::TextEdit, TEXT_EDIT_STYLE)?;
        w.set_area(r.left, r.top, r.right, r.bottom);
        w.set_caption(caption);
        let font = this.gen_dlg().font.borrow().clone();
        set_font_of(&w, font);
        if let Some(wcm) = wcm {
            w.set_fill_color_native(wcm.default_color(COLOR_CONTROL_FILL));
        }
        set_text_of(&w, caption.as_bytes(), false);
        this.child_add(&w);
        Some(w)
    }

    /// Does nothing without a WCM. Otherwise creates a button of style 4 (radio/check) with the caption; sets its area; adds it as a child, otherwise destroys it and returns nothing.
    pub fn add_check(this: &dyn WinGenDlgInterface, r: &Rect, caption: &str) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_button_style(4, 0, caption, None, None, 0)?;
        w.set_area(r.left, r.top, r.right, r.bottom);
        add_or_destroy(this, w)
    }

    /// Does nothing without a WCM. Otherwise creates an option group with the caption and rect; sets its area; adds it as a child, otherwise destroys it and returns nothing.
    pub fn add_option_group(this: &dyn WinGenDlgInterface, r: &Rect, caption: &str) -> Option<WinRef> {
        let wcm = services::wcm()?;
        let w = wcm.create_opt_grp(0, caption, Some(r))?;
        w.set_area(r.left, r.top, r.right, r.bottom);
        add_or_destroy(this, w)
    }

    /// Adds a line, bar or scatter graph (chosen by `kind`): creates it, sets its area, and adds it as a child, ignoring the result.
    pub fn add_graph(this: &dyn WinGenDlgInterface, kind: Ctor, r: &Rect) -> Option<WinRef> {
        let w = construct(kind, 0)?;
        w.set_area(r.left, r.top, r.right, r.bottom);
        this.child_add(&w);
        Some(w)
    }
}

impl WinInterface for WinGenDlg {
    // Interfaces in the order the interface lookup compares them, then the base window's.
    crate::win_interface_ids! { WinGenDlg { dyn WinGenDlgInterface } }
    fn as_gen_dlg_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinGenDlgInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::GenDlg(self))
    }
    crate::impl_win_plumbing!(win);

    fn init(&self) -> bool {
        base::init(self)
    }
    fn shutdown(&self) -> bool {
        base::shutdown(self)
    }
    fn on_paint(&self) -> bool {
        base::on_paint(self)
    }
    /// Only in Avenue (live play): see [`base::paint_state`].
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        base::paint_state(self, h)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        base::on_mouse_down_l(self, x, y, flags)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        base::on_mouse_up_l(self, x, y, flags)
    }
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        base::on_mouse_move(self, x, y, flags)
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        base::on_command(self, code, p)
    }
}

impl WinGenDlgInterface for WinGenDlg {
    fn gen_dlg(&self) -> &WinGenDlg {
        self
    }
    fn as_gen_dlg_dyn(&self) -> &dyn WinGenDlgInterface {
        self
    }
}

impl Drop for WinGenDlg {
    /// Drop runs `Shutdown` (non-virtual), then the base window's destructor.
    fn drop(&mut self) {
        base::shutdown(self);
    }
}

/// The interface lookup (WinGenDlgInterface) as the interface (WinGenDlg or a derived class that declares
/// the face with [`win_interface_ids!`](crate::win_interface_ids)).
pub fn as_win_gen_dlg(w: &dyn WinInterface) -> Option<Rc<dyn WinGenDlgInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_gen_dlg_win())
}

/// The concrete [`WinGenDlg`] behind a window, when the window is one.
pub fn as_gen_dlg(w: &dyn WinInterface) -> Option<&WinGenDlg> {
    crate::win_class_as!(w, GenDlg)
}

/// WinGenDlg has no class factory in WinCOMDirector.
pub fn register() {}
