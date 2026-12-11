//! Plain window that UI scripts create when a control has no class of its own. The control loader falls back to class ID 1200430703 in that case.
//! It is transparent to input: `DoMessage` does not run the base window handler at all. It moves the left press/release and move coordinates from its own space into its parent's by adding its left and top origin, then passes the message to the parent's `DoMessage`.
//! `Paint` fills the window with its fill colour. `OnKeyDown` and `OnKeyUp` forward `{5|6, key, flags, 0}` to the notification target, but they are only reachable through direct calls, since `DoMessage` never dispatches them.
//! The class has no win-proc. It forwards to the parent and to the notification target instead.

use std::rc::Rc;

use crate::com::{self, WinObject};
use crate::message::{Message, msg};
use crate::script_props::ScriptParam;
use crate::win::{self, WinInterface, WinRef, Window, base};

/// Registers this control class with the COM director under the class id below.
/// The factory returns the control's face.
pub const CLSID_GZWIN_CUSTOM: u32 = 1200430703;
/// Interface ID that interface lookup matches for this window type, returning the custom interface.
pub const IID_IGZWINCUSTOM: u32 = 0x678D_1E84;
/// `DoMessage`: types whose bit is set in 0x2480 get their coordinates moved
/// into the parent's: 7 (left press), 10 (left release), 13 (move).
pub const SHIFTED_MESSAGES: u32 = 0x2480;

/// WinCustomInterface (IID 1737301636), after QI/AddRef/Release.
pub trait WinCustomInterface {
    /// Returns this control viewed as a window (`as_igzwin`).
    fn as_igzwin(&self) -> Option<WinRef>;
}
framework::interface_id!(dyn WinCustomInterface = IID_IGZWINCUSTOM);

/// WinCustom (0x158 bytes: Window + the interface vtable).
pub struct WinCustom {
    win: Window,
}

impl WinCustom {
    /// Builds the base window state and sets up both vtables.
    pub fn new() -> Rc<WinCustom> {
        win::finish_new(WinCustom { win: Window::new() })
    }

    /// The forwarding of OnKeyDown/OnKeyUp:
    /// `notificationTarget->DoMessage({type, key, flags, 0})`.
    fn forward_key(&self, msg_type: u32, key: u32, flags: u32) -> bool {
        // The original calls the target without a null check.
        let Some(nt) = self.win.notification_target() else { return false };
        let mut m = Message::new(msg_type, u64::from(key), u64::from(flags), 0);
        nt.do_message(&mut m)
    }
}

impl WinCustomInterface for WinCustom {
    /// Returns this window as the base window interface.
    fn as_igzwin(&self) -> Option<WinRef> {
        self.win.this()
    }
}

impl WinInterface for WinCustom {
    // Interface lookups are checked in a fixed order: this window's interface first, then the base window's. Returns the custom interface for its ID, or 0 when the out-pointer is null. Other IDs go to the base window's lookup.
    crate::win_interface_ids! { WinCustom { dyn WinCustomInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Custom(self))
    }
    crate::impl_win_plumbing!(win);

    /// For message types 7, 10 and 13, adds the window's left and top origin to `p1` and `p2` as sign-extended 64-bit adds. Then forwards the message to the parent's handler, or returns `false` if there is no parent.
    fn do_message(&self, m: &mut Message) -> bool {
        let t = m.msg_type;
        if t <= msg::MOUSE_MOVE && (SHIFTED_MESSAGES >> t) & 1 != 0 {
            let l = self.get_l();
            m.p1 = m.p1.wrapping_add(i64::from(l).cast_unsigned());
            let tp = self.get_t();
            m.p2 = m.p2.wrapping_add(i64::from(tp).cast_unsigned());
        }
        match self.win.parent() {
            Some(p) => p.do_message(m),
            None => false,
        }
    }

    /// Sets the paint colour to the window's fill colour and fills the area being drawn.
    fn on_paint(&self) -> bool {
        let c = self.get_fill_color_rgb();
        if let Some(dc) = self.win.draw_context_ref() {
            dc.set_color(c);
            dc.fill(&self.get_area_to_draw_to());
        }
        true
    }

    /// Only in Avenue (live play): the paint is pure; it reads only the fill colour.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use std::hash::Hash;
        self.get_fill_color_rgb().hash(h);
        true
    }

    /// Sends a key-down message (type 5) with the key and flags to the notification target, and returns its result.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        self.forward_key(msg::KEY_DOWN, key, flags)
    }

    /// Sends a key-up message (type 6) with the key and flags to the notification target.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        self.forward_key(msg::KEY_UP, key, flags)
    }
}

impl Drop for WinCustom {
    /// Shuts down the base window before the rest of the window is dropped.
    fn drop(&mut self) {
        base::shutdown(self);
    }
}

/// The concrete [`WinCustom`] behind a window, when the window is one.
pub fn as_custom(w: &dyn WinInterface) -> Option<&WinCustom> {
    crate::win_class_as!(w, Custom)
}

/// Intentionally empty: the generic window properties are applied by the caller.
pub fn interpret_properties(_win: &WinRef, _params: &[ScriptParam], _pre: bool) {}

// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_custom() -> Option<WinObject> {
    Some(WinObject::Win(WinCustom::new()))
}

/// UIScriptCOMDirector ctor: AddCls(1200430703, `CreateWinCustom`).
pub fn register() {
    com::add_cls(CLSID_GZWIN_CUSTOM, create_custom);
    // InterpretPropertiesWinCustom is an empty function (just `ret`).
    crate::script_props::register_interpreter(IID_IGZWINCUSTOM, interpret_properties);
}
