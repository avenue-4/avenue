//! Probes and switches of the parity cases, the scenarios that compare the port with a recorded run of the original
//! field by field:
//! - `automata_running(on)` -> previous: lets the automata run in the driven city (`true`) or holds them paused before
//!   every step (`false`, the default); the original's harness has the same two settings.
//! - `trace_steps([path])` -> path: from now on one `T` line per simulation step (`crate::step_trace`) to `path`
//!   (default `steps.T.txt` in the dump directory), the file emptied first.
//! - `trace_steps_check(original)` -> true, steps | nil, first difference: stops the trace and compares it with the
//!   original's `T` lines (`crate::step_trace::compare_with_original`).
//! - `agents(set)` -> agents: the simulator's agents of one set (0 to 10), in the order a simulation pass visits them,
//!   each as `name/flags/enabled` (flags in `%08x`, enabled 0 or 1), separated by spaces.
//! - `tie_neighbors(path, tag)`, `tie_deals_accept(path, tag, type, sel)`, `tie_create_connection(type, x, z, side)`:
//!   the neighbour probes of the runner's harness, with the same lines and summaries (below).

use std::cell::RefCell;
use std::ffi::c_int;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{
    NeighborConnectionInterface, NeighborDealInterface, NeighborsSimulator_ConnectionType, RegionalCityInterface,
};
use framework::cast::*;
use lua50_sys::*;

use crate::lua::{Ret, arg_num, arg_str, guarded, nil_msg};

thread_local! {
    /// The file `trace_steps` writes to while the trace runs.
    static TRACE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// `automata_running(on)`: see the module doc.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_automata_running(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let on = unsafe { lua_toboolean(l, 1) } != 0;
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let was = av_ui::simulator::e2e::automata_running();
            av_ui::simulator::e2e::set_automata_running(on);
            vec![Ret::Bool(was)]
        })
    }
}

/// `trace_steps([path])`: see the module doc.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_trace_steps(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let path = unsafe { arg_str(l, 1) };
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let path = path.map_or_else(|| crate::lua::dump_dir().join("steps.T.txt"), PathBuf::from);
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Err(e) = std::fs::write(&path, "") {
                return nil_msg(format!("{}: {e}", path.display()));
            }
            crate::step_trace::install(path.clone());
            TRACE.with(|t| *t.borrow_mut() = Some(path.clone()));
            vec![Ret::Str(path.display().to_string())]
        })
    }
}

/// `trace_steps_check(original)`: see the module doc.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_trace_steps_check(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let original = unsafe { arg_str(l, 1) };
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(port) = TRACE.with(|t| t.borrow_mut().take()) else {
                return nil_msg("trace_steps was not called");
            };
            crate::step_trace::uninstall();
            let Some(original) = original else { return nil_msg("trace_steps_check(original)") };
            let read = |p: &std::path::Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
            let texts = read(&port).and_then(|a| Ok((a, read(std::path::Path::new(&original))?)));
            match texts.and_then(|(a, b)| crate::step_trace::compare_with_original(&a, &b)) {
                Ok(n) => vec![Ret::Bool(true), Ret::Num(n.to_f64_lossy())],
                Err(e) => nil_msg(e),
            }
        })
    }
}

/// `agents(set)`: see the module doc.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_agents(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let set = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(set) = set.filter(|s| (0.0..=10.0).contains(s)) else { return nil_msg("agents(set 0..10)") };
            let Some(sim) = av_ui::simulator::Simulator::current() else { return nil_msg("no simulator") };
            let agents: Vec<String> = sim
                .agent_list(set.trunc_sat::<usize>())
                .iter()
                .map(|(_, name, flags, enabled)| format!("{name}/{flags:08x}/{}", i32::from(*enabled)))
                .collect();
            vec![Ret::Str(agents.join(" "))]
        })
    }
}

// ---------------------------------------------------------------------------------------------
// The neighbour probes. Lines appended to the file (`deal` = type amount last lastinc inc inc2 used cost flags):
//   pos <tag> <x> <z> <w> <h>                       the app's regional city (-1 -1 0 0 without one)
//   adj <tag> <x> <z> <established>                 GetAdjacentCities(include unestablished)
//   cty <tag> <x> <z> <established>                 GetConnectedCities(established only)
//   conn <tag> <type> <cx> <cz> <active> <ox> <oz>  GetAllConnections
//   deal <tag> ...                                  FindDealsAll
//   money <tag> <income> <expense>                  the total monthly deal income and expense

fn regional_city_line(kind: &str, tag: &str, rc: &Rc<dyn RegionalCityInterface>) -> String {
    let (mut x, mut z) = (0, 0);
    rc.get_position(&mut x, &mut z);
    format!("{kind} {tag} {x} {z} {}", i32::from(rc.get_established()))
}

fn connection_line(tag: &str, c: &Rc<dyn NeighborConnectionInterface>) -> String {
    let (mut cx, mut cz, mut ox, mut oz) = (0, 0, 0, 0);
    c.get_connection_cell(&mut cx, &mut cz);
    c.get_region_cell_on_other_side_of_connection(&mut ox, &mut oz);
    format!("conn {tag} {} {cx} {cz} {} {ox} {oz}", c.get_type(), i32::from(c.get_is_active()))
}

fn deal_line(tag: &str, d: &Rc<dyn NeighborDealInterface>) -> String {
    format!(
        "deal {tag} {} {} {} {} {} {} {} {} {}",
        d.get_type(),
        d.get_amount(),
        d.get_last_amount(),
        d.get_last_inc_amount(),
        d.get_inc_amount(),
        d.get_inc_amount2(),
        d.get_amount_used(),
        d.get_cost(),
        d.get_flags()
    )
}

fn append(path: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| format!("open failed: {e}"))
}

/// `tie_neighbors(path, tag)` -> `pos=X,Z size=WxH adj=N connected=N conns=N deals=N income=N expense=N`: appends
/// the neighbour state of the open city to `path` (default `neighbors.txt`; counts -1 without a neighbours simulator).
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_tie_neighbors(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let path = unsafe { arg_str(l, 1) }.unwrap_or_else(|| "neighbors.txt".into());
    // SAFETY: `l` is the live Lua state this function was called with.
    let tag = unsafe { arg_str(l, 2) }.unwrap_or_else(|| "-".into());
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(city) = ctx().try_city() else { return nil_msg("no city") };
            let (mut px, mut pz, mut w, mut h) = (-1, -1, 0, 0);
            if let Some(rc) = ctx().try_sc4().and_then(|a| a.get_regional_city()) {
                rc.get_position(&mut px, &mut pz);
                rc.get_city_size(&mut w, &mut h);
            }
            let mut out = format!("pos {tag} {px} {pz} {w} {h}\n");
            let (mut nadj, mut ncty, mut ncon, mut ndeal, mut inc, mut exp) = (-1, -1, -1, -1, 0, 0);
            if let Some(ns) = city.get_neighbors_simulator() {
                let mut cities = Vec::new();
                ns.get_adjacent_cities(&mut cities, true);
                nadj = cities.len().trunc::<i32>();
                for rc in &cities {
                    let _ = writeln!(out, "{}", regional_city_line("adj", &tag, rc));
                }
                cities.clear();
                ns.get_connected_cities(&mut cities, false);
                ncty = cities.len().trunc::<i32>();
                for rc in &cities {
                    let _ = writeln!(out, "{}", regional_city_line("cty", &tag, rc));
                }
                let mut conns = Vec::new();
                ns.get_all_connections(&mut conns);
                ncon = conns.len().trunc::<i32>();
                for c in &conns {
                    let _ = writeln!(out, "{}", connection_line(&tag, c));
                }
                let mut deals = Vec::new();
                ns.find_deals_all(&mut deals);
                ndeal = deals.len().trunc::<i32>();
                for d in &deals {
                    let _ = writeln!(out, "{}", deal_line(&tag, d));
                }
                inc = ns.get_total_monthly_neighbor_deal_income();
                exp = ns.get_total_monthly_neighbor_deal_expense();
                let _ = writeln!(out, "money {tag} {inc} {exp}");
            }
            if let Err(e) = append(&path, &out) {
                return nil_msg(e);
            }
            vec![Ret::Str(format!(
                "pos={px},{pz} size={w}x{h} adj={nadj} connected={ncty} conns={ncon} deals={ndeal} income={inc} expense={exp}"
            ))]
        })
    }
}

/// `tie_deals_accept(path, tag, type, sel)` -> `propose=B propositions=N accepted=B inc=N amount=N`: what the
/// neighbour budget window does when it opens and the player picks entry `sel` (default 1) of one deal's combo.
/// The propositions (`ProposeDeals`, marking the deals dirty) are written as `deal <tag>.prop ...`; the first of
/// type `type` (1 = any, 0 = none) is accepted: its maximum (`max <tag> <type> <amount %.6f>`), `Activate`, the
/// combo's step (a tenth of the maximum, truncated) as its increment and `step x sel` as its amount, then its
/// `deal <tag> ...` line.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_tie_deals_accept(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let path = unsafe { arg_str(l, 1) }.unwrap_or_else(|| "neighbors.txt".into());
    // SAFETY: `l` is the live Lua state this function was called with.
    let tag = unsafe { arg_str(l, 2) }.unwrap_or_else(|| "-".into());
    // SAFETY: `l` is the live Lua state this function was called with.
    let want = unsafe { arg_num(l, 3) }.map_or(0, |v| v.trunc_sat::<i64>().trunc::<u32>());
    // SAFETY: `l` is the live Lua state this function was called with.
    let sel = unsafe { arg_num(l, 4) }.map_or(1, f64::trunc_sat::<i32>);
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(ns) = ctx().try_city().and_then(|c| c.get_neighbors_simulator()) else {
                return nil_msg("no city");
            };
            let mut deals = Vec::new();
            let ok = ns.propose_deals(&mut deals, true);
            let ptag = format!("{tag}.prop");
            let (mut out, mut accepted, mut amount, mut inc) = (String::new(), false, -1, -1);
            for d in &deals {
                let _ = writeln!(out, "{}", deal_line(&ptag, d));
                let t = d.get_type().cast_unsigned();
                if want != 0 && (want == 1 || t == want) && !accepted {
                    let across = d.get_city_on_other_side_of_connection();
                    let max = ns.get_deal_max_amount(t.cast_signed(), across.as_ref());
                    let _ = writeln!(out, "max {tag} {t} {max:.6}");
                    d.activate();
                    inc = max.trunc_sat::<i32>() / 10;
                    d.set_inc_amount(inc);
                    d.set_amount(inc.wrapping_mul(sel));
                    amount = d.get_amount();
                    accepted = true;
                    let _ = writeln!(out, "{}", deal_line(&tag, d));
                }
            }
            if let Err(e) = append(&path, &out) {
                return nil_msg(e);
            }
            vec![Ret::Str(format!(
                "propose={} propositions={} accepted={} inc={inc} amount={amount}",
                i32::from(ok),
                deals.len(),
                i32::from(accepted)
            ))]
        })
    }
}

/// `tie_create_connection(type, x, z, side)` -> `create=B has=B`: the neighbours simulator's `CreateConnection`, as
/// the network tool's placement does after the player confirms the neighbour-connection dialog, then
/// `HasConnection`. Types: road 2, power line 4, pipe 5; (x, z) is the cell just outside the border.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_tie_create_connection(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with (for each argument read).
    let args = [1, 2, 3, 4].map(|i| unsafe { arg_num(l, i) });
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(ns) = ctx().try_city().and_then(|c| c.get_neighbors_simulator()) else {
                return nil_msg("no city");
            };
            let [t, x, z, side] = args.map(|a| a.map_or(0, f64::trunc_sat::<i32>));
            let kind = NeighborsSimulator_ConnectionType(t.cast_unsigned());
            let created = ns.create_connection(kind, x, z, side != 0);
            let has = ns.has_connection(kind, x, z);
            vec![Ret::Str(format!("create={} has={}", i32::from(created), i32::from(has)))]
        })
    }
}
