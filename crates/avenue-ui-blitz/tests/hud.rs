//! The Modern L HUD through the Blitz backend: the picture, the input routing and the repaint.
mod common;

use avenue_ui::{CityMode, Disposition, FALLBACK_THEME, PointerButton, ThemeSet, UiBackend, UiCall, UiInput, UiLayer};
use common::{paint, pixel, sample_state, session};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

fn hud() -> avenue_ui::UiSession<avenue_ui_blitz::BlitzBackend> {
    session(ThemeSet::builtin(FALLBACK_THEME), WIDTH, HEIGHT, 1.0)
}

/// The middle of the first element matching `selector`.
fn middle(session: &mut avenue_ui::UiSession<avenue_ui_blitz::BlitzBackend>, selector: &str) -> (f32, f32) {
    let nodes = session.backend_mut().query(selector);
    assert!(!nodes.is_empty(), "nothing matches {selector}");
    nodes[0].rect.center()
}

/// The HUD is drawn on a transparent picture: the dock is opaque, everything else lets the city through, and
/// the minimap is a hole in the dock. Saved to /tmp for a look.
#[test]
fn the_hud_is_drawn_over_a_transparent_background() {
    let mut session = hud();
    let layer = paint(&mut session);
    assert_eq!(session.errors(), Vec::new());
    assert_eq!((layer.width, layer.height, layer.pixels.len()), (WIDTH, HEIGHT, (WIDTH * HEIGHT * 4) as usize));
    assert_eq!(pixel(&layer, WIDTH / 2, HEIGHT / 2), [0, 0, 0, 0], "the city shows in the middle");
    assert_eq!(pixel(&layer, WIDTH / 2, HEIGHT - 4), [251, 252, 254, 255], "the bar is panel-coloured and opaque");
    let minimap = session.backend_mut().view_regions();
    assert_eq!(minimap.len(), 1);
    assert_eq!(minimap[0].name, "minimap");
    let (x, y) = minimap[0].rect.center();
    assert_eq!(pixel(&layer, x as u32, y as u32), [0, 0, 0, 0], "the minimap is a hole for the game to draw into");
    assert!(minimap[0].rect.width > 200.0 && minimap[0].rect.height > 100.0);

    let over_city = common::over(&layer, [70, 110, 80]);
    common::save_png("/tmp/blitz_hud.png", WIDTH, HEIGHT, &over_city);
    common::save_png("/tmp/blitz_hud_transparent.png", WIDTH, HEIGHT, &layer.pixels);
    common::save_zoom("/tmp/blitz_hud_left.png", WIDTH, &over_city, [0, 505, 430, 215], 3);
}

/// Where the HUD draws nothing, every kind of input belongs to the city: clicks, the wheel, and the trackpad
/// gestures (pan, pinch, rotate). Over the dock the HUD takes them. No platform code is involved: the answer
/// comes from the document's own layout.
#[test]
fn transparent_areas_pass_input_to_the_city() {
    let mut session = hud();
    let (cx, cy) = (WIDTH as f32 / 2.0, HEIGHT as f32 / 2.0);
    let (bx, by) = (WIDTH as f32 / 2.0, HEIGHT as f32 - 10.0);
    let events = |x: f32, y: f32| {
        [
            UiInput::PointerMove { x, y },
            UiInput::PointerDown { x, y, button: PointerButton::Primary },
            UiInput::PointerUp { x, y, button: PointerButton::Primary },
            UiInput::PointerDown { x, y, button: PointerButton::Secondary },
            UiInput::PointerUp { x, y, button: PointerButton::Secondary },
            UiInput::Wheel { x, y, dx: 0.0, dy: -3.0 },
            UiInput::Pan { x, y, dx: 12.0, dy: 4.0 },
            UiInput::Pinch { x, y, scale: 1.1 },
            UiInput::Rotate { x, y, radians: 0.2 },
        ]
    };
    for input in events(cx, cy) {
        let (disposition, calls) = session.input(&input);
        assert_eq!(disposition, Disposition::PassToGame, "{input:?} over the city");
        assert!(calls.is_empty());
    }
    for input in events(bx, by) {
        // The wheel over a bar that has no use for it is the game's: it zooms the map.
        let wanted =
            if matches!(input, UiInput::Wheel { .. }) { Disposition::PassToGame } else { Disposition::Consumed };
        assert_eq!(session.input(&input).0, wanted, "{input:?} over the bar");
    }
    // The minimap hole is the HUD's too: the game draws there, but a click must not reach the city behind.
    let (mx, my) = middle(&mut session, "[data-av-view=minimap]");
    assert_eq!(session.input(&UiInput::Wheel { x: mx, y: my, dx: 0.0, dy: 1.0 }).0, Disposition::Consumed);
    // The gap between the two pills, above the bar, is the city's although it is inside the dock's box.
    let gap = UiInput::PointerDown { x: cx, y: HEIGHT as f32 - 80.0, button: PointerButton::Primary };
    assert_eq!(session.input(&gap).0, Disposition::PassToGame);
}

/// A click is hit-tested in the document and comes back as the typed call the template declared.
#[test]
fn clicks_dispatch_typed_calls() {
    let mut session = hud();
    let click = |session: &mut avenue_ui::UiSession<_>, selector: &str| {
        let (x, y) = middle(session, selector);
        let (down, none) = session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
        assert_eq!(down, Disposition::Consumed);
        assert!(none.is_empty(), "nothing happens until the button is released");
        session.input(&UiInput::PointerUp { x, y, button: PointerButton::Primary }).1
    };
    assert_eq!(click(&mut session, ".av-spd[data-speed=\"0\"]"), [UiCall::SimSetSpeed(0)]);
    assert_eq!(click(&mut session, ".av-spd[data-speed=\"3\"]"), [UiCall::SimSetSpeed(3)]);
    // The icon inside the button is hit first; the action is found on the button above it.
    assert_eq!(click(&mut session, ".av-spd[data-speed=\"1\"] svg"), [UiCall::SimSetSpeed(1)]);
    assert_eq!(click(&mut session, ".av-mode[data-mode=god]"), [UiCall::CitySetMode(CityMode::God)]);
    assert_eq!(click(&mut session, ".av-cb[data-cam=zoom-in]"), [UiCall::CameraZoom(1)]);
    assert_eq!(click(&mut session, ".av-cb[data-cam=rotate-ccw]"), [UiCall::CameraRotate(-1)]);
    assert_eq!(session.click(".av-cb[data-cam=zoom-out]"), Some(vec![UiCall::CameraZoom(-1)]));
    assert_eq!(session.click(".no-such-thing"), None);

    // Pressing on a button and releasing somewhere else is not a click.
    let (x, y) = middle(&mut session, ".av-spd[data-speed=\"2\"]");
    session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
    let (released, calls) = session.input(&UiInput::PointerUp { x: 640.0, y: 300.0, button: PointerButton::Primary });
    assert_eq!(released, Disposition::Consumed, "the release ends a press that began on the HUD");
    assert!(calls.is_empty());
}

/// The state drives the picture: the pressed speed button follows `speed`, and a change repaints only the part
/// of the picture around what changed, with the same result as painting everything again.
#[test]
fn a_state_change_repaints_only_what_changed() {
    let mut session = hud();
    let mut layer = paint(&mut session);
    assert!(session.backend().stats().full);
    assert!(!session.paint(&mut layer), "nothing changed, nothing is painted");
    assert!(session.backend_mut().query(".av-spd.on")[0].actions[0].contains("SimSetSpeed\":2"));

    let mut state = sample_state();
    state.speed = 0;
    state.date.label = "Apr 2004".into();
    state.funds.balance += 2_250;
    assert_eq!(session.set_state(&state).changed.len(), 3);
    assert!(session.paint(&mut layer));
    let stats = session.backend().stats();
    assert!(!stats.full, "only a part is repainted: {stats:?}");
    assert_eq!(layer.damage, Some(stats.area));
    assert!(stats.area[1] > HEIGHT / 2, "the damage is down in the dock: {stats:?}");
    assert!(session.backend_mut().query(".av-spd.on")[0].actions[0].contains("SimSetSpeed\":0"));

    // The buttons fade to their new look (a CSS transition); when that is over, the picture is the one a fresh
    // session paints from scratch for the same state. Blurred shadows may round one step differently when only
    // a part is painted, so the comparison allows that much.
    while session.tick(0.05) {
        session.paint(&mut layer);
        assert!(!session.backend().stats().full, "the fade repaints the same part");
    }
    session.paint(&mut layer);
    let mut fresh = hud();
    fresh.set_state(&state);
    let mut reference = UiLayer::default();
    fresh.paint(&mut reference);
    let worst = layer.pixels.iter().zip(&reference.pixels).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst <= 2, "a partial repaint must equal a full one (worst channel difference {worst})");
}

/// Hovering a button repaints a few thousand pixels, not the screen.
#[test]
fn hover_repaints_a_small_area() {
    let mut session = hud();
    let mut layer = paint(&mut session);
    let before = layer.clone();
    let (x, y) = middle(&mut session, ".av-spd[data-speed=\"3\"]");
    session.input(&UiInput::PointerMove { x, y });
    assert!(session.paint(&mut layer));
    // The hover colour fades in.
    while session.tick(0.05) {
        session.paint(&mut layer);
    }
    session.paint(&mut layer);
    let [_, _, w, h] = session.backend().stats().area;
    assert!(w * h < 120 * 120, "the hover damage is {w}x{h}");
    assert_ne!(pixel(&layer, x as u32 - 10, y as u32 - 8), pixel(&before, x as u32 - 10, y as u32 - 8));
    // Small, and still everything the hover changed: the picture is the one a full repaint draws.
    session.backend_mut().invalidate();
    let mut full = UiLayer::default();
    session.paint(&mut full);
    let differing = layer.pixels.iter().zip(&full.pixels).filter(|(a, b)| a.abs_diff(**b) > 2).count();
    assert_eq!(differing, 0, "the partial repaints miss part of the hover");
}

/// A hover style can reach past the element under the pointer: a wide row lights up when the pointer is on the small
/// label inside it, and a key lights its caption that stands further along. The repaint after the pointer moves on
/// and off must show the same picture as a full repaint.
#[test]
fn a_hover_repaint_matches_a_full_repaint() {
    let css = ".row { position: absolute; left: 10px; top: 10px; width: 600px; height: 40px; background: rgb(0, 0, 80); } \
               .row:hover { background: rgb(200, 0, 0); } \
               .row b { display: block; width: 16px; height: 16px; margin: 12px; background: rgb(0, 120, 0); } \
               .pair { position: absolute; left: 10px; top: 100px; width: 600px; height: 30px; } \
               .key { position: absolute; left: 0; top: 0; width: 20px; height: 20px; background: rgb(0, 0, 80); } \
               .cap { position: absolute; left: 400px; top: 0; width: 60px; height: 20px; background: rgb(0, 80, 80); } \
               .key:hover + .cap { background: rgb(200, 200, 0); }";
    let html = "<div><div class=\"row\"><b></b></div><div class=\"pair\"><i class=\"key\"></i><i class=\"cap\"></i></div></div>";
    let mut session = common::page(css, html, &[], 800, 300);
    let mut layer = UiLayer::default();
    session.paint(&mut layer);
    let check = |session: &mut avenue_ui::UiSession<avenue_ui_blitz::BlitzBackend>, layer: &mut UiLayer, at: &str| {
        session.paint(layer);
        assert!(!session.backend().stats().full, "{at}: a hover repaints part of the picture");
        session.backend_mut().invalidate();
        let mut full = UiLayer::default();
        session.paint(&mut full);
        let differing = layer.pixels.iter().zip(&full.pixels).filter(|(a, b)| a.abs_diff(**b) > 2).count();
        assert_eq!(differing, 0, "{at}: the partial repaint misses what the hover changed");
    };
    for (selector, at) in [(".row b", "on the label"), (".key", "on the key")] {
        let (x, y) = middle(&mut session, selector);
        session.input(&UiInput::PointerMove { x, y });
        check(&mut session, &mut layer, at);
        session.input(&UiInput::PointerMove { x: 790.0, y: 290.0 });
        check(&mut session, &mut layer, &format!("{at}, then off"));
    }
}

/// A host's window system asks who owns a point before it routes an event there (and asks for points nobody is
/// pointing at). The answer must be the same as an event's would be, and asking must change nothing: no hover,
/// so no repaint.
#[test]
fn hit_test_answers_without_hovering() {
    let mut session = hud();
    let mut layer = paint(&mut session);
    let (x, y) = middle(&mut session, ".av-spd[data-speed=\"3\"]");
    assert_eq!(session.hit_test(x, y), Disposition::Consumed);
    assert_eq!(session.hit_test(WIDTH as f32 / 2.0, HEIGHT as f32 / 3.0), Disposition::PassToGame);
    assert!(!session.tick(0.05) && !session.paint(&mut layer), "asking hovered nothing");
    // The same point as an event does hover.
    session.input(&UiInput::PointerMove { x, y });
    assert!(session.paint(&mut layer));
}

/// Resizing lays the HUD out again for the new size and scale; at scale 2 everything is twice as big in pixels
/// while positions in logical pixels stay the same.
#[test]
fn resize_and_scale() {
    let mut session = hud();
    let logical = session.backend_mut().query(".av-bar")[0].rect;
    session.resize(avenue_ui::Size { width: WIDTH * 2, height: HEIGHT * 2 }, 2.0);
    let layer = paint(&mut session);
    assert_eq!((layer.width, layer.height), (WIDTH * 2, HEIGHT * 2));
    assert_eq!(session.backend_mut().query(".av-bar")[0].rect, logical);
    assert_eq!(pixel(&layer, WIDTH, HEIGHT * 2 - 8), [251, 252, 254, 255]);
    assert_eq!(pixel(&layer, WIDTH, HEIGHT), [0, 0, 0, 0]);
}

/// The three ways to change the UI, through the real engine: a tokens-only theme recolours the dock (tier 1), a
/// theme template extends the Core's status bar (tier 2), and a mod's fragment lands in a slot with its scoped
/// style (tier 3). A broken theme file falls back to the Core and says so in a toast.
#[test]
fn themes_and_mod_fragments_through_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "theme.toml",
        "id = \"noite\"\nname = \"Noite\"\nversion = \"0.1.0\"\nkind = \"ui-theme\"\nextends = \"modern-l\"\n\n\
         [[ui.fragment]]\nslot = \"toolbar\"\nentry = \"ui/zone-tools.html\"\n",
    );
    write(
        "ui/tokens.scss",
        "$panel: #161c24;\n:root { --av-panel: #{$panel}; --av-ink: #e8eef5; --av-well: #232c38; }\n",
    );
    write(
        "ui/templates/status-bar.html",
        "<av-extend template=\"status-bar\"><av-fill slot=\"bar-right\"><div class=\"av-pill night\">Night</div></av-fill></av-extend>",
    );
    write(
        "ui/zone-tools.html",
        "<style>.zt { background: rgb(200, 30, 30); width: 40px; height: 20px; }</style>\
         <button class=\"zt\" on:click=\"call('mod.action', 'noite', 'zones')\">Z</button>",
    );
    let themes = ThemeSet::load_dir(dir.path());
    assert_eq!(themes.errors, Vec::new());
    let mut session = session(themes, WIDTH, HEIGHT, 1.0);
    let layer = paint(&mut session);
    common::save_png("/tmp/blitz_hud_noite.png", WIDTH, HEIGHT, &common::over(&layer, [70, 110, 80]));
    assert_eq!(
        pixel(&layer, WIDTH / 2 + 200, HEIGHT - 4),
        [0x16, 0x1c, 0x24, 255],
        "tier 1: the bar took the theme's colour"
    );
    assert_eq!(session.backend_mut().query(".av-bar .night").len(), 1, "tier 2: the slot was filled");
    assert_eq!(session.backend_mut().query(".av-bar .av-funds").len(), 1, "tier 2: the Core's bar is still there");
    let (x, y) = middle(&mut session, "[data-av-fragment=noite] .zt");
    assert_eq!(
        pixel(&layer, x as u32 - 15, y as u32 - 7),
        [200, 30, 30, 255],
        "tier 3: the fragment's own style applies"
    );
    assert_eq!(
        session.click("[data-av-fragment=noite] .zt"),
        Some(vec![UiCall::ModAction {
            mod_id: "noite".into(),
            action: "zones".into(),
            payload: serde_json::Value::Null
        }])
    );

    // The same folder with a broken template: the Core's bar shows, and a toast says what is wrong.
    write("ui/templates/status-bar.html", "<div>\n<span>\n</div>");
    session.reload(ThemeSet::load_dir(dir.path()));
    assert_eq!(session.backend_mut().query(".av-bar .night").len(), 0);
    assert_eq!(session.backend_mut().query(".av-bar .av-funds").len(), 1);
    let toast = session.backend_mut().query(".av-toast-error");
    assert_eq!(toast.len(), 1);
    assert!(toast[0].text.contains("status-bar.html:3"), "{}", toast[0].text);
}

/// A template that nests deeper than the tree limit is cut off by the renderer and the document builder alike:
/// painting it must come back, not overflow the stack. It runs on a thread with the game thread's stack (64 MiB, see
/// `avenue` main), where the game paints: a tree at the limit is laid out and painted recursively, and a debug build
/// on Windows needs more than a test thread's 2 MiB for that.
#[test]
fn a_very_deep_tree_is_cut_off_instead_of_overflowing_the_stack() {
    use avenue_ui::template::Template;
    use avenue_ui::theme::ThemeLayer;

    let on_game_stack = std::thread::Builder::new().stack_size(64 << 20).spawn(|| {
        let nest = format!("{}<av-include template=\"deep\"/>{}", "<div>".repeat(100), "</div>".repeat(100));
        let mut layer = ThemeLayer { id: "deep".into(), ..ThemeLayer::default() };
        layer.templates.insert("hud".into(), Template::parse("<av-include template=\"deep\"/>").unwrap());
        layer.templates.insert("deep".into(), Template::parse(&nest).unwrap());
        let mut themes = ThemeSet::default();
        themes.layers.push(layer);
        let mut session = session(themes, 320, 200, 1.0);
        let painted = paint(&mut session);
        assert_eq!((painted.width, painted.height), (320, 200));
        assert!(!session.errors().is_empty(), "the cut is reported");
    });
    on_game_stack.expect("the thread starts").join().expect("the deep tree paints");
}
