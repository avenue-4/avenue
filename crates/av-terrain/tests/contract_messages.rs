//! Contract tests of the terrain classes' message subscriptions, through the test facade only
//! (docs/CONTRACT-TESTS.md).

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{World, original};

const CLSID_SURFACE_WATER: u32 = 0x0b8d_a7db;

/// A 4 x 4 city that is not established and has no simulator (what Init and Shutdown ask it).
struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn get_established(&self) -> bool {
        false
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        None
    }
    fn cell_count_x(&self) -> i32 {
        4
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
    fn size_x(&self) -> f32 {
        64.0
    }
    fn size_z(&self) -> f32 {
        64.0
    }
}

/// A 4 x 4 cell terrain (5 x 5 vertices) under the sea: what the surface water's Init reads
/// through TerrainInterface (the vertex stride, the counts, the sea level and the altitudes).
struct Terrain;
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn cell_count_x(&self) -> i32 {
        4
    }
    fn cell_count_z(&self) -> i32 {
        4
    }
    fn get_vert_index(&self, x: i32, z: i32) -> i32 {
        z * 5 + x
    }
    fn get_sea_level(&self) -> f32 {
        250.0
    }
    fn get_altitude_by_index(&self, _i: i32) -> f32 {
        200.0
    }
}
impl FakeTerrainInterface for Terrain {}

/// Init subscribes to `SL::spMS2` for the message IDs `0x26d31ec1`, `0x26d31ec4`, `0x26d31ec5`, `0x89d3e9f3`, `0x99ef1142` and `0x99ef1143` (the set is reported in ascending order); Shutdown removes all six.
/// The city's post-init and the network and occupant messages make the surface water recompute its bodies of water; a lost subscription leaves water where a road or a pole went.
#[test]
fn surface_water_subscribes_its_six_messages_and_drops_them() {
    let init = original!(
        "cSTESurfaceWater::Init",
        "AddNotification 0x26d31ec1, 0x26d31ec4, 0x26d31ec5, 0x89d3e9f3, 0x99ef1142, 0x99ef1143"
    );
    let shutdown = original!("cSTESurfaceWater::Shutdown", "RemoveNotification of the six");
    let w = World::builder().classes(av_terrain::CLASSES).city(Rc::new(City)).terrain(Rc::new(Terrain)).bus().build();
    let sw = w.create::<dyn SurfaceWaterInterface>(CLSID_SURFACE_WATER).expect("cSTESurfaceWater");
    assert_eq!(w.subscriptions(&sw), [] as [u32; 0]);
    assert!(sw.init(), "{init}");
    assert_eq!(
        w.subscriptions(&sw),
        vec![0x26d3_1ec1, 0x26d3_1ec4, 0x26d3_1ec5, 0x89d3_e9f3, 0x99ef_1142, 0x99ef_1143],
        "{init}"
    );
    assert!(sw.shutdown(), "{shutdown}");
    assert!(w.subscriptions(&sw).is_empty(), "{shutdown}");
}
