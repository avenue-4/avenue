//! The mayor rating with city services against the same city without them (T23).
//!
//! The ratings of the two variants are meant to differ, so each variant asserts the original's
//! value for itself and both return the same text ("ok") to `e2e_compare!`.
//!
//! The original's values (scenarios/evidence/original-weak/b0510_services.*.result.txt and b0510_none.*.result.txt, two
//! runs each, identical): the Basic city loaded at 2001-01-27 has a mayor rating of 33; two months later it is 38 with
//! the four services (monthly expense 1284) and 32 without (monthly expense 319).

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Menu, e2e_compare, ids, original};

/// The lot with configuration `config` touching `area`.
fn lot_of(g: &Game, config: u32, area: Area) -> Result<LotInfo, String> {
    let lots = g.city().lots_in(area)?;
    match lots.iter().find(|l| l.config == config) {
        Some(l) => Ok(l.clone()),
        None => g.err(format!(
            "no lot 0x{config:08x} in {area:?}; lots there: {:?}",
            lots.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()
        )),
    }
}

/// Picks a catalog lot, clicks cell (x, z) with the place-lot tool, drops the tool and returns the
/// placed lot.
fn plop(g: &Game, it: (Menu, u32), x: i32, z: i32) -> Result<LotInfo, String> {
    let place = original!(
        "cSC4ViewInputControlPlaceLot::OnMouseDownL",
        "a left click with the place-lot tool plops the lot of the picked catalog item on the cell under the cursor"
    );
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("{place}: the tool is {:?} after picking 0x{:08x}", g.current_tool(), it.1),
    )?;
    g.map_click(x, z, Btn::Left)?;
    g.cancel()?;
    lot_of(g, it.1, Area::new(x - 8, z - 8, x + 8, z + 8))
}

/// Fire station house, urgent care clinic, K-8 school (scenarios/lua/catalog.lua).
const FIRE: (Menu, u32) = (Menu::Fire, 0xa9dd_1e4c);
const CLINIC: (Menu, u32) = (Menu::Health, 0x2a27_35a0);
const SCHOOL: (Menu, u32) = (Menu::Education, 0x89dd_094e);

e2e_compare!(
    /// Behaviour: the Basic city has a mayor rating of 33 once loaded; two months later it is 38 with a police kiosk, a fire station, a clinic and a school beside its grown zone (monthly expense 1284) and 32 without them (monthly expense 319).
    /// Why: the mayor rating averages the city ratings that service coverage feeds, so coverage raises it above both the loaded value and the unserved city's; the original's values are in b0510_services and b0510_none.
    fn mayor_rating_with_services_is_above_without(g, v) ["services", "none"] {
        let rating = original!("cISC4AuraSimulator::GetMayorRating", "the mayor rating averages the city ratings, which the coverage grids built by UpdateAuraGrid raise when services exist");
        g.basic_city()?;
        let loaded = g.city().mayor_rating()?;
        g.ensure(loaded == 33, format!("{rating}: the mayor rating of the loaded city is {loaded}, the original has 33"))?;
        g.setup().funds(5_000_000)?;
        g.show_cells(10, 14, 30, 34)?;
        if v == "services" {
            plop(g, ids::lot::POLICE_KIOSK, 18, 21)?;
            plop(g, FIRE, 18, 25)?;
            plop(g, CLINIC, 22, 21)?;
            plop(g, SCHOOL, 22, 26)?;
        }
        g.run_months(2)?;
        let m = g.city().mayor_rating()?;
        let upkeep = g.city().monthly_expense()?;
        g.note(format!("{v}: mayor rating {loaded} -> {m}, monthly expense {upkeep}"));
        let (expected, expense) = if v == "services" { (38, 1284) } else { (32, 319) };
        g.ensure(m == expected, format!("{rating}: the mayor rating {v} is {m}, the original has {expected}"))?;
        g.ensure(upkeep == expense, format!("{rating}: the monthly expense {v} is {upkeep}, the original has {expense}"))?;
        g.check_invariants()?;
        Ok("ok".to_string())
    }
);
