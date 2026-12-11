//! Runtime registry census for the Rust side: the half that the registry-census detector compares against the reference capture.
//! Enabled with `AVENUE_CENSUS=1` while a trace is open. Two points are captured, taken from inside the script's own Lua call, at the moment each call is made:
//! - `region`: the first `sc4app.LoadCity` call, before it runs (the region screen is up);
//! - `city`: the first `sc4test.dump` call, before it runs (a city is open).
//! Each writes `<dump dir>/census-<point>.txt` in a fixed line format (one item per line; the reader sorts and counts):
//! ```text
//! census <point> port
//! com <clsid>                        COM root director
//! service <id> prio=<p> class=-      framework services, descending (the class is not known
//!                                    behind `dyn Service`; the detector keys services on the ID)
//! tick <id> tprio=<p> class=-        the tick list
//! idle <id> class=-                  the idle list
//! msg <type> <rust type>             the message server's notification map, one line per listed target
//! msgstate lock=<n> delayed=<n>
//! msg1 <type> <rust type>            the v1 message server
//! lua <global> | lua <table>.<field> function globals and function fields of global tables
//!                                    (`sc4test` and `_G` left out)
//! ```
//! `<rust type>` is the `std::any::type_name` of the target (via `census_type_name`); the detector maps it to the reference class name.

use av_iface::prelude::ctx;
use std::cell::Cell;
use std::ffi::{CStr, c_int};
use std::fmt::Write as _;

use lua50_sys::*;

thread_local! {
    static DONE_REGION: Cell<bool> = const { Cell::new(false) };
    static DONE_CITY: Cell<bool> = const { Cell::new(false) };
}

fn enabled() -> bool {
    std::env::var("AVENUE_CENSUS").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// Called by the traced closure (`crate::trace`) before each traced call runs, with its traced name.
///
/// # Safety
/// `l` is the calling Lua state, inside a C function call.
pub unsafe fn on_call(l: *mut lua_State, name: &str) {
    if !crate::trace::active() || !enabled() {
        return;
    }
    let (flag, point) = match name {
        "LoadCity" => (&DONE_REGION, "region"),
        "sc4test.dump" => (&DONE_CITY, "city"),
        _ => return,
    };
    if flag.with(|f| f.replace(true)) {
        return;
    }
    let mut out = format!("census {point} port\n");
    write_registries(&mut out);
    // SAFETY: the caller's contract.
    unsafe { write_lua(&mut out, l) };
    let path = crate::lua::dump_dir().join(format!("census-{point}.txt"));
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&path, out);
}

/// A new traced run numbers its census points again (the dylib takes them once per process,
/// which is one scenario run).
pub fn reset() {
    DONE_REGION.with(|f| f.set(false));
    DONE_CITY.with(|f| f.set(false));
}

fn prio(busy: bool, v: impl FnOnce() -> i32) -> String {
    if busy { "?".into() } else { v().to_string() }
}

fn write_registries(out: &mut String) {
    let Some(fw) = ctx().try_fw() else {
        out.push_str("error no-framework\n");
        return;
    };
    fw.com().root_director().enum_class_objects(&mut |clsid, _| {
        let _ = writeln!(out, "com {clsid:08x}");
    });
    for s in fw.services_descending() {
        if s.is_busy() {
            out.push_str("error busy-service\n");
            continue;
        }
        let _ = writeln!(out, "service {:08x} prio={} class=-", s.service_id(), s.service_priority());
    }
    for s in fw.census_tick_list() {
        let busy = s.is_busy();
        let id = if busy { "????????".into() } else { format!("{:08x}", s.service_id()) };
        let _ = writeln!(out, "tick {id} tprio={} class=-", prio(busy, || s.service_tick_priority()));
    }
    for s in fw.census_idle_list() {
        let id = if s.is_busy() { "????????".into() } else { format!("{:08x}", s.service_id()) };
        let _ = writeln!(out, "idle {id} class=-");
    }
    match ctx().try_ms().and_then(|m| m.census_notifications()) {
        None => out.push_str("error no-message-server\n"),
        Some(map) => {
            for (t, targets) in map {
                for tg in targets {
                    let _ = writeln!(out, "msg1 {t:08x} {}", tg.census_type_name());
                }
            }
        }
    }
    let ms2 = ctx().try_ms2();
    match ms2.as_ref().and_then(|m| m.census_notifications()) {
        None => out.push_str("error no-message-server2\n"),
        Some((map, lock, delayed)) => {
            let _ = writeln!(out, "msgstate lock={lock} delayed={delayed}");
            for (t, targets) in map {
                for tg in targets {
                    let _ = writeln!(out, "msg {t:08x} {}", tg.census_type_name());
                }
            }
        }
    }
}

unsafe fn key_str(l: *mut lua_State, i: c_int) -> String {
    // SAFETY: `l` is a live state and `i` a valid stack index (the caller's contract).
    let p = unsafe { lua_tostring(l, i) };
    // SAFETY: the value at `i` is a string (checked by the caller), so `p` is a NUL-terminated string.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// The dylib's `census_lua`: `lua_next` over the globals, one level into global tables.
///
/// # Safety
/// `l` must be a valid Lua state, used from its owning thread.
unsafe fn write_lua(out: &mut String, l: *mut lua_State) {
    // SAFETY: `l` is a valid Lua state (caller contract).
    let top = unsafe { lua_gettop(l) };
    // SAFETY: `l` is a valid Lua state with room for one more stack slot.
    unsafe { lua_pushnil(l) };
    // SAFETY: `l` is valid; the stack holds the nil key pushed above (then the key of the previous step).
    while unsafe { lua_next(l, LUA_GLOBALSINDEX) } != 0 {
        // SAFETY: index -2 is the key `lua_next` just pushed.
        if unsafe { lua_type(l, -2) } == LUA_TSTRING {
            // SAFETY: the key at -2 is a string (checked just above).
            let k = unsafe { key_str(l, -2) };
            // SAFETY: index -1 is the value `lua_next` just pushed.
            let t = unsafe { lua_type(l, -1) };
            if t == LUA_TFUNCTION {
                let _ = writeln!(out, "lua {k}");
            } else if t == LUA_TTABLE && k != "sc4test" && k != "_G" {
                // SAFETY: `l` is valid with room for one more stack slot.
                unsafe { lua_pushnil(l) };
                // SAFETY: the table is at -2 under the nil key just pushed.
                while unsafe { lua_next(l, -2) } != 0 {
                    // SAFETY: -2 is the key `lua_next` just pushed.
                    let kt = unsafe { lua_type(l, -2) };
                    // SAFETY: -1 is the value `lua_next` just pushed.
                    let vt = unsafe { lua_type(l, -1) };
                    if kt == LUA_TSTRING && vt == LUA_TFUNCTION {
                        // SAFETY: the key at -2 is a string (checked just above).
                        let name = unsafe { key_str(l, -2) };
                        let _ = writeln!(out, "lua {k}.{name}");
                    }
                    // SAFETY: pops the value, keeping the key for the next `lua_next`.
                    unsafe { lua_settop(l, -2) };
                }
            }
        }
        // SAFETY: pops the value, keeping the key for the next `lua_next`.
        unsafe { lua_settop(l, -2) };
    }
    // SAFETY: restores the stack height recorded at entry.
    unsafe { lua_settop(l, top) };
}
