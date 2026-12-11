//! Robot probes used by the disaster scenario (`scenarios/diff/disasters.lua`) and `tools/sc4 robot`. Each entry has a same-named counterpart in the e2e harness with the same arguments and results, so one scenario can measure what a disaster or animated model does in both builds without looking at the screen.
//! Entries:
//! `invoke_disaster(id)` -> tool: triggers the disaster menu item for `id`: the torch for 0xa9de8784, otherwise an effect-disaster input control built from the exemplar {0x6534284a, 0x29b6c670, id}; then returns the class name of the current input control (as `tool()`); nil + reason without a city view.
//! `effects()` -> text: the effects manager's stats string ("Active effects: N/%d A/%d F/%d T/%d, decals: ..., particle systems: ..., total particles: %d, density: %f").
//! `disaster_state()` -> ongoing, locations, enabled: whether a disaster is ongoing, the disaster location count, and whether disasters are enabled.
//! `anim()` -> animated, `frame_sum`, models, `frame_hash`: walks every occupant's placeable object and its models, keeping those that expose the animated model interface (IID 0xa818edd8) and reading their frame. A frame that never changes between two reads is an animation that does not run (B0394).
//! `automata()` (`crate::mayor`) returns the same four automata manager counts in both builds.

use std::ffi::{c_int, c_void};
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{ModelInstanceInterface, OccupantInterface};
use framework::cast::*;
use lua50_sys::*;

use crate::lua::{Ret, arg_num, guarded, nil_msg};

/// The concrete city view, for its non-virtual `InvokeDisaster`.
fn view() -> Result<Rc<avenue::view3_d_win::View3DWin>, String> {
    let v = ctx().try_view3d().ok_or("no city view")?;
    avenue::view3_d_win::View3DWin::concrete(&v).ok_or_else(|| "the city view is not an SC4View3DWin".to_string())
}

/// Runs the `invoke_disaster` probe on the Lua state.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_invoke_disaster(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let id = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(id) = id else { return nil_msg("invoke_disaster(id)") };
            let v = match view() {
                Ok(v) => v,
                Err(e) => return nil_msg(e),
            };
            v.invoke_disaster(id.trunc_sat::<u32>());
            match crate::lua::current_tool() {
                Some(n) => vec![Ret::Str(n)],
                None => vec![Ret::Nil, Ret::Str("no input control".into())],
            }
        })
    }
}

/// Runs the `effects` probe on the Lua state.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_effects(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, || {
            let Some(m) = ctx().try_city().and_then(|c| c.get_effects_manager()) else {
                return nil_msg("no effects manager");
            };
            let mut s = framework::string::EngineString::new();
            m.get_stats_string(&mut s);
            vec![Ret::Str(s.as_str().to_string())]
        })
    }
}

/// Runs the `disaster_state` probe on the Lua state.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_disaster_state(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, || {
            if ctx().try_city().is_none() {
                return nil_msg("no city");
            }
            let Some(d) = ctx().try_disaster_layer() else { return nil_msg("no disaster layer") };
            vec![
                Ret::Num(f64::from(i32::from(d.is_a_disaster_ongoing()))),
                Ret::Num(d.get_disaster_location_count().to_f64_lossy()),
                Ret::Num(f64::from(i32::from(d.disasters_enabled()))),
            ]
        })
    }
}

#[derive(Default)]
struct Anim {
    animated: u64,
    frames: i64,
    models: u64,
    hash: u64,
}

/// FNV-1a over the frames in occupant order (the same fold as the dylib's).
fn fold(h: u64, v: i32) -> u64 {
    let mut h = if h == 0 { 0xcbf2_9ce4_8422_2325 } else { h };
    for b in v.to_le_bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
    }
    h
}

fn anim_cb(occ: &Rc<dyn OccupantInterface>, ctx: *mut c_void) -> bool {
    // SAFETY: ctx is the &mut Anim l_anim passes to IterateOccupants, alive for the call.
    let a = unsafe { &mut *(ctx.cast::<Anim>()) };
    let Some(p) = occ.get_placeable_object() else { return true };
    let n = p.get_model_count().max(0).wrap::<usize>();
    if n == 0 {
        return true;
    }
    let mut ms: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; n];
    let mut got = n.trunc::<u32>();
    p.get_models(&mut ms, &mut got);
    for m in ms.iter().take(got as usize).flatten() {
        a.models += 1;
        if let Some(an) = m.as_animated() {
            let f = an.get_frame();
            a.animated += 1;
            a.frames += i64::from(f);
            a.hash = fold(a.hash, f);
        }
    }
    true
}

/// Runs the `anim` probe on the Lua state.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_anim(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, || {
            let Some(om) = ctx().try_city().and_then(|c| c.get_occupant_manager()) else { return nil_msg("no city") };
            let mut a = Anim::default();
            om.iterate_occupants(anim_cb, (&raw mut a).cast::<c_void>(), None, None, 0);
            vec![
                Ret::Num(a.animated.to_f64_lossy()),
                Ret::Num(a.frames.to_f64_lossy()),
                Ret::Num(a.models.to_f64_lossy()),
                Ret::Str(format!("{:016x}", a.hash)),
            ]
        })
    }
}

/// One `netcell` line, with the sort key (z, x) the dylib sorts by.
struct NetCells {
    area: (i32, i32, i32, i32),
    lines: Vec<(u32, u32, String)>,
}

fn net_cells_cb(occ: &Rc<dyn OccupantInterface>, ctx: *mut c_void) -> bool {
    // SAFETY: ctx is the &mut NetCells l_net_cells passes to IterateOccupants, alive for the call.
    let w = unsafe { &mut *ctx.cast::<NetCells>() };
    if occ.get_type() == avenue::city_dump::AUTOMATON_TYPE {
        return true;
    }
    let Some(n) = occ.as_network_occupant() else { return true };
    let (mut x, mut z) = (0u32, 0u32);
    n.get_occupied_cell(&mut x, &mut z);
    let (x1, z1, x2, z2) = w.area;
    if (x.cast_signed()) < x1 || (x.cast_signed()) > x2 || (z.cast_signed()) < z1 || (z.cast_signed()) > z2 {
        return true;
    }
    let ty = (0..avenue::city_dump::NETWORK_TYPE_COUNT)
        .find(|&t| n.is_of_type(av_iface::networks::NetworkManager_eNetworkType(t)));
    let mut h = [0f32; 4];
    n.get_vertex_heights(&mut h);
    let mut flags = String::new();
    if occ.as_bridge_occupant().is_some() {
        flags.push('B');
    }
    if occ.as_network_tunnel_occupant().is_some() {
        flags.push('T');
    }
    if h[0] != h[1] || h[0] != h[2] || h[0] != h[3] {
        flags.push('S');
    }
    if flags.is_empty() {
        flags.push('-');
    }
    let name = ty.map_or("None", |t| crate::NETWORK_NAMES[t as usize]);
    w.lines.push((x, z, format!("netcell {x} {z} {name} {} {} {flags}\n", n.piece_id(), n.get_rotation())));
    true
}

/// `net_cells(x1, z1, x2, z2)` -> text: one `netcell x z type piece rot flags` line per network occupant whose occupied cell is in the box (corners in any order, inclusive), sorted by z, then x, then the line. The e2e harness's counterpart writes the same output. flags: B bridge, T tunnel, S slope (the 4 corner heights differ), `-` none.
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_net_cells(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let a: Vec<Option<f64>> = (1..=4).map(|i| unsafe { arg_num(l, i) }).collect();
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(v) = a.into_iter().collect::<Option<Vec<f64>>>() else {
                return nil_msg("net_cells(x1, z1, x2, z2)");
            };
            let Some(om) = ctx().try_city().and_then(|c| c.get_occupant_manager()) else { return nil_msg("no city") };
            let (a, b, c, d) =
                (v[0].trunc_sat::<i32>(), v[1].trunc_sat::<i32>(), v[2].trunc_sat::<i32>(), v[3].trunc_sat::<i32>());
            let mut w = NetCells { area: (a.min(c), b.min(d), a.max(c), b.max(d)), lines: Vec::new() };
            om.iterate_occupants(net_cells_cb, (&raw mut w).cast::<c_void>(), None, None, 0);
            w.lines.sort_by(|p, q| (p.1, p.0, &p.2).cmp(&(q.1, q.0, &q.2)));
            vec![Ret::Str(w.lines.into_iter().map(|l| l.2).collect())]
        })
    }
}

/// `checkpoint(name)` -> true, line: `checkpoint <name> tool=<class|none> modal=<0x%08x|none>
/// funds=<n> date=<yyyy-mm-dd>` plus one numbered dump block as `dump` (with the gridrow records).
/// The dylib's `sc4test_checkpoint` reads the same: the tool as `tool`, the modal window from the
/// window manager, funds from the budget simulator's total funds, the date from the dump's `date`
/// record (the simulator's date record).
///
/// # Safety
/// `l` must be the live Lua state the interpreter passed to this C function.
pub unsafe extern "C" fn l_checkpoint(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this function was called with.
    let name = unsafe { crate::lua::arg_str(l, 1) };
    // SAFETY: `l` is the live Lua state this function was called with.
    unsafe {
        guarded(l, move || {
            let Some(name) = name else { return nil_msg("checkpoint(name)") };
            let Some(city) = ctx().try_city() else { return nil_msg("no city") };
            crate::lua::write_dump(None);
            let modal = av_win::services::wm()
                .and_then(|m| m.get_modal_win())
                .map_or("none".to_string(), |m| format!("0x{:08x}", m.get_id()));
            let funds = city.get_budget_simulator().map_or(0, |b| b.get_total_funds());
            let date = city
                .get_simulator()
                .and_then(|s| s.get_sim_date())
                .map_or("none".to_string(), |d| format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day_of_month()));
            let tool = crate::lua::current_tool().unwrap_or_else(|| "none".into());
            vec![
                Ret::Bool(true),
                Ret::Str(format!("checkpoint {name} tool={tool} modal={modal} funds={funds} date={date}")),
            ]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frame fold is FNV-1a 64 over the little-endian i32s, as the dylib's `fnv()` (av_e2e.c).
    #[test]
    fn fold_is_fnv1a_over_le_bytes() {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for b in 7i32.to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
        assert_eq!(fold(0, 7), h);
        assert_ne!(fold(fold(0, 1), 2), fold(fold(0, 2), 1));
    }
}
