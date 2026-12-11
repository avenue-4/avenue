//! Input respects the clip of scrolling and hidden-overflow boxes: what is scrolled out of a list is not there.
mod common;

use avenue_ui::{PointerButton, UiBackend, UiCall, UiInput, UiSession};
use avenue_ui_blitz::BlitzBackend;
use common::{page, paint};

/// A 100 px list of 50 px rows (speeds 0 to 3, so two of them are scrolled out below), and a button under the list
/// that takes the place the third row would have.
const HTML: &str = "<div>\
    <button class=\"below\" on:click=\"call('camera.zoom', 1)\">below</button>\
    <div class=\"list\">\
      <button av-for=\"s in [0, 1, 2, 3]\" class=\"row\" data-speed=\"{{ s }}\" on:click=\"call('sim.setSpeed', s)\">{{ s }}</button>\
    </div></div>";
const CSS: &str = "button { position: relative; display: block; border: 0; padding: 0; margin: 0; width: 100px; } \
    .list { position: absolute; left: 0; top: 0; width: 100px; height: 100px; overflow-y: auto; } \
    .row { height: 50px; background: #f00; } \
    .below { position: absolute; left: 0; top: 100px; height: 50px; background: #00f; }";

fn click(session: &mut UiSession<BlitzBackend>, x: f32, y: f32) -> Vec<UiCall> {
    session.input(&UiInput::PointerMove { x, y });
    session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
    session.input(&UiInput::PointerUp { x, y, button: PointerButton::Primary }).1
}

#[test]
fn a_scrolled_out_child_does_not_take_clicks_outside_its_scroll_container() {
    let mut session = page(CSS, HTML, &[], 200, 300);
    paint(&mut session);
    assert_eq!(click(&mut session, 50.0, 25.0), vec![UiCall::SimSetSpeed(0)], "a row in view");
    // The third row lies at y 100..150, under the list's lower edge, where the button below is.
    assert_eq!(click(&mut session, 50.0, 125.0), vec![UiCall::CameraZoom(1)], "the button under the list");
    // The fourth row lies at y 150..200, where nothing else is: the point belongs to the game.
    assert!(click(&mut session, 50.0, 175.0).is_empty(), "an invisible row took a click");
    assert_eq!(session.backend_mut().hit_test(50.0, 175.0), avenue_ui::Disposition::PassToGame);
}

#[test]
fn a_row_scrolled_above_its_list_does_not_take_clicks_either() {
    let css = format!("{CSS} .list {{ top: 100px; }} .below {{ top: 50px; }}");
    let mut session = page(&css, HTML, &[], 200, 300);
    paint(&mut session);
    session.input(&UiInput::Wheel { x: 50.0, y: 150.0, dx: 0.0, dy: -200.0 });
    while session.tick(1.0 / 60.0) {}
    paint(&mut session);
    // Two notches scrolled 96 px: row 0 now lies at y 4..54 and row 1 at y 54..104, above the list.
    assert_eq!(click(&mut session, 50.0, 75.0), vec![UiCall::CameraZoom(1)], "the button over the list");
    assert!(click(&mut session, 50.0, 25.0).is_empty(), "an invisible row took a click");
    assert_eq!(click(&mut session, 50.0, 125.0), vec![UiCall::SimSetSpeed(2)], "the row now in view");
}

/// What lies under clipped content takes the click even when it is raised with `z-index` (a bar of keys under the
/// advisors panel): the panel's cut-off rows must not leave the click to the game.
#[test]
fn a_raised_key_under_clipped_content_takes_the_click() {
    let html = "<div><div class=\"bar\"><button class=\"below\" on:click=\"call('camera.zoom', 1)\"></button></div>\
                <div class=\"plate\"><div class=\"tall\"></div></div></div>";
    let css = ".plate { position: absolute; left: 0; top: 0; width: 100px; height: 40px; overflow: hidden; \
               z-index: 22; } .tall { height: 300px; background: #f00; } \
               .bar { position: absolute; left: 0; top: 40px; z-index: 20; } \
               .below { display: block; width: 100px; height: 100px; border: 0; }";
    let mut session = page(css, html, &[], 200, 300);
    paint(&mut session);
    assert_eq!(click(&mut session, 20.0, 80.0), vec![UiCall::CameraZoom(1)]);
}
