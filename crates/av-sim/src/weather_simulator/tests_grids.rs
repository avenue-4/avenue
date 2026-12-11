//! Behaviour of the weather simulator's grids and coordinate helpers: the temperature of a cell, the moisture lookups, the manual moisture brush, the wind accessors, the sea-moderation flags and the water-rect filter. State is set up directly on a 4 by 4 grid of 16 m cells; the terrain is a recording fake that answers altitudes.
use super::*;
use ::av_networks::fakes::FakeTerrainInterface;

fn grid(n: usize, v: u8) -> Vec<Vec<u8>> {
    vec![vec![v; n]; n]
}

/// A simulator over a 4 by 4 grid of 16 m cells (a 64 m city), every map zero, the temperature radius 0 so a cell is stored as computed.
fn sim4() -> Rc<WeatherSimulator> {
    let s = WeatherSimulator::new();
    s.set_cell_count_x_value(4);
    s.set_cell_count_z_value(4);
    s.set_cell_width_x_value(16.0);
    s.set_cell_width_z_value(16.0);
    s.set_inv_cell_width_x(0.0625);
    s.set_inv_cell_width_z(0.0625);
    s.set_city_size_x(64.0);
    s.set_city_size_z(64.0);
    s.st.borrow_mut().temperature_map = grid(4, 0);
    s.st.borrow_mut().sea_moderation_flags = vec![vec![false; 4]; 4];
    *s.moisture_map.borrow_mut() = grid(4, 0);
    s.st.borrow_mut().moisture_variation = grid(4, 0);
    s.set_temperature_radius(0);
    s
}

/// Gives the simulator a terrain whose every vertex has the same altitude.
fn flat_terrain(s: &WeatherSimulator, altitude: f32) {
    let t = FakeTerrainInterface::new("terrain");
    t.ret("GetAltitudeAtVertex", altitude);
    t.quiet("GetAltitudeAtVertex");
    *s.terrain_service.borrow_mut() = Some(t as Rc<dyn TerrainInterface>);
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> IntRect {
    IntRect { left, top, right, bottom }
}

fn as_tuples(v: &[IntRect]) -> Vec<(i32, i32, i32, i32)> {
    v.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect()
}

/// Gives the 4 by 4 moisture map the values 40 * x + 10 * z + 10, so each cell is recognisable.
fn counting_moisture(s: &WeatherSimulator) {
    let mut m = s.moisture_map.borrow_mut();
    for (x, row) in m.iter_mut().enumerate() {
        for (z, c) in row.iter_mut().enumerate() {
            *c = u8::try_from(x * 40 + z * 10 + 10).unwrap();
        }
    }
}

/// Behaviour: a new simulator starts with the original's constructor values: one city cell per weather cell, 8 weeks per cycle, a one-cell temperature radius, season -1, the sea at 24 degrees and the ambient at 20. Why: these are the values the game runs on until the tunables exemplar and the city size replace them.
#[test]
fn constructor_values_are_the_originals() {
    let s = WeatherSimulator::new();
    assert_eq!((s.city_cells_per_cell_x(), s.city_cells_per_cell_z()), (1, 1));
    assert_eq!((s.weeks_per_cycle(), s.weeks_per_cycle_2()), (8, 8));
    assert_eq!(s.temperature_radius(), 1);
    assert_eq!(s.current_season(), -1);
    assert_eq!(s.sea_temperature(), 24.0);
    assert_eq!(s.temperature_param_8c(), 0.5);
    assert_eq!(s.temperature_param_90(), 0.5);
    assert_eq!(s.ambient_temperature(), 20.0);
    assert!(!s.initialized());
    assert_eq!(s.grids_from_save(), 0);
}

/// Behaviour: the constructor's tunable defaults: one cell a week, a sea-moderation radius of 6, a sea factor of 0.95, an altitude factor of 0.0035 and a wind factor of 0.25. Why: they are the numbers the original stores before the tunables are read.
#[test]
fn constructor_tunable_defaults_are_the_originals() {
    let s = WeatherSimulator::new();
    assert_eq!(s.cells_per_week(), 1);
    assert_eq!(s.sea_moderation_radius(), 6);
    assert_eq!(s.sea_moderation_factor().to_bits(), 1_064_514_355);
    assert_eq!(s.altitude_factor().to_bits(), 996_499_522);
    assert_eq!(s.wind_factor().to_bits(), 1_048_576_000);
    assert_eq!(s.base_humidity(), 0.5);
    assert_eq!(s.moisture_slope_factor(), 128.0);
    assert_eq!((s.value_184(), s.value_188()), (64, 15));
    assert_eq!(s.curvature_threshold(), 4.0);
    assert_eq!(s.wind_month(), 0xffff_ffff);
    assert_eq!(s.wind_turn_factor(), 0.25);
}

/// Behaviour: the wind defaults to 3 m/s along +X at the start, with the next wind (3, 0) too, while the season wind points along +Z. Why: the constructor stores these vectors, and the first season change copies the season wind over the current one.
#[test]
fn constructor_wind_defaults() {
    let s = WeatherSimulator::new();
    assert_eq!((s.wind_speed(), s.wind_dir_x(), s.wind_dir_z()), (3.0, 1.0, 0.0));
    assert_eq!((s.season_wind_speed(), s.season_wind_dir_x(), s.season_wind_dir_z()), (3.0, 0.0, 1.0));
    assert_eq!((s.prev_wind_speed(), s.prev_wind_dir_x(), s.prev_wind_dir_z()), (3.0, 1.0, 0.0));
    assert_eq!((s.next_wind_speed(), s.next_wind_dir_x(), s.next_wind_dir_z()), (3.0, 1.0, 0.0));
}

/// Behaviour: a world position maps to a weather cell by dividing by the cell width and truncating toward zero. Why: the original converts with a plain float-to-int conversion, so -5 m lands in cell 0 and -20 m in cell -1.
#[test]
fn position_to_cell_truncates_toward_zero() {
    let s = sim4();
    let (mut x, mut z) = (0, 0);
    WeatherSimulatorInterface::position_to_cell(&*s, 50.0, 33.9, &mut x, &mut z);
    assert_eq!((x, z), (3, 2));
    WeatherSimulatorInterface::position_to_cell(&*s, -5.0, -20.0, &mut x, &mut z);
    assert_eq!((x, z), (0, -1));
}

/// Behaviour: a cell index maps back to the world position of its corner, the index times the cell width. Why: the original multiplies each index by its axis' cell width.
#[test]
fn cell_to_position_multiplies_by_the_cell_width() {
    let s = sim4();
    s.set_cell_width_z_value(32.0);
    let (mut x, mut z) = (0.0, 0.0);
    WeatherSimulatorInterface::cell_to_position(&*s, 3, 2, &mut x, &mut z);
    assert_eq!((x, z), (48.0, 64.0));
}

/// Behaviour: the accessors answer the cell widths and counts. Why: other simulators size their own grids from these four values.
#[test]
fn cell_size_accessors_answer_the_stored_values() {
    let s = sim4();
    assert_eq!(WeatherSimulatorInterface::cell_width_x(&*s), 16.0);
    assert_eq!(WeatherSimulatorInterface::cell_width_z(&*s), 16.0);
    assert_eq!(WeatherSimulatorInterface::cell_count_x(&*s), 4);
    assert_eq!(WeatherSimulatorInterface::cell_count_z(&*s), 4);
}

/// Behaviour: converting a weather cell to a city cell multiplies the X index by the city cells per weather cell on both axes; the Z input is never read. Why: the original's body uses its first argument for both outputs, so a caller's Z has no effect.
#[test]
fn cell_to_standard_city_cell_uses_x_for_both_outputs() {
    let s = sim4();
    s.set_city_cells_per_cell_x(4);
    s.set_city_cells_per_cell_z(2);
    let (mut x, mut z) = (0, 0);
    WeatherSimulatorInterface::cell_to_standard_city_cell(&*s, 3, 9, &mut x, &mut z);
    assert_eq!((x, z), (12, 6));
}

/// Behaviour: converting a city cell to a weather cell divides each index by the city cells per weather cell, rounding down. Why: the original uses plain integer division per axis.
#[test]
fn standard_city_cell_to_cell_divides_per_axis() {
    let s = sim4();
    s.set_city_cells_per_cell_x(4);
    s.set_city_cells_per_cell_z(2);
    let (mut x, mut z) = (0, 0);
    WeatherSimulatorInterface::standard_city_cell_to_cell(&*s, 35, 9, &mut x, &mut z);
    assert_eq!((x, z), (8, 4));
}

/// Behaviour: before the simulator is initialised, the moisture at any position is 0. Why: the original returns 0 while its initialised flag is clear, instead of reading the empty map.
#[test]
fn moisture_value_is_zero_before_init() {
    let s = sim4();
    counting_moisture(&s);
    assert_eq!(WeatherSimulatorInterface::get_moisture_value(&*s, 20.0, 40.0), 0);
}

/// Behaviour: once initialised, the moisture at a position is the map byte of the cell holding it: the position times the inverse cell width, rounded down. Why: the original scales the position and takes the floor on each axis.
#[test]
fn moisture_value_reads_the_cell_under_the_position() {
    let s = sim4();
    counting_moisture(&s);
    s.set_initialized(true);
    // Cell (1, 2): 1 * 40 + 2 * 10 + 10 = 70.
    assert_eq!(WeatherSimulatorInterface::get_moisture_value(&*s, 20.0, 40.0), 70);
    // Cell (3, 0).
    assert_eq!(WeatherSimulatorInterface::get_moisture_value(&*s, 63.9, 0.0), 130);
}

/// Behaviour: a position exactly on a cell boundary belongs to the cell that starts there. Why: the original adds one when the scaled value equals the rounded candidate exactly, so 16 m is cell 1, not cell 0.
#[test]
fn moisture_value_on_a_cell_boundary_takes_the_next_cell() {
    let s = sim4();
    counting_moisture(&s);
    s.set_initialized(true);
    // Cell (1, 1): 40 + 10 + 10 = 60.
    assert_eq!(WeatherSimulatorInterface::get_moisture_value(&*s, 16.0, 16.0), 60);
}

/// Behaviour: positions outside the city are clamped: negative values to the first cell and values at or past the city size to the last. Why: the original clamps to 0 and to size minus 1 before scaling, so a query never reads outside the map.
#[test]
fn moisture_value_clamps_positions_to_the_city() {
    let s = sim4();
    counting_moisture(&s);
    s.set_initialized(true);
    assert_eq!(WeatherSimulatorInterface::get_moisture_value(&*s, -50.0, -1.0), 10);
    // Cell (3, 3): 120 + 30 + 10 = 160.
    assert_eq!(WeatherSimulatorInterface::get_moisture_value(&*s, 64.0, 1000.0), 160);
}

/// Behaviour: the moisture type is the moisture value divided by 16. Why: the original shifts the value right by 4, giving the 16 types the flora tables are indexed by.
#[test]
fn moisture_type_is_the_value_over_sixteen() {
    let s = sim4();
    s.set_initialized(true);
    s.moisture_map.borrow_mut()[2][1] = 200;
    s.moisture_map.borrow_mut()[0][0] = 15;
    assert_eq!(WeatherSimulatorInterface::get_moisture_type(&*s, 40.0, 20.0), 12);
    assert_eq!(WeatherSimulatorInterface::get_moisture_type(&*s, 1.0, 1.0), 0);
}

/// Behaviour: the moisture value map handed out is the simulator's own map, so a later change to the map shows through it. Why: the original returns a pointer to its map, and the flora and display code keep it.
#[test]
fn moisture_map_ptr_shares_the_map() {
    let s = sim4();
    let mut out = None;
    WeatherSimulatorInterface::get_moisture_value_map_ptr(&*s, &mut out);
    let shared = out.expect("the map");
    s.moisture_map.borrow_mut()[1][1] = 77;
    assert_eq!(shared.borrow()[1][1], 77);
}

/// Behaviour: the manual moisture brush writes the value times 1.275, rounded, into the variation of the cells in [x0, x1) by [z0, z1). Why: the original maps a 0-200 style value onto the byte range, and fills the half-open cell rectangle.
#[test]
fn manual_moisture_fills_the_half_open_rectangle() {
    let s = sim4();
    WeatherSimulatorInterface::set_manual_moisture_addition(&*s, 0.0, 0.0, 32.0, 32.0, 100.0);
    let v_st = s.st.borrow();
    let v = &v_st.moisture_variation;
    // 100 * 1.275 = 127.5, rounded to even: 128.
    for x in 0..4 {
        for z in 0..4 {
            let want = if x < 2 && z < 2 { 128 } else { 0 };
            assert_eq!(v[x][z], want, "cell ({x}, {z})");
        }
    }
}

/// Behaviour: a brush value below 0 is taken as 0. Why: the original clamps the value to 0 first.
#[test]
fn manual_moisture_clamps_a_negative_value_to_zero() {
    let s = sim4();
    s.st.borrow_mut().moisture_variation[0][0] = 99;
    WeatherSimulatorInterface::set_manual_moisture_addition(&*s, 0.0, 0.0, 32.0, 32.0, -40.0);
    assert_eq!(s.st.borrow().moisture_variation[0][0], 0);
}

/// Behaviour: a brush value of 255 stores the low byte of 255 * 1.275 = 325, which is 69. Why: the original rounds the clamped value to 325 and stores only the low byte, so the top of the range wraps.
#[test]
fn manual_moisture_stores_the_low_byte_of_the_scaled_value() {
    let s = sim4();
    WeatherSimulatorInterface::set_manual_moisture_addition(&*s, 0.0, 0.0, 16.0, 16.0, 255.0);
    assert_eq!(s.st.borrow().moisture_variation[0][0], 69);
    WeatherSimulatorInterface::set_manual_moisture_addition(&*s, 0.0, 0.0, 16.0, 16.0, 900.0);
    assert_eq!(s.st.borrow().moisture_variation[0][0], 69, "values above 255 are first clamped to 255");
}

/// Behaviour: a rectangle that starts before the city starts at cell 0, with its far end left as given. Why: the original only clamps the end to the grid when the start is not negative.
#[test]
fn manual_moisture_negative_start_begins_at_zero() {
    let s = sim4();
    WeatherSimulatorInterface::set_manual_moisture_addition(&*s, -40.0, -40.0, 32.0, 32.0, 100.0);
    let v_st = s.st.borrow();
    let v = &v_st.moisture_variation;
    assert_eq!((v[0][0], v[1][1], v[2][2]), (128, 128, 0));
}

/// Behaviour: a rectangle that reaches past the city ends at the last cell index, and that end is exclusive, so the last row and column stay untouched. Why: the original clamps the end to the cell count minus one and still loops with a strict less-than.
#[test]
fn manual_moisture_end_past_the_city_leaves_the_last_cell() {
    let s = sim4();
    WeatherSimulatorInterface::set_manual_moisture_addition(&*s, 0.0, 0.0, 1000.0, 1000.0, 100.0);
    let v_st = s.st.borrow();
    let v = &v_st.moisture_variation;
    assert_eq!(v[2][2], 128);
    assert_eq!(v[3][3], 0);
    assert_eq!(v[3][0], 0);
    assert_eq!(v[0][3], 0);
}

/// Behaviour: the ambient wind is the wind direction scaled to the wind speed, and the speed is the return value. Why: the original copies the direction into the caller's buffer and scales it by the speed.
#[test]
fn ambient_wind_scales_the_direction_by_the_speed() {
    let s = sim4();
    s.set_wind_speed(2.5);
    s.set_wind_dir_x(0.0);
    s.set_wind_dir_z(1.0);
    let mut out = [9.0f32; 2];
    assert_eq!(WeatherSimulatorInterface::get_ambient_wind(&*s, Some(&mut out)), 2.5);
    assert_eq!(out, [0.0, 2.5]);
}

/// Behaviour: asking for the wind speed without a buffer just returns the speed. Why: the original skips the copy when the output pointer is null.
#[test]
fn ambient_wind_without_a_buffer_returns_the_speed() {
    let s = sim4();
    s.set_wind_speed(4.0);
    assert_eq!(WeatherSimulatorInterface::get_ambient_wind(&*s, None), 4.0);
}

/// Behaviour: the wind at a cell is the ambient wind whatever the cell. Why: the original ignores the cell coordinates and forwards to the ambient wind.
#[test]
fn wind_at_cell_ignores_the_cell() {
    let s = sim4();
    s.set_wind_speed(3.0);
    s.set_wind_dir_x(1.0);
    s.set_wind_dir_z(0.0);
    let (mut a, mut b) = ([0.0f32; 2], [0.0f32; 2]);
    assert_eq!(WeatherSimulatorInterface::get_wind_at_cell(&*s, 0, 0, Some(&mut a)), 3.0);
    assert_eq!(WeatherSimulatorInterface::get_wind_at_cell(&*s, 3, 2, Some(&mut b)), 3.0);
    assert_eq!((a, b), ([3.0, 0.0], [3.0, 0.0]));
}

/// Behaviour: with a temperature radius of 0 or less, a temperature value is stored in its cell unchanged. Why: the original takes the direct-store branch when the radius is not positive.
#[test]
fn temperature_with_no_radius_is_stored_directly() {
    let s = sim4();
    s.st.borrow_mut().temperature_map[2][1] = 90;
    s.write_temperature_value(2, 1, 200);
    assert_eq!(s.st.borrow().temperature_map[2][1], 200);
    s.set_temperature_radius(-3);
    s.write_temperature_value(0, 3, 17);
    assert_eq!(s.st.borrow().temperature_map[0][3], 17);
}

/// Behaviour: with a radius of 1, the cells from x-1 up to but not including x+1, and the same in z, take the average of their old value and the new one. Why: the original blends a window of cells into the neighbours so the map stays smooth; the high edge of the window is excluded.
#[test]
fn temperature_with_a_radius_averages_a_window() {
    let s = sim4();
    s.set_temperature_radius(1);
    s.st.borrow_mut().temperature_map = grid(4, 100);
    s.write_temperature_value(1, 1, 200);
    let t_st = s.st.borrow();
    let t = &t_st.temperature_map;
    for x in 0..4 {
        for z in 0..4 {
            let want = if x <= 1 && z <= 1 { 150 } else { 100 };
            assert_eq!(t[x][z], want, "cell ({x}, {z})");
        }
    }
}

/// Behaviour: the averaging window is clipped at the map border. Why: the original skips window cells outside the grid, so a corner write changes only the cells that exist.
#[test]
fn temperature_window_is_clipped_at_the_border() {
    let s = sim4();
    s.set_temperature_radius(2);
    s.st.borrow_mut().temperature_map = grid(4, 100);
    s.write_temperature_value(0, 0, 0);
    let t_st = s.st.borrow();
    let t = &t_st.temperature_map;
    // The window covers x, z in [-2, 2): the cells 0 and 1 on each axis.
    assert_eq!((t[0][0], t[0][1], t[1][0], t[1][1]), (50, 50, 50, 50));
    assert_eq!((t[2][0], t[0][2], t[2][2]), (100, 100, 100));
}

/// Behaviour: the average of an odd sum rounds down. Why: the original adds the values and shifts the sum right by one.
#[test]
fn temperature_average_rounds_down() {
    let s = sim4();
    s.set_temperature_radius(1);
    s.st.borrow_mut().temperature_map = grid(4, 100);
    s.write_temperature_value(1, 1, 201);
    assert_eq!(s.st.borrow().temperature_map[1][1], 150);
}

/// Behaviour: a cell with no sea, no altitude and the default 3 m/s wind gets the ambient temperature minus the wind chill, mapped to a byte. Why: the original computes 20 + 273 - 3 * 0.125 - 273 = 19.625 degrees, then (19.625 + 15) * 4.25 = 147.16, which rounds to 147.
#[test]
fn cell_temperature_without_sea_or_altitude() {
    let s = sim4();
    flat_terrain(&s, 0.0);
    s.set_altitude_factor(0.01);
    s.set_wind_factor(0.125);
    s.simulate_cell_temperature(1, 2);
    assert_eq!(s.st.borrow().temperature_map[1][2], 147);
    assert_eq!(s.st.borrow().temperature_map[2][1], 0, "only the simulated cell is written");
}

/// Behaviour: a higher vertex is colder: 100 m of altitude at 0.01 degrees per metre removes one degree. Why: the original subtracts altitude times the altitude factor from the temperature: 18.625 degrees gives 142.9, which rounds to 143.
#[test]
fn cell_temperature_drops_with_altitude() {
    let s = sim4();
    flat_terrain(&s, 100.0);
    s.set_altitude_factor(0.01);
    s.set_wind_factor(0.125);
    s.simulate_cell_temperature(0, 0);
    assert_eq!(s.st.borrow().temperature_map[0][0], 143);
}

/// Behaviour: a cell flagged as moderated by the sea moves toward the sea temperature by the moderation factor. Why: the original adds (sea - ambient) * factor before the altitude and wind terms: 24 - 20 = 4, half of it is 2, giving 21.625 degrees and 156.
#[test]
fn cell_temperature_is_moderated_by_the_sea() {
    let s = sim4();
    flat_terrain(&s, 0.0);
    s.set_altitude_factor(0.01);
    s.set_wind_factor(0.125);
    s.set_sea_moderation_factor(0.5);
    s.st.borrow_mut().sea_moderation_flags[1][2] = true;
    s.simulate_cell_temperature(1, 2);
    s.simulate_cell_temperature(2, 2);
    let t_st = s.st.borrow();
    let t = &t_st.temperature_map;
    assert_eq!(t[1][2], 156);
    assert_eq!(t[2][2], 147, "an unflagged cell is not moderated");
}

/// Behaviour: a stronger wind cools the cell more. Why: the original subtracts wind speed times the wind factor: 7 * 0.125 = 0.875 gives 19.125 degrees and 145.
#[test]
fn cell_temperature_drops_with_wind() {
    let s = sim4();
    flat_terrain(&s, 0.0);
    s.set_altitude_factor(0.01);
    s.set_wind_factor(0.125);
    s.set_wind_speed(7.0);
    s.simulate_cell_temperature(0, 1);
    assert_eq!(s.st.borrow().temperature_map[0][1], 145);
}

/// Behaviour: a very cold cell is clamped to -15 degrees, which is byte 0. Why: the original limits the temperature to [-15, 45] before mapping it to a byte.
#[test]
fn cell_temperature_is_clamped_cold() {
    let s = sim4();
    flat_terrain(&s, 10_000.0);
    s.set_altitude_factor(0.01);
    s.st.borrow_mut().temperature_map = grid(4, 77);
    s.simulate_cell_temperature(3, 3);
    assert_eq!(s.st.borrow().temperature_map[3][3], 0);
}

/// Behaviour: a very hot cell is clamped to 45 degrees, which is byte 255. Why: the original limits the temperature to [-15, 45], and (45 + 15) * 4.25 = 255.
#[test]
fn cell_temperature_is_clamped_hot() {
    let s = sim4();
    flat_terrain(&s, 0.0);
    s.set_ambient_temperature(100.0);
    s.simulate_cell_temperature(3, 0);
    assert_eq!(s.st.borrow().temperature_map[3][0], 255);
}

/// Behaviour: with the default radius of 1, simulating a cell blends its value into the window instead of replacing the cell. Why: the original always writes through the radius-aware writer, so the cell and its low-side neighbours average with the old map.
#[test]
fn cell_temperature_goes_through_the_radius() {
    let s = sim4();
    flat_terrain(&s, 0.0);
    s.set_altitude_factor(0.01);
    s.set_wind_factor(0.125);
    s.set_temperature_radius(1);
    s.st.borrow_mut().temperature_map = grid(4, 100);
    s.simulate_cell_temperature(1, 1);
    let t_st = s.st.borrow();
    let t = &t_st.temperature_map;
    // (100 + 147) / 2 = 123 over the window x, z in [0, 2).
    assert_eq!((t[0][0], t[1][1], t[0][1]), (123, 123, 123));
    assert_eq!((t[2][2], t[2][1]), (100, 100));
}

/// Behaviour: only rects touching a city edge are kept, in their original order. Why: the original drops every water rect with left > 0, top > 0, right < size - 1 and bottom < size - 1, since only sea along the edge moderates the climate.
#[test]
fn water_rects_not_at_the_edge_are_dropped() {
    let s = WeatherSimulator::new();
    s.set_cell_count_x_value(8);
    s.set_cell_count_z_value(8);
    let mut v = vec![
        rect(0, 2, 3, 5),
        rect(2, 2, 5, 5),
        rect(3, 3, 7, 5),
        rect(3, 0, 5, 3),
        rect(2, 5, 4, 7),
        rect(1, 1, 4, 4),
    ];
    s.remove_water_that_is_not_at_city_edge(&mut v);
    assert_eq!(as_tuples(&v), vec![(0, 2, 3, 5), (3, 3, 7, 5), (3, 0, 5, 3), (2, 5, 4, 7)]);
}

/// Behaviour: a rect that stops one cell short of the far edge is not at the edge. Why: the original compares right and bottom with the cell count minus one, with greater-or-equal, so 6 is inside and 7 is at the edge on an 8-cell grid.
#[test]
fn water_rect_edge_test_is_at_count_minus_one() {
    let s = WeatherSimulator::new();
    s.set_cell_count_x_value(8);
    s.set_cell_count_z_value(8);
    let mut v = vec![rect(1, 1, 6, 6), rect(1, 1, 7, 6), rect(1, 1, 6, 7)];
    s.remove_water_that_is_not_at_city_edge(&mut v);
    assert_eq!(as_tuples(&v), vec![(1, 1, 7, 6), (1, 1, 6, 7)]);
}

/// Behaviour: when no rect touches an edge, the list becomes empty; an empty list stays empty. Why: the original rebuilds the list from the kept rects and replaces it when its size changed.
#[test]
fn water_rects_all_interior_gives_an_empty_list() {
    let s = WeatherSimulator::new();
    s.set_cell_count_x_value(8);
    s.set_cell_count_z_value(8);
    let mut v = vec![rect(2, 2, 4, 4), rect(3, 3, 5, 5)];
    s.remove_water_that_is_not_at_city_edge(&mut v);
    assert!(v.is_empty());
    s.remove_water_that_is_not_at_city_edge(&mut v);
    assert!(v.is_empty());
}

fn sea_sim8(radius: i32) -> Rc<WeatherSimulator> {
    let s = WeatherSimulator::new();
    s.set_cell_count_x_value(8);
    s.set_cell_count_z_value(8);
    s.set_sea_moderation_radius(radius);
    s.st.borrow_mut().sea_moderation_flags = vec![vec![false; 8]; 8];
    s
}

fn flagged(s: &WeatherSimulator) -> Vec<(usize, usize)> {
    let f_st = s.st.borrow();
    let f = &f_st.sea_moderation_flags;
    let mut v = Vec::new();
    for (x, row) in f.iter().enumerate() {
        for (z, on) in row.iter().enumerate() {
            if *on {
                v.push((x, z));
            }
        }
    }
    v
}

/// Behaviour: a water rect marks the cells around it, grown by the moderation radius on every side, inclusive on both ends. Why: the original flags every cell from left - radius to right + radius, and top - radius to bottom + radius.
#[test]
fn sea_moderation_grows_each_rect_by_the_radius() {
    let s = sea_sim8(1);
    s.calculate_sea_temperature_moderation(&[rect(3, 3, 4, 4)]);
    let got = flagged(&s);
    assert_eq!(got.len(), 16);
    assert!(got.iter().all(|&(x, z)| (2..=5).contains(&x) && (2..=5).contains(&z)));
}

/// Behaviour: the grown rect is clipped to the grid, up to the last index. Why: the original clamps to 0 below and to the cell count minus one above.
#[test]
fn sea_moderation_is_clipped_to_the_grid() {
    let s = sea_sim8(2);
    s.calculate_sea_temperature_moderation(&[rect(6, 6, 7, 7)]);
    let got = flagged(&s);
    assert_eq!(got.len(), 16);
    assert!(got.iter().all(|&(x, z)| (4..=7).contains(&x) && (4..=7).contains(&z)));
    let s = sea_sim8(1);
    s.calculate_sea_temperature_moderation(&[rect(0, 0, 1, 1)]);
    assert_eq!(flagged(&s).len(), 9);
}

/// Behaviour: the flags are cleared before the rects are applied, and with no rects nothing stays flagged. Why: the original clears the whole flag grid first, so last month's sea does not linger.
#[test]
fn sea_moderation_clears_old_flags() {
    let s = sea_sim8(1);
    s.st.borrow_mut().sea_moderation_flags[0][0] = true;
    s.st.borrow_mut().sea_moderation_flags[7][7] = true;
    s.calculate_sea_temperature_moderation(&[rect(3, 3, 4, 4)]);
    let f_st = s.st.borrow();
    let f = &f_st.sea_moderation_flags;
    assert!(!f[0][0] && !f[7][7]);
    drop(f_st);
    s.calculate_sea_temperature_moderation(&[]);
    assert!(flagged(&s).is_empty());
}

/// Behaviour: several rects add up their flags. Why: the original runs the fill once per rect on the same grid, without clearing in between.
#[test]
fn sea_moderation_unions_the_rects() {
    let s = sea_sim8(0);
    s.calculate_sea_temperature_moderation(&[rect(0, 0, 1, 1), rect(6, 6, 7, 7)]);
    let mut got = flagged(&s);
    got.sort_unstable();
    assert_eq!(got, vec![(0, 0), (0, 1), (1, 0), (1, 1), (6, 6), (6, 7), (7, 6), (7, 7)]);
}

/// Behaviour: a rect that lies entirely outside the grid flags cell (0, 0) only. Why: the original resets the rect to all zeros when it misses the grid and still runs the fill, which flags that one cell.
#[test]
fn sea_moderation_rect_off_the_grid_flags_the_origin() {
    let s = sea_sim8(1);
    s.calculate_sea_temperature_moderation(&[rect(100, 100, 101, 101)]);
    assert_eq!(flagged(&s), vec![(0, 0)]);
}

/// Behaviour: a moisture cell takes its moisture from the wind only on a crest: the smoothed ground curves down along
/// X or along Z, and the cell stands above the smoothed ground. A cell in a dip (below the smoothed ground) never does,
/// whichever way the ground curves.
/// Why: `WeatherSimulator::SimulateMoisture` computes `(0 > curvature_z | 0 > curvature_x) & altitude > smoothed`
/// (two `seta` results or-ed, then and-ed with the third); the original's own load -> save of the big city writes a moisture
/// map down to 61 that the port's map (every dip cell on the wind branch) did not reach.
#[test]
fn wind_exposure_needs_a_crest_above_the_smoothed_ground() {
    assert!(takes_wind_exposure(-1.0, 0.0, 10.0, 5.0));
    assert!(takes_wind_exposure(0.0, -1.0, 10.0, 5.0));
    assert!(!takes_wind_exposure(1.0, 1.0, 10.0, 5.0));
    assert!(!takes_wind_exposure(0.0, -1.0, 5.0, 10.0), "a dip curving down along Z");
    assert!(!takes_wind_exposure(-1.0, -1.0, 5.0, 10.0), "a dip curving down both ways");
}
