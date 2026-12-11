//! Bug hunt: the network tools a new city rarely uses, by keyboard and by menu.
//! 1. The four extra network tool keys (Control Y, Control E, Shift E, Alt E). The e2e game runs vanilla with its own empty mod folders, so these keys must stay unbound as in the original: none starts a tool, and pressed inside the network tool none switches or leaves it.
//! 2. One-Way Road, Avenue, Monorail, Elevated Rail (the LightRail network, type 8), Ground Highway and Elevated Highway (the Highway network, type 2) dragged from the menus across flat land with Home/End pressed in the tool. A monorail and an elevated rail station are plopped at the end of their lines and turned with Home/End. Then every line and station is bulldozed.
//!    What must hold: no panic and no dialog left open; each drag lays its network and costs money; the bulldozer leaves no piece of a line it is dragged over and no station; `check_state` after every step, and the city saves and reloads the same.

mod common;

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{bulldoze, click_cell, close_dialogs, find_item, hover_path, lot_area, lots_desc, lots_in};

/// The monorail station and the elevated (light) rail station (tests/catalog_plop_all_menus.rs).
const MONORAIL_STATION: u32 = 0xebfb_01d2;
const EL_RAIL_STATION: u32 = 0x4baf_ba9f;
/// The four keys community fix B0424 binds: Control Y, Control E, Shift E, Alt E.
const B0424_KEYS: [&str; 4] = ["ctrl+y", "ctrl+e", "shift+e", "alt+e"];

/// Where the lines start, and the work area of the 64x64 FlatEmpty template.
const LINE_X1: i32 = 6;
const WORK: Area = Area { x1: 2, z1: 6, x2: 61, z2: 60 };

/// Pieces of the network named `kind` in `area`.
fn pieces(g: &Game, kind: &str, area: Area) -> Result<usize, String> {
    Ok(g.net_cells(area)?.into_iter().filter(|c| c.kind == kind).count())
}

/// The cells a drag along row `z` from `x1` to `x2` lays for `net` (two rows for the wide ones).
fn row_area(net: Net, z: i32, x1: i32, x2: i32) -> Area {
    Area::new(x1, z - (net.width() - 1), x2, z)
}

/// Drags the current network tool along row `z` (dialogs closed), drops the tool, and checks that
/// pieces named `kind` appeared and that it cost money. Returns the piece count.
fn drag_row(g: &Game, kind: &str, area: Area, z: i32) -> Result<usize, String> {
    let lay = original!(
        "cSC4ViewInputControlNetworkTool::OnMouseUpL",
        "releasing a network drag builds the previewed pieces and charges their cost"
    );
    let (n0, f0) = (pieces(g, kind, area)?, g.funds()?);
    g.drag_cells_then(&[(area.x1, z), (area.x2, z)], &close_dialogs())?;
    g.cancel()?;
    g.frames(2);
    g.check_state()?;
    let (n1, f1) = (pieces(g, kind, area)?, g.funds()?);
    g.ensure(n1 > n0, format!("{lay}: {kind} along row {z} {area:?}: {n0} -> {n1} pieces"))?;
    g.ensure(f1 < f0, format!("{lay}: {kind} along row {z}: funds {f0} -> {f1}"))?;
    g.note(format!("{kind} row {z}: {n1} pieces, cost {}", f0 - f1));
    Ok(n1)
}

/// Plops `id` at (x, z) after turning it with Home, Home, End, and returns the lot placed near the
/// cell (None when the click placed nothing).
fn plop_station(g: &Game, id: u32, x: i32, z: i32) -> Result<Option<LotInfo>, String> {
    let place =
        original!("cSC4ViewInputControlPlaceLot::PlaceLot", "a placed lot has the building ConstructDefaultLot made");
    let menus = [Menu::Rail, Menu::Transit];
    let Some((menu, row)) = find_item(g, id, &menus)? else {
        return g.err(format!("station 0x{id:08x} is in none of {menus:?}"));
    };
    if !row.enabled {
        g.note(format!("station 0x{id:08x} ({}) is locked in {menu:?}", row.name));
        return Ok(None);
    }
    g.pick(menu, id)?;
    for k in ["home", "home", "end"] {
        g.key(k)?;
    }
    hover_path(g, &[(x - 4, z), (x, z - 1), (x, z)])?;
    click_cell(g, x, z)?;
    g.cancel()?;
    g.frames(2);
    g.check_state()?;
    let lot = lots_in(g, Area::new(x - 4, z - 4, x + 4, z + 4))?.into_iter().find(|l| l.config == id);
    match &lot {
        Some(l) => {
            g.ensure(l.building.is_some(), format!("{place}: station 0x{id:08x} at {},{} has no building", l.x, l.z))?
        }
        None => g.note(format!("station 0x{id:08x} placed nothing at {x},{z}")),
    }
    Ok(lot)
}

/// The FlatEmpty template with money and the work area on screen.
fn setup(g: &Game) -> Result<(), String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(50_000_000)?;
    g.show_cells(WORK.x1, WORK.z1, WORK.x2, WORK.z2)?;
    Ok(())
}

e2e_test!(
    /// Behaviour: in the vanilla game, Control Y, Control E, Shift E and Alt E start no tool, and
    /// pressed one after another inside the monorail tool they neither switch nor leave it; Escape leaves it.
    /// Why: the original's city key config binds none of these four keys (only plain `E` and `Y`, two zoning
    /// tools) and its accelerator matches the modifiers exactly, so the keys do nothing; binding them is
    /// an enhancement a mod may add, and this run enables no mod.
    fn extra_network_tool_keys_are_unbound_in_vanilla(g) {
        let keycfg = original!(
            "cRZWinKeyAccelerator::TestForAccelerator",
            "the shipped city KEYCFG binds no command to Control Y, Control E, Shift E or Alt E"
        );
        setup(g)?;
        for key in B0424_KEYS {
            g.cancel()?;
            g.frames(2);
            g.key(key)?;
            g.frames(10);
            g.check_state()?;
            let tool = g.current_tool();
            g.ensure(tool.is_none(), format!("{keycfg}: {key} with no tool made {tool:?} current"))?;
        }
        // The four keys inside the network tool, one after another, with the cursor over the land.
        g.pick_net(Net::Monorail)?;
        g.ensure(
            g.current_tool().as_deref() == Some(ids::tool::NETWORK),
            format!("the Monorail menu item left {:?} current", g.current_tool()),
        )?;
        for key in ["shift+e", "alt+e", "ctrl+e", "ctrl+y", "alt+e"] {
            g.key(key)?;
            hover_path(g, &[(20, 40), (24, 40)])?;
            g.ensure(
                g.current_tool().as_deref() == Some(ids::tool::NETWORK),
                format!("{keycfg}: {key} inside the network tool left the tool {:?}", g.current_tool()),
            )?;
        }
        g.cancel()?;
        g.frames(2);
        g.ensure(
            g.current_tool().as_deref() != Some(ids::tool::NETWORK),
            format!("Escape left the network tool current ({:?})", g.current_tool()),
        )?;
        g.check_state()?;
        g.check_invariants()?;
        g.finish()
    }
);

e2e_test!(
    /// One-Way Road, Avenue, Monorail, Elevated Rail, Ground Highway and Elevated Highway dragged
    /// from the menus (Home/End pressed in the tool), a monorail and an elevated rail station
    /// plopped at the end of their lines, three months, then every line and station bulldozed.
    fn highways_monorail_and_el_rail_dragged_plopped_and_bulldozed(g) {
        let doze = original!(
            "cSC4ViewInputControlDemolish::OnMouseUpL",
            "releasing the bulldozer over network pieces and lots demolishes them"
        );
        setup(g)?;
        // (network, row, end of the line): the station lines stop short of their station.
        let lines: [(Net, i32, i32); 6] = [
            (Net::OneWayRoad, 10, 56),
            (Net::Avenue, 17, 56),
            (Net::Monorail, 24, 44),
            (Net::LightRail, 31, 44),
            (Net::GroundHighway, 39, 56),
            (Net::Highway, 48, 56),
        ];
        // The stations first, past the end of their line, so the line can be drawn up to them.
        let mono = plop_station(g, MONORAIL_STATION, 50, 24)?;
        let el = plop_station(g, EL_RAIL_STATION, 50, 31)?;
        let mut drawn = Vec::new();
        for (net, z, x2) in lines {
            let end = match (net, &mono, &el) {
                (Net::Monorail, Some(l), _) | (Net::LightRail, _, Some(l)) => lot_area(l).x1 - 1,
                _ => x2,
            };
            g.pick_net(net)?;
            g.key("home")?;
            g.key("end")?;
            let area = row_area(net, z, LINE_X1, end);
            drag_row(g, net.name(), area, z)?;
            drawn.push((net, z, area));
        }
        g.run_months(3)?;
        g.check_state()?;

        // Every line goes with the bulldozer dragged over its cells.
        for (net, z, area) in &drawn {
            bulldoze(g, *area)?;
            g.frames(2);
            g.check_state()?;
            let left = g.net_cells_of(*net, *area)?;
            g.ensure(left.is_empty(), format!("{doze}: {} pieces left on row {z} {area:?}: {left:?}", net.name()))?;
        }
        // And the stations.
        for l in [&mono, &el].into_iter().flatten() {
            bulldoze(g, lot_area(l))?;
            g.check_state()?;
        }
        let left: Vec<LotInfo> =
            lots_in(g, WORK)?.into_iter().filter(|l| l.config == MONORAIL_STATION || l.config == EL_RAIL_STATION).collect();
        g.ensure(left.is_empty(), format!("{doze}: stations left: {:?}", lots_desc(&left)))?;
        g.check_invariants()?;
        g.finish()
    }
);
