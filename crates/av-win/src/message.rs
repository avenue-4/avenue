//! The 32-byte `Message` every window receives in `DoMessage`, and the message type values `DoMessage` dispatches on.
//! Layout: `{ uint32 type; uint64 p1; uint64 p2; uint64 p3 }` (offsets 0, 8, 16, 24).
//! Window-pointer parameters (focus, capture, enter/exit, child delete, modal) are carried as the window's handle ([`crate::win::Window::handle`]), which the receiver resolves through the window manager. Other pointer payloads (a message nested inside a key-filter envelope, drag data, …) travel in [`Message::obj`].

use std::cell::{Cell, RefCell};

use framework::Object;
use framework::string::EngineString;

use crate::controls::dnd::DragData;
use crate::controls::file_browser::Selection;
use crate::controls::file_browser::grid::{CellCoordinates as FileBrowserCellCoordinates, GridHit};
use crate::controls::r#gen::{WinProcHitTest, WinProcRects};
use crate::controls::grid::{CellCoordinates as GridCellCoordinates, HitInfo, OwnerDrawInfo};
use crate::controls::ime::{IMECandidateListData, IMECompositionStringData};
use crate::controls::tooltip::TooltipInfo;
use framework::cast::*;
use std::fmt;
use std::rc::Rc;

/// Message.
#[derive(Clone, Default)]
pub struct Message {
    pub msg_type: u32,
    pub p1: u64,
    pub p2: u64,
    pub p3: u64,
    /// Pointer payload that is not a window (see module docs), typed by what it points at.
    pub obj: Option<WinPayload>,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GZMessage")
            .field("type", &(self.msg_type.cast_signed()))
            .field("p1", &self.p1)
            .field("p2", &self.p2)
            .field("p3", &self.p3)
            .field("obj", &self.obj.is_some())
            .finish()
    }
}

impl PartialEq for Message {
    fn eq(&self, other: &Self) -> bool {
        self.msg_type == other.msg_type
            && self.p1 == other.p1
            && self.p2 == other.p2
            && self.p3 == other.p3
            && match (&self.obj, &other.obj) {
                (None, None) => true,
                (Some(a), Some(b)) => std::ptr::addr_eq(a.as_ptr(), b.as_ptr()),
                _ => false,
            }
    }
}

impl Message {
    pub fn new(msg_type: u32, p1: u64, p2: u64, p3: u64) -> Self {
        Self { msg_type, p1, p2, p3, obj: None }
    }

    /// The message with its pointer payload.
    pub fn with_payload(mut self, p: WinPayload) -> Self {
        self.obj = Some(p);
        self
    }

    /// The pointer payload, if the message carries one.
    pub fn payload(&self) -> Option<WinPayload> {
        self.obj.clone()
    }

    /// Hit information for the grid (click, double click, hover notifications).
    pub fn hit_info(&self) -> Option<Rc<RefCell<HitInfo>>> {
        match self.payload()? {
            WinPayload::HitInfo(x) => Some(x),
            _ => None,
        }
    }
    /// The tooltip's `TooltipInfo*`.
    pub fn tip_info(&self) -> Option<Rc<RefCell<TooltipInfo>>> {
        match self.payload()? {
            WinPayload::TipInfo(x) => Some(x),
            _ => None,
        }
    }
    /// The drag-and-drop `DragData*`.
    pub fn drag_data(&self) -> Option<Rc<RefCell<DragData>>> {
        match self.payload()? {
            WinPayload::DragData(x) => Some(x),
            _ => None,
        }
    }
    /// The `bool*` a `BEGIN_DRAG` notification's receiver answers through.
    pub fn drag_answer(&self) -> Option<Rc<Cell<bool>>> {
        match self.payload()? {
            WinPayload::DragAnswer(x) => Some(x),
            _ => None,
        }
    }
    /// The IME's `IMECompositionStringData*`.
    pub fn ime_composition(&self) -> Option<Rc<RefCell<IMECompositionStringData>>> {
        match self.payload()? {
            WinPayload::ImeComposition(x) => Some(x),
            _ => None,
        }
    }
    /// The IME's `IMECandidateListData*`.
    pub fn ime_candidate_list(&self) -> Option<Rc<RefCell<IMECandidateListData>>> {
        match self.payload()? {
            WinPayload::ImeCandidateList(x) => Some(x),
            _ => None,
        }
    }
    /// Grid cell coordinates.
    pub fn cell_coordinates(&self) -> Option<Rc<RefCell<GridCellCoordinates>>> {
        match self.payload()? {
            WinPayload::CellCoordinates(x) => Some(x),
            _ => None,
        }
    }
    /// The file browser grid's cell.
    pub fn file_browser_cell(&self) -> Option<FileBrowserCellCoordinates> {
        match self.payload()? {
            WinPayload::FileBrowserCell(x) => Some(*x),
            _ => None,
        }
    }
    /// The grid's `OwnerDrawInfo*` (owner-draw paint notifications).
    pub fn owner_draw_info(&self) -> Option<Rc<RefCell<OwnerDrawInfo>>> {
        match self.payload()? {
            WinPayload::OwnerDrawInfo(x) => Some(x),
            _ => None,
        }
    }
    /// The file browser grid's hit.
    pub fn grid_hit(&self) -> Option<GridHit> {
        match self.payload()? {
            WinPayload::GridHit(x) => Some(*x),
            _ => None,
        }
    }
    /// The rects of `GET_SIZE_LIMITS`, LAYOUT and the paint messages.
    pub fn win_proc_rects(&self) -> Option<Rc<WinProcRects>> {
        match self.payload()? {
            WinPayload::Rects(x) => Some(x),
            _ => None,
        }
    }
    /// `HIT_TEST`'s `bool*`.
    pub fn win_proc_hit_test(&self) -> Option<Rc<WinProcHitTest>> {
        match self.payload()? {
            WinPayload::HitTest(x) => Some(x),
            _ => None,
        }
    }
    /// The original message inside a key-filter envelope.
    pub fn envelope(&self) -> Option<Rc<RefCell<Message>>> {
        match self.payload()? {
            WinPayload::Envelope(x) => Some(x),
            _ => None,
        }
    }
    /// The file browser's path notification.
    pub fn file_browser_path(&self) -> Option<Rc<String>> {
        match self.payload()? {
            WinPayload::FileBrowserPath(x) => Some(x),
            _ => None,
        }
    }
    /// The file browser's selection notifications.
    pub fn file_browser_selection(&self) -> Option<Rc<Selection>> {
        match self.payload()? {
            WinPayload::FileBrowserSelection(x) => Some(x),
            _ => None,
        }
    }
    /// A COM object the sc4 crates send (`Object*` in a parameter).
    pub fn unknown(&self) -> Option<Rc<dyn Object>> {
        match self.payload()? {
            WinPayload::Unknown(x) => Some(x),
            _ => None,
        }
    }
    /// A `StringInterface*` in a parameter (a link's URL, a cheat's text).
    pub fn text(&self) -> Option<Rc<EngineString>> {
        match self.payload()? {
            WinPayload::Text(x) => Some(x),
            _ => None,
        }
    }

    /// Mouse message packed as `{kind, x, y, (keyFlags << 16) | (u16)wheelDelta}`.
    pub fn mouse(kind: u32, x: i32, y: i32, key_flags: u32, wheel: i32) -> Self {
        Self::new(
            kind,
            i64::from(x).cast_unsigned(),
            i64::from(y).cast_unsigned(),
            u64::from((key_flags << 16) | (wheel.cast_unsigned() & 0xFFFF)),
        )
    }

    /// Key message packed as `{kind, key, keyFlags, repeatCount}`.
    pub fn key(kind: u32, key: u32, key_flags: u32, repeat: u32) -> Self {
        Self::new(kind, u64::from(key), u64::from(key_flags), u64::from(repeat))
    }

    /// The x coordinate of a mouse message, as `DoMessage` reads it:
    /// `(short)(unsigned short)p1`.
    pub fn mouse_x(&self) -> i32 {
        i32::from((self.p1.trunc::<u16>()).cast_signed())
    }

    /// The y coordinate of a mouse message: `(short)(unsigned short)p2`.
    pub fn mouse_y(&self) -> i32 {
        i32::from((self.p2.trunc::<u16>()).cast_signed())
    }

    /// Key flags of a mouse message: `(unsigned short)(p3 >> 16)`.
    pub fn mouse_flags(&self) -> u32 {
        u32::from((self.p3 >> 16).trunc::<u16>())
    }

    /// Wheel delta of a type-14 message: `(short)p3`.
    pub fn wheel_delta(&self) -> i32 {
        i32::from((self.p3.trunc::<u16>()).cast_signed())
    }

    /// For the key-filter envelopes (types 26/27): the wrapped message.
    pub fn envelope_inner(&self) -> Option<Rc<RefCell<Message>>> {
        self.envelope()
    }
}

/// Message types dispatched by `DoMessage` (switch on `msg.type`) and the ones the window manager generates.
pub mod msg {
    /// Delivered as `ChildDelete` with the child window's handle in `p1`. When ESC or the close button closes a non-modal generic window, its `kill_self` posts a `{1, this}` message to the parent.
    pub const CHILD_DELETE: u32 = 1;
    /// `OnCommand((uint32)p1, p2)`: notifications from controls.
    pub const COMMAND: u32 = 3;
    /// `OnCharacter((char)p1)`.
    pub const CHARACTER: u32 = 4;
    /// `OnKeyDown((uint32)p1 vkey, (uint32)p2 flags)`, then the key
    /// accelerator if the handler returned false.
    pub const KEY_DOWN: u32 = 5;
    /// `OnKeyUp(...)`, same accelerator fallback.
    pub const KEY_UP: u32 = 6;
    pub const MOUSE_DOWN_L: u32 = 7;
    pub const MOUSE_DOWN_R: u32 = 8;
    /// Middle button down: not dispatched by `DoMessage`, but counted as a
    /// button down by `ProcessCursorMessage` (`type - 7 <= 2`).
    pub const MOUSE_DOWN_M: u32 = 9;
    pub const MOUSE_UP_L: u32 = 10;
    pub const MOUSE_UP_R: u32 = 11;
    /// Middle button up: not dispatched.
    pub const MOUSE_UP_M: u32 = 12;
    pub const MOUSE_MOVE: u32 = 13;
    /// `OnMouseWheel(x, y, p3 >> 16, (short)p3)`.
    pub const MOUSE_WHEEL: u32 = 14;
    /// `EndModal`: `WinMsgPost(15, win, code)`.
    pub const END_MODAL: u32 = 15;
    /// `OnKillFocus((WinInterface*)p1 = new focus)`.
    pub const KILL_FOCUS: u32 = 16;
    /// `OnSetFocus((WinInterface*)p1 = old focus)`.
    pub const SET_FOCUS: u32 = 17;
    /// `OnCaptureChanged((WinInterface*)p1 old, (WinInterface*)p2 new)`.
    pub const CAPTURE_CHANGED: u32 = 18;
    /// `OnMouseEnter((WinInterface*)p1 = previous mouse window)`.
    pub const MOUSE_ENTER: u32 = 19;
    /// `OnMouseExit((WinInterface*)p1 = next mouse window)`.
    pub const MOUSE_EXIT: u32 = 20;
    /// Offered to the message filters by `PlotComposite` before painting
    /// (`{22, 0, 0, 0}`, the filter result is written to p3).
    pub const PLOT_FILTER: u32 = 22;
    /// Key pre-pass envelope of `ProcessKeyboardMessage`:
    /// `{26, target, original type, &original}`.
    pub const KEY_FILTER_PRE: u32 = 26;
    /// Key post-pass envelope (`{27, …}`).
    pub const KEY_FILTER_POST: u32 = 27;
    /// Posted to every window (null target) by the canvas message target on
    /// activate (p1 = 1) / deactivate (p1 = 0).
    pub const ACTIVATE_APP: u32 = 1128837393;
}

/// Key flags as the canvas builds them from the modifier word: the low byte of the high half of mouse `p3`, and `p2` of key messages.
pub mod key_flags {
    pub const SHIFT: u32 = 0x01;
    pub const CONTROL: u32 = 0x02;
    /// Option / Alt.
    pub const ALT: u32 = 0x04;
    pub const LBUTTON: u32 = 0x10;
    pub const RBUTTON: u32 = 0x20;
    pub const MBUTTON: u32 = 0x40;
}

/// Win32 virtual-key codes used by the engine (key equivalents, accelerators,
/// ESC handling). The canvas translates platform keys into these.
pub mod vk {
    pub const BACK: u32 = 8;
    pub const TAB: u32 = 9;
    pub const RETURN: u32 = 13;
    pub const SHIFT: u32 = 16;
    pub const CONTROL: u32 = 17;
    pub const MENU: u32 = 18;
    pub const PAUSE: u32 = 19;
    pub const CAPITAL: u32 = 20;
    pub const ESCAPE: u32 = 27;
    pub const SPACE: u32 = 32;
    pub const PRIOR: u32 = 33;
    pub const NEXT: u32 = 34;
    pub const END: u32 = 35;
    pub const HOME: u32 = 36;
    pub const LEFT: u32 = 37;
    pub const UP: u32 = 38;
    pub const RIGHT: u32 = 39;
    pub const DOWN: u32 = 40;
    pub const INSERT: u32 = 45;
    pub const DELETE: u32 = 46;
    pub const F1: u32 = 112;
    pub const F4: u32 = 115;
}

/// What a Message pointer parameter really points at (docs/ARCHITECTURE.md "Type-safe seams",
/// P1: the closed set of the av_win payload). One variant per type the senders store.
#[derive(Clone)]
pub enum WinPayload {
    HitInfo(Rc<RefCell<HitInfo>>),
    TipInfo(Rc<RefCell<TooltipInfo>>),
    DragData(Rc<RefCell<DragData>>),
    /// The `bool*` of a `BEGIN_DRAG` notification.
    DragAnswer(Rc<Cell<bool>>),
    ImeComposition(Rc<RefCell<IMECompositionStringData>>),
    ImeCandidateList(Rc<RefCell<IMECandidateListData>>),
    CellCoordinates(Rc<RefCell<GridCellCoordinates>>),
    FileBrowserCell(Rc<FileBrowserCellCoordinates>),
    OwnerDrawInfo(Rc<RefCell<OwnerDrawInfo>>),
    GridHit(Rc<GridHit>),
    Rects(Rc<WinProcRects>),
    HitTest(Rc<WinProcHitTest>),
    /// The file browser's path notification (the current directory).
    FileBrowserPath(Rc<String>),
    /// Selection notifications from the file browser.
    FileBrowserSelection(Rc<Selection>),
    Envelope(Rc<RefCell<Message>>),
    /// A COM object (`Object*`).
    Unknown(Rc<dyn Object>),
    /// A `StringInterface*` (WinHTML's link URL in p2, the cheat code manager's text).
    Text(Rc<EngineString>),
}

impl WinPayload {
    /// The address the payload points at: the pointer value the original compares.
    pub fn as_ptr(&self) -> *const () {
        match self {
            WinPayload::HitInfo(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::TipInfo(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::DragData(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::DragAnswer(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::ImeComposition(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::ImeCandidateList(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::CellCoordinates(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::FileBrowserCell(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::OwnerDrawInfo(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::GridHit(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::Rects(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::HitTest(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::FileBrowserPath(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::FileBrowserSelection(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::Envelope(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::Unknown(x) => Rc::as_ptr(x).cast::<()>(),
            WinPayload::Text(x) => Rc::as_ptr(x).cast::<()>(),
        }
    }
}

#[cfg(test)]
mod payload_tests;
