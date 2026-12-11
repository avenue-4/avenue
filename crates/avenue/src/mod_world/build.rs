//! This exists only in Avenue: what is on the city's cells for the mod API (`avenue_mod_api::SimView::cells` /
//! `hovered_cell` / `ground_at` / `resource_loaded` / `plugin_file_loaded`) and the two build commands
//! (`av_mods::WorldCommand::DragNetwork` / `PlaceZoneCells`). No original function matches this layer (the original
//! has no mods).
//!
//! Every read goes through the interface the game's own tools use (the zone manager, the lot manager, the terrain's
//! water test of the zone developer, the traffic network map, the 3D view's terrain pick, the resource manager), and
//! every build goes through the game's own code: a network is laid by its network tool, priced by a trial placement
//! and paid from the budget before it is built, as a player's drag is; a zone is painted by the zone manager's
//! placement, which charges the zoning cost and hands the cells to the zone developer. Nothing here runs unless a
//! mod asks.

use av_iface::iface::{PersistResourceManagerInterface, ResourceKey};
use av_iface::prelude::ctx;
use av_iface::{CellRegion, GridRect, NetworkManager_eNetworkType as NetworkType};
use avenue_mod_api::{CellGrid, CellInfo, CellRect, CellXZ, GRID_CELLS, NetworkKind, NetworkSet, ZoneKind};
use framework::cast::FloatCast;

use super::input;

/// The side of a city cell, in metres.
const CELL_METRES: f32 = 16.0;
/// The longest side of a zone command's bounding rectangle, in cells (the largest city has 256).
const MAX_REGION_SIDE: u32 = 1024;

/// The game's network type of a kind: the kinds are listed in the game's own order.
fn network_type(kind: NetworkKind) -> NetworkType {
    NetworkType(u32::from(kind.index()))
}

/// The kinds of a network occupant's flags: one bit per network type, the type's number being the bit.
fn network_set(flags: u32) -> NetworkSet {
    NetworkSet::from_bits((flags & 0xffff) as u16)
}

/// The zone of the game's zone number: the zones are listed in the game's own order; a number past them is no zone.
fn zone_kind(zone_type: i32) -> ZoneKind {
    u8::try_from(zone_type).ok().and_then(ZoneKind::from_index).unwrap_or_default()
}

/// The cell a point of the city's ground is in.
fn cell_of(x: f32, z: f32) -> CellXZ {
    CellXZ { x: (x / CELL_METRES).floor().trunc_sat(), z: (z / CELL_METRES).floor().trunc_sat() }
}

/// What is on each cell of `rect`, clipped to the open city; `None` with no city or a rectangle that misses it.
pub(super) fn cells(rect: CellRect) -> Option<CellGrid> {
    let city = ctx().try_city()?;
    let size = (u32::try_from(city.cell_count_x()).ok()?, u32::try_from(city.cell_count_z()).ok()?);
    let (origin, width, height) = CellGrid::clip(rect, size)?;
    let count = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
    if count > GRID_CELLS {
        return None;
    }
    let zones = city.get_zone_manager();
    let lots = city.get_lot_manager();
    let developer = city.get_zone_developer();
    let traffic = city.get_traffic_network();
    let mut out = Vec::with_capacity(count);
    for z in origin.z..origin.z + i32::try_from(height).ok()? {
        for x in origin.x..origin.x + i32::try_from(width).ok()? {
            // Every network piece of the cell: the cell's chain of tiles in the traffic network map.
            let mut flags = 0u32;
            let mut tile = traffic.as_ref().and_then(|map| map.safe_get_tile_info_at_cell(x, z));
            while let Some(info) = tile {
                if let Some(occupant) = info.network_occupant() {
                    flags |= occupant.get_network_flag();
                }
                tile = info.next();
            }
            out.push(CellInfo {
                networks: network_set(flags),
                zone: zones.as_ref().map_or(ZoneKind::None, |zm| zone_kind(zm.get_zone_type(x, z))),
                is_water: developer.as_ref().is_some_and(|zd| zd.is_cell_water(x, z)),
                is_occupied_lot: lots.as_ref().is_some_and(|lm| lm.get_lot(x, z, false).is_some()),
            });
        }
    }
    CellGrid::new(origin, width, height, out)
}

/// The city cell under the cursor: the terrain pick of the 3D view at the last cursor point the city view took.
/// `None` with no city view, with the cursor over another window, or when the pick misses the ground.
pub(super) fn hovered_cell() -> Option<CellXZ> {
    let point = input::cursor_point()?;
    if !input::city_view_takes(Some(point)) {
        return None;
    }
    let city = ctx().try_city()?;
    let view = ctx().try_view3d()?;
    let area = ctx().try_view3d_win()?.get_area_absolute();
    let mut ground = [0.0f32; 3];
    if !view.pick_terrain(point.0 - area.left, point.1 - area.top, &mut ground, false) {
        return None;
    }
    let cell = cell_of(ground[0], ground[2]);
    let size = (u32::try_from(city.cell_count_x()).ok()?, u32::try_from(city.cell_count_z()).ok()?);
    avenue_mod_api::world::in_city(cell, size).then_some(cell)
}

/// The point of the city's ground under a window point (the `x`, `y` of a mouse event), in world metres: the 3D
/// view's terrain pick at the matching canvas pixel. `None` with no city view, outside it, or off the ground.
pub(super) fn ground_at(x: f32, y: f32) -> Option<[f32; 3]> {
    if !(x.is_finite() && y.is_finite()) {
        return None;
    }
    ctx().try_city()?;
    let view = ctx().try_view3d()?;
    let area = ctx().try_view3d_win()?.get_area_absolute();
    let (canvas_x, canvas_y) = input::to_canvas(x, y);
    let (local_x, local_y) = (canvas_x - area.left, canvas_y - area.top);
    if local_x < 0 || local_y < 0 || canvas_x >= area.right || canvas_y >= area.bottom {
        return None;
    }
    let mut ground = [0.0f32; 3];
    view.pick_terrain(local_x, local_y, &mut ground, false).then_some(ground)
}

fn resource_manager() -> Option<std::rc::Rc<dyn PersistResourceManagerInterface>> {
    crate::sl::rm()
}

/// Whether the resource manager has the key in any of its files.
pub(super) fn resource_loaded(type_id: u32, group: u32, instance: u32) -> bool {
    resource_manager()
        .is_some_and(|rm| rm.test_for_key(&ResourceKey { type_id, group_id: group, instance_id: instance }))
}

/// Whether the file name of `path` holds `part`, letter case ignored; an empty `part` matches nothing.
fn file_name_holds(path: &str, part: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    !part.is_empty() && name.to_lowercase().contains(&part.to_lowercase())
}

/// Whether one of the resource manager's files has `part` in its name.
pub(super) fn plugin_file_loaded(part: &str) -> bool {
    let Some(rm) = resource_manager() else { return false };
    (0..rm.get_segment_count())
        .filter_map(|index| rm.get_segment_by_index(index))
        .any(|segment| file_name_holds(&segment.get_path(), part))
}

/// Lays `kind` from one cell to the other with the game's network tool, as a player's drag between them: a trial
/// placement prices the drag, the budget pays it, and only then is it built. A drag the tool refuses, or one the
/// city cannot pay, builds nothing and costs nothing.
pub(super) fn drag_network(kind: NetworkKind, from: CellXZ, to: CellXZ) {
    let Some(city) = ctx().try_city() else { return };
    let (Some(networks), Some(budget)) = (city.get_network_manager(), city.get_budget_simulator()) else { return };
    let Some(tool) = networks.get_network_tool(network_type(kind), false) else {
        crate::log_line!("[mods] no network tool for {}; the drag was dropped", kind.name());
        return;
    };
    if !tool.init() {
        return;
    }
    let place = |build: bool| tool.place_network_occupants(from.x, from.z, to.x, to.z, 0, None, build, -1) & 0xff != 0;
    if place(false) {
        let cost = i64::from(tool.get_cost_of_solution());
        if budget.get_total_funds() < cost || !budget.withdraw_funds(cost) {
            crate::log_line!("[mods] the {} drag costs {cost}; the city cannot pay it", kind.name());
        } else if !place(true) {
            crate::log_line!(
                "[mods] the {} drag ({}, {}) to ({}, {}) was not built",
                kind.name(),
                from.x,
                from.z,
                to.x,
                to.z
            );
        }
    } else {
        crate::log_line!(
            "[mods] the {} drag ({}, {}) to ({}, {}) was refused",
            kind.name(),
            from.x,
            from.z,
            to.x,
            to.z
        );
    }
    tool.clear_occupant_highlights();
    tool.clear_cell_previews();
    tool.shutdown();
}

/// The cell region of a list of cells: their bounding rectangle with one bit set per listed cell (a row of bits per
/// x, the bit's position being the cell's z inside the rectangle). `None` for an empty list or a rectangle with a
/// side over [`MAX_REGION_SIDE`].
pub(super) fn zone_region(cells: &[CellXZ]) -> Option<CellRegion<i32>> {
    let x1 = cells.iter().map(|c| c.x).min()?;
    let x2 = cells.iter().map(|c| c.x).max()?;
    let z1 = cells.iter().map(|c| c.z).min()?;
    let z2 = cells.iter().map(|c| c.z).max()?;
    let width = u32::try_from(i64::from(x2) - i64::from(x1) + 1).ok().filter(|w| *w <= MAX_REGION_SIDE)?;
    let height = u32::try_from(i64::from(z2) - i64::from(z1) + 1).ok().filter(|h| *h <= MAX_REGION_SIDE)?;
    let words = height.div_ceil(32);
    let mut rows = vec![vec![0u32; words as usize]; width as usize];
    for cell in cells {
        let (dx, dz) = ((cell.x - x1).cast_unsigned(), (cell.z - z1).cast_unsigned());
        rows[dx as usize][(dz >> 5) as usize] |= 1 << (dz & 31);
    }
    Some(CellRegion {
        bounds: GridRect { x1, y1: z1, x2, y2: z2 },
        unused_10: 0,
        width,
        height,
        row_word_count: words,
        rows,
    })
}

/// The listed cells that lie inside a city of `count_x` by `count_z` cells. A mod may name any cell, and the zone
/// manager indexes its grid by cell, so the others are dropped before they reach it.
pub(super) fn clip_to_city(cells: &[CellXZ], count_x: i32, count_z: i32) -> Vec<CellXZ> {
    cells.iter().copied().filter(|c| (0..count_x).contains(&c.x) && (0..count_z).contains(&c.z)).collect()
}

/// Paints `zone` on the listed cells through the zone manager's placement, as the zoning tool does at the end of a
/// drag: charged to the budget, with no size limit, and (for a real zone) whole lots only. `auto_streets` is the
/// zone developer's street option for this placement (what holding Shift turns off in the zoning tool); the option
/// is put back to the tool's default afterwards.
pub(super) fn place_zone_cells(zone: ZoneKind, cells: &[CellXZ], auto_streets: bool) {
    let Some(city) = ctx().try_city() else { return };
    let Some(zones) = city.get_zone_manager() else { return };
    let cells = clip_to_city(cells, city.cell_count_x(), city.cell_count_z());
    let Some(mut region) = zone_region(&cells) else { return };
    let developer = city.get_zone_developer();
    if let Some(zd) = &developer {
        zd.set_options(false, auto_streets, false);
    }
    let (mut cost, mut code) = (0i64, 0i32);
    let real_zone = zone != ZoneKind::None;
    let placed = zones.place_zone(
        &mut region,
        i32::from(zone.index()),
        true,
        false,
        true,
        true,
        real_zone,
        Some(&mut cost),
        Some(&mut code),
        None,
    );
    if let Some(zd) = &developer {
        zd.set_options(false, true, false);
    }
    if !placed {
        crate::log_line!(
            "[mods] zoning {} cells as {} was refused (cost {cost}, reason {code})",
            cells.len(),
            zone.name()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(x: i32, z: i32) -> CellXZ {
        CellXZ { x, z }
    }

    /// Behaviour: a mod's network kind and zone map to the game's numbers by their position in the API's lists, and
    /// an occupant's flags map back bit by bit.
    /// Why: port-only; the API lists the networks and zones in the game's order so no table is needed.
    #[test]
    fn kinds_map_to_the_games_numbers() {
        assert_eq!(network_type(NetworkKind::Road), NetworkType::ROAD);
        assert_eq!(network_type(NetworkKind::Rail), NetworkType::RAIL);
        assert_eq!(network_type(NetworkKind::Highway), NetworkType::HIGHWAY);
        assert_eq!(network_type(NetworkKind::Street), NetworkType::STREET);
        assert_eq!(network_type(NetworkKind::Avenue), NetworkType::AVENUE);
        assert_eq!(network_type(NetworkKind::OneWayRoad), NetworkType::ONE_WAY_ROAD);
        assert_eq!(network_type(NetworkKind::GroundHighway), NetworkType::GROUND_HIGHWAY);
        let set = network_set(1 << NetworkType::STREET.0 | 1 << NetworkType::DIRT_ROAD.0 | 1 << 20);
        assert_eq!(set.iter().collect::<Vec<_>>(), [NetworkKind::Street, NetworkKind::DirtRoad]);
        assert_eq!(zone_kind(0), ZoneKind::None);
        assert_eq!(zone_kind(2), ZoneKind::ResidentialMedium);
        assert_eq!(zone_kind(14), ZoneKind::Landfill);
        assert_eq!(zone_kind(99), ZoneKind::None);
        assert_eq!(zone_kind(-1), ZoneKind::None);
    }

    /// Behaviour: a ground point is in the 16-metre cell that holds it.
    #[test]
    fn a_ground_point_is_in_its_cell() {
        assert_eq!(cell_of(0.0, 15.9), cell(0, 0));
        assert_eq!(cell_of(16.0, 47.5), cell(1, 2));
        assert_eq!(cell_of(-0.5, 0.0), cell(-1, 0));
    }

    /// Behaviour: the region of a list of cells is their bounding rectangle with exactly the listed cells marked, a
    /// row of bits per x and the z as the bit, also past 32 cells of height.
    /// Why: the zone manager's placement loop reads the region this way and zones only the marked cells.
    #[test]
    fn a_cell_list_becomes_a_region_with_only_its_cells_marked() {
        let region = zone_region(&[cell(10, 20), cell(11, 20), cell(11, 21), cell(12, 60)]).expect("a region");
        assert_eq!(region.bounds, GridRect { x1: 10, y1: 20, x2: 12, y2: 60 });
        assert_eq!((region.width, region.height, region.row_word_count), (3, 41, 2));
        assert_eq!(region.rows, [vec![1, 0], vec![3, 0], vec![0, 1 << 8]]);
        let marked: Vec<(u32, u32)> = (0..3)
            .flat_map(|dx| (0..41).map(move |dz| (dx, dz)))
            .filter(|(dx, dz)| region.is_cell_set(*dx, *dz))
            .collect();
        assert_eq!(marked, [(0, 0), (1, 0), (1, 1), (2, 40)]);
        assert!(zone_region(&[]).is_none());
        assert!(zone_region(&[cell(0, 0), cell(5000, 0)]).is_none());
    }

    /// Behaviour: cells outside the city (negative or past its size) are dropped before zoning, so a mod can never
    /// make the zone manager index outside its grid; a placement made only of such cells does nothing.
    /// Why: port-only; mods name arbitrary cells.
    #[test]
    fn zone_cells_outside_the_city_are_clipped() {
        let kept =
            clip_to_city(&[cell(-1, 0), cell(0, 0), cell(63, 63), cell(64, 0), cell(0, 64), cell(9999, 9999)], 64, 64);
        assert_eq!(kept, [cell(0, 0), cell(63, 63)]);
        assert!(clip_to_city(&[cell(-1, 0), cell(9999, 9999)], 64, 64).is_empty());
        place_zone_cells(ZoneKind::ResidentialLow, &[cell(-1, 0)], false);
        place_zone_cells(ZoneKind::ResidentialLow, &[cell(9999, 9999)], true);
    }

    /// Behaviour: a plugin is found by a part of its file name, whatever the folder, the path separator or the
    /// letter case; a folder's name does not count.
    #[test]
    fn a_plugin_file_is_matched_by_its_name() {
        assert!(file_name_holds("/Users/x/Plugins/NAM/NetworkAddonMod_Controller.dat", "networkaddonmod"));
        assert!(file_name_holds(r"C:\Plugins\networkaddonmod_controller.DAT", "NetworkAddonMod"));
        assert!(!file_name_holds("/Plugins/NetworkAddonMod/roads.dat", "NetworkAddonMod"));
        assert!(!file_name_holds("/Plugins/a.dat", ""));
    }

    /// Behaviour: with no city open every world read answers its default and the build commands do nothing.
    /// Why: port-only; a mod may run before a city is open (the Mods screen, live enable).
    #[test]
    fn with_no_city_the_world_reads_are_defaults_and_builds_do_nothing() {
        assert_eq!(cells(CellRect { x0: 0, z0: 0, x1: 4, z1: 4 }), None);
        assert_eq!(hovered_cell(), None);
        assert_eq!(ground_at(1.0, 1.0), None);
        drag_network(NetworkKind::Road, cell(0, 0), cell(4, 0));
        place_zone_cells(ZoneKind::ResidentialLow, &[cell(1, 1)], false);
    }
}
