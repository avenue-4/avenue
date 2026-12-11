//! The UI `LUAExtension_*` functions (tools and windows that the advice script opens) and the collector that puts them in the `gLUAExtensions` vector.
//! Each Lua function receives the already-resolved Lua handle. The owner's interface query, the owner null check (which only `tool_plop_item` skips) and the final release are handled by the `script` crate's trampoline.
//! The view-3D service pointer has no slot in `av_iface::sl` yet: [`set_sp_view3d`] stores the pointer until one exists. Whoever adds the slot should swap [`view3d`] for it.

use av_iface::prelude::ctx;
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::*;
use av_win::win::{WinInterface, WinMessageFilter};

use crate::advice_api::{LuaExtensionEntry, LuaExtensionFn, with_g_lua_extensions};

/// Lua type tag for numbers (`Type(-1) == 3`).
const LUA_TNUMBER: i32 = 3;
/// Lua type tag for userdata (`Type(-1) == 7`), as tested by [`lua_extension_window_query`].
const LUA_TUSERDATA: i32 = 7;
/// Message type of the tool commands, used by the plop and tool-button functions.
const GZ_MSG_COMMAND: u32 = 3;
/// The plop command id.
pub const CMD_TOOL_PLOP: u64 = 0x49d9_93d4;
/// The tool button's command (`movq $0x287259f6`, `LUAExtension_tool_button`).
pub const CMD_TOOL_BUTTON: u64 = 0x2872_59f6;
/// IID of WinMessageFilter (`movl $0xc6ae7085`, `LUAExtension_tool_button`).
pub const IID_IGZ_WIN_MESSAGE_FILTER: u32 = 0xc6ae_7085;
/// Plop item id of the network tool. The zone, building and flora ids follow it.
pub const PLOP_NETWORK: u32 = 1_244_341_351;
pub const PLOP_ZONE: u32 = 1_244_341_350;
pub const PLOP_BUILDING: u32 = 1_781_212_255;
pub const PLOP_FLORA: u32 = 3_931_820_173;
/// Window id of the map window. The budget and graph window ids follow it.
pub const WINDOW_MAP: u32 = 1_784_405_965;
pub const WINDOW_BUDGET: u32 = 3_931_889_596;
pub const WINDOW_GRAPH: u32 = 1_785_858_451;

/// `SL::spView3D`.
pub fn view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

/// Gets the advisor system instance, with no null check.
fn sys() -> Rc<dyn AdvisorSystemInterface> {
    ctx().advisor_system()
}

use framework::x86::cvttsd2si64;

/// Converts an f64 to u64 with the same overflow behaviour as clang's unsigned cast: values at or above 2^63 are reduced by 2^63, converted, and have the top bit set again. NaN takes the plain conversion path.
pub fn d2u64(v: f64) -> u64 {
    const TWO63: f64 = 9.223_372_036_854_776e18;
    let big = (cvttsd2si64(v - TWO63).cast_unsigned()) ^ 0x8000_0000_0000_0000;
    let small = cvttsd2si64(v).cast_unsigned();
    if v >= TWO63 { big } else { small }
}

/// The window's WinMessageFilter (the interface lookup 0xC6AE7085).
fn message_filter(win: &Rc<dyn WinInterface>) -> Option<Rc<dyn WinMessageFilter>> {
    win.clone().as_message_filter()
}

/// `ToUserTag(idx)` = `*(void**)ToUserData(idx)`, the subject of `advice_api` (leaked `Box<Rc<dyn
/// AdviceSubjectInterface>>`).
fn user_tag_subject(lua: &dyn LuaInterface, idx: i32) -> Option<Rc<dyn AdviceSubjectInterface>> {
    let ud = lua.to_user_data(idx);
    if ud.is_null() {
        return None;
    }
    // SAFETY: the user data with the subject tag holds the `Box` pointer (8 B).
    let p = unsafe { *(ud as *const *mut c_void) };
    // SAFETY: the user data with the subject tag holds the `Box` pointer of the leaked `Rc`; non-null here and alive until the tag is collected.
    if p.is_null() { None } else { Some(unsafe { &*(p as *const Rc<dyn AdviceSubjectInterface>) }.clone()) }
}

/// Sends the plop command for `item` to the view window, if the Lua stack is non-empty, the top value is a number and the view-3D service is available.
/// The message carries the command type, the plop command id, the item, and the top number converted to u64.
pub fn lua_extension_tool_plop_item(lua: &dyn LuaInterface, item: u64) {
    if lua.get_top() == 0 || lua.type_(-1) != LUA_TNUMBER {
        return;
    }
    let Some(view) = view3d() else { return };
    let mut msg = Message { msg_type: GZ_MSG_COMMAND, p1: CMD_TOOL_PLOP, p2: item, p3: 0, obj: None };
    msg.p3 = d2u64(lua.to_number(-1));
    let win = view.as_igz_win().expect("AsIGZWin: the original does not test");
    win.do_message(&mut msg);
}

/// Plops the network item. Always returns 0.
pub fn lua_extension_tool_plop_network(lua: &dyn LuaInterface) -> i32 {
    lua_extension_tool_plop_item(lua, u64::from(PLOP_NETWORK));
    0
}

/// Plops the zone item. Always returns 0.
pub fn lua_extension_tool_plop_zone(lua: &dyn LuaInterface) -> i32 {
    lua_extension_tool_plop_item(lua, u64::from(PLOP_ZONE));
    0
}

/// Plops the building item. Always returns 0.
pub fn lua_extension_tool_plop_building(lua: &dyn LuaInterface) -> i32 {
    lua_extension_tool_plop_item(lua, u64::from(PLOP_BUILDING));
    0
}

/// Plops the flora item. The id is zero-extended to 64 bits. Always returns 0.
pub fn lua_extension_tool_plop_flora(lua: &dyn LuaInterface) -> i32 {
    lua_extension_tool_plop_item(lua, u64::from(PLOP_FLORA));
    0
}

/// Calls the advisor system's context-advice getter and ignores the result.
/// Then, if the Lua stack is non-empty, the top value is a number and the view-3D service is available, sends the view window a message with the window id, the top number as u64, and zeros. The window id is a 32-bit value.
pub fn lua_extension_open_window(lua: &dyn LuaInterface, window: u32) {
    let _ = sys().get_context_advice();
    if lua.get_top() == 0 || lua.type_(-1) != LUA_TNUMBER {
        return;
    }
    let Some(view) = view3d() else { return };
    let mut msg = Message { msg_type: window, p1: 0, p2: 0, p3: 0, obj: None };
    msg.p1 = d2u64(lua.to_number(-1));
    let win = view.as_igz_win().expect("AsIGZWin: the original does not test");
    win.do_message(&mut msg);
}

/// Opens the map window. Always returns 0.
pub fn lua_extension_window_map(lua: &dyn LuaInterface) -> i32 {
    lua_extension_open_window(lua, WINDOW_MAP);
    0
}

/// Opens the budget window. Always returns 0.
pub fn lua_extension_window_budget(lua: &dyn LuaInterface) -> i32 {
    lua_extension_open_window(lua, WINDOW_BUDGET);
    0
}

/// Opens the graph window. Always returns 0.
pub fn lua_extension_window_graph(lua: &dyn LuaInterface) -> i32 {
    lua_extension_open_window(lua, WINDOW_GRAPH);
    0
}

/// Calls the advisor context-advice getter and ignores the result.
/// Only when the stack holds exactly one value, that value is a nonzero number, and the view-3D service is available, does it ask the view window for its message filter and, if there is one, send it a command message (type 3, command 0x287259f6, the button, 0). Always returns 0.
pub fn lua_extension_tool_button(lua: &dyn LuaInterface) -> i32 {
    let _ = sys().get_context_advice();
    if lua.get_top() != 1 || lua.type_(-1) != LUA_TNUMBER {
        return 0;
    }
    let button = d2u64(lua.to_number(-1));
    if button == 0 {
        return 0;
    }
    let Some(view) = view3d() else { return 0 };
    let mut msg = Message { msg_type: GZ_MSG_COMMAND, p1: CMD_TOOL_BUTTON, p2: button, p3: 0, obj: None };
    let win = view.as_igz_win().expect("AsIGZWin: the original does not test");
    let Some(filter) = message_filter(&win) else { return 0 };
    let target = view.as_igz_win();
    filter.do_message(target.as_ref(), &mut msg);
    0
}

/// Calls the advisor context-advice getter and ignores the result.
/// If the stack is non-empty, the top value is non-null userdata whose tag matches the advisor system's data tag 0, the subject is taken from the user tag, and its object is fetched (twice). If that object supports the occupant interface, the query dialog is opened for it. Always returns 0.
pub fn lua_extension_window_query(lua: &dyn LuaInterface) -> i32 {
    let sys = sys();
    let _ = sys.get_context_advice();
    if lua.get_top() == 0 || lua.type_(-1) != LUA_TUSERDATA || lua.to_user_data(-1).is_null() {
        return 0;
    }
    if lua.tag(-1) != sys.get_data_tag(0) {
        return 0;
    }
    let Some(subject) = user_tag_subject(lua, -1) else { return 0 };
    if subject.get_object_a().is_none() {
        return 0;
    }
    let obj = subject.get_object_a().expect("GetObjectA: the original does not test the second call");
    if let Some(occ) = av_iface::handle_occupant(&obj) {
        ctx().view_input_control_query_statics().do_query_dialog(Some(&occ));
    }
    0
}

/// The UI extension entries registered by the collector, in registration order. The flag field is 0 in all of them.
const COLLECTOR_UI_ENTRIES: [(&str, LuaExtensionFn); 9] = [
    ("tool_plop_network", lua_extension_tool_plop_network),
    ("tool_plop_zone", lua_extension_tool_plop_zone),
    ("tool_plop_building", lua_extension_tool_plop_building),
    ("tool_plop_flora", lua_extension_tool_plop_flora),
    ("tool_button", lua_extension_tool_button),
    ("window_budget", lua_extension_window_budget),
    ("window_map", lua_extension_window_map),
    ("window_query", lua_extension_window_query),
    ("window_graph", lua_extension_window_graph),
];

/// cLUAExtensionsCollectorUI: no members.
pub struct LUAExtensionsCollectorUI;

impl LUAExtensionsCollectorUI {
    /// Registers each entry of [`COLLECTOR_UI_ENTRIES`] in `gLUAExtensions`, in order.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        with_g_lua_extensions(|v| {
            for &(name, function) in &COLLECTOR_UI_ENTRIES {
                v.push(LuaExtensionEntry { name, function, global: false });
            }
        });
        LUAExtensionsCollectorUI
    }
}

/// Static initializer for the UI collector. There is no pre-main initializer here: the first access to the vector, via [`crate::advice_api::with_g_lua_extensions`], runs the advice API setup and then this collector, in that order.
/// A test that resets the vector with `advice_api::global_init` must call this again to append the UI entries.
pub fn global_init() {
    LUAExtensionsCollectorUI::new();
}

#[cfg(test)]
mod tests_d2u64_and_ids;
