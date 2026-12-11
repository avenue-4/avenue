use super::*;
use ::av_lib::utility::{SID_UI_SCRIPT_SERVICE, UIScriptService};

/// The drag planes sit 50 units below and 50 units above the height recorded at mouse-down.
/// Kensington's hill is about 270 high: the mouse-down picks y 270, and the move at the same pixel must keep the terrain pick (the same cell). Moving it onto a plane at 50 would put the ray intersection many cells away, so a click drew a long line from far away to the cursor.
#[test]
fn drag_planes_follow_the_mouse_down_height() {
    assert_eq!(drag_planes(270.0), (220.0, 320.0));
    assert_eq!(drag_planes(0.0), (-50.0, 50.0));
    let h = 273.8f32;
    assert_eq!(drag_planes(h).0.to_bits(), (-50.0f32 + h).to_bits());
    assert_eq!(drag_planes(h).1.to_bits(), (h + 50.0f32).to_bits());
    let (min, max) = drag_planes(270.0);
    // The pick at the mouse-down height stays the terrain pick.
    assert_eq!(screen_to_cell_plane(Some(270.0), true, 0.0, min, max), Some(None));
    assert_eq!(screen_to_cell_plane(Some(320.0), true, 0.0, min, max), Some(None));
    assert_eq!(screen_to_cell_plane(Some(220.0), true, 0.0, min, max), Some(None));
    // Only a pick more than 50 away from it goes onto the plane on that side.
    assert_eq!(screen_to_cell_plane(Some(320.5), true, 0.0, min, max), Some(Some(320.0)));
    assert_eq!(screen_to_cell_plane(Some(150.0), true, 0.0, min, max), Some(Some(220.0)));
    // Absolute planes (-50, 50) would have replaced it with the plane at 50.
    assert_eq!(screen_to_cell_plane(Some(270.0), true, 0.0, DRAG_PLANE_MIN, DRAG_PLANE_MAX), Some(Some(50.0)));
}

/// `ScreenToCell`: a miss takes the fallback plane only when `clamp` is set (the drag). The mouse-down call (no clamp) fails on a miss and keeps any hit.
#[test]
fn screen_to_cell_plane_misses_and_unclamped_hits() {
    assert_eq!(screen_to_cell_plane(None, true, 12.5, 0.0, 1.0), Some(Some(12.5)));
    assert_eq!(screen_to_cell_plane(None, false, 12.5, 0.0, 1.0), None);
    assert_eq!(screen_to_cell_plane(Some(900.0), false, 0.0, 0.0, 0.0), Some(None));
    assert_eq!(screen_to_cell_plane(Some(f32::NAN), true, 0.0, -50.0, 50.0), Some(None));
}

/// The key and arguments that reach the service, the window answering the requested IID (the iid is passed to the window's the interface lookup), and the case with no service, which returns 0.
#[test]
fn key_and_missing_service() {
    type Call = (u32, u32, u32, bool, u32);
    struct Fake(RefCell<Vec<Call>>);
    impl UIScriptService for Fake {
        fn create_window_from_script(
            &self,
            k: &PersistResourceKey,
            p: Option<&Rc<dyn WinInterface>>,
            id: u32,
        ) -> Option<Rc<dyn WinInterface>> {
            self.0.borrow_mut().push((k.type_id, k.group_id, k.instance_id, p.is_none(), id));
            Some(av_win::win::new_gzwin())
        }
        fn create_window_from_script_iid(
            &self,
            _: &PersistResourceKey,
            _: Option<&Rc<dyn WinInterface>>,
            _: u32,
            _: u32,
            _: *mut *mut std::ffi::c_void,
        ) -> bool {
            unreachable!("slot 0x20 is not used by the caller")
        }
    }
    let mut out = None;
    assert!(!create_window_from_script_key(7, None, 1, 2, &mut out));
    let fake = Rc::new(Fake(RefCell::new(Vec::new())));
    ctx().add_service_face::<dyn UIScriptService>(SID_UI_SCRIPT_SERVICE, fake.clone() as Rc<dyn UIScriptService>);
    assert!(create_window_from_script_key(0x1234, None, 0x55, av_win::ids::IID_IGZWIN, &mut out));
    assert_eq!(fake.0.borrow()[0], (0, 0x96a0_06b0, 0x1234, true, 0x55));
    // A window that does not answer the IID: false, no window.
    assert!(!create_window_from_script_key(0x1234, None, 0x55, 0x66, &mut out));
    assert!(out.is_none());
}
