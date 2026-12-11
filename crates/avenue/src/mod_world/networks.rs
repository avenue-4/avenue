//! Network tiles and lane paths for the typed queries (`Query::NetworkTilesInRect`, `Query::LanePolylines`).

use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{CityInterface, NetworkManager_eNetworkType as NetworkType, NetworkOccupantInterface};
use avenue_mod_api::query::{LanePolyline, MAX_ITEMS, NetworkTile};
use avenue_mod_api::{CellRect, CellXZ, Edge, NetworkKind, QueryReply};
use framework::cast::FloatCast;

use super::catalog::{clip, edge};

/// A path key at or above this names something other than a lane (a stop or a junction).
const NOT_A_LANE: u32 = 0x1000_0000;

/// What a lane's path key says about it: the path type and the edges it enters and leaves by. `None` for a key that is
/// not a lane running from one edge of the tile to another.
pub(super) fn lane_of(key: u32) -> Option<(u32, Edge, Edge)> {
    if key >= NOT_A_LANE {
        return None;
    }
    let byte = |shift: u32| i32::try_from((key >> shift) & 0xff).ok();
    Some(((key >> 24) & 0xf, edge(byte(8)?)?, edge(byte(0)?)?))
}

/// The first network kind of an occupant's flags (one bit per kind, in the API's order).
pub(super) fn kind_of_flags(flags: u32) -> Option<NetworkKind> {
    NetworkKind::ALL.iter().copied().find(|kind| flags & (1 << kind.index()) != 0)
}

/// The network pieces on each cell of `rect` (already clipped), row by row.
fn pieces(city: &Rc<dyn CityInterface>, rect: CellRect) -> Option<Vec<(CellXZ, Rc<dyn NetworkOccupantInterface>)>> {
    let map = city.get_traffic_network()?;
    let mut found = Vec::new();
    for z in rect.z0..=rect.z1 {
        for x in rect.x0..=rect.x1 {
            let mut tile = map.safe_get_tile_info_at_cell(x, z);
            while let Some(info) = tile {
                if let Some(occupant) = info.network_occupant() {
                    found.push((CellXZ { x, z }, occupant));
                }
                tile = info.next();
            }
            if found.len() > MAX_ITEMS {
                return Some(found);
            }
        }
    }
    Some(found)
}

/// The mean height of a piece's four corners.
pub(super) fn mean_height(corners: [f32; 4]) -> f32 {
    corners.iter().sum::<f32>() / 4.0
}

fn tile(cell: CellXZ, piece: &dyn NetworkOccupantInterface) -> Option<NetworkTile> {
    let kind = kind_of_flags(piece.get_network_flag())?;
    let mut corners = [0.0; 4];
    piece.get_vertex_heights(&mut corners);
    // One byte per edge, west first.
    let edges = piece.get_edge_types_flag(NetworkType(u32::from(kind.index()))).cast_unsigned().to_le_bytes();
    Some(NetworkTile {
        cell,
        kind,
        piece: piece.piece_id().cast_unsigned(),
        rotation: u8::try_from(piece.get_rotation() & 3).unwrap_or(0),
        flipped: piece.get_flip(),
        elevation: mean_height(corners),
        edges,
    })
}

/// The lanes of one piece. `points` of the game's path table are already in world metres.
pub(super) fn lanes(
    cell: CellXZ,
    kind: NetworkKind,
    paths: impl IntoIterator<Item = (u32, Vec<[f32; 3]>)>,
) -> Vec<LanePolyline> {
    let mut found: Vec<(u32, LanePolyline)> = paths
        .into_iter()
        .filter(|(_, points)| points.len() >= 2 && points.iter().flatten().all(|v| v.is_finite()))
        .filter_map(|(key, points)| {
            let (path_type, entry, exit) = lane_of(key)?;
            Some((key, LanePolyline { cell, kind, path_type, entry, exit, points }))
        })
        .collect();
    // The path table has no order of its own.
    found.sort_by_key(|(key, _)| *key);
    found.into_iter().map(|(_, lane)| lane).collect()
}

/// Whether the middle of the lane is on the cell. A piece spanning several cells holds one path table for all of them,
/// so each lane is reported once, on the cell it runs through.
pub(super) fn runs_through(lane: &LanePolyline, cell: CellXZ) -> bool {
    let count = lane.points.len();
    let (a, b) = (lane.points[(count - 1) / 2], lane.points[count / 2]);
    let on = |value: f32| (value / super::catalog::CELL_METRES).floor().trunc_sat::<i32>();
    on((a[0] + b[0]) / 2.0) == cell.x && on((a[2] + b[2]) / 2.0) == cell.z
}

/// `Query::NetworkTilesInRect`.
pub(super) fn tiles_in_rect(rect: CellRect) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let Some(rect) = clip(rect, (city.cell_count_x(), city.cell_count_z())) else {
        return QueryReply::NetworkTiles(Vec::new());
    };
    let Some(found) = pieces(&city, rect) else { return QueryReply::Unsupported };
    if found.len() > MAX_ITEMS {
        return QueryReply::TooLarge;
    }
    QueryReply::NetworkTiles(found.iter().filter_map(|(cell, piece)| tile(*cell, &**piece)).collect())
}

/// `Query::LanePolylines`.
pub(super) fn lanes_in_rect(rect: CellRect) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let Some(rect) = clip(rect, (city.cell_count_x(), city.cell_count_z())) else {
        return QueryReply::Lanes(Vec::new());
    };
    let Some(found) = pieces(&city, rect) else { return QueryReply::Unsupported };
    if found.len() > MAX_ITEMS {
        return QueryReply::TooLarge;
    }
    let mut out: Vec<LanePolyline> = Vec::new();
    for (cell, piece) in &found {
        let (Some(kind), Some(info)) = (kind_of_flags(piece.get_network_flag()), piece.get_path_info()) else {
            continue;
        };
        let table = info.get_path_map();
        let paths = table.iter().map(|(key, path)| (*key, path.points.iter().map(|p| [p.x, p.y, p.z]).collect()));
        let mut of_piece = lanes(*cell, kind, paths);
        // A one-cell piece keeps every lane; its end points sit on the cell's edges.
        let mut origin = (0, 0);
        if piece.get_complex_piece_origin(&mut origin.0, &mut origin.1) {
            of_piece.retain(|lane| runs_through(lane, *cell));
        }
        out.append(&mut of_piece);
        if out.len() > MAX_ITEMS {
            return QueryReply::TooLarge;
        }
    }
    QueryReply::Lanes(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(path_type: u32, lane: u32, entry: u32, exit: u32) -> u32 {
        path_type << 24 | lane << 16 | entry << 8 | exit
    }

    #[test]
    fn a_path_key_names_its_type_and_edges() {
        assert_eq!(lane_of(key(1, 2, 0, 2)), Some((1, Edge::West, Edge::East)));
        assert_eq!(lane_of(key(3, 0, 3, 1)), Some((3, Edge::South, Edge::North)));
        assert_eq!(lane_of(key(1, 0, 255, 2)), None);
        assert_eq!(lane_of(NOT_A_LANE | key(1, 0, 0, 2)), None);
    }

    #[test]
    fn lanes_come_out_in_key_order_without_the_broken_ones() {
        let line = vec![[0.0, 1.0, 8.0], [16.0, 1.0, 8.0]];
        let paths = [
            (key(1, 1, 0, 2), line.clone()),
            (key(1, 0, 0, 2), line.clone()),
            (key(1, 2, 0, 2), vec![[0.0, 0.0, 0.0]]),
            (key(1, 3, 0, 2), vec![[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]]),
        ];
        let found = lanes(CellXZ { x: 0, z: 0 }, NetworkKind::Road, paths);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].points, line);
        assert_eq!((found[0].entry, found[0].exit, found[0].path_type), (Edge::West, Edge::East, 1));
    }

    #[test]
    fn a_lane_of_a_wide_piece_belongs_to_the_cell_its_middle_is_on() {
        let lane = |points| LanePolyline {
            cell: CellXZ { x: 0, z: 0 },
            kind: NetworkKind::Highway,
            path_type: 1,
            entry: Edge::West,
            exit: Edge::East,
            points,
        };
        // Two points: the middle is between them.
        let straight = lane(vec![[16.0, 0.0, 40.0], [32.0, 0.0, 40.0]]);
        assert!(runs_through(&straight, CellXZ { x: 1, z: 2 }));
        assert!(!runs_through(&straight, CellXZ { x: 0, z: 2 }));
        let bent = lane(vec![[0.0, 0.0, 0.0], [20.0, 0.0, 4.0], [40.0, 0.0, 30.0]]);
        assert!(runs_through(&bent, CellXZ { x: 1, z: 0 }));
    }

    #[test]
    fn the_first_flag_is_the_tiles_kind_and_its_height_the_mean() {
        assert_eq!(kind_of_flags(1), Some(NetworkKind::Road));
        assert_eq!(kind_of_flags(0b1010), Some(NetworkKind::Rail));
        assert_eq!(kind_of_flags(0), None);
        assert!((mean_height([1.0, 2.0, 3.0, 6.0]) - 3.0).abs() < f32::EPSILON);
    }

    #[test]
    fn with_no_city_the_network_reads_are_unsupported() {
        let rect = CellRect { x0: 0, z0: 0, x1: 1, z1: 1 };
        assert_eq!(tiles_in_rect(rect), QueryReply::Unsupported);
        assert_eq!(lanes_in_rect(rect), QueryReply::Unsupported);
    }
}
