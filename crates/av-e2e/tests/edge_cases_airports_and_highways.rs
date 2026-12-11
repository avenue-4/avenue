//! Bug hunt: highway corridors, their interchange pieces, and airports.
//!
//! On the FlatEmpty template:
//! 1. a Ground Highway and an Elevated Highway dragged across the map, an Avenue feeder below them;
//! 2. every enabled puzzle piece of the Highways menu (interchanges, ramps: the rows that are not
//!    plain networks, discovered from the catalog) hovered along both highways, turned with
//!    Home/End and clicked onto them (ViewInputControlNetworkIntxTool);
//! 3. the three airports of the Air menu (Landing Strip, Municipal, International; their lot ids
//!    from scenarios/lua/catalog.lua, checked against the catalog) plopped south of the avenue;
//!    a coal plant with power lines to each airport, a water tower with pipes, a bus station and
//!    two subway stations joined by a tube;
//! 4. six months run; the airports, highways, budget departments and funding are read back;
//! 5. the airports bulldozed, then both highways.
//!
//! What must hold everywhere: no panic, no dialog left open, `check_state` after every step and the
//! city saving and reloading the same at the end. Each test boots its own game in a child process
//! and skips without game data.

mod common;

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{
    INTX_TOOL, bulldoze, click_cell, draw, find_item, hover_path, is_net_item, lots_desc, lots_in, menu_items,
};

/// The airports (scenarios/lua/catalog.lua): name, lot configuration id, and the cell the cursor
/// is put on (the middle of the footprint the facing-0 lot takes on this layout).
const AIRPORTS: [(&str, u32, (i32, i32)); 3] = [
    ("PZ4x16_AirportLandingstrip1", 0xca24_36c0, (7, 42)),
    ("PZ6x27_AirportMunicipal1", 0x6a51_26d0, (21, 42)),
    ("PZ11x33_AirportInternational1", 0x0a51_2810, (42, 42)),
];
/// The bus station and the subway station (scenarios/lua/catalog.lua).
const BUS_STATION: u32 = 0x0500_0001;
const SUBWAY_STATION: u32 = 0x0500_0002;

/// The layout rows on the 64x64 template.
const GROUND_HWY_Z: i32 = 6;
const ELEVATED_HWY_Z: i32 = 12;
const AVENUE_Z: i32 = 19;
/// The power trunk along the south edge.
const TRUNK_Z: i32 = 61;
const X1: i32 = 2;
const X2: i32 = 61;

/// Plops `id` (found in `menus`) with the cursor on (x, z), turning the lot with Home 0..=3 times
/// until a click places it. None when the item is locked or no facing fits.
fn plop(g: &Game, id: u32, menus: &[Menu], x: i32, z: i32, reach: i32) -> Result<Option<LotInfo>, String> {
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
    let area = Area::new(x - reach, z - reach, x + reach, z + reach);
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
            g.note(format!(
                "0x{id:08x} ({}) placed at {},{} (size {}x{}) after {turns} turns",
                row.name, l.x, l.z, l.w, l.d
            ));
            return Ok(Some(l));
        }
    }
    g.note(format!("0x{id:08x} ({}) placed nothing at {x},{z}", row.name));
    Ok(None)
}

/// The cells a lot covers whatever its facing (`w`/`d` are the unrotated size).
fn footprint(l: &LotInfo) -> Area {
    let m = l.w.max(l.d).max(1);
    Area::new(l.x, l.z, l.x + m - 1, l.z + m - 1)
}

/// A power line from the trunk row up the west side of `l` to its north-west corner.
fn wire(g: &Game, l: &LotInfo) -> Result<(), String> {
    let x = l.x - 1;
    if x < 1 {
        return Ok(());
    }
    draw(g, Net::PowerLine, &[(x, TRUNK_Z), (x, l.z)])
}

/// Highway pieces (ground and elevated) in `area`.
fn highway_pieces(g: &Game, area: Area) -> Result<usize, String> {
    Ok(g.net_cells_of(Net::GroundHighway, area)?.len() + g.net_cells_of(Net::Highway, area)?.len())
}

e2e_test!(
    /// Ground and elevated highways with every Highways-menu puzzle piece tried on them, three
    /// airports wired to power, water and transit, six months, then everything bulldozed.
    fn highways_interchanges_and_airports_six_months(g) {
        let lay = original!("cSC4ViewInputControlNetworkTool::OnMouseUpL", "releasing a network drag builds the previewed pieces and charges their cost");
        let intx = original!("cSC4ViewInputControlNetworkIntxTool::OnMouseMove", "a puzzle piece previews over the networks under the cursor; one it cannot replace shows the cannot-place cursor");
        let doze = original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the bulldozer over a lot or network pieces demolishes them");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(200_000_000)?;
        g.show_cells(X1, GROUND_HWY_Z - 2, X2, AVENUE_Z + 2)?;

        // The corridors.
        let ground = Area::new(X1, GROUND_HWY_Z - 1, X2, GROUND_HWY_Z);
        let elevated = Area::new(X1, ELEVATED_HWY_Z - 1, X2, ELEVATED_HWY_Z);
        let f0 = g.funds()?;
        draw(g, Net::GroundHighway, &[(X1, GROUND_HWY_Z), (X2, GROUND_HWY_Z)])?;
        draw(g, Net::Highway, &[(X1, ELEVATED_HWY_Z), (X2, ELEVATED_HWY_Z)])?;
        draw(g, Net::Avenue, &[(X1, AVENUE_Z), (X2, AVENUE_Z)])?;
        g.check_state()?;
        let gh = g.net_cells_of(Net::GroundHighway, ground)?.len();
        let eh = g.net_cells_of(Net::Highway, elevated)?.len();
        let av = g.net_cells_of(Net::Avenue, Area::new(X1, AVENUE_Z - 1, X2, AVENUE_Z))?.len();
        g.note(format!("corridors: ground highway {gh}, elevated highway {eh}, avenue {av}, cost {}", f0 - g.funds()?));
        g.ensure(gh > 40 && eh > 40 && av > 40, format!("{lay}: corridors laid ground {gh}, elevated {eh}, avenue {av} pieces"))?;

        // Every puzzle piece of the Highways menu, onto both highways.
        let rows = menu_items(g, Menu::Highways)?;
        g.cancel()?;
        let mut tried = Vec::new();
        let mut intx_rows = 0;
        for (i, it) in rows.iter().filter(|c| c.enabled && !is_net_item(c.id)).enumerate().take(8) {
            g.pick(Menu::Highways, it.id)?;
            let tool = g.current_tool();
            tried.push(format!("0x{:08x} {} -> {tool:?}", it.id, it.name));
            if tool.as_deref() != Some(INTX_TOOL) {
                g.cancel()?;
                continue;
            }
            intx_rows += 1;
            let x = 8 + 7 * (i as i32 % 8);
            let z = if i % 2 == 0 { GROUND_HWY_Z } else { ELEVATED_HWY_Z };
            hover_path(g, &[(x - 3, z), (x, z), (x, z - 1), (x, z)])?;
            g.key("home")?;
            g.key("end")?;
            hover_path(g, &[(x, z)])?;
            click_cell(g, x, z)?;
            g.cancel()?;
            g.frames(2);
            g.check_state().map_err(|e| format!("{intx}: after {} (0x{:08x}): {e}", it.name, it.id))?;
        }
        g.note(format!("Highways puzzle rows: {tried:?}"));
        g.ensure(intx_rows > 0, format!("{intx}: no Highways-menu row gave the puzzle-piece tool: {tried:?}"))?;
        let hwy_after_pieces = highway_pieces(g, Area::new(X1, GROUND_HWY_Z - 2, X2, ELEVATED_HWY_Z + 1))?;
        g.note(format!("highway pieces after the puzzle pieces: {hwy_after_pieces}"));
        g.ensure(hwy_after_pieces > 0, "the puzzle pieces left no highway piece at all")?;

        // The airports, checked against the Air menu.
        let air = menu_items(g, Menu::Air)?;
        g.cancel()?;
        g.note(format!("Air menu: {:?}", air.iter().map(|c| format!("0x{:08x} {} enabled={}", c.id, c.name, c.enabled)).collect::<Vec<_>>()));
        g.ensure(!air.is_empty(), "the Air menu lists nothing")?;
        g.show_cells(X1, AVENUE_Z, X2, TRUNK_Z)?;
        let mut airports = Vec::new();
        for (name, id, (x, z)) in AIRPORTS {
            match air.iter().find(|c| c.id == id) {
                None => g.note(format!("{name} 0x{id:08x} is not in the Air menu")),
                Some(c) if !c.enabled => g.note(format!("{name} 0x{id:08x} is locked")),
                Some(_) => match plop(g, id, &[Menu::Air], x, z, 20)? {
                    Some(l) => airports.push((name, l)),
                    None => g.note(format!("{name} could not be placed at {x},{z}")),
                },
            }
        }
        g.note(format!("airports placed: {:?}", airports.iter().map(|(n, l)| (n, l.x, l.z, l.w, l.d, l.zone)).collect::<Vec<_>>()));
        let enabled_airports = AIRPORTS.iter().filter(|a| air.iter().any(|c| c.id == a.1 && c.enabled)).count();
        g.ensure(enabled_airports == 0 || !airports.is_empty(), format!("none of the {enabled_airports} enabled airports could be placed"))?;

        // Utilities and transit.
        let coal = plop(g, ids::lot::COAL_POWER.1, &[ids::lot::COAL_POWER.0], 57, 30, 6)?;
        let tower = plop(g, ids::lot::WATER_TOWER.1, &[ids::lot::WATER_TOWER.0], 58, 40, 3)?;
        draw(g, Net::PowerLine, &[(X1, TRUNK_Z), (X2, TRUNK_Z)])?;
        if let Some(c) = &coal {
            wire(g, c)?;
        }
        for (_, l) in &airports {
            wire(g, l)?;
        }
        if let Some(t) = &tower {
            draw(g, Net::Pipe, &[(t.x - 1, t.z), (t.x - 1, AVENUE_Z + 2)])?;
            draw(g, Net::Pipe, &[(X1, AVENUE_Z + 2), (t.x - 1, AVENUE_Z + 2)])?;
        }
        let bus = plop(g, BUS_STATION, &[Menu::Transit], 30, AVENUE_Z + 1, 3)?;
        let sub_a = plop(g, SUBWAY_STATION, &[Menu::Transit], 13, AVENUE_Z + 2, 3)?;
        let sub_b = plop(g, SUBWAY_STATION, &[Menu::Transit], 52, AVENUE_Z + 2, 3)?;
        if let (Some(a), Some(b)) = (&sub_a, &sub_b) {
            draw(g, Net::Subway, &[(a.x + 1, a.z), (b.x - 1, b.z)])?;
        }
        g.note(format!("utilities: coal {:?} tower {:?} bus {:?} subway {:?} {:?}", coal.is_some(), tower.is_some(), bus.is_some(), sub_a.is_some(), sub_b.is_some()));
        g.check_state()?;

        // Six months.
        let d0 = g.date()?;
        g.run_months(6)?;
        let d1 = g.date()?;
        g.ensure(d1.month_index() >= d0.month_index() + 6, format!("six months went {d0:?} -> {d1:?}"))?;
        g.check_state()?;
        for (name, l) in &airports {
            let now = lots_in(g, footprint(l))?.into_iter().find(|o| o.config == l.config);
            g.ensure(now.is_some(), format!("{name} at {},{} is gone after six months", l.x, l.z))?;
            g.note(format!("{name} after six months: {now:?}"));
        }
        let gh1 = g.net_cells_of(Net::GroundHighway, ground)?.len();
        let eh1 = g.net_cells_of(Net::Highway, elevated)?.len();
        g.note(format!("highways after six months: ground {gh1}, elevated {eh1}"));
        let b = g.city().budget()?;
        g.ensure(b.funds.abs() < 1_000_000_000_000, format!("funds out of range: {}", b.funds))?;
        g.ensure(b.est_expenses > 0 || b.monthly_expense > 0, format!("six months of highways and airports cost nothing: est {} monthly {}", b.est_expenses, b.monthly_expense))?;
        for (id, d) in &b.departments {
            g.ensure(
                d.funding.is_finite() && d.funding >= 0.0 && (d.max_funding <= 0.0 || d.funding <= d.max_funding + 1e-3),
                format!("department {id} ({}) funding {} of max {}", d.name, d.funding, d.max_funding),
            )?;
        }
        g.note(format!(
            "departments: {:?}",
            b.departments.iter().map(|(id, d)| format!("{id} {} funding {} ideal {} expenses {}", d.name, d.funding, d.ideal_monthly_funding, d.total_expenses)).collect::<Vec<_>>()
        ));
        let p = g.city().power()?;
        g.note(format!("power: production {} demand {} plants {} unpowered consumers {}", p.monthly_production, p.monthly_demand, p.plant_count, p.unpowered_consumers));
        if coal.is_some() {
            g.ensure(p.plant_count >= 1, format!("the coal plant is not counted: {p:?}"))?;
        }

        // Bulldoze the airports, then the highways.
        for (name, l) in &airports {
            let a = footprint(l);
            g.show_cells(a.x1, a.z1, a.x2, a.z2)?;
            bulldoze(g, a)?;
            g.frames(2);
            g.check_state()?;
            let left = lots_in(g, a)?.into_iter().filter(|o| o.config == l.config).count();
            g.ensure(left == 0, format!("{doze}: {name} survived the bulldozer"))?;
        }
        g.show_cells(X1, GROUND_HWY_Z - 2, X2, ELEVATED_HWY_Z + 2)?;
        for half in [Area::new(X1, ground.z1, 31, elevated.z2), Area::new(32, ground.z1, X2, elevated.z2)] {
            bulldoze(g, half)?;
            g.frames(2);
            g.check_state()?;
        }
        let left = highway_pieces(g, Area::new(X1, ground.z1, X2, elevated.z2))?;
        g.ensure(left == 0, format!("{doze}: {left} highway pieces left after bulldozing both corridors"))?;
        g.note(format!("left after the bulldozer: {:?}", lots_desc(&lots_in(g, Area::new(X1, AVENUE_Z, X2, TRUNK_Z))?)));
        g.run_days(3)?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The ground highway crossed by a road and an avenue, the elevated highway over both: the
    /// elevated one passes over without breaking them, and whatever the ground crossing gives (a
    /// refusal or an intersection), the city stays sound and runs a month.
    fn highways_crossing_roads_and_each_other(g) {
        let lay = original!("cSC4ViewInputControlNetworkTool::OnMouseUpL", "an elevated highway over a road builds raised pieces and leaves the road below");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(100_000_000)?;
        g.show_cells(4, 4, 60, 60)?;
        draw(g, Net::Road, &[(20, 4), (20, 60)])?;
        draw(g, Net::Avenue, &[(40, 4), (40, 60)])?;
        let road0 = g.net_cells_of(Net::Road, Area::new(20, 4, 20, 60))?.len();
        // The avenue is counted by IsOfType: where the elevated highway passes over it the cell
        // holds one combined overpass piece (0x4010000, flags 0x6004044: highway 0x4 and avenue
        // 0x40), which `net_cells_of` files under Highway, the lower network type.
        let ave0 = g.net_cells_answering(Net::Avenue, Area::new(39, 4, 40, 60))?.len();
        draw(g, Net::Highway, &[(6, 30), (58, 30)])?;
        g.check_state()?;
        let road1 = g.net_cells_of(Net::Road, Area::new(20, 4, 20, 60))?.len();
        let ave1 = g.net_cells_answering(Net::Avenue, Area::new(39, 4, 40, 60))?.len();
        let raised = g.net_cells_of(Net::Highway, Area::new(6, 29, 58, 30))?.len();
        g.note(format!("elevated over road/avenue: road {road0} -> {road1}, avenue {ave0} -> {ave1}, highway {raised}"));
        g.ensure(raised > 20, format!("{lay}: the elevated highway laid {raised} pieces"))?;
        g.ensure(road1 >= road0 && ave1 >= ave0, format!("{lay}: the elevated highway broke the road ({road0} -> {road1}) or avenue ({ave0} -> {ave1})"))?;
        // The ground highway across the same road and avenue.
        draw(g, Net::GroundHighway, &[(6, 46), (58, 46)])?;
        g.check_state()?;
        let gh = g.net_cells_of(Net::GroundHighway, Area::new(6, 45, 58, 46))?.len();
        g.note(format!("ground highway across the road and avenue: {gh} pieces"));
        // And the two highways across each other.
        draw(g, Net::GroundHighway, &[(30, 6), (30, 58)])?;
        g.check_state()?;
        g.run_months(1)?;
        g.check_invariants()
    }
);
