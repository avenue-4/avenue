//! The glyph texture manager test that needs the real Application (moved out of
//! av_render's `glyph_texture_manager/tests.rs` with the split, step 3a).
use ::av_render::glyph_texture_manager::*;
use av_iface::prelude::ctx;
use av_iface::types::GlyphTextureManagerImpl;
use std::rc::Rc;

/// `create_and_init` constructs the app and runs its init step, with a framework: `AddSystemService` and `AddToTick` register the service under 0xabeb5e37 even though they run inside init.
#[test]
fn create_and_init_registers_with_the_framework() {
    let fw = av_base::Framework::new();
    let app = crate::app::Application::new("f07");
    *app.render_properties.borrow_mut() = Some(crate::render_properties::RenderProperties::new());
    ctx().set_app(Some(app.clone() as Rc<dyn av_iface::ApplicationInterface>));
    let m = create_and_init();
    let svc = fw.get_system_service(GlyphTextureManagerImpl::SERVICE_ID).expect("AddSystemService");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&svc), Rc::as_ptr(&m)));
    let expected = if framework::clock::deterministic() { 1024 << 10 } else { (64 * 1024) << 10 };
    assert_eq!(m.state.borrow().memory_budget, expected);
    assert!(m.state.borrow().initialized);
    ctx().set_app(None);
}
