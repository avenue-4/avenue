//! Lot base textures of giant cities (wider than 256 cells): zone colours, grown lots and construction sites placed
//! past cell 255 must keep their full cell from the specification all the way to the drawn quad.
use super::*;
use av_iface::{FakeTerrainInterface, FakeTerrainMapInterface, FakeView3DWinInterface, LotInterface};
use av_testkit::api::FakeLotManager;

/// A city with no lots on any cell.
struct NoLots;
impl Object for NoLots {}
impl FakeLotManager for NoLots {
    fn get_lot(&self, _x: i32, _z: i32, _include_pending: bool) -> Option<Rc<dyn LotInterface>> {
        None
    }
}

/// Flat ground at altitude 0.
struct Flat;
impl Object for Flat {}
impl FakeTerrainMapInterface for Flat {
    fn get_altitude_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        0.0
    }
}
impl FakeTerrainInterface for Flat {}

/// A 3D view with no view filter.
struct NoFilter;
impl Object for NoFilter {}
impl FakeView3DWinInterface for NoFilter {
    fn get_current_view_filter_info(&self) -> Option<Rc<av_iface::ViewFilterInformation>> {
        None
    }
}

/// Installs the lot manager, terrain and 3D view the specification update reads, and removes them when dropped.
struct City;
impl City {
    fn open() -> Self {
        ctx().set_lot_manager(Some(Rc::new(NoLots)));
        ctx().set_terrain(Some(Rc::new(Flat)));
        ctx().set_view3d(Some(Rc::new(NoFilter)));
        City
    }
}
impl Drop for City {
    fn drop(&mut self) {
        ctx().set_lot_manager(None);
        ctx().set_terrain(None);
        ctx().set_view3d(None);
    }
}

/// A zone-coloured texture at the full cell (x, z).
fn zone_spec(x: u16, z: u16) -> Spec {
    Spec { texture_id: 0x5a00_1000, field_48: [0x40, 0xc0, 0x40, 0x80], field_4c: [3, 0], ..Spec::default() }
        .at_cell(x, z)
}

/// Behaviour: residential zone textures placed at giant-city cells (60, 450) and (400, 450) of a 512 cell city, and
/// (1000, 1020) of a 1024 cell city, are kept at exactly those cells: the coverage, the covered-cell query and the
/// bounding box all answer the real cells, never the cells folded to their low byte (z = 194 or 252).
/// Why: the zone colour of a giant city was drawn 256 cells away from the zone (the streets at the bottom left of
/// the map, the green tint at the top right) because the occupant dropped every high byte it was given.
#[test]
fn specification_keeps_giant_cells() {
    let _city = City::open();
    for cells in [vec![(60u16, 450u16), (400, 450)], vec![(1000, 1020)]] {
        let occ = LotBaseTextureOccupant::new();
        let specs: Vec<Spec> = cells.iter().map(|&(x, z)| zone_spec(x, z)).collect();
        occ.set_texture_specification(&specs, None);
        assert_eq!(occ.cells(), cells);
        let mut points = Vec::new();
        occ.get_cell_coverage(&mut points, None);
        let got: Vec<(i32, i32)> = points.iter().map(|p| (p.x, p.y)).collect();
        let want: Vec<(i32, i32)> = cells.iter().map(|&(x, z)| (i32::from(x), i32::from(z))).collect();
        assert_eq!(got, want);
        let (x, z) = cells[0];
        assert!(occ.is_cell_covered(i32::from(x), i32::from(z), None));
        assert!(!occ.is_cell_covered(i32::from(x), i32::from(z) % 256, None), "the folded cell holds no texture");
        let (lo, _) = occ.bounds();
        assert_eq!((lo[0], lo[2]), (f32::from(x) * 16.0 + 0.1, f32::from(z) * 16.0 + 0.1));
    }
}

/// Behaviour: a lot whose single texture moves from cell (60, 194) to cell (60, 450) takes the new cell, although
/// both cells share their low bytes. Why: matching old and new specifications by the low bytes alone kept the old
/// cell in a giant city.
#[test]
fn replacing_a_specification_compares_full_cells() {
    let _city = City::open();
    let occ = LotBaseTextureOccupant::new();
    occ.set_specs_raw(&[zone_spec(60, 194)]);
    occ.set_texture_specification(&[zone_spec(60, 450)], None);
    assert_eq!(occ.cells(), vec![(60, 450)]);
}

/// Behaviour: in a 256 cell city the stored specifications are exactly the bytes given, and the occupant still
/// saves the original's version 2 record. Why: standard cities stay bit-identical to the original.
#[test]
fn standard_city_specification_is_unchanged() {
    let _city = City::open();
    let occ = LotBaseTextureOccupant::new();
    let specs = [zone_spec(0, 0), zone_spec(255, 255), zone_spec(128, 7)];
    occ.set_texture_specification(&specs, None);
    assert_eq!(occ.specs(), specs.to_vec());
    assert_eq!(occ.cells(), vec![(0, 0), (255, 255), (128, 7)]);
    let seg = av_testkit::ram::RamSegment::new();
    assert!(seg.write(&*occ, 1, 2, 3));
    assert_eq!(&seg.record(1, 2, 3).unwrap()[..2], &[2, 0]);
}

/// Behaviour: a giant-city specification saves as the wide version 3 record and loads back at the same cells.
/// Why: a saved giant city must reload its zone colours where they were placed.
#[test]
fn giant_specification_saves_and_loads() {
    let _city = City::open();
    let occ = LotBaseTextureOccupant::new();
    occ.set_texture_specification(&[zone_spec(60, 450), zone_spec(400, 450)], None);
    let seg = av_testkit::ram::RamSegment::new();
    assert!(seg.write(&*occ, 1, 2, 3));
    assert_eq!(&seg.record(1, 2, 3).unwrap()[..2], &[3, 0]);
    let back = LotBaseTextureOccupant::new();
    assert!(seg.read(&*back, 1, 2, 3));
    assert_eq!(back.cells(), vec![(60, 450), (400, 450)]);
}

/// Behaviour: the cell texture model built from a giant-city specification draws its quad at the cell's world
/// position, `(x * 16, z * 16)` to `(x * 16 + 16, z * 16 + 16)`. Why: the model is created from the specification
/// alone, so it must read the full cell from it.
#[test]
fn cell_model_quad_sits_at_the_giant_cell() {
    for (x, z) in [(60u16, 450u16), (400, 450), (420, 40), (320, 410), (1000, 1020)] {
        let mut m = CellTextureModel::new();
        m.init_members(&zone_spec(x, z));
        m.place_vertices(false, [0.0; 4]);
        let (wx, wz) = (f32::from(x) * 16.0, f32::from(z) * 16.0);
        assert_eq!((m.vertices[0].pos[0], m.vertices[0].pos[2]), (wx, wz), "cell ({x}, {z})");
        assert_eq!((m.vertices[3].pos[0], m.vertices[3].pos[2]), (wx + 16.0, wz + 16.0), "cell ({x}, {z})");
    }
}
