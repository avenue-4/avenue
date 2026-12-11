//! Parses the UI-script properties of a file browser. All of the work happens in the pre pass.

use framework::VariantValue;

use super::{WinFileBrowser, WinFileBrowserInterface, as_file_browser, gs_native, selection_type};
use crate::controls::value_support as vs;
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::WinRef;
use framework::cast::*;

/// The property IDs (and the value IDs of the enumerated ones).
pub mod prop {
    /// string: `SetDefaultDirectoryLocation`.
    pub const DEFAULT_DIRECTORY: u32 = 4865;
    /// uint32 4866 / 4867 / 4868: SetDefaultSelection(0 / 1 / 2, 4870, 4871).
    pub const DEFAULT_SELECTION_TYPE: u32 = 4869;
    pub const DEFAULT_SELECTION_PARENT: u32 = 4866;
    pub const DEFAULT_SELECTION_DIRECTORY: u32 = 4867;
    pub const DEFAULT_SELECTION_FILE: u32 = 4868;
    /// strings: the two parts of the default selection.
    pub const DEFAULT_SELECTION_A: u32 = 4870;
    pub const DEFAULT_SELECTION_B: u32 = 4871;
    /// uint32 4872..4875 (keys 0..3): SetFileSort(primary, secondary),
    /// always called with the current values for what is missing.
    pub const FILE_SORT_PRIMARY: u32 = 4876;
    pub const FILE_SORT_SECONDARY: u32 = 4877;
    pub const SORT_KEY_FIRST: u32 = 4872;
    /// uint32 4878..4881 (orders 0..3): `SetDirectorySort`.
    pub const DIRECTORY_SORT: u32 = 4882;
    pub const DIRECTORY_ORDER_FIRST: u32 = 4878;
    /// uint32 4883 / 4884 / 4885 / 4886 (fields 0 / 1 / 2 / 5): the three
    /// columns of `SetFileListLayout`, always called.
    pub const LAYOUT_COLUMN_0: u32 = 4889;
    pub const LAYOUT_COLUMN_1: u32 = 4890;
    pub const LAYOUT_COLUMN_2: u32 = 4891;
    pub const LAYOUT_ICON: u32 = 4883;
    pub const LAYOUT_NAME: u32 = 4884;
    pub const LAYOUT_TYPE: u32 = 4885;
    pub const LAYOUT_SPACER: u32 = 4886;
    /// Name field: font (uint32 system font / string name), six colours,
    /// alignment.
    pub const NAME_FONT: u32 = 4892;
    pub const NAME_COLOR_FIRST: u32 = 4893;
    pub const NAME_ALIGNMENT: u32 = 4899;
    /// Type field.
    pub const TYPE_FONT: u32 = 4900;
    pub const TYPE_COLOR_FIRST: u32 = 4901;
    pub const TYPE_ALIGNMENT: u32 = 4907;
    /// Drive field.
    pub const DRIVE_FONT: u32 = 4908;
    pub const DRIVE_COLOR_FIRST: u32 = 4909;
    pub const DRIVE_ALIGNMENT: u32 = 4915;
    /// The alignment values: 4887 → 0, 4888 → 1, 61446 → 2, 61448 → 3,
    /// 61447 → 4.
    pub const ALIGN_4887: u32 = 4887;
    pub const ALIGN_4888: u32 = 4888;
    pub const ALIGN_61446: u32 = 61446;
    pub const ALIGN_61447: u32 = 61447;
    pub const ALIGN_61448: u32 = 61448;
    /// uint32: `SetIconColumnWidth` / `SetTypeColumnWidth` / `SetRowHeight`.
    pub const ICON_COLUMN_WIDTH: u32 = 4916;
    pub const TYPE_COLUMN_WIDTH: u32 = 4917;
    pub const ROW_HEIGHT: u32 = 4918;
    /// uint32 on + colour: `SetLineGrid` / `SetColumnGrid`, always called.
    pub const LINE_GRID: u32 = 4919;
    pub const LINE_GRID_COLOR: u32 = 4920;
    pub const COLUMN_GRID: u32 = 4921;
    pub const COLUMN_GRID_COLOR: u32 = 4922;
    /// colours: SetHighlightColor(4923, 4924), always called.
    pub const HIGHLIGHT_FORE: u32 = 4923;
    pub const HIGHLIGHT_BACK: u32 = 4924;
    /// string: `SetParentDirectoryText`.
    pub const PARENT_TEXT: u32 = 4925;
    /// uint32: `SetDriveListSize`.
    pub const DRIVE_LIST_SIZE: u32 = 4926;
    /// colour: `SetBackgroundColor`.
    pub const BACKGROUND_COLOR: u32 = 4927;
    /// string "{%x,%x}": `SetBackgroundImage` (+ `SetWinImage`(…, 0)); the
    /// 4930 filters are read only when this property is present.
    pub const BACKGROUND_IMAGE: u32 = 4928;
    /// uint32: SetBackgroundTransparent(value != 0).
    pub const BACKGROUND_TRANSPARENT: u32 = 4929;
    /// string "pattern:id:{group,instance}", repeatable: AddFilter(pattern,
    /// image, id, set 0) (+ `SetWinImage`(…, parameter index + 1)).
    pub const FILTER: u32 = 4930;
    /// uint32: SetOutlineUse(value != 0).
    pub const OUTLINE: u32 = 61465;
}

/// Splits off the text before the first occurrence of `delim`. When found, that prefix is returned and removed from `s` along with the delimiter. When not found, the result is empty and `s` is left unchanged. An empty delimiter returns all of `s`.
pub fn split_token(s: &mut String, delim: &str) -> String {
    if delim.is_empty() {
        return s.clone();
    }
    match s.find(delim) {
        Some(pos) => {
            let token = s[..pos].to_string();
            s.replace_range(..pos + delim.len(), "");
            token
        }
        None => String::new(),
    }
}

/// `sscanf(s, "%d", &v)`: leading whitespace, a sign, the digits.
pub fn scan_decimal(s: &str) -> Option<i32> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let neg = i < b.len() && b[i] == b'-';
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        i += 1;
    }
    let start = i;
    let mut v: i32 = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add(i32::from(b[i] - b'0'));
        i += 1;
    }
    if i == start {
        return None;
    }
    Some(if neg { v.wrapping_neg() } else { v })
}

fn color(params: &[ScriptParam], id: u32) -> Option<u32> {
    script_props::get_property_color(params, id).map(|(r, g, b)| gs_native(r, g, b))
}

fn alignment(v: u32) -> Option<i32> {
    match v {
        prop::ALIGN_4887 => Some(0),
        prop::ALIGN_4888 => Some(1),
        prop::ALIGN_61446 => Some(2),
        prop::ALIGN_61448 => Some(3),
        prop::ALIGN_61447 => Some(4),
        _ => None,
    }
}

fn layout_field(v: u32) -> Option<u32> {
    match v {
        prop::LAYOUT_ICON => Some(0),
        prop::LAYOUT_NAME => Some(1),
        prop::LAYOUT_TYPE => Some(2),
        prop::LAYOUT_SPACER => Some(5),
        _ => None,
    }
}

/// One field's font, colours and alignment (name 0, type 1, drive 2).
fn field_props(
    fb: &WinFileBrowser,
    win: &WinRef,
    params: &[ScriptParam],
    which: u32,
    font_id: u32,
    color_first: u32,
    align_id: u32,
) {
    match script_props::get_property_u32(params, font_id) {
        Some(id) => {
            let font = services::wcm().and_then(|m| m.system_font(id.cast_signed()));
            match which {
                0 => fb.set_name_field_font(font),
                1 => fb.set_type_field_font(font),
                _ => fb.set_drive_field_font(font),
            };
            script_props::set_gzwin_font_id(win, id, which);
        }
        None => {
            if let Some(name) = script_props::get_property_string(params, font_id) {
                script_props::set_gzwin_font_name(win, name, which);
            }
        }
    }
    for k in 0..6 {
        if let Some(c) = color(params, color_first + k) {
            match which {
                0 => fb.set_name_field_colors(k.cast_signed(), c),
                1 => fb.set_type_field_colors(k.cast_signed(), c),
                _ => fb.set_drive_field_colors(k.cast_signed(), c),
            };
        }
    }
    if let Some(a) = script_props::get_property_u32(params, align_id).and_then(alignment) {
        match which {
            0 => fb.set_name_field_alignment(a),
            1 => fb.set_type_field_alignment(a),
            _ => fb.set_drive_field_alignment(a),
        };
    }
}

/// InterpretPropertiesWinFileBrowser(win, params, pre): only in the pre
/// pass, on the window's WinFileBrowserInterface, in the original's order (see
/// [`prop`]).
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    if !pre {
        return;
    }
    let Some(fb) = as_file_browser(&**win) else { return };
    if let Some(s) = script_props::get_property_string(params, prop::DEFAULT_DIRECTORY) {
        fb.set_default_directory_location(s);
    }
    let a = script_props::get_property_string(params, prop::DEFAULT_SELECTION_A).unwrap_or("").to_string();
    let b = script_props::get_property_string(params, prop::DEFAULT_SELECTION_B).unwrap_or("").to_string();
    if let Some(v) = script_props::get_property_u32(params, prop::DEFAULT_SELECTION_TYPE) {
        let kind = match v {
            prop::DEFAULT_SELECTION_FILE => Some(selection_type::FILE),
            prop::DEFAULT_SELECTION_PARENT => Some(selection_type::PARENT),
            prop::DEFAULT_SELECTION_DIRECTORY => Some(selection_type::DIRECTORY),
            _ => None,
        };
        if let Some(k) = kind {
            fb.set_default_selection(k, &a, &b);
        }
    }
    let (mut primary, mut secondary) = fb.get_file_sort();
    let sort_key =
        |v: u32| (prop::SORT_KEY_FIRST..prop::SORT_KEY_FIRST + 4).contains(&v).then(|| v - prop::SORT_KEY_FIRST);
    if let Some(k) = script_props::get_property_u32(params, prop::FILE_SORT_PRIMARY).and_then(sort_key) {
        primary = k;
    }
    if let Some(k) = script_props::get_property_u32(params, prop::FILE_SORT_SECONDARY).and_then(sort_key) {
        secondary = k;
    }
    fb.set_file_sort(primary, secondary);
    if let Some(v) = script_props::get_property_u32(params, prop::DIRECTORY_SORT)
        && (prop::DIRECTORY_ORDER_FIRST..prop::DIRECTORY_ORDER_FIRST + 4).contains(&v)
    {
        fb.set_directory_sort(v - prop::DIRECTORY_ORDER_FIRST);
    }
    let (mut c0, mut c1, mut c2) = fb.get_file_list_layout3();
    if let Some(f) = script_props::get_property_u32(params, prop::LAYOUT_COLUMN_0).and_then(layout_field) {
        c0 = f;
    }
    if let Some(f) = script_props::get_property_u32(params, prop::LAYOUT_COLUMN_1).and_then(layout_field) {
        c1 = f;
    }
    if let Some(f) = script_props::get_property_u32(params, prop::LAYOUT_COLUMN_2).and_then(layout_field) {
        c2 = f;
    }
    fb.set_file_list_layout3(c0, c1, c2);
    field_props(fb, win, params, 0, prop::NAME_FONT, prop::NAME_COLOR_FIRST, prop::NAME_ALIGNMENT);
    field_props(fb, win, params, 1, prop::TYPE_FONT, prop::TYPE_COLOR_FIRST, prop::TYPE_ALIGNMENT);
    field_props(fb, win, params, 2, prop::DRIVE_FONT, prop::DRIVE_COLOR_FIRST, prop::DRIVE_ALIGNMENT);
    if let Some(v) = script_props::get_property_u32(params, prop::ICON_COLUMN_WIDTH) {
        fb.set_icon_column_width(v);
    }
    if let Some(v) = script_props::get_property_u32(params, prop::TYPE_COLUMN_WIDTH) {
        fb.set_type_column_width(v);
    }
    if let Some(v) = script_props::get_property_u32(params, prop::ROW_HEIGHT) {
        fb.set_row_height(v);
    }
    for (on_id, color_id, column) in
        [(prop::LINE_GRID, prop::LINE_GRID_COLOR, false), (prop::COLUMN_GRID, prop::COLUMN_GRID_COLOR, true)]
    {
        let (mut on, mut c) = if column { fb.get_column_grid() } else { fb.get_line_grid() };
        if let Some(v) = script_props::get_property_u32(params, on_id) {
            on = v != 0;
        }
        if let Some(n) = color(params, color_id) {
            c = n;
        }
        if column {
            fb.set_column_grid(on, c);
        } else {
            fb.set_line_grid(on, c);
        }
    }
    let (mut fore, mut back) = fb.get_highlight_color();
    if let Some(n) = color(params, prop::HIGHLIGHT_FORE) {
        fore = n;
    }
    if let Some(n) = color(params, prop::HIGHLIGHT_BACK) {
        back = n;
    }
    fb.set_highlight_color(fore, back);
    if let Some(s) = script_props::get_property_string(params, prop::PARENT_TEXT) {
        fb.set_parent_directory_text(s);
    }
    if let Some(v) = script_props::get_property_u32(params, prop::DRIVE_LIST_SIZE) {
        fb.set_drive_list_size(v);
    }
    if let Some(n) = color(params, prop::BACKGROUND_COLOR) {
        fb.set_background_color(n);
    }
    if let Some(v) = script_props::get_property_u32(params, prop::BACKGROUND_TRANSPARENT) {
        fb.set_background_transparent(v != 0);
    }
    if let Some(v) = script_props::get_property_u32(params, prop::OUTLINE) {
        fb.set_outline_use(v != 0);
    }
    let Some(image) = script_props::get_property_string(params, prop::BACKGROUND_IMAGE) else { return };
    let (n, group, instance) = vs::scan_hex_pair(image);
    if n == 2 {
        let buf = vs::load_buffer(group, instance);
        if let Some(b) = buf {
            fb.set_background_image(Some(b));
        }
        script_props::set_gzwin_image(win, group, instance, 0);
    }
    for (k, (id, v)) in params.iter().enumerate() {
        if *id != prop::FILTER {
            continue;
        }
        // The variant's type tag is 32782 (0x800E), which means a string.
        let Some(VariantValue::String(s)) = v else { continue };
        let mut rest = s.clone();
        let pattern = split_token(&mut rest, ":");
        let id_text = split_token(&mut rest, ":");
        let filter_id = scan_decimal(&id_text).unwrap_or(0);
        let (n, group, instance) = vs::scan_hex_pair(&rest);
        let icon = if n == 2 {
            let b = vs::load_buffer(group, instance);
            script_props::set_gzwin_image(win, group, instance, k.trunc::<u32>() + 1);
            b
        } else {
            None
        };
        fb.add_filter(&pattern, icon, filter_id.cast_unsigned(), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_token_like_rz_string() {
        let mut s = "*.sc4:5:{1,2}".to_string();
        assert_eq!(split_token(&mut s, ":"), "*.sc4");
        assert_eq!(split_token(&mut s, ":"), "5");
        assert_eq!(s, "{1,2}");
        // Not found: empty, the text stays.
        assert_eq!(split_token(&mut s, ":"), "");
        assert_eq!(s, "{1,2}");
        assert_eq!(split_token(&mut s, ""), "{1,2}");
    }

    #[test]
    fn decimal_like_sscanf() {
        assert_eq!(scan_decimal(" 42x"), Some(42));
        assert_eq!(scan_decimal("-7"), Some(-7));
        assert_eq!(scan_decimal("x"), None);
        assert_eq!(scan_decimal(""), None);
    }
}
