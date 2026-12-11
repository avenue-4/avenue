//! Zoning end to end on FlatEmpty: zone a block, then dezone half of it with the dezone tool.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Game, Menu, Template, e2e_test, ids, original};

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
    /// Zoning a 10x6 block RES_LOW and dezoning its left half clears exactly those cells: the left
    /// half is unzoned, the right half stays RES_LOW and the RES_LOW zone count drops by the number
    /// of dezoned cells. Why: PlaceZone with zone type 0 clears the zone.
    fn dezone_clears_only_the_dragged_cells(g) {
        let place = original!("cSC4ZoneManager::PlaceZone", "placing zone type 0 over a cell clears its zone, other cells keep theirs");
        let count = original!("cSC4ZoneManager::GetZoneCount", "the count of a zone type is the number of cells holding it");
        g.load_template(Template::FlatEmpty)?;
        g.show_cells(4, 4, 36, 28)?;
        let whole = Area::new(10, 10, 19, 15);
        let left = Area::new(10, 10, 14, 15);
        let right = Area::new(15, 10, 19, 15);
        g.ensure(g.city().zones_in(whole)?.is_empty(), "the block starts unzoned")?;
        zone_box(g, ids::zone::RES_LOW, (whole.x1, whole.z1), (whole.x2, whole.z2))?;
        // Zoning runs parcellization as part of the zone manager's commit, which lays streets through the block.
        // The 60 cells end up as a mix of zone cells and network cells, so the counts below cover zone cells only.
        let zoned = g.city().zones_in(whole)?;
        let streets: std::collections::BTreeSet<(i32, i32)> = g.net_cells(whole)?.into_iter().map(|c| (c.x, c.z)).collect();
        g.ensure(!zoned.is_empty() && zoned.values().all(|z| *z == Zone::ResLow), format!("{place}: the zone tool left {} zoned cells (all RES_LOW expected)", zoned.len()))?;
        g.ensure(zoned.len() + streets.len() == 60, format!("{place}: {} zone cells and {} network cells, not 60 in all", zoned.len(), streets.len()))?;
        let left_before = g.city().zones_in(left)?.len() as i64;
        let right_before = g.city().zones_in(right)?.len() as i64;
        g.ensure(left_before > 0 && right_before > 0, format!("{place}: a half has no zone cells ({left_before} left, {right_before} right)"))?;
        let before = g.city().zone_counts()?.get(&Zone::ResLow).copied().unwrap_or(0) as i64;
        g.ensure(before >= zoned.len() as i64, format!("{count}: RES_LOW count {before} is below the {} zoned cells", zoned.len()))?;
        zone_box(g, ids::zone::DEZONE, (left.x1, left.z1), (left.x2, left.z2))?;
        let l = g.city().zones_in(left)?;
        g.ensure(l.is_empty(), format!("{place}: {} cells of the dezoned left half are still zoned", l.len()))?;
        let r = g.city().zones_in(right)?;
        g.ensure(r.len() as i64 == right_before && r.values().all(|z| *z == Zone::ResLow), format!("{place}: the right half has {} RES_LOW cells, not {right_before}", r.len()))?;
        let after = g.city().zone_counts()?.get(&Zone::ResLow).copied().unwrap_or(0) as i64;
        g.ensure(before - after == left_before, format!("{count}: RES_LOW count went {before} -> {after}, not down by the {left_before} dezoned cells"))?;
        g.check_invariants()
    }
);
