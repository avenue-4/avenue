//! Re-zoning cells in place: the grid and the tallies change, nothing standing on the cells is touched.
//!
//! The manager of these tests has no budget, terrain, occupant manager or city, so a re-zone that reached for any of
//! them (to charge, level or demolish) would panic.
use super::*;
use ::av_lib::sim_grid::SimGridCity;
use av_testkit::{RamSegment, World};

struct Size;

impl SimGridCity for Size {
    fn cell_count_x(&self) -> i32 {
        8
    }
    fn cell_count_z(&self) -> i32 {
        4
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// An 8 by 4 city whose first two columns are plopped (zone 15) and the rest unzoned.
fn manager() -> Rc<ZoneManager> {
    let m = ZoneManager::new();
    let grid = SimGrid::<i8>::new();
    grid.set_tract_size_on(1, &Size);
    for column in grid.get_grid_data().iter().take(2) {
        column.iter().for_each(|cell| cell.set(15));
    }
    *m.zone_grid.borrow_mut() = Some(grid);
    m.zone_counts.borrow_mut()[0] = 24;
    m.zone_counts.borrow_mut()[15] = 8;
    m
}

fn zones(m: &ZoneManager) -> Vec<i32> {
    (0..8).flat_map(|x| (0..4).map(move |z| (x, z))).map(|(x, z)| m.get_zone_type(x, z)).collect()
}

fn tallies_match_the_grid(m: &ZoneManager) {
    let cells = zones(m);
    for zone in 0..16 {
        let counted = cells.iter().filter(|&&cell| cell == zone).count();
        assert_eq!(m.get_zone_count(zone), i32::try_from(counted).unwrap(), "zone {zone}");
    }
}

#[test]
fn rezoning_in_place_moves_the_cells_and_their_tallies() {
    let m = manager();
    assert!(m.rezone_cells_in_place(1, 1, 2, 2, 3));
    for (x, z) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
        assert_eq!(m.get_zone_type(x, z), 3, "({x}, {z})");
    }
    assert_eq!((m.get_zone_type(0, 0), m.get_zone_type(3, 1)), (15, 0), "outside the rectangle");
    assert_eq!((m.get_zone_count(3), m.get_zone_count(15), m.get_zone_count(0)), (4, 6, 22));
    tallies_match_the_grid(&m);
    // The same zone again changes nothing.
    assert!(m.rezone_cells_in_place(1, 1, 2, 2, 3));
    assert_eq!(m.get_zone_count(3), 4);
    tallies_match_the_grid(&m);
}

#[test]
fn a_rectangle_outside_the_city_or_an_invalid_zone_changes_nothing() {
    let m = manager();
    let before = zones(&m);
    assert!(!m.rezone_cells_in_place(0, 0, 8, 0, 1), "past the last column");
    assert!(!m.rezone_cells_in_place(0, 0, 0, 4, 1), "past the last row");
    assert!(!m.rezone_cells_in_place(2, 0, 1, 0, 1), "inverted");
    assert!(!m.rezone_cells_in_place(0, 0, u32::MAX, 0, 1));
    // Military, airport, seaport, spaceport and landfill need their own developers; 16 and up name no zone.
    for zone in [10, 11, 12, 13, 14, 16, 255] {
        assert!(!m.rezone_cells_in_place(0, 0, 1, 1, zone), "zone {zone}");
    }
    assert_eq!(zones(&m), before);
    tallies_match_the_grid(&m);
}

#[test]
fn airport_seaport_and_landfill_cells_are_left_alone() {
    for held in [11, 12, 14] {
        let m = manager();
        m.get_zone_grid().unwrap().get_grid_data()[3][0].set(held);
        let before = zones(&m);
        assert!(!m.rezone_cells_in_place(2, 0, 3, 0, 1), "zone {held}");
        assert_eq!(zones(&m), before, "no cell of the rectangle changes");
    }
}

#[test]
fn a_rezone_is_announced_once_without_asking_for_power_poles_to_move() {
    let world = World::builder().bus().build();
    let m = manager();
    *m.ms2.borrow_mut() = Some(world.ms2());
    assert!(m.rezone_cells_in_place(0, 0, 1, 1, 2));
    assert!(m.rezone_cells_in_place(0, 0, 1, 1, 2), "no change, no message");
    let sent: Vec<_> = world.sent().into_iter().filter(|sent| sent.id == MSG_ZONE_CHANGE).collect();
    assert_eq!(sent.len(), 1);
    // A zone number in the message makes the power line tool move the poles of the rectangle.
    assert_eq!(sent[0].data(3), 0);
}

#[test]
fn the_new_zones_and_tallies_survive_a_save() {
    let m = manager();
    assert!(m.rezone_cells_in_place(0, 0, 1, 3, 6));
    let segment = RamSegment::new();
    assert!(segment.write(&*m, 1, 2, 3));
    // The grid's class, as the save names it.
    segment.register_class(0x49b9_e603, || SimGrid::<i8>::new() as Rc<dyn Serializable>);
    let loaded = ZoneManager::new();
    assert!(segment.read(&*loaded, 1, 2, 3));
    assert_eq!((loaded.get_zone_count(6), loaded.get_zone_count(15), loaded.get_zone_count(0)), (8, 0, 24));
    assert_eq!(zones(&loaded), zones(&m));
}
