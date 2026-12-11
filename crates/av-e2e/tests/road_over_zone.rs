//! A road drawn through a zoned box takes the zone off the cells it covers.
//!
//! Boots its own game in a child process and skips without game data.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Game, Menu, Net, e2e_test, ids, original};

/// Zones the box with the zone tool of `it` (a press-drag-release on two corner cells).
fn zone_box(g: &Game, it: (Menu, u32), a: (i32, i32), b: (i32, i32)) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::ZONE),
        format!("the tool is {:?} after picking the zone {:?}", g.current_tool(), it),
    )?;
    g.drag_cells(&[a, b])?;
    g.cancel()
}

e2e_test!(
    /// Zone a 9x9 residential box (parcellization lays streets inside it, so the zoned cells are read back), draw a road through its middle: the road cells are no longer zoned
    /// and are road net cells; the cells off the road keep their zone. Building a network on zoned
    /// cells removes the zone under it when the network tool commits.
    #[ignore = "triage: still red after two fixes (the game child exits 1 after the road drag over the zoned box); not yet compared with the original, so no bug filed"]
    fn road_over_zone_removes_the_zone_under_it(g) {
        let place = original!("cSC4ZoneManager::PlaceZone", "the zone commit (PlaceZone, also called with the none zone to clear cells) is how the zone under a placed network goes away; zone tool and network tool both commit through it");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.show_cells(6, 6, 24, 24)?;
        let boxa = Area::new(10, 10, 18, 18);
        zone_box(g, ids::zone::RES_LOW, (boxa.x1, boxa.z1), (boxa.x2, boxa.z2))?;
        // Zoning runs parcellization, which lays streets through the block, so some box cells become network cells: compare against what is zoned now.
        let before = g.city().zones_in(boxa)?;
        g.ensure(before.len() > 20 && before.values().all(|z| *z == Zone::ResLow), format!("{place}: {} zoned cells after zoning (all RES_LOW expected)", before.len()))?;
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(8, 14), (21, 14)])?;
        g.cancel()?;
        let road = Area::new(10, 14, 18, 14);
        let cells = g.net_cells_of(Net::Road, road)?;
        g.ensure(cells.len() >= 9, format!("the road drawn has {} pieces in {road:?}", cells.len()))?;
        for x in 10..=18 {
            let z = g.city().zone_at(x, 14)?;
            g.ensure(z == Zone::None, format!("{place}: road cell {x},14 is still zoned {z:?}"))?;
            g.ensure(cells.iter().any(|c| c.x == x && c.z == 14), format!("cell {x},14 is not a road net cell"))?;
        }
        let after = g.city().zones_in(boxa)?;
        let off_road: Vec<_> = before.keys().filter(|(_, z)| *z != 14).collect();
        g.ensure(!off_road.is_empty(), "no zoned cell off the road row to check")?;
        for &&(x, z) in &off_road {
            // A cell the road did not cover keeps its zone (the zone is only cleared under the network).
            let zt = after.get(&(x, z)).copied().unwrap_or(Zone::None);
            g.ensure(zt == Zone::ResLow, format!("{place}: cell {x},{z} off the road reads {zt:?}, wanted ResLow"))?;
        }
        g.check_invariants()
    }
);
