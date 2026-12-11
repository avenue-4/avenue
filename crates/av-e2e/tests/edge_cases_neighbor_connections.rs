//! Bug hunt: networks dragged right up to the edge of the tile, where the network tool offers a neighbour connection.
//! Road, Avenue, Rail, Power Line and Water Pipe are each dragged from inside the FlatEmpty template to one of its four border rows or columns. With popup dialogs on (as in a player's game), releasing a drag whose solution reaches the edge asks "create a neighbour connection?" Some drags answer Yes, the others No; then months pass, the border cells are bulldozed and the same drags are made again.
//! What must hold: no panic and no dialog left open; every network piece the drag laid is still a sound network (`check_state`: one occupant per cell and type); every neighbour connection lies on the map edge and no (type, cell) is listed twice (both the request and creation paths check for an existing connection first); a drag answered No adds no connection at its edge, and the pieces are laid without one.
//! A tile whose border has no region cell across may offer no dialog at all: that is noted, not a failure, since the dialog only appears when a possible neighbour connection is found.

mod common;

use av_e2e::input::Script;
use av_e2e::read::Area;
use av_e2e::state::neighbors::ConnectionInfo;
use av_e2e::{Game, Net, Template, e2e_test, original};
use common::{bulldoze, close_dialogs};

/// The generic confirmation dialog's Yes button.
const CONFIRM_YES: &str = "0x8a8dfd4e";
const CONFIRM_NO: &str = "0x8a8dfd4a";

/// How far (in cells) from a drag's edge cell a connection still counts as that drag's: the
/// connection cell is on the vertex grid (the far edge is `size`, not `size - 1`;
/// tests/big_city_neighbor_connections.rs) and the avenue is two cells wide.
const NEAR: i32 = 2;

/// One drag to the edge.
struct EdgeDrag {
    net: Net,
    /// Where the drag starts (inside the tile) and ends (on the border).
    from: (i32, i32),
    to: (i32, i32),
    /// Yes (true) or No (false) to the connection question.
    accept: bool,
    side: &'static str,
}

/// The input for the connection question after the release: Yes or No when the dialog opens; a
/// fallback that closes whatever modal is still on top (a cost or bridge notice). Without a dialog
/// the tap finds no target and the sc4test input logs it; the press then lands on the release
/// cell, where a single click of a network tool lays nothing.
fn answer(accept: bool) -> Script {
    let button = if accept { CONFIRM_YES } else { CONFIRM_NO };
    Script::new().wait(4).tap(button).wait(6).close_any_modal()
}

/// The connections whose cell is within `NEAR` of `cell`.
fn near(conns: &[ConnectionInfo], cell: (i32, i32)) -> Vec<ConnectionInfo> {
    conns.iter().filter(|c| (c.x - cell.0).abs() <= NEAR && (c.z - cell.1).abs() <= NEAR).cloned().collect()
}

/// Pieces of `net` in `area` (power lines are not network occupants: `Game::power_line_cells`).
fn pieces(g: &Game, net: Net, area: Area) -> Result<usize, String> {
    if net == Net::PowerLine { Ok(g.power_line_cells(area)?.len()) } else { Ok(g.net_cells_of(net, area)?.len()) }
}

/// Every connection on the edge of a `w` x `h` tile, and no (type, cell) twice.
fn check_connections(g: &Game, w: i32, h: i32) -> Result<Vec<ConnectionInfo>, String> {
    let unique = original!(
        "cSC4NeighborsSimulator::CreateConnection",
        "a connection of a type at a cell is created once: HasConnection is tested first"
    );
    let on_edge =
        original!("cISC4NeighborConnection::GetConnectionCell", "a neighbour connection's cell is on the city's edge");
    let conns = g.city().connections()?;
    for c in &conns {
        g.ensure(
            c.x <= 0 || c.z <= 0 || c.x >= w - 1 || c.z >= h - 1,
            format!("{on_edge}: the connection {c:?} is not on the edge of the {w}x{h} tile"),
        )?;
        g.ensure((1..=12).contains(&c.kind), format!("{on_edge}: the connection {c:?} has a type outside 1..=12"))?;
    }
    let mut keys: Vec<(i32, i32, i32)> = conns.iter().map(|c| (c.kind, c.x, c.z)).collect();
    keys.sort_unstable();
    let n = keys.len();
    keys.dedup();
    g.ensure(keys.len() == n, format!("{unique}: a (type, cell) is listed twice: {conns:?}"))?;
    Ok(conns)
}

/// Draws `d` with popups on and the answer script queued after the release, then checks the
/// pieces and what the answer did to the connections at its edge. Returns the connections added.
fn drag_to_edge(g: &Game, d: &EdgeDrag, w: i32, h: i32) -> Result<Vec<ConnectionInfo>, String> {
    let no = original!(
        "cSC4NeighborsSimulator::RequestCreateConnection",
        "a No to the connection question creates no connection; the pieces are laid without it"
    );
    let lay = original!(
        "cSC4NetworkToolUI::DoPlacement",
        "a drag to the edge lays its pieces whatever the answer to the connection question"
    );
    let before = g.city().connections()?;
    let area = Area::around(&[d.from, d.to], d.net.width());
    let n0 = pieces(g, d.net, area)?;
    g.pick_net(d.net)?;
    g.set_popups(true);
    let r = g.drag_cells_then(&[d.from, d.to], &answer(d.accept));
    g.set_popups(false);
    r?;
    g.cancel()?;
    g.frames(3);
    g.check_state()?;
    let n1 = pieces(g, d.net, area)?;
    g.ensure(
        n1 > n0,
        format!("{lay}: {} to the {} edge {:?} -> {:?}: {n0} -> {n1} pieces", d.net.name(), d.side, d.from, d.to),
    )?;
    let after = check_connections(g, w, h)?;
    let added: Vec<ConnectionInfo> = after.iter().filter(|c| !before.contains(c)).cloned().collect();
    let at_edge = near(&added, d.to);
    g.note(format!(
        "{} to the {} edge ({}): {n1} pieces, connections added {added:?}",
        d.net.name(),
        d.side,
        if d.accept { "yes" } else { "no" }
    ));
    if !d.accept {
        g.ensure(
            at_edge.is_empty(),
            format!("{no}: {} to the {} edge answered No, connections added there: {at_edge:?}", d.net.name(), d.side),
        )?;
    }
    Ok(added)
}

/// The FlatEmpty template with money, the whole tile on screen.
fn setup(g: &Game) -> Result<(i32, i32), String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(50_000_000)?;
    let (w, h) = g.city_size()?;
    let (w, h) = (w as i32, h as i32);
    g.show_cells(0, 0, w - 1, h - 1)?;
    Ok((w, h))
}

/// The five drags: each network to a different stretch of the border, alternating Yes and No.
fn edge_drags(w: i32, h: i32) -> [EdgeDrag; 5] {
    let (mx, mz) = (w / 2, h / 2);
    [
        EdgeDrag { net: Net::Road, from: (mx - 10, 12), to: (mx - 10, 0), accept: true, side: "north" },
        EdgeDrag { net: Net::Avenue, from: (mx + 10, h - 14), to: (mx + 10, h - 1), accept: false, side: "south" },
        EdgeDrag { net: Net::Rail, from: (12, mz - 8), to: (0, mz - 8), accept: true, side: "west" },
        EdgeDrag { net: Net::PowerLine, from: (w - 13, mz + 8), to: (w - 1, mz + 8), accept: false, side: "east" },
        EdgeDrag { net: Net::Pipe, from: (mx + 4, 12), to: (mx + 4, 0), accept: true, side: "north" },
    ]
}

e2e_test!(
    /// Road (north, Yes), Avenue (south, No), Rail (west, Yes), Power Line (east, No) and Water
    /// Pipe (north, Yes) dragged to the border: the pieces are laid, a No adds no connection, the
    /// connections stay on the edge and unique; three months pass and they still are.
    fn networks_dragged_to_every_edge_ask_for_connections(g) {
        let (w, h) = setup(g)?;
        let mut accepted = 0usize;
        for d in edge_drags(w, h) {
            let added = drag_to_edge(g, &d, w, h)?;
            if d.accept {
                accepted += near(&added, d.to).len();
            }
        }
        if accepted == 0 {
            g.note("no Yes drag created a connection: the tile's border offered none (no region cell across)");
        }
        let conns0 = check_connections(g, w, h)?;
        g.run_months(3)?;
        g.check_state()?;
        let conns1 = check_connections(g, w, h)?;
        let lost: Vec<&ConnectionInfo> = conns0.iter().filter(|c| !conns1.iter().any(|k| k.kind == c.kind && k.x == c.x && k.z == c.z)).collect();
        g.ensure(lost.is_empty(), format!("connections gone after three months with nothing demolished: {lost:?}"))?;
        g.finish()
    }
);

e2e_test!(
    /// The same five drags, three months, then the border stretch of each one bulldozed (the
    /// bulldozer over the last cells before the edge) and every drag made again with Yes: the
    /// rebuilt pieces reach the edge, the connections stay unique and on the edge, and the city
    /// saves and reloads the same.
    fn border_connections_bulldozed_and_rebuilt(g) {
        let doze = original!(
            "cSC4ViewInputControlDemolish::OnMouseUpL",
            "releasing the bulldozer over network pieces demolishes them"
        );
        let (w, h) = setup(g)?;
        let drags = edge_drags(w, h);
        for d in &drags {
            drag_to_edge(g, d, w, h)?;
        }
        g.run_months(3)?;
        g.check_state()?;
        check_connections(g, w, h)?;

        // The bulldozer over the border stretch of each drag (popups off: a player's demolish
        // question, if any, is closed by `close_dialogs`). Pipes are underground and the surface
        // bulldozer does not reach them (tests/networks_crossings_and_te.rs), so they are only
        // checked to survive.
        for d in &drags {
            let (ex, ez) = d.to;
            let (dx, dz) = ((d.from.0 - ex).signum(), (d.from.1 - ez).signum());
            let inner = (ex + 3 * dx, ez + 3 * dz);
            let half = d.net.width() - 1;
            let stretch = Area::new(ex - half, ez - half, inner.0 + half, inner.1 + half);
            let n0 = pieces(g, d.net, stretch)?;
            bulldoze(g, stretch)?;
            g.frames(2);
            g.check_state()?;
            let n1 = pieces(g, d.net, stretch)?;
            g.note(format!("bulldozed {} {} stretch {stretch:?}: {n0} -> {n1}", d.net.name(), d.side));
            if d.net == Net::Pipe {
                g.ensure(n1 == n0, format!("{doze}: the surface bulldozer changed the pipe stretch {n0} -> {n1}"))?;
            } else {
                g.ensure(
                    n1 < n0,
                    format!("{doze}: {} stretch {stretch:?} at the {} edge kept {n1} of {n0} pieces", d.net.name(), d.side),
                )?;
            }
            check_connections(g, w, h)?;
        }

        // Every drag again, answered Yes this time, then a month.
        for d in &drags {
            let area = Area::around(&[d.from, d.to], d.net.width());
            g.pick_net(d.net)?;
            g.set_popups(true);
            let r = g.drag_cells_then(&[d.from, d.to], &answer(true));
            g.set_popups(false);
            r?;
            g.cancel()?;
            g.frames(3);
            g.check_state()?;
            let edge_cell = Area::new(d.to.0 - 1, d.to.1 - 1, d.to.0 + 1, d.to.1 + 1);
            g.ensure(
                pieces(g, d.net, edge_cell)? > 0,
                format!("the rebuilt {} has no piece at the {} edge cell {:?} ({} pieces in {area:?})", d.net.name(), d.side, d.to, pieces(g, d.net, area)?),
            )?;
            check_connections(g, w, h)?;
        }
        g.schedule(close_dialogs().ops())?;
        g.settle(4)?;
        g.run_months(1)?;
        check_connections(g, w, h)?;
        g.check_invariants()?;
        g.finish()
    }
);
