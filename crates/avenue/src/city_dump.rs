//! City state dump for the test kernel (`dump`, `expect same`, `save_reload` directives).
//! A test tool, not a translation of any existing function. It walks the live city through the same interfaces the reference dump reads and writes the same e2e dump format, so a port dump and a reference dump compare line by line.
//! Records the reference dump does not have yet come after the shared records and use new record kinds: `city`, `sim`, `mayor`, `advice`, `reward`, `history`, `network`, `lot`, `cell`. The comparison tooling knows their key fields.
//! Determinism: every collection is written in a fixed order (map key, sorted type, sorted cell), floats in `%.9g`, hex lowercase. Nothing here reads a clock or mutates the city.

use av_iface::prelude::ctx;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::rc::Rc;

use crate::thread_state::THREAD_STATE;
use av_iface::app::CityInterface;
use av_iface::lib_api::OccupantInterface;
use av_iface::sim::PollutionSimulator_PollutionType;
use av_iface::sim::SimGridInterface;
use framework::cast::*;

/// Occupant type of automata (cars, pedestrians). This is presentation, so the dump leaves it out.
pub const AUTOMATON_TYPE: u32 = 0xc7cc_75f1;

/// Network type values accepted by `PlaceNetwork`: 0..12, so 13 in total.
pub const NETWORK_TYPE_COUNT: u32 = 13;

/// What to write beyond the original's records.
#[derive(Clone, Copy, Debug)]
pub struct DumpOptions {
    /// `city`, `sim`, `network`, `lot` records (port only until av_e2e.c learns them).
    pub extended: bool,
    /// One `cell X Z ...` line per non-empty cell (zone, network types, occupant count). Large:
    /// use it to locate a difference a grid hash reported.
    pub cells: bool,
}

impl Default for DumpOptions {
    fn default() -> Self {
        Self { extended: true, cells: false }
    }
}

// ---------------------------------------------------------------------------------------------
// FNV-1a 64 (av_e2e.c fnv_init/fnv).

pub const FNV_INIT: u64 = 0xcbf2_9ce4_8422_2325;

pub fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A grid cell type and its little-endian bytes (the original is `x86_64`: the row bytes it hashes
/// are the little-endian values).
pub trait GridCell: Copy {
    const NAME: &'static str;
    fn put(self, out: &mut Vec<u8>);
}
macro_rules! grid_cell {
    ($($t:ty => $n:literal),*) => {$(
        impl GridCell for $t {
            const NAME: &'static str = $n;
            fn put(self, out: &mut Vec<u8>) { out.extend_from_slice(&self.to_le_bytes()); }
        }
    )*};
}
grid_cell!(u8 => "u8", i8 => "i8", u16 => "u16", i16 => "i16", u32 => "u32", i32 => "i32", f32 => "f32");

/// `%.9g` of C (av_e2e.c prints every float this way).
pub fn fmt_g9(v: f32) -> String {
    let v = f64::from(v);
    if v.is_nan() {
        return if v.is_sign_negative() { "-nan".into() } else { "nan".into() };
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    if v == 0.0 {
        return if v.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    const P: i32 = 9;
    // Exponent after rounding to P significant digits.
    let e_str = format!("{:.*e}", (P - 1) as usize, v);
    let (mant, exp) = e_str.split_once('e').unwrap();
    let x: i32 = exp.parse().unwrap();
    if (-4..P).contains(&x) {
        let decimals = (P - 1 - x).max(0).wrap::<usize>();
        strip_zeros(&format!("{v:.decimals$}")).to_string()
    } else {
        let mant = strip_zeros(mant);
        let sign = if x < 0 { '-' } else { '+' };
        format!("{mant}e{sign}{:02}", x.abs())
    }
}

fn strip_zeros(s: &str) -> &str {
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { s }
}

/// Turns the `gridrow` records on or off for the dumps this thread writes (the dylib's
/// `g_gridrows`, av_e2e.c): `sc4test.dump` and `checkpoint` set it, the default dump stays as
/// it was.
pub fn set_gridrows(on: bool) {
    THREAD_STATE.with(|tls| tls.gridrows.set(on));
}

fn gridrows_on() -> bool {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.gridrows))
}

/// `\ngridrow NAME ROW HASH` per row of a grid (av_e2e.c `dump_gridrows`): ROW is the index of
/// the row of `GetGridData` (x), HASH the FNV-1a 64 of that row's bytes alone (fresh seed).
fn gridrow_lines(name: &str, rows: impl Iterator<Item = Vec<u8>>) -> String {
    let mut s = String::new();
    for (x, bytes) in rows.enumerate() {
        let _ = write!(s, "\ngridrow {name} {x} {:016x}", fnv(FNV_INIT, &bytes));
    }
    s
}

/// The FNV of a sim grid as [`grid_line`] writes it (the bytes of each row x, z contiguous), 0
/// when the grid is absent (av_e2e.c `grid_hash`, the per-step trace).
pub fn grid_hash<T: GridCell + 'static>(g: Option<&Rc<dyn SimGridInterface<T>>>) -> u64 {
    let Some(g) = g else { return 0 };
    let mut h = FNV_INIT;
    let mut buf = Vec::new();
    for row in g.get_grid_data().iter() {
        buf.clear();
        for v in row {
            v.get().put(&mut buf);
        }
        h = fnv(h, &buf);
    }
    h
}

/// `grid NAME TYPE XxZ HASH[ shape-mismatch]` of one sim grid (av_e2e.c `dump_grid)`: FNV of the
/// bytes of each row x of the grid's cells, z contiguous; `null` when the grid is absent.
pub fn grid_line<T: GridCell + 'static>(name: &str, g: Option<&Rc<dyn SimGridInterface<T>>>) -> String {
    let Some(g) = g else { return format!("grid {name} null") };
    let cx = g.get_tract_count_x();
    let cz = g.get_tract_count_z();
    let data = g.get_grid_data();
    let mut h = FNV_INIT;
    let mut buf = Vec::new();
    let mut bad = data.len().trunc::<i32>() != cx;
    for row in data.iter() {
        bad |= row.len().trunc::<i32>() != cz;
        buf.clear();
        for v in row {
            v.get().put(&mut buf);
        }
        h = fnv(h, &buf);
    }
    let mut line = format!("grid {name} {} {cx}x{cz} {h:016x}{}", T::NAME, if bad { " shape-mismatch" } else { "" });
    if grid_raw_wanted(name) {
        // Diagnostics (SC4E2E_GRIDRAW=name,...; av_e2e.c dump_grid): the bytes of each row x in hex.
        for x in 0..cx {
            buf.clear();
            for z in 0..cz {
                g.get_tract_value(x, z).put(&mut buf);
            }
            let hex = buf.iter().fold(String::new(), |mut h, b| {
                let _ = write!(h, "{b:02x}");
                h
            });
            let _ = write!(line, "\ngridraw {name} {x} {hex}");
        }
    }
    if gridrows_on() {
        let rows: Vec<Vec<u8>> = data
            .iter()
            .map(|row| {
                let mut b = Vec::new();
                for v in row {
                    v.get().put(&mut b);
                }
                b
            })
            .collect();
        line.push_str(&gridrow_lines(name, rows.into_iter()));
    }
    line
}

/// Whether `SC4E2E_GRIDRAW` (a comma list of grid names) asks for the raw rows of `name`.
fn grid_raw_wanted(name: &str) -> bool {
    std::env::var("SC4E2E_GRIDRAW").is_ok_and(|v| v.split(',').any(|n| n == name))
}

/// A grid built by the dumper itself (cell values in `[x][z]` order), same line format.
pub fn grid_line_of<T: GridCell>(name: &str, cx: i32, cz: i32, cell: impl Fn(i32, i32) -> T) -> String {
    let mut h = FNV_INIT;
    let mut buf = Vec::new();
    for x in 0..cx {
        buf.clear();
        for z in 0..cz {
            cell(x, z).put(&mut buf);
        }
        h = fnv(h, &buf);
    }
    format!("grid {name} {} {cx}x{cz} {h:016x}", T::NAME)
}

// ---------------------------------------------------------------------------------------------
// The dump.

struct OccWalk {
    by_type: BTreeMap<u32, i64>,
    /// (x, z) -> OR of 1 << network type, for network occupants.
    net_cells: BTreeMap<(u32, u32), u16>,
    /// network type -> occupant count.
    net_types: BTreeMap<u32, i64>,
    /// (x, z) -> occupant count (non-automata) whose position falls in the cell.
    occ_cells: BTreeMap<(i32, i32), u32>,
    cell_w: (f32, f32),
    /// Diagnostics (`SC4E2E_OCCRAW=1`, av_e2e.c `occ_cb)`: one `occraw` line per occupant.
    raw: Option<String>,
}

fn occ_cb(occ: &Rc<dyn OccupantInterface>, ctx: *mut c_void) -> bool {
    // SAFETY: ctx is the &mut OccWalk dump_city passes to IterateOccupants, alive for the call.
    let w = unsafe { &mut *(ctx.cast::<OccWalk>()) };
    let t = occ.get_type();
    if t == AUTOMATON_TYPE {
        return true;
    }
    *w.by_type.entry(t).or_insert(0) += 1;
    let mut p = [0f32; 3];
    occ.get_position(&mut p);
    if let Some(r) = w.raw.as_mut() {
        use std::fmt::Write as _;
        let _ = writeln!(r, "occraw {t:08x} {:.3} {:.3} {:.3}", p[0], p[1], p[2]);
    }
    if w.cell_w.0 > 0.0 && w.cell_w.1 > 0.0 {
        let cell = ((p[0] / w.cell_w.0).floor().trunc_sat::<i32>(), (p[2] / w.cell_w.1).floor().trunc_sat::<i32>());
        *w.occ_cells.entry(cell).or_insert(0) += 1;
    }
    if let Some(n) = occ.as_network_occupant() {
        let (mut x, mut z) = (0u32, 0u32);
        n.get_occupied_cell(&mut x, &mut z);
        let mut bits = 0u16;
        for ty in 0..NETWORK_TYPE_COUNT {
            if n.is_of_type(av_iface::networks::NetworkManager_eNetworkType(ty)) {
                bits |= 1 << ty;
                *w.net_types.entry(ty).or_insert(0) += 1;
            }
        }
        *w.net_cells.entry((x, z)).or_insert(0) |= bits;
    }
    true
}

/// Writes one month block of `city` (`month index` .. `end index`) into `out`.
/// Mirrors av_e2e.c `dump()` record by record, then the extended records.
pub fn dump_city(city: &Rc<dyn CityInterface>, index: i32, opts: DumpOptions, out: &mut String) {
    let w = |out: &mut String, s: String| {
        out.push_str(&s);
        out.push('\n');
    };
    w(out, format!("month {index}"));

    // Date: the simulator's current date, as read by `get_sim_date`.
    match city.get_simulator().and_then(|s| s.get_sim_date()) {
        Some(d) => {
            w(out, format!("date {:04}-{:02}-{:02} day={}", d.year(), d.month(), d.day_of_month(), d.day_number()));
        }
        None => w(out, "date none".into()),
    }

    // Budget.
    if let Some(b) = city.get_budget_simulator() {
        w(out, format!("funds {}", b.get_total_funds()));
        let tot: [(&str, i64); 9] = [
            ("ytd_income", b.get_ytd_income()),
            ("est_income", b.get_est_income()),
            ("ytd_expenses", b.get_ytd_expenses()),
            ("est_expenses", b.get_est_expenses()),
            ("month_expense", b.get_total_monthly_expense()),
            ("year_expense", b.get_total_yearly_expense()),
            ("month_income", b.get_total_monthly_income()),
            ("year_income", b.get_total_yearly_income()),
            ("tax_income", b.get_tax_income()),
        ];
        for (n, v) in tot {
            w(out, format!("budget {n} {v}"));
        }
        // Departments in map key order (a map from key to department budget).
        for (key, d) in departments(&b) {
            w(
                out,
                format!(
                    "dept {key:08x} id={:08x} ideal={} expenses={} income={} spending={}",
                    d.get_department_id().cast_unsigned(),
                    d.get_ideal_monthly_funding(),
                    d.get_total_expenses(),
                    d.get_total_income(),
                    d.get_total_spending()
                ),
            );
            let mut items = Vec::new();
            d.get_all_line_items(&mut items);
            for li in items {
                w(
                    out,
                    format!(
                        "line {key:08x} {:08x} type={} full={} current={} income={}",
                        li.get_id().cast_unsigned(),
                        li.get_type().0.cast_signed(),
                        li.get_full_expenses(),
                        li.get_current_expenses(),
                        li.get_income()
                    ),
                );
            }
        }
    } else {
        w(out, "funds none".into());
    }

    // Demand map in key order.
    if let Some(dem) = city.get_demand_simulator() {
        if let Some(ds) = av_sim::demand_simulator::DemandSimulator::concrete(&dem) {
            for (key, d) in ds.demands.borrow().iter() {
                w(
                    out,
                    format!(
                        "demand {key:08x} supply={} demand={} active={}",
                        fmt_g9(d.query_supply_value()),
                        fmt_g9(d.query_demand_value()),
                        fmt_g9(d.query_active_demand_value())
                    ),
                );
            }
        } else {
            w(out, "warn demand-map-not-reachable".into());
        }
    }

    let res = city.get_residential_simulator();
    if let Some(r) = &res {
        w(out, format!("population {}", r.get_population()));
    }

    // Grids, in av_e2e.c's order.
    if let Some(c) = city.get_crime_simulator() {
        w(out, grid_line("crime", c.get_crime_grid().as_ref()));
    }
    if let Some(p) = city.get_pollution_simulator() {
        for t in 0..4u32 {
            w(
                out,
                grid_line(&format!("pollution{t}"), p.get_pollution_grid(PollutionSimulator_PollutionType(t)).as_ref()),
            );
        }
    }
    if let Some(lv) = city.get_land_value_simulator() {
        w(out, grid_line("landvalue_intrinsic", lv.get_intrinsic_land_value_map().as_ref()));
        w(out, grid_line("landvalue_total", lv.get_total_land_value_map().as_ref()));
    }
    if let Some(p) = city.get_plumbing_simulator() {
        w(out, grid_line("water", p.get_watered_grid().as_ref()));
    }
    if let Some(p) = city.get_power_simulator() {
        w(out, grid_line("power", p.get_powered_grid().as_ref()));
    }
    if let Some(t) = city.get_traffic_simulator() {
        w(out, grid_line("traffic_air", t.get_air_polluting_traffic_map().as_ref()));
        w(out, grid_line("traffic_commercial", t.get_commercial_traffic_map().as_ref()));
        w(out, grid_line("traffic_congestion", t.get_congestion_map().as_ref()));
        w(out, grid_line("traffic_triplength", t.get_trip_length_map().as_ref()));
    }
    let zone_grid = city.get_zone_manager().and_then(|z| z.get_zone_grid());
    w(out, grid_line("zone", zone_grid.as_ref()));
    if let Some(r) = &res {
        let (mut a, mut b, mut c) = (None, None, None);
        r.get_population_grids(&mut a, &mut b, &mut c);
        w(out, grid_line("respop1", a.as_ref()));
        w(out, grid_line("respop2", b.as_ref()));
        w(out, grid_line("respop3", c.as_ref()));
    }
    if let Some(t) = city.get_terrain() {
        let (tx, tz) = (t.cell_count_x(), t.cell_count_z());
        let mut h = FNV_INIT;
        let mut rows: Vec<Vec<u8>> = Vec::new();
        for x in 0..=tx {
            let mut row = Vec::new();
            for z in 0..=tz {
                let b = t.get_altitude_at_vertex(x, z).to_le_bytes();
                h = fnv(h, &b);
                row.extend_from_slice(&b);
            }
            rows.push(row);
        }
        let mut line = format!("grid terrain_altitude f32 {}x{} {h:016x}", tx + 1, tz + 1);
        if gridrows_on() {
            line.push_str(&gridrow_lines("terrain_altitude", rows.into_iter()));
        }
        w(out, line);
    }

    // Occupants by type (IterateOccupants with null bounds = the whole city).
    let mut walk = OccWalk {
        by_type: BTreeMap::new(),
        net_cells: BTreeMap::new(),
        net_types: BTreeMap::new(),
        occ_cells: BTreeMap::new(),
        cell_w: (city.cell_width_x(), city.cell_width_z()),
        raw: std::env::var_os("SC4E2E_OCCRAW").map(|_| String::new()),
    };
    if let Some(om) = city.get_occupant_manager() {
        om.iterate_occupants(occ_cb, (&raw mut walk).cast::<c_void>(), None, None, 0);
    }
    let mut total = 0i64;
    for (t, n) in &walk.by_type {
        w(out, format!("occupants {t:08x} {n}"));
        total += n;
    }
    w(out, format!("occupants total {total}"));
    if let Some(r) = walk.raw.take() {
        out.push_str(&r);
    }

    if opts.extended {
        dump_extended(&**city, &walk, out);
    }
    // The cells option does not depend on `extended` (sc4test's `cell(x, z)` asks for cells
    // only; inside dump_extended its probe read every cell as empty, D6).
    if opts.cells {
        let (cx, cz) = (city.cell_count_x(), city.cell_count_z());
        for x in 0..cx {
            for z in 0..cz {
                let zone = zone_grid.as_ref().map_or(0, |g| g.get_tract_value(x, z));
                let net = walk.net_cells.get(&(x.cast_unsigned(), z.cast_unsigned())).copied().unwrap_or(0);
                let occ = walk.occ_cells.get(&(x, z)).copied().unwrap_or(0);
                if zone != 0 || net != 0 || occ != 0 {
                    w(out, format!("cell {x} {z} zone={zone} net={net:04x} occ={occ}"));
                }
            }
        }
    }
    w(out, format!("end {index}"));
}

/// The departments of a budget simulator, by map key. The map is not on the interface:
/// the concrete budget simulator is read directly; another implementer falls back to the
/// groups and their department budgets, keyed by department ID.
fn departments(
    b: &Rc<dyn av_iface::sim::BudgetSimulatorInterface>,
) -> Vec<(u32, Rc<dyn av_iface::sim::DepartmentBudgetInterface>)> {
    if let Some(bs) = av_sim::budget_simulator::BudgetSimulator::concrete(b) {
        return bs.departments.borrow().iter().map(|(k, d)| (*k, d.clone())).collect();
    }
    let mut groups = Vec::new();
    b.get_all_groups(&mut groups);
    let mut m = BTreeMap::new();
    for g in groups {
        let mut v = Vec::new();
        b.get_department_budgets_in_group(g.id, &mut v);
        for d in v {
            m.insert(d.get_department_id().cast_unsigned(), d);
        }
    }
    m.into_iter().collect()
}

fn dump_extended(city: &dyn CityInterface, walk: &OccWalk, out: &mut String) {
    let w = |out: &mut String, s: String| {
        out.push_str(&s);
        out.push('\n');
    };
    let (cx, cz) = (city.cell_count_x(), city.cell_count_z());
    w(
        out,
        format!(
            "city size {cx}x{cz} type={} established={}",
            city.get_city_size_type(),
            i32::from(city.get_established())
        ),
    );

    // Simulator summaries.
    if let Some(s) = city.get_simulator() {
        w(
            out,
            format!(
                "sim simulator speed={} paused={} any_paused={}",
                s.get_sim_speed(),
                i32::from(s.is_paused()),
                i32::from(s.is_any_paused())
            ),
        );
    }
    if let Some(p) = city.get_power_simulator() {
        w(
            out,
            format!(
                "sim power production={} consumption={} requirement={} plants={} powered={} unpowered={}",
                p.get_monthly_production(),
                p.get_monthly_consumption(),
                p.get_monthly_requirement(),
                p.get_power_plant_count(),
                p.get_powered_consumer_count(),
                p.get_unpowered_consumer_count()
            ),
        );
    }
    if let Some(p) = city.get_plumbing_simulator() {
        w(
            out,
            format!(
                "sim plumbing capacity={} consumed={} demand={} pipes={} watered={} unwatered={}",
                p.get_water_production_capacity(),
                p.get_water_consumed(),
                p.get_water_demand(),
                p.get_num_pipes(),
                p.get_num_watered_buildings(),
                p.get_num_unwatered_buildings()
            ),
        );
    }
    if let Some(c) = city.get_crime_simulator() {
        w(out, format!("sim crime average={} monthly={}", c.get_average_crime(), c.get_monthly_crime_count()));
    }
    if let Some(l) = city.get_land_value_simulator() {
        w(out, format!("sim landvalue average={}", l.get_average_land_value()));
    }
    if let Some(r) = city.get_residential_simulator() {
        w(
            out,
            format!(
                "sim residential eq={} hq={} le={}",
                fmt_g9(r.get_global_eq()),
                fmt_g9(r.get_global_hq()),
                r.get_global_le()
            ),
        );
    }

    dump_mayor_state(city, out);

    // Networks: count per type and the per-cell type mask as a grid.
    for (t, n) in &walk.net_types {
        w(out, format!("network {t} {n}"));
    }
    w(
        out,
        grid_line_of::<u16>("network_types", cx, cz, |x, z| {
            walk.net_cells.get(&(x.cast_unsigned(), z.cast_unsigned())).copied().unwrap_or(0)
        }),
    );

    // Lots, sorted by location.
    if let Some(lm) = city.get_lot_manager() {
        let mut lots = Vec::new();
        lm.get_lots_in_cell_rect(&mut lots, 0, 0, cx - 1, cz - 1, false);
        let mut rows: Vec<(i32, i32, String)> = lots
            .iter()
            .map(|l| {
                let (mut x, mut z) = (0, 0);
                l.get_location(&mut x, &mut z);
                let (mut sx, mut sz) = (0u8, 0u8);
                l.get_size(&mut sx, &mut sz);
                let cfg = l.get_lot_configuration().map_or(0, |c| c.get_id().cast_unsigned());
                (
                    x,
                    z,
                    format!(
                        "lot {x} {z} size={sx}x{sz} config={cfg:08x} zone={} state={} facing={} flags={:08x} power={}",
                        l.get_zone_type(),
                        l.get_state().0.cast_signed(),
                        l.get_facing(),
                        l.get_flags().cast_unsigned(),
                        i32::from(l.get_has_power())
                    ),
                )
            })
            .collect();
        rows.sort();
        rows.dedup();
        w(out, format!("lots total {}", rows.len()));
        for (_, _, s) in rows {
            w(out, s);
        }
    }
}

/// The records of what the mayor sees (the original's dump writes the same ones):
/// `mayor rating=R max=V min=V` (the aura simulator's rating and its extremes),
/// `advice ADVISOR GUID priority=P` per current advice of every advisor, `reward GUID state=S` per
/// conditional (reward) building with the first byte of its status, and `history ID count=N
/// day=D value=V` per history of the warehouse with its last record (no `day`/`value` when empty).
/// Ids in `%08x`, every list sorted by its ids as unsigned numbers.
fn dump_mayor_state(city: &dyn CityInterface, out: &mut String) {
    if let Some(a) = city.get_aura_simulator() {
        let mut p = av_iface::GridPoint::default();
        let max = a.get_max_mayor_rating(&mut p);
        let min = a.get_min_mayor_rating(&mut p);
        let _ = writeln!(out, "mayor rating={} max={max} min={min}", a.get_mayor_rating());
    }
    if let Some(sys) = city.get_advisor_system() {
        let mut rows: Vec<(u32, u32, i32)> = Vec::new();
        for (id, adv) in sys.get_advisors() {
            for key in adv.get_current_advices().keys() {
                rows.push((id.cast_unsigned(), key.0.get_guid().cast_unsigned(), key.0.get_priority()));
            }
        }
        rows.sort_unstable();
        for (id, guid, pri) in rows {
            let _ = writeln!(out, "advice {id:08x} {guid:08x} priority={pri}");
        }
    }
    if let Some(civ) = city.get_civic_building_simulator()
        && let Some(c) = av_sim::civic_building_simulator::CivicBuildingSimulator::concrete(&civ)
    {
        for (guid, state) in c.conditional_states() {
            let _ = writeln!(out, "reward {guid:08x} state={state}");
        }
    }
    if let Some(hw) = city.get_history_warehouse()
        && let Some(h) = av_city::history_warehouse::HistoryWarehouse::concrete(&hw)
    {
        for (id, count, last) in h.last_records() {
            match last {
                Some((day, value)) => {
                    let _ = writeln!(out, "history {id:08x} count={count} day={day} value={value}");
                }
                None => {
                    let _ = writeln!(out, "history {id:08x} count={count}");
                }
            }
        }
    }
}

/// The dump of the current city (`SL::spCity`), or None when no city is loaded.
pub fn dump_current_city(index: i32, opts: DumpOptions) -> Option<String> {
    let city = ctx().try_city()?;
    let mut s = String::new();
    dump_city(&city, index, opts, &mut s);
    Some(s)
}

// ---------------------------------------------------------------------------------------------
// Parsed dumps and the cheap invariants of the test kernel design (section 4).

/// One month block: records by key (the comparator's key rule) plus their order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub month: i32,
    pub records: BTreeMap<String, String>,
    pub order: Vec<String>,
}

/// Leading fields that identify a record (must match `KEY_FIELDS` of `tools/e2e_compare.py`).
pub fn key_fields(kind: &str) -> usize {
    match kind {
        "budget" | "dept" | "demand" | "grid" | "occupants" | "sim" | "network" | "city" | "lots" | "reward"
        | "history" => 2,
        "line" | "lot" | "cell" | "gridrow" | "advice" => 3,
        _ => 1,
    }
}

/// Splits a dump into month blocks (lines before the first `month` go to block -1).
pub fn parse_dump(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut cur = Block { month: -1, ..Default::default() };
    for line in text.lines().filter(|l| !l.is_empty()) {
        let parts: Vec<&str> = line.split(' ').collect();
        if parts[0] == "month" {
            if !cur.records.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
            cur.month = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(-1);
        }
        let n = key_fields(parts[0]).min(parts.len());
        let mut key = parts[..n].join(" ");
        if cur.records.contains_key(&key) {
            let mut i = 2;
            while cur.records.contains_key(&format!("{key}#{i}")) {
                i += 1;
            }
            key = format!("{key}#{i}");
        }
        cur.records.insert(key.clone(), line.to_string());
        cur.order.push(key);
    }
    if !cur.records.is_empty() {
        blocks.push(cur);
    }
    blocks
}

impl Block {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.records.get(key).map(std::string::String::as_str)
    }
    /// `funds N`.
    pub fn funds(&self) -> Option<i64> {
        self.get("funds")?.split(' ').nth(1)?.parse().ok()
    }
    /// The `day=` field of the date record.
    pub fn day_number(&self) -> Option<u32> {
        self.get("date")?.split(' ').find_map(|f| f.strip_prefix("day="))?.parse().ok()
    }
    /// `cell X Z ...` of the cells option, if the dump has it.
    pub fn cell(&self, x: i32, z: i32) -> Option<&str> {
        self.get(&format!("cell {x} {z}"))
    }
}

/// Record differences between two blocks, ignoring the `month`/`end` index lines (a dump taken
/// at another moment of the same state has another index). Empty = same state.
pub fn diff_blocks(a: &Block, b: &Block) -> Vec<String> {
    let skip = |k: &str| k == "month" || k == "end";
    let mut d = Vec::new();
    for k in a.order.iter().filter(|k| !skip(k)) {
        match b.records.get(k) {
            None => d.push(format!("missing in b: {}", a.records[k])),
            Some(v) if *v != a.records[k] => d.push(format!("{k}: a: {} | b: {v}", a.records[k])),
            _ => {}
        }
    }
    for k in b.order.iter().filter(|k| !skip(k)) {
        if !a.records.contains_key(k) {
            d.push(format!("extra in b: {}", b.records[k]));
        }
    }
    d
}

/// Invariant failure: a message for the case report.
pub type Check = Result<(), String>;

/// `expect same` / dump(A) == `dump(save_reload(A))` / dump(load X) == dump(load X).
pub fn check_same(a: &Block, b: &Block) -> Check {
    let d = diff_blocks(a, b);
    if d.is_empty() { Ok(()) } else { Err(format!("{} difference(s); first: {}", d.len(), d[0])) }
}

/// Date never goes back; with `paused`, it does not move.
pub fn check_date(before: &Block, after: &Block, paused: bool) -> Check {
    let (a, b) = (before.day_number().ok_or("no date in before")?, after.day_number().ok_or("no date in after")?);
    if b < a {
        return Err(format!("date went back: day {a} -> {b}"));
    }
    if paused && b != a {
        return Err(format!("date moved while paused: day {a} -> {b}"));
    }
    Ok(())
}

/// While paused: `funds_after` == `funds_before` - cost (PlaceNetwork/PlaceZone/Demolish return
/// the cost in result 0).
pub fn check_cost(before: &Block, after: &Block, cost: i64) -> Check {
    let (a, b) = (before.funds().ok_or("no funds in before")?, after.funds().ok_or("no funds in after")?);
    if a - cost != b {
        return Err(format!("funds {a} - cost {cost} = {} but funds are {b}", a - cost));
    }
    Ok(())
}

/// After Demolish of the cell rect [x1..=x2] x [z1..=z2]: no zone, network or occupant there.
/// Needs a dump with `DumpOptions::cells`.
pub fn check_demolished(after: &Block, x1: i32, z1: i32, x2: i32, z2: i32) -> Check {
    if !after.order.iter().any(|k| k.starts_with("cell ")) && !after.records.contains_key("city size") {
        return Err("the dump has no cell records (DumpOptions::cells)".into());
    }
    for x in x1.min(x2)..=x1.max(x2) {
        for z in z1.min(z2)..=z1.max(z2) {
            if let Some(c) = after.cell(x, z) {
                return Err(format!("demolished cell not empty: {c}"));
            }
        }
    }
    Ok(())
}

/// After `PlaceNetwork` of type `net` along a straight segment: every cell has that network bit. The dump's `net=`
/// field has one bit per network, 16 in all; a `net` past them is an error, whatever the cells.
pub fn check_network_cells(after: &Block, net: u32, cells: &[(i32, i32)]) -> Check {
    let Some(bit) = 1u16.checked_shl(net) else {
        return Err(format!("network {net} is outside the dump's 16 network bits"));
    };
    for &(x, z) in cells {
        let c = after.cell(x, z).ok_or_else(|| format!("cell {x} {z} empty, expected network {net}"))?;
        let bits = c
            .split(' ')
            .find_map(|f| f.strip_prefix("net="))
            .and_then(|h| u16::from_str_radix(h, 16).ok())
            .unwrap_or(0);
        if bits & bit == 0 {
            return Err(format!("cell {x} {z} has no network {net}: {c}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
