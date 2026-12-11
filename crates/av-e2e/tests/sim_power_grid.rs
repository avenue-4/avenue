//! Power grid on the Basic city: wiring versus powering, lines laid beside the plant and away from
//! it, a line cut in two, and the invariants between the powered and wired cell counts.
//!
//! Each test boots its own game in a child process and skips without game data. Assertions are
//! relations the original keeps, not exact numbers.

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Net, e2e_test, ids, original};

/// The coal plant lot of the Basic city.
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

/// Draws a straight power line from (x1, z1) to (x2, z2) with the power-line tool.
fn draw_line(g: &Game, a: (i32, i32), b: (i32, i32)) -> Result<(), String> {
    g.show_cells(a.0.min(b.0) - 3, a.1.min(b.1) - 3, a.0.max(b.0) + 3, a.1.max(b.1) + 3)?;
    g.pick_net(Net::PowerLine)?;
    g.drag_cells(&[a, b])?;
    g.cancel()
}

/// A cell (x, z).
type CellXz = (i32, i32);

/// A free row left of the plant: (start next to the plant, end further out, row z).
fn row_left_of_plant(g: &Game) -> Result<(CellXz, CellXz), String> {
    let p = plant(g)?;
    let z = p.z + 1;
    let far = (p.x - 8).max(1);
    Ok(((p.x - 1, z), (far, z)))
}

e2e_test!(
    /// Every powered cell is also a wired cell, so the powered count never exceeds the wired count.
    /// Why: the powered grid stores `wire ? 1 + powered : 0` per cell, so a cell without a wire is
    /// never powered.
    fn powered_cells_never_exceed_wired_cells(g) {
        let o = original!("cSC4PowerSimulator::IsPowered", "a cell is powered only when the grid holds a wire there and its network is fed");
        g.basic_city()?;
        settle(g)?;
        let (p, w) = (g.city().powered_cell_count()?, g.city().wired_cell_count()?);
        g.ensure(p > 0, format!("{o}: no cell is powered in the Basic city ({p} powered, {w} wired)"))?;
        g.ensure(p <= w, format!("{o}: {p} powered cells but only {w} wired"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Cell by cell, a powered cell is wired.
    /// Why: IsPowered reads the same grid that IsWired does and a powered value is one above the wired one.
    fn every_powered_cell_is_wired(g) {
        let o = original!("cSC4PowerSimulator::IsPowered", "powered is wired plus one in the powered grid");
        g.basic_city()?;
        settle(g)?;
        let mut bad = Vec::new();
        for x in 0..64 {
            for z in 0..64 {
                if g.city().is_cell_powered(x, z)? && !g.city().is_cell_wired(x, z)? {
                    bad.push((x, z));
                }
            }
        }
        g.ensure(bad.is_empty(), format!("{o}: powered but not wired cells: {bad:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The plant's own lot is powered and a cell far in the empty part of the tile is neither
    /// powered nor wired.
    /// Why: a generator feeds the cells of its lot; nothing else reaches the empty land.
    fn plant_cell_is_powered_and_empty_land_is_not(g) {
        let o = original!("cSC4PowerSimulator::IsPowered", "the cells of a plant's lot are fed by the plant itself; empty land has no wire");
        g.basic_city()?;
        settle(g)?;
        let p = plant(g)?;
        let (px, pz) = (p.x + 1, p.z + 1);
        g.ensure(g.city().is_cell_powered(px, pz)?, format!("{o}: the plant cell ({px}, {pz}) is not powered"))?;
        g.ensure(!g.city().is_cell_wired(60, 60)?, format!("{o}: the empty cell (60, 60) is wired"))?;
        g.ensure(!g.city().is_cell_powered(60, 60)?, format!("{o}: the empty cell (60, 60) is powered"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A power line drawn away from every producer wires its cells but powers none of them.
    /// Why: a wire only carries power from a generator; an island network has no supply.
    fn a_line_far_from_the_plant_is_wired_but_unpowered(g) {
        let o = original!("cSC4PowerSimulator::DoMonthlySimulation", "a network with no power source ends the month unpowered although its cells are wired");
        g.basic_city()?;
        settle(g)?;
        let (p0, w0) = (g.city().powered_cell_count()?, g.city().wired_cell_count()?);
        draw_line(g, (30, 50), (44, 50))?;
        settle(g)?;
        let (p1, w1) = (g.city().powered_cell_count()?, g.city().wired_cell_count()?);
        g.ensure(w1 >= w0 + 10, format!("{o}: wired cells {w0} -> {w1} after a 15-cell line"))?;
        g.ensure(p1 == p0, format!("{o}: powered cells {p0} -> {p1}: an island line must stay unpowered"))?;
        g.ensure(!g.city().is_cell_powered(37, 50)?, format!("{o}: the island line cell (37, 50) is powered"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// An island line leaves the powered consumer count unchanged.
    /// Why: consumers count as powered by their own network; a separate wire changes nothing for them.
    fn an_island_line_leaves_consumer_counts_alone(g) {
        let o = original!("cSC4PowerSimulator::GetPoweredConsumerCount", "the powered and unpowered consumer counts come from the buildings' own network");
        g.basic_city()?;
        settle(g)?;
        let (up0, un0) = (g.city().power_powered_consumers()?, g.city().power_unpowered_consumers()?);
        g.ensure(up0 + un0 > 0, format!("{o}: the Basic city has no consumers ({up0} + {un0})"))?;
        draw_line(g, (30, 50), (44, 50))?;
        settle(g)?;
        let (up1, un1) = (g.city().power_powered_consumers()?, g.city().power_unpowered_consumers()?);
        g.ensure(up1 >= up0, format!("{o}: powered consumers fell {up0} -> {up1} after an island line"))?;
        g.ensure(un1 <= un0 + 5, format!("{o}: unpowered consumers {un0} -> {un1} after an island line"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A line that starts beside the plant carries power: more cells are powered after it.
    /// Why: power flows from a generator along touching wire cells.
    fn a_line_touching_the_plant_is_powered(g) {
        let o = original!("cSC4PowerSimulator::DoMonthlySimulation", "wire cells connected to a producer share its supply and end the month powered");
        g.basic_city()?;
        settle(g)?;
        let p0 = g.city().powered_cell_count()?;
        let (a, b) = row_left_of_plant(g)?;
        draw_line(g, a, b)?;
        settle(g)?;
        let p1 = g.city().powered_cell_count()?;
        g.ensure(p1 > p0, format!("{o}: powered cells {p0} -> {p1} after a line from the plant ({a:?} to {b:?})"))?;
        g.ensure(g.city().is_cell_powered(b.0, b.1)?, format!("{o}: the far end {b:?} of the connected line is not powered"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Demolishing a stretch in the middle of a connected line unpowers the part beyond the gap.
    /// Why: with the link gone, the far piece is a separate network with no producer.
    fn cutting_a_line_unpowers_its_far_end(g) {
        let o = original!("cSC4PowerSimulator::DoOccupantRemoved", "removing a wire occupant splits the network; the piece without a source loses power");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        // A coal plant on empty land and a straight line leaving it: nothing else conducts power here.
        g.setup().place_lot(ids::lot::COAL_POWER.1, 10, 10, 0)?;
        let (a, b) = ((15, 12), (55, 12));
        draw_line(g, a, b)?;
        settle(g)?;
        let row = Area::new(a.0, a.1, b.0, b.1);
        let lines0 = g.power_line_cells(row)?.len();
        let poles = g.power_pole_cells(row)?;
        g.ensure(g.city().is_cell_powered(b.0, b.1)?, format!("{o}: the line end {b:?} is not powered before the cut ({lines0} line cells)"))?;
        // The bulldozer removes poles and a pole takes its wires with it; a pole left with no
        // connection goes too. Cut at a middle pole so each side keeps two poles and a wire.
        g.ensure(poles.len() >= 5, format!("{o}: only the poles {poles:?} on a {}-cell line", b.0 - a.0 + 1))?;
        let cut = poles[poles.len() / 2];
        g.show_cells(cut.0 - 5, cut.1 - 4, cut.0 + 5, cut.1 + 4)?;
        g.pick_tool_button(av_e2e::Menu::Bulldoze, "cSC4ViewInputControlDemolish")?;
        g.drag_cells(&[(cut.0 - 1, cut.1), (cut.0 + 1, cut.1)])?;
        g.cancel()?;
        settle(g)?;
        let lines1 = g.power_line_cells(row)?.len();
        let poles1 = g.power_pole_cells(row)?;
        g.ensure(lines1 < lines0, format!("{o}: the bulldozer left the line whole (line cells {lines0} -> {lines1})"))?;
        g.ensure(!g.city().is_cell_powered(b.0, b.1)?, format!("{o}: the end {b:?} is still powered after cutting the pole at {cut:?}; poles {poles:?} -> {poles1:?}"))?;
        g.ensure(g.city().is_cell_powered(a.0, a.1)?, format!("{o}: the end {a:?} beside the plant lost power; poles {poles:?} -> {poles1:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A longer power line costs more than a shorter one.
    /// Why: each wire cell is charged its plop cost, so the price grows with the cell count.
    fn a_longer_power_line_costs_more(g) {
        let o = original!("cSC4PowerSimulator::DoOccupantInserted", "each dragged wire cell is a new occupant paid for from the funds");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        let f0 = g.funds()?;
        draw_line(g, (10, 10), (19, 10))?;
        let short = f0 - g.funds()?;
        let f1 = g.funds()?;
        draw_line(g, (10, 20), (39, 20))?;
        let long = f1 - g.funds()?;
        g.ensure(short > 0, format!("{o}: the 10-cell line cost {short}"))?;
        g.ensure(long > short, format!("{o}: the 30-cell line cost {long}, not more than the 10-cell line {short}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Laying a line never lowers the pole count.
    /// Why: poles are occupants the simulator counts; adding a line only adds occupants.
    fn drawing_a_line_never_lowers_the_pole_count(g) {
        let o = original!("cSC4PowerSimulator::GetPowerPoleCount", "the pole count follows the pole occupants inserted and removed");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        let n0 = g.city().power_pole_count()?;
        draw_line(g, (10, 10), (40, 10))?;
        settle(g)?;
        let n1 = g.city().power_pole_count()?;
        g.ensure(n1 >= n0, format!("{o}: poles {n0} -> {n1} after drawing a line"))?;
        g.ensure(g.city().wired_cell_count()? >= 25, format!("{o}: a 31-cell line wired only {} cells", g.city().wired_cell_count()?))?;
        g.check_invariants()
    }
);
