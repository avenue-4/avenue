//! The control library's registration and the calls one control class makes on another: the dialog
//! constructions `controls::register_all` installs, the interface faces each class answers, and the
//! bridge implementations in `controls/mod.rs` that forward those calls to the class's own methods.

use std::any::Any;
use std::rc::Rc;

use av_win::controls::combo::{self, WinCombo, WinComboInterface};
use av_win::controls::file_browser::grid::CellFormat as BrowserCellFormat;
use av_win::controls::r#gen::{WinGen, WinGenInterface};
use av_win::controls::gen_dlg::{self, Ctor};
use av_win::controls::graph::{bar::WinBarGraph, line::WinLineGraph, scatter::WinScatterGraph};
use av_win::controls::grid::{CellCoordinates, WinGrid, WinGridInterface};
use av_win::controls::line_input::WinLineInput;
use av_win::controls::list_box::WinListBox;
use av_win::controls::scrollbar::{WinScrollbar, WinScrollbarInterface};
use av_win::controls::spinner::{WinSpinner, WinSpinnerInterface};
use av_win::controls::text_edit::{self, WinTextEditInterface};
use av_win::controls::{self, ime, utils};
use av_win::draw::{BufferInterface, FontInterface};
use av_win::testing::{self, MemBuffer, MonoFont};
use av_win::win::{WinProcInterface, WinRef};
use framework::math::Rect;

fn font() -> Rc<dyn FontInterface> {
    MonoFont::new(6, 10)
}

fn same<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// A manager with a default system font, so combos and text edits can initialise.
fn env() -> WinRef {
    let (wm, _gs) = testing::setup(640, 480);
    av_win::services::wcm().expect("control manager").set_system_font(combo::SYS_FONT_DEFAULT, Some(font()));
    wm.get_main_window().unwrap()
}

fn add(main: &WinRef, w: &WinRef, id: u32) {
    w.set_id(id);
    w.set_area(10, 10, 210, 40);
    assert!(main.child_add(w));
}

/// The dialog's Add helpers build graphs and combos through the constructions the registration
/// installs; before it, graphs cannot be built at all. A combo is editable for any non-zero low
/// byte of its argument.
#[test]
fn registration_installs_the_dialog_constructions() {
    std::thread::spawn(|| {
        for kind in [Ctor::LineGraph, Ctor::BarGraph, Ctor::ScatterGraph] {
            assert!(gen_dlg::construct(kind, 0).is_none(), "{kind:?}");
        }
        assert!(gen_dlg::construct(Ctor::Combo, 0).is_none(), "only the default combo has a class to fall back on");
        controls::register_all();
        let is = |kind, check: fn(&dyn Any) -> bool| {
            let w = gen_dlg::construct(kind, 0).unwrap();
            check(&*w as &dyn Any)
        };
        assert!(is(Ctor::LineGraph, |a| a.is::<WinLineGraph>()));
        assert!(is(Ctor::BarGraph, |a| a.is::<WinBarGraph>()));
        assert!(is(Ctor::ScatterGraph, |a| a.is::<WinScatterGraph>()));
        let a = gen_dlg::construct(Ctor::LineGraph, 0).unwrap();
        let b = gen_dlg::construct(Ctor::LineGraph, 0).unwrap();
        assert!(!same(&a, &b), "every construction is a new control");
        for (arg, editable) in [(0, false), (1, true), (7, true), (0x100, false), (0x1FF, true)] {
            let w = gen_dlg::construct(Ctor::Combo, arg).unwrap();
            assert_eq!(combo::as_combo(&*w).unwrap().get_editable(), editable, "{arg:#x}");
        }
    })
    .join()
    .unwrap();
}

/// The list box and the text edit have no installed construction: only their default arguments
/// build one, through the registered classes.
#[test]
fn list_boxes_and_text_edits_come_from_the_registered_classes() {
    let _main = env();
    assert!(gen_dlg::construct(Ctor::ListBox, 0).is_some_and(|w| (&*w as &dyn Any).is::<WinListBox>()));
    assert!(gen_dlg::construct(Ctor::ListBox, 1).is_none());
    let te = gen_dlg::construct(Ctor::TextEdit, gen_dlg::TEXT_EDIT_STYLE).unwrap();
    assert!(text_edit::query_text_edit(&*te).is_some());
    assert!(gen_dlg::construct(Ctor::TextEdit, 0).is_none());
}

/// Each class answers exactly the faces other controls look it up by.
#[test]
fn each_control_answers_its_own_faces() {
    let _main = env();
    let row = |w: WinRef| {
        [
            w.set_font_face().is_some(),
            w.text_edit_set_text_face().is_some(),
            w.text_edit_set_text_bytes_face().is_some(),
            w.grid_text_edit_face().is_some(),
            w.spinner_set_value_face().is_some(),
            w.scrollbar_ops_face().is_some(),
            w.grid_scrollbar_face().is_some(),
            w.grid_ops_face().is_some(),
        ]
    };
    let (t, f) = (true, false);
    assert_eq!(row(WinLineInput::new()), [t, f, f, f, f, f, f, f]);
    assert_eq!(row(WinListBox::new(false)), [t, f, f, f, f, f, f, f]);
    assert_eq!(row(WinCombo::new(true)), [t, f, f, f, f, f, f, f]);
    assert_eq!(row(text_edit::new_text_edit(gen_dlg::TEXT_EDIT_STYLE)), [t, t, t, t, f, f, f, f]);
    assert_eq!(row(WinSpinner::new()), [f, f, f, f, t, f, f, f]);
    assert_eq!(row(WinScrollbar::new()), [f, f, f, f, f, t, t, f]);
    assert_eq!(row(WinGrid::new()), [f, f, f, f, f, f, f, t]);
    assert_eq!(row(WinGen::new()), [f; 8]);
    assert_eq!(row(WinLineGraph::new()), [f; 8]);
}

/// The spinner's value face clamps to the range like the spinner's own setter; the dialog utility
/// finds the spinner by ID below a window and sets it through that face.
#[test]
fn spinner_values_go_through_the_face() {
    let main = env();
    let sp = WinSpinner::new();
    let w: WinRef = sp.clone();
    add(&main, &w, 41);
    assert!(sp.set_min_max(-10, 10));
    let face = w.spinner_set_value_face().unwrap();
    assert!(face.set_value(7));
    assert_eq!(sp.get_value(), 7);
    assert!(face.set_value(99));
    assert_eq!(sp.get_value(), 10);
    assert!(face.set_value(-99));
    assert_eq!(sp.get_value(), -10);
    assert!(utils::set_spinner_value(&*main, 41, 3));
    assert_eq!(sp.get_value(), 3);
    assert!(!utils::set_spinner_value(&*main, 42, 3), "no spinner with that ID");
}

/// Text set through the three text faces is the text edit's text; the grid's editor face cuts the
/// bytes at the given length. The dialog utility sets the text of the edit with an ID.
#[test]
fn text_goes_through_the_text_edit_faces() {
    let main = env();
    let te = text_edit::new_text_edit(gen_dlg::TEXT_EDIT_STYLE);
    let w: WinRef = te.clone();
    add(&main, &w, 51);
    assert!(w.text_edit_set_text_face().unwrap().set_text("héllo", false));
    assert_eq!(te.get_text_string(), "héllo");
    w.text_edit_set_text_bytes_face().unwrap().set_text_bytes(b"bytes", false);
    assert_eq!(te.get_text_string(), "bytes");
    let g = w.grid_text_edit_face().unwrap();
    assert!(g.set_text(b"abcdef", 3, false));
    assert_eq!(g.get_text(), "abc");
    assert_eq!(te.get_text(), b"abc");
    assert!(g.set_text(b"", 0, true));
    assert_eq!(g.get_text(), "");
    assert!(utils::set_edit_text(&*main, 51, "via id"));
    assert_eq!(te.get_text_string(), "via id");
    assert!(!utils::set_edit_text(&*main, 52, "nobody"));
}

/// The font face sets the control's font; a combo hands it on to its text field.
#[test]
fn fonts_go_through_the_font_face() {
    let main = env();
    let te = text_edit::new_text_edit(gen_dlg::TEXT_EDIT_STYLE);
    let w: WinRef = te.clone();
    let f = font();
    w.set_font_face().unwrap().set_font(Some(f.clone()));
    assert!(same(&te.get_font().unwrap(), &f));
    w.set_font_face().unwrap().set_font(None);
    assert!(te.get_font().is_none());
    let c = WinCombo::new(true);
    let cw: WinRef = c.clone();
    add(&main, &cw, 61);
    let field = c.get_text_edit_child().expect("the combo's text field");
    let f2 = font();
    cw.set_font_face().unwrap().set_font(Some(f2.clone()));
    assert!(same(&text_edit::query_text_edit(&*field).unwrap().get_font().unwrap(), &f2));
    for w in [WinLineInput::new() as WinRef, WinListBox::new(false)] {
        add(&main, &w, 62);
        w.set_font_face().unwrap().set_font(Some(font()));
        w.set_font_face().unwrap().set_font(None);
    }
}

/// The text edit's and the grid's scrollbar faces both reach the scrollbar's own range, value, line
/// and page counts and image.
#[test]
fn scrollbar_faces_reach_the_scrollbar() {
    let main = env();
    let sb = WinScrollbar::new();
    let w: WinRef = sb.clone();
    add(&main, &w, 71);
    let ops = w.scrollbar_ops_face().unwrap();
    ops.set_min_max(0, 50);
    ops.set_value(20);
    assert_eq!((ops.get_value(), sb.get_value(), WinScrollbarInterface::get_min_max(&*sb)), (20, 20, (0, 50)));
    ops.set_value(500);
    assert_eq!(ops.get_value(), 50, "clamped to the maximum");
    ops.set_line_and_page_count(10, 2);
    assert_eq!(sb.get_line_and_page_count(), (10, 2));
    let image: Rc<dyn BufferInterface> = MemBuffer::new(16, 48);
    ops.image_setup(&Rect::new(0, 0, 16, 16), Some(image.clone()), 0);
    let (mut rect, mut got, mut extra) = (Rect::default(), None, -1);
    assert!(sb.get_image(&mut rect, &mut got, &mut extra));
    assert!(same(&got.unwrap(), &image));
    assert_eq!(extra, 0);
    let direct = WinScrollbar::new();
    let dw: WinRef = direct.clone();
    add(&main, &dw, 72);
    assert!(WinScrollbarInterface::image_setup(&*direct, &Rect::new(0, 0, 16, 16), Some(MemBuffer::new(16, 48)), 0));
    let (mut want, mut _img, mut _extra) = (Rect::default(), None, 0);
    assert!(direct.get_image(&mut want, &mut _img, &mut _extra));
    assert_eq!(rect, want, "the face sets up the image like the scrollbar's own call");
    let grid = w.grid_scrollbar_face().unwrap();
    assert!(grid.set_min_max(-5, 5));
    assert_eq!(WinScrollbarInterface::get_min_max(&*sb), (-5, 5));
    assert!(grid.set_value(-3));
    assert_eq!(grid.get_value(), -3);
    assert!(!grid.set_value(-3), "an unchanged value is not set again");
    assert!(grid.set_value(-50));
    assert_eq!(grid.get_value(), -5, "clamped to the minimum");
    assert!(grid.set_line_and_page_count(4, 1));
    assert_eq!(sb.get_line_and_page_count(), (4, 1));
    assert!(grid.image_setup(&Rect::new(0, 16, 16, 32), None, 0));
}

/// The file browser's grid operations reach the grid: selection, cell text cut at the given length,
/// clearing, and a cell format whose six colours, alignment and border map onto the grid's own.
#[test]
fn file_browser_grid_operations_reach_the_grid() {
    let main = env();
    let g = WinGrid::new();
    let w: WinRef = g.clone();
    add(&main, &w, 81);
    let ops = w.grid_ops_face().unwrap();
    assert_eq!(ops.get_selection(), (false, 0, 0));
    ops.set_selection(1, 2);
    assert_eq!(ops.get_selection(), (true, 1, 2));
    assert_eq!(g.get_selection(), Some(CellCoordinates { col: 1, row: 2 }));
    ops.clear_selection();
    assert_eq!(ops.get_selection(), (false, 0, 0));
    ops.set_cell_text_value(1, 1, b"file.sc4 and more", 8, 0, false);
    assert_eq!(ops.get_cell_text_value(1, 1).as_deref(), Some("file.sc4"));
    assert_eq!(g.get_cell_text_value(1, 1).as_deref(), Some("file.sc4"));
    let mut used = Rect::default();
    assert!(g.get_cell_used_range(&mut used));
    assert_eq!(ops.get_cell_used_range(), used);
    ops.set_grid_flag(0x4000_0000);
    assert_ne!(g.get_grid_flags() & 0x4000_0000, 0);
    ops.clear_grid_flag(0x4000_0000);
    assert_eq!(g.get_grid_flags() & 0x4000_0000, 0);
    ops.set_column_width(2, 1, 77);
    assert_eq!(g.get_column_width(2, 1), 77);
    let f = font();
    let format = BrowserCellFormat {
        font: Some(f.clone()),
        colors: [1, 2, 3, 4],
        highlight: [5, 6],
        byte_0x20: 1,
        alignment: -2,
        byte_0x22: 6,
        byte_0x23: 2,
        word_0x24: 0x12_3456,
    };
    ops.set_cell_format(0, 0, &format);
    let merged = g.cell_format(0, 0);
    assert_eq!(merged.colors, [1, 2, 3, 4, 5, 6]);
    assert_eq!((merged.wrap, merged.h_align, merged.v_align, merged.border), (1, 0xFE, 6, 2));
    assert_eq!(merged.border_color, 0x12_3456);
    assert!(same(&merged.font.unwrap(), &f));
    ops.clear_all_cells();
    assert_eq!(ops.get_cell_text_value(1, 1), None);
}

/// The IME candidate list's grid operations reach the grid as well, and the grid hands out its
/// own window.
#[test]
fn candidate_list_grid_operations_reach_the_grid() {
    let main = env();
    let g = WinGrid::new_with_flags(ime::candidate_list::GRID_CTOR_FLAGS);
    let w: WinRef = g.clone();
    add(&main, &w, 91);
    let ops: &dyn ime::candidate_list::WinGridOps = &*g;
    assert!(same(&ops.as_igz_win().unwrap(), &w));
    ops.set_cell_text_value(0, 0, "候補".as_bytes(), 0, false);
    ops.set_cell_text_value(0, 1, b"second", 0, false);
    assert_eq!(g.get_cell_text_value(0, 0).as_deref(), Some("候補"));
    ops.set_selection(0, 1);
    assert_eq!(g.get_selection(), Some(CellCoordinates { col: 0, row: 1 }));
    let mut used = Rect::default();
    assert!(g.get_cell_used_range(&mut used));
    assert_eq!(ops.get_cell_used_range(), used);
    ops.set_column_width(0, 1, 120);
    assert_eq!(g.get_column_width(0, 1), 120);
    ops.set_grid_flag(0x4000_0000);
    assert_ne!(g.get_grid_flags() & 0x4000_0000, 0);
    ops.clear_grid_flag(0x4000_0000);
    assert_eq!(g.get_grid_flags() & 0x4000_0000, 0);
    ops.delete_rows(0, 1, 0);
    assert_eq!(g.get_cell_text_value(0, 0).as_deref(), Some("second"), "the rows below move up");
}

struct Proc;
impl WinProcInterface for Proc {}

/// A window procedure can only be set on a generic window; other windows refuse it.
#[test]
fn window_procedures_need_a_generic_window() {
    let _main = env();
    let g = WinGen::new();
    let w: WinRef = g.clone();
    let p: Rc<dyn WinProcInterface> = Rc::new(Proc);
    assert!(controls::set_win_proc(&w, Some(p.clone())));
    assert!(same(&WinGenInterface::get_win_proc(&*g).unwrap(), &p));
    assert!(controls::set_win_proc(&w, None));
    assert!(WinGenInterface::get_win_proc(&*g).is_none());
    for other in [WinScrollbar::new() as WinRef, WinGrid::new(), text_edit::new_text_edit(0)] {
        assert!(!controls::set_win_proc(&other, Some(p.clone())));
    }
}
