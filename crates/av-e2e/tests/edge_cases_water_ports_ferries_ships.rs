//! Bug hunt: a wide sea channel with bridges, ports and ferries.
//! The FlatEmpty template is brought down to 3 m above the sea and a channel 10 cells wide is cut across the whole map (east edge to west edge, so ships can reach it from outside), first deepened with the mayor's Lower brush (the UI path) then dug to a known depth (`Setup::flatten`). Then:
//! 1. a road, an avenue and a rail line dragged across the channel (the bridge dialog accepted with OK), the road at least as a bridge;
//! 2. every enabled lot of the Sea menu (seaports, ferry terminals, whatever the catalog lists: discovered with `g.catalog()`, not hard-coded) plopped on the shore, each tried at several shore cells and the four facings until the game accepts it;
//! 3. bank roads, a coal plant with a power line and a water tower with pipes connected to them;
//! 4. four months run; the channel, the ports and the water/power simulators are read back;
//! 5. every port bulldozed, then the bridges.
//!    What must hold everywhere: no panic, no dialog left open, `check_state` after every step and the city saving and reloading the same at the end. Each test boots its own game in a child process and skips without game data.

mod common;

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{
    bulldoze, click_cell, close_dialogs, draw, find_item, hover_path, is_net_item, lots_desc, lots_in, menu_items,
};

/// The bridge dialog the network tool opens after a drag over water, and its OK button (tests/roads.rs).
const BRIDGE_DIALOG: &str = "0x0c525b9e";
const BRIDGE_OK: &str = "0x0c525b9e/0x00002000";

/// The channel's water rows on the 64x64 template (inclusive) and the bank roads.
const CH_Z1: i32 = 27;
const CH_Z2: i32 = 36;
const NORTH_ROAD_Z: i32 = 20;
const SOUTH_ROAD_Z: i32 = 43;

/// The bridges: (network, column).
const BRIDGES: [(Net, i32); 3] = [(Net::Road, 10), (Net::Avenue, 18), (Net::Rail, 4)];

/// Shore cells a port is tried at: the dry row next to the water on each bank.
const SHORE_X: [i32; 4] = [30, 42, 54, 24];

/// Plops `id` (found in `menus`) with the cursor on each of `cells` in turn, turning the lot with
/// Home 0..=3 times at each, until a click places it. None when the item is locked or no cell and
/// facing fits.
fn plop_somewhere(g: &Game, id: u32, menus: &[Menu], cells: &[(i32, i32)]) -> Result<Option<LotInfo>, String> {
    let place = original!(
        "cSC4ViewInputControlPlaceLot::PlaceLot",
        "a click with the lot tool places the picked lot under the cursor, with the building ConstructDefaultLot made"
    );
    let Some((menu, row)) = find_item(g, id, menus)? else {
        g.note(format!("0x{id:08x} is in none of {menus:?}"));
        return Ok(None);
    };
    if !row.enabled {
        g.note(format!("0x{id:08x} ({}) is locked in {menu:?}", row.name));
        return Ok(None);
    }
    for &(x, z) in cells {
        let area = Area::new(x - 14, z - 14, x + 14, z + 14);
        let before = lots_in(g, area)?;
        for turns in 0..4 {
            g.pick(menu, id)?;
            for _ in 0..turns {
                g.key("home")?;
            }
            hover_path(g, &[(x - 1, z), (x, z)])?;
            click_cell(g, x, z)?;
            g.cancel()?;
            g.frames(2);
            g.check_state()?;
            if let Some(l) = lots_in(g, area)?.into_iter().find(|l| l.config == id && !before.contains(l)) {
                g.ensure(
                    l.building.is_some(),
                    format!("{place}: lot 0x{id:08x} ({}) at {},{} has no building", row.name, l.x, l.z),
                )?;
                g.note(format!("0x{id:08x} ({}) placed at {},{} after {turns} turns", row.name, l.x, l.z));
                return Ok(Some(l));
            }
        }
    }
    g.note(format!("0x{id:08x} ({}) fit none of {cells:?}", row.name));
    Ok(None)
}

/// The cells a lot covers whatever its facing (`w`/`d` are the unrotated size).
fn footprint(l: &LotInfo) -> Area {
    let m = l.w.max(l.d).max(1);
    Area::new(l.x, l.z, l.x + m - 1, l.z + m - 1)
}

/// Cuts the channel: the map to 3 m above the sea, a few Lower brush passes along the channel
/// line, then the channel dug to 10 m below the sea. Every inner channel cell must hold water.
fn cut_channel(g: &Game) -> Result<(), String> {
    let scrub = original!(
        "cSC4ViewInputControlTerrainScrubber::OnMouseDownL",
        "a press with the Lower brush lowers the terrain under the cursor; the drag keeps applying it"
    );
    let water = original!(
        "cSTETerrain::SetAltitude",
        "terrain set below the sea level with redisplay is covered by water (the water level is recomputed)"
    );
    let (w, h) = g.city_size()?;
    let (w, h) = (w as i32, h as i32);
    let sea = g.city().terrain()?.sea_level;
    g.setup().flatten(0, 0, w - 1, h - 1, sea + 3.0)?;
    let mid = (CH_Z1 + CH_Z2) / 2;
    g.show_cells(4, CH_Z1 - 4, w - 4, CH_Z2 + 4)?;
    let before = g.altitude(w / 2, mid)?;
    g.pick_tool_button(Menu::Lower, ids::tool::TERRAIN)?;
    for z in [mid - 1, mid + 1] {
        g.drag_cells(&[(6, z), (w / 2, z), (w - 6, z)])?;
    }
    g.cancel()?;
    let brushed = g.altitude(w / 2, mid)?;
    g.note(format!("Lower brush on the channel line: {before} -> {brushed} m"));
    g.ensure(
        brushed < before - 0.1,
        format!("{scrub}: two Lower passes left the channel line at {before} -> {brushed} m"),
    )?;
    g.setup().flatten(0, CH_Z1, w - 1, CH_Z2, sea - 10.0)?;
    // `Setup::flatten` writes the altitudes directly, with no brush scrub around them, so the water's neighbour connections are still the ones of the dry map. A real player digs the channel with the brush: one more Lower stroke along the channel's middle row, from the west edge to the east edge. When that stroke finishes, the water's end-of-scrub step runs, which on an established city updates neighbour connections and bodies of water over the finished channel.
    g.show_cells(0, CH_Z1 - 4, w - 1, CH_Z2 + 4)?;
    g.pick_tool_button(Menu::Lower, ids::tool::TERRAIN)?;
    g.drag_cells(&[(1, mid), (w / 2, mid), (w - 2, mid)])?;
    g.cancel()?;
    g.frames(2);
    let mut dry = Vec::new();
    for z in CH_Z1 + 1..CH_Z2 {
        for x in 1..w - 1 {
            if !g.has_water(x, z)? {
                dry.push((x, z));
            }
        }
    }
    g.ensure(
        dry.is_empty(),
        format!(
            "{water}: {} channel cells have no water, first {:?}",
            dry.len(),
            dry.iter().take(8).collect::<Vec<_>>()
        ),
    )?;
    for z in [CH_Z1 - 2, CH_Z2 + 2] {
        g.ensure(!g.has_water(w / 2, z)?, format!("the bank cell {},{z} is under water", w / 2))?;
    }
    g.check_state()
}

/// Drags `net` across the channel along column `x`, accepting the bridge dialog when it opens.
/// Returns (pieces, bridge pieces) over the water.
fn bridge(g: &Game, net: Net, x: i32) -> Result<(usize, usize), String> {
    let ui_up = original!(
        "cSC4NetworkToolUI::OnMouseUpL",
        "a drag over water opens the bridge dialog 0x0c525b9e; OK (0x2000) places the bridge"
    );
    g.pick_net(net)?;
    let f0 = g.funds()?;
    g.drag_cells(&[(x, NORTH_ROAD_Z + 1), (x, SOUTH_ROAD_Z - 1)])?;
    let opened = g.visible(BRIDGE_DIALOG);
    if opened {
        g.tap_path(BRIDGE_OK)?;
        g.ensure(!g.visible(BRIDGE_DIALOG), format!("{ui_up}: the bridge dialog stayed open after OK"))?;
    }
    g.cancel()?;
    g.frames(2);
    g.check_state()?;
    let over = Area::new(x - net.width(), CH_Z1, x + net.width(), CH_Z2);
    let got = g.net_cells_of(net, over)?;
    let bridges = got.iter().filter(|c| c.bridge).count();
    g.note(format!(
        "{} bridge at column {x}: dialog {opened}, {} pieces over the water ({bridges} bridge), cost {}",
        net.name(),
        got.len(),
        f0 - g.funds()?
    ));
    Ok((got.len(), bridges))
}

e2e_test!(
    /// A channel across the map, bridges over it, every Sea menu lot on its shore wired to power,
    /// water and roads, four months run, then everything bulldozed.
    fn channel_bridges_ports_and_ferries_four_months(g) {
        let ui_up = original!("cSC4NetworkToolUI::OnMouseUpL", "the road dragged across water is built as a bridge once the dialog is accepted");
        let doze = original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the bulldozer over a lot demolishes it");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(80_000_000)?;
        let (w, _) = g.city_size()?;
        let w = w as i32;
        cut_channel(g)?;
        let water0 = g.city().terrain()?.water_cells;

        // Bank roads, then the bridges between them.
        draw(g, Net::Road, &[(2, NORTH_ROAD_Z), (w - 3, NORTH_ROAD_Z)])?;
        draw(g, Net::Road, &[(2, SOUTH_ROAD_Z), (w - 3, SOUTH_ROAD_Z)])?;
        g.show_cells(2, NORTH_ROAD_Z - 2, 24, SOUTH_ROAD_Z + 2)?;
        let mut bridged = Vec::new();
        for (net, x) in BRIDGES {
            bridged.push((net, x, bridge(g, net, x)?));
        }
        let road = bridged.iter().find(|b| b.0 == Net::Road).map(|b| b.2).unwrap_or((0, 0));
        g.ensure(road.1 > 0, format!("{ui_up}: no road bridge piece over the channel: {bridged:?}"))?;

        // Every enabled lot of the Sea menu, on the shore.
        let sea_items = menu_items(g, Menu::Sea)?;
        g.cancel()?;
        let lots: Vec<_> = sea_items.iter().filter(|c| !is_net_item(c.id)).collect();
        g.note(format!(
            "Sea menu: {:?}",
            lots.iter().map(|c| format!("0x{:08x} {} enabled={}", c.id, c.name, c.enabled)).collect::<Vec<_>>()
        ));
        g.ensure(!lots.is_empty(), "the Sea menu lists no lot")?;
        g.show_cells(20, NORTH_ROAD_Z - 2, w - 3, SOUTH_ROAD_Z + 2)?;
        let mut placed: Vec<LotInfo> = Vec::new();
        for (i, it) in lots.iter().enumerate().filter(|(_, c)| c.enabled) {
            // A rotating start so each lot gets its own stretch of shore first.
            let mut cells = Vec::new();
            for k in 0..SHORE_X.len() {
                let x = SHORE_X[(i + k) % SHORE_X.len()];
                cells.push((x, CH_Z1 - 1));
                cells.push((x, CH_Z2 + 1));
            }
            if let Some(l) = plop_somewhere(g, it.id, &[Menu::Sea], &cells)? {
                placed.push(l);
            }
        }
        g.note(format!("ports placed: {:?}", lots_desc(&placed)));
        let enabled = lots.iter().filter(|c| c.enabled).count();
        g.ensure(enabled == 0 || !placed.is_empty(), format!("no enabled Sea lot ({enabled}) could be placed on the shore"))?;

        // Power and water for the shore.
        let coal = plop_somewhere(g, ids::lot::COAL_POWER.1, &[ids::lot::COAL_POWER.0], &[(56, 12), (48, 12), (40, 12)])?;
        let tower = plop_somewhere(g, ids::lot::WATER_TOWER.1, &[ids::lot::WATER_TOWER.0], &[(30, 14), (26, 14)])?;
        if let Some(c) = &coal {
            let fx = footprint(c).x1 - 1;
            draw(g, Net::PowerLine, &[(fx, c.z), (fx, NORTH_ROAD_Z - 1)])?;
            draw(g, Net::PowerLine, &[(fx, NORTH_ROAD_Z - 1), (24, NORTH_ROAD_Z - 1)])?;
        }
        if let Some(t) = &tower {
            draw(g, Net::Pipe, &[(t.x, t.z + 1), (t.x, NORTH_ROAD_Z + 2)])?;
            draw(g, Net::Pipe, &[(22, NORTH_ROAD_Z + 2), (w - 4, NORTH_ROAD_Z + 2)])?;
        }
        g.check_state()?;

        g.run_months(4)?;
        g.check_state()?;
        let water1 = g.city().terrain()?.water_cells;
        g.ensure(water1 * 10 >= water0 * 9, format!("the channel lost its water: {water0} -> {water1} water cells"))?;
        for l in &placed {
            let still = lots_in(g, footprint(l))?.into_iter().any(|o| o.config == l.config);
            g.ensure(still, format!("port 0x{:08x} at {},{} is gone after four months", l.config, l.x, l.z))?;
        }
        let ws = g.city().water()?;
        let ps = g.city().power()?;
        let pol = g.city().pollution()?;
        g.note(format!("water: {ws:?}"));
        g.note(format!("power: production {} demand {} plants {}", ps.monthly_production, ps.monthly_demand, ps.plant_count));
        g.note(format!("pollution: air {} water {} garbage {}", pol.average_air, pol.average_water, pol.average_garbage));
        if coal.is_some() {
            g.ensure(ps.plant_count >= 1, format!("the coal plant is not counted: {ps:?}"))?;
        }
        if let Ok(d) = g.dump()
            && let Some(o) = d.records.get("occupants total")
        {
            g.note(format!("occupants (automata included) after four months: {o}"));
        }

        // Bulldoze every port, then the bridges.
        for l in &placed {
            let a = footprint(l);
            g.show_cells(a.x1 - 2, a.z1 - 2, a.x2 + 2, a.z2 + 2)?;
            bulldoze(g, a)?;
            g.frames(2);
            g.check_state()?;
            let left = lots_in(g, a)?.into_iter().filter(|o| o.config == l.config).count();
            g.ensure(left == 0, format!("{doze}: port 0x{:08x} at {},{} survived the bulldozer", l.config, l.x, l.z))?;
        }
        g.show_cells(2, NORTH_ROAD_Z, 24, SOUTH_ROAD_Z)?;
        for (net, x) in BRIDGES {
            let over = Area::new(x - net.width(), CH_Z1, x + net.width(), CH_Z2);
            if g.net_cells_of(net, over)?.is_empty() {
                continue;
            }
            bulldoze(g, over)?;
            g.frames(2);
            let left = g.net_cells_of(net, over)?;
            g.ensure(left.is_empty(), format!("{doze}: {} {} pieces over the channel survived the bulldozer: {left:?}", left.len(), net.name()))?;
        }
        g.run_days(3)?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Bridges dragged over the channel and then the dialog dismissed with Escape, then accepted:
    /// a dismissed bridge leaves the city sound and the next one is built with its piers clear of
    /// the water (bridge pieces only over water, plain pieces on the banks).
    fn bridge_dismissed_then_accepted_over_a_wide_channel(g) {
        let ui_up = original!("cSC4NetworkToolUI::OnMouseUpL", "a drag over water opens the bridge dialog; only OK builds the bridge");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(30_000_000)?;
        cut_channel(g)?;
        let x = 30;
        g.show_cells(x - 6, NORTH_ROAD_Z - 2, x + 6, SOUTH_ROAD_Z + 2)?;
        g.pick_net(Net::Road)?;
        let f0 = g.funds()?;
        g.drag_cells(&[(x, NORTH_ROAD_Z + 1), (x, SOUTH_ROAD_Z - 1)])?;
        let opened = g.visible(BRIDGE_DIALOG);
        g.key("esc")?;
        if g.visible(BRIDGE_DIALOG) {
            g.note("Escape left the bridge dialog open; closed with the dialog closers");
            g.schedule(close_dialogs().ops())?;
            g.settle(4)?;
        }
        g.cancel()?;
        g.check_state()?;
        let over = Area::new(x, CH_Z1, x, CH_Z2);
        let dismissed = g.net_cells_of(Net::Road, over)?;
        g.note(format!("dismissed: dialog {opened}, {} pieces over the water, funds {f0} -> {}", dismissed.len(), g.funds()?));

        let (n, bridges) = bridge(g, Net::Road, x + 4)?;
        g.ensure(bridges > 0, format!("{ui_up}: the accepted bridge has no bridge piece ({n} pieces)"))?;
        let banks = g.net_cells_of(Net::Road, Area::new(x + 4, NORTH_ROAD_Z + 1, x + 4, CH_Z1 - 2))?;
        g.ensure(banks.iter().all(|c| !g.has_water(c.x, c.z).unwrap_or(true)), format!("road pieces on the north bank stand in water: {banks:?}"))?;
        g.run_days(5)?;
        g.check_invariants()
    }
);
