use super::*;

#[test]
fn mac_lists_keep_screen_sizes_and_native_aspect() {
    let modes = [(2560, 1600, 32), (1920, 1200, 32), (1440, 900, 32), (1280, 800, 32), (1024, 640, 16)];
    let (res, native) = mac_resolution_lists(&modes, (2560, 1600));
    assert_eq!(res[0], (2560, 1600, 32));
    for s in K_SCREEN_SIZES {
        assert!(res.contains(&(s.0, s.1, 32)));
    }
    assert_eq!(native[0], (2560, 1600));
    assert_eq!(native[1], (1920, 1200));
    assert!(native.iter().all(|&(w, h)| ((f64::from(w) / f64::from(h)) - 1.6).abs() < 0.01));
}

struct Log(RefCell<Vec<u32>>);
impl CanvasListener for Log {
    fn on_canvas_message(&self, msg_type: u32) {
        self.0.borrow_mut().push(msg_type);
    }
}

/// `SetInputGenerationEnabled`: tracks enable counters, decrements only when positive, and adds the mouse target when the count goes 0 → 1 and removes it on 1 → 0.
#[test]
fn input_generation_counters() {
    let c = WindowCanvas::new();
    assert!(c.get_input_generation_enabled(input_kind::KEYS));
    assert!(c.get_input_generation_enabled(input_kind::MOUSE));
    assert!(!c.get_input_generation_enabled(0));
    assert!(!c.get_input_generation_enabled(3));
    // Enabling what is not disabled changes nothing.
    c.set_input_generation_enabled(3, true);
    assert_eq!((c.keys_disabled.get(), c.mouse_disabled.get()), (0, 0));
    c.set_input_generation_enabled(3, false);
    c.set_input_generation_enabled(input_kind::MOUSE, false);
    assert_eq!((c.keys_disabled.get(), c.mouse_disabled.get()), (1, 2));
    assert!(!c.get_input_generation_enabled(input_kind::KEYS));
    assert!(!c.get_input_generation_enabled(input_kind::MOUSE));
    assert!(c.is_mouse_message_target());
    c.set_input_generation_enabled(3, true);
    assert!(c.get_input_generation_enabled(input_kind::KEYS));
    assert!(c.is_mouse_message_target());
    c.set_input_generation_enabled(input_kind::MOUSE, true);
    assert!(c.get_input_generation_enabled(input_kind::MOUSE));
    assert!(!c.is_mouse_message_target());
}

/// `DoMessage`: only mouse messages of event 13 move the last cursor position.
#[test]
fn do_message_records_mouse_moves() {
    use crate::simgl::canvas_message::{KeyMessage, KeyMessageInterface, MouseMessage};
    let c = WindowCanvas::new();
    let m = MouseMessage::new();
    m.initialize(13, (120, 45), 0x10, 0);
    assert!(c.do_message(&(m.clone() as std::rc::Rc<dyn framework::message::Message2>)));
    assert_eq!((c.last_cursor_position_x(), c.last_cursor_position_y()), (120, 45));
    m.initialize(1, (7, 8), 0, 0);
    assert!(c.do_message(&(m.clone() as std::rc::Rc<dyn framework::message::Message2>)));
    assert_eq!((c.last_cursor_position_x(), c.last_cursor_position_y()), (120, 45));
    let k = KeyMessage::new();
    k.initialize(13, 65, 0, 1);
    assert!(c.do_message(&(k.clone() as std::rc::Rc<dyn framework::message::Message2>)));
    assert_eq!((c.last_cursor_position_x(), c.last_cursor_position_y()), (120, 45));
}

/// The canvas message sequences of Init, `OnActivate`, Uninitialize,
/// Restore and Shutdown.
#[test]
fn canvas_message_sequences() {
    let c = WindowCanvas::new();
    let log = Rc::new(Log(RefCell::new(Vec::new())));
    c.add_listener(log.clone());
    c.post_init();
    c.on_activate(true);
    c.on_activate(false);
    assert!(c.uninitialize());
    assert!(!c.restore(), "no window to restore onto");
    c.initialized.set(true);
    c.shutdown();
    assert_eq!(*log.0.borrow(), vec![8, 0, 2, 3, 6, 9, 1, 9]);
}
