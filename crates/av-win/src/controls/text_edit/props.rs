//! Interprets the text-edit properties and applies them to the window, using the flag-definition table below.

use framework::VariantValue;
use framework::math::Rect;

use super::*;

use crate::script_props::{self, ResKey, ScriptParam};

/// UI-script property IDs of a text edit (`ControlVocabularyWinTextEdit`).
pub mod prop {
    pub const EDITABLE: u32 = 1024;
    pub const WRAPPED: u32 = 768;
    pub const HSCROLLBAR: u32 = 1025;
    pub const VSCROLLBAR: u32 = 1026;
    /// Also the value `SetOutlineUse` takes when `outlinecolor` is given.
    pub const OUTLINE: u32 = 61465;
    pub const OPAQUE: u32 = 769;
    pub const CARET_VISIBLE: u32 = 1027;
    pub const ALLOW_INSERT: u32 = 1028;
    pub const ALLOW_UNDO: u32 = 1029;
    pub const SINGLE_LINE: u32 = 1030;
    pub const CARET_COLOR: u32 = 1031;
    pub const HIGHLIGHT_COLOR: u32 = 1032;
    pub const MAX_TEXT: u32 = 1033;
    /// `initvalue`: in the vocabulary, not read by the interpreter.
    pub const INIT_VALUE: u32 = 1034;
    pub const OUTLINE_COLOR: u32 = 1035;
    pub const OVERWRITE: u32 = 1036;
    pub const INSERT_INDEX: u32 = 1037;
    pub const INSERT_POS: u32 = 1038;
    pub const CARET_PERIOD: u32 = 1039;
    pub const MAX_UNDO: u32 = 1040;
    pub const VSCROLL_IMAGE: u32 = 1041;
    pub const VSCROLL_IMAGE_RECT: u32 = 1042;
    pub const HSCROLL_IMAGE: u32 = 1043;
    pub const HSCROLL_IMAGE_RECT: u32 = 1044;
    pub const NOTIFY_ON_RETURN: u32 = 1045;
    pub const NOTIFY_ON_CHANGE: u32 = 1046;
    pub const NOTIFY_ON_LOST_FOCUS: u32 = 1047;
    pub const ENABLE_CLIPBOARD: u32 = 1048;
    pub const PASSWORD_MODE: u32 = 1049;
    pub const FONT: u32 = 61440;
    pub const GUTTERS: u32 = 61444;
    pub const FORE_COLOR: u32 = 61455;
    pub const FORE_COLOR_DISABLED: u32 = 61456;
    pub const FORE_COLOR_HIGHLIGHT: u32 = 61457;
    pub const BKG_COLOR: u32 = 61458;
    pub const BKG_COLOR_DISABLED: u32 = 61459;
    pub const BKG_COLOR_HIGHLIGHT: u32 = 61460;
    /// `autofit` (0x304): checked in the second pass.
    pub const AUTOFIT: u32 = 772;
}

/// Pairs each text-edit property with its edit flag, in a fixed order, terminated by a zero property.
pub const TEXT_EDIT_FLAG_DEFS: [(u32, u32); 15] = [
    (prop::EDITABLE, flag::EDITABLE),
    (prop::WRAPPED, flag::WRAPPED),
    (prop::HSCROLLBAR, flag::HSCROLLBAR),
    (prop::VSCROLLBAR, flag::VSCROLLBAR),
    (prop::OUTLINE, flag::OUTLINE),
    (prop::OPAQUE, flag::OPAQUE),
    (prop::CARET_VISIBLE, flag::CARET_VISIBLE),
    (prop::ALLOW_INSERT, flag::ALLOW_INSERT),
    (prop::ALLOW_UNDO, flag::ALLOW_UNDO),
    (prop::SINGLE_LINE, flag::SINGLE_LINE),
    (prop::NOTIFY_ON_RETURN, flag::NOTIFY_ON_RETURN),
    (prop::NOTIFY_ON_CHANGE, flag::NOTIFY_ON_CHANGE),
    (prop::NOTIFY_ON_LOST_FOCUS, flag::NOTIFY_ON_LOST_FOCUS),
    (prop::ENABLE_CLIPBOARD, flag::ENABLE_CLIPBOARD),
    (prop::PASSWORD_MODE, flag::PASSWORD_MODE),
];

/// `-623931492`: `SetParam`(…, VariantValue(bool)) records whether the script
/// asked for `autofit` (the same key WinText's interpreter uses).
pub const PARAM_SCRIPT_AUTOFIT: u32 = (-623931492i32).cast_unsigned();
/// `-1957953796`: the resource key of the horizontal scroll image.
pub const PARAM_HSCROLL_IMAGE_KEY: u32 = (-1957953796i32).cast_unsigned();
/// `-1957953795`: the resource key of the vertical scroll image.
pub const PARAM_VSCROLL_IMAGE_KEY: u32 = (-1957953795i32).cast_unsigned();

/// Converts an RGB value to the native format through the graphic system (`services::gs`).
/// The original game calls it without checking that the graphic system exists;
/// here it returns 0 when there is no graphic system.
fn gs_native(r: u8, g: u8, b: u8) -> u32 {
    services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
}

/// One `%x` conversion of sscanf: whitespace skipped, an optional sign,
/// an optional `0x` prefix, at least one hex digit.
fn scan_hex(b: &[u8], i: &mut usize) -> Option<u32> {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
    let neg = b.get(*i) == Some(&b'-');
    if matches!(b.get(*i), Some(b'-' | b'+')) {
        *i += 1;
    }
    if b.get(*i) == Some(&b'0')
        && matches!(b.get(*i + 1), Some(b'x' | b'X'))
        && b.get(*i + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        *i += 2;
    }
    let start = *i;
    let mut v: u32 = 0;
    while let Some(d) = b.get(*i).and_then(|c| (*c as char).to_digit(16)) {
        v = v.wrapping_mul(16).wrapping_add(d);
        *i += 1;
    }
    if *i == start {
        return None;
    }
    Some(if neg { v.wrapping_neg() } else { v })
}

/// `sscanf(s, "{%x,%x}", &group, &instance) == 2`.
pub fn scan_group_instance(s: &str) -> Option<(u32, u32)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'{') {
        return None;
    }
    let mut i = 1;
    let g = scan_hex(b, &mut i)?;
    if b.get(i) != Some(&b',') {
        return None;
    }
    i += 1;
    let n = scan_hex(b, &mut i)?;
    Some((g, n))
}

/// Does nothing unless the window supports text editing.
/// The second pass (`pre` false) only records `autofit` and then fits the height to whole lines.
/// The first pass applies the flag table, the font, the six text colours, the caret, highlight and outline colours, the maximum text, the gutters, the insert mode and position, the caret period, the undo depth and the two scroll images.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(edit) = query_text_edit(win.as_win()) else { return };
    if !pre {
        if params.iter().any(|(id, _)| *id == prop::AUTOFIT) {
            win.set_param(PARAM_SCRIPT_AUTOFIT, Some(crate::rz::variant(VariantValue::Bool(true))));
            edit.resize_window_for_exact_line_heights();
        } else {
            win.set_param(PARAM_SCRIPT_AUTOFIT, Some(crate::rz::variant(VariantValue::Bool(false))));
        }
        return;
    }
    let mut flags = edit.get_edit_flags();
    for (id, bit) in TEXT_EDIT_FLAG_DEFS {
        if let Some(v) = script_props::get_property_u32(params, id) {
            flags = if v == 1 { flags | bit } else { flags & !bit };
        }
    }
    edit.set_edit_flags(flags);
    if let Some(id) = script_props::get_property_u32(params, prop::FONT) {
        edit.set_font_style(id);
        script_props::set_gzwin_font_id(win, id, 0);
    } else if let Some(name) = script_props::get_property_string(params, prop::FONT) {
        script_props::set_gzwin_font_name(win, name, 0);
    }
    for (id, idx) in [
        (prop::FORE_COLOR, color_idx::TEXT),
        (prop::FORE_COLOR_DISABLED, color_idx::DISABLED_TEXT),
        (prop::FORE_COLOR_HIGHLIGHT, color_idx::HIGHLIGHT_TEXT),
        (prop::BKG_COLOR, color_idx::BACKGROUND),
        (prop::BKG_COLOR_DISABLED, color_idx::DISABLED_BACKGROUND),
        (prop::BKG_COLOR_HIGHLIGHT, color_idx::HIGHLIGHT_BACKGROUND),
    ] {
        if let Some((r, g, b)) = script_props::get_property_color(params, id) {
            edit.set_font_color_idx(idx, gs_native(r, g, b));
        }
    }
    if let Some((r, g, b)) = script_props::get_property_color(params, prop::CARET_COLOR) {
        edit.set_caret_color(gs_native(r, g, b));
    }
    if let Some((r, g, b)) = script_props::get_property_color(params, prop::HIGHLIGHT_COLOR) {
        edit.set_highlight_fill_color(gs_native(r, g, b));
    }
    if let Some((r, g, b)) = script_props::get_property_color(params, prop::OUTLINE_COLOR) {
        // The original leaves the value uninitialised when `outline` is
        // absent; 0 here.
        let on = script_props::get_property_u32(params, prop::OUTLINE).unwrap_or(0);
        edit.set_outline_use(on != 0, gs_native(r, g, b));
    }
    if let Some(v) = script_props::get_property_u32(params, prop::MAX_TEXT) {
        edit.set_maximum_text_to_allow(v);
    }
    if let Some((x, y)) = script_props::get_property_coords(params, prop::GUTTERS) {
        edit.set_text_gutter_x(x.cast_unsigned());
        edit.set_text_gutter_y(y.cast_unsigned());
    }
    if let Some(v) = script_props::get_property_u32(params, prop::OVERWRITE) {
        edit.set_insert_mode(v == 0);
    }
    if let Some(v) = script_props::get_property_u32(params, prop::INSERT_INDEX) {
        edit.set_insertion_index(v);
    }
    if let Some((l, c)) = script_props::get_property_coords(params, prop::INSERT_POS) {
        edit.set_insertion_line_and_column(l.cast_unsigned(), c.cast_unsigned());
    }
    if let Some(v) = script_props::get_property_u32(params, prop::CARET_PERIOD) {
        edit.set_caret_period(v);
    }
    if let Some(v) = script_props::get_property_u32(params, prop::MAX_UNDO) {
        edit.set_max_undo_level_count(v);
    }
    for (image_id, rect_id, param, which, vertical) in [
        (prop::HSCROLL_IMAGE, prop::HSCROLL_IMAGE_RECT, PARAM_HSCROLL_IMAGE_KEY, 0u32, false),
        (prop::VSCROLL_IMAGE, prop::VSCROLL_IMAGE_RECT, PARAM_VSCROLL_IMAGE_KEY, 1u32, true),
    ] {
        let Some(s) = script_props::get_property_string(params, image_id) else { continue };
        let Some((group, instance)) = scan_group_instance(s) else { continue };
        if let Some(buf) = script_props::load_buffer(group, instance) {
            let rect = script_props::get_property_rect(params, rect_id).unwrap_or(Rect::new(0, 0, 0, 0));
            if vertical {
                edit.set_scroll_bar_image_vertical(Some(buf), &rect);
            } else {
                edit.set_scroll_bar_image_horizontal(Some(buf), &rect);
            }
        }
        script_props::set_resource_key_param(win, param, &ResKey::new(script_props::RES_TYPE_IMAGE, group, instance));
        script_props::set_gzwin_image(win, group, instance, which);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_instance_like_sscanf() {
        assert_eq!(scan_group_instance("{1a2b,3c}"), Some((0x1a2b, 0x3c)));
        assert_eq!(scan_group_instance("{0x10, 0x20}"), Some((0x10, 0x20)));
        assert_eq!(scan_group_instance("{12}"), None);
        assert_eq!(scan_group_instance("(1,2)"), None);
        assert_eq!(scan_group_instance("{1 ,2}"), None);
    }

    #[test]
    fn flag_table_matches_the_flag_names() {
        let bits: u32 = TEXT_EDIT_FLAG_DEFS.iter().map(|(_, b)| b).fold(0, |a, b| a | b);
        assert_eq!(bits, 0xBFFF);
        assert_eq!(TEXT_EDIT_FLAG_DEFS[0], (1024, 1));
        assert_eq!(TEXT_EDIT_FLAG_DEFS[12], (1047, 0x8000));
    }
}
