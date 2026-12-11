//! Behaviour tests of the redraw skip for the city HUD's own leaf widgets: the demand bars, the aura bar, the trend
//! bars, the knobs and the catalog's tertiary menu frame. A HUD panel is skipped only when every window inside it may
//! be skipped, so each widget declares its paint pure ([`WinInterface::paint_state`]) and hashes everything its paint
//! reads.
//!
//! The scene is a HUD panel (a generic window without a procedure) on the main window with the widget inside. A
//! pixel of the panel outside the widget is overwritten on the screen ("poisoned") before a frame: a frame that skips
//! the panel leaves it, a frame that plots the panel paints its background over it.

use std::hash::{DefaultHasher, Hasher};
use std::rc::Rc;

use av_win::controls::r#gen::{WinGen, WinGenInterface, gen_flag};
use av_win::draw::BufferInterface;
use av_win::flags::ENABLED;
use av_win::mgr::WindowManager;
use av_win::testing::{self, MemBuffer, TestGraphicSystem};
use av_win::win::{WinInterface, WinRef};

use crate::win_aura_bar::WinAuraBar;
use crate::win_catalog_view::WinTertiaryMenuFrame;
use crate::win_knob::WinKnob;
use crate::win_rci::WinRCI;
use crate::win_trend_bar::WinTrendBar;

const BLUE: u32 = 0xFF00_00FF;
const GREEN: u32 = 0xFF00_FF00;
/// The colour a test writes on the screen to see whether a frame painted over it.
const POISON: u32 = 0xFFFF_00FF;
/// A pixel of the panel (screen coordinates) outside the widget.
const PROBE: (i32, i32) = (134, 64);
/// Where the widget sits in the panel (panel coordinates).
const AREA: [i32; 4] = [10, 10, 70, 40];

/// A HUD panel on the main window.
struct Hud {
    wm: Rc<WindowManager>,
    gs: Rc<TestGraphicSystem>,
    panel: Rc<WinGen>,
}

impl Hud {
    fn new() -> Hud {
        let (wm, gs) = testing::setup(160, 80);
        let main = wm.get_main_window().unwrap();
        let panel = WinGen::new();
        panel.set_win_gen_flag(gen_flag::NO_TITLE_BAR, true);
        panel.init();
        panel.set_area(20, 10, 140, 70);
        let pw: WinRef = panel.clone();
        assert!(main.child_add(&pw));
        panel.set_win_gen_flag(gen_flag::NO_OUTLINE, true);
        panel.set_fill_color_rgb(BLUE);
        panel.show_window();
        Hud { wm, gs, panel }
    }

    /// Puts `w` in the panel at `area`, shows it and plots the first frame.
    fn show(&self, w: WinRef, area: [i32; 4]) {
        w.set_area(area[0], area[1], area[2], area[3]);
        let pw: WinRef = self.panel.clone();
        assert!(pw.child_add(&w), "the widget joins the panel");
        w.show_window();
        self.wm.invalidate_all_windows();
        self.wm.plot();
    }

    /// Plots `n` frames, the probe pixel poisoned before each; returns how many left it (skipped the panel).
    fn frames(&self, n: u32) -> u32 {
        let mut skipped = 0;
        for _ in 0..n {
            self.gs.screen.put_physical(PROBE.0, PROBE.1, POISON);
            self.wm.plot();
            skipped += u32::from(self.gs.screen.pixel(PROBE.0.cast_unsigned(), PROBE.1.cast_unsigned()) == POISON);
        }
        skipped
    }

    /// Asserts the steady panel is skipped, that `change` plots it again in the very next frame, and that it is
    /// skipped again from the frame after.
    fn repaints_after(&self, what: &str, change: impl FnOnce()) {
        assert_eq!(self.frames(2), 2, "{what}: steady before the change");
        change();
        assert_eq!(self.frames(1), 0, "{what}: plotted in the frame after the change");
        assert_eq!(self.frames(2), 2, "{what}: skipped again once painted");
    }
}

/// What `w`'s `paint_state` hashes, or None when it declares its paint impure.
fn sig(w: &dyn WinInterface) -> Option<u64> {
    let mut h = DefaultHasher::new();
    w.paint_state(&mut h).then(|| h.finish())
}

/// Asserts `w` declares a pure paint and that `change` changes what it hashes.
fn hashes(w: &dyn WinInterface, what: &str, change: impl FnOnce()) {
    let before = sig(w).unwrap_or_else(|| panic!("{what}: a pure paint before the change"));
    assert_eq!(sig(w), Some(before), "{what}: the same state hashes the same");
    change();
    let after = sig(w).unwrap_or_else(|| panic!("{what}: a pure paint after the change"));
    assert_ne!(after, before, "{what}: the change is hashed");
}

fn image(w: u32, h: u32) -> Rc<dyn BufferInterface> {
    MemBuffer::new(w, h)
}

/// Behaviour: a steady demand bar (the RCI meter) is skipped with its panel; a new demand value, minimum or maximum
/// and a new bar colour plot it again in the next frame. Why: the bar fills a rectangle sized from the demand sums in
/// its colour, and the demand messages change those sums.
#[test]
fn a_demand_bar_is_skipped_until_the_demand_changes() {
    let hud = Hud::new();
    let r = WinRCI::new();
    r.color.set(GREEN);
    r.demand_max.set(100);
    r.demand_min.set(-100);
    r.demand_value.set(40);
    hud.show(r.clone(), AREA);
    hud.repaints_after("demand value", || r.demand_value.set(-30));
    hud.repaints_after("bar colour", || r.color.set(0xFF12_3456));
    hashes(r.as_ref(), "demand maximum", || r.demand_max.set(200));
    hashes(r.as_ref(), "demand minimum", || r.demand_min.set(-200));
}

/// Behaviour: a steady aura bar is skipped with its panel; its value, image and fill colour plot it again. Why: the
/// bar fills (or tiles its image over) a part of its area as wide as the value.
#[test]
fn an_aura_bar_is_skipped_until_its_value_changes() {
    let hud = Hud::new();
    let a = WinAuraBar::new();
    a.set_value_f64(0.25);
    hud.show(a.clone(), AREA);
    hud.repaints_after("value", || a.set_value_f64(0.75));
    hud.repaints_after("fill colour", || a.set_fill_color_rgb(GREEN));
    hud.repaints_after("image", || a.set_image_buffer(Some(image(80, 16))));
}

/// Behaviour: a steady trend bar is skipped with its panel; its value, trend and artwork plot it again. Arrows taller
/// than the bar would blit outside it (the paint does not clip), so the bar is not pure then. Why: the bar tiles one
/// row of its art picked by the value and the arrows picked by the trend.
#[test]
fn a_trend_bar_is_skipped_until_its_value_or_trend_changes() {
    let hud = Hud::new();
    let t = WinTrendBar::new();
    *t.bar_art.borrow_mut() = Some(image(20, 30));
    *t.arrow_art.borrow_mut() = Some(image(24, 8));
    t.value.set(0.5);
    hud.show(t.clone(), AREA);
    hud.repaints_after("value", || t.value.set(0.25));
    hud.repaints_after("trend", || t.trend.set(0.9));
    hud.repaints_after("bar art", || *t.bar_art.borrow_mut() = Some(image(20, 30)));
    *t.arrow_art.borrow_mut() = Some(image(24, 200));
    assert!(sig(t.as_ref()).is_none(), "arrows taller than the bar draw outside it");
    assert_eq!(hud.frames(2), 0, "then plotted every frame");
}

/// Behaviour: a steady knob is skipped with its panel; the frame shown, the frame strip and its enabled state plot it
/// again. Why: the knob blits one frame of its strip, frame 0 while disabled.
#[test]
fn a_knob_is_skipped_until_its_frame_changes() {
    let hud = Hud::new();
    let k = WinKnob::new();
    k.set_knob_image(Some(image(120, 30)));
    k.set_frame_count(4);
    hud.show(k.clone(), AREA);
    hud.repaints_after("frame", || k.current_frame.set(2));
    hud.repaints_after("disabled", || {
        k.set_flag(ENABLED, false);
    });
    hud.repaints_after("image", || k.set_knob_image(Some(image(120, 30))));
    hashes(k.as_ref(), "frame count", || k.set_frame_count(6));
}

/// Behaviour: the catalog's tertiary menu frame is skipped once composed; enabling an arrow (which marks it to be
/// composed again) or a new background plots it again. Why: its paint composes the frame into its own buffer when
/// marked, then blits that buffer.
#[test]
fn a_tertiary_menu_frame_is_skipped_once_composed() {
    let hud = Hud::new();
    let f = WinTertiaryMenuFrame::new();
    f.set_background(Some(image(40, 60)), 10, 8, 30, 40, 0, 0, 0);
    assert!(sig(f.as_ref()).is_none(), "marked: the paint composes the frame first");
    hud.show(f.clone(), AREA);
    assert!(sig(f.as_ref()).is_some(), "composed: pure");
    hud.repaints_after("arrows", || {
        f.enable_arrows(true, false);
        assert!(sig(f.as_ref()).is_none(), "marked again");
    });
    hud.repaints_after("background", || {
        f.set_background(Some(image(40, 60)), 10, 8, 30, 40, 0, 0, 0);
    });
}

/// Behaviour: the deterministic kernel never skips a panel of these widgets: every frame plots it again. Why:
/// deterministic runs must keep the original's plots exactly.
#[test]
fn the_deterministic_kernel_never_skips_a_panel_of_hud_widgets() {
    let _det = framework::clock::deterministic_on_this_thread(true);
    let hud = Hud::new();
    let r = WinRCI::new();
    r.demand_max.set(100);
    r.demand_value.set(40);
    hud.show(r.clone(), [10, 10, 70, 20]);
    let a = WinAuraBar::new();
    let aw: WinRef = a.clone();
    aw.set_area(10, 25, 70, 35);
    let pw: WinRef = hud.panel.clone();
    assert!(pw.child_add(&aw));
    aw.show_window();
    hud.wm.invalidate_all_windows();
    hud.wm.plot();
    assert_eq!(hud.frames(3), 0, "deterministic: plotted every frame");
}
