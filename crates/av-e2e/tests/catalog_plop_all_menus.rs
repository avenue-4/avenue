//! Every ploppable row of every build menu, played the way a player plops it: the catalog row is clicked, the lot is rotated with Home/End, the cursor sweeps over the land, a click plops it, and the bulldozer clears it again. The transit-enabled lots (bus stop, stations, parking, toll booth) are also plopped beside and on a road.
//! What must hold for each row: the game does not panic. Placement reads `GetBuilding` right after `ConstructDefaultLot` without a null test, so a bus stop without a building panics with `GetBuilding null`. A placed lot has its building, costs money, and the bulldozer removes it. A lot the terrain refuses (a seaport on dry land, an airport that does not fit) is a clean rejection, not a failure.
//! Each test sweeps a group of menus in one booted game (the FlatEmpty template) and reports every problem of the group at the end, so one bad row does not hide the others.

mod common;

use av_e2e::read::Area;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{
    bulldoze, check_menu_rows, click_cell, draw, find_item, hover_path, is_net_item, lot_area, lots_desc, lots_in,
    menu_items,
};

/// Where the sweep plops: the middle of the lower part of the 64x64 template, far from the road
/// row of the transit test.
const AT: (i32, i32) = (32, 44);
/// The cells searched for the lot a click placed (and cleared after it).
const WORK: Area = Area { x1: 1, z1: 27, x2: 62, z2: 62 };

/// What one row did (printed into the trail).
#[derive(Debug)]
#[allow(dead_code, reason = "the row name is kept for the Debug output of failures")]
enum Outcome {
    /// A lot was placed.
    Placed,
    /// The click placed nothing (terrain or condition refused).
    Rejected,
    /// The row does not plop a lot (a zone or network row of a lot menu).
    NotALot(Option<String>),
}

/// The group's sweep state: rows seen and problems found.
#[derive(Default)]
struct Sweep {
    seen: Vec<(Menu, u32, String, bool)>,
    problems: Vec<String>,
    placed: u32,
    rejected: u32,
}

/// Picks row `id` of `menu`, rotates it (Home rotates clockwise, End counter-clockwise), sweeps the cursor over the land around `at`, clicks `at`, and checks the result. The lots placed are bulldozed through the UI.
fn plop_row(g: &Game, menu: Menu, id: u32, name: &str, at: (i32, i32), work: Area, s: &mut Sweep) -> Outcome {
    let res = (|| -> Result<Outcome, String> {
        let place = original!(
            "cSC4ViewInputControlPlaceLot::PlaceLot",
            "a placed lot has the building ConstructDefaultLot made; PlaceLot reads it by GetBuilding at once"
        );
        let cost = original!(
            "cSC4ViewInputControlPlaceLot::PlaceLot",
            "placing a ploppable charges its plop cost to the budget"
        );
        let doze =
            original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the bulldozer over a lot demolishes it");
        let before = lots_in(g, work)?;
        if !before.is_empty() {
            g.clear_area(work)?;
            g.frames(2);
        }
        let f0 = g.funds()?;
        g.pick(menu, id)?;
        let tool = g.current_tool();
        if matches!(tool.as_deref(), Some(ids::tool::ZONE) | Some(ids::tool::NETWORK) | None) {
            g.cancel()?;
            return Ok(Outcome::NotALot(tool));
        }
        g.key("home")?;
        g.key("home")?;
        g.key("end")?;
        let (x, z) = at;
        hover_path(g, &[(x - 6, z - 4), (x + 4, z + 3), (x - 1, z), (x, z)])?;
        click_cell(g, x, z)?;
        g.cancel()?;
        g.frames(2);
        g.check_state()?;
        let lots = lots_in(g, work)?;
        if lots.is_empty() {
            return Ok(Outcome::Rejected);
        }
        for l in &lots {
            if l.building.is_none() {
                s.problems.push(format!(
                    "{menu:?} 0x{id:08x} {name}: {place}: the placed lot 0x{:08x} at {},{} has no building",
                    l.config, l.x, l.z
                ));
            }
        }
        // Rewards may be free; every other ploppable has a plop cost.
        let f1 = g.funds()?;
        if menu != Menu::Rewards && f1 >= f0 {
            s.problems.push(format!("{menu:?} 0x{id:08x} {name}: {cost}: funds {f0} -> {f1} after the plop"));
        }
        // A big lot (an airport) reaches past the work area's view and `lot_area` squares its
        // footprint, so the drag is kept on the map and the camera centred on it first; the work
        // area's view comes back after.
        let (w, h) = g.city_size()?;
        for l in &lots {
            let a = lot_area(l);
            let a = Area::new(a.x1.max(0), a.z1.max(0), a.x2.min(w as i32 - 1), a.z2.min(h as i32 - 1));
            g.show_cells(a.x1, a.z1, a.x2, a.z2)?;
            bulldoze(g, a)?;
        }
        g.show_cells(work.x1, 14, work.x2, work.z2)?;
        g.frames(2);
        let left = lots_in(g, work)?;
        if !left.is_empty() {
            // A landmark or reward may ask before it goes (the dialog is closed with its first
            // button); anything else must be gone.
            if !matches!(menu, Menu::Landmarks | Menu::Rewards) {
                s.problems.push(format!(
                    "{menu:?} 0x{id:08x} {name}: {doze}: lots left after the bulldozer: {:?}",
                    lots_desc(&left)
                ));
            }
            g.clear_area(work)?;
            g.frames(2);
        }
        g.check_state()?;
        Ok(Outcome::Placed)
    })();
    match res {
        Ok(o) => {
            match o {
                Outcome::Placed => s.placed += 1,
                Outcome::Rejected => s.rejected += 1,
                Outcome::NotALot(_) => {}
            }
            g.note(format!("{menu:?} 0x{id:08x} {name}: {o:?}"));
            o
        }
        Err(e) => {
            s.problems.push(format!("{menu:?} 0x{id:08x} {name}: {e}"));
            // Back to a clean state for the next row: no tool, nothing left in the work area.
            let _ = g.cancel();
            let _ = g.cancel();
            let _ = g.clear_area(work);
            Outcome::Rejected
        }
    }
}

/// Sweeps every enabled lot row of `menus`. A menu in `optional` may be closed to a new city (no
/// row yet, a locked button): a failure to open it is noted, not a problem.
fn sweep(g: &Game, menus: &[Menu], optional: &[Menu]) -> Result<Sweep, String> {
    let mut s = Sweep::default();
    for &menu in menus {
        let items = match menu_items(g, menu) {
            Ok(items) => items,
            Err(e) if optional.contains(&menu) => {
                g.note(format!("{menu:?}: not open to this city: {}", e.lines().next().unwrap_or("")));
                continue;
            }
            Err(e) => {
                s.problems.push(format!("{menu:?}: the menu did not open: {e}"));
                continue;
            }
        };
        if items.is_empty() && !optional.contains(&menu) {
            s.problems.push(format!("{menu:?}: the catalog lists no row"));
        }
        let rows: Vec<_> = items.into_iter().filter(|c| !is_net_item(c.id)).collect();
        for it in &rows {
            s.seen.push((menu, it.id, it.name.clone(), it.enabled));
        }
        for it in rows.into_iter().filter(|c| c.enabled) {
            plop_row(g, menu, it.id, &it.name, AT, WORK, &mut s);
        }
    }
    Ok(s)
}

/// Fails when a row of `required` was not in any catalog of the sweep; a required row that is
/// locked for a new city (disabled) is only noted.
fn check_required(g: &Game, s: &mut Sweep, required: &[(&str, u32)]) {
    for (name, id) in required {
        match s.seen.iter().find(|r| r.1 == *id) {
            None => s.problems.push(format!(
                "{name} (0x{id:08x}) is in no swept catalog; rows seen: {:?}",
                s.seen.iter().map(|r| format!("{:?} 0x{:08x} {}", r.0, r.1, r.2)).collect::<Vec<_>>()
            )),
            Some(r) if !r.3 => g.note(format!("{name} (0x{id:08x}) is locked in {:?}", r.0)),
            Some(_) => {}
        }
    }
}

/// Boots the FlatEmpty template with funds for every row and the work area on screen.
fn setup(g: &Game) -> Result<(), String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(50_000_000)?;
    g.show_cells(WORK.x1, 14, WORK.x2, WORK.z2)?;
    Ok(())
}

/// The end of a sweep: every problem, or a summary line.
fn report(g: &Game, what: &str, s: &Sweep) -> Result<(), String> {
    g.note(format!(
        "{what}: {} rows seen, {} placed, {} rejected, {} problems",
        s.seen.len(),
        s.placed,
        s.rejected,
        s.problems.len()
    ));
    g.ensure(s.problems.is_empty(), format!("{what}: {} problems:\n{}", s.problems.len(), s.problems.join("\n")))?;
    g.check_state()
}

e2e_test!(
    /// Police, Fire, Health, Education and Parks: every enabled row plops on flat land and is bulldozed. The menus open from the civic button of the build bar.
    fn civic_menus_plop_and_bulldoze_every_row(g) {
        setup(g)?;
        let mut s = sweep(g, &[Menu::Police, Menu::Fire, Menu::Health, Menu::Education, Menu::Parks], &[])?;
        check_required(
            g,
            &mut s,
            &[
                ("police kiosk", ids::lot::POLICE_KIOSK.1),
                ("small fire station", 0xa9dd_1e4c),
                ("clinic", 0x2a27_35a0),
                ("elementary school", 0x89dd_094e),
                ("small library", 0x0a27_2f52),
                ("museum", 0xaa28_49ce),
                ("playground", ids::lot::PLAYGROUND.1),
                ("plaza", 0x4a63_5ad2),
            ],
        );
        g.ensure(s.placed > 0, "no civic row placed a lot")?;
        report(g, "civic menus", &s)
    }
);

e2e_test!(
    /// Power, Water and Garbage: every enabled lot row plops and is bulldozed (the landfill row is
    /// a zone and only checked to pick).
    fn utility_menus_plop_and_bulldoze_every_row(g) {
        setup(g)?;
        let mut s = sweep(g, &[Menu::Power, Menu::Water, Menu::Garbage], &[])?;
        check_required(
            g,
            &mut s,
            &[
                ("coal power plant", ids::lot::COAL_POWER.1),
                ("wind power plant", ids::lot::WIND_POWER.1),
                ("water tower", ids::lot::WATER_TOWER.1),
                ("water pump", 0x0300_0002),
            ],
        );
        g.ensure(s.placed > 0, "no utility row placed a lot")?;
        report(g, "utility menus", &s)
    }
);

e2e_test!(
    /// Transit, Rail, Air and Sea on free land (no road): stations plop or are refused cleanly; the
    /// airports and seaports may be locked (listed but disabled) or need water, but the Air and Sea
    /// menus must open and list real lots. The network rows are left to
    /// tests/networks_crossings_and_te.rs.
    fn transport_menus_plop_and_bulldoze_every_row(g) {
        setup(g)?;
        let mut s = sweep(g, &[Menu::Transit, Menu::Rail, Menu::Air, Menu::Sea], &[])?;
        check_required(
            g,
            &mut s,
            &[
                ("bus stop", 0x0500_0001),
                ("subway station", 0x0500_0002),
                ("passenger rail station", 0x6a8a_358f),
                ("freight rail station", 0x6a38_55d4),
                ("airport landing strip", 0xca24_36c0),
                ("municipal airport", 0x6a51_26d0),
            ],
        );
        require_sea_lot(&mut s);
        report(g, "transport menus", &s)
    }
);

/// The Sea menu must list at least one lot row (a seaport or ferry terminal), enabled or locked.
fn require_sea_lot(s: &mut Sweep) {
    if !s.seen.iter().any(|r| r.0 == Menu::Sea) {
        s.problems.push("Sea: the catalog lists no seaport or ferry lot row".to_string());
    }
}

/// Every transport, network and service menu opens, lists rows, has no duplicate item and a sound
/// row layout, and the first and last enabled rows click through to a tool.
///
/// With `SC4TEST_GPU=1`, the Roads, Highways, Air and Sea menus are also captured as
/// `<shot_prefix>menu_<name>.png` for visual inspection.
fn sweep_menu_layouts(g: &Game, menus: &[Menu], what: &str, shot_prefix: &str) -> Result<(), String> {
    setup(g)?;
    let mut problems = Vec::new();
    for &menu in menus {
        let items = check_menu_rows(g, menu, &mut problems);
        g.note(format!("{menu:?}: {} rows", items.len()));
        let shot_name = match menu {
            Menu::Roads => Some("roads"),
            Menu::Highways => Some("highways"),
            Menu::Air => Some("air"),
            Menu::Sea => Some("sea"),
            _ => None,
        };
        if let Some(name) = shot_name {
            // The row clicks above may have closed the menu: open it again for the capture.
            if g.open_menu(menu).is_ok() {
                g.frames(3);
                let _ = g.shot(format!("{shot_prefix}menu_{name}.png"));
            }
        }
        if matches!(menu, Menu::Air | Menu::Sea) && !items.iter().any(|c| !is_net_item(c.id)) {
            problems.push(format!("{menu:?}: only network rows listed, no airport/seaport lot"));
        }
        if menu == Menu::Air && !items.iter().any(|c| c.id == 0xca24_36c0 || c.id == 0x6a51_26d0) {
            problems.push("Air: neither the landing strip nor the municipal airport is listed".to_string());
        }
    }
    g.ensure(problems.is_empty(), format!("{what}: {} problems:\n{}", problems.len(), problems.join("\n")))?;
    g.check_state()
}

const LAYOUT_MENUS: [Menu; 14] = [
    Menu::Roads,
    Menu::Highways,
    Menu::Rail,
    Menu::Transit,
    Menu::Air,
    Menu::Sea,
    Menu::Police,
    Menu::Fire,
    Menu::Health,
    Menu::Education,
    Menu::Parks,
    Menu::Power,
    Menu::Water,
    Menu::Garbage,
];

e2e_test!(
    /// Every transport, civic and utility menu opens, is non-empty, lists each item once, gives every visible row its own click point inside the view, and a click on the first and last enabled rows selects a tool. Why: a row-shift or an empty Air/Sea catalog hid behind the optional-menu skip.
    fn transport_civic_utility_menus_open_with_sound_rows(g) {
        sweep_menu_layouts(g, &LAYOUT_MENUS, "menu layouts", "")
    }
);

e2e_test!(
    /// Landmarks and Rewards: whatever a new city may plop (rewards are usually locked).
    fn landmark_and_reward_menus_plop_and_bulldoze(g) {
        setup(g)?;
        let s = sweep(g, &[Menu::Landmarks, Menu::Rewards], &[Menu::Landmarks, Menu::Rewards])?;
        report(g, "landmark and reward menus", &s)
    }
);

/// The road row of the transit test and the cells beside it.
const ROAD_Z: i32 = 20;
const ROAD: [(i32, i32); 2] = [(4, ROAD_Z), (60, ROAD_Z)];
const ROADSIDE: Area = Area { x1: 1, z1: ROAD_Z - 6, x2: 62, z2: ROAD_Z + 6 };

e2e_test!(
    /// The transit-enabled lots beside a road (both sides) and on it: bus stop, subway station, light rail and monorail stations, passenger and freight rail stations, the parking lot and the road toll booth. Each is plopped, hovered and clicked at the road, checked for its building, then bulldozed and the road redrawn. Why: the bus stop beside a road previously panicked with `GetBuilding null` during placement. A toll booth is placed by its own tool directly on the road.
    fn transit_lots_beside_and_on_a_road(g) {
        let place = original!(
            "cSC4ViewInputControlPlaceLot::PlaceLot",
            "a lot placed beside or over a road has the building ConstructDefaultLot made"
        );
        setup(g)?;
        g.show_cells(ROADSIDE.x1, ROADSIDE.z1, ROADSIDE.x2, ROADSIDE.z2)?;
        draw(g, Net::Road, &ROAD)?;
        let road0 = g.net_cells_of(Net::Road, ROADSIDE)?.len();
        g.ensure(road0 >= 50, format!("the road row has {road0} pieces"))?;
        let te: [(&str, u32); 8] = [
            ("bus stop", 0x0500_0001),
            ("subway station", 0x0500_0002),
            ("light rail station", 0x4baf_ba9f),
            ("monorail station", 0xebfb_01d2),
            ("passenger rail station", 0x6a8a_358f),
            ("freight rail station", 0x6a38_55d4),
            ("parking lot", 0xec0c_4bd1),
            ("road toll booth", 0xebf9_a440),
        ];
        let menus = [Menu::Transit, Menu::Rail, Menu::Roads, Menu::Highways];
        let mut s = Sweep::default();
        for (i, (name, id)) in te.iter().enumerate() {
            let x = 8 + 6 * i32::try_from(i).expect("eight lots");
            let Some((menu, row)) = find_item(g, *id, &menus)? else {
                s.problems.push(format!("{name} (0x{id:08x}) is in none of {menus:?}"));
                continue;
            };
            if !row.enabled {
                g.note(format!("{name} is locked in {menu:?}"));
                continue;
            }
            // Beside the road (north, then south) and on it; each placed lot is checked and
            // cleared before the next click, and the road redrawn.
            for (side, z) in [("north", ROAD_Z - 1), ("south", ROAD_Z + 1), ("on the road", ROAD_Z)] {
                let what = format!("{name} {side}");
                let res = (|| -> Result<(), String> {
                    g.pick(menu, *id)?;
                    g.key("end")?;
                    hover_path(g, &[(x - 3, ROAD_Z), (x, ROAD_Z), (x, z)])?;
                    click_cell(g, x, z)?;
                    g.cancel()?;
                    g.frames(2);
                    g.check_state()?;
                    let lots = lots_in(g, ROADSIDE)?;
                    for l in &lots {
                        if l.building.is_none() {
                            s.problems.push(format!("{what}: {place}: lot 0x{:08x} at {},{} has no building", l.config, l.x, l.z));
                        }
                    }
                    if lots.is_empty() {
                        s.rejected += 1;
                    } else {
                        s.placed += 1;
                        for l in &lots {
                            bulldoze(g, lot_area(l))?;
                        }
                        let left = lots_in(g, ROADSIDE)?;
                        if !left.is_empty() {
                            s.problems.push(format!("{what}: lots left after the bulldozer: {:?}", lots_desc(&left)));
                            g.clear_area(Area::new(ROADSIDE.x1, ROAD_Z - 6, ROADSIDE.x2, ROAD_Z - 1))?;
                            g.clear_area(Area::new(ROADSIDE.x1, ROAD_Z + 1, ROADSIDE.x2, ROAD_Z + 6))?;
                        }
                    }
                    // The bulldozer may have cut the road under a lot: redraw it (a drag over
                    // the pieces still there adds only the missing ones).
                    draw(g, Net::Road, &ROAD)?;
                    g.check_state()
                })();
                if let Err(e) = res {
                    s.problems.push(format!("{what}: {e}"));
                    let _ = g.cancel();
                    let _ = g.cancel();
                }
            }
        }
        g.ensure(s.placed > 0, format!("{place}: no transit-enabled lot was placed at the road"))?;
        report(g, "transit lots at a road", &s)
    }
);
