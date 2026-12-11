//! Expected call sequences for the `DrawSupport` helpers: raised rectangle, 3D rectangle outline, plain rectangle outline, and blit edge.

use std::rc::Rc;

use av_win::draw::BufferInterface;
use av_win::draw_support::*;
use av_win::testing::{MemBuffer, SoftDrawContext};
use framework::math::Rect;

fn ctx() -> Rc<SoftDrawContext> {
    SoftDrawContext::new(&MemBuffer::new(64, 64))
}

#[test]
fn raised_rect_bevel_colours_are_clamped() {
    let dc = ctx();
    // Packed colour split into bytes; +-56 per component, clamped to 0..=255.
    draw_raised_rect(&*dc, &Rect::new(1, 2, 11, 12), 0x000A_FA80, true, true);
    assert_eq!(
        dc.take_log(),
        vec![
            "SetColor(0xff0afa80)",
            "Fill(1,2,11,12)",
            // light = (10 + 56, 250 + 56 → 255, 128 + 56)
            "SetColor(0xff42ffb8)",
            "Fill(1,2,11,3)",
            "Fill(1,2,2,12)",
            // dark = (10 - 56 → 0, 250 - 56, 128 - 56)
            "SetColor(0xff00c248)",
            "Fill(2,11,11,12)",
            "Fill(10,3,11,12)",
        ]
    );
    // Not raised: d = -56, so the "light" edges get colour - 56.
    draw_raised_rect_rgb(&*dc, &Rect::new(0, 0, 4, 4), 100, 100, 100, false, false);
    let log = dc.take_log();
    assert_eq!(log[2], "SetColor(0xff2c2c2c)");
    assert_eq!(log[5], "SetColor(0xff9c9c9c)");
}

#[test]
fn three_d_outline_edges() {
    let dc = ctx();
    draw_3d_rectangle_outline(&*dc, &Rect::new(5, 6, 15, 26), 0x11, 0x22);
    assert_eq!(
        dc.take_log(),
        vec![
            "SetColor(0x11)",
            "Fill(5,6,15,7)",
            "Fill(5,6,6,26)",
            "SetColor(0x22)",
            "Fill(6,25,15,26)",
            "Fill(14,7,15,26)"
        ]
    );
}

#[test]
fn rectangle_outline_with_thickness() {
    let dc = ctx();
    // Right and bottom are inclusive.
    draw_rectangle_outline(&*dc, &Rect::new(10, 20, 30, 40), 0xABCDEF, 2);
    assert_eq!(
        dc.take_log(),
        vec![
            "PushState",
            "SetLineThickness(2)",
            "SetColor(0xabcdef)",
            "Fill(10,20,31,22)",
            "Fill(10,22,12,39)",
            "Fill(31,22,31,39)",
            "Fill(10,39,31,41)",
            "PopState",
        ]
    );
}

#[test]
fn blt_edge_uses_the_shade_colour_and_can_skip_the_centre() {
    let dc = ctx();
    let buf = MemBuffer::new(30, 30);
    buf.set_shade_color(1, 2, 3, 4);
    let b: Rc<dyn BufferInterface> = buf;
    draw_blt_edge(&*dc, &b, &Rect::new(0, 0, 10, 10), &Rect::new(5, 5, 45, 35), false);
    assert_eq!(
        dc.take_log(),
        vec![
            "PushState",
            "SetColor(0x4010203)",
            "Blt(0,0,10,10 -> 5,5,15,15)",
            "BltTiled(10,0,20,10 -> 15,5,35,15)",
            "Blt(20,0,30,10 -> 35,5,45,15)",
            "BltTiled(0,10,10,20 -> 5,15,15,25)",
            // centre skipped (center = false)
            "BltTiled(20,10,30,20 -> 35,15,45,25)",
            "Blt(0,20,10,30 -> 5,25,15,35)",
            "BltTiled(10,20,20,30 -> 15,25,35,35)",
            "Blt(20,20,30,30 -> 35,25,45,35)",
            "PopState",
        ]
    );
    // A destination narrower than two tiles: no edge tiles in between.
    draw_blt_edge(&*dc, &b, &Rect::new(0, 0, 10, 10), &Rect::new(0, 0, 20, 20), true);
    let log = dc.take_log();
    assert!(!log.iter().any(|l| l.starts_with("BltTiled")));
    assert_eq!(log.iter().filter(|l| l.starts_with("Blt(")).count(), 4);
}
