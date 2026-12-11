//! The debugger windows of the Lua script tools: the list of running scripts, a single script's source view with breakpoints and controls, and three child views (call stack, variables, breakpoints).
//! All are general windows created by UI scripts from their component classes.
//! What they reach outside `Window` goes through [`LuaScriptHost`] (set by the app): the script server, the message server, the UI script service's window creation, and the data directory.
//! The thread a window holds is kept as its thread ID and reached through [`LuaScriptServerInterface::with_thread`] for each use, since threads are not ref-counted here.
//! Child views hold their parent view as a `Weak`, which avoids a reference cycle that Shutdown breaks.
//! Nothing is borrowed across a call out of a window (server, window manager, children), so a message that re-enters the same window while it works finds no live borrow.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use framework::message2::{
    Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};
use script::lua::debug_info::{self, CallStackEntry, VariableData};
use script::lua::{BreakpointEntry, LuaScriptServerInterface, Thread};

use crate::controls::folders::{WinFoldersInterface, as_folders};
use crate::controls::r#gen::{self, WinGen, WinGenInterface};
use crate::controls::grid::{HitInfo, WinGridInterface, query_grid};
use crate::message::Message;
use crate::win::{WinInterface, WinRef, Window};

// ---------------------------------------------------------------------------
// IDs
// ---------------------------------------------------------------------------

/// COM CLSIDs (`COM_c`<Class>CLSID) = the IIDs each interface answers.
pub const CLSID_GZWIN_LUA_SCRIPT_CONSOLE: u32 = 0xeba2_be1a;
pub const CLSID_GZWIN_LUA_SCRIPT_VIEW: u32 = 0x6ba6_cd0c;
pub const CLSID_GZWIN_LUA_SCRIPT_VIEW_CALL_STACK: u32 = 0xabd6_3ed3;
pub const CLSID_GZWIN_LUA_SCRIPT_VIEW_VARIABLES: u32 = 0x6bd9_41eb;
pub const CLSID_GZWIN_LUA_SCRIPT_VIEW_BREAKPOINTS: u32 = 0xebd9_423c;
pub const IID_GZWIN_LUA_SCRIPT_VIEW_GENERAL: u32 = 0x4bd9_3e62;
/// The message-target-2 interface of the script view.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;

/// The message each window posts to itself in Init and handles as `PostInit`.
pub const MSG_POST_INIT: u32 = 0x8ba2_bc62;
/// The view's refresh message: re-posted to itself every time it is handled.
pub const MSG_VIEW_TICK: u32 = 0x2bab_105e;
/// The script server's messages (`PostScriptChangeMessage` / `PostBreakpointChangedMessage`).
pub const MSG_SCRIPT_STARTED: u32 = script::ids::MSG_LUA_SCRIPT_STARTED;
pub const MSG_SCRIPT_ENDED: u32 = script::ids::MSG_LUA_SCRIPT_ENDED;
pub const MSG_SCRIPT_PAUSED: u32 = script::ids::MSG_LUA_SCRIPT_PAUSED;
pub const MSG_BREAKPOINT_CHANGED: u32 = script::lua::script_server::MSG_LUA_BREAKPOINT_CHANGED;

/// Type 3 (command) notifications: button activated, check box changed, folder selected.
pub const MSG_COMMAND: u32 = 3;
pub const NOTIFY_ACTIVATED: u64 = 0x2872_59f6;
pub const NOTIFY_CHECK: u64 = 0x2872_59f7;
pub const NOTIFY_FOLDER: u64 = 0xe871_11be;

/// The UI script group of every window here (key {0, 0x96a006b0, instance}).
pub const SCRIPT_GROUP: u32 = 0x96a0_06b0;
/// `ShowLuaScriptConsole`: the script instance and the window ID.
pub const CONSOLE_SCRIPT: u32 = 0xcba2_aedc;
pub const CONSOLE_WIN_ID: u32 = 0x0ba2_b02b;
/// `ShowLuaScriptView`.
pub const VIEW_SCRIPT: u32 = 0xcba9_ef16;
pub const VIEW_WIN_ID: u32 = 0xcba7_ffbd;
/// `ViewCallStack` / `ViewVariables` / `ViewBreakpoints`.
pub const CALL_STACK_SCRIPT: u32 = 0xebd5_251b;
pub const CALL_STACK_WIN_ID: u32 = 0x2bd6_4135;
pub const VARIABLES_SCRIPT: u32 = 0xcbd5_251d;
pub const VARIABLES_WIN_ID: u32 = 0x8bd9_41f4;
pub const BREAKPOINTS_SCRIPT: u32 = 0x6bd5_251e;
pub const BREAKPOINTS_WIN_ID: u32 = 0x0bd9_4245;

/// Console children and buttons.
pub const CONSOLE_GRID_ID: u32 = 0x4ba2_b021;
pub const BTN_CONSOLE_VIEW: u64 = 0xaba2_b006;
pub const BTN_CLOSE: u64 = 0x42b7_c353;
pub const BTN_CONSOLE_KILL: u64 = 0x8ba2_b013;
pub const BTN_CONSOLE_OPEN: u64 = 0x2ba2_aff7;
pub const BTN_CONSOLE_PAUSE: u64 = 0x0baa_e182;
/// View children and buttons.
pub const VIEW_STATUS_TEXT_ID: u32 = 0x8bab_0311;
pub const VIEW_FOLDERS_ID: u32 = 0x6bd6_8d89;
pub const VIEW_TEMPLATE_GRID_ID: u32 = 0x2ba7_ffce;
pub const BTN_VIEW_PAUSE: u64 = 0xcbab_2176;
pub const BTN_VIEW_BREAKPOINTS: u64 = 0x6bd6_7632;
pub const BTN_VIEW_STEP: u64 = 0x2bab_2175;
pub const BTN_VIEW_KILL: u64 = 0x8bab_2178;
pub const BTN_VIEW_VARIABLES: u64 = 0xabd6_7630;
pub const BTN_VIEW_CALL_STACK: u64 = 0x6bd6_762f;
pub const CHECK_VIEW_FOLLOW: u64 = 0x4ba9_f3e0;
/// The child views' grids.
pub const CALL_STACK_GRID_ID: u32 = 0x8bd6_4143;
pub const VARIABLES_GRID_ID: u32 = 0x2bd9_420d;
pub const BREAKPOINTS_GRID_ID: u32 = 0x6bd9_424b;
/// The file browser `GetOpenFilePath` shows.
pub const OPEN_BROWSER_ID: u32 = 0x2baa_d750;

/// The grid notifications the windows look at (grid.rs `notify`).
const GRID_CLICK: u32 = crate::controls::grid::notify::CLICK;
const GRID_DOUBLE_CLICK: u32 = crate::controls::grid::notify::DOUBLE_CLICK;
/// `HitInfo::area` of a cell.
const HIT_CELL: i32 = 5;

/// The font of every source and list grid: `FontAcquire("Courier LD", 0, 12, 0, true)` with antialiasing on.
pub const GRID_FONT: &str = "Courier LD";

// ---------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------

/// The services the windows take from the framework.
pub trait LuaScriptHost {
    /// `SysServPtr<LuaScriptServerInterface, 0x4bd10129, 0x4bd10133>`.
    fn script_server(&self) -> Option<Rc<dyn LuaScriptServerInterface>>;
    /// `SysServPtr<MessageServer2Interface, 0x652294c7, 0x04fa845b>`.
    fn message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>>;
    /// Calls the script service's `create_window_from_script` with the key {0, 0x96a006b0,
    /// instance}, the parent, and the id.
    fn create_window_from_script(&self, instance: u32, parent: Option<&WinRef>, id: u32) -> Option<WinRef>;
    /// `DDir()` (with its trailing '/').
    fn data_dir(&self) -> String;
}

thread_local! {
    static HOST: RefCell<Option<Rc<dyn LuaScriptHost>>> = const { RefCell::new(None) };
}

/// Installs the host (avenue at boot, tests with fakes).
pub fn set_host(h: Option<Rc<dyn LuaScriptHost>>) {
    HOST.with(|c| *c.borrow_mut() = h);
}

fn host() -> Option<Rc<dyn LuaScriptHost>> {
    HOST.with(|c| c.borrow().clone())
}

fn script_server() -> Option<Rc<dyn LuaScriptServerInterface>> {
    host()?.script_server()
}

fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    host()?.message_server2()
}

fn create_window_from_script(instance: u32, parent: Option<&WinRef>, id: u32) -> Option<WinRef> {
    host()?.create_window_from_script(instance, parent, id)
}

// ---------------------------------------------------------------------------
// Static helpers
// ---------------------------------------------------------------------------

/// Empty stays empty; `"=[C]"` becomes `<internal>`, otherwise a leading `@` is removed.
/// Then only the file name is kept, without directory and extension.
pub fn sanitize_script_name(s: &mut String) {
    if s.is_empty() {
        return;
    }
    if s.len() == 4 && s == "=[C]" {
        *s = "<internal>".to_owned();
    } else if s.starts_with('@') {
        s.remove(0);
    }
    let mut out = framework::EngineString::new();
    framework::file::get_path_name(&framework::EngineString::from_str(s), &mut out, false);
    *s = out.as_str().to_owned();
}

fn sanitized(s: &str) -> String {
    let mut s = s.to_owned();
    sanitize_script_name(&mut s);
    s
}

/// The lines of a text, each with its line break (`\r\n` and `\n\r` are one break, `\n\n` two).
pub struct TextLineIterator<'a> {
    text: &'a [u8],
    pos: u32,
    len: u32,
}

impl<'a> TextLineIterator<'a> {
    pub fn new(text: &'a [u8]) -> Self {
        TextLineIterator { text, pos: 0, len: 0 }
    }

    /// Advances `pos` by `len`; past the end gives len 0.
    /// Otherwise takes the bytes up to and including the first CR or LF, plus the next byte if it is the other of the pair.
    /// Returns whether a line was found.
    pub fn next_line_bounds(text: &[u8], pos: &mut u32, len: &mut u32) -> bool {
        *pos = pos.wrapping_add(*len);
        let p = *pos as usize;
        let n = if text.len() > p {
            let mut end = text.len();
            let mut i = p;
            while i < text.len() {
                let c = text[i];
                if c == b'\n' || c == b'\r' {
                    end = i + 1;
                    if end < text.len() && text[end] != c && (text[end] == b'\n' || text[end] == b'\r') {
                        end += 1;
                    }
                    break;
                }
                i += 1;
            }
            (end - p).trunc::<u32>()
        } else {
            0
        };
        *len = n;
        n != 0
    }

    /// Returns the next line of the text, or `None` once the text is exhausted.
    pub fn next_line(&mut self) -> Option<&'a [u8]> {
        if !Self::next_line_bounds(self.text, &mut self.pos, &mut self.len) {
            return None;
        }
        let p = self.pos as usize;
        Some(&self.text[p..(p + self.len as usize).min(self.text.len())])
    }
}

/// Acquires the "Courier LD" font from the font service with the arguments 0, 12, 0, true,
/// turns on antialiasing, sets the font as the grid's default font, then releases the font.
fn set_grid_font(grid: &dyn WinGridInterface) {
    if let Some(fs) = crate::services::font_sys()
        && let Some(f) = fs.font_acquire(GRID_FONT, 0, 12, 0, true)
    {
        f.set_antialiasing(1);
        grid.set_default_font(Some(f));
    }
}

fn grid_of(w: Option<&WinRef>) -> Option<Rc<dyn WinGridInterface>> {
    w.and_then(|w| query_grid(&**w))
}

/// Sets a cell's text with `set_cell_text_value(col, row, text, len, 1, false)`.
fn set_cell(grid: &dyn WinGridInterface, col: i32, row: i32, text: &[u8]) {
    grid.set_cell_text_value(col, row, Some(text), text.len().trunc::<u32>(), 1, false);
}

/// The hit record a grid click / double click carries.
fn hit_of(m: &Message) -> Option<HitInfo> {
    m.hit_info().map(|h| *h.borrow())
}

/// Destroys the window through the window manager service.
fn destroy_window(w: &WinRef) {
    if let Some(wm) = crate::services::wm() {
        wm.destroy_window(w);
    }
}

/// `new StandardMessage; SetType(t); SetData1(d1)`.
fn message2(t: u32, d1: u64) -> MessageRef {
    let m = StandardMessage::new();
    m.set_type(t);
    m.set_data(1, d1);
    m
}

use debug_info::stack_depth;
use framework::cast::*;

/// The WinGen virtuals every window here inherits unchanged.
macro_rules! gen_forwards {
    () => {
        fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
            r#gen::base::set_area(self, l, t, r, b)
        }
        fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
            r#gen::base::is_point_in_window_screen_coordinates(self, x, y)
        }
        fn set_caption(&self, caption: &str) {
            r#gen::base::set_caption(self, caption)
        }
        fn set_cursor(&self, cursor: Option<Rc<crate::rz::Cursor>>, update: bool) -> bool {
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
    };
}

/// Initialisation shared by every window here: sets flag `0x1_0000`; turns win-gen flags 1 and 16 on and 256 and 4 off; then runs the general window init.
fn gen_init(w: &dyn WinGenInterface) {
    w.set_flag(0x1_0000, true);
    w.set_win_gen_flag(1, true);
    w.set_win_gen_flag(16, true);
    w.set_win_gen_flag(256, false);
    w.set_win_gen_flag(4, false);
    r#gen::base::init(w);
}

/// Posts a message to this window through the window manager.
fn post_to_self(w: &WinRef, t: u32) {
    if let Some(wm) = w.get_window_manager() {
        wm.post_message_to_target5(Some(w), t, 0, 0, 0);
    }
}

// ---------------------------------------------------------------------------
// WinLuaScriptConsole
// ---------------------------------------------------------------------------

/// A Lua script console window: a general window, the message target face, the script server
/// and the script list grid.
pub struct WinLuaScriptConsole {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): the window hands itself out
    /// (`this()`, its message target) from `&self` `WinInterface` methods.
    me: Weak<WinLuaScriptConsole>,
    pub r#gen: WinGen,
    server: RefCell<Option<Rc<dyn LuaScriptServerInterface>>>,
    grid: RefCell<Option<WinRef>>,
    /// The message target face, made once: the message server matches targets by identity,
    /// so `Shutdown` must remove the same `Rc` `Init` added. In the original game the face is at a
    /// fixed address.
    target: std::cell::OnceCell<TargetRef>,
}

/// The message target face of a window, holding it weakly.
struct Target2<T: 'static>(Weak<T>, fn(&T, &MessageRef) -> bool);
impl<T: 'static> MessageTarget2Interface for Target2<T> {
    fn do_message(&self, msg: &MessageRef) -> bool {
        match self.0.upgrade() {
            Some(w) => (self.1)(&w, msg),
            None => true,
        }
    }
}

impl WinLuaScriptConsole {
    /// Creates the console window: allocates it, initialises the general window base, and leaves its script-server and grid slots empty.
    pub fn new() -> Rc<WinLuaScriptConsole> {
        let rc = Rc::new_cyclic(|me| WinLuaScriptConsole {
            me: me.clone(),
            r#gen: WinGen::new_data(),
            server: RefCell::new(None),
            grid: RefCell::new(None),
            target: std::cell::OnceCell::new(),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc
    }

    fn me_win(&self) -> Option<WinRef> {
        self.me.upgrade().map(|r| r as WinRef)
    }

    /// The face as the target the message server keeps (the same `Rc` every call).
    fn target2(&self) -> TargetRef {
        self.target
            .get_or_init(|| Rc::new(Target2(self.me.clone(), |w: &WinLuaScriptConsole, m| w.do_message2(m))))
            .clone()
    }

    fn server(&self) -> Option<Rc<dyn LuaScriptServerInterface>> {
        self.server.borrow().clone()
    }

    /// The script list grid.
    pub fn grid(&self) -> Option<WinRef> {
        self.grid.borrow().clone()
    }

    /// Runs once only: fetches the script server; applies the shared flags and general init; registers notifications for started, ended and paused messages; posts a self-addressed message to trigger the post-init step.
    fn init_impl(&self) -> bool {
        if self.get_flag(crate::flags::INITIALIZED) {
            return true;
        }
        *self.server.borrow_mut() = script_server();
        gen_init(self);
        if let Some(ms) = ms2() {
            let t = self.target2();
            ms.add_notification(&t, MSG_SCRIPT_STARTED);
            ms.add_notification(&t, MSG_SCRIPT_ENDED);
            ms.add_notification(&t, MSG_SCRIPT_PAUSED);
        }
        if let Some(me) = self.me_win() {
            post_to_self(&me, MSG_POST_INIT);
        }
        true
    }

    /// Runs once only: creates the grid child and makes it act like a listbox (2, 1, false); sets flags `0x1_0000` and 0x8000 and clears flag 2; sets font colours 4 (black) and 5 (192, 192, 192); then refreshes the view.
    pub fn post_init(&self) {
        if self.grid.borrow().is_some() {
            return;
        }
        let g = self.get_child_as(CONSOLE_GRID_ID, crate::controls::grid::IID_IGZWINGRID);
        *self.grid.borrow_mut() = g.clone();
        // The original does not test the child.
        if let Some(grid) = grid_of(g.as_ref()) {
            grid.act_like_a_listbox(2, 1, false);
            grid.set_grid_flag(0x1_0000);
            grid.set_grid_flag(0x8000);
            grid.clear_grid_flag(2);
            grid.set_default_font_color(self.make_fill_color(0, 0, 0), 4);
            grid.set_default_font_color(self.make_fill_color(192, 192, 192), 5);
        }
        self.refresh_view();
    }

    /// Needs the server and the grid; clears all cells.
    /// For each script ID, adds a row with the ID formatted as "%d" and the script's name, sanitized, plus " (paused)" when its pause count is non-zero.
    /// Selects the row of the most recently created script.
    pub fn refresh_view(&self) -> bool {
        let (Some(server), Some(gw)) = (self.server(), self.grid()) else { return false };
        let Some(grid) = query_grid(&*gw) else { return false };
        grid.clear_all_cells();
        let mut ids = Vec::new();
        server.enumerate_script_ids(&mut ids);
        for (row, &id) in ids.iter().enumerate() {
            let row = row.trunc::<i32>();
            let text = format!("{id}");
            let (mut name, paused) = match server.get_script_info(id) {
                Some(i) => (i.name, i.paused),
                None => (String::new(), 0),
            };
            sanitize_script_name(&mut name);
            if paused != 0 {
                name.push_str(" (paused)");
            }
            set_cell(&*grid, 0, row, text.as_bytes());
            set_cell(&*grid, 1, row, name.as_bytes());
            if id == server.get_last_created_script_id() {
                grid.set_selection(0, row);
            }
        }
        true
    }

    /// When initialised, releases the server and grid and removes the three notifications; then runs the general shutdown.
    fn shutdown_impl(&self) -> bool {
        if self.get_flag(crate::flags::INITIALIZED) {
            let s = self.server.borrow_mut().take();
            drop(s);
            let g = self.grid.borrow_mut().take();
            drop(g);
            if let Some(ms) = ms2() {
                let t = self.target2();
                ms.remove_notification(&t, MSG_SCRIPT_STARTED);
                ms.remove_notification(&t, MSG_SCRIPT_ENDED);
                ms.remove_notification(&t, MSG_SCRIPT_PAUSED);
            }
        }
        r#gen::base::shutdown(self)
    }

    fn do_message_impl(&self, m: &mut Message) -> bool {
        if m.msg_type == MSG_POST_INIT {
            self.post_init();
            return true;
        }
        if m.msg_type != MSG_COMMAND {
            return r#gen::base::do_message(self, m);
        }
        if m.p1 != NOTIFY_ACTIVATED {
            return true;
        }
        match m.p2 {
            BTN_CONSOLE_VIEW => {
                self.do_request_view_lua_script();
            }
            BTN_CLOSE => {
                show_lua_script_console(false);
            }
            BTN_CONSOLE_KILL => {
                self.do_request_close_lua_script();
            }
            BTN_CONSOLE_OPEN => {
                // The keyboard: IsKeyDown(17 control), IsKeyDown(16 shift).
                let kb = self.get_keyboard();
                let ctrl = kb.as_ref().is_some_and(|k| k.is_key_down(17));
                let shift = kb.as_ref().is_some_and(|k| k.is_key_down(16));
                self.do_request_open_lua_script(ctrl, shift);
            }
            BTN_CONSOLE_PAUSE => {
                self.do_request_pause_lua_script();
            }
            _ => {}
        }
        true
    }

    /// Started, ended or paused messages refresh the view.
    pub fn do_message2(&self, m: &MessageRef) -> bool {
        if matches!(m.get_type(), MSG_SCRIPT_ENDED | MSG_SCRIPT_STARTED | MSG_SCRIPT_PAUSED) {
            self.refresh_view();
        }
        true
    }

    /// Opens a file picker in the script directory. A chosen file is run with no arguments, then paused according to `pause`, and its view shown according to `view`.
    /// The file's directory is derived from its path.
    pub fn do_request_open_lua_script(&self, view: bool, pause: bool) -> bool {
        let mut dir = retrieve_script_directory();
        let Some(path) = get_open_file_path(&dir) else { return false };
        if let Some(server) = self.server() {
            let id = server.run_script_file(&path, "");
            if id != -1 {
                if pause {
                    server.pause_script(id.cast_unsigned());
                }
                if view {
                    show_lua_script_view(id, true);
                }
            }
        }
        let mut out = framework::EngineString::new();
        let ok = framework::file::get_path_directory(&framework::EngineString::from_str(&path), &mut out);
        dir = out.as_str().to_owned();
        let _ = dir;
        ok
    }

    pub fn do_request_view_lua_script(&self) {
        let id = self.get_selected_lua_script_id();
        if id != -1 {
            show_lua_script_view(id, true);
        }
    }

    /// Kills the selected script, then refreshes the view.
    pub fn do_request_close_lua_script(&self) {
        let id = self.get_selected_lua_script_id();
        if id == -1 {
            return;
        }
        if let Some(s) = self.server() {
            s.kill_script(id);
        }
        self.refresh_view();
    }

    /// A running script (pause count 0) is paused; a paused one is resumed until its pause count reaches 0.
    pub fn do_request_pause_lua_script(&self) {
        let id = self.get_selected_lua_script_id();
        if id == -1 {
            return;
        }
        let Some(server) = self.server() else { return };
        let Some(info) = server.get_script_info(id) else { return };
        let mut n = info.paused;
        if n == 0 {
            server.pause_script(id.cast_unsigned());
            return;
        }
        while n > 0 {
            n = server.resume_script(id.cast_unsigned());
        }
    }

    /// No selection gives 0; otherwise reads the first column of the selected row as hexadecimal.
    /// This is a known mismatch: the view writes IDs in decimal, but they are read back as hexadecimal, so ID 10 reads back as 16.
    pub fn get_selected_lua_script_id(&self) -> i32 {
        let gw = self.grid();
        let Some(grid) = grid_of(gw.as_ref()) else { return 0 };
        let Some(sel) = grid.get_selection() else { return 0 };
        let text = grid.get_cell_text_value(0, sel.row).unwrap_or_default();
        framework::xglobal::atou32_hex(text.as_bytes()).cast_signed()
    }
}

impl WinInterface for WinLuaScriptConsole {
    // Queries for the console's own class ID return this window; no port type is provided.
    // Anything else is delegated to the general window.
    crate::win_interface_ids! { WinLuaScriptConsole {
        iid CLSID_GZWIN_LUA_SCRIPT_CONSOLE,
        dyn crate::controls::r#gen::WinGenInterface,
    } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn crate::controls::r#gen::WinGenInterface>> {
        Some(self)
    }
    crate::impl_win_plumbing!(r#gen.win);
    fn do_message(&self, m: &mut Message) -> bool {
        self.do_message_impl(m)
    }
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    gen_forwards!();
}

impl WinGenInterface for WinLuaScriptConsole {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

/// Returns the game data directory followed by "Scripts/TestScripts/".
pub fn retrieve_script_directory() -> String {
    let mut s = host().map(|h| h.data_dir()).unwrap_or_default();
    s.push_str("Scripts");
    s.push('/');
    s.push_str("TestScripts");
    s.push('/');
    s
}

/// Shows a file browser that only overrides destruction, with its flag 0x100 and browser flag 2 set, moved to (200, 200), and starting in the given directory. It is shown modally.
/// If a file is selected, returns its path. Otherwise shows the message box "Load Test Script" / "You must select a file." and returns no path.
/// The browser window is destroyed after the modal.
pub fn get_open_file_path(dir: &str) -> Option<String> {
    use crate::controls::file_browser::{WinFileBrowser, WinFileBrowserInterface};
    let wm = crate::services::wm()?;
    let b = WinFileBrowser::new();
    let w = b.as_igzwin()?;
    w.set_id(OPEN_BROWSER_ID);
    w.win_move_to(200, 200);
    w.set_flag(0x100, true);
    b.set_browser_flag(2);
    b.set_current_directory_location(dir);
    let mut out = None;
    if wm.do_modal_win(&w) != 0 {
        let sel = b.get_selection();
        if sel.kind == 2 {
            out = Some(sel.path);
        } else {
            wm.msg_box("Load Test Script", "You must select a file.", 0);
        }
    }
    wm.destroy_window(&w);
    out
}

/// Hides the console by destroying its child window of the main window.
/// Showing it shows that child, or creates it from its UI script under the main window if it does not exist yet.
pub fn show_lua_script_console(show: bool) {
    let Some(wm) = crate::services::wm() else { return };
    let Some(main) = wm.get_main_window() else { return };
    let found = main.get_child_window_from_id_recursive(CONSOLE_WIN_ID);
    if !show {
        if let Some(w) = found {
            wm.destroy_window(&w);
        }
        return;
    }
    match found {
        Some(w) => {
            w.show_window();
        }
        None => {
            let _ = create_window_from_script(CONSOLE_SCRIPT, Some(&main), CONSOLE_WIN_ID);
        }
    }
}

// ---------------------------------------------------------------------------
// WinLuaScriptView
// ---------------------------------------------------------------------------

/// Per-script view record: the script name, the sanitized tab name, the source, its grid, and the highlighted line.
#[derive(Clone)]
pub struct ScriptViewInfo {
    pub name: String,
    pub display_name: String,
    pub text: Vec<u8>,
    pub grid: Option<WinRef>,
    pub line: i32,
}

impl ScriptViewInfo {
    fn new() -> Self {
        ScriptViewInfo { name: String::new(), display_name: String::new(), text: Vec::new(), grid: None, line: -1 }
    }
}

/// WinLuaScriptView (sizeof 0x248).
pub struct WinLuaScriptView {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<ViewState>,
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): the window hands itself out
    /// (`this()`, its message target) from `&self` `WinInterface` methods.
    me: Weak<WinLuaScriptView>,
    pub r#gen: WinGen,
    /// The script server
    server: RefCell<Option<Rc<dyn LuaScriptServerInterface>>>,
    /// The tab window, one tab per script file.
    folders: RefCell<Option<WinRef>>,
    /// The status text ("Paused")
    status: RefCell<Option<WinRef>>,
    /// The call stack, variables and breakpoints windows.
    call_stack: RefCell<Option<WinRef>>,
    variables: RefCell<Option<WinRef>>,
    breakpoints: RefCell<Option<WinRef>>,
    /// A list of `ScriptViewInfo`.
    infos: RefCell<Vec<ScriptViewInfo>>,
    /// The message target face, made once: the message server matches targets by identity,
    /// so `Shutdown` must remove the same `Rc` `Init` added. In the original game the face is at a
    /// fixed address.
    target: std::cell::OnceCell<TargetRef>,
}

/// Plain-data state of [`WinLuaScriptView`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct ViewState {
    /// The script ID (the constructor sets -1)
    script_id: i32,
    /// The thread (its ID, see the module docs)
    thread: Option<i32>,
    /// The pause count
    pause_count: i32,
    /// The resume count last seen
    resume_count: i32,
    /// Whether to follow the running line (the constructor sets 1).
    follow: bool,
    /// Whether a step is pending.
    step_pending: bool,
    /// The selected call level
    call_level: i32,
}

impl ViewState {
    fn new() -> Self {
        Self {
            script_id: -1,
            thread: None,
            pause_count: 0,
            resume_count: -1,
            follow: true,
            step_pending: false,
            call_level: 0,
        }
    }
}

impl WinLuaScriptView {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&ViewState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut ViewState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

impl WinLuaScriptView {
    /// Creates the script view window: allocates it, initialises the general window base, leaves its pointer slots empty, sets the highlighted line to -1, starts the list empty, and sets its numeric fields to their starting values.
    pub fn new() -> Rc<WinLuaScriptView> {
        let rc = Rc::new_cyclic(|me| WinLuaScriptView {
            me: me.clone(),
            r#gen: WinGen::new_data(),
            server: RefCell::new(None),
            folders: RefCell::new(None),
            status: RefCell::new(None),
            st: RefCell::new(ViewState::new()),
            call_stack: RefCell::new(None),
            variables: RefCell::new(None),
            breakpoints: RefCell::new(None),
            infos: RefCell::new(Vec::new()),
            target: std::cell::OnceCell::new(),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc
    }

    fn me_win(&self) -> Option<WinRef> {
        self.me.upgrade().map(|r| r as WinRef)
    }
    /// The face as the target the message server keeps (the same `Rc` every call).
    fn target2(&self) -> TargetRef {
        self.target
            .get_or_init(|| Rc::new(Target2(self.me.clone(), |w: &WinLuaScriptView, m| w.do_message2(m))))
            .clone()
    }
    fn server(&self) -> Option<Rc<dyn LuaScriptServerInterface>> {
        self.server.borrow().clone()
    }
    pub fn script_id(&self) -> i32 {
        self.rd(|s| s.script_id)
    }
    /// The thread's ID.
    pub fn thread_id(&self) -> Option<i32> {
        self.rd(|s| s.thread)
    }
    pub fn call_level(&self) -> i32 {
        self.rd(|s| s.call_level)
    }
    pub fn pause_count(&self) -> i32 {
        self.rd(|s| s.pause_count)
    }
    pub fn follow(&self) -> bool {
        self.rd(|s| s.follow)
    }
    /// The list of script view infos.
    pub fn infos(&self) -> Vec<ScriptViewInfo> {
        self.infos.borrow().clone()
    }
    pub fn child_views(&self) -> [Option<WinRef>; 3] {
        [self.call_stack.borrow().clone(), self.variables.borrow().clone(), self.breakpoints.borrow().clone()]
    }

    /// Runs `f` on the thread (false without one).
    fn with_thread(&self, f: &mut dyn FnMut(&Thread)) -> bool {
        match (self.server(), self.rd(|s| s.thread)) {
            (Some(s), Some(t)) => s.with_thread(t, f),
            _ => false,
        }
    }

    /// Runs once only: fetches the server; applies the shared flags and general init; registers notifications for ended, paused and breakpoint-changed messages; runs post-init; and posts a refresh message to itself.
    fn init_impl(&self) -> bool {
        if self.get_flag(crate::flags::INITIALIZED) {
            return true;
        }
        *self.server.borrow_mut() = script_server();
        gen_init(self);
        if let Some(ms) = ms2() {
            let t = self.target2();
            ms.add_notification(&t, MSG_SCRIPT_ENDED);
            ms.add_notification(&t, MSG_SCRIPT_PAUSED);
            ms.add_notification(&t, MSG_BREAKPOINT_CHANGED);
        }
        if let Some(me) = self.me_win() {
            post_to_self(&me, MSG_POST_INIT);
            post_to_self(&me, MSG_VIEW_TICK);
        }
        true
    }

    /// Runs once only: sets the status text, sets the folders if unset, and hides the template grid; then sets up the script view.
    pub fn post_init(&self) {
        if self.status.borrow().is_some() {
            return;
        }
        let s = self.get_child_as(VIEW_STATUS_TEXT_ID, crate::controls::text::IID_IGZWINTEXT);
        *self.status.borrow_mut() = s;
        if self.folders.borrow().is_none() {
            let f = self.get_child_as(VIEW_FOLDERS_ID, crate::ids::IID_IGZWINFOLDERS);
            *self.folders.borrow_mut() = f;
        }
        if let Some(t) = self.get_child_as(VIEW_TEMPLATE_GRID_ID, crate::controls::grid::IID_IGZWINGRID) {
            t.hide_window();
        }
        self.setup_script_view();
    }

    /// With a script ID, looks up the script's info: its thread, source, name and pause count.
    /// If found, pushes a view record {name, sanitized name, source, a new grid} and sets the pause count.
    /// Then sets the caption and tabs.
    pub fn setup_script_view(&self) {
        let id = self.rd(|s| s.script_id);
        if id != -1 {
            self.upd_with(None, |s, v| s.thread = v);
            if let Some(info) = self.server().and_then(|s| s.get_script_info(id)) {
                self.upd_with(Some(info.thread_id), |s, v| s.thread = v);
                self.upd_with(info.paused, |s, v| s.pause_count = v);
                let mut v = ScriptViewInfo::new();
                v.name = info.name.clone();
                v.display_name = sanitized(&info.name);
                v.text = info.source.clone();
                let mut g = None;
                self.create_and_setup_grid(&mut g, &v.text);
                v.grid = g;
                self.infos.borrow_mut().push(v);
                self.set_pause_count(self.rd(|s| s.pause_count));
            }
        }
        self.setup_script_view_caption();
        self.setup_script_view_tabs();
    }

    /// When initialised, closes the three child views, releases the server, status text and thread, clears the list and removes the notifications; then runs the general shutdown.
    fn shutdown_impl(&self) -> bool {
        if self.get_flag(crate::flags::INITIALIZED) {
            self.view_call_stack(false);
            self.view_variables(false);
            self.view_breakpoints(false);
            let s = self.server.borrow_mut().take();
            drop(s);
            let t = self.status.borrow_mut().take();
            drop(t);
            self.upd_with(None, |s, v| s.thread = v);
            let l = std::mem::take(&mut *self.infos.borrow_mut());
            drop(l);
            if let Some(ms) = ms2() {
                let t = self.target2();
                ms.remove_notification(&t, MSG_SCRIPT_ENDED);
                ms.remove_notification(&t, MSG_SCRIPT_PAUSED);
                ms.remove_notification(&t, MSG_BREAKPOINT_CHANGED);
            }
        }
        r#gen::base::shutdown(self)
    }

    /// Toggles a child view (call stack, variables or breakpoints).
    /// Hiding destroys the child and releases it.
    /// Showing creates it from its UI script under the parent if missing, sets it up with this view and the thread, then refreshes it.
    fn view_child(&self, slot: &RefCell<Option<WinRef>>, show: bool, instance: u32, id: u32) {
        if !show {
            let w = slot.borrow_mut().take();
            if let Some(w) = w {
                destroy_window(&w);
            }
            return;
        }
        if slot.borrow().is_none() {
            let parent = self.get_parent_win();
            let w = create_window_from_script(instance, parent.as_ref(), id);
            *slot.borrow_mut() = w.clone();
            if let Some(g) = w.as_ref().and_then(|w| view_general_of(w)) {
                g.setup(self.me.clone(), self.rd(|s| s.thread));
            }
            if w.is_none() {
                return;
            }
        }
        let w = slot.borrow().clone();
        if let Some(g) = w.as_ref().and_then(|w| view_general_of(w)) {
            g.refresh_view();
        }
    }
    pub fn view_call_stack(&self, show: bool) {
        self.view_child(&self.call_stack, show, CALL_STACK_SCRIPT, CALL_STACK_WIN_ID);
    }
    pub fn view_variables(&self, show: bool) {
        self.view_child(&self.variables, show, VARIABLES_SCRIPT, VARIABLES_WIN_ID);
    }
    pub fn view_breakpoints(&self, show: bool) {
        self.view_child(&self.breakpoints, show, BREAKPOINTS_SCRIPT, BREAKPOINTS_WIN_ID);
    }

    fn child_general(&self, slot: &RefCell<Option<WinRef>>) -> Option<WinRef> {
        slot.borrow().clone()
    }

    fn do_message_impl(&self, m: &mut Message) -> bool {
        match m.msg_type {
            GRID_CLICK => {
                // A click on the breakpoint column (1) of the current tab's grid toggles a
                // breakpoint on that row.
                let Some(info) = self.get_current_script_view_info() else { return true };
                let same = info.grid.as_ref().is_some_and(|g| g.win().handle() == m.p1);
                let Some(hit) = hit_of(m) else { return true };
                if !same || hit.area != HIT_CELL || hit.col != 1 {
                    return true;
                }
                if let Some(s) = self.server() {
                    s.toggle_breakpoint_exists(self.rd(|s| s.script_id).cast_unsigned(), &info.name, hit.row);
                }
                true
            }
            MSG_VIEW_TICK => {
                if let Some(me) = self.me_win() {
                    post_to_self(&me, MSG_VIEW_TICK);
                }
                let (paused, resumes) = self
                    .server()
                    .and_then(|s| s.get_script_info(self.rd(|s| s.script_id)))
                    .map_or((0, 0), |i| (i.paused, i.resume_count));
                if paused != 0 && resumes != self.rd(|s| s.resume_count) {
                    self.refresh_view();
                    if let Some(w) = self.child_general(&self.call_stack)
                        && let Some(g) = view_general_of(&w)
                    {
                        g.refresh_view();
                    }
                    if let Some(w) = self.child_general(&self.variables)
                        && let Some(g) = view_general_of(&w)
                    {
                        g.set_current_call_level(self.rd(|s| s.call_level), true);
                    }
                    if let Some(w) = self.child_general(&self.breakpoints)
                        && let Some(g) = view_general_of(&w)
                    {
                        g.refresh_view();
                    }
                    self.upd_with(resumes, |s, v| s.resume_count = v);
                }
                if self.rd(|s| s.step_pending) {
                    if let Some(s) = self.server() {
                        s.pause_script(self.rd(|s| s.script_id).cast_unsigned());
                    }
                    self.upd_with(false, |s, v| s.step_pending = v);
                }
                true
            }
            MSG_POST_INIT => {
                self.post_init();
                true
            }
            MSG_COMMAND => {
                match m.p1 {
                    NOTIFY_ACTIVATED => match m.p2 {
                        BTN_CLOSE => self.do_request_close(),
                        BTN_VIEW_PAUSE => self.do_request_pause(),
                        BTN_VIEW_BREAKPOINTS => self.view_breakpoints(true),
                        BTN_VIEW_STEP => self.do_request_step(),
                        BTN_VIEW_KILL => {
                            if let Some(s) = self.server() {
                                s.kill_script(self.rd(|s| s.script_id));
                            }
                        }
                        BTN_VIEW_VARIABLES => self.view_variables(true),
                        BTN_VIEW_CALL_STACK => self.view_call_stack(true),
                        _ => {}
                    },
                    NOTIFY_FOLDER => {
                        let f = self.folders.borrow().clone();
                        let id = f
                            .as_ref()
                            .and_then(|f| as_folders(&**f))
                            .and_then(super::controls::folders::WinFoldersInterface::get_selected_folder_id);
                        // The original reads the ID into an uninitialised local; no folder -> 0.
                        self.set_view_by_folder_id(id.unwrap_or(0));
                    }
                    NOTIFY_CHECK if m.p2 == CHECK_VIEW_FOLLOW => {
                        self.upd_with(m.p3 != 0, |s, v| s.follow = v);
                    }
                    _ => {}
                }
                true
            }
            _ => r#gen::base::do_message(self, m),
        }
    }

    /// Ended messages (Data1 is the script) close the view.
    /// Started messages take the script ID from Data1 and run post-init.
    /// Breakpoint-changed messages refresh the breakpoint view.
    /// Paused messages set the pause count to Data2.
    pub fn do_message2(&self, m: &MessageRef) -> bool {
        match m.get_type() {
            MSG_SCRIPT_ENDED => {
                if self.rd(|s| s.script_id) == m.get_data(1).trunc::<i32>() {
                    self.do_request_close();
                }
            }
            MSG_SCRIPT_STARTED => {
                self.upd_with(m.get_data(1).trunc::<i32>(), |s, v| s.script_id = v);
                self.post_init();
            }
            MSG_BREAKPOINT_CHANGED => self.refresh_breakpoint_view(),
            MSG_SCRIPT_PAUSED => self.set_pause_count(m.get_data(2).trunc::<i32>()),
            _ => {}
        }
        true
    }

    /// Starting at level 0 of the thread, takes the first level that is in a local script (not "=[C]").
    /// Finds or creates its tab (a creation failure ends the walk), shown when following.
    /// The line (at least 0) is highlighted with colour (0, 136, 255) in column 2, with the previously highlighted line reset to white, and made visible when following.
    /// This is off by one: the row coloured is the line number itself, which sits one row below the line's text since rows are 0-based.
    pub fn refresh_view(&self) {
        let mut levels: Vec<(String, i32)> = Vec::new();
        let mut depth = 0;
        let ok = self.with_thread(&mut |t| {
            depth = stack_depth(t);
            for lv in 0..depth {
                let (mut name, mut line) = (String::new(), -1);
                if !debug_info::get_current_script_name_and_line(t, lv, &mut name, &mut line) {
                    break;
                }
                levels.push((name, line));
            }
        });
        if !ok {
            return;
        }
        for (name, line) in levels {
            if !debug_info::is_script_name_local(&name) {
                continue;
            }
            let idx = match self.find_info(&name) {
                Some(i) => i,
                None => match self.create_script_view(&name) {
                    Some(i) => i,
                    None => break,
                },
            };
            if self.rd(|s| s.follow) {
                let n = self.infos.borrow()[idx].name.clone();
                self.set_view_by_script_name_and_line(&n, -1);
            }
            let line = line.max(0);
            let (old, grid) = {
                let i = &self.infos.borrow()[idx];
                (i.line, i.grid.clone())
            };
            if old != line
                && let Some(g) = grid_of(grid.as_ref())
            {
                g.set_cell_colors(2, old, 1, self.make_fill_color(255, 255, 255));
                if line > 0 {
                    g.set_cell_colors(2, line, 1, self.make_fill_color(0, 136, 255));
                    if self.rd(|s| s.follow) {
                        make_line_visible(&*g, line);
                    }
                }
            }
            self.infos.borrow_mut()[idx].line = line;
            break;
        }
    }

    fn find_info(&self, name: &str) -> Option<usize> {
        self.infos.borrow().iter().position(|i| i.name.eq_ignore_ascii_case(name))
    }

    /// Returns the view record for the selected folder ID, if any.
    pub fn get_current_script_view_info(&self) -> Option<ScriptViewInfo> {
        let f = self.folders.borrow().clone();
        // The original reads the ID into an uninitialised local; no folder -> 0.
        let id = f
            .as_ref()
            .and_then(|f| as_folders(&**f))
            .and_then(super::controls::folders::WinFoldersInterface::get_selected_folder_id)
            .unwrap_or(0);
        self.infos.borrow().get(id as usize).cloned()
    }

    /// Resumes until the pause count is 0, and marks a pending step so the next refresh message pauses again.
    pub fn do_request_step(&self) {
        if let Some(s) = self.server()
            && let Some(i) = s.get_script_info(self.rd(|s| s.script_id))
        {
            self.upd_with(i.paused, |s, v| s.pause_count = v);
            while self.rd(|s| s.pause_count) > 0 {
                self.upd_with(s.resume_script(self.rd(|s| s.script_id).cast_unsigned()), |s, v| s.pause_count = v);
            }
        }
        self.upd_with(true, |s, v| s.step_pending = v);
    }

    /// Same as the console's pause request.
    pub fn do_request_pause(&self) {
        let Some(s) = self.server() else { return };
        let id = self.rd(|s| s.script_id);
        let Some(i) = s.get_script_info(id) else { return };
        let mut n = i.paused;
        if n == 0 {
            s.pause_script(id.cast_unsigned());
            return;
        }
        while n > 0 {
            n = s.resume_script(id.cast_unsigned());
        }
    }

    /// Destroys this window.
    pub fn do_request_close(&self) {
        if let Some(me) = self.me_win() {
            destroy_window(&me);
        }
    }

    /// Hides every grid, then shows the one at the given index.
    pub fn set_view_by_folder_id(&self, id: u32) -> bool {
        let grids: Vec<Option<WinRef>> = self.infos.borrow().iter().map(|i| i.grid.clone()).collect();
        for g in grids.iter().flatten() {
            g.hide_window();
        }
        match grids.get(id as usize) {
            Some(g) => {
                if let Some(g) = g {
                    g.show_window();
                }
                true
            }
            None => false,
        }
    }

    /// Stores the pause count, and sets the status text to empty or "Paused".
    pub fn set_pause_count(&self, n: i32) {
        self.upd_with(n, |s, v| s.pause_count = v);
        let s = self.status.borrow().clone();
        if let Some(s) = s {
            s.set_caption(if n == 0 { "" } else { "Paused" });
        }
    }

    /// Clears column 1 of every grid, then marks each breakpoint `B` (enabled) or `b` on its line's row in the first tab with its script name, and refreshes the breakpoints view.
    pub fn refresh_breakpoint_view(&self) {
        let mut list = Vec::new();
        self.get_breakpoint_entry_list(&mut list);
        let infos = self.infos();
        for i in &infos {
            if let Some(g) = grid_of(i.grid.as_ref()) {
                g.clear_cell_rect(1, 0, 1, i32::MAX);
            }
        }
        for b in &list {
            if let Some(i) = infos.iter().find(|i| i.name.eq_ignore_ascii_case(&b.script_name))
                && let Some(g) = grid_of(i.grid.as_ref())
            {
                set_cell(&*g, 1, b.line, if b.enabled { b"B" } else { b"b" });
            }
        }
        if let Some(w) = self.child_general(&self.breakpoints)
            && let Some(g) = view_general_of(&w)
        {
            g.refresh_view();
        }
    }

    /// Accepts only a call level the thread has: stores it, shows its script and line, and moves the variables view to that level with a refresh.
    pub fn set_view_by_call_level(&self, level: i32) -> bool {
        let mut depth = 0;
        let mut at: Option<(String, i32)> = None;
        self.with_thread(&mut |t| {
            depth = stack_depth(t);
            if depth > level {
                let (mut n, mut l) = (String::new(), -1);
                if debug_info::get_current_script_name_and_line(t, level, &mut n, &mut l) {
                    at = Some((n, l));
                }
            }
        });
        if depth <= level {
            return false;
        }
        self.upd_with(level, |s, v| s.call_level = v);
        let ok = match at {
            Some((n, l)) => {
                self.set_view_by_script_name_and_line(&n, l);
                true
            }
            None => false,
        };
        if let Some(w) = self.child_general(&self.variables)
            && let Some(g) = view_general_of(&w)
        {
            g.set_current_call_level(self.rd(|s| s.call_level), true);
        }
        ok
    }

    /// Only for local scripts: hides every grid, shows the script's tab (creating it if missing), makes the line visible when it is 0 or more, and selects its folder.
    pub fn set_view_by_script_name_and_line(&self, name: &str, line: i32) -> bool {
        if !debug_info::is_script_name_local(name) {
            return false;
        }
        let grids: Vec<Option<WinRef>> = self.infos.borrow().iter().map(|i| i.grid.clone()).collect();
        for g in grids.iter().flatten() {
            g.hide_window();
        }
        let idx = match self.find_info(name) {
            Some(i) => i,
            None => match self.create_script_view(name) {
                Some(i) => i,
                None => return false,
            },
        };
        let grid = self.infos.borrow()[idx].grid.clone();
        if let Some(g) = grid.as_ref() {
            g.show_window();
        }
        if line >= 0
            && let Some(g) = grid_of(grid.as_ref())
        {
            make_line_visible(&*g, line);
        }
        self.select_tab_from_script_name(name);
        true
    }

    /// For a local script whose file can be read, creates its script view info and grid, adds a folder named after the tab, and appends it to the list. Returns its index.
    pub fn create_script_view(&self, name: &str) -> Option<usize> {
        if !debug_info::is_script_name_local(name) {
            return None;
        }
        let text = script::lua::script_server::read_file_into_string(name)?;
        let mut v = ScriptViewInfo::new();
        v.name = name.to_owned();
        v.display_name = sanitized(name);
        v.text = text;
        let mut g = None;
        self.create_and_setup_grid(&mut g, &v.text);
        v.grid = g;
        let f = self.folders.borrow().clone();
        if let Some(f) = f.as_ref().and_then(|f| as_folders(&**f)) {
            let n = f.get_count();
            f.add_folder(&v.display_name, n);
        }
        let mut l = self.infos.borrow_mut();
        l.push(v);
        Some(l.len() - 1)
    }

    /// Selects the folder of the first tab with the given name.
    pub fn select_tab_from_script_name(&self, name: &str) -> bool {
        let Some(i) = self.find_info(name) else { return false };
        let f = self.folders.borrow().clone();
        if let Some(f) = f.as_ref().and_then(|f| as_folders(&**f)) {
            f.set_selected_folder_by_id(i.trunc::<u32>());
        }
        true
    }

    /// Creates the grid if there is none and configures it: window flags, the template grid's flags, area and three column widths, listbox behaviour (3 columns, no gutters), flag 2 cleared, and a (192, 192, 192) font colour on column 0. Then applies the font, fills the grid from the script text, and adds it as a child.
    /// Without the template child, its values are skipped rather than dereferenced.
    pub fn create_and_setup_grid(&self, slot: &mut Option<WinRef>, text: &[u8]) -> bool {
        if slot.is_none() {
            let g: WinRef = crate::controls::grid::WinGrid::new_with_flags(105471);
            *slot = Some(g);
        }
        let gw = slot.clone().expect("set");
        let Some(grid) = query_grid(&*gw) else { return false };
        let template = self.get_child_as(VIEW_TEMPLATE_GRID_ID, crate::controls::grid::IID_IGZWINGRID);
        let tg = grid_of(template.as_ref());
        gw.set_flag(0x1_0000, true);
        gw.set_flag(0x20000, true);
        gw.set_flag(0x40000, true);
        gw.set_flag(4, true);
        if let Some(t) = &tg {
            grid.set_grid_flags(t.get_grid_flags());
        }
        if let Some(t) = template.as_ref() {
            gw.set_area_rect(&t.get_area());
        }
        grid.act_like_a_listbox(3, 0, true);
        grid.set_gutters(0, 0, 0, 0);
        grid.clear_grid_flag(2);
        if let Some(t) = tg {
            for col in 0..3 {
                grid.set_column_width(col, 1, t.get_column_width(col, 1));
            }
        }
        grid.set_default_font_color_by_columns(self.make_fill_color(192, 192, 192), 1, 0, 1);
        set_grid_font(&*grid);
        read_script_data_into_grid(&*grid, text);
        self.child_add(&gw);
        true
    }

    /// Sets the caption to `Script View (<id> - <name>)` using the script ID and the first tab's sanitized name, or `Unknown` when there is no tab.
    pub fn setup_script_view_caption(&self) {
        let name = match self.infos.borrow().first() {
            None => "Unknown".to_owned(),
            Some(i) => sanitized(&i.name),
        };
        self.set_caption(&format!("Script View ({} - {})", self.rd(|s| s.script_id), name));
    }

    /// Deletes all folders, then adds one folder per tab, named after it, with its index.
    pub fn setup_script_view_tabs(&self) {
        let f = self.folders.borrow().clone();
        let Some(f) = f.as_ref().and_then(|f| as_folders(&**f)) else { return };
        f.delete_all_folders();
        let names: Vec<String> = self.infos.borrow().iter().map(|i| i.display_name.clone()).collect();
        for (i, n) in names.iter().enumerate() {
            f.add_folder(n, i.trunc::<u32>());
        }
    }

    /// For each tab name, appends that script's breakpoint entries for this thread's ID from the server to the list.
    pub fn get_breakpoint_entry_list(&self, out: &mut Vec<BreakpointEntry>) {
        let names: Vec<String> = self.infos.borrow().iter().map(|i| i.name.clone()).collect();
        let (Some(s), Some(tid)) = (self.server(), self.rd(|s| s.thread)) else { return };
        let mut tmp = Vec::new();
        for n in &names {
            s.get_breakpoint_entry_list(tid.cast_unsigned(), n, &mut tmp);
            out.append(&mut tmp);
        }
    }
}

/// If the line is above the visible rows, scrolls to 12 rows earlier (not below row 0). If it is below them, scrolls to 12 rows later (not past the last used row). Then makes the row's first cell visible unless it already is.
pub fn make_line_visible(grid: &dyn WinGridInterface, line: i32) {
    let mut used = framework::math::Rect::default();
    grid.get_cell_used_range(&mut used);
    let vis = grid.get_cell_visible_range();
    let mut row = line;
    if vis.top > row {
        row = (row - 12).max(0);
    }
    if row > vis.bottom {
        let r = row + 12;
        row = if used.bottom < r { used.bottom } else { r };
    }
    if !grid.is_cell_visible(0, row) {
        grid.make_cell_visible(0, row);
    }
}

/// Clears all cells. For each line, removes the last byte while a CR or LF remains anywhere in it, puts the text in column 2 when it is not empty, and puts the 1-based line number in column 0.
pub fn read_script_data_into_grid(grid: &dyn WinGridInterface, text: &[u8]) {
    grid.clear_all_cells();
    if text.is_empty() {
        return;
    }
    let mut it = TextLineIterator::new(text);
    let mut row = 0i32;
    while let Some(line) = it.next_line() {
        let mut l = line.to_vec();
        while !l.is_empty() && l.iter().any(|&c| c == b'\r' || c == b'\n') {
            l.pop();
        }
        if !l.is_empty() {
            set_cell(grid, 2, row, &l);
        }
        let n = format!("{}", (row + 1).cast_unsigned());
        set_cell(grid, 0, row, n.as_bytes());
        row += 1;
    }
}

/// Searches the main window's children and returns the first view whose script ID matches.
pub fn find_lua_script_view_window(id: i32) -> Option<WinRef> {
    let main = crate::services::wm()?.get_main_window()?;
    let mut found = None;
    main.enum_children(CLSID_GZWIN_LUA_SCRIPT_VIEW, &mut |_, _, child| match child.win_class() {
        Some(crate::win::WinClass::LuaScriptView(v)) if v.script_id() == id => {
            found = Some(child.clone());
            true
        }
        _ => false,
    });
    found
}

/// Shows or hides the view for the script. Hiding destroys the window. Showing reveals the existing window, or creates a new one from its UI script under the main window, then sends it a started message carrying the script ID.
pub fn show_lua_script_view(id: i32, show: bool) {
    let Some(wm) = crate::services::wm() else { return };
    let Some(main) = wm.get_main_window() else { return };
    let found = find_lua_script_view_window(id);
    if !show {
        if let Some(w) = found {
            wm.destroy_window(&w);
        }
        return;
    }
    if let Some(w) = found {
        w.show_window();
        return;
    }
    let Some(w) = create_window_from_script(VIEW_SCRIPT, Some(&main), VIEW_WIN_ID) else { return };
    if let Some(crate::win::WinClass::LuaScriptView(v)) = w.win_class() {
        v.do_message2(&message2(MSG_SCRIPT_STARTED, id.wrap::<u64>()));
    }
}

impl WinInterface for WinLuaScriptView {
    // Answers the message-target face and this class's ID. Otherwise it defers to the base window.
    // Neither has a typed face: the target is made per registration (`target2`), and the class has no port type for its ID.
    crate::win_interface_ids! { WinLuaScriptView {
        iid IID_IGZMESSAGETARGET2,
        iid CLSID_GZWIN_LUA_SCRIPT_VIEW,
        dyn crate::controls::r#gen::WinGenInterface,
    } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn crate::controls::r#gen::WinGenInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::LuaScriptView(self))
    }
    crate::impl_win_plumbing!(r#gen.win);
    fn do_message(&self, m: &mut Message) -> bool {
        self.do_message_impl(m)
    }
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    gen_forwards!();
}

impl WinGenInterface for WinLuaScriptView {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

// ---------------------------------------------------------------------------
// WinLuaScriptViewGeneral and its three classes
// ---------------------------------------------------------------------------

/// Which WinLuaScriptViewGeneral subclass an object is (its vtable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    CallStack,
    Variables,
    Breakpoints,
}

/// A general script view window: a general window, the script server, the view, the thread,
/// the grid, and the call level (variables). The three subclasses add only the call level.
pub struct WinLuaScriptViewGeneral {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<GeneralState>,
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): the window hands itself out
    /// (`this()`, its message target) from `&self` `WinInterface` methods.
    me: Weak<WinLuaScriptViewGeneral>,
    pub kind: ViewKind,
    pub r#gen: WinGen,
    server: RefCell<Option<Rc<dyn LuaScriptServerInterface>>>,
    view: RefCell<Weak<WinLuaScriptView>>,
    grid: RefCell<Option<WinRef>>,
}

/// Plain-data state of [`WinLuaScriptViewGeneral`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct GeneralState {
    thread: Option<i32>,
    call_level: i32,
}

impl GeneralState {
    fn new() -> Self {
        Self { thread: None, call_level: 0 }
    }
}

impl WinLuaScriptViewGeneral {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&GeneralState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut GeneralState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

/// The concrete [`WinLuaScriptViewGeneral`] behind a window, when the window is one.
pub fn view_general_of(w: &WinRef) -> Option<&WinLuaScriptViewGeneral> {
    crate::win_class_as!(&**w, LuaScriptViewGeneral)
}

impl WinLuaScriptViewGeneral {
    /// Allocates a view of the given kind on top of a base window, with its message-target and state fields zeroed. For variables, the current call level is zeroed too.
    pub fn new(kind: ViewKind) -> Rc<WinLuaScriptViewGeneral> {
        let rc = Rc::new_cyclic(|me| WinLuaScriptViewGeneral {
            me: me.clone(),
            kind,
            r#gen: WinGen::new_data(),
            server: RefCell::new(None),
            view: RefCell::new(Weak::new()),
            st: RefCell::new(GeneralState::new()),
            grid: RefCell::new(None),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc
    }

    pub fn grid(&self) -> Option<WinRef> {
        self.grid.borrow().clone()
    }
    pub fn call_level(&self) -> i32 {
        self.rd(|s| s.call_level)
    }
    pub fn thread_id(&self) -> Option<i32> {
        self.rd(|s| s.thread)
    }
    fn view(&self) -> Option<Rc<WinLuaScriptView>> {
        self.view.borrow().upgrade()
    }
    fn with_thread(&self, f: &mut dyn FnMut(&Thread)) -> bool {
        let s = self.server.borrow().clone();
        match (s, self.rd(|s| s.thread)) {
            (Some(s), Some(t)) => s.with_thread(t, f),
            _ => false,
        }
    }

    /// Initialises once: stores the server, sets the shared flags, initialises the base window, then posts `PostInit` to itself.
    fn init_impl(&self) -> bool {
        if self.get_flag(crate::flags::INITIALIZED) {
            return true;
        }
        *self.server.borrow_mut() = script_server();
        gen_init(self);
        if let Some(me) = self.me.upgrade() {
            let w: WinRef = me;
            post_to_self(&w, MSG_POST_INIT);
        }
        true
    }

    /// When initialised, releases the server and three other held references, then shuts down the base window.
    fn shutdown_impl(&self) -> bool {
        if self.get_flag(crate::flags::INITIALIZED) {
            let s = self.server.borrow_mut().take();
            drop(s);
            *self.view.borrow_mut() = Weak::new();
            self.upd_with(None, |s, v| s.thread = v);
            let g = self.grid.borrow_mut().take();
            drop(g);
        }
        r#gen::base::shutdown(self)
    }

    pub fn setup(&self, view: Weak<WinLuaScriptView>, thread: Option<i32>) {
        *self.view.borrow_mut() = view;
        self.upd_with(thread, |s, v| s.thread = v);
    }

    /// `PostInit` runs once. The general view does nothing. The call stack grid acts as a one-column listbox, the variables grid as a four-column listbox with selection rules and the headings "Name" (140), "Class" (80), "Type" (90) and "Value" (1000), and the breakpoints grid as a three-column listbox. Each grid clears flag 2, gets the font, and refreshes its view.
    pub fn post_init(&self) {
        if self.grid.borrow().is_some() {
            return;
        }
        let iid = crate::controls::grid::IID_IGZWINGRID;
        let g = match self.kind {
            ViewKind::CallStack => self.get_child_as(CALL_STACK_GRID_ID, iid),
            ViewKind::Variables => self.get_child_as(VARIABLES_GRID_ID, iid),
            ViewKind::Breakpoints => self.get_child_as(BREAKPOINTS_GRID_ID, iid),
        };
        *self.grid.borrow_mut() = g.clone();
        // The original does not test the child.
        if let Some(grid) = grid_of(g.as_ref()) {
            match self.kind {
                ViewKind::CallStack => {
                    grid.act_like_a_listbox(1, 0, true);
                    grid.clear_grid_flag(2);
                }
                ViewKind::Variables => {
                    grid.act_like_a_listbox(4, 0, true);
                    grid.clear_grid_flag(2);
                    grid.set_selection_rules(1, 0);
                    grid.set_column_heading(0, "Name");
                    grid.set_column_width(0, 1, 140);
                    grid.set_column_heading(1, "Class");
                    grid.set_column_width(1, 1, 80);
                    grid.set_column_heading(2, "Type");
                    grid.set_column_width(2, 1, 90);
                    grid.set_column_heading(3, "Value");
                    grid.set_column_width(3, 1, 1000);
                }
                ViewKind::Breakpoints => {
                    grid.act_like_a_listbox(3, 0, true);
                    grid.clear_grid_flag(2);
                }
            }
            set_grid_font(&*grid);
        }
        self.refresh_view();
    }

    /// Refreshes the view of this kind: call stack, variables or breakpoints.
    pub fn refresh_view(&self) {
        match self.kind {
            ViewKind::CallStack => self.refresh_call_stack(),
            ViewKind::Variables => self.refresh_variables(),
            ViewKind::Breakpoints => self.refresh_breakpoints(),
        }
    }

    /// Rebuilds one row per call level without clearing first: `[<source>, line <n>] <name>()`, or `[<source>] <name>()` for a negative line, using the sanitized source.
    /// The current call level of the view (0 when there is no view) is highlighted in blue (0, 136, 255), and the others are white.
    /// The `<internal>` check compares the output string before it is filled, so that branch never runs.
    fn refresh_call_stack(&self) {
        let gw = self.grid();
        let Some(grid) = grid_of(gw.as_ref()) else { return };
        let mut list: Vec<CallStackEntry> = Vec::new();
        let mut ok = false;
        self.with_thread(&mut |t| ok = debug_info::get_call_stack_entry_list(t, &mut list));
        if !ok {
            return;
        }
        let level = self.view().map_or(0, |v| v.call_level());
        for (row, e) in list.iter().enumerate() {
            let row = row.trunc::<i32>();
            let script = sanitized(&e.source);
            let out = String::new();
            let text = if e.current_line < 0 || (out.len() == 10 && out == "<internal>") {
                format!("[{}] {}()", script, e.name)
            } else {
                format!("[{}, line {}] {}()", script, e.current_line, e.name)
            };
            set_cell(&*grid, 0, row, text.as_bytes());
            if level == row {
                grid.set_cell_colors(0, level, 1, self.make_fill_color(0, 136, 255));
            } else {
                grid.set_cell_colors(0, row, 1, self.make_fill_color(255, 255, 255));
            }
        }
    }

    /// Clears all cells, then lists the variables of the current call level (all classes, with values): name, class, type and value string.
    fn refresh_variables(&self) {
        let gw = self.grid();
        let Some(grid) = grid_of(gw.as_ref()) else { return };
        grid.clear_all_cells();
        let mut list: Vec<VariableData> = Vec::new();
        let level = self.rd(|s| s.call_level);
        self.with_thread(&mut |t| {
            debug_info::get_variable_data_list(t, level.cast_unsigned(), 255, &mut list, true);
        });
        for (row, d) in list.iter().enumerate() {
            let row = row.trunc::<i32>();
            set_cell(&*grid, 0, row, d.name.as_bytes());
            set_cell(&*grid, 1, row, debug_info::variable_class_to_string(d.class).as_bytes());
            set_cell(&*grid, 2, row, debug_info::lua_type_to_string(d.lua_type).as_bytes());
            set_cell(&*grid, 3, row, d.value.get_val_string().1.as_bytes());
        }
    }

    /// Clears all cells, then lists the view's breakpoints: `B` or `b`, `<sanitized name>, line <line + 1>`, and the condition or `(no condition)`.
    fn refresh_breakpoints(&self) {
        let gw = self.grid();
        let Some(grid) = grid_of(gw.as_ref()) else { return };
        grid.clear_all_cells();
        let mut list = Vec::new();
        if let Some(v) = self.view() {
            v.get_breakpoint_entry_list(&mut list);
        }
        for (row, b) in list.iter().enumerate() {
            let row = row.trunc::<i32>();
            set_cell(&*grid, 0, row, if b.enabled { b"B" } else { b"b" });
            let text = format!("{}, line {}", sanitized(&b.script_name), b.line + 1);
            set_cell(&*grid, 1, row, text.as_bytes());
            if b.condition.is_empty() {
                grid.set_cell_text_value(2, row, Some(b"(no condition)"), u32::MAX, 1, false);
            } else {
                set_cell(&*grid, 2, row, b.condition.as_bytes());
            }
        }
    }

    /// Stores the call level, and refreshes the view when asked. The other two view kinds use the base slot, which ignores the level.
    pub fn set_current_call_level(&self, level: i32, refresh: bool) {
        if self.kind != ViewKind::Variables {
            return;
        }
        self.upd_with(level, |s, v| s.call_level = v);
        if refresh {
            self.refresh_view();
        }
    }

    /// Requests close. The general view does nothing. The call stack, variables and breakpoints views forward the request to their view's `View...(false)`.
    pub fn do_request_close(&self) {
        let Some(v) = self.view() else { return };
        match self.kind {
            ViewKind::CallStack => v.view_call_stack(false),
            ViewKind::Variables => v.view_variables(false),
            ViewKind::Breakpoints => v.view_breakpoints(false),
        }
    }

    /// Call stack: a double-clicked level moves the view to that level, then refreshes.
    /// Variables: swallows double clicks. Breakpoints: swallows clicks and double clicks.
    /// General: `PostInit` runs on its post. A type-3 close button requests close, other type-3 messages return true, and the rest go to the base window's handler.
    fn do_message_impl(&self, m: &mut Message) -> bool {
        match self.kind {
            ViewKind::CallStack if m.msg_type == GRID_DOUBLE_CLICK => {
                let same = self.grid().is_some_and(|g| g.win().handle() == m.p1);
                let Some(hit) = hit_of(m) else { return true };
                if !same || hit.area != HIT_CELL {
                    return true;
                }
                if let Some(v) = self.view() {
                    v.set_view_by_call_level(hit.row);
                }
                self.refresh_view();
                return true;
            }
            ViewKind::Variables if m.msg_type == GRID_DOUBLE_CLICK => return true,
            ViewKind::Breakpoints if m.msg_type == GRID_CLICK || m.msg_type == GRID_DOUBLE_CLICK => return true,
            _ => {}
        }
        if m.msg_type == MSG_POST_INIT {
            self.post_init();
            return true;
        }
        if m.msg_type != MSG_COMMAND {
            return r#gen::base::do_message(self, m);
        }
        if m.p1 == NOTIFY_ACTIVATED && m.p2 == BTN_CLOSE {
            self.do_request_close();
        }
        true
    }
}

impl WinInterface for WinLuaScriptViewGeneral {
    // Answers this class's own ID, which has no port type. Otherwise it defers to the base window.
    crate::win_interface_ids! { WinLuaScriptViewGeneral {
        iid IID_GZWIN_LUA_SCRIPT_VIEW_GENERAL,
        dyn crate::controls::r#gen::WinGenInterface,
    } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn crate::controls::r#gen::WinGenInterface>> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::LuaScriptViewGeneral(self))
    }
    crate::impl_win_plumbing!(r#gen.win);
    fn do_message(&self, m: &mut Message) -> bool {
        self.do_message_impl(m)
    }
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    gen_forwards!();
}

impl WinGenInterface for WinLuaScriptViewGeneral {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

/// The five `COM_Create` functions as `WinRef`s (the director wraps them).
pub fn create_window(clsid: u32) -> Option<WinRef> {
    Some(match clsid {
        CLSID_GZWIN_LUA_SCRIPT_CONSOLE => WinLuaScriptConsole::new() as WinRef,
        CLSID_GZWIN_LUA_SCRIPT_VIEW => WinLuaScriptView::new() as WinRef,
        CLSID_GZWIN_LUA_SCRIPT_VIEW_CALL_STACK => WinLuaScriptViewGeneral::new(ViewKind::CallStack) as WinRef,
        CLSID_GZWIN_LUA_SCRIPT_VIEW_VARIABLES => WinLuaScriptViewGeneral::new(ViewKind::Variables) as WinRef,
        CLSID_GZWIN_LUA_SCRIPT_VIEW_BREAKPOINTS => WinLuaScriptViewGeneral::new(ViewKind::Breakpoints) as WinRef,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_notification_target {
    //! Init and Shutdown add and remove the window's own message-target face as a notification target.
    use super::*;

    /// Keeps the targets, removing by identity as `Message2Server` does (framework `Rc::ptr_eq`).
    #[derive(Default)]
    struct Ms2 {
        targets: RefCell<Vec<(TargetRef, u32)>>,
    }
    impl MessageServer2Interface for Ms2 {
        fn message_send(&self, _: &MessageRef) -> bool {
            true
        }
        fn message_post(&self, _: &MessageRef, _: bool) -> bool {
            true
        }
        fn add_notification(&self, t: &TargetRef, ty: u32) -> bool {
            self.targets.borrow_mut().push((t.clone(), ty));
            true
        }
        fn remove_notification(&self, t: &TargetRef, ty: u32) -> bool {
            let mut v = self.targets.borrow_mut();
            let Some(i) = v.iter().position(|(x, y)| Rc::ptr_eq(x, t) && *y == ty) else { return false };
            v.remove(i);
            true
        }
        fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
            true
        }
        fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
            true
        }
        fn on_tick(&self, _: u32) -> bool {
            true
        }
        fn get_message_queue_size(&self) -> u32 {
            0
        }
        fn set_always_clear_queue_on_tick(&self, _: bool) {}
    }

    struct Host(Rc<Ms2>);
    impl LuaScriptHost for Host {
        fn script_server(&self) -> Option<Rc<dyn LuaScriptServerInterface>> {
            None
        }
        fn message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>> {
            Some(self.0.clone())
        }
        fn create_window_from_script(&self, _: u32, _: Option<&WinRef>, _: u32) -> Option<WinRef> {
            None
        }
        fn data_dir(&self) -> String {
            String::new()
        }
    }

    /// Behaviour: after `Shutdown` the message server no longer holds the window's target.
    /// Why: `target2` built a fresh `Rc` per call, so `RemoveNotification` never matched the target
    /// `Init` added and a dead console/view stayed subscribed (zombie listener) to the script messages.
    #[test]
    fn shutdown_removes_what_init_added() {
        let (_wm, _gs) = crate::testing::setup(800, 600);
        let ms = Rc::new(Ms2::default());
        set_host(Some(Rc::new(Host(ms.clone()))));
        let console = WinLuaScriptConsole::new();
        assert!(console.init());
        assert_eq!(ms.targets.borrow().len(), 3, "started, ended, paused");
        assert!(console.shutdown());
        assert_eq!(ms.targets.borrow().len(), 0, "the console's three notifications removed");
        let view = WinLuaScriptView::new();
        assert!(view.init());
        assert_eq!(ms.targets.borrow().len(), 3, "ended, paused, breakpoint changed");
        assert!(view.shutdown());
        assert_eq!(ms.targets.borrow().len(), 0, "the view's three notifications removed");
        set_host(None);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn states_are_send_sync() {
        assert_send_sync::<ViewState>();
        assert_send_sync::<GeneralState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let v = ViewState::new();
        assert_eq!(v.script_id, -1);
        assert_eq!(v.thread, None);
        assert_eq!((v.pause_count, v.resume_count), (0, -1));
        assert!(v.follow);
        assert!(!v.step_pending);
        assert_eq!(v.call_level, 0);
        let g = GeneralState::new();
        assert_eq!((g.thread, g.call_level), (None, 0));
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let cell = RefCell::new(ViewState::new());
        let next = cell.borrow().pause_count + 1;
        cell.borrow_mut().pause_count = next;
        cell.borrow_mut().thread = Some(4);
        assert_eq!(cell.borrow().pause_count, 1);
        assert_eq!(cell.borrow().thread, Some(4));
    }
}
