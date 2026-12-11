use super::*;
use crate::controls::scrollbar::WinScrollbar;

/// Handles scrollbar command `0x887113a3` by moving the view's top (for vertical scroll) or left (for horizontal scroll) to the scrollbar's current value, keeping the view's height or width unchanged.
/// Ignores all other command codes, including `0x88716aa3`.
#[test]
fn on_command_handles_original_scroll_command_id() {
    let html = WinHTML::new();
    html.view.set(Rect { left: 10, top: 20, right: 110, bottom: 220 });

    let vb = WinScrollbar::new();
    vb.set_id(0x1001);
    WinScrollbarInterface::set_min_max(&*vb, 0, 500);
    WinScrollbarInterface::set_value(&*vb, 75);
    *html.vscroll.borrow_mut() = Some(vb as WinRef);

    let hb = WinScrollbar::new();
    hb.set_id(0x1002);
    WinScrollbarInterface::set_min_max(&*hb, 0, 500);
    WinScrollbarInterface::set_value(&*hb, 40);
    *html.hscroll.borrow_mut() = Some(hb as WinRef);

    // Non-matching command code leaves the view untouched.
    assert!(html.on_command(0x8871_6aa3, 0x1001));
    assert_eq!(html.view.get(), Rect { left: 10, top: 20, right: 110, bottom: 220 });

    // Original scroll command 0x887113a3 updates vertical then horizontal scroll position.
    assert!(html.on_command(0x8871_13a3, 0x1001));
    assert_eq!(html.view.get(), Rect { left: 10, top: 75, right: 110, bottom: 275 });

    assert!(html.on_command(0x8871_13a3, 0x1002));
    assert_eq!(html.view.get(), Rect { left: 40, top: 75, right: 140, bottom: 275 });
}
