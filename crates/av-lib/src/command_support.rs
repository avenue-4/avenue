//! This module provides the base command-system support. `CreateLog` is not implemented yet: it depends on the `Log::cIService` service, `OutputFileStream` and `ParseDelimitedText`, which this crate does not have yet.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};

use av_iface::{CommandParameterSetInterface, PersistResourceKey, VariantInterface};
use framework::EngineString;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, TargetRef};

/// The only IID that `query_interface` accepts. The name is ambiguous, so this constant identifies the base subobject.
pub const IID_GZ_COMMAND_SYSTEM_SUPPORT: u32 = 0x452294aa;

/// Abstract base: one method has no default and must be implemented by the derived type, which also supplies the reference counter. The other methods are defaults.
/// The base is never destroyed on its own; the derived type's `Drop` frees it, so there is no destructor to write here.
pub trait CommandSystemSupport: Any {
    /// The base's reference counter (`ref_count`).
    fn ref_count_cell(&self) -> &Cell<u32>;

    /// Only the IID `0x452294aa` is accepted; the generic unknown IID 1 is not. On a match it returns this object and adds a reference through the virtual `add_ref`. Any other IID returns `None` without touching the output.
    fn query_interface(&self, iid: u32) -> Option<&Self>
    where
        Self: Sized,
    {
        if iid != IID_GZ_COMMAND_SYSTEM_SUPPORT {
            return None;
        }
        self.add_ref();
        Some(self)
    }

    /// Increments the reference counter and returns the new value.
    fn add_ref(&self) -> u32 {
        let n = self.ref_count_cell().get().wrapping_add(1);
        self.ref_count_cell().set(n);
        n
    }

    /// If the counter is at least 2, decrements it and returns. Otherwise (0 or 1) it does not decrement; it calls the virtual `final_release` and returns 0.
    fn release(&self) -> u32 {
        let n = self.ref_count_cell().get();
        if n >= 2 {
            self.ref_count_cell().set(n - 1);
            return n - 1;
        }
        self.final_release();
        0
    }

    /// Final step when the last reference is released. It does nothing here, because the owner's `Rc` frees the object when the last reference goes. Implementors may override it.
    fn final_release(&self) {}
}

// ---------------------------------------------------------------------------------------------
// WinCommandSystemSupport (sheet R1-O1-03a; DoMessage e GenerateInputEvent: R1-O1-03b)
// ---------------------------------------------------------------------------------------------

/// Service ID of the framework's window manager (`WinMgrInterface`): SID 0xa417445e, IID 0x5a4.
pub const SERVICE_IGZ_WIN_MGR: u32 = 0xa417445e;
pub const IID_IGZ_WIN_MGR: u32 = 0x5a4;
/// Service ID of the canvas (`CanvasInterface`): SID 0xa3460deb, IID 0x66b217a1.
pub const SERVICE_IGZ_CANVAS: u32 = 0xa3460deb;
pub const IID_IGZ_CANVAS: u32 = 0x66b217a1;
/// Service ID of the command server (`CommandServerInterface`): SID 0xeb903a32, IID 0xcb90253a.
pub const SERVICE_IGZ_COMMAND_SERVER: u32 = 0xeb903a32;
pub const IID_IGZ_COMMAND_SERVER: u32 = 0xcb90253a;
/// Service ID of the graphic system (`GraphicSystem2Interface`): SID 0xc416025c, IID 0xc47b747c.
pub const SERVICE_IGZ_GRAPHIC_SYSTEM2: u32 = 0xc416025c;
pub const IID_IGZ_GRAPHIC_SYSTEM2: u32 = 0xc47b747c;
/// MessageServer2Interface do AddAllNotifications(this, 0): SID 0x04fa845b, IID 0x652294c7.
pub const SERVICE_IGZ_MESSAGE_SERVER2: u32 = 0x04fa845b;
pub const IID_IGZ_MESSAGE_SERVER2: u32 = 0x652294c7;

/// The 14 commands, in the order the constructor adds the message types and init registers them. Shutdown unregisters them in the same order.
pub const WIN_COMMANDS: [(u32, &str); 14] = [
    (0x0ba11ef8, "GZWinMoveCursorToPosition"),
    (0x4ba12ce5, "GZWinMoveCursorToWindow"),
    (0xaba12ce8, "GZWinIsWindowPresent"),
    (0x4ba6c540, "GZWinWaitForWindow"),
    (0xabb17c0e, "GZWinCreateWindow"),
    (0x4bb151b8, "GZWinMoveWindow"),
    (0xabb151c8, "GZWinShowWindow"),
    (0xebb151d7, "GZWinDestroyWindow"),
    (0x4ba12cee, "GZWinEnableUserInput"),
    (0x8ba12cf2, "GZWinGenerateInputEvent"),
    (0xcba12cfa, "GZWinClickButton"),
    (0xeba12cfd, "GZWinSetWindowText"),
    (0x2ba12da6, "GZWinSelectListboxItem"),
    (0x8ba12d0f, "GZWinMessageBox"),
];

/// WinMgrInterface, only the slot used here. av_lib does not depend on av_win (`av_win::WinInterface` requires a
/// concrete `Window`): avenue binds the real manager to this trait.
pub trait CommandWinMgr {
    /// Returns the main window.
    fn get_main_window(&self) -> Option<Rc<dyn CommandWin>>;
    /// Posts a message to the target window.
    fn post_message_to_target(&self, win: &Rc<dyn CommandWin>, msg: &Message) -> bool;
    /// Destroys the given window.
    fn destroy_window(&self, win: &Rc<dyn CommandWin>) -> bool;
    /// Runs the window modally. Callers truncate the returned value to 32 bits.
    fn do_modal_win(&self, win: &Rc<dyn CommandWin>) -> i64;
    /// Shows a message box with the given text and title.
    fn msg_box(&self, text: &EngineString, title: &EngineString, flags: u32, b: bool, x: u32) -> u32;
}

/// What [`CommandWin::query_interface`] answers: WinBtnInterface (`IID_IGZ_WIN_BTN`), WinListBoxInterface
/// (`IID_IGZ_WIN_LIST_BOX`) or WinGrid (`IID_GZ_WIN_GRID`).
pub enum CommandWinFace {
    Button,
    ListBox(Rc<dyn CommandListBox>),
    Grid(Rc<dyn CommandGrid>),
}

/// WinInterface, only the slots the command support calls (R1-O1-03b adds its own).
pub trait CommandWin: Any {
    /// The av_win window this one is, when it is one (the app's adapter; a test's fake window has
    /// none).
    fn win(&self) -> Option<av_win::WinRef> {
        None
    }
    /// Returns the window's ID.
    fn get_id(&self) -> u32;
    /// Finds a child window by its id, searching recursively.
    fn get_child_window_from_id_recursive(&self, id: u32) -> Option<Rc<dyn CommandWin>>;
    /// Looks up an interface by IID, for the three IIDs `DoMessage` asks for: the face
    /// (the clone is the add-reference, the drop is the release). The window button interface
    /// (0x8810) only matters as found or not.
    fn query_interface(&self, iid: u32) -> Option<CommandWinFace>;
    /// Returns the width.
    fn get_w(&self) -> i32;
    /// Returns the height.
    fn get_h(&self) -> i32;
    /// Moves the window to the given position.
    fn win_move_to(&self, x: i32, y: i32) -> bool;
    /// Converts the given window coordinates to screen coordinates, in place.
    fn window_to_screen_coordinates(&self, x: &mut i32, y: &mut i32);
    /// Shows the window.
    fn show_window(&self) -> bool;
    /// Hides the window.
    fn hide_window(&self) -> bool;
    /// Sets the window caption from the given string.
    fn set_caption(&self, s: &EngineString) -> bool;
}

/// IID for the button window interface (`WinBtnInterface`).
pub const IID_IGZ_WIN_BTN: u32 = 0x8810;
/// IID for the list-box window interface (`WinListBoxInterface`).
pub const IID_IGZ_WIN_LIST_BOX: u32 = 0x4132242b;
/// IID for the grid window interface (`WinGrid`).
pub const IID_GZ_WIN_GRID: u32 = 0xdaa6b9be;

/// /// List box interface, used when selecting an item in a list box.
pub trait CommandListBox {
    /// Sets the selection to the given index and flag.
    fn set_selection(&self, index: i32, b: bool) -> bool;
}

/// /// Grid interface, also used when selecting a list box item.
pub trait CommandGrid {
    /// Sets the selection using two integer arguments.
    fn set_selection(&self, a: i32, b: i32) -> bool;
}

/// Message layout used by `PostMessageToTarget`: a `u32` type followed by three 64-bit data fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
    pub msg_type: u32,
    pub data1: i64,
    pub data2: i64,
    pub data3: i64,
}

/// CanvasInterface (CanvasW32), slots 16 e 17.
pub trait CommandCanvas {
    /// Returns the x coordinate of the last cursor position.
    fn last_cursor_position_x(&self) -> i32;
    /// Returns the y coordinate of the last cursor position.
    fn last_cursor_position_y(&self) -> i32;
}

/// CommandServerInterface: the one trait of `SL::spCommandServer` (`av_iface::sl::CommandServerInterface`).
pub use av_iface::sl::CommandServerInterface as CommandServerReg;

/// GraphicSystem2Interface (GraphicSystemImpl), slot 21.
pub trait CommandGraphicSystem {
    /// Turns cursor emulation on or off.
    fn enable_cursor_emulation(&self, enable: bool);
}

/// Looks up the services above through the framework's `GetSystemService(sid, iid)`. The framework is passed to the constructor; `None` means no framework is available.
/// Each method performs one lookup.
pub trait CommandSupportFramework {
    fn get_win_mgr(&self) -> Option<Rc<dyn CommandWinMgr>>;
    fn get_canvas(&self) -> Option<Rc<dyn CommandCanvas>>;
    fn get_command_server(&self) -> Option<Rc<dyn CommandServerReg>>;
    fn get_graphic_system2(&self) -> Option<Rc<dyn CommandGraphicSystem>>;
    fn get_message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>>;
    /// Creates a window from a script resource. The utility module works with `WinInterface`, and the avenue crate wires the two together.
    fn create_window_from_script(
        &self,
        key: &PersistResourceKey,
        parent: &Rc<dyn CommandWin>,
        id: u32,
    ) -> Option<Rc<dyn CommandWin>>;
    /// Delegates to [`crate::utility::game_delay`], which shows a modal game-delay window on the window manager and returns when the delay ends.
    fn game_delay(&self, ms: u32, modal: bool) {
        crate::utility::game_delay(ms, modal);
    }
    /// Builds a signed 32-bit variant as an `VariantInterface` (see [`variant_com`]).
    fn make_variant_sint32(&self, v: i32) -> Rc<dyn VariantInterface> {
        variant_com(framework::variant::VariantValue::Sint32(v))
    }
    /// Variants carrying the results of the misc `DoMessage` calls: unsigned int, float, int, bool, string, double and unsigned 64-bit.
    /// The variant type is [`crate::property::VariantCom`]: a new empty one is created and set with the value of the matching type. `DoMessage` only passes it to `SetParameter`, which copies the type and value.
    fn make_variant(&self, v: framework::variant::VariantValue) -> Rc<dyn VariantInterface> {
        variant_com(v)
    }
    /// Sets the framework's debug level. The implementation lives in the av_base crate, which av_lib does not depend on, so whoever wires the framework implements this.
    fn set_debug_level(&self, level: i32);
    /// Returns the Lua script server service (service ID 0x4bd10133), or `None` if there is none. The server lives in the `script` crate, above av_lib, so whoever wires it implements this.
    fn get_lua_script_server(&self) -> Option<Rc<dyn CommandLuaScriptServer>>;
    /// `SL::spWinApp` (`_ZN2SL11spWinAppE`): o slot do `av_iface::sl`.
    fn win_app(&self) -> Option<Rc<dyn av_iface::app::WinAppInterface>> {
        ctx().try_win_sc4_app()
    }
    /// The services used by the utility functions (key state, window manager, city, graphic system, animation tick manager, simulator and the game service). They serve the popup-dialog helper and the game pause routine.
    /// Several are above av_lib, so whoever wires it implements them.
    fn with_utility_services(&self, f: &mut dyn FnMut(&crate::utility::UtilityServices<'_>));
}

/// Creates a new `VariantInterface` holding `v`: an empty [`crate::property::VariantCom`] set with the value of `v`'s type.
fn variant_com(v: framework::variant::VariantValue) -> Rc<dyn VariantInterface> {
    use framework::variant::VariantValue as V;
    let c = crate::property::VariantCom::new().into_rc();
    match v {
        V::None => {}
        V::Bool(x) => {
            c.set_val_bool(x);
        }
        V::Uint8(x) => {
            c.set_val_uint8(x);
        }
        V::Sint8(x) => {
            c.set_val_sint8(x);
        }
        V::Uint16(x) => {
            c.set_val_uint16(x);
        }
        V::Sint16(x) => {
            c.set_val_sint16(x);
        }
        V::Uint32(x) => {
            c.set_val_uint32(x);
        }
        V::Sint32(x) => {
            c.set_val_sint32(x);
        }
        V::Uint64(x) => {
            c.set_val_uint64(x);
        }
        V::Sint64(x) => {
            c.set_val_sint64(x);
        }
        V::Float32(x) => c.set_val_float32(x),
        V::Float64(x) => c.set_val_float64(x),
        V::String(x) => c.set_val_string(&EngineString::from(x.as_str())),
        other => panic!("cRZVariant of the Misc DoMessage: type {other:?} not used by the original"),
    }
    c
}

/// Timer (unit 4, ms), only what the class uses. The port's framework does not have Timer yet
/// (notes of the round): whoever creates the object passes one in.
pub trait CommandTimer {
    fn is_timer_running(&self) -> bool;
    fn start(&mut self);
    fn get_elapsed_time(&self) -> u32;
    fn restart(&mut self);
    fn delay(&mut self, ms: u32);
    fn stop(&mut self);
}

/// Holds the set of message types as a sorted set of `u32`s. Add and remove-all visit them in ascending order.
#[derive(Default)]
pub struct AutoMsg2Notification {
    types: BTreeSet<u32>,
}

impl AutoMsg2Notification {
    pub fn add_message_type(&mut self, t: u32) {
        self.types.insert(t);
    }
    pub fn types(&self) -> impl Iterator<Item = u32> + '_ {
        self.types.iter().copied()
    }
}

/// Mouse message: carries the message type 0xfa0c6390, the event, the pointer position, the wheel delta and the key flags.
pub struct MouseMessage {
    me: Weak<Self>,
    pub msg_type: Cell<u32>,
    pub event: i32,
    pub x: i32,
    pub y: i32,
    pub key_flags: u32,
    pub wheel_delta: i32,
}

/// Message type used by default for mouse messages.
pub const MOUSE_MESSAGE_TYPE: u32 = <msg::TypeMouse as MessageId>::ID;

impl MouseMessage {
    /// Creates a mouse message with the given event, position, key flags and wheel delta.
    pub fn new(event: i32, x: i32, y: i32, key_flags: u32, wheel_delta: i32) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            msg_type: Cell::new(MOUSE_MESSAGE_TYPE),
            event,
            x,
            y,
            key_flags,
            wheel_delta,
        })
    }
}

/// Mouse-message interface (IID 0x1a0c615f), extending `Message2` with the mouse accessors.
/// The graphic crate's `MouseMessageInterface` is the same interface over the framework's stand-in message trait.
pub trait MouseMessageInterface: Message2 {
    /// Returns the event type.
    fn event_type(&self) -> i32;
    /// Returns the pointer position as (x, y).
    fn position(&self) -> (i32, i32);
    /// Returns the wheel delta.
    fn wheel_delta(&self) -> i32;
    /// Returns the key flags.
    fn key_flags(&self) -> u32;
}

/// Key-message interface (IID 0x1a104742), extending `Message2` with the key accessors.
pub trait KeyMessageInterface: Message2 {
    /// Returns the event type.
    fn event_type(&self) -> u32;
    /// Returns the key code.
    fn key(&self) -> u32;
    /// Returns the key flags.
    fn key_flags(&self) -> u32;
    /// Vtable slot 12 (offset 0x060), `RepeatCount()` const, reads the field at offset 0x1c.
    fn repeat_count(&self) -> u32;
}

framework::interface_id!(
    dyn MouseMessageInterface = graphic::simgl::canvas_message::IID_IGZMOUSEMESSAGE;
    dyn KeyMessageInterface = graphic::simgl::canvas_message::IID_IGZKEYMESSAGE;
);

impl framework::Object for MouseMessage {
    framework::interfaces! { MouseMessage {
        dyn Message2,
        dyn framework::Object,
        dyn MouseMessageInterface,
    } }
}

impl MouseMessageInterface for MouseMessage {
    fn event_type(&self) -> i32 {
        self.event
    }
    fn position(&self) -> (i32, i32) {
        (self.x, self.y)
    }
    fn wheel_delta(&self) -> i32 {
        self.wheel_delta
    }
    fn key_flags(&self) -> u32 {
        self.key_flags
    }
}

impl framework::Object for KeyMessage {
    framework::interfaces! { KeyMessage {
        dyn Message2,
        dyn framework::Object,
        dyn KeyMessageInterface,
    } }
}

impl KeyMessageInterface for KeyMessage {
    fn event_type(&self) -> u32 {
        self.event
    }
    fn key(&self) -> u32 {
        self.key
    }
    fn key_flags(&self) -> u32 {
        self.modifiers
    }
    fn repeat_count(&self) -> u32 {
        self.extra
    }
}

/// This type has only the `Message2` interfaces (no data slots 1..4, string or unknown), and its own interface lookup advertises `Message2`, Object and `MouseMessageInterface`.
impl Message2 for MouseMessage {
    fn query_message_face(&self, iid: u32) -> Option<framework::DynObj> {
        (iid == <dyn MouseMessageInterface as framework::object::InterfaceId>::IID)
            .then(|| self.me.upgrade().map(|m| framework::answer!(dyn MouseMessageInterface, m)))
            .flatten()
    }
    fn get_type(&self) -> u32 {
        self.msg_type.get()
    }
    fn set_type(&self, t: u32) {
        self.msg_type.set(t);
    }
    fn get_has_data(&self, _n: usize) -> bool {
        false
    }
    fn get_data(&self, _n: usize) -> u64 {
        0
    }
    fn set_data(&self, _n: usize, _v: u64) {}
    fn get_string(&self) -> Option<String> {
        None
    }
    fn set_string(&self, _s: Option<String>) {}
}

/// Message layout: type 0x7a104750 at offset 0xc, event at 0x10, key at 0x14, modifiers at 0x18, repeat count at 0x1c.
pub struct KeyMessage {
    me: Weak<Self>,
    pub msg_type: Cell<u32>,
    pub event: u32,
    pub key: u32,
    pub modifiers: u32,
    pub extra: u32,
}

/// The constructor sets the message type to `2047887184`.
pub const KEY_MESSAGE_TYPE: u32 = <msg::TypeKey as MessageId>::ID;

impl KeyMessage {
    /// Constructs the message and initializes it with event, key, modifiers and the extra unsigned value.
    pub fn new(event: u32, key: u32, modifiers: u32, extra: u32) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            msg_type: Cell::new(KEY_MESSAGE_TYPE),
            event,
            key,
            modifiers,
            extra,
        })
    }
}

/// Its interface query advertises `Message2`, Object and the key message interface.
impl Message2 for KeyMessage {
    fn query_message_face(&self, iid: u32) -> Option<framework::DynObj> {
        (iid == <dyn KeyMessageInterface as framework::object::InterfaceId>::IID)
            .then(|| self.me.upgrade().map(|m| framework::answer!(dyn KeyMessageInterface, m)))
            .flatten()
    }
    fn get_type(&self) -> u32 {
        self.msg_type.get()
    }
    fn set_type(&self, t: u32) {
        self.msg_type.set(t);
    }
    fn get_has_data(&self, _n: usize) -> bool {
        false
    }
    fn get_data(&self, _n: usize) -> u64 {
        0
    }
    fn set_data(&self, _n: usize, _v: u64) {}
    fn get_string(&self) -> Option<String> {
        None
    }
    fn set_string(&self, _s: Option<String>) {}
}

/// Input event types: 1 key, 2 cursor key, 3 char, 4 cursor move, 5 cursor wheel. The order matches the string comparisons used to parse them.
pub const INPUT_KEY: u32 = 1;
pub const INPUT_CURSOR_KEY: u32 = 2;
pub const INPUT_CHAR: u32 = 3;
pub const INPUT_CURSOR_MOVE: u32 = 4;
pub const INPUT_CURSOR_WHEEL: u32 = 5;
/// `InputEventAction`: 1 stroke, 2 up, 3 down, 4 move.
pub const ACTION_STROKE: u32 = 1;
pub const ACTION_UP: u32 = 2;
pub const ACTION_DOWN: u32 = 3;
pub const ACTION_MOVE: u32 = 4;

/// Plain-data (`Send + Sync`) part of a command-system support object: the Init flag and, for the
/// window variant, the `EnableUserInput` counter (cursor emulation is on while it is above zero).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SupportState {
    /// Set once initialization has run.
    pub initialized: bool,
    /// The count of `EnableUserInput` calls.
    pub user_input_count: i32,
}

/// `tolower` in the C locale: ASCII `A`..`Z` map to `a`..`z`; every other value (including EOF and
/// values above 255) is returned unchanged.
fn ascii_tolower(c: i32) -> i32 {
    if (i32::from(b'A')..=i32::from(b'Z')).contains(&c) { c + 32 } else { c }
}

/// The UTF-16 to UTF-8 conversion for one unit: 1, 2 or 3 bytes by value (lone surrogates also become 3 bytes). A copy of `av_win::controls::ime::data::convert_string_encoding_utf16` (av_lib does not depend on av_win).
fn utf16_unit_to_utf8(c: u16) -> Vec<u8> {
    let c = u32::from(c);
    if c < 0x80 {
        vec![c.trunc::<u8>()]
    } else if c < 0x800 {
        vec![(0xc0 | (c >> 6)).trunc::<u8>(), (0x80 | (c & 0x3f)).trunc::<u8>()]
    } else {
        vec![
            (0xe0 | (c >> 12)).trunc::<u8>(),
            (0x80 | ((c >> 6) & 0x3f)).trunc::<u8>(),
            (0x80 | (c & 0x3f)).trunc::<u8>(),
        ]
    }
}

/// Checks, ignoring case, whether the needle occurs at position 0 of the string.
fn find_ci_at_start(s: &EngineString, needle: &str) -> bool {
    let b = s.to_char().as_bytes();
    b.len() >= needle.len() && b[..needle.len()].eq_ignore_ascii_case(needle.as_bytes())
}

/// The input and output parameter sets of the message, read from its two void slots.
/// The command server's message (`gz_command.rs`) carries them as its command face
/// (the interface lookup 0x4b99446a); its data 1/2 hold `Rc::as_ptr` of the sets, not a
/// pointer the receiver may turn back into an `Rc`.
/// Unlike the original game, the two voids are read before the switch and only
/// dereferenced in the cases that use them; here the face is read once and the set is
/// dereferenced at the same points. A message without the face (any other type, e.g. one
/// the Misc support waits for) has no sets: the cases that would use them panic where the
/// original dereferences garbage.
struct CmdSet(Option<Rc<dyn CommandParameterSetInterface>>);

impl std::ops::Deref for CmdSet {
    type Target = dyn CommandParameterSetInterface;
    fn deref(&self) -> &Self::Target {
        self.0
            .as_deref()
            .expect("command parameter set missing (not a command message): the original dereferences it here")
    }
}

/// The (`GetVoid1`, `GetVoid2`) pair of `msg` ([`CmdSet`]).
fn cmd_params(msg: &MessageRef) -> (CmdSet, CmdSet) {
    match av_iface::sl::command_message_face(msg) {
        Some(c) => (CmdSet(Some(c.command_parameters())), CmdSet(Some(c.command_output()))),
        None => (CmdSet(None), CmdSet(None)),
    }
}

/// WinCommandSystemSupport (sizeof 0x68). Objeto COM: `Rc` com estado em `Cell`/`RefCell`.
pub struct WinCommandSystemSupport {
    self_weak: Weak<WinCommandSystemSupport>,
    fw: Option<Rc<dyn CommandSupportFramework>>,
    /// The reference counter's count of references to this object.
    ref_count: Cell<u32>,
    /// Plain-data init flag and the user-input counter.
    st: RefCell<SupportState>,
    /// The auto-message notifications.
    pub auto_msg: RefCell<AutoMsg2Notification>,
    /// The window manager.
    pub win_mgr: RefCell<Option<Rc<dyn CommandWinMgr>>>,
    /// The main application window.
    pub main_window: RefCell<Option<Rc<dyn CommandWin>>>,
    /// The canvas.
    pub canvas: RefCell<Option<Rc<dyn CommandCanvas>>>,
    /// Receives the input messages through the target's input slot. Only the constructor writes it, with
    /// null; Init does not set it, and the object is not handed out. So generating a key or cursor-key
    /// input event dereferences null: the drag route of `PlaceNetwork` crashes the game. This port panics
    /// there instead; the bug is kept on purpose, since it was checked not to be a missing wiring.
    pub input_target: RefCell<Option<Rc<dyn framework::message2::MessageTarget2Interface>>>,
    /// The timer.
    pub timer: RefCell<Option<Box<dyn CommandTimer>>>,
}

use framework::x86::cvttss2si;

impl WinCommandSystemSupport {
    /// Constructs the command system with everything zeroed, the timer (passed in by the caller) stored in field 4, and the 14 message types added to the auto-notification set.
    pub fn new(fw: Option<Rc<dyn CommandSupportFramework>>, timer: Box<dyn CommandTimer>) -> Rc<Self> {
        let mut auto_msg = AutoMsg2Notification::default();
        for (id, _) in WIN_COMMANDS {
            auto_msg.add_message_type(id);
        }
        Rc::new_cyclic(|w| Self {
            self_weak: w.clone(),
            fw,
            ref_count: Cell::new(0),
            st: RefCell::new(SupportState::default()),
            auto_msg: RefCell::new(auto_msg),
            win_mgr: RefCell::new(None),
            main_window: RefCell::new(None),
            canvas: RefCell::new(None),
            input_target: RefCell::new(None),
            timer: RefCell::new(Some(timer)),
        })
    }

    fn as_target(&self) -> TargetRef {
        self.self_weak.upgrade().expect("cGZWinCommandSystemSupport vivo") as TargetRef
    }

    fn with_timer<R>(&self, f: impl FnOnce(&mut dyn CommandTimer) -> R) -> R {
        f(self.timer.borrow_mut().as_deref_mut().expect("cRZTimer +0x48"))
    }

    /// Initializes the command system (interface slot 7).
    pub fn init(&self) -> bool {
        if self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = true;
        let wm = self.fw.as_ref().and_then(|f| f.get_win_mgr());
        *self.win_mgr.borrow_mut() = wm.clone();
        // The original calls GetMainWindow without testing the pointer: without WinMgrInterface it falls over.
        let main = wm.as_ref().expect("cIGZWinMgr null: the original falls over here").get_main_window();
        *self.main_window.borrow_mut() = main;
        let canvas = self.fw.as_ref().and_then(|f| f.get_canvas());
        *self.canvas.borrow_mut() = canvas;
        self.add_all_notifications();
        if let Some(cs) = self.fw.as_ref().and_then(|f| f.get_command_server()) {
            for (id, name) in WIN_COMMANDS {
                cs.register_command(id, name, None);
            }
        }
        true
    }

    /// Registers all message notifications for this object.
    fn add_all_notifications(&self) {
        let ms2 = self.fw.as_ref().and_then(|f| f.get_message_server2());
        let target = self.as_target();
        for t in self.auto_msg.borrow().types() {
            ms2.as_ref().expect("cIGZMessageServer2 null").add_notification(&target, t);
        }
    }

    /// Unregisters all message notifications for this object.
    fn remove_all_notifications(&self) {
        let ms2 = self.fw.as_ref().and_then(|f| f.get_message_server2());
        let target = self.as_target();
        for t in self.auto_msg.borrow().types() {
            ms2.as_ref().expect("cIGZMessageServer2 null").remove_notification(&target, t);
        }
    }

    /// Shuts down the support object. Releases `main_window`, `win_mgr` and `canvas` (in that order),
    /// removes the notifications and unregisters the 14 commands. It does not test the framework or the
    /// command server.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = false;
        // Each Release runs after the RefCell guard is gone (no re-entrant borrow from a drop).
        let main = self.main_window.borrow_mut().take();
        drop(main);
        let wm = self.win_mgr.borrow_mut().take();
        drop(wm);
        let canvas = self.canvas.borrow_mut().take();
        drop(canvas);
        self.remove_all_notifications();
        let cs = self
            .fw
            .as_ref()
            .expect("RZGetFramework null: the original falls over here")
            .get_command_server()
            .expect("cIGZCommandServer null: the original falls over here");
        for (id, _) in WIN_COMMANDS {
            cs.unregister_command(id);
        }
        true
    }

    /// When `user_input_count` is non-zero, sends a mouse message (event 13, the point, 0, 0) to the
    /// input target.
    pub fn low_level_set_cursor_screen_position(&self, x: i32, y: i32) {
        if self.st.borrow().user_input_count == 0 {
            return;
        }
        let msg: MessageRef = MouseMessage::new(13, x, y, 0, 0);
        let target = self.input_target.borrow().clone();
        target.expect("+0x40 null: the original falls over here").do_message(&msg);
    }

    /// Sends the message to the target through `DoMessage`, without testing the pointer.
    #[allow(clippy::needless_pass_by_value, reason = "every caller hands over the freshly built message")]
    fn send_input(&self, msg: MessageRef) {
        let target = self.input_target.borrow().clone();
        target.expect("+0x40 null: the original falls over here").do_message(&msg);
    }

    /// Whether Init ran without a Shutdown after it.
    pub fn is_initialized(&self) -> bool {
        self.st.borrow().initialized
    }

    /// The count of `EnableUserInput` calls; cursor emulation is on while it is above zero.
    pub fn user_input_count(&self) -> i32 {
        self.st.borrow().user_input_count
    }

    /// Generates an input event of the given type and action. Bugs kept on purpose: cursor-key up and down both send event 7, and the canvas is read before the action is checked.
    pub fn generate_input_event(&self, ty: u32, action: u32, code: i32, char_code: i32, flags: u32) {
        match ty {
            INPUT_KEY => {
                if action.wrapping_sub(2) < 2 {
                    let ev = if action == ACTION_UP { 6 } else { 5 };
                    self.send_input(KeyMessage::new(ev, code.cast_unsigned(), flags, 0));
                    return;
                }
                if action != ACTION_STROKE {
                    return;
                }
                let mut ch = char_code;
                if ch == 0 {
                    // C-locale `tolower`, as in the original.
                    ch = if flags & 1 == 0 { ascii_tolower(code) } else { code };
                }
                self.generate_input_event(INPUT_KEY, ACTION_DOWN, code, 0, flags);
                self.generate_input_event(INPUT_CHAR, ACTION_STROKE, ch, 0, flags);
                self.generate_input_event(INPUT_KEY, ACTION_UP, code, 0, flags);
            }
            INPUT_CURSOR_KEY => {
                let canvas = self.canvas.borrow().clone().expect("+0x38 null: the original falls over here");
                let x = canvas.last_cursor_position_x();
                let y = canvas.last_cursor_position_y();
                if action.wrapping_sub(2) < 2 {
                    self.send_input(MouseMessage::new(7, x, y, flags, 0));
                    return;
                }
                if action != ACTION_STROKE {
                    return;
                }
                self.generate_input_event(INPUT_CURSOR_KEY, ACTION_DOWN, code, 0, flags);
                self.generate_input_event(INPUT_CURSOR_KEY, ACTION_UP, code, 0, flags);
            }
            INPUT_CHAR => {
                // // The UTF-16 unit is the low u16 of `a4`.
                for b in utf16_unit_to_utf8(code.trunc::<u16>()) {
                    self.send_input(KeyMessage::new(4, i32::from(b.cast_signed()).cast_unsigned(), flags, 0));
                }
            }
            INPUT_CURSOR_MOVE => self.low_level_set_cursor_screen_position(code, char_code),
            INPUT_CURSOR_WHEEL => {
                let canvas = self.canvas.borrow().clone().expect("+0x38 null: the original falls over here");
                let x = canvas.last_cursor_position_x();
                let y = canvas.last_cursor_position_y();
                self.send_input(MouseMessage::new(14, x, y, flags, code));
            }
            _ => {}
        }
    }

    fn wm(&self) -> Rc<dyn CommandWinMgr> {
        self.win_mgr.borrow().clone().expect("+0x28 null: the original falls over here")
    }

    fn fw(&self) -> &dyn CommandSupportFramework {
        self.fw.as_deref().expect("RZGetFramework null")
    }

    /// Message handler; always returns true.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let ty = msg.get_type();
        // Reads the two parameter sets before the switch.
        let (pi, po) = cmd_params(msg);
        let param = |i: u32| pi.index(i).expect("cGZCommandParameterSet::operator[] null");
        let cmp =
            |i: u32, s: &std::ffi::CStr| u32::from(pi.compare_parameter_string(i, s.as_ptr(), false).trunc::<u8>());
        match ty {
            0x8ba12d0f => {
                // WinMessageBox
                let mut text = EngineString::new();
                param(0).get_val_string(&mut text);
                let mut title = EngineString::new();
                param(1).get_val_string(&mut title);
                let flags = param(2).get_val_uint32_2();
                let b = param(3).get_val_bool_2();
                self.wm().msg_box(&text, &title, flags, b, 0);
            }
            0xcba12cfa => {
                // GZWinClickButton: button in the middle of the window, events 7 and 10.
                let w = self.get_window(&*pi);
                po.set_status_parameter_value(2);
                let Some(w) = w else { return true };
                if let Some(_btn) = w.query_interface(IID_IGZ_WIN_BTN) {
                    for ev in [7u32, 10] {
                        let x = w.get_w() / 2;
                        let y = w.get_h() / 2;
                        let m = Message { msg_type: ev, data1: i64::from(x), data2: i64::from(y), data3: 0 };
                        self.wm().post_message_to_target(&w, &m);
                    }
                    po.set_status_parameter_value(0);
                }
            }
            0xabb151c8 => {
                // WinShowWindow
                let w = self.get_window(&*pi);
                po.set_status_parameter_value(2);
                let Some(w) = w else { return true };
                if param(2).get_val_bool_2() {
                    w.show_window()
                } else {
                    w.hide_window()
                };
                po.set_status_parameter_value(0);
            }
            0xeba12cfd => {
                // WinSetWindowText
                let w = self.get_window(&*pi);
                po.set_status_parameter_value(2);
                let Some(w) = w else { return true };
                let mut s = EngineString::new();
                param(2).get_val_string(&mut s);
                w.set_caption(&s);
                po.set_status_parameter_value(0);
            }
            0xcbb153e3 | 0x2bb153d0 => {
                po.set_status_parameter_value(2);
            }
            0x8ba12cf2 => {
                // WinGenerateInputEvent
                let ity = if cmp(0, c"key") != 0 {
                    1
                } else if cmp(0, c"cursorKey") != 0 {
                    2
                } else if cmp(0, c"char") != 0 {
                    3
                } else if cmp(0, c"cursorMove") != 0 {
                    4
                } else {
                    cmp(0, c"cursorWheel") * 5
                };
                let act = if cmp(1, c"stroke") != 0 {
                    1
                } else if cmp(1, c"up") != 0 {
                    2
                } else if cmp(1, c"down") != 0 {
                    3
                } else {
                    cmp(1, c"move") << 2
                };
                let keyed = ity.wrapping_sub(1) <= 2;
                let mut a4 = param(2).get_val_sint32_2();
                if keyed && a4 == 0 {
                    let mut s = EngineString::new();
                    param(2).get_val_string(&mut s);
                    a4 = Self::convert_key_string_to_value(&mut s);
                }
                let a5 = if keyed {
                    let mut s = EngineString::new();
                    param(3).get_val_string(&mut s);
                    Self::convert_key_string_to_value(&mut s)
                } else {
                    0
                };
                // Modifiers: parameters 4..6 (GetParameter, may be missing), a single string.
                let mods = [pi.get_parameter(4), pi.get_parameter(5), pi.get_parameter(6)];
                let mut s = EngineString::new();
                let mut flags = 0u32;
                for m in mods.iter().flatten() {
                    m.get_val_string(&mut s);
                    if find_ci_at_start(&s, "con") {
                        flags |= 2;
                    } else if find_ci_at_start(&s, "shi") {
                        flags |= 1;
                    } else if find_ci_at_start(&s, "alt") {
                        flags |= 4;
                    }
                }
                self.generate_input_event(ity, act, a4, a5, flags);
            }
            0xabb17c0e => {
                // Window creation: the UI key is type 0, group 0x96a006b0.
                let id = param(0).get_val_uint32_2();
                let parent_id = param(1).get_val_uint32_2();
                let inst = param(2).get_val_uint32_2();
                let key = PersistResourceKey { type_id: 0, group_id: 0x96a006b0, instance_id: inst };
                po.set_status_parameter_value(2);
                let Some(mut parent) = self.main_window.borrow().clone() else { return true };
                if parent_id != 0 {
                    let Some(p) = parent.get_child_window_from_id_recursive(parent_id) else { return true };
                    parent = p;
                }
                let Some(win) = self.fw().create_window_from_script(&key, &parent, id) else { return true };
                let mut r = 0i32;
                if cmp(0xfffffffe, c"Modal") != 0 {
                    r = self.wm().do_modal_win(&win).trunc::<i32>();
                    if cmp(0xfffffffe, c"NoDestroy") == 0 {
                        self.wm().destroy_window(&win);
                    }
                }
                let v = self.fw().make_variant_sint32(r);
                po.set_parameter(0, &*v);
                po.set_status_parameter_value(0);
            }
            0xaba12ce8 => {
                // GZWinIsWindowPresent
                let w = self.get_window(&*pi);
                po.set_status_parameter_value(if w.is_none() { 2 } else { 0 });
            }
            0x0ba11ef8 => {
                // WinMoveCursorToPosition
                let x = param(0).get_val_sint32_2();
                let y = param(1).get_val_sint32_2();
                let speed = param(2).get_val_float32_2();
                let wait = param(3).get_val_bool_2();
                self.move_cursor_to_position(x, y, speed, wait, &*po);
            }
            0xebb151d7 => {
                // WinDestroyWindow
                let w = self.get_window(&*pi);
                po.set_status_parameter_value(2);
                let Some(w) = w else { return true };
                self.wm().destroy_window(&w);
                po.set_status_parameter_value(0);
            }
            0x2ba12da6 => {
                // Selects a listbox item: uses the list box interface when the window is one, otherwise the grid (with the arguments swapped).
                let w = self.get_window(&*pi);
                po.set_status_parameter_value(2);
                let Some(w) = w else { return true };
                if let Some(lb) = w.query_interface(IID_IGZ_WIN_LIST_BOX) {
                    let CommandWinFace::ListBox(lb) = lb else {
                        panic!("InterfaceLookup(cIGZWinListBox) answered another face")
                    };
                    let index = param(2).get_val_sint32_2();
                    lb.set_selection(index, true);
                    po.set_status_parameter_value(0);
                } else if let Some(g) = w.query_interface(IID_GZ_WIN_GRID) {
                    let CommandWinFace::Grid(g) = g else {
                        panic!("InterfaceLookup(cGZWinGrid) answered another face")
                    };
                    let column = param(2).get_val_sint32_2();
                    let row = param(3).get_val_sint32_2();
                    g.set_selection(row, column);
                    po.set_status_parameter_value(0);
                }
            }
            0x4ba12cee => {
                // WinEnableUserInput
                let enable = param(0).get_val_bool_2();
                let kb = cmp(1, c"keyboard") != 0 || cmp(2, c"keyboard") != 0;
                let cur =
                    cmp(1, c"cursor") != 0 || cmp(2, c"cursor") != 0 || cmp(1, c"mouse") != 0 || cmp(2, c"mouse") != 0;
                self.enable_user_input(enable, kb, cur);
            }
            0x4bb151b8 => {
                // WinMoveWindow
                let w = self.get_window(&*pi);
                po.set_status_parameter_value(2);
                let Some(w) = w else { return true };
                let x = param(2).get_val_sint32_2();
                let y = param(3).get_val_sint32_2();
                w.win_move_to(x, y);
                po.set_status_parameter_value(0);
            }
            0x4ba12ce5 => {
                // WinMoveCursorToWindow: status 0 comes after MoveCursorToPosition.
                let w = self.get_window(&*pi);
                po.set_status_parameter_value(2);
                let Some(w) = w else { return true };
                let mut x = w.get_w() / 2;
                let mut y = w.get_h() / 2;
                w.window_to_screen_coordinates(&mut x, &mut y);
                let speed = param(2).get_val_float32_2();
                let wait = param(3).get_val_bool_2();
                self.move_cursor_to_position(x, y, speed, wait, &*po);
                po.set_status_parameter_value(0);
            }
            0x4ba6c540 => {
                // WinWaitForWindow
                let wait = param(2).get_val_bool_2();
                let mut w = self.get_window(&*pi);
                if wait {
                    while w.is_none() {
                        self.fw().game_delay(100, true);
                        w = self.get_window(&*pi);
                    }
                } else if w.is_none() {
                    po.set_status_parameter_value(1);
                }
            }
            _ => {}
        }
        true
    }

    /// Moves the cursor toward the target point over time. Floats are computed in this order: step = elapsed * max(4, speed) / 1000 (constants 4.0, 1000.0, 2.0, 1.0, and the initial distance `FLT_MAX`); moves step / dist of the vector. Bug kept on purpose: the target x/y is overwritten with each new point, so with `wait` the walk ends one step later at that first point.
    pub fn move_cursor_to_position(
        &self,
        mut x: i32,
        mut y: i32,
        speed: f32,
        wait: bool,
        params: &dyn CommandParameterSetInterface,
    ) {
        if !self.with_timer(|t| t.is_timer_running()) {
            self.with_timer(|t| t.start());
        }
        // maxss 4.0, speed: returns speed when the comparison fails (NaN included).
        let speed = if 4.0f32 > speed { 4.0f32 } else { speed };
        let mut dist = f32::MAX;
        loop {
            let canvas = self.canvas.borrow().clone().expect("+0x38 null: the original falls over here");
            let cx = canvas.last_cursor_position_x();
            let cy = canvas.last_cursor_position_y();
            let elapsed = self.with_timer(|t| t.get_elapsed_time());
            let step = elapsed.to_f32_lossy() * speed / 1000.0f32;
            if step >= 2.0f32 {
                self.with_timer(|t| t.restart());
                let dx = x.wrapping_sub(cx);
                let dy = y.wrapping_sub(cy);
                let d2 = dx.wrapping_mul(dx).wrapping_add(dy.wrapping_mul(dy));
                let d = (d2.to_f32_lossy()).sqrt();
                if step >= d {
                    break;
                }
                dist = d;
                let r = step / d;
                x = cvttss2si(dx.to_f32_lossy() * r + cx.to_f32_lossy());
                y = cvttss2si(dy.to_f32_lossy() * r + cy.to_f32_lossy());
                self.low_level_set_cursor_screen_position(x, y);
            }
            if !wait {
                params.set_status_parameter_value(1);
                return;
            }
            self.with_timer(|t| t.delay(50));
            if !(dist > 1.0f32) {
                break;
            }
        }
        self.low_level_set_cursor_screen_position(x, y);
        self.with_timer(|t| t.stop());
    }

    /// Parameter 0 is the window ID, parameter 1 the parent's ID (0 = the main window); the search is recursive, starting from the main window.
    pub fn get_window(&self, params: &dyn CommandParameterSetInterface) -> Option<Rc<dyn CommandWin>> {
        let id = params.index(0).expect("parameter 0").get_val_uint32_2();
        let parent_id = params.index(1).expect("parameter 1").get_val_uint32_2();
        let mut w = self.main_window.borrow().clone()?;
        if parent_id != 0 {
            w = w.get_child_window_from_id_recursive(parent_id)?;
        }
        w.get_child_window_from_id_recursive(id)
    }

    /// Enable user input: uses a counter, `user_input_count`; on the 0->1 and 1->0 transitions it turns the
    /// graphics system's cursor emulation on or off.
    pub fn enable_user_input(&self, enable: bool, kb: bool, cur: bool) {
        if !kb && !cur {
            return;
        }
        let n = self.st.borrow().user_input_count;
        let emulate = if enable {
            self.st.borrow_mut().user_input_count = n.wrapping_add(1);
            if n != 0 {
                return;
            }
            true
        } else {
            if n <= 0 {
                return;
            }
            self.st.borrow_mut().user_input_count = n - 1;
            if n - 1 != 0 {
                return;
            }
            false
        };
        if let Some(gs) = self.fw.as_ref().and_then(|f| f.get_graphic_system2()) {
            gs.enable_cursor_emulation(emulate);
        }
    }

    /// Does not use self. Trims and lowercases the caller's string in place. An alphanumeric character becomes `c - 32` (digits too: '5' -> 21). "0x" at the start means hex. Only digits (or an empty string) are parsed with atoi. Otherwise the names are matched by `find != npos`, in table order. "f<digit>" gives 111 + n. "numpad" erases the first 6 bytes (not where it was found) and decides on the rest.
    pub fn convert_key_string_to_value(s: &mut EngineString) -> i32 {
        s.trim();
        s.make_lower();
        let b = s.to_char().as_bytes().to_vec();
        if b.len() == 1 && b[0].is_ascii_alphanumeric() {
            return i32::from(b[0].cast_signed()) - 32;
        }
        if find(&b, b"0x") == Some(0) {
            return atou32_hex(&b).cast_signed();
        }
        if b.iter().all(u8::is_ascii_digit) {
            return c_atoi(&b);
        }
        for (name, v) in KEY_NAMES {
            // One-byte names only match at position 0 (`find(c) == 0`).
            let hit = if name.len() == 1 {
                b.first() == Some(&name.as_bytes()[0])
            } else {
                find(&b, name.as_bytes()).is_some()
            };
            if hit {
                return v;
            }
        }
        if b.first() == Some(&b'f') && b.len() >= 2 && b[1].is_ascii_digit() {
            erase_front(s, &b, 1);
            s.trim();
            return c_atoi(s.to_char().as_bytes()).wrapping_add(111);
        }
        if find(&b, b"numpad").is_none() {
            return 0;
        }
        erase_front(s, &b, 6);
        s.trim();
        let r = s.to_char().as_bytes().to_vec();
        let Some(&c0) = r.first() else { return 0 };
        if c0.is_ascii_digit() {
            return c_atoi(&r);
        }
        for (c, v) in [(b'*', 106), (b'+', 107), (b'-', 109), (b'.', 110), (b'/', 111)] {
            if r.contains(&c) {
                return v;
            }
        }
        0
    }
}

/// The names, in test order (a match means `find != npos`; one-byte names need `find == 0`).
const KEY_NAMES: [(&str, i32); 46] = [
    ("numlock", 144),
    ("capslock", 20),
    ("scrolllock", 145),
    ("back", 8),
    ("tab", 9),
    ("return", 13),
    ("enter", 13),
    ("pause", 19),
    ("break", 3),
    ("cancel", 3),
    ("esc", 27),
    ("space", 32),
    ("pageup", 33),
    ("pagedown", 34),
    ("end", 35),
    ("home", 36),
    ("left", 37),
    ("up", 38),
    ("right", 39),
    ("down", 40),
    ("printscreen", 44),
    ("insert", 45),
    ("delete", 46),
    ("help", 47),
    ("`", 192),
    ("~", 192),
    ("-", 189),
    ("_", 189),
    ("=", 187),
    ("+", 187),
    ("[", 219),
    ("{", 219),
    ("]", 221),
    ("}", 221),
    ("\\", 220),
    ("|", 220),
    (";", 186),
    (":", 186),
    ("'", 222),
    ("\"", 222),
    (",", 188),
    ("<", 188),
    (".", 190),
    (">", 190),
    ("/", 191),
    ("?", 191),
];

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// `std::string::erase(0, n)` over the bytes (the `EngineString`'s String may cut a multibyte character, and
/// the rest becomes lossy; a divergence only outside ASCII).
fn erase_front(s: &mut EngineString, b: &[u8], n: usize) {
    let rest = String::from_utf8_lossy(&b[n.min(b.len())..]).into_owned();
    s.strncpy(&rest, rest.len());
}

/// /// Like the Mac libc atoi: `(int)strtol(s, 0, 10)` (strtol saturates at 64 bits; the cut is to
/// 32).
fn c_atoi(s: &[u8]) -> i32 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while matches!(at(i), b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let neg = at(i) == b'-';
    if matches!(at(i), b'+' | b'-') {
        i += 1;
    }
    let mut v: i128 = 0;
    while at(i).is_ascii_digit() {
        v = (v * 10 + i128::from(at(i) - b'0')).min(1 << 64);
        i += 1;
    }
    let v = if neg { (-v).max(i128::from(i64::MIN)) } else { v.min(i128::from(i64::MAX)) };
    (v.trunc::<i64>()).trunc::<i32>()
}

/// Parses a hex number: skips leading spaces, accepts an optional "0x", then up to 8 hex digits. A copy of `net::command_generator::rz_atou32_hex` (av_lib does not depend on net).
fn atou32_hex(s: &[u8]) -> u32 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut p = 0;
    while matches!(at(p), b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        p += 1;
    }
    let skip = if at(p) == b'0' && (at(p + 1) | 0x20) == b'x' { 2 } else { 0 };
    let mut v = 0u32;
    for k in 0..8 {
        let Some(d) = (at(p + skip + k) as char).to_digit(16) else { break };
        v = v.wrapping_mul(16).wrapping_add(d);
    }
    v
}

impl CommandSystemSupport for WinCommandSystemSupport {
    fn ref_count_cell(&self) -> &Cell<u32> {
        &self.ref_count
    }
}

impl framework::message2::MessageTarget2Interface for WinCommandSystemSupport {
    /// Message handler for this object.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl Drop for WinCommandSystemSupport {
    /// Releases the timer, then the input target, the canvas, the main window, and the window manager,
    /// in that order, and last the auto-notification set (it only frees the set; notifications are not
    /// removed here).
    fn drop(&mut self) {
        drop(self.timer.get_mut().take());
        drop(self.input_target.get_mut().take());
        drop(self.canvas.get_mut().take());
        drop(self.main_window.get_mut().take());
        drop(self.win_mgr.get_mut().take());
    }
}

#[cfg(test)]
mod tests;

/// Tests for the command system, using test doubles. The real parameter set and variant types carry the parameters. Every loop that can spin (`WaitForWindow`, `MoveCursorToPosition`, Delay) has a guard in the doubles so a regression fails instead of hanging.
#[cfg(test)]
mod tests_win;

// Misc command-system support, and the utility functions that its message handler calls.

use std::collections::BTreeMap;

/// Enables or disables popup modal dialogs through the app's popup-dialog setter. Without the app,
/// nothing happens.
pub fn set_popup_modal_dialogs_enabled(enabled: bool) {
    if let Some(app) = ctx().try_sc4() {
        app.set_popup_dialogs_enabled(enabled);
    }
}

/// `ASLCocoa_FindFolderPath`('desk' = 0x6465736b, true, buf) on the Mac: the POSIX path of the user's
/// Desktop folder, created if missing (kCreateFolder). Platform divergence (the port does not call
/// Cocoa): `framework::os::desktop_dir` (`$HOME/Desktop` on the Mac), with `create_dir_all`;
/// without it, or without the folder, false.
fn asl_find_desktop_folder() -> Option<String> {
    let p = framework::os::desktop_dir()?;
    if !p.is_dir() && std::fs::create_dir_all(&p).is_err() {
        return None;
    }
    Some(p.to_string_lossy().into_owned())
}

/// Gets the data directory via `crate::sl_accessor::data_directory`.
fn sl_data_directory(out: &mut EngineString) {
    crate::sl_accessor::data_directory(out);
}

/// If the Desktop folder is available, its path is copied through a conversion with encoding -2, which only applies `FromChar` (slot 6) to the bytes unchanged, and then "/" is appended. Otherwise, uses the data directory.
pub fn get_desktop_directory(out: &mut EngineString) {
    match asl_find_desktop_folder() {
        None => sl_data_directory(out),
        Some(path) => {
            out.copy_from(&EngineString::from_str(&path));
            out.append("/");
        }
    }
}

/// Takes a snapshot of the given rectangle and saves it to the file. Without a buffer, returns false.
/// With the graphics object, calls its save-to-file with the path, the buffer and 100; without it,
/// false. Releases the buffer in both cases. Only a single byte of result is meaningful, so this
/// returns a bool.
pub fn take_snapshot_to_file(path: &EngineString, x: i32, y: i32, w: u32, h: u32) -> bool {
    let Some(buffer) = crate::utility::take_snapshot(x, y, w, h) else {
        return false;
    };
    let ok = match ctx().try_gf() {
        None => false,
        Some(gf) => gf.save_to_file_2(path, &*buffer, 100),
    };
    drop(buffer);
    ok
}

/// Process memory info: five u32 fields (20 bytes). The message handler's `GetMemInfo` reads offsets 0x0, 0x4, 0x8, 0xc and 0x10.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessMemInfo {
    pub faults: u32,
    pub ram_max: u32,
    pub ram: u32,
    pub disk: u32,
    pub disk_max: u32,
}

/// On the Mac build it only returns the zeroed 20-byte record.
pub fn process_mem_info() -> ProcessMemInfo {
    ProcessMemInfo::default()
}

/// Walks the parameter IDs from the first one until -1; each ID >= first (unsigned) appends an empty string to the vector and fills it with that parameter's string value. The vector is not cleared beforehand.
pub fn convert_command_parameters_to_string_array(
    params: &dyn CommandParameterSetInterface,
    first: u32,
    out: &mut Vec<EngineString>,
) {
    let mut id = params.get_first_parameter_id();
    while id != u32::MAX {
        if id >= first {
            out.push(EngineString::new());
            let v = params.index(id).expect("operator[] null: the original falls over here");
            v.get_val_string(out.last_mut().expect("acabou de crescer"));
        }
        id = params.get_next_parameter_id(id);
    }
}

/// Appends to `out` (without clearing) each non-empty string, with a space before each one except the one at index 0 (an empty index-0 entry leaves the space in front of the next). A string is treated as already quoted if it starts and ends with a quote; if it is not quoted and contains a space or tab, it is wrapped in quotes. Searches are byte by byte and case-sensitive.
pub fn convert_string_array_to_argument_string(args: &[EngineString], out: &mut EngineString) {
    //     // The count is 32 bits.
    let count = args.len().trunc::<u32>() as usize;
    for (i, s) in args.iter().enumerate().take(count) {
        let b = s.as_str().as_bytes();
        if b.is_empty() {
            continue;
        }
        if i != 0 {
            out.append(" ");
        }
        let first_quote = b.iter().position(|&c| c == b'"');
        let last_quote = b.iter().rposition(|&c| c == b'"');
        let quoted = first_quote == Some(0) && last_quote == Some(b.len() - 1);
        let has_space = b.contains(&b' ') || b.contains(&b'\t');
        if !quoted && has_space {
            out.append("\"");
            out.append(s.as_str());
            out.append("\"");
        } else {
            out.append(s.as_str());
        }
    }
}

/// Holds two ordered sets of names: those still expected and those already arrived. Ordering is byte-wise (common prefix, then length), the same as `std::less<EngineString>`. `do_message` moves the expected set into the arrived set when the expected message comes in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MessageWaitInfo {
    /// A set of strings.
    pub pending: BTreeSet<String>,
    /// A set of strings.
    pub received: BTreeSet<String>,
}

impl Clone for MessageWaitInfo {
    /// Clones both sets, copying the expected set and then the arrived set element by element, inserting with a hint at the end.
    fn clone(&self) -> Self {
        Self { pending: self.pending.iter().cloned().collect(), received: self.received.iter().cloned().collect() }
    }
}

/// The 35 commands registered by `init`, in order, with a null description. `shutdown` unregisters only the first 33, in the same order: `GetOccupantCount` and `GetMemInfo` stay registered (kept bug).
pub const MISC_COMMANDS: [(u32, &str); 35] = [
    (0xabac4ee4, "ListCommands"),
    (0x2bb40833, "SetDebugLevel"),
    (0x6bbc0dad, "CreateGZLog"),
    (0x8ba12d18, "GZLog"),
    (0x4bc4581c, "SetGZLogLevel"),
    (0x8bbd797f, "Assert"),
    (0x0ba12d1b, "RZCheckHeap"),
    (0xabac067c, "ExecuteScript"),
    (0x4c149310, "GetDateAndTime"),
    (0xebac13fa, "GetTimerTime"),
    (0x2bac2385, "GetFrameCount"),
    (0x0bbef8a5, "GetFrameRate"),
    (0xabac26b5, "ExecuteCheat"),
    (0xcbac32f4, "WaitForMessage2"),
    (0xebac3957, "CancelWaitForMessage2"),
    (0x0bbc1580, "GetPathDirectory"),
    (0xebbc158b, "GetPathFileName"),
    (0xcbb14bdc, "GetDirectory"),
    (0x8bb14dcb, "GetRandomNumber"),
    (0x8bb14dd6, "GetRandomInteger"),
    (0x2bb17574, "TakeSnapshot"),
    (0xcbb17c11, "GameDelay"),
    (0xcbb17c12, "GamePause"),
    (0x4bb17c4d, "ReadRegistry"),
    (0x2bb17c4e, "WriteRegistry"),
    (0x0bb17c64, "ViewWebBrowser"),
    (0xabb17c74, "SendMessage"),
    (0x0bb5c013, "GetAppState"),
    (0x6bb9bbe3, "SetScriptAutoYield"),
    (0x0bc24f90, "CreateException"),
    (0x0bce8aa5, "GetPopupModalDialogsSafe"),
    (0xabce8aa7, "GetPopupModalDialogsEnabled"),
    (0x6bce8ae6, "SetPopupModalDialogsEnabled"),
    (0x6bcecfce, "GetOccupantCount"),
    (0xcc363667, "GetMemInfo"),
];
/// How many entries of `MISC_COMMANDS` `shutdown` unregisters.
pub const MISC_COMMANDS_UNREGISTERED: usize = 33;

/// The message types added to the auto-notification set by the constructor, in order: those of `MISC_COMMANDS`, except that the 32nd repeats 0x0bce8aa5 (`GetPopupModalDialogsSafe`) in place of 0xabce8aa7 (`GetPopupModalDialogsEnabled`). Kept bug: the set holds 34 types and `GetPopupModalDialogsEnabled` never arrives by notification.
pub const MISC_AUTO_MSG_TYPES: [u32; 35] = [
    <msg::Msgabac4ee4 as MessageId>::ID,
    <msg::Msg2bb40833 as MessageId>::ID,
    <msg::Msg6bbc0dad as MessageId>::ID,
    <msg::Msg8ba12d18 as MessageId>::ID,
    <msg::Msg4bc4581c as MessageId>::ID,
    <msg::Msg8bbd797f as MessageId>::ID,
    <msg::Msg0ba12d1b as MessageId>::ID,
    <msg::Msgabac067c as MessageId>::ID,
    <msg::Msg4c149310 as MessageId>::ID,
    <msg::Msgebac13fa as MessageId>::ID,
    <msg::Msg2bac2385 as MessageId>::ID,
    <msg::Msg0bbef8a5 as MessageId>::ID,
    <msg::Msgabac26b5 as MessageId>::ID,
    <msg::Msgcbac32f4 as MessageId>::ID,
    <msg::Msgebac3957 as MessageId>::ID,
    <msg::Msg0bbc1580 as MessageId>::ID,
    <msg::Msgebbc158b as MessageId>::ID,
    <msg::Msgcbb14bdc as MessageId>::ID,
    <msg::Msg8bb14dcb as MessageId>::ID,
    <msg::Msg8bb14dd6 as MessageId>::ID,
    <msg::Msg2bb17574 as MessageId>::ID,
    <msg::Msgcbb17c11 as MessageId>::ID,
    <msg::Msgcbb17c12 as MessageId>::ID,
    <msg::Msg4bb17c4d as MessageId>::ID,
    <msg::Msg2bb17c4e as MessageId>::ID,
    <msg::Msg0bb17c64 as MessageId>::ID,
    <msg::Msgabb17c74 as MessageId>::ID,
    <msg::Msg0bb5c013 as MessageId>::ID,
    <msg::Msg6bb9bbe3 as MessageId>::ID,
    <msg::Msg0bc24f90 as MessageId>::ID,
    <msg::Msg0bce8aa5 as MessageId>::ID,
    <msg::Msg0bce8aa5 as MessageId>::ID,
    <msg::Msg6bce8ae6 as MessageId>::ID,
    <msg::Msg6bcecfce as MessageId>::ID,
    <msg::Msgcc363667 as MessageId>::ID,
];

/// MiscCommandSystemSupport (sizeof 0x68). Objeto COM: `Rc` com estado em `Cell`/`RefCell`.
pub struct MiscCommandSystemSupport {
    self_weak: Weak<MiscCommandSystemSupport>,
    fw: Option<Rc<dyn CommandSupportFramework>>,
    /// Counts the references to this object.
    ref_count: Cell<u32>,
    /// Plain-data init flag.
    st: RefCell<SupportState>,
    /// The auto-message notification.
    pub auto_msg: RefCell<AutoMsg2Notification>,
    /// The command server. Shutdown does not release it; only the destructor does.
    pub command_server: RefCell<Option<Rc<dyn CommandServerReg>>>,
    /// The message server interface.
    pub message_server: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// A map from unsigned integer keys to `MessageWaitInfo`: the messages expected
    /// (`WaitForMessage2`).
    pub wait_infos: RefCell<BTreeMap<u32, MessageWaitInfo>>,
    /// The random number generator, seeded with 0 in the constructor.
    /// Used to produce random numbers.
    pub random: RefCell<framework::random::Random>,
}

impl MiscCommandSystemSupport {
    /// Starts with the counter and a second field zeroed, an empty auto-message set, null servers, an empty map, a random source seeded with 0, and the 35 types of `MISC_AUTO_MSG_TYPES` added.
    pub fn new(fw: Option<Rc<dyn CommandSupportFramework>>) -> Rc<Self> {
        let mut auto_msg = AutoMsg2Notification::default();
        for t in MISC_AUTO_MSG_TYPES {
            auto_msg.add_message_type(t);
        }
        Rc::new_cyclic(|w| Self {
            self_weak: w.clone(),
            fw,
            ref_count: Cell::new(0),
            st: RefCell::new(SupportState::default()),
            auto_msg: RefCell::new(auto_msg),
            command_server: RefCell::new(None),
            message_server: RefCell::new(None),
            wait_infos: RefCell::new(BTreeMap::new()),
            random: RefCell::new(framework::random::Random::new(0)),
        })
    }

    fn as_target(&self) -> TargetRef {
        self.self_weak.upgrade().expect("cGZMiscCommandSystemSupport vivo") as TargetRef
    }

    /// Looks up the message server on the framework and adds all notifications. A missing server is not handled.
    fn add_all_notifications(&self) {
        let ms2 = self.fw.as_ref().and_then(|f| f.get_message_server2());
        let target = self.as_target();
        for t in self.auto_msg.borrow().types() {
            ms2.as_ref().expect("cIGZMessageServer2 null: the original falls over here").add_notification(&target, t);
        }
    }

    /// Removes all auto-message notifications.
    fn remove_all_notifications(&self) {
        let ms2 = self.fw.as_ref().and_then(|f| f.get_message_server2());
        let target = self.as_target();
        for t in self.auto_msg.borrow().types() {
            ms2.as_ref()
                .expect("cIGZMessageServer2 null: the original falls over here")
                .remove_notification(&target, t);
        }
    }

    /// Adds all notifications. With the command server, stores it and registers the 35 commands; without it, the stored server stays as it was. Then stores the message server, null if there is none. Always true. Reference counting is handled by `Rc`.
    pub fn init(&self) -> bool {
        if self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = true;
        self.add_all_notifications();
        if let Some(cs) = self.fw.as_ref().and_then(|f| f.get_command_server()) {
            *self.command_server.borrow_mut() = Some(cs.clone());
            for (id, name) in MISC_COMMANDS {
                cs.register_command(id, name, None);
            }
        }
        let ms2 = self.fw.as_ref().and_then(|f| f.get_message_server2());
        *self.message_server.borrow_mut() = ms2;
        true
    }

    /// Removes the notification for each expected type in the map, in ascending order (a full map with no message server is not handled). Clears the map, removes all notifications, and unregisters the first 33 commands if the command server is set (which it stays). Releases the message server. Always true.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = false;
        let keys: Vec<u32> = self.wait_infos.borrow().keys().copied().collect();
        if !keys.is_empty() {
            let ms2 = self.message_server.borrow().clone();
            let ms2 = ms2.expect("cIGZMessageServer2 +0x30 null: the original falls over here");
            let target = self.as_target();
            for t in keys {
                ms2.remove_notification(&target, t);
            }
        }
        self.wait_infos.borrow_mut().clear();
        self.remove_all_notifications();
        let cs = self.command_server.borrow().clone();
        if let Some(cs) = cs {
            for (id, _) in &MISC_COMMANDS[..MISC_COMMANDS_UNREGISTERED] {
                cs.unregister_command(*id);
            }
        }
        let ms2 = self.message_server.borrow_mut().take();
        drop(ms2);
        true
    }
}

impl CommandSystemSupport for MiscCommandSystemSupport {
    fn ref_count_cell(&self) -> &Cell<u32> {
        &self.ref_count
    }
}

impl framework::message2::MessageTarget2Interface for MiscCommandSystemSupport {
    /// Message handler entry point; forwards to `do_message_impl`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl Drop for MiscCommandSystemSupport {
    /// Clears the map, releases the message and command servers, then drops the auto-message set.
    fn drop(&mut self) {
        self.wait_infos.get_mut().clear();
        drop(self.message_server.get_mut().take());
        drop(self.command_server.get_mut().take());
    }
}

use framework::cast::*;
use framework::variant::VariantValue;

/// Lua script server interface: the slots that `do_message` uses. Obtained from the framework by its service and interface ids.
pub trait CommandLuaScriptServer {
    fn run_script_string(&self, script: &EngineString, name: &EngineString, args: &EngineString) -> i32;
    fn run_script_file(&self, path: &EngineString, args: &EngineString) -> i32;
    fn get_current_running_script_id(&self) -> i32;
    fn set_script_auto_yield_enabled(&self, id: i32, enabled: bool);
}

/// Os tipos de `WaitForMessage2` e `CancelWaitForMessage2` (`MISC_COMMANDS`).
const WAIT_FOR_MESSAGE2: u32 = 0xcbac32f4;
const CANCEL_WAIT_FOR_MESSAGE2: u32 = 0xebac3957;

// Heap check: always returns true. A local stand-in, since the framework here has no heap.
fn check_heap() -> bool {
    true
}

// Heap allocated size: always returns 0. A local stand-in, since the framework here has no heap.
fn get_heap_allocated_size() -> u32 {
    0
}

// Returns a high-resolution counter value. A local stand-in, because the framework here has no timer yet and SDL is no longer used (winit instead).
fn timer_cycle() -> u64 {
    // The platform clock (framework::clock, virtual in the test kernel's deterministic mode).
    framework::clock::sdl_get_performance_counter()
}

// File exists check: true when `stat` succeeds. The path is passed through unchanged, since UTF-8 paths are the identity here. Rust's metadata follows links as stat does.
fn file_exists(path: &EngineString) -> bool {
    std::fs::metadata(path.as_str()).is_ok()
}

// Returns today's date.
fn date_today() -> framework::date::JulianDate {
    framework::date::JulianDate::today()
}

// Reference Julian day that the framework's static initializer sets. Not ported yet; the mini time-display window also waits for it. The initializer sets year 0, which counts from Julian day 2415386. This port assumes the framework is already initialized beforehand.
fn time_ref_date_jday() -> u32 {
    framework::date::JulianDate::from_day_year(0, 0).jday()
}

// The log service lives in the `tools` crate, which this crate does not depend on. The service, the output stream type and the back end come in through seams; whoever wires it (avenue) registers them with [`set_gz_log_service_source`].

/// Ids used to look up the log service from the framework (service id and interface id).
pub const LOG_SERVICE_ID: u32 = 0x09b6_9c4e;
pub const LOG_SERVICE_IID: u32 = 0x09b6_9c46;

/// O OutputFileStream que o `CreateLog` abre (new de 0x28 B, `AddRef`).
pub trait LogStreamInj {
    /// The stream's error check: non-zero means it failed.
    fn get_error(&self) -> bool;
}

/// The back end that the log service returns.
pub trait LogBackEndInj {
    /// Sets the output level for a group. `None` stands for the null pointer, which means all
    /// groups.
    fn set_output_level(&self, group: Option<&str>, level: i32);
}

/// `Log::cIService` e o que o `CreateLog` faz em volta dele.
pub trait LogServiceInj {
    /// Removes the file at the given path.
    fn remove_file(&self, path: &EngineString);
    /// Opens a new output file stream on `path` with the four flags, and takes a reference to it.
    fn open_stream(&self, path: &EngineString, a: bool, b: bool, c: bool, d: bool) -> Rc<dyn LogStreamInj>;
    /// Adds an output stream with a name, a stream and a timestamp flag.
    /// Returns the back end, or `None` (false).
    fn add_output_stream(
        &self,
        name: &str,
        stream: &Rc<dyn LogStreamInj>,
        timestamp: bool,
    ) -> Option<Rc<dyn LogBackEndInj>>;
}

/// Looks up the framework and then the log service from it.
/// Returns `None` when the framework is null or the service is missing.
pub type LogServiceSource = fn() -> Option<Rc<dyn LogServiceInj>>;

thread_local! {
    static GZ_LOG_SERVICE_SOURCE: Cell<Option<LogServiceSource>> = const { Cell::new(None) };
}

/// Registra a fonte do `Log::cIService` (o avenue, que depende do `tools`).
pub fn set_gz_log_service_source(f: Option<LogServiceSource>) {
    GZ_LOG_SERVICE_SOURCE.with(|c| c.set(f));
}

fn log_service() -> Option<Rc<dyn LogServiceInj>> {
    match GZ_LOG_SERVICE_SOURCE.with(std::cell::Cell::get) {
        Some(f) => f(),
        // Without a registered source, the framework does not have the service: the lookup fails and `sc4_create_gz_log` returns false.
        None => None,
    }
}

/// `isdigit` of the _`DefaultRuneLocale` for a signed `char`: only the ASCII '0'..'9' (negatives are
/// not even checked).
fn rune_is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

/// `atoi`: `strtol(s, 0, 10)` truncated to int (here the text starts with a digit; the long overflow
/// saturates at `LONG_MAX`, which becomes -1).
fn atoi_digits(s: &[u8]) -> i32 {
    let mut v: i64 = 0;
    let mut sat = false;
    for &c in s.iter().take_while(|c| c.is_ascii_digit()) {
        if let Some(x) = v.checked_mul(10).and_then(|x| x.checked_add(i64::from(c - b'0'))) {
            v = x;
        } else {
            sat = true;
            break;
        }
    }
    if sat { i64::MAX.trunc::<i32>() } else { v.trunc::<i32>() }
}

/// Creates the log. Returns false without a framework or log service. Without `keep`, removes the existing file first. Opens an output stream on `file` with flags derived from `a3` and `keep`; on error returns false. Registers the stream with the back end; with no back end, returns false. Otherwise the back end's level is reset to null and 0, and each of up to 16 comma-separated items in `groups` is handled. Each item is trimmed. Empty items are skipped. An item starting with a digit takes its level from the leading number (atoi), and the digits are removed and the rest trimmed again; otherwise the level is 0x7fffffff. An item in quotes (3 or more characters) loses the quotes. A non-empty item sets its level, where 'all' (case-insensitive) means no filter. Returns true.
pub fn create_log(file: &EngineString, groups: &EngineString, append: bool, keep: bool) -> bool {
    let Some(svc) = log_service() else { return false };
    if !keep {
        svc.remove_file(file);
    }
    let stream = svc.open_stream(file, true, false, !append, keep);
    if stream.get_error() {
        return false;
    }
    let Some(be) = svc.add_output_stream(groups.as_str(), &stream, false) else { return false };
    be.set_output_level(None, 0);
    let items = av_win::controls::grid::script::parse_delimited_text(groups.as_str().as_bytes(), b',', 16);
    for item in items {
        let mut t = EngineString::from_str(&String::from_utf8_lossy(&item));
        t.trim();
        let mut s: Vec<u8> = t.as_str().as_bytes().to_vec();
        if s.is_empty() {
            continue;
        }
        let level;
        if (s[0].cast_signed()) >= 0 && rune_is_digit(s[0]) {
            level = atoi_digits(&s);
            while !s.is_empty() && (s[0].cast_signed()) >= 0 && rune_is_digit(s[0]) {
                s.remove(0);
            }
            let mut r = EngineString::from_str(&String::from_utf8_lossy(&s));
            r.trim();
            s = r.as_str().as_bytes().to_vec();
        } else {
            level = 0x7fff_ffff;
        }
        if s.len() >= 3 && s[0] == b'"' && s[s.len() - 1] == b'"' {
            s.remove(0);
            let n = s.len();
            s.truncate(n - 1);
        }
        if s.is_empty() {
            continue;
        }
        let g = String::from_utf8_lossy(&s).into_owned();
        if g.eq_ignore_ascii_case("all") {
            be.set_output_level(None, level);
        } else {
            be.set_output_level(Some(&g), level);
        }
    }
    true
}

// Alias for `sc4_create_gz_log`.
fn create_gz_log_r_o0_04c(name: &EngineString, path: &EngineString, append: bool, keep: bool) -> bool {
    create_log(name, path, append, keep)
}

/// `time()` + `localtime()` of the original (`framework::os::localtime`: `localtime_r`, the same
/// fields without the static buffer).
fn local_now() -> framework::os::Tm {
    // time() through the platform clock (framework::clock; fixed in deterministic mode).
    framework::os::localtime(framework::clock::c_time()).unwrap_or_default()
}

/// `SL::spMS2` as MessageServer2Interface (same pattern as av-lib/src/demand.rs).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The ApplicationInterface of `SL::spSC4` as the `Utility`'s `AppUtil` (the same object).
struct AppRef<'a>(&'a dyn av_iface::ApplicationInterface);

impl crate::utility::AppUtil for AppRef<'_> {
    fn get_popup_dialogs_enabled(&self) -> bool {
        crate::utility::AppUtil::get_popup_dialogs_enabled(self.0)
    }
    fn hidden_pause_clock(&self, pause: bool) {
        crate::utility::AppUtil::hidden_pause_clock(self.0, pause);
    }
}

/// Erases the first `n` bytes, then left-trims only spaces and tabs, byte by byte.
fn erase_front_ltrim(s: &mut EngineString, n: usize) {
    let b = s.as_str().as_bytes();
    let b = &b[n.min(b.len())..];
    let i = b.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(b.len());
    let out = String::from_utf8_lossy(&b[i..]).into_owned();
    s.copy_from(&EngineString::from_str(&out));
}

impl MiscCommandSystemSupport {
    fn fw_seam(&self) -> &dyn CommandSupportFramework {
        self.fw.as_deref().expect("RZGetFramework null: the original falls over here")
    }

    /// Dispatches on the message type. Reads the type, the parameters and the results before the match; always true. Results go out through `SetParameter` with a variant of the matching type and through `SetStatusParameterValue`. Types without a match arm, and `GetMemInfo` (which has no return at the end), fall through into the handling of expected messages (`on_waited_message`).
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let ty = msg.get_type();
        let (pi, po) = cmd_params(msg);
        let param = |i: u32| pi.index(i).expect("cGZCommandParameterSet::operator[] null");
        // Compares the parameter with a string. The original tests only the low byte of the result.
        let cmp = |i: u32, s: &std::ffi::CStr| pi.compare_parameter_string(i, s.as_ptr(), false) & 0xff != 0;
        let set = |i: u32, v: VariantValue| {
            let var = self.fw_seam().make_variant(v);
            po.set_parameter(i, &*var);
        };
        // -2: the two indices that CompareParameterString accepts as "any parameter".
        const ANY: u32 = (-2i32).cast_unsigned();
        match ty {
            // ListCommands, Log, Assert e SetLogLevel: nada no Mac.
            0xabac4ee4 | 0x8ba12d18 | 0x8bbd797f | 0x4bc4581c => return true,
            0x2bb40833 => {
                // Sets the debug level on the framework to 0, 1 or 2.
                let Some(fw) = self.fw.as_deref() else { return true };
                let level = if cmp(0, c"None") {
                    0
                } else if cmp(0, c"Logging") {
                    1
                } else {
                    2
                };
                fw.set_debug_level(level);
                return true;
            }
            0xabac067c => {
                // ExecuteScript
                self.execute_script(&*pi, &*po);
                return true;
            }
            0x4c149310 => {
                // GetDateAndTime
                let mut out = EngineString::new();
                let is_date = cmp(ANY, c"date");
                let is_time = cmp(ANY, c"time");
                if !is_time || is_date {
                    let d = date_today();
                    // Appends the date as month/day/year.
                    out.append(&format!("{}/{}/{}", d.month(), d.day_of_month(), d.year()));
                }
                if !is_date || is_time {
                    let tm = local_now();
                    let d = framework::date::JulianDate::new(
                        (tm.mon + 1).cast_unsigned(),
                        tm.mday.cast_unsigned(),
                        (tm.year + 1900).cast_unsigned(),
                    );
                    // Kept 32-bit arithmetic: the product by 86400 wraps around, and the remainder by 86400 inherits that.
                    let secs: u32 = if d.jday() == 0 {
                        0
                    } else {
                        d.jday().wrapping_sub(time_ref_date_jday()).wrapping_mul(86400).wrapping_add(
                            (tm.hour.cast_unsigned()).wrapping_mul(3600).wrapping_add(
                                (tm.sec.cast_unsigned()).wrapping_add((tm.min.cast_unsigned()).wrapping_mul(60)),
                            ),
                        )
                    };
                    let t = format!("{}:{:02}:{:02}", secs % 86400 / 3600, secs % 3600 / 60, secs % 60);
                    if !out.as_str().is_empty() {
                        out.append(" ");
                    }
                    out.append(&t);
                }
                set(0, VariantValue::from(out.as_str().to_string()));
                return true;
            }
            0x6bb9bbe3 => {
                // SetScriptAutoYield: id -1 = the script that is running.
                let mut id = param(0).get_val_sint32_2();
                let enabled = param(1).get_val_bool_2();
                let lua = self.fw.as_deref().and_then(CommandSupportFramework::get_lua_script_server);
                if let Some(lua) = lua {
                    if id == -1 {
                        id = lua.get_current_running_script_id();
                        if id != -1 {
                            lua.set_script_auto_yield_enabled(id, enabled);
                        }
                    } else {
                        lua.set_script_auto_yield_enabled(id, enabled);
                    }
                }
                return true;
            }
            0x6bbc0dad => {
                // CreateLog
                let mut name = EngineString::new();
                param(0).get_val_string(&mut name);
                if name.as_str().is_empty() {
                    po.set_status_parameter_value(2);
                } else {
                    let mut path = EngineString::new();
                    param(1).get_val_string(&mut path);
                    let mut flag = false;
                    param(2).get_val_bool(&mut flag);
                    if !create_gz_log_r_o0_04c(&name, &path, false, flag) {
                        po.set_status_parameter_value(2);
                    }
                }
                return true;
            }
            0x6bce8ae6 => {
                //                 // Sets whether popup modal dialogs are enabled; it reports no
                //                 status.
                set_popup_modal_dialogs_enabled(param(0).get_val_bool_2());
                return true;
            }
            0x6bcecfce => {
                // Counts the occupants. With the city and the occupant manager, builds a
                // string-specification occupant filter from the parameters
                // and gets the occupants inside the bounding box; the list's size (32 bits) is read
                // before the list is released.
                let mut count = 0u32;
                let mut ok = false;
                if ctx().try_city().is_some()
                    && let Some(om) = ctx().try_occupant_manager()
                {
                    let mut specs = Vec::new();
                    convert_command_parameters_to_string_array(&*pi, 0, &mut specs);
                    let filter = Rc::new(crate::occupant_filter::StringSpecificationOccupantFilter::from_specs(&specs));
                    let mut list = Vec::new();
                    crate::occupant_filter::StringSpecificationOccupantFilter::get_occupants_by_bbox(
                        &filter,
                        &mut list,
                        u32::MAX,
                    );
                    count = list.len().trunc::<u32>();
                    om.release_occupant_list(&mut list);
                    drop(filter);
                    list.clear();
                    ok = true;
                }
                set(0, VariantValue::from(count));
                if !ok {
                    po.set_status_parameter_value(2);
                }
                return true;
            }
            0x0bce8aa5 => {
                // GetPopupModalDialogsSafe
                let mut safe = false;
                self.fw_seam()
                    .with_utility_services(&mut |svc| safe = crate::utility::get_popup_modal_dialogs_safe(svc));
                set(0, VariantValue::from(safe));
                return true;
            }
            0x2bac2385 => {
                //                 // Gets the frame count. When there is no app (`win_sc4_app` is
                //                 None), returns 0.0 as a float, like the frame rate getter does.
                match self.fw_seam().win_app() {
                    None => set(0, VariantValue::from(0.0f32)),
                    Some(app) => set(0, VariantValue::from(app.get_frame_count().cast_unsigned())),
                }
                return true;
            }
            0x0bbef8a5 => {
                // GetFrameRate
                match self.fw_seam().win_app() {
                    None => set(0, VariantValue::from(0.0f32)),
                    Some(app) => set(0, VariantValue::from(app.get_frame_rate())),
                }
                return true;
            }
            0x2bb17574 => {
                //                 // Takes a snapshot: status is 2 before; 0 if the snapshot was
                //                 written.
                let mut path = EngineString::new();
                param(0).get_val_string(&mut path);
                po.set_status_parameter_value(2);
                if !path.as_str().is_empty() {
                    let x = param(1).get_val_uint32_2().cast_signed();
                    let y = param(2).get_val_uint32_2().cast_signed();
                    let w = param(3).get_val_uint32_2();
                    let h = param(4).get_val_uint32_2();
                    if w != 0 && h != 0 && take_snapshot_to_file(&path, x, y, w, h) {
                        po.set_status_parameter_value(0);
                    }
                }
                return true;
            }
            0x0bc24f90 => {
                // CreateException: on the Mac it only reads the parameters.
                let mut s = EngineString::new();
                param(0).get_val_string(&mut s);
                let mut b = false;
                param(1).get_val_bool(&mut b);
                return true;
            }
            0x0ba12d1b => {
                // CheckHeap
                if !check_heap() {
                    po.set_status_parameter_value(2);
                }
                return true;
            }
            0x0bb17c64 | 0x4bb17c4d | 0x2bb17c4e => {
                // ViewWebBrowser: the read and write registry paths share the same code (kept bug).
                let mut url = EngineString::new();
                param(0).get_val_string(&mut url);
                let b = param(1).get_val_bool_2();
                if !crate::utility::view_external_web_browser(&url, !b) {
                    po.set_status_parameter_value(2);
                }
                return true;
            }
            0x0bbc1580 => {
                // GetPathDirectory: calls the path-directory helper and discards the result, so nothing goes to the results. The function is pure and the framework here does not have it yet, so this code does not call it (same effect).
                let mut s = EngineString::new();
                param(0).get_val_string(&mut s);
                po.set_status_parameter_value(if s.as_str().is_empty() { 2 } else { 0 });
                return true;
            }
            0xebbc158b => {
                // GetPathFileName: same pattern as GetPathDirectory, using the path-name helper with the flag negated and the result discarded.
                let mut s = EngineString::new();
                param(0).get_val_string(&mut s);
                if s.as_str().is_empty() {
                    po.set_status_parameter_value(2);
                } else {
                    let _with_ext = !param(1).get_val_bool_2();
                    po.set_status_parameter_value(0);
                }
                return true;
            }
            0x0bb5c013 => {
                // GetAppState: returns the app state as an integer variant.
                // If no game app is available (`try_sc4` returns nothing), the result is 0.
                match ctx().try_sc4() {
                    None => set(0, VariantValue::from(0i32)),
                    Some(app) => set(0, VariantValue::from(app.get_app_state())),
                }
                return true;
            }
            0xabce8aa7 => {
                // GetPopupModalDialogsEnabled
                let app = ctx().try_sc4();
                let r = app.as_deref().map(AppRef);
                let svc = crate::utility::UtilityServices {
                    app: r.as_ref().map(|a| a as &dyn crate::utility::AppUtil),
                    ..Default::default()
                };
                set(0, VariantValue::from(crate::utility::get_popup_modal_dialogs_enabled(&svc)));
                return true;
            }
            WAIT_FOR_MESSAGE2 | CANCEL_WAIT_FOR_MESSAGE2 => {
                self.wait_for_message(ty, &*pi, &*po);
                return true;
            }
            0xcbb17c11 => {
                // GameDelay: "frames" uses parameter 1 and false; otherwise 1 with "time" or 0, and true.
                if cmp(0, c"frames") {
                    let n = param(1).get_val_uint32_2();
                    self.fw_seam().game_delay(n, false);
                } else {
                    let i = u32::from(cmp(0, c"time"));
                    let n = param(i).get_val_uint32_2();
                    self.fw_seam().game_delay(n, true);
                }
                return true;
            }
            0xcc363667 => {
                // GetMemInfo: no `return` at the end, so it continues to the expected-messages handling.
                self.get_mem_info(&*pi, &*po);
            }
            0xcbb14bdc => {
                // GetDirectory: the directory by name; unknown name gives status 1 and the empty
                // string comes out the same way.
                let app = ctx().try_sc4();
                let a = || app.as_ref().expect("SL::spSC4 null: the original falls over here");
                let mut s = EngineString::new();
                if cmp(0, c"App") {
                    a().get_app_directory(&mut s);
                } else if cmp(0, c"CDApp") {
                    a().get_cd_app_directory(&mut s);
                } else if cmp(0, c"Data") {
                    a().get_data_directory(&mut s, -1);
                } else if cmp(0, c"UserData") {
                    a().get_user_data_directory(&mut s);
                } else if cmp(0, c"CDData") {
                    a().get_cd_data_directory(&mut s, -1);
                } else if cmp(0, c"Plugin") {
                    a().get_plugin_directory(&mut s);
                } else if cmp(0, c"UserPlugin") {
                    a().get_user_plugin_directory(&mut s);
                } else if cmp(0, c"CDPlugin") {
                    a().get_cd_plugin_directory(&mut s);
                } else if cmp(0, c"Region") {
                    a().get_regions_directory(&mut s);
                } else if cmp(0, c"MySim") {
                    a().get_my_sim_directory(&mut s);
                } else if cmp(0, c"Album") {
                    a().get_album_directory(&mut s);
                } else if cmp(0, c"TestScripts") {
                    a().get_test_script_directory(&mut s);
                } else if cmp(0, c"Temp") {
                    a().get_temp_directory(&mut s);
                } else if cmp(0, c"Desktop") {
                    get_desktop_directory(&mut s);
                } else {
                    po.set_status_parameter_value(1);
                }
                set(0, VariantValue::from(s.as_str().to_string()));
                return true;
            }
            0xcbb17c12 => {
                // GamePause
                let pause = param(0).get_val_bool_2();
                let (draw, anim, sim, clock) = if cmp(ANY, c"All") {
                    (true, true, true, true)
                } else {
                    let d = cmp(ANY, c"Draw");
                    let a = cmp(ANY, c"Animation");
                    let s = cmp(ANY, c"SimulationClock");
                    let c = cmp(ANY, c"24HourClock");
                    (d, a, s, c)
                };
                self.fw_seam().with_utility_services(&mut |svc| {
                    crate::utility::pause_game(pause, draw, anim, sim, clock, svc);
                });
                return true;
            }
            0xebac13fa => {
                // GetTimerTime: the cycle is read before the string (which is not used).
                let cycle = timer_cycle();
                let mut s = EngineString::new();
                param(0).get_val_string(&mut s);
                set(0, VariantValue::from(cycle));
                return true;
            }
            0x8bb14dcb => {
                // GetRandomNumber: returns a value in [a, b) when b > a, otherwise in [a, 1.0 + a).
                let a = param(0).get_val_float64_2();
                let b = param(1).get_val_float64_2();
                let hi = if b <= a { 1.0 + a } else { b };
                let r = self.random.borrow_mut().random_double_range_uniform(a, hi);
                set(0, VariantValue::from(r));
                return true;
            }
            0x8bb14dd6 => {
                // GetRandomInteger: returns an integer in [a, max(a, b) + 1).
                let a = param(0).get_val_sint32_2();
                let b = param(1).get_val_sint32_2();
                let hi = if b < a { a } else { b };
                let r = self.random.borrow_mut().random_sint32_range_uniform(a, hi.wrapping_add(1));
                set(0, VariantValue::from(r));
                return true;
            }
            0xabac26b5 => {
                // ExecuteCheat
                let ccm = ctx().try_ccm();
                po.set_status_parameter_value(2);
                let Some(ccm) = ccm else { return true };
                let mut text = EngineString::new();
                let mut name = EngineString::new();
                let cs = self.command_server.borrow().clone().expect("+0x28 null: the original falls over here");
                cs.convert_command_to_string(0xabac26b5, &*pi, &mut text);
                cs.get_command_info(0xabac26b5, &mut name, None);
                erase_front_ltrim(&mut text, name.as_str().len());
                let mut id = 0u32;
                let ok = ccm.do_default_cheat_code_processing(text.as_str(), &mut id);
                if id != 0 && ok {
                    po.set_status_parameter_value(0);
                }
                return true;
            }
            0xabb17c74 => {
                // SendMessage: "post" in parameter 1 chooses PostMessage2.
                let t = param(0).get_val_uint32_2();
                let post = cmp(1, c"post");
                let d1 = param(2).get_val_uint32_2();
                let d2 = param(3).get_val_uint32_2();
                let d3 = param(4).get_val_uint32_2();
                let d4 = param(5).get_val_uint32_2();
                let ms2 = sl_ms2();
                let svc = crate::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
                if post {
                    crate::utility::broadcast_message2(t, d1, d2, d3, d4, None, &svc);
                } else {
                    crate::utility::send_message2(t, d1, d2, d3, d4, None, &svc);
                }
                return true;
            }
            _ => {}
        }
        self.on_waited_message(ty);
        true
    }

    /// Common tail of `do_message`: if `ty` is in the map, the names it was waiting for move to the set of names already arrived, and the waiting set is emptied.
    fn on_waited_message(&self, ty: u32) {
        let mut map = self.wait_infos.borrow_mut();
        if let Some(info) = map.get_mut(&ty) {
            for s in std::mem::take(&mut info.pending) {
                info.received.insert(s);
            }
        }
    }

    /// Handles `WaitForMessage2` and `CancelWaitForMessage2`. Parameter 0 is the type (0 means nothing), parameter 1 the name (empty means nothing). Without an entry for the type: Wait creates one with the name waiting, registers the notification with the message server and returns status 1; Cancel returns status 0. With an entry: Wait, if the name has already arrived, removes it from there and returns 0; otherwise ensures the name is waiting and returns 1. Cancel removes it from both sets and returns 0. Then, if nothing is waiting, the notification is removed and, if nothing has arrived either, the entry is erased.
    fn wait_for_message(&self, ty: u32, pi: &dyn CommandParameterSetInterface, po: &dyn CommandParameterSetInterface) {
        let t = pi.index(0).expect("cGZCommandParameterSet::operator[] null").get_val_uint32_2();
        if t == 0 {
            return;
        }
        let mut s = EngineString::new();
        pi.index(1).expect("cGZCommandParameterSet::operator[] null").get_val_string(&mut s);
        if s.as_str().is_empty() {
            return;
        }
        let name = s.as_str().to_string();
        let found = self.wait_infos.borrow().contains_key(&t);
        let ms2 = || self.message_server.borrow().clone().expect("+0x30 null: the original falls over here");
        if !found {
            if ty == WAIT_FOR_MESSAGE2 {
                // Copies an empty `MessageWaitInfo`, puts the name in the waiting set, and inserts it into the map.
                let mut info = MessageWaitInfo::default().clone();
                info.pending.insert(name);
                self.wait_infos.borrow_mut().entry(t).or_insert(info);
                ms2().add_notification(&self.as_target(), t);
                po.set_status_parameter_value(1);
            } else {
                po.set_status_parameter_value(0);
            }
            return;
        }
        let status = {
            let mut map = self.wait_infos.borrow_mut();
            let info = map.get_mut(&t).expect("achado acima");
            if ty == WAIT_FOR_MESSAGE2 {
                if info.received.remove(&name) {
                    0
                } else {
                    info.pending.insert(name);
                    1
                }
            } else {
                info.pending.remove(&name);
                info.received.remove(&name);
                0
            }
        };
        po.set_status_parameter_value(status);
        let waiting_empty = self.wait_infos.borrow()[&t].pending.is_empty();
        if waiting_empty {
            ms2().remove_notification(&self.as_target(), t);
            if self.wait_infos.borrow()[&t].received.is_empty() {
                self.wait_infos.borrow_mut().remove(&t);
            }
        }
    }

    /// Parameter 0, in lowercase, selects the value; empty returns all six (malloc, ram, disk, faults, `ram_max`, `disk_max`) at indices 0 to 5. malloc is the heap allocated size >> 10; the others come from the process memory info fields. All values are unsigned int variants.
    fn get_mem_info(&self, pi: &dyn CommandParameterSetInterface, po: &dyn CommandParameterSetInterface) {
        let mut s = EngineString::new();
        pi.index(0).expect("cGZCommandParameterSet::operator[] null").get_val_string(&mut s);
        // Only ASCII letters matter for the comparisons, so lowercasing is ASCII-only.
        let sel = s.as_str().to_ascii_lowercase();
        let heap = get_heap_allocated_size();
        let info = process_mem_info();
        let malloc = heap >> 10;
        let set = |i: u32, v: u32| {
            let var = self.fw_seam().make_variant(VariantValue::from(v));
            po.set_parameter(i, &*var);
        };
        match sel.as_str() {
            "" => {
                for (i, v) in
                    [malloc, info.ram, info.disk, info.faults, info.ram_max, info.disk_max].into_iter().enumerate()
                {
                    set(i.trunc::<u32>(), v);
                }
            }
            "malloc" => set(0, malloc),
            "ram" => set(0, info.ram),
            "disk" => set(0, info.disk),
            "faults" => set(0, info.faults),
            "ram_max" => set(0, info.ram_max),
            "disk_max" => set(0, info.disk_max),
            _ => {}
        }
    }

    /// With the script server, status 2 and parameter 0 as the path. If that path is an existing file, it is run with `RunScriptFile`, with parameters 1.. as arguments.
    /// Otherwise parameters 0..2 are the key (type, group, instance) of a record in the property-record manager. The record is read in full, but the formatted name of the key falls into the text string buffer. So the name is run as a script and the name passed stays empty. This bug is kept.
    /// Arguments: parameters 3... Status 0 if the `RunScript` call does not give -1.
    fn execute_script(&self, pi: &dyn CommandParameterSetInterface, po: &dyn CommandParameterSetInterface) {
        let param = |i: u32| pi.index(i).expect("cGZCommandParameterSet::operator[] null");
        let lua = self.fw.as_deref().and_then(CommandSupportFramework::get_lua_script_server);
        po.set_status_parameter_value(2);
        let Some(lua) = lua else { return };
        let mut path = EngineString::new();
        param(0).get_val_string(&mut path);
        if file_exists(&path) {
            let mut v = Vec::new();
            convert_command_parameters_to_string_array(pi, 1, &mut v);
            let mut args = EngineString::new();
            convert_string_array_to_argument_string(&v, &mut args);
            if lua.run_script_file(&path, &args) != -1 {
                po.set_status_parameter_value(0);
            }
            return;
        }
        let key = PersistResourceKey {
            type_id: param(0).get_val_uint32_2(),
            group_id: param(1).get_val_uint32_2(),
            instance_id: param(2).get_val_uint32_2(),
        };
        let rm = ctx().rm();
        let seg = rm.find_db_segment(&key);
        if let Some(sg) = &seg {
            let size = sg.get_record_size(&key);
            if size != 0 {
                let mut buf = vec![0u8; size as usize + 1];
                let mut n = size;
                sg.read_record(&key, buf.as_mut_ptr().cast::<std::ffi::c_void>(), &mut n);
                let name = EngineString::new();
                let script = EngineString::from_str(&format!(
                    "0x{:08x} 0x{:08x} 0x{:08x}",
                    key.type_id, key.group_id, key.instance_id
                ));
                let mut v = Vec::new();
                convert_command_parameters_to_string_array(pi, 3, &mut v);
                let mut args = EngineString::new();
                convert_string_array_to_argument_string(&v, &mut args);
                if lua.run_script_string(&script, &name, &args) != -1 {
                    po.set_status_parameter_value(0);
                }
            }
        }
        drop(seg);
    }
}

#[cfg(test)]
mod tests_misc;

/// The Misc `DoMessage` with fakes: the responses and the order of the calls follow what each test checks.
#[cfg(test)]
mod tests_command_messages;

/// The tool commands, in the order used by the constructor and by init: `AddMessageType` and `RegisterCommand(id, name, null)`.
pub const TOOL_COMMANDS: [(u32, &str); 7] = [
    (0xcbade58e, "PlaceNetwork"),
    (0x2badf573, "PlaceNetworkIntersection"),
    (0x2bb48d26, "PlaceLot"),
    (0xebb48d31, "PlaceZone"),
    (0x2bb48d41, "Demolish"),
    (0x0bb9853c, "GetViewTarget"),
    (0x8bb756a4, "SetViewTarget"),
];

/// The [`MessageServer2Interface`] service that the notification add and remove-all calls use, looked up with `GetFramework()->GetSystemService(0x04fa845b, 0x652294c7)`.
/// `None` without a framework or without the service.
fn tool_message_server2() -> Option<Rc<dyn MessageServer2Interface>> {
    av_iface::services::ctx().try_ms2_service()
}

/// The command server service used by Init and Shutdown, looked up through the framework's system
/// service call.
/// `None` without a framework or without the service.
fn tool_framework_command_server() -> Option<Rc<dyn CommandServerReg>> {
    av_iface::services::ctx().try_command_server_service()
}

/// Gets the camera control from the renderer.
/// `None` without a renderer or without a camera control.
fn tool_camera_control() -> Option<Rc<dyn av_iface::app::CameraControlInterface>> {
    ctx().try_renderer()?.get_camera_control()
}

/// Computes `((float)n + 0.5f) * 16.0f` in f32, the centre of cell `n`.
fn cell_center(n: f32) -> f32 {
    (n + 0.5f32) * 16.0f32
}

/// The tool command system support object. It keeps a reference count in `ref_count`, whether Init
/// has already run in `initialized`,
/// and the auto-message notification in `auto_msg`. COM object: `Rc` with its state in
/// `Cell`/`RefCell`.
pub struct ToolCommandSystemSupport {
    self_weak: Weak<ToolCommandSystemSupport>,
    /// The reference count.
    ref_count: Cell<u32>,
    /// Plain-data init flag.
    st: RefCell<SupportState>,
    /// The auto-message notification.
    pub auto_msg: RefCell<AutoMsg2Notification>,
}

impl ToolCommandSystemSupport {
    /// Starts with the count and the init flag cleared and an empty notification set. Then adds the 7 message types of `TOOL_COMMANDS`, in order with `AddMessageType`.
    pub fn new() -> Rc<Self> {
        let mut auto_msg = AutoMsg2Notification::default();
        for (t, _) in TOOL_COMMANDS {
            auto_msg.add_message_type(t);
        }
        Rc::new_cyclic(|w| Self {
            self_weak: w.clone(),
            ref_count: Cell::new(0),
            st: RefCell::new(SupportState::default()),
            auto_msg: RefCell::new(auto_msg),
        })
    }

    /// Whether Init ran without a Shutdown after it.
    pub fn is_initialized(&self) -> bool {
        self.st.borrow().initialized
    }

    fn as_target(&self) -> TargetRef {
        self.self_weak.upgrade().expect("cGZToolCommandSystemSupport alive") as TargetRef
    }

    /// Adds or removes notifications for all types. The server comes from the framework and is dereferenced without a null test, so a null server with a non-empty set would crash.
    /// The types are copied before the calls, so no borrow of the type list is held while the server runs.
    fn for_all_notifications(&self, add: bool) {
        let ms2 = tool_message_server2();
        let target = self.as_target();
        let types: Vec<u32> = self.auto_msg.borrow().types().collect();
        for t in types {
            let ms2 = ms2.as_ref().expect("cIGZMessageServer2 null: the original crashes here");
            if add {
                ms2.add_notification(&target, t)
            } else {
                ms2.remove_notification(&target, t)
            };
        }
    }

    /// Returns true at once when the init flag is set. Otherwise sets it, adds all notifications and, with the command server (service id `0xeb903a32`), registers the 7 commands with no description via `RegisterCommand`. Always true.
    pub fn init(&self) -> bool {
        if self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = true;
        self.for_all_notifications(true);
        if let Some(cs) = tool_framework_command_server() {
            for (id, name) in TOOL_COMMANDS {
                cs.register_command(id, name, None);
            }
        }
        true
    }

    /// Returns true at once when the init flag is clear. Otherwise clears it, unregisters the 7 commands with `UnregisterCommand` (when there is a server), then removes all notifications. Always true.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = false;
        if let Some(cs) = tool_framework_command_server() {
            for (id, _) in TOOL_COMMANDS {
                cs.unregister_command(id);
            }
        }
        self.for_all_notifications(false);
        true
    }

    /// Does not use the tool object's state.
    /// Without the command server, the terrain or the camera control it does nothing.
    /// Otherwise it disables user input, puts the view target at the centre of cell (x1, z1) with y taken from the terrain altitude,
    /// moves the cursor to its projection, presses the button, moves to (x2, z2) and releases.
    /// The cursor integers are truncated toward zero.
    /// Unlike the original game, the view utilities come from `ctx().view_utility_statics()` (the trait providing `ProjectPointToViewportCoordinates2D`),
    /// which is set once `avenue` stores it at boot. A null pointer makes the function return early.
    pub fn implement_gui_drag_operation(x1: i32, z1: i32, x2: i32, z2: i32) {
        let cs = ctx().try_command_server();
        let terrain = ctx().try_terrain();
        let cc = tool_camera_control();
        let (Some(cs), Some(terrain), Some(cc)) = (cs, terrain, cc) else { return };
        let vu = ctx().view_utility_statics();
        let mut p = [0.0f32; 3];
        cs.execute_command("GZWinEnableUserInput 0", 0xffffffff, None);
        p[0] = cell_center(x1.to_f32_lossy());
        p[2] = cell_center(z1.to_f32_lossy());
        p[1] = terrain.get_altitude(p[0], p[2]);
        cc.set_view_target_position(&av_iface::Vector3 { x: p[0], y: p[1], z: p[2] });
        vu.project_point_to_viewport_coordinates_2d(&mut p);
        let fmt = "GZWinMoveCursorToPosition %d %d 200 true";
        cs.execute_command_formatted(fmt, None, &[cvttss2si(p[0]), cvttss2si(p[1])]);
        cs.execute_command("GZWinGenerateInputEvent cursorKey down left", 0xffffffff, None);
        let mut q = [0.0f32; 3];
        q[0] = cell_center(x2.to_f32_lossy());
        q[2] = cell_center(z2.to_f32_lossy());
        q[1] = terrain.get_altitude(q[0], q[2]);
        vu.project_point_to_viewport_coordinates_2d(&mut q);
        cs.execute_command_formatted(fmt, None, &[cvttss2si(q[0]), cvttss2si(q[1])]);
        cs.execute_command("GZWinGenerateInputEvent cursorKey up left", 0xffffffff, None);
        cs.execute_command("GZWinEnableUserInput 1", 0xffffffff, None);
    }

    /// The region for the PlaceZone/Demolish commands: a `CellRegion<int>` built from the rectangle of parameters `first..first+3`, every word 0xffffffff (including bits past the height).
    /// Then `SetRectInclusion(r, true)` for each following rectangle from `more`, while x2 > x1 and y2 > y1 (signed), up to the rectangle starting at `last` (inclusive).
    fn command_region(
        param_at: &dyn Fn(u32) -> Rc<dyn VariantInterface>,
        first: u32,
        more: u32,
        last: u32,
    ) -> av_iface::CellRegion<i32> {
        let x1 = param_at(first).get_val_sint32_2();
        let y1 = param_at(first + 1).get_val_sint32_2();
        let x2 = param_at(first + 2).get_val_sint32_2();
        let y2 = param_at(first + 3).get_val_sint32_2();
        let w = 1u32.wrapping_sub(x1.cast_unsigned()).wrapping_add(x2.cast_unsigned());
        let h = 1u32.wrapping_sub(y1.cast_unsigned()).wrapping_add(y2.cast_unsigned());
        let words = (h >> 5) + u32::from(h & 31 != 0);
        let mut region = av_iface::CellRegion::<i32> {
            bounds: av_iface::GridRect { x1, y1, x2, y2 },
            unused_10: 0,
            width: w,
            height: h,
            row_word_count: words,
            rows: (0..w).map(|_| vec![u32::MAX; words as usize]).collect(),
        };
        let mut i = more;
        loop {
            let r = av_iface::GridRect {
                x1: param_at(i).get_val_sint32_2(),
                y1: param_at(i + 1).get_val_sint32_2(),
                x2: param_at(i + 2).get_val_sint32_2(),
                y2: param_at(i + 3).get_val_sint32_2(),
            };
            if r.x2 <= r.x1 || r.y2 <= r.y1 {
                break;
            }
            region.set_rect_inclusion(&r, true);
            let start = i;
            i += 4;
            if start >= last {
                break;
            }
        }
        region
    }

    /// Dispatches on the message type, after reading the type, the parameters (`GetVoid1`) and the results (`GetVoid2`).
    /// Unknown type: returns true without touching the status. Commands that do not end in success set status parameter 2 of the results. Always true.
    /// `GetVoid1` and `GetVoid2` are the command face of the message (`av_iface::sl::command_message_face`), read only for the 7 tool types. Other types do not copy the two pointers.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        use av_iface::sl;
        let ty = msg.get_type();
        if !TOOL_COMMANDS.iter().any(|(id, _)| *id == ty) {
            // Default case: returns true.
            return true;
        }
        let face = sl::command_message_face(msg).expect("GetVoid1/GetVoid2 of a message that is not a command");
        let pi = face.command_parameters();
        let po = face.command_output();
        drop(face);
        let param = |i: u32| pi.index(i).expect("cGZCommandParameterSet::operator[] null");
        // Compares the parameter with a string. The original tests only the low byte of the result.
        let cmp = |i: u32, s: &std::ffi::CStr| pi.compare_parameter_string(i, s.as_ptr(), false).trunc::<u8>() != 0;
        // Sets a parameter from a variant on the stack. The variant is converted to the interface
        // type before being passed.
        let set_out = |i: u32, v: VariantValue| {
            let var = variant_com(v);
            po.set_parameter(i, &*var);
        };
        match ty {
            0x2badf573 => {
                // PlaceNetworkIntersection: only reads the parameters.
                if param(0).get_val_uint32_2() != 0 {
                    for i in 1..5 {
                        param(i).get_val_sint32_2();
                    }
                    param(5).get_val_bool_2();
                }
            }
            0xebb48d31 => {
                // PlaceZone.
                if let (Some(_), Some(zm)) = (ctx().try_city(), ctx().try_zone_manager()) {
                    let zone = param(0).get_val_sint32_2();
                    let mut region = Self::command_region(&param, 1, 5, 61);
                    let not_sim = !cmp(0xfffffffe, c"Sim");
                    let mut cost: i64 = 0;
                    let mut n: i32 = 0;
                    if zm.place_zone(
                        &mut region,
                        zone,
                        true,
                        false,
                        not_sim,
                        true,
                        false,
                        Some(&mut cost),
                        Some(&mut n),
                        None,
                    ) {
                        set_out(0, VariantValue::from(cost));
                        return true;
                    }
                }
            }
            0x2bb48d41 => {
                // Demolish. The cost starts at 0 rather than uninitialised stack data; the demolish call overwrites it either way.
                if let (Some(_), Some(dm)) = (ctx().try_city(), ctx().try_demolition()) {
                    let region = Self::command_region(&param, 0, 4, 60);
                    let sim = cmp(0xfffffffe, c"Sim");
                    let none = cmp(0xfffffffe, c"None");
                    let explode = cmp(0xfffffffe, c"Explode");
                    let kind = if explode { 2 } else { u32::from(!none) };
                    let mut cost: i64 = 0;
                    let priv_ = av_iface::Demolition_PrivilegeType(u64::from(!sim));
                    if dm.demolish_region(true, &region, priv_, kind, false, None, Some(&mut cost), None, None, 0, 0) {
                        set_out(0, VariantValue::from(cost));
                        return true;
                    }
                }
            }
            0x8bb756a4 => {
                // SetViewTarget.
                if let (Some(_), Some(_)) = (ctx().try_city(), ctx().try_renderer()) {
                    let terrain = ctx().try_terrain();
                    let cc = tool_camera_control();
                    if let (Some(terrain), Some(cc)) = (terrain, cc) {
                        let cell = cmp(0, c"cell");
                        let p1 = param(1);
                        let (x, mut y, z);
                        if cell {
                            x = cell_center(p1.get_val_uint32_2().to_f32_lossy());
                            z = cell_center(param(2).get_val_uint32_2().to_f32_lossy());
                            y = terrain.get_altitude(x, z);
                        } else {
                            x = p1.get_val_float32_2();
                            y = param(2).get_val_float32_2();
                            z = param(3).get_val_float32_2();
                            if 0.0f32 > y {
                                y = terrain.get_altitude(x, z);
                            }
                        }
                        if cc.set_view_target_position(&av_iface::Vector3 { x, y, z }) {
                            return true;
                        }
                    }
                }
            }
            0x0bb9853c => {
                // GetViewTarget: reads the target from the camera control.
                if let (Some(_), Some(_)) = (ctx().try_city(), ctx().try_renderer()) {
                    let terrain = ctx().try_terrain();
                    let cc = tool_camera_control();
                    if let (Some(_), Some(cc)) = (terrain, cc) {
                        let t = cc.view_target_position();
                        if cmp(0, c"cell") {
                            set_out(0, VariantValue::from(cvttss2si(t.x * 0.0625f32)));
                            set_out(1, VariantValue::from(cvttss2si(t.z * 0.0625f32)));
                        } else {
                            set_out(0, VariantValue::from(t.x));
                            set_out(1, VariantValue::from(t.y));
                            set_out(2, VariantValue::from(t.z));
                        }
                        return true;
                    }
                }
            }
            0x2bb48d26 => {
                // PlaceLot.
                if ctx().try_city().is_some() {
                    let id = param(0).get_val_uint32_2();
                    if id != 0 {
                        let lcm = ctx().lot_configuration_manager();
                        if lcm.get_lot_configuration(id).is_some() {
                            let ctl = ctx().view_input_control_place_lot_statics().new_place_lot(0, id, 0, false);
                            if ctl.init() {
                                let x = param(1).get_val_uint32_2();
                                let z = param(2).get_val_uint32_2();
                                let pos = av_iface::Vector3 {
                                    x: (x << 4).to_f32_lossy(),
                                    y: 0.0,
                                    z: (z << 4).to_f32_lossy(),
                                };
                                let flag = param(4).get_val_bool_2();
                                param(5).get_val_bool_2();
                                // Bug of the original: the first three results are dropped; only
                                // "West" decides (rotation 0, else the Sint32 of parameter 3).
                                cmp(3, c"North");
                                cmp(3, c"East");
                                cmp(3, c"South");
                                let rot = if cmp(3, c"West") { 0 } else { param(3).get_val_sint32_2() };
                                // The output GridRect<int> (-0x60) is not initialized in the
                                // original; parameter 5 picks between two identical calls.
                                let mut rect = av_iface::GridRect::<i32>::default();
                                let ok = ctl.place_lot(&pos, rot, flag, &mut rect);
                                ctl.shutdown();
                                if ok {
                                    return true;
                                }
                            }
                            // When Init fails, only the Release happens.
                        }
                    }
                }
            }
            0xcbade58e => {
                // PlaceNetwork.
                if ctx().try_city().is_some() {
                    let names: [&std::ffi::CStr; 9] = [
                        c"Road",
                        c"Rail",
                        c"Highway",
                        c"Street",
                        c"Pipe",
                        c"PowerLine",
                        c"Avenue",
                        c"Subway",
                        c"LightRail",
                    ];
                    let net = match names.iter().position(|s| cmp(0, s)) {
                        Some(i) => i.trunc::<i32>(),
                        None => param(0).get_val_sint32_2(),
                    };
                    if net <= 12 {
                        let x1 = param(1).get_val_sint32_2();
                        let z1 = param(2).get_val_sint32_2();
                        let x2 = param(3).get_val_sint32_2();
                        let z2 = param(4).get_val_sint32_2();
                        let drag = param(5).get_val_bool_2();
                        let nm = crate::sl_accessor::network_manager()
                            .expect("SL::NetworkManager() null: the original crashes here");
                        let ty = av_iface::NetworkManager_eNetworkType(net.cast_unsigned());
                        if let Some(tool) = nm.get_network_tool(ty, false)
                            && tool.init()
                        {
                            let ok = if drag {
                                if let Some(ui) = tool.get_ui_tool() {
                                    Self::implement_gui_drag_operation(x1, z1, x2, z2);
                                    ui.shutdown();
                                }
                                false
                            } else {
                                tool.place_network_occupants(x1, z1, x2, z2, 0, None, true, -1).trunc::<u8>() != 0
                            };
                            tool.shutdown();
                            if ok {
                                return true;
                            }
                        }
                    }
                }
            }
            _ => unreachable!("filtered by TOOL_COMMANDS above"),
        }
        po.set_status_parameter_value(2);
        true
    }
}

impl CommandSystemSupport for ToolCommandSystemSupport {
    fn ref_count_cell(&self) -> &Cell<u32> {
        &self.ref_count
    }
}

impl framework::message2::MessageTarget2Interface for ToolCommandSystemSupport {
    /// Forwards to `do_message_impl`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

/// Teardown is done by the fields' Drop: the notification set is destroyed and its storage freed. There is no explicit Drop impl.
/// The object is freed when the last `Rc` goes away. The message server holds one per notification until shutdown.
const _: () = ();

/// ToolCommandSystemSupport (task M2): ctor/Init/Shutdown against the original's fixture,
/// `DoMessage` and `ImplementGUIDragOperation` with the generated fakes (`tools/sc4fake.py`) and
/// small doubles, following the machine code cited in each test.
#[cfg(test)]
mod tests_tool;

#[cfg(test)]
mod tests_plain_state;
