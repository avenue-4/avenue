//! The `sc4test` Lua table: the port-only checks of the Lua scenarios (`scenarios/README.md`, "The `sc4test` contract"; `scenarios/lua/prelude.lua` reads it through `port(...)`).
//! The game has no such table. Scenarios guard every use with `if sc4test then`, so the same file runs in both builds.
//! The table is added to the script server's Lua state (the state `-LuaScript:` scripts run in) only when the test kernel calls [`install`]. A normal game run never calls it.
//! Entries (all are plain C functions on that state; a Rust panic inside one is caught and returned as `nil, "panic: <msg>"`, because unwinding through Lua's C frames aborts):
//! - `funds()` -> number: the total funds of the current city's budget simulator, or nil.
//! - `dump([path])` -> ok, numbered path: writes the K4 state dump (`avenue::city_dump`, block number = call number) to the next numbered file `dump-NNN.txt` in the dump directory and, when given, also to `path`, so the two traces agree.
//! - `invariants()` -> bool, msg: the open city's consistency checks (`crate::invariants`).
//! - `city_file()` -> string: the open city's save file path.
//! - `save_records_diff(before, after)` -> nil, or one line naming what differs: two save files of the same city compared as object graphs, without the bytes that change with every process (object addresses, the references and stream order they set, CRCs checked on their own; `crate::save_records::reload_diff`); `nil, why` when a file cannot be read; with `SC4TEST_SAVE_DIFF_DIR` set, both saves and the full list are kept there.
//! - `save_reload_same()` -> bool, msg: pauses, dumps, saves the city to its own file, quits the city, loads it back under the same name, dumps again; the two dumps must be equal.
//! - `cell(x, z)` -> kind, detail: from the dump's `cell` record: `"network"` (detail: the first network type name), `"zone"` (zone id), `"building"` (occupant count) or `"empty"`.
//! - `tool()` -> class name of the 3D view's current input control, or nil when there is none.
//! - `lot_ids()` -> { id, ... }: the lot configuration ids the lot configuration manager loads.
//! - `sc4test.not_ported` (a call with no arguments) -> number: entries in `avenue::not_ported::reported()`.
//! - The UI crawler's entries (`ui_tree`, `ui_find`, `click`, `drag`, `key`, `map_click`, `map_drag`, `map_center`, `mouse`, `input_pending`, and the robot's `catalog`, `click_item`, `scroll_item`, `map_point`, `altitude`, `click_at`, `text`): see `crate::ui`.
//! - `shot(name)` -> true, file name: the screen after this frame is drawn goes to `shot-<name>.png` in the dump directory (name sanitized to `[A-Za-z0-9_-]`); the screen is read back at the next buffer swap, the same point of the frame. `tools/sc4golden.py` compares the two PNGs.
//! - Finance (the game has no command for them; they call the simulators' entry points directly, as the budget and ordinance windows do):
//!   `tax(i)` -> rate, `set_tax(i, rate)`, `deposit(n)` -> bool, `bond(n)` -> ok, borrowed, `set_funding(dept, fraction)` -> bool, `ordinance(id)` -> available, on, `set_ordinance(id, on)` -> bool.
//! - The parity cases' probes and switches (`automata_running`, `trace_steps`, `trace_steps_check`, `agents`, and the runner harness's neighbour probes `tie_neighbors`, `tie_deals_accept`, `tie_create_connection`): see `crate::parity`.
//! - The whole-run traces compared with the original's recordings (`sim_trace`, `sim_trace_check`): see `crate::sim_trace`.
//! - `platform_mode()` -> `"mac"` or `"win32"`: the release this run behaves like (`framework::platform_mode`; Win32 parity with the runner's `--win32-parity` or `AVENUE_WIN32_PARITY=1`). A deterministic run gives the same results in both.
//! - `binary` = `"port"` (the reference build sets `"original"`).
//!   Without a city, `funds`, `dump` and `cell` answer `nil, "no city"`.
//!   [`install`] also replaces `os.exit` (see [`take_exit`]): a scenario would otherwise end its own process, which here would end the worker that runs every case. [`install_trace`] adds the step trace of `crate::trace` (the differential loop, `tools/sc4diff.py`).

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_int};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use avenue::city_dump::{DumpOptions, check_same, dump_current_city, parse_dump};
use framework::cast::*;
use lua50_sys::*;

use crate::{Kernel, NETWORK_NAMES};

thread_local! {
    /// The kernel the entries that run frames use (set by [`install`]; the worker's kernel lives
    /// until the process exits).
    static KERNEL: Cell<*const Kernel> = const { Cell::new(std::ptr::null()) };
    /// The code of the last `os.exit` a script called, until [`take_exit`].
    static EXIT: Cell<Option<i32>> = const { Cell::new(None) };
    /// Where `dump()` without a path writes, and its counter.
    static DUMP_DIR: RefCell<PathBuf> = RefCell::new(std::env::temp_dir().join("av-test-dumps"));
    static DUMP_N: Cell<u32> = const { Cell::new(0) };
    /// The PNG `shot()` asked for, written after the frame (see [`take_pending_shots`]).
    static SHOT: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

/// The script server's Lua main state (the `LuaScriptServer` main Lua state), or None.
pub fn script_server() -> Option<Rc<RefCell<script::lua::LuaScriptServer>>> {
    av_iface::prelude::ctx().try_lua_script_server()
}

/// Registers `sc4test` (and the `os.exit` replacement) in the script server's Lua state; the
/// entries that run frames use `k`. `k` must outlive every script run afterwards.
pub fn install(k: &Kernel, dump_dir: &Path) -> Result<(), String> {
    let server = script_server().ok_or("no cGZLuaScriptServer (0x4bd10133)")?;
    let s = server.try_borrow().map_err(|_| "the script server is busy".to_string())?;
    let lua = s.lua().ok_or("the script server has no Lua state (its Init failed)")?;
    KERNEL.with(|c| c.set(std::ptr::from_ref::<Kernel>(k)));
    DUMP_DIR.with(|d| *d.borrow_mut() = dump_dir.to_path_buf());
    crate::trace::set_frame_source(Some(kernel_frame));
    // SAFETY: the main state of an open interpreter, not running (between frames).
    unsafe { lift_sandbox_for_driver(lua.main_thread().context()) };
    // SAFETY: the main state of an open interpreter, not running (between frames).
    unsafe { install_into(lua.main_thread().context()) };
    Ok(())
}

/// Gives the scenario driver's own Lua state (the script server's) back `io`, `os`, `debug`, `dofile` and `loadfile`, which
/// scenarios need to load the prelude and read files. Every other Lua state in the process (`SCLua`, the automata's) keeps
/// the plugin sandbox, and `AVENUE_LUA_IO` is never set, so binary chunks stay refused.
///
/// # Safety
/// `l` is the main state of an open interpreter, not running.
unsafe fn lift_sandbox_for_driver(l: *mut lua_State) {
    // SAFETY: the caller's contract; the library openers only register globals on `l`.
    unsafe {
        luaopen_base(l);
        luaopen_io(l);
        luaopen_debug(l);
        lua_settop(l, 0);
    }
}

/// The game window's install (crates/av-test/src/bin/sc4game.rs): the same table without a
/// kernel. `save_reload_same` needs the kernel's frames and is left out (nil: its checks are
/// no-ops), `draws` answers nil on the wgpu driver.
pub fn install_window(dump_dir: &Path) -> Result<(), String> {
    let server = script_server().ok_or("no cGZLuaScriptServer (0x4bd10133)")?;
    let s = server.try_borrow().map_err(|_| "the script server is busy".to_string())?;
    let lua = s.lua().ok_or("the script server has no Lua state (its Init failed)")?;
    DUMP_DIR.with(|d| *d.borrow_mut() = dump_dir.to_path_buf());
    let l = lua.main_thread().context();
    // SAFETY: the main state of an open interpreter, not running (after sInit, before a tick).
    unsafe { lift_sandbox_for_driver(l) };
    // SAFETY: the main state of an open interpreter, not running (after sInit, before a tick).
    unsafe { install_into(l) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    let top = unsafe { lua_gettop(l) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_pushstring(l, c"sc4test".as_ptr()) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_gettable(l, LUA_GLOBALSINDEX) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_pushstring(l, c"save_reload_same".as_ptr()) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_pushnil(l) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_settable(l, -3) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_pushstring(l, c"window".as_ptr()) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_pushboolean(l, 1) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_settable(l, -3) };
    // SAFETY: `l` is the main state of an open interpreter, not running.
    unsafe { lua_settop(l, top) };
    Ok(())
}

fn kernel_frame() -> u64 {
    let kp = KERNEL.with(std::cell::Cell::get);
    // SAFETY: install's contract: the kernel outlives the scripts.
    if kp.is_null() { 0 } else { unsafe { (*kp).frame_count() } }
}

/// Wraps `sc4app` and `sc4test` for the step trace (`crate::trace::install_into`), after
/// [`install`]. Idempotent; the closures pass through while no trace is open.
pub fn install_trace() -> Result<usize, String> {
    let server = script_server().ok_or("no cGZLuaScriptServer (0x4bd10133)")?;
    let s = server.try_borrow().map_err(|_| "the script server is busy".to_string())?;
    let lua = s.lua().ok_or("the script server has no Lua state (its Init failed)")?;
    // SAFETY: as in install.
    Ok(unsafe { crate::trace::install_into(lua.main_thread().context()) })
}

/// Where `dump()` writes its numbered files from now on, numbering again from 1 (one traced run:
/// the dylib numbers per process, which is one scenario run).
/// Where `dump()` and `shot()` write (the traced item's directory under sc4diff/sc4golden).
pub fn dump_dir() -> PathBuf {
    DUMP_DIR.with(|d| d.borrow().clone())
}

pub fn set_dump_dir(dir: &Path) {
    DUMP_DIR.with(|d| *d.borrow_mut() = dir.to_path_buf());
    DUMP_N.with(|c| c.set(0));
}

/// The `os.exit` code a script asked for since the last call (the worker then kills the script).
pub fn take_exit() -> Option<i32> {
    EXIT.with(std::cell::Cell::take)
}

type Entry = (&'static CStr, unsafe extern "C" fn(*mut lua_State) -> c_int);

const ENTRIES: [Entry; 72] = [
    (c"funds", l_funds),
    (c"dump", l_dump),
    (c"save_reload_same", l_save_reload_same),
    (c"invariants", l_invariants),
    (c"city_file", l_city_file),
    (c"save_records_diff", l_save_records_diff),
    (c"cell", l_cell),
    (c"tool", l_tool),
    (c"lot_ids", l_lot_ids),
    (c"not_ported", l_not_ported),
    (c"power", l_power),
    (c"shot", l_shot),
    // The player's budget and ordinance controls (scenarios/lua/play.lua finance steps).
    (c"tax", l_tax),
    (c"set_tax", l_set_tax),
    (c"deposit", l_deposit),
    (c"bond", l_bond),
    (c"set_funding", l_set_funding),
    (c"ordinance", l_ordinance),
    (c"set_ordinance", l_set_ordinance),
    // The UI crawler (crate::ui, .tasks/drafts/ui-crawler.md).
    (c"ui_tree", crate::ui::l_ui_tree),
    (c"ui_find", crate::ui::l_ui_find),
    (c"click", crate::ui::l_click),
    (c"drag", crate::ui::l_drag),
    (c"key", crate::ui::l_key),
    (c"map_click", crate::ui::l_map_click),
    (c"map_drag", crate::ui::l_map_drag),
    (c"map_center", crate::ui::l_map_center),
    (c"mouse", crate::ui::l_mouse),
    (c"input_pending", crate::ui::l_input_pending),
    (c"catalog", crate::ui::l_catalog),
    (c"click_item", crate::ui::l_click_item),
    (c"map_point", crate::ui::l_map_point),
    (c"scroll_item", crate::ui::l_scroll_item),
    (c"altitude", crate::ui::l_altitude),
    (c"click_at", crate::ui::l_click_at),
    (c"text", crate::ui::l_text),
    // The deterministic schedule (B0273).
    (c"clock_reads", l_clock_reads),
    // The mayor robot's sensors and soak invariants (crate::mayor, scenarios/lua/mayor.lua).
    (c"grid", crate::mayor::l_grid),
    (c"grid_stat", crate::mayor::l_grid_stat),
    (c"draws", crate::mayor::l_draws),
    (c"rss", crate::mayor::l_rss),
    (c"wall", crate::mayor::l_wall),
    (c"disaster", crate::mayor::l_disaster),
    (c"plant", crate::mayor::l_plant),
    (c"automata", crate::mayor::l_automata),
    (c"csi", crate::mayor::l_csi),
    // The differential robot's probes, answered by the original's dylib too (crate::robot).
    (c"invoke_disaster", crate::robot::l_invoke_disaster),
    (c"effects", crate::robot::l_effects),
    (c"disaster_state", crate::robot::l_disaster_state),
    (c"anim", crate::robot::l_anim),
    // The differential recordings' probes (S3), answered by the original's dylib too.
    (c"net_cells", crate::robot::l_net_cells),
    (c"checkpoint", crate::robot::l_checkpoint),
    // The mayor robot's brain (crate::mayor::plan through crate::mayor::bind).
    (c"mayor_begin", crate::mayor::bind::l_mayor_begin),
    (c"mayor_plan", crate::mayor::bind::l_mayor_plan),
    (c"mayor_done", crate::mayor::bind::l_mayor_done),
    (c"mayor_map", crate::mayor::bind::l_mayor_map),
    (c"mayor_metrics", crate::mayor::bind::l_mayor_metrics),
    (c"mayor_site", crate::mayor::bind::l_mayor_site),
    (c"mayor_districts", crate::mayor::bind::l_mayor_districts),
    (c"mayor_notes", crate::mayor::bind::l_mayor_notes),
    (c"mayor_conns", crate::mayor::bind::l_mayor_conns),
    // The parity cases' probes and switches (crate::parity); the tie_ ones are answered by the original's harness too.
    (c"automata_running", crate::parity::l_automata_running),
    (c"trace_steps", crate::parity::l_trace_steps),
    (c"trace_steps_check", crate::parity::l_trace_steps_check),
    (c"agents", crate::parity::l_agents),
    (c"tie_neighbors", crate::parity::l_tie_neighbors),
    (c"tie_deals_accept", crate::parity::l_tie_deals_accept),
    (c"tie_create_connection", crate::parity::l_tie_create_connection),
    // The whole-run traces of the growth and residential passes (crate::sim_trace), port only.
    (c"sim_trace", crate::sim_trace::l_sim_trace),
    (c"sim_trace_check", crate::sim_trace::l_sim_trace_check),
    // The release this run behaves like (framework::platform_mode), port only.
    (c"platform_mode", l_platform_mode),
    // The transport map's buffer hash under a palette setup (crate::transport_map).
    (c"transport_map", crate::transport_map::l_transport_map),
];

/// Sets the global `sc4test` and `os.exit` on the state `l` (balanced stack).
///
/// # Safety
/// `l` is a valid Lua 5.0 state with the base library.
pub unsafe fn install_into(l: *mut lua_State) {
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    let top = unsafe { lua_gettop(l) };
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_pushstring(l, c"sc4test".as_ptr()) };
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_newtable(l) };
    for (name, f) in ENTRIES {
        // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
        unsafe { lua_pushstring(l, name.as_ptr()) };
        // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
        unsafe { lua_pushcclosure(l, f, 0) };
        // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
        unsafe { lua_settable(l, -3) };
    }
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_pushstring(l, c"binary".as_ptr()) };
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_pushstring(l, c"port".as_ptr()) };
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_settable(l, -3) };
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_settable(l, LUA_GLOBALSINDEX) };
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_pushstring(l, c"os".as_ptr()) };
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_gettable(l, LUA_GLOBALSINDEX) };
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    if unsafe { lua_type(l, -1) } == LUA_TTABLE {
        // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
        unsafe { lua_pushstring(l, c"exit".as_ptr()) };
        // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
        unsafe { lua_pushcclosure(l, l_os_exit, 0) };
        // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
        unsafe { lua_settable(l, -3) };
    }
    // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
    unsafe { lua_settop(l, top) };
}

// ---------------------------------------------------------------------------------------------
// Values the entries return.

pub(crate) enum Ret {
    Nil,
    Num(f64),
    Bool(bool),
    Str(String),
    Nums(Vec<f64>),
    /// An array of values (the mayor robot's action lists).
    List(Vec<Ret>),
    /// A table with string keys, in this order.
    Map(Vec<(String, Ret)>),
}

unsafe fn push(l: *mut lua_State, r: &Ret) {
    match r {
        Ret::Nil => {
            // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
            unsafe { lua_pushnil(l) }
        }
        Ret::Num(n) => {
            // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
            unsafe { lua_pushnumber(l, *n) }
        }
        Ret::Bool(b) => {
            // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
            unsafe { lua_pushboolean(l, c_int::from(*b)) }
        }
        Ret::Str(s) => {
            // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
            unsafe { lua_pushlstring(l, s.as_ptr().cast(), s.len()) }
        }
        Ret::Nums(v) => {
            // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
            unsafe { lua_newtable(l) };
            for (i, n) in v.iter().enumerate() {
                // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
                unsafe { lua_pushnumber(l, *n) };
                // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
                unsafe { lua_rawseti(l, -2, i.trunc::<c_int>() + 1) };
            }
        }
        Ret::List(v) => {
            // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
            unsafe { lua_newtable(l) };
            for (i, r) in v.iter().enumerate() {
                // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
                unsafe { push(l, r) };
                // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
                unsafe { lua_rawseti(l, -2, i.trunc::<c_int>() + 1) };
            }
        }
        Ret::Map(v) => {
            // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
            unsafe { lua_newtable(l) };
            for (k, r) in v {
                // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
                unsafe { lua_pushlstring(l, k.as_ptr().cast(), k.len()) };
                // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
                unsafe { push(l, r) };
                // SAFETY: `l` is a valid Lua 5.0 state, per this function's contract.
                unsafe { lua_settable(l, -3) };
            }
        }
    }
}

/// Runs `f` with a panic guard and pushes what it returned.
pub(crate) unsafe fn guarded(l: *mut lua_State, f: impl FnOnce() -> Vec<Ret>) -> c_int {
    let rets = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(p) => {
            let msg = p
                .downcast_ref::<&str>()
                .map(std::string::ToString::to_string)
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            vec![Ret::Nil, Ret::Str(format!("panic: {msg}"))]
        }
    };
    for r in &rets {
        // SAFETY: `l` is the live Lua state the entry was called with.
        unsafe { push(l, r) };
    }
    rets.len().trunc::<c_int>()
}

pub(crate) unsafe fn arg_num(l: *mut lua_State, i: c_int) -> Option<f64> {
    // SAFETY: `l` is a valid Lua state, per this function's contract.
    let is_number = unsafe { lua_type(l, i) } == LUA_TNUMBER;
    // SAFETY: as above; the index holds a number.
    is_number.then(|| unsafe { lua_tonumber(l, i) })
}

pub(crate) unsafe fn arg_str(l: *mut lua_State, i: c_int) -> Option<String> {
    // SAFETY: `l` is a valid Lua state, per this function's contract.
    if unsafe { lua_type(l, i) } != LUA_TSTRING {
        return None;
    }
    // SAFETY: the index holds a string, so the state returns its bytes.
    let p = unsafe { lua_tostring(l, i) };
    // SAFETY: as above.
    let n = unsafe { lua_strlen(l, i) };
    // SAFETY: `p` points at `n` bytes owned by the Lua string, alive while it stays on the stack.
    let bytes = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) };
    Some(String::from_utf8_lossy(bytes).into_owned())
}

pub(crate) fn nil_msg(m: impl Into<String>) -> Vec<Ret> {
    vec![Ret::Nil, Ret::Str(m.into())]
}

// ---------------------------------------------------------------------------------------------
// The entries.

unsafe extern "C" fn l_funds(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, || {
            let funds = ctx().try_city().and_then(|c| c.get_budget_simulator()).map(|b| b.get_total_funds());
            match funds {
                Some(f) => vec![Ret::Num(f.to_f64_lossy())],
                None => nil_msg("no city"),
            }
        })
    }
}

/// `sc4test.clock_reads()`: the virtual clock reads made inside city loads and sim steps so far
/// (`framework::clock::step_reads`, the e2e dylib's `g_reads` that `SC4E2E_TRACE` logs, av_e2e.c
/// `trace_step`). nil on the real clock.
unsafe extern "C" fn l_clock_reads(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, || {
            if !framework::clock::is_virtual() {
                return nil_msg("real clock");
            }
            vec![Ret::Num(framework::clock::step_reads().to_f64_lossy())]
        })
    }
}

/// The next dump: its number (from 1) and numbered path `dump-NNN.txt` in the dump directory.
fn next_dump() -> (u32, PathBuf) {
    let n = DUMP_N.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    (n, DUMP_DIR.with(|d| d.borrow().join(format!("dump-{n:03}.txt"))))
}

/// `sc4e2e_scenario.c` `sc4test_dump`: block `n` to the numbered file and to `path` when given;
/// `ok` is false when a file could not be written.
unsafe extern "C" fn l_dump(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let arg = unsafe { arg_str(l, 1) };
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            if ctx().try_city().is_none() {
                return nil_msg("no city");
            }
            match write_dump(arg.map(PathBuf::from)) {
                Some((ok, numbered)) => vec![Ret::Bool(ok), Ret::Str(numbered.display().to_string())],
                None => nil_msg("no city"),
            }
        })
    }
}

/// One numbered dump block (and `extra` too when given), with the `gridrow` records
/// (`city_dump::set_gridrows`, as the dylib's `dump_block`). (all files written, numbered path);
/// None without a city. Shared by `dump` and `checkpoint`.
pub(crate) fn write_dump(extra: Option<PathBuf>) -> Option<(bool, PathBuf)> {
    let (n, numbered) = next_dump();
    avenue::city_dump::set_gridrows(true);
    let text = dump_current_city(n.cast_signed(), DumpOptions::default());
    avenue::city_dump::set_gridrows(false);
    let text = text?;
    let mut ok = true;
    for p in std::iter::once(numbered.clone()).chain(extra) {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        ok &= std::fs::write(&p, &text).is_ok();
    }
    Some((ok, numbered))
}

/// `shot-<name>.png`, with every byte of `name` outside `[A-Za-z0-9_-]` turned into `_` (the
/// dylib's `shot_file`, `sc4e2e_scenario.c`); an empty name is `shot`.
pub fn shot_file(name: &str) -> String {
    let clean: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if clean.is_empty() { "shot.png".into() } else { format!("shot-{clean}.png") }
}

/// The shots asked for since the last call, in request order (the kernel writes them after a
/// later input step).
pub fn take_pending_shots() -> Vec<PathBuf> {
    SHOT.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

/// The oldest shot still asked for, if any (for a consumer that writes one shot per call).
pub fn take_pending_shot() -> Option<PathBuf> {
    SHOT.with(|s| {
        let mut q = s.borrow_mut();
        if q.is_empty() { None } else { Some(q.remove(0)) }
    })
}

/// Writes `rgba` (`w` x `h`, top row first) as an 8-bit RGBA PNG, creating the parent directory.
pub fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(rgba).map_err(|e| e.to_string())
}

/// `shot(name)`: asks for the screen after this frame (golden images, `tools/sc4golden.py`).
/// Answers true and the file name at once, as the dylib does (the file appears after the frame).
unsafe extern "C" fn l_shot(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let name = unsafe { arg_str(l, 1) }.unwrap_or_default();
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let file = shot_file(&name);
            SHOT.with(|s| s.borrow_mut().push(DUMP_DIR.with(|d| d.borrow().join(&file))));
            vec![Ret::Bool(true), Ret::Str(file)]
        })
    }
}

/// Dump records that the game does not save, so a reload gives them back fresh in both builds.
/// Saving and loading never touch `ytd_expenses` or `ytd_income`: only the constructor and the monthly simulation write them. After a reload both are 0 until the next month; the estimated income and expenses add them, so those two follow.
const NOT_SAVED: &[&str] = &["budget ytd_income", "budget est_income", "budget ytd_expenses", "budget est_expenses"];

/// Dump records the game saves and reads back but recomputes as the reloaded city starts, so only their presence is compared.
/// The prop occupants (0xa823821e) and so the occupant total (B0334): the reference build's own count moves across a save, quit, load and 5 paused frames (`scenarios/diff/reload_props.lua`, the mayor robot's month-12 city: 4851 -> 4833, total 7504 -> 7487; 10 frames later 4842), so this port's count is not held to the saved one either. The two cities of the original's reload run (`scenarios/evidence/original-reload/srs_town.A_vs_B.diff`, `srs_big.A_vs_B.diff`) show no change in this count; the only change there is the one extra effect occupant of [`allow_one_more_effect_occupant`], which moves the total by the same one. The total stays compared by presence because it includes these two counts.
///
/// Pedestrian occupants (0x496e5783) are street-level automata spawned and retired around the
/// camera as frames run. They are saved and read back, but a reloaded city runs unpaused from the
/// end of its load until the view is up, and more of them walk in at a close zoom (a city saved
/// zoomed in with 125 came back with 140). Their number belongs to the view, not the simulation.
const RECOMPUTED_ON_LOAD: &[&str] = &["occupants a823821e", "occupants 496e5783", "occupants total"];

/// Fields of a record the game does not keep exactly across a save and reload, dropped from the record before comparing (matched by the record key's prefix):
/// - `sim plumbing watered=`/`unwatered=` are the watered and unwatered building counts, derived from two stored values that are both set only by the monthly pass and that the save does not write, so a reloaded city shows 0 until its next month (the original: watered 333 -> 0 in `scenarios/diff/reload_props.lua`, 48 -> 0 in the original's reload run of the town);
/// - `demand ... active=` is the demand the simulator is currently serving. The original's reload run of the big city (scenarios/evidence/original-reload/srs_big.A_vs_B.diff) changes only this field of the 11 demand rows that differ (00021010 124.492188 -> 124.459625); `supply=` and `demand=` are compared, except the region-fed fields ([`region_fed_fields`]).
///
/// Histories and advices are reconciled pair by pair instead ([`reconcile_histories`], [`reconcile_advices`]).
const FIELDS_NOT_SAVED: &[(&str, &[&str])] =
    &[("sim plumbing", &["watered=", "unwatered="]), ("demand ", &["active="])];

/// Records whose value the reloaded city's start writes again from the live city, so only their presence is
/// compared (matched by the record key's prefix):
/// - `reward` records are the reward buildings' conditional status. The advisors' month pass that runs as the
///   reloaded city starts runs every reward advice's trigger again, which rewrites the status from the condition
///   script's answer (a met condition gives 6; an unmet one keeps bit 2 and sets the low bits to 1, so 6 becomes 5).
const REWRITTEN_ON_START: &[&str] = &["reward "];

/// Histories whose record at the save day may come back with another value. Every other history keeps its last
/// value exactly, and these keep it too when their last record is older than the save day:
/// - The neighbour simulator's commodity histories (power imported/exported `aa11f837`/`aa11f83a`,
///   water imported/exported `0a14ebb5`/`ca14ebc6`, garbage exported/imported/produced/handling
///   capacity `ea11017b`/`ea11017e`/`eb54f32e`/`4b54f333`): the save rebuilds the regional city
///   cache from the city, and that rebuild updates the commodity statistics, which store their
///   values at the current day; the reloaded city computes that day's value again. The original
///   does this over its own save and reload (`scenarios/evidence/original-hist/`, Fulham paused at a
///   month end, two runs): `SaveCity` appends a `4b54f333` record at the save day (count 38 -> 39,
///   day 2454280 -> 2454283, value 15624 kept) and after the reload that record holds 2000.
/// - The demand simulator's census histories (supplies, commercial and industrial jobs and their
///   sums, total and remaining demand, salary, and `0a5cbf37`): a reloaded city restarts its
///   census, which stores new values at the current day once its scan completes. The original
///   does the same while paused (`scenarios/evidence/original-roundtrip/1y-midmonth.history.txt`:
///   these 19 keys get a record at the load day within 65 paused frames after the load; Fulham's
///   `6a931184` after 51).
const SAVE_DAY_VALUE_RECOMPUTED: &[&str] = &[
    "history aa11f837",
    "history aa11f83a",
    "history 0a14ebb5",
    "history ca14ebc6",
    "history ea11017b",
    "history ea11017e",
    "history eb54f32e",
    "history 4b54f333",
    "history 0a4e2056",
    "history 0a5cbf37",
    "history 0a5e9515",
    "history 0a5e95ac",
    "history 2a4e2003",
    "history 2a5e948e",
    "history 2a5e95a1",
    "history 4a4e206b",
    "history 4a5e9485",
    "history 6a5e95a7",
    "history 6a931184",
    "history 8a5e950e",
    "history 8a5e954a",
    "history 8a5e9552",
    "history 8a63f30c",
    "history 8a931172",
    "history aa5e95b1",
    "history ea5e948a",
    "history ea5e9557",
];

/// Whether the region feeds the supply of regional demand row `id`: rows 0x11xxx, 0x121xx, 0x13xxx and 0x14xxx,
/// whose local twin (`id - 0x10000`) has region use 1.
fn region_fed_supply(id: u32) -> bool {
    matches!(id, 0x1_1000..=0x1_1fff | 0x1_2100..=0x1_21ff | 0x1_3000..=0x1_3fff | 0x1_4000..=0x1_4fff)
}

/// Whether the region feeds the demand of regional demand row `id`: rows 0x12000..=0x12030, whose local twin
/// has region use 2.
fn region_fed_demand(id: u32) -> bool {
    (0x1_2000..=0x1_2030).contains(&id)
}

/// The 0x2xxxx rows whose demand the demand links feed from the new supply of a region-fed supply (the
/// residential totals from the job rows, the commercial and industrial totals from the population rows), on top
/// of the demand of their own 0x1xxxx row. The links come from the game's demand exemplars; this is the set the
/// original moves when every region-fed field moves (scenarios/evidence/original-regdem/, dumps 003 -> 004).
const LINK_FED_DEMANDS: &[u32] = &[
    0x2_1000, 0x2_1001, 0x2_1010, 0x2_1020, 0x2_1030, 0x2_3000, 0x2_3100, 0x2_3110, 0x2_3120, 0x2_3130, 0x2_3300,
    0x2_3320, 0x2_3330, 0x2_4000, 0x2_4100, 0x2_4200, 0x2_4300, 0x2_4400,
];

/// The fields of a `demand` record that the load recomputes from the neighbour cities, so they are not compared:
/// `(supply, demand)`. The original calls `ResetRegionalDemands(1)` right after reading a save, which sets one
/// field of each regional row 0x1xxxx to the neighbours' whole-number total (the field its local twin's region use
/// names: [`region_fed_supply`], [`region_fed_demand`]); the other field keeps its saved value.
/// The demand links carry that change on into the 0x2xxxx rows: the supply of row 0x2ABCD follows the supply of
/// 0x1ABCD, and its demand follows the demand of 0x1ABCD or, for [`LINK_FED_DEMANDS`], a region-fed supply.
/// Every other field, every local row and every row outside 0x10000..=0x2ffff is compared.
fn region_fed_fields(key: &str) -> (bool, bool) {
    let Some(id) = key.strip_prefix("demand ").and_then(|id| u32::from_str_radix(id, 16).ok()) else {
        return (false, false);
    };
    match id {
        0x1_0000..=0x1_ffff => (region_fed_supply(id), region_fed_demand(id)),
        0x2_0000..=0x2_ffff => {
            let twin = id - 0x1_0000;
            (region_fed_supply(twin), region_fed_demand(twin) || LINK_FED_DEMANDS.contains(&id))
        }
        _ => (false, false),
    }
}

/// The comparison rules of [`save_reload_same`] for a dump before the save (`a`) and one after
/// the reload (`b`): each block normalised on its own ([`normalize_reload`]), then the first
/// blocks' histories and advices reconciled ([`reconcile_histories`], [`reconcile_advices`] with
/// `advices_kept`, an `AdvicesKeptOnLoad` filter installed), so only what the original's own save and load change is
/// let through.
fn normalize_reload_pair(a: &mut [avenue::city_dump::Block], b: &mut [avenue::city_dump::Block], advices_kept: bool) {
    normalize_reload(a);
    normalize_reload(b);
    if let (Some(x), Some(y)) = (a.first(), b.first_mut()) {
        reconcile_histories(x, y);
        reconcile_advices(x, y, advices_kept);
    }
}

/// The `count=`, `day=` and `value=` fields of a `history` record (day and value absent for an
/// empty history).
fn history_fields(rec: &str) -> (Option<u64>, Option<u32>, Option<&str>) {
    let field = |name: &str| rec.split(' ').find_map(|f| f.strip_prefix(name));
    (field("count=").and_then(|c| c.parse().ok()), field("day=").and_then(|d| d.parse().ok()), field("value="))
}

/// Gives `b` the record of `a` for every history whose change over the save and reload is one
/// the original makes, so [`check_same`] reports only the others. The save day is the `date`
/// record's day of `a` (the city is paused from the dump before the save to the one after the
/// reload). Allowed, per history:
/// - the same record count and last day, with the same value; or, when that last day is the save
///   day and the history is one of [`SAVE_DAY_VALUE_RECOMPUTED`], any value;
/// - one more record whose day is the save day, after a last record older than it (or none): the
///   warehouse appends a record when a value is stored at a day later than the last one's. The
///   save stores the commodity statistics this way, and as a loaded city starts the safety
///   advisor's variable update (the crime history) and the census store theirs. The new record's
///   value is free for [`SAVE_DAY_VALUE_RECOMPUTED`] and for a history that had no record; for
///   any other history it is the old last value.
///
/// A lost record, a moved day, a record at another day or a changed value anywhere else stays
/// a difference.
fn reconcile_histories(a: &avenue::city_dump::Block, b: &mut avenue::city_dump::Block) {
    let Some(save_day) = a.day_number() else { return };
    for (key, ra) in a.records.iter().filter(|(k, _)| k.starts_with("history ")) {
        let Some(rb) = b.records.get_mut(key) else { continue };
        let ((ca, da, va), (cb, db, vb)) = (history_fields(ra), history_fields(rb));
        let (Some(ca), Some(cb)) = (ca, cb) else { continue };
        let value_free = SAVE_DAY_VALUE_RECOMPUTED.contains(&key.as_str());
        let allowed = if cb == ca {
            da == db && (va == vb || (value_free && db == Some(save_day)))
        } else {
            cb == ca + 1
                && db == Some(save_day)
                && da.is_none_or(|d| d < save_day)
                && (value_free || va.is_none() || va == vb)
        };
        if allowed {
            rb.clone_from(ra);
        }
    }
}

/// Makes the advices of `a` and `b` comparable, so [`check_same`] reports only real differences.
/// A loaded city gets a new advisor system whose last simulated day is 0, so the city-established
/// message runs every advisor's month pass, and that pass may raise advices that were not active
/// before the save. An advice only in `b` is therefore dropped from `b`, with or without a filter.
/// With `kept` false (no `AdvicesKeptOnLoad` filter) the load also clears the advices the save
/// restored (the advisor's init empties the active map after its read filled it), so an advice of
/// `a` may be missing from `b` and is copied into it. With `kept` true the filter keeps the saved
/// advices, so a missing one stays a difference. An advice in both must have the same priority.
fn reconcile_advices(a: &avenue::city_dump::Block, b: &mut avenue::city_dump::Block, kept: bool) {
    b.order.retain(|k| !k.starts_with("advice ") || a.records.contains_key(k));
    b.records.retain(|k, _| !k.starts_with("advice ") || a.records.contains_key(k));
    if kept {
        return;
    }
    for key in a.order.iter().filter(|k| k.starts_with("advice ")) {
        if !b.records.contains_key(key) {
            b.records.insert(key.clone(), a.records[key].clone());
            b.order.push(key.clone());
        }
    }
}

/// The comparison rules of [`save_reload_same`] applied to one dump's parsed blocks:
/// [`NOT_SAVED`] records out, [`RECOMPUTED_ON_LOAD`] and [`REWRITTEN_ON_START`] records reduced to
/// their key, [`FIELDS_NOT_SAVED`] fields and the demand fields the load recomputes from the region
/// ([`region_fed_fields`]) out of their record.
fn normalize_reload(blocks: &mut [avenue::city_dump::Block]) {
    for blk in blocks.iter_mut() {
        for key in NOT_SAVED {
            blk.records.remove(*key);
            blk.order.retain(|k| k != key);
        }
        for (key, rec) in &mut blk.records {
            if RECOMPUTED_ON_LOAD.iter().chain(REWRITTEN_ON_START).any(|p| key.starts_with(p)) {
                *rec = key.clone();
            } else if let Some((_, fields)) = FIELDS_NOT_SAVED.iter().find(|(k, _)| key.starts_with(k)) {
                *rec =
                    rec.split(' ').filter(|f| !fields.iter().any(|p| f.starts_with(p))).collect::<Vec<_>>().join(" ");
            }
            let (supply_free, demand_free) = region_fed_fields(key);
            if supply_free || demand_free {
                let free =
                    |f: &str| (supply_free && f.starts_with("supply=")) || (demand_free && f.starts_with("demand="));
                *rec = rec.split(' ').filter(|f| !free(f)).collect::<Vec<_>>().join(" ");
            }
        }
    }
}

/// A save and reload of a city may hold one more occupant of the default type 0x74758925 (`GetType`): plain occupant objects at the origin (`GetCLSID` 0xa9bc9ab6, which particle-effect and attractor-effect objects also report).
/// The E2E-Big-City fixtures in scenarios/fixtures, written by the game's own save, hold one such occupant after its first session and ten after ten sessions of the same city.
/// Exactly one more is accepted, nothing else.
fn allow_one_more_effect_occupant(a: &mut [avenue::city_dump::Block], b: &mut [avenue::city_dump::Block]) {
    const KEY: &str = "occupants 74758925";
    let (Some(x), Some(y)) = (a.first_mut(), b.first_mut()) else { return };
    let n = |r: Option<&String>| r.and_then(|r| r.rsplit(' ').next()?.parse::<i64>().ok());
    if let (Some(na), Some(nb)) = (n(x.records.get(KEY)), n(y.records.get(KEY)))
        && nb == na + 1
    {
        let rec = x.records[KEY].clone();
        y.records.insert(KEY.to_string(), rec);
    }
}

/// Invariant (6) of the design: paused, dump A; save; `QuitCity`; `LoadCity` of the same name; dump B;
/// A == B. Runs frames from inside the script's resume (the script server's own nested tick does
/// nothing, its re-entrancy guard; `GameDelay`'s modal loop does the same in the original).
pub fn save_reload_same(k: &Kernel) -> Result<(), String> {
    if !k.in_city() {
        return Err("no city loaded".into());
    }
    k.pause();
    let name = k.city_name().ok_or("no city name")?;
    let a = dump_current_city(0, DumpOptions::default()).ok_or("no city to dump")?;
    k.save_city()?;
    k.quit_city()?;
    k.load_city(&name)?;
    // The kernel's takeover after every city load (crate avenue `determinism::takeover`) clears the pauses the city's read restored, so the city runs again from the first frame. Pause before any frame, as quit_reload does after enter_city: the invariant compares two paused cities.
    k.pause();
    k.frames(5);
    let b = dump_current_city(0, DumpOptions::default()).ok_or("no city after the reload")?;
    let (mut ba, mut bb) = (parse_dump(&a), parse_dump(&b));
    normalize_reload_pair(&mut ba, &mut bb, false);
    allow_one_more_effect_occupant(&mut ba, &mut bb);
    match (ba.first(), bb.first()) {
        (Some(x), Some(y)) => check_same(x, y).inspect_err(|_| {
            // Both dumps next to the numbered ones, so a failure can be read record by record.
            let dir = DUMP_DIR.with(|d| d.borrow().clone());
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("save_reload-before.txt"), &a);
            let _ = std::fs::write(dir.join("save_reload-after.txt"), &b);
        }),
        _ => Err("a dump has no city block".into()),
    }
}

unsafe extern "C" fn l_save_reload_same(l: *mut lua_State) -> c_int {
    let run = || {
        let kp = KERNEL.with(std::cell::Cell::get);
        if kp.is_null() {
            return vec![Ret::Bool(false), Ret::Str("no kernel".into())];
        }
        // SAFETY: install's contract: the kernel outlives the scripts.
        let k = unsafe { &*kp };
        match save_reload_same(k) {
            Ok(()) => vec![Ret::Bool(true)],
            Err(e) => vec![Ret::Bool(false), Ret::Str(e)],
        }
    };
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe { guarded(l, run) }
}

/// `sc4test.invariants()` -> true, or false and the first broken invariant (`crate::invariants::city_invariants`).
unsafe extern "C" fn l_invariants(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, || match crate::invariants::city_invariants() {
            Ok(()) => vec![Ret::Bool(true)],
            Err(e) => vec![Ret::Bool(false), Ret::Str(e)],
        })
    }
}

/// `sc4test.city_file()` -> the open city's save file path, or nil and why (no city, or a city never saved).
unsafe extern "C" fn l_city_file(l: *mut lua_State) -> c_int {
    let run = || {
        let kp = KERNEL.with(std::cell::Cell::get);
        if kp.is_null() {
            return nil_msg("no kernel");
        }
        // SAFETY: install's contract: the kernel outlives the scripts.
        let k = unsafe { &*kp };
        match k.city_save_path() {
            Some(p) => vec![Ret::Str(p.to_string_lossy().into_owned())],
            None => nil_msg("the city has no save file path"),
        }
    };
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe { guarded(l, run) }
}

/// `sc4test.save_records_diff(before, after)` -> nil when the two save files hold the same state once the
/// per-process bytes are taken out (`crate::save_records::reload_diff`), else one line naming at most 8 differences;
/// `nil, why` when a file cannot be read or parsed. Callers tell the two nils apart by the second value.
unsafe extern "C" fn l_save_records_diff(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let a = unsafe { arg_str(l, 1) };
    // SAFETY: as above.
    let b = unsafe { arg_str(l, 2) };
    let run = || {
        let (Some(a), Some(b)) = (a, b) else {
            return nil_msg("save_records_diff(before, after) takes two file paths");
        };
        let (a, b) = (Path::new(&a), Path::new(&b));
        let all = match crate::save_records::reload_differences(a, b) {
            Ok(all) => all,
            Err(e) => return nil_msg(e),
        };
        if all.is_empty() {
            return vec![Ret::Nil];
        }
        let mut line = format!("{} difference(s): {}", all.len(), all[..all.len().min(8)].join(" | "));
        if let Some(dir) = std::env::var_os(SAVE_DIFF_DIR_ENV).filter(|d| !d.is_empty()) {
            line.push_str(&keep_save_diff(Path::new(&dir), a, b, &all));
        }
        vec![Ret::Str(line)]
    };
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe { guarded(l, run) }
}

/// With this variable set to a directory, `save_records_diff` also keeps both saves and the full list there.
pub const SAVE_DIFF_DIR_ENV: &str = "SC4TEST_SAVE_DIFF_DIR";

/// Copies the two saves into `dir` and writes every difference next to them, under a name unique to this process
/// and call; returns the note for the failure line.
fn keep_save_diff(dir: &Path, before: &Path, after: &Path, all: &[String]) -> String {
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stem = dir.join(format!("save-reload-{}-{n}", std::process::id()));
    let kept = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::copy(before, stem.with_extension("before.sc4")))
        .and_then(|_| std::fs::copy(after, stem.with_extension("after.sc4")))
        .and_then(|_| std::fs::write(stem.with_extension("txt"), all.join("\n") + "\n"));
    match kept {
        Ok(()) => format!(" (all in {})", stem.with_extension("txt").display()),
        Err(e) => format!(" (could not keep them in {}: {e})", dir.display()),
    }
}

/// `kind, detail` of a dump `cell X Z zone=.. net=.. occ=..` record (None: no record, empty).
/// Network first (a road over a zone is the road), then the zone, then any occupant.
pub fn classify_cell(record: Option<&str>) -> (&'static str, Option<String>) {
    let Some(line) = record else { return ("empty", None) };
    let field = |k: &str| line.split(' ').find_map(|f| f.strip_prefix(k));
    let zone: i64 = field("zone=").and_then(|v| v.parse().ok()).unwrap_or(0);
    let net = field("net=").and_then(|v| u16::from_str_radix(v, 16).ok()).unwrap_or(0);
    let occ: i64 = field("occ=").and_then(|v| v.parse().ok()).unwrap_or(0);
    if net != 0 {
        let first = (0..NETWORK_NAMES.len()).find(|i| net & (1 << i) != 0).map(|i| NETWORK_NAMES[i].to_string());
        ("network", first)
    } else if zone != 0 {
        ("zone", Some(zone.to_string()))
    } else if occ != 0 {
        ("building", Some(occ.to_string()))
    } else {
        ("empty", None)
    }
}

unsafe extern "C" fn l_cell(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let (x, z) = (unsafe { arg_num(l, 1) }, unsafe { arg_num(l, 2) });
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let (Some(x), Some(z)) = (x, z) else { return nil_msg("cell(x, z): two numbers") };
            let Some(text) = dump_current_city(0, DumpOptions { extended: false, cells: true }) else {
                return nil_msg("no city");
            };
            let blocks = parse_dump(&text);
            let rec =
                blocks.first().and_then(|b| b.cell(x.trunc_sat::<i32>(), z.trunc_sat::<i32>())).map(str::to_string);
            let (kind, detail) = classify_cell(rec.as_deref());
            let detail = match (kind, detail) {
                ("zone" | "building", Some(d)) => Ret::Num(d.parse().unwrap_or(0.0)),
                (_, Some(d)) => Ret::Str(d),
                (_, None) => Ret::Nil,
            };
            vec![Ret::Str(kind.into()), detail]
        })
    }
}

/// `power(x, z) -> powered, wired` (0 or 1 each): whether the cell is powered and whether it is wired, from the city's power simulator; nil, "no city" without one.
unsafe extern "C" fn l_power(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let (x, z) = (unsafe { arg_num(l, 1) }, unsafe { arg_num(l, 2) });
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let (Some(x), Some(z)) = (x, z) else { return nil_msg("power(x, z): two numbers") };
            let Some(p) = ctx().try_city().and_then(|c| c.get_power_simulator()) else { return nil_msg("no city") };
            let (x, z) = (x.trunc_sat::<i32>(), z.trunc_sat::<i32>());
            vec![Ret::Num(f64::from(i32::from(p.is_powered(x, z)))), Ret::Num(f64::from(i32::from(p.is_wired(x, z))))]
        })
    }
}

fn budget() -> Option<Rc<dyn av_iface::BudgetSimulatorInterface>> {
    ctx().try_city().and_then(|c| c.get_budget_simulator())
}

/// `tax(i)` -> the tax rate for `i`.
unsafe extern "C" fn l_tax(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let i = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let Some(b) = budget() else { return nil_msg("no city") };
            vec![Ret::Num(f64::from(b.get_tax_rate(i.unwrap_or(0.0).trunc_sat::<i32>())))]
        })
    }
}

/// `set_tax(i, rate)` sets the tax rate for `i`.
unsafe extern "C" fn l_set_tax(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let (i, r) = (unsafe { arg_num(l, 1) }, unsafe { arg_num(l, 2) });
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let Some(b) = budget() else { return nil_msg("no city") };
            b.set_tax_rate(i.unwrap_or(0.0).trunc_sat::<i32>(), r.unwrap_or(0.0).to_f32_lossy());
            vec![Ret::Bool(true)]
        })
    }
}

/// `deposit(n)` deposits `n` into the funds, returning whether that succeeded.
unsafe extern "C" fn l_deposit(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let n = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let Some(b) = budget() else { return nil_msg("no city") };
            vec![Ret::Bool(b.deposit_funds(n.unwrap_or(0.0).trunc_sat::<i64>()))]
        })
    }
}

/// `bond(n)` issues a bond for `n`, returning whether it succeeded and the total borrowed.
unsafe extern "C" fn l_bond(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let n = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let Some(b) = budget() else { return nil_msg("no city") };
            let ok = b.issue_bond(n.unwrap_or(0.0).trunc_sat::<u32>());
            vec![Ret::Bool(ok), Ret::Num(b.get_total_borrowed().to_f64_lossy())]
        })
    }
}

/// `set_funding(dept, fraction)` sets the department's funding percentage to `fraction`, with 0 passed as the second argument; false when there is no such department.
unsafe extern "C" fn l_set_funding(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let (d, p) = (unsafe { arg_num(l, 1) }, unsafe { arg_num(l, 2) });
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let Some(b) = budget() else { return nil_msg("no city") };
            let Some(dept) = b.get_department_budget(d.unwrap_or(0.0).trunc_sat::<u32>()) else {
                return vec![Ret::Bool(false)];
            };
            dept.set_funding_percentage(&av_iface::types::Percentage(p.unwrap_or(1.0).to_f32_lossy()), 0);
            vec![Ret::Bool(true)]
        })
    }
}

/// `ordinance(id)` -> available, on: whether the ordinance is available and whether it is on.
unsafe extern "C" fn l_ordinance(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let id = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let Some(o) = ctx().try_city().and_then(|c| c.get_ordinance_simulator()) else { return nil_msg("no city") };
            let id = id.unwrap_or(0.0).trunc_sat::<u32>();
            vec![
                Ret::Num(f64::from(i32::from(o.is_ordinance_available(id)))),
                Ret::Num(f64::from(i32::from(o.is_ordinance_on(id)))),
            ]
        })
    }
}

/// `set_ordinance(id, on)` turns the ordinance on or off, returning bool.
unsafe extern "C" fn l_set_ordinance(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let id = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the live Lua state this C function was called with.
    let on = unsafe { lua_toboolean(l, 2) } != 0;
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, move || {
            let Some(o) = ctx().try_city().and_then(|c| c.get_ordinance_simulator()) else { return nil_msg("no city") };
            vec![Ret::Bool(o.set_ordinance_on(id.unwrap_or(0.0).trunc_sat::<u32>(), on))]
        })
    }
}

macro_rules! controls {
    ($($($p:ident)::+),* $(,)?) => {
        /// The original game's class name of an input control (the type name with the `cSC4` prefix the
        /// original's classes carry), by the concrete type behind the trait object. Lua scenarios compare this
        /// string against the original, so it must stay the original's name.
        pub fn control_class_name(any: &dyn std::any::Any) -> Option<&'static str> {
            let t = any.type_id();
            $(
                if t == std::any::TypeId::of::<$($p)::+>() {
                    return Some(concat!("cSC4", controls!(@last $($p)::+)));
                }
            )*
            None
        }
    };
    (@last $h:ident) => { stringify!($h) };
    (@last $h:ident :: $($t:ident)::+) => { controls!(@last $($t)::+) };
}

controls!(
    av_lib::view_input_control::ViewInputControl,
    av_networks::view_input_control_network_tool::ViewInputControlNetworkTool,
    av_networks::view_input_control_network_intx_tool::ViewInputControlNetworkIntxTool,
    avenue::view_input_control_zone::ViewInputControlZone,
    avenue::view_input_control_place_lot::ViewInputControlPlaceLot,
    avenue::view_input_control_demolish::ViewInputControlDemolish,
    avenue::view_input_control_query::ViewInputControlQuery,
    avenue::view_input_control_city_scroll::ViewInputControlCityScroll,
    avenue::view_input_control_toll_booth::ViewInputControlTollBooth,
    avenue::view_input_control_flora::ViewInputControlFlora,
    avenue::view_input_control_city_situations::ViewInputControlCitySituations,
    avenue::view_input_control_label_tool::ViewInputControlLabelTool,
    avenue::view_input_control_game_of_life::ViewInputControlGameOfLife,
    avenue::view_input_control_sign_tool::ViewInputControlSignTool,
    avenue::view_input_control_sign_label_demolish::ViewInputControlSignLabelDemolish,
    avenue::view_input_control_dispatch::ViewInputControlDispatch,
    avenue::view_input_control_terrain_scrubber::ViewInputControlTerrainScrubber,
    avenue::view_input_control_level_terrain::ViewInputControlLevelTerrain,
    avenue::obliterate_city::ObliterateCity,
    av_disasters::view_input_control_torch::ViewInputControlTorch,
    av_disasters::view_input_control_effect_disaster::ViewInputControlEffectDisaster,
    av_automata::view_input_control_player_drive::ViewInputControlPlayerDrive,
    av_advisors::my_sim_input_control_dispatch::MySimInputControlDispatch,
    av_advisors::my_street_sim_input_control::MyStreetSimInputControl,
);

/// The class name of `View3DWin`'s current input control (`tool()`), or None.
pub fn current_tool() -> Option<String> {
    let view = ctx().try_view3d()?;
    let ctl = view.get_current_view_input_control()?;
    let any: &dyn std::any::Any = &*ctl;
    Some(match control_class_name(any) {
        Some(n) => n.into(),
        None => format!("unknown input control 0x{:08x}", ctl.get_id()),
    })
}

/// The kernel's frame count (0 without a kernel).
pub fn frame_now() -> u64 {
    kernel_frame()
}

unsafe extern "C" fn l_tool(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, || match current_tool() {
            Some(n) => vec![Ret::Str(n)],
            None => vec![Ret::Nil],
        })
    }
}

/// The lot configuration ids among `keys` (type, group, instance): the keys the lot configuration manager passes on (group 0xa8fbd372); a configuration's id is its exemplar's instance. Sorted, without repeats.
pub fn lot_ids_of(keys: impl IntoIterator<Item = (u32, u32, u32)>) -> Vec<u32> {
    let mut ids: Vec<u32> = keys
        .into_iter()
        .filter(|k| k.1 == avenue::lot_configuration_manager::LOT_CONFIGURATION_GROUP)
        .map(|k| k.2)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Every lot configuration id the manager loads: the key list of the standard lot configuration load (through the manager's own key enumeration), so the list is the same at the region screen (no manager yet) and in a city, and a family's case list does not depend on what ran before.
fn lot_ids() -> Vec<u32> {
    let mut keys = Vec::new();
    avenue::lot_configuration_manager::enum_lot_configuration_keys(&mut |k| {
        keys.push((k.type_id, k.group_id, k.instance_id));
    });
    lot_ids_of(keys)
}

unsafe extern "C" fn l_lot_ids(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe {
        guarded(l, || {
            let ids = lot_ids();
            if ids.is_empty() {
                nil_msg("no lot configuration keys (SL::spRM)")
            } else {
                vec![Ret::Nums(ids.into_iter().map(f64::from).collect())]
            }
        })
    }
}

unsafe extern "C" fn l_not_ported(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe { guarded(l, || vec![Ret::Num(avenue::not_ported::reported().len().to_f64_lossy())]) }
}

/// `platform_mode()` -> `"mac"` or `"win32"`: the calling thread's mode (`framework::platform_mode::current`).
unsafe extern "C" fn l_platform_mode(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe { guarded(l, || vec![Ret::Str(framework::platform_mode::current().name().to_owned())]) }
}

/// `os.exit([code])` in the kernel: records the code and yields; the worker kills the script at
/// the next frame (it must not end the worker process).
unsafe extern "C" fn l_os_exit(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this C function was called with.
    let code = unsafe { arg_num(l, 1) }.map_or(0, framework::cast::FloatCast::trunc_sat::<i32>);
    crate::trace::exit(code);
    EXIT.with(|e| e.set(Some(code)));
    // SAFETY: `l` is the live Lua state this C function was called with.
    unsafe { lua_yield(l, 0) }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_regional;
