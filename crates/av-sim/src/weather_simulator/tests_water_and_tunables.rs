//! The weather simulator's water-area search, the tunable values read from the exemplar, the moisture variation walk, and the small filters and orderings the climate code relies on.
use super::*;
use ::av_lib::property::PropertyHelp;
use ::av_networks::fakes::{FakeTerrainInterface, Val};

fn rect_tuple(r: &IntRect) -> (i32, i32, i32, i32) {
    (r.left, r.top, r.right, r.bottom)
}

/// A terrain with sea level 10 where a position is water (altitude 0) when `water(x, z)` holds in metres, and land (altitude 100) elsewhere.
fn terrain(water: impl Fn(f32, f32) -> bool + 'static) -> Rc<dyn TerrainInterface> {
    let t = FakeTerrainInterface::new("terrain");
    t.ret("GetSeaLevel", 10.0f32);
    t.quiet("GetSeaLevel");
    t.quiet("GetAltitude");
    t.on("GetAltitude", move |c| {
        let x = f32::from_bits(u32::try_from(c.int(0)).unwrap());
        let z = f32::from_bits(u32::try_from(c.int(1)).unwrap());
        c.ret = Val::F32(if water(x, z) { 0.0 } else { 100.0 });
    });
    t as Rc<dyn TerrainInterface>
}

/// Runs the search on an 8 by 8 grid of 16 m cells with side limits 3 and 5.
fn search(t: &dyn TerrainInterface) -> (bool, Vec<(i32, i32, i32, i32)>) {
    let mut out = vec![IntRect { left: 9, top: 9, right: 9, bottom: 9 }];
    let ok = make_water_area_list(t, &mut out, 3, 5, 8, 8, 16, 16, None);
    (ok, out.iter().map(rect_tuple).collect())
}

/// Behaviour: a terrain that is all water gives one rect over the whole grid. Why: the original grows a run along X, then along Z while every next line still holds the run, and the ends are exclusive.
#[test]
fn all_water_is_one_rect() {
    let t = terrain(|_, _| true);
    assert_eq!(search(&*t), (true, vec![(0, 0, 8, 8)]));
}

/// Behaviour: with no water the list is empty, the answer is false, and any old content is cleared. Why: the original empties the output first and answers whether any rect was found.
#[test]
fn no_water_gives_an_empty_list() {
    let t = terrain(|_, _| false);
    assert_eq!(search(&*t), (false, vec![]));
}

/// Behaviour: a strip four cells wide along the whole Z side is one rect. Why: it is at least 3 on its short side and at least 5 on its long side (8), the sizes a water rect needs.
#[test]
fn a_long_strip_is_one_rect() {
    let t = terrain(|x, _| x < 4.0 * 16.0);
    assert_eq!(search(&*t), (true, vec![(0, 0, 4, 8)]));
}

/// Behaviour: a patch of 4 by 3 cells is too small and is dropped. Why: the original needs the short side at least 3 and the long side at least 5; the long side here is 4.
#[test]
fn a_patch_with_a_short_long_side_is_dropped() {
    let t = terrain(|x, z| x < 4.0 * 16.0 && z < 3.0 * 16.0);
    assert_eq!(search(&*t), (false, vec![]));
}

/// Behaviour: a patch of 5 by 3 cells is kept as one rect. Why: its sides are 3 and 5, exactly the minimum and the maximum limits.
#[test]
fn a_patch_at_the_size_limits_is_kept() {
    let t = terrain(|x, z| x < 5.0 * 16.0 && z < 3.0 * 16.0);
    assert_eq!(search(&*t), (true, vec![(0, 0, 5, 3)]));
}

/// Behaviour: the two side limits can be given in either order. Why: the original takes the smaller as the minimum and the larger as the maximum.
#[test]
fn side_limits_may_be_swapped() {
    let t = terrain(|x, z| x < 5.0 * 16.0 && z < 3.0 * 16.0);
    let mut out = Vec::new();
    assert!(make_water_area_list(&*t, &mut out, 5, 3, 8, 8, 16, 16, None));
    assert_eq!(out.iter().map(rect_tuple).collect::<Vec<_>>(), vec![(0, 0, 5, 3)]);
}

/// Behaviour: a patch away from the origin is found with its own corner. Why: the search scans the lines in order and starts a rect at the first free water cell, so the rect begins at x = 2, z = 4 and runs to the end of the grid in Z.
#[test]
fn an_offset_patch_is_found_where_it_is() {
    let t = terrain(|x, z| (2.0 * 16.0..7.0 * 16.0).contains(&x) && z >= 4.0 * 16.0);
    assert_eq!(search(&*t), (true, vec![(2, 4, 7, 8)]));
}

/// Behaviour: two separate patches give two rects, in the order the scan meets them. Why: the original marks the cells of each pushed rect as visited and goes on scanning, line by line along Z.
#[test]
fn separate_patches_give_separate_rects() {
    let t = terrain(|x, z| x < 5.0 * 16.0 && (z < 3.0 * 16.0 || (4.0 * 16.0..7.0 * 16.0).contains(&z)));
    assert_eq!(search(&*t), (true, vec![(0, 0, 5, 3), (0, 4, 5, 7)]));
}

/// Behaviour: a tie in a pair's count is decided by the direction's X, then Z. Why: the original sorts (count, (x, z)) pairs with the standard lexicographic order, so the wettest edge and then the lowest direction wins.
#[test]
fn pair_order_is_lexicographic() {
    assert!(pair_less(&(1, 5.0, 5.0), &(2, -9.0, -9.0)));
    assert!(!pair_less(&(2, -9.0, -9.0), &(1, 5.0, 5.0)));
    assert!(pair_less(&(3, -1.0, 7.0), &(3, 0.0, -7.0)));
    assert!(pair_less(&(3, 0.0, -1.0), &(3, 0.0, 1.0)));
    assert!(!pair_less(&(3, 0.0, 1.0), &(3, 0.0, 1.0)), "equal pairs are not ordered");
}

/// Behaviour: the original's rounding trick rounds to the nearest even integer. Why: it adds 12582912 so the float's low bits hold the rounded value, and the FPU rounds ties to even.
#[test]
fn magic_rounding_is_round_half_to_even() {
    let r = |f: f32| magic_bits(f) - 0x4b40_0000;
    assert_eq!((r(2.5), r(3.5), r(-2.5), r(147.15625), r(0.4)), (2, 4, -2, 147, 0));
}

/// Behaviour: the [1 4 6 4 1] filter keeps a flat area flat and spreads a spike with the weights 1, 4, 6, 4, 1 over 16. Why: the original blurs the moisture with these weights, plus 8 and a shift by 4 so the result rounds to nearest.
#[test]
fn five_tap_blur_weights() {
    assert_eq!(blur5(&[16, 16, 16, 16, 16], 0), 16);
    assert_eq!(blur5(&[0, 0, 16, 0, 0], 0), 6);
    assert_eq!(blur5(&[0, 16, 0, 0, 0], 0), 4);
    assert_eq!(blur5(&[16, 0, 0, 0, 0], 0), 1);
    assert_eq!(blur5(&[255, 255, 255, 255, 255], 0), 255);
}

/// Behaviour: the three-point edge mirror copies cell 2 to cell 0 and the second-last cell past the end. Why: the original reflects the line at both ends before the [1 2 1] blur so the border cells have neighbours.
#[test]
fn float_edges_are_mirrored() {
    let mut b = [0.0f32, 1.0, 2.0, 3.0, 4.0, 0.0];
    mirror_edges_f32(&mut b, 4);
    assert_eq!(b, [2.0, 1.0, 2.0, 3.0, 4.0, 3.0]);
}

/// Behaviour: the five-point edge mirror fills two cells on each side from the cells inside. Why: the original reflects the line at both ends before the [1 4 6 4 1] blur.
#[test]
fn byte_edges_are_mirrored() {
    let mut b = [0u8, 0, 10, 20, 30, 40, 0, 0];
    mirror_edges_u8(&mut b, 4);
    assert_eq!(b, [30, 20, 10, 20, 30, 40, 30, 20]);
}

fn variation_sim(nx: i32, nz: i32) -> Rc<WeatherSimulator> {
    let s = WeatherSimulator::new();
    s.set_cell_count_x_value(nx);
    s.set_cell_count_z_value(nz);
    s.st.borrow_mut().moisture_variation = vec![vec![0; usize::try_from(nz).unwrap()]; usize::try_from(nx).unwrap()];
    s
}

/// Behaviour: when the lower and upper bounds are equal, every cell takes that value. Why: the original clamps each step of the random walk to [lo, hi].
#[test]
fn variation_with_equal_bounds_is_flat() {
    let s = variation_sim(3, 2);
    s.generate_moisture_variation_from(80, 80);
    assert!(s.st.borrow().moisture_variation.iter().flatten().all(|&v| v == 80));
}

/// Behaviour: every generated cell stays inside the bounds. Why: the original clamps the walk to the region's water preference range, 60 to 100 by default.
#[test]
fn variation_stays_inside_the_bounds() {
    let s = variation_sim(8, 8);
    s.generate_moisture_variation_from(60, 100);
    assert!(s.st.borrow().moisture_variation.iter().flatten().all(|&v| (60..=100).contains(&v)));
}

/// Behaviour: the walk starts from the middle of the range and the first cell is within 10 of it. Why: the original starts at (lo + hi) / 2 and adds a Gaussian step in [-10, 10].
#[test]
fn variation_first_cell_is_near_the_middle() {
    let s = variation_sim(4, 4);
    s.generate_moisture_variation_from(60, 100);
    let first = s.st.borrow().moisture_variation[0][0];
    assert!((70..=90).contains(&first), "{first}");
}

/// Behaviour: two simulators whose generators hold the same seed generate the same map. Why: the walk draws only from the simulator's own generator; a new simulator seeds it from the clock (seed -1), so the test seeds both explicitly.
#[test]
fn variation_is_reproducible() {
    let a = variation_sim(6, 5);
    let b = variation_sim(6, 5);
    a.st.borrow_mut().random.seed(1234);
    b.st.borrow_mut().random.seed(1234);
    a.generate_moisture_variation_from(60, 100);
    b.generate_moisture_variation_from(60, 100);
    assert_eq!(a.st.borrow().moisture_variation, b.st.borrow().moisture_variation);
}

/// Behaviour: only cells of the cell-count rectangle are generated. Why: the original loops over the cell counts, so a larger grid keeps its extra cells untouched.
#[test]
fn variation_covers_only_the_cell_counts() {
    let s = variation_sim(2, 2);
    s.st.borrow_mut().moisture_variation = vec![vec![7; 3]; 3];
    s.generate_moisture_variation_from(80, 80);
    let v_st = s.st.borrow();
    let v = &v_st.moisture_variation;
    assert_eq!((v[0][0], v[1][1]), (80, 80));
    assert_eq!((v[2][0], v[0][2], v[2][2]), (7, 7, 7));
}

struct TuningOnly(Rc<dyn ResExemplarInterface>, PersistResourceKey);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for TuningOnly {
    fn get_resource(&self, k: &PersistResourceKey, _iid: u32) -> Option<framework::DynObj> {
        (*k == self.1).then(|| framework::answer!(dyn ResExemplarInterface, self.0.clone()))
    }
    fn db_segment_keys(&self, _s: u32) -> Option<Vec<PersistResourceKey>> {
        None
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn find_db_segment_for_key(&self, _: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!()
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn for<'a> Fn(&'a PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_new_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn get_private_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn register_db_segment_back(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
    fn save_resource(
        &self,
        _: &Rc<dyn PersistResourceInterface>,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        unreachable!()
    }
    fn test_for_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn unregister_db_segment(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
}

/// Reads the tunables of a new simulator from an exemplar that holds the given properties, and returns the simulator.
fn tuned(key: PersistResourceKey, set: impl Fn(&dyn PropertyHolderInterface)) -> Rc<WeatherSimulator> {
    let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    set(&*ex.as_isc_property_holder().expect("the exemplar's property holder"));
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(TuningOnly(ex, key))))));
    let s = WeatherSimulator::new();
    s.read_simulator_tunable_values();
    ctx().set_rm(None);
    s
}

fn int(h: &dyn PropertyHolderInterface, id: u32, v: i32) {
    PropertyHelp::set_property_value_sint32(h, id, v);
}

fn float(h: &dyn PropertyHolderInterface, id: u32, v: f32) {
    PropertyHelp::set_property_value_float32(h, id, v);
}

/// Behaviour: the tunables exemplar replaces the defaults: weeks per cycle, the temperature radius, the sea and ambient temperatures, the moderation radius and factor, and the altitude and wind factors. Why: the original reads these 0xa7607d70-and-up properties from the tunables exemplar.
#[test]
fn tunables_replace_the_climate_defaults() {
    let s = tuned(TUNABLES_KEY, |h| {
        int(h, 0xa760_7d70, 5);
        int(h, 0xa760_7d71, 6);
        int(h, 0xa760_7d72, 3);
        float(h, 0xa760_7d73, 30.0);
        float(h, 0xa760_7d74, 0.25);
        float(h, 0xa760_7d75, 0.75);
        int(h, 0xa760_7d76, 9);
        float(h, 0xa760_7d77, 0.4);
        float(h, 0xa760_7d78, 0.5);
        float(h, 0xa760_7d79, 0.125);
    });
    assert_eq!((s.weeks_per_cycle(), s.weeks_per_cycle_2(), s.temperature_radius()), (5, 6, 3));
    assert_eq!((s.sea_temperature(), s.temperature_param_8c(), s.temperature_param_90()), (30.0, 0.25, 0.75));
    assert_eq!((s.sea_moderation_radius(), s.sea_moderation_factor()), (9, 0.4));
    assert_eq!((s.altitude_factor(), s.wind_factor()), (0.5, 0.125));
}

/// Behaviour: the season wind and the humidity values come from the exemplar too. Why: the original reads the wind speed and direction and the three humidity numbers from the same tunables.
#[test]
fn tunables_replace_the_wind_and_humidity_defaults() {
    let s = tuned(TUNABLES_KEY, |h| {
        float(h, 0xa760_7d86, 5.0);
        float(h, 0xa760_7d87, 0.5);
        float(h, 0xa760_7d88, 0.25);
        float(h, 0xa760_7d7a, 0.75);
        float(h, 0xa760_7d7b, 0.625);
        float(h, 0xa760_7d7c, 0.125);
        float(h, 0xa760_7d7e, 0.5);
        float(h, 0xa760_7d7f, 8.0);
    });
    assert_eq!((s.season_wind_speed(), s.season_wind_dir_x(), s.season_wind_dir_z()), (5.0, 0.5, 0.25));
    assert_eq!((s.base_humidity(), s.humidity_param_170(), s.humidity_param_174()), (0.75, 0.625, 0.125));
    assert_eq!((s.moisture_param_17c(), s.curvature_threshold()), (0.5, 8.0));
}

/// Behaviour: the moisture slope factor read from the exemplar is multiplied by 255. Why: the exemplar holds the slope as a fraction of the byte range, and the original scales it once when it is present.
#[test]
fn tunable_slope_factor_is_scaled_by_255() {
    let s = tuned(TUNABLES_KEY, |h| float(h, 0xa760_7d7d, 0.5));
    assert_eq!(s.moisture_slope_factor(), 127.5);
}

/// Behaviour: with no slope property the constructor's 128 is kept unscaled. Why: the original scales only when the property was read.
#[test]
fn missing_slope_factor_keeps_the_default() {
    let s = tuned(TUNABLES_KEY, |h| int(h, 0xa760_7d70, 4));
    assert_eq!(s.moisture_slope_factor(), 128.0);
}

/// Behaviour: the wind turn factor is read as degrees and turned into half the tangent of half-degrees-in-radians. Why: the original computes tan(degrees * 0.008726646) * 0.5, so 45 degrees gives about 0.2071.
#[test]
fn tunable_wind_turn_is_a_half_tangent() {
    let s = tuned(TUNABLES_KEY, |h| float(h, 0xa760_7d89, 45.0));
    assert!((s.wind_turn_factor() - 0.207_106_78).abs() < 1e-5, "{}", s.wind_turn_factor());
}

/// Behaviour: a zero or negative number of weeks per cycle becomes 1. Why: the original raises both week counts to 1, because they divide the cell count.
#[test]
fn weeks_per_cycle_is_at_least_one() {
    let s = tuned(TUNABLES_KEY, |h| {
        int(h, 0xa760_7d70, 0);
        int(h, 0xa760_7d71, -4);
    });
    assert_eq!((s.weeks_per_cycle(), s.weeks_per_cycle_2()), (1, 1));
}

/// Behaviour: the temperature amplitude and the humidity amplitude are limited to [0, 1], and a negative sea factor becomes 0. Why: the original clamps these tunables after reading them.
#[test]
fn tunable_clamps() {
    let s = tuned(TUNABLES_KEY, |h| {
        float(h, 0xa760_7d74, 1.5);
        float(h, 0xa760_7d7b, -0.25);
        float(h, 0xa760_7d77, -2.0);
    });
    assert_eq!(s.temperature_param_8c(), 1.0);
    assert_eq!(s.humidity_param_170(), 0.0);
    assert_eq!(s.sea_moderation_factor(), 0.0);
    let s = tuned(TUNABLES_KEY, |h| {
        float(h, 0xa760_7d74, -0.5);
        float(h, 0xa760_7d7b, 3.0);
    });
    assert_eq!(s.temperature_param_8c(), 0.0);
    assert_eq!(s.humidity_param_170(), 1.0);
}

/// Behaviour: when the tunables exemplar is not found, every default stays. Why: the original returns before reading anything when the resource lookup fails.
#[test]
fn missing_exemplar_keeps_the_defaults() {
    let other = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    let s = tuned(other, |h| int(h, 0xa760_7d70, 5));
    assert_eq!(s.weeks_per_cycle(), 8);
    assert_eq!(s.sea_temperature(), 24.0);
}

/// Behaviour: properties the exemplar lacks leave their fields alone. Why: the original's property reader leaves the output untouched when the property is absent.
#[test]
fn absent_properties_keep_their_defaults() {
    let s = tuned(TUNABLES_KEY, |h| int(h, 0xa760_7d70, 5));
    assert_eq!(s.weeks_per_cycle(), 5);
    assert_eq!(s.weeks_per_cycle_2(), 8);
    assert_eq!(s.temperature_radius(), 1);
    assert_eq!(s.altitude_factor().to_bits(), 996_499_522);
}

/// Behaviour: a city wider than 256 cells is searched whole: all water over 300 by 300 cells is one rect over all of it.
/// Why: the visited flags were a fixed 256 x 256 array, so a cell past column 255 panicked.
#[test]
fn all_water_over_300_cells_is_one_rect() {
    let t = terrain(|_, _| true);
    let mut out = Vec::new();
    assert!(make_water_area_list(&*t, &mut out, 3, 5, 300, 300, 16, 16, None));
    assert_eq!(out.iter().map(rect_tuple).collect::<Vec<_>>(), vec![(0, 0, 300, 300)]);
}

/// Behaviour: water only around cell (300, 300) is found there and nowhere else, and the rect keeps its coordinates.
#[test]
fn water_around_cell_300_300_is_found_there() {
    let t = terrain(|x, z| (4800.0..4880.0).contains(&x) && (4800.0..4880.0).contains(&z));
    let mut out = Vec::new();
    assert!(make_water_area_list(&*t, &mut out, 3, 5, 320, 320, 16, 16, None));
    assert_eq!(out.iter().map(rect_tuple).collect::<Vec<_>>(), vec![(300, 300, 305, 305)]);
}
