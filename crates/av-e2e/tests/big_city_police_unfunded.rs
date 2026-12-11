//! Services on the grown city: the police department unfunded for two months. The funding goes
//! through `g.setup()` because the budget window's expense sliders are a modal loop
//! (`TODO(e2e-ui)`, like tests/areas_budget.rs).

use av_e2e::{e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";
/// The police department's budget id (av_advisors `DEPT_POLICE`).
const DEPT_POLICE: u32 = 0xa296_3983;

e2e_test!(
    /// With police funding at 0 for two months, every station's efficiency is below what it was at
    /// load and the chance of a police strike is above zero. The efficiency scales with the
    /// department's funding, and CheckForStrikeStartOrEnd draws a strike with the chance
    /// GetChanceOfStrike derives from the underfunding.
    fn big_city_unfunded_police_lowers_efficiency_and_risks_a_strike(g) {
        let strike = original!("cSC4PoliceSimulator::CheckForStrikeStartOrEnd", "a department funded below its need can go on strike; the strike check runs every month");
        let chance = original!("cSC4PoliceSimulator::GetChanceOfStrike", "the chance of a strike grows as the funding falls below the need");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        g.k.exec("SetPopupModalDialogsEnabled true");
        g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
        g.frames(60);
        g.k.exec("SetPopupModalDialogsEnabled false");
        g.pause();
        let before = g.city().police_station_efficiencies()?;
        g.ensure(!before.is_empty(), "the big city has no police station at load")?;
        // TODO(e2e-ui): the expense sliders live in the budget window, a modal loop.
        g.setup().department_funding(DEPT_POLICE, 0.0)?;
        g.run_months(2)?;
        let after = g.city().police_station_efficiencies()?;
        g.note(format!("efficiencies {before:?} -> {after:?}"));
        g.ensure(after.len() == before.len(), format!("station count changed {} -> {}", before.len(), after.len()))?;
        for (a, b) in before.iter().zip(&after) {
            g.ensure(b < a, format!("{strike}: efficiency {b} after two unfunded months is not below {a} at load"))?;
        }
        let c = g.city().police_chance_of_strike()?;
        g.ensure(c > 0.0, format!("{chance}: the chance of a strike is {c} with the police unfunded"))?;
        g.check_invariants()
    }
);
