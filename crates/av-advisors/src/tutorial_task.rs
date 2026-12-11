//! A tutorial string is a string whose script text is a resource reference: `from_script_text` never stores the text, it only points the LTEXT key at the instance the text names.
//! The header constants (percentage zero and one hundred, `k_zero` and `k_one`, luminance and colour constants) are defined once where their types live, not copied into each file.

use av_iface::prelude::ctx;
use av_iface::{EngineString, PersistResourceKey};
use av_lib::sl_string::{LTEXT_TYPE, SLString};

pub const K_TUTORIAL_TASK_TABLE_NAME: &str = "tutorialtasks";
pub const K_TUTORIAL_INSTRUCTION_FIELD_NAME: &str = "instruction_msg";
pub const K_TUTORIAL_TRY_AGAIN_MSG_FIELD_NAME: &str = "try_again_msg";
pub const K_TUTORIAL_CONGRATULATION_MSG_FIELD_NAME: &str = "congratulation_msg";
pub const K_TUTORIAL_TASK_ACTION_NAME: &str = "task_action";
pub const K_TUTORIAL_TASK_FUNCTION_INDEX_NAME: &str = "function_index";
pub const K_TUTORIAL_TASK_START_X_NAME: &str = "startX";
pub const K_TUTORIAL_TASK_START_Z_NAME: &str = "startZ";
pub const K_TUTORIAL_TASK_END_X_NAME: &str = "endX";
pub const K_TUTORIAL_TASK_END_Z_NAME: &str = "endZ";
pub const K_TUTORIAL_TASK_ENABLE_BUTTONS_NAME: &str = "target_buttons";
pub const K_TUTORIAL_TASK_TARGET_GUID_NAME: &str = "target_guid";
pub const K_TUTORIAL_EXTRA_DATA_NAME: &str = "extraData";
pub const K_TUTORIAL_ZOOM_LEVEL_NAME: &str = "zoomLevel";
pub const K_TUTORIAL_CAMERA_X_NAME: &str = "cameraX";
pub const K_TUTORIAL_CAMERA_Z_NAME: &str = "cameraZ";
pub const K_TUTORIAL_TASK_DECAL_COLOR_NAME: &str = "decal_color";
pub const K_TUTORIAL_TASK_DEFAULT_DECAL_COLOR: &str = "selection_yellow";
pub const K_TUTORIAL_WINDOW_OFFSET_X_NAME: &str = "window_offsetX";
pub const K_TUTORIAL_WINDOW_OFFSET_Y_NAME: &str = "window_offsetY";
pub const K_TUTORIAL_NO_EDGE_SCROLL_NAME: &str = "no_edge_scroll";
pub const K_TUTORIAL_CSI_NAME: &str = "csi";

/// The string constants below are kept in the initializer's order (name, then text).
/// The tutorial UI window procedure keeps its own copy of the same list and adds four more (`tutorial_ui_win_proc::UI_STRING_CONSTANTS`).
pub const TASK_STRING_CONSTANTS: [(&str, &str); 22] = [
    ("kTutorialTaskTableName", K_TUTORIAL_TASK_TABLE_NAME),
    ("kTutorialInstructionFieldName", K_TUTORIAL_INSTRUCTION_FIELD_NAME),
    ("kTutorialTryAgainMsgFieldName", K_TUTORIAL_TRY_AGAIN_MSG_FIELD_NAME),
    ("kTutorialCongratulationMsgFieldName", K_TUTORIAL_CONGRATULATION_MSG_FIELD_NAME),
    ("kTutorialTaskActionName", K_TUTORIAL_TASK_ACTION_NAME),
    ("kTutorialTaskFunctionIndexName", K_TUTORIAL_TASK_FUNCTION_INDEX_NAME),
    ("kTutorialTaskStartXName", K_TUTORIAL_TASK_START_X_NAME),
    ("kTutorialTaskStartZName", K_TUTORIAL_TASK_START_Z_NAME),
    ("kTutorialTaskEndXName", K_TUTORIAL_TASK_END_X_NAME),
    ("kTutorialTaskEndZName", K_TUTORIAL_TASK_END_Z_NAME),
    ("kTutorialTaskEnableButtonsName", K_TUTORIAL_TASK_ENABLE_BUTTONS_NAME),
    ("kTutorialTaskTargetGUIDName", K_TUTORIAL_TASK_TARGET_GUID_NAME),
    ("kTutorialExtraDataName", K_TUTORIAL_EXTRA_DATA_NAME),
    ("kTutorialZoomLevelName", K_TUTORIAL_ZOOM_LEVEL_NAME),
    ("kTutorialCameraXName", K_TUTORIAL_CAMERA_X_NAME),
    ("kTutorialCameraZName", K_TUTORIAL_CAMERA_Z_NAME),
    ("kTutorialTaskDecalColorName", K_TUTORIAL_TASK_DECAL_COLOR_NAME),
    ("kTutorialTaskDefaultDecalColor", K_TUTORIAL_TASK_DEFAULT_DECAL_COLOR),
    ("kTutorialWindowOffsetXName", K_TUTORIAL_WINDOW_OFFSET_X_NAME),
    ("kTutorialWindowOffsetYName", K_TUTORIAL_WINDOW_OFFSET_Y_NAME),
    ("kTutorialNoEdgeScrollName", K_TUTORIAL_NO_EDGE_SCROLL_NAME),
    ("kTutorialCSIName", K_TUTORIAL_CSI_NAME),
];

/// Static initialization builds the string constants above (refcount zero, destroyed at exit) and the header constants.
/// Here all of them are compile-time constants, so there is nothing to run at startup.
pub fn global_init() {}

// ---------------------------------------------------------------- sscanf

/// `init` tries these `sscanf` formats in order: `text@0x%08x`, `text@%08x`, `text@%u`, `text@%i`.
const RES_KEY_FORMATS: [(&[u8], ScanConv); 4] = [
    (b"text@0x", ScanConv { base: 16, unsigned: true, width: 8 }),
    (b"text@", ScanConv { base: 16, unsigned: true, width: 8 }),
    (b"text@", ScanConv { base: 10, unsigned: true, width: 0 }),
    (b"text@", ScanConv { base: 0, unsigned: false, width: 0 }),
];

/// One integer conversion of the Mac libc's `vfscanf` (`%x`: base 16, `%u`: 10, `%i`: 0).
#[derive(Clone, Copy)]
struct ScanConv {
    base: u32,
    unsigned: bool,
    /// 0: no width (the libc caps it at its 512-byte buffer).
    width: usize,
}

/// `sscanf(s, "<lit><conv>", &int)` of the Mac libc (FreeBSD `__svfscanf`), only for the
/// formats above: the literal must match byte by byte, then the integer conversion. `Some(v)`
/// when sscanf returns 1 (one assignment); `None` for 0 or EOF. Whitespace is the C locale's.
fn sscanf_int(s: &[u8], lit: &[u8], conv: ScanConv) -> Option<u32> {
    // A C string: NUL ends the input.
    let s = &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())];
    let mut i = 0;
    for &c in lit {
        if s.get(i) != Some(&c) {
            return None;
        }
        i += 1;
    }
    // Numeric conversions skip leading white space (not counted in the width).
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    if i >= s.len() {
        return None; // input_failure: EOF
    }
    const SIGNOK: u32 = 1;
    const NDIGITS: u32 = 2;
    const NZDIGITS: u32 = 4;
    const PFXOK: u32 = 8;
    const HAVESIGN: u32 = 16;
    let mut width = if conv.width == 0 || conv.width > 512 { 512 } else { conv.width };
    let mut base = conv.base;
    let mut flags = SIGNOK | NDIGITS | NZDIGITS;
    if base == 16 {
        flags |= PFXOK;
    }
    let basefix = |b: u32| if b == 0 { 10 } else { b };
    let mut buf: Vec<u8> = Vec::new();
    while width > 0 && i < s.len() {
        let c = s[i];
        let ok = match c {
            b'0' => {
                if base == 0 {
                    base = 8;
                    flags |= PFXOK;
                }
                if flags & NZDIGITS != 0 {
                    flags &= !(SIGNOK | NZDIGITS | NDIGITS);
                } else {
                    flags &= !(SIGNOK | PFXOK | NDIGITS);
                }
                true
            }
            b'1'..=b'7' => {
                base = basefix(base);
                flags &= !(SIGNOK | PFXOK | NDIGITS);
                true
            }
            b'8' | b'9' => {
                base = basefix(base);
                if base <= 8 {
                    false
                } else {
                    flags &= !(SIGNOK | PFXOK | NDIGITS);
                    true
                }
            }
            b'A'..=b'F' | b'a'..=b'f' => {
                if base <= 10 {
                    false
                } else {
                    flags &= !(SIGNOK | PFXOK | NDIGITS);
                    true
                }
            }
            b'+' | b'-' => {
                if flags & SIGNOK != 0 {
                    flags &= !SIGNOK;
                    flags |= HAVESIGN;
                    true
                } else {
                    false
                }
            }
            b'x' | b'X' => {
                let at = 1 + usize::from(flags & HAVESIGN != 0);
                if flags & PFXOK != 0 && buf.len() == at {
                    base = 16;
                    flags &= !PFXOK;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if !ok {
            break;
        }
        buf.push(c);
        i += 1;
        width -= 1;
    }
    if flags & NDIGITS != 0 {
        return None; // match_failure: nothing assigned
    }
    if matches!(buf.last(), Some(b'x' | b'X')) {
        buf.pop();
    }
    let v = if conv.unsigned { strtoumax(&buf, base) } else { strtoimax(&buf, base).cast_unsigned() };
    // `*va_arg(ap, int *) = res`: the low 32 bits.
    Some(v.trunc::<u32>())
}

/// Sign and magnitude of a buffer `vfscanf` collected (sign, optional 0x for base 16, digits),
/// as `strtoumax`/`strtoimax` read it; the magnitude is `None` on overflow.
fn strto_parts(buf: &[u8], base: u32) -> (bool, Option<u64>) {
    let mut i = 0;
    let neg = match buf.first() {
        Some(b'-') => {
            i = 1;
            true
        }
        Some(b'+') => {
            i = 1;
            false
        }
        _ => false,
    };
    if base == 16 && buf.len() > i + 1 && buf[i] == b'0' && matches!(buf[i + 1], b'x' | b'X') {
        i += 2;
    }
    let mut acc: Option<u64> = Some(0);
    for &c in &buf[i..] {
        let d = (c as char).to_digit(36).unwrap_or(99);
        if d >= base {
            break;
        }
        acc = acc.and_then(|a| a.checked_mul(u64::from(base))).and_then(|a| a.checked_add(u64::from(d)));
    }
    (neg, acc)
}

/// `strtoumax(buf, NULL, base)`: overflow gives `UINTMAX_MAX`, a minus sign negates.
fn strtoumax(buf: &[u8], base: u32) -> u64 {
    match strto_parts(buf, base) {
        (_, None) => u64::MAX,
        (true, Some(v)) => v.wrapping_neg(),
        (false, Some(v)) => v,
    }
}

/// `strtoimax(buf, NULL, base)`: clamps to `INTMAX_MIN/INTMAX_MAX`.
fn strtoimax(buf: &[u8], base: u32) -> i64 {
    match strto_parts(buf, base) {
        (true, Some(v)) if v <= 1u64 << 63 => (v.cast_signed()).wrapping_neg(),
        (true, _) => i64::MIN,
        (false, Some(v)) if i64::try_from(v).is_ok() => v.cast_signed(),
        (false, _) => i64::MAX,
    }
}

// ---------------------------------------------------------------- cTutorialString

/// Group of the key `init` builds: the high half of the u64 0xCA554B032026960B stored at the key's start; the low half is the LTEXT type.
pub const TUTORIAL_TEXT_GROUP: u32 = 0xca55_4b03;

/// The string type is built on the base string type (a `std::string` buffer, refcount and LTEXT key) and adds two virtual methods, including `from_script_text`.
/// Dropping it frees the long string buffer and then the object. The base's drop glue does the same, so there is no `Drop` impl.
#[derive(Default)]
pub struct TutorialString {
    pub base: SLString,
}

impl TutorialString {
    pub fn new() -> Self {
        Self { base: SLString::new() }
    }

    /// `init` sets the key to (LTEXT, 0xCA554B03, n), where n comes from the first of the four `sscanf` formats that matches (instance 0 if none does), and stores it as the key.
    /// The length is ignored and the text itself is not kept.
    pub fn init(&mut self, text: &[u8], _len: i32) {
        let mut key = PersistResourceKey { type_id: LTEXT_TYPE, group_id: TUTORIAL_TEXT_GROUP, instance_id: 0 };
        for (lit, conv) in RES_KEY_FORMATS {
            if let Some(n) = sscanf_int(text, lit, conv) {
                key.instance_id = n;
                break;
            }
        }
        self.base.set_key(&key);
    }

    /// `from_script_text` passes the text, with its `strlen` (as unsigned), to [`Self::from_script_text_len`].
    /// No type derives from this string, so that dispatch is always direct. Returns nothing.
    pub fn from_script_text(&mut self, text: &[u8]) {
        let len = text.iter().position(|&c| c == 0).unwrap_or(text.len()).trunc::<u32>();
        self.from_script_text_len(text, len);
    }

    /// `from_script_text_len` simply calls [`Self::init`].
    pub fn from_script_text_len(&mut self, text: &[u8], len: u32) {
        self.init(text, len.cast_signed());
    }

    /// Assigning from another string uses the base string's assignment; the key stays unchanged.
    pub fn assign_gz(&mut self, s: &EngineString) {
        self.base.assign_gz(s);
    }
}

// ---------------------------------------------------------------- TutorialTask

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::{
    BuildingOccupantInterface, CameraControlImpl, GridRect, LuaInterface, Object, Render3DInterface,
    TutorialTaskInterface, Vector3, View3DWinInterface, VisualEffectInterface, VisualEffectParamType,
    VisualEffectTransitionType, WinInterface,
};

/// Interface ID for the tutorial task interface. It is the same value as the advice interface's, which the interface definitions mark as ambiguous.
pub use av_iface::IID_TUTORIAL_TASK;

/// Prefix placed before the field text when the string load fails; it is 29 bytes, built inline.
pub const K_MISSING_TUTORIAL_STRING: &str = "***_NOT_IN_TEXT_DATABASE_*** ";

/// The tutorial's fire trigger asks the layer for the disaster manager with this ID.
const K_FIRE_DISASTER_MANAGER: u32 = 0x621c_da33;
/// The fire trigger passes cause 6 to the fire manager.
const K_TUTORIAL_FIRE_CAUSE: u32 = 6;

/// Window IDs `GetTargetWindow` walks through when the city is not established yet.
const K_WIN_ID_PARENT_SWITCH: u32 = 0x0a78_827a;
const K_WIN_ID_SWITCH_TARGET: u32 = 0xc991_eda8;
const K_WIN_ID_REMAP: [u32; 3] = [0xa9ed_5617, 0x69b9_324a, 0x4a55_1a6b];

/// Grid cell record, 12 bytes: cell x at offset 0, cell z at offset 4, done flag at offset 8.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridData {
    pub x: i32,
    pub z: i32,
    pub done: bool,
}

/// The task struct is 0x170 bytes: the tutorial task interface is at offset 0 and the unknown base at offset 8.
/// Fields whose real names are unknown are named after their offsets.
pub struct TutorialTask {
    /// The object's own `Rc` once it is one: what the interface lookup hands out.
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
    /// Instruction message (a tutorial string).
    pub instruction_msg: RefCell<TutorialString>,
    /// Try-again message.
    pub try_again_msg: RefCell<TutorialString>,
    /// Congratulation message.
    pub congratulation_msg: RefCell<TutorialString>,
    /// A list of rows of grid data, one row per z.
    pub grid: RefCell<Vec<Vec<GridData>>>,
    /// Plain scalar state, kept in one `Send + Sync` struct behind a single borrow cell.
    st: RefCell<TutorialTaskState>,
    /// The `ISCLua` object of Init.
    pub lua: RefCell<Option<Rc<dyn LuaInterface>>>,
    /// Decal color (effect name), a string.
    pub decal_color: RefCell<EngineString>,
    /// Whether the task is running, between execution and ending.
    pub running: Cell<bool>,
    /// Region, a `GridRect<i32>` (startX, startZ, endX, endZ).
    pub region: Cell<GridRect<i32>>,
    /// The visual effect used as the decal.
    pub decal_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// A list of button GUIDs.
    pub button_guids: RefCell<Vec<u32>>,
}

/// Plain-data members of [`TutorialTask`].
#[derive(Clone, Debug)]
pub(crate) struct TutorialTaskState {
    /// The GUID, never written by the class: 0 from the constructor.
    pub(crate) guid: u32,
    /// Index of this task in the `tutorialtasks` table.
    pub(crate) task_index: u32,
    /// Whether the Lua table of the task is valid.
    pub(crate) table_valid: bool,
    /// Which function is selected.
    pub(crate) which_function: i32,
    /// startX, startZ, endX and endZ.
    pub(crate) start_x: i32,
    pub(crate) start_z: i32,
    pub(crate) end_x: i32,
    pub(crate) end_z: i32,
    /// Whether the CSI is visible during the task, and the value it had before.
    pub(crate) csi_visible: bool,
    pub(crate) prev_csi_visible: bool,
    /// cameraX and `camera_z`.
    pub(crate) camera_x: i32,
    pub(crate) camera_z: i32,
    pub(crate) window_offset_x: i32,
    pub(crate) window_offset_y: i32,
    pub(crate) extra_data: i32,
    pub(crate) target_guid: u32,
    /// Whether the region is taller (z) than wide (x).
    pub(crate) region_taller_than_wide: bool,
    pub(crate) zoom_level: i32,
    /// Disables edge scrolling, stored as a byte.
    pub(crate) no_edge_scroll: u8,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<TutorialTaskState>();
};

plain_state_accessors!(TutorialTask, st, {
    /// The GUID, never written by the class: 0 from the constructor.
    guid / put_guid: u32,
    /// Index of this task in the `tutorialtasks` table.
    task_index / put_task_index: u32,
    /// Whether the Lua table of the task is valid.
    table_valid / put_table_valid: bool,
    /// Which function is selected.
    which_function / put_which_function: i32,
    /// startX, startZ, endX and endZ.
    start_x / put_start_x: i32,
    start_z / put_start_z: i32,
    end_x / put_end_x: i32,
    end_z / put_end_z: i32,
    /// Whether the CSI is visible during the task, and the value it had before.
    csi_visible / put_csi_visible: bool,
    prev_csi_visible / put_prev_csi_visible: bool,
    /// cameraX and `camera_z`.
    camera_x / put_camera_x: i32,
    camera_z / put_camera_z: i32,
    window_offset_x / put_window_offset_x: i32,
    window_offset_y / put_window_offset_y: i32,
    extra_data / put_extra_data: i32,
    target_guid / put_target_guid: u32,
    /// Whether the region is taller (z) than wide (x).
    region_taller_than_wide / put_region_taller_than_wide: bool,
    zoom_level / put_zoom_level: i32,
    /// Disables edge scrolling, stored as a byte.
    no_edge_scroll / put_no_edge_scroll: u8,
});

impl Default for TutorialTask {
    fn default() -> Self {
        Self::new()
    }
}

/// Pointer identity of two windows (the original compares `WinInterface*`).
fn same_win(a: Option<&Rc<dyn WinInterface>>, b: Option<&Rc<dyn WinInterface>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

/// The shared 3D view handle, read when looking up the target window.
fn view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

/// Returns the 3D renderer as an `Render3DInterface`.
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// Sets the camera's view target to the given position.
fn camera_set_view_target_position(cc: &CameraControlImpl, p: &Vector3) -> bool {
    cc.set_view_target_position(p)
}

fn ato_uint32_hex(s: &str) -> u32 {
    av_win::controls::grid::script::ato_uint32_hex_a(s.as_bytes())
}

/// ConvertStringEncoding(s, 1252, s): identity on the port's UTF-8 strings (divergence
/// documented in `my_sim_pool.rs`: only non-ASCII text differs).
fn convert_string_encoding_1252(_s: &mut String) {}

impl TutorialTask {
    /// Creates a task with three empty tutorial strings, zeroed vectors, GUID, index and flags, region and start/end set to -1, and everything else 0.
    pub fn new() -> Self {
        Self {
            me: ::av_lib::occupant_filter::ComSelf::default(),
            instruction_msg: RefCell::new(TutorialString::new()),
            try_again_msg: RefCell::new(TutorialString::new()),
            congratulation_msg: RefCell::new(TutorialString::new()),
            grid: RefCell::new(Vec::new()),
            st: RefCell::new(TutorialTaskState {
                guid: 0,
                task_index: 0,
                table_valid: false,
                which_function: 0,
                start_x: -1,
                start_z: -1,
                end_x: -1,
                end_z: -1,
                csi_visible: false,
                prev_csi_visible: false,
                camera_x: 0,
                camera_z: 0,
                window_offset_x: 0,
                window_offset_y: 0,
                extra_data: 0,
                target_guid: 0,
                region_taller_than_wide: false,
                zoom_level: 0,
                no_edge_scroll: 0,
            }),
            lua: RefCell::new(None),
            decal_color: RefCell::new(EngineString::new()),
            running: Cell::new(false),
            region: Cell::new(GridRect { x1: -1, y1: -1, x2: -1, y2: -1 }),
            decal_effect: RefCell::new(None),
            button_guids: RefCell::new(Vec::new()),
        }
    }

    fn lua(&self) -> Rc<dyn LuaInterface> {
        self.lua.borrow().clone().expect("cSC4TutorialTask+0xd0 (cISCLua) null: the original does not test")
    }

    /// Looks up `name` in the task table at the top of the Lua stack and copies it into `out`, clearing `out` first.
    /// If the value is not a string, it is popped from the stack and false is returned.
    pub fn get_string(&self, name: &str, out: &mut EngineString) -> bool {
        if !self.table_valid() {
            return false;
        }
        *out = EngineString::new();
        let lua = self.lua();
        lua.push_string(name);
        lua.get_table(-2);
        if !lua.is_string(-1) {
            lua.pop(1);
            return false;
        }
        *out = EngineString::from_str(&lua.to_string(-1).unwrap_or_default());
        lua.pop(1);
        true
    }

    /// Returns the field `name` converted to an integer.
    /// If it is not a number, the task is marked invalid and the value is left on the stack.
    pub fn get_number(&self, name: &str) -> i32 {
        if !self.table_valid() {
            return 0;
        }
        let Some(lua) = self.lua.borrow().clone() else { return 0 };
        lua.push_string(name);
        lua.get_table(-2);
        if !lua.is_number(-1) {
            self.put_table_valid(false);
            return 0;
        }
        let v = cvttsd2si(lua.to_number(-1));
        lua.pop(1);
        v
    }

    /// Like `get_string`, but when the field is missing, copies `default` into `out` and still returns true.
    pub fn get_string_or(&self, name: &str, out: &mut EngineString, default: &str) -> bool {
        if !self.table_valid() {
            return false;
        }
        *out = EngineString::new();
        let lua = self.lua();
        lua.push_string(name);
        lua.get_table(-2);
        if lua.is_string(-1) {
            *out = EngineString::from_str(&lua.to_string(-1).unwrap_or_default());
        } else {
            *out = EngineString::from_str(default);
        }
        lua.pop(1);
        true
    }

    /// Parses the `target_guid` field as a hex GUID; a missing field is treated as an empty string.
    pub fn get_target_object_guid(&self) -> u32 {
        let mut s = EngineString::new();
        self.get_string(K_TUTORIAL_TASK_TARGET_GUID_NAME, &mut s);
        ato_uint32_hex(s.as_str())
    }

    /// Looks up the `task_action` subtable on the Lua stack.
    /// The result of the stack-top lookup is ignored, and the early returns leave the subtable on the stack.
    pub fn get_task_information(&self) -> bool {
        if !self.table_valid() {
            return false;
        }
        let lua = self.lua();
        lua.get_top();
        lua.push_string(K_TUTORIAL_TASK_ACTION_NAME);
        lua.get_table(-2);
        let ok = lua.is_table(-1);
        self.put_table_valid(ok);
        if !ok {
            return false;
        }
        let wf = self.get_number(K_TUTORIAL_TASK_FUNCTION_INDEX_NAME);
        self.put_which_function(wf);
        if wf == 0 {
            return false;
        }
        self.put_start_x(self.get_number(K_TUTORIAL_TASK_START_X_NAME));
        self.put_start_z(self.get_number(K_TUTORIAL_TASK_START_Z_NAME));
        self.put_end_x(self.get_number(K_TUTORIAL_TASK_END_X_NAME));
        let ez = self.get_number(K_TUTORIAL_TASK_END_Z_NAME);
        self.put_end_z(ez);
        self.region.set(GridRect { x1: self.start_x(), y1: self.start_z(), x2: self.end_x(), y2: ez });
        self.put_extra_data(self.get_number(K_TUTORIAL_EXTRA_DATA_NAME));
        self.put_target_guid(self.get_target_object_guid());
        lua.pop(1);
        true
    }

    /// Appends the hex GUIDs from the named table to the button list, without clearing it first.
    /// If the task's function is 4, the target GUID is then placed first in the list.
    pub fn get_enable_button_list(&self, name: &str) -> bool {
        if !self.table_valid() {
            return false;
        }
        let lua = self.lua();
        lua.push_string(name);
        lua.get_table(-2);
        if !lua.is_table(-1) {
            lua.pop(1);
            self.put_table_valid(false);
            return false;
        }
        let mut names: Vec<String> = Vec::new();
        av_lib::lua_help::LuaHelp::read_table_as_array_string(&*lua, &mut names, -1);
        {
            let mut b = self.button_guids.borrow_mut();
            for n in &names {
                b.push(ato_uint32_hex(n));
            }
        }
        lua.pop(1);
        let t = self.target_guid();
        if t != 0 && self.which_function() == 4 {
            self.button_guids.borrow_mut().insert(0, t);
        }
        true
    }

    /// Fills in one message field from the script text, then loads it.
    /// If loading fails, the stored text becomes `***_NOT_IN_TEXT_DATABASE_*** ` followed by the field text.
    fn init_message(&self, field: &str, text: &mut EngineString, which: &RefCell<TutorialString>) {
        if !self.get_string(field, text) {
            return;
        }
        let mut m = which.borrow_mut();
        let s = text.as_str().to_string();
        m.from_script_text_len(s.as_bytes(), s.len().trunc::<u32>());
        if !m.base.load(true, false) {
            let mut joined = format!("{K_MISSING_TUTORIAL_STRING}{s}");
            convert_string_encoding_1252(&mut joined);
            *text = EngineString::from_str(&joined);
            m.base.assign_gz(text);
        }
    }

    /// Builds the task's grid of cells. For functions 2 and 17, there is one row per z in the z range, each with one cell per x in the x range.
    /// For function 2, the border cells along the longer side start as done.
    fn init_grid(&self) {
        let wf = self.which_function();
        if wf != 2 && wf != 17 {
            return;
        }
        let (sx, sz, ex, ez) = (self.start_x(), self.start_z(), self.end_x(), self.end_z());
        let dx = ex.wrapping_sub(sx);
        let dz = ez.wrapping_sub(sz);
        self.put_region_taller_than_wide(dx < dz);
        if dz < 0 {
            return;
        }
        let mut grid = self.grid.borrow_mut();
        let mut row: i64 = 0;
        loop {
            grid.push(Vec::new());
            if dx >= 0 {
                let edge_row = row == 0 || row == i64::from(dz);
                let mut col = 0i32;
                loop {
                    let edge = if self.region_taller_than_wide() { edge_row } else { col == 0 || col == dx };
                    let cell = GridData {
                        x: sx.wrapping_add(col),
                        z: (i64::from(sz) + row).trunc::<i32>(),
                        done: wf == 2 && edge,
                    };
                    grid[row.wrap::<usize>()].push(cell);
                    let more = col < dx;
                    col += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = row < i64::from(dz);
            row += 1;
            if !more {
                break;
            }
        }
    }

    /// Marks the cell at (x, z) as done and returns whether every cell in the grid is now done.
    /// Tasks without a grid return true; a position outside the grid returns false.
    pub fn check_grid_data_job_finished(&self, x: i32, z: i32) -> bool {
        let wf = self.which_function();
        if wf != 2 && wf != 17 {
            return true;
        }
        if self.start_x() > x || self.end_x() < x || self.end_z() < z || self.start_z() > z {
            return false;
        }
        let mut grid = self.grid.borrow_mut();
        let r = z.wrapping_sub(self.start_z()).wrap::<usize>();
        let c = x.wrapping_sub(self.start_x()).wrap::<usize>();
        grid[r][c].done = true;
        let mut all = true;
        for row in grid.iter() {
            for cell in row {
                all = all && cell.done;
            }
        }
        all
    }

    pub fn has_button_guid(&self, guid: u32) -> bool {
        self.button_guids.borrow().contains(&guid)
    }

    /// Returns the first button GUID.
    pub fn get_catalog_button_item_id(&self) -> u32 {
        self.button_guids.borrow().first().copied().unwrap_or(0)
    }

    pub fn get_target_guid(&self) -> u32 {
        self.target_guid()
    }

    pub fn get_guid(&self) -> u32 {
        self.guid()
    }

    pub fn get_zoom_level(&self) -> i32 {
        self.zoom_level()
    }

    pub fn get_extra_data(&self) -> i32 {
        self.extra_data()
    }

    pub fn get_which_function(&self) -> i32 {
        self.which_function()
    }

    /// Returns a reference to the congratulation message.
    pub fn get_congratulation_msg(&self) -> std::cell::Ref<'_, TutorialString> {
        self.congratulation_msg.borrow()
    }

    /// Returns a reference to the instruction message.
    pub fn get_instruction_msg(&self) -> std::cell::Ref<'_, TutorialString> {
        self.instruction_msg.borrow()
    }

    /// Returns a reference to the try-again message.
    pub fn get_try_again_msg(&self) -> std::cell::Ref<'_, TutorialString> {
        self.try_again_msg.borrow()
    }

    pub fn get_window_offset_x(&self) -> i32 {
        self.window_offset_x()
    }

    pub fn get_window_offset_y(&self) -> i32 {
        self.window_offset_y()
    }

    /// Returns the inverse of the stored edge-scrolling flag, as 0 or 1.
    pub fn is_edge_scrolling_allowed(&self) -> u8 {
        self.no_edge_scroll() ^ 1
    }

    /// Always returns true; the link text is ignored.
    pub fn do_link(&self, _link: &EngineString) -> bool {
        true
    }

    /// The button is treated as the task's target.
    pub fn handle_buttons(&self, guid: u32) -> bool {
        let t = self.get_target_guid();
        t == guid && t != 0
    }

    /// Returns the first visible window among the button GUIDs, walking up to the 3D view.
    /// Before the city is established, the lookup instead starts from a different parent window and walks to another window.
    /// Every button window found has flag 2 set.
    pub fn get_target_window(&self) -> Option<Rc<dyn WinInterface>> {
        let established = ctx().city().get_established();
        let buttons = self.button_guids.borrow().clone();
        if buttons.is_empty() {
            return None;
        }
        let view = || view3d().expect("SL::spView3D null").as_igz_win();
        let mut result: Option<Rc<dyn WinInterface>> = None;
        for &id in &buttons {
            if id == 0 {
                continue;
            }
            let Some(w) = view().expect("cISC4View3DWin::AsIGZWin").get_child_window_from_id_recursive(id) else {
                continue;
            };
            w.set_flag(2, true);
            if result.is_some() {
                continue;
            }
            let mut walker: Option<Rc<dyn WinInterface>> = Some(w.clone());
            let mut vis = w.is_visible();
            let mut candidate: Option<Rc<dyn WinInterface>> = Some(w);
            loop {
                let root = view();
                if same_win(walker.as_ref(), root.as_ref()) || !vis {
                    break;
                }
                let cur = walker.clone().expect("GetTargetWindow: null window");
                vis = cur.is_visible();
                if !established {
                    let parent = cur.get_parent_win().expect("GetParentWin null");
                    if parent.get_id() == K_WIN_ID_PARENT_SWITCH {
                        let target = root.expect("AsIGZWin").get_child_window_from_id_recursive(K_WIN_ID_SWITCH_TARGET);
                        if !same_win(walker.as_ref(), target.as_ref()) {
                            walker = target;
                        }
                        let tid = candidate.as_ref().expect("GetTargetWindow: null window").get_id();
                        if let Some(&want) = K_WIN_ID_REMAP.iter().find(|&&k| k == tid) {
                            let n =
                                walker.as_ref().expect("GetTargetWindow: null window").get_child_window_from_id(want);
                            if !same_win(candidate.as_ref(), n.as_ref()) {
                                candidate = n;
                            }
                        }
                        continue;
                    }
                }
                let parent = walker.as_ref().expect("GetTargetWindow: null window").get_parent_win();
                if !same_win(walker.as_ref(), parent.as_ref()) {
                    walker = parent;
                }
            }
            result = if vis { candidate } else { None };
        }
        result
    }

    /// Points the camera at `(x * CellWidth, altitude, z * CellWidth)`.
    pub fn jump_to_location(&self, x: i32, z: i32) {
        let Some(city) = ctx().try_city() else { return };
        if !city.cell_is_in_bounds(x, z) {
            return;
        }
        let Some(renderer) = renderer() else { return };
        let Some(cc) = renderer.get_camera_control() else { return };
        let terrain = ctx().terrain();
        let mut p = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let fx = x.to_f32_lossy();
        p.x = terrain.cell_width() * fx;
        let fz = z.to_f32_lossy();
        p.z = terrain.cell_width() * fz;
        p.y = terrain.get_altitude(p.x, p.z);
        camera_set_view_target_position(&*cc, &p);
        renderer.set_camera_control(Some(&cc));
    }

    /// Starts the task: points the camera (at the region's center when no camera position was given), applies the function's decals, fire and pause settings, and sets CSI visibility.
    pub fn execute_task(&self) -> bool {
        if self.running.get() {
            return true;
        }
        let wf = self.which_function();
        if wf == 0 {
            return false;
        }
        let jump = if self.camera_x() != 0 {
            true
        } else if self.camera_z() == 0 {
            let (sx, ex) = (self.start_x(), self.end_x());
            let sum = ex.wrapping_add(sx);
            self.put_camera_x(sum / 2);
            self.put_camera_z(self.end_z().wrapping_add(self.start_z()) / 2);
            (sum.wrapping_add(1).cast_unsigned()) >= 3
        } else {
            false
        };
        if jump && self.camera_z() != 0 {
            self.jump_to_location(self.camera_x(), self.camera_z());
        }
        if (wf.cast_unsigned()) <= 17 {
            let decals = if (0x2010e_u32 >> wf) & 1 != 0 {
                true
            } else if wf == 9 {
                self.trigger_fire(&self.region.get());
                true
            } else if wf == 5 {
                if let Some(sim) = ctx().try_simulator() {
                    sim.hidden_pause();
                }
                true
            } else {
                false
            };
            if decals {
                self.draw_decals(self.start_x(), self.start_z(), self.end_x(), self.end_z());
            }
        }
        let city = ctx().city();
        if let Some(csm) = city.get_city_situation_manager() {
            self.put_prev_csi_visible(csm.get_csi_visible());
            csm.set_csi_visible(self.csi_visible());
        }
        self.running.set(true);
        true
    }

    /// Ends the task: restores CSI visibility, stops the decal, and resumes the simulator when the function is 5.
    pub fn end_task(&self) -> bool {
        if !self.running.get() {
            return true;
        }
        let city = ctx().city();
        if let Some(csm) = city.get_city_situation_manager()
            && self.prev_csi_visible() != self.csi_visible()
        {
            csm.set_csi_visible(self.prev_csi_visible());
        }
        let effect = self.decal_effect.borrow().clone();
        if let Some(e) = effect {
            e.stop(VisualEffectTransitionType(1));
            self.decal_effect.borrow_mut().take();
        }
        match self.which_function() {
            5 => {
                if let Some(sim) = ctx().try_simulator() {
                    sim.hidden_resume();
                }
            }
            0 => return false,
            _ => {}
        }
        self.running.set(false);
        true
    }

    /// Searches outward in a spiral from the rectangle's center and returns the first lot that holds a building.
    pub fn find_nearest_building(&self, r: &GridRect<i32>) -> Option<Rc<dyn BuildingOccupantInterface>> {
        let mut it = ::av_lib::spiral_iterator::SpiralIterator {
            min_x: r.x1,
            min_z: r.y1,
            max_x: r.x2,
            max_z: r.y2,
            mode: 1,
            leg_len: 1,
            state: 0,
            axis: 1,
            blocked_mask: 0,
            ring_counter: 0,
            ..Default::default()
        };
        let max_x = if r.x2 < r.x1 {
            it.max_x = r.x1;
            r.x1
        } else {
            r.x2
        };
        let max_z = if r.y2 < r.y1 {
            it.max_z = r.y1;
            r.y1
        } else {
            r.y2
        };
        let cx = r.x2.wrapping_add(r.x1) / 2;
        let cz = r.y2.wrapping_add(r.y1) / 2;
        it.cur_x = cx;
        it.cur_z = cz;
        it.leg_end_x = cx.wrapping_add(1);
        it.leg_end_z = cz;
        if r.x1 > cx || r.y1 > cz || max_x < cx || max_z < cz {
            it.state = 2;
            it.blocked_mask = 15;
        }
        let (mut x, mut z) = (0i32, 0i32);
        while it.get_next(&mut x, &mut z) {
            let lm = ctx().lot_manager();
            if let Some(lot) = lm.get_lot(x, z, false)
                && let Some(b) = lot.get_building()
            {
                return Some(b);
            }
        }
        None
    }

    /// Sets fire to the building nearest the rectangle, using fire cause 6.
    pub fn trigger_fire(&self, r: &GridRect<i32>) -> bool {
        let Some(b) = self.find_nearest_building(r) else { return false };
        let city = ctx().city();
        let Some(layer) = city.get_disaster_layer() else { return false };
        let mgr = layer
            .get_disaster_manager(K_FIRE_DISASTER_MANAGER)
            .expect("the original calls InterfaceLookup without testing");
        let Some(fire) = mgr.as_fire_manager() else {
            return false;
        };
        fire.ignite_occupant(Some(&b.as_occupant()));
        fire.set_cause(K_TUTORIAL_FIRE_CAUSE);
        true
    }

    /// Shows the hint decals for functions 1, 2 and 17.
    pub fn show_hints_for_users(&self) {
        if matches!(self.which_function(), 1 | 2 | 17) {
            self.draw_decals(self.start_x(), self.start_z(), self.end_x(), self.end_z());
        }
    }

    /// Replaces the current decal effect with a new one named after the decal color, covering x from x1 to x2 + 1 and z from z1 to z2 + 1.
    pub fn draw_decals(&self, x1: i32, z1: i32, x2: i32, z2: i32) -> bool {
        let city = ctx().city();
        let Some(em) = city.get_effects_manager() else { return true };
        let old = self.decal_effect.borrow().clone();
        if let Some(e) = old {
            e.stop(VisualEffectTransitionType(0));
            self.decal_effect.borrow_mut().take();
        }
        let name = self.decal_color.borrow().as_str().to_string();
        if em.has_visual_effect(&name) {
            self.decal_effect.borrow_mut().take();
            let mut e: Option<Rc<dyn VisualEffectInterface>> = None;
            if em.create_visual_effect_by_name(&name, &mut e) {
                *self.decal_effect.borrow_mut() = e.clone();
                let e = e.expect("CreateVisualEffect returned true without effect");
                let params = [
                    x1.to_f32_lossy(),
                    z1.to_f32_lossy(),
                    x2.wrapping_add(1).to_f32_lossy(),
                    z2.wrapping_add(1).to_f32_lossy(),
                ];
                e.set_float_params(VisualEffectParamType(12), &params);
                e.start(VisualEffectTransitionType(0));
            }
        }
        true
    }

    /// Loads the task from `tutorialtasks[index]` in the Lua state.
    pub fn init_task(&self, lua: Option<&Rc<dyn LuaInterface>>, index: i32) -> bool {
        *self.lua.borrow_mut() = lua.cloned();
        let lua = self.lua();
        self.put_task_index(index.cast_unsigned());
        let top = lua.get_top();
        lua.get_global(K_TUTORIAL_TASK_TABLE_NAME);
        let n = lua.get_n(-1).cast_unsigned();
        let idx = self.task_index();
        self.put_table_valid(idx <= n);
        if idx != 0 && idx <= n {
            lua.push_number(f64::from(idx));
            lua.get_table(-2);
            self.put_table_valid(lua.is_table(-1));
        }
        let mut text = EngineString::new();
        self.init_message(K_TUTORIAL_INSTRUCTION_FIELD_NAME, &mut text, &self.instruction_msg);
        self.init_message(K_TUTORIAL_TRY_AGAIN_MSG_FIELD_NAME, &mut text, &self.try_again_msg);
        self.init_message(K_TUTORIAL_CONGRATULATION_MSG_FIELD_NAME, &mut text, &self.congratulation_msg);
        self.put_zoom_level(self.get_number(K_TUTORIAL_ZOOM_LEVEL_NAME));
        self.put_camera_x(self.get_number(K_TUTORIAL_CAMERA_X_NAME));
        self.put_camera_z(self.get_number(K_TUTORIAL_CAMERA_Z_NAME));
        self.put_window_offset_x(self.get_number(K_TUTORIAL_WINDOW_OFFSET_X_NAME));
        self.put_window_offset_y(self.get_number(K_TUTORIAL_WINDOW_OFFSET_Y_NAME));
        // `no_edge_scroll` = `v > 0`: a 4-byte store, only the low byte is read.
        self.put_no_edge_scroll(u8::from(self.get_number(K_TUTORIAL_NO_EDGE_SCROLL_NAME) > 0));
        self.put_csi_visible(self.get_number(K_TUTORIAL_CSI_NAME) > 0);
        {
            let mut dc = self.decal_color.borrow_mut();
            self.get_string_or(K_TUTORIAL_TASK_DECAL_COLOR_NAME, &mut dc, K_TUTORIAL_TASK_DEFAULT_DECAL_COLOR);
        }
        self.get_task_information();
        self.get_enable_button_list(K_TUTORIAL_TASK_ENABLE_BUTTONS_NAME);
        lua.set_top(top);
        self.put_table_valid(true);
        self.init_grid();
        true
    }
}

use framework::cast::*;
use framework::x86::cvttsd2si;

impl TutorialTask {
    /// The task as a COM object: in its `Rc`, which interface lookup hands out.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }
}

/// Reference counting is not tracked separately: the task lives as long as its `Rc`, so the default `Object` add and release methods stand in for both.
/// Dropping the task releases its vectors, strings and decal effect.
impl Object for TutorialTask {
    // Exposes the `TutorialTaskInterface` face and the base `Object` face; each face holds its own clone of the `Rc`, which is what adding a reference amounts to.
    framework::interfaces! { TutorialTask {
        dyn TutorialTaskInterface,
        dyn Object,
    } }
}

impl TutorialTaskInterface for TutorialTask {
    fn init(&self, lua: Option<&Rc<dyn LuaInterface>>, task_index: i32) -> bool {
        self.init_task(lua, task_index)
    }
    /// Shutdown always reports success by returning true.
    fn shutdown(&self) -> bool {
        true
    }
    /// Returns a copy of the stored region rather than a reference to it.
    fn get_region(&self) -> GridRect<i32> {
        self.region.get()
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of a tutorial task can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<TutorialTaskState>();
    }

    /// Behaviour: a new task has no table, a zero guid and start corner -1. Why: these are the constructor defaults before a task table is read.
    #[test]
    fn new_task_has_constructor_defaults() {
        let t = TutorialTask::new();
        assert_eq!(t.guid(), 0);
        assert!(!t.table_valid());
        assert_eq!(t.start_x(), -1);
    }

    /// Behaviour: setters read back and nested read-in-write arguments do not panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let t = TutorialTask::new();
        t.put_camera_x(10);
        t.put_camera_x(t.camera_x() + 5);
        assert_eq!(t.camera_x(), 15);
        t.put_zoom_level(3);
        assert_eq!(t.zoom_level(), 3);
    }
}
