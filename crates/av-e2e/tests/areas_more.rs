//! More areas played end to end: taxes against demand and the mayor rating, pollution, police
//! coverage, garbage, bonds, the bulldozer, network costs, zone densities, land value.
//!
//! Each test boots its own game in a child process and skips without game data. Thresholds are
//! directional (greater, less, non-zero): the original's behaviour, not the port's numbers. A step
//! whose UI path is a modal loop (the budget window's pages) uses `g.setup()` and says so with
//! `TODO(e2e-ui)`, like tests/areas_budget.rs.

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::state::pollution::Pollution;
use av_e2e::state::{TaxGroup, Zone};
use av_e2e::{Btn, Game, Menu, Net, e2e_test, ids, original};

/// The bulldozer button makes the demolish input-control tool current.
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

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

/// Zones the box with the zone tool of `it` (a press-drag-release on two corner cells).
fn zone_box(g: &Game, it: (Menu, u32), a: (i32, i32), b: (i32, i32)) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::ZONE),
        format!("the tool is {:?} after picking the zone {:?}", g.current_tool(), it),
    )?;
    g.drag_cells(&[a, b])?;
    g.cancel()
}

/// The largest value of one pollution layer in `area`.
fn max_pollution(g: &Game, kind: Pollution, area: Area) -> Result<i32, String> {
    let mut m = 0;
    for x in area.x1..=area.x2 {
        for z in area.z1..=area.z2 {
            m = m.max(g.city().pollution_at(kind, x, z)?);
        }
    }
    Ok(m)
}

// The sum of the three residential demands (R$, R$$, R$$$).

e2e_test!(
    /// Very high taxes on every group for a few months do not leave the mayor rating higher.
    fn high_taxes_do_not_raise_the_mayor_rating(g) {
        let rating = original!("cISC4AuraSimulator::GetMayorRating", "the mayor rating is the aura simulator's city rating, which the tax rate (and the other city ratings) feed; it must not rise when taxes go far above the neutral rate");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let m0 = g.city().mayor_rating()?;
        // TODO(e2e-ui): taxes page is modal (tests/areas_budget.rs).
        for group in [TaxGroup::Residential, TaxGroup::Commercial, TaxGroup::Industrial] {
            g.setup().tax_rate(group, 20.0)?;
        }
        g.run_months(4)?;
        let m1 = g.city().mayor_rating()?;
        g.note(format!("mayor rating {m0} -> {m1}"));
        g.ensure(m1 <= m0, format!("{rating}: the mayor rating went up {m0} -> {m1} after four months of 20% taxes"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The air pollution of the Basic city is above zero around its coal plant and higher there
    /// than in the far corner.
    fn coal_plant_pollutes_the_air_around_it(g) {
        let air = original!("cISC4PollutionSimulator::GetPollutionValue", "the air layer is raised around polluting occupants such as a coal power plant and falls off with distance");
        g.basic_city()?;
        let (w, h) = g.city().size_cells()?;
        // The Basic recipe's plant lot is at 8..11 x 4..7 (templates.rs).
        let near = max_pollution(g, Pollution::Air, Area::new(6, 2, 13, 9))?;
        let far = max_pollution(g, Pollution::Air, Area::new(w as i32 - 10, h as i32 - 10, w as i32 - 1, h as i32 - 1))?;
        g.ensure(near > 0, format!("{air}: no air pollution at the coal plant"))?;
        g.ensure(near > far, format!("{air}: air pollution near the plant {near} is not above the far corner {far}"))?;
        let (cells, sum) = g.city().pollution_cells_above_zero(Pollution::Air)?;
        g.ensure(cells > 0 && sum > 0, format!("{air}: no cell of the city has air pollution ({cells} cells, sum {sum})"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A police kiosk plopped beside the grown zone covers the cells around it and none in the far
    /// corner; before it, no cell is covered.
    fn police_station_covers_the_cells_around_it(g) {
        let cover = original!("cSC4PoliceSimulator::GetPolicePowerGrid", "the police power grid has a coverage value around each police station that falls to zero away from it");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.show_cells(10, 14, 24, 28)?;
        let (w, h) = g.city().size_cells()?;
        g.ensure(g.city().police_station_count()? == 0, "the Basic city has a police station")?;
        g.ensure(g.city().police_coverage_at(18, 21)? == 0, format!("{cover}: a cell is covered before any station"))?;
        let f0 = g.funds()?;
        let lot = plop(g, ids::lot::POLICE_KIOSK, 18, 21)?;
        g.ensure(g.funds()? < f0, "plopping a police kiosk costs money")?;
        // The percent coverage is written only when a whole protection cycle over the grid ends
        // (40 days by default), so one month can end no cycle, or one that walked most cells before
        // the kiosk stood; two months always end a cycle walked entirely with the kiosk in place.
        g.run_months(2)?;
        g.ensure(g.city().police_station_count()? == 1, format!("{cover}: the police simulator counts {} stations", g.city().police_station_count()?))?;
        let at = g.city().police_coverage_at(lot.x, lot.z)?;
        let far = g.city().police_coverage_at(w as i32 - 3, h as i32 - 3)?;
        g.ensure(at > 0, format!("{cover}: the kiosk's own cell has coverage {at}"))?;
        g.ensure(far == 0, format!("{cover}: the far corner has coverage {far}"))?;
        g.ensure(g.city().police_percent_coverage()? > 0.0, format!("{cover}: percent coverage is zero with a station"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A bond adds its amount to the funds and is listed as a loan with a monthly payment.
    fn bond_adds_funds_and_appears_in_the_loan_list(g) {
        let bond = original!("cISC4BudgetSimulator::IssueBond", "issuing a bond adds the amount to the total funds and records a loan (GetAllLoans) whose monthly payment is part of the total monthly bond payments");
        g.enter_new_city()?;
        let amount = 10_000i64;
        g.ensure(g.city().bond_limit()? >= amount, format!("{bond}: the bond limit {} is below {amount}", g.city().bond_limit()?))?;
        g.ensure(g.city().loans()?.is_empty(), "a new city starts with a loan")?;
        let (f0, b0, p0) = (g.funds()?, g.city().total_borrowed()?, g.city().monthly_bond_payments()?);
        // TODO(e2e-ui): the bond is taken in the budget window's loans page, a modal loop (see
        // tests/areas_budget.rs); the accept button's effect is IssueBond.
        g.setup().issue_bond(amount as u32)?;
        g.frames(3);
        g.ensure(g.funds()? == f0 + amount, format!("{bond}: funds {f0} -> {} after a bond of {amount}", g.funds()?))?;
        let loans = g.city().loans()?;
        g.ensure(loans.len() == 1 && loans[0].amount == amount, format!("{bond}: the loan list is {loans:?}"))?;
        g.ensure(g.city().total_borrowed()? == b0 + amount, format!("{bond}: total borrowed {b0} -> {}", g.city().total_borrowed()?))?;
        g.ensure(g.city().monthly_bond_payments()? > p0, format!("{bond}: the monthly bond payment did not grow from {p0}"))?;
        g.ensure(g.city().full_cost_of_loan(amount)? > amount, format!("{bond}: the full cost of the loan is not above its principal"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The bulldozer dragged over a drawn road removes its pieces and never pays the player.
    fn bulldozer_removes_a_drawn_road(g) {
        let doze = original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the demolish tool over a region demolishes the occupants in it (cSC4OccupantManager demolish) at a cost per cell");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        let row = Area::new(10, 10, 20, 10);
        g.show_cells(6, 6, 24, 14)?;
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(10, 10), (20, 10)])?;
        g.cancel()?;
        let before = g.net_cells_of(Net::Road, row)?.len();
        g.ensure(before >= 11, format!("the road drawn has {before} pieces"))?;
        let f0 = g.funds()?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(10, 10), (20, 10)])?;
        g.cancel()?;
        let after = g.net_cells_of(Net::Road, row)?.len();
        g.ensure(after == 0, format!("{doze}: {after} of the {before} road pieces are left after the bulldozer"))?;
        g.ensure(g.funds()? <= f0, format!("{doze}: funds went up {f0} -> {} by bulldozing", g.funds()?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The same drag costs more with an avenue than with a road (the network exemplars' cost per
    /// tile, and the avenue is twice as wide).
    fn avenue_costs_more_than_road(g) {
        let cost = original!("cSC4ViewInputControlNetworkTool::OnMouseUpL", "dropping a network drag builds the pieces and takes their cost (exemplar cost per tile) from the funds");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.show_cells(6, 6, 24, 26)?;
        let f0 = g.funds()?;
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(10, 10), (20, 10)])?;
        g.cancel()?;
        let f1 = g.funds()?;
        g.pick_net(Net::Avenue)?;
        g.drag_cells(&[(10, 20), (20, 20)])?;
        g.cancel()?;
        let f2 = g.funds()?;
        let (road, avenue) = (f0 - f1, f1 - f2);
        g.ensure(road > 0, format!("{cost}: the road cost {road}"))?;
        g.ensure(avenue > road, format!("{cost}: the avenue cost {avenue}, not above the road's {road} for the same length"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Each zone tool item zones the cells with its own density: the zone types read back are the
    /// ones of the items picked.
    fn zone_densities_read_back(g) {
        let zone = original!("cSC4ViewInputControlZone::OnMouseUpL", "releasing the zone tool paints the picked zone type (cISC4ZoneManager::PlaceZone) on the dragged cells");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.show_cells(4, 4, 36, 14)?;
        let rows = [
            (ids::zone::RES_MEDIUM, Zone::ResMedium, 6),
            (ids::zone::RES_HIGH, Zone::ResHigh, 10),
            (ids::zone::COM_LOW, Zone::ComLow, 14),
            (ids::zone::COM_HIGH, Zone::ComHigh, 18),
            (ids::zone::IND_MEDIUM, Zone::IndMedium, 22),
            (ids::zone::IND_HIGH, Zone::IndHigh, 26),
        ];
        for (item, want, x) in rows {
            let a = Area::new(x, 6, x + 2, 8);
            g.ensure(g.city().zones_in(a)?.values().all(|z| *z == Zone::None), format!("the box {a:?} starts zoned"))?;
            zone_box(g, item, (a.x1, a.z1), (a.x2, a.z2))?;
            let got = g.city().zones_in(a)?;
            g.ensure(got.values().all(|z| *z == want), format!("{zone}: the box {a:?} reads back {got:?}, wanted {want:?}"))?;
        }
        // Parcellization of a zoned box lays streets through the medium and high density residential and commercial boxes, so a box ends as zone cells plus street cells. The zone count, as recorded at commit time, matches the zone cells left.
        let counts = g.city().zone_counts()?;
        for (_, want, x) in rows {
            let a = Area::new(x, 6, x + 2, 8);
            let zoned = g.city().zones_in(a)?.values().filter(|z| **z == want).count();
            let streets: std::collections::BTreeSet<(i32, i32)> = g.net_cells(a)?.into_iter().map(|c| (c.x, c.z)).collect();
            g.ensure(zoned + streets.len() == 9, format!("{zone}: the box {a:?} of {want:?} has {zoned} zone cells and {} network cells, not 9", streets.len()))?;
            g.ensure(counts.get(&want).copied().unwrap_or(0) as usize == zoned, format!("{zone}: GetZoneCount of {want:?} is {:?}, the grid has {zoned}", counts.get(&want)))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// A grown city produces garbage every month and, with no landfill zone or disposal
    /// building, landfills none of it.
    fn garbage_is_produced_and_not_landfilled_without_a_landfill(g) {
        let garbage = original!("cISC4PollutionSimulator::GetGarbageProducedPrevMonth", "the garbage simulator sums what the city's buildings produce each month");
        g.basic_city()?;
        g.run_months(1)?;
        let (pop, p) = (g.city().population()?, g.city().garbage_produced_prev_month()?);
        g.ensure(pop > 0, "the Basic city has residents")?;
        g.ensure(p > 0, format!("{garbage}: the Basic city produced no garbage in a month (population {pop})"))?;
        g.ensure(g.city().garbage_landfilled_prev_month()? == 0, "garbage was landfilled with no landfill")?;
        // Garbage does not simply follow population (each building type produces its own
        // amount, industry most), so no growth relation is asserted here.
        g.check_invariants()
    }
);

e2e_test!(
    /// A grown city has land value: the land value simulator's map is non-zero and its average is
    /// above zero, and a cell of the developed block reads a value.
    fn grown_city_has_land_value(g) {
        let lv = original!("cISC4LandValueSimulator::GetLandValue", "the land value map holds a value per tract once the simulator has run a month; a developed city has a non-zero average (GetAverageLandValue)");
        g.basic_city()?;
        let t = g.city().traffic()?;
        g.ensure(t.land_value.nonzero > 0, format!("{lv}: the land value map is empty in a 12 month city"))?;
        g.ensure(t.average_land_value > 0, format!("{lv}: the average land value is {}", t.average_land_value))?;
        // Residential block of the Basic recipe: x 12..15, z 6..40.
        let mut best = 0u8;
        for x in 12..=15 {
            for z in 6..=40 {
                best = best.max(g.city().land_value(x, z)?);
            }
        }
        g.ensure(best > 0, format!("{lv}: no cell of the residential block has land value"))?;
        g.check_invariants()
    }
);
