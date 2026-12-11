//! Long-run relations on the grown template cities: people against jobs, power and water use
//! against the city's size, and demand against the tax rate set in setup.
//!
//! Flow, the same on both sides: the template is loaded and the edge-mismatch dialog the load raises is answered with
//! its declining button (Cancel, 0x6a4d0a71: keep the terrain), as a player does. The edge reconciliation then returns,
//! the symmetric-connections message follows and the power and plumbing simulators run. `Game::load_template` plays
//! this flow in the port.
//!
//! Every expected value is the original's, recorded on the same towns with the dialog answered that way
//! (scenarios/evidence/original-longrun-answered/: README.txt, recipe svc_r6.lua, two runs per case in
//! run1/ and run2/lr_*.result.txt). The two runs are identical except on the Traffic town, where the original varies
//! from run to run and the range over its two runs is asserted.
//!
//! The tax pages of the budget window are modal loops the harness cannot click into yet, so the
//! rates are arranged with `g.setup()` (`TODO(e2e-ui)`). Monthly figures are read mid-month.

use av_e2e::state::lots::{DemandKind, LotState};
use av_e2e::state::{TaxGroup, Zone};
use av_e2e::{Game, Template, e2e_test, original};

/// Runs `months` whole months and then half a month.
fn mid_month(g: &Game, months: i64) -> Result<(), String> {
    g.run_months(months)?;
    g.run_days(14)?;
    Ok(())
}

/// Workers in the occupied commercial and industrial lots.
fn jobs(g: &Game) -> Result<u32, String> {
    Ok(g.city()
        .lots()?
        .iter()
        .filter(|l| {
            l.state == LotState::OCCUPIED
                && matches!(
                    l.zone,
                    Zone::ComLow
                        | Zone::ComMedium
                        | Zone::ComHigh
                        | Zone::Agriculture
                        | Zone::IndMedium
                        | Zone::IndHigh
                )
        })
        .map(|l| l.population)
        .sum())
}

/// Workers in the occupied industrial lots, farms included.
fn industrial_jobs(g: &Game) -> Result<u32, String> {
    Ok(g.city()
        .lots()?
        .iter()
        .filter(|l| {
            l.state == LotState::OCCUPIED && matches!(l.zone, Zone::Agriculture | Zone::IndMedium | Zone::IndHigh)
        })
        .map(|l| l.population)
        .sum())
}

/// The sum of the demands of `kinds`.
fn demand_sum(g: &Game, kinds: &[DemandKind]) -> Result<f32, String> {
    let mut sum = 0.0;
    for k in kinds {
        sum += g.city().demand(*k)?;
    }
    Ok(sum)
}

/// Residents in the occupied residential lots.
fn residential_lot_population(g: &Game) -> Result<u32, String> {
    Ok(g.city()
        .lots()?
        .iter()
        .filter(|l| l.state == LotState::OCCUPIED && matches!(l.zone, Zone::ResLow | Zone::ResMedium | Zone::ResHigh))
        .map(|l| l.population)
        .sum())
}

const RESIDENTIAL: [DemandKind; 3] = [DemandKind::ResLow, DemandKind::ResMedium, DemandKind::ResHigh];
const INDUSTRIAL: [DemandKind; 4] =
    [DemandKind::IndAgriculture, DemandKind::IndDirty, DemandKind::IndManufacturing, DemandKind::IndHighTech];

/// The summed demand of `kinds` after four months in a fresh Basic city whose `group` is taxed at `pct`.
fn demand_at_rate(g: &Game, group: TaxGroup, pct: f32, kinds: &[DemandKind]) -> Result<f32, String> {
    g.load_template(Template::Basic)?;
    g.setup().funds(5_000_000)?;
    // TODO(e2e-ui): the taxes page is a modal loop.
    g.setup().tax_rate(group, pct)?;
    mid_month(g, 4)?;
    demand_sum(g, kinds)
}

e2e_test!(
    /// Behaviour: the road grid town of the Traffic template, a month and a half after it was loaded, has 2394..=2440 residents and 1536..=1594 jobs, 1148..=1184 of them industrial, residential demand 1010 in -2750..=-2697, 1020 in -21..=-11 and 1030 at 0 (the original's two runs differ inside these ranges).
    /// Why: the censuses of the demand simulator count the occupied houses and the occupied workplaces; the original's recording is lr_traffic.result.txt.
    #[ignore = "B0649: residential demands -2744 / 0 / 0 vs the original's -2750..=-2697 / -21..=-11 / 0; the agents' visit order still differs from the original's"]
    fn traffic_town_has_residents_and_jobs(g) {
        let census = original!("cSC4DemandSimulator::PerformCensus", "counts the residents of the occupied houses and the jobs of the occupied workplaces");
        g.load_template(Template::Traffic)?;
        mid_month(g, 1)?;
        let pop = g.city().population()?;
        let work = jobs(g)?;
        g.note(format!("population {pop}, jobs {work}"));
        g.ensure((2394..=2440).contains(&pop), format!("{census}: {pop} residents in the Traffic town, the original has 2394..=2440"))?;
        g.ensure((1536..=1594).contains(&work), format!("{census}: {work} jobs in the Traffic town, the original has 1536..=1594"))?;
        let ind = industrial_jobs(g)?;
        g.ensure((1148..=1184).contains(&ind), format!("{census}: {ind} industrial jobs in the Traffic town, the original has 1148..=1184"))?;
        let d = |k| g.city().demand(k);
        let (r1, r2, r3) = (d(DemandKind::ResLow)?, d(DemandKind::ResMedium)?, d(DemandKind::ResHigh)?);
        g.ensure(
            (-2750.0..=-2697.0).contains(&r1.round()) && (-21.0..=-11.0).contains(&r2.round()) && r3.round() == 0.0,
            format!("{census}: residential demands {r1} / {r2} / {r3}, the original has -2750..=-2697 / -21..=-11 / 0"),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a year later (month 13) the Traffic town has 2460..=2487 residents and 1542..=1594 jobs and finite demands; residential demand 1010 is in -2811..=-2771, 1020 in -11..=0, 1030 is 0.
    /// Why: the residential simulator keeps growing and replacing buildings and the town settles; the original's recording is lr_traffic.result.txt (range over its two runs, which differ).
    fn traffic_town_survives_another_year(g) {
        let res = original!("cSC4ResidentialSimulator::DoDailySimulation", "grows and ages residential buildings, so a served town keeps its residents");
        g.load_template(Template::Traffic)?;
        mid_month(g, 1)?;
        let pop0 = g.city().population()?;
        mid_month(g, 12)?;
        let pop1 = g.city().population()?;
        let work = jobs(g)?;
        g.note(format!("population {pop0} -> {pop1}, jobs {work}"));
        g.ensure((2460..=2487).contains(&pop1), format!("{res}: population {pop1} a year later, the original has 2460..=2487"))?;
        g.ensure((1542..=1594).contains(&work), format!("{res}: {work} jobs a year later, the original has 1542..=1594"))?;
        for (k, v) in g.city().demands()? {
            g.ensure(v.is_finite(), format!("{res}: demand {k:?} is {v}"))?;
        }
        let d = |k| g.city().demand(k);
        g.ensure((-2811.0..=-2771.0).contains(&d(DemandKind::ResLow)?.round()), format!("{res}: residential demand 1010 is {}", d(DemandKind::ResLow)?))?;
        g.ensure((-11.0..=0.0).contains(&d(DemandKind::ResMedium)?.round()), format!("{res}: residential demand 1020 is {}", d(DemandKind::ResMedium)?))?;
        g.ensure(d(DemandKind::ResHigh)?.round() == 0.0, format!("{res}: residential demand 1030 is {}", d(DemandKind::ResHigh)?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the Basic city a month and a half after it was loaded has 194 residents and 163 jobs, all of them in industrial lots.
    /// Why: the Basic recipe zones only residential and industrial land, so every job counted by the census is an industrial one; the original's values are in lr_basic_m1.result.txt.
    #[ignore = "B0649: 222 residents vs the original's 194; the agents' visit order still differs from the original's"]
    fn basic_city_jobs_are_industrial(g) {
        let census = original!("cSC4DemandSimulator::GetJobsBySensus", "jobs are the capacity of the occupied non-residential buildings");
        g.basic_city()?;
        mid_month(g, 1)?;
        let all = jobs(g)?;
        let ind = industrial_jobs(g)?;
        g.note(format!("jobs {all}, industrial {ind}"));
        g.ensure(g.city().population()? == 194, format!("{census}: {} residents in the Basic city, the original has 194", g.city().population()?))?;
        g.ensure(all == 163 && ind == 163, format!("{census}: {all} jobs, {ind} industrial; the original has 163 and 163"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: an empty tile draws no power and the Basic city draws 175 in its first month and a half.
    /// Why: every powered building draws from the grid, and the power simulator reports what the consumers ask for each month (lr_flat_m1.result.txt, lr_basic_m1.result.txt).
    #[ignore = "B0649: 178 vs the original's 175; the agents' visit order still differs from the original's"]
    fn city_uses_more_power_than_an_empty_tile(g) {
        let pw = original!("cSC4PowerSimulator::GetMonthlyConsumption", "the energy the powered consumers drew during the month");
        g.load_template(Template::FlatEmpty)?;
        mid_month(g, 1)?;
        let empty = g.city().power_monthly_consumption()?;
        g.basic_city()?;
        mid_month(g, 1)?;
        let city = g.city().power_monthly_consumption()?;
        g.note(format!("monthly power consumption: empty tile {empty}, Basic city {city}"));
        g.ensure(empty == 0 && city == 175, format!("{pw}: Basic city consumes {city}, empty tile {empty}; the original has 175 and 0"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the Basic city has 54 powered consumers, none unpowered, and one power plant.
    /// Why: houses and factories are consumers of the grid and the coal plant of the recipe serves them (lr_basic_m1.result.txt).
    #[ignore = "B0649: 55 powered vs the original's 54; the agents' visit order still differs from the original's"]
    fn basic_city_has_powered_consumers(g) {
        let pw = original!("cSC4PowerSimulator::GetPoweredConsumerCount", "counts the consumer buildings the grid reaches");
        g.basic_city()?;
        mid_month(g, 1)?;
        let on = g.city().power_powered_consumers()?;
        let off = g.city().power_unpowered_consumers()?;
        g.note(format!("powered consumers {on}, unpowered {off}"));
        g.ensure(on == 54 && off == 0, format!("{pw}: powered {on}, unpowered {off}; the original has 54 and 0"))?;
        g.ensure(g.city().power_plant_count()? == 1, format!("{pw}: {} power plants in the Basic city, the original has 1", g.city().power_plant_count()?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: an empty tile consumes no water and the Basic city consumes 348.
    /// Why: every watered building draws water from the plumbing network, which reports its consumption (lr_flat_m1.result.txt, lr_basic_m1.result.txt).
    #[ignore = "B0649: 354 vs the original's 348; the agents' visit order still differs from the original's"]
    fn city_uses_more_water_than_an_empty_tile(g) {
        let wt = original!("cSC4PlumbingSimulator::GetWaterConsumed", "the water the buildings on the network drew");
        g.load_template(Template::FlatEmpty)?;
        mid_month(g, 1)?;
        let empty = g.city().water_consumed()?;
        g.basic_city()?;
        mid_month(g, 1)?;
        let city = g.city().water_consumed()?;
        g.note(format!("water consumed: empty tile {empty}, Basic city {city}"));
        g.ensure(empty == 0 && city == 348, format!("{wt}: Basic city consumes {city}, empty tile {empty}; the original has 348 and 0"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a month and a half after the Basic city is loaded, its network has 80 pipes and the plumbing simulator counts 49 watered and 5 unwatered buildings.
    /// Why: the plumbing simulator's idle steps wait for the symmetric-connections message the edge reconciliation posts once the dialog is answered; then a full pass over the network counts the buildings a producer reaches and those it does not. The counts are not saved, so they only exist after that pass (lr_basic_m1.result.txt).
    #[ignore = "B0649: 49 watered and 6 unwatered vs the original's 49 and 5; the agents' visit order still differs from the original's"]
    fn basic_city_water_network_counts_watered_buildings_after_load(g) {
        let wt = original!("cSC4PlumbingSimulator::GetNumWateredBuildings", "counts the buildings reached by water from a producer");
        g.basic_city()?;
        mid_month(g, 1)?;
        let pipes = g.city().water_pipes()?;
        let watered = g.city().water_watered_buildings()?;
        let unwatered = g.city().water_unwatered_buildings()?;
        g.note(format!("pipes {pipes}, watered buildings {watered}, unwatered {unwatered}"));
        g.ensure(
            pipes == 80 && watered == 49 && unwatered == 5,
            format!("{wt}: pipes {pipes}, watered buildings {watered}, unwatered {unwatered}; the original has 80, 49 and 5"),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: after four months a Basic city taxed at 3% has residential demand -236 and 218 residents in its houses, the same city taxed at 20% has -201 and 185.
    /// Why: the tax modifier raises residential demand at a low rate, so the lot developer builds more houses, and those fill the demand: the low-tax city ends with the lower active demand (lr_rtax_3.result.txt, lr_rtax_20.result.txt).
    #[ignore = "B0649: demand -242 at 3% and -242 at 20% vs the original's -236 and -201; the agents' visit order still differs from the original's"]
    fn low_residential_tax_builds_more_houses(g) {
        let dem = original!("cSC4DemandSimulator::UpdateTaxAndEconomyModifiers", "the tax rate of a family lowers the demand of that family");
        let low = demand_at_rate(g, TaxGroup::Residential, 3.0, &RESIDENTIAL)?;
        let low_pop = residential_lot_population(g)?;
        let high = demand_at_rate(g, TaxGroup::Residential, 20.0, &RESIDENTIAL)?;
        let high_pop = residential_lot_population(g)?;
        g.note(format!("residential demand sum: {low} at 3%, {high} at 20%; residents in houses {low_pop} and {high_pop}"));
        g.ensure(low.round() == -236.0 && high.round() == -201.0, format!("{dem}: residential demand {low} at 3% and {high} at 20%; the original has -236 and -201"))?;
        g.ensure(low_pop == 218 && high_pop == 185, format!("{dem}: residents in houses {low_pop} at 3% and {high_pop} at 20%; the original has 218 and 185"))?;
        g.check_invariants()
    }
);

/// Industrial jobs after four months in a fresh Basic city whose industry is taxed at `pct`, with the summed
/// industrial demand for the note.
fn industry_at_rate(g: &Game, pct: f32) -> Result<(u32, f32), String> {
    let demand = demand_at_rate(g, TaxGroup::Industrial, pct, &INDUSTRIAL)?;
    Ok((industrial_jobs(g)?, demand))
}

e2e_test!(
    /// Behaviour: after four months a Basic city whose industry is taxed at 3% has 173 industrial jobs and industrial demand -287, the same city taxed at 20% has 163 and -209.
    /// Why: the tax modifier lowers industrial demand at a high rate, so the lot developer builds less industry. The
    /// effect shows in what gets built, not in the demand read afterwards: the new industry fills the demand, so the
    /// active demand of the low-tax city ends lower (lr_itax_3.result.txt, lr_itax_20.result.txt; the original's
    /// sim_d17_tax_jump.lua shows the same shape: 23 industrial buildings at 2% against 18 at 9%).
    #[ignore = "B0649: 174 jobs at 3% and 169 at 20% vs the original's 173 and 163; the agents' visit order still differs from the original's"]
    fn low_industrial_tax_grows_more_industry(g) {
        let dem = original!("cSC4DemandSimulator::UpdateTaxAndEconomyModifiers", "the industrial tax rate lowers industrial demand, so less industry is built");
        let (low, low_demand) = industry_at_rate(g, 3.0)?;
        let (high, high_demand) = industry_at_rate(g, 20.0)?;
        g.note(format!("industrial jobs: {low} at 3%, {high} at 20% (demand {low_demand} and {high_demand})"));
        g.ensure(low == 173 && high == 163, format!("{dem}: {low} industrial jobs at 3% and {high} at 20%; the original has 173 and 163"))?;
        g.ensure(low_demand.round() == -287.0 && high_demand.round() == -209.0, format!("{dem}: industrial demand {low_demand} and {high_demand}; the original has -287 and -209"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: two and a half months in, an empty tile collects no tax and the Basic city collects 158.
    /// Why: tax income comes from the taxable value of occupied buildings; an empty tile has none (lr_flat_m2.result.txt, lr_basic_m2.result.txt).
    #[ignore = "B0649: 155 vs the original's 158; the agents' visit order still differs from the original's"]
    fn only_a_built_city_pays_tax(g) {
        let inc = original!("cSC4BudgetSimulator::GetTaxIncome", "tax income comes from the taxable value of the buildings");
        g.load_template(Template::FlatEmpty)?;
        mid_month(g, 2)?;
        let empty = g.city().tax_income()?;
        g.basic_city()?;
        mid_month(g, 2)?;
        let city = g.city().tax_income()?;
        g.note(format!("tax income: empty tile {empty}, Basic city {city}"));
        g.ensure(empty == 0, format!("{inc}: empty tile collects {empty}"))?;
        g.ensure(city == 158, format!("{inc}: Basic city collects {city}, the original 158"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the Basic city after two more years (2003-01-15, funds 5,000,000) has 217 residents, 163 jobs, one power plant, and 49 watered and 5 unwatered buildings.
    /// Why: a served city does not drain itself, and with the edge dialog answered the plumbing simulator keeps counting the buildings its network reaches (lr_basic_24.result.txt).
    #[ignore = "B0649: population 222, jobs 169, plants 1 vs the original's 217, 163, 1; the agents' visit order still differs from the original's"]
    fn basic_city_runs_two_more_years(g) {
        let sim = original!("cSC4ResidentialSimulator::DoDailySimulation", "keeps growing and aging the residential buildings of a served city");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        mid_month(g, 24)?;
        let pop = g.city().population()?;
        let work = jobs(g)?;
        let plants = g.city().power_plant_count()?;
        g.note(format!("after two years: population {pop}, jobs {work}, plants {plants}"));
        g.ensure(pop == 217 && work == 163 && plants == 1, format!("{sim}: population {pop}, jobs {work}, plants {plants}; the original has 217, 163, 1"))?;
        let watered = g.city().water_watered_buildings()?;
        let unwatered = g.city().water_unwatered_buildings()?;
        g.ensure(watered == 49 && unwatered == 5, format!("{sim}: watered buildings {watered}, unwatered {unwatered} after two years; the original has 49 and 5"))?;
        g.check_invariants()
    }
);
