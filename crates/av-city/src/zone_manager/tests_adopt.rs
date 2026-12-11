//! Adopting the zone cells of another city tile into a giant city's zone grid.
use super::*;
use ::av_lib::sim_grid::SimGridCity;

struct Giant;

impl SimGridCity for Giant {
    fn cell_count_x(&self) -> i32 {
        512
    }
    fn cell_count_z(&self) -> i32 {
        512
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

fn giant_manager() -> Rc<ZoneManager> {
    let m = ZoneManager::new();
    let grid = SimGrid::<i8>::new();
    grid.set_tract_size_on(1, &Giant);
    *m.zone_grid.borrow_mut() = Some(grid);
    m
}

/// A 256 x 256 source tile: zone 1 on even columns, zone 3 on the first row, the rest unzoned, one invalid value.
fn tile() -> Vec<i8> {
    let mut v = vec![0i8; 256 * 256];
    for x in 0..256 {
        for z in 0..256 {
            if x % 2 == 0 {
                v[x * 256 + z] = 1;
            }
            if z == 0 {
                v[x * 256 + z] = 3;
            }
        }
    }
    v[5 * 256 + 5] = 99;
    v
}

fn count_in_grid(m: &ZoneManager, zone: i32) -> i32 {
    let grid = m.zone_grid.borrow().clone().unwrap();
    let data = grid.get_grid_data();
    let n = data.iter().flat_map(|c| c.iter()).filter(|c| i32::from(c.get()) == zone).count();
    i32::try_from(n).unwrap()
}

/// Behaviour: the block lands at the offset and every count matches the grid.
/// Why: the converter founds the giant city fresh (all unzoned) and then stitches each tile's zones in.
#[test]
fn a_tile_adopted_at_256_256_fills_the_grid_and_the_counts() {
    let m = giant_manager();
    let src = tile();
    m.adopt_zone_cells(256, 256, 256, 256, &src).unwrap();
    for (x, z) in [(0usize, 0usize), (1, 0), (2, 7), (3, 7), (5, 5), (255, 255), (254, 1)] {
        assert_eq!(m.get_zone_type(256 + x as i32, 256 + z as i32), i32::from(src[x * 256 + z]), "({x}, {z})");
    }
    assert_eq!(m.get_zone_type(255, 255), 0, "outside the block");
    assert_eq!(m.get_zone_type(0, 0), 0);
    let total: i32 = (0..16).map(|z| m.get_zone_count(z)).sum();
    assert_eq!(total, 512 * 512);
    // 128 even columns x 255 rows of zone 1 (row 0 is zone 3), 256 of zone 3.
    assert_eq!(m.get_zone_count(1), 128 * 255);
    assert_eq!(m.get_zone_count(1), count_in_grid(&m, 1));
    assert_eq!(m.get_zone_count(3), 256);
    assert_eq!(m.get_zone_count(3), count_in_grid(&m, 3));
    // The invalid value counts as no zone: 512*512 - 128*255 - 256.
    assert_eq!(m.get_zone_count(0), 512 * 512 - 128 * 255 - 256);
    assert_eq!(m.get_undeveloped_tile_count(), 512 * 512);
    assert_eq!(m.get_undeveloped_tile_count_2(1), 512 * 512);
}

/// Behaviour: a second tile at another offset adds to the first and the counts cover both.
#[test]
fn four_tiles_recount_the_whole_grid() {
    let m = giant_manager();
    let src = tile();
    for (dx, dz) in [(0, 0), (256, 0), (0, 256), (256, 256)] {
        m.adopt_zone_cells(dx, dz, 256, 256, &src).unwrap();
    }
    assert_eq!(m.get_zone_count(1), 4 * 128 * 255);
    assert_eq!(m.get_zone_count(3), 4 * 256);
    assert_eq!(m.get_zone_count(1), count_in_grid(&m, 1));
}

#[test]
fn a_block_that_does_not_fit_changes_nothing() {
    let m = giant_manager();
    let src = tile();
    assert_eq!(m.adopt_zone_cells(257, 0, 256, 256, &src), Err(AdoptZoneError::OutOfBounds));
    assert_eq!(m.adopt_zone_cells(0, 300, 256, 256, &src), Err(AdoptZoneError::OutOfBounds));
    assert_eq!(m.adopt_zone_cells(usize::MAX, 0, 256, 256, &src), Err(AdoptZoneError::OutOfBounds));
    assert_eq!(m.adopt_zone_cells(0, 0, 256, 255, &src), Err(AdoptZoneError::SizeMismatch));
    assert_eq!(count_in_grid(&m, 1), 0);
    assert_eq!(m.get_zone_count(0), 0, "no recount happened");
}

#[test]
fn a_manager_without_a_grid_refuses() {
    let m = ZoneManager::new();
    assert_eq!(m.adopt_zone_cells(0, 0, 1, 1, &[1]), Err(AdoptZoneError::NoGrid));
}
