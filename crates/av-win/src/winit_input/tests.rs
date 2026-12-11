use super::*;

#[test]
fn sdl_state_accessors_split_the_packed_word() {
    let k = MacKeyState::default();
    assert_eq!((k.sdl_mod_state(), k.sdl_mouse_state()), (0, 0));
    k.store(kmod::LCTRL | kmod::CAPS, mouse_mask::LEFT | mouse_mask::RIGHT);
    assert_eq!(k.sdl_mod_state(), u32::from(kmod::LCTRL | kmod::CAPS));
    assert_eq!(k.sdl_mouse_state(), 5);
    k.set_mouse_buttons(mouse_mask::MIDDLE);
    assert_eq!((k.sdl_mod_state(), k.sdl_mouse_state()), (u32::from(kmod::LCTRL | kmod::CAPS), 2));
}

#[test]
fn key_table_lookup() {
    assert_eq!(vk_for_scancode(4), 65); // A
    assert_eq!(vk_for_scancode(41), 27); // Escape
    assert_eq!(vk_for_scancode(88), 32781); // keypad Enter
    assert_eq!(vk_for_scancode(225), 160); // left Shift → VK_LSHIFT
    assert_eq!(vk_for_scancode(9999), 0); // not in the table → terminator VK 0
    assert_eq!(SKEYS.len(), 240);
}

#[test]
fn delete_sends_a_character_then_a_key_down() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    i.on_key_down(46, 0, 0);
    q.pump_os();
    assert_eq!(q.pop(), Some(CanvasEvent::Key { kind: 4, key: 46, key_flags: 0, repeat: 0 }));
    assert_eq!(q.pop(), Some(CanvasEvent::Key { kind: 5, key: 46, key_flags: 0, repeat: 0 }));
    // Keypad 7 is remapped to '7'; with control the first message is a key down.
    i.on_key_down(103, 0, mac_mod::CONTROL);
    q.pump_os();
    assert_eq!(q.pop(), Some(CanvasEvent::Key { kind: 5, key: 55, key_flags: 2, repeat: 0 }));
    assert_eq!(q.pop(), None);
    let _ = &mut i;
}

fn drain(q: &crate::platform::WinEventQueue) -> Vec<CanvasEvent> {
    q.pump_os();
    let mut v = Vec::new();
    while let Some(e) = q.pop() {
        v.push(e);
    }
    v
}

fn key(kind: u32, key: u32, key_flags: u32) -> CanvasEvent {
    CanvasEvent::Key { kind, key, key_flags, repeat: 0 }
}

#[test]
fn shift_posts_its_pseudo_key_before_its_own_key() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    i.key_event(225, true); // left shift down
    assert_eq!(drain(&q), vec![key(5, 16, 1), key(5, 160, 1)]);
    i.key_event(4, true); // 'A' with shift held
    assert_eq!(drain(&q), vec![key(5, 65, 1)]);
    i.key_event(225, false);
    assert_eq!(drain(&q), vec![key(6, 16, 0), key(6, 160, 0)]);
}

/// The button bits of the canvas key flags: left 0x10, right 0x20, middle only with right 0x40.
#[test]
fn button_key_flags_are_the_get_key_state_bits() {
    use mouse_mask::*;
    assert_eq!(button_key_flags(0), 0);
    assert_eq!(button_key_flags(LEFT), crate::message::key_flags::LBUTTON);
    assert_eq!(button_key_flags(RIGHT), crate::message::key_flags::RBUTTON);
    assert_eq!(button_key_flags(MIDDLE), 0);
    assert_eq!(button_key_flags(MIDDLE | RIGHT), 0x60);
    assert_eq!(button_key_flags(LEFT | RIGHT), 0x30);
}

/// The public steps (the UI crawler's entry): a left click, a right click and Escape give
/// the canvas events a real winit click / key would.
#[test]
fn public_steps_give_the_canvas_events_of_a_click_and_a_key() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    let ks = i.key_state();
    i.cursor_moved_logical(100, 50);
    i.mouse_input(MouseButton::Left, true);
    assert_eq!(ks.sdl_mouse_state(), mouse_mask::LEFT);
    i.cursor_moved_logical(120, 50);
    i.mouse_input(MouseButton::Left, false);
    i.mouse_input(MouseButton::Right, true);
    i.mouse_input(MouseButton::Right, false);
    let m = |kind, x, y, key_flags| CanvasEvent::Mouse { kind, x, y, key_flags, wheel: 0 };
    assert_eq!(
        drain(&q),
        vec![
            m(msg::MOUSE_MOVE, 100, 50, 0),
            m(msg::MOUSE_DOWN_L, 100, 50, 0x10),
            m(msg::MOUSE_MOVE, 120, 50, 0x10),
            m(msg::MOUSE_UP_L, 120, 50, 0),
            m(msg::MOUSE_DOWN_R, 120, 50, 0x20),
            m(msg::MOUSE_UP_R, 120, 50, 0),
        ]
    );
    assert_eq!(i.cursor(), (120, 50));
    // Escape (scancode 41, VK 27): a key down then a key up; clamping keeps (900, -5) inside.
    i.keyboard_input(41, true, None);
    i.keyboard_input(41, false, None);
    i.cursor_moved_logical(900, -5);
    assert_eq!(drain(&q), vec![key(msg::KEY_DOWN, 27, 0), key(msg::KEY_UP, 27, 0), m(msg::MOUSE_MOVE, 799, 0, 0)]);
}

#[test]
fn losing_focus_releases_the_keys_still_down() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    i.key_event(224, true); // left control
    i.key_event(4, true);
    drain(&q);
    i.handle(&WindowEvent::Focused(false));
    // Scancode order: 'A' (4) first, then control (224) with its pseudo key.
    assert_eq!(
        drain(&q),
        vec![key(6, 65, 2), key(6, 17, 0), key(6, 162, 0), CanvasEvent::Canvas { kind: canvas_kind::DEACTIVATE }]
    );
    assert!(i.pressed.is_empty());
}

#[test]
fn button_flags_follow_the_physical_buttons_and_the_move_state() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    // Command + left: a right-button message carrying the physical left (0x10).
    i.sdl_mods = kmod::LGUI;
    i.mouse |= mouse_mask::LEFT;
    let f = i.key_flags(i.mods());
    assert_eq!(f, 0x10);
    i.buttons |= 2;
    assert_eq!(i.move_flags(i.mods()), 0x30);
    // Middle and right together give 0x40 (GetKeyState(VK_MBUTTON)).
    i.mouse = mouse_mask::MIDDLE | mouse_mask::RIGHT;
    assert_eq!(i.key_flags(0), 0x60);
    i.mouse = mouse_mask::MIDDLE;
    assert_eq!(i.key_flags(0), 0);
    drop(q);
}

#[test]
fn mac_key_state_answers_like_mac_win32() {
    use crate::rz::KeyStateSource;
    let k = MacKeyState::default();
    k.store(kmod::LSHIFT | kmod::RGUI | kmod::CAPS, mouse_mask::MIDDLE | mouse_mask::RIGHT);
    assert_eq!(k.get_async_key_state(16), 0x8000);
    assert_eq!(k.get_async_key_state(17), 0);
    assert_eq!(k.get_async_key_state(18), 0, "async 18 is option");
    assert_eq!(k.get_key_state(18), 0x8000, "GetKeyState(18) is command");
    assert_eq!(k.get_async_key_state(20), 1, "caps lock: bit 0 only");
    assert_eq!(k.get_async_key_state(2), 0x8000);
    assert_eq!(k.get_async_key_state(4), 0x8000);
    assert_eq!(k.get_key_state(4), 0x8000, "middle and right together");
    assert_eq!(k.get_async_key_state(65), 0);
    let kb = crate::rz::Keyboard::new();
    kb.set_key_state_source(Some(std::rc::Rc::new(k)));
    assert!(kb.is_key_down_now(16));
    assert!(!kb.is_key_down_now(20));
    assert!(kb.is_toggle_key_set(20));
    assert!(!kb.is_toggle_key_set(144));
}

#[test]
fn modifier_word_to_key_flags() {
    let (_q, s) = crate::platform::WinEventQueue::new();
    let i = WinitInput::new(s, (800, 600), 1.0);
    assert_eq!(i.key_flags(mac_mod::SHIFT), 0x1);
    assert_eq!(i.key_flags(mac_mod::CONTROL), 0x2);
    assert_eq!(i.key_flags(mac_mod::OPTION), 0x4);
    assert_eq!(i.key_flags(mac_mod::CMD), 0);
}

fn wheels(q: &crate::platform::WinEventQueue) -> Vec<i32> {
    drain(q)
        .into_iter()
        .filter_map(|e| match e {
            CanvasEvent::Mouse { kind, wheel, .. } if kind == msg::MOUSE_WHEEL => Some(wheel),
            _ => None,
        })
        .collect()
}

/// Behaviour: a mouse wheel click (`LineDelta`) is one wheel message of delta 100 (up) or -100 (down). On macOS, deltaY is rounded away from zero. Elsewhere the delta is lines * 100, and 100 is used when lines * 12000 > 119999.
/// Why: the 3D view zooms one level per message.
#[test]
fn wheel_lines_keep_the_original_rounding() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    i.mouse_wheel_lines(0.0, 1.0);
    i.mouse_wheel_lines(0.0, -1.0);
    i.mouse_wheel_lines(0.0, 3.0);
    assert_eq!(wheels(&q), vec![100, -100, 300]);
}

use crate::platform::{Gesture, GesturePhase, wheel_deltas_for_scroll};

/// Behaviour: when scrolling is not a pan, trackpad pixel deltas add up and only each whole `TRACKPAD_POINTS_PER_NOTCH` is one wheel notch of delta 100. A swipe of many small events is a few notches, not one per event, so it does not run through every zoom level.
#[test]
fn trackpad_pixels_sum_to_notches() {
    let mut n = crate::platform::WheelNotches::new(TRACKPAD_POINTS_PER_NOTCH);
    let mut out = wheel_deltas_for_scroll(&mut n, 4.0, GesturePhase::Started);
    for _ in 0..25 {
        out.extend(wheel_deltas_for_scroll(&mut n, 4.0, GesturePhase::Moved)); // 104 points
    }
    assert_eq!(out, vec![100, 100]);
    // The 4 points left over are dropped at the gesture's end; the next swipe starts afresh.
    assert!(wheel_deltas_for_scroll(&mut n, 0.0, GesturePhase::Ended).is_empty());
    assert!(wheel_deltas_for_scroll(&mut n, -49.0, GesturePhase::Started).is_empty());
    // One event worth two notches is two one-line messages.
    assert_eq!(wheel_deltas_for_scroll(&mut n, -101.0, GesturePhase::Moved), vec![-100, -100, -100]);
    // Sideways-only motion is no notch (the original's delta-0 message zoomed out).
    assert!(wheel_deltas_for_scroll(&mut n, 0.0, GesturePhase::Moved).is_empty());
}

/// Behaviour: a trackpad `PixelDelta` is one Scroll gesture at the cursor, in logical points
/// (winit's `PixelDelta` is physical: 2x display, 200 → 100), never a wheel message; a mouse
/// wheel's `LineDelta` stays the original's wheel message.
#[test]
fn trackpad_pixel_delta_is_a_scroll_gesture_and_lines_stay_wheel() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 2.0);
    i.cursor_moved_logical(100, 50);
    drain(&q);
    let dev = winit::event::DeviceId::dummy();
    i.handle(&WindowEvent::MouseWheel {
        device_id: dev,
        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(-20.0, 200.0)),
        phase: TouchPhase::Moved,
    });
    assert_eq!(
        drain(&q),
        vec![CanvasEvent::Gesture(Gesture::Scroll {
            x: 100,
            y: 50,
            key_flags: 0,
            dx: -10.0,
            dy: 100.0,
            phase: GesturePhase::Moved
        })]
    );
    i.handle(&WindowEvent::MouseWheel {
        device_id: dev,
        delta: MouseScrollDelta::LineDelta(0.0, 1.0),
        phase: TouchPhase::Moved,
    });
    assert_eq!(wheels(&q), vec![100]);
}

/// Behaviour: a pinch adds up its magnification and every `PINCH_PER_ZOOM_STEP` is one zoom level (spreading the fingers zooms in). The remainder is dropped when the pinch ends. A rotation of `ROTATION_DEGREES_PER_STEP` is one quarter turn.
/// Nothing else handles magnify or rotate. The steps are the zoom-in and rotate-left levels.
#[test]
fn pinch_and_rotation_become_whole_steps() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    i.trackpad_pinch(0.1, GesturePhase::Started);
    i.trackpad_pinch(0.1, GesturePhase::Moved);
    assert_eq!(drain(&q), vec![]);
    i.trackpad_pinch(0.35, GesturePhase::Moved); // 0.55: two levels
    assert_eq!(drain(&q), vec![CanvasEvent::Gesture(Gesture::Zoom { x: 0, y: 0, steps: 2 })]);
    i.trackpad_pinch(0.0, GesturePhase::Ended);
    i.trackpad_pinch(-0.2, GesturePhase::Started);
    i.trackpad_pinch(-0.1, GesturePhase::Moved);
    assert_eq!(drain(&q), vec![CanvasEvent::Gesture(Gesture::Zoom { x: 0, y: 0, steps: -1 })]);
    i.trackpad_rotation(-20.0, GesturePhase::Started);
    i.trackpad_rotation(-15.0, GesturePhase::Moved);
    assert_eq!(drain(&q), vec![CanvasEvent::Gesture(Gesture::Rotate { x: 0, y: 0, steps: -1 })]);
}

/// Behaviour: after the canvas takes its mode, a window of another size (full screen) maps its positions onto the mode, and a window of the mode's size maps them one to one. A Resized changes the scaling, never the canvas size or rect.
/// Why: for the full-screen window, the display keeps the x and y scales as mode width / display width and mode height / display height. The Mac canvas posts no resize, since its area is the mode's.
#[test]
fn positions_scale_from_the_window_to_the_canvas_mode() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (1024, 768), 2.0);
    i.set_canvas_size(1280, 800, (2560.0, 1600.0));
    assert_eq!(q.canvas_rect(), framework::math::Rect::new(0, 0, 1280, 800));
    // Physical (2560, 1600) on a 2x display is (1280, 800) points: half of the window.
    assert_eq!(i.logical(2560.0, 1600.0), (640, 400));
    i.handle(&WindowEvent::Resized(winit::dpi::PhysicalSize::new(2560, 1600)));
    assert_eq!(i.logical(2560.0, 1600.0), (1280, 800));
    assert_eq!(q.canvas_rect(), framework::math::Rect::new(0, 0, 1280, 800));
    assert_eq!(i.size, (1280, 800));
}

/// Behaviour: a non-finite delta (NaN/Inf) or non-positive step never poisons `StepAccumulator`.
#[test]
fn step_accumulator_ignores_non_finite_deltas_without_poisoning_state() {
    let mut acc = crate::platform::StepAccumulator::new(0.25);
    assert_eq!(acc.feed(f64::NAN, GesturePhase::Moved), 0);
    assert_eq!(acc.feed(f64::INFINITY, GesturePhase::Moved), 0);
    assert_eq!(acc.feed(0.30, GesturePhase::Moved), 1);
    let mut bad = crate::platform::StepAccumulator::new(0.0);
    assert_eq!(bad.feed(1.0, GesturePhase::Moved), 0);
}

/// Behaviour: while a trackpad pinch or rotation gesture is active, spurious `PixelDelta` scroll
/// events from macOS are suppressed so zooming/rotating never triggers unintended panning or wheel
/// fallback; once the gesture ends (or focus is lost), trackpad scrolling resumes immediately.
#[test]
fn pinch_and_rotation_suppress_spurious_trackpad_scroll_until_ended_or_blur() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    let dev = winit::event::DeviceId::dummy();
    i.handle(&WindowEvent::PinchGesture { device_id: dev, delta: 0.1, phase: TouchPhase::Started });
    i.handle(&WindowEvent::MouseWheel {
        device_id: dev,
        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(12.0, -8.0)),
        phase: TouchPhase::Moved,
    });
    assert!(drain(&q).is_empty(), "spurious PixelDelta during pinch must be dropped");
    i.handle(&WindowEvent::PinchGesture { device_id: dev, delta: 0.2, phase: TouchPhase::Moved });
    assert_eq!(drain(&q), vec![CanvasEvent::Gesture(Gesture::Zoom { x: 0, y: 0, steps: 1 })]);
    i.handle(&WindowEvent::PinchGesture { device_id: dev, delta: 0.0, phase: TouchPhase::Ended });
    i.handle(&WindowEvent::MouseWheel {
        device_id: dev,
        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(12.0, -8.0)),
        phase: TouchPhase::Moved,
    });
    assert_eq!(
        drain(&q),
        vec![CanvasEvent::Gesture(Gesture::Scroll {
            x: 0,
            y: 0,
            key_flags: 0,
            dx: 12.0,
            dy: -8.0,
            phase: GesturePhase::Moved,
        })]
    );
    // Focus loss also clears an active rotation gesture so scroll is never left stuck off.
    i.handle(&WindowEvent::RotationGesture { device_id: dev, delta: 5.0, phase: TouchPhase::Started });
    i.handle(&WindowEvent::Focused(false));
    drain(&q);
    i.handle(&WindowEvent::MouseWheel {
        device_id: dev,
        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(4.0, 6.0)),
        phase: TouchPhase::Moved,
    });
    assert_eq!(
        drain(&q),
        vec![CanvasEvent::Gesture(Gesture::Scroll {
            x: 0,
            y: 0,
            key_flags: 0,
            dx: 4.0,
            dy: 6.0,
            phase: GesturePhase::Moved,
        })]
    );
}

/// Behaviour: when the window size in points differs from the canvas mode (full screen / scaled
/// window), trackpad `PixelDelta` scales into canvas points just like cursor positions do.
#[test]
fn trackpad_scroll_scales_with_canvas_window_ratio() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (1024, 768), 2.0);
    i.set_canvas_size(1280, 800, (2560.0, 1600.0));
    let dev = winit::event::DeviceId::dummy();
    i.handle(&WindowEvent::MouseWheel {
        device_id: dev,
        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(40.0, -80.0)),
        phase: TouchPhase::Moved,
    });
    // Physical (40, -80) / scale 2 = (20, -40) window points * (1280/2560, 800/1600) = (10, -20).
    assert_eq!(
        drain(&q),
        vec![CanvasEvent::Gesture(Gesture::Scroll {
            x: 0,
            y: 0,
            key_flags: 0,
            dx: 10.0,
            dy: -20.0,
            phase: GesturePhase::Moved,
        })]
    );
}

/// Behaviour: tiny fractional line deltas of a precision touchpad add up and send one notch per whole line, not one per tick; a change of direction drops the pending part.
#[test]
fn fractional_scroll_accumulates_into_whole_lines() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    for _ in 0..9 {
        i.mouse_wheel_lines(0.0, 0.1);
    }
    q.pump_os();
    assert!(wheels(&q).is_empty());
    i.mouse_wheel_lines(0.0, 0.25);
    assert_eq!(wheels(&q), vec![100]);
    i.mouse_wheel_lines(0.0, -0.5);
    i.mouse_wheel_lines(0.0, -0.5);
    assert_eq!(wheels(&q), vec![-100]);
}

#[test]
fn altgr_symbols_reach_the_game_only_where_altgr_is_ctrl_alt() {
    let ca = mac_mod::CONTROL | mac_mod::OPTION;
    for t in ["@", "{", "[", "\\", "€", "°", "ª"] {
        assert!(text_reaches_game(ca, t, true), "{t}");
        assert!(!text_reaches_game(ca, t, false), "{t}");
    }
    assert!(!text_reaches_game(ca, "a", true), "ctrl+alt+letter stays a shortcut");
    assert!(!text_reaches_game(ca, "\u{1}", true));
    assert!(!text_reaches_game(mac_mod::CONTROL, "@", true));
    assert!(!text_reaches_game(ca | mac_mod::CMD, "@", true));
    assert!(text_reaches_game(0, "a", false));
}

/// Behaviour: a NaN or infinite wheel delta is ignored and does not poison the fractional residue; a huge delta saturates instead of overflowing.
/// Why: the residue is never reset by a NaN, so every later scroll would be lost.
#[test]
fn non_finite_and_huge_scroll_deltas_are_guarded() {
    let (q, s) = crate::platform::WinEventQueue::new();
    let mut i = WinitInput::new(s, (800, 600), 1.0);
    i.mouse_wheel_lines(0.0, f64::NAN);
    i.mouse_wheel_lines(f64::INFINITY, 1.0);
    i.mouse_wheel_lines(0.0, 1.0);
    assert_eq!(wheels(&q), vec![100]);
    // The first `wheels` drained the queue. The huge whole delta saturates into one notch of 100, and the two
    // half lines add up to one more whole line.
    i.mouse_wheel_lines(0.0, 1.0e18);
    i.mouse_wheel_lines(0.0, 0.5);
    i.mouse_wheel_lines(0.0, 0.5);
    assert_eq!(wheels(&q), vec![100, 100]);
}
