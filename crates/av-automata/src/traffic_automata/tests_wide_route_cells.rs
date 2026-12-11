//! Route cells of a city wider than 256 cells: a cell past 255 must keep its coordinates.
use super::*;

/// Behaviour: the tile of an occupant at cell (300, 300) is read as cell (300, 300), not as (44, 44). Why: a byte
/// cell wraps, so a vehicle on the far side of a 512-cell city would read the traffic of the near side.
#[test]
fn route_cell_300_300_keeps_its_coordinates() {
    let rect = GridRect { x1: 300, y1: 300, x2: 301, y2: 301 };
    assert_eq!(route_cell_of_rect(&rect), (300, 300));
    assert_ne!(route_cell_of_rect(&rect), route_cell_of_rect(&GridRect { x1: 44, y1: 44, x2: 45, y2: 45 }));
}

/// Behaviour: cells up to 255 come out as before, including the cell column and row of the last byte.
#[test]
fn route_cells_up_to_255_are_unchanged() {
    for (x, z) in [(0, 0), (1, 200), (255, 255)] {
        assert_eq!(route_cell_of_rect(&GridRect { x1: x, y1: z, x2: x, y2: z }), (x as u16, z as u16));
        let r = PathFinder_RouteData::new(x as u16, z as u16, 1);
        assert_eq!(route_cell_of_data(&r), (x as u16, z as u16));
    }
}

/// Behaviour: a route entry at (350, 420) or (511, 511) reads back as that cell, not as (94, 164) or (255, 255).
/// Why: the entry's cell is 16 bits wide, so the far side of a 512-cell city is not folded onto the near side.
#[test]
fn route_data_cells_past_255_keep_their_coordinates() {
    for (x, z) in [(350u16, 420u16), (511, 511)] {
        let r = PathFinder_RouteData::new(x, z, 1);
        assert_eq!(route_cell_of_data(&r), (x, z));
        assert_ne!(route_cell_of_data(&r), (x % 256, z % 256));
        assert!(r.is_wide());
    }
    assert!(!PathFinder_RouteData::new(255, 255, 1).is_wide());
}

/// Saves a pedestrian (a plain traffic automaton) holding `route`, returning its record, and loads that record back
/// into a fresh pedestrian whose route it returns.
fn save_and_load(route: &[PathFinder_RouteData]) -> (Vec<u8>, Vec<PathFinder_RouteData>) {
    use av_testkit::RamSegment;
    const KEY: (u32, u32, u32) = (0x1234, 0, 1);
    let src = crate::automata_leaves::SC4PedestrianCom::new();
    src.traffic().route_info.borrow_mut().extend(route.iter().copied());
    let seg = RamSegment::new();
    assert!(seg.write(&*src, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).expect("record written");
    let dst = crate::automata_leaves::SC4PedestrianCom::new();
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec.clone());
    assert!(seg.read(&*dst, KEY.0, KEY.1, KEY.2));
    let back = dst.traffic().route_info.borrow().iter().copied().collect();
    (rec, back)
}

/// Whether `needle` appears as a contiguous run anywhere in `hay`.
fn contains_run(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Behaviour: a route with cells past 255 (up to (511, 511)) survives a save and a load without loss, and is
/// written as version 3 with 16-bit cells.
/// Why: version 2 stores each cell as two bytes, which would fold (350, 420) onto (94, 164).
#[test]
fn wide_route_round_trips_through_the_save() {
    let route = [
        PathFinder_RouteData::new(250, 300, 1),
        PathFinder_RouteData::new(350, 420, 2),
        PathFinder_RouteData::new(511, 511, 1),
    ];
    let (rec, back) = save_and_load(&route);
    assert_eq!(back, route);
    let mut tail = ROUTE_VERSION_WIDE.to_le_bytes().to_vec();
    tail.extend(3u32.to_le_bytes());
    tail.extend([250, 0, 44, 1, 1, 94, 1, 164, 1, 2, 255, 1, 255, 1, 1]);
    assert_eq!(rec[2..4], ROUTE_VERSION_WIDE.to_le_bytes(), "{rec:?}");
    assert!(contains_run(&rec, &tail[2..]), "{rec:?}");
}

/// Behaviour: a route inside 256 cells is written exactly as before (version 2, one byte per coordinate) and still
/// loads, including an old record read by the new reader.
/// Why: saves of ordinary cities must stay byte-identical and old saves must keep loading.
#[test]
fn narrow_route_keeps_the_legacy_record_bytes() {
    let route = [PathFinder_RouteData::new(0, 1, 1), PathFinder_RouteData::new(255, 255, 3)];
    let (rec, back) = save_and_load(&route);
    assert_eq!(back, route);
    let mut tail = 2u16.to_le_bytes().to_vec();
    tail.extend(2u32.to_le_bytes());
    tail.extend([0, 1, 1, 255, 255, 3]);
    assert_eq!(rec[2..4], 2u16.to_le_bytes(), "{rec:?}");
    assert!(contains_run(&rec, &tail[2..]), "{rec:?}");
}
