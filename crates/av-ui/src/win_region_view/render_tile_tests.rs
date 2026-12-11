use super::*;
use ::av_networks::fakes::{
    FakeApplicationInterface, FakeNationInterface, FakeRegionInterface, FakeRegionalCityInterface,
};
use av_iface::prelude::ctx;
use av_iface::{ApplicationInterface, NationInterface, RegionInterface};
use av_win::draw::BufferInterface as WinBuffer;

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// In a region map mode (`map_mode` != 0), the city pass creates the draw context from the draw-context factory and blits the POI icons with it, without any hook installed.
/// An unset `new_draw_context` previously panicked, so this path must not depend on that hook being set.
#[test]
fn map_mode_labels_create_draw_context_via_gzcom() {
    assert!(gzcom_create_draw_context().is_some());
    let app = FakeApplicationInterface::new("app");
    let nation = FakeNationInterface::new("nation");
    let region = FakeRegionInterface::new("region");
    let rc = FakeRegionalCityInterface::new("rc");
    app.ret("GetNation", ::av_networks::fakes::Val::obj(nation.clone() as Rc<dyn NationInterface>));
    nation.ret("GetRegion", ::av_networks::fakes::Val::obj(region.clone() as Rc<dyn RegionInterface>));
    rc.ret("IsTutorial", 0u64).ret("GetEstablished", 0u64);
    region.push("GetCity", ::av_networks::fakes::Val::obj(rc.clone() as Rc<dyn RegionalCityInterface>));
    ctx().set_app(Some(app.clone() as Rc<dyn ApplicationInterface>));
    let v = WinRegionView::new();
    v.put_map_mode(1);
    let img = av_win::testing::MemBuffer::new(6, 5);
    let icon_buf = graphic::buffer::PixelBuffer::new() as Rc<dyn av_iface::BufferInterface>;
    icon_buf.init(2, 2, graphic::color_type::BufferColorType::of(9));
    let city = RegionViewCity {
        image: Some(img.clone() as Rc<dyn WinBuffer>),
        icons: RefCell::new(vec![RegionViewIcon { x: 4, y: 4, buf: Some(icon_buf) }]),
        ..Default::default()
    };
    let target: Rc<dyn WinBuffer> = av_win::testing::MemBuffer::new(16, 16);
    v.render_city_labels(&city, &target, 0, 0);
    ctx().set_app(None);
}
