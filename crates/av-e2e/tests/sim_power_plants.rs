//! Power plants on the Basic city: counts by type, production, the power department's funding,
//! plant age, and what removing or adding a plant does.
//!
//! Each test boots its own game in a child process and skips without game data. Assertions are
//! relations the original keeps, not exact numbers.

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, e2e_test, ids, original};

/// The power department's budget id.
const DEPT_POWER: u32 = 0x8910_bc8a;

fn plant(g: &Game) -> Result<LotInfo, String> {
    let lots = g.city().lots_in(Area::new(4, 0, 16, 12))?;
    lots.into_iter()
        .find(|l| l.config == ids::lot::COAL_POWER.1)
        .ok_or_else(|| "the Basic city has no coal plant lot".to_string())
}

/// Lets the monthly power simulation run once (read mid-month, after the month message).
fn settle(g: &Game) -> Result<(), String> {
    g.run_months(1)?;
    g.run_days(14)?;
    Ok(())
}

/// Picks a power catalog item and clicks cell (x, z) with the place-lot tool.
fn plop(g: &Game, it: (av_e2e::Menu, u32), x: i32, z: i32) -> Result<(), String> {
    g.show_cells(x - 6, z - 6, x + 8, z + 8)?;
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("the tool is {:?} after picking {:#x}", g.current_tool(), it.1),
    )?;
    g.map_click(x, z, av_e2e::Btn::Left)?;
    g.cancel()
}

e2e_test!(
    /// The per-type plant counts add up to the total plant count.
    /// Why: the simulator keeps one counter per source type and the total is their sum.
    fn plant_counts_by_type_add_up(g) {
        let o = original!("cSC4PowerSimulator::GetPowerPlantCount", "the total plant count is the sum of the counts of each power source type");
        g.basic_city()?;
        settle(g)?;
        let total = g.city().power_plant_count()?;
        let by_type = g.city().power_plants_by_type()?;
        let sum: i32 = by_type.iter().sum();
        g.ensure(total >= 1, format!("{o}: the Basic city has {total} plants"))?;
        g.ensure(sum == total, format!("{o}: types {by_type:?} sum to {sum}, total is {total}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The Basic city's coal plant produces power and the monthly production is positive.
    /// Why: production is the sum of the plants' output.
    fn the_coal_plant_produces_power(g) {
        let o = original!("cSC4PowerSimulator::GetMonthlyProduction", "monthly production is the sum of the plants' output");
        g.basic_city()?;
        settle(g)?;
        let p = g.city().power_monthly_production()?;
        g.ensure(p > 0, format!("{o}: monthly production is {p} with a coal plant standing"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A plant's efficiency is a fraction between 0 and 1, one per plant.
    /// Why: it is the funding curve's output times the plant condition, both percentages.
    fn plant_efficiency_is_a_fraction_per_plant(g) {
        let o = original!("cSC4PowerSimulator::GetCurrentPlantEfficiencyPercent", "the efficiency is a response curve of the plant's funding scaled to a percentage");
        g.basic_city()?;
        settle(g)?;
        let eff = g.city().power_plant_efficiencies()?;
        let n = g.city().power_plant_count()?;
        g.ensure(eff.len() == usize::try_from(n).unwrap_or(0), format!("{o}: {} efficiencies for {n} plants", eff.len()))?;
        g.ensure(eff.iter().all(|e| (0.0..=1.0).contains(e)), format!("{o}: efficiencies out of 0..1: {eff:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Cutting the power department's funding to zero lowers the plant efficiency.
    /// Why: the efficiency is read from the department's funding through a response curve.
    fn zero_power_funding_lowers_plant_efficiency(g) {
        let o = original!("cSC4PowerSimulator::GetCurrentPlantEfficiencyPercent", "plant efficiency follows the funding percentage of the power department");
        g.basic_city()?;
        g.setup().department_funding(DEPT_POWER, 1.0)?;
        settle(g)?;
        let full = g.city().power_plant_efficiencies()?;
        g.setup().department_funding(DEPT_POWER, 0.0)?;
        settle(g)?;
        let none = g.city().power_plant_efficiencies()?;
        g.ensure(!full.is_empty() && full.len() == none.len(), format!("{o}: plant lists differ {full:?} / {none:?}"))?;
        for (a, b) in full.iter().zip(&none) {
            g.ensure(b < a, format!("{o}: efficiency at 0% funding {b} is not below {a} at 100%"))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Restoring the funding brings the plant efficiency back to what it was at the same funding.
    /// Why: the efficiency is a function of the funding (and the plant's condition), not of history.
    fn restoring_power_funding_restores_efficiency(g) {
        let o = original!("cSC4PowerSimulator::GetCurrentPlantEfficiencyPercent", "the efficiency curve is evaluated from the current funding each time");
        g.basic_city()?;
        g.setup().department_funding(DEPT_POWER, 1.0)?;
        g.run_days(2)?;
        let full = g.city().power_plant_efficiencies()?;
        g.setup().department_funding(DEPT_POWER, 0.0)?;
        g.run_days(2)?;
        g.setup().department_funding(DEPT_POWER, 1.0)?;
        g.run_days(2)?;
        let back = g.city().power_plant_efficiencies()?;
        g.ensure(full.len() == back.len(), format!("{o}: plant lists differ {full:?} / {back:?}"))?;
        for (a, b) in full.iter().zip(&back) {
            g.ensure((a - b).abs() < 0.05, format!("{o}: efficiency {a} at 100% became {b} after a cut and restore"))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// The funding the simulator reports follows the department's setting.
    /// Why: GetFundingPercent reads the power department's funding from the budget simulator.
    fn the_reported_power_funding_follows_the_department(g) {
        let o = original!("cSC4PowerSimulator::GetFundingPercent", "the funding percentage is read from the power department budget");
        g.basic_city()?;
        g.setup().department_funding(DEPT_POWER, 1.0)?;
        g.run_days(2)?;
        let hi = g.city().power_funding()?;
        g.setup().department_funding(DEPT_POWER, 0.5)?;
        g.run_days(2)?;
        let mid = g.city().power_funding()?;
        g.setup().department_funding(DEPT_POWER, 0.0)?;
        g.run_days(2)?;
        let lo = g.city().power_funding()?;
        g.ensure(hi > mid && mid > lo, format!("{o}: funding readback {hi} / {mid} / {lo} is not strictly falling"))?;
        g.ensure(lo.abs() < 0.001, format!("{o}: funding readback at 0% is {lo}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Unfunding the power department does not raise the monthly production.
    /// Why: a less efficient plant yields no more than a well-funded one.
    fn zero_power_funding_never_raises_production(g) {
        let o = original!("cSC4PowerSimulator::DoMonthlySimulation", "a plant's output is scaled by its efficiency, which depends on the funding");
        g.basic_city()?;
        g.setup().department_funding(DEPT_POWER, 1.0)?;
        settle(g)?;
        let full = g.city().power_monthly_production()?;
        g.setup().department_funding(DEPT_POWER, 0.0)?;
        settle(g)?;
        let none = g.city().power_monthly_production()?;
        g.ensure(none <= full, format!("{o}: production {full} at 100% funding became {none} at 0%"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A young city has no aged plants and no more overworked or distressed plants than plants.
    /// Why: plants age over the years and the counters tally a subset of the plant list.
    fn a_young_city_has_no_aged_plants(g) {
        let o = original!("cSC4PowerSimulator::GetAgedPowerPlantCount", "a plant is aged only after many years of service; the overworked and distressed counters count plants of the list");
        g.basic_city()?;
        settle(g)?;
        let n = g.city().power_plant_count()?;
        let (aged, over, dist) = (g.city().power_aged_plants()?, g.city().power_overworked_plants()?, g.city().power_distressed_plants()?);
        g.ensure(aged == 0, format!("{o}: {aged} aged plants after about two years"))?;
        g.ensure(over <= n && dist <= n, format!("{o}: overworked {over}, distressed {dist} of {n} plants"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Plopping a second coal plant raises the plant count by one and the production above what it was.
    /// Why: production sums over all plants, so another plant adds to it.
    fn a_second_plant_raises_count_and_production(g) {
        let o = original!("cSC4PowerSimulator::DoOccupantInserted", "an inserted plant joins the plant list and adds to the monthly production");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        settle(g)?;
        let (n0, p0) = (g.city().power_plant_count()?, g.city().power_monthly_production()?);
        plop(g, ids::lot::COAL_POWER, 40, 10)?;
        settle(g)?;
        g.run_months(1)?;
        let (n1, p1) = (g.city().power_plant_count()?, g.city().power_monthly_production()?);
        g.ensure(n1 == n0 + 1, format!("{o}: plants {n0} -> {n1} after plopping one"))?;
        g.ensure(p1 > p0, format!("{o}: production {p0} -> {p1} after a second plant"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Plopping a wind turbine adds one plant and raises exactly one type counter by one.
    /// Why: each plant belongs to one source type and counts there.
    fn a_wind_turbine_counts_under_one_type(g) {
        let o = original!("cSC4PowerSimulator::GetPowerPlantCount", "each plant adds one to the counter of its power source type");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        settle(g)?;
        let (n0, t0) = (g.city().power_plant_count()?, g.city().power_plants_by_type()?);
        plop(g, ids::lot::WIND_POWER, 40, 10)?;
        g.run_days(5)?;
        let (n1, t1) = (g.city().power_plant_count()?, g.city().power_plants_by_type()?);
        let changed: Vec<usize> = (0..t0.len()).filter(|&i| t0[i] != t1[i]).collect();
        g.ensure(n1 == n0 + 1, format!("{o}: plants {n0} -> {n1} after a wind turbine"))?;
        g.ensure(changed.len() == 1, format!("{o}: type counters {t0:?} -> {t1:?} changed in {} slots", changed.len()))?;
        g.ensure(t1[changed[0]] == t0[changed[0]] + 1, format!("{o}: the changed counter went {} -> {}", t0[changed[0]], t1[changed[0]]))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A new plant costs money.
    /// Why: the plop is charged to the city funds.
    fn a_new_plant_costs_money(g) {
        let o = original!("cSC4PowerSimulator::DoOccupantInserted", "a plopped plant is paid for from the funds");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let f0 = g.funds()?;
        plop(g, ids::lot::WIND_POWER, 40, 10)?;
        g.ensure(g.funds()? < f0, format!("{o}: funds {f0} -> {} after plopping a plant", g.funds()?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// With the only plant demolished, the monthly production drops to zero.
    /// Why: production is the sum of the standing plants' output.
    fn without_a_plant_production_is_zero(g) {
        let o = original!("cSC4PowerSimulator::DoOccupantRemoved", "removing the last plant leaves nothing to produce");
        g.basic_city()?;
        settle(g)?;
        g.ensure(g.city().power_monthly_production()? > 0, format!("{o}: no production before the demolition"))?;
        let p = plant(g)?;
        g.setup().demolish(p.x, p.z, p.x + p.w - 1, p.z + p.d - 1)?;
        g.run_months(2)?;
        g.run_days(14)?;
        let prod = g.city().power_monthly_production()?;
        g.ensure(prod == 0, format!("{o}: production {prod} after the only plant was demolished"))?;
        g.ensure(g.city().power_plants_by_type()?.iter().sum::<i32>() == 0, format!("{o}: types {:?} after the demolition", g.city().power_plants_by_type()?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A funded city with a plant is not on strike.
    /// Why: a strike starts only when the plants are underfunded or overworked.
    fn a_funded_city_is_not_on_strike(g) {
        let o = original!("cSC4PowerSimulator::GetStrikeLength", "no strike, no strike start date, so the strike length is reported as -1");
        g.basic_city()?;
        g.setup().department_funding(DEPT_POWER, 1.0)?;
        settle(g)?;
        g.ensure(!g.city().power_on_strike()?, format!("{o}: the city is on strike at 100% funding"))?;
        g.ensure(g.city().power_strike_length()? == -1, format!("{o}: strike length {} without a strike", g.city().power_strike_length()?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The month's consumption never exceeds what was produced and imported.
    /// Why: consumption is the supply actually delivered, which cannot be more than the supply.
    fn consumption_never_exceeds_supply(g) {
        let o = original!("cSC4PowerSimulator::GetMonthlyConsumption", "consumption is the energy delivered to consumers out of production and imports");
        g.basic_city()?;
        settle(g)?;
        let (c, p, i) = (g.city().power_monthly_consumption()?, g.city().power_monthly_production()?, g.city().power_monthly_import()?);
        g.ensure(c <= p + i, format!("{o}: consumption {c} above production {p} plus import {i}"))?;
        g.ensure(c >= 0 && p >= 0, format!("{o}: negative figures, consumption {c}, production {p}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The monthly requirement is at least the consumption.
    /// Why: requirement is what the consumers ask for; they are delivered at most that.
    fn requirement_covers_consumption(g) {
        let o = original!("cSC4PowerSimulator::GetMonthlyRequirement", "requirement is the sum of the consumers' needs, and consumption is what of it was met");
        g.basic_city()?;
        settle(g)?;
        let (r, c) = (g.city().power_monthly_requirement()?, g.city().power_monthly_consumption()?);
        g.ensure(r >= c, format!("{o}: requirement {r} is below consumption {c}"))?;
        g.check_invariants()
    }
);
