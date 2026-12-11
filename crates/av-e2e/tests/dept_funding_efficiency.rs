//! Services/budget: the police department's funding scales a station's efficiency.
//!
//! NOTE on shape: the plan asked for `e2e_compare!` variants ["100", "0"], but `run_variants`
//! (src/child.rs) fails the parent when the variants' texts differ, and here they must differ. So
//! one game measures both funding levels in turn (same city, same station). Funding goes through
//! `g.setup()` because the budget window's expense sliders are a modal loop (`TODO(e2e-ui)`,
//! like tests/areas_budget.rs).

use av_e2e::{e2e_test, ids, original};

/// The police department's budget id (av_advisors `DEPT_POLICE`, the id the budget simulator keys
/// its department budgets by).
const DEPT_POLICE: u32 = 0xa296_3983;

/// Picks a catalog lot, clicks cell (x, z) with the place-lot tool and drops the tool.
fn plop(g: &av_e2e::Game, it: (av_e2e::Menu, u32), x: i32, z: i32) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("the tool is {:?} after picking 0x{:08x}", g.current_tool(), it.1),
    )?;
    g.map_click(x, z, av_e2e::Btn::Left)?;
    g.cancel()
}

e2e_test!(
    /// A police station's efficiency with the department funded at 0% is below its efficiency at
    /// 100%. GetStationEfficiency scales the station's effectiveness by the department's funding,
    /// so cutting the funding must lower it.
    fn zero_police_funding_lowers_station_efficiency(g) {
        let eff = original!("cSC4PoliceSimulator::GetStationEfficiency", "a station's efficiency is scaled by the police department's funding percentage");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.show_cells(10, 14, 24, 28)?;
        plop(g, ids::lot::POLICE_KIOSK, 18, 21)?;
        // TODO(e2e-ui): the expense sliders live in the budget window, a modal loop.
        g.setup().department_funding(DEPT_POLICE, 1.0)?;
        g.run_months(1)?;
        let full = g.city().police_station_efficiencies()?;
        g.ensure(!full.is_empty(), format!("{eff}: the police simulator has no station after the kiosk"))?;
        g.setup().department_funding(DEPT_POLICE, 0.0)?;
        g.run_months(1)?;
        let none = g.city().police_station_efficiencies()?;
        g.ensure(none.len() == full.len(), format!("{eff}: station count changed {} -> {}", full.len(), none.len()))?;
        g.note(format!("efficiency at 100%: {full:?}, at 0%: {none:?}"));
        for (a, b) in full.iter().zip(&none) {
            g.ensure(b < a, format!("{eff}: efficiency at 0% funding {b} is not below {a} at 100%"))?;
        }
        g.check_invariants()
    }
);
