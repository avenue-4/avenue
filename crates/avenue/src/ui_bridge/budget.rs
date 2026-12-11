//! The city's numbers: `budget`, `demand`, `city.growth` and `graphs`, with the budget's calls.
//!
//! These change once a month, so they are read every few frames into a cache the frames copy from.

use std::cell::RefCell;

use av_iface::prelude::ctx;
use av_iface::{BudgetSimulatorInterface, Percentage};
use avenue_ui::state::{BudgetLine, BudgetState, DemandBar, DemandGroup, GraphState, LoanState};
use avenue_ui::{BudgetKind, LoanAction, UiCall, UiStateSnapshot};
use framework::cast::*;

use super::game::{DEMAND_REGION, demand_fraction};
use crate::view3_d_win::View3DWin;

/// Frames between two reads of the budget and the demand.
const BUDGET_FRAMES: u32 = 30;
/// Frames between two reads of the graphs' history.
const GRAPH_FRAMES: u32 = 150;
/// The highest tax rate the budget window offers, in percent.
const TAX_MAX: f32 = 20.0;
/// What one click on a department's funding stepper moves, in percent.
const FUND_STEP: f32 = 5.0;
/// A department is flagged as underfunded below this funding, in percent.
const LOW_FUNDING: f32 = 90.0;
/// How many times the bond increment the bank offers.
const LOAN_FACTORS: [i64; 4] = [1, 5, 10, 20];
/// How many graph definitions are looked for in the game's resources (the classic buttons hold one byte).
const GRAPH_INSTANCES: u32 = 64;
/// Points of the graphs: the months behind and the current one.
const GRAPH_MONTHS: u32 = 12;

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

// ---- The pure side: what the numbers become -----------------------------------------------------------------------

/// One of the 12 tax types the budget simulator keeps.
struct TaxRow {
    /// The simulator's tax type.
    ty: i32,
    label: &'static str,
    /// `res`, `com` or `ind`.
    zone: &'static str,
}

const TAX_ROWS: [TaxRow; 12] = [
    TaxRow { ty: 0, label: "Residential §", zone: "res" },
    TaxRow { ty: 1, label: "Residential §§", zone: "res" },
    TaxRow { ty: 2, label: "Residential §§§", zone: "res" },
    TaxRow { ty: 3, label: "Commercial services §", zone: "com" },
    TaxRow { ty: 4, label: "Commercial services §§", zone: "com" },
    TaxRow { ty: 5, label: "Commercial services §§§", zone: "com" },
    TaxRow { ty: 6, label: "Commercial offices §§", zone: "com" },
    TaxRow { ty: 7, label: "Commercial offices §§§", zone: "com" },
    TaxRow { ty: 8, label: "Farms", zone: "ind" },
    TaxRow { ty: 9, label: "Dirty industry", zone: "ind" },
    TaxRow { ty: 10, label: "Manufacturing", zone: "ind" },
    TaxRow { ty: 11, label: "High-tech", zone: "ind" },
];

/// The tax type each zone's overview line shows: the classic income window's.
const ZONE_SHOWN: [(&str, &str, i32); 3] =
    [("res", "Residential", 1), ("com", "Commercial", 4), ("ind", "Industrial", 10)];

/// The tax types a call's line id stands for: `tax-N` is one type, a zone id (`res`, `com`, `ind`) all of its types.
fn tax_targets(id: &str) -> Vec<i32> {
    if let Some(ty) = id.strip_prefix("tax-").and_then(|n| n.parse::<i32>().ok()) {
        return TAX_ROWS.iter().filter(|r| r.ty == ty).map(|r| r.ty).collect();
    }
    TAX_ROWS.iter().filter(|r| r.zone == id).map(|r| r.ty).collect()
}

/// A rate in percent, to a tenth (the classic spinner's resolution).
fn tenth(rate: f32) -> f32 {
    (rate * 10.0).round() / 10.0
}

/// The rate one click on a tax stepper gives: a tenth of a percent a step, within 0..=20.
fn step_tax(rate: f32, delta: i32) -> f32 {
    let tenths = (rate * 10.0).round() + delta.clamp(-100, 100).to_f32_lossy();
    (tenths / 10.0).clamp(0.0, TAX_MAX)
}

/// The funding one click on a department's stepper gives: the next multiple of 5 points in its direction, from 0 to
/// what the department allows.
fn step_funding(percent: f32, delta: i32, max: f32) -> f32 {
    let now = percent / FUND_STEP;
    let steps = (if delta < 0 { now.ceil() } else { now.floor() }) + delta.clamp(-100, 100).to_f32_lossy();
    (steps * FUND_STEP).clamp(0.0, max.max(0.0))
}

/// The monthly income of a tax type: what its taxable value brings at the rate.
fn monthly_tax(taxable: i64, rate: f32) -> i64 {
    (taxable.to_f64_lossy() * f64::from(rate) / 1200.0).round().trunc_sat::<i64>()
}

/// The icon of a department, from its name.
fn department_icon(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let has = |w: &str| n.contains(w);
    if has("police") {
        "c-police"
    } else if has("fire") {
        "c-fire"
    } else if has("health") {
        "c-health"
    } else if has("educ") || has("school") {
        "c-edu"
    } else if has("mass") || has("transit") || has("bus") {
        "c-bus"
    } else if has("transport") || has("road") {
        "c-road"
    } else if has("power") {
        "c-power"
    } else if has("util") || has("water") {
        "c-utilities"
    } else if has("garbage") || has("waste") {
        "c-garbage"
    } else if has("park") || has("recreation") {
        "c-park"
    } else {
        "c-budget"
    }
}

/// The loans the bank offers: the bond increment times a few factors, none above what is left to borrow or the
/// size of one bond.
fn loan_offers(increment: i64, left_to_borrow: i64, bond_limit: i64) -> Vec<i64> {
    if increment <= 0 {
        return Vec::new();
    }
    let cap = left_to_borrow.min(bond_limit);
    let mut offers: Vec<i64> = LOAN_FACTORS.iter().map(|f| f * increment).filter(|a| *a <= cap).collect();
    offers.dedup();
    offers
}

/// The amount of a `loan-N` id.
fn loan_amount(id: &str) -> Option<i64> {
    id.strip_prefix("loan-")?.parse().ok().filter(|a| *a > 0)
}

/// How long a loan lasts, as shown.
fn term_text(months: i32) -> String {
    match months {
        m if m > 0 && m % 12 == 0 => format!("{} years", m / 12),
        m => format!("{m} months"),
    }
}

/// What is left of a loan, as shown.
fn left_text(years: i32, months: i32) -> String {
    match (years, months) {
        (0, 0) => "due this month".to_owned(),
        (0, m) => format!("{m} months left"),
        (y, 0) => format!("{y} years left"),
        (y, m) => format!("{y} years {m} months left"),
    }
}

/// The fiscal period as shown: `Fiscal year 2015, September`.
fn period_text(year: i32, month: i32) -> String {
    let name = usize::try_from(month - 1).ok().and_then(|m| MONTH_NAMES.get(m)).copied().unwrap_or("?");
    format!("Fiscal year {year}, {name}")
}

/// A demand to two decimals: the bars are a few pixels tall, and a finer value would render every frame.
fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

/// A graph's value as shown: whole numbers from 100 up, one decimal below.
fn value_text(v: f32) -> String {
    if !v.is_finite() {
        String::new()
    } else if v.abs() >= 100.0 || (v - v.round()).abs() < 0.05 {
        format!("{}", v.round().trunc_sat::<i64>())
    } else {
        format!("{v:.1}")
    }
}

/// The values of a graph scaled to 0..=1 between its axis' ends; without ends, between the data's own (from zero up
/// when they are all positive).
fn normalise(values: &[f32], axis: Option<(f32, f32)>) -> Vec<f32> {
    let (lo, hi) = axis.filter(|(lo, hi)| hi > lo).unwrap_or_else(|| {
        let lo = values.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        (if lo > 0.0 { 0.0 } else { lo }, hi)
    });
    if !lo.is_finite() || !hi.is_finite() || hi <= lo {
        return values.iter().map(|_| 0.0).collect();
    }
    values.iter().map(|v| round2(((v - lo) / (hi - lo)).clamp(0.0, 1.0))).collect()
}

/// The days of a graph's points: one a month for `count` months and the current one, the last `count + 1`
/// month boundaries (of 30 days) up to the current date. At the end of the day counter the last boundary is the
/// last one a `u32` holds.
fn graph_days(now: u32, step: u32, count: u32) -> Vec<u32> {
    let up = now.saturating_sub(4).max(1).saturating_add(step - 1);
    let end = up - up % step;
    let first = end.saturating_sub((count + 1) * step);
    (1..=count + 1).map(|k| first + k * step).collect()
}

/// The combination of a graph series' two histories.
fn combine(op: u32, a: f32, b: f32) -> f32 {
    match op {
        1 => a + b,
        2 => a - b,
        3 => a * b,
        4 if b.abs() > 1e-7 => a / b,
        4 => 0.0,
        _ => a,
    }
}

/// The population's change over the last month, from the population seen at each month's start.
#[derive(Default)]
struct Growth {
    month: Option<(i32, i32)>,
    at_start: i64,
    last: Option<i64>,
}

impl Growth {
    /// Takes the population of the day; the change of a month is known when the next month starts. Until then
    /// the month under way is shown.
    fn observe(&mut self, year: i32, month: i32, population: i64) -> i64 {
        match self.month {
            Some(m) if m == (year, month) => {}
            Some(_) => {
                self.last = Some(population - self.at_start);
                self.month = Some((year, month));
                self.at_start = population;
            }
            None => {
                self.month = Some((year, month));
                self.at_start = population;
            }
        }
        self.last.unwrap_or(population - self.at_start)
    }
}

// ---- The game side --------------------------------------------------------------------------------------------------

/// A graph as the game defines it, and what it plots.
struct GraphDef {
    id: String,
    label: String,
    /// The first series: its history, the history it is combined with, how, and its scale.
    ty: u32,
    ty_b: u32,
    op: u32,
    scale: f32,
    axis: Option<(f32, f32)>,
}

/// What was read, kept between the reads.
#[derive(Default)]
struct Cache {
    /// The city generation this was read for.
    city: u64,
    frames: u32,
    graph_frames: u32,
    force: bool,
    growth: Growth,
    budget: BudgetState,
    demand: Vec<DemandGroup>,
    graphs: Vec<GraphState>,
    defs: Option<Vec<GraphDef>>,
}

impl Cache {
    /// Starts over when what is kept was read for another city.
    fn follow(&mut self, city: u64) {
        if self.city != city {
            *self = Cache { city, force: true, ..Cache::default() };
        }
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Fills this area's fields of the HUD's state. Runs every frame: keep it cheap.
pub(super) fn read(view: &View3DWin, snap: &mut UiStateSnapshot) {
    let Some(city) = ctx().try_city() else { return };
    let Some(sim) = city.get_budget_simulator() else { return };
    CACHE.with_borrow_mut(|c| {
        c.follow(crate::app::city_generation());
        snap.city.growth = c.growth.observe(snap.date.year, snap.date.month, snap.city.population);
        if c.force || c.frames >= BUDGET_FRAMES {
            c.frames = 0;
            c.budget = read_budget(&*sim, snap.date.year, snap.date.month);
            c.demand = read_demand(&*city);
        }
        if c.force || c.graph_frames >= GRAPH_FRAMES {
            c.graph_frames = 0;
            let mut defs = c.defs.take();
            c.graphs = read_graphs(view, &*city, &mut defs);
            c.defs = defs;
        }
        c.force = false;
        c.frames += 1;
        c.graph_frames += 1;
        snap.budget.clone_from(&c.budget);
        snap.demand.clone_from(&c.demand);
        snap.graphs.clone_from(&c.graphs);
    });
}

fn read_budget(sim: &dyn BudgetSimulatorInterface, year: i32, month: i32) -> BudgetState {
    let mut budget = BudgetState { period: period_text(year, month), ..BudgetState::default() };
    let monthly = |ty: i32| monthly_tax(sim.get_weighted_assessed_tax_value(ty), sim.get_tax_rate(ty));
    for (zone, label, shown) in ZONE_SHOWN {
        budget.tax_groups.push(BudgetLine {
            id: zone.to_owned(),
            label: label.to_owned(),
            zone: zone.to_owned(),
            value: tenth(sim.get_tax_rate(shown)),
            monthly: TAX_ROWS.iter().filter(|r| r.zone == zone).map(|r| monthly(r.ty)).sum(),
            ..BudgetLine::default()
        });
    }
    for row in &TAX_ROWS {
        budget.taxes.push(BudgetLine {
            id: format!("tax-{}", row.ty),
            label: row.label.to_owned(),
            zone: row.zone.to_owned(),
            value: tenth(sim.get_tax_rate(row.ty)),
            monthly: monthly(row.ty),
            ..BudgetLine::default()
        });
    }
    for (i, info) in av_ui::budget_ui_expense_win_proc::DEPARTMENT_INFO_INITIAL.iter().enumerate() {
        let Some(dep) = sim.get_department_budget(info.department_id) else { continue };
        let mut name = framework::string::EngineString::default();
        dep.get_department_name(&mut name);
        let percent = (dep.get_funding_percentage().0 * 100.0).round();
        budget.services.push(BudgetLine {
            id: format!("dept-{i}"),
            label: name.as_str().to_owned(),
            icon: department_icon(name.as_str()).to_owned(),
            value: percent,
            monthly: (dep.get_ideal_monthly_funding().to_f64_lossy() * f64::from(percent) / 100.0)
                .round()
                .trunc_sat::<i64>(),
            low: percent < LOW_FUNDING,
            ..BudgetLine::default()
        });
    }
    let term = term_text(sim.get_loan_time_in_months());
    let left = sim.get_current_borrowing_limit() - sim.get_total_borrowed();
    let mut owed = Vec::new();
    sim.get_all_loans(&mut owed);
    for (i, loan) in owed.iter().enumerate() {
        budget.loans.push(LoanState {
            id: format!("owed-{i}"),
            amount: loan.amount,
            term: term.clone(),
            payment: loan.monthly_payment,
            taken: true,
            left: left_text(loan.years_left, loan.months_left),
        });
    }
    for amount in loan_offers(sim.get_bond_increment(), left, sim.get_current_bond_limit()) {
        budget.loans.push(LoanState {
            id: format!("loan-{amount}"),
            amount,
            term: term.clone(),
            payment: sim.get_monthly_payment_for_loan(amount),
            ..LoanState::default()
        });
    }
    budget
}

/// The demand types of each zone's bars: the label, the sub-label and the types of the bar.
type BarSpec = (&'static str, &'static str, &'static [u32]);

const DEMAND_GROUPS: [(&str, &str, &[BarSpec]); 3] = [
    ("res", "Residential", &[("§", "", &[0x1010]), ("§§", "", &[0x1020]), ("§§§", "", &[0x1030])]),
    (
        "com",
        "Commercial",
        &[
            ("§", "svc", &[0x3110]),
            ("§§", "svc", &[0x3120]),
            ("§§§", "svc", &[0x3130]),
            ("§§", "off", &[0x3320]),
            ("§§§", "off", &[0x3330]),
        ],
    ),
    (
        "ind",
        "Industrial",
        &[("farm", "", &[0x4100]), ("dirty", "", &[0x4200]), ("mfg", "", &[0x4300]), ("high", "tech", &[0x4400])],
    ),
];

fn read_demand(city: &dyn av_iface::CityInterface) -> Vec<DemandGroup> {
    let Some(demand) = city.get_demand_simulator() else { return Vec::new() };
    let bar = |types: &[u32]| -> f32 {
        let (mut value, mut min, mut max) = (0.0f32, 0.0f32, 0.0f32);
        for d in types.iter().filter_map(|t| demand.get_demand(*t, DEMAND_REGION)) {
            value += d.query_active_demand_value();
            min += d.query_active_demand_min();
            max += d.query_active_demand_max();
        }
        round2(demand_fraction(value, min, max))
    };
    DEMAND_GROUPS
        .iter()
        .map(|(id, label, bars)| {
            let all: Vec<u32> = bars.iter().flat_map(|b| b.2.iter().copied()).collect();
            let mut out = vec![DemandBar { label: "All".to_owned(), sub: String::new(), value: bar(&all) }];
            out.extend(bars.iter().map(|(l, sub, types)| DemandBar {
                label: (*l).to_owned(),
                sub: (*sub).to_owned(),
                value: bar(types),
            }));
            DemandGroup { id: (*id).to_owned(), label: (*label).to_owned(), bars: out }
        })
        .collect()
}

/// The graph definitions of the game's resources: each graph's title and, for the line graphs, the first series.
fn load_graph_defs() -> Vec<GraphDef> {
    use av_lib::property::PropertyHelp as Help;
    use av_ui::graphs_view_win_proc::*;
    let Some(rm) = ctx().try_rm() else { return Vec::new() };
    let mut defs = Vec::new();
    for instance in 0..GRAPH_INSTANCES {
        let key = av_iface::PersistResourceKey {
            type_id: GRAPH_EXEMPLAR_TYPE,
            group_id: GRAPH_EXEMPLAR_GROUP,
            instance_id: instance,
        };
        let Some(ex) = av_iface::sl::rm_get::<dyn av_iface::ResExemplarInterface>(&*rm, &key) else { continue };
        let Some(holder) = ex.as_isc_property_holder() else { continue };
        let mut title = framework::string::EngineString::default();
        if !av_lib::sl_string::load_exemplar_string_from_holder(&mut title, Some(&holder), PROP_GRAPH_TITLE, None) {
            continue;
        }
        let mut kind = 0u32;
        Help::get_property_value_uint32(&*holder, PROP_GRAPH_TYPE, &mut kind);
        let list = |prop: u32| {
            let mut v = Vec::new();
            Help::get_property_value_uint32_array(&*holder, prop, &mut v);
            v
        };
        let types = list(PROP_SERIES_TYPE);
        let ty = if kind == 1 { types.first().copied().unwrap_or(0) } else { 0 };
        let mut scales = Vec::new();
        Help::get_property_value_float32_array(&*holder, PROP_SERIES_SCALE, &mut scales);
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let both = Help::get_property_value_float32(&*holder, PROP_AXIS_MIN, &mut lo)
            && Help::get_property_value_float32(&*holder, PROP_AXIS_MAX, &mut hi);
        let label = title.as_str().to_owned();
        let id = label
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        defs.push(GraphDef {
            id,
            label,
            ty,
            ty_b: list(PROP_SERIES_TYPE_B).first().copied().unwrap_or(0),
            op: list(PROP_SERIES_OP).first().copied().unwrap_or(0),
            scale: scales.first().copied().unwrap_or(1.0),
            axis: both.then_some((lo, hi)),
        });
    }
    defs
}

fn read_graphs(
    view: &View3DWin,
    city: &dyn av_iface::CityInterface,
    defs: &mut Option<Vec<GraphDef>>,
) -> Vec<GraphState> {
    use framework::date::{DateInterface, SharedDate};
    let defs = defs.get_or_insert_with(load_graph_defs);
    let (Some(sim), Some(warehouse)) = (view.simulator.borrow().clone(), city.get_history_warehouse()) else {
        return Vec::new();
    };
    let start = SharedDate::default();
    sim.get_sim_start_date(&start);
    let start = start.day_number();
    let days = graph_days(sim.get_sim_date_number().cast_unsigned(), 30, GRAPH_MONTHS);
    defs.iter()
        .map(|def| {
            let mut state = GraphState { id: def.id.clone(), label: def.label.clone(), ..GraphState::default() };
            if def.ty == 0 {
                return state;
            }
            let point = |ty: u32, day: u32| {
                let mut v = 0.0f32;
                if ty != 0 && day > start && warehouse.get_point(ty, &SharedDate::new(day), &mut v) { v } else { 0.0 }
            };
            let values: Vec<f32> =
                days.iter().map(|d| combine(def.op, point(def.ty, *d), point(def.ty_b, *d)) * def.scale).collect();
            if let [.., before, last] = values[..] {
                state.value = value_text(last);
                state.trend = match last.partial_cmp(&before) {
                    Some(std::cmp::Ordering::Greater) => 1,
                    Some(std::cmp::Ordering::Less) => -1,
                    _ => 0,
                };
            }
            state.series = normalise(&values, def.axis);
            state
        })
        .collect()
}

/// Runs this area's calls in the game; false when the call is not one of them.
pub(super) fn run(_view: &View3DWin, call: &UiCall) -> bool {
    match call {
        UiCall::BudgetStep { kind, id, delta } => {
            if let Some(sim) = ctx().try_city().and_then(|c| c.get_budget_simulator()) {
                match kind {
                    BudgetKind::Tax => step_taxes(&*sim, id, *delta),
                    BudgetKind::Fund => step_department(&*sim, id, *delta),
                }
            }
            refresh_soon();
            true
        }
        UiCall::BudgetLoan { action, id } => {
            if let (LoanAction::Take, Some(sim)) = (action, ctx().try_city().and_then(|c| c.get_budget_simulator())) {
                take_loan(&*sim, id);
            }
            // The game has no way to pay a loan off early: they run to their term.
            refresh_soon();
            true
        }
        _ => false,
    }
}

/// Reads the budget again on the next frame.
fn refresh_soon() {
    CACHE.with_borrow_mut(|c| c.frames = BUDGET_FRAMES);
}

/// One click on a tax stepper: each tax type of the line moves a tenth of a percent.
fn step_taxes(sim: &dyn BudgetSimulatorInterface, id: &str, delta: i32) {
    for ty in tax_targets(id) {
        sim.set_tax_rate(ty, step_tax(tenth(sim.get_tax_rate(ty)), delta));
    }
}

/// One click on a funding stepper: the department's funding moves 5 points.
fn step_department(sim: &dyn BudgetSimulatorInterface, id: &str, delta: i32) {
    let info = id
        .strip_prefix("dept-")
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|i| av_ui::budget_ui_expense_win_proc::DEPARTMENT_INFO_INITIAL.get(i));
    let Some(dep) = info.and_then(|i| sim.get_department_budget(i.department_id)) else { return };
    let now = (dep.get_funding_percentage().0 * 100.0).round();
    let max = (dep.get_max_allowed_funding_percentage().0 * 100.0).round();
    dep.set_funding_percentage(&Percentage(step_funding(now, delta, max) * 0.01), 0);
}

/// Takes a loan the bank offers.
fn take_loan(sim: &dyn BudgetSimulatorInterface, id: &str) {
    let Some(amount) = loan_amount(id) else { return };
    let offers = loan_offers(
        sim.get_bond_increment(),
        sim.get_current_borrowing_limit() - sim.get_total_borrowed(),
        sim.get_current_bond_limit(),
    );
    if offers.contains(&amount)
        && let Ok(amount) = u32::try_from(amount)
    {
        sim.issue_bond(amount);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tax click moves a tenth of a percent and stays within 0 and 20; a stray rate snaps to its tenth first.
    #[test]
    fn tax_steps_are_tenths_within_the_range() {
        assert_eq!(step_tax(9.0, 1), 9.1);
        assert_eq!(step_tax(9.0, -1), 8.9);
        assert_eq!(step_tax(0.0, -1), 0.0);
        assert_eq!(step_tax(20.0, 1), 20.0);
        assert_eq!(step_tax(7.04, 1), 7.1);
        assert_eq!(tenth(8.549), 8.5);
    }

    /// A funding click moves 5 points, never below 0 or above what the department allows.
    #[test]
    fn funding_steps_are_fives_within_the_allowed_range() {
        assert_eq!(step_funding(100.0, -1, 100.0), 95.0);
        assert_eq!(step_funding(100.0, 1, 100.0), 100.0);
        assert_eq!(step_funding(100.0, 1, 150.0), 105.0);
        assert_eq!(step_funding(2.0, -1, 100.0), 0.0);
        assert_eq!(step_funding(97.0, -1, 100.0), 95.0);
        assert_eq!(step_funding(50.0, 1, -3.0), 0.0);
    }

    /// A zone id moves every tax type of the zone, `tax-N` only its own, and anything else nothing.
    #[test]
    fn tax_lines_resolve_to_their_types() {
        assert_eq!(tax_targets("res"), vec![0, 1, 2]);
        assert_eq!(tax_targets("com"), vec![3, 4, 5, 6, 7]);
        assert_eq!(tax_targets("ind"), vec![8, 9, 10, 11]);
        assert_eq!(tax_targets("tax-10"), vec![10]);
        assert!(tax_targets("tax-12").is_empty());
        assert!(tax_targets("nonsense").is_empty());
    }

    #[test]
    fn income_follows_the_taxable_value_and_the_rate() {
        assert_eq!(monthly_tax(1_200_000, 9.0), 9000);
        assert_eq!(monthly_tax(0, 9.0), 0);
        assert_eq!(monthly_tax(1_000_000, 0.0), 0);
    }

    /// The bank offers its increment times 1, 5, 10, 20, within what is left to borrow and one bond's size; only
    /// those can be taken.
    #[test]
    fn loan_offers_follow_the_limits() {
        assert_eq!(loan_offers(5000, 1_000_000, 1_000_000), vec![5000, 25_000, 50_000, 100_000]);
        assert_eq!(loan_offers(5000, 30_000, 1_000_000), vec![5000, 25_000]);
        assert_eq!(loan_offers(5000, 1_000_000, 10_000), vec![5000]);
        assert!(loan_offers(5000, 0, 1_000_000).is_empty());
        assert!(loan_offers(0, 1_000_000, 1_000_000).is_empty());
        assert_eq!(loan_amount("loan-25000"), Some(25_000));
        assert_eq!(loan_amount("owed-1"), None);
        assert_eq!(loan_amount("loan--5"), None);
    }

    #[test]
    fn loan_texts() {
        assert_eq!(term_text(120), "10 years");
        assert_eq!(term_text(18), "18 months");
        assert_eq!(left_text(7, 0), "7 years left");
        assert_eq!(left_text(0, 5), "5 months left");
        assert_eq!(left_text(2, 3), "2 years 3 months left");
        assert_eq!(left_text(0, 0), "due this month");
        assert_eq!(period_text(2015, 9), "Fiscal year 2015, September");
        assert_eq!(period_text(2015, 13), "Fiscal year 2015, ?");
    }

    #[test]
    fn departments_get_an_icon_from_their_name() {
        assert_eq!(department_icon("Police"), "c-police");
        assert_eq!(department_icon("Fire Department"), "c-fire");
        assert_eq!(department_icon("Mass Transit"), "c-bus");
        assert_eq!(department_icon("Something else"), "c-budget");
    }

    /// The month's growth is the change between two month starts; before the first, the month under way.
    #[test]
    fn growth_is_last_months_change() {
        let mut g = Growth::default();
        assert_eq!(g.observe(2015, 1, 1000), 0);
        assert_eq!(g.observe(2015, 1, 1040), 40);
        assert_eq!(g.observe(2015, 2, 1100), 100);
        assert_eq!(g.observe(2015, 2, 1130), 100);
        assert_eq!(g.observe(2015, 3, 1090), -10);
    }

    /// A graph has a point per month plus the current one, 30 days apart and ending at the current month.
    #[test]
    fn graph_days_are_monthly() {
        let days = graph_days(10_000, 30, 12);
        assert_eq!(days.len(), 13);
        assert!(days.windows(2).all(|w| w[1] - w[0] == 30));
        let last = *days.last().unwrap();
        assert!((9_970..=10_030).contains(&last), "{last}");
    }

    /// Behaviour: a date at the very end of the day counter (a save whose date field holds a huge day number) still
    /// gives thirteen monthly points, 30 days apart, ending at the last month boundary the counter can hold. Why: the
    /// rounding up to the next boundary added the step to the date and overflowed `u32`: a panic in a debug build and
    /// wrapped, meaningless labels in release.
    #[test]
    fn graph_days_survive_the_end_of_the_day_counter() {
        for now in [u32::MAX - 5, u32::MAX] {
            let days = graph_days(now, 30, 12);
            assert_eq!(days.len(), 13, "{now}");
            assert!(days.windows(2).all(|w| w[1] - w[0] == 30), "{now}: {days:?}");
            assert_eq!(*days.last().unwrap(), u32::MAX - u32::MAX % 30, "{now}");
        }
    }

    /// Series scale to 0..=1 between the axis' ends or the data's own, and never leave that range.
    #[test]
    fn graphs_normalise() {
        assert_eq!(normalise(&[0.0, 50.0, 100.0], Some((0.0, 100.0))), vec![0.0, 0.5, 1.0]);
        assert_eq!(normalise(&[-50.0, 200.0], Some((0.0, 100.0))), vec![0.0, 1.0]);
        assert_eq!(normalise(&[10.0, 20.0, 40.0], None), vec![0.25, 0.5, 1.0]);
        assert_eq!(normalise(&[-10.0, 10.0], None), vec![0.0, 1.0]);
        assert_eq!(normalise(&[5.0, 5.0], None), vec![1.0, 1.0]);
        assert_eq!(normalise(&[0.0, 0.0], None), vec![0.0, 0.0]);
        assert!(normalise(&[], None).is_empty());
        assert_eq!(combine(4, 1.0, 0.0), 0.0);
        assert_eq!(combine(2, 5.0, 3.0), 2.0);
        assert_eq!(value_text(72.0), "72");
        assert_eq!(value_text(0.55), "0.6");
        assert_eq!(value_text(182_440.4), "182440");
    }
}

#[cfg(test)]
mod city_cache_tests {
    use super::*;

    #[test]
    fn another_city_starts_the_tables_over() {
        let mut cache = Cache { city: 1, frames: 5, defs: Some(Vec::new()), ..Cache::default() };
        cache.follow(1);
        assert!(cache.defs.is_some() && !cache.force);
        cache.follow(2);
        assert!(cache.defs.is_none() && cache.force);
        assert_eq!((cache.city, cache.frames), (2, 0));
    }
}
