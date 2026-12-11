//! Behaviour tests of the redraw skip for the leaf controls the classic HUD panels hold (buttons, texts, bitmaps,
//! flat rectangles, sliders, scrollbars, spinners, combos, line inputs, text edits, list boxes, outlines, option
//! groups, dialogs, title bars, folder rows). A panel is skipped only when every window inside it may be skipped, so
//! each control declares its paint pure ([`WinInterface::paint_state`]) and hashes everything its paint reads.
//!
//! The scene is the city screen with the GUI on a retained layer: a 3D view the whole screen wide holding a HUD
//! panel (a generic window without a procedure) with the control inside. A pixel of the panel outside the control is
//! overwritten on the screen ("poisoned") before a frame: a frame that skips the panel leaves it, a frame that plots
//! the panel paints its background over it.

use std::hash::{DefaultHasher, Hasher};
use std::rc::Rc;

use framework::math::Rect;

use super::super::tests::skips_of;
use super::view3d;
use crate::controls::bmp::{WinBMP, WinBMPInterface, bmp_flag};
use crate::controls::btn::{WinBtn, WinBtnInterface, btn_flag};
use crate::controls::combo::{WinCombo, WinComboInterface};
use crate::controls::custom::WinCustom;
use crate::controls::dlg::new_dlg;
use crate::controls::flat_rect::{WinFlatRect, WinFlatRectInterface, outline};
use crate::controls::folders::{WinFolderRow, WinFolderRowInterface};
use crate::controls::r#gen::{WinGen, WinGenInterface, WinGenTitleBar, gen_flag};
use crate::controls::gen_dlg::{WinGenDlg, WinGenDlgInterface, style as dlg_style};
use crate::controls::line_input::{WinLineInput, WinLineInputInterface};
use crate::controls::list_box::{WinListBox, WinListBoxInterface};
use crate::controls::msg_box::{WinMsgBox, WinMsgBoxInterface};
use crate::controls::opt_grp::{WinOptGrp, WinOptGrpInterface, opt_flag};
use crate::controls::outline::{WinOutlineInterface, new_outline, outline_flag};
use crate::controls::scrollbar::WinScrollbar;
use crate::controls::scrollbar2::{WinScrollbar2, WinScrollbar2Interface};
use crate::controls::slider::{SliderClass, WinSlider, WinSliderInterface};
use crate::controls::spinner::{WinSpinner, WinSpinnerInterface};
use crate::controls::text::{WinTextInterface, new_text};
use crate::controls::text_edit::{WinTextEditInterface, flag as edit_flag, new_text_edit};
use crate::draw::{BufferInterface, FontInterface};
use crate::flags::ENABLED;
use crate::testing::{self, MemBuffer, MonoFont, TestGraphicSystem};
use crate::types::Point;
use crate::win::{WinInterface, WinRef};

const RED: u32 = 0xFFFF_0000;
const BLUE: u32 = 0xFF00_00FF;
const GREEN: u32 = 0xFF00_FF00;
/// The colour a test writes on the screen to see whether a frame painted over it.
const POISON: u32 = 0xFFFF_00FF;
/// A pixel of the panel (screen coordinates) outside every control.
const PROBE: (u32, u32) = (134, 64);
/// Where the controls sit in the panel (panel coordinates).
const AREA: [i32; 4] = [10, 10, 70, 40];

/// The GUI on a retained layer for the guard's life (also when a test fails).
struct Layered;

impl Layered {
    fn on() -> Layered {
        super::super::set_layered(true);
        Layered
    }
}

impl Drop for Layered {
    fn drop(&mut self) {
        super::super::set_layered(false);
    }
}

/// The city screen: a 3D view holding a HUD panel, with the GUI on a retained layer.
struct Hud {
    _layered: Layered,
    wm: Rc<crate::mgr::WindowManager>,
    gs: Rc<TestGraphicSystem>,
    panel: Rc<WinGen>,
}

impl Hud {
    fn new() -> Hud {
        let layered = Layered::on();
        let (wm, gs) = testing::setup(160, 80);
        let main = wm.get_main_window().unwrap();
        let view = view3d(&main, [0, 0, 160, 80]);
        let panel = WinGen::new();
        panel.set_win_gen_flag(gen_flag::NO_TITLE_BAR, true);
        panel.init();
        panel.set_area(20, 10, 140, 70);
        let pw: WinRef = panel.clone();
        let vw: WinRef = view.clone();
        vw.child_add(&pw);
        panel.set_win_gen_flag(gen_flag::NO_OUTLINE, true);
        panel.set_fill_color_rgb(BLUE);
        panel.show_window();
        Hud { _layered: layered, wm, gs, panel }
    }

    /// Puts `ctl` in the panel at `area`, shows it and plots the first frame.
    fn show(&self, ctl: WinRef, area: [i32; 4]) {
        self.add(&ctl, area);
        self.wm.invalidate_all_windows();
        self.wm.plot();
    }

    fn add(&self, ctl: &WinRef, area: [i32; 4]) {
        ctl.set_area(area[0], area[1], area[2], area[3]);
        let pw: WinRef = self.panel.clone();
        assert!(pw.child_add(ctl), "the control joins the panel");
        ctl.show_window();
    }

    /// Plots `n` frames, the probe pixel poisoned before each; returns how many skipped the panel, and whether the
    /// poison was still there after every skipped frame and gone after every plotted one.
    fn frames(&self, n: u32) -> u32 {
        let mut skipped = 0;
        for i in 0..n {
            self.gs.screen.put_physical(PROBE.0.cast_signed(), PROBE.1.cast_signed(), POISON);
            let k = skips_of(self.panel.as_ref());
            self.wm.plot();
            let was_skipped = skips_of(self.panel.as_ref()) > k;
            let poisoned = self.gs.screen.pixel(PROBE.0, PROBE.1) == POISON;
            assert_eq!(was_skipped, poisoned, "frame {i}: a skipped frame paints nothing, a plotted one repaints");
            skipped += u32::from(was_skipped);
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

fn font() -> Rc<dyn FontInterface> {
    MonoFont::new(6, 10)
}

fn btn() -> Rc<WinBtn> {
    let b = WinBtn::new();
    b.init();
    b.set_style(0, None, None);
    b.set_fill_color_rgb(RED);
    b.set_font(Some(font()));
    b.set_caption("Zone");
    b
}

/// Behaviour: a steady button (the bulk of every HUD panel) is skipped with its panel, and its hover, press, toggle,
/// caption, fill colour, image, image frame, font, font colours and enabled state each plot the panel again in the
/// next frame. Why: the button paints its frame, image frame and label from exactly these, and a skipped frame must
/// leave the pixels a full plot would draw.
#[test]
fn a_button_is_skipped_until_any_of_its_looks_change() {
    let hud = Hud::new();
    let b = btn();
    hud.show(b.clone(), AREA);
    hud.repaints_after("hover", || {
        b.set_btn_flag(btn_flag::HOVER, true);
    });
    hud.repaints_after("pressed", || {
        b.set_btn_flag(btn_flag::PRESSED, true);
    });
    hud.repaints_after("released", || {
        b.set_btn_flag(btn_flag::PRESSED, false);
    });
    hud.repaints_after("toggled on", || {
        b.toggle_on();
    });
    hud.repaints_after("caption", || b.set_caption("Roads"));
    hud.repaints_after("fill colour", || b.set_fill_color_rgb(GREEN));
    hud.repaints_after("disabled", || {
        b.set_flag(ENABLED, false);
    });
    hud.repaints_after("image", || {
        b.set_buffer(Some(image(240, 20)));
    });
    hud.repaints_after("font", || {
        b.set_font(Some(font()));
    });
    hashes(b.as_ref(), "font colour", || {
        b.set_font_color(0, 0xFF12_3456);
    });
    hashes(b.as_ref(), "hover colour", || {
        b.set_font_color(2, 0xFF65_4321);
    });
    hashes(b.as_ref(), "style", || {
        b.set_button_style(3);
    });
    let f = b.font().unwrap();
    hashes(b.as_ref(), "the font's own size", || f.set_size(f.get_size() + 1));
    hashes(b.as_ref(), "the font's own colour", || f.set_font_color(1, 2));
    let img = b.get_buffer().unwrap();
    hashes(b.as_ref(), "the image's size", || {
        img.init(300, 20, 0);
    });
    hashes(b.as_ref(), "multiline", || {
        b.set_btn_flag(btn_flag::MULTILINE, true);
    });
}

/// Behaviour: a steady text (the date, the funds, the panel labels) is skipped with its panel; its caption, font,
/// colours, alignment, opacity, fill colour and outline each plot it again. Why: the text paints its fill, its
/// caption paragraph and its outline from exactly these.
#[test]
fn a_text_is_skipped_until_its_caption_or_look_changes() {
    let hud = Hud::new();
    let t = new_text();
    t.init();
    t.set_font(Some(font()));
    t.set_caption("Jan 1");
    hud.show(t.clone(), AREA);
    hud.repaints_after("caption", || t.set_caption("Jan 2"));
    hud.repaints_after("fill colour", || t.set_fill_color_rgb(GREEN));
    hud.repaints_after("font", || {
        t.set_font(Some(font()));
    });
    hashes(t.as_ref(), "text colour", || {
        t.set_text_color_idx_native(0, 0xFF11_2233);
    });
    hashes(t.as_ref(), "background colour", || {
        t.set_text_color_idx_native(1, 0xFF33_2211);
    });
    hashes(t.as_ref(), "alignment", || {
        t.set_alignment(4);
    });
    hashes(t.as_ref(), "opacity", || {
        t.set_background_opaque(false);
    });
    hashes(t.as_ref(), "outline", || t.set_outline_use(true, 0xFF00_FF00));
    hashes(t.as_ref(), "outline colour", || t.set_outline_use(true, 0xFF00_00FF));
    let f = t.text.font().unwrap();
    hashes(t.as_ref(), "the font's own style", || f.set_style(1, true));
}

/// Behaviour: a steady bitmap is skipped with its panel; a new image, a change of the image's size, its image area,
/// its flags or its fill colour plots it again. Why: the bitmap's paint is a fill and a blit of exactly these.
#[test]
fn a_bitmap_is_skipped_until_its_image_or_look_changes() {
    let hud = Hud::new();
    let b = WinBMP::new();
    b.init();
    b.set_bmp(Some(image(30, 20)));
    hud.show(b.clone(), AREA);
    hud.repaints_after("image", || b.set_bmp(Some(image(30, 20))));
    hud.repaints_after("fill", || b.set_win_bmp_flag(bmp_flag::NO_FILL, false));
    hud.repaints_after("fill colour", || b.set_fill_color_rgb(GREEN));
    hashes(b.as_ref(), "image area", || b.set_image_area(&Rect::new(2, 2, 10, 10)));
    hashes(b.as_ref(), "edge blit", || b.set_win_bmp_flag(bmp_flag::EDGE_BLT, true));
    let img = b.image_ref().unwrap();
    hashes(b.as_ref(), "the image's size", || {
        img.init(40, 20, 0);
    });
}

/// Behaviour: a steady flat rectangle (the panels' dividers and frames) is skipped; its fill colour, outline flags
/// and outline colours plot it again. Why: its paint is a fill and four lines of exactly these.
#[test]
fn a_flat_rectangle_is_skipped_until_its_colours_change() {
    let hud = Hud::new();
    let r = WinFlatRect::new();
    r.init();
    r.set_fill_color_rgb(RED);
    hud.show(r.clone(), AREA);
    hud.repaints_after("fill colour", || r.set_fill_color_rgb(GREEN));
    hud.repaints_after("outline", || {
        r.set_outline_flags(i32::from(outline::LEFT | outline::TOP));
    });
    hashes(r.as_ref(), "outline colours", || r.set_outline_colors(1, 2, 3, 4));
}

/// Behaviour: a custom window (filled with its fill colour), a dialog (paints nothing of its own), a generic dialog,
/// a message box and a title bar are skipped when steady and plot again when what they paint changes. Why: each
/// paint is a fill, a blit or a caption of exactly the state hashed.
#[test]
fn dialogs_custom_windows_and_title_bars_are_skipped_until_their_look_changes() {
    let hud = Hud::new();
    let c = WinCustom::new();
    c.init();
    hud.show(c.clone(), AREA);
    hud.repaints_after("custom fill colour", || c.set_fill_color_rgb(GREEN));

    let d = new_dlg();
    d.init();
    hud.show(d.clone(), AREA);
    assert_eq!(hud.frames(3), 3, "a dialog paints nothing of its own");

    let g = WinGenDlg::new(dlg_style::FILL);
    g.init();
    hud.show(g.clone(), AREA);
    hud.repaints_after("dialog fill colour", || g.set_fill_color_rgb(GREEN));
    let e = WinGenDlg::new(dlg_style::EDGE);
    hashes(e.as_ref(), "dialog caption", || e.set_caption("Budget"));
    hashes(e.as_ref(), "dialog background", || {
        e.set_background(Some(image(30, 30)));
    });

    // A message box paints into its own buffer: it plots again when invalidated (as every caller does after a
    // change), and its hash covers its look for when it draws on the screen.
    let m = WinMsgBox::new();
    hud.show(m.clone(), AREA);
    hud.repaints_after("message box fill colour", || {
        m.set_fill_color_rgb(GREEN);
        m.invalidate_self_and_parents();
    });
    hashes(m.as_ref(), "message box fill colour", || m.set_fill_color_rgb(RED));
    hashes(m.as_ref(), "message box title colour", || {
        m.set_title_fill_color(0xFF12_3456);
    });

    let t = WinGenTitleBar::new();
    t.init();
    hud.show(t.clone(), [10, 10, 110, 30]);
    hud.repaints_after("title bar fill colour", || t.set_fill_color_rgb(GREEN));
    hashes(t.as_ref(), "title bar caption", || t.set_caption("Mayor"));
    hashes(t.as_ref(), "title bar outline", || {
        t.set_outline_flags(i32::from(outline::LEFT));
    });
}

/// Behaviour: a steady slider and a steady scrollbar are skipped; their value (the thumb), image, direction and fill
/// colour plot them again. While a scrollbar button is held its paint steps the value (auto-repeat), so it is not
/// pure and plots every frame. Why: the thumb and track are drawn from exactly this state, and the auto-repeat runs
/// inside the paint.
#[test]
fn sliders_and_scrollbars_are_skipped_until_the_thumb_moves() {
    let hud = Hud::new();
    let s = WinSlider::new();
    s.init();
    s.set_maximum_value(100);
    hud.show(s.clone(), AREA);
    hud.repaints_after("slider value", || {
        s.set_value(40);
    });
    hud.repaints_after("slider fill colour", || s.set_fill_color_rgb(GREEN));
    hashes(s.as_ref(), "slider image", || {
        s.set_image(Some(image(64, 16)), Some(&Rect::new(0, 0, 16, 16)));
    });
    hashes(s.as_ref(), "slider percentage", || {
        s.set_percentage(0.75);
    });
    hashes(s.as_ref(), "slider direction", || s.set_direction(1));

    let b = WinScrollbar::new();
    b.init();
    hud.show(b.clone(), [10, 5, 26, 55]);
    hud.repaints_after("scrollbar value", || {
        WinSliderInterface::set_value(b.as_ref(), 10);
    });
    hud.repaints_after("scrollbar fill colour", || b.set_fill_color_rgb(GREEN));
    b.on_mouse_down_l(4, 2, 0);
    assert!(sig(b.as_ref()).is_none(), "a held scrollbar button repeats inside the paint");
    assert_eq!(hud.frames(2), 0, "held: plotted every frame");
    b.on_mouse_up_l(4, 2, 0);
    assert_eq!(hud.frames(1), 0, "released: plotted once more");
    assert_eq!(hud.frames(2), 2, "then skipped");
}

/// Behaviour: a steady scrollbar of the second kind is skipped; its value, images and hover plot it again; while its
/// part positions are stale (its paint recalculates them) it is not pure. Why: the paint draws the arrows, track
/// and thumb from exactly this state and moves the parts first when they are stale.
#[test]
fn a_second_kind_scrollbar_is_skipped_until_its_value_or_look_changes() {
    let hud = Hud::new();
    let b = WinScrollbar2::new();
    b.init();
    b.set_area(10, 5, 26, 55);
    assert!(sig(b.as_ref()).is_none(), "stale positions: its paint recalculates them");
    hud.show(b.clone(), [10, 5, 26, 55]);
    assert!(sig(b.as_ref()).is_some(), "painted: the positions are current");
    hud.repaints_after("value", || {
        b.set_value(100, false);
    });
    hud.repaints_after("thumb image", || {
        b.set_thumb_image(Some(image(32, 16)));
        assert!(sig(b.as_ref()).is_none(), "a new image makes the positions stale");
    });
    hud.repaints_after("orientation", || {
        b.set_orientation(0);
        assert!(sig(b.as_ref()).is_none(), "a new orientation makes the positions stale");
    });
    hashes(b.as_ref(), "fill colour", || b.set_fill_color_rgb(GREEN));
}

/// Behaviour: a steady spinner is skipped; its value (its caption), font, colours and images plot it again; while a
/// button is held under the cursor its paint auto-repeats, so it is not pure. Why: the spinner's paint draws its
/// frame, text and buttons from this state and steps the value while a button is held.
#[test]
fn a_spinner_is_skipped_until_its_value_changes_and_never_while_held() {
    let hud = Hud::new();
    let s = WinSpinner::new();
    s.init();
    s.set_min_max(0, 10);
    s.set_spinner_type(1);
    s.set_font(Some(font()));
    hud.show(s.clone(), AREA);
    hud.repaints_after("value", || {
        s.set_value(3);
    });
    hashes(s.as_ref(), "font colour", || {
        s.set_font_color(0, 0xFF00_00FF);
    });
    hashes(s.as_ref(), "button image", || {
        s.set_image(Some(image(64, 32)), None);
    });
    hashes(s.as_ref(), "outline colours", || {
        s.set_outline_colors(1, 2, 3, 4);
    });
    let w = s.get_w();
    s.on_mouse_move(w - 2, 2, 0);
    assert!(sig(s.as_ref()).is_some(), "hovered: pure");
    s.on_mouse_down_l(w - 2, 2, 0);
    assert!(sig(s.as_ref()).is_none(), "a held button repeats inside the paint");
    assert_eq!(hud.frames(2), 0, "held: plotted every frame");
    s.on_mouse_up_l(w - 2, 2, 0);
    assert!(sig(s.as_ref()).is_some(), "released: pure again");
}

/// Behaviour: a steady combo box is skipped; its down button colour, arrow image and dropped state plot it again.
/// Why: the combo paints only its down button from these (the text field is a child window of its own).
#[test]
fn a_combo_is_skipped_until_its_button_changes() {
    let hud = Hud::new();
    let c = WinCombo::new(false);
    c.set_font(Some(font()));
    c.init();
    hud.show(c.clone(), AREA);
    hud.repaints_after("down colour", || {
        c.set_combo_down_color(0xFF00_FF00);
    });
    hashes(c.as_ref(), "arrow image", || {
        c.set_combo_down_arrow(Some(image(64, 16)), Some(&Rect::new(0, 0, 64, 16)));
    });
}

/// Behaviour: a steady, unfocused line input is skipped; its text, font, colours and outline plot it again; a
/// focused one (it draws its caret and selection) is not pure. Why: the paint draws exactly this state, and while
/// focused the player is typing into it.
#[test]
fn a_line_input_is_skipped_while_unfocused_until_its_text_changes() {
    let hud = Hud::new();
    let l = WinLineInput::new();
    l.init();
    l.set_font(Some(font()));
    l.set_text(Some("Springfield"));
    hud.show(l.clone(), AREA);
    hud.repaints_after("text", || {
        l.set_text(Some("Shelbyville"));
    });
    hud.repaints_after("fill colour", || l.set_fill_color_rgb(GREEN));
    hashes(l.as_ref(), "font colour", || {
        l.set_font_color(0, 0xFF00_00FF);
    });
    hashes(l.as_ref(), "outline type", || {
        l.set_outline_type(0);
    });
    let lw: WinRef = l.clone();
    hud.wm.set_focus(Some(&lw));
    assert!(sig(l.as_ref()).is_none(), "focused: caret and selection");
    assert_eq!(hud.frames(2), 0, "focused: plotted every frame");
}

/// Behaviour: a steady, unfocused text edit is skipped; its text, colours, scroll and font plot it again; a focused
/// one (blinking caret) or one in password mode (its paint rebuilds the password string) is not pure. Why: the
/// paint draws the visible lines, the selection and the caret from this state.
#[test]
fn a_text_edit_is_skipped_while_unfocused_until_its_text_changes() {
    let hud = Hud::new();
    let e = new_text_edit(edit_flag::OPAQUE | edit_flag::WRAPPED);
    e.init();
    e.set_font(Some(font()));
    e.set_text(b"Hello", 5, false);
    hud.show(e.clone(), AREA);
    hud.repaints_after("text", || {
        e.set_text(b"World", 5, false);
    });
    hud.repaints_after("fill colour", || e.set_fill_color_rgb(GREEN));
    let ew: WinRef = e.clone();
    hud.wm.set_focus(Some(&ew));
    assert!(sig(e.as_ref()).is_none(), "focused: the caret blinks");
    assert_eq!(hud.frames(2), 0, "focused: plotted every frame");
    let other = new_text_edit(edit_flag::OPAQUE);
    let ow: WinRef = other.clone();
    hud.add(&ow, [10, 45, 70, 55]);
    hud.wm.set_focus(Some(&ow));
    assert!(sig(e.as_ref()).is_some(), "the focus moved away: pure again");
    e.set_edit_flag(edit_flag::PASSWORD_MODE);
    assert!(sig(e.as_ref()).is_none(), "password mode: the paint rebuilds the password string");
}

/// Behaviour: a steady list box is skipped; its entries, selection, font and fill colour plot it again; when its
/// scrollbar's value is not yet its top line (the paint copies it over) it is not pure. Why: the list paints the
/// visible entries, the highlight and the frame from this state.
#[test]
fn a_list_box_is_skipped_until_its_entries_or_selection_change() {
    let hud = Hud::new();
    let l = WinListBox::new(false);
    l.init();
    l.set_font(Some(font()));
    l.insert_string("Residential", -1, 0);
    l.insert_string("Commercial", -1, 0);
    hud.show(l.clone(), AREA);
    hud.repaints_after("entry", || {
        l.insert_string("Industrial", -1, 0);
    });
    hud.repaints_after("selection", || {
        l.set_selection(1, false);
    });
    hud.repaints_after("fill colour", || l.set_fill_color_rgb(GREEN));
    hashes(l.as_ref(), "highlight colour", || {
        l.set_highlight_color(0xFF00_FF00);
    });
}

/// Behaviour: a steady outline, option group and folder row are skipped; their colours, flags, images and tabs plot
/// them again. Why: each paint draws exactly the state hashed.
#[test]
fn outlines_option_groups_and_folder_rows_are_skipped_until_their_look_changes() {
    let hud = Hud::new();
    let o = new_outline();
    o.init();
    hud.show(o.clone(), AREA);
    hud.repaints_after("outline flags", || o.set_flags(outline_flag::FILL | outline_flag::RAISED));
    hashes(o.as_ref(), "outline dark colour", || o.set_dark_outline_color(0xFF12_3456));
    hashes(o.as_ref(), "outline polygon", || {
        o.set_shape_poly(&[Point::new(0, 0), Point::new(20, 0), Point::new(10, 20)], false, false);
    });

    let g = WinOptGrp::new();
    g.set_label_font(Some(font()));
    g.set_btn_font(Some(font()));
    g.init();
    hud.show(g.clone(), AREA);
    hud.repaints_after("option group fill colour", || {
        g.set_opt_grp_flag(opt_flag::FILL, true);
        g.set_fill_color_rgb(GREEN);
    });
    hashes(g.as_ref(), "option group background", || {
        g.set_back_bmp(Some(image(16, 16)));
    });
    hashes(g.as_ref(), "option group outline", || {
        g.set_outline_colors(1, 2, 3, 4);
    });

    let r = WinFolderRow::new();
    r.init();
    r.set_font(Some(font()));
    hud.show(r.clone(), [0, 0, 110, 20]);
    hud.repaints_after("tab", || {
        r.add_tab("Zones", 1);
    });
    hashes(r.as_ref(), "selection", || {
        r.select_tab_by_id(1);
    });
}

/// Behaviour: a HUD panel (a generic window) holding a button, a text, a bitmap and a flat rectangle is skipped as a
/// whole while steady, and plots again in the very frame after a button is hovered or clicked, a text changes or the
/// bitmap changes. Why: this is the shape of the classic panels; before every leaf control declared its paint pure,
/// such a panel re-blitted every frame with nothing changed.
#[test]
fn a_hud_panel_of_leaf_controls_is_skipped_until_one_of_them_changes() {
    let hud = Hud::new();
    let b = btn();
    let bw: WinRef = b.clone();
    hud.add(&bw, [5, 5, 45, 25]);
    let t = new_text();
    t.init();
    t.set_font(Some(font()));
    t.set_caption("§1,000");
    let tw: WinRef = t.clone();
    hud.add(&tw, [50, 5, 110, 20]);
    let m = WinBMP::new();
    m.init();
    m.set_bmp(Some(image(20, 20)));
    let mw: WinRef = m.clone();
    hud.add(&mw, [5, 30, 25, 50]);
    let r = WinFlatRect::new();
    r.init();
    let rw: WinRef = r.clone();
    hud.add(&rw, [30, 30, 110, 32]);
    hud.wm.invalidate_all_windows();
    hud.wm.plot();
    assert_eq!(hud.frames(3), 3, "the steady panel is skipped as a whole");
    hud.repaints_after("button hovered", || {
        b.set_btn_flag(btn_flag::HOVER, true);
    });
    hud.repaints_after("button clicked", || {
        b.on_mouse_down_l(2, 2, 0);
    });
    hud.repaints_after("button released", || {
        b.on_mouse_up_l(2, 2, 0);
    });
    hud.repaints_after("text changed", || t.set_caption("§2,000"));
    hud.repaints_after("bitmap changed", || m.set_bmp(Some(image(20, 20))));
    hud.repaints_after("divider colour", || r.set_fill_color_rgb(GREEN));
}

/// Behaviour: the deterministic kernel never skips a HUD panel of leaf controls, even with the GUI on a layer:
/// every frame plots it again. Why: deterministic runs must keep the original's plots exactly.
#[test]
fn the_deterministic_kernel_never_skips_a_panel_of_leaf_controls() {
    let _det = framework::clock::deterministic_on_this_thread(true);
    let hud = Hud::new();
    let b = btn();
    let bw: WinRef = b.clone();
    hud.add(&bw, [5, 5, 45, 25]);
    let t = new_text();
    t.init();
    t.set_caption("Jan 1");
    let tw: WinRef = t.clone();
    hud.add(&tw, [50, 5, 110, 20]);
    let s = WinSlider::new();
    s.init();
    let sw: WinRef = s.clone();
    hud.add(&sw, [5, 30, 25, 55]);
    hud.wm.invalidate_all_windows();
    hud.wm.plot();
    assert_eq!(hud.frames(4), 0, "deterministic: plotted every frame");
}
