//! The flora simulator's elevation index and propagation score, driven by a fake terrain and a real weather simulator.
use super::*;
use ::av_networks::fakes::FakeTerrainInterface;

struct Clean;

fn reset() {
    global_init();
    STATIC_FLORA_DATA_MAP.with(|m| m.borrow_mut().clear());
}

impl Clean {
    fn new() -> Clean {
        reset();
        Clean
    }
}

impl Drop for Clean {
    fn drop(&mut self) {
        reset();
    }
}

/// A simulator over a flat terrain with the sea at 10 m and every altitude `alt`, an elevation scale of 1 index per metre, and a 4 by 4 weather grid of 16 m cells where cell (1, 1) holds moisture 200 (type 12).
fn sim(alt: f32) -> Rc<FloraSimulator> {
    let s = FloraSimulator::new();
    let t = FakeTerrainInterface::new("terrain");
    t.ret("GetSeaLevel", 10.0f32);
    t.ret("GetAltitude", alt);
    t.quiet("GetSeaLevel");
    t.quiet("GetAltitude");
    *s.terrain.borrow_mut() = Some(t as Rc<dyn TerrainInterface>);
    s.set_elevation_scale(1.0);
    let w = crate::weather_simulator::WeatherSimulator::new();
    w.set_initialized(true);
    w.set_city_size_x(64.0);
    w.set_city_size_z(64.0);
    w.set_inv_cell_width_x(0.0625);
    w.set_inv_cell_width_z(0.0625);
    *w.moisture_map.borrow_mut() = vec![vec![0; 4]; 4];
    w.moisture_map.borrow_mut()[1][1] = 200;
    *s.weather_sim.borrow_mut() = Some(w as Rc<dyn WeatherSimulatorInterface>);
    s
}

fn add_type(s: &FloraSimulator, key: u32, inverted: bool) {
    let mut d = StaticFloraData::new();
    d.flora_type = key;
    d.elevation_inverted = u8::from(inverted);
    d.table[3][12] = 204;
    d.table[0][12] = 51;
    s.add_static_flora_data_rc(&Rc::new(d));
}

/// Behaviour: the elevation index of a position is the height of the terrain there above the sea, scaled and floored. Why: the original asks the terrain for the altitude and the sea level and floors (altitude - sea) times the scale: 13.5 - 10 = 3.5 gives 3.
#[test]
fn elevation_index_of_a_position() {
    let s = sim(13.5);
    assert_eq!(s.get_elevation_index(20.0, 20.0, false), 3);
}

/// Behaviour: with the inversion flag the index counts depth below the sea instead, so land above the sea gets 0. Why: the original swaps the subtraction for inverted types.
#[test]
fn elevation_index_inverted_over_land_is_zero() {
    let s = sim(13.5);
    assert_eq!(s.get_elevation_index(20.0, 20.0, true), 0);
    let s = sim(6.5);
    assert_eq!(s.get_elevation_index(20.0, 20.0, true), 3);
}

/// Behaviour: the propagation score is the table byte at [elevation index][moisture type] divided by 255. Why: the original reads the type's 16 by 16 table with the weather's moisture type and the position's elevation index: moisture 200 is type 12, 3.5 m above the sea is index 3, and the byte 204 is a score of 0.8.
#[test]
fn propagation_score_reads_the_table() {
    let _c = Clean::new();
    let s = sim(13.5);
    add_type(&s, 0x100, false);
    let score = s.get_propagation_score_for_flora(0x100, 20.0, 20.0);
    assert!((score - 0.8).abs() < 1e-6, "{score}");
}

/// Behaviour: an inverted type reads its table by depth, so the same spot uses elevation row 0. Why: the original passes the type's inversion flag to the elevation index.
#[test]
fn propagation_score_of_an_inverted_type_uses_depth() {
    let _c = Clean::new();
    let s = sim(13.5);
    add_type(&s, 0x100, true);
    let score = s.get_propagation_score_for_flora(0x100, 20.0, 20.0);
    assert!((score - 0.2).abs() < 1e-6, "{score}");
}

/// Behaviour: a place with another moisture type reads another column. Why: the table is indexed by the moisture type of the position; the dry corner is type 0, where this table holds 0.
#[test]
fn propagation_score_depends_on_the_moisture() {
    let _c = Clean::new();
    let s = sim(13.5);
    add_type(&s, 0x100, false);
    assert_eq!(s.get_propagation_score_for_flora(0x100, 60.0, 60.0), 0.0);
}

/// Behaviour: an unknown flora type scores 0. Why: the original returns 0 when the type is not in the static data map.
#[test]
fn propagation_score_of_an_unknown_type_is_zero() {
    let _c = Clean::new();
    let s = sim(13.5);
    assert_eq!(s.get_propagation_score_for_flora(0x999, 20.0, 20.0), 0.0);
}
