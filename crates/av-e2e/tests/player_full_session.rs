//! One player's session from the region screen to a reloaded city, all through the mouse and keyboard: an empty tile opened by clicks, founded in the establish dialog, a small town drawn (roads, R/C/I zones, a coal plant with a power line, a water tower with pipes, a bus stop, a park and a police kiosk), the clock run at each speed until the town grows, the camera zoomed and rotated with the keys, the budget, data views and query tools used, then ctrl+s, back to the region and the city entered again by its tile.
//! What must hold: no panic and no dialog left open anywhere along the way; the town grows a population; and the saved city comes back with the same population, lots, funds, roads and zones.

mod common;

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::lots::DemandKind;
use av_e2e::state::sim::SimSpeed;
use av_e2e::{Game, Menu, Net, e2e_test, ids, original};
use common::{QUERY_TOOL, camera, click_cell, draw, hover_path, zone_box};

/// The town's name (typed in the establish dialog: letters only).
const CITY: &str = "Playtown";

/// Opens an unfounded tile of the open region by a double click on it, paused.
/// The harness's `enter_empty_tile_by_click` keeps popups on from the click until a few frames after the view is up: the power simulator waits for a message that the neighbor-edge reconciliation only lets through while popup dialogs are on, and that reconciliation's tick comes a frame or two after the view. Turning popups on after `in_city`, as this test did, was too late.
fn open_empty_tile(g: &Game) -> Result<(), String> {
    g.enter_empty_tile_by_click()?;
    g.pause();
    Ok(())
}

/// A box of `n` x `n` dry cells around the middle of the city, flattened a little above sea level
/// so the roads and lots of the test do not depend on the tile's hills (the player would pick a
/// flat spot; the flattening is the precondition, not part of the play).
fn flat_site(g: &Game, n: i32) -> Result<(i32, i32), String> {
    let (w, h) = g.city_size()?;
    let (x0, z0) = (w as i32 / 2 - n / 2, h as i32 / 2 - n / 2);
    let sea = g.city().terrain()?.sea_level;
    g.setup().flatten(x0 - 2, z0 - 2, x0 + n + 2, z0 + n + 2, sea + 25.0)?;
    g.frames(2);
    Ok((x0, z0))
}

/// Picks a ploppable, clicks cell (x, z), drops the tool, and returns the lot placed in a box
/// around the cell.
fn plop(g: &Game, it: (Menu, u32), x: i32, z: i32) -> Result<av_e2e::state::lots::LotInfo, String> {
    let place = original!(
        "cSC4ViewInputControlPlaceLot::PlaceLot",
        "a click with the place-lot tool plops the picked lot; the lot has its building"
    );
    g.pick_item(it)?;
    hover_path(g, &[(x - 2, z), (x, z)])?;
    click_cell(g, x, z)?;
    g.cancel()?;
    let lots = g.city().lots_in(Area::new(x - 5, z - 5, x + 5, z + 5))?;
    match lots.into_iter().find(|l| l.config == it.1) {
        Some(l) if l.building.is_some() => Ok(l),
        Some(l) => g.err(format!("{place}: lot 0x{:08x} at {},{} has no building", it.1, l.x, l.z)),
        None => g.err(format!("{place}: no lot 0x{:08x} near {x},{z}", it.1)),
    }
}

/// Shows a panel route if it is not on screen: the Mayor tab toggles its panel, so it is clicked
/// only when the target is hidden, and a second time when the first click hid it.
fn show_mayor_target(g: &Game, target: &str) -> Result<(), String> {
    for _ in 0..2 {
        if g.visible(target) {
            return Ok(());
        }
        g.tap_path(ids::tab::MAYOR)?;
        g.frames(3);
    }
    g.ensure(g.visible(target), format!("{target} is not on screen after the Mayor tab"))
}

/// What a reload must keep.
#[derive(Debug, PartialEq)]
struct Kept {
    population: i64,
    lots: i32,
    funds: i64,
    roads: usize,
    streets: usize,
    zones: usize,
}

fn kept(g: &Game, site: Area) -> Result<Kept, String> {
    Ok(Kept {
        population: g.population()?,
        lots: g.city().lot_count()?,
        funds: g.funds()?,
        roads: g.net_cells_of(Net::Road, site)?.len(),
        streets: g.net_cells_of(Net::Street, site)?.len(),
        zones: g.zones(site)?.len(),
    })
}

e2e_test!(
    /// The whole session (see the file's doc).
    fn a_player_founds_builds_grows_saves_and_reloads_a_city(g) {
        let speed = original!("cSC4View3DWin::ProcessCommand", "the speed buttons and ctrl+1..3 set speeds 0..2 and resume; Zoom0..2 (keys 1..3), ZoomIn/ZoomOut (= and -), RotateCW/RotateCCW (PageUp/PageDown) move the camera");
        let query = original!("cSC4ViewInputControlQuery::OnMouseDownL", "a click with the query tool on a lot or a road shows its query and changes nothing");
        let save = original!("cSC4App::SaveCity", "ctrl+s writes the city with its lots, networks, zones, funds and population");
        let load = original!("cSC4App::LoadCity", "the tile's double click loads the saved file back as saved");

        // The region screen: an empty tile by clicks, founded in the establish dialog.
        g.to_region("Timbuktu")?;
        open_empty_tile(g)?;
        g.found_city_by_ui(CITY, "Mayor")?;
        // Popups on for the frames after the founding, as in a player's game (Game::enter_new_city_named does the same after its launch): the power simulator waits for a message that the neighbor-edge reconciliation only lets through while popup dialogs are on.
        g.k.exec("SetPopupModalDialogsEnabled true");
        g.frames(10);
        g.k.exec("SetPopupModalDialogsEnabled false");
        g.pause();
        // TODO(e2e-ui): the difficulty (starting funds) is chosen in the region's new-city flow,
        // which the harness has no ids for; the town below needs more than an easy start.
        g.setup().funds(2_000_000)?;
        let (x0, z0) = flat_site(g, 32)?;
        let site = Area::new(x0 - 1, z0 - 1, x0 + 32, z0 + 32);
        g.show_cells(site.x1, site.z1, site.x2, site.z2)?;
        let f_start = g.funds()?;

        // Roads: a main road and a street across it.
        let road_z = z0 + 12;
        let street_x = x0 + 16;
        draw(g, Net::Road, &[(x0 + 1, road_z), (x0 + 30, road_z)])?;
        draw(g, Net::Street, &[(street_x, z0 + 3), (street_x, z0 + 28)])?;
        g.ensure(g.net_cells_of(Net::Road, site)?.len() >= 25, "the main road was not built")?;
        // Zones on both sides of the road.
        zone_box(g, ids::zone::RES_LOW, (x0 + 1, road_z + 1), (street_x - 2, road_z + 6))?;
        zone_box(g, ids::zone::RES_LOW, (x0 + 1, road_z - 6), (street_x - 2, road_z - 1))?;
        zone_box(g, ids::zone::COM_LOW, (street_x + 2, road_z + 1), (x0 + 29, road_z + 4))?;
        zone_box(g, ids::zone::IND_MEDIUM, (street_x + 2, road_z - 6), (x0 + 29, road_z - 1))?;
        let zones = g.zones(site)?;
        for want in [Zone::ResLow, Zone::ComLow, Zone::IndMedium] {
            g.ensure(zones.values().any(|z| *z == want), format!("no {want:?} cell after zoning"))?;
        }
        // Power: a coal plant past the industry and a power line from it into the zone.
        let plant = plop(g, ids::lot::COAL_POWER, x0 + 26, z0 + 1)?;
        draw(g, Net::PowerLine, &[(plant.x - 1, plant.z), (plant.x - 1, road_z - 5)])?;
        // Water: a tower beside the residential zone and pipes under the zones.
        let tower = plop(g, ids::lot::WATER_TOWER, x0 + 1, road_z + 8)?;
        draw(g, Net::Pipe, &[(tower.x, tower.z - 1), (tower.x, road_z - 5)])?;
        draw(g, Net::Pipe, &[(tower.x, road_z + 3), (x0 + 29, road_z + 3)])?;
        draw(g, Net::Pipe, &[(tower.x, road_z - 3), (x0 + 29, road_z - 3)])?;
        // Services: a bus stop at the corner, a playground and a police kiosk beside the street.
        plop(g, (Menu::Transit, 0x0500_0001), street_x + 1, road_z + 1)?;
        plop(g, ids::lot::PLAYGROUND, street_x - 1, road_z + 8)?;
        plop(g, ids::lot::POLICE_KIOSK, street_x + 1, road_z - 1)?;
        g.check_state()?;
        let f_built = g.funds()?;
        g.ensure(f_built < f_start, format!("building the town cost nothing: {f_start} -> {f_built}"))?;

        // The clock at each speed: the buttons, then the speed keys (ctrl+1..3; plain 1..5 are
        // the zoom keys in the original's accelerator table).
        for (id, want) in [(ids::speed::SLOW, SimSpeed::Slow), (ids::speed::MEDIUM, SimSpeed::Medium)] {
            g.tap(id)?;
            g.ensure(g.speed() == Some(want), format!("{speed}: the button set {:?}, want {want:?}", g.speed()))?;
            g.frames(30);
            g.pause();
        }
        for (key, want) in [("ctrl+1", SimSpeed::Slow), ("ctrl+2", SimSpeed::Medium), ("ctrl+3", SimSpeed::Fast)] {
            g.key(key)?;
            g.ensure(!g.paused(), format!("{speed}: {key} left the city paused"))?;
            g.ensure(g.speed() == Some(want), format!("{speed}: {key} set {:?}, want {want:?}", g.speed()))?;
            g.frames(30);
            // TODO(e2e-ui): the pause keys are vkey 0x03 and ctrl+` (0xc0); sc4test's key names
            // have neither, so the pause is the command (tests/speed_keys.rs).
            g.pause();
        }
        // Months at the fastest speed until the town has people (a year at most).
        let res_cell = (x0 + 3, road_z + 1);
        let mut months = 0;
        while g.population()? == 0 && months < 12 {
            g.run_months(1)?;
            months += 1;
        }
        let pop = g.population()?;
        if pop == 0 {
            // What a player would look at: the lots that grew, the power that reached the zones
            // and the residential demand.
            let lots = g.city().lots_in(site)?;
            let desc: Vec<String> = lots
                .iter()
                .map(|l| format!("{:?}@{},{} b={} p={}", l.zone, l.x, l.z, l.building.is_some(), l.has_power))
                .collect();
            let powered = g.city().powered_cell_count()?;
            let res: Vec<f32> = [DemandKind::ResLow, DemandKind::ResMedium, DemandKind::ResHigh]
                .into_iter()
                .map(|k| g.city().demand(k))
                .collect::<Result<_, _>>()?;
            return g.err(format!(
                "no population after {months} months; powered cells {powered}, residential demand {res:?}, lots {desc:?}"
            ));
        }
        let grown = g.city().lots_in(site)?.into_iter().filter(|l| l.zone == Zone::ResLow && l.building.is_some()).count();
        g.ensure(grown > 0, "no residential building grew on the zones")?;
        let powered = g.city().lots_in(site)?.into_iter().filter(|l| l.zone == Zone::ResLow && l.has_power).count();
        g.ensure(powered > 0, "no residential lot has power from the coal plant's line")?;
        g.note(format!("population {pop} after {months} months, {grown} residential buildings"));
        g.check_state()?;

        // The camera: zoom keys 1..3 (Zoom0..2), = and - (ZoomIn/ZoomOut), PageUp/PageDown
        // (RotateCW/RotateCCW).
        let mut zooms = Vec::new();
        for k in ["1", "2", "3"] {
            g.key(k)?;
            g.frames(3);
            zooms.push(camera().ok_or("no camera")?.0);
        }
        g.ensure(zooms[0] < zooms[1] && zooms[1] < zooms[2], format!("{speed}: zoom after keys 1, 2, 3: {zooms:?}"))?;
        g.key("equal")?;
        g.frames(3);
        let zin = camera().ok_or("no camera")?.0;
        g.ensure(zin > zooms[2], format!("{speed}: '=' left the zoom at {zin} (was {})", zooms[2]))?;
        g.key("minus")?;
        g.frames(3);
        let zout = camera().ok_or("no camera")?.0;
        g.ensure(zout == zooms[2], format!("{speed}: '-' gave zoom {zout}, want {}", zooms[2]))?;
        let r0 = camera().ok_or("no camera")?.1;
        g.key("pageup")?;
        g.frames(3);
        let r1 = camera().ok_or("no camera")?.1;
        g.ensure(r1 != r0 && (0..4).contains(&r1), format!("{speed}: PageUp left the rotation {r0} -> {r1}"))?;
        g.key("pagedown")?;
        g.frames(3);
        let r2 = camera().ok_or("no camera")?.1;
        g.ensure(r2 == r0, format!("{speed}: PageDown gave rotation {r2}, want {r0}"))?;
        g.show_cells(site.x1, site.z1, site.x2, site.z2)?;

        // The budget sheet: the info panel's button, then the expanded sheet, then closed.
        show_mayor_target(g, ids::budget::BUTTON)?;
        g.tap_path(ids::budget::BUTTON)?;
        g.ensure(g.visible(ids::budget::EXPAND), "the budget button did not show the small sheet")?;
        g.tap_path(ids::budget::EXPAND)?;
        g.ensure(g.visible(ids::budget::TAXES), "the expanded budget sheet shows no taxes page button")?;
        for close in ["0x4a5bb1b5", "0x6a5bb0fb"] {
            if g.visible(close) {
                g.tap_path(close)?;
                break;
            }
        }
        // The data views tab and back to the Mayor tab.
        // TODO(e2e-ui): no ids yet for the data view buttons, the advisors and the graphs
        // windows; the tab itself is clicked so its panel builds and draws.
        let rows0 = g.windows().len();
        g.tap_path(ids::tab::VIEWS)?;
        g.frames(5);
        g.note(format!("data views tab: {} -> {} windows", rows0, g.windows().len()));
        g.tap_path(ids::tab::MAYOR)?;
        g.frames(5);

        // The query tool on a grown lot and on the road. TODO(e2e-ui): its key is '/' (vkey 0xbf)
        // and the route query's alt+/ (0x400bf); sc4test has no key name for '/', so the commands
        // QueryTool 0x6a935cf3 and TrafficQueryTool 0x6a935cf4 are run.
        let lot = g.city().lots_in(site)?.into_iter().find(|l| l.zone == Zone::ResLow && l.building.is_some());
        let lot_cell = lot.map(|l| (l.x, l.z)).unwrap_or(res_cell);
        let before = kept(g, site)?;
        g.k.exec("QueryTool");
        g.frames(3);
        g.ensure(g.current_tool().as_deref() == Some(QUERY_TOOL), format!("{query}: the tool is {:?}", g.current_tool()))?;
        hover_path(g, &[lot_cell, (x0 + 8, road_z)])?;
        click_cell(g, lot_cell.0, lot_cell.1)?;
        g.cancel()?;
        g.k.exec("QueryTool");
        g.frames(3);
        click_cell(g, x0 + 8, road_z)?;
        g.cancel()?;
        g.k.exec("TrafficQueryTool");
        g.frames(3);
        hover_path(g, &[(x0 + 6, road_z), (x0 + 8, road_z)])?;
        click_cell(g, x0 + 8, road_z)?;
        g.cancel()?;
        g.pause();
        let after = kept(g, site)?;
        g.ensure(after == before, format!("{query}: querying changed the city: {before:?} -> {after:?}"))?;
        g.check_state()?;

        // Save with ctrl+s, leave to the region, enter the city again by its tile.
        g.pause();
        let saved = kept(g, site)?;
        let date = g.date()?;
        let files = g.save_by_keys()?;
        let own = g.k.city_save_path().ok_or("the city has no save path after ctrl+s")?;
        g.ensure(files.contains(&own), format!("{save}: ctrl+s wrote {files:?}, not {}", own.display()))?;
        // `to_region` quits the city and reloads the region through another one, so the region
        // lists the saved tile (B0458, a harness cause; tests/region_exit_reenter.rs).
        g.to_region("Timbuktu")?;
        g.ensure(g.on_region_screen(), "no region screen after leaving the city")?;
        g.enter_city_by_click(CITY)?;
        g.ensure(g.k.city_name().as_deref() == Some(CITY), format!("{load}: the city is {:?}", g.k.city_name()))?;
        let back = kept(g, site)?;
        g.ensure(back == saved, format!("{load}: the city came back as {back:?}, saved as {saved:?}"))?;
        g.ensure(g.date()? == date, format!("{load}: the date is {:?}, saved at {date:?}", g.date()?))?;
        g.check_state()?;
        g.finish()
    }
);
