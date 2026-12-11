//! The cloud view calls the renderer directly (no hook): `sl_renderer_opt` and three methods of
//! `SlRenderer`: forcing a full redraw, adding a view object (canvas, 0, 1000), and removing a
//! view object (canvas).
use super::*;
use ::av_networks::fakes::FakeRender3DInterface;
use av_iface::prelude::ctx;

#[test]
fn no_sl_renderer_skips_the_calls() {
    ctx().set_renderer(None);
    assert!(sl_renderer_opt().is_none());
}

#[test]
fn sl_renderer_slots_reach_the_real_renderer() {
    let r = FakeRender3DInterface::new("ren");
    r.ret("AddViewObject", ::av_networks::fakes::Val::Int(1));
    ctx().set_renderer(Some(r.clone() as Rc<dyn av_iface::Render3DInterface>));
    let canvas = TiledScrollingCanvas::new();
    ::av_networks::fakes::name_ptr(Rc::as_ptr(&canvas).cast::<()>() as usize, "canvas");
    ::av_networks::fakes::log_take();
    let s = sl_renderer_opt().expect("SL::spRenderer");
    s.slot_a0();
    s.slot_100(&canvas);
    s.slot_108(&canvas);
    ctx().set_renderer(None);
    let log = ::av_networks::fakes::log_take();
    assert_eq!(log, "ren.ForceFullRedraw()\nren.AddViewObject(canvas,0x0,0x3e8)\nren.RemoveViewObject(canvas)\n");
    assert_eq!(r.count("ForceFullRedraw"), 1);
    assert_eq!(r.count("AddViewObject"), 1);
    assert_eq!(r.count("RemoveViewObject"), 1);
}
