//! Factory functions for the control manager's controls, installed into the manager through `ctrl_mgr::CtrlFactory` once the controls exist.
//! Each one first asks the component registry for the class via `GetClassObject(clsid, control IID)`, and falls back to constructing the class directly if that fails.

use std::rc::Rc;

use framework::math::Rect;

use crate::com;
use crate::controls::{bmp, btn, r#gen, line_input, list_box, opt_grp, scrollbar, slider, spinner, text, text_edit};
use crate::ctrl_mgr::{CtrlFactory, WinCtrlMgr, WinCtrlMgrInterface};
use crate::draw::BufferInterface;
use crate::win::WinRef;
use framework::cast::*;

/// `CreateButton` uses `SystemFont(1754676308)` as its font.
pub const SYS_FONT_BUTTON: i32 = 1754676308;
/// `CreateButton`: SystemBMP(-392806671) when no image is given.
pub const SYS_BMP_BUTTON: i32 = -392806671;
/// `CreateButton` / `CreateSpinner`: DefaultColor(680935315), the button fill.
pub const COLOR_BUTTON_FILL: i32 = 680935315;
/// `CreateLabel`: SystemFont(1754676300).
pub const SYS_FONT_LABEL: i32 = 1754676300;
/// The control types of `CreateDefaultCtrl`.
pub mod default_ctrl {
    pub const GEN: i32 = -2003419591;
    pub const LIST_BOX: i32 = 680934966;
    pub const BUTTON_STYLE_3: i32 = -392806876;
    pub const TOGGLE_BUTTON: i32 = 1754676769;
    pub const BUTTON_STYLE_2: i32 = -929677795;
    pub const SCROLLBAR_2: i32 = 1217805872;
    pub const BMP: i32 = -392806835;
    pub const IMAGE_BUTTON_A: i32 = 1754676808;
    pub const IMAGE_BUTTON_B: i32 = -1466548661;
    pub const BUTTON: i32 = -2003419627;
    pub const SCROLLBAR_1: i32 = 680934956;
    pub const OPT_GRP: i32 = -929677764;
    pub const LABEL: i32 = 1217805875;
    pub const LINE_INPUT: i32 = 1217805864;
    pub const TEXT_EDIT: i32 = -392806847;
    pub const TEXT_EDIT_LINE: i32 = 1754676805;
}

/// `CreateDefaultCtrl` colours (`DefaultColor` ids): the list box fill, text,
/// disabled and selected text, highlight.
pub const COLOR_LIST_BOX_FILL: i32 = -1466548302;
pub const COLOR_TEXT: i32 = 144064439;
pub const COLOR_TEXT_DISABLED: i32 = 680935356;
pub const COLOR_TEXT_SELECTED: i32 = 144064441;
pub const COLOR_HIGHLIGHT: i32 = -2003419212;
/// The image buttons: SystemBMP(-1466548493) for type 1754676808, else
/// SystemBMP(-929677578); SystemFont(-929678244), else SystemFont(1754676300).
pub const SYS_BMP_IMAGE_BUTTON_A: i32 = -1466548493;
pub const SYS_BMP_IMAGE_BUTTON_B: i32 = -929677578;
pub const SYS_FONT_IMAGE_BUTTON: i32 = -929678244;

/// `CreateSlider`: SystemBMP(-2003419455) for direction 1, else SystemBMP(-1466548540).
pub const SYS_BMP_SLIDER_1: i32 = -2003419455;
pub const SYS_BMP_SLIDER: i32 = -1466548540;
/// `CreateScrollbar`: SystemBMP(-392806713).
pub const SYS_BMP_SCROLLBAR: i32 = -392806713;
/// `CreateSpinner`: SystemBMP(1754676950).
pub const SYS_BMP_SPINNER: i32 = 1754676950;
/// `CreateSpinner` / `CreateLineInput` / `CreateOptGrp`: DefaultColor(-1466548307)
/// and DefaultColor(144064431), the dark and light outline colours.
pub const COLOR_OUTLINE_DARK: i32 = -1466548307;
pub const COLOR_OUTLINE_LIGHT: i32 = 144064431;

/// GetClassObject(clsid, iid) as a window, else `fallback()` (the
/// original's `new cX()` + `AddRef` when COM has no class).
fn class_or_new(clsid: u32, iid: u32, fallback: impl FnOnce() -> WinRef) -> WinRef {
    com::get_class_object(clsid, iid).and_then(|o| o.as_win()).unwrap_or_else(fallback)
}

/// The factories of WinCtrlMgr.
pub struct ControlFactory;

impl CtrlFactory for ControlFactory {
    /// Creates a button with the given style, id, caption, image, image rectangle and key
    /// equivalent.
    /// Sets the id and caption, the default fill colour, the system font, the style (using the
    /// given image or the system bitmap, with the image rectangle), and the key equivalent.
    fn create_button_style(
        &self,
        mgr: &WinCtrlMgr,
        style: u32,
        id: u32,
        caption: &str,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
        key_equivalent: u32,
    ) -> Option<WinRef> {
        let w = class_or_new(btn::CLSID_GZWINBTN, btn::IID_IGZWINBTN, || btn::WinBtn::new());
        let b = btn::as_btn(&*w)?;
        let iw = btn::WinBtnInterface::as_igz_win(b)?;
        let font = mgr.system_font(SYS_FONT_BUTTON);
        let image = image.or_else(|| mgr.system_bmp(SYS_BMP_BUTTON));
        iw.set_id(id);
        iw.set_caption(caption);
        iw.set_fill_color_native(mgr.default_color(COLOR_BUTTON_FILL));
        btn::WinBtnInterface::set_font(b, font);
        btn::WinBtnInterface::set_style(b, style.cast_signed(), image, image_rect);
        iw.set_key_equivalent(key_equivalent);
        Some(w)
    }

    /// Creates a text window with the system font and its colour. The colour comes from the font,
    /// or is 0 when there is no font.
    /// Sets the id, caption, font and text colour, sets alignment to 1, turns off the opaque
    /// background, sets text flag 2 to false, and fits the window to the text without resizing it
    /// in either direction.
    fn create_label(&self, mgr: &WinCtrlMgr, id: u32, caption: &str) -> Option<WinRef> {
        let w = class_or_new(text::CLSID_GZWIN_TEXT, text::IID_IGZWINTEXT, || text::new_text());
        let t = text::query_text(&*w)?;
        let font = mgr.system_font(SYS_FONT_LABEL);
        let color = font.as_ref().map_or(0, |f| f.get_font_color());
        let iw = t.as_igz_win();
        iw.set_id(id);
        iw.set_caption(caption);
        t.set_font(font);
        t.set_text_color_native(color);
        t.set_alignment(1);
        t.set_background_opaque(false);
        t.set_win_text_flag(2, false);
        t.fit_window_to_text(false, false);
        Some(w)
    }

    /// Delegates to `opt_grp::create_opt_grp`.
    fn create_opt_grp(&self, mgr: &WinCtrlMgr, id: u32, caption: &str, rect: Option<&Rect>) -> Option<WinRef> {
        crate::controls::opt_grp::create_opt_grp(mgr, id, caption, rect)
    }

    /// CreateWinBMP(id, image, sizeToImage): `SetID`, SetBMP(image); with an
    /// image and the flag, SetSize(image width, image height).
    fn create_win_bmp(
        &self,
        _mgr: &WinCtrlMgr,
        id: u32,
        image: Option<Rc<dyn BufferInterface>>,
        size_to_image: bool,
    ) -> Option<WinRef> {
        let w = class_or_new(bmp::CLSID_GZWINBMP, bmp::IID_IGZWINBMP, || bmp::WinBMP::new());
        let b = bmp::as_bmp(&*w)?;
        let iw = b.as_igz_win()?;
        iw.set_id(id);
        b.set_bmp(image.clone());
        if let (Some(img), true) = (image, size_to_image) {
            iw.set_size(img.width().cast_signed(), img.height().cast_signed());
        }
        Some(w)
    }

    /// Builds a slider from id, direction, min, max and value: sets the id, direction, minimum, maximum and value, and sets the image to `SystemBMP(-2003419455)` for direction 1 or `SystemBMP(-1466548540)` otherwise, with no cell.
    fn create_slider(
        &self,
        mgr: &WinCtrlMgr,
        id: u32,
        direction: i32,
        min: i32,
        max: i32,
        value: i32,
    ) -> Option<WinRef> {
        let w = class_or_new(slider::CLSID_GZWIN_SLIDER, slider::IID_IGZWINSLIDER, || slider::WinSlider::new());
        let s = slider::as_slider(&*w)?;
        w.set_id(id);
        s.set_direction(direction);
        let bmp = mgr.system_bmp(if direction == 1 { SYS_BMP_SLIDER_1 } else { SYS_BMP_SLIDER });
        s.set_image(bmp, None);
        s.set_minimum_value(min);
        s.set_maximum_value(max);
        s.set_value(value);
        Some(w)
    }

    /// CreateScrollbar(id, direction, min, max, value) (line 1399): `SetID`,
    /// then through the slider interface `SetDirection`, `SetImage`(
    /// SystemBMP(-392806713), no cell), `SetMinimumValue`, `SetMaximumValue`;
    /// then the scrollbar's `SetValue`.
    fn create_scrollbar(
        &self,
        mgr: &WinCtrlMgr,
        id: u32,
        direction: i32,
        min: i32,
        max: i32,
        value: i32,
    ) -> Option<WinRef> {
        let w = class_or_new(scrollbar::CLSID_GZWIN_SCROLLBAR, scrollbar::IID_IGZWINSCROLLBAR, || {
            scrollbar::WinScrollbar::new()
        });
        let sb = scrollbar::as_scrollbar(&*w)?;
        let s = scrollbar::WinScrollbarInterface::as_igzwin_slider(sb);
        let bmp = mgr.system_bmp(SYS_BMP_SCROLLBAR);
        w.set_id(id);
        s.set_direction(direction);
        s.set_image(bmp, None);
        s.set_minimum_value(min);
        s.set_maximum_value(max);
        scrollbar::WinScrollbarInterface::set_value(sb, value);
        Some(w)
    }

    /// CreateSpinner(id, type, min, max, step, value) (line 1422):
    /// SetImage(SystemBMP(1754676950), no cell), `SetMinMax`, `SetValue`,
    /// `SetStepSize`, `SetSpinnerType`, SetOutlineColors(DefaultColor(
    /// -1466548307) twice, DefaultColor(144064431) twice), SetFontColor(2,
    /// DefaultColor(680935315)), then `SetID`.
    #[allow(clippy::too_many_arguments)]
    fn create_spinner(
        &self,
        mgr: &WinCtrlMgr,
        id: u32,
        spinner_type: i32,
        min: i32,
        max: i32,
        step: i32,
        value: i32,
    ) -> Option<WinRef> {
        let w = class_or_new(spinner::CLSID_GZWIN_SPINNER, spinner::IID_IGZWINSPINNER, || spinner::WinSpinner::new());
        let sp = spinner::as_spinner(&*w)?;
        let bmp = mgr.system_bmp(SYS_BMP_SPINNER);
        let dark = mgr.default_color(COLOR_OUTLINE_DARK);
        let light = mgr.default_color(COLOR_OUTLINE_LIGHT);
        use spinner::WinSpinnerInterface as _;
        sp.set_image(bmp, None);
        sp.set_min_max(min, max);
        sp.set_value(value);
        sp.set_step_size(step);
        sp.set_spinner_type(spinner_type.cast_unsigned());
        sp.set_outline_colors(dark, dark, light, light);
        sp.set_font_color(2, mgr.default_color(COLOR_BUTTON_FILL));
        w.set_id(id);
        Some(w)
    }

    /// CreateLineInput(id, editable) (line 1451): a WinLineInput(1);
    /// `SetEditable`, SetOutlineType(2), SetOutlineColor(0,
    /// DefaultColor(-1466548307)), SetOutlineColor(1, DefaultColor(144064431)),
    /// then `SetID`.
    fn create_line_input(&self, mgr: &WinCtrlMgr, id: u32, editable: bool) -> Option<WinRef> {
        let w = class_or_new(line_input::CLSID_GZWIN_LINE_INPUT, line_input::IID_IGZWINLINEINPUT, || {
            line_input::WinLineInput::new_with(true)
        });
        let li = line_input::as_line_input(&*w)?;
        use line_input::WinLineInputInterface as _;
        li.set_editable(editable);
        li.set_outline_type(2);
        li.set_outline_color(0, mgr.default_color(COLOR_OUTLINE_DARK));
        li.set_outline_color(1, mgr.default_color(COLOR_OUTLINE_LIGHT));
        w.set_id(id);
        Some(w)
    }

    /// Creates the default control for a control type, queried for the requested interface `iid`.
    /// Returns None if the control does not support that interface or the type is unknown.
    fn create_default_ctrl(&self, mgr: &WinCtrlMgr, ctrl_type: u32, iid: u32) -> Option<WinRef> {
        let qi = |w: WinRef| w.query_interface(iid).then_some(w);
        match ctrl_type.cast_signed() {
            default_ctrl::GEN => qi(class_or_new(r#gen::CLSID_GZWINGEN, r#gen::IID_IGZWINGEN, || r#gen::WinGen::new())),
            default_ctrl::LIST_BOX => {
                let w = qi(class_or_new(list_box::CLSID_GZWIN_LIST_BOX, list_box::IID_IGZWINLISTBOX, || {
                    list_box::WinListBox::new(false)
                }))?;
                if let Some(lb) = list_box::as_list_box(&*w) {
                    use list_box::WinListBoxInterface as _;
                    let (r, g, b) = mgr.default_color_rgb(COLOR_LIST_BOX_FILL);
                    w.set_fill_color_rgb3(r, g, b);
                    lb.set_font(mgr.system_font(SYS_FONT_LABEL));
                    lb.set_font_color(0, mgr.default_color(COLOR_TEXT));
                    lb.set_font_color(2, mgr.default_color(COLOR_TEXT_DISABLED));
                    lb.set_font_color(1, mgr.default_color(COLOR_TEXT_SELECTED));
                    lb.set_highlight_color(mgr.default_color(COLOR_HIGHLIGHT));
                    lb.set_highlight_fill_alpha(1.0);
                    lb.set_outline_drawing(true);
                    lb.set_draw_sunken_rect(true);
                    lb.set_outline_colors(
                        mgr.default_color(COLOR_OUTLINE_DARK),
                        mgr.default_color(COLOR_OUTLINE_LIGHT),
                    );
                }
                Some(w)
            }
            // CreateButton(3, 0, "") / CreateToggleButton(0, "") /
            // CreateButton(2, 0, "") / CreateButton(0, "") (style 2).
            default_ctrl::BUTTON_STYLE_3 => qi(self.create_button_style(mgr, 3, 0, "", None, None, 0)?),
            default_ctrl::TOGGLE_BUTTON => qi(mgr.create_toggle_button(0, "", None, None, 0)?),
            default_ctrl::BUTTON_STYLE_2 => qi(self.create_button_style(mgr, 2, 0, "", None, None, 0)?),
            default_ctrl::BUTTON => qi(mgr.create_button(0, "", None, None, 0)?),
            // CreateScrollbar(0, direction, 0, 200, 100).
            default_ctrl::SCROLLBAR_2 => qi(self.create_scrollbar(mgr, 0, 2, 0, 200, 100)?),
            default_ctrl::SCROLLBAR_1 => qi(self.create_scrollbar(mgr, 0, 1, 0, 200, 100)?),
            default_ctrl::BMP => qi(class_or_new(bmp::CLSID_GZWINBMP, bmp::IID_IGZWINBMP, || bmp::WinBMP::new())),
            default_ctrl::IMAGE_BUTTON_A | default_ctrl::IMAGE_BUTTON_B => {
                let w = qi(class_or_new(btn::CLSID_GZWINBTN, btn::IID_IGZWINBTN, || btn::WinBtn::new()))?;
                if let Some(b) = btn::as_btn(&*w) {
                    use btn::WinBtnInterface as _;
                    let bmp = mgr.system_bmp(if ctrl_type.cast_signed() == default_ctrl::IMAGE_BUTTON_A {
                        SYS_BMP_IMAGE_BUTTON_A
                    } else {
                        SYS_BMP_IMAGE_BUTTON_B
                    });
                    let font = mgr.system_font(SYS_FONT_IMAGE_BUTTON).or_else(|| mgr.system_font(SYS_FONT_LABEL));
                    // No bitmap: a 128 x CharHeight(null, 0) (or 32) cell.
                    let rect = match &bmp {
                        Some(i) => i.get_buffer_area(),
                        None => Rect::new(0, 0, 128, font.as_ref().map_or(32, |f| f.char_height(&[]))),
                    };
                    b.set_font(font);
                    b.set_font_color(4, mgr.default_color(COLOR_TEXT_SELECTED));
                    b.set_font_color(2, mgr.default_color(COLOR_TEXT_DISABLED));
                    b.set_font_color(0, mgr.default_color(COLOR_TEXT));
                    b.set_caption_style(2);
                    b.set_gutters2(2, 2);
                    b.set_style(4, bmp, Some(&rect));
                }
                Some(w)
            }
            default_ctrl::OPT_GRP => {
                let w = qi(class_or_new(opt_grp::CLSID_GZWIN_OPT_GRP, opt_grp::IID_IGZWINOPTGRP, || {
                    opt_grp::WinOptGrp::new()
                }))?;
                if let Some(og) = opt_grp::as_opt_grp(&*w) {
                    use opt_grp::WinOptGrpInterface as _;
                    og.set_opt_grp_flag(1, true);
                    og.set_opt_grp_flag(4, false);
                    og.set_opt_grp_flag(8, true);
                    let d = mgr.default_color(COLOR_OUTLINE_DARK);
                    og.set_outline_colors(d, d, mgr.default_color(COLOR_OUTLINE_LIGHT), d);
                }
                Some(w)
            }
            default_ctrl::LABEL => qi(self.create_label(mgr, 0, "")?),
            default_ctrl::LINE_INPUT => qi(self.create_line_input(mgr, 0, true)?),
            default_ctrl::TEXT_EDIT => {
                let w = qi(class_or_new(text_edit::CLSID_GZWIN_TEXT_EDIT, text_edit::IID_IGZWINTEXTEDIT, || {
                    text_edit::new_text_edit(4607)
                }))?;
                if let Some(te) = text_edit::query_text_edit(&*w) {
                    let text = mgr.default_color(COLOR_TEXT);
                    te.set_font(mgr.system_font(SYS_FONT_LABEL));
                    te.clear_edit_flag(512);
                    w.set_fill_color_native(mgr.default_color(COLOR_LIST_BOX_FILL));
                    te.set_highlight_fill_color(mgr.default_color(COLOR_HIGHLIGHT));
                    te.set_font_color_idx(4, mgr.default_color(COLOR_TEXT_DISABLED));
                    te.set_font_color_idx(0, text);
                    te.set_font_color(text);
                    te.set_caret_color(text);
                    te.set_outline_use(true, text);
                }
                Some(w)
            }
            // CreateCtrl(-392806847, WinTextEditInterface), then a one-line edit:
            // the label font, SetFlag(512), SetArea(0, 0, 16, 1.5 line
            // heights (16 without a font)), ResizeWindowForExactLineHeights.
            default_ctrl::TEXT_EDIT_LINE => {
                let w = mgr.create_ctrl(default_ctrl::TEXT_EDIT.cast_unsigned(), text_edit::IID_IGZWINTEXTEDIT)?;
                let w = qi(w)?;
                if let Some(te) = text_edit::query_text_edit(&*w) {
                    let font = mgr.system_font(SYS_FONT_LABEL);
                    let h = match &font {
                        Some(f) => (f.char_height(&[]).to_f32_lossy() * 1.5).trunc_sat::<i32>(),
                        None => 16,
                    };
                    te.set_font(font);
                    te.set_edit_flag(512);
                    w.set_area(0, 0, 16, h);
                    te.resize_window_for_exact_line_heights();
                }
                Some(w)
            }
            _ => None,
        }
    }
}
