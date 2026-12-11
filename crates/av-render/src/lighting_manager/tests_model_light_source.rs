//! T4.5: a model of a neighbouring city's tile is lit with the normals of that tile's own terrain, clamped to the
//! tile's size, never with the open city's terrain map.
use super::*;
use av_iface::{FakeModelInstanceInterface, FakeTerrainMapInterface};

/// A terrain map that answers one normal everywhere and records where it was asked.
struct Normals {
    normal: Vector3,
    asked: RefCell<Vec<(f32, f32)>>,
}

impl Normals {
    fn new(normal: Vector3) -> Rc<Normals> {
        Rc::new(Normals { normal, asked: RefCell::new(Vec::new()) })
    }
}

impl Object for Normals {}
impl FakeTerrainMapInterface for Normals {
    fn get_lerped_normal(&self, x: f32, z: f32, out: &mut Vector3) {
        self.asked.borrow_mut().push((x, z));
        *out = self.normal;
    }
}

/// A small model (under 50 metres across) whose world bounds are centred on `(x, z)`, owned by nothing.
struct Model {
    centre: (f32, f32),
}

impl Object for Model {}
impl FakeModelInstanceInterface for Model {
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        None
    }
    fn get_world_bounds(&self, out: &mut BoundingBox) {
        let (x, z) = self.centre;
        out.min = Vector3 { x: x - 4.0, y: 0.0, z: z - 4.0 };
        out.max = Vector3 { x: x + 4.0, y: 10.0, z: z + 4.0 };
    }
}

/// A lighting manager over a 256-metre city whose terrain map is `city`.
fn manager(city: &Rc<Normals>) -> LightingManager {
    let lm = LightingManager::blank();
    *lm.terrain_map.borrow_mut() = Some(city.clone() as Rc<dyn TerrainMapInterface>);
    {
        let mut st = lm.st.borrow_mut();
        st.size_x = 256.0;
        st.size_z = 256.0;
        st.hill_shadows = false;
    }
    lm
}

const FLAT: Vector3 = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
const SLOPE: Vector3 = Vector3 { x: 0.6, y: 0.8, z: 0.0 };

/// Behaviour: inside [`LightingManager::with_model_light_source`] the normal under a model comes from the tile's
/// terrain, at the model's own position clamped to the tile's size (a 1024-metre tile keeps x = 800), and the open
/// city's terrain map is not asked. Outside the scope the open city's map answers again, clamped to the city's size.
/// Why: a neighbouring city's buildings stand on that city's slopes; lighting them with the open city's normals,
/// clamped to its edge, shaded every neighbour building like the open city's border cells.
#[test]
fn model_light_uses_tile_normals() {
    let city = Normals::new(FLAT);
    let tile = Normals::new(SLOPE);
    let lm = manager(&city);
    let model = Model { centre: (800.0, 300.0) };

    let mut lit_tile = Vector3::default();
    let source = TerrainLightSource { normals: tile.clone(), size: [1024.0, 1024.0] };
    LightingManager::with_model_light_source(source, || lm.get_model_light_impl(&model, &mut lit_tile));
    assert_eq!(*tile.asked.borrow(), [(800.0, 300.0)], "the tile's terrain answers at the model's position");
    assert!(city.asked.borrow().is_empty(), "the open city's terrain map is not asked inside the scope");

    let mut lit_city = Vector3::default();
    lm.get_model_light_impl(&model, &mut lit_city);
    assert_eq!(tile.asked.borrow().len(), 1, "the scope is gone once it returns");
    let clamped = (f64::from(256.0f32) + -0.001) as f32;
    assert_eq!(*city.asked.borrow(), [(clamped, clamped)], "outside the scope the city's map answers, clamped");

    let expected_tile = {
        let mut out = Vector3::default();
        let flat_city = Normals::new(SLOPE);
        let check = manager(&flat_city);
        check.get_model_light_impl(&Model { centre: (100.0, 100.0) }, &mut out);
        out
    };
    assert_eq!(lit_tile, expected_tile, "the light is the colour of the tile's normal");
}

/// Behaviour: with hill shadows on, a model of a tile is lit as flat, unshadowed ground and the open city's shadow
/// grid is not read; a panic inside the scope still puts the open city's terrain back.
/// Why: the hill shadow grid covers only the open city; a tile model inside its bounds by coincidence of position
/// would take the shadow of an unrelated hill.
#[test]
fn tile_models_skip_the_city_hill_shadows_and_the_scope_survives_a_panic() {
    let city = Normals::new(FLAT);
    let tile = Normals::new(SLOPE);
    let lm = manager(&city);
    lm.st.borrow_mut().hill_shadows = true;
    let model = Model { centre: (100.0, 100.0) };
    let mut out = Vector3::default();
    let source = TerrainLightSource { normals: tile.clone(), size: [1024.0, 1024.0] };
    LightingManager::with_model_light_source(source.clone(), || lm.get_model_light_impl(&model, &mut out));
    assert!(tile.asked.borrow().is_empty() && city.asked.borrow().is_empty());

    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        LightingManager::with_model_light_source(source, || panic!("inside the scope"));
    }));
    assert!(caught.is_err());
    lm.st.borrow_mut().hill_shadows = false;
    lm.get_model_light_impl(&model, &mut out);
    assert_eq!(city.asked.borrow().len(), 1, "after the panic the open city's terrain answers again");
    assert!(tile.asked.borrow().is_empty());
}

/// A flat tile terrain: every vertex at `altitude`.
struct FlatTile {
    altitude: f32,
}

impl Object for FlatTile {}
impl FakeTerrainMapInterface for FlatTile {
    fn get_altitudes(&self, _: &GridRect<i32>, out: &mut [f32], _: i64, _: i64) {
        out.fill(self.altitude);
    }
}

/// Behaviour: at night, a shadow drawn on a neighbouring city's tile (inside its terrain frame) takes the open city's
/// night fade, `1 - night_shadow_fade`, and reads the hill shadows of the tile's own terrain: a deep crest of the open
/// city's at the same local position does not black it out. Outside the frame the open city's grid answers again.
/// Why: a neighbour's tree and building shadows must fade at night exactly as the open city's do; read from the open
/// city's grid they took the darkness of an unrelated hill.
#[test]
fn tile_shadows_fade_at_night_over_the_tile_terrain() {
    let city = Normals::new(FLAT);
    let lm = manager(&city);
    {
        let mut st = lm.st.borrow_mut();
        st.hill_shadows = true;
        st.night_factor = 1.0;
        st.cell_width = 16.0;
        st.inv_cell_width = 1.0 / 16.0;
        st.sun = Vector3 { x: 0.3, y: 0.8, z: 0.5 };
        (st.stride_x, st.stride_z, st.index_offset) = (1, 17, 0);
        st.heights = vec![0.0; 17 * 17];
        st.shadow_heights = vec![0.0; 17 * 17];
        st.shadow_heights[2 * 17 + 2] = 500.0;
    }
    let at = Vector2 { x: 40.0, y: 40.0 };
    assert_eq!(lm.get_shadow_strength_from_location(&at), 0.0, "the open city's deep crest blacks its shadow out");
    let frame = TileTerrainFrame {
        terrain: Rc::new(FlatTile { altitude: 300.0 }),
        verts: [17, 17],
        offset: [256.0, 0.0],
        rotation: 0,
    };
    let night = 1.0 - tuning().night_shadow_fade;
    let strength = LightingManager::with_tile_terrain_frame(frame, || lm.get_shadow_strength_from_location(&at));
    assert_eq!(strength, night, "the tile's flat ground fades the shadow as the open city's night does");
    assert_eq!(lm.get_shadow_strength_from_location(&at), 0.0, "outside the frame the open city's grid answers");
}
