//! Helpers shared by the gameplay tests (catalog_plop_all_menus, networks_crossings_and_te,
//! player_full_session). Everything goes through the real input path of `av_e2e::input`: the
//! cursor is moved onto a cell's screen point, the window manager does the hit test and the view
//! input control of the current tool reacts. Nothing here calls a game handler directly, except
//! the camera read (`camera`), which only reads.
//!
//! Lives in `tests/common/` so cargo does not build it as a test binary of its own.

#![allow(dead_code, reason = "shared helpers; each test binary uses only part of them")]

use av_e2e::input::Script;
use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Menu, Net, Op};
use av_test::ui;

/// The bulldozer's tool class; the demolish menu creates this input control.
pub const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";
/// The query tool's class (command QueryTool 0x6a935cf3, View3DWin command table).
pub const QUERY_TOOL: &str = "cSC4ViewInputControlQuery";
/// The puzzle-piece / intersection tool's class. Its mouse-move handler is the hover path for intersections.
pub const INTX_TOOL: &str = "cSC4ViewInputControlNetworkIntxTool";
/// The toll booth tool's class (ViewInputControlTollBooth).
pub const TOLL_TOOL: &str = "cSC4ViewInputControlTollBooth";

/// Every network catalog item (`Net::item`): rows of the Roads/Highways/Rail/Transit/Power/Water
/// catalogs that are drawn with the network tool, not plopped.
pub const NETS: [Net; 12] = [
    Net::Road,
    Net::OneWayRoad,
    Net::Avenue,
    Net::Street,
    Net::GroundHighway,
    Net::Highway,
    Net::Rail,
    Net::Monorail,
    Net::LightRail,
    Net::Subway,
    Net::PowerLine,
    Net::Pipe,
];

/// True when `id` is the catalog item of a network tool.
pub fn is_net_item(id: u32) -> bool {
    NETS.iter().any(|n| n.item() == id)
}

/// Script for whatever dialog a click may open (a cost confirmation, a "cannot place" notice, a
/// demolish question): a few pump turns, then the modal on top is closed. A no-op without one
/// (`Script::close_any_modal`), so it can follow any click whose dialog is not known in advance.
pub fn close_dialogs() -> Script {
    Script::new().wait(3).close_any_modal()
}

/// `(config, x, z)` of each lot, for failure messages.
pub fn lots_desc(lots: &[LotInfo]) -> Vec<(String, i32, i32)> {
    lots.iter().map(|l| (format!("0x{:08x}", l.config), l.x, l.z)).collect()
}

/// The cells a lot covers regardless of its facing: the square of its larger side, measured from its min corner (`LotInfo::w`/`d` are the unrotated size).
pub fn lot_area(l: &LotInfo) -> Area {
    let m = l.w.max(l.d).max(1);
    Area::new(l.x, l.z, l.x + m - 1, l.z + m - 1)
}

/// Moves the cursor onto cell (x, z): the current tool previews there (its OnMouseMove).
pub fn hover_cell(g: &Game, x: i32, z: i32) -> Result<(), String> {
    let (px, py) = g.cell_point(x, z)?;
    g.note(format!("hover cell {x},{z} at {px},{py}"));
    g.hover(px, py)
}

/// Hovers each cell in turn (a hand sweeping the cursor over the map).
pub fn hover_path(g: &Game, cells: &[(i32, i32)]) -> Result<(), String> {
    for &(x, z) in cells {
        hover_cell(g, x, z)?;
    }
    Ok(())
}

/// A left click on cell (x, z), then `script` for a dialog the click may open (`Game::map_click`
/// has no script; this is the same input plus it).
pub fn click_cell_then(g: &Game, x: i32, z: i32, script: &Script) -> Result<(), String> {
    let (px, py) = g.cell_point(x, z)?;
    g.note(format!("click cell {x},{z} at {px},{py} + dialog script"));
    let mut ops = vec![(0, Op::Move(px, py)), (1, Op::Move(px, py))];
    ops.extend(ui::click_ops(px, py, Btn::Left));
    ops.extend(script.ops());
    g.schedule(ops)?;
    g.settle(6)
}

/// A left click on cell (x, z) that closes any dialog it opens.
pub fn click_cell(g: &Game, x: i32, z: i32) -> Result<(), String> {
    click_cell_then(g, x, z, &close_dialogs())
}

/// Draws `net` with a press-drag-release through `cells` (dialogs closed), then drops the tool.
pub fn draw(g: &Game, net: Net, cells: &[(i32, i32)]) -> Result<(), String> {
    g.pick_net(net)?;
    g.drag_cells_then(cells, &close_dialogs())?;
    g.cancel()
}

/// Paints a zone box with the zone tool of `it` (`ids::zone::*`), then drops the tool.
pub fn zone_box(g: &Game, it: (Menu, u32), a: (i32, i32), b: (i32, i32)) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(av_e2e::ids::tool::ZONE),
        format!("the tool is {:?} after picking the zone {:?}", g.current_tool(), it),
    )?;
    g.drag_cells_then(&[a, b], &close_dialogs())?;
    g.cancel()
}

/// The bulldozer (the build bar's button) dragged over `area`, then dropped. A demolish
/// confirmation the drag may open is closed by `close_dialogs`.
pub fn bulldoze(g: &Game, area: Area) -> Result<(), String> {
    g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
    g.drag_cells_then(&[(area.x1, area.z1), (area.x2, area.z2)], &close_dialogs())?;
    g.cancel()
}

/// The lots of `area`, with a readable error.
pub fn lots_in(g: &Game, area: Area) -> Result<Vec<LotInfo>, String> {
    g.city().lots_in(area)
}

/// Opens `menu` and returns its catalog rows. A menu button toggles its catalog, so when the
/// first click closed a catalog that was already open, a second click shows it again.
pub fn menu_items(g: &Game, menu: Menu) -> Result<Vec<ui::CatalogItem>, String> {
    g.open_menu(menu)?;
    g.frames(3);
    let mut items = g.catalog();
    if items.is_empty() {
        g.open_menu(menu)?;
        g.frames(3);
        items = g.catalog();
    }
    Ok(items)
}

/// The first of `menus` whose catalog lists item `id`, with the row; None when none does (a menu
/// that cannot be opened is skipped and noted).
pub fn find_item(g: &Game, id: u32, menus: &[Menu]) -> Result<Option<(Menu, ui::CatalogItem)>, String> {
    for &m in menus {
        match menu_items(g, m) {
            Ok(items) => {
                if let Some(it) = items.into_iter().find(|c| c.id == id) {
                    return Ok(Some((m, it)));
                }
            }
            Err(e) => g.note(format!("find_item 0x{id:08x}: {m:?} did not open: {}", e.lines().next().unwrap_or(""))),
        }
    }
    Ok(None)
}

/// The camera's zoom (0..5) and rotation (0..3), read from the view utilities (`viewUtilities` zoom and rotation fields). None without a city view.
pub fn camera() -> Option<(i32, i32)> {
    let view = av_iface::prelude::ctx().try_view3d()?;
    let render = view.get_renderer()?;
    let u = render.get_view_utilities()?;
    Some((u.zoom(), u.rotation()))
}

/// The layout problems of one catalog: an id listed twice, a row without a click point, a click
/// point outside its view, two rows of one view sharing a click point (a row shift). Empty when
/// the layout is sound.
pub fn layout_problems(menu: Menu, items: &[ui::CatalogItem]) -> Vec<String> {
    let mut problems = Vec::new();
    for (i, a) in items.iter().enumerate() {
        if items[..i].iter().any(|b| b.id == a.id) {
            problems.push(format!("{menu:?}: item 0x{:08x} {} is listed twice", a.id, a.name));
        }
        let Some((x, y)) = a.point else {
            // Rows scrolled out of the view have no point; only the visible ones are checked.
            continue;
        };
        if x < 0 || y < 0 || x > 2 * a.centre.0.max(1) || y > 2 * a.centre.1.max(1) {
            problems.push(format!(
                "{menu:?}: row {} 0x{:08x} {} has its click point {x},{y} outside the view",
                a.index, a.id, a.name
            ));
        }
        if let Some(b) = items[..i].iter().find(|b| b.view == a.view && b.point == a.point) {
            problems.push(format!(
                "{menu:?}: rows 0x{:08x} {} and 0x{:08x} {} share the click point {x},{y}",
                b.id, b.name, a.id, a.name
            ));
        }
    }
    problems
}

/// Opens `menu`, checks it is non-empty and its layout is sound, then clicks the first and last
/// enabled rows and checks each click made a tool current (the row hit was a real one). Returns
/// the rows.
pub fn check_menu_rows(g: &Game, menu: Menu, problems: &mut Vec<String>) -> Vec<ui::CatalogItem> {
    let items = match menu_items(g, menu) {
        Ok(items) => items,
        Err(e) => {
            problems.push(format!("{menu:?}: the menu did not open: {e}"));
            return Vec::new();
        }
    };
    if items.is_empty() {
        problems.push(format!("{menu:?}: the catalog lists no row"));
        return items;
    }
    problems.extend(layout_problems(menu, &items));
    let enabled: Vec<&ui::CatalogItem> = items.iter().filter(|c| c.enabled).collect();
    let mut picks: Vec<&ui::CatalogItem> = Vec::new();
    if let Some(first) = enabled.first() {
        picks.push(first);
    }
    if enabled.len() > 1 {
        picks.push(enabled[enabled.len() - 1]);
    }
    for it in picks {
        let res = (|| -> Result<(), String> {
            g.pick(menu, it.id)?;
            let tool = g.current_tool();
            g.cancel()?;
            g.ensure(tool.is_some(), format!("clicking row 0x{:08x} {} made no tool current", it.id, it.name))
        })();
        if let Err(e) = res {
            problems.push(format!("{menu:?}: {e}"));
            let _ = g.cancel();
        }
    }
    items
}
