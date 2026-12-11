//! T4.7: a neighbouring tile's bridge is clipped against that tile's own water and ground, and its network pieces
//! read that tile's water, while the tile's occupants are placed.
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{FakeTerrainInterface, FakeTerrainMapInterface, Object};
use av_lib::placement_scene::{PlacementScene, with_scene};

use crate::network_occupant::{DrawWaterQuery, SlTerrain};

/// A tile terrain whose water level at (x, z) is `x + z` metres above `base` and whose ground at vertex (x, z) is
/// `x * 10 + z` metres above `base`; it records which corners were asked.
struct TileGround {
    base: f32,
    water_shown: bool,
    asked: RefCell<Vec<(f32, f32)>>,
}

impl TileGround {
    fn new(base: f32, water_shown: bool) -> Rc<TileGround> {
        Rc::new(TileGround { base, water_shown, asked: RefCell::new(Vec::new()) })
    }
}

impl Object for TileGround {}
impl FakeTerrainMapInterface for TileGround {
    fn get_water_level_xz(&self, x: f32, z: f32) -> f32 {
        self.asked.borrow_mut().push((x, z));
        self.base + x + z
    }
    fn get_altitude_at_vertex(&self, x: i32, z: i32) -> f32 {
        self.asked.borrow_mut().push((x as f32, z as f32));
        self.base + (x * 10 + z) as f32
    }
}
impl FakeTerrainInterface for TileGround {
    fn get_water_surface_display_state(&self) -> bool {
        self.water_shown
    }
}

fn scene(terrain: &Rc<TileGround>) -> Rc<PlacementScene> {
    Rc::new(PlacementScene { terrain: terrain.clone(), overlays: [None, None, None, None], night: false })
}

/// Behaviour: inside a placement scene a clipped prebuilt piece over cell (2, 3) is cut at the lowest water level
/// of the tile's own terrain at the cell's four corners (32..48, 48..64 metres), and the network pieces' water
/// queries answer the same terrain; over a tile that shows no water the cut is the lowest ground at the cell's
/// four vertices.
/// Why: a neighbouring city's bridge stands on that city's river; cut against the open city's terrain, at an
/// unrelated spot of another map, it would lose its piers or float over the water.
#[test]
fn bridge_clips_against_tile_terrain() {
    let wet = TileGround::new(250.0, true);
    let (floor, level, shown) = with_scene(scene(&wet), || {
        (super::clip_floor(2, 3), SlTerrain.water_level(40.0, 50.0), SlTerrain.water_surface_display_state())
    });
    assert_eq!(floor, 250.0 + 32.0 + 48.0, "the lowest of the tile's four water corners");
    assert_eq!(wet.asked.borrow()[..4], [(32.0, 48.0), (48.0, 48.0), (48.0, 64.0), (32.0, 64.0)]);
    assert_eq!(level, 250.0 + 90.0, "a network piece reads the tile's water");
    assert!(shown);

    let dry = TileGround::new(100.0, false);
    let floor = with_scene(scene(&dry), || super::clip_floor(2, 3));
    assert_eq!(floor, 100.0 + 23.0, "the lowest of the tile's four ground vertices");
    assert_eq!(*dry.asked.borrow(), [(2.0, 3.0), (3.0, 3.0), (3.0, 4.0), (2.0, 4.0)]);
}
