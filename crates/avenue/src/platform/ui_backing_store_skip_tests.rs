//! The GUI half of the backing store ([`super::UiBackingStore`]) and the live redraw skip
//! (`av_win::win::redraw_skip`): a restore writes screen pixels behind the window plot, so the skip must hear of it.

use std::cell::Cell;

use av_win::graphic_bind::{Damage, GGraphicSystem};
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use framework::math::Rect;

use super::{install_ui_backing_store, ui_backing_store_blit};

/// A panel whose paint fills its area with one colour: a pure paint, so a clean frame leaves it on the screen.
struct Panel {
    win: Window,
    paints: Cell<u32>,
}

impl WinInterface for Panel {
    av_win::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        self.paints.set(self.paints.get() + 1);
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(0xFFFF_0000);
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        true
    }
}

fn pixel(gs: &GGraphicSystem, x: usize, y: usize) -> [u8; 4] {
    gs.with_screen_bits(|b, stride, _, _| {
        let i = y * stride + x * 4;
        [b[i], b[i + 1], b[i + 2], b[i + 3]]
    })
    .expect("screen bits")
}

/// Behaviour (live play): a panel the skip left on the screen in a clean frame plots again once a backing-store
/// restore wrote the clean canvas over it, and its pixels come back. Without the restore being reported as a
/// screen write, the next frame skipped the panel and the canvas stayed where the panel belongs (a flicker or a
/// hole in the GUI). Why: the store's restore writes the screen's bits directly, outside the window plot that
/// records every other screen write.
#[test]
fn a_restore_over_a_skipped_panel_plots_it_again() {
    let (wm, gs) = av_win::graphic_bind::setup(16, 12).expect("graphic setup");
    install_ui_backing_store(Some(gs.clone()));
    // The canvas, saved before the GUI paints over it.
    gs.with_screen_bits(|b, _, _, _| b.fill(0x40));
    ui_backing_store_blit(true, [0, 0, 16, 12], [0, 0, 16, 12]);
    let main = wm.get_main_window().expect("main window");
    let panel = finish_new(Panel { win: Window::new(), paints: Cell::new(0) });
    panel.init();
    panel.set_area(4, 2, 12, 10);
    let r: WinRef = panel.clone();
    main.child_add(&r);
    panel.show_window();
    wm.invalidate_all_windows();
    wm.plot();
    wm.plot();
    assert_eq!(panel.paints.get(), 1, "a clean frame leaves the panel on the screen");
    let painted = pixel(&gs, 6, 4);
    ui_backing_store_blit(false, [0, 0, 16, 12], [0, 0, 16, 12]);
    assert_ne!(pixel(&gs, 6, 4), painted, "the restore put the canvas over the panel");
    wm.plot();
    assert_eq!(panel.paints.get(), 2, "the panel plots again");
    assert_eq!(pixel(&gs, 6, 4), painted, "and its pixels are back on the screen");
    install_ui_backing_store(None);
}

/// Behaviour: a restore reports as damaged only the part of the screen it wrote (the rectangle's columns over the
/// rows that changed), not whole screen rows. Why: the frame commit compares and uploads the damaged tiles, and
/// the parts of those rows outside the rectangle did not change.
#[test]
fn a_restore_damages_only_the_columns_it_wrote() {
    let (_wm, gs) = av_win::graphic_bind::setup(16, 12).expect("graphic setup");
    install_ui_backing_store(Some(gs.clone()));
    gs.with_screen_bits(|b, _, _, _| b.fill(0x40));
    ui_backing_store_blit(true, [0, 0, 16, 12], [0, 0, 16, 12]);
    gs.with_screen_bits(|b, _, _, _| b.fill(0x99));
    let _ = gs.take_damage();
    // GL rectangle x 4..10, rows 2..8 from the bottom: top-down rows 4..10.
    ui_backing_store_blit(false, [4, 2, 10, 8], [4, 2, 10, 8]);
    match gs.take_damage() {
        Damage::Rect(r) => assert_eq!(r, Rect::new(4, 4, 10, 10), "the written rectangle only"),
        other => panic!("expected one damaged rectangle, got {other:?}"),
    }
    install_ui_backing_store(None);
}
