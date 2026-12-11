use super::*;
use crate::font::ids as font_ids;

#[test]
fn texel_tables_follow_the_channel_bits() {
    let t = texel_table(ct::ARGB4444);
    assert_eq!(t[0], 0x0fff);
    assert_eq!(t[0x0f], 0x0fff);
    assert_eq!(t[0x10], 0x1fff);
    assert_eq!(t[0x87], 0x8fff);
    assert_eq!(t[0xff], 0xffff);
    let t = texel_table(ct::ARGB8888);
    assert_eq!(t[0], 0x00ff_ffff);
    assert_eq!(t[0x80], 0x80ff_ffff);
    assert_eq!(t[0xff], 0xffff_ffff);
    let t = texel_table(ct::ARGB1555);
    assert_eq!(t[0x7f], 0x7fff);
    assert_eq!(t[0x80], 0xffff);
    // Unknown types: 8 bits per channel.
    assert_eq!(texel_table(0), texel_table(ct::XRGB8888));
}

#[test]
fn com_identity() {
    let r = DrawFontRenderer::new();
    assert!(framework::Object::by_id(r.clone(), font_ids::IID_IGZFONTRENDERER).is_some());
    assert!(framework::Object::by_id(r.clone(), 1).is_some());
    assert!(framework::Object::by_id(r.clone(), crate::ids::IID_IGZBUFFER).is_none());
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    assert!(r.prep_char(65, &[], &Rect::default(), 0));
    assert!(r.page().is_none());
    r.set_glyph_cache_dimensions_hint(64, 32);
    let page = r.page().expect("page");
    assert_eq!((page.width(), page.height()), (64, 32));
    assert_eq!(page.get_color_type(), PAGE_COLOR_TYPE);
}

// Part "unit" of tools/orig_runner/drv_draw_font.c: paths the game
// cannot reach (its page is always a 16-bit ARGB4444 PixelBuffer whose
// Lock works), run on the original code with a fake page that
// CreateInstance hands out. The cases are compared with the lines of
// tests/fixtures/draw/font.txt.
