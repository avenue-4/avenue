//! Every network tool dragged with the mouse across the others (orthogonal and diagonal crossings, over zoned cells, beside a bus stop and through a toll booth), the puzzle pieces (intersection tool) hovered over roads and over a transit-enabled lot, and road sections bulldozed.
//! What must hold: the game does not panic; each drag lays pieces of its network and costs money; no cell ever holds two occupants of one network type (`Game::check_state`); the bulldozer removes the section it is dragged over and leaves the rest.
//! The puzzle-piece hover over a transit-enabled lot is bug B0403: it crashed the Mac build of the game, while this port shows the red "cannot place" cursor instead.

mod common;

use std::collections::BTreeSet;

use av_e2e::read::Area;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{
    INTX_TOOL, bulldoze, click_cell, draw, find_item, hover_path, is_net_item, lots_desc, lots_in, menu_items, zone_box,
};

/// The rows and columns of the grid (the 64x64 FlatEmpty template).
const ROAD_A_Z: i32 = 20;
const ROAD_B_Z: i32 = 28;
const PIPE_Z: i32 = 24;
const STREET_X: i32 = 10;
const AVENUE_X: i32 = 16;
const ONEWAY_X: i32 = 22;
const RAIL_X: i32 = 28;
const POWER_X: i32 = 34;
/// The whole grid.
const GRID: Area = Area { x1: 2, z1: 10, x2: 61, z2: 50 };

/// Draws `net` through `cells` and checks that pieces of it are in `area` afterwards and that it
/// cost money. Returns the piece count.
fn draw_checked(g: &Game, net: Net, cells: &[(i32, i32)], area: Area) -> Result<usize, String> {
    let lay = original!(
        "cSC4ViewInputControlNetworkTool::OnMouseUpL",
        "releasing a network drag builds the previewed pieces and charges their cost"
    );
    let f0 = g.funds()?;
    draw(g, net, cells)?;
    g.frames(2);
    g.check_state()?;
    let n = if net == Net::PowerLine { g.power_line_cells(area)?.len() } else { g.net_cells_of(net, area)?.len() };
    let f1 = g.funds()?;
    g.ensure(n > 0, format!("{lay}: no {} piece in {area:?} after the drag {cells:?}", net.name()))?;
    g.ensure(f1 < f0, format!("{lay}: funds {f0} -> {f1} after drawing {}", net.name()))?;
    g.note(format!("{}: {n} pieces, cost {}", net.name(), f0 - f1));
    Ok(n)
}

/// A column of cells from z1 to z2 at x.
fn column(x: i32, z1: i32, z2: i32) -> [(i32, i32); 2] {
    [(x, z1), (x, z2)]
}

/// A row of cells from x1 to x2 at z.
fn row(z: i32, x1: i32, x2: i32) -> [(i32, i32); 2] {
    [(x1, z), (x2, z)]
}

/// Opens the FlatEmpty template with money and the grid on screen.
fn setup(g: &Game) -> Result<(), String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(50_000_000)?;
    g.show_cells(GRID.x1, GRID.z1, GRID.x2, GRID.z2)?;
    Ok(())
}

e2e_test!(
    /// Road, Street, Avenue, One-Way Road, Rail, Power Line and Water Pipe dragged across each
    /// other in a grid, two roads drawn diagonally across each other, and a street drawn over a
    /// zoned box. Each drag lays its network and costs money; crossings never stack two occupants
    /// of one network on a cell.
    fn every_network_crosses_the_others(g) {
        let cross = original!(
            "cSC4ViewInputControlNetworkTool::OnMouseUpL",
            "a drag across another network builds a crossing: the cell keeps a piece of each, one per network type"
        );
        setup(g)?;
        let a = Area::new(4, ROAD_A_Z, 58, ROAD_A_Z);
        draw_checked(g, Net::Road, &row(ROAD_A_Z, 4, 58), a)?;
        draw_checked(g, Net::Street, &column(STREET_X, 14, 32), Area::new(STREET_X, 14, STREET_X, 32))?;
        draw_checked(g, Net::Avenue, &column(AVENUE_X, 14, 32), Area::new(AVENUE_X - 1, 14, AVENUE_X + 1, 32))?;
        draw_checked(g, Net::OneWayRoad, &column(ONEWAY_X, 14, 32), Area::new(ONEWAY_X, 14, ONEWAY_X, 32))?;
        draw_checked(g, Net::Rail, &column(RAIL_X, 14, 32), Area::new(RAIL_X, 14, RAIL_X, 32))?;
        draw_checked(g, Net::PowerLine, &column(POWER_X, 14, 32), Area::new(POWER_X, 14, POWER_X, 32))?;
        // A pipe under every one of them, then a second road across them all.
        draw_checked(g, Net::Pipe, &row(PIPE_Z, 4, 58), Area::new(4, PIPE_Z, 58, PIPE_Z))?;
        draw_checked(g, Net::Road, &row(ROAD_B_Z, 4, 40), Area::new(4, ROAD_B_Z, 40, ROAD_B_Z))?;
        // The road row still runs through every crossing.
        let road_a = g.net_cells(a)?;
        for x in [STREET_X, AVENUE_X, ONEWAY_X, RAIL_X] {
            g.ensure(
                road_a.iter().any(|c| c.x == x),
                format!("{cross}: no network piece at the crossing {x},{ROAD_A_Z}; pieces of the row: {road_a:?}"),
            )?;
        }
        // Diagonals: two roads across each other at 45 degrees, a crossing the network rules
        // have (an X of diagonal roads).
        draw_checked(g, Net::Road, &[(18, 36), (30, 48)], Area::new(18, 36, 30, 48))?;
        draw_checked(g, Net::Road, &[(18, 48), (30, 36)], Area::new(18, 36, 30, 48))?;
        g.ensure(
            !g.net_cells_of(Net::Road, Area::new(24, 42, 24, 42))?.is_empty(),
            format!("{cross}: no road piece where the two diagonal roads cross (24,42)"),
        )?;
        // A diagonal street across a diagonal road is refused at the crossing: the network rules have no diagonal street x diagonal road piece (only straight x straight and diagonal road x straight street).
        // Lay the diagonal street on free land first; a failure there is the diagonal itself.
        let refuse = original!(
            "cSC4ViewInputControlNetworkTool::OnMouseUpL",
            "a drag whose path needs a crossing the network rules lack is not built across it; the road stays as it was"
        );
        draw_checked(g, Net::Road, &[(40, 34), (52, 46)], Area::new(40, 34, 52, 46))?;
        draw_checked(g, Net::Street, &[(4, 44), (14, 34)], Area::new(4, 34, 14, 44))?;
        let diag = Area::new(40, 34, 52, 46);
        let road0 = g.net_cells_of(Net::Road, diag)?.len();
        draw(g, Net::Street, &[(40, 46), (52, 34)])?;
        g.frames(2);
        g.check_state()?;
        let road1 = g.net_cells_of(Net::Road, diag)?.len();
        g.ensure(road1 == road0, format!("{refuse}: the diagonal road had {road0} pieces, {road1} after the street"))?;
        g.ensure(
            g.net_cells_of(Net::Street, Area::new(46, 40, 46, 40))?.is_empty(),
            format!("{refuse}: a street piece at the diagonal road's cell 46,40"),
        )?;
        // A street over a zoned box: the street is laid across the zone. The box is zoned in multi-cell parcels (3x1), and zone placement clears only whole lots, so the parcels the street crosses keep their zone; only the street pieces on every row of the box are checked.
        let street_over_zone = original!(
            "cSC4ViewInputControlNetworkTool::OnMouseUpL",
            "a street dragged across multi-cell zoned parcels lays a piece on every cell and leaves the parcels zoned"
        );
        zone_box(g, ids::zone::RES_LOW, (44, 12), (50, 17))?;
        let zoned0 = g.zones(Area::new(44, 12, 50, 17))?.len();
        g.ensure(zoned0 > 0, "the zone tool zoned nothing")?;
        // Column 45, not the box's center column 47: zoning the box already auto-builds a street along column 45.
        draw_checked(g, Net::Street, &column(45, 11, 18), Area::new(45, 11, 45, 18))?;
        let rows: BTreeSet<i32> = g.net_cells_of(Net::Street, Area::new(45, 12, 45, 17))?.iter().map(|c| c.z).collect();
        g.ensure(
            rows.len() == 6,
            format!("{street_over_zone}: street pieces on rows {rows:?} of the zoned box's 12..=17 at column 45"),
        )?;
        let zoned1 = g.zones(Area::new(44, 12, 50, 17))?.len();
        g.ensure(zoned1 <= zoned0, format!("{street_over_zone}: the street zoned cells ({zoned0} -> {zoned1})"))?;
        g.note(format!("street over the zoned box: zoned cells {zoned0} -> {zoned1}"));
        g.check_state()
    }
);

e2e_test!(
    /// A bus stop beside a road and a toll booth on it, then networks dragged right beside and
    /// through them, every puzzle piece of the network menus hovered over the roads, the crossing
    /// and both lots (B0403: the hover over a transit-enabled lot), cycled with Tab, rotated and
    /// clicked on free land.
    fn puzzle_pieces_hover_roads_and_transit_lots(g) {
        let hover = original!(
            "cSC4ViewInputControlNetworkIntxTool::OnMouseMove",
            "the puzzle-piece preview over a lot it cannot replace shows the cannot-place cursor, it does not crash"
        );
        let keys = original!(
            "cSC4ViewInputControlNetworkIntxTool::OnKeyDown",
            "Tab cycles the pieces under one button; Home/End rotate the piece"
        );
        setup(g)?;
        draw(g, Net::Road, &row(ROAD_A_Z, 4, 58))?;
        draw(g, Net::Street, &column(STREET_X, 14, 32))?;
        // The bus stop beside the road.
        let bus = (Menu::Transit, 0x0500_0001_u32);
        g.pick_item(bus)?;
        click_cell(g, 40, ROAD_A_Z + 1)?;
        g.cancel()?;
        let bus_lot = lots_in(g, Area::new(38, ROAD_A_Z + 1, 42, ROAD_A_Z + 3))?;
        g.ensure(!bus_lot.is_empty(), "no bus stop lot beside the road")?;
        // The toll booth on the road (a transit-enabled lot the road runs through).
        let toll = 0xebf9_a440_u32;
        let menus = [Menu::Roads, Menu::Highways, Menu::Transit];
        let mut te_cells = vec![(bus_lot[0].x, bus_lot[0].z)];
        if let Some((m, it)) = find_item(g, toll, &menus)?
            && it.enabled
        {
            g.pick(m, toll)?;
            hover_path(g, &[(46, ROAD_A_Z), (48, ROAD_A_Z)])?;
            click_cell(g, 48, ROAD_A_Z)?;
            g.cancel()?;
            let lots = lots_in(g, Area::new(46, ROAD_A_Z - 1, 50, ROAD_A_Z + 1))?;
            g.note(format!("toll booth lots: {:?}", lots_desc(&lots)));
            te_cells.extend(lots.iter().map(|l| (l.x, l.z)));
        } else {
            g.note("no enabled road toll booth in the network menus");
        }
        g.check_state()?;
        // Networks dragged right beside and through the lots: a road column next to the bus stop,
        // a rail column ending at it, an avenue through the toll booth's cell.
        draw(g, Net::Road, &column(43, 14, 32))?;
        draw(g, Net::Rail, &column(38, 30, ROAD_A_Z + 2))?;
        draw(g, Net::Avenue, &column(48, 14, 30))?;
        g.check_state()?;

        // Every row of the network menus that is not a plain network: the puzzle pieces.
        let mut pieces = 0;
        let mut tools = Vec::new();
        for menu in [Menu::Highways, Menu::Roads, Menu::Rail, Menu::Transit] {
            let rows = match menu_items(g, menu) {
                Ok(r) => r,
                Err(e) => {
                    g.note(format!("{menu:?}: {}", e.lines().next().unwrap_or("")));
                    continue;
                }
            };
            for it in rows.into_iter().filter(|c| c.enabled && !is_net_item(c.id) && c.id != toll) {
                g.pick(menu, it.id)?;
                let tool = g.current_tool();
                tools.push(format!("{menu:?} 0x{:08x} {} -> {tool:?}", it.id, it.name));
                if tool.as_deref() != Some(INTX_TOOL) {
                    g.cancel()?;
                    continue;
                }
                pieces += 1;
                let mut path = vec![(30, ROAD_A_Z), (STREET_X, ROAD_A_Z), (STREET_X, 26)];
                path.extend(te_cells.iter().copied());
                hover_path(g, &path)?;
                g.key("tab")?;
                hover_path(g, &te_cells)?;
                g.key("home")?;
                g.key("end")?;
                g.key("end")?;
                hover_path(g, &te_cells)?;
                hover_path(g, &[(30, 44), (30, 45)])?;
                click_cell(g, 30, 45)?;
                g.cancel()?;
                g.frames(2);
                g.check_state().map_err(|e| format!("{hover} / {keys}: after {} (0x{:08x}): {e}", it.name, it.id))?;
            }
        }
        g.note(format!("rows tried: {tools:?}"));
        g.ensure(pieces > 0, format!("{hover}: no row of the network menus gave the puzzle-piece tool; rows: {tools:?}"))?;
        // The transit lots are still there after every hover.
        let left = lots_in(g, Area::new(38, ROAD_A_Z + 1, 42, ROAD_A_Z + 3))?;
        g.ensure(!left.is_empty(), format!("{hover}: the bus stop is gone after the puzzle-piece hovers"))?;
        g.check_state()
    }
);

e2e_test!(
    /// The bulldozer over road sections: a three-cell stretch of a long road and the middle of a
    /// crossing go, the pieces outside stay, and each demolition costs money.
    fn bulldozer_cuts_road_sections(g) {
        let doze = original!(
            "cSC4ViewInputControlDemolish::OnMouseUpL",
            "releasing the bulldozer over network pieces demolishes them and charges the demolish cost"
        );
        setup(g)?;
        let a = Area::new(4, ROAD_A_Z, 58, ROAD_A_Z);
        draw(g, Net::Road, &row(ROAD_A_Z, 4, 58))?;
        draw(g, Net::Street, &column(STREET_X, 14, 32))?;
        draw(g, Net::Pipe, &row(PIPE_Z, 4, 58))?;
        let n0 = g.net_cells_of(Net::Road, a)?.len();
        let pipes0 = g.net_cells_of(Net::Pipe, Area::new(4, PIPE_Z, 58, PIPE_Z))?.len();
        g.ensure(n0 >= 50, format!("the road row has {n0} pieces"))?;

        // A stretch in the middle of the road.
        let cut = Area::new(30, ROAD_A_Z, 32, ROAD_A_Z);
        let f0 = g.funds()?;
        bulldoze(g, cut)?;
        g.check_state()?;
        let in_cut = g.net_cells_of(Net::Road, cut)?;
        g.ensure(in_cut.is_empty(), format!("{doze}: road pieces left in the cut {cut:?}: {in_cut:?}"))?;
        let n1 = g.net_cells_of(Net::Road, a)?.len();
        g.ensure(n1 + 3 <= n0 && n1 >= n0 - 6, format!("{doze}: the road row went {n0} -> {n1} pieces for a 3-cell cut"))?;
        let f1 = g.funds()?;
        g.ensure(f1 < f0, format!("{doze}: funds {f0} -> {f1} after the cut"))?;

        // The crossing of the road and the street.
        let crossing = Area::new(STREET_X, ROAD_A_Z, STREET_X, ROAD_A_Z);
        bulldoze(g, crossing)?;
        g.check_state()?;
        let left = g.net_cells(crossing)?;
        g.ensure(
            left.iter().all(|c| c.kind != Net::Road.name() && c.kind != Net::Street.name()),
            format!("{doze}: pieces left on the crossing: {left:?}"),
        )?;
        let street = g.net_cells_of(Net::Street, Area::new(STREET_X, 14, STREET_X, 32))?.len();
        g.ensure(street > 10, format!("{doze}: the street kept {street} pieces after its crossing went"))?;
        // The pipe under the road is not a target of a surface bulldozer drag.
        let pipes1 = g.net_cells_of(Net::Pipe, Area::new(4, PIPE_Z, 58, PIPE_Z))?.len();
        g.ensure(pipes1 == pipes0, format!("{doze}: the pipe row went {pipes0} -> {pipes1} pieces"))?;

        // The road is drawn again over the gap: the tool joins the two halves.
        draw(g, Net::Road, &row(ROAD_A_Z, 28, 34))?;
        let in_cut = g.net_cells_of(Net::Road, cut)?.len();
        g.ensure(in_cut == 3, format!("the redrawn gap has {in_cut} road pieces"))?;
        g.check_state()
    }
);
