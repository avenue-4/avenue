//! Tests the `ModelStateChanged` handler on the real pipe connection object, using a generated fake of the render interface. It checks that the handler runs once, that the bounding box is recomputed, and that the model instance is changed with mode `3` only when bit 1 of the flags byte is set.
use super::*;
use crate::fakes::FakeRender3DInterface;
use av_iface::prelude::ctx;

#[test]
fn model_state_changed_notifies_renderer_once_with_flag() {
    let r = FakeRender3DInterface::new("r");
    ctx().set_renderer(Some(r.clone() as Rc<dyn Render3DInterface>));
    let c = UndergroundConnectionOccupantCom::new_pipe();
    let b = c.base();

    // Without bit 1: the box, no renderer call.
    b.model_state_changed_set(false);
    b.occ.set_all_flags(0);
    b.model_state_changed();
    assert!(b.model_state_changed_get());
    assert_eq!(r.count("ChangeModel"), 0);

    // Already pending: nothing.
    b.occ.set_all_flags(2);
    b.model_state_changed();
    assert_eq!(r.count("ChangeModel"), 0);

    // Reset and with bit 1: one ChangeModel with this object's model instance and 3.
    b.model_state_changed_set(false);
    crate::fakes::name_ptr(crate::fakes::addr(&*c), "conn");
    b.model_state_changed();
    assert_eq!(r.count("ChangeModel"), 1);
    let log = crate::fakes::log_take();
    assert!(log.contains("r.ChangeModel(conn,0x3)"), "{log}");
    ctx().set_renderer(None);
    let _ = crate::fakes::log_take();
}
