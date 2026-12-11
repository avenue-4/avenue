//! The brain's Lua entries (`sc4test.mayor_*`, scenarios/lua/mayor.lua is the caller):
//! - `mayor_begin{seed=, x1=, z1=, x2=, z2= (the work area, optional), lots={{role=, name=, w=, d=}, ...}}`
//!   -> true: a new brain (one per process: the robot plays one city at a time).
//! - `mayor_plan{month=, fire_x=, fire_z=}` -> { action, ... }: the city read again
//!   ([`super::read::read_mind`]) and this month's actions in order. An action is a table:
//!   `id`, `kind` ("net", "zone", "lot", "tax", "bond", "funding", "reenter"), `cause`, and per
//!   kind `net x1 z1 x2 z2 edge` / `zone x1 z1 x2 z2` / `role name x z x2 z2 facing` / `rate` /
//!   `n` / `f` (a reenter has none).
//! - `mayor_done(id, ok [, why])`: the hands' verdict on an action.
//! - `mayor_map()` -> the ASCII minimap of the city as last read, with the plan's names.
//! - `mayor_metrics()` -> { pop, zoned, `zoned_powered`, `zoned_lots`, `lots_access_game`,
//!   `lots_access_known`, `lots_frontage`, conns, `conn_month`, dR, dC, dI, funds } of a fresh read.
//! - `mayor_site(kind [, w, d])` -> x1, z1, x2, z2, facing: a site for an exploration action
//!   (`Brain::site`).
//! - `mayor_districts()` -> { {name, kind, x1, z1, x2, z2}, ... }.
//! - `mayor_notes()` -> the brain's notes of the last plan (one per line).
//! - `mayor_conns()` -> the drivable neighbour connections.

use std::cell::RefCell;
use std::ffi::{CStr, c_int};

use framework::cast::*;
use lua50_sys::*;

use super::mind::{Mind, Rect};
use super::plan::{Act, Action, Brain, Input, LotSpec, metrics};
use crate::lua::{Ret, arg_num, arg_str, guarded, nil_msg};

thread_local! {
    static BRAIN: RefCell<Option<Brain>> = const { RefCell::new(None) };
    static LAST: RefCell<Option<Mind>> = const { RefCell::new(None) };
}

unsafe fn abs_index(l: *mut lua_State, idx: c_int) -> c_int {
    // SAFETY: the caller passes a live Lua state.
    unsafe { if idx < 0 { lua_gettop(l) + idx + 1 } else { idx } }
}

/// Pushes `t[key]` of the table at `idx`; its Lua type.
// One stack walk on the caller's live state: the pushes, reads and pops form a single contract.
#[allow(clippy::multiple_unsafe_ops_per_block)]
unsafe fn push_field(l: *mut lua_State, idx: c_int, key: &CStr) -> c_int {
    // SAFETY: the caller passes a live Lua state with the table at `idx`.
    unsafe {
        let t = abs_index(l, idx);
        if lua_type(l, t) != LUA_TTABLE {
            lua_pushnil(l);
            return LUA_TNIL;
        }
        lua_pushstring(l, key.as_ptr());
        lua_gettable(l, t);
        lua_type(l, -1)
    }
}

// One stack walk on the caller's live state: the pushes, reads and pops form a single contract.
#[allow(clippy::multiple_unsafe_ops_per_block)]
unsafe fn field_num(l: *mut lua_State, idx: c_int, key: &CStr) -> Option<f64> {
    // SAFETY: the caller passes a live Lua state with the table at `idx`.
    unsafe {
        let t = abs_index(l, idx);
        push_field(l, t, key);
        let v = arg_num(l, -1);
        lua_settop(l, -2);
        v
    }
}

// One stack walk on the caller's live state: the pushes, reads and pops form a single contract.
#[allow(clippy::multiple_unsafe_ops_per_block)]
unsafe fn field_str(l: *mut lua_State, idx: c_int, key: &CStr) -> Option<String> {
    // SAFETY: the caller passes a live Lua state with the table at `idx`.
    unsafe {
        let t = abs_index(l, idx);
        push_field(l, t, key);
        let v = arg_str(l, -1);
        lua_settop(l, -2);
        v
    }
}

fn num(v: impl Into<f64>) -> Ret {
    Ret::Num(v.into())
}

fn kv(k: &str, v: Ret) -> (String, Ret) {
    (k.to_string(), v)
}

/// One action as the hands read it.
pub(crate) fn action_ret(a: &Action) -> Ret {
    let mut v = vec![kv("id", num(a.id)), kv("cause", Ret::Str(a.cause.clone()))];
    match &a.act {
        Act::Net { net, a: p, b: q, edge } => {
            v.push(kv("kind", Ret::Str("net".into())));
            v.push(kv("net", Ret::Str(net.to_string())));
            v.extend([
                kv("x1", num(p.0)),
                kv("z1", num(p.1)),
                kv("x2", num(q.0)),
                kv("z2", num(q.1)),
                kv("edge", Ret::Bool(*edge)),
            ]);
        }
        Act::Zone { zone, rect } => {
            v.push(kv("kind", Ret::Str("zone".into())));
            v.push(kv("zone", num(*zone)));
            v.extend([kv("x1", num(rect.x1)), kv("z1", num(rect.z1)), kv("x2", num(rect.x2)), kv("z2", num(rect.z2))]);
        }
        Act::Lot { role, name, rect, facing } => {
            v.push(kv("kind", Ret::Str("lot".into())));
            v.push(kv("role", Ret::Str(role.clone())));
            v.push(kv("name", Ret::Str(name.clone())));
            v.extend([
                kv("x", num(rect.x1)),
                kv("z", num(rect.z1)),
                kv("x2", num(rect.x2)),
                kv("z2", num(rect.z2)),
                kv("facing", num(*facing)),
            ]);
        }
        Act::Tax { rate } => {
            v.push(kv("kind", Ret::Str("tax".into())));
            v.push(kv("rate", num(*rate)));
        }
        Act::Bond { n } => {
            v.push(kv("kind", Ret::Str("bond".into())));
            v.push(kv("n", num((*n).to_f64_lossy())));
        }
        Act::Funding { f } => {
            v.push(kv("kind", Ret::Str("funding".into())));
            v.push(kv("f", num(*f)));
        }
        Act::Reenter => v.push(kv("kind", Ret::Str("reenter".into()))),
    }
    Ret::Map(v)
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
// One callback body: the stack reads and the guarded call all run on the same state under the contract above.
#[allow(clippy::multiple_unsafe_ops_per_block)]
pub unsafe extern "C" fn l_mayor_begin(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe {
        let seed = field_num(l, 1, c"seed").unwrap_or(1.0).max(0.0).trunc_sat::<u64>();
        let r: Vec<Option<f64>> = [c"x1", c"z1", c"x2", c"z2"].iter().map(|k| field_num(l, 1, k)).collect();
        let area = match r.as_slice() {
            [Some(a), Some(b), Some(c), Some(d)] => Some(Rect::new(
                (*a).trunc_sat::<i32>(),
                (*b).trunc_sat::<i32>(),
                (*c).trunc_sat::<i32>(),
                (*d).trunc_sat::<i32>(),
            )),
            _ => None,
        };
        let mut lots = vec![];
        if push_field(l, 1, c"lots") == LUA_TTABLE {
            let t = lua_gettop(l);
            let mut i = 1;
            loop {
                lua_rawgeti(l, t, i);
                if lua_type(l, -1) != LUA_TTABLE {
                    lua_settop(l, -2);
                    break;
                }
                let e = lua_gettop(l);
                let role = field_str(l, e, c"role");
                let name = field_str(l, e, c"name");
                let w = field_num(l, e, c"w");
                let d = field_num(l, e, c"d");
                if let (Some(role), Some(name), Some(w), Some(d)) = (role, name, w, d) {
                    lots.push(LotSpec {
                        role,
                        name,
                        w: (w.trunc_sat::<i32>()).max(1),
                        d: (d.trunc_sat::<i32>()).max(1),
                    });
                }
                lua_settop(l, -2);
                i += 1;
            }
        }
        lua_settop(l, 1);
        guarded(l, move || {
            BRAIN.with(|b| *b.borrow_mut() = Some(Brain::new(seed, area, lots)));
            LAST.with(|m| *m.borrow_mut() = None);
            vec![Ret::Bool(true)]
        })
    }
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
// One callback body: the stack reads and the guarded call all run on the same state under the contract above.
#[allow(clippy::multiple_unsafe_ops_per_block)]
pub unsafe extern "C" fn l_mayor_plan(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe {
        let month = field_num(l, 1, c"month").unwrap_or(0.0).trunc_sat::<i32>();
        let fire = match (field_num(l, 1, c"fire_x"), field_num(l, 1, c"fire_z")) {
            (Some(x), Some(z)) => Some((x.trunc_sat::<i32>(), z.trunc_sat::<i32>())),
            _ => None,
        };
        guarded(l, move || {
            let m = match super::read::read_mind() {
                Ok(m) => m,
                Err(e) => return nil_msg(e),
            };
            let inp = Input { month, fire };
            let acts = BRAIN.with(|b| b.borrow_mut().as_mut().map(|br| br.decide(&m, &inp)));
            LAST.with(|x| *x.borrow_mut() = Some(m));
            match acts {
                None => nil_msg("no brain: mayor_begin first"),
                Some(v) => vec![Ret::List(v.iter().map(action_ret).collect())],
            }
        })
    }
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
// One callback body: the stack reads and the guarded call all run on the same state under the contract above.
#[allow(clippy::multiple_unsafe_ops_per_block)]
pub unsafe extern "C" fn l_mayor_done(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe {
        let id = arg_num(l, 1).unwrap_or(0.0).trunc_sat::<u32>();
        let ok = lua_toboolean(l, 2) != 0;
        let why = arg_str(l, 3).unwrap_or_default();
        guarded(l, move || {
            BRAIN.with(|b| {
                if let Some(br) = b.borrow_mut().as_mut() {
                    br.done(id, ok, &why);
                }
            });
            vec![Ret::Bool(true)]
        })
    }
}

/// The mind as last read, or a fresh read.
fn mind() -> Result<Mind, String> {
    if let Some(m) = LAST.with(|x| x.borrow().clone()) {
        return Ok(m);
    }
    super::read::read_mind()
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
pub unsafe extern "C" fn l_mayor_map(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe {
        guarded(l, || {
            let m = match super::read::read_mind() {
                Ok(m) => m,
                Err(e) => return nil_msg(e),
            };
            let s = BRAIN.with(|b| b.borrow().as_ref().map(|br| br.ascii(&m)));
            match s {
                Some(s) => vec![Ret::Str(s)],
                None => nil_msg("no brain: mayor_begin first"),
            }
        })
    }
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
pub unsafe extern "C" fn l_mayor_metrics(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe {
        guarded(l, || {
            let m = match super::read::read_mind() {
                Ok(m) => m,
                Err(e) => return nil_msg(e),
            };
            let k = metrics(&m);
            let conn_month = BRAIN.with(|b| b.borrow().as_ref().and_then(|br| br.conn_month));
            vec![Ret::Map(vec![
                kv("pop", num(k.pop)),
                kv("zoned", num(k.zoned.to_f64_lossy())),
                kv("zoned_powered", num(k.zoned_powered.to_f64_lossy())),
                kv("zoned_watered", num(k.zoned_watered.to_f64_lossy())),
                kv("zoned_lots", num(k.zoned_lots.to_f64_lossy())),
                kv("lots_access_game", num(k.lots_access_game.to_f64_lossy())),
                kv("lots_access_known", num(k.lots_access_known.to_f64_lossy())),
                kv("lots_frontage", num(k.lots_frontage.to_f64_lossy())),
                kv("conns", num(k.conns.to_f64_lossy())),
                kv(
                    "conn_month",
                    match conn_month {
                        Some(c) => num(c),
                        None => Ret::Nil,
                    },
                ),
                kv("dR", num(k.dr)),
                kv("dC", num(k.dc)),
                kv("dI", num(k.di)),
                kv("funds", num(k.funds)),
                kv("lots_developed", num(k.lots_developed.to_f64_lossy())),
                kv("lots_powered", num(k.lots_powered.to_f64_lossy())),
                kv("power_prod", num(k.power_prod)),
                kv("power_cons", num(k.power_cons)),
                kv("water_cap", num(k.water_cap)),
                kv("water_used", num(k.water_used)),
            ])]
        })
    }
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
// One callback body: the stack reads and the guarded call all run on the same state under the contract above.
#[allow(clippy::multiple_unsafe_ops_per_block)]
pub unsafe extern "C" fn l_mayor_site(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe {
        let kind = arg_str(l, 1).unwrap_or_default();
        let w = arg_num(l, 2).unwrap_or(1.0).trunc_sat::<i32>();
        let d = arg_num(l, 3).unwrap_or(1.0).trunc_sat::<i32>();
        guarded(l, move || {
            let m = match mind() {
                Ok(m) => m,
                Err(e) => return nil_msg(e),
            };
            let s = BRAIN.with(|b| b.borrow_mut().as_mut().and_then(|br| br.site(&m, &kind, w.max(1), d.max(1))));
            match s {
                Some((r, f)) => vec![num(r.x1), num(r.z1), num(r.x2), num(r.z2), num(f)],
                None => nil_msg(format!("no {kind} site")),
            }
        })
    }
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
pub unsafe extern "C" fn l_mayor_districts(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe {
        guarded(l, || {
            let v = BRAIN.with(|b| {
                b.borrow().as_ref().map_or_default(|br| {
                    br.districts
                        .iter()
                        .map(|d| {
                            Ret::Map(vec![
                                kv("name", Ret::Str(d.name.clone())),
                                kv("kind", Ret::Str(format!("{:?}", d.kind))),
                                kv("x1", num(d.rect.x1)),
                                kv("z1", num(d.rect.z1)),
                                kv("x2", num(d.rect.x2)),
                                kv("z2", num(d.rect.z2)),
                            ])
                        })
                        .collect::<Vec<_>>()
                })
            });
            vec![Ret::List(v)]
        })
    }
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
pub unsafe extern "C" fn l_mayor_notes(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe {
        guarded(l, || {
            let s = BRAIN.with(|b| b.borrow().as_ref().map_or_default(|br| br.log.join("\n")));
            vec![Ret::Str(s)]
        })
    }
}

/// Lua entry point of the mayor script function of the same name.
///
/// # Safety
///
/// `l` must be the live Lua state the interpreter passes to a registered C function.
pub unsafe extern "C" fn l_mayor_conns(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live state the interpreter passed to this callback.
    unsafe { guarded(l, || vec![num(super::read::drivable_connections().to_f64_lossy())]) }
}
