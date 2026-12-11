//! What CSS the pinned Blitz release really draws, feature by feature, probed in the pixels.
//!
//! Each case states what was observed with Blitz 0.3.0-beta.6 and the Vello CPU renderer. The known defects are
//! asserted as they are: when an upgrade fixes one, its test fails and the theme's workaround can go.
mod common;

use avenue_ui::{UiBackend, UiInput, UiStateSnapshot};
use common::{ink, page, paint, pixel};

const FIGTREE_TTF: &[u8] = include_bytes!("../../avenue-ui/assets/fonts/Figtree.ttf");
const FIGTREE_OTF: &[u8] = include_bytes!("fonts/Figtree-Regular.otf");
const FIGTREE_WOFF: &[u8] = include_bytes!("fonts/figtree.woff");
const FIGTREE_WOFF2: &[u8] = include_bytes!("fonts/figtree.woff2");

const BOX: &str = "<div class=\"b\"></div>";
/// A 40 px red square with its top left corner at (40, 40).
const SQUARE: &str = "position:absolute;left:40px;top:40px;width:40px;height:40px;background:#f00;";
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

/// Paints `BOX` styled by `css` on a 120 px canvas and reads the given pixels.
fn probe<const N: usize>(css: &str, points: [(u32, u32); N]) -> [[u8; 4]; N] {
    let mut session = page(css, BOX, &[], 120, 120);
    let layer = paint(&mut session);
    points.map(|(x, y)| pixel(&layer, x, y))
}

/// The inverted corners of the dock are radial gradients with a transparent centre: supported, antialiased.
#[test]
fn radial_gradient_with_transparent_stop() {
    let [centre, far, edge] = probe(
        ".b{width:40px;height:40px;background:radial-gradient(circle at 0 0, transparent 19px, #f00 21px)}",
        [(2, 2), (38, 38), (14, 14)],
    );
    assert_eq!(centre, CLEAR);
    assert_eq!(far, RED);
    assert!(edge[3] > 0 && edge[3] < 255, "the edge of the disc is antialiased: {edge:?}");
}

/// Linear and conic gradients draw too.
#[test]
fn linear_and_conic_gradients() {
    let [left, right] =
        probe(".b{width:40px;height:40px;background:linear-gradient(90deg, #f00, #00f)}", [(1, 20), (38, 20)]);
    assert!(left[0] > 230 && right[2] > 230, "{left:?} {right:?}");
    let [a, b] = probe(".b{width:40px;height:40px;background:conic-gradient(#f00, #00f)}", [(30, 10), (10, 30)]);
    assert!(a[0] > a[2] && b[2] > b[0], "{a:?} {b:?}");
}

/// `box-shadow`: spread, blur and inset all draw. This is what the theme's outlines and rings are made of.
#[test]
fn box_shadow_spread_blur_and_inset() {
    let [ring, inside, outside] =
        probe(&format!(".b{{{SQUARE}box-shadow:0 0 0 4px #00f}}"), [(38, 60), (60, 60), (34, 60)]);
    assert_eq!((ring, inside, outside), (BLUE, RED, CLEAR));
    let [below, above] = probe(&format!(".b{{{SQUARE}box-shadow:0 8px 16px rgba(0,0,0,.5)}}"), [(60, 92), (60, 30)]);
    assert!(below[3] > 10 && below[..3] == [0, 0, 0], "a soft shadow below the box: {below:?}");
    assert_eq!(above, CLEAR);
    let [edge, middle] = probe(&format!(".b{{{SQUARE}box-shadow:inset 0 0 0 4px #00f}}"), [(41, 60), (60, 60)]);
    assert_eq!((edge, middle), (BLUE, RED));
}

/// `filter: drop-shadow` draws, with a defect: the shadow is cut off at the top and left of the element's box
/// (only what falls to the right and below survives), and an element at x = 0 loses its first pixel column.
/// The theme therefore outlines the dock with `box-shadow` instead of a `drop-shadow` filter.
#[test]
fn filter_drop_shadow_is_clipped_at_the_top_left() {
    let [shadow, body] = probe(&format!(".b{{{SQUARE}filter:drop-shadow(8px 8px 0 #00f)}}"), [(84, 84), (60, 60)]);
    assert_eq!((shadow, body), (BLUE, RED), "an offset shadow to the bottom right is drawn");

    let [left, right, top, bottom] =
        probe(&format!(".b{{{SQUARE}filter:drop-shadow(0 0 6px #00f)}}"), [(36, 60), (84, 60), (60, 36), (60, 84)]);
    assert!(right[3] > 40 && bottom[3] > 40, "the glow shows right and below: {right:?} {bottom:?}");
    assert_eq!((left, top), (CLEAR, CLEAR), "known defect: no glow left and above (fixed? drop the workaround)");

    let [first, second] = probe(
        ".b{position:absolute;left:0;top:40px;width:40px;height:40px;background:#f00;filter:drop-shadow(0 0 1px #00f)}",
        [(0, 60), (1, 60)],
    );
    assert_eq!((first, second), (CLEAR, RED), "known defect: a filtered element at x = 0 loses a pixel column");
}

/// `filter: blur` has the same top-left cut.
#[test]
fn filter_blur_is_clipped_at_the_top_left() {
    let [left, right, middle] = probe(&format!(".b{{{SQUARE}filter:blur(4px)}}"), [(37, 60), (82, 60), (60, 60)]);
    assert!(right[3] > 20, "the blur spreads to the right: {right:?}");
    assert_eq!(left, CLEAR, "known defect: nothing spreads to the left");
    assert_eq!(middle, RED);
}

/// `clip-path` with the basic shapes: circle, polygon and rounded inset.
#[test]
fn clip_path_basic_shapes() {
    let [corner, centre] =
        probe(".b{width:40px;height:40px;background:#f00;clip-path:circle(20px at 20px 20px)}", [(1, 1), (20, 20)]);
    assert_eq!((corner, centre), (CLEAR, RED));
    let [kept, cut] =
        probe(".b{width:40px;height:40px;background:#f00;clip-path:polygon(0 0, 100% 0, 0 100%)}", [(5, 5), (35, 35)]);
    assert_eq!((kept, cut), (RED, CLEAR));
    let [margin, inner] =
        probe(".b{width:40px;height:40px;background:#f00;clip-path:inset(10px round 4px)}", [(5, 5), (20, 20)]);
    assert_eq!((margin, inner), (CLEAR, RED));
}

/// `color-mix()` in sRGB, also towards transparent (the result is premultiplied in the picture).
#[test]
fn color_mix() {
    let [mixed] = probe(".b{width:40px;height:40px;background:color-mix(in srgb, #f00 50%, #00f)}", [(20, 20)]);
    assert_eq!(mixed, [128, 0, 128, 255]);
    let [faded] = probe(".b{width:40px;height:40px;background:color-mix(in srgb, #f00 50%, transparent)}", [(20, 20)]);
    assert_eq!(faded, [128, 0, 0, 128]);
}

/// Opacity, transforms, masks, outlines, grid with generated content, `calc()` over custom properties.
#[test]
fn the_rest_of_the_everyday_css() {
    let [half] = probe(".b{width:40px;height:40px;background:#f00;opacity:.5}", [(20, 20)]);
    assert_eq!(half, [128, 0, 0, 128], "the picture is premultiplied RGBA");
    let [origin, moved] = probe(
        ".b{width:40px;height:40px;background:#f00;transform:translate(40px,40px) rotate(45deg)}",
        [(20, 20), (60, 60)],
    );
    assert_eq!((origin, moved), (CLEAR, RED));
    let [start, end] = probe(
        ".b{width:40px;height:40px;background:#f00;mask-image:linear-gradient(90deg, #000, transparent)}",
        [(2, 20), (38, 20)],
    );
    assert!(start[3] > 200 && end[3] < 40, "{start:?} {end:?}");
    let [outline] =
        probe(".b{position:absolute;left:40px;top:40px;width:40px;height:40px;outline:3px solid #00f}", [(38, 60)]);
    assert_eq!(outline, BLUE);
    let [first, second] = probe(
        ".b{display:grid;grid-template-columns:1fr 1fr;width:80px;height:40px}.b::before{content:'';background:#f00}\
         .b::after{content:'';background:#00f}",
        [(20, 20), (60, 20)],
    );
    assert_eq!((first, second), (RED, BLUE));
    let [inside, outside] =
        probe(":root{--w:20px}.b{width:calc(var(--w) * 2);height:40px;background:#f00}", [(38, 20), (42, 20)]);
    assert_eq!((inside, outside), (RED, CLEAR));
}

/// Cascade layers order the Core, the theme and the mods whatever the order of the files: a rule in the `theme`
/// layer beats one in `core` even when it comes first.
#[test]
fn cascade_layers() {
    let [colour] = probe(
        "@layer core, theme; @layer theme {.b{background:#00f}} @layer core {.b{width:40px;height:40px;background:#f00}}",
        [(20, 20)],
    );
    assert_eq!(colour, BLUE);
}

/// CSS transitions run on the clock the host ticks: half way through a one second fade the box is half there.
#[test]
fn transitions_follow_the_ticked_clock() {
    let css = ".b{width:40px;height:40px;background:#f00;opacity:1;transition:opacity 1s linear}.b.off{opacity:0}";
    let mut session = page(css, "<div class=\"b\" class:off=\"speed == 1\"></div>", &[], 120, 120);
    assert_eq!(pixel(&paint(&mut session), 20, 20), RED);
    assert!(!session.tick(0.016), "nothing moves before the change");

    session.set_state(&UiStateSnapshot { speed: 1, ..UiStateSnapshot::default() });
    let mut layer = paint(&mut session);
    assert!(session.tick(0.5), "the fade is running");
    session.paint(&mut layer);
    let half = pixel(&layer, 20, 20);
    assert!((100..=156).contains(&half[3]), "half way: {half:?}");
    session.tick(0.6);
    session.paint(&mut layer);
    assert_eq!(pixel(&layer, 20, 20), CLEAR);
    session.tick(0.1);
    session.paint(&mut layer);
    assert!(!session.tick(0.1), "the fade is over");
}

/// `:hover` follows the pointer events the host passes in.
#[test]
fn hover_styles_follow_the_pointer() {
    let css = ".b{width:40px;height:40px;background:#f00;pointer-events:auto}.b:hover{background:#00f}";
    let mut session = page(css, BOX, &[], 120, 120);
    let mut layer = paint(&mut session);
    assert_eq!(pixel(&layer, 20, 20), RED);
    session.input(&UiInput::PointerMove { x: 20.0, y: 20.0 });
    session.paint(&mut layer);
    assert_eq!(pixel(&layer, 20, 20), BLUE);
    session.input(&UiInput::PointerLeave);
    session.paint(&mut layer);
    assert_eq!(pixel(&layer, 20, 20), RED);
}

/// The font formats a theme may ship: TrueType, OpenType (CFF), WOFF and WOFF2 all load from memory.
#[test]
fn ttf_otf_woff_and_woff2_fonts_load() {
    // The WOFF2 test file names its family "Figtree Light".
    let css = ".b{font:30px Figtree, \"Figtree Light\";color:#f00}";
    let text = "<div class=\"b\">Avenue</div>";
    for (name, bytes) in [("ttf", FIGTREE_TTF), ("otf", FIGTREE_OTF), ("woff", FIGTREE_WOFF), ("woff2", FIGTREE_WOFF2)]
    {
        let mut session = page(css, text, &[(name, bytes)], 200, 60);
        let inked = ink(&paint(&mut session));
        assert!(inked > 400, "{name}: the text is drawn with the font ({inked} pixels)");
    }
}

/// System fonts are off: the font collection holds exactly what the theme registered, and text that asks for a
/// family only the system has draws nothing rather than something different on every machine.
#[test]
fn system_fonts_are_never_used() {
    let mut none = avenue_ui_blitz::font_context(&[]);
    assert_eq!(none.collection.family_names().count(), 0);
    let figtree = avenue_ui::theme::FontAsset { name: "f".into(), bytes: std::sync::Arc::new(FIGTREE_TTF.to_vec()) };
    let mut one = avenue_ui_blitz::font_context(&[figtree]);
    assert_eq!(one.collection.family_names().collect::<Vec<_>>(), ["Figtree"]);

    let css = ".b{font:30px Helvetica, Arial, sans-serif;color:#f00}";
    let mut session = page(css, "<div class=\"b\">Hello</div>", &[], 200, 60);
    assert_eq!(ink(&paint(&mut session)), 0, "no font was given, so no glyph is drawn");
}

/// `backdrop-filter` is parsed and can be read back from the computed style, with the element's box: the host's
/// compositor can blur the city there. Blitz's CPU renderer itself does not draw the effect.
#[test]
fn backdrop_filter_is_readable_but_not_drawn() {
    let css = ".b{position:absolute;left:10px;top:20px;width:40px;height:30px;background:rgba(255,0,0,.5);\
               backdrop-filter:blur(8px)}";
    let mut session = page(css, BOX, &[], 120, 120);
    let regions = session.backend_mut().backdrop_regions();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].name, "blur(8px)");
    let rect = regions[0].rect;
    assert_eq!((rect.x, rect.y, rect.width, rect.height), (10.0, 20.0, 40.0, 30.0));
    assert_eq!(pixel(&paint(&mut session), 30, 30), [128, 0, 0, 128], "the box is drawn as if there were no effect");
}

/// Inline SVG draws (icons), also when the author left the namespace out, and `currentColor` follows the CSS
/// `color`. (With no font registered at all an inline `<svg>` gets no box; the Core always ships a font.)
#[test]
fn inline_svg() {
    let svg =
        "<svg viewBox=\"0 0 24 24\" width=\"48\" height=\"48\"><path d=\"M0 0h24v24H0z\" fill=\"currentColor\"/></svg>";
    let mut session = page(".av-root{color:#00f}", svg, &[("ttf", FIGTREE_TTF)], 120, 120);
    assert_eq!(pixel(&paint(&mut session), 20, 20), BLUE);
}

/// Width media queries follow the canvas: a theme can fit narrower screens with `@media (max-width: ...)`.
#[test]
fn width_media_queries_follow_the_canvas() {
    let [narrow] = probe(&format!(".b{{{SQUARE}}}@media (max-width: 200px){{.b{{background:#00f}}}}"), [(60, 60)]);
    let [wide] = probe(&format!(".b{{{SQUARE}}}@media (max-width: 100px){{.b{{background:#00f}}}}"), [(60, 60)]);
    assert_eq!((narrow, wide), (BLUE, RED));
}
