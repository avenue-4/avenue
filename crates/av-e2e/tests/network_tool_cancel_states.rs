//! Cancelling a network drag through the real input path: Escape in the middle of a drag, the cursor leaving the window while the button is held, power lines (one cell, crossing another line) and drags that start on a blocked first cell at each edge of the city.
//! What must hold: the game does not panic; a drag cancelled with Escape builds nothing and costs nothing; the next drag works as if nothing had happened (it builds and it costs money); city invariants (`Game::check_state`) pass after every step.

mod common;

use av_e2e::read::Area;
use av_e2e::{Btn, Game, Net, Op, Template, e2e_test, ids};
use av_test::ui;
use common::{draw, lots_in};

/// The whole grid.
const GRID: Area = Area { x1: 0, z1: 0, x2: 63, z2: 63 };

/// How a drag in progress is interrupted.
#[derive(Clone, Copy, Debug)]
enum Interrupt {
    /// The Escape key goes down and up while the button is held.
    Escape,
    /// The cursor leaves the window while the button is held and the button is released outside.
    LeaveWindow,
}

fn setup(g: &Game) -> Result<(), String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(50_000_000)?;
    g.show_cells(GRID.x1 + 2, GRID.z1 + 2, GRID.x2 - 2, GRID.z2 - 2)?;
    Ok(())
}

/// Presses the button on the first of `cells`, moves through the cells up to index `at`, interrupts the drag, and then either keeps moving and releases on the last cell (Escape) or releases outside the window (leave).
fn interrupted_drag(g: &Game, cells: &[(i32, i32)], at: usize, how: Interrupt) -> Result<(), String> {
    let mut pts = Vec::new();
    for &(x, z) in cells {
        pts.push(g.cell_point(x, z)?);
    }
    g.note(format!("interrupted drag {cells:?} at {at} by {how:?}"));
    let mut ops = vec![(0, Op::Move(pts[0].0, pts[0].1)), (2, Op::Button(Btn::Left, true))];
    for (i, p) in pts.iter().enumerate().skip(1) {
        ops.push((1, Op::Move(p.0, p.1)));
        if i == at {
            match how {
                Interrupt::Escape => ops.extend(ui::key_ops("esc")?),
                Interrupt::LeaveWindow => {
                    ops.push((1, Op::Move(-40, -40)));
                    ops.push((1, Op::Button(Btn::Left, false)));
                    g.schedule(ops)?;
                    return g.settle(8);
                }
            }
        }
    }
    ops.push((1, Op::Button(Btn::Left, false)));
    g.schedule(ops)?;
    g.settle(8)
}

/// The pieces of `net` in `area`, power lines included.
fn pieces(g: &Game, net: Net, area: Area) -> Result<usize, String> {
    if net == Net::PowerLine { Ok(g.power_line_cells(area)?.len()) } else { Ok(g.net_cells_of(net, area)?.len()) }
}

/// Draws `net` through `cells` and checks that it builds pieces and costs money.
fn draws_and_pays(g: &Game, net: Net, cells: &[(i32, i32)], area: Area, what: &str) -> Result<(), String> {
    let before = pieces(g, net, area)?;
    let f0 = g.funds()?;
    draw(g, net, cells)?;
    g.frames(2);
    g.check_state()?;
    let after = pieces(g, net, area)?;
    let f1 = g.funds()?;
    g.ensure(
        after > before,
        format!("{what}: no {} piece built by the drag {cells:?} ({before} -> {after})", net.name()),
    )?;
    g.ensure(f1 < f0, format!("{what}: funds {f0} -> {f1} after the drag {cells:?}"))
}

/// Brings the camera back: a cursor outside the window scrolls the view.
fn recentre(g: &Game) -> Result<(), String> {
    g.hover(512, 384)?;
    g.show_cells(6, 10, 44, 42)?;
    // The other two corners of the diamond: `cell_point` zooms out until they can be pointed at.
    g.cell_point(6, 42)?;
    g.cell_point(44, 10)?;
    Ok(())
}

/// Interrupts a drag of `net` along row `z`, checks the interrupted drag, then draws along row `z2`. Both rows must be free.
fn interrupt_then_draw(g: &Game, net: Net, how: Interrupt, z: i32, z2: i32) -> Result<(), String> {
    let row = Area::new(4, z, 40, z);
    let row2 = Area::new(4, z2, 40, z2);
    let what = format!("{} {how:?}", net.name());
    let f0 = g.funds()?;
    g.pick_net(net)?;
    interrupted_drag(g, &[(6, z), (14, z), (22, z), (30, z)], 2, how)?;
    recentre(g)?;
    g.cancel()?;
    g.frames(2);
    g.check_state()?;
    let f1 = g.funds()?;
    if matches!(how, Interrupt::Escape) {
        g.ensure(pieces(g, net, row)? == 0, format!("{what}: the cancelled drag left pieces on row {z}"))?;
        g.ensure(f1 == f0, format!("{what}: the cancelled drag cost {}", f0 - f1))?;
    }
    g.ensure(f1 <= f0, format!("{what}: funds went up ({f0} -> {f1})"))?;
    // The same tool, a fresh drag: nothing may be left over from the interrupted one.
    draws_and_pays(g, net, &[(6, z2), (14, z2), (30, z2)], row2, &what)
}

e2e_test!(
    /// Escape in the middle of a road drag builds nothing, costs nothing, and the next drag
    /// builds and pays as usual.
    fn road_drag_escape_then_new_drag(g) {
        setup(g)?;
        interrupt_then_draw(g, Net::Road, Interrupt::Escape, 20, 26)?;
        interrupt_then_draw(g, Net::Street, Interrupt::Escape, 34, 40)?;
        g.check_state()
    }
);

e2e_test!(
    /// The cursor leaving the window while the button is held and the button released outside:
    /// the tool is not stuck in the drag, and the next drag builds and pays as usual.
    fn road_drag_mouse_exit_then_new_drag(g) {
        setup(g)?;
        interrupt_then_draw(g, Net::Road, Interrupt::LeaveWindow, 20, 26)?;
        interrupt_then_draw(g, Net::Rail, Interrupt::LeaveWindow, 34, 40)?;
        g.check_state()
    }
);

e2e_test!(
    /// Power lines: Escape in the middle of a drag, a line dragged across an existing line and
    /// cancelled, and a one-cell line. Nothing panics and a later drag builds the line.
    fn power_line_escape_crossing_and_one_cell(g) {
        setup(g)?;
        // A line to cross.
        draws_and_pays(g, Net::PowerLine, &[(20, 10), (20, 40)], Area::new(20, 10, 20, 40), "first line")?;
        // Escape in the middle of a drag across it.
        for how in [Interrupt::Escape, Interrupt::LeaveWindow] {
            let f0 = g.funds()?;
            g.pick_net(Net::PowerLine)?;
            interrupted_drag(g, &[(8, 25), (14, 25), (20, 25), (26, 25), (32, 25)], 3, how)?;
            recentre(g)?;
            g.cancel()?;
            g.frames(2);
            g.check_state()?;
            if matches!(how, Interrupt::Escape) {
                g.ensure(g.funds()? == f0, format!("{how:?}: the cancelled crossing drag cost money"))?;
            }
        }
        // Escape while only the first cell is pressed.
        g.pick_net(Net::PowerLine)?;
        interrupted_drag(g, &[(40, 12), (41, 12)], 1, Interrupt::Escape)?;
        g.cancel()?;
        g.check_state()?;
        // A one-cell line: press and release on the same cell.
        g.pick_net(Net::PowerLine)?;
        g.drag_cells(&[(44, 14), (44, 14)])?;
        g.cancel()?;
        g.frames(2);
        g.check_state()?;
        // The line still crosses the first one when drawn for real.
        draws_and_pays(g, Net::PowerLine, &[(8, 33), (32, 33)], Area::new(8, 33, 32, 33), "crossing line")?;
        g.check_state()
    }
);

e2e_test!(
    /// Drags that start or end on a border cell a lot already covers, at each edge of the city
    /// (north, east, south, west): nothing panics, funds never go up, and a later drag from a free
    /// cell works.
    fn edge_drag_with_blocked_first_cell(g) {
        setup(g)?;
        // For each edge: the border cell the blocking lot is clicked on, the step away from the edge.
        let edges: [(&str, (i32, i32), (i32, i32)); 4] = [
            ("north", (30, 0), (0, 1)),
            ("south", (30, 63), (0, -1)),
            ("west", (0, 30), (1, 0)),
            ("east", (63, 30), (-1, 0)),
        ];
        for (name, (cx, cz), (dx, dz)) in edges {
            g.show_cells((cx - 12).max(0), (cz - 12).max(0), (cx + 12).min(63), (cz + 12).min(63))?;
            g.pick_item(ids::lot::PLAYGROUND)?;
            common::click_cell(g, cx, cz)?;
            g.cancel()?;
            g.check_state()?;
            let lots = lots_in(g, Area::new(cx, cz, cx, cz))?;
            g.ensure(!lots.is_empty(), format!("{name}: no lot on the border cell {cx},{cz}"))?;
            let start = (cx, cz);
            // Along the border (the other axis) and straight inland.
            let along = (cx + dz.abs() * 6, cz + dx.abs() * 6);
            let inland = (cx + dx * 6, cz + dz * 6);
            for net in [Net::Road, Net::Street, Net::PowerLine, Net::Rail] {
                for end in [along, inland] {
                    // The second drag goes towards the border and ends on the blocked cell.
                    for cells in [[start, end], [end, start]] {
                        let f0 = g.funds()?;
                        draw(g, net, &cells)?;
                        g.frames(2);
                        g.check_state().map_err(|e| format!("{name} edge, {} {cells:?}: {e}", net.name()))?;
                        g.ensure(g.funds()? <= f0, format!("{name} edge, {}: funds went up", net.name()))?;
                    }
                }
            }
            // From free cells beside the same edge a drag still works.
            let free = (cx + dz.abs() * 9 + dx, cz + dx.abs() * 9 + dz);
            let free_end = (free.0 + dx * 5, free.1 + dz * 5);
            let area =
                Area::new(free.0.min(free_end.0), free.1.min(free_end.1), free.0.max(free_end.0), free.1.max(free_end.1));
            draws_and_pays(g, Net::Road, &[free, free_end], area, name)?;
        }
        g.check_state()
    }
);
