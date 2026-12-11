//! The pressed state of the network tool's mouse handling: a drag that can no longer receive its release must not stay stuck.
use super::*;
use crate::fakes::FakeView3DWinInterface;

fn tool() -> Rc<ViewInputControlNetworkTool> {
    let t = ViewInputControlNetworkTool::new(NetworkManager_eNetworkType(0));
    let view = FakeView3DWinInterface::new("view");
    *t.base.view3d.borrow_mut() = Some(view as Rc<dyn View3DWinInterface>);
    t
}

/// Behaviour: the cursor leaving while the button is held and the capture is gone ends the drag.
/// Why: the release happens elsewhere, so the tool stayed pressed and kept dragging afterwards.
#[test]
fn mouse_exit_without_capture_clears_the_pressed_state() {
    let t = tool();
    t.mouse_down.set(true);
    assert!(t.on_mouse_exit());
    assert!(!t.mouse_down.get());
    assert!(!t.on_mouse_up_l(0, 0, 0), "a later release is not a placement");
}
