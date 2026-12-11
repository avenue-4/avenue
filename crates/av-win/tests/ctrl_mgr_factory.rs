//! Exercises the control-manager factory functions (the `Create*` family) against real controls. The fixed-button variants use hard-coded values.

use std::rc::Rc;

use av_win::controls::{bmp, btn, factory, text};
use av_win::ctrl_mgr::WinCtrlMgrInterface;
use av_win::draw::{BufferInterface, FontInterface};
use av_win::services;
use av_win::testing::{self, MemBuffer, MonoFont};
use framework::math::Rect;

fn wcm() -> Rc<dyn WinCtrlMgrInterface> {
    services::wcm().expect("control manager")
}

struct Teardown;
impl Drop for Teardown {
    fn drop(&mut self) {
        services::clear_all();
    }
}

#[test]
fn create_button_sets_id_caption_fill_font_style_image_and_key() {
    let _t = Teardown;
    let _env = testing::setup(800, 600);
    let cm = wcm();
    let font: Rc<dyn FontInterface> = MonoFont::new(6, 12);
    cm.set_system_font(factory::SYS_FONT_BUTTON, Some(font.clone()));
    let strip: Rc<dyn BufferInterface> = MemBuffer::new(4 * 20, 16);
    cm.set_system_bmp(factory::SYS_BMP_BUTTON, Some(strip.clone()));
    cm.set_default_color_rgb(factory::COLOR_BUTTON_FILL, 10, 20, 30);

    let w = cm.create_button(7, "OK", None, None, 13).expect("button");
    let b = btn::as_btn(&*w).expect("a cGZWinBtn");
    assert_eq!(w.get_id(), 7);
    assert_eq!(w.get_caption(), "OK");
    assert_eq!(w.get_fill_color_rgb3(), (10, 20, 30));
    assert_eq!(w.get_key_equivalent(), 13);
    assert_eq!(btn::WinBtnInterface::get_style(b), 2);
    // No image given: SystemBMP(-392806671).
    assert!(btn::WinBtnInterface::get_buffer(b).is_some_and(|i| Rc::ptr_eq(&i, &strip)));

    // The style each entry point passes to the button creation call.
    let style = |w: av_win::WinRef| btn::WinBtnInterface::get_style(btn::as_btn(&*w).unwrap());
    assert_eq!(style(cm.create_toggle_button(1, "", None, None, 0).unwrap()), 3);
    assert_eq!(style(cm.create_radio_check(1, "", None, None, 0).unwrap()), 4);
    assert_eq!(style(cm.create_fixed_button(1, "", None, None, 0).unwrap()), 2);
    assert_eq!(style(cm.create_fixed_toggle_button(1, "", None, None, 0).unwrap()), 3);
    assert_eq!(style(cm.create_check_box(1, "", None, None, 0).unwrap()), 4);
    assert_eq!(style(cm.create_radio_button(1, "", None, None, 0).unwrap()), 4);
    // An explicit image wins over the system bitmap.
    let own: Rc<dyn BufferInterface> = MemBuffer::new(40, 10);
    let w = cm.create_button(8, "X", Some(own.clone()), Some(&Rect::new(0, 0, 10, 10)), 0).unwrap();
    assert!(btn::WinBtnInterface::get_buffer(btn::as_btn(&*w).unwrap()).is_some_and(|i| Rc::ptr_eq(&i, &own)));
}

#[test]
fn create_label_is_a_transparent_left_aligned_text_fitted_to_its_caption() {
    let _t = Teardown;
    let _env = testing::setup(800, 600);
    let cm = wcm();
    let font = MonoFont::new(6, 12);
    let f: Rc<dyn FontInterface> = font.clone();
    cm.set_system_font(factory::SYS_FONT_LABEL, Some(f));
    let w = cm.create_label(5, "Hello").expect("label");
    let t = text::query_text(&*w).expect("a cGZWinText");
    assert_eq!(w.get_id(), 5);
    assert_eq!(w.get_caption(), "Hello");
    assert_eq!(t.get_alignment(), 1);
    assert!(!t.is_background_opaque());
    assert!(!t.get_win_text_flag(2));
    // SetTextColor(font->GetFontColor()): the same value a text control
    // keeps for that native colour.
    let reference = text::new_text();
    text::WinTextInterface::set_text_color_native(&*reference, font.get_font_color());
    assert_eq!(t.get_text_color_native(), text::WinTextInterface::get_text_color_native(&*reference));
    // FitWindowToText(false, false) with the 6x12 font: 5 chars wide.
    let a = w.get_area();
    assert!(a.width() >= 30, "fitted width {a:?}");
}

#[test]
fn create_win_bmp_sizes_to_the_image_only_with_the_flag() {
    let _t = Teardown;
    let _env = testing::setup(800, 600);
    let cm = wcm();
    let img: Rc<dyn BufferInterface> = MemBuffer::new(30, 20);
    let w = cm.create_win_bmp(9, Some(img.clone()), true).expect("bmp");
    assert!(bmp::as_bmp(&*w).is_some());
    assert_eq!(w.get_id(), 9);
    assert_eq!((w.get_area().width(), w.get_area().height()), (30, 20));
    let w2 = cm.create_win_bmp(10, Some(img), false).unwrap();
    assert_ne!((w2.get_area().width(), w2.get_area().height()), (30, 20));
}

#[test]
fn create_slider_scrollbar_spinner_and_line_input_apply_their_arguments() {
    use av_win::controls::line_input::WinLineInputInterface as _;
    use av_win::controls::spinner::WinSpinnerInterface as _;
    use av_win::controls::{line_input, scrollbar, slider, spinner};
    let _t = Teardown;
    let _env = testing::setup(800, 600);
    let cm = wcm();
    let vbmp: Rc<dyn BufferInterface> = MemBuffer::new(16, 64);
    cm.set_system_bmp(factory::SYS_BMP_SLIDER_1, Some(vbmp.clone()));
    // CreateSlider(id, direction, min, max, value)
    let w = cm.create_slider(5, 1, 0, 100, 40).expect("slider");
    let s = slider::as_slider(&*w).unwrap();
    assert_eq!(w.get_id(), 5);
    assert_eq!(s.get_direction(), 1);
    assert_eq!((s.get_minimum_value(), s.get_maximum_value(), s.get_value()), (0, 100, 40));
    // CreateScrollbar(id, direction, min, max, value): the scrollbar's value.
    let w = cm.create_scrollbar(6, 2, 0, 50, 10).expect("scrollbar");
    let sb = scrollbar::as_scrollbar(&*w).unwrap();
    assert_eq!(w.get_id(), 6);
    assert_eq!(scrollbar::WinScrollbarInterface::get_min_max(sb), (0, 50));
    assert_eq!(scrollbar::WinScrollbarInterface::get_value(sb), 10);
    // CreateSpinner(id, type, min, max, step, value)
    cm.set_default_color_rgb(factory::COLOR_OUTLINE_DARK, 1, 2, 3);
    cm.set_default_color_rgb(factory::COLOR_OUTLINE_LIGHT, 4, 5, 6);
    let w = cm.create_spinner(7, 1, -5, 5, 2, 3).expect("spinner");
    let sp = spinner::as_spinner(&*w).unwrap();
    assert_eq!(w.get_id(), 7);
    assert_eq!(sp.get_spinner_type(), 1);
    assert_eq!(sp.get_min_max(), (-5, 5));
    assert_eq!((sp.get_step_size(), sp.get_value()), (2, 3));
    let (d, l) = (cm.default_color(factory::COLOR_OUTLINE_DARK), cm.default_color(factory::COLOR_OUTLINE_LIGHT));
    assert_eq!(sp.get_outline_colors(), [d, d, l, l]);
    // CreateLineInput(id, editable)
    let w = cm.create_line_input(8, false).expect("line input");
    let li = line_input::as_line_input(&*w).unwrap();
    assert_eq!(w.get_id(), 8);
    assert!(!li.is_editable());
    assert_eq!(li.get_outline_type(), 2);
}

#[test]
fn create_default_ctrl_builds_the_default_controls() {
    use av_win::controls::factory::default_ctrl as t;
    use av_win::controls::list_box::WinListBoxInterface as _;
    use av_win::controls::opt_grp::WinOptGrpInterface as _;
    use av_win::controls::{list_box, opt_grp, scrollbar};
    let _t = Teardown;
    let _env = testing::setup(800, 600);
    let cm = wcm();
    let iid_win = av_win::ids::IID_IGZWIN;
    // Unknown types and IIDs the control does not answer give nothing.
    assert!(cm.create_default_ctrl(12345, iid_win).is_none());
    assert!(cm.create_default_ctrl(t::GEN.cast_unsigned(), av_win::ids::IID_IGZWINBTN).is_none());
    // WinGen.
    let g = cm.create_default_ctrl(t::GEN.cast_unsigned(), av_win::controls::r#gen::IID_IGZWINGEN).expect("gen");
    assert!(av_win::controls::r#gen::as_win_gen(&*g).is_some());
    // The list box and its defaults.
    cm.set_default_color_rgb(factory::COLOR_LIST_BOX_FILL, 3, 4, 5);
    let w = cm.create_default_ctrl(t::LIST_BOX as u32, iid_win).expect("list box");
    let lb = list_box::as_list_box(&*w).unwrap();
    assert_eq!(w.get_fill_color_rgb3(), (3, 4, 5));
    // SetOutlineDrawing(true) then SetDrawSunkenRect(true), which turns the
    // plain outline off again.
    assert!(!lb.get_outline_drawing());
    assert!(lb.get_draw_sunken_rect());
    // Buttons by style, scrollbars by direction.
    let style = |ty: i32| {
        btn::WinBtnInterface::get_style(
            btn::as_btn(&*cm.create_default_ctrl(ty.cast_unsigned(), iid_win).unwrap()).unwrap(),
        )
    };
    assert_eq!(style(t::BUTTON_STYLE_3), 3);
    assert_eq!(style(t::TOGGLE_BUTTON), 3);
    assert_eq!(style(t::BUTTON_STYLE_2), 2);
    assert_eq!(style(t::BUTTON), 2);
    assert_eq!(style(t::IMAGE_BUTTON_A), 4);
    assert_eq!(
        btn::WinBtnInterface::get_gutters2(
            btn::as_btn(&*cm.create_default_ctrl(t::IMAGE_BUTTON_B.cast_unsigned(), iid_win).unwrap()).unwrap()
        ),
        (2, 2)
    );
    let sb = cm.create_default_ctrl(t::SCROLLBAR_1 as u32, iid_win).unwrap();
    assert_eq!(scrollbar::WinScrollbarInterface::get_min_max(scrollbar::as_scrollbar(&*sb).unwrap()), (0, 200));
    assert_eq!(scrollbar::WinScrollbarInterface::get_value(scrollbar::as_scrollbar(&*sb).unwrap()), 100);
    // The option group's flags.
    let og = cm.create_default_ctrl(t::OPT_GRP.cast_unsigned(), iid_win).unwrap();
    let o = opt_grp::as_opt_grp(&*og).unwrap();
    assert!(o.get_opt_grp_flag(1) && !o.get_opt_grp_flag(4) && o.get_opt_grp_flag(8));
    // A label and a line input.
    assert!(text::query_text(&*cm.create_default_ctrl(t::LABEL as u32, iid_win).unwrap()).is_some());
    assert!(
        av_win::controls::line_input::as_line_input(&*cm.create_default_ctrl(t::LINE_INPUT as u32, iid_win).unwrap())
            .is_some()
    );
    assert!(bmp::as_bmp(&*cm.create_default_ctrl(t::BMP.cast_unsigned(), iid_win).unwrap()).is_some());
}
