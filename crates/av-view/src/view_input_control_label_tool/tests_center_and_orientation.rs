use super::*;
use ::av_networks::fakes::{
    FakeCityInterface, FakeNetworkOccupantInterface, FakeOccupantInterface, FakeTerrainInterface,
    FakeTextDecalOccupantInterface, FakeTrafficNetworkMapInterface,
};
use av_iface::prelude::ctx;

/// Over a non-water network tile, the text colour is passed to `SetTextColor` as (1.0, `f32::from_bits(0x3f66e6e7)`, 0.0).
#[test]
fn update_text_decal_network_color_bits_0x3f66e6e7() {
    use ::av_networks::fakes::Val;
    let city = FakeCityInterface::new("c");
    let terrain = FakeTerrainInterface::new("t");
    let map = FakeTrafficNetworkMapInterface::new("m");
    let net = FakeNetworkOccupantInterface::new("n");
    net.ret("HasNetworkFlag", Val::Int(1));
    map.ret("10", Val::obj(net.clone() as Rc<dyn NetworkOccupantInterface>));
    terrain.ret("CellHasWater", Val::Int(0));
    ctx().set_city(Some(city as Rc<dyn CityInterface>));
    ctx().set_terrain(Some(terrain as Rc<dyn TerrainInterface>));
    ctx().set_traffic_network_map(Some(map as Rc<dyn TrafficNetworkMapInterface>));

    let decal = FakeTextDecalOccupantInterface::new("d");
    let occ = FakeOccupantInterface::new("o");
    decal.ret("AsOccupant", Val::obj(occ as Rc<dyn OccupantInterface>));
    let color = Rc::new(Cell::new(Vector3::default()));
    let c2 = color.clone();
    decal.on("SetTextColor", move |c| {
        c2.set(*c.any::<Vector3>(0).expect("color"));
    });

    let tool = ViewInputControlLabelTool::new();
    let d: Rc<dyn TextDecalOccupantInterface> = decal;
    tool.update_text_decal(Vector3 { x: 8.0, y: 0.0, z: 8.0 }, Some(&d));

    let got = color.get();
    assert_eq!(got.x.to_bits(), 0x3f80_0000);
    assert_eq!(got.y.to_bits(), 0x3f66_e6e7);
    assert_eq!(got.z.to_bits(), 0x0000_0000);

    ctx().set_city(None);
    ctx().set_terrain(None);
    ctx().set_traffic_network_map(None);
    let _ = ::av_networks::fakes::log_take();
}
