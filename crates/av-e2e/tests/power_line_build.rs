//! Power lines drawn with the power-line tool on an empty flat city: every dragged cell gets a
//! pole or wire occupant, the power simulator wires them, and the cells beside them stay unwired.
//!
//! Each test boots its own game in a child process and skips without game data. Assertions are
//! directional: the original's behaviour, not the port's numbers.

use av_e2e::read::Area;
use av_e2e::{Game, Net, e2e_test, ids, original};

/// Draws `path` with the power-line tool and checks the result: every cell between the corners
/// is covered by a power-line occupant, the funds dropped, the cells are wired and the cell
/// `far` (3 cells off the line) is neither covered nor wired.
fn draw_and_check(g: &Game, path: &[(i32, i32)], far: (i32, i32)) -> Result<(), String> {
    let wired = original!(
        "cSC4PowerSimulator::DoOccupantInserted",
        "a power line is a network occupant the power simulator wires: IsWired is true on the cells it covers and false elsewhere"
    );
    g.load_template(av_e2e::Template::FlatEmpty)?;
    let all: Vec<(i32, i32)> = path
        .windows(2)
        .flat_map(|w| {
            let (a, b) = (w[0], w[1]);
            let n = (b.0 - a.0).abs().max((b.1 - a.1).abs());
            (0..=n).map(move |i| (a.0 + (b.0 - a.0).signum() * i, a.1 + (b.1 - a.1).signum() * i))
        })
        .collect();
    let area = Area::around(&all, 4);
    g.show_cells(area.x1, area.z1, area.x2, area.z2)?;
    g.setup().funds(1_000_000)?;
    g.pick_net(Net::PowerLine)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::NETWORK),
        format!("the tool is {:?} after picking the power line", g.current_tool()),
    )?;
    g.ensure(g.power_line_cells(area)?.is_empty(), "power lines exist before drawing")?;
    g.ensure(!g.city().is_cell_wired(far.0, far.1)?, format!("{wired}: the far cell is wired before drawing"))?;
    let f0 = g.funds()?;
    // The network tool draws one straight/diagonal segment from the press cell to the release
    // cell (a corner waypoint is ignored and gives a diagonal), so each leg is its own drag.
    for leg in path.windows(2) {
        g.drag_cells(leg)?;
    }
    g.cancel()?;
    let covered = g.power_line_cells(area)?;
    let missing: Vec<_> = all.iter().filter(|c| !covered.contains(c)).collect();
    g.ensure(
        missing.is_empty(),
        format!("{wired}: dragged cells without a power line: {missing:?}; covered {covered:?}"),
    )?;
    g.ensure(g.funds()? < f0, format!("drawing the power line did not cost money: {f0} -> {}", g.funds()?))?;
    let unwired: Vec<_> = all.iter().filter(|c| !g.city().is_cell_wired(c.0, c.1).unwrap_or(false)).collect();
    g.ensure(unwired.is_empty(), format!("{wired}: dragged cells not wired: {unwired:?}"))?;
    g.ensure(!covered.contains(&far), format!("{wired}: the far cell {far:?} has a power line"))?;
    g.ensure(!g.city().is_cell_wired(far.0, far.1)?, format!("{wired}: the far cell {far:?} is wired"))?;
    g.check_invariants()
}

e2e_test!(
    /// A straight 20-cell power line covers every dragged cell, costs money and wires them.
    fn straight_power_line_wires_every_cell(g) {
        draw_and_check(g, &[(10, 10), (29, 10)], (20, 13))
    }
);

e2e_test!(
    /// An L-shaped power line (one drag per leg) covers both legs and the corner.
    fn l_shaped_power_line_wires_both_legs(g) {
        draw_and_check(g, &[(10, 30), (25, 30), (25, 45)], (10, 33))
    }
);
