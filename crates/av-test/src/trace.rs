//! The scenario step trace: the port side of the differential loop (`tools/sc4diff.py`).
//! A reference run of the scenario wraps every `sc4app.*` command and every `sc4test.*` entry in a traced closure, and appends one line per call to `steps.txt`. This module does the same in the port's script server, with the same wrapping rule and line format, so `tools/e2e_compare.py` can compare the two files:
//!
//! ```text
//! script started | id=<n>                          when the script starts (RunScriptFile)
//! step <seq> <name> <args...> -> <results...> | sim=<n> day=<n> frame=<n>
//! exit <code> | sim=.. day=.. frame=..             os.exit from the script
//! ```
//!
//! `<name>` is the field name for `sc4app` (no table prefix) and `sc4test.<field>` for `sc4test`.
//! Values: numbers `%.14g` (`LUA_NUMBER_FMT`), `true`/`false`, `nil`, strings in double quotes with `\\ \" \s \n \t \xHH` escapes, any other type as `<typename>`. `<seq>` counts the calls from 1 per traced run and is taken before the call (a nested traced call gets the next number and writes its line first; a call that raises a Lua error writes nothing but uses its number).
//! The part after ` | ` is the schedule position: the comparator ignores it unless `--timing`. Its source is [`set_timing`] (K8's deterministic mode sets the takeover step count there); the default writes `sim=-`, the city's day number and the kernel's frame count.
//!
//! Only the `sc4test` entries that the reference build also has are traced ([`TRACED_TEST`]): `save_reload_same` and `not_ported` do not exist there, so tracing them would shift every sequence number after the first call.
//!
//! Wrapping: [`install_into`] wraps every function field of `sc4app` once, and gives the table a `__newindex` metamethod that wraps the commands registered later. Registration sets the field with `lua_settable`, which reaches `__newindex` for a field that is not there; unregistering sets an existing field to nil, which does not reach it, so that case is not wrapped. Without an open trace ([`begin`]) a traced closure is a plain pass-through.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_int};
use std::fmt::Write as _;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use framework::cast::*;
use lua50_sys::*;

/// The `sc4test` entries the original's dylib registers (`sc4e2e_scenario.c` `register_sc4test`).
/// The UI entries are traced too, but not `ui_tree` (its text carries the frame) nor
/// `input_pending` (polled a binary-dependent number of times).
pub const TRACED_TEST: [&str; 24] = [
    "funds",
    "dump",
    "cell",
    "power",
    "tool",
    "lot_ids",
    "tax",
    "set_tax",
    "deposit",
    "bond",
    "set_funding",
    "ordinance",
    "set_ordinance",
    "ui_find",
    "click",
    "drag",
    "key",
    "map_click",
    "map_drag",
    "map_center",
    "mouse",
    "click_item",
    "net_cells",
    "checkpoint",
];

struct Sink {
    file: File,
    seq: u64,
}

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
    static TIMING: RefCell<Option<Box<dyn Fn() -> String>>> = const { RefCell::new(None) };
    static FRAME: Cell<Option<fn() -> u64>> = const { Cell::new(None) };
}

/// Opens `<dir>/steps.txt` (truncated) and starts the numbering at 1. The other files of an
/// earlier run in `dir` (steps.txt, result.txt, dump-NNN.txt) are removed first, as run.py does.
pub fn begin(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("dump-") || n == "steps.txt" || n == "result.txt" {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let file = File::create(dir.join("steps.txt"))?;
    SINK.with(|s| *s.borrow_mut() = Some(Sink { file, seq: 0 }));
    Ok(())
}

/// Closes the trace; traced closures pass through from now on.
pub fn end() {
    SINK.with(|s| {
        if let Some(mut k) = s.borrow_mut().take() {
            let _ = k.file.flush();
        }
    });
}

pub fn active() -> bool {
    SINK.with(|s| s.borrow().is_some())
}

/// The schedule-position source: a function returning the whole ` | ...` suffix. None restores
/// the default. K8 (the deterministic mode) installs its own: `sim=<steps since takeover>`.
pub fn set_timing(f: Option<Box<dyn Fn() -> String>>) {
    TIMING.with(|t| *t.borrow_mut() = f);
}

/// Where the default timing reads the frame number (the kernel's frame counter).
pub fn set_frame_source(f: Option<fn() -> u64>) {
    FRAME.with(|c| c.set(f));
}

/// ` | sim=.. day=.. frame=..` (`sc4e2e_scenario.c` `put_timing`).
pub fn timing() -> String {
    let custom = TIMING.with(|t| t.borrow().as_ref().map(|f| f()));
    if let Some(s) = custom {
        return s;
    }
    let frame = FRAME.with(std::cell::Cell::get).map_or(0, |f| f());
    let day = std::panic::catch_unwind(|| {
        ctx().try_city().and_then(|c| c.get_simulator()).and_then(|s| s.get_sim_date()).map(|d| d.day_number())
    })
    .ok()
    .flatten();
    match day {
        Some(d) => format!(" | sim=- day={d} frame={frame}"),
        None => format!(" | sim=- day=- frame={frame}"),
    }
}

/// The deterministic mode's timing (K8): ` | sim=<steps since takeover> day=<n> frame=<n>` while
/// a taken-over city is driven, ` | sim=- day=- frame=<n>` otherwise (`sc4e2e_scenario.c`
/// `put_timing` 118: `g_city_steps` under `S_DRIVE`). The kernel installs it with [`set_timing`]
/// in deterministic mode.
pub fn e2e_timing() -> String {
    use av_ui::simulator::e2e;
    let frame = FRAME.with(std::cell::Cell::get).map_or(0, |f| f());
    let day = std::panic::catch_unwind(|| {
        ctx().try_city().and_then(|c| c.get_simulator()).and_then(|s| s.get_sim_date()).map(|d| d.day_number())
    })
    .ok()
    .flatten();
    match day {
        Some(d) if e2e::driving() => format!(" | sim={} day={d} frame={frame}", e2e::city_steps()),
        _ => format!(" | sim=- day=- frame={frame}"),
    }
}

/// Appends one line (a newline is added) and flushes it, when a trace is open.
pub fn line(s: &str) {
    SINK.with(|k| {
        if let Some(k) = k.borrow_mut().as_mut() {
            let _ = writeln!(k.file, "{s}");
            let _ = k.file.flush();
        }
    });
}

/// `script started | id=<n>` / `script failed | id=<n>` (`sc4e2e_scenario.c`
/// `scenario_start_script`).
pub fn script_started(id: i32) {
    line(&format!("script {} | id={id}", if id >= 0 { "started" } else { "failed" }));
}

/// `exit <code> | ...` (`sc4e2e_scenario.c` `my_exit`).
pub fn exit(code: i32) {
    if active() {
        line(&format!("exit {code}{}", timing()));
    }
}

fn next_seq() -> Option<u64> {
    SINK.with(|k| {
        k.borrow_mut().as_mut().map(|k| {
            k.seq += 1;
            k.seq
        })
    })
}

// ---------------------------------------------------------------------------------------------
// Values.

/// C's `%.14g` (`LUA_NUMBER_FMT`), by the C library itself.
pub fn fmt_number(v: f64) -> String {
    let mut buf = [0u8; 64];
    // SAFETY: the buffer is large enough for any %.14g output (at most ~24 bytes); snprintf
    // truncates otherwise.
    let n = unsafe { libc::snprintf(buf.as_mut_ptr().cast::<c_char>(), buf.len(), c"%.14g".as_ptr(), v) };
    String::from_utf8_lossy(&buf[..(n.max(0).wrap::<usize>()).min(buf.len() - 1)]).into_owned()
}

/// A Lua string as the trace writes it: quoted, `\\ \" \s \n \t`, other bytes outside
/// 0x20..=0x7e as `\xHH`.
pub fn quote(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() + 2);
    s.push('"');
    for &c in bytes {
        match c {
            b'\\' => s.push_str("\\\\"),
            b'"' => s.push_str("\\\""),
            b' ' => s.push_str("\\s"),
            b'\n' => s.push_str("\\n"),
            b'\t' => s.push_str("\\t"),
            c if !(0x20..=0x7e).contains(&c) => {
                let _ = write!(s, "\\x{c:02x}");
            }
            c => s.push(c as char),
        }
    }
    s.push('"');
    s
}

/// Stack value `i` as the trace writes it (`sc4e2e_scenario.c` `put_val`).
///
/// # Safety
/// `l` is a valid state and `i` an acceptable index.
pub unsafe fn put_val(out: &mut String, l: *mut lua_State, i: c_int) {
    // SAFETY: the caller guarantees `l` is a valid state and `i` an acceptable index.
    let ty = unsafe { lua_type(l, i) };
    match ty {
        LUA_TNIL => out.push_str("nil"),
        LUA_TBOOLEAN => {
            // SAFETY: as above, `l` and `i` are valid.
            let truth = unsafe { lua_toboolean(l, i) } != 0;
            out.push_str(if truth { "true" } else { "false" });
        }
        LUA_TNUMBER => {
            // SAFETY: as above, and the slot holds a number.
            let number = unsafe { lua_tonumber(l, i) };
            out.push_str(&fmt_number(number));
        }
        LUA_TSTRING => {
            // only for real strings: lua_tostring on a number would convert the slot
            // SAFETY: as above, and the slot holds a string.
            let bytes = unsafe { bytes_at(l, i) };
            out.push_str(&quote(&bytes));
        }
        t => {
            // SAFETY: `l` is valid and `t` is a type tag the state just reported.
            let type_name = unsafe { lua_typename(l, t) };
            // SAFETY: `lua_typename` returns a NUL-terminated name with static lifetime.
            let name = unsafe { CStr::from_ptr(type_name) }.to_string_lossy();
            out.push('<');
            out.push_str(&name);
            out.push('>');
        }
    }
}

/// The bytes of the string at slot `i`.
///
/// # Safety
/// `l` is a valid state and slot `i` holds a string.
unsafe fn bytes_at(l: *mut lua_State, i: c_int) -> Vec<u8> {
    // SAFETY: the caller guarantees `l` is valid and slot `i` holds a string.
    let p = unsafe { lua_tostring(l, i) }.cast::<u8>();
    // SAFETY: same state and slot.
    let n = unsafe { lua_strlen(l, i) };
    // SAFETY: `p` points at the `n` bytes of the string in slot `i`, which stays on the stack here.
    unsafe { std::slice::from_raw_parts(p, n) }.to_vec()
}

/// The string at slot `i`, lossily decoded as UTF-8.
///
/// # Safety
/// `l` is a valid state and slot `i` holds a string.
unsafe fn string_at(l: *mut lua_State, i: c_int) -> String {
    // SAFETY: the caller guarantees `l` is valid and slot `i` holds a string.
    let bytes = unsafe { bytes_at(l, i) };
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `step <seq> <name><args> -><results><timing>`, from the pieces (`args` and `results` already
/// carry a leading space per value).
pub fn step_line(seq: u64, name: &str, args: &str, results: &str, timing: &str) -> String {
    format!("step {seq} {name}{args} ->{results}{timing}")
}

// ---------------------------------------------------------------------------------------------
// The traced closure: upvalue 1 the function it stands for, upvalue 2 its full name.

/// The traced closure. A Lua error from the wrapped function is raised again here, after
/// [`traced_call`] has returned, so the raise (a `longjmp`) never leaves a frame that owns
/// anything: on Windows `longjmp` unwinds the stack and runs the cleanups of every frame it
/// crosses, and a frame whose strings were already dropped would free them a second time.
unsafe extern "C" fn traced(l: *mut lua_State) -> c_int {
    // SAFETY: Lua calls this closure with a valid state `l`.
    match unsafe { traced_call(l) } {
        Some(nr) => nr,
        // SAFETY: the protected call left its error value on top of the stack, and this frame
        // owns no value with a destructor.
        None => unsafe { lua_error(l) },
    }
}

/// The body of [`traced`]: writes the step line and calls the wrapped function in protected
/// mode. Returns the number of results, or `None` when the call raised an error (its value is
/// left on top of the stack). Never inlined, so its strings live in a frame that has returned
/// before the error is raised again.
#[inline(never)]
unsafe fn traced_call(l: *mut lua_State) -> Option<c_int> {
    // SAFETY: the caller passes the valid state Lua called the closure with; every call below uses that state.
    let n = unsafe { lua_gettop(l) };
    let mut args = String::new();
    let tracing = active();
    if tracing {
        for i in 1..=n {
            args.push(' ');
            // SAFETY: `i` is one of the `n` argument slots of this call.
            unsafe { put_val(&mut args, l, i) };
        }
    }
    let seq = if tracing { next_seq() } else { None };
    if tracing {
        // The registry census points (crate::census, AVENUE_CENSUS=1), before the call runs, as
        // the dylib's traced() calls census_on_call.
        // SAFETY: upvalue 2 of this closure is the full name string pushed by `push_traced`.
        let name = unsafe { string_at(l, lua_upvalueindex(2)) };
        // SAFETY: `l` is the valid state this closure runs on.
        unsafe { crate::census::on_call(l, &name) };
    }
    // A shot asked for before the city closes is captured while the city is still on screen.
    // SAFETY: upvalue 2 of this closure is the full name string pushed by `push_traced`.
    if crate::shot_gate::closes_city(&unsafe { string_at(l, lua_upvalueindex(2)) }) {
        crate::shot_gate::release_before_city_close();
    }
    // SAFETY: upvalue 1 is the function this closure stands for.
    unsafe { lua_pushvalue(l, lua_upvalueindex(1)) };
    // SAFETY: slot 1 exists (the function was just pushed on top of the `n` arguments).
    unsafe { lua_insert(l, 1) };
    // Unlike the original game's lua_call, this is a protected call, so a Lua error never unwinds
    // through this Rust frame; `traced` raises it again once this frame has returned.
    // SAFETY: the function and its `n` arguments are on the stack in call order.
    if unsafe { lua_pcall(l, n, LUA_MULTRET, 0) } != 0 {
        return None;
    }
    // SAFETY: `l` is valid.
    let nr = unsafe { lua_gettop(l) };
    if let Some(seq) = seq {
        // B0330: the line has the kernel's frame count, whose digits depend on the boot
        // length; formatted in the arena's side region it never moves the simulation's objects.
        let _aside = framework::clock::begin_presentation();
        let mut res = String::new();
        for i in 1..=nr {
            res.push(' ');
            // SAFETY: `i` is one of the `nr` result slots.
            unsafe { put_val(&mut res, l, i) };
        }
        // SAFETY: upvalue 2 is the full name string.
        let name = unsafe { string_at(l, lua_upvalueindex(2)) };
        let t = std::panic::catch_unwind(timing).unwrap_or_else(|_| " | sim=- day=- frame=-".into());
        line(&step_line(seq, &name, &args, &res, &t));
    }
    Some(nr)
}

fn full_name(table: &str, name: &str) -> String {
    if table == "sc4app" { name.to_string() } else { format!("{table}.{name}") }
}

/// Pushes `traced(f = stack top, full name)` in place of the function on top.
unsafe fn push_traced(l: *mut lua_State, full: &str) {
    // SAFETY: the caller guarantees `l` is a valid state with the function on top; `full` is readable for its length.
    unsafe { lua_pushlstring(l, full.as_ptr().cast::<c_char>(), full.len()) };
    // SAFETY: the function and the name are the two upvalues on top of the stack.
    unsafe { lua_pushcclosure(l, traced, 2) };
}

unsafe fn is_untraced_function(l: *mut lua_State, i: c_int) -> bool {
    // SAFETY: the caller guarantees `l` is valid and `i` an acceptable index.
    if unsafe { lua_type(l, i) } != LUA_TFUNCTION {
        return false;
    }
    // SAFETY: same state and index.
    let f = unsafe { lua_tocfunction(l, i) };
    f.is_none_or(|f| f as usize != traced as *const () as usize)
}

/// `table[name] = traced(table[name])` when it is a function not wrapped yet (stack kept).
///
/// # Safety
/// `l` is a valid state.
pub unsafe fn wrap_field(l: *mut lua_State, table: &str, name: &str) {
    // SAFETY: the caller guarantees `l` is a valid state.
    let top = unsafe { lua_gettop(l) };
    // SAFETY: `table` is readable for its length.
    unsafe { lua_pushlstring(l, table.as_ptr().cast::<c_char>(), table.len()) };
    // SAFETY: the table name was just pushed as the key.
    unsafe { lua_gettable(l, LUA_GLOBALSINDEX) };
    // SAFETY: the global was just pushed on top.
    if unsafe { lua_type(l, -1) } == LUA_TTABLE {
        // SAFETY: `name` is readable for its length.
        unsafe { lua_pushlstring(l, name.as_ptr().cast::<c_char>(), name.len()) };
        // SAFETY: the key was just pushed.
        unsafe { lua_pushvalue(l, -1) };
        // t name f
        // SAFETY: the table sits at -3 and the key copy on top.
        unsafe { lua_rawget(l, -3) };
        // SAFETY: the looked-up value is on top.
        if unsafe { is_untraced_function(l, -1) } {
            // SAFETY: the function is on top.
            unsafe { push_traced(l, &full_name(table, name)) };
            // SAFETY: the table at -3, the key at -2 and the closure on top.
            unsafe { lua_rawset(l, -3) };
        }
    }
    // SAFETY: `top` was read from this state.
    unsafe { lua_settop(l, top) };
}

/// Every function field of the global table `table` (names collected first, then wrapped).
///
/// # Safety
/// `l` is a valid state.
pub unsafe fn wrap_all(l: *mut lua_State, table: &str) -> usize {
    // SAFETY: the caller guarantees `l` is a valid state.
    let top = unsafe { lua_gettop(l) };
    let mut names = Vec::new();
    // SAFETY: `table` is readable for its length.
    unsafe { lua_pushlstring(l, table.as_ptr().cast::<c_char>(), table.len()) };
    // SAFETY: the table name was just pushed as the key.
    unsafe { lua_gettable(l, LUA_GLOBALSINDEX) };
    // SAFETY: the global was just pushed on top.
    if unsafe { lua_type(l, -1) } == LUA_TTABLE {
        // SAFETY: the table is on top; nil starts the traversal.
        unsafe { lua_pushnil(l) };
        // SAFETY: the table is at -2 and the previous key (or nil) on top.
        while unsafe { lua_next(l, -2) } != 0 {
            // SAFETY: `lua_next` pushed a key and a value; the key is at -2.
            if unsafe { lua_type(l, -2) } == LUA_TSTRING {
                // SAFETY: the key at -2 is a string (checked above).
                names.push(unsafe { string_at(l, -2) });
            }
            // SAFETY: drops the value and keeps the key for the next step.
            unsafe { lua_settop(l, -2) };
        }
    }
    // SAFETY: `top` was read from this state.
    unsafe { lua_settop(l, top) };
    for n in &names {
        // SAFETY: `l` is valid.
        unsafe { wrap_field(l, table, n) };
    }
    names.len()
}

/// `__newindex(t, k, v)` of the `sc4app` table: a new function field is stored traced
/// (upvalue 1: the table's name), anything else as given.
unsafe extern "C" fn newindex(l: *mut lua_State) -> c_int {
    // SAFETY: Lua calls this metamethod with a valid state `l` and exactly three arguments below.
    unsafe { lua_settop(l, 3) };
    // SAFETY: slot 2 exists after `lua_settop(l, 3)`.
    let key_is_string = unsafe { lua_type(l, 2) } == LUA_TSTRING;
    // SAFETY: slot 3 exists.
    if key_is_string && unsafe { is_untraced_function(l, 3) } {
        // SAFETY: upvalue 1 is the table name string pushed by `install_into`.
        let table = unsafe { string_at(l, lua_upvalueindex(1)) };
        // SAFETY: slot 2 holds a string (checked above).
        let name = unsafe { string_at(l, 2) };
        // t k v -> t k closure
        // SAFETY: the function is on top of the stack.
        unsafe { push_traced(l, &full_name(&table, &name)) };
    }
    // SAFETY: the table at 1, the key at 2 and the value on top.
    unsafe { lua_rawset(l, 1) };
    0
}

/// Wraps `sc4app` (now and for every later command) and the [`TRACED_TEST`] entries of
/// `sc4test` on the state `l`. Idempotent. Returns the number of `sc4app` fields seen.
///
/// # Safety
/// `l` is a valid Lua 5.0 state, not running.
pub unsafe fn install_into(l: *mut lua_State) -> usize {
    // SAFETY: the caller guarantees `l` is a valid state.
    let n = unsafe { wrap_all(l, "sc4app") };
    for e in TRACED_TEST {
        // SAFETY: `l` is valid.
        unsafe { wrap_field(l, "sc4test", e) };
    }
    // SAFETY: `l` is valid.
    let top = unsafe { lua_gettop(l) };
    // SAFETY: the name is a NUL-terminated literal.
    unsafe { lua_pushstring(l, c"sc4app".as_ptr()) };
    // SAFETY: the key was just pushed.
    unsafe { lua_gettable(l, LUA_GLOBALSINDEX) };
    // SAFETY: the global was just pushed on top.
    let is_table = unsafe { lua_type(l, -1) } == LUA_TTABLE;
    // SAFETY: the value is on top; the metatable query only pushes when there is one.
    if is_table && unsafe { lua_getmetatable(l, -1) } == 0 {
        // SAFETY: `l` is valid.
        unsafe { lua_newtable(l) };
        // SAFETY: the NUL-terminated literal is the key.
        unsafe { lua_pushstring(l, c"__newindex".as_ptr()) };
        // SAFETY: the NUL-terminated literal is the upvalue.
        unsafe { lua_pushstring(l, c"sc4app".as_ptr()) };
        // SAFETY: one upvalue is on top of the stack.
        unsafe { lua_pushcclosure(l, newindex, 1) };
        // SAFETY: the metatable at -3, the key at -2 and the closure on top.
        unsafe { lua_rawset(l, -3) };
        // SAFETY: the metatable is on top, the table below it.
        unsafe { lua_setmetatable(l, -2) };
    }
    // SAFETY: `top` was read from this state.
    unsafe { lua_settop(l, top) };
    n
}

#[cfg(test)]
mod tests;
