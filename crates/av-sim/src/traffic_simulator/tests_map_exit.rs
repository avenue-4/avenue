//! Checks that `HasMapExit` gives the same answers as the reference for identical state. The state covers the `40`/`44`/`2f0` fields, the records in the `98` list, and the four edges in the `f0`..`138` range.
//! Queries cover all four edges, a bit set on the right side and on the wrong side, the edge's entry with and without bit 2, and the detour through the field holding 62 instead of 63 at (63, 64).
use super::*;

use ::av_networks::fakes::{
    FakeDemandInterface, FakeDemandSimulatorInterface, FakeNeighborsSimulatorInterface, FakeRegionalCityInterface,
};

/// Reads property `0x4a23576b` from each holder to get the neighboring city's X coordinate.
#[test]
fn recalculate_neighbor_connection_capacities_reads_city_x_0x4a23576b() {
    use ::av_lib::property::{PropertyHelp, PropertyHolder};

    let d = FakeDemandInterface::new("d");
    d.ret("QueryDemandValue", 100.0f32);
    let ds = FakeDemandSimulatorInterface::new("ds");
    ds.ret("GetDemand", ::av_networks::fakes::Val::obj(d as Rc<dyn DemandInterface>));

    let city = FakeRegionalCityInterface::new("city");
    city.ret("GetExtrapolatedPopulation", 50i32);
    city.on("GetPosition", |c| {
        c.out(0, 3);
        c.out(1, 7);
    });
    let ns = FakeNeighborsSimulatorInterface::new("ns");
    let city_rc: Rc<dyn RegionalCityInterface> = city;
    ns.on("GetConnectedCities", move |c| {
        c.any_mut::<Vec<Rc<dyn RegionalCityInterface>>>(0).unwrap().push(city_rc.clone());
    });

    ctx().set_demand_sim(Some(ds));
    ctx().set_neighbors_sim(Some(ns));

    let t = TrafficSimulator::new();
    *t.common_pool_holder.borrow_mut() = Some(PropertyHolder::new().into_rc());
    t.max_cell_x_2f0.set(0);

    let h_bad = PropertyHolder::new().into_rc();
    PropertyHelp::set_property_value_sint32(&*h_bad, 0x4a23_e86b, 3);
    PropertyHelp::set_property_value_sint32(&*h_bad, 0x4a23_576c, 7);

    let h_good = PropertyHolder::new().into_rc();
    PropertyHelp::set_property_value_sint32(&*h_good, 0x4a23_576b, 3);
    PropertyHelp::set_property_value_sint32(&*h_good, 0x4a23_576c, 7);

    t.neighbor_pool_holders.borrow_mut().insert(1, h_bad.clone());
    t.neighbor_pool_holders.borrow_mut().insert(2, h_good.clone());

    t.recalculate_neighbor_connection_capacities();

    let h_bad_face: Rc<dyn PropertyHolderInterface> = h_bad;
    let h_good_face: Rc<dyn PropertyHolderInterface> = h_good;
    assert_eq!(TrafficSimulatorInterface::get_max_trip_capacity(&*t, Some(&h_bad_face), 0), 0);
    assert_eq!(TrafficSimulatorInterface::get_max_trip_capacity(&*t, Some(&h_good_face), 0), 100);
}

/// Reads property `0x4a23576c` from each holder to get the neighboring city's Z coordinate.
#[test]
fn recalculate_neighbor_connection_capacities_reads_city_z_0x4a23576c() {
    use ::av_lib::property::{PropertyHelp, PropertyHolder};

    let d = FakeDemandInterface::new("d");
    d.ret("QueryDemandValue", 80.0f32);
    let ds = FakeDemandSimulatorInterface::new("ds");
    ds.ret("GetDemand", ::av_networks::fakes::Val::obj(d as Rc<dyn DemandInterface>));

    let city = FakeRegionalCityInterface::new("city");
    city.ret("GetExtrapolatedPopulation", 50i32);
    city.on("GetPosition", |c| {
        c.out(0, 3);
        c.out(1, 7);
    });
    let ns = FakeNeighborsSimulatorInterface::new("ns");
    let city_rc: Rc<dyn RegionalCityInterface> = city;
    ns.on("GetConnectedCities", move |c| {
        c.any_mut::<Vec<Rc<dyn RegionalCityInterface>>>(0).unwrap().push(city_rc.clone());
    });

    ctx().set_demand_sim(Some(ds));
    ctx().set_neighbors_sim(Some(ns));

    let t = TrafficSimulator::new();
    *t.common_pool_holder.borrow_mut() = Some(PropertyHolder::new().into_rc());
    t.max_cell_x_2f0.set(0);

    let h_bad = PropertyHolder::new().into_rc();
    PropertyHelp::set_property_value_sint32(&*h_bad, 0x4a23_576b, 3);
    PropertyHelp::set_property_value_sint32(&*h_bad, 0x4a23_e86c, 7);

    let h_good = PropertyHolder::new().into_rc();
    PropertyHelp::set_property_value_sint32(&*h_good, 0x4a23_576b, 3);
    PropertyHelp::set_property_value_sint32(&*h_good, 0x4a23_576c, 7);

    t.neighbor_pool_holders.borrow_mut().insert(1, h_bad.clone());
    t.neighbor_pool_holders.borrow_mut().insert(2, h_good.clone());

    t.recalculate_neighbor_connection_capacities();

    let h_bad_face: Rc<dyn PropertyHolderInterface> = h_bad;
    let h_good_face: Rc<dyn PropertyHolderInterface> = h_good;
    assert_eq!(TrafficSimulatorInterface::get_max_trip_capacity(&*t, Some(&h_bad_face), 0), 0);
    assert_eq!(TrafficSimulatorInterface::get_max_trip_capacity(&*t, Some(&h_good_face), 0), 80);
}
