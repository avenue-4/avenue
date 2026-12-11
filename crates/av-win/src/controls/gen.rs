//! A generic window with an optional window procedure, an optional title bar with up to three system buttons (close, min/max, go back), an optional side bar, colour bars and dividers (flat-rect children), a user area inside gutters, moving by the title bar and sizing by the borders (mouse capture), a background bitmap and user data.
//! The window procedure receives the messages the window gets (`DoMessage`) and its own messages ([`msg_type`]) around Init, Shutdown, layout, hit testing and painting.
//! This is a base type that derived window types embed, so its behaviour lives in [`base`] as functions taking `this: &dyn WinGenInterface` (the most derived object), its data lives in [`WinGen`], and [`WinGenInterface`] provides the window-gen interface.
//! A derived class embeds [`WinGen`], forwards the `WinInterface` slots it overrides to `base::*`, implements [`WinGenInterface`] and declares the face with [`win_interface_ids!`](crate::win_interface_ids) so [`as_win_gen`] finds it.
//! The title bar is a flat-rect child ([`WinGenTitleBar`] embeds [`WinFlatRect`] and answers its face) and is only created by the window itself.
//! The data holds the window flags, the size mode of the drag in progress and under the cursor, the minimum width and height, the title bar, the background blit type and bitmap, the user area, the window procedure, user data, the gutters, the cursor, and a map of user objects keyed by u32.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use framework::VariantValue;
use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::controls::btn::{self, WinBtnInterface, btn_flag};
use crate::controls::flat_rect::{self, WinFlatRect, WinFlatRectInterface};
use crate::draw::{BufferInterface, FontInterface, lock_flags};
use crate::draw_support;
use crate::flags::*;
use crate::ids;
use crate::message::{Message, WinPayload, key_flags, msg, vk};
use crate::rz::{Cursor, MessageTarget};
use crate::script_props::{self, ResKey, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinProcInterface, WinRef, Window, handle_of};
use framework::cast::*;

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// Registered with the class directory so windows can be created by CLSID 1132909846; `GetCLSID` returns the same value.
pub const CLSID_GZWINGEN: u32 = ids::CLSID_GZWIN_GEN;
/// interface answers this IID with the window-gen interface.
pub const IID_IGZWINGEN: u32 = ids::IID_IGZWINGEN;
/// interface answers this IID (935880452) with the title bar's interface.
pub const IID_IGZWINGENTITLEBAR: u32 = 0x37C8_6704;
/// IID of the window-procedure interface, which the dummy procedure answers.
pub const IID_IGZWINPROC: u32 = ids::IID_IGZWINPROC;
/// IID of the font interface: interface answers 1 and this IID, and the title bar's font lookup asks for it.
pub const IID_IGZFONT: u32 = 0x1067_3960;

/// `create_title_bar`: SetID(0x42B7C351) on the title bar.
pub const ID_TITLE_BAR: u32 = 0x42B7_C351;
/// `create_side_bar` / `SetWinGenFlag(0x1_0000)`: the side bar colour bar (0x42B7C352).
pub const ID_SIDE_BAR: u32 = 0x42B7_C352;
/// Close button ID, created by the title bar. Also the code that `kill_self` passes for ESC / Alt+F4, which the command handler accepts.
pub const ID_CLOSE: u32 = 0x42B7_C353;
/// Min/max button ID, created by the title bar; shown or disabled via the UI script's `minmaxvisible` / `minmaxdisabled` properties.
pub const ID_MINMAX: u32 = 0x42B7_C354;
/// Go-back button ID, created by the title bar; shown or disabled via the UI script's `gobackvisible` / `gobackdisabled` properties.
pub const ID_GOBACK: u32 = 0x42B7_C355;
/// Second ID that the command handler treats as closing the window; the game's dialog scripts use it for their close buttons.
pub const ID_CLOSE_2: u32 = 0x42B7_C356;

/// `OnCommand`: the code a button posts when activated (WinBtn
/// `NOTIFY_ACTIVATED`, 0x287259F6).
pub const NOTIFY_BUTTON_ACTIVATED: u32 = btn::NOTIFY_ACTIVATED;

/// The `WinGen` flag word.
/// Names come from the UI script vocabulary.
pub mod gen_flag {
    /// `moveable`: dragging the title bar (without one: anywhere outside
    /// the user area) moves the window (`calc_size_mode` returns 1).
    pub const MOVEABLE: u32 = 0x1;
    /// `sizeable`: the gutters size the window (`calc_size_mode` 2..=9); with
    /// MOVEABLE too the cursor follows the zone (`OnMouseMove`).
    pub const SIZEABLE: u32 = 0x2;
    /// `defaultkeys`: ESC and Alt+F4 close the window (`OnKeyDown`).
    pub const DEFAULT_KEYS: u32 = 0x4;
    /// `closevisible` → title bar flag 1 (close button shown).
    pub const CLOSE_VISIBLE: u32 = 0x10;
    /// `gobackvisible` → title bar flag 4 (go-back button shown).
    pub const GOBACK_VISIBLE: u32 = 0x20;
    /// `minmaxvisible` → title bar flag 2 (min/max button shown).
    pub const MINMAX_VISIBLE: u32 = 0x40;
    /// `closedisabled` → title bar flag 0x100.
    pub const CLOSE_DISABLED: u32 = 0x100;
    /// `gobackdisabled` → title bar flag 0x400.
    pub const GOBACK_DISABLED: u32 = 0x200;
    /// `minmaxdisabled` → title bar flag 0x200.
    pub const MINMAX_DISABLED: u32 = 0x400;
    /// `titlebar` (inverted): no title bar.
    pub const NO_TITLE_BAR: u32 = 0x1000;
    /// `fill` (inverted): `Paint` draws no background bitmap / fill.
    pub const NO_FILL: u32 = 0x2000;
    /// `outline` (inverted): `Paint` draws no 3D outline.
    pub const NO_OUTLINE: u32 = 0x4000;
    /// `paint` (inverted): `Paint` does nothing (`(short)flags < 0`).
    pub const NO_PAINT: u32 = 0x8000;
    /// `sidebar`: the side bar colour bar.
    pub const SIDE_BAR: u32 = 0x1_0000;
    /// The ctor: `f158 = 21`.
    pub const DEFAULT: u32 = MOVEABLE | DEFAULT_KEYS | CLOSE_VISIBLE;
}

/// The title bar flag word.
pub mod title_flag {
    /// Close button (`close_btn`) visible.
    pub const CLOSE_VISIBLE: u32 = 0x1;
    /// Min/max button (`minmax_btn`) visible.
    pub const MINMAX_VISIBLE: u32 = 0x2;
    /// Go-back button (`goback_btn`) visible.
    pub const GOBACK_VISIBLE: u32 = 0x4;
    /// Close button disabled.
    pub const CLOSE_DISABLED: u32 = 0x100;
    /// Min/max button disabled.
    pub const MINMAX_DISABLED: u32 = 0x200;
    /// Go-back button disabled.
    pub const GOBACK_DISABLED: u32 = 0x400;
    /// `Paint` draws the caption in the `caption_color` colour (else 0x8000000).
    pub const CAPTION_COLOR: u32 = 0x1000;
}

/// Background blit type: how painting draws the background bitmap.
pub mod blt_type {
    /// `tiled`: BltTiled(bitmap, its area, area to draw to, 0, 0).
    pub const TILED: u32 = 0;
    /// Blt(bitmap, its area, area to draw to).
    pub const STRETCH: u32 = 1;
    /// `edge`: `DrawBltEdge` with a third of the bitmap as the tile.
    pub const EDGE: u32 = 2;
    /// The ctor: `f178 = 2`.
    pub const DEFAULT: u32 = EDGE;
}

/// `calc_size_mode` results (`drag_mode` / `hover_mode`).
pub mod size_mode {
    pub const NONE: i32 = 0;
    pub const MOVE: i32 = 1;
    pub const LEFT: i32 = 2;
    pub const RIGHT: i32 = 3;
    pub const TOP: i32 = 4;
    pub const BOTTOM: i32 = 5;
    pub const TOP_LEFT: i32 = 6;
    pub const TOP_RIGHT: i32 = 7;
    pub const BOTTOM_LEFT: i32 = 8;
    pub const BOTTOM_RIGHT: i32 = 9;
}

/// The messages WinGen sends to its window procedure. Where the
/// original passes a pointer the Rust message carries the data in
/// `Message::obj` (and `DoWinMsg` in `obj`) and p1/p2 are 0.
pub mod msg_type {
    /// `Paint`, before the default painting; when the proc handles it the
    /// default painting is skipped. obj: [`super::WinProcRects`], p1 = the
    /// area to draw to.
    pub const PAINT_BEGIN: u32 = 0xA2BF_8ACD;
    /// `Paint`, after the default painting (obj as `PAINT_BEGIN`).
    pub const PAINT: u32 = 0xA2BF_8ACE;
    /// `Paint`, last (the PAINT message with its type replaced).
    pub const PAINT_END: u32 = 0xA2BF_8ACF;
    /// Init: when neither `DoWinProcMessage` nor `DoWinMsg` returns true, Init
    /// fails.
    pub const INIT: u32 = 0xA2BF_8AD0;
    /// Shutdown.
    pub const SHUTDOWN: u32 = 0xA2BF_8AD1;
    /// `on_layout` / `SetArea` with a new size: obj [`super::WinProcRects`],
    /// p1 = size limits (min w, min h, max w, max h; default 0, 0, `INT_MAX`,
    /// `INT_MAX`), p2 = the proposed user area. When handled the user area is
    /// clamped to the limits and the window resized to fit it.
    pub const GET_SIZE_LIMITS: u32 = 0xA2BF_8AD2;
    /// After a layout: obj [`super::WinProcRects`], p1 = the user area
    /// (`user_area`, shared with the window), p2 = a copy of the window's area.
    pub const LAYOUT: u32 = 0xA2BF_8AD3;
    /// `IsPointInWindowWindowCoordinates`: p1 = `x << 16 | (u16)y`, obj
    /// [`super::WinProcHitTest`] (p2 in the original); when handled the
    /// answer is the hit flag.
    pub const HIT_TEST: u32 = 0xA2BF_8AD4;
    /// `SetWinProc`: sent to the new procedure.
    pub const ATTACH: u32 = 0xA2BF_8AD5;
    /// `SetWinProc`: sent to the old procedure.
    pub const DETACH: u32 = 0xA2BF_8AD6;
    /// `MS()` notification (registered in Init, p1 = the window ID: the
    /// window re-runs `on_layout`) and the last message of `SetWinProc`.
    pub const RELAYOUT: u32 = 0xA2BF_8AD8;
}

/// Default size limits that the `GET_SIZE_LIMITS` message starts with: 0, 0, then `i32::MAX` for right and bottom.
pub const DEFAULT_SIZE_LIMITS: Rect = Rect { left: 0, top: 0, right: i32::MAX, bottom: i32::MAX };

/// Init: `WCM()->SystemBMP(-491698808)` (0xE2B14588), the background
/// bitmap (tiled) when none is set.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const BMP_BACKGROUND: i32 = 0xE2B1_4588u32 as i32;
/// Title font ID, looked up as a system font; if that fails, the fallback below is used.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const FONT_TITLE: i32 = 0xE2B1_4587u32 as i32;
/// Fallback title font ID, used when the primary title font is not available.
pub const FONT_TITLE_FALLBACK: i32 = 1754676300;
/// System button bitmap ID: a strip of the four button frames stacked vertically.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const BMP_TITLE_BUTTONS: i32 = 0xE2B1_4589u32 as i32;
/// Size of the strip made when no system button bitmap is available: 64x64, filled with 0xFFFFFFFF.
pub const FALLBACK_STRIP_SIZE: u32 = 64;
/// `calc_display_caption`: DefaultText(1400356401) (0x5377BE31), else "...".
pub const TEXT_ELLIPSIS: i32 = 1400356401;
/// `calc_display_caption`: the ellipsis without a WCM text (`movb $6` +
/// `movl $0x2e2e2e`: "...").
pub const DEFAULT_ELLIPSIS: &str = "...";
/// `create_title_bar` / `AddColorBar`: DefaultColor(-1151652154) (0xBB5B2EC6),
/// the fill of the title bar and colour bars.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const COLOR_BAR_FILL: i32 = 0xBB5B_2EC6u32 as i32;
/// `create_title_bar` / `AddColorBar`: DefaultColor(-1151652153) (0xBB5B2EC7),
/// the outline (passed to `SetOutlineColor` truncated to 16 bits: `movzwl`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const COLOR_BAR_OUTLINE: i32 = 0xBB5B_2EC7u32 as i32;
/// `create_title_bar`: SetOutlineFlags(15) / SetSizeMode(5) on the title bar.
pub const TITLE_BAR_OUTLINE_FLAGS: i32 = 15;
pub const TITLE_BAR_SIZE_MODE: i32 = 5;
/// `create_side_bar`: `AddColorBar(ID_SIDE_BAR`, 4, 13, …): size mode 4,
/// outline left/right/bottom.
pub const SIDE_BAR_SIZE_MODE: i32 = 4;
pub const SIDE_BAR_OUTLINE: i32 = 13;
/// `AddDividerH`: AddColorBar(id, 3, 14, …): size mode 3, outline
/// top/right/bottom.
pub const DIVIDER_SIZE_MODE: i32 = 3;
pub const DIVIDER_OUTLINE: i32 = 14;
/// The width of the side bar and the height of a divider (`+ 8`).
pub const BAR_SIZE: i32 = 8;
/// Minimum title bar size: 128 by 8, but at least the font height + 8 and the close button height + 2.
pub const TITLE_MIN_SIZE: (i32, i32) = (128, 8);
/// Title bar gutter of 4: auto-sizing uses it, and control placement lays out to the width minus it.
pub const TITLE_GUTTER: i32 = 4;
/// The ctor: gutters `0x404` (horizontal 4, vertical 4).
pub const DEFAULT_GUTTERS: (u8, u8) = (4, 4);
/// `Paint`: Draw3DRectangleOutline(dc, area, 0xFFFFFFFF, 0xFF000000).
pub const OUTLINE_LIGHT: u32 = 0xFFFF_FFFF;
pub const OUTLINE_DARK: u32 = 0xFF00_0000;
/// Flags for drawing the title text in the window's own colour, without the caption colour flag.
pub const FONT_OWN_COLOR: u32 = 0x0800_0000;
/// `OnMouseMove`: the cursor IDs per size mode (cursor manager GetCursor):
/// left/right 10, top/bottom 8, top-left/bottom-right 9, top-right/
/// bottom-left 7; 17 when that one is missing; 1 for moving / outside.
pub const CURSOR_SIZE_WE: u32 = 10;
pub const CURSOR_SIZE_NS: u32 = 8;
pub const CURSOR_SIZE_NWSE: u32 = 9;
pub const CURSOR_SIZE_NESW: u32 = 7;
pub const CURSOR_FALLBACK: u32 = 17;
pub const CURSOR_ARROW: u32 = 1;

// ---------------------------------------------------------------------------
// Window-procedure payloads
// ---------------------------------------------------------------------------

/// The data behind the pointer parameters of `GET_SIZE_LIMITS`, LAYOUT and
/// the paint messages (`Message::obj`; `DoWinMsg`'s `obj`). Each field is
/// shared with what the original's pointer points at: writes by the
/// procedure are seen by the window (LAYOUT's p1 is the window's own user
/// area cell).
pub struct WinProcRects {
    /// What p1 points at.
    pub p1: Rc<Cell<Rect>>,
    /// What p2 points at (a zero rect for the paint messages).
    pub p2: Rc<Cell<Rect>>,
}

impl WinProcRects {
    fn new(p1: Rc<Cell<Rect>>, p2: Rc<Cell<Rect>>) -> Rc<WinProcRects> {
        Rc::new(WinProcRects { p1, p2 })
    }

    /// The payload of a window-proc message, if it carries rects.
    pub fn of(m: &Message) -> Option<&WinProcRects> {
        Self::of_obj(m.obj.as_ref())
    }

    /// The payload a `DoWinMsg` `obj` argument carries, if it is rects.
    pub fn of_obj(obj: Option<&WinPayload>) -> Option<&WinProcRects> {
        match obj? {
            WinPayload::Rects(r) => Some(r),
            _ => None,
        }
    }
}

/// `HIT_TEST`'s p2 (a `bool` on the stack, initialised false).
pub struct WinProcHitTest {
    pub hit: Cell<bool>,
}

impl WinProcHitTest {
    pub fn of(m: &Message) -> Option<&WinProcHitTest> {
        Self::of_obj(m.obj.as_ref())
    }

    pub fn of_obj(obj: Option<&WinPayload>) -> Option<&WinProcHitTest> {
        match obj? {
            WinPayload::HitTest(h) => Some(h),
            _ => None,
        }
    }
}

fn cell(r: Rect) -> Rc<Cell<Rect>> {
    Rc::new(Cell::new(r))
}

/// Window procedure given to every script-created window. It answers the interface lookup for 1 and the window-procedure IID. Its window-procedure message handler reports false, and its generic handler (`DoWinMsg`) returns true only for the INIT and SHUTDOWN messages (type & ~1 == 0xA2BF8AD0), so Init succeeds.
pub struct DummyWinProc;

impl WinProcInterface for DummyWinProc {
    fn do_win_msg(
        &self,
        _win: &dyn WinInterface,
        msg_type: u32,
        _p1: u64,
        _p2: u64,
        _p3: u64,
        _obj: Option<&WinPayload>,
    ) -> bool {
        msg_type & !1 == msg_type::INIT
    }
    /// Only in Avenue (live play, [`crate::win::redraw_skip`]): the paint messages are left unanswered, so the window
    /// paints its default look; there is nothing of its own to hash.
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        true
    }
}

/// Object as the user-object map of WinGen holds it (`AutoRefCount<Object>`;
/// the `Rc` is the reference): a framework COM object, whose interface lookup
/// ([`framework::Object::face`]) GetUserData(key, iid, void**) calls.
pub type UserObject = Rc<dyn framework::Object>;

/// The MessageTarget face WinGen registers with `MS()` (the
/// original registers `this`; the server then calls its `DoMessage`).
struct GenMessageTarget {
    win: Weak<dyn WinInterface>,
    /// This exists only in Avenue. It holds the Rust type of the registered window
    /// (either the transparent `WinGen` class or the plain `WinGen` class), for the registry census.
    class: &'static str,
}

impl MessageTarget for GenMessageTarget {
    fn census_type_name(&self) -> &'static str {
        self.class
    }
    fn do_message(&self, m: &mut Message) -> bool {
        match self.win.upgrade() {
            Some(w) => w.do_message(m),
            None => false,
        }
    }
}

fn same_rc<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

/// Invalidates this window's ancestors: each one is self-invalidated, up to and including the first draw root.
pub fn invalidate_all_parents(this: &dyn WinInterface) {
    crate::win::base::invalidate_all_parents(this);
}

/// Shared body of set-cursor: stores the cursor and, when `update` is set, asks the window to update its cursor.
fn cgzwin_set_cursor(this: &dyn WinInterface, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
    WinInterface::set_cursor(this.win(), cursor, false);
    if update { this.update_cursor() } else { false }
}

// ---------------------------------------------------------------------------
// WinGen data
// ---------------------------------------------------------------------------

/// The `WinGen` object: a `Window` plus the fields starting at `flags`.
pub struct WinGen {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<GenState>,
    pub win: Window,
    /// The title bar, as a shared pointer to `WinGenTitleBar`.
    title_bar: RefCell<Option<Rc<WinGenTitleBar>>>,
    /// Background bitmap.
    bitmap: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// User area. The ctor leaves it uninitialised (heap garbage until Init's
    /// `calc_user_area`); here it starts at 0. Shared with the LAYOUT messages (the
    /// original passes its address).
    user_area: Rc<Cell<Rect>>,
    /// Window procedure.
    win_proc: RefCell<Option<Rc<dyn WinProcInterface>>>,
    /// The window's own cursor.
    cursor: RefCell<Option<Rc<Cursor>>>,
    /// User objects, keyed by a number.
    user_objects: RefCell<BTreeMap<u32, UserObject>>,
    /// The message-server target standing for `this` (Init / Shutdown).
    message_target: RefCell<Option<Rc<dyn MessageTarget>>>,
    /// The message server holds a reference to the window from the time it registers for notifications until Shutdown removes the registration, which releases it.
    pub message_server_ref: RefCell<Option<WinRef>>,
}

/// Plain-data state of [`WinGen`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct GenState {
    /// The `WinGen` flag word (ctor: 0x15).
    flags: u32,
    /// Size mode of the drag in progress.
    drag_mode: i32,
    /// Size mode under the cursor (cursor shape cache).
    hover_mode: i32,
    /// Minimum width and height (`SetArea` clamps to them).
    min_size: (i32, i32),
    /// Background blit type (ctor: 2).
    blt_type: u32,
    /// User data.
    user_data: u32,
    /// Horizontal / vertical gutter (ctor: 0x404).
    gutters: (u8, u8),
}

impl GenState {
    fn new() -> Self {
        Self {
            flags: gen_flag::DEFAULT,
            drag_mode: 0,
            hover_mode: 0,
            min_size: (0, 0),
            blt_type: blt_type::DEFAULT,
            user_data: 0,
            gutters: DEFAULT_GUTTERS,
        }
    }
}

impl WinGen {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&GenState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut GenState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

impl WinGen {
    /// Builds the base window data without the registration step, for derived classes; they call `win::finish_new` on the outer object.
    pub fn new_data() -> WinGen {
        WinGen {
            win: Window::new(),
            st: RefCell::new(GenState::new()),
            title_bar: RefCell::new(None),
            bitmap: RefCell::new(None),
            user_area: cell(Rect::new(0, 0, 0, 0)),
            win_proc: RefCell::new(None),
            cursor: RefCell::new(None),
            user_objects: RefCell::new(BTreeMap::new()),
            message_target: RefCell::new(None),
            message_server_ref: RefCell::new(None),
        }
    }

    /// Creates a new window of this type.
    pub fn new() -> Rc<WinGen> {
        win::finish_new(Self::new_data())
    }

    /// The raw `WinGen` flag word.
    pub fn flags_raw(&self) -> u32 {
        self.rd(|s| s.flags)
    }
    /// The drag mode.
    pub fn drag_mode(&self) -> i32 {
        self.rd(|s| s.drag_mode)
    }
    /// The hover mode.
    pub fn hover_mode(&self) -> i32 {
        self.rd(|s| s.hover_mode)
    }
    /// The minimum size.
    pub fn min_size(&self) -> (i32, i32) {
        self.rd(|s| s.min_size)
    }
    /// The title bar.
    pub fn title_bar(&self) -> Option<Rc<WinGenTitleBar>> {
        self.title_bar.borrow().clone()
    }
    /// The cursor.
    pub fn cursor(&self) -> Option<Rc<Cursor>> {
        self.cursor.borrow().clone()
    }
    /// The (horizontal, vertical) gutters.
    pub fn gutters(&self) -> (u8, u8) {
        self.rd(|s| s.gutters)
    }

    fn gh(&self) -> i32 {
        i32::from(self.rd(|s| s.gutters).0)
    }

    fn gv(&self) -> i32 {
        i32::from(self.rd(|s| s.gutters).1)
    }

    /// The packed gutters handed to `enum_flat_rects`: `h << 16 | v`.
    fn packed_gutters(&self) -> u32 {
        (self.gh().cast_unsigned()) << 16 | self.gv().cast_unsigned()
    }
}

// ---------------------------------------------------------------------------
// WinGenInterface
// ---------------------------------------------------------------------------

/// The `WinGenInterface` interface of the `WinGen` object.
pub trait WinGenInterface: WinInterface {
    /// The WinGen data of the object.
    fn win_gen(&self) -> &WinGen;
    /// This exists only in Avenue, and it is read-only: it gives the Rust type of the
    /// most derived object, for the registry census. The original registers the object
    /// itself, so the derived class name comes from its type information.
    fn census_class_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }
    /// `self` as the interface (what `base::*` take).
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface;

    /// Returns this window as a `WinRef`.
    fn as_igz_win(&self) -> Option<WinRef> {
        self.win().this()
    }
    /// Returns the class id: 1132909846.
    fn get_clsid(&self) -> u32 {
        CLSID_GZWINGEN
    }
    /// Reads one `WinGen` flag.
    fn get_win_gen_flag(&self, gen_flag: u32) -> bool {
        base::get_win_gen_flag(self.as_win_gen_dyn(), gen_flag)
    }
    /// Sets or clears one `WinGen` flag.
    fn set_win_gen_flag(&self, gen_flag: u32, on: bool) -> bool {
        base::set_win_gen_flag(self.as_win_gen_dyn(), gen_flag, on)
    }
    /// Sets the window procedure.
    fn set_win_proc(&self, p: Option<Rc<dyn WinProcInterface>>) -> bool {
        base::set_win_proc(self.as_win_gen_dyn(), p)
    }
    /// Returns the window procedure (the original does not add a reference).
    fn get_win_proc(&self) -> Option<Rc<dyn WinProcInterface>> {
        base::get_win_proc(self.as_win_gen_dyn())
    }
    /// Looks up the window procedure's interface for `iid`:
    /// The interface lookup.
    fn get_win_proc_as(&self, iid: u32) -> Option<Rc<dyn WinProcInterface>> {
        base::get_win_proc_as(self.as_win_gen_dyn(), iid)
    }
    /// Returns the user area as a rectangle.
    fn get_user_area(&self) -> Rect {
        base::get_user_area(self.as_win_gen_dyn())
    }
    /// Sets the user area to the given rectangle.
    fn set_user_area(&self, r: &Rect) -> bool {
        base::set_user_area(self.as_win_gen_dyn(), r)
    }
    /// Sets the background bitmap together with its blit type.
    fn set_background_bitmap_typed(&self, t: u32, b: Option<Rc<dyn BufferInterface>>) -> bool {
        base::set_background_bitmap_typed(self.as_win_gen_dyn(), t, b)
    }
    /// Gets the background bitmap together with its blit type.
    fn get_background_bitmap_typed(&self) -> (u32, Option<Rc<dyn BufferInterface>>) {
        base::get_background_bitmap_typed(self.as_win_gen_dyn())
    }
    /// Sets the background bitmap.
    fn set_background_bitmap(&self, b: Option<Rc<dyn BufferInterface>>) -> bool {
        base::set_background_bitmap(self.as_win_gen_dyn(), b)
    }
    /// Gets the background bitmap, with its reference count increased.
    fn get_background_bitmap(&self) -> Option<Rc<dyn BufferInterface>> {
        base::get_background_bitmap(self.as_win_gen_dyn())
    }
    /// Sets the background blit type.
    fn set_background_blit_type(&self, t: u32) -> bool {
        base::set_background_blit_type(self.as_win_gen_dyn(), t)
    }
    /// Gets the background blit type.
    fn get_background_blit_type(&self) -> u32 {
        base::get_background_blit_type(self.as_win_gen_dyn())
    }
    /// Sets the user data value at an index. Only index 0 is valid.
    fn set_user_data_at(&self, index: u32, v: u32) -> bool {
        base::set_user_data_at(self.as_win_gen_dyn(), index, v)
    }
    /// Gets the user data value at an index. Only index 0 is valid.
    fn get_user_data_at(&self, index: u32) -> Option<u32> {
        base::get_user_data_at(self.as_win_gen_dyn(), index)
    }
    /// Sets the user data value.
    fn set_user_data(&self, v: u32) -> bool {
        base::set_user_data(self.as_win_gen_dyn(), v)
    }
    /// Gets the user data value.
    fn get_user_data(&self) -> u32 {
        base::get_user_data(self.as_win_gen_dyn())
    }
    /// Sets the user object stored under a key.
    fn set_user_object(&self, key: u32, obj: Option<UserObject>) {
        base::set_user_object(self.as_win_gen_dyn(), key, obj);
    }
    /// Gets the user object stored under a key, as the interface with the given id.
    fn get_user_object(&self, key: u32, iid: u32) -> Option<framework::DynObj> {
        base::get_user_object(self.as_win_gen_dyn(), key, iid)
    }
    /// Removes the user data stored under a key.
    fn remove_user_data(&self, key: u32) {
        base::remove_user_data(self.as_win_gen_dyn(), key);
    }
    /// Sets the horizontal and vertical gutters to the given values.
    fn set_gutters2(&self, h: u8, v: u8) -> bool {
        base::set_gutters2(self.as_win_gen_dyn(), h, v)
    }
    /// Gets the horizontal and vertical gutters.
    fn get_gutters2(&self) -> (i32, i32) {
        base::get_gutters2(self.as_win_gen_dyn())
    }
    /// Takes four signed byte values, but only l and t are used, so this sets the gutters from l
    /// and t.
    fn set_gutters4(&self, l: i8, t: i8, r: i8, b: i8) -> bool {
        base::set_gutters4(self.as_win_gen_dyn(), l, t, r, b)
    }
    /// Gets the gutters as four values: (h, v, h, v).
    fn get_gutters4(&self) -> (i32, i32, i32, i32) {
        base::get_gutters4(self.as_win_gen_dyn())
    }
    /// Adds a color bar with the given id, size mode, outline flags and rectangle.
    fn add_color_bar(&self, id: u32, size_mode: i32, outline: i32, r: &Rect) -> bool {
        base::add_color_bar(self.as_win_gen_dyn(), id, size_mode, outline, r)
    }
    /// Adds a horizontal divider with the given id at the given y position.
    fn add_divider_h(&self, id: u32, y: i32) -> bool {
        base::add_divider_h(self.as_win_gen_dyn(), id, y)
    }
    /// Removes the color bar with the given id.
    fn remove_color_bar(&self, id: u32) -> bool {
        base::remove_color_bar(self.as_win_gen_dyn(), id)
    }
    /// Sets the window procedure for this window.
    fn set_user_target(&self, p: Option<Rc<dyn WinProcInterface>>) -> bool {
        base::set_user_target(self.as_win_gen_dyn(), p)
    }
}
framework::interface_id!(dyn WinGenInterface = IID_IGZWINGEN);

/// The WinGen implementations. `this` is the most derived object; every
/// call the original makes through a vtable is a trait call on it.
pub mod base {
    use super::*;

    fn proc_of(this: &dyn WinGenInterface) -> Option<Rc<dyn WinProcInterface>> {
        this.win_gen().win_proc.borrow().clone()
    }

    /// Answers the window-gen IID (1401345302); other IIDs go to the base window's query. Derived classes whose query chains to this one rely on it, and the IID table of the [`win_interface_ids!`](crate::win_interface_ids) list is used for them.
    pub fn query_interface(iid: u32) -> bool {
        <WinGen as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    /// Returns early when the window is already initialised.
    /// Initialises the base window. With a window manager and no background bitmap, sets a tiled background from system bitmap -491698808 when that exists. Unless `NO_TITLE_BAR` is set, creates the title bar. Auto-sizes every flat-rect child to the gutters, lays out the user area, registers for RELAYOUT notifications, clears mouse capture and sets focus.
    /// Then sends INIT: with no procedure, or when either the procedure or the generic handler returns true for (type, 0, 0, 0), runs `on_layout` and returns true. Otherwise returns false without laying out.
    pub fn init(this: &dyn WinGenInterface) -> bool {
        let g = this.win_gen();
        if this.get_flag(INITIALIZED) {
            return true;
        }
        win::base::init(this.as_win());
        if let Some(wcm) = services::wcm()
            && g.bitmap.borrow().is_none()
            && let Some(b) = wcm.system_bmp(BMP_BACKGROUND)
        {
            this.set_background_bitmap_typed(blt_type::TILED, Some(b));
        }
        if !this.get_win_gen_flag(gen_flag::NO_TITLE_BAR) {
            create_title_bar(this);
        }
        let packed = g.packed_gutters();
        this.enum_children(flat_rect::IID_IGZWINFLATRECT, &mut |parent, _id, child| {
            enum_flat_rects(parent, child, packed)
        });
        let (w, h) = (this.get_w(), this.get_h());
        g.user_area.set(calc_user_area(this, w, h));
        if let Some(ms) = services::ms() {
            let target = message_target(this);
            if let Some(t) = target {
                // Registering for notifications adds a reference to the window, so it stays alive until Shutdown removes the registration.
                if ms.add_notification(&t, msg_type::RELAYOUT) {
                    *g.message_server_ref.borrow_mut() = this.win().this();
                }
            }
        }
        if let Some(m) = this.get_window_manager() {
            m.set_capture(None);
        }
        // Sets focus by asking the window manager to focus this window.
        if let (Some(m), Some(me)) = (this.win().wm(), this.win().this()) {
            m.set_focus(Some(&me));
        }
        let Some(p) = proc_of(this) else {
            on_layout(this);
            return true;
        };
        let mut m = Message::new(msg_type::INIT, 0, 0, 0);
        if p.do_win_proc_message(this.as_win(), &mut m) {
            on_layout(this);
            return true;
        }
        match proc_of(this) {
            None => {
                on_layout(this);
                true
            }
            Some(p) => {
                if p.do_win_msg(this.as_win(), m.msg_type, 0, 0, 0, None) {
                    on_layout(this);
                    true
                } else {
                    false
                }
            }
        }
    }

    /// The target registered with `MS()`, made the first time.
    fn message_target(this: &dyn WinGenInterface) -> Option<Rc<dyn MessageTarget>> {
        let g = this.win_gen();
        if g.message_target.borrow().is_none() {
            let me = this.win().this()?;
            let t: Rc<dyn MessageTarget> =
                Rc::new(GenMessageTarget { win: Rc::downgrade(&me), class: this.census_class_name() });
            *g.message_target.borrow_mut() = Some(t);
        }
        g.message_target.borrow().clone()
    }

    /// Creates the title bar unless one already exists, in which case it returns true.
    /// Fill and outline colours come from the window manager's default colours (0 without a window manager). The title bar gets this window's ID, is placed at the gutters, and has flag 0x800 cleared. The flags 0x10, 0x40, 0x20, 0x100, 0x400 and 0x200 are re-applied from the window's own values. Outline flags are set to 15, size mode to 5, and the fill and outline colours are set. It is added as a child, then given this window's caption.
    /// It is auto-sized to the gutters. If the window is smaller than its minimum size plus twice the gutters, it is resized to that. Any side bar is brought to the front and placed below the title bar.
    pub fn create_title_bar(this: &dyn WinGenInterface) -> bool {
        let g = this.win_gen();
        if g.title_bar.borrow().is_some() {
            return true;
        }
        let (fill, outline) = match services::wcm() {
            Some(wcm) => (wcm.default_color(COLOR_BAR_FILL), wcm.default_color(COLOR_BAR_OUTLINE)),
            None => (0, 0),
        };
        let tb = WinGenTitleBar::new();
        *g.title_bar.borrow_mut() = Some(tb.clone());
        tb.set_id(ID_TITLE_BAR);
        tb.win_move_to(g.gh(), g.gv());
        tb.set_flag(SORTABLE, false);
        for f in [
            gen_flag::CLOSE_VISIBLE,
            gen_flag::MINMAX_VISIBLE,
            gen_flag::GOBACK_VISIBLE,
            gen_flag::CLOSE_DISABLED,
            gen_flag::MINMAX_DISABLED,
            gen_flag::GOBACK_DISABLED,
        ] {
            let on = this.get_win_gen_flag(f);
            this.set_win_gen_flag(f, on);
        }
        tb.set_outline_flags(TITLE_BAR_OUTLINE_FLAGS);
        tb.set_size_mode(TITLE_BAR_SIZE_MODE);
        tb.set_fill_color_native(fill);
        tb.set_outline_color_native(u32::from(outline.trunc::<u16>()));
        let tbw: WinRef = tb.clone();
        if !this.child_add(&tbw) {
            *g.title_bar.borrow_mut() = None;
            return false;
        }
        let caption = this.get_caption();
        this.set_caption(&caption);
        let (gh, gv) = (g.gh(), g.gv());
        let r = Rect::new(gh, gv, this.get_w().wrapping_sub(gh), this.get_h().wrapping_sub(gv));
        tb.auto_size(&r);
        let (mw, mh) = tb.get_min_size();
        let min = (mw.wrapping_add(gh * 2), mh.wrapping_add(gv * 2));
        g.upd_with(min, |s, v| s.min_size = v);
        if this.get_w() < min.0 || this.get_h() < min.1 {
            this.set_size(min.0, min.1);
        }
        if let Some(side) = this.get_child_window_from_id(ID_SIDE_BAR) {
            side.set_flag(SORTABLE, true);
            this.child_to_front(&side);
            side.set_flag(SORTABLE, false);
            let gh = g.gh();
            let top = tb.get_b().wrapping_sub(1);
            side.set_area(gh, top, gh + BAR_SIZE, this.get_h().wrapping_sub(g.gv()));
        }
        true
    }

    /// Computes the user area for a window of size w by h. Left is the side gutter (with a side bar, two gutters plus 8). Right is w minus the side gutter. Top is the title bar bottom plus the vertical gutter, or just the vertical gutter with no title bar. Bottom is h minus the vertical gutter, but never above top.
    pub fn calc_user_area(this: &dyn WinGenInterface, w: i32, h: i32) -> Rect {
        let g = this.win_gen();
        let (gh, gv) = (g.gh(), g.gv());
        let mut l = gh;
        if g.rd(|s| s.flags) & gen_flag::SIDE_BAR != 0 {
            l = gh + l + BAR_SIZE;
        }
        let r = w.wrapping_sub(gh);
        let tb = g.title_bar.borrow().clone();
        let t = match tb {
            Some(tb) => tb.get_b().wrapping_add(gv),
            None => gv,
        };
        let b = h.wrapping_sub(gv);
        let b = if b < t { t } else { b };
        Rect::new(l, t, r, b)
    }

    /// Inverse of `calc_user_area`: converts a user area back to a window area. Left moves out by the side gutter (with a side bar, also by 8 and another gutter). Right grows by the side gutter. Top moves up by the title bar height plus two vertical gutters, or by one vertical gutter with no title bar. Bottom grows by one vertical gutter.
    pub fn calc_win_area(this: &dyn WinGenInterface, r: &Rect) -> Rect {
        let g = this.win_gen();
        let (gh, gv) = (g.gh(), g.gv());
        let mut o = *r;
        o.left = o.left.wrapping_sub(gh);
        if g.rd(|s| s.flags) & gen_flag::SIDE_BAR != 0 {
            o.left = o.left.wrapping_sub(BAR_SIZE).wrapping_sub(gh);
        }
        o.right = o.right.wrapping_add(gh);
        let tb = g.title_bar.borrow().clone();
        let v = match tb {
            Some(tb) => tb.get_h().wrapping_add(gv * 2),
            None => gv,
        };
        o.top = o.top.wrapping_sub(v);
        o.bottom = o.bottom.wrapping_add(gv);
        o
    }

    /// The clamp `on_layout` and `SetArea` apply when the procedure answers
    /// `GET_SIZE_LIMITS`: width below min → min, else above max → max (same
    /// for the height), keeping left/top.
    fn clamp_to_limits(ua: Rect, mm: Rect) -> Rect {
        let mut ua = ua;
        let w = ua.right.wrapping_sub(ua.left);
        if w < mm.left {
            ua.right = mm.left.wrapping_add(ua.left);
        } else if w > mm.right {
            ua.right = mm.right.wrapping_add(ua.left);
        }
        let h = ua.bottom.wrapping_sub(ua.top);
        if h < mm.top {
            ua.bottom = mm.top.wrapping_add(ua.top);
        } else if h > mm.bottom {
            ua.bottom = mm.bottom.wrapping_add(ua.top);
        }
        ua
    }

    /// `GET_SIZE_LIMITS` for a proposed user area: `DoWinProcMessage`, then
    /// (when that returns false and a procedure is set) DoWinMsg(type, p1,
    /// p2, 0). The clamped user area when either returned true.
    fn query_size_limits(this: &dyn WinGenInterface, p: &dyn WinProcInterface, ua: Rect) -> Option<Rect> {
        let args = WinProcRects::new(cell(DEFAULT_SIZE_LIMITS), cell(ua));
        let mut m = Message::new(msg_type::GET_SIZE_LIMITS, 0, 0, 0).with_payload(WinPayload::Rects(args.clone()));
        let mut handled = p.do_win_proc_message(this.as_win(), &mut m);
        if !handled && let Some(q) = proc_of(this) {
            handled = q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, 0, m.obj.as_ref());
        }
        handled.then(|| clamp_to_limits(args.p2.get(), args.p1.get()))
    }

    /// The LAYOUT message: {LAYOUT, &userArea, `GetArea()`, 0} to
    /// `DoWinProcMessage`, then DoWinMsg(type, p1, p2, p3) when it returned
    /// false and a procedure is set. (`on_layout` reaches it without checking
    /// for a procedure, a null dereference in the binary when the procedure
    /// removed itself; here nothing is sent then.)
    fn send_layout(this: &dyn WinGenInterface) {
        let g = this.win_gen();
        let area = this.get_area();
        let args = WinProcRects::new(g.user_area.clone(), cell(area));
        let mut m = Message::new(msg_type::LAYOUT, 0, 0, 0).with_payload(WinPayload::Rects(args));
        let Some(p) = proc_of(this) else { return };
        if p.do_win_proc_message(this.as_win(), &mut m) {
            return;
        }
        if let Some(q) = proc_of(this) {
            q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, m.p3, m.obj.as_ref());
        }
    }

    /// Returns false without a procedure. Otherwise asks the procedure for size limits of the current user area. If it answers and the window size that fits the clamped user area differs, resizes to that size and does nothing else. Otherwise sends LAYOUT. Returns true.
    pub fn on_layout(this: &dyn WinGenInterface) -> bool {
        let g = this.win_gen();
        let Some(p) = proc_of(this) else { return false };
        if let Some(ua) = query_size_limits(this, &*p, g.user_area.get()) {
            let wa = calc_win_area(this, &ua);
            let w = wa.right.wrapping_sub(wa.left);
            let h = wa.bottom.wrapping_sub(wa.top);
            if w != this.get_w() || h != this.get_h() {
                this.set_size(w, h);
                return true;
            }
        }
        send_layout(this);
        true
    }

    /// Returns early when not initialised.
    /// Holds a reference during shutdown, then hides the window and stops RELAYOUT notifications. Removes, shuts down and releases the title bar, and releases the background bitmap. Sends SHUTDOWN to the procedure and then the generic handler, clears the procedure, and clears the user objects. Returns the base window's shutdown result.
    pub fn shutdown(this: &dyn WinGenInterface) -> bool {
        let g = this.win_gen();
        if !this.get_flag(INITIALIZED) {
            return true;
        }
        let _keep = this.win().this();
        this.hide_window();
        if let Some(ms) = services::ms() {
            let t = g.message_target.borrow().clone();
            if let Some(t) = t {
                ms.remove_notification(&t, msg_type::RELAYOUT);
            }
        }
        // RemoveNotification's Release (dropped with `_keep` at the end).
        let _ms_ref = g.message_server_ref.borrow_mut().take();
        let tb = g.title_bar.borrow().clone();
        if let Some(tb) = tb {
            let tbw: WinRef = tb.clone();
            this.child_remove(&tbw);
            tb.shutdown();
            drop(tbw);
            *g.title_bar.borrow_mut() = None;
        }
        let bmp = g.bitmap.borrow_mut().take();
        drop(bmp);
        if let Some(p) = proc_of(this) {
            let mut m = Message::new(msg_type::SHUTDOWN, 0, 0, 0);
            if !p.do_win_proc_message(this.as_win(), &mut m)
                && let Some(q) = proc_of(this)
            {
                q.do_win_msg(this.as_win(), m.msg_type, 0, 0, 0, None);
            }
        }
        this.set_win_proc(None);
        let objs = std::mem::take(&mut *g.user_objects.borrow_mut());
        drop(objs);
        win::base::shutdown(this.as_win())
    }

    /// Raises the requested size to the minimum size.
    /// If the size is unchanged, sets the base area and, with a procedure, sends LAYOUT. If it changed, a procedure's size-limits answer for the user area of that size may alter it, to the window area that fits the clamped user area. Then it sets the base area, auto-sizes the flat-rect children, lays out the user area, and with a procedure sends LAYOUT.
    pub fn set_area(this: &dyn WinGenInterface, l: i32, t: i32, r: i32, b: i32) {
        let g = this.win_gen();
        let (minw, minh) = g.rd(|s| s.min_size);
        let mut w = r.wrapping_sub(l);
        if w < minw {
            w = minw;
        }
        let mut h = b.wrapping_sub(t);
        if h < minh {
            h = minh;
        }
        if w == this.get_w() && h == this.get_h() {
            win::base::set_area(this.as_win(), l, t, w.wrapping_add(l), h.wrapping_add(t));
            if proc_of(this).is_none() {
                return;
            }
            send_layout(this);
            return;
        }
        if let Some(p) = proc_of(this) {
            let ua = calc_user_area(this, w, h);
            if let Some(ua) = query_size_limits(this, &*p, ua) {
                let wa = calc_win_area(this, &ua);
                w = wa.right.wrapping_sub(wa.left);
                h = wa.bottom.wrapping_sub(wa.top);
            }
        }
        win::base::set_area(this.as_win(), l, t, w.wrapping_add(l), h.wrapping_add(t));
        let packed = g.packed_gutters();
        this.enum_children(flat_rect::IID_IGZWINFLATRECT, &mut |parent, _id, child| {
            enum_flat_rects(parent, child, packed)
        });
        g.user_area.set(calc_user_area(this, w, h));
        if proc_of(this).is_none() {
            return;
        }
        send_layout(this);
    }

    /// Sets the caption on this window and then on its title bar.
    pub fn set_caption(this: &dyn WinGenInterface, caption: &str) {
        win::base::set_caption(this.as_win(), caption);
        let tb = this.win_gen().title_bar.borrow().clone();
        if let Some(tb) = tb {
            tb.set_caption(caption);
        }
    }

    /// Converts screen coordinates to window coordinates, then returns the window-coordinate point test's answer.
    pub fn is_point_in_window_screen_coordinates(this: &dyn WinGenInterface, x: i32, y: i32) -> bool {
        let (mut wx, mut wy) = (x, y);
        this.screen_to_window_coordinates(&mut wx, &mut wy);
        this.is_point_in_window_window_coordinates(wx, wy)
    }

    /// With a procedure, sends a `HIT_TEST` message with the point packed as x << 16 | (u16)y to the procedure, then the generic handler with (type, p1, p2, 0). If either answers, returns the hit flag. Otherwise uses the base window's point test.
    pub fn is_point_in_window_window_coordinates(this: &dyn WinGenInterface, x: i32, y: i32) -> bool {
        let Some(p) = proc_of(this) else {
            return win::base::is_point_in_window_window_coordinates(this.as_win(), x, y);
        };
        let args = Rc::new(WinProcHitTest { hit: Cell::new(false) });
        let p1 = u64::from((x.cast_unsigned()) << 16 | u32::from(y.trunc::<u16>()));
        let mut m = Message::new(msg_type::HIT_TEST, p1, 0, 0).with_payload(WinPayload::HitTest(args.clone()));
        if p.do_win_proc_message(this.as_win(), &mut m) {
            return args.hit.get();
        }
        if let Some(q) = proc_of(this)
            && q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, 0, m.obj.as_ref())
        {
            return args.hit.get();
        }
        win::base::is_point_in_window_window_coordinates(this.as_win(), x, y)
    }

    /// Writes the paint payload's p1 back into the area to draw to when the procedure changed it.
    fn sync_paint_area(this: &dyn WinGenInterface, args: &WinProcRects, last: &mut Rect) {
        let now = args.p1.get();
        if now != *last {
            this.win().set_area_to_draw_to_raw(now);
            *last = now;
        }
    }

    /// Does nothing with `NO_PAINT`.
    /// With a procedure, sends `PAINT_BEGIN` to the procedure and then the generic handler. If neither answers, paints by default into the area to draw to. With a background bitmap (unless `NO_FILL`), it is drawn by blit type: tiled, stretched, or edge drawing with a third of the bitmap. Then, unless `NO_OUTLINE`, a white and black 3D outline is drawn. Without a bitmap, unless `NO_OUTLINE`: `NO_FILL` draws the outline only, otherwise a raised rectangle in the fill colour. With `NO_OUTLINE` and not `NO_FILL`, a plain fill.
    /// Then, with a procedure, sends PAINT (with p1, p2, p3) to the procedure and generic handler, followed by `PAINT_END`.
    pub fn on_paint(this: &dyn WinGenInterface) -> bool {
        let g = this.win_gen();
        // `(short)flags < 0`: NO_PAINT.
        if (g.rd(|s| s.flags).trunc::<u16>().cast_signed()) < 0 {
            return true;
        }
        let mut default_paint = true;
        if let Some(p) = proc_of(this) {
            let mut last = this.win().area_to_draw_to();
            let args = WinProcRects::new(cell(last), cell(Rect::new(0, 0, 0, 0)));
            let mut m = Message::new(msg_type::PAINT_BEGIN, 0, 0, 0).with_payload(WinPayload::Rects(args.clone()));
            let handled = p.do_win_proc_message(this.as_win(), &mut m);
            sync_paint_area(this, &args, &mut last);
            if handled {
                default_paint = false;
            } else if let Some(q) = proc_of(this) {
                let handled = q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, 0, m.obj.as_ref());
                sync_paint_area(this, &args, &mut last);
                if handled {
                    default_paint = false;
                }
            }
        }
        if default_paint {
            paint_default(this);
        }
        let Some(p) = proc_of(this) else { return true };
        let mut last = this.win().area_to_draw_to();
        let args = WinProcRects::new(cell(last), cell(Rect::new(0, 0, 0, 0)));
        let mut m = Message::new(msg_type::PAINT, 0, 0, 0).with_payload(WinPayload::Rects(args.clone()));
        let handled = p.do_win_proc_message(this.as_win(), &mut m);
        sync_paint_area(this, &args, &mut last);
        if !handled && let Some(q) = proc_of(this) {
            q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, m.p3, m.obj.as_ref());
            sync_paint_area(this, &args, &mut last);
        }
        m.msg_type = msg_type::PAINT_END;
        // The binary calls DoWinProcMessage here without checking the
        // procedure (a null dereference when it is gone); here nothing.
        let Some(p) = proc_of(this) else { return true };
        let handled = p.do_win_proc_message(this.as_win(), &mut m);
        sync_paint_area(this, &args, &mut last);
        if !handled && let Some(q) = proc_of(this) {
            q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, m.p3, m.obj.as_ref());
            sync_paint_area(this, &args, &mut last);
        }
        true
    }

    /// Only in Avenue (live play, [`crate::win::redraw_skip`]): without a window procedure, [`on_paint`] is the
    /// default paint, a pure function of the `WinGen` flags, the background bitmap and its blit type and the fill
    /// colour (hashed into `h`) besides the window's own state; with `NO_PAINT` it draws nothing. A window procedure
    /// may draw anything in its paint messages, so with one the paint is pure only when the procedure declares its
    /// answers to them pure ([`WinProcInterface::paint_state`], which hashes its own inputs); the procedure's
    /// identity is hashed too, so setting another one plots the window again.
    pub fn paint_state(this: &dyn WinGenInterface, h: &mut std::hash::DefaultHasher) -> bool {
        use std::hash::Hash;
        match proc_of(this) {
            Some(p) => {
                if !p.paint_state(h) {
                    return false;
                }
                (Rc::as_ptr(&p).cast::<()>() as usize).hash(h);
            }
            None => 0usize.hash(h),
        }
        let g = this.win_gen();
        g.rd(|s| (s.flags, s.blt_type)).hash(h);
        this.get_fill_color_rgb().hash(h);
        match g.bitmap.borrow().as_ref() {
            Some(b) => crate::win::redraw_skip::hash_buffer(b, h),
            None => 0usize.hash(h),
        }
        true
    }

    /// Uses the draw context without checking for it. If there is none, nothing is drawn here.
    fn paint_default(this: &dyn WinGenInterface) {
        let g = this.win_gen();
        let Some(dc) = this.win().draw_context_ref() else { return };
        let area = this.win().area_to_draw_to();
        let flags = g.rd(|s| s.flags);
        let bmp = g.bitmap.borrow().clone();
        match bmp {
            Some(b) => {
                if flags & gen_flag::NO_FILL == 0 {
                    match g.rd(|s| s.blt_type) {
                        blt_type::EDGE => {
                            let tile = Rect::new(0, 0, (b.width() / 3).cast_signed(), (b.height() / 3).cast_signed());
                            draw_support::draw_blt_edge(dc.as_ref(), &b, &tile, &area, true);
                        }
                        blt_type::STRETCH => {
                            let src = b.get_buffer_area();
                            dc.blt(&b, &src, &area);
                        }
                        blt_type::TILED => {
                            let src = b.get_buffer_area();
                            dc.blt_tiled(&b, &src, &area, 0, 0);
                        }
                        _ => {}
                    }
                }
                if g.rd(|s| s.flags) & gen_flag::NO_OUTLINE == 0 {
                    draw_support::draw_3d_rectangle_outline(dc.as_ref(), &area, OUTLINE_LIGHT, OUTLINE_DARK);
                }
            }
            None => {
                if flags & gen_flag::NO_OUTLINE == 0 {
                    if flags & gen_flag::NO_FILL != 0 {
                        draw_support::draw_3d_rectangle_outline(dc.as_ref(), &area, OUTLINE_LIGHT, OUTLINE_DARK);
                    } else {
                        let c = this.get_fill_color_rgb();
                        draw_support::draw_raised_rect(dc.as_ref(), &area, c, true, true);
                    }
                } else if flags & gen_flag::NO_FILL == 0 {
                    let c = this.get_fill_color_rgb();
                    dc.set_color(c);
                    dc.fill(&area);
                }
            }
        }
    }

    /// RELAYOUT for this window's ID runs `on_layout` and returns true; RELAYOUT for another ID returns false. Without a procedure, the base window handler is used.
    /// Mouse messages (7..=14) go to the procedure's handler, then to the window message handler with the message's fields, and always on to the base handler, whatever the procedure answered. Other messages: if the procedure handles the message, returns true; else if the window message handler handles it, returns true; else the base handler runs.
    /// The window is kept alive while the procedure calls run.
    pub fn do_message(this: &dyn WinGenInterface, m: &mut Message) -> bool {
        if m.msg_type == msg_type::RELAYOUT {
            if m.p1 != u64::from(WinInterface::get_id(this.win())) {
                return false;
            }
            on_layout(this);
            return true;
        }
        let Some(p) = proc_of(this) else {
            return win::base::do_message(this.as_win(), m);
        };
        let _keep = this.win().this();
        if m.msg_type.wrapping_sub(msg::MOUSE_DOWN_L) <= 7 {
            if !p.do_win_proc_message(this.as_win(), m)
                && let Some(q) = proc_of(this)
            {
                q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, m.p3, m.obj.as_ref());
            }
            return win::base::do_message(this.as_win(), m);
        }
        if p.do_win_proc_message(this.as_win(), m) {
            return true;
        }
        match proc_of(this) {
            None => win::base::do_message(this.as_win(), m),
            Some(q) => {
                if q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, m.p3, m.obj.as_ref()) {
                    true
                } else {
                    win::base::do_message(this.as_win(), m)
                }
            }
        }
    }

    /// With `DEFAULT_KEYS`, ESC or Alt+F4 closes the window via `kill_self(ID_CLOSE)` and returns true. A modal window returns false. Otherwise returns the result of sending key-down (5) to the notification target.
    pub fn on_key_down(this: &dyn WinGenInterface, key: u32, flags: u32) -> bool {
        if this.win_gen().rd(|s| s.flags) & gen_flag::DEFAULT_KEYS != 0
            && (key == vk::ESCAPE || (key == vk::F4 && flags & key_flags::ALT != 0))
        {
            kill_self(this, ID_CLOSE.cast_signed());
            return true;
        }
        if this.get_flag(MODAL) {
            return false;
        }
        match this.win().notification_target() {
            Some(nt) => this.send_msg5(&nt, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }

    /// A modal window posts a message to the window manager that ends the modal with the code. Otherwise, a message is posted to the parent asking it to delete this window as a child. Returns true.
    pub fn kill_self(this: &dyn WinGenInterface, code: i32) -> bool {
        if this.get_flag(MODAL) {
            if let Some(m) = this.win().wm() {
                let me = this.as_igz_win();
                m.win_msg_post(msg::END_MODAL, handle_of(me.as_ref()), i64::from(code).cast_unsigned());
            }
            return true;
        }
        let parent = this.win().parent();
        let me = this.as_igz_win();
        this.post_msg5(parent.as_ref(), msg::CHILD_DELETE, handle_of(me.as_ref()), 0, 0);
        true
    }

    /// A modal window returns false. Otherwise returns the result of sending key-up (6) to the notification target.
    pub fn on_key_up(this: &dyn WinGenInterface, key: u32, flags: u32) -> bool {
        if this.get_flag(MODAL) {
            return false;
        }
        match this.win().notification_target() {
            Some(nt) => this.send_msg5(&nt, msg::KEY_UP, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }

    /// The drag mode comes from `calc_size_mode`. For a non-zero mode, captures the mouse and records the mouse-down offset (x, y); mode 0 means no capture. Returns true.
    pub fn on_mouse_down_l(this: &dyn WinGenInterface, x: i32, y: i32, _flags: u32) -> bool {
        let g = this.win_gen();
        let mode = calc_size_mode(this, x, y);
        g.upd_with(mode, |s, v| s.drag_mode = v);
        if mode == 0 {
            return true;
        }
        let captured = match (this.win().wm(), this.win().this()) {
            (Some(m), Some(me)) => m.set_capture(Some(&me)),
            _ => false,
        };
        if !captured {
            g.upd_with(0, |s, v| s.drag_mode = v);
            return true;
        }
        this.win().set_mouse_down_offset(x, y);
        true
    }

    /// Returns 0 inside the user area (edges included).
    /// For SIZEABLE windows, the gutter zones return sizing modes: left column 6/2/8, right column 7/3/9, top 4, bottom 5.
    /// For MOVEABLE windows: without a title bar, returns 1; inside the title bar's area (edges included) returns 1; otherwise returns the zone.
    pub fn calc_size_mode(this: &dyn WinGenInterface, x: i32, y: i32) -> i32 {
        let g = this.win_gen();
        let ua = g.user_area.get();
        if ua.left <= x && ua.top <= y && ua.right >= x && ua.bottom >= y {
            return size_mode::NONE;
        }
        let (gh, gv) = (g.gh(), g.gv());
        let mut mode = size_mode::NONE;
        if g.rd(|s| s.flags) & gen_flag::SIZEABLE != 0 {
            if gh > x {
                mode = if gv > y {
                    size_mode::TOP_LEFT
                } else if this.get_h().wrapping_sub(gv) < y {
                    size_mode::BOTTOM_LEFT
                } else {
                    size_mode::LEFT
                };
            } else if this.get_w().wrapping_sub(gh) < x {
                mode = if gv > y {
                    size_mode::TOP_RIGHT
                } else if this.get_h().wrapping_sub(gv) < y {
                    size_mode::BOTTOM_RIGHT
                } else {
                    size_mode::RIGHT
                };
            } else if gv > y {
                mode = size_mode::TOP;
            } else {
                mode = if this.get_h().wrapping_sub(gv) < y { size_mode::BOTTOM } else { size_mode::NONE };
            }
        }
        if g.rd(|s| s.flags) & gen_flag::MOVEABLE == 0 {
            return mode;
        }
        let tb = g.title_bar.borrow().clone();
        let Some(tb) = tb else { return size_mode::MOVE };
        let a = tb.get_area();
        if a.left > x || a.top > y || a.right < x {
            return mode;
        }
        if a.bottom < y { mode } else { size_mode::MOVE }
    }

    /// Without a drag in progress, returns false. Otherwise ends the drag, releases mouse capture, and returns true.
    pub fn on_mouse_up_l(this: &dyn WinGenInterface, _x: i32, _y: i32, _flags: u32) -> bool {
        let g = this.win_gen();
        if g.rd(|s| s.drag_mode) == 0 {
            return false;
        }
        g.upd_with(0, |s, v| s.drag_mode = v);
        if let (Some(m), Some(me)) = (this.win().wm(), this.win().this()) {
            m.release_capture(Some(&me));
        }
        true
    }

    /// While dragging, the offset from the mouse-down point moves the edges of the relative area the mode names (MOVE moves all four). The right and bottom edge modes also move the stored down point. Sets the new area, then invalidates all parents for MOVE, otherwise the window and its parents.
    /// When not dragging, with MOVEABLE | SIZEABLE and a cursor manager: if the zone under the cursor changed, sets its cursor (CURSOR_* ids, 17 when missing). MOVE uses cursor 1; no zone uses the window's own cursor or cursor 1. Returns true.
    pub fn on_mouse_move(this: &dyn WinGenInterface, x: i32, y: i32, _flags: u32) -> bool {
        let g = this.win_gen();
        let drag = g.rd(|s| s.drag_mode);
        if drag == 0 {
            let mode = calc_size_mode(this, x, y);
            if g.rd(|s| s.flags) & 3 != 3 || g.rd(|s| s.hover_mode) == mode {
                return true;
            }
            let Some(cm) = this.win().wm().and_then(|m| m.get_cursor_manager()) else { return true };
            g.upd_with(mode, |s, v| s.hover_mode = v);
            let id = match mode {
                size_mode::LEFT | size_mode::RIGHT => Some(CURSOR_SIZE_WE),
                size_mode::TOP | size_mode::BOTTOM => Some(CURSOR_SIZE_NS),
                size_mode::TOP_LEFT | size_mode::BOTTOM_RIGHT => Some(CURSOR_SIZE_NWSE),
                size_mode::TOP_RIGHT | size_mode::BOTTOM_LEFT => Some(CURSOR_SIZE_NESW),
                _ => None,
            };
            let cursor = if let Some(id) = id {
                cm.get_cursor(id).or_else(|| cm.get_cursor(CURSOR_FALLBACK))
            } else {
                let own = if mode == size_mode::MOVE { None } else { g.cursor.borrow().clone() };
                own.or_else(|| cm.get_cursor(CURSOR_ARROW))
            };
            if let Some(c) = cursor {
                cgzwin_set_cursor(this.as_win(), Some(c), true);
            }
            return true;
        }
        let (ox, oy) = this.win().mouse_down_offset();
        let dx = x.wrapping_sub(ox);
        let dy = y.wrapping_sub(oy);
        let mut r = this.get_area();
        let (mut nox, mut noy) = (ox, oy);
        match drag {
            size_mode::MOVE => {
                r.left = r.left.wrapping_add(dx);
                r.top = r.top.wrapping_add(dy);
                r.right = r.right.wrapping_add(dx);
                r.bottom = r.bottom.wrapping_add(dy);
            }
            size_mode::LEFT => r.left = r.left.wrapping_add(dx),
            size_mode::TOP_LEFT => {
                r.left = r.left.wrapping_add(dx);
                r.top = r.top.wrapping_add(dy);
            }
            size_mode::TOP => r.top = r.top.wrapping_add(dy),
            size_mode::TOP_RIGHT => {
                r.top = r.top.wrapping_add(dy);
                r.right = r.right.wrapping_add(dx);
                nox = nox.wrapping_add(dx);
            }
            size_mode::RIGHT => {
                r.right = r.right.wrapping_add(dx);
                nox = nox.wrapping_add(dx);
            }
            size_mode::BOTTOM_LEFT => {
                r.left = r.left.wrapping_add(dx);
                r.bottom = r.bottom.wrapping_add(dy);
                noy = noy.wrapping_add(dy);
            }
            size_mode::BOTTOM => {
                r.bottom = r.bottom.wrapping_add(dy);
                noy = noy.wrapping_add(dy);
            }
            size_mode::BOTTOM_RIGHT => {
                r.right = r.right.wrapping_add(dx);
                r.bottom = r.bottom.wrapping_add(dy);
                nox = nox.wrapping_add(dx);
                noy = noy.wrapping_add(dy);
            }
            _ => return true,
        }
        if (nox, noy) != (ox, oy) {
            this.win().set_mouse_down_offset(nox, noy);
        }
        this.set_area(r.left, r.top, r.right, r.bottom);
        if g.rd(|s| s.drag_mode) == size_mode::MOVE {
            invalidate_all_parents(this.as_win());
            return true;
        }
        this.invalidate_self_and_parents();
        true
    }

    /// A button activation from `ID_CLOSE_2` or `ID_CLOSE` (comparing p as 64 bits) closes the window via `kill_self` with that ID and returns true. Anything else returns false.
    pub fn on_command(this: &dyn WinGenInterface, code: u32, p: u64) -> bool {
        if code != NOTIFY_BUTTON_ACTIVATED {
            return false;
        }
        let id = if p == u64::from(ID_CLOSE_2) {
            ID_CLOSE_2
        } else if p == u64::from(ID_CLOSE) {
            ID_CLOSE
        } else {
            return false;
        };
        kill_self(this, id.cast_signed());
        true
    }

    /// Returns whether any bits in the mask are set.
    pub fn get_win_gen_flag(this: &dyn WinGenInterface, mask: u32) -> bool {
        this.win_gen().rd(|s| s.flags) & mask != 0
    }

    /// Sets or clears the bits. With a title bar, the title-bar flags follow: 0x10 → 1, 0x40 → 2, 0x20 → 4, 0x100 → 0x100, 0x400 → 0x200, 0x200 → 0x400.
    /// `SIDE_BAR` creates or removes the side bar. `NO_TITLE_BAR` destroys or creates the title bar. Both then recompute the user area and run `on_layout`. Returns true.
    pub fn set_win_gen_flag(this: &dyn WinGenInterface, gen_flag: u32, on: bool) -> bool {
        let g = this.win_gen();
        let f = g.rd(|s| s.flags);
        g.upd_with(if on { f | gen_flag } else { !gen_flag & f }, |s, v| s.flags = v);
        let tb = g.title_bar.borrow().clone();
        if let Some(tb) = tb {
            let tf = match gen_flag {
                gen_flag::CLOSE_VISIBLE => Some(title_flag::CLOSE_VISIBLE),
                gen_flag::GOBACK_VISIBLE => Some(title_flag::GOBACK_VISIBLE),
                gen_flag::MINMAX_VISIBLE => Some(title_flag::MINMAX_VISIBLE),
                gen_flag::CLOSE_DISABLED => Some(title_flag::CLOSE_DISABLED),
                gen_flag::MINMAX_DISABLED => Some(title_flag::MINMAX_DISABLED),
                gen_flag::GOBACK_DISABLED => Some(title_flag::GOBACK_DISABLED),
                _ => None,
            };
            if let Some(tf) = tf {
                tb.set_title_bar_flag(tf, on);
                return true;
            }
        }
        match gen_flag {
            gen_flag::SIDE_BAR => {
                if on {
                    create_side_bar(this);
                } else if let Some(side) = this.get_child_window_from_id(ID_SIDE_BAR) {
                    this.child_delete(&side);
                }
            }
            gen_flag::NO_TITLE_BAR => {
                if on {
                    destroy_title_bar(this);
                } else {
                    create_title_bar(this);
                }
            }
            _ => return true,
        }
        let (w, h) = (this.get_w(), this.get_h());
        g.user_area.set(calc_user_area(this, w, h));
        on_layout(this);
        true
    }

    /// Removes and releases the title bar (dropping it destroys it, with no separate shutdown). The minimum size becomes twice the gutters. The side bar, if any, moves to the top gutter. Returns true.
    pub fn destroy_title_bar(this: &dyn WinGenInterface) -> bool {
        let g = this.win_gen();
        let tb = g.title_bar.borrow().clone();
        let Some(tb) = tb else { return true };
        let tbw: WinRef = tb;
        this.child_remove(&tbw);
        *g.title_bar.borrow_mut() = None;
        drop(tbw);
        g.upd_with((g.gh() * 2, g.gv() * 2), |s, v| s.min_size = v);
        if let Some(side) = this.get_child_window_from_id(ID_SIDE_BAR) {
            let (gh, gv) = (g.gh(), g.gv());
            side.set_area(gh, gv, gh + BAR_SIZE, this.get_h().wrapping_sub(g.gv()));
        }
        true
    }

    /// Returns true when the side bar already exists. Otherwise adds a color bar `ID_SIDE_BAR` (size mode 4, outline 13) on the left edge, from the horizontal gutter to the title bar bottom minus 1 (or the vertical gutter), spanning 8 wide and down to the height minus the vertical gutter. Returns false if that fails.
    /// Then sends the side bar and the title bar to the back, with flag 0x800 set around the reorder. Returns true.
    pub fn create_side_bar(this: &dyn WinGenInterface) -> bool {
        let g = this.win_gen();
        if this.child_exists_id(ID_SIDE_BAR) {
            return true;
        }
        let tb = g.title_bar.borrow().clone();
        let top = match tb.as_ref() {
            Some(tb) => tb.get_b().wrapping_sub(1),
            None => g.gv(),
        };
        let bottom = this.get_h().wrapping_sub(g.gv());
        let gh = g.gh();
        let r = Rect::new(gh, top, gh + BAR_SIZE, bottom);
        if !this.add_color_bar(ID_SIDE_BAR, SIDE_BAR_SIZE_MODE, SIDE_BAR_OUTLINE, &r) {
            return false;
        }
        let Some(side) = this.get_child_window_from_id(ID_SIDE_BAR) else { return true };
        side.set_flag(SORTABLE, true);
        this.child_to_back(&side);
        side.set_flag(SORTABLE, false);
        let tb = g.title_bar.borrow().clone();
        if let Some(tb) = tb {
            let tbw: WinRef = tb;
            tbw.set_flag(SORTABLE, true);
            this.child_to_back(&tbw);
            tbw.set_flag(SORTABLE, false);
        }
        true
    }

    pub fn get_user_area(this: &dyn WinGenInterface) -> Rect {
        this.win_gen().user_area.get()
    }

    /// Stores the user area without layout. Returns true.
    pub fn set_user_area(this: &dyn WinGenInterface, r: &Rect) -> bool {
        this.win_gen().user_area.set(*r);
        true
    }

    /// Does nothing when the procedure is unchanged. The old procedure receives DETACH, then the current procedure's window message handler gets the message with its fields, and its reference is released.
    /// The new procedure is stored with a reference taken, receives ATTACH, then RELAYOUT on the same message (each: procedure message handler, then window message handler). Returns true.
    // Callers outside this crate pass the procedure by value.
    #[allow(clippy::needless_pass_by_value, reason = "public API shared with other crates; signature kept")]
    pub fn set_win_proc(this: &dyn WinGenInterface, p: Option<Rc<dyn WinProcInterface>>) -> bool {
        let g = this.win_gen();
        let cur = proc_of(this);
        if same_rc(cur.as_ref(), p.as_ref()) {
            return true;
        }
        if let Some(old) = cur {
            let mut m = Message::new(msg_type::DETACH, 0, 0, 0);
            if !old.do_win_proc_message(this.as_win(), &mut m)
                && let Some(q) = proc_of(this)
            {
                q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, m.p3, m.obj.as_ref());
            }
            // winProc->Release() on the field as it is now.
            let released = g.win_proc.borrow_mut().take();
            drop(released);
        }
        *g.win_proc.borrow_mut() = p.clone();
        if p.is_none() {
            return true;
        }
        let mut m = Message::new(msg_type::ATTACH, 0, 0, 0);
        // The binary calls the field's DoWinProcMessage without checking it
        // (it was just set).
        if let Some(c) = proc_of(this)
            && !c.do_win_proc_message(this.as_win(), &mut m)
            && let Some(q) = proc_of(this)
        {
            q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, m.p3, m.obj.as_ref());
        }
        m.msg_type = msg_type::RELAYOUT;
        if let Some(c) = proc_of(this)
            && !c.do_win_proc_message(this.as_win(), &mut m)
            && let Some(q) = proc_of(this)
        {
            q.do_win_msg(this.as_win(), m.msg_type, m.p1, m.p2, m.p3, m.obj.as_ref());
        }
        true
    }

    pub fn get_win_proc(this: &dyn WinGenInterface) -> Option<Rc<dyn WinProcInterface>> {
        proc_of(this)
    }

    /// Queries the procedure for the given interface; None without a procedure.
    pub fn get_win_proc_as(this: &dyn WinGenInterface, iid: u32) -> Option<Rc<dyn WinProcInterface>> {
        proc_of(this).filter(|p| p.query_interface(iid))
    }

    /// Forwards to the procedure setter.
    pub fn set_user_target(this: &dyn WinGenInterface, p: Option<Rc<dyn WinProcInterface>>) -> bool {
        this.set_win_proc(p)
    }

    /// Does nothing when both are unchanged. Otherwise stores both, taking a reference on the new bitmap and releasing the old one.
    pub fn set_background_bitmap_typed(this: &dyn WinGenInterface, t: u32, b: Option<Rc<dyn BufferInterface>>) -> bool {
        let g = this.win_gen();
        let same = same_rc(g.bitmap.borrow().as_ref(), b.as_ref());
        if same && g.rd(|s| s.blt_type) == t {
            return true;
        }
        let old = std::mem::replace(&mut *g.bitmap.borrow_mut(), b);
        drop(old);
        g.upd_with(t, |s, v| s.blt_type = v);
        true
    }

    pub fn get_background_bitmap_typed(this: &dyn WinGenInterface) -> (u32, Option<Rc<dyn BufferInterface>>) {
        let g = this.win_gen();
        (g.rd(|s| s.blt_type), g.bitmap.borrow().clone())
    }

    /// Does nothing when unchanged.
    pub fn set_background_bitmap(this: &dyn WinGenInterface, b: Option<Rc<dyn BufferInterface>>) -> bool {
        let g = this.win_gen();
        if same_rc(g.bitmap.borrow().as_ref(), b.as_ref()) {
            return true;
        }
        let old = std::mem::replace(&mut *g.bitmap.borrow_mut(), b);
        drop(old);
        true
    }

    /// Returns the bitmap with an added reference, taken without a null check. None when no bitmap is set.
    pub fn get_background_bitmap(this: &dyn WinGenInterface) -> Option<Rc<dyn BufferInterface>> {
        this.win_gen().bitmap.borrow().clone()
    }

    pub fn set_background_blit_type(this: &dyn WinGenInterface, t: u32) -> bool {
        this.win_gen().upd_with(t, |s, v| s.blt_type = v);
        true
    }

    pub fn get_background_blit_type(this: &dyn WinGenInterface) -> u32 {
        this.win_gen().rd(|s| s.blt_type)
    }

    /// Index 0 sets the user data value; other indices return false.
    pub fn set_user_data_at(this: &dyn WinGenInterface, index: u32, v: u32) -> bool {
        if index != 0 {
            return false;
        }
        this.set_user_data(v)
    }

    /// Index 0 returns the user data value; other indices return None.
    pub fn get_user_data_at(this: &dyn WinGenInterface, index: u32) -> Option<u32> {
        if index != 0 {
            return None;
        }
        Some(this.get_user_data())
    }

    pub fn set_user_data(this: &dyn WinGenInterface, v: u32) -> bool {
        this.win_gen().upd_with(v, |s, v| s.user_data = v);
        true
    }

    pub fn get_user_data(this: &dyn WinGenInterface) -> u32 {
        this.win_gen().rd(|s| s.user_data)
    }

    /// Removes any existing object under the key, then stores the new object under it, if one is given.
    pub fn set_user_object(this: &dyn WinGenInterface, key: u32, obj: Option<UserObject>) {
        this.remove_user_data(key);
        if let Some(o) = obj {
            this.win_gen().user_objects.borrow_mut().entry(key).or_insert(o);
        }
    }

    /// Queries the object under the key for the interface. None when the key is absent.
    pub fn get_user_object(this: &dyn WinGenInterface, key: u32, iid: u32) -> Option<framework::DynObj> {
        let o = this.win_gen().user_objects.borrow().get(&key).cloned()?;
        o.by_id(iid)
    }

    pub fn remove_user_data(this: &dyn WinGenInterface, key: u32) {
        let o = this.win_gen().user_objects.borrow_mut().remove(&key);
        drop(o);
    }

    /// Stores the gutters without layout. Returns true.
    pub fn set_gutters2(this: &dyn WinGenInterface, h: u8, v: u8) -> bool {
        this.win_gen().upd_with((h, v), |s, v| s.gutters = v);
        true
    }

    pub fn get_gutters2(this: &dyn WinGenInterface) -> (i32, i32) {
        let g = this.win_gen();
        (g.gh(), g.gv())
    }

    /// Sets the gutters from the left and top values (as u8). The right and bottom values are ignored.
    pub fn set_gutters4(this: &dyn WinGenInterface, l: i8, t: i8, _r: i8, _b: i8) -> bool {
        this.set_gutters2(l.cast_unsigned(), t.cast_unsigned())
    }

    /// Returns the gutters as (horizontal, vertical, horizontal, vertical).
    pub fn get_gutters4(this: &dyn WinGenInterface) -> (i32, i32, i32, i32) {
        let g = this.win_gen();
        (g.gh(), g.gv(), g.gh(), g.gv())
    }

    /// Returns false when a child already has the ID. Otherwise creates a flat-rect child from the component manager; if none is available, returns true without adding anything.
    /// Sets its ID, area, and fill and outline colors to the defaults, clears flag 0x800, and sets its size mode and outline flags (as u8). Adds it as a child and returns true. If adding fails, destroys it and returns false.
    pub fn add_color_bar(this: &dyn WinGenInterface, id: u32, size_mode: i32, outline: i32, r: &Rect) -> bool {
        if this.child_exists_id(id) {
            return false;
        }
        let Some(w) = com::get_class_object(flat_rect::CLSID_GZWINFLATRECT, flat_rect::IID_IGZWINFLATRECT)
            .and_then(|o| o.as_win())
        else {
            return true;
        };
        let Some(fr) = flat_rect::as_flat_rect(&*w) else { return true };
        w.set_id(id);
        w.set_area(r.left, r.top, r.right, r.bottom);
        let (fill, outline_color) = match services::wcm() {
            Some(wcm) => (wcm.default_color(COLOR_BAR_FILL), wcm.default_color(COLOR_BAR_OUTLINE)),
            None => (0, 0),
        };
        w.set_flag(SORTABLE, false);
        w.set_fill_color_native(fill);
        fr.set_outline_color_native(u32::from(outline_color.trunc::<u16>()));
        fr.set_size_mode(i32::from(size_mode.trunc::<u8>()));
        fr.set_outline_flags(i32::from(outline.trunc::<u8>()));
        if this.child_add(&w) {
            return true;
        }
        if let Some(m) = this.get_window_manager() {
            m.destroy_window(&w);
        }
        false
    }

    /// Adds a horizontal divider color bar (size mode 3, outline 14) at height y. It starts at the left gutter (plus 8 when a side bar exists, minus 1), ends at the right gutter, and is 8 tall. Returns the result of adding it.
    pub fn add_divider_h(this: &dyn WinGenInterface, id: u32, y: i32) -> bool {
        let g = this.win_gen();
        let gh = g.gh();
        let l = if g.rd(|s| s.flags) & gen_flag::SIDE_BAR == 0 { gh } else { gh + BAR_SIZE } - 1;
        let r = Rect::new(l, y, this.get_w().wrapping_sub(gh), y.wrapping_add(BAR_SIZE));
        this.add_color_bar(id, DIVIDER_SIZE_MODE, DIVIDER_OUTLINE, &r)
    }

    /// Deletes the child window with the given ID.
    pub fn remove_color_bar(this: &dyn WinGenInterface, id: u32) -> bool {
        match this.get_child_window_from_id(id) {
            Some(c) => {
                this.child_delete(&c);
                true
            }
            None => false,
        }
    }

    /// Replaces the window's own cursor. While a size cursor is showing, that is all. Otherwise forwards to the base window's cursor setter.
    pub fn set_cursor(this: &dyn WinGenInterface, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        let g = this.win_gen();
        let same = same_rc(g.cursor.borrow().as_ref(), cursor.as_ref());
        if !same {
            let old = std::mem::replace(&mut *g.cursor.borrow_mut(), cursor.clone());
            drop(old);
        }
        if g.rd(|s| s.hover_mode) != 0 {
            return false;
        }
        cgzwin_set_cursor(this.as_win(), cursor, update)
    }

    /// Callback for each child during Init and `SetArea`: auto-sizes the flat-rect child to the parent's area, inset by the horizontal and vertical gutters. Returns the result.
    pub fn enum_flat_rects(parent: &dyn WinInterface, child: &WinRef, packed: u32) -> bool {
        let gh = (packed >> 16).cast_signed();
        let gv = i32::from(packed.trunc::<u16>());
        let r = Rect::new(gh, gv, parent.get_w().wrapping_sub(gh), parent.get_h().wrapping_sub(gv));
        match flat_rect::as_flat_rect(&**child) {
            Some(fr) => fr.auto_size(&r),
            None => false,
        }
    }

    /// Teardown: shuts down the window, releases the user objects and the cursor, then tears down the base window.
    pub fn destroy(this: &dyn WinGenInterface) {
        shutdown(this);
        let g = this.win_gen();
        let objs = std::mem::take(&mut *g.user_objects.borrow_mut());
        drop(objs);
        let c = g.cursor.borrow_mut().take();
        drop(c);
    }
}

impl WinInterface for WinGen {
    // Interface lookup, checked in a fixed order; unmatched ids fall through to the base window's lookup.
    crate::win_interface_ids! { WinGen { dyn WinGenInterface } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinGenInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Gen(self))
    }
    crate::impl_win_plumbing!(win);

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
        base::set_area(self, l, t, r, b);
    }
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        base::is_point_in_window_screen_coordinates(self, x, y)
    }
    fn set_caption(&self, caption: &str) {
        base::set_caption(self, caption);
    }
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        base::set_cursor(self, cursor, update)
    }
    fn on_paint(&self) -> bool {
        base::on_paint(self)
    }
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        base::paint_state(self, h)
    }
    fn is_point_in_window_window_coordinates(&self, x: i32, y: i32) -> bool {
        base::is_point_in_window_window_coordinates(self, x, y)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        base::on_key_up(self, key, flags)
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

impl WinGenInterface for WinGen {
    fn win_gen(&self) -> &WinGen {
        self
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

impl Drop for WinGen {
    /// ~WinGen: with the WinGen vtable (a derived class's Drop has
    /// run already), then ~Window (the `Window` field).
    fn drop(&mut self) {
        base::destroy(self);
    }
}

/// The interface lookup (WinGenInterface) as the interface: WinGen or a derived class that declares the
/// face ([`win_interface_ids!`](crate::win_interface_ids)). The `Rc` is the `AddRef` of the original's
/// The interface lookup.
pub fn as_win_gen(w: &dyn WinInterface) -> Option<Rc<dyn WinGenInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_gen_win())
}

/// Queries a window for the window-generator interface and returns an owned reference to it, which the caller keeps alive. For example, the 3D view's GUI setup passes the news ticker on to its window proc this way.
pub fn as_win_gen_rc(w: &WinRef) -> Option<Rc<dyn WinGenInterface>> {
    as_win_gen(&**w)
}

/// The concrete [`WinGen`] behind a window, when the window is one.
pub fn as_gen(w: &dyn WinInterface) -> Option<&WinGen> {
    crate::win_class_as!(w, Gen)
}

// ---------------------------------------------------------------------------
// WinGenTitleBar
// ---------------------------------------------------------------------------

/// The title bar interface, `WinGenTitleBarInterface` (IID 935880452).
pub trait WinGenTitleBarInterface {
    /// Gets the caption as drawn (cut to fit, with the ellipsis); false once Shutdown freed it.
    fn get_display_caption(&self) -> Option<String>;
    /// Gets the four gutters as ints: (4, 4, 4, 4).
    fn get_gutters(&self) -> (i32, i32, i32, i32);
    /// Returns the title font queried for the given interface id, or None when there is no font.
    fn get_title_font(&self, iid: u32) -> Option<Rc<dyn FontInterface>>;
}
framework::interface_id!(dyn WinGenTitleBarInterface = IID_IGZWINGENTITLEBAR);

/// `WinGenTitleBar`: a `WinFlatRect` plus the fields that follow it.
pub struct WinGenTitleBar {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<TitleBarState>,
    /// The WinFlatRect part (Window at +0, the flat-rect fields).
    pub fr: WinFlatRect,
    /// The title font (`AddRef`'d).
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The caption text, a heap string made by the constructor and freed by Shutdown:
    /// None afterwards. Bytes, as the fonts measure them.
    display_caption: RefCell<Option<Vec<u8>>>,
    /// The close button (a window button).
    close_btn: RefCell<Option<WinRef>>,
    /// The min/max button.
    minmax_btn: RefCell<Option<WinRef>>,
    /// The go-back button.
    goback_btn: RefCell<Option<WinRef>>,
}

/// Plain-data state of [`WinGenTitleBar`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct TitleBarState {
    /// Title bar flags (set to 0 by the constructor).
    flags: u32,
    /// The caption colour (`Paint` with `CAPTION_COLOR`; nothing sets it).
    caption_color: u32,
    /// The caption position (`AutoSize`).
    text_pos: (i32, i32),
    /// The right limit of the caption (`place_controls`: the left edge of the leftmost visible
    /// button).
    text_limit: i32,
}

impl TitleBarState {
    fn new() -> Self {
        Self { flags: 0, caption_color: 0, text_pos: (0, 0), text_limit: 0 }
    }
}

impl WinGenTitleBar {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&TitleBarState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut TitleBarState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

impl WinGenTitleBar {
    /// Creates a new title bar window.
    pub fn new() -> Rc<WinGenTitleBar> {
        win::finish_new(WinGenTitleBar {
            fr: WinFlatRect::new_data(),
            st: RefCell::new(TitleBarState::new()),
            font: RefCell::new(None),
            display_caption: RefCell::new(Some(Vec::new())),
            close_btn: RefCell::new(None),
            minmax_btn: RefCell::new(None),
            goback_btn: RefCell::new(None),
        })
    }

    /// The flags word.
    pub fn title_flags(&self) -> u32 {
        self.rd(|s| s.flags)
    }
    /// The title font.
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }
    /// The caption position.
    pub fn text_pos(&self) -> (i32, i32) {
        self.rd(|s| s.text_pos)
    }
    /// The caption limit.
    pub fn text_limit(&self) -> i32 {
        self.rd(|s| s.text_limit)
    }
    /// The close button.
    pub fn close_button(&self) -> Option<WinRef> {
        self.close_btn.borrow().clone()
    }
    /// The min/max button.
    pub fn minmax_button(&self) -> Option<WinRef> {
        self.minmax_btn.borrow().clone()
    }
    /// The go-back button.
    pub fn goback_button(&self) -> Option<WinRef> {
        self.goback_btn.borrow().clone()
    }

    /// Initialises the title bar. Returns true straight away if already initialised, and false without a WCM.
    /// The title font is a system font (id -491698809, or 1754676300 as fallback). The button strip is the system bitmap -491698807; if that is unavailable, a 64x64 graphic-system buffer filled with 0xFFFFFFFF is used, and the call fails if that cannot be made.
    /// Three buttons (close, go-back, min/max) are created from frame rects of the strip's width and a quarter of its height, stacked one frame down each. Each is shown or enabled according to the title bar flags, and the call fails if one cannot be made.
    /// Then the base window is initialised and the result is true.
    fn init_impl(&self) -> bool {
        if self.get_flag(INITIALIZED) {
            return true;
        }
        let Some(wcm) = services::wcm() else { return false };
        let font = wcm.system_font(FONT_TITLE).or_else(|| wcm.system_font(FONT_TITLE_FALLBACK));
        self.set_title_font(font);
        let strip: Rc<dyn BufferInterface> = if let Some(b) = wcm.system_bmp(BMP_TITLE_BUTTONS) {
            b
        } else {
            let Some(gs) = services::gs() else { return false };
            let Some(b) = gs.create_buffer() else { return false };
            let ok = b.init(FALLBACK_STRIP_SIZE, FALLBACK_STRIP_SIZE, gs.get_screen_color_type())
                && b.lock(lock_flags::WRITE_DISCARD)
                && {
                    b.fill_all(0xFFFF_FFFF, None);
                    b.unlock(lock_flags::WRITE_DISCARD);
                    true
                };
            if !ok {
                return false;
            }
            b
        };
        let quarter = (strip.height() >> 2).cast_signed();
        let mut r = Rect::new(0, 0, strip.width().cast_signed(), quarter);
        let slots: [(&RefCell<Option<WinRef>>, u32, u32, u32); 3] = [
            (&self.close_btn, ID_CLOSE, title_flag::CLOSE_VISIBLE, title_flag::CLOSE_DISABLED),
            (&self.goback_btn, ID_GOBACK, title_flag::GOBACK_VISIBLE, title_flag::GOBACK_DISABLED),
            (&self.minmax_btn, ID_MINMAX, title_flag::MINMAX_VISIBLE, title_flag::MINMAX_DISABLED),
        ];
        for (i, (slot, id, vis, dis)) in slots.into_iter().enumerate() {
            if i > 0 {
                r.top = r.top.wrapping_add(quarter);
                r.bottom = r.bottom.wrapping_add(quarter);
            }
            let old = slot.borrow_mut().take();
            drop(old);
            if !self.create_and_add_sys_btn(id, &strip, &r, slot) {
                return false;
            }
            let b = slot.borrow().clone();
            if let Some(b) = b {
                b.set_flag(VISIBLE, self.rd(|s| s.flags) & vis != 0);
                b.set_flag(ENABLED, self.rd(|s| s.flags) & dis == 0);
            }
        }
        win::base::init(self);
        true
    }

    /// Does nothing if the font is unchanged. Otherwise stores the new font and invalidates the window and its parents. Returns true.
    pub fn set_title_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        if same_rc(self.font.borrow().as_ref(), font.as_ref()) {
            return true;
        }
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
        self.invalidate_self_and_parents();
        true
    }

    /// Creates a system button with the given id in the strip, at the given rect, and adds it as a child. Creation only happens when there is a strip and a WCM.
    /// If adding the child fails, the button is released, the slot is cleared, and false is returned.
    /// Notifications go to the title bar's parent window. The button's caption flag is turned off. Returns true.
    fn create_and_add_sys_btn(
        &self,
        id: u32,
        strip: &Rc<dyn BufferInterface>,
        rect: &Rect,
        slot: &RefCell<Option<WinRef>>,
    ) -> bool {
        let Some(wcm) = services::wcm() else { return false };
        let b = wcm.create_button_style(2, id, "", Some(strip.clone()), Some(rect), 0);
        *slot.borrow_mut() = b.clone();
        let Some(b) = b else { return false };
        if !self.child_add(&b) {
            *slot.borrow_mut() = None;
            return false;
        }
        let parent = self.win().parent();
        b.set_notification_target(parent.as_ref());
        if let Some(bi) = btn::as_btn(&*b) {
            bi.set_btn_flag(btn_flag::CAPTION, false);
        }
        true
    }

    /// Does nothing when not initialised. Otherwise releases the three buttons and the display caption string, hides the window, and releases the font, then invalidates the window and its parents.
    /// Then the base window is shut down. Returns true.
    fn shutdown_impl(&self) -> bool {
        if !self.get_flag(INITIALIZED) {
            return true;
        }
        for slot in [&self.close_btn, &self.minmax_btn, &self.goback_btn] {
            let b = slot.borrow_mut().take();
            drop(b);
        }
        *self.display_caption.borrow_mut() = None;
        self.hide_window();
        let had_font = self.font.borrow().is_some();
        if had_font {
            let f = self.font.borrow_mut().take();
            drop(f);
            self.invalidate_self_and_parents();
        }
        win::base::shutdown(self);
        true
    }

    fn clear_display(&self) {
        if let Some(s) = self.display_caption.borrow_mut().as_mut() {
            s.clear();
        }
    }

    /// Computes the on-screen caption by truncating the caption with an ellipsis so it fits the available width. The result is kept in the display caption.
    /// With no font, the display caption is emptied and false is returned. Captions shorter than 2 characters are kept as they are. If there is no room, or nothing fits, the display caption is emptied.
    /// If the whole caption fits, it is kept. Otherwise it is cut to what fits beside the ellipsis (the default ellipsis text, or "..."), trailing spaces and tabs are trimmed, and the ellipsis is appended. If the ellipsis alone does not fit, the display caption is emptied.
    /// Returns true. After shutdown nothing is done and the result is false.
    pub fn calc_display_caption(&self) -> bool {
        let caption = self.get_caption();
        {
            let mut dc = self.display_caption.borrow_mut();
            let Some(s) = dc.as_mut() else { return false };
            s.clear();
            s.extend_from_slice(caption.as_bytes());
        }
        let font = self.font.borrow().clone();
        let Some(font) = font else {
            self.clear_display();
            return false;
        };
        let text = self.display_caption.borrow().clone().unwrap_or_default();
        let len = text.len().trunc::<u32>();
        if len < 2 {
            return true;
        }
        // Signed comparison: there is no room when the limit is at or below the position.
        let (limit, x) = (self.rd(|s| s.text_limit), self.rd(|s| s.text_pos).0);
        if limit <= x {
            self.clear_display();
            return true;
        }
        let avail = limit.wrapping_sub(x);
        let mut out = 0u32;
        let n = font.calculate_chars_to_fit_in_width(&text, avail.cast_unsigned(), &mut out);
        if n == 0 {
            self.clear_display();
            return true;
        }
        if n >= len {
            return true;
        }
        let ellipsis =
            services::wcm().and_then(|w| w.default_text(TEXT_ELLIPSIS)).unwrap_or_else(|| DEFAULT_ELLIPSIS.to_string());
        let ew = font.get_string_width(ellipsis.as_bytes());
        // No room for the ellipsis when the available width is at or below its width.
        if avail <= ew {
            self.clear_display();
            return true;
        }
        let avail2 = avail.wrapping_sub(ew);
        let n2 = font.calculate_chars_to_fit_in_width(&text, avail2.cast_unsigned(), &mut out);
        let mut dc = self.display_caption.borrow_mut();
        if let Some(s) = dc.as_mut() {
            s.truncate(n2 as usize);
            while s.last().is_some_and(|&c| c == b' ' || c == b'\t') {
                s.pop();
            }
            s.extend_from_slice(ellipsis.as_bytes());
        }
        true
    }

    /// One step of `place_controls`: the button at the left of `x`,
    /// vertically centred, SetFlag(0x800) around `ChildToBack`; its new left.
    fn place_button(&self, b: &WinRef, x: i32) -> i32 {
        let nx = x.wrapping_sub(b.get_w());
        let ny = self.get_h().wrapping_sub(b.get_h()) / 2;
        b.win_move_to(nx, ny);
        b.set_flag(SORTABLE, true);
        self.child_to_back(b);
        b.set_flag(SORTABLE, false);
        b.get_l()
    }

    /// Lays out the visible buttons from the right edge (width - 4) leftwards, in the order close, go-back, min/max. When a slot is empty after an invisible button was seen, the previous button is kept and re-tested.
    /// The caption limit becomes the last left edge. When that limit is positive and has changed, the display caption is recalculated. Returns true.
    pub fn place_controls(&self) -> bool {
        let mut x = self.get_w().wrapping_sub(TITLE_GUTTER);
        let mut cur: Option<WinRef> = self.close_btn.borrow().clone();
        if let Some(b) = cur.clone()
            && b.get_flag(VISIBLE)
        {
            x = self.place_button(&b, x);
            cur = None;
        }
        let next = self.goback_btn.borrow().clone();
        if next.is_some() {
            cur = next;
        }
        if let Some(b) = cur.clone()
            && b.get_flag(VISIBLE)
        {
            x = self.place_button(&b, x);
            cur = None;
        }
        let next = self.minmax_btn.borrow().clone();
        if next.is_some() {
            cur = next;
        }
        if let Some(b) = cur
            && b.get_flag(VISIBLE)
        {
            x = self.place_button(&b, x);
        }
        let old = self.rd(|s| s.text_limit);
        self.upd_with(x, |s, v| s.text_limit = v);
        if x <= 0 || x == old {
            return true;
        }
        self.calc_display_caption();
        true
    }

    /// Minimum size is 128 wide. The height is at least the font's character height + 8, and at least the close button's height + 2.
    pub fn get_min_size(&self) -> (i32, i32) {
        let w = TITLE_MIN_SIZE.0;
        let mut h = TITLE_MIN_SIZE.1;
        let font = self.font.borrow().clone();
        if let Some(f) = font {
            let v = f.char_height(&[]).wrapping_add(8);
            if h < v {
                h = v;
            }
        }
        let close = self.close_btn.borrow().clone();
        if let Some(b) = close {
            let v = b.get_h().wrapping_add(2);
            if h < v {
                h = v;
            }
        }
        (w, h)
    }

    /// Flags 1, 2 and 4 show or hide the close, min/max, or go-back button respectively, then re-lay out the controls. Flags 0x100, 0x200 and 0x400 disable those same buttons.
    /// The flag bits are then set or cleared. Returns true.
    pub fn set_title_bar_flag(&self, title_flag: u32, on: bool) -> bool {
        let slot = match title_flag {
            title_flag::CLOSE_VISIBLE | title_flag::CLOSE_DISABLED => Some(&self.close_btn),
            title_flag::MINMAX_VISIBLE | title_flag::MINMAX_DISABLED => Some(&self.minmax_btn),
            title_flag::GOBACK_VISIBLE | title_flag::GOBACK_DISABLED => Some(&self.goback_btn),
            _ => None,
        };
        if let Some(slot) = slot {
            let b = slot.borrow().clone();
            if let Some(b) = b {
                if title_flag <= 0xFF {
                    b.set_flag(VISIBLE, on);
                    self.place_controls();
                } else {
                    b.set_flag(ENABLED, !on);
                }
            }
        }
        let f = self.rd(|s| s.flags);
        self.upd_with(if on { f | title_flag } else { f & !title_flag }, |s, v| s.flags = v);
        true
    }
}

impl WinInterface for WinGenTitleBar {
    // Answers the title bar's own interface id; otherwise defers to the flat-rect's lookup.
    crate::win_interface_ids! { WinGenTitleBar { dyn WinGenTitleBarInterface, dyn WinFlatRectInterface } }
    fn as_flat_rect_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinFlatRectInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::GenTitleBar(self))
    }
    crate::impl_win_plumbing!(fr.win);

    /// Passes messages to the parent window, with coordinates moved.
    fn do_message(&self, m: &mut Message) -> bool {
        flat_rect::base::do_message(self, m)
    }
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Sets the area through the base window. Re-lays out the buttons unless the size is unchanged.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        if r.wrapping_sub(l) == self.get_w() {
            let h = b.wrapping_sub(t);
            let oh = self.get_h();
            win::base::set_area(self, l, t, r, b);
            if h == oh {
                return;
            }
        } else {
            win::base::set_area(self, l, t, r, b);
        }
        self.place_controls();
    }
    /// Sets the caption through the base window, then recalculates the display caption.
    fn set_caption(&self, caption: &str) {
        win::base::set_caption(self, caption);
        self.calc_display_caption();
    }
    /// Paints the flat rect, then, if a font is set, draws the display caption at the window's left and top offset, in the caption colour, or in the default colour 0x8000000 when none is set.
    fn on_paint(&self) -> bool {
        flat_rect::base::on_paint(self);
        let font = self.font.borrow().clone();
        let Some(font) = font else { return true };
        let f = self.rd(|s| s.flags);
        let a = self.win().area_to_draw_to();
        let (tx, ty) = self.rd(|s| s.text_pos);
        let text = self.display_caption.borrow().clone().unwrap_or_default();
        let color = if f & title_flag::CAPTION_COLOR == 0 { FONT_OWN_COLOR } else { self.rd(|s| s.caption_color) };
        if let Some(target) = self.win().buffer_to_draw_to_ref() {
            font.draw_text_line(
                &target,
                tx.wrapping_add(a.left),
                ty.wrapping_add(a.top),
                &text,
                color,
                FONT_OWN_COLOR,
                None,
                None,
            );
        }
        true
    }

    /// Only in Avenue (live play): the paint is pure. Hashes everything it reads: the flat rectangle (outline
    /// flags, edge colours, fill colour), the title flags, the caption colour and position, the font and the
    /// caption as drawn (and the caption itself and its right limit, which make it).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        flat_rect::base::paint_state(self, h);
        self.rd(|s| (s.flags, s.caption_color, s.text_pos, s.text_limit)).hash(h);
        paint_hash::font(self.font.borrow().as_ref(), h);
        self.display_caption.borrow().hash(h);
        self.win().caption_string().hash(h);
        true
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        flat_rect::base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        flat_rect::base::on_key_up(self, key, flags)
    }
}

impl WinFlatRectInterface for WinGenTitleBar {
    fn flat_rect(&self) -> &WinFlatRect {
        &self.fr
    }
    fn as_flat_rect_dyn(&self) -> &dyn WinFlatRectInterface {
        self
    }
    /// Returns false when no font is set.
    /// Otherwise delegates to the flat-rect auto-size, raising the height to the minimum when it is lower. The caption is placed at x = 4, y = (h - char height) / 2. Returns true.
    fn auto_size(&self, r: &Rect) -> bool {
        let font = self.font.borrow().clone();
        let Some(font) = font else { return false };
        let (_mw, mh) = self.get_min_size();
        flat_rect::base::auto_size(self, r);
        if self.get_h() < mh {
            self.set_h(mh);
        }
        self.upd_with((TITLE_GUTTER, self.rd(|s| s.text_pos).1), |s, v| s.text_pos = v);
        let h = self.get_h();
        let ch = font.char_height(&[]);
        self.upd_with((TITLE_GUTTER, h.wrapping_sub(ch) / 2), |s, v| s.text_pos = v);
        true
    }
}

impl WinGenTitleBarInterface for WinGenTitleBar {
    fn get_display_caption(&self) -> Option<String> {
        self.display_caption.borrow().as_ref().map(|s| String::from_utf8_lossy(s).into_owned())
    }
    fn get_gutters(&self) -> (i32, i32, i32, i32) {
        (TITLE_GUTTER, TITLE_GUTTER, TITLE_GUTTER, TITLE_GUTTER)
    }
    fn get_title_font(&self, iid: u32) -> Option<Rc<dyn FontInterface>> {
        let f = self.font.borrow().clone()?;
        (iid == ids::IID_IGZUNKNOWN || iid == IID_IGZFONT).then_some(f)
    }
}

impl Drop for WinGenTitleBar {
    /// Shuts the title bar down, frees the display caption string, then drops the embedded flat rect (the `fr` field).
    fn drop(&mut self) {
        self.shutdown_impl();
        *self.display_caption.borrow_mut() = None;
    }
}

/// The concrete [`WinGenTitleBar`] behind a window, when the window is one.
pub fn as_title_bar(w: &dyn WinInterface) -> Option<&WinGenTitleBar> {
    crate::win_class_as!(w, GenTitleBar)
}

// ---------------------------------------------------------------------------
// Registration and UI script properties
// ---------------------------------------------------------------------------

// The class factory table requires this `Option`-returning signature.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinGen::new()))
}

/// Registers the class with the COM director under class ID 1132909846, using the creation function.
/// The script interpreter handles interface ID 1401345302. The title bar is implemented as a flat rect.
pub fn register() {
    com::add_cls(CLSID_GZWINGEN, create);
    script_props::register_interpreter(IID_IGZWINGEN, interpret_properties);
}

/// Property IDs for the script-driven window properties. Names are taken from the window-generation vocabulary and the common vocabulary.
pub mod prop {
    /// `userdata` (uint32): `SetUserData`.
    pub const USER_DATA: u32 = 0x1_0000;
    /// `blttype` (uint32): with the image, 0 → TILED, 2 → EDGE, else STRETCH.
    pub const BLT_TYPE: u32 = 0x1_0001;
    /// `divider` "(%u,%d)" (post pass): AddDividerH(id, y).
    pub const DIVIDER: u32 = 0x1_0002;
    /// `bluebar` "(%u,%d,%d,%d,%d)" (post pass): AddColorBar(id, 0, 0, rect).
    pub const BLUE_BAR: u32 = 0x1_0003;
    /// `moveable` … `sidebar` (uint32): `SetWinGenFlag`, see [`FLAG_PROPS`].
    pub const MOVEABLE: u32 = 0x1_0004;
    pub const SIZEABLE: u32 = 0x1_0005;
    pub const DEFAULT_KEYS: u32 = 0x1_0006;
    pub const CLOSE_VISIBLE: u32 = 0x1_0007;
    pub const GOBACK_VISIBLE: u32 = 0x1_0008;
    pub const MINMAX_VISIBLE: u32 = 0x1_0009;
    pub const CLOSE_DISABLED: u32 = 0x1_000A;
    pub const GOBACK_DISABLED: u32 = 0x1_000B;
    pub const MINMAX_DISABLED: u32 = 0x1_000C;
    pub const TITLE_BAR: u32 = 0x1_000D;
    /// `fill` (common vocabulary, 0xF00D)
    pub const FILL: u32 = 0xF00D;
    /// `outline` (common vocabulary, 0xF019)
    pub const OUTLINE: u32 = 0xF019;
    pub const PAINT: u32 = 0x1_000E;
    pub const SIDE_BAR: u32 = 0x1_000F;
    /// `image` "{%x,%x}" (group, instance) of a PNG (common vocabulary, 0xF016).
    pub const IMAGE: u32 = 0xF016;
    /// `gutters` "(%d,%d)" (common vocabulary, 0xF004): SetGutters((u8), (u8)).
    pub const GUTTERS: u32 = 0xF004;
    /// SetResourceKeyParam(win, -1421702051, {0x856DDBAC, group, instance})
    /// with the image.
    pub const PARAM_IMAGE_KEY: u32 = 0xAB42_8C5D;

    /// The flag properties in the order the pre pass applies them:
    /// (property, `WinGen` flag, inverted).
    pub const FLAG_PROPS: [(u32, u32, bool); 14] = [
        (MOVEABLE, super::gen_flag::MOVEABLE, false),
        (SIZEABLE, super::gen_flag::SIZEABLE, false),
        (DEFAULT_KEYS, super::gen_flag::DEFAULT_KEYS, false),
        (CLOSE_VISIBLE, super::gen_flag::CLOSE_VISIBLE, false),
        (GOBACK_VISIBLE, super::gen_flag::GOBACK_VISIBLE, false),
        (MINMAX_VISIBLE, super::gen_flag::MINMAX_VISIBLE, false),
        (CLOSE_DISABLED, super::gen_flag::CLOSE_DISABLED, false),
        (GOBACK_DISABLED, super::gen_flag::GOBACK_DISABLED, false),
        (MINMAX_DISABLED, super::gen_flag::MINMAX_DISABLED, false),
        (TITLE_BAR, super::gen_flag::NO_TITLE_BAR, true),
        (FILL, super::gen_flag::NO_FILL, true),
        (OUTLINE, super::gen_flag::NO_OUTLINE, true),
        (PAINT, super::gen_flag::NO_PAINT, true),
        (SIDE_BAR, super::gen_flag::SIDE_BAR, false),
    ];
}

/// `sscanf(s, "{%x,%x}", &a, &b)` with its count (`InterpretPropertiesSC3WinGen`
/// needs exactly 2): `{` must be the first character; `%x` skips blanks,
/// takes a sign and an optional 0x prefix.
fn scan_hex_pair_counted(s: &str) -> (usize, u32, u32) {
    let b = s.as_bytes();
    let mut out = [0u32; 2];
    let mut n = 0;
    if b.first() != Some(&b'{') {
        return (0, 0, 0);
    }
    let mut i = 1;
    while n < 2 {
        while i < b.len() && (b[i] == b' ' || (9..=13).contains(&b[i])) {
            i += 1;
        }
        let neg = i < b.len() && b[i] == b'-';
        if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
            i += 1;
        }
        if i + 1 < b.len()
            && b[i] == b'0'
            && (b[i + 1] | 0x20) == b'x'
            && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
        {
            i += 2;
        }
        let start = i;
        let mut v: u32 = 0;
        while i < b.len() && b[i].is_ascii_hexdigit() {
            v = v.wrapping_mul(16).wrapping_add((b[i] as char).to_digit(16).unwrap_or(0));
            i += 1;
        }
        if i == start {
            break;
        }
        out[n] = if neg { v.wrapping_neg() } else { v };
        n += 1;
        if n == 1 {
            if i < b.len() && b[i] == b',' {
                i += 1;
            } else {
                break;
            }
        }
    }
    (n, out[0], out[1])
}

/// Applies script properties to a window. The work is split into a pre pass and a post pass, selected by `pre`.
/// First queries the window for the window-gen interface.
/// Post pass (`pre` false): walks every parameter in order. `divider` strings of the form "(%u,%d)" add a horizontal divider at (id, y). `bluebar` strings of the form "(%u,%d,%d,%d,%d)" add a colour bar with the given id and rectangle (l, t, r, b). Only string-valued parameters of type 0x800E are considered, and only when every field parses.
/// Pre pass: the flag properties are applied in [`prop::FLAG_PROPS`] order, each set to `v != 0`; inverted flags are set to `v == 0`. Then `userdata` is applied.
/// The `image` property, parsed as "{%x,%x}" (both values must be read), is handled next. Its buffer is loaded, and the background bitmap is set from it: blttype 0 maps to 0, 2 maps to 2, and anything else maps to 1. The resource key parameter -1421702051 is always set to the image key, and the window image is set with 0.
/// `gutters` sets the gutters to (u8)x and (u8)y. Finally, a dummy window proc is installed.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(g) = as_win_gen(win.as_win()) else { return };
    if !pre {
        for (id, v) in params {
            let Some(VariantValue::String(s)) = v else { continue };
            match *id {
                prop::DIVIDER => {
                    let v = script_props::scan_ints(s);
                    if v.len() >= 2 {
                        g.add_divider_h(v[0].cast_unsigned(), v[1]);
                    }
                }
                prop::BLUE_BAR => {
                    let v = script_props::scan_ints(s);
                    if v.len() >= 5 {
                        g.add_color_bar(v[0].cast_unsigned(), 0, 0, &Rect::new(v[1], v[2], v[3], v[4]));
                    }
                }
                _ => {}
            }
        }
        return;
    }
    for (p, flag, inverted) in prop::FLAG_PROPS {
        if let Some(v) = script_props::get_property_u32(params, p) {
            g.set_win_gen_flag(flag, if inverted { v == 0 } else { v != 0 });
        }
    }
    if let Some(v) = script_props::get_property_u32(params, prop::USER_DATA) {
        g.set_user_data(v);
    }
    if let Some(s) = script_props::get_property_string(params, prop::IMAGE) {
        let (n, group, instance) = scan_hex_pair_counted(s);
        if n == 2 {
            let buf = script_props::load_buffer(group, instance);
            let t = script_props::get_property_u32(params, prop::BLT_TYPE).unwrap_or(0);
            if let Some(b) = buf.clone() {
                let bt = if t == 0 {
                    blt_type::TILED
                } else if t == 2 {
                    blt_type::EDGE
                } else {
                    blt_type::STRETCH
                };
                g.set_background_bitmap_typed(bt, Some(b));
            }
            script_props::set_resource_key_param(
                win,
                prop::PARAM_IMAGE_KEY,
                &ResKey::new(script_props::RES_TYPE_IMAGE, group, instance),
            );
            script_props::set_gzwin_image(win, group, instance, 0);
            drop(buf);
        }
    }
    if let Some((x, y)) = script_props::get_property_coords(params, prop::GUTTERS) {
        g.set_gutters2(x.trunc::<u8>(), y.trunc::<u8>());
    }
    g.set_win_proc(Some(Rc::new(DummyWinProc)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_pair_counts_like_sscanf() {
        assert_eq!(scan_hex_pair_counted("{6a231eaa,0a6cf0d3}"), (2, 0x6A23_1EAA, 0x0A6C_F0D3));
        assert_eq!(scan_hex_pair_counted("{ 0x10, 20}"), (2, 0x10, 0x20));
        assert_eq!(scan_hex_pair_counted("{abc}").0, 1);
        assert_eq!(scan_hex_pair_counted("abc").0, 0);
        assert_eq!(scan_hex_pair_counted("{,1}").0, 0);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn states_are_send_sync() {
        assert_send_sync::<GenState>();
        assert_send_sync::<TitleBarState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let g = GenState::new();
        assert_eq!(g.flags, gen_flag::DEFAULT);
        assert_eq!((g.drag_mode, g.hover_mode), (0, 0));
        assert_eq!(g.min_size, (0, 0));
        assert_eq!(g.blt_type, blt_type::DEFAULT);
        assert_eq!(g.user_data, 0);
        assert_eq!(g.gutters, DEFAULT_GUTTERS);
        let t = TitleBarState::new();
        assert_eq!((t.flags, t.caption_color, t.text_pos, t.text_limit), (0, 0, (0, 0), 0));
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let g = WinGen::new_data();
        g.upd_with(3, |s, v| s.drag_mode = v);
        g.upd_with(g.rd(|s| s.drag_mode) + 1, |s, v| s.drag_mode = v);
        assert_eq!(g.rd(|s| s.drag_mode), 4);
        g.upd_with((5, 6), |s, v| s.min_size = v);
        assert_eq!(g.rd(|s| s.min_size), (5, 6));
    }
}
