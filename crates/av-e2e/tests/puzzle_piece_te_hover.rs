//! Every puzzle piece (intersection tool) hovered over every cell of every transit-enabled lot: a bus stop, a toll booth on the road, and the stations the transit and rail menus offer; plus the plain networks dragged across the same cells.
//! What must hold: the game does not panic; each lot is still there afterwards; the cursor is left in a clean state (Escape drops the tool and the next pick works); city invariants (`Game::check_state`) pass after every piece.

mod common;

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, Net, Template, e2e_test};
use common::{INTX_TOOL, click_cell, draw, find_item, hover_cell, is_net_item, lot_area, lots_in, menu_items};

const ROAD_Z: i32 = 20;
const GRID: Area = Area { x1: 2, z1: 10, x2: 61, z2: 50 };
const TOLL: u32 = 0xebf9_a440;

fn setup(g: &Game) -> Result<(), String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(50_000_000)?;
    g.show_cells(GRID.x1, GRID.z1, GRID.x2, GRID.z2)?;
    Ok(())
}

/// Places the lot of catalog row `item` by clicking cell (x, z), and returns the lots found around it.
fn place_lot(g: &Game, item: (Menu, u32), x: i32, z: i32) -> Result<Vec<LotInfo>, String> {
    g.pick_item(item)?;
    click_cell(g, x, z)?;
    g.cancel()?;
    g.check_state()?;
    lots_in(g, Area::new(x - 3, z - 3, x + 4, z + 4))
}

/// The enabled rows of the transit and rail menus that name a station and do not open the puzzle-piece tool.
fn station_rows(g: &Game) -> Result<Vec<(Menu, u32)>, String> {
    let mut out = Vec::new();
    for menu in [Menu::Transit, Menu::Rail] {
        let Ok(rows) = menu_items(g, menu) else { continue };
        for it in rows {
            if it.enabled && !is_net_item(it.id) && it.id != TOLL && it.name.to_lowercase().contains("station") {
                out.push((menu, it.id));
            }
        }
    }
    Ok(out)
}

e2e_test!(
    /// Every puzzle piece of the highway, road, rail and transit menus hovered over each cell of
    /// every transit-enabled lot (and one ring of cells around it), then clicked on the lot's first
    /// cell; roads and rails are then dragged across the lots. Nothing panics, the lots stay, and
    /// the cursor is clean after each piece.
    fn puzzle_pieces_hover_every_cell_of_transit_lots(g) {
        setup(g)?;
        draw(g, Net::Road, &[(4, ROAD_Z), (58, ROAD_Z)])?;
        draw(g, Net::Rail, &[(10, 40), (50, 40)])?;
        let mut lots: Vec<LotInfo> = Vec::new();
        // The bus stop beside the road.
        let bus = place_lot(g, (Menu::Transit, 0x0500_0001), 40, ROAD_Z + 1)?;
        g.ensure(!bus.is_empty(), "the bus stop was not placed beside the road")?;
        lots.extend(bus);
        // The toll booth on the road.
        let menus = [Menu::Roads, Menu::Highways, Menu::Transit];
        if let Some((m, it)) = find_item(g, TOLL, &menus)?
            && it.enabled
        {
            let placed = place_lot(g, (m, TOLL), 48, ROAD_Z)?;
            g.ensure(!placed.is_empty(), "the toll booth was not placed on the road")?;
            lots.extend(placed);
        }
        // Stations found by name, each on free land beside the rail row.
        let mut x = 14;
        let mut stations = 0;
        for row in station_rows(g)?.into_iter().take(4) {
            let placed = place_lot(g, row, x, 38)?;
            stations += usize::from(!placed.is_empty());
            lots.extend(placed);
            x += 10;
        }
        g.ensure(stations > 0, "no station of the transit and rail menus could be placed beside the rail")?;
        lots.sort_by_key(|l| (l.x, l.z));
        lots.dedup_by_key(|l| (l.x, l.z));
        g.ensure(!lots.is_empty(), "no transit-enabled lot could be placed")?;
        g.note(format!("transit lots: {:?}", common::lots_desc(&lots)));
        g.check_state()?;

        // Every cell of every lot, with one ring around it.
        let mut cells: Vec<(i32, i32)> = Vec::new();
        for l in &lots {
            let a = lot_area(l);
            for z in (a.z1 - 1)..=(a.z2 + 1) {
                for x in (a.x1 - 1)..=(a.x2 + 1) {
                    if !cells.contains(&(x, z)) {
                        cells.push((x, z));
                    }
                }
            }
        }

        let mut pieces = 0;
        for menu in [Menu::Highways, Menu::Roads, Menu::Rail, Menu::Transit] {
            let Ok(rows) = menu_items(g, menu) else { continue };
            for it in rows.into_iter().filter(|c| c.enabled && !is_net_item(c.id) && c.id != TOLL) {
                g.pick_item((menu, it.id))?;
                if g.current_tool().as_deref() != Some(INTX_TOOL) {
                    g.cancel()?;
                    continue;
                }
                pieces += 1;
                for &(x, z) in &cells {
                    hover_cell(g, x, z)?;
                }
                // Rotated and cycled over the lot, then a click on its first cell.
                g.key("tab")?;
                g.key("home")?;
                for &(x, z) in cells.iter().take(12) {
                    hover_cell(g, x, z)?;
                }
                click_cell(g, cells[0].0, cells[0].1)?;
                g.cancel()?;
                g.frames(2);
                g.check_state().map_err(|e| format!("after the piece {} (0x{:08x}): {e}", it.name, it.id))?;
                g.ensure(
                    g.current_tool().as_deref() != Some(INTX_TOOL),
                    format!("the puzzle-piece tool is still current after Escape ({})", it.name),
                )?;
            }
        }
        g.ensure(pieces > 0, "no row of the network menus gave the puzzle-piece tool")?;

        // The plain networks dragged across every lot.
        for l in &lots {
            let a = lot_area(l);
            let (cx, cz) = ((a.x1 + a.x2) / 2, (a.z1 + a.z2) / 2);
            for net in [Net::Road, Net::Rail, Net::PowerLine] {
                draw(g, net, &[(cx, cz - 3), (cx, cz + 3)])?;
                g.frames(2);
                g.check_state().map_err(|e| format!("{} dragged across the lot at {cx},{cz}: {e}", net.name()))?;
            }
        }
        // The lots are all still there.
        for l in &lots {
            let here = lots_in(g, lot_area(l))?;
            g.ensure(!here.is_empty(), format!("the lot at {},{} is gone after the hovers", l.x, l.z))?;
        }
        g.check_state()
    }
);
