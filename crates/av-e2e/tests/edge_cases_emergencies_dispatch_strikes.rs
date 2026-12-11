//! Bug hunt: emergencies on a built city, the dispatch tools and department strikes.
//!
//! 1. Fire + Fire Dispatch: the Basic city gets a road branch with a fire station plopped beside
//!    it; a fire is lit on a built residential lot; Control F (the KEYCFG binding of
//!    DispatchFireTool, with the command as a fallback) makes the dispatch tool current; a click
//!    on the burning lot dispatches the firefighters; frames run until the disaster ends, then a
//!    month. No panic, the state reads clean and the double save is identical.
//! 2. Strikes + Police Dispatch: a school, a clinic, a police precinct and a fire station are
//!    plopped beside a new road; every department that is not fixed-funded goes to 0% for four
//!    months (the chance of a police and a fire strike must rise above zero); Control P makes the
//!    police dispatch tool current and a click on a residential lot dispatches it; every
//!    department goes back to 100% (clamped to its maximum) for three months: the chance of a
//!    strike falls back and no station is less efficient than while unfunded; `check_invariants`.
//!
//! What must hold everywhere: no panic, no dialog left open. Each test boots its own game in a
//! child process and skips without game data.

mod common;

use av_e2e::read::Area;
use av_e2e::state::disasters::DisasterKind;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, Net, e2e_test, original};
use common::{click_cell, draw, find_item, hover_path, lots_in};

/// Lot configuration ids (scenarios/lua/catalog.lua).
mod lot {
    /// CV1x2_2engineStationHouse.
    pub const FIRE_STATION: u32 = 0xa9dd_1e4c;
    /// CV1x2_UrgentCareClinic_0311.
    pub const CLINIC: u32 = 0x2a27_35a0;
    /// CV3x3_K-8SmallSchool_0314.
    pub const K8_SCHOOL: u32 = 0x89dd_094e;
    /// CV3X2_4carLocalPrecinct.
    pub const POLICE_PRECINCT: u32 = 0x69de_426b;
    /// CV1x1_PoliceKiosk (the fallback when the precinct places nothing).
    pub const POLICE_KIOSK: u32 = 0x6bb9_42d7;
}

/// The police and fire departments' budget ids (av_advisors `DEPT_POLICE`, `DEPT_FIRE`).
const DEPT_POLICE: u32 = 0xa296_3983;
const DEPT_FIRE: u32 = 0x28f5_5a9f;
/// The input control both dispatch commands make current (mode 1 fire, mode 0 police).
const DISPATCH_TOOL: &str = "cSC4ViewInputControlDispatch";
/// Every menu a civic lot may sit in.
const CIVIC_MENUS: [Menu; 4] = [Menu::Education, Menu::Health, Menu::Police, Menu::Fire];
/// The road branch south of the Basic city's zones: down from the end of its road at (11, 40),
/// then east along z = 42. The civic lots go south of it.
const BRANCH: [(i32, i32); 3] = [(11, 40), (11, 42), (44, 42)];
/// Where the civic lots are aimed, south of the branch (x of each, z = 44).
const CIVIC_ROW_Z: i32 = 44;

/// Plops `id` (found in `menus`) with the cursor on (x, z), turning the lot with Home 0..=3 times
/// until a click places it. None when the item is locked or no facing fits.
fn plop(g: &Game, id: u32, menus: &[Menu], x: i32, z: i32) -> Result<Option<LotInfo>, String> {
    let place = original!(
        "cSC4ViewInputControlPlaceLot::PlaceLot",
        "a click with the lot tool places the picked lot under the cursor, with the building ConstructDefaultLot made"
    );
    let Some((menu, row)) = find_item(g, id, menus)? else {
        g.note(format!("0x{id:08x} is in none of {menus:?}"));
        return Ok(None);
    };
    if !row.enabled {
        g.note(format!("0x{id:08x} ({}) is locked in {menu:?}", row.name));
        return Ok(None);
    }
    let area = Area::new(x - 6, z - 6, x + 6, z + 6);
    let before = lots_in(g, area)?;
    for turns in 0..4 {
        g.pick(menu, id)?;
        for _ in 0..turns {
            g.key("home")?;
        }
        hover_path(g, &[(x - 1, z), (x, z)])?;
        click_cell(g, x, z)?;
        g.cancel()?;
        g.frames(2);
        g.check_state()?;
        if let Some(l) = lots_in(g, area)?.into_iter().find(|l| l.config == id && !before.contains(l)) {
            g.ensure(
                l.building.is_some(),
                format!("{place}: lot 0x{id:08x} ({}) at {},{} has no building", row.name, l.x, l.z),
            )?;
            return Ok(Some(l));
        }
    }
    g.note(format!("0x{id:08x} ({}) placed nothing at {x},{z}", row.name));
    Ok(None)
}

/// The Basic city with money to spend and the road branch south of its zones.
fn city_with_branch(g: &Game) -> Result<(), String> {
    g.basic_city()?;
    g.setup().funds(5_000_000)?;
    // The whole branch and the civic row south of it on screen before the drags.
    g.show_cells(8, 36, 46, CIVIC_ROW_Z + 4)?;
    // One straight drag per leg: the network tool routes its own path from the press cell to
    // the release cell (the middle point of one drag does not steer it), and an L from (11, 40)
    // to (44, 42) may run along z = 40 through the developed residential lots at x 12..15.
    for leg in BRANCH.windows(2) {
        draw(g, Net::Road, leg)?;
    }
    let road = g.net_cells_of(Net::Road, Area::new(12, 42, 44, 42))?;
    g.ensure(!road.is_empty(), "the road branch along z = 42 laid no road piece")
}

/// Makes the dispatch tool current with `key` (its KEYCFG binding in SimCity_1.dat 0x6a9362ef:
/// Control F fire, Control P police). When the key does not, the binding is reported and the
/// command `cmd` is run so the rest of the scenario still runs. Returns whether the key worked.
fn dispatch_tool(g: &Game, key: &str, cmd: &str) -> Result<bool, String> {
    let menu = original!(
        "cSC4View3DWin::DoDisasterCopingMenu",
        "the dispatch commands make cSC4ViewInputControlDispatch current (fire mode 1, police mode 0) in an established city"
    );
    g.key(key)?;
    g.frames(3);
    if g.current_tool().as_deref() == Some(DISPATCH_TOOL) {
        return Ok(true);
    }
    g.note(format!("{key} left the tool at {:?}; running {cmd}", g.current_tool()));
    let r = g.k.exec(cmd);
    g.ensure(r.status == 0, format!("{menu}: {cmd} answered status {}", r.status))?;
    g.frames(3);
    g.ensure(
        g.current_tool().as_deref() == Some(DISPATCH_TOOL),
        format!("{menu}: after {cmd} the tool is {:?}, not {DISPATCH_TOOL}", g.current_tool()),
    )?;
    Ok(false)
}

/// Frames until no disaster is ongoing. A disaster's start pauses the clock for emergencies, and only its end resumes it, so the time helpers cannot run while one plays out.
fn wait_disasters_over(g: &Game, what: &str) -> Result<(), String> {
    let ended = original!(
        "cSC4DisasterLayer::DisasterHasEnded",
        "the last disaster's end emergency-resumes the clock the first one's start emergency-paused"
    );
    let f0 = g.frame_count();
    g.wait_until(&format!("{ended}: the disasters to end after {what}"), 6000, |g| {
        !g.city().disaster_ongoing().unwrap_or(true)
    })?;
    g.note(format!("disasters over after {what}: {} frames", g.frame_count() - f0));
    Ok(())
}

/// The built residential lots of the city, in x/z order.
fn built_residential(g: &Game) -> Result<Vec<LotInfo>, String> {
    let (w, h) = g.city().size_cells()?;
    let mut v: Vec<LotInfo> = g
        .city()
        .lots_in(Area::new(0, 0, w as i32 - 1, h as i32 - 1))?
        .into_iter()
        .filter(|l| l.zone.is_residential() && l.building.is_some())
        .collect();
    v.sort_by_key(|l| (l.x, l.z));
    Ok(v)
}

/// The funding fraction every department not fixed-funded is set to, clamped to its maximum.
/// Returns the (id, fraction asked) pairs.
fn fund_all(g: &Game, fraction: f32) -> Result<Vec<(u32, f32)>, String> {
    let set = original!(
        "cSC4DepartmentBudget::SetFundingPercentage",
        "the department's funding is the percentage set, clamped to its maximum allowed"
    );
    let mut done = Vec::new();
    for (id, d) in g.city().departments()? {
        if d.fixed_funding {
            continue;
        }
        let id = id as u32;
        let want = fraction.min(d.max_funding);
        g.setup().department_funding(id, want)?;
        let got = g.city().department(id)?.funding;
        g.ensure(
            (got - want).abs() < 0.011,
            format!("{set}: department {} (0x{id:08x}) reads {got} after setting {want}", d.name),
        )?;
        done.push((id, want));
    }
    g.ensure(!done.is_empty(), "the city has no department that is not fixed-funded")?;
    g.note(format!("{} departments funded at {fraction}", done.len()));
    Ok(done)
}

e2e_test!(
    /// A fire on a built residential lot, then the fire dispatch tool clicked on it: the tool is
    /// current after Control F, the click on the burning lot does not panic, the disaster ends,
    /// a month runs, the state is clean and the city saves the same twice.
    fn fire_dispatch_on_a_burning_lot(g) {
        let dispatch = original!(
            "cSC4ViewInputControlDispatch::OnMouseDownL",
            "a left press with the dispatch tool picks the terrain cell and calls CanDispatch, then Dispatch"
        );
        let start = original!(
            "cSC4DisasterManagerFire::AttemptDisasterStart(int,int)",
            "a fire started on a cell ignites the occupant there (a dice roll against the protection)"
        );
        city_with_branch(g)?;
        let Some(station) = plop(g, lot::FIRE_STATION, &CIVIC_MENUS, 16, CIVIC_ROW_Z)? else {
            return g.err("the fire station placed nothing south of the branch");
        };
        g.note(format!("fire station at {},{} powered: {}", station.x, station.z, station.has_power));
        g.ensure(g.city().fire_station_count()? >= 1, "the fire simulator counts no station after the plop")?;
        // A fire's ignition refuses a paused, non-emergency sim unless forced, and the start is a dice roll: resume and try the built lots in turn.
        g.resume();
        g.frames(5);
        let res = built_residential(g)?;
        g.ensure(!res.is_empty(), "the Basic city has no built residential lot")?;
        let mut lit = None;
        for l in res.iter().take(60) {
            g.setup().start_disaster(DisasterKind::Fire, l.x, l.z)?;
            if g.city().disaster_ongoing()? {
                lit = Some((l.x, l.z));
                break;
            }
        }
        let Some((fx, fz)) = lit else {
            return g.err(format!("{start}: no fire caught on {} residential lots", res.len().min(60)));
        };
        g.note(format!("fire caught at {fx},{fz}"));
        g.ensure(g.city().active_disasters(DisasterKind::Fire)? > 0, format!("{start}: no active fire instance"))?;
        let by_key = dispatch_tool(g, "ctrl+f", "DispatchFireTool")?;
        hover_path(g, &[(fx - 1, fz), (fx, fz)])?;
        click_cell(g, fx, fz)?;
        g.frames(10);
        g.check_state()?;
        g.note(format!("{dispatch}: dispatched on {fx},{fz}"));
        // A second click beside the fire (a cell that may not burn): CanDispatch answers there.
        click_cell(g, fx + 1, fz + 1)?;
        g.cancel()?;
        g.frames(5);
        wait_disasters_over(g, "the dispatched fire")?;
        g.run_months(1)?;
        g.ensure(g.funds()?.abs() < 1_000_000_000_000, "funds out of range after the fire")?;
        // Not check_invariants: the disaster layer's cost is runtime-only (DisasterLayer has
        // no Save/Load), so the save -> reload snapshot differs after a fire.
        g.check_state()?;
        g.check_second_save_identical()?;
        g.ensure(by_key, "Control F did not make the fire dispatch tool current (KEYCFG 0x6a9362ef binds it)")?;
        g.finish()
    }
);

e2e_test!(
    /// Every department unfunded for four months on a city with a school, a clinic, police and
    /// fire: the chance of a police (and a fire) strike rises above zero; the police dispatch tool
    /// clicked on a lot does not panic; funded again for three months the chance falls back, no
    /// station is less efficient than while unfunded and the invariants hold.
    fn strikes_under_zero_funding_then_recovery(g) {
        let police_chance = original!(
            "cSC4PoliceSimulator::GetChanceOfStrike",
            "the chance of a police strike grows as the funding falls below the need"
        );
        let fire_chance = original!(
            "cSC4FireProtectionSimulator::GetChanceOfStrike",
            "the chance of a fire strike grows as the funding falls below the need"
        );
        let strike = original!(
            "cSC4PoliceSimulator::CheckForStrikeStartOrEnd",
            "the monthly strike check starts or ends a strike with the chance from the funding"
        );
        let efficiency = original!(
            "cSC4PoliceSimulator::GetStationEfficiency",
            "a station's efficiency follows its department's funding"
        );
        city_with_branch(g)?;
        let mut placed = Vec::new();
        for (id, x) in [(lot::K8_SCHOOL, 15), (lot::CLINIC, 21), (lot::POLICE_PRECINCT, 27), (lot::FIRE_STATION, 33)] {
            if let Some(l) = plop(g, id, &CIVIC_MENUS, x, CIVIC_ROW_Z)? {
                placed.push((id, l.x, l.z));
            }
        }
        if g.city().police_station_count()? == 0 {
            plop(g, lot::POLICE_KIOSK, &CIVIC_MENUS, 39, CIVIC_ROW_Z)?;
        }
        g.note(format!("civic lots placed: {placed:?}"));
        let police = g.city().police_station_count()?;
        let fire = g.city().fire_station_count()?;
        g.ensure(police >= 1, "no police station could be placed south of the branch")?;
        g.note(format!(
            "stations: police {police}, fire {fire}, schools {}, hospitals {}",
            g.city().school_building_count()?,
            g.city().hospital_building_count()?
        ));
        g.run_months(1)?;
        let funded_eff = g.city().police_station_efficiencies()?;
        let crime0 = g.city().crime_average()?;
        // TODO(e2e-ui): the expense sliders live in the budget window, a modal loop.
        let cut = fund_all(g, 0.0)?;
        g.ensure(cut.iter().any(|&(id, _)| id == DEPT_POLICE), "the police department is fixed-funded or missing")?;
        let mut strikes = Vec::new();
        for m in 0..4 {
            g.run_months(1)?;
            let s = g.city().services()?;
            strikes.push((m, s.police_on_strike, s.fire_on_strike, s.average_crime));
            g.check_state()?;
        }
        g.note(format!("unfunded months (month, police strike, fire strike, crime): {strikes:?}"));
        let pc = g.city().police_chance_of_strike()?;
        g.ensure(pc > 0.0, format!("{police_chance}: chance of a police strike {pc} after four unfunded months"))?;
        if fire > 0 {
            let fc = g.city().fire_chance_of_strike()?;
            g.ensure(fc > 0.0, format!("{fire_chance}: chance of a fire strike {fc} after four unfunded months"))?;
        }
        let unfunded_eff = g.city().police_station_efficiencies()?;
        let crime1 = g.city().crime_average()?;
        g.note(format!("police efficiency {funded_eff:?} -> {unfunded_eff:?}; crime {crime0} -> {crime1}"));
        g.ensure(crime1 >= 0, format!("the crime average is negative: {crime1}"))?;
        // Police Dispatch on a residential lot while the police is unfunded (maybe on strike).
        let res = built_residential(g)?;
        g.ensure(!res.is_empty(), "the city has no built residential lot left")?;
        let target = &res[res.len() / 2];
        let by_key = dispatch_tool(g, "ctrl+p", "DispatchPoliceTool")?;
        hover_path(g, &[(target.x - 1, target.z), (target.x, target.z)])?;
        click_cell(g, target.x, target.z)?;
        g.cancel()?;
        g.frames(5);
        g.check_state()?;
        if g.city().disaster_ongoing()? {
            wait_disasters_over(g, "the police dispatch")?;
        }
        // Funding back to 100% (clamped to each maximum) for three months.
        let back = fund_all(g, 1.0)?;
        let police_back = back.iter().find(|&&(id, _)| id == DEPT_POLICE).map(|&(_, f)| f);
        g.ensure(police_back.is_some_and(|f| f > 0.0), format!("police funding restored to {police_back:?}"))?;
        if let Some(&(_, f)) = back.iter().find(|&&(id, _)| id == DEPT_FIRE) {
            g.note(format!("fire funding restored to {f}"));
        }
        g.run_months(3)?;
        let pc2 = g.city().police_chance_of_strike()?;
        g.ensure(
            pc2 < pc,
            format!("{police_chance}: chance of a strike {pc2} after three funded months is not below {pc} unfunded"),
        )?;
        let on_strike = g.city().police_on_strike()?;
        g.note(format!("{strike}: police on strike after recovery: {on_strike}"));
        let recovered_eff = g.city().police_station_efficiencies()?;
        g.ensure(
            recovered_eff.len() == unfunded_eff.len(),
            format!("police station count changed {} -> {}", unfunded_eff.len(), recovered_eff.len()),
        )?;
        for (u, r) in unfunded_eff.iter().zip(&recovered_eff) {
            g.ensure(*r + 1e-4 >= *u, format!("{efficiency}: efficiency {r} funded again is below {u} unfunded"))?;
        }
        let crime2 = g.city().crime_average()?;
        g.note(format!("crime {crime1} unfunded -> {crime2} funded again; efficiency {recovered_eff:?}"));
        g.check_invariants()?;
        g.ensure(by_key, "Control P did not make the police dispatch tool current (KEYCFG 0x6a9362ef binds it)")?;
        g.finish()
    }
);
