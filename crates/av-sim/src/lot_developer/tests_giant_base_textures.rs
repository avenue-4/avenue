//! Lot base textures of giant cities (wider than 256 cells): the zone colour of an empty zoned lot and the base
//! textures of a grown lot land on the lot's own cells, never 256 cells away.
use super::*;
use crate::lot::LotImpl;
use av_testkit::api::{FakeCityInterface, FakeLotManager, FakeZoneManagerInterface};

/// A square city of `0` x `0` cells.
struct City(i32);
impl Object for City {}
impl FakeCityInterface for City {
    fn cell_count_x(&self) -> i32 {
        self.0
    }
    fn cell_count_z(&self) -> i32 {
        self.0
    }
}

/// The residential drag colour (0x40c040) with display alpha 0x80.
struct Zones;
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_drag_color(&self, _zone_type: i32) -> i32 {
        0x40c0_40ffu32.cast_signed()
    }
    fn get_zone_display_alpha(&self) -> i32 {
        0x80
    }
}

/// A lot manager holding one lot over its rect.
struct OneLot(Rc<dyn LotInterface>);
impl Object for OneLot {}
impl FakeLotManager for OneLot {
    fn get_lot(&self, x: i32, z: i32, _include_pending: bool) -> Option<Rc<dyn LotInterface>> {
        let mut r = rect0();
        self.0.get_bounding_rect(&mut r);
        (r.x1 <= x && x <= r.x2 && r.y1 <= z && z <= r.y2).then(|| self.0.clone())
    }
}

/// Opens a city of `cells` x `cells` cells holding one empty residential lot over cells `(x1, z1)..=(x2, z2)`, and
/// returns the lot developer and the lot. The city and zone manager are removed again when the guard drops.
struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        ctx().set_city(None);
        ctx().set_zone_manager(None);
    }
}
fn open(cells: i32, x1: u16, z1: u16, x2: u16, z2: u16) -> (Open, Rc<LotDeveloper>, Rc<dyn LotInterface>) {
    ctx().set_city(Some(Rc::new(City(cells))));
    ctx().set_zone_manager(Some(Rc::new(Zones)));
    let lot = LotImpl::new_default();
    lot.put_rect([x1, z1, x2, z2]);
    lot.put_zone_type(1);
    lot.put_facing(0);
    let lot: Rc<dyn LotInterface> = lot;
    let d = LotDeveloper::new();
    d.set_city_cells_x(cells);
    d.set_city_cells_z(cells);
    *d.lot_manager.borrow_mut() = Some(Rc::new(OneLot(lot.clone())));
    (Open, d, lot)
}

/// The cells of the zone textures of a residential lot over `(x1, z1)..=(x2, z2)` in a `cells` x `cells` city.
fn zone_cells(cells: i32, x1: u16, z1: u16, x2: u16, z2: u16) -> Vec<(u16, u16)> {
    let (_open, d, lot) = open(cells, x1, z1, x2, z2);
    d.empty_lot_base_texture_specs(&lot).iter().map(|s| s.cell()).collect()
}

/// Behaviour: a residential zone dragged at cells (60, 450) and (400, 450) of a 512 cell city, and at (1000, 1020)
/// of a 1024 cell city, gets its green zone texture on exactly its own cells, in the order x then z.
/// Why: the zone textures kept only the low byte of each cell, so the zone colour of a giant city was drawn 256
/// cells away from the zone and its streets (the user's map showed the streets at the bottom left and the green at
/// the top right).
#[test]
fn zone_colour_lies_on_the_giant_zone() {
    assert_eq!(zone_cells(512, 60, 450, 61, 451), [(60, 450), (60, 451), (61, 450), (61, 451)]);
    assert_eq!(zone_cells(512, 400, 450, 401, 451), [(400, 450), (400, 451), (401, 450), (401, 451)]);
    assert_eq!(zone_cells(512, 420, 40, 420, 40), [(420, 40)]);
    assert_eq!(zone_cells(1024, 1000, 1020, 1001, 1021), [(1000, 1020), (1000, 1021), (1001, 1020), (1001, 1021)]);
}

/// Behaviour: in a 256 cell city the zone textures are the original's bytes: the cells in the two cell bytes with
/// zero high bytes, the zone drag colour and the display alpha. Why: standard cities stay bit-identical.
#[test]
fn zone_colour_of_a_standard_city_is_unchanged() {
    let (_open, d, lot) = open(256, 254, 254, 255, 255);
    let specs = d.empty_lot_base_texture_specs(&lot);
    let cells: Vec<(u8, u8)> = specs.iter().map(|s| (s.flag_44, s.flag_45)).collect();
    assert_eq!(cells, [(254, 254), (254, 255), (255, 254), (255, 255)]);
    for s in &specs {
        assert_eq!(s.cell_hi, [0, 0]);
        assert_eq!(s.field_48, [0x40, 0xc0, 0x40, 0x80]);
        assert_eq!(s.field_4c, [3, 0xff]);
    }
}

/// A position at the middle of cell (x, z).
fn mid(x: i32, z: i32) -> [f32; 3] {
    [(x * 16 + 8).to_f32_lossy(), 0.0, (z * 16 + 8).to_f32_lossy()]
}

/// Behaviour: the base texture of a grown lot's configuration object lies on the cell under the object in a 512 or
/// 1024 cell city, and an object outside the giant city lays no texture. Why: the cell was stored in a byte, so a
/// building grown past cell 255 laid its base texture 256 cells away.
#[test]
fn grown_lot_texture_lies_on_the_giant_cell() {
    assert_eq!(lot_object_texture_cell(&mid(60, 450), 512, 512), Some((60, 450)));
    assert_eq!(lot_object_texture_cell(&mid(400, 450), 512, 512), Some((400, 450)));
    assert_eq!(lot_object_texture_cell(&mid(320, 410), 512, 512), Some((320, 410)));
    assert_eq!(lot_object_texture_cell(&mid(1000, 1020), 1024, 1024), Some((1000, 1020)));
    assert_eq!(lot_object_texture_cell(&mid(512, 4), 512, 512), None);
    assert_eq!(lot_object_texture_cell(&mid(4, 1024), 1024, 1024), None);
    assert_eq!(lot_object_texture_cell(&[-20.0, 0.0, 8.0], 512, 512), None);
}

/// Behaviour: in cities of at most 256 cells the cell keeps the original's byte, including its folding: just before
/// the west edge (cell -1) folds to cell 255, which a 256 cell city keeps and a 128 cell city drops.
/// Why: standard cities stay bit-identical to the original.
#[test]
fn grown_lot_texture_of_a_standard_city_is_unchanged() {
    assert_eq!(lot_object_texture_cell(&mid(0, 0), 256, 256), Some((0, 0)));
    assert_eq!(lot_object_texture_cell(&mid(255, 255), 256, 256), Some((255, 255)));
    assert_eq!(lot_object_texture_cell(&[-20.0, 0.0, 8.0], 256, 256), Some((255, 0)));
    assert_eq!(lot_object_texture_cell(&[-20.0, 0.0, 8.0], 128, 128), None);
    assert_eq!(lot_object_texture_cell(&mid(127, 3), 128, 128), Some((127, 3)));
    assert_eq!(lot_object_texture_cell(&mid(128, 3), 128, 128), None);
}
