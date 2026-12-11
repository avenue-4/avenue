//! Demand: the RCI demands of a new city, what taxes do to them, and how they follow the city's
//! population and jobs.
//!
//! The tax pages of the budget window are modal loops the harness cannot click into yet, so the
//! rates are set with `g.setup()` (`TODO(e2e-ui)`). The demand simulator updates its tax modifiers
//! from the tax history, which fills month by month, so tax tests run three months per rate.
//! Only relations are asserted, no exact numbers.

use av_e2e::state::lots::{DemandKind, LotState};
use av_e2e::state::{TaxGroup, Zone};
use av_e2e::{Game, Template, e2e_test, original};

/// Runs a month and half of the next one, when the monthly simulators have reported.
fn mid_month(g: &Game) -> Result<(), String> {
    g.run_months(1)?;
    g.run_days(14)?;
    Ok(())
}

/// The sum of the tax modifiers of the demands of one zone family.
fn tax_modifiers(g: &Game, kinds: &[DemandKind]) -> Result<f32, String> {
    let mut sum = 0.0;
    for k in kinds {
        sum += g.city().demand_tax_modifier(*k)?;
    }
    Ok(sum)
}

const INDUSTRIAL: [DemandKind; 4] =
    [DemandKind::IndAgriculture, DemandKind::IndDirty, DemandKind::IndManufacturing, DemandKind::IndHighTech];

e2e_test!(
    /// Behaviour: an empty city has no business demand that a populated one lacks: its commercial and industrial demands never exceed the residential one by a wide margin.
    /// Why: business demand follows population and jobs; with none of them the first thing a city asks for is people.
    fn empty_city_asks_for_people_first(g) {
        let dem = original!("cSC4DemandSimulator::DoDailySimulation", "business demand is derived from the censuses of residents and jobs, both zero in an empty city");
        g.load_template(Template::FlatEmpty)?;
        mid_month(g)?;
        let d = g.city().demands()?;
        g.note(format!("demands {d:?}"));
        let r = d[&DemandKind::ResLow];
        for k in [DemandKind::ComServiceLow, DemandKind::ComOfficeMedium, DemandKind::IndDirty] {
            g.ensure(d[&k] <= r + 1.0, format!("{dem}: {k:?} demand {} is far above the residential {r} in an empty city", d[&k]))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: building houses lowers the residential demand: the Basic city after a year asks for fewer new houses than an empty city does.
    /// Why: the demand simulator counts the capacity the city already has against the demand its economy creates, so every house built uses part of it.
    fn houses_use_up_residential_demand(g) {
        let cap = original!("cSC4DemandSimulator::UpdateCapacity", "capacity added by a building is taken off the demand it satisfies");
        g.load_template(Template::FlatEmpty)?;
        mid_month(g)?;
        let empty = g.city().demand(DemandKind::ResLow)?;
        g.basic_city()?;
        mid_month(g)?;
        let basic = g.city().demand(DemandKind::ResLow)?;
        let pop = g.city().population()?;
        g.note(format!("R$ demand: empty city {empty}, Basic city {basic} with population {pop}"));
        g.ensure(pop > 0, format!("{cap}: the Basic city has no residents"))?;
        g.ensure(basic < empty, format!("{cap}: R$ demand {basic} in the Basic city is not below {empty} of the empty city"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: all twelve demands are finite numbers after a year of play in the Basic city.
    /// Why: the demand simulator recomputes every demand each day from censuses and tax effects; none of them may blow up into infinity or not-a-number.
    fn demands_stay_finite_in_basic_city(g) {
        let dem = original!("cSC4DemandSimulator::DoDailySimulation", "each day every demand object is recomputed from the censuses and modifiers");
        g.basic_city()?;
        mid_month(g)?;
        let d = g.city().demands()?;
        g.note(format!("demands {d:?}"));
        g.ensure(d.len() == 12, format!("{dem}: {} demands read", d.len()))?;
        g.ensure(d.values().all(|v| v.is_finite()), format!("{dem}: a demand is not finite: {d:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a tax on one family does not move the tax modifiers of another: raising the residential tax leaves the industrial modifiers where they were.
    /// Why: each family's modifier is computed from its own tax history entry (residential, commercial, industrial are separate history channels).
    fn residential_tax_leaves_industrial_modifier_alone(g) {
        let upd = original!("cSC4DemandSimulator::UpdateTaxAndEconomyModifiers", "each demand family reads its own tax history channel");
        g.basic_city()?;
        g.run_months(3)?;
        let ind_before = tax_modifiers(g, &INDUSTRIAL)?;
        // TODO(e2e-ui): the taxes page of the budget window is a modal loop.
        g.setup().tax_rate(TaxGroup::Residential, 20.0)?;
        g.run_months(3)?;
        let ind_after = tax_modifiers(g, &INDUSTRIAL)?;
        g.note(format!("industrial tax modifiers {ind_before} -> {ind_after}"));
        g.ensure(
            (ind_after - ind_before).abs() < 0.5,
            format!("{upd}: industrial modifiers moved {ind_before} -> {ind_after} when only the residential tax changed"),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the Basic city offers jobs: the industrial lots that stand hold workers' places.
    /// Why: the demand simulator's job census counts the capacity of non-residential buildings; industry is the Basic city's only source.
    fn industry_provides_jobs(g) {
        let jobs = original!("cSC4DemandSimulator::GetJobsBySensus", "jobs are the capacity of the occupied commercial and industrial buildings");
        g.basic_city()?;
        let total: u32 = g.city().lots()?.iter().filter(|l| l.zone == Zone::IndMedium && l.state == LotState::OCCUPIED).map(|l| l.population).sum();
        g.note(format!("jobs in occupied industrial lots: {total}"));
        g.ensure(total > 0, format!("{jobs}: no occupied industrial lot holds any workers"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the city has residents exactly when it has an occupied residential lot.
    /// Why: the residential census is the sum of the occupied residential buildings' populations; a lot under construction or abandoned adds nobody.
    fn residents_exist_only_with_occupied_houses(g) {
        let census = original!("cSC4DemandSimulator::PerformCensus", "the residential census sums the population of the occupied residential buildings");
        g.basic_city()?;
        mid_month(g)?;
        let occupied = g
            .city()
            .lots()?
            .iter()
            .filter(|l| matches!(l.zone, Zone::ResLow | Zone::ResMedium | Zone::ResHigh) && l.state == LotState::OCCUPIED)
            .count();
        let pop = g.city().population()?;
        g.note(format!("{occupied} occupied residential lots, population {pop}"));
        g.ensure((pop > 0) == (occupied > 0), format!("{census}: population {pop} with {occupied} occupied residential lots"))?;
        g.check_invariants()
    }
);
