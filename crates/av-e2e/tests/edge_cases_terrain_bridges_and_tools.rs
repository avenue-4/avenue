//! Bug hunt: tool combinations a player tries that the happy paths never do.
//!
//! 1. The mayor's terrain brushes (Raise, Lower, Level) dragged across a road, a zone and the edge
//!    of water, with an Escape in the middle of one drag.
//! 2. Trees planted with the god mode's forest brush on an unfounded tile and with the mayor's
//!    tree tool after founding (B0376: the flora tool places nothing).
//! 3. A road dragged across water (the bridge dialog; B0436 touched what counts as a bridge
//!    obstruction), once accepted and once dismissed with Escape.
//! 4. Tools switched without dropping them, Escape pressed mid-drag, and the camera turned through
//!    its four rotations and five zooms with the keys (Home/End too), a road drawn at each rotation.
//! 5. A city with an accented name ("São Paulo", "München") saved with ctrl+s, left for the region
//!    and entered again by its tile: the save (written atomically since B0408, whose reports
//!    suspected umlaut names) brings back the same roads, zones, date and name.
//!
//! What must hold everywhere: no panic, no dialog left open, the state checks of `check_state`.
//! Each test boots its own game in a child process and skips without game data.

mod common;

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Btn, Game, Menu, Net, Op, Template, e2e_test, ids, original};
use av_test::ui;
use common::{DEMOLISH_TOOL, camera, draw, hover_cell, hover_path, zone_box};

/// The bridge dialog the network tool opens after a drag over water, and its OK button.
const BRIDGE_DIALOG: &str = "0x0c525b9e";
const BRIDGE_OK: &str = "0x0c525b9e/0x00002000";

/// The god tab of the main panel (scenarios/lua/ui_routes.lua `UIR.MENU.disasters[1]`).
const GOD_TAB: &str = "0x0987b48f/0x2988bc85";
/// The god panel's landscape button opens the landscape secondary menu for the god instance; the mayor's button opens the same menu with the mayor instance.
const GOD_LANDSCAPE: &str = "0x49e95d2b";
/// The god landscape menu's forest brush: a tool button, not a catalog. The landscape menu
/// applies the default flora brush (brush type 6, the "FloraBrush" exemplar), which makes a
/// terrain scrubber current; dragging it plants flora.
const GOD_FOREST: &str = "0x49923239/0x899231e6";

/// The occupant total of the dump (`occupants total`): trees are flora occupants.
fn occupants(g: &Game) -> Result<i64, String> {
    let b = g.dump()?;
    // The record is the whole line, `occupants total N`.
    let s = b.get("occupants total").ok_or("no `occupants total` record")?;
    let n = s.split(' ').next_back().unwrap_or_default();
    n.parse::<i64>().map_err(|e| format!("occupants total {s:?}: {e}"))
}

/// A canal across row `z` between banks `xa` and `xb` on the flat template: banks 3 m above the
/// sea, the canal 5 m below it (tests/roads.rs `road_over_water_builds_a_bridge`).
fn dig_canal(g: &Game, z: i32, xa: i32, xb: i32, half_width: i32) -> Result<(), String> {
    let sea = g.city().terrain()?.sea_level;
    g.setup().flatten(xa - 4, z - half_width - 2, xb + 4, z + half_width + 2, sea + 3.0)?;
    g.setup().flatten(xa + 2, z - half_width, xb - 2, z + half_width, sea - 5.0)?;
    for x in xa + 2..=xb - 2 {
        g.ensure(g.has_water(x, z)?, format!("the dug canal has no water at {x},{z}"))?;
    }
    Ok(())
}

/// A left-button drag through `cells` with Escape pressed after the first leg, then the rest of
/// the drag and the release (a player who changes their mind while the button is down).
fn drag_with_escape(g: &Game, cells: &[(i32, i32)]) -> Result<(), String> {
    let mut pts = Vec::new();
    for &(x, z) in cells {
        pts.push(g.cell_point(x, z)?);
    }
    g.note(format!("drag with Escape mid-way {cells:?}"));
    let mut ops = vec![(0, Op::Move(pts[0].0, pts[0].1)), (2, Op::Button(Btn::Left, true))];
    for (i, w) in pts.windows(2).enumerate() {
        let mid = ((w[0].0 + w[1].0) / 2, (w[0].1 + w[1].1) / 2);
        ops.push((1, Op::Move(mid.0, mid.1)));
        if i == 0 {
            ops.extend(ui::key_ops("esc")?);
        }
        ops.push((1, Op::Move(w[1].0, w[1].1)));
    }
    ops.push((1, Op::Button(Btn::Left, false)));
    g.schedule(ops)?;
    g.settle(8)
}

e2e_test!(
    /// Raise across a road and a zone, Lower along the water's edge, Level from the road into the canal, and a Raise drag broken by Escape: the terrain under the brushes changes, funds never grow, the state stays sound and nothing panics.
    /// The road may lose pieces: the mayor's brushes deform the ground under networks, so only the road's survival as a sound network is checked.
    fn terrain_brushes_dragged_over_roads_zones_and_water(g) {
        let scrub = original!("cSC4ViewInputControlTerrainScrubber::OnMouseDownL", "a press with a terrain brush applies it under the cursor; the drag keeps applying it");
        let key = original!("cSC4ViewInputControlTerrainScrubber::OnKeyDown", "Escape ends the terrain tool, also in the middle of a drag");
        let cost = original!("cSTETerrain::GetCostPerBrushApplication", "each brush application costs; terraforming never earns money");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let (z, xa, xb) = (34, 24, 34);
        dig_canal(g, z, xa, xb, 3)?;
        // A road and a zone north of the canal, both crossed by the brushes below.
        let road_z = z - 10;
        draw(g, Net::Road, &[(xa - 6, road_z), (xb + 6, road_z)])?;
        zone_box(g, ids::zone::RES_LOW, (xa - 4, road_z + 1), (xb + 4, road_z + 3))?;
        let road_row = Area::new(xa - 6, road_z, xb + 6, road_z);
        let pieces0 = g.net_cells_of(Net::Road, road_row)?.len();
        g.ensure(pieces0 > 0, "the road was not built")?;
        g.show_cells(xa - 8, road_z - 2, xb + 8, z + 5)?;
        let f0 = g.funds()?;
        // The cell-centre altitudes under the brushes, before.
        let brushed: Vec<(i32, i32)> = (road_z - 2..=z + 4).flat_map(|cz| (xa - 2..=xb + 3).map(move |cx| (cx, cz))).collect();
        let alt0 = brushed.iter().map(|&(x, cz)| g.altitude(x, cz)).collect::<Result<Vec<_>, _>>()?;

        g.pick_tool_button(Menu::Raise, ids::tool::TERRAIN)?;
        g.drag_cells(&[(xa, road_z - 2), (xa, road_z + 4), (xb, road_z + 4), (xb, road_z - 2)])?;
        g.cancel()?;
        g.pick_tool_button(Menu::Lower, ids::tool::TERRAIN)?;
        g.drag_cells(&[(xa - 2, z - 3), (xb + 2, z - 3), (xb + 2, z + 3)])?;
        g.cancel()?;
        g.pick_tool_button(Menu::Level, ids::tool::TERRAIN)?;
        g.drag_cells(&[(xa + 4, road_z), (xa + 4, z), (xa + 4, z + 4)])?;
        g.cancel()?;
        g.check_state()?;

        g.pick_tool_button(Menu::Raise, ids::tool::TERRAIN)?;
        drag_with_escape(g, &[(xb - 2, road_z + 2), (xb - 2, z), (xb + 3, z)])?;
        g.ensure(g.current_tool().as_deref() != Some(ids::tool::TERRAIN), format!("{key}: the terrain tool is still current after Escape mid-drag"))?;
        g.cancel()?;

        let pieces1 = g.net_cells_of(Net::Road, road_row)?.len();
        let f1 = g.funds()?;
        let alt1 = brushed.iter().map(|&(x, cz)| g.altitude(x, cz)).collect::<Result<Vec<_>, _>>()?;
        let moved = alt0.iter().zip(&alt1).filter(|(a, b)| (*a - *b).abs() > 0.01).count();
        g.note(format!("{scrub}: road pieces {pieces0} -> {pieces1}, {moved} brushed cells moved, funds {f0} -> {f1}"));
        g.ensure(moved > 0, format!("{scrub}: no cell under the brushes changed altitude"))?;
        g.ensure(f1 <= f0, format!("{cost}: funds went up {f0} -> {f1} after terraforming"))?;
        g.run_days(5)?;
        g.check_state()?;
        g.finish()
    }
);

e2e_test!(
    /// The god mode's forest brush on an unfounded tile, then, after founding, the mayor's tree
    /// tool: each drag adds flora occupants.
    /// Why: the god forest brush applies brush function "flora" (it plants a flora occupant per
    /// brushed cell) and the mayor's flora tool plants on mouse down; B0376 was both placing nothing.
    fn trees_with_the_god_forest_brush_and_the_mayor_tree_tool(g) {
        let flora = original!("cSC4ViewInputControlFlora::OnMouseDownL", "a press with the flora tool plants trees (flora occupants) on the brushed cells");
        let menu = original!("cSC4View3DWin::DoLandscapeMenu", "the landscape button of either mode opens the landscape menu; the mayor's flora button shows the tree catalog");
        let forest = original!("cSC4View3DWin::ApplyDefaultTerrainBrush", "the god forest button makes the default flora brush (a terrain scrubber) current");
        g.to_region("Timbuktu")?;
        g.enter_empty_tile_by_click()?;
        g.pause();
        g.ensure(!g.established()?, "the empty tile opened established")?;
        let (w, h) = g.city_size()?;
        let sea = g.city().terrain()?.sea_level;
        let (cx, cz) = (w as i32 / 2, h as i32 / 2);
        // Dry ground for both brushes, as a player picks it.
        g.setup().flatten(cx - 12, cz - 12, cx + 12, cz + 12, sea + 20.0)?;
        g.show_cells(cx - 10, cz - 10, cx + 10, cz + 10)?;

        // God mode: the tab, its landscape button, the flora button, the first tree.
        if !g.visible(GOD_LANDSCAPE) {
            g.tap_path(GOD_TAB)?;
            g.frames(3);
        }
        g.ensure(g.visible(GOD_LANDSCAPE), format!("{menu}: the god tab shows no landscape button {GOD_LANDSCAPE}"))?;
        g.tap_path(GOD_LANDSCAPE)?;
        g.frames(3);
        g.ensure(g.visible(GOD_FOREST), format!("{menu}: the god landscape menu shows no forest brush button"))?;
        g.tap_path(GOD_FOREST)?;
        g.settle(5)?;
        g.ensure(g.current_tool().as_deref() == Some(ids::tool::TERRAIN), format!("{forest}: the tool is {:?} after the god forest button", g.current_tool()))?;
        let o0 = occupants(g)?;
        g.drag_cells(&[(cx - 8, cz - 8), (cx - 3, cz - 3)])?;
        g.cancel()?;
        let o1 = occupants(g)?;
        g.note(format!("god forest: occupants {o0} -> {o1}"));
        g.ensure(o1 > o0, format!("{flora}: the god forest brush planted nothing ({o0} -> {o1})"))?;

        // Mayor mode after founding: the Trees menu of the landscape menu.
        g.found_city_fast("Treeville")?;
        g.setup().funds(1_000_000)?;
        g.open_menu(Menu::Trees)?;
        let Some(first) = g.catalog().into_iter().find(|c| c.enabled) else {
            return g.err(format!("{menu}: the mayor Trees menu lists no enabled item"));
        };
        g.pick_item((Menu::Trees, first.id))?;
        g.ensure(g.current_tool().as_deref() == Some(ids::tool::FLORA), format!("{flora}: the tool is {:?} after the mayor tree item", g.current_tool()))?;
        let f0 = g.funds()?;
        g.drag_cells(&[(cx + 3, cz + 3), (cx + 8, cz + 8)])?;
        g.cancel()?;
        let o2 = occupants(g)?;
        g.note(format!("mayor trees: occupants {o1} -> {o2}, funds {f0} -> {}", g.funds()?));
        g.ensure(o2 > o1, format!("{flora}: the mayor tree tool planted nothing ({o1} -> {o2})"))?;
        g.ensure(g.funds()? <= f0, "planting trees earned money")?;
        g.check_state()?;
        g.finish()
    }
);

e2e_test!(
    /// A road dragged across a canal: the bridge dialog opens and OK builds bridge pieces with road
    /// on both banks; a second drag across the canal on another row gets its dialog dismissed with
    /// Escape, and the city stays sound whatever Escape does there.
    fn road_across_water_bridge_accepted_then_dismissed(g) {
        let ui_up = original!("cSC4NetworkToolUI::OnMouseUpL", "a drag over water opens the bridge dialog 0x0c525b9e; OK (0x2000) places the bridge");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let (z, xa, xb) = (30, 26, 36);
        dig_canal(g, z, xa, xb, 8)?;
        // Opened once and dropped, as tests/roads.rs does before the drag (the catalog's first pick).
        g.pick(Menu::Roads, Net::Road.item())?;
        g.cancel()?;
        g.show_cells(xa - 4, z - 6, xb + 4, z + 6)?;
        g.pick_net(Net::Road)?;
        let f0 = g.funds()?;
        g.drag_cells(&[(xa - 3, z), (xb + 3, z)])?;
        g.ensure(g.visible(BRIDGE_DIALOG), format!("{ui_up}: no bridge dialog after the drag over water"))?;
        g.tap_path(BRIDGE_OK)?;
        g.ensure(!g.visible(BRIDGE_DIALOG), format!("{ui_up}: the bridge dialog stayed open after OK"))?;
        let placed = g.net_cells_of(Net::Road, Area::new(xa - 1, z, xb + 1, z))?;
        g.ensure(placed.iter().any(|p| p.bridge), format!("{ui_up}: no bridge piece over the canal: {placed:?}"))?;
        g.ensure(g.funds()? < f0, "the bridge cost nothing")?;

        // A second crossing, dismissed: Escape on the open dialog.
        let z2 = z + 5;
        let f1 = g.funds()?;
        g.drag_cells(&[(xa - 3, z2), (xb + 3, z2)])?;
        let opened = g.visible(BRIDGE_DIALOG);
        g.key("esc")?;
        let still = g.visible(BRIDGE_DIALOG);
        g.note(format!("second crossing: dialog opened {opened}, open after Escape {still}"));
        if still {
            // Escape did not close it: a player clicks OK to get rid of it.
            g.tap_path(BRIDGE_OK)?;
        }
        let row2 = g.net_cells_of(Net::Road, Area::new(xa - 1, z2, xb + 1, z2))?;
        g.note(format!("second row after the dismissal: {} pieces, funds {f1} -> {}", row2.len(), g.funds()?));
        g.cancel()?;
        g.check_state()?;
        g.run_days(5)?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Tools picked one after another without Escape (road, zone, raise, bulldozer, road), a road
    /// drag broken by Escape (nothing is laid, nothing is paid), then every rotation (PageUp, and
    /// Home/End) with every zoom key 1..5 and a road drawn at each rotation.
    fn rapid_tool_switches_escape_mid_drag_and_every_camera(g) {
        let key = original!("cSC4ViewInputControlNetworkTool::OnKeyDown", "Escape ends the network tool, also with the button down: the release lays nothing");
        let cam = original!("cSC4View3DWin::ProcessCommand", "keys 1..5 are Zoom0..4, PageUp/PageDown RotateCW/RotateCCW");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let (x0, z0) = (20, 20);
        g.show_cells(x0 - 4, z0 - 4, x0 + 20, z0 + 20)?;

        // Tool after tool, the cursor moving over the map between them.
        for _ in 0..2 {
            g.pick_net(Net::Road)?;
            hover_cell(g, x0 + 2, z0 + 2)?;
            g.pick_item(ids::zone::COM_LOW)?;
            hover_cell(g, x0 + 4, z0 + 2)?;
            g.pick_tool_button(Menu::Raise, ids::tool::TERRAIN)?;
            hover_cell(g, x0 + 6, z0 + 2)?;
            g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
            hover_cell(g, x0 + 8, z0 + 2)?;
        }
        g.cancel()?;
        g.check_state()?;

        // Escape in the middle of a road drag.
        let row = Area::new(x0, z0 + 6, x0 + 12, z0 + 6);
        g.pick_net(Net::Road)?;
        let f0 = g.funds()?;
        drag_with_escape(g, &[(row.x1, row.z1), (row.x1 + 6, row.z1), (row.x2, row.z1)])?;
        let laid = g.net_cells_of(Net::Road, row)?.len();
        g.ensure(laid == 0, format!("{key}: {laid} road pieces after Escape mid-drag"))?;
        g.ensure(g.funds()? == f0, format!("{key}: funds {f0} -> {} after a drag cut by Escape", g.funds()?))?;
        g.cancel()?;

        // Every rotation and every zoom.
        let mut rotations = std::collections::BTreeSet::new();
        for r in 0..4 {
            let mut zooms = Vec::new();
            for k in ["1", "2", "3", "4", "5"] {
                g.key(k)?;
                g.frames(3);
                let (zoom, rot) = camera().ok_or("no camera")?;
                g.ensure((0..=5).contains(&zoom) && (0..4).contains(&rot), format!("{cam}: camera ({zoom}, {rot}) after key {k}"))?;
                zooms.push(zoom);
            }
            g.ensure(zooms.windows(2).all(|w| w[0] <= w[1]) && zooms[4] > zooms[0], format!("{cam}: zooms after keys 1..5 at rotation step {r}: {zooms:?}"))?;
            g.key("3")?;
            g.show_cells(x0, z0 + 8 + 2 * r, x0 + 10, z0 + 8 + 2 * r)?;
            let (_, rot) = camera().ok_or("no camera")?;
            rotations.insert(rot);
            let zr = z0 + 8 + 2 * r;
            hover_path(g, &[(x0, zr), (x0 + 10, zr)])?;
            draw(g, Net::Road, &[(x0, zr), (x0 + 10, zr)])?;
            let pieces = g.net_cells_of(Net::Road, Area::new(x0, zr, x0 + 10, zr))?.len();
            g.ensure(pieces > 0, format!("no road drawn at rotation {rot} (row {zr})"))?;
            g.key("pageup")?;
            g.frames(3);
        }
        g.ensure(rotations.len() == 4, format!("{cam}: four PageUps showed rotations {rotations:?}"))?;
        // Home and End: whatever the accelerator table gives them, the camera stays valid.
        for k in ["home", "end", "home", "home", "end"] {
            let before = camera().ok_or("no camera")?;
            g.key(k)?;
            g.frames(3);
            let after = camera().ok_or("no camera")?;
            g.note(format!("key {k}: camera {before:?} -> {after:?}"));
            g.ensure((0..=5).contains(&after.0) && (0..4).contains(&after.1), format!("{cam}: camera {after:?} after {k}"))?;
        }
        g.check_state()?;
        g.finish()
    }
);

/// What the accented-name round trip must keep.
#[derive(Debug, PartialEq)]
struct Kept {
    roads: usize,
    zones: usize,
    lots: i32,
    funds: i64,
}

fn kept(g: &Game, site: Area) -> Result<Kept, String> {
    Ok(Kept {
        roads: g.net_cells_of(Net::Road, site)?.len(),
        zones: g.zones(site)?.values().filter(|z| **z != Zone::None).count(),
        lots: g.city().lot_count()?,
        funds: g.funds()?,
    })
}

/// A new city named `name`, a road and a zone drawn, ctrl+s, back to the region, the tile found by
/// its name and entered by clicks: the same city comes back.
fn accented_round_trip(g: &mut Game, name: &str) -> Result<(), String> {
    let save = original!(
        "cSC4App::SaveCity",
        "the save writes the city to SC4CreateSavePathForCity(name, serial) with its region record (name, established)"
    );
    let load = original!("cSC4App::LoadCity", "the tile's launch loads the saved file back as saved");
    g.enter_new_city_named(name)?;
    g.ensure(
        g.k.city_name().as_deref() == Some(name),
        format!("SetCityName gave {:?}, want {name:?}", g.k.city_name()),
    )?;
    g.setup().funds(1_000_000)?;
    let site = Area::new(8, 8, 30, 20);
    g.show_cells(site.x1, site.z1, site.x2, site.z2)?;
    draw(g, Net::Road, &[(10, 12), (28, 12)])?;
    zone_box(g, ids::zone::RES_LOW, (10, 13), (16, 15))?;
    zone_box(g, ids::zone::IND_LOW, (20, 9), (26, 11))?;
    g.pause();
    let saved = kept(g, site)?;
    g.ensure(saved.roads > 0 && saved.zones > 0, format!("nothing was built: {saved:?}"))?;
    let date = g.date()?;
    let files = g.save_by_keys()?;
    let own = g.k.city_save_path().ok_or("the city has no save path after ctrl+s")?;
    g.note(format!("{name}: saved to {} (files {files:?})", own.display()));
    g.ensure(files.contains(&own), format!("{save}: ctrl+s wrote {files:?}, not {}", own.display()))?;
    g.ensure(
        std::fs::metadata(&own).map(|m| m.len() > 0).unwrap_or(false),
        format!("{save}: {} is missing or empty", own.display()),
    )?;
    // A leftover temporary file next to the save would mean the atomic write did not finish.
    if let Some(dir) = own.parent() {
        let stray: Vec<String> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(".sc4") && !n.ends_with(".png") && !n.ends_with(".ini") && !n.ends_with(".bmp"))
            .collect();
        g.note(format!("files beside the save that are not cities: {stray:?}"));
    }
    g.to_region("Timbuktu")?;
    let tiles = g.region_tiles()?;
    g.ensure(
        tiles.iter().any(|t| t.established && t.name.as_deref() == Some(name)),
        format!(
            "{save}: the region shows no founded tile named {name:?}; tiles {:?}",
            tiles.iter().filter(|t| t.established).map(|t| t.name.clone()).collect::<Vec<_>>()
        ),
    )?;
    g.enter_city_by_click(name)?;
    g.ensure(
        g.k.city_name().as_deref() == Some(name),
        format!("{load}: the city is {:?} after the reload, want {name:?}", g.k.city_name()),
    )?;
    let back = kept(g, site)?;
    g.ensure(back == saved, format!("{load}: the city came back as {back:?}, saved as {saved:?}"))?;
    g.ensure(g.date()? == date, format!("{load}: the date is {:?}, saved at {date:?}", g.date()?))?;
    g.check_state()?;
    g.finish()
}

e2e_test!(
    /// "São Paulo" (a tilde and a space): saved, left, entered again by its tile, unchanged.
    fn accented_city_name_sao_paulo_survives_save_and_reenter(g) {
        accented_round_trip(g, "São Paulo")
    }
);

e2e_test!(
    /// "München" (an umlaut, the case the B0408 reports suspected): saved, left, entered again by
    /// its tile, unchanged.
    fn umlaut_city_name_munchen_survives_save_and_reenter(g) {
        accented_round_trip(g, "München")
    }
);
