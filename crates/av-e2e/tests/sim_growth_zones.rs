//! Growth: what zones turn into on the Basic city (a coal plant, one road, residential on one side
//! and industry on the other, 12 months played), and what keeps them from growing.
//!
//! Every test boots its own game in a child process and skips without game data. Only relations
//! and invariants are asserted, no exact counts.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Template, e2e_test, original};

/// Lots of `zone` that have a building (under construction, occupied or abandoned).
fn built(g: &Game, zone: Zone) -> Result<Vec<LotInfo>, String> {
    Ok(g.city().lots()?.into_iter().filter(|l| l.zone == zone && l.building.is_some()).collect())
}

/// Runs to the middle of the next month, when the monthly simulators have reported.
fn mid_month(g: &Game) -> Result<(), String> {
    g.run_months(1)?;
    g.run_days(14)?;
    Ok(())
}

e2e_test!(
    /// Behaviour: the Basic city's residential zone beside the road has grown houses and has residents.
    /// Why: the residential simulator fills a zone with buildings when there is demand, a road and the services it needs, and counts the people living in them.
    fn basic_city_grows_houses_with_residents(g) {
        let dev = original!("cSC4BuildingDevelopmentSimulator::Grow", "a growth plan for a zoned lot ends in a new building occupant on it");
        g.basic_city()?;
        let houses = built(g, Zone::ResLow)?;
        let pop = g.city().population()?;
        g.note(format!("{} residential lots, population {pop}", houses.len()));
        g.ensure(!houses.is_empty(), format!("{dev}: no residential building grew in twelve months"))?;
        g.ensure(pop > 0, format!("{dev}: {} houses but population {pop}", houses.len()))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the industrial zone of the Basic city grows buildings too.
    /// Why: the zone developer treats every zone type alike: demand plus a road gives buildings, and industry has its own demand.
    fn basic_city_grows_industry(g) {
        let dev = original!("cSC4BuildingDevelopmentSimulator::Grow", "a growth plan for a zoned lot ends in a new building occupant on it");
        g.basic_city()?;
        let n = built(g, Zone::IndMedium)?.len();
        g.ensure(n > 0, format!("{dev}: no industrial building grew in twelve months"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a zoned lot is placed on cells of its own zone type: no residential lot stands on industrial cells and the other way round.
    /// Why: the zone developer picks the building from the lot configurations of the zone type of the cell it grows on.
    fn lots_stand_on_cells_of_their_zone(g) {
        let dev = original!("cSC4BuildingDevelopmentSimulator::BuildingFitsInZone", "a building is only put on a lot whose zone type it fits");
        g.basic_city()?;
        for l in g.city().lots()? {
            if l.zone != Zone::ResLow && l.zone != Zone::IndMedium {
                continue;
            }
            let rect = Area::new(l.x, l.z, l.x + l.w - 1, l.z + l.d - 1);
            let cells = g.city().zones_in(rect)?;
            g.ensure(
                cells.values().any(|z| *z == l.zone),
                format!("{dev}: lot {:?} at {rect:?} has no cell of its zone, the grid reads {cells:?}", l.zone),
            )?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a residential zone drawn far from any road grows nothing, while the one beside the road keeps growing.
    /// Why: the zone developer only builds on a cell that is connected to the road network; without access the cell stays an empty zone.
    fn zone_without_road_does_not_grow(g) {
        let access = original!("cSC4ZoneDeveloper::CanCreateLotOnCell", "a lot is only made on a cell that has a road (network type 8015) beside it");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let far = Area::new(30, 6, 33, 20);
        g.setup().place_zone(Zone::ResLow, far.x1, far.z1, far.x2, far.z2)?;
        let before = built(g, Zone::ResLow)?.len();
        g.run_months(6)?;
        let on_far: Vec<_> = g
            .city()
            .lots_in(Area::new(far.x1 - 1, far.z1 - 1, far.x2 + 1, far.z2 + 1))?
            .into_iter()
            .filter(|l| l.building.is_some())
            .collect();
        let after = built(g, Zone::ResLow)?.len();
        g.note(format!("residential buildings {before} -> {after}; on the roadless zone {}", on_far.len()));
        g.ensure(on_far.is_empty(), format!("{access}: {} buildings grew on the zone with no road: {on_far:?}", on_far.len()))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a new, empty city has no lots, no buildings and no residents.
    /// Why: population is the sum of what the residential buildings hold; with no buildings it is zero.
    fn empty_city_has_no_lots_and_no_population(g) {
        let pop = original!("cSC4ResidentialSimulator::GetPopulation", "the residential population is the sum over the residential buildings, zero without any");
        g.load_template(Template::FlatEmpty)?;
        let lots = g.city().lots()?;
        let p = g.city().population()?;
        g.ensure(lots.iter().all(|l| l.building.is_none()), format!("{pop}: buildings in an empty city: {lots:?}"))?;
        g.ensure(p == 0, format!("{pop}: population {p} in an empty city"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: all twelve demands exist in a new city and read as real numbers.
    /// Why: the demand simulator creates its demand objects at start from the exemplar, one per demand id.
    fn new_city_has_all_demands(g) {
        let dem = original!("cSC4DemandSimulator::GetDemand", "the demand simulator keeps one demand object for each demand id");
        g.load_template(Template::FlatEmpty)?;
        g.run_months(2)?;
        let all = g.city().demands()?;
        g.note(format!("demands: {all:?}"));
        g.ensure(all.len() == 12, format!("{dem}: {} demands read, not 12", all.len()))?;
        g.ensure(all.values().all(|v| v.is_finite()), format!("{dem}: a demand is not a number: {all:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the grid-street Traffic city has grown residential, commercial and industrial buildings.
    /// Why: each of the three zone families has its own demand and growth, and the blocks of the recipe zone all three beside roads.
    fn traffic_city_grows_all_three_zone_families(g) {
        let dev = original!("cSC4BuildingDevelopmentSimulator::Grow", "every zone family has developers that grow buildings on its lots");
        g.load_template(Template::Traffic)?;
        let r = built(g, Zone::ResLow)?.len();
        let c = built(g, Zone::ComLow)?.len();
        let i = built(g, Zone::IndMedium)?.len();
        g.note(format!("R {r}, C {c}, I {i}"));
        g.ensure(r > 0 && c > 0 && i > 0, format!("{dev}: buildings grown R {r}, C {c}, I {i}; one family did not grow"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the bigger Traffic city produces more garbage in a month than the Basic city.
    /// Why: every occupied building adds garbage to the pollution simulator's monthly production, so more buildings give more garbage.
    fn bigger_city_makes_more_garbage(g) {
        let prod = original!("cSC4PollutionSimulator::GetGarbageProducedPrevMonth", "the garbage of the previous month is the sum of what the city's buildings produced");
        g.basic_city()?;
        mid_month(g)?;
        let small = g.city().garbage_produced_prev_month()?;
        g.load_template(Template::Traffic)?;
        mid_month(g)?;
        let big = g.city().garbage_produced_prev_month()?;
        g.note(format!("garbage produced last month: Basic {small}, Traffic {big}"));
        g.ensure(small > 0, format!("{prod}: the Basic city produced no garbage"))?;
        g.ensure(big > small, format!("{prod}: Traffic city {big} is not above Basic {small}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: with the coal plant bulldozed, fewer lots of the Basic city have power two months later.
    /// Why: the power simulator rebuilds its grids every month; the cells the plant fed lose their supply and the lots on them report no power.
    fn removed_plant_unpowers_lots(g) {
        let pw = original!("cSC4LotDeveloper::DoPowerChanged", "when the power grid changes under a lot, the lot developer updates the lot's power state");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.run_months(1)?;
        let before = g.city().lots()?.iter().filter(|l| l.has_power).count();
        g.ensure(before > 0, format!("{pw}: no lot has power in the Basic city before the cut"))?;
        g.setup().demolish(8, 4, 11, 7)?;
        g.run_months(2)?;
        let after = g.city().lots()?.iter().filter(|l| l.has_power).count();
        g.note(format!("powered lots {before} -> {after}"));
        g.ensure(after < before, format!("{pw}: powered lots {before} -> {after} after the only plant is gone"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the low-wealth residential zone of the Basic city houses people of the low wealth group.
    /// Why: the residential simulator keeps one population grid per wealth group and a zone of low-wealth density fills the first.
    fn low_density_zone_houses_low_wealth(g) {
        let w = original!("cSC4ResidentialSimulator::GetPopulationGrids", "residents are counted per wealth group; the zone's building type decides the group");
        g.basic_city()?;
        let by = g.city().residential_by_wealth()?;
        g.note(format!("residents by wealth: {by:?}"));
        g.ensure(by.first().copied().unwrap_or(0) > 0, format!("{w}: no low-wealth residents in {by:?}"))?;
        g.ensure(g.city().lots_state()?.lot_population > 0, "the lots hold no population")?;
        g.check_invariants()
    }
);
