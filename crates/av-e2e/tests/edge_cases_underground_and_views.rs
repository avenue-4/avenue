//! Bug hunt: the underground layer and the data views.
//! A road grid with zones, two subway stations plopped beside it, a subway tube dragged between
//! them, water pipes dragged right across the tube and under the road and the zones; the
//! underground view entered and left by switching between the underground tools (Subway, Pipe,
//! each with its own underground view) and the surface ones; every data view button of the map view panel tapped; two months run;
//! then the stations bulldozed and the tube and pipes demolished from the underground view.
//! What must hold: no panic and no dialog left open; each drag lays its own network; a pipe drawn
//! across the tube, a road or a zone leaves them as they were (pipes are a separate layer);
//! the bulldozer removes the stations; `check_state` holds after every step and the city saves and reloads the same.

mod common;

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{
    DEMOLISH_TOOL, bulldoze, click_cell, close_dialogs, draw, find_item, hover_path, lot_area, lots_desc, lots_in,
    zone_box,
};

/// The subway station (scenarios/lua/catalog.lua; tests/catalog_plop_all_menus.rs).
const SUBWAY_STATION: u32 = 0x0500_0002;
/// The main panel's data view button and the map view's view buttons 0x5001..=0x5011 (the map view's message handler; the app's city input `dataview`).
const DATA_VIEW_PANEL: &str = "0x99887755";
/// The data view panel's legend window; it is hidden together with the rest of the panel (crates/av-ui/src/win_map_view.rs).
const DATA_VIEW_LEGEND: &str = "0x8a2871c3";
/// The data view's large-window corner button shrinks it: it hides the large window 0x8a2871c3 and the legend.
const DATA_VIEW_SHRINK: &str = "0x0a32cac3";
/// The data view panel's close buttons, 0xea2871d9 and 0xea2871e9, hide the panel.
const DATA_VIEW_CLOSE: [&str; 2] = ["0xea2871d9", "0xea2871e9"];
/// The data view's buttons window under the map (win_id::A in crates/av-ui/src/win_map_view.rs),
/// shown by ShowSmallWindow too: hidden only by HideWindow.
const DATA_VIEW_BUTTONS: &str = "0x8a2871b2";
const DATA_VIEW_FIRST: u32 = 0x5001;
const DATA_VIEW_LAST: u32 = 0x5011;

/// The layout on the 64x64 FlatEmpty template.
const ROAD_Z: i32 = 24;
const ROAD_X: i32 = 32;
const TUBE_Z: i32 = 30;
const SITE: Area = Area { x1: 4, z1: 14, x2: 60, z2: 44 };

/// A tap on `target` that tolerates a window a player could not click (hidden or covered): the
/// harness refuses those before any input is queued. Ok(true) when the tap went through.
fn try_tap(g: &Game, target: &str) -> Result<bool, String> {
    match g.tap_path(target) {
        Ok(()) => Ok(true),
        Err(e) if e.starts_with(&format!("tap {target}:")) => {
            g.note(format!("tap {target} refused: {}", e.lines().next().unwrap_or("")));
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// Plops `id` (found in `menus`) at (x, z) with a Home/End turn, and returns the lot it placed
/// near the cell; None when the click placed nothing (the terrain or a neighbour refused it).
fn plop_near(g: &Game, id: u32, menus: &[Menu], x: i32, z: i32) -> Result<Option<LotInfo>, String> {
    let place =
        original!("cSC4ViewInputControlPlaceLot::PlaceLot", "a placed lot has the building ConstructDefaultLot made");
    let Some((menu, row)) = find_item(g, id, menus)? else {
        return g.err(format!("0x{id:08x} is in none of {menus:?}"));
    };
    if !row.enabled {
        g.note(format!("0x{id:08x} ({}) is locked in {menu:?}", row.name));
        return Ok(None);
    }
    let box_ = Area::new(x - 4, z - 4, x + 4, z + 4);
    let before = lots_in(g, box_)?;
    g.pick(menu, id)?;
    g.key("home")?;
    g.key("end")?;
    hover_path(g, &[(x - 3, z), (x, z)])?;
    click_cell(g, x, z)?;
    g.cancel()?;
    g.frames(2);
    g.check_state()?;
    let lot = lots_in(g, box_)?.into_iter().find(|l| l.config == id && !before.contains(l));
    if let Some(l) = &lot {
        g.ensure(l.building.is_some(), format!("{place}: lot 0x{id:08x} at {},{} has no building", l.x, l.z))?;
    } else {
        g.note(format!("0x{id:08x} placed nothing at {x},{z}"));
    }
    Ok(lot)
}

/// Switches between the underground tools and the surface ones a few times: the Subway and Pipe
/// network tools show the underground view, a surface tool or Escape leaves it.
fn toggle_underground(g: &Game) -> Result<(), String> {
    for net in [Net::Subway, Net::Road, Net::Pipe, Net::Rail, Net::Subway, Net::Pipe] {
        g.pick_net(net)?;
        hover_path(g, &[(ROAD_X - 4, TUBE_Z), (ROAD_X + 4, TUBE_Z)])?;
        g.frames(3);
        g.ensure(
            g.current_tool().as_deref() == Some(ids::tool::NETWORK),
            format!("the tool is {:?} after picking {}", g.current_tool(), net.name()),
        )?;
    }
    g.cancel()?;
    g.frames(3);
    g.check_state()
}

/// The Views tab, the data view panel and every view button on screen, each tapped twice (on,
/// off), with frames drawn in between. Returns how many buttons were tapped.
fn cycle_data_views(g: &Game) -> Result<u32, String> {
    let mut tapped = 0;
    try_tap(g, ids::tab::VIEWS)?;
    g.frames(5);
    if !g.visible(DATA_VIEW_PANEL) {
        try_tap(g, ids::tab::MAYOR)?;
        g.frames(3);
    }
    if g.visible(DATA_VIEW_PANEL) {
        try_tap(g, DATA_VIEW_PANEL)?;
        g.frames(5);
    }
    for id in DATA_VIEW_FIRST..=DATA_VIEW_LAST {
        let t = format!("0x{id:08x}");
        if !g.visible(&t) {
            continue;
        }
        for _ in 0..2 {
            if try_tap(g, &t)? {
                tapped += 1;
            }
            g.frames(4);
        }
        g.check_state()?;
    }
    g.note(format!("data view buttons tapped: {tapped}"));
    // The data view panel (large window 0x8a2871c3 with the legend and map 0x4203, ~550x430 in the middle of the screen, and the buttons window 0x8a2871b2 under it) stays up until the player closes it; left open it covers the cells the next drags point at.
    // Its main panel button only shows it again; it always shows the panel, never toggles it.
    // The large window's corner button 0x0a32cac3 shrinks it, then the small window's close buttons 0xea2871d9 / 0xea2871e9 hide the whole panel.
    if g.visible(DATA_VIEW_LEGEND) {
        try_tap(g, DATA_VIEW_SHRINK)?;
        g.frames(5);
        g.ensure(
            !g.visible(DATA_VIEW_LEGEND),
            format!(
                "the data view's large window {DATA_VIEW_LEGEND} is still open after its button {DATA_VIEW_SHRINK}"
            ),
        )?;
    }
    if let Some(close) = DATA_VIEW_CLOSE.iter().find(|c| g.visible(c)) {
        try_tap(g, close)?;
        g.frames(5);
        g.ensure(
            !g.visible(DATA_VIEW_BUTTONS),
            format!("the data view panel {DATA_VIEW_BUTTONS} is still open after its close button {close}"),
        )?;
    } else {
        g.note(format!("no data view close button ({}) on screen after the shrink", DATA_VIEW_CLOSE.join(", ")));
    }
    if !g.visible(ids::tab::MAYOR) || !g.visible(&Menu::Roads.route()[1]) {
        try_tap(g, ids::tab::MAYOR)?;
        g.frames(3);
    }
    Ok(tapped)
}

e2e_test!(
    /// Two subway stations, a tube between them, pipes across the tube, the road and the zones;
    /// the underground view toggled, the data views cycled, two months run, then the stations
    /// bulldozed and the tube and pipes demolished from the underground view.
    fn subway_and_pipes_crossing_under_roads_zones_and_views(g) {
        let layer = original!(
            "cSC4NetworkManager::FindPipeConnectionOccupant",
            "pipes are a separate network layer: a pipe drawn across a subway tube, a road or a zone leaves them"
        );
        let lay = original!(
            "cSC4ViewInputControlNetworkTool::OnMouseUpL",
            "releasing a network drag builds the previewed pieces"
        );
        let doze = original!(
            "cSC4ViewInputControlDemolish::OnMouseUpL",
            "releasing the bulldozer over a lot demolishes it"
        );
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(50_000_000)?;
        g.show_cells(SITE.x1, SITE.z1, SITE.x2, SITE.z2)?;

        // The surface: a road row, a road column across it, zones on both sides.
        draw(g, Net::Road, &[(6, ROAD_Z), (58, ROAD_Z)])?;
        draw(g, Net::Road, &[(ROAD_X, 16), (ROAD_X, 42)])?;
        zone_box(g, ids::zone::RES_LOW, (8, ROAD_Z + 1), (ROAD_X - 2, ROAD_Z + 4))?;
        zone_box(g, ids::zone::COM_LOW, (ROAD_X + 2, ROAD_Z - 4), (56, ROAD_Z - 1))?;
        let road0 = g.net_cells_of(Net::Road, SITE)?.len();
        let zoned0 = g.zones(SITE)?.len();
        g.ensure(road0 > 40 && zoned0 > 0, format!("the surface: {road0} road pieces, {zoned0} zoned cells"))?;

        // Two subway stations on the tube's row south of the road, a tube between their facing
        // sides.
        let a = plop_near(g, SUBWAY_STATION, &[Menu::Transit], 10, TUBE_Z)?;
        let b = plop_near(g, SUBWAY_STATION, &[Menu::Transit], 54, TUBE_Z)?;
        let (tube_x1, tube_x2) = match (&a, &b) {
            (Some(a), Some(b)) => (lot_area(a).x2 + 1, lot_area(b).x1 - 1),
            _ => (14, 50),
        };
        let tube = Area::new(tube_x1, TUBE_Z - 1, tube_x2, TUBE_Z + 1);
        draw(g, Net::Subway, &[(tube_x1, TUBE_Z), (tube_x2, TUBE_Z)])?;
        g.check_state()?;
        let tube0 = g.net_cells_of(Net::Subway, tube)?.len();
        g.ensure(tube0 > 10, format!("{lay}: the subway drag {tube_x1}..{tube_x2} laid {tube0} pieces"))?;

        // Pipes: one column right across the tube, the road row and both zones; one row under the
        // road row's cells; one row under the zone.
        let pipe_col = ROAD_X + 6;
        // The zone baseline is read here, after the stations: a plopped lot's cells read as zone
        // 15 (Plopped), so each 1x1 station adds one zoned cell.
        let zoned_pre_pipes = g.zones(SITE)?.len();
        draw(g, Net::Pipe, &[(pipe_col, 16), (pipe_col, 40)])?;
        draw(g, Net::Pipe, &[(8, ROAD_Z), (56, ROAD_Z)])?;
        draw(g, Net::Pipe, &[(8, ROAD_Z + 2), (ROAD_X - 2, ROAD_Z + 2)])?;
        g.check_state()?;
        let pipes0 = g.net_cells_of(Net::Pipe, SITE)?.len();
        g.ensure(pipes0 > 40, format!("{lay}: the three pipe drags laid {pipes0} pieces"))?;
        let at_cross = g.net_cells_of(Net::Pipe, Area::new(pipe_col, TUBE_Z, pipe_col, TUBE_Z))?;
        g.ensure(!at_cross.is_empty(), format!("{layer}: no pipe piece where the pipe crosses the tube ({pipe_col},{TUBE_Z})"))?;
        let tube1 = g.net_cells_of(Net::Subway, tube)?.len();
        g.ensure(tube1 >= tube0, format!("{layer}: the tube went {tube0} -> {tube1} pieces under the pipes"))?;
        let road1 = g.net_cells_of(Net::Road, SITE)?.len();
        g.ensure(road1 >= road0, format!("{layer}: the road went {road0} -> {road1} pieces over the pipes"))?;
        let zoned1 = g.zones(SITE)?.len();
        g.ensure(
            zoned1 == zoned_pre_pipes,
            format!("{layer}: the zones went {zoned_pre_pipes} -> {zoned1} cells over the pipes"),
        )?;

        // The underground view in and out, the data views, two months with drawing on.
        toggle_underground(g)?;
        cycle_data_views(g)?;
        g.set_draw_while_running(true);
        g.run_months(2)?;
        g.set_draw_while_running(false);
        g.check_state()?;
        cycle_data_views(g)?;
        g.show_cells(SITE.x1, SITE.z1, SITE.x2, SITE.z2)?;

        // The stations go with the bulldozer.
        for l in [&a, &b].into_iter().flatten() {
            bulldoze(g, lot_area(l))?;
            g.check_state()?;
        }
        let left: Vec<LotInfo> = lots_in(g, SITE)?.into_iter().filter(|l| l.config == SUBWAY_STATION).collect();
        g.ensure(left.is_empty(), format!("{doze}: subway stations left: {:?}", lots_desc(&left)))?;

        // The tube and the pipes from the underground view: the Subway tool shows it, the demolish command keeps the view (its occupant filter reads the view level), the bulldozer is dragged over them.
        for (net, area) in [(Net::Subway, tube), (Net::Pipe, Area::new(pipe_col, 16, pipe_col, 40))] {
            let n0 = g.net_cells_of(net, area)?.len();
            g.pick_net(net)?;
            g.k.exec("DemolishTool");
            g.frames(3);
            if g.current_tool().as_deref() != Some(DEMOLISH_TOOL) {
                g.note(format!("DemolishTool from the {} tool gave {:?}", net.name(), g.current_tool()));
                g.cancel()?;
                continue;
            }
            g.drag_cells_then(&[(area.x1, area.z1), (area.x2, area.z2)], &close_dialogs())?;
            g.cancel()?;
            g.frames(2);
            g.check_state()?;
            let n1 = g.net_cells_of(net, area)?.len();
            g.note(format!("underground bulldozer over {} {area:?}: {n0} -> {n1} pieces", net.name()));
            g.ensure(n1 <= n0, format!("{doze}: the bulldozer added {} pieces ({n0} -> {n1})", net.name()))?;
        }
        g.check_state()?;
        g.check_invariants()?;
        g.finish()
    }
);
