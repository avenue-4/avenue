//! Pollution, garbage and land value on the Basic city (a coal plant at 8..11 x 4..7, one road at
//! x = 11, industry at x 7..10 and residential at x 12..15 down to z = 40) and on an empty tile.
//!
//! Every test boots its own game in a child process and skips without game data. Only relations
//! are asserted: where a source is, the layer is higher than far from it.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::pollution::Pollution;
use av_e2e::{Game, Template, e2e_test, original};

/// The coal plant's lot of the Basic recipe.
const PLANT: Area = Area { x1: 8, z1: 4, x2: 11, z2: 7 };
/// Cells at the far end of the residential strip, about 30 cells from the plant.
const FAR: Area = Area { x1: 12, z1: 36, x2: 15, z2: 39 };

/// The largest value of one pollution layer in `area`.
fn peak(g: &Game, kind: Pollution, area: Area) -> Result<i32, String> {
    let mut m = 0;
    for x in area.x1..=area.x2 {
        for z in area.z1..=area.z2 {
            m = m.max(g.city().pollution_at(kind, x, z)?);
        }
    }
    Ok(m)
}

e2e_test!(
    /// Behaviour: an empty tile has no air pollution at all.
    /// Why: air pollution is only added by occupants that emit it; with nothing built every cell is zero.
    fn empty_tile_has_no_air_pollution(g) {
        let air = original!("cSC4PollutionSimulator::GetPollutionValue", "the air layer holds what polluting occupants emitted; zero with no occupant");
        g.load_template(Template::FlatEmpty)?;
        g.run_months(2)?;
        let (cells, sum) = g.city().pollution_cells_above_zero(Pollution::Air)?;
        g.ensure(cells == 0 && sum == 0, format!("{air}: {cells} cells with air pollution, sum {sum}, in an empty city"))?;
        g.ensure(g.city().pollution_average_air()? == 0, format!("{air}: the average air value is {}", g.city().pollution_average_air()?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the Basic city's coal plant fills cells with air pollution.
    /// Why: a coal power plant is a heavy air polluter; the simulator spreads each emitter's output over its neighbourhood.
    fn coal_plant_pollutes_the_air(g) {
        let air = original!("cSC4PollutionSimulator::GetPollutionValue", "polluting occupants emit into the air layer");
        g.basic_city()?;
        g.run_months(1)?;
        let (cells, sum) = g.city().pollution_cells_above_zero(Pollution::Air)?;
        g.note(format!("air: {cells} cells, sum {sum}"));
        g.ensure(cells > 0 && sum > 0, format!("{air}: no air pollution with a coal plant: {cells} cells, sum {sum}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: air pollution is stronger at the plant than at the far end of the residential strip.
    /// Why: pollution is added around its emitters; the far end has none of its own.
    fn air_pollution_fades_with_distance(g) {
        let air = original!("cSC4PollutionSimulator::GetPollutionValue", "the air layer is read per tract; a tract with no emitter nearby stays low");
        g.basic_city()?;
        g.run_months(1)?;
        let at_plant = peak(g, Pollution::Air, PLANT)?;
        let far = peak(g, Pollution::Air, FAR)?;
        g.note(format!("air: plant {at_plant}, far {far}"));
        g.ensure(at_plant > far, format!("{air}: plant {at_plant} is not above the far end {far}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a second coal plant raises the air pollution at its own site.
    /// Why: each polluting occupant adds to the air layer around it; a new emitter in a clean corner makes that corner dirty.
    fn second_plant_raises_air_where_it_stands(g) {
        let air = original!("cSC4PollutionSimulator::GetPollutionValue", "a new emitter adds to the air layer around it");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.run_months(1)?;
        let site = Area::new(33, 4, 36, 7);
        let before = peak(g, Pollution::Air, site)?;
        let avg0 = g.city().pollution_average_air()?;
        g.setup().place_lot(av_e2e::templates::lots::COAL_POWER, 32, 4, 0)?;
        g.run_months(2)?;
        let after = peak(g, Pollution::Air, site)?;
        let avg1 = g.city().pollution_average_air()?;
        g.note(format!("air at the new site {before} -> {after}; city average {avg0} -> {avg1}"));
        g.ensure(after > before, format!("{air}: air at the new plant {before} -> {after}"))?;
        g.ensure(avg1 >= avg0, format!("{air}: the city average fell {avg0} -> {avg1} with a new plant"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: dezoning the industrial strip of the Basic city lowers the city's average air pollution.
    /// Why: industrial buildings are air emitters; dezoned cells lose their buildings, so what they emitted fades from the layer.
    fn dezoning_industry_lowers_average_air(g) {
        let air = original!("cSC4PollutionSimulator::GetAverageAirValue", "the average falls when emitters go");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.run_months(1)?;
        let before = g.city().pollution_average_air()?;
        g.setup().demolish(7, 6, 10, 40)?;
        g.setup().place_zone(Zone::None, 7, 6, 10, 40)?;
        g.setup().demolish(8, 4, 11, 7)?;
        g.run_months(3)?;
        let after = g.city().pollution_average_air()?;
        g.note(format!("average air {before} -> {after}"));
        g.ensure(after < before, format!("{air}: average air {before} -> {after} with industry and plant gone"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the Basic city has no radiation anywhere.
    /// Why: radiation comes only from nuclear plants and disasters, none of which the recipe has.
    fn no_radiation_without_a_source(g) {
        let rad = original!("cSC4PollutionSimulator::IsRadioactive", "a cell is radioactive only after SetIsRadioactive or AddRadiationToCity marked it");
        g.basic_city()?;
        g.run_months(1)?;
        let (cells, _) = g.city().pollution_cells_above_zero(Pollution::Radiation)?;
        g.ensure(cells == 0, format!("{rad}: {cells} cells with radiation in a city with no source"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: an empty tile makes no garbage; the Basic city makes some.
    /// Why: garbage is produced by occupied buildings each month.
    fn garbage_comes_from_buildings(g) {
        let prod = original!("cSC4PollutionSimulator::GetGarbageProducedPrevMonth", "the garbage produced in the previous month, summed from the buildings");
        g.load_template(Template::FlatEmpty)?;
        g.run_months(2)?;
        g.run_days(14)?;
        let none = g.city().garbage_produced_prev_month()?;
        g.basic_city()?;
        g.run_months(1)?;
        g.run_days(14)?;
        let some = g.city().garbage_produced_prev_month()?;
        g.note(format!("garbage produced: empty {none}, Basic {some}"));
        g.ensure(none == 0, format!("{prod}: an empty city produced {none}"))?;
        g.ensure(some > 0, format!("{prod}: the Basic city produced {some}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: with no landfill, incinerator or recycling centre, the Basic city has no garbage capacity and landfills none of its garbage.
    /// Why: capacity comes only from disposal buildings and landfill zones; garbage can only be landfilled up to the capacity.
    fn no_disposal_means_no_landfilling(g) {
        let cap = original!("cSC4PollutionSimulator::GetGarbageCapacity", "the garbage capacity is stored by SetGarbageCapacity from the landfills and disposal buildings; zero with none");
        g.basic_city()?;
        g.run_months(2)?;
        g.run_days(14)?;
        let capacity = g.city().garbage_capacity()?;
        let landfilled = g.city().garbage_landfilled_prev_month()?;
        g.ensure(capacity == 0, format!("{cap}: capacity {capacity} with no disposal"))?;
        g.ensure(landfilled == 0, format!("{cap}: {landfilled} landfilled with no capacity"))?;
        g.check_invariants()
    }
);
