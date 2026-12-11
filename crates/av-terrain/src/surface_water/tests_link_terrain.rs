use super::*;
use crate::terrain::TVertex;

struct StubCity;
impl Object for StubCity {}
impl av_iface::FakeCityInterface for StubCity {
    fn cell_width_x(&self) -> f32 {
        0.0
    }
    fn cell_width_z(&self) -> f32 {
        0.0
    }
    fn get_established(&self) -> bool {
        false
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        None
    }
    fn cell_count_x(&self) -> i32 {
        0
    }
    fn cell_count_z(&self) -> i32 {
        0
    }
}

/// A stream that is its own DB segment stream: it reads version 1 and hands out `ter` as the object.
struct Stream {
    me: std::rc::Weak<Stream>,
    ter: Rc<Terrain>,
}
impl Object for Stream {}
impl av_iface::FakeIStream for Stream {
    fn as_db_segment_i_stream(&self) -> Option<Rc<dyn DBSegmentIStreamInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn DBSegmentIStreamInterface>)
    }
    fn get_uint16(&self, out: &mut u16) -> bool {
        *out = 1;
        true
    }
}
impl av_iface::FakeDBSegmentIStreamInterface for Stream {
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        None
    }
    fn read_gz_serializable(&self, out: &mut Option<Rc<dyn Serializable>>, _: bool) -> bool {
        *out = Some(self.ter.clone() as Rc<dyn Serializable>);
        true
    }
}

/// A terrain that is not the port's own concrete terrain.
struct OtherTerrain;
impl Object for OtherTerrain {}
impl av_iface::FakeTerrainMapInterface for OtherTerrain {}
impl av_iface::FakeTerrainInterface for OtherTerrain {}

/// A 4x4-cell Terrain (5x5 vertices) shaped as a bowl: altitude 10 + |x-2| + |z-2|, sea
/// level 0, so every vertex is dry and the minimum is vertex 12 (2, 2).
fn bowl() -> Rc<Terrain> {
    let t = Terrain::new_rc();
    t.cell_count_x.set(4);
    t.cell_count_z.set(4);
    t.vert_count_x.set(5);
    t.vert_count_z.set(5);
    t.vertex_count.set(25);
    t.sea_level.set(0.0);
    t.neighbor_offsets.set([-1, -6, -5, -4, 1, 6, 5, 4]);
    let verts = (0..25)
        .map(|i| TVertex {
            altitude: 10.0 + ((i % 5) - 2i32).abs().to_f32_lossy() + ((i / 5) - 2i32).abs().to_f32_lossy(),
            ..Default::default()
        })
        .collect();
    *t.vertices.borrow_mut() = verts;
    t
}

/// What `COM_CreateSurfaceWater` makes (the CLSID 0x0b8da7db entry of `crate::CLASSES`).
fn from_factory() -> Rc<SurfaceWater> {
    SurfaceWater::new()
}

fn same(a: &Rc<dyn SurfaceWaterTerrain>, b: &Rc<Terrain>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

#[test]
fn init_links_the_concrete_terrain_of_sp_terrain() {
    let ter = bowl();
    let city = Rc::new(StubCity);
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    ctx().set_terrain(Some(ter.clone() as Rc<dyn TerrainInterface>));
    let sw = from_factory();
    assert!(sw.linked_terrain.borrow().is_none());
    assert!(SurfaceWaterInterface::init(&*sw));
    ctx().set_terrain(None);
    ctx().set_city(None);
    // Both fields that hold the terrain point to the same Terrain object.
    let t = sw.terrain.borrow().clone().unwrap();
    assert_eq!(Rc::as_ptr(&t).cast::<()>(), Rc::as_ptr(&ter).cast::<()>());
    assert!(same(&sw.linked_terrain.borrow().clone().unwrap(), &ter));
    // ResetWaterToSeaLevel: depth = 0 - altitude; dry everywhere.
    assert_eq!(sw.water.borrow().len(), 25);
    assert_eq!(sw.water.borrow()[0].depth, -14.0);
    // The ste() path: from the corner (0, 0) down the bowl to (2, 2), through (1, 1).
    assert_eq!(sw.find_local_minimum_or_water(0), 12);
    assert_eq!(sw.find_local_minimum_or_water(24), 12);
    assert_eq!(sw.find_local_minimum_or_water(12), 12);
    // Water at vertex 6 stops the walk there.
    sw.water.borrow_mut()[6].depth = 1.0;
    assert_eq!(sw.find_local_minimum_or_water(0), 6);
    // Shutdown releases the terrain: both fields that hold it are cleared.
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    assert!(SurfaceWaterInterface::shutdown(&*sw));
    ctx().set_city(None);
    assert!(sw.terrain.borrow().is_none());
    assert!(sw.linked_terrain.borrow().is_none());
}

#[test]
fn init_without_sp_terrain_fails_with_no_view() {
    ctx().set_terrain(None);
    let sw = from_factory();
    assert!(!SurfaceWaterInterface::init(&*sw));
    assert!(sw.terrain.borrow().is_none());
    assert!(sw.linked_terrain.borrow().is_none());
    assert!(!sw.initialized.get());
}

#[test]
fn read_links_the_concrete_terrain_it_reads() {
    let ter = bowl();
    let is = Rc::new_cyclic(|me| Stream { me: me.clone(), ter: ter.clone() });
    let sw = from_factory();
    // No segment: loading the water info fails, but the terrain is still stored.
    assert!(!sw.read(&*is as &dyn IStream));
    let t = sw.terrain.borrow().clone().unwrap();
    assert_eq!(Rc::as_ptr(&t).cast::<()>(), Rc::as_ptr(&ter).cast::<()>());
    assert!(same(&sw.linked_terrain.borrow().clone().unwrap(), &ter));
    *sw.water.borrow_mut() = vec![TWaterInfo::default(); 25];
    assert_eq!(sw.find_local_minimum_or_water(4), 12);
    // Destroy releases the terrain: both fields that hold it are cleared.
    sw.destroy();
    assert!(sw.terrain.borrow().is_none());
    assert!(sw.linked_terrain.borrow().is_none());
}

#[test]
fn a_terrain_that_is_not_the_ports_gives_no_concrete_view() {
    let fake = Rc::new(OtherTerrain);
    let sw = from_factory();
    sw.link_terrain(Some(fake as Rc<dyn TerrainInterface>));
    assert!(sw.terrain.borrow().is_some());
    assert!(sw.linked_terrain.borrow().is_none());
    sw.link_terrain(None);
    assert!(sw.terrain.borrow().is_none());
}
