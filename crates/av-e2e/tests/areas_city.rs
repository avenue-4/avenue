//! City-building areas played through the UI: utilities (power and water), zoning growth,
//! disasters from the god menu, the god terraform brush.
//!
//! Each test boots its own game in a child process. Skips without game data. Steps whose UI path
//! could not be established use `g.setup()` and say so with `TODO(e2e-ui)`.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::disasters::DisasterKind;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Net, Template, e2e_test, ids, original};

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

/// Picks a catalog lot, clicks cell (x, z) with the place-lot tool, drops the tool and returns
/// the placed lot (LotInterface of the click: the lot configuration of the catalog item).
fn plop(g: &Game, it: (av_e2e::Menu, u32), x: i32, z: i32) -> Result<LotInfo, String> {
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
fn zone_box(g: &Game, it: (av_e2e::Menu, u32), a: (i32, i32), b: (i32, i32)) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::ZONE),
        format!("the tool is {:?} after picking the zone {:?}", g.current_tool(), it),
    )?;
    g.drag_cells(&[a, b])?;
    g.cancel()
}

e2e_test!(
    /// A coal plant plopped from the catalog and a power line drawn from it make the cells along
    /// the line powered; before the plant nothing is. The zone painted at the far end of the line
    /// is on powered cells after a month.
    fn coal_plant_and_power_line_power_a_zone(g) {
        let plant = original!("cSC4PowerSimulator::GetPoweredGrid", "a cell is powered when a plant's grid reaches it through its lot and the power lines");
        g.load_template(Template::FlatEmpty)?;
        g.ensure(g.city().power_plant_count()? == 0, "the empty city has no power plant")?;
        g.ensure(g.city().powered_cell_count()? == 0, format!("{plant}: cells are powered before any plant"))?;
        g.show_cells(4, 4, 36, 28)?;
        let lot = plop(g, ids::lot::COAL_POWER, 10, 10)?;
        let z = lot.z + 1;
        let (x0, x1) = (lot.x + lot.w, lot.x + lot.w + 10);
        g.pick_net(Net::PowerLine)?;
        g.ensure(g.current_tool().as_deref() == Some(ids::tool::NETWORK), format!("the tool is {:?} after picking the power line", g.current_tool()))?;
        g.drag_cells(&[(x0, z), (x1, z)])?;
        g.cancel()?;
        let line = g.power_line_cells(Area::new(x0 - 1, z - 1, x1 + 1, z + 1))?;
        g.ensure(line.len() >= 10, format!("the power line drawn from the plant ({x0},{z})..({x1},{z}) next to the lot {lot:?} has {} pieces", line.len()))?;
        let far = Area::new(x1 - 3, z + 1, x1, z + 4);
        g.ensure(g.city().zones_in(far)?.values().all(|z| *z == Zone::None), "the far block starts unzoned")?;
        zone_box(g, ids::zone::RES_LOW, (far.x1, far.z1), (far.x2, far.z2))?;
        g.ensure(g.city().zones_in(far)?.values().any(|z| *z == Zone::ResLow), "the zone tool zoned the far block residential low")?;
        g.run_months(1)?;
        g.ensure(g.city().power_plant_count()? == 1, format!("{plant}: the power simulator counts {} plants, not 1", g.city().power_plant_count()?))?;
        g.ensure(g.city().powered_cell_count()? > 0, format!("{plant}: no cell is powered a month after the plant"))?;
        g.ensure(g.city().is_cell_wired(x1, z)?, format!("{plant}: the end of the line (cell {x1},{z}) is not wired"))?;
        let mut powered = Vec::new();
        for cx in far.x1..=far.x2 {
            for cz in far.z1..=far.z2 {
                if g.city().is_cell_powered(cx, cz)? {
                    powered.push((cx, cz));
                }
            }
        }
        g.ensure(!powered.is_empty(), format!("{plant}: no cell of the zone {far:?} at the line's end is powered"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A water tower (itself powered by a plant and a line) with pipes drawn under a zone makes
    /// cells watered after a month; none is watered before.
    fn water_tower_and_pipes_water_a_zone(g) {
        let water = original!("cSC4PlumbingSimulator::GetNumWateredBuildings", "a building on a pipe grid fed by a powered water source is watered");
        g.load_template(Template::FlatEmpty)?;
        g.ensure(g.city().watered_cell_count()? == 0, format!("{water}: cells are watered before any tower"))?;
        g.show_cells(4, 4, 36, 28)?;
        let plant = plop(g, ids::lot::COAL_POWER, 10, 10)?;
        let z = plant.z + 1;
        let tower = plop(g, ids::lot::WATER_TOWER, plant.x + plant.w + 8, z)?;
        // The tower needs power (PlumbingSimulator counts only powered sources): a line from the plant to it.
        g.pick_net(Net::PowerLine)?;
        g.drag_cells(&[(plant.x + plant.w, z), (tower.x - 1, z)])?;
        g.cancel()?;
        g.pick_net(Net::Pipe)?;
        g.drag_cells(&[(tower.x, tower.z + tower.d), (tower.x, tower.z + tower.d + 8)])?;
        g.cancel()?;
        let pipes = g.net_cells_of(Net::Pipe, Area::new(tower.x - 1, tower.z, tower.x + 1, tower.z + tower.d + 9))?;
        g.ensure(pipes.len() >= 8, format!("the pipe drawn under the zone has {} pieces", pipes.len()))?;
        let block = Area::new(tower.x + 1, tower.z + tower.d + 1, tower.x + 4, tower.z + tower.d + 8);
        zone_box(g, ids::zone::RES_LOW, (block.x1, block.z1), (block.x2, block.z2))?;
        g.run_months(1)?;
        g.ensure(g.city().water_producer_count()? >= 1, format!("{water}: no water producer after the tower"))?;
        g.ensure(g.city().watered_cell_count()? > 0, format!("{water}: no cell is watered a month after the tower and the pipes"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A new residential block zoned along the existing road of the Basic city grows lots and
    /// population over three months.
    fn zoning_grows_on_the_basic_city(g) {
        let grow = original!("cSC4ZoneDeveloper::GetLotCount", "zoned cells with a road, power and water develop into lots as demand allows");
        g.basic_city()?;
        let block = Area::new(12, 41, 15, 52);
        g.show_cells(8, 36, 20, 54)?;
        let (pop0, lots0) = (g.city().population()?, g.city().lot_count()?);
        g.ensure(pop0 > 0 && lots0 > 0, format!("the Basic city has residents ({pop0}) and lots ({lots0})"))?;
        g.ensure(g.city().lots_in(block)?.is_empty(), "the new block starts without lots")?;
        // The Basic layout (templates.rs): road x=11 over z 6..40, residential x 12..15, pipe x=14 and row z=41.
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(11, 40), (11, 52)])?;
        g.cancel()?;
        g.pick_net(Net::Pipe)?;
        g.drag_cells(&[(14, 41), (14, 52)])?;
        g.cancel()?;
        zone_box(g, ids::zone::RES_LOW, (block.x1, block.z1), (block.x2, block.z2))?;
        g.ensure(g.city().zones_in(block)?.values().any(|z| *z == Zone::ResLow), "the block is zoned")?;
        g.run_months(3)?;
        let (pop1, lots1) = (g.city().population()?, g.city().lot_count()?);
        g.ensure(pop1 > pop0, format!("{grow}: population {pop0} -> {pop1}"))?;
        g.ensure(lots1 > lots0, format!("{grow}: lots {lots0} -> {lots1}"))?;
        g.ensure(!g.city().lots_in(block)?.is_empty(), format!("{grow}: no lot grew on the new block {block:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The god tab's disaster menu: the Meteor row makes the effect-disaster tool current and a map click starts the disaster.
    fn disaster_from_the_god_menu(g) {
        let invoke = original!("cSC4View3DWin::InvokeDisaster", "a disaster catalog item makes the effect-disaster tool current");
        let start = original!("cSC4ViewInputControlEffectDisaster::OnMouseUpL", "the click on the map starts the disaster (StartDisasterEffect)");
        g.load_template(Template::Basic)?;
        g.ensure(!g.city().disaster_ongoing()?, "no disaster is ongoing before")?;
        // The god column's disaster button, `0x69b9324a`, is found in whichever column the view shows: `0xc991eda8` (layout `0x69e3d347`) before the city is established, `0x0a78827a` (layout `0xaa53e3ea`) after; otherwise the god tab is used first (`UIR.MENU.disasters`).
        // Each column's bottom picture (id 1 at (0,351)-(100,451) in both layouts) lies over the god tab button. Hit-testing does not clip children to their parent, so with a column open the tab cannot be clicked there.
        let route = ["0xc991eda8/0x69b9324a", "0x0a78827a/0x69b9324a"].into_iter().find(|r| g.visible(r));
        match route {
            Some(r) => g.tap_path(r)?,
            None => {
                g.tap_path(ids::tab::GOD)?;
                g.frames(5);
                g.tap_path("0x0a78827a/0x69b9324a")?;
            }
        }
        g.frames(5);
        let id = DisasterKind::Meteor.menu_id();
        // The catalog rows are drawn: the item's own point when the catalog reports it, else
        // UIR.DISASTER_ROW (scenarios/lua/ui_routes.lua), the row the golden scripts press.
        let (x, y) = g.catalog().into_iter().find(|c| c.id == id).and_then(|c| c.point).unwrap_or((125, 452));
        g.hover(x, y)?;
        g.click_at(x, y)?;
        g.wait_until("the effect-disaster tool", 30, |g| g.current_tool().as_deref() == Some("cSC4ViewInputControlEffectDisaster"))
            .map_err(|e| format!("{invoke}: {e}"))?;
        let (w, h) = g.city().size_cells()?;
        g.show_cells(w as i32 / 2 - 4, h as i32 / 2 - 4, w as i32 / 2 + 4, h as i32 / 2 + 4)?;
        g.map_click(w as i32 / 2, h as i32 / 2, Btn::Left)?;
        let mut seen = false;
        for _ in 0..120 {
            if g.city().disaster_ongoing()? || g.city().disaster_location_count()? > 0 {
                seen = true;
                break;
            }
            g.frames(2);
        }
        g.cancel()?;
        g.ensure(seen, format!("{start}: no disaster after the click"))?;
        g.check_state()
    }
);

e2e_test!(
    /// The god tab's terraform menu: the Mountains brush dragged over a box raises its terrain.
    fn terraform_brush_raises_terrain(g) {
        let brush = original!("cSTETerrain::GetCostPerBrushApplication", "each application of the terrain brush has a cost per application (STETerrain.cpp:5152); funds never grow from terraforming");
        // Terraforming is a god-mode tool: the god column of an unestablished city (0xc991eda8,
        // layout 0x69e3d347) has it, the established city's (0x0a78827a, layout 0xaa53e3ea) does not
        // (Obliterate, Reconcile Edges, Disasters, Day and Night). A tile founded by the commands
        // keeps the first column, a stored template loads established; so a new tile, flattened.
        g.enter_new_city()?;
        let (w, h) = g.city().size_cells()?;
        let sea = g.city().terrain()?.sea_level;
        g.setup().flatten(0, 0, w as i32 - 1, h as i32 - 1, sea + 30.0)?;
        let area = Area::new(24, 24, 32, 32);
        g.show_cells(area.x1 - 2, area.z1 - 2, area.x2 + 2, area.z2 + 2)?;
        let sum = |g: &Game| -> Result<f64, String> {
            let mut s = 0f64;
            for x in area.x1..=area.x2 {
                for z in area.z1..=area.z2 {
                    s += g.altitude(x, z)? as f64;
                }
            }
            Ok(s)
        };
        let (h0, f0) = (sum(g)?, g.funds()?);
        // The terraform button is on the god tab (scenarios/lua/terrain.lua: 0x49e95d2b, mountains 0xc99231da).
        if !g.visible("0x49e95d2b") {
            g.tap_path(ids::tab::GOD)?;
        }
        g.tap_path("0x49e95d2b")?;
        g.frames(3);
        g.tap_path("0xc99231da")?;
        g.frames(5);
        // The catalog rows are drawn, so the Mountain row is pressed at its point (x 274, y 57; terrain.lua TERR.ITEM).
        let mountain = 0x6a33e1ba_u32;
        let (x, y) = g.catalog().into_iter().find(|c| c.id == mountain).and_then(|c| c.point).unwrap_or((274, 57));
        g.hover(x, y)?;
        g.click_at(x, y)?;
        g.ensure(g.current_tool().as_deref() == Some(ids::tool::TERRAIN), format!("the tool is {:?} after the Mountain row", g.current_tool()))?;
        let path: Vec<(i32, i32)> = (area.x1..=area.x2).step_by(2).flat_map(|x| [(x, area.z1 + 2), (x, area.z2 - 2)]).collect();
        g.drag_cells(&path)?;
        g.cancel()?;
        let (h1, f1) = (sum(g)?, g.funds()?);
        g.ensure(h1 > h0, format!("{brush}: the Mountain brush left the box's altitude at {h0} -> {h1}"))?;
        g.ensure(f1 <= f0, format!("{brush}: funds went up {f0} -> {f1} after terraforming"))?;
        g.note(format!("terraform: altitude sum {h0} -> {h1}, funds {f0} -> {f1}, cost per application {:?}", g.city().brush_cost(mountain)));
        g.check_state()
    }
);
