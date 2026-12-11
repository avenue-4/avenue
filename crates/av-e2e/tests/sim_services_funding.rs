//! Service funding, strikes, crime, schools and health on the Basic city. Funding goes through
//! `g.setup()` because the budget window's expense sliders are a modal loop (`TODO(e2e-ui)`, like
//! tests/dept_funding_efficiency.rs). Reads happen mid-month (`settle`).
//!
//! Every expected value is the original's, recorded on the same Basic city with the same services at the same cells
//! (scenarios/evidence/original-weak/merged/sf_*.txt, recipe svc_probe.lua next to it; two runs per case, identical).
//! The values are unchanged when the original answers the load's edge-mismatch dialog with Cancel, as
//! `Game::load_template` does (scenarios/evidence/original-longrun-answered/, recipe svc_r6.lua).

use av_e2e::{Btn, Game, Menu, e2e_test, ids, original};

/// The police and fire departments' budget ids (av_advisors `DEPT_POLICE`, `DEPT_FIRE`).
const DEPT_POLICE: u32 = 0xa296_3983;
const DEPT_FIRE: u32 = 0x28f5_5a9f;
/// Fire station house, urgent care clinic, elementary school (scenarios/lua/catalog.lua).
const FIRE: (Menu, u32) = (Menu::Fire, 0xa9dd_1e4c);
const CLINIC: (Menu, u32) = (Menu::Health, 0x2a27_35a0);
const SCHOOL: (Menu, u32) = (Menu::Education, 0x89dd_094e);
const POLICE_AT: (i32, i32) = (24, 20);
const FIRE_AT: (i32, i32) = (24, 30);
const CLINIC_AT: (i32, i32) = (30, 20);
const SCHOOL_AT: (i32, i32) = (30, 30);

/// Whether `a` is `b` to the precision the original's values are recorded at.
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

/// Opens the Basic city with money, the camera over the building area.
fn start(g: &Game) -> Result<(), String> {
    g.basic_city()?;
    g.setup().funds(5_000_000)?;
    g.show_cells(14, 10, 40, 40)
}

/// Picks a catalog lot, clicks cell (x, z) with the place-lot tool and drops the tool.
fn plop(g: &Game, it: (Menu, u32), at: (i32, i32)) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("the tool is {:?} after picking 0x{:08x}", g.current_tool(), it.1),
    )?;
    g.map_click(at.0, at.1, Btn::Left)?;
    g.cancel()
}

/// Runs to the middle of the next month, after every monthly simulator has had its turn.
fn settle(g: &Game) -> Result<(), String> {
    g.run_months(1)?;
    g.run_days(14)?;
    Ok(())
}

/// Sets the funding, runs to mid-month and returns the station efficiencies of the department.
fn efficiencies(g: &Game, dept: u32, fraction: f32, fire: bool) -> Result<Vec<f32>, String> {
    g.setup().department_funding(dept, fraction)?;
    settle(g)?;
    if fire { g.city().fire_station_efficiencies() } else { g.city().police_station_efficiencies() }
}

e2e_test!(
    /// Behaviour: a fire station's efficiency is 0.8 with the department funded at 100% and 0.016 at 0%.
    /// Why: the efficiency is scaled by the department's funding (sf_fire_eff.txt).
    fn zero_fire_funding_lowers_station_efficiency(g) {
        let o = original!("cSC4FireProtectionSimulator::GetStationEfficiency", "a station's efficiency is scaled by the fire department's funding percentage");
        start(g)?;
        plop(g, FIRE, FIRE_AT)?;
        let full = efficiencies(g, DEPT_FIRE, 1.0, true)?;
        g.ensure(!full.is_empty(), format!("{o}: no fire station after the plop"))?;
        let none = efficiencies(g, DEPT_FIRE, 0.0, true)?;
        g.note(format!("fire efficiency at 100%: {full:?}, at 0%: {none:?}"));
        g.ensure(none.len() == full.len(), format!("{o}: station count {} -> {}", full.len(), none.len()))?;
        g.ensure(full.len() == 1 && near(full[0], 0.8), format!("{o}: efficiency at 100% is {full:?}, the original has [0.8]"))?;
        g.ensure(none.len() == 1 && near(none[0], 0.016), format!("{o}: efficiency at 0% is {none:?}, the original has [0.016]"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a police station's efficiency is 0 at 0% funding and 1 again once the funding is back at 100%.
    /// Why: efficiency follows the current funding, it has no memory of the cut (sf_police_restore.txt).
    fn restoring_police_funding_restores_efficiency(g) {
        let o = original!("cSC4PoliceSimulator::GetStationEfficiency", "a station's efficiency is scaled by the police department's current funding");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        let cut = efficiencies(g, DEPT_POLICE, 0.0, false)?;
        let back = efficiencies(g, DEPT_POLICE, 1.0, false)?;
        g.ensure(!cut.is_empty() && cut.len() == back.len(), format!("{o}: efficiencies {cut:?} / {back:?}"))?;
        g.ensure(cut.len() == 1 && near(cut[0], 0.0), format!("{o}: efficiency at 0% is {cut:?}, the original has [0]"))?;
        g.ensure(back.len() == 1 && near(back[0], 1.0), format!("{o}: efficiency after the funding returned is {back:?}, the original has [1]"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a police station's efficiency is 0 at 0% funding, 0.1 at 50% and 1 at 100%.
    /// Why: the efficiency grows with the funding (sf_police_mono.txt).
    fn police_efficiency_is_monotone_in_funding(g) {
        let o = original!("cSC4PoliceSimulator::GetStationEfficiency", "efficiency grows with the funding percentage");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        let e0 = efficiencies(g, DEPT_POLICE, 0.0, false)?;
        let e50 = efficiencies(g, DEPT_POLICE, 0.5, false)?;
        let e100 = efficiencies(g, DEPT_POLICE, 1.0, false)?;
        g.note(format!("police efficiency 0%: {e0:?}, 50%: {e50:?}, 100%: {e100:?}"));
        g.ensure(!e0.is_empty(), format!("{o}: no police station"))?;
        g.ensure(
            e0.len() == 1 && e50.len() == 1 && e100.len() == 1 && near(e0[0], 0.0) && near(e50[0], 0.1) && near(e100[0], 1.0),
            format!("{o}: efficiency {e0:?} / {e50:?} / {e100:?} at 0 / 50 / 100%, the original has [0] / [0.1] / [1]"),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a fire station's efficiency is 0.016 at 0% funding, 0.040512 at 50% and 0.8 at 100%.
    /// Why: the efficiency grows with the funding (sf_fire_mono.txt).
    fn fire_efficiency_is_monotone_in_funding(g) {
        let o = original!("cSC4FireProtectionSimulator::GetStationEfficiency", "efficiency grows with the funding percentage");
        start(g)?;
        plop(g, FIRE, FIRE_AT)?;
        let e0 = efficiencies(g, DEPT_FIRE, 0.0, true)?;
        let e50 = efficiencies(g, DEPT_FIRE, 0.5, true)?;
        let e100 = efficiencies(g, DEPT_FIRE, 1.0, true)?;
        g.note(format!("fire efficiency 0%: {e0:?}, 50%: {e50:?}, 100%: {e100:?}"));
        g.ensure(!e0.is_empty(), format!("{o}: no fire station"))?;
        g.ensure(
            e0.len() == 1 && e50.len() == 1 && e100.len() == 1 && near(e0[0], 0.016) && near(e50[0], 0.040512) && near(e100[0], 0.8),
            format!("{o}: efficiency {e0:?} / {e50:?} / {e100:?} at 0 / 50 / 100%, the original has [0.016] / [0.040512] / [0.8]"),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: with the police fully funded for two months there is no strike and the chance of one is 0; after two months at 0% the chance is 1 and the police are on strike.
    /// Why: the chance of a strike grows as the funding falls below the need (sf_police_strike.txt).
    fn full_police_funding_means_no_strike(g) {
        let o = original!("cSC4PoliceSimulator::GetChanceOfStrike", "the chance of a strike grows as the funding falls below the need");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        g.setup().department_funding(DEPT_POLICE, 1.0)?;
        g.run_months(2)?;
        let full_chance = g.city().police_chance_of_strike()?;
        let full_strike = g.city().police_on_strike()?;
        g.setup().department_funding(DEPT_POLICE, 0.0)?;
        g.run_months(2)?;
        let none_chance = g.city().police_chance_of_strike()?;
        g.note(format!("chance of strike: {full_chance} funded, {none_chance} unfunded"));
        g.ensure(!full_strike, format!("{o}: the police are on strike at full funding"))?;
        g.ensure(near(full_chance, 0.0), format!("{o}: chance {full_chance} funded, the original has 0"))?;
        g.ensure(near(none_chance, 1.0), format!("{o}: chance {none_chance} unfunded, the original has 1"))?;
        g.ensure(g.city().police_on_strike()?, format!("{o}: the police are not on strike unfunded, the original's are"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: with the fire department funded at 100% for two months there is no strike and the chance of one is 0; after two months at 0% the chance is 1 and the firefighters are on strike.
    /// Why: the chance of a strike grows as the funding falls below the need (sf_fire_strike.txt).
    fn unfunded_fire_department_risks_a_strike(g) {
        let o = original!("cSC4FireProtectionSimulator::GetChanceOfStrike", "the chance of a strike grows as the funding falls below the need");
        start(g)?;
        plop(g, FIRE, FIRE_AT)?;
        g.setup().department_funding(DEPT_FIRE, 1.0)?;
        g.run_months(2)?;
        let full_chance = g.city().fire_chance_of_strike()?;
        g.ensure(!g.city().fire_on_strike()?, format!("{o}: the firefighters are on strike at full funding"))?;
        g.setup().department_funding(DEPT_FIRE, 0.0)?;
        g.run_months(2)?;
        let none_chance = g.city().fire_chance_of_strike()?;
        g.note(format!("chance of fire strike: {full_chance} funded, {none_chance} unfunded"));
        g.ensure(near(full_chance, 0.0), format!("{o}: chance {full_chance} funded, the original has 0"))?;
        g.ensure(near(none_chance, 1.0), format!("{o}: chance {none_chance} with the department unfunded, the original has 1"))?;
        g.ensure(g.city().fire_on_strike()?, format!("{o}: the firefighters are not on strike unfunded, the original's are"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the funding set on a department reads back from the budget, and the police department's expenses are 40 at 100% and 0 at 0% with a kiosk standing.
    /// Why: the department's funding percentage drives its current expenses (sf_dept_expenses.txt).
    fn department_expenses_follow_funding(g) {
        let o = original!("cSC4BudgetSimulator::GetDepartmentBudget", "the department's funding percentage drives its current expenses");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        g.setup().department_funding(DEPT_POLICE, 1.0)?;
        settle(g)?;
        let full = g.city().department(DEPT_POLICE)?;
        g.setup().department_funding(DEPT_POLICE, 0.0)?;
        settle(g)?;
        let none = g.city().department(DEPT_POLICE)?;
        g.note(format!("police expenses {} at {}, {} at {}", full.total_expenses, full.funding, none.total_expenses, none.funding));
        g.ensure((full.funding - 1.0).abs() < 0.01, format!("{o}: funding reads {} after setting 100%", full.funding))?;
        g.ensure(none.funding.abs() < 0.01, format!("{o}: funding reads {} after setting 0%", none.funding))?;
        g.ensure(full.total_expenses == 40 && none.total_expenses == 0, format!("{o}: expenses {} at 100% and {} at 0%, the original has 40 and 0", full.total_expenses, none.total_expenses))?;
        g.check_invariants()
    }
);

/// Runs the Basic city for two months (with a police kiosk beside the zones when asked) and
/// returns the crime grid sum and the average crime.
fn crime_after_two_months(g: &Game, kiosk: bool) -> Result<(i64, i32), String> {
    start(g)?;
    if kiosk {
        // Next to the residential block (x 12..15), so its coverage reaches the people.
        plop(g, ids::lot::POLICE_KIOSK, (18, 22))?;
    }
    g.run_months(2)?;
    g.run_days(14)?;
    let c = g.city();
    Ok((c.services()?.crime_sum, c.crime_average()?))
}

e2e_test!(
    /// Behaviour: the Basic city run two and a half months has no crime at all (grid sum 0, average 0), with and without a police kiosk beside its residential block.
    /// Why: crime comes from dense, unemployed or poor zones and the Basic city has none, so the original shows 0 in both runs (sf_crime_bare.txt, sf_crime_kiosk.txt). This test cannot show that coverage lowers crime: no original city of this size has crime to lower (only the big city has, and that one is covered by big_city_reload_determinism).
    fn basic_city_has_no_crime_with_or_without_a_police_kiosk(g) {
        let o = original!("cSC4CrimeSimulator::UpdateCrimeGrid", "the crime of a cell is reduced by the police coverage over it");
        let (bare_sum, bare_avg) = crime_after_two_months(g, false)?;
        let (guarded_sum, guarded_avg) = crime_after_two_months(g, true)?;
        g.note(format!("crime sum {bare_sum} -> {guarded_sum}, average {bare_avg} -> {guarded_avg}"));
        g.ensure(bare_sum == 0 && bare_avg == 0, format!("{o}: crime sum {bare_sum}, average {bare_avg} without a kiosk; the original has 0 and 0"))?;
        g.ensure(guarded_sum == 0 && guarded_avg == 0, format!("{o}: crime sum {guarded_sum}, average {guarded_avg} with a kiosk; the original has 0 and 0"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: an urgent care clinic takes the hospital building count from 0 to 1 and the health system rating from 0 to 1.
    /// Why: the rating is built from the capacity of the hospital buildings against the population (sf_clinic.txt).
    fn clinic_adds_a_hospital_building(g) {
        let o = original!("cSC4ResidentialSimulator::GetHospitalBuildingCount", "counts the hospital and clinic buildings the city holds");
        start(g)?;
        settle(g)?;
        let (n0, r0) = (g.city().hospital_building_count()?, g.city().health_rating()?);
        plop(g, CLINIC, CLINIC_AT)?;
        settle(g)?;
        let (n1, r1) = (g.city().hospital_building_count()?, g.city().health_rating()?);
        g.note(format!("hospitals {n0} -> {n1}, rating {r0} -> {r1}"));
        g.ensure(n1 == n0 + 1, format!("{o}: hospital buildings {n0} -> {n1}"))?;
        g.ensure(n0 == 0 && near(r0, 0.0) && near(r1, 1.0), format!("{o}: hospitals {n0} -> {n1}, rating {r0} -> {r1}; the original has 0 -> 1 and 0 -> 1"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a K-8 school takes the school building count from 0 to 1 and the school system rating from 0 to 1.
    /// Why: the rating is built from the school capacity against the school-age population (sf_school.txt).
    fn school_adds_a_school_building(g) {
        let o = original!("cSC4ResidentialSimulator::GetSchoolBuildingCount", "counts the school buildings the city holds");
        start(g)?;
        settle(g)?;
        let (n0, r0) = (g.city().school_building_count()?, g.city().school_rating()?);
        plop(g, SCHOOL, SCHOOL_AT)?;
        settle(g)?;
        let (n1, r1) = (g.city().school_building_count()?, g.city().school_rating()?);
        g.note(format!("schools {n0} -> {n1}, rating {r0} -> {r1}"));
        g.ensure(n1 == n0 + 1, format!("{o}: school buildings {n0} -> {n1}"))?;
        g.ensure(n0 == 0 && near(r0, 0.0) && near(r1, 1.0), format!("{o}: schools {n0} -> {n1}, rating {r0} -> {r1}; the original has 0 -> 1 and 0 -> 1"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: with the clinic and the school standing the counts and both ratings are 1 and the monthly expense is 1119; bulldozing them takes both counts and both ratings back to 0 and the expense back to 319.
    /// Why: the simulator forgets a building when it is demolished (sf_bulldoze.txt).
    fn bulldozed_health_and_school_buildings_leave_the_counts(g) {
        let o = original!("cSC4ResidentialSimulator::GetSchoolBuildingCount", "the building lists drop demolished buildings");
        start(g)?;
        settle(g)?;
        let (h0, s0) = (g.city().hospital_building_count()?, g.city().school_building_count()?);
        plop(g, CLINIC, CLINIC_AT)?;
        plop(g, SCHOOL, SCHOOL_AT)?;
        settle(g)?;
        g.ensure(
            g.city().hospital_building_count()? == h0 + 1 && g.city().school_building_count()? == s0 + 1,
            "precondition: the clinic and the school are counted",
        )?;
        let (school, health, built) = (g.city().school_rating()?, g.city().health_rating()?, g.city().monthly_expense()?);
        g.ensure(
            near(school, 1.0) && near(health, 1.0) && built == 1119,
            format!("{o}: ratings {school} / {health}, monthly expense {built} with both standing; the original has 1 / 1 and 1119"),
        )?;
        g.setup().demolish(CLINIC_AT.0 - 4, CLINIC_AT.1 - 4, SCHOOL_AT.0 + 8, SCHOOL_AT.1 + 4)?;
        settle(g)?;
        let (h1, s1) = (g.city().hospital_building_count()?, g.city().school_building_count()?);
        g.ensure(h0 == 0 && s0 == 0 && h1 == 0 && s1 == 0, format!("{o}: hospitals {h0} -> {h1}, schools {s0} -> {s1} after the bulldoze; the original has 0 -> 0 on both"))?;
        g.ensure(near(g.city().school_rating()?, 0.0) && near(g.city().health_rating()?, 0.0), format!("{o}: ratings {} / {} after the bulldoze, the original has 0 / 0", g.city().school_rating()?, g.city().health_rating()?))?;
        let cleared = g.city().monthly_expense()?;
        g.ensure(cleared == 319, format!("{o}: monthly expense {cleared} after the bulldoze, the original has 319"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the grown Basic city without school or hospital buildings has a school rating of 0 and a health rating of 0.
    /// Why: both ratings are the capacity of those buildings against the population, and there are none (sf_ratings.txt).
    fn school_and_health_ratings_are_zero_without_buildings(g) {
        let o = original!("cISC4ResidentialSimulator::GetSchoolSystemRating", "the rating is a fraction between 0 and 1");
        g.basic_city()?;
        settle(g)?;
        let (s, h) = (g.city().school_rating()?, g.city().health_rating()?);
        g.note(format!("school {s}, health {h}"));
        g.ensure(near(s, 0.0), format!("{o}: school rating {s}, the original has 0"))?;
        g.ensure(near(h, 0.0), format!("{o}: health rating {h}, the original has 0"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the Basic city's monthly expense is 319 and 1284 with a kiosk, a fire station, a clinic and a school standing.
    /// Why: the upkeep of the service buildings shows up in the next month's expenses (sf_expense.txt).
    fn service_buildings_add_monthly_expense(g) {
        let o = original!("cSC4BudgetSimulator::GetMonthlyExpense", "the monthly expense sums every department's current expenses, which include the service buildings' upkeep");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        settle(g)?;
        let bare = g.city().monthly_expense()?;
        g.show_cells(14, 10, 40, 40)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        plop(g, FIRE, FIRE_AT)?;
        plop(g, CLINIC, CLINIC_AT)?;
        plop(g, SCHOOL, SCHOOL_AT)?;
        settle(g)?;
        let with = g.city().monthly_expense()?;
        g.note(format!("monthly expense {bare} -> {with}"));
        g.ensure(bare == 319 && with == 1284, format!("{o}: monthly expense {bare} -> {with}; the original has 319 -> 1284"))?;
        g.check_invariants()
    }
);
