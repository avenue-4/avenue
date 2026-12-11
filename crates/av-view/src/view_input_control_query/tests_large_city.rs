//! The neighbour connection query on a city that is not square: the depth edge is the last row of cells along z,
//! not the width's last column.
use super::*;
use ::av_networks::fakes::{
    FakeApplicationInterface, FakeCityInterface, FakeNeighborsSimulatorInterface, FakeOccupantInterface,
    FakeRegionalCityInterface, Val,
};
use framework::cast::*;

/// An occupant whose position is (x, 0, z), in metres.
fn occupant_at(x: f32, z: f32) -> Rc<FakeOccupantInterface> {
    let o = FakeOccupantInterface::new("occ");
    o.on("GetPosition", move |c| {
        let ptr = c.int(0) as *mut f32;
        // SAFETY: the argument is the caller's writable [f32; 3].
        unsafe { ptr.write(x) };
        // SAFETY: the third float of the caller's array.
        unsafe { ptr.add(2).write(z) };
    });
    o.quiet("GetPosition");
    o
}

/// A city 64 cells wide and 128 deep (one region unit by two) clicked on its southern edge asks the neighbours
/// simulator for the connection across that edge. Comparing the depth against the width took that row for the
/// interior and returned before looking.
#[test]
fn southern_edge_of_a_deep_city_looks_for_the_neighbour_connection() {
    let city = FakeCityInterface::new("city");
    city.ret("CellCountX", 64).ret("CellCountZ", 128).quiet("CellCountX").quiet("CellCountZ");
    city.on("PositionToCell", |c| {
        let (x, z) = (f32::from_bits(c.int(0).trunc::<u32>()), f32::from_bits(c.int(1).trunc::<u32>()));
        c.out(2, u64::from((x / 16.0).trunc_sat::<i32>().cast_unsigned()));
        c.out(3, u64::from((z / 16.0).trunc_sat::<i32>().cast_unsigned()));
    });
    let regional = FakeRegionalCityInterface::new("regional");
    regional.on("GetCitySize", |c| {
        c.out(0, 1);
        c.out(1, 2);
    });
    let app = FakeApplicationInterface::new("app");
    app.ret("GetRegionalCity", Val::obj(regional.clone() as Rc<dyn RegionalCityInterface>));
    let ns = FakeNeighborsSimulatorInterface::new("ns");
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    ctx().set_app(Some(app.clone() as Rc<dyn ApplicationInterface>));
    ctx().set_neighbors_sim(Some(ns.clone() as Rc<dyn NeighborsSimulatorInterface>));

    // Cell (10, 127): the last row along z, far from the last column (63).
    let occ = occupant_at(10.0 * 16.0 + 8.0, 127.0 * 16.0 + 8.0);
    assert!(!ViewInputControlQuery::do_neighbor_connection_query_dialog(&*occ));
    // Only (10, 128), across the southern edge, is a connection cell.
    assert_eq!(ns.count("FindConnection"), 1);

    ctx().set_neighbors_sim(None);
    ctx().set_app(None);
    ctx().set_city(None);
}
