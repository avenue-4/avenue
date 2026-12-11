//! The Console's text field and scrolling lists behave like native ones: a blinking caret with the usual editing keys,
//! and lists that glide after a wheel notch and follow a trackpad pixel for pixel.
mod common;

use avenue_ui::{
    Disposition, PointerButton, Rect, Size, ThemeSet, UiBackend, UiInput, UiKey, UiLayer, UiSession, UiStateSnapshot,
};
use avenue_ui_blitz::BlitzBackend;
use common::pixel;

fn console(vertical: bool, width: u32, height: u32) -> UiSession<BlitzBackend> {
    let mut state: UiStateSnapshot =
        serde_json::from_str(include_str!("common/console.json")).expect("the sample state reads");
    if vertical {
        state.hud_layout = "vertical".into();
    }
    let size = Size { width, height };
    let mut session = UiSession::new(BlitzBackend::new(size, 1.0), ThemeSet::builtin("default"), size, 1.0);
    session.set_state(&state);
    session
}

fn rect(session: &mut UiSession<BlitzBackend>, selector: &str) -> Rect {
    session.query(selector).first().unwrap_or_else(|| panic!("nothing matches {selector}")).rect
}

fn count(session: &mut UiSession<BlitzBackend>, selector: &str) -> usize {
    session.query(selector).len()
}

/// The text of the search field, without its placeholder.
fn text(session: &mut UiSession<BlitzBackend>) -> String {
    session.query(".tray .search .q").iter().map(|n| n.text.as_str()).collect()
}

/// The text left of the caret.
fn before_caret(session: &mut UiSession<BlitzBackend>) -> String {
    session.query(".tray .search .q").first().map(|n| n.text.clone()).unwrap_or_default()
}

fn focused() -> UiSession<BlitzBackend> {
    let mut session = console(false, 1600, 900);
    session.click(".key[data-key=transport]").unwrap();
    session.click(".tray .search").unwrap();
    session.input(&UiInput::PointerLeave);
    settle(&mut session);
    // The caret's period starts here.
    session.input(&UiInput::Key(UiKey::End));
    session
}

/// Lets the keys' short transitions and any glide finish.
fn settle(session: &mut UiSession<BlitzBackend>) {
    let mut layer = UiLayer::default();
    session.paint(&mut layer);
    for _ in 0..300 {
        if !session.tick(1.0 / 60.0) {
            break;
        }
        session.paint(&mut layer);
    }
    session.paint(&mut layer);
}

fn type_text(session: &mut UiSession<BlitzBackend>, text: &str) {
    for c in text.chars() {
        assert_eq!(session.input(&UiInput::Char(c)).0, Disposition::Consumed);
    }
}

fn press(session: &mut UiSession<BlitzBackend>, key: UiKey) {
    assert_eq!(session.input(&UiInput::Key(key)).0, Disposition::Consumed, "{key:?} is the field's");
}

/// Whether the caret is lit in the picture.
fn caret_lit(session: &mut UiSession<BlitzBackend>, layer: &mut UiLayer) -> bool {
    session.paint(layer);
    let caret = rect(session, ".tray .search .caret");
    let (x, y) = caret.center();
    let [r, _, b, _] = pixel(layer, x as u32, y as u32);
    r > 200 && b < 140
}

#[test]
fn the_caret_blinks_and_every_keystroke_shows_it_again() {
    let mut session = focused();
    let mut layer = UiLayer::default();
    assert!(caret_lit(&mut session, &mut layer), "lit as soon as the field has the keyboard");
    assert!(!session.tick(0.5), "nothing changes before the half period");
    assert!(!session.backend().needs_paint(), "and nothing is repainted");
    assert!(session.tick(0.04), "530 ms: it goes out");
    assert!(session.backend().needs_paint());
    assert!(!caret_lit(&mut session, &mut layer));
    assert!(layer.damage.is_some_and(|[_, _, w, h]| w < 100 && h < 100), "only the caret is repainted");
    assert!(session.tick(0.53));
    assert!(caret_lit(&mut session, &mut layer), "and comes back");
    session.tick(0.53);
    assert!(!caret_lit(&mut session, &mut layer));
    type_text(&mut session, "a");
    assert!(caret_lit(&mut session, &mut layer), "a keystroke lights it at once");
    session.tick(0.53);
    session.click(".tray .search").unwrap();
    session.input(&UiInput::PointerLeave);
    assert!(caret_lit(&mut session, &mut layer), "and so does a click");
}

#[test]
fn an_unfocused_field_costs_no_frames() {
    let mut session = focused();
    press(&mut session, UiKey::Escape);
    assert_eq!(count(&mut session, ".tray .search .caret"), 0);
    settle(&mut session);
    for _ in 0..100 {
        assert!(!session.tick(0.1));
        assert!(!session.backend().needs_paint());
    }
}

#[test]
fn the_arrows_home_and_end_move_the_caret() {
    let mut session = focused();
    type_text(&mut session, "rail");
    press(&mut session, UiKey::Left);
    press(&mut session, UiKey::Left);
    assert_eq!(before_caret(&mut session), "ra");
    type_text(&mut session, "X");
    assert_eq!((before_caret(&mut session).as_str(), text(&mut session).as_str()), ("raX", "raXil"));
    press(&mut session, UiKey::Home);
    assert_eq!(before_caret(&mut session), "");
    press(&mut session, UiKey::Left);
    assert_eq!(before_caret(&mut session), "", "it stops at the start");
    press(&mut session, UiKey::Right);
    assert_eq!(before_caret(&mut session), "r");
    press(&mut session, UiKey::End);
    press(&mut session, UiKey::Right);
    assert_eq!(before_caret(&mut session), "raXil", "and at the end");
}

#[test]
fn backspace_and_delete_remove_on_either_side_of_the_caret() {
    let mut session = focused();
    type_text(&mut session, "ab cd");
    press(&mut session, UiKey::Left);
    press(&mut session, UiKey::Left);
    press(&mut session, UiKey::Backspace);
    assert_eq!(text(&mut session), "abcd", "the space before the caret");
    press(&mut session, UiKey::Delete);
    assert_eq!((before_caret(&mut session).as_str(), text(&mut session).as_str()), ("ab", "abd"));
    press(&mut session, UiKey::End);
    press(&mut session, UiKey::Delete);
    press(&mut session, UiKey::Home);
    press(&mut session, UiKey::Backspace);
    assert_eq!(text(&mut session), "abd", "nothing to remove past the ends");
}

#[test]
fn select_all_is_highlighted_and_typing_overwrites_it() {
    let mut session = focused();
    type_text(&mut session, "rail");
    press(&mut session, UiKey::SelectAll);
    assert_eq!(count(&mut session, ".tray .search .caret"), 0);
    let mark = rect(&mut session, ".tray .search .mark");
    assert!(mark.width > 10.0, "{mark:?}");
    let mut layer = UiLayer::default();
    session.paint(&mut layer);
    let [r, _, b, _] = pixel(&layer, mark.x as u32 + 1, mark.y as u32 + 1);
    assert!(r > b + 30, "the selection is tinted: {r} {b}");
    type_text(&mut session, "b");
    assert_eq!(text(&mut session), "b");
    assert_eq!(count(&mut session, ".tray .search .mark"), 0);
    press(&mut session, UiKey::SelectAll);
    press(&mut session, UiKey::Backspace);
    assert_eq!(text(&mut session), "");
    type_text(&mut session, "bus");
    press(&mut session, UiKey::SelectAll);
    press(&mut session, UiKey::Left);
    assert_eq!(before_caret(&mut session), "", "an arrow drops the selection at its end");
}

#[test]
fn a_click_puts_the_caret_between_the_letters() {
    let mut session = focused();
    type_text(&mut session, "monorail station");
    let all = rect(&mut session, ".tray .search .q");
    assert!(all.width > 40.0, "{all:?}");
    let click = |session: &mut UiSession<BlitzBackend>, x: f32| {
        let y = all.y + all.height / 2.0;
        session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
        session.input(&UiInput::PointerUp { x, y, button: PointerButton::Primary });
        before_caret(session)
    };
    let field = rect(&mut session, ".tray .search");
    assert_eq!(click(&mut session, field.x + 3.0), "", "left of the text");
    let middle = click(&mut session, all.x + all.width / 2.0);
    assert!((5..=11).contains(&middle.len()), "{middle:?}");
    assert_eq!(text(&mut session), "monorail station");
}

#[test]
fn a_long_text_keeps_the_caret_in_sight() {
    let mut session = focused();
    type_text(&mut session, "a very long search for a monorail bus st");
    let inside = |session: &mut UiSession<BlitzBackend>| {
        let (field, caret) = (rect(session, ".tray .search .txt"), rect(session, ".tray .search .caret"));
        caret.x >= field.x - 0.5 && caret.x + caret.width <= field.x + field.width + 0.5
    };
    assert!(inside(&mut session), "at the end");
    press(&mut session, UiKey::Home);
    assert!(inside(&mut session), "back at the start");
}

/// In a text longer than its line the caret moves inside the line, as in a native field: Left steps it back over
/// the letters while the text stays where it is, and a click leaves it where the player clicked. The line scrolls
/// only when the caret would leave it.
#[test]
fn in_a_long_text_the_caret_moves_and_the_text_stays() {
    let mut session = focused();
    type_text(&mut session, "a very long search for a monorail bus st");
    let caret_x = |session: &mut UiSession<BlitzBackend>| rect(session, ".tray .search .caret").x;
    let text_x = |session: &mut UiSession<BlitzBackend>| rect(session, ".tray .search .q").x;
    let (end, start) = (caret_x(&mut session), text_x(&mut session));
    for _ in 0..3 {
        press(&mut session, UiKey::Left);
    }
    assert!(caret_x(&mut session) < end - 6.0, "three letters back: {} against {end}", caret_x(&mut session));
    // The parts of the text are measured one by one, so the line's width may round differently by a fraction of a
    // pixel; a letter is several pixels wide.
    assert!((text_x(&mut session) - start).abs() < 2.0, "the text stays: {} against {start}", text_x(&mut session));
    // A click in the middle of the line puts the caret there, not at the line's right edge.
    let line = rect(&mut session, ".tray .search .txt");
    let (x, y) = line.center();
    session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
    session.input(&UiInput::PointerUp { x, y, button: PointerButton::Primary });
    let clicked = caret_x(&mut session);
    assert!((clicked - x).abs() < 8.0, "the caret is at the click: {clicked} against {x}");
    assert!((text_x(&mut session) - start).abs() < 2.0, "the text stays after the click");
    // Back at the start, Right walks the caret across the line before the text moves.
    press(&mut session, UiKey::Home);
    let home = caret_x(&mut session);
    press(&mut session, UiKey::Right);
    press(&mut session, UiKey::Right);
    assert!(caret_x(&mut session) > home + 4.0, "two letters on: {} against {home}", caret_x(&mut session));
    assert!(caret_x(&mut session) < line.x + line.width - 1.0, "still inside the line");
}

#[test]
fn a_focused_field_takes_every_key() {
    let mut session = focused();
    for c in [' ', '1', '2', '3', 'q', 'b'] {
        assert_eq!(session.input(&UiInput::Char(c)).0, Disposition::Consumed, "{c:?}");
    }
    for key in [UiKey::Left, UiKey::Right, UiKey::Home, UiKey::End, UiKey::Delete, UiKey::SelectAll] {
        press(&mut session, key);
    }
    assert!(session.editing().is_some());
    press(&mut session, UiKey::Escape);
    assert!(session.editing().is_none());
    for input in [UiInput::Char('q'), UiInput::Key(UiKey::Left), UiInput::Key(UiKey::SelectAll)] {
        assert_eq!(session.input(&input).0, Disposition::PassToGame, "{input:?} is the game's again");
    }
}

/// A long catalog in the vertical layout, and a point over it.
fn long_list() -> (UiSession<BlitzBackend>, f32, f32) {
    let mut session = console(true, 1280, 720);
    session.click(".side-menu [data-key=civic]").unwrap();
    session.click(".side-sub [data-group=parks]").unwrap();
    session.input(&UiInput::PointerLeave);
    settle(&mut session);
    let (x, y) = rect(&mut session, ".side-cat .cat-body").center();
    (session, x, y)
}

fn first_tile_y(session: &mut UiSession<BlitzBackend>) -> f32 {
    rect(session, ".side-cat .tile").y
}

#[test]
fn a_wheel_notch_glides_to_its_target_and_then_stops() {
    let (mut session, x, y) = long_list();
    let mut layer = UiLayer::default();
    session.paint(&mut layer);
    let start = first_tile_y(&mut session);
    let renders = session.renders();
    session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
    assert_eq!(first_tile_y(&mut session), start, "the notch itself does not jump");
    let mut seen = vec![start];
    while session.tick(1.0 / 60.0) {
        session.paint(&mut layer);
        seen.push(first_tile_y(&mut session));
        assert!(seen.len() < 60, "it never settles: {seen:?}");
    }
    assert!(seen.len() > 5, "several frames of motion: {seen:?}");
    assert!(seen.windows(2).all(|w| w[1] < w[0]), "steadily one way: {seen:?}");
    assert!((seen[1] - seen[0]).abs() > (seen[seen.len() - 1] - seen[seen.len() - 2]).abs(), "easing out: {seen:?}");
    assert!((start - 48.0 - seen[seen.len() - 1]).abs() < 0.01, "exactly one notch: {seen:?}");
    session.paint(&mut layer);
    assert!(!session.tick(1.0 / 60.0) && !session.backend().needs_paint(), "idle once settled");
    assert_eq!(session.renders(), renders, "scrolling renders no template");
}

#[test]
fn notches_add_up_stop_at_the_ends_and_turn_round_at_once() {
    let (mut session, x, y) = long_list();
    let start = first_tile_y(&mut session);
    for _ in 0..3 {
        session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
    }
    settle(&mut session);
    assert!((start - 144.0 - first_tile_y(&mut session)).abs() < 0.01);
    for _ in 0..80 {
        session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: 100.0 });
    }
    settle(&mut session);
    assert_eq!(first_tile_y(&mut session), start, "the top is the top");
    // A pending glide down is dropped when the wheel turns the other way.
    session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
    session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
    session.tick(1.0 / 60.0);
    let part = first_tile_y(&mut session);
    session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: 100.0 });
    session.tick(1.0 / 60.0);
    assert!(first_tile_y(&mut session) > part, "it goes up at once");
}

#[test]
fn a_trackpad_scrolls_pixel_for_pixel() {
    let (mut session, x, y) = long_list();
    let start = first_tile_y(&mut session);
    let renders = session.renders();
    for dy in [-0.5, -0.5, -2.25, -11.0] {
        assert_eq!(session.input(&UiInput::Pan { x, y, dx: 0.0, dy }).0, Disposition::Consumed);
    }
    assert!((start - 14.25 - first_tile_y(&mut session)).abs() < 0.01, "{}", start - first_tile_y(&mut session));
    assert!(!session.tick(1.0 / 60.0), "no glide on top of the system's own momentum");
    assert_eq!(session.renders(), renders);
    // The host takes the gesture only where something scrolls: not over the game, nor over a plain bar.
    assert!(session.backend_mut().scrolls_at(x, y));
    assert!(!session.backend_mut().scrolls_at(900.0, 200.0));
    assert_eq!(session.input(&UiInput::Pan { x: 900.0, y: 200.0, dx: 0.0, dy: -9.0 }).0, Disposition::PassToGame);
    let (x, y) = rect(&mut session, ".strip").center();
    assert!(!session.backend_mut().scrolls_at(x, y));
}

/// Behaviour: a trackpad or wheel delta, or a tick, that is not a finite number (NaN, infinity) moves nothing, and the
/// list scrolls normally afterwards. Why: the delta went straight into the list's scroll offset, the clamp kept the
/// NaN, and the next wheel notch over that list panicked in `f64::clamp` with NaN bounds, taking the game down.
#[test]
fn a_delta_that_is_not_a_number_moves_nothing_and_breaks_nothing() {
    let (mut session, x, y) = long_list();
    let start = first_tile_y(&mut session);
    for dy in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        session.input(&UiInput::Pan { x, y, dx: 0.0, dy });
        session.input(&UiInput::Wheel { x, y, dx: 0.0, dy });
        session.input(&UiInput::Wheel { x, y, dx: dy, dy: 0.0 });
    }
    session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
    session.tick(f32::NAN);
    settle(&mut session);
    let after = first_tile_y(&mut session);
    assert!(after.is_finite(), "the list's position is {after}");
    assert!((start - 48.0 - after).abs() < 0.01, "only the one real notch moved the list: {start} -> {after}");
}

/// Behaviour: over a catalog list whose content fits (the two health lots: nothing to scroll, its maximum scroll is
/// 0), a wheel notch and a trackpad pan are still the UI's (the city under it does not zoom), but nothing moves: no
/// glide starts and nothing needs repainting; the parks list in the same window, longer than its room, scrolls. Why:
/// a zero scroll range is the common case of a short catalog page, and a list that cannot move must not keep the
/// frame loop busy or repaint itself on every gesture.
#[test]
fn a_list_with_nothing_to_scroll_takes_the_wheel_but_moves_nothing() {
    let group = |name: &str| {
        let mut session = console(true, 1280, 720);
        session.click(".side-menu [data-key=civic]").unwrap();
        session.click(&format!(".side-sub [data-group={name}]")).unwrap();
        session.input(&UiInput::PointerLeave);
        settle(&mut session);
        let (x, y) = rect(&mut session, ".side-cat .cat-body").center();
        (session, x, y)
    };
    let (mut parks, x, y) = group("parks");
    let before = first_tile_y(&mut parks);
    parks.input(&UiInput::Pan { x, y, dx: 0.0, dy: -9.0 });
    assert!(first_tile_y(&mut parks) < before, "the parks list is longer than its room and scrolls");
    let (mut health, x, y) = group("health");
    assert_eq!(count(&mut health, ".side-cat .tile"), 2);
    let mut layer = UiLayer::default();
    health.input(&UiInput::PointerMove { x, y });
    settle(&mut health);
    health.paint(&mut layer);
    assert!(!health.backend().needs_paint());
    let before = first_tile_y(&mut health);
    assert_eq!(health.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 }).0, Disposition::Consumed);
    assert_eq!(health.input(&UiInput::Pan { x, y, dx: 0.0, dy: -9.0 }).0, Disposition::Consumed);
    assert!(!health.tick(1.0 / 60.0), "no glide over a list that cannot move");
    assert!(!health.backend().needs_paint(), "nothing to repaint over a list that cannot move");
    assert_eq!(first_tile_y(&mut health), before);
}

/// The repaint of a scroll covers only the list, and looks exactly like painting everything again.
#[test]
fn a_scroll_repaint_matches_a_full_repaint() {
    let (mut session, x, y) = long_list();
    let mut layer = UiLayer::default();
    session.paint(&mut layer);
    session.input(&UiInput::Pan { x, y, dx: 0.0, dy: -37.0 });
    assert!(session.paint(&mut layer));
    assert!(!session.backend().stats().full, "only the list");
    session.backend_mut().invalidate();
    let mut full = UiLayer::default();
    session.paint(&mut full);
    let differing = layer.pixels.iter().zip(&full.pixels).filter(|(a, b)| a.abs_diff(**b) > 2).count();
    assert_eq!(differing, 0);
}
