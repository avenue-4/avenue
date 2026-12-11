//! The mayor robot's sensors (`scenarios/lua/mayor.lua`, `scenarios/play/mayor.lua`): Rust-only `sc4test` entries that read the game's own simulators through their interfaces, so the robot
//! can decide like a player looking at the data views (coverage, congestion) and the soak cases can check their invariants (resident size, frames drawn, wall clock).
//! The robot's decisions are logged and turned into a fixed script by `tools/sc4mayor2script.py`; only that fixed script runs in both binaries.
//! Entries:
//! - `grid(name, x, z)` -> value: `GetCellValue` of the named grid at cell (x, z), nil + reason without a city or a grid.
//! - `grid_stat(name [, x1, z1, x2, z2])` -> max, `max_x`, `max_z`, avg: the cells of the inclusive rectangle (default the whole city), the first maximum in x-major order.
//! - `draws()` -> draws, vertices, presents: what reached the null render sink so far (the 3D draw path, animated models included, runs above it); nil with the wgpu driver.
//! - `automata()` -> vehicles, pedestrians, aircraft, watercraft: `GetAutomataCount` of the vehicle, pedestrian, aircraft and watercraft managers; the animated models the 3D view draws. nil + reason without a city.
//! - `rss()` -> resident size of this process in MB.
//! - `wall()` -> seconds since the epoch on the real clock (the deterministic mode fixes the `time()` the scripts' os.time may read).
//! - `disaster(id, x, z)` -> bool: `GetDisasterManager(id)`, then `AttemptDisasterStart(x, z)` (what the disaster menu's tool does on a map click); nil + reason without the manager. Ids: fire 0x621cda33, the effect disasters (tornado...) 0x6a7b4397, earthquake 0x42963812 (crates/av-disasters).
//! - `plant(x1, z1 [, x2, z2])` -> trees planted: for each cell of the rectangle, `GetBestFloraTypeForLocation` at the cell centre and `AddNewFloraOccupantAt(type, {x, 0, z}, false)`; the robot's fallback when the flora tool is not reachable from the UI.
//!   Grid names: `fire` (fire protection grid), `police` (police power grid), `congestion` (congestion map), `crime` (crime grid), `water` (watered grid), `powered` (powered grid), `school` and `health` (school and hospital average grade maps, f32).
//!   The brain: [`mind`] (the mind map and the game's facts it depends on), [`route`] (A* and the straight drags), [`plan`] (the town, the districts and the monthly rules), [`read`] (the city read into a mind map) and [`bind`] (the `sc4test.mayor_*` entries the hands call).

pub mod bind;
#[cfg(test)]
mod brain_tests;
pub mod mind;
pub mod plan;
pub mod read;
pub mod route;

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::ffi::c_int;
use std::rc::Rc;

use av_iface::sim::SimGridInterface;
use framework::cast::*;
use lua50_sys::*;

use crate::lua::{Ret, arg_num, arg_str, guarded, nil_msg};

thread_local! {
    /// The kernel's null driver (set by Kernel::boot without SC4TEST_GPU), for `draws()`.
    static NULL_DRIVER: RefCell<Option<Rc<graphic::wgpu_driver::NullDriver>>> = const { RefCell::new(None) };
}

/// Remembers the kernel's null driver for `draws()`.
pub fn set_null_driver(d: Option<Rc<graphic::wgpu_driver::NullDriver>>) {
    NULL_DRIVER.with(|c| *c.borrow_mut() = d);
}

/// The grid names `grid`/`grid_stat` understand.
pub const GRID_NAMES: [&str; 8] = ["fire", "police", "congestion", "crime", "water", "powered", "school", "health"];

/// One simulator grid, by cell type.
pub enum Grid {
    U8(Rc<dyn SimGridInterface<u8>>),
    F32(Rc<dyn SimGridInterface<f32>>),
}

impl Grid {
    fn cell(&self, x: i32, z: i32) -> f64 {
        match self {
            Grid::U8(g) => f64::from(g.get_cell_value(x, z)),
            Grid::F32(g) => f64::from(g.get_cell_value(x, z)),
        }
    }
}

/// The grid `name` of the current city: Err(reason) for an unknown name, no city or no grid.
pub fn grid_of(name: &str) -> Result<Grid, String> {
    if !GRID_NAMES.contains(&name) {
        return Err(format!("unknown grid {name:?} (one of {})", GRID_NAMES.join(" ")));
    }
    let city = ctx().try_city().ok_or("no city")?;
    let none = || format!("no {name} grid");
    Ok(match name {
        "fire" => {
            Grid::U8(city.get_fire_protection_simulator().and_then(|s| s.get_fire_protection_grid()).ok_or_else(none)?)
        }
        "police" => Grid::U8(city.get_police_simulator().and_then(|s| s.get_police_power_grid()).ok_or_else(none)?),
        "congestion" => Grid::U8(city.get_traffic_simulator().and_then(|s| s.get_congestion_map()).ok_or_else(none)?),
        "crime" => Grid::U8(city.get_crime_simulator().and_then(|s| s.get_crime_grid()).ok_or_else(none)?),
        "water" => Grid::U8(city.get_plumbing_simulator().and_then(|s| s.get_watered_grid()).ok_or_else(none)?),
        "powered" => Grid::U8(city.get_power_simulator().and_then(|s| s.get_powered_grid()).ok_or_else(none)?),
        "school" => {
            Grid::F32(city.get_residential_simulator().and_then(|s| s.get_school_average_grade_map()).ok_or_else(none)?)
        }
        _ => Grid::F32(
            city.get_residential_simulator().and_then(|s| s.get_hospital_average_grade_map()).ok_or_else(none)?,
        ),
    })
}

/// Max (first in x-major order), its cell, and the average of `f` over the inclusive rectangle,
/// clipped to `0..w` x `0..h`. None when the clipped rectangle is empty.
pub fn scan(rect: (i32, i32, i32, i32), w: i32, h: i32, f: impl Fn(i32, i32) -> f64) -> Option<(f64, i32, i32, f64)> {
    let (x1, z1) = (rect.0.min(rect.2).max(0), rect.1.min(rect.3).max(0));
    let (x2, z2) = (rect.0.max(rect.2).min(w - 1), rect.1.max(rect.3).min(h - 1));
    if x1 > x2 || z1 > z2 {
        return None;
    }
    let (mut best, mut bx, mut bz, mut sum, mut n) = (f64::NEG_INFINITY, x1, z1, 0.0, 0u32);
    for x in x1..=x2 {
        for z in z1..=z2 {
            let v = f(x, z);
            if v > best {
                (best, bx, bz) = (v, x, z);
            }
            sum += v;
            n += 1;
        }
    }
    Some((best, bx, bz, sum / f64::from(n)))
}

/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_grid(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    let name = unsafe { arg_str(l, 1) };
    // SAFETY: `l` is the live Lua state this entry was called with.
    let x = unsafe { arg_num(l, 2) };
    // SAFETY: `l` is the live Lua state this entry was called with.
    let z = unsafe { arg_num(l, 3) };
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            let (Some(name), Some(x), Some(z)) = (name, x, z) else { return nil_msg("grid(name, x, z)") };
            let city = ctx().try_city();
            let (w, h) = city.map_or((0, 0), |c| (c.cell_count_x(), c.cell_count_z()));
            let (x, z) = (x.trunc_sat::<i32>(), z.trunc_sat::<i32>());
            if x < 0 || z < 0 || x >= w || z >= h {
                return nil_msg("outside the city");
            }
            match grid_of(&name) {
                Ok(g) => vec![Ret::Num(g.cell(x, z))],
                Err(e) => nil_msg(e),
            }
        })
    }
}

/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_grid_stat(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    let name = unsafe { arg_str(l, 1) };
    // SAFETY: `l` is the live Lua state this entry was called with.
    let r: Vec<Option<f64>> = (2..=5).map(|i| unsafe { arg_num(l, i) }).collect();
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            let Some(name) = name else { return nil_msg("grid_stat(name [, x1, z1, x2, z2])") };
            let g = match grid_of(&name) {
                Ok(g) => g,
                Err(e) => return nil_msg(e),
            };
            let Some(city) = ctx().try_city() else { return nil_msg("no city") };
            let (w, h) = (city.cell_count_x(), city.cell_count_z());
            let rect = match r.as_slice() {
                [Some(a), Some(b), Some(c), Some(d)] => {
                    ((*a).trunc_sat::<i32>(), (*b).trunc_sat::<i32>(), (*c).trunc_sat::<i32>(), (*d).trunc_sat::<i32>())
                }
                _ => (0, 0, w - 1, h - 1),
            };
            match scan(rect, w, h, |x, z| g.cell(x, z)) {
                Some((m, x, z, avg)) => {
                    vec![Ret::Num(m), Ret::Num(f64::from(x)), Ret::Num(f64::from(z)), Ret::Num(avg)]
                }
                None => nil_msg("empty rectangle"),
            }
        })
    }
}

/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_draws(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe {
        guarded(l, || {
            let c = NULL_DRIVER.with(|d| d.borrow().as_ref().map(|d| d.with_state(|g| g.dev.sink.counts)));
            match c {
                Some(c) => vec![
                    Ret::Num(c.draws.to_f64_lossy()),
                    Ret::Num(c.vertices.to_f64_lossy()),
                    Ret::Num(c.presents.to_f64_lossy()),
                ],
                None => nil_msg("not the null driver"),
            }
        })
    }
}

/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_automata(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe {
        guarded(l, || {
            if ctx().try_city().is_none() {
                return nil_msg("no city");
            }
            let n = |m: Option<Rc<dyn av_iface::automata_api::AutomataManagerInterface>>| {
                m.map_or(-1.0, |m| f64::from(m.get_automata_count()))
            };
            vec![
                Ret::Num(n(ctx().try_vehicle_manager())),
                Ret::Num(n(ctx().try_pedestrian_manager())),
                Ret::Num(n(ctx().try_aircraft_manager())),
                Ret::Num(n(ctx().try_watercraft_manager())),
            ]
        })
    }
}

/// `csi()` (port only): the city situation indicators' state: the situations advisor's current
/// advices, the automata the situation manager tracks for an indicator, the indicator maximum, and
/// whether indicators are shown (1/0). Nil without a city.
///
/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_csi(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe {
        guarded(l, || {
            let Some(city) = ctx().try_city() else {
                return nil_msg("no city");
            };
            let Some(csm) = city.get_city_situation_manager() else {
                return nil_msg("no city situation manager");
            };
            let advices = ctx()
                .try_advisor_system()
                .and_then(|s| s.get_advisor(29))
                .map_or(-1.0, |a| a.get_current_advices_nonconst().len().to_f64_lossy());
            vec![
                Ret::Num(advices),
                Ret::Num(f64::from(csm.get_tracked_automata_count())),
                Ret::Num(f64::from(csm.get_max_csi())),
                Ret::Num(f64::from(u8::from(csm.get_csi_visible()))),
            ]
        })
    }
}

/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_rss(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe { guarded(l, || vec![Ret::Num(crate::rss_mb().to_f64_lossy())]) }
}

/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_wall(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe {
        guarded(l, || {
            let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
            vec![Ret::Num(s)]
        })
    }
}

/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_disaster(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    let id = unsafe { arg_num(l, 1) };
    // SAFETY: `l` is the live Lua state this entry was called with.
    let x = unsafe { arg_num(l, 2) };
    // SAFETY: `l` is the live Lua state this entry was called with.
    let z = unsafe { arg_num(l, 3) };
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            let (Some(id), Some(x), Some(z)) = (id, x, z) else { return nil_msg("disaster(id, x, z)") };
            if ctx().try_city().is_none() {
                return nil_msg("no city");
            }
            let Some(layer) = ctx().try_disaster_layer() else { return nil_msg("no disaster layer") };
            let Some(m) = layer.get_disaster_manager(id.trunc_sat::<u32>()) else {
                return nil_msg(format!("no disaster manager {:08x}", id.trunc_sat::<u32>()));
            };
            vec![Ret::Bool(m.attempt_disaster_start_at(x.trunc_sat::<i32>(), z.trunc_sat::<i32>()))]
        })
    }
}

/// # Safety
/// `l` must be the live Lua state the interpreter called this entry with.
pub unsafe extern "C" fn l_plant(l: *mut lua_State) -> c_int {
    // SAFETY: `l` is the live Lua state this entry was called with.
    let r: Vec<Option<f64>> = (1..=4).map(|i| unsafe { arg_num(l, i) }).collect();
    // SAFETY: `l` is the live Lua state this entry was called with.
    unsafe {
        guarded(l, move || {
            let (Some(x1), Some(z1)) = (r[0], r[1]) else { return nil_msg("plant(x1, z1 [, x2, z2])") };
            let (x2, z2) = (r[2].unwrap_or(x1), r[3].unwrap_or(z1));
            let Some(f) = ctx().try_city().and_then(|c| c.get_flora_simulator()) else { return nil_msg("no city") };
            let mut n = 0;
            for x in (x1.min(x2).trunc_sat::<i32>())..=(x1.max(x2).trunc_sat::<i32>()) {
                for z in (z1.min(z2).trunc_sat::<i32>())..=(z1.max(z2).trunc_sat::<i32>()) {
                    let (wx, wz) = (x.to_f32_lossy() * 16.0 + 8.0, z.to_f32_lossy() * 16.0 + 8.0);
                    let mut score = 0.0f32;
                    let t = f.get_best_flora_type_for_location(wx, wz, &mut score).cast_unsigned();
                    if t == 0 || !f.is_flora_type_valid(t) {
                        continue;
                    }
                    let mut pos = [wx, 0.0, wz];
                    if f.add_new_flora_occupant_at(t, &mut pos, false).is_some() {
                        n += 1;
                    }
                }
            }
            vec![Ret::Num(f64::from(n))]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The congestion rule of mayor.lua upgrades the road at the grid's hottest cell: the first
    /// maximum in x-major order, and the average over the clipped rectangle.
    #[test]
    fn scan_finds_the_first_maximum_and_the_average() {
        let f = |x: i32, z: i32| if (x, z) == (2, 1) || (x, z) == (3, 0) { 9.0 } else { 1.0 };
        let (m, x, z, avg) = scan((0, 0, 3, 1), 4, 4, f).unwrap();
        assert_eq!((m, x, z), (9.0, 2, 1));
        assert!((avg - (6.0 + 18.0) / 8.0).abs() < 1e-9);
        // Clipped to the city; reversed corners are the same rectangle.
        assert_eq!(scan((5, 5, -2, -2), 2, 2, |_, _| 3.0), Some((3.0, 0, 0, 3.0)));
        assert_eq!(scan((7, 7, 9, 9), 4, 4, f), None);
    }

    /// Without a city every grid answers a reason (the robot then skips the rule).
    #[test]
    fn grids_without_a_city_or_with_an_unknown_name() {
        assert!(grid_of("nope").err().unwrap().starts_with("unknown grid"));
        for n in GRID_NAMES {
            assert_eq!(grid_of(n).err().as_deref(), Some("no city"), "{n}");
        }
    }
}
