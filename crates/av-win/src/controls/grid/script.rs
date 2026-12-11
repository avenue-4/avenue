//! The cell, column and row data declared by properties 5669, 5670 and 5671 is kept in sparse matrices. The framework variant cannot hold an object, so the matrices live in a registry keyed by window and parameter. The parameter itself is set to a `VoidPtr` holding the matrix address, and [`script_cell_data`] and the two others read them back.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::VariantValue;

use crate::rz;
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinRef};

use super::matrix::SparseMatrix;
use super::types::CellFormat;
use super::{SYS_FONT_DEFAULT, WinGridInterface, query_grid};
use framework::cast::*;

/// The properties `InterpretPropertiesWinGrid` reads.
pub mod prop {
    /// Default text colour (`(r,g,b)`): `SetDefaultFontColor`(…, 0).
    pub const DEFAULT_FONT_COLOR: u32 = 5633;
    /// Default text alignment (sint32): `SetDefaultTextAlignment`.
    pub const DEFAULT_TEXT_ALIGNMENT: u32 = 5634;
    /// Default text wrapping (uint32, absent = off): `SetDefaultTextWrapping`.
    pub const DEFAULT_TEXT_WRAPPING: u32 = 5635;
    /// Outline colour (`(r,g,b)`, absent = black): `SetOutlineUse`'s colour.
    pub const OUTLINE_COLOR: u32 = 5636;
    /// Selection rule (sint32, default 2).
    pub const SELECTION_RULE: u32 = 5637;
    /// Maximum selection (sint32, default 1).
    pub const MAX_SELECTION: u32 = 5638;
    /// Default column width (sint32, default 100).
    pub const DEFAULT_COLUMN_WIDTH: u32 = 5639;
    /// Default row height (sint32, default 20).
    pub const DEFAULT_ROW_HEIGHT: u32 = 5640;
    /// Headers (uint32): 0 both, 1 columns only, 2 rows only, other none.
    pub const HEADERS: u32 = 5641;
    /// Column header height (sint32, default 0).
    pub const COLUMN_HEADER_HEIGHT: u32 = 5642;
    /// Row header width (sint32, default 0).
    pub const ROW_HEADER_WIDTH: u32 = 5643;
    /// The first of the 23 flag properties 5644 … 5666 (sint32: `SetFlag` /
    /// `ClearFlag` of [`super::FLAG_PROPERTY_BITS`]).
    pub const FIRST_FLAG: u32 = 5644;
    /// Outline use (uint32, 1 = on, read before the flags; 5654 is also
    /// the flag property of 0x200).
    pub const OUTLINE_USE: u32 = 5654;
    /// Vertical grid line colour (`(r,g,b)`, absent = black; the pass
    /// with `pre == false`).
    pub const VERTICAL_LINE_COLOR: u32 = 5667;
    /// Horizontal grid line colour.
    pub const HORIZONTAL_LINE_COLOR: u32 = 5668;
    /// A cell (string, repeatable): `col,row,flags(hex),…`.
    pub const CELL: u32 = 5669;
    /// A column width (string, repeatable): `col,unused,width`.
    pub const COLUMN_WIDTH: u32 = 5670;
    /// Row heights (string, repeatable): `first,last,height`.
    pub const ROW_HEIGHT: u32 = 5671;
    /// The generic font property (uint32 font ID or string font name).
    pub const FONT: u32 = 61440;
    /// The generic gutter rect property (`(l,t,r,b)`, absent = 0s).
    pub const GUTTERS: u32 = 61444;
}

/// The window parameters the cell, column and row data hang on.
pub mod param {
    /// SparseMatrix<WinGridCellData> (property 5669).
    pub const CELL_DATA: u32 = 679113014;
    /// SparseMatrix<WinGridColData> (property 5670).
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const COLUMN_DATA: u32 = -930296979i32 as u32;
    /// SparseMatrix<WinGridRowData> (property 5671).
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const ROW_DATA: u32 = -930296978i32 as u32;
}

/// The grid flag each of the properties 5644 … 5666 sets (value != 0) or
/// clears (value 0), in property order. 5647 (0x4) also invalidates the
/// window when it clears.
pub const FLAG_PROPERTY_BITS: [u32; 23] = [
    0,
    1,
    2,
    4,
    8,
    0x10,
    0x20,
    0x40,
    0x80,
    0x100,
    0x200,
    0x400,
    0x800,
    0x1000,
    0x2000,
    0x4000,
    0x8000,
    0x1_0000,
    0x20000,
    0x40000,
    0x80000,
    105471,
    0xFFFF_FFFF,
];

/// The flags word of a 5669 cell (`AtoUint32HexA` of its third token).
pub mod cell_flag {
    /// The cell has a format (font name, colour, alignments, border).
    pub const FORMAT: u32 = 0x1000;
    /// The resource is a bitmap (`LoadBuffer`).
    pub const BITMAP: u32 = 0x2000;
    /// The resource is a string (`LoadStringA`).
    pub const STRING: u32 = 0x1_0000;
    /// The cell text is given in place (one token instead of group,instance).
    pub const LITERAL: u32 = 0x40000;
    /// `SetCellTextValue`'s editable flag.
    pub const EDITABLE: u32 = 0x80000;
    /// The format's wrap byte becomes 1 (else 0xFF, unset).
    pub const WRAP: u32 = 0x10_0000;
}

/// `WinGridCellData` (0x50 bytes; `WinGridCellData::WinGridCellData` zeroes it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WinGridCellData {
    /// The first part of the resource key.
    pub group: u32,
    /// The second part of the resource key.
    pub instance: u32,
    /// Bit flags for the cell, using the [`cell_flag`] values.
    pub flags: u32,
    /// The literal text, stored as a string.
    pub text: String,
    /// The font mapping id looked up from a name via `WCM()->GetFontMappingID(name)`.
    pub font_id: i32,
    /// The text colour.
    pub color: u32,
    /// Horizontal alignment.
    pub h_align: u32,
    /// Vertical alignment.
    pub v_align: u32,
    /// The border setting.
    pub border: u32,
    /// The border colour.
    pub border_color: u32,
}

/// `WinGridColData` (property 5670: `%d,%d,%d`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinGridColData {
    pub col: i32,
    /// Read but not used by the grid.
    pub second: i32,
    pub width: i32,
}

/// `WinGridRowData` (property 5671: `%d,%d,%d`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinGridRowData {
    pub first: i32,
    pub last: i32,
    pub height: i32,
}

pub type CellDataMatrix = Rc<RefCell<SparseMatrix<WinGridCellData>>>;
pub type ColDataMatrix = Rc<RefCell<SparseMatrix<WinGridColData>>>;
pub type RowDataMatrix = Rc<RefCell<SparseMatrix<WinGridRowData>>>;

#[derive(Clone)]
enum ScriptData {
    Cells(CellDataMatrix),
    Columns(ColDataMatrix),
    Rows(RowDataMatrix),
}

impl ScriptData {
    fn addr(&self) -> usize {
        match self {
            ScriptData::Cells(m) => Rc::as_ptr(m) as usize,
            ScriptData::Columns(m) => Rc::as_ptr(m) as usize,
            ScriptData::Rows(m) => Rc::as_ptr(m) as usize,
        }
    }
}

thread_local! {
    /// `(window handle, parameter, matrix)`: the objects the original's
    /// window parameters own.
    static SCRIPT_DATA: RefCell<Vec<(u64, u32, ScriptData)>> = const { RefCell::new(Vec::new()) };
}

/// `win->SetParam(param, new VariantValue(object))`: the registry takes the
/// object (dropping entries of windows that no longer exist and the
/// previous object of this parameter, as `SetParam` releases it).
fn attach_script_data(win: &WinRef, param_id: u32, script_data: ScriptData) {
    let handle = win.win().handle();
    let addr = script_data.addr();
    let _ = SCRIPT_DATA.try_with(|r| {
        let old: Vec<(u64, u32, ScriptData)> = {
            let mut v = r.borrow_mut();
            let (gone, keep): (Vec<_>, Vec<_>) =
                v.drain(..).partition(|(h, p, _)| (*h == handle && *p == param_id) || win::from_handle(*h).is_none());
            *v = keep;
            v.push((handle, param_id, script_data));
            gone
        };
        drop(old);
    });
    win.set_param(param_id, Some(rz::variant(VariantValue::VoidPtr(addr))));
}

fn find_script_data(win: &dyn WinInterface, param_id: u32) -> Option<ScriptData> {
    let handle = win.win().handle();
    let VariantValue::VoidPtr(addr) = win.get_param(param_id)?.borrow().clone() else { return None };
    SCRIPT_DATA
        .try_with(|r| {
            r.borrow()
                .iter()
                .find(|(h, p, d)| *h == handle && *p == param_id && d.addr() == addr)
                .map(|(_, _, d)| d.clone())
        })
        .ok()
        .flatten()
}

/// The cell data a script gave the grid (parameter 679113014).
pub fn script_cell_data(win: &dyn WinInterface) -> Option<CellDataMatrix> {
    match find_script_data(win, param::CELL_DATA)? {
        ScriptData::Cells(m) => Some(m),
        _ => None,
    }
}

/// The column data (parameter -930296979).
pub fn script_column_data(win: &dyn WinInterface) -> Option<ColDataMatrix> {
    match find_script_data(win, param::COLUMN_DATA)? {
        ScriptData::Columns(m) => Some(m),
        _ => None,
    }
}

/// The row data (parameter -930296978).
pub fn script_row_data(win: &dyn WinInterface) -> Option<RowDataMatrix> {
    match find_script_data(win, param::ROW_DATA)? {
        ScriptData::Rows(m) => Some(m),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// framework string helpers
// ---------------------------------------------------------------------------

fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// The quote strip `ParseDelimitedText` applies to every token: a token
/// starting with `"` whose last byte is `"` loses its last byte, then (if
/// anything is left) its first.
fn strip_quotes(t: &mut Vec<u8>) {
    if t.first() == Some(&b'"') && t.last() == Some(&b'"') {
        t.pop();
        if !t.is_empty() {
            t.remove(0);
        }
    }
}

/// Splits `text` into at most `max` tokens on `delim`.
/// Leading blanks (space, tab) are skipped. Trailing trimming never takes effect, because only the first character is checked.
/// A delimiter (a space delimiter also matches tab) inside an odd number of `"` does not split.
/// Every token loses its surrounding quotes. Tokens ended by a delimiter also lose trailing blanks (except with a space delimiter), and the blanks after the delimiter are skipped.
/// The last token (up to the end) is taken as is.
pub fn parse_delimited_text(text: &[u8], delim: u8, max: u32) -> Vec<Vec<u8>> {
    parse_delimited_text_ret(text, delim, max).0
}

/// Returns the tokens from [`parse_delimited_text`] together with a flag that is true when the whole text was consumed: all blank, or the scan reached the end with the last token stored.
pub fn parse_delimited_text_ret(text: &[u8], delim: u8, max: u32) -> (Vec<Vec<u8>>, bool) {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut p = 0;
    while p < text.len() && is_blank(text[p]) {
        p += 1;
    }
    if p == text.len() {
        return (out, true);
    }
    let s = &text[p..];
    let len = s.len();
    let mut count = 0u32;
    let mut start = 0usize;
    let mut i = 0usize;
    let mut room = max != 0;
    if len != 0 && max != 0 {
        let mut quotes = 0u32;
        loop {
            let c = s[i];
            let is_delim = if delim == b' ' { is_blank(c) } else { c == delim };
            if is_delim {
                if quotes & 1 == 0 {
                    let mut t = s[start..i].to_vec();
                    if delim != b' ' {
                        while t.last().is_some_and(|&b| is_blank(b)) {
                            t.pop();
                        }
                    }
                    strip_quotes(&mut t);
                    out.push(t);
                    start = i + 1;
                    while start < len && is_blank(s[start]) {
                        i = start;
                        start += 1;
                    }
                    count += 1;
                    quotes = 0;
                }
            } else {
                quotes += u32::from(c == b'"');
            }
            i += 1;
            room = count < max;
            if i >= len || !room {
                break;
            }
        }
    }
    if room && i > start {
        let mut t = s[start..i].to_vec();
        strip_quotes(&mut t);
        out.push(t);
        start = i + 1;
    }
    (out, start >= i && i >= len)
}

/// Parses base 16 if there is a `0x` prefix or a hex letter appears before the first non-digit, otherwise base 10, with `strtoul` semantics.
pub fn convert_to_uint_ptr_a(s: &[u8]) -> u64 {
    av_core::cstr::convert_to_uint_ptr(s)
}

/// Skips leading white space and an optional `0x`, then reads up to 8 hex digits.
pub fn ato_uint32_hex_a(s: &[u8]) -> u32 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while matches!(at(i), b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C) {
        i += 1;
    }
    if at(i) == b'0' && (at(i + 1) | 0x20) == b'x' {
        i += 2;
    }
    let mut v: u32 = 0;
    for k in 0..8 {
        let Some(d) = (at(i + k) as char).to_digit(16) else { break };
        v = (v << 4) | d;
    }
    v
}

/// One `%[width]x` / `%d` conversion of `sscanf`: white space skipped, a
/// sign, (hex) an `0x` prefix, digits; at most `width` characters after the
/// white space (0 = no limit). None when no digit was read.
fn scan_number(s: &[u8], pos: &mut usize, hex: bool, width: usize) -> Option<i64> {
    let mut i = *pos;
    while i < s.len() && s[i].is_ascii_whitespace() {
        i += 1;
    }
    let limit = if width == 0 { usize::MAX } else { i + width };
    let mut neg = false;
    if i < s.len() && i < limit && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    if hex && i + 1 < limit && s.get(i) == Some(&b'0') && s.get(i + 1).is_some_and(|c| *c | 0x20 == b'x') {
        i += 2;
    }
    let base = if hex { 16 } else { 10 };
    let start = i;
    let mut v: i64 = 0;
    while i < s.len() && i < limit {
        let Some(d) = (s[i] as char).to_digit(base) else { break };
        v = v.wrapping_mul(i64::from(base)).wrapping_add(i64::from(d));
        i += 1;
    }
    if i == start {
        return None;
    }
    *pos = i;
    Some(if neg { v.wrapping_neg() } else { v })
}

/// `sscanf(s, "%08x,%08x", &a, &b)`: the values read are stored, the others
/// keep theirs.
fn scan_hex_pair_08(s: &[u8], a: &mut u32, b: &mut u32) -> i32 {
    let mut pos = 0;
    let Some(x) = scan_number(s, &mut pos, true, 8) else { return 0 };
    *a = x.trunc::<u32>();
    if s.get(pos) != Some(&b',') {
        return 1;
    }
    pos += 1;
    let Some(y) = scan_number(s, &mut pos, true, 8) else { return 1 };
    *b = y.trunc::<u32>();
    2
}

/// `sscanf(s, "%d,%d,%d", &a, &b, &c)`: the number of conversions.
fn scan_three_ints(s: &[u8], out: &mut [i32; 3]) -> i32 {
    let mut pos = 0;
    let mut n = 0;
    for (k, slot) in out.iter_mut().enumerate() {
        if k > 0 {
            if s.get(pos) != Some(&b',') {
                return n;
            }
            pos += 1;
        }
        let Some(v) = scan_number(s, &mut pos, false, 0) else { return n };
        *slot = v.trunc::<i32>();
        n += 1;
    }
    n
}

// ---------------------------------------------------------------------------
// InterpretPropertiesWinGrid
// ---------------------------------------------------------------------------

/// Does nothing for a window without a grid interface. With `pre == false` only the grid line colours are applied.
/// Otherwise, in order: the default text colour, the font (an ID also sets the window's font parameter; a name only the parameter; neither means the system font 1754676300), alignment, wrapping, gutters, selection rules, outline, default sizes, headers, header sizes, the 23 flag properties, then the 5669 cells, the 5670 column widths and the 5671 row heights.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(grid) = query_grid(&**win) else { return };
    if !pre {
        let (r, g, b) = script_props::get_property_color(params, prop::VERTICAL_LINE_COLOR).unwrap_or((0, 0, 0));
        let v = grid.as_igz_win().make_fill_color(r, g, b);
        let (r, g, b) = script_props::get_property_color(params, prop::HORIZONTAL_LINE_COLOR).unwrap_or((0, 0, 0));
        let h = grid.as_igz_win().make_fill_color(r, g, b);
        grid.set_grid_colors(v, h);
        return;
    }
    if let Some((r, g, b)) = script_props::get_property_color(params, prop::DEFAULT_FONT_COLOR) {
        let c = grid.as_igz_win().make_fill_color(r, g, b);
        grid.set_default_font_color(c, 0);
    }
    match script_props::get_property_u32(params, prop::FONT) {
        Some(id) => {
            let font = services::wcm().and_then(|w| w.system_font(id.cast_signed()));
            grid.set_default_font(font);
            script_props::set_gzwin_font_id(win, id, 0);
        }
        None => {
            if let Some(name) = script_props::get_property_string(params, prop::FONT) {
                script_props::set_gzwin_font_name(win, name, 0);
            } else {
                let font = services::wcm().and_then(|w| w.system_font(SYS_FONT_DEFAULT));
                grid.set_default_font(font);
            }
        }
    }
    if let Some(a) = script_props::get_property_i32(params, prop::DEFAULT_TEXT_ALIGNMENT) {
        grid.set_default_text_alignment(a);
    }
    match script_props::get_property_u32(params, prop::DEFAULT_TEXT_WRAPPING) {
        None => grid.set_default_text_wrapping(false),
        Some(v) => grid.set_default_text_wrapping(v != 0),
    };
    match script_props::get_property_rect(params, prop::GUTTERS) {
        None => grid.set_gutters(0, 0, 0, 0),
        Some(r) => grid.set_gutters(r.left, r.top, r.right, r.bottom),
    };
    let rule = script_props::get_property_i32(params, prop::SELECTION_RULE).unwrap_or(2);
    let max = script_props::get_property_i32(params, prop::MAX_SELECTION).unwrap_or(1);
    grid.set_selection_rules(rule, max);
    let outline = script_props::get_property_u32(params, prop::OUTLINE_USE).unwrap_or(0);
    let (r, g, b) = script_props::get_property_color(params, prop::OUTLINE_COLOR).unwrap_or((0, 0, 0));
    let c = grid.as_igz_win().make_fill_color(r, g, b);
    grid.set_outline_use(outline == 1, c);
    grid.set_default_column_width(script_props::get_property_i32(params, prop::DEFAULT_COLUMN_WIDTH).unwrap_or(100));
    grid.set_default_row_height(script_props::get_property_i32(params, prop::DEFAULT_ROW_HEIGHT).unwrap_or(20));
    // An absent 5641 leaves the original's switch on an uninitialised
    // stack word; it is the "neither" case here.
    match script_props::get_property_u32(params, prop::HEADERS) {
        Some(0) => grid.enable_headers(true, true),
        Some(1) => grid.enable_headers(true, false),
        Some(2) => grid.enable_headers(false, true),
        _ => grid.enable_headers(false, false),
    };
    let hh = script_props::get_property_i32(params, prop::COLUMN_HEADER_HEIGHT).unwrap_or(0);
    let hw = script_props::get_property_i32(params, prop::ROW_HEADER_WIDTH).unwrap_or(0);
    grid.set_header_sizes(hh, hw);
    // The flag properties share one stack word; the value of the last one
    // present gates the "%08x,%08x" scan of the cells below (0 when none
    // is present: an uninitialised word in the original).
    let last_flag_value = Cell::new(0i32);
    for (k, bit) in FLAG_PROPERTY_BITS.iter().enumerate() {
        let Some(v) = script_props::get_property_i32(params, prop::FIRST_FLAG + k.trunc::<u32>()) else { continue };
        last_flag_value.set(v);
        if v == 0 {
            grid.clear_grid_flag(*bit);
            if *bit == 4 {
                grid.as_igz_win().invalidate_self_and_parents();
            }
        } else {
            grid.set_grid_flag(*bit);
        }
    }
    interpret_cells(win, &*grid, params, last_flag_value.get());
    interpret_column_widths(win, &*grid, params);
    interpret_row_heights(win, &*grid, params);
}

/// The 5669 loop of `InterpretPropertiesWinGrid`: every string-valued
/// 5669 parameter is split at commas (at most 11 tokens; fewer than 4 is
/// ignored): column, row (`ConvertToUintPtrA`), flags (`AtoUint32HexA`),
/// then either the literal text (flag 0x40000) or `group,instance` (hex),
/// then with flag 0x1000 the font name, colour, alignments, border and
/// border colour. The resource is loaded into the cell (bitmap with
/// 0x2000, string with `0x1_0000`), the literal set as text, the format
/// applied, and the data recorded in the window's cell data matrix.
fn interpret_cells(win: &WinRef, grid: &dyn WinGridInterface, params: &[ScriptParam], last_flag_value: i32) {
    let mut matrix: Option<CellDataMatrix> = None;
    // l720.f74: the instance the scan reads, kept from cell to cell (an
    // uninitialised word before the first scan).
    let mut instance: u32 = 0;
    for (id, v) in params {
        if *id != prop::CELL {
            continue;
        }
        let Some(VariantValue::String(s)) = v else { continue };
        let mut d = WinGridCellData::default();
        let tokens = parse_delimited_text(s.as_bytes(), b',', 11);
        let n = tokens.len().trunc::<u32>();
        if n < 4 {
            continue;
        }
        let tok = |i: usize| -> &[u8] { tokens.get(i).map_or(b"", |t| t.as_slice()) };
        let col = convert_to_uint_ptr_a(tok(0)).trunc::<i32>();
        let row = convert_to_uint_ptr_a(tok(1)).trunc::<i32>();
        let flags = ato_uint32_hex_a(tok(2));
        let (key, idx) = if flags & cell_flag::LITERAL == 0 {
            let mut k = tok(3).to_vec();
            k.push(b',');
            k.extend_from_slice(tok(4));
            (k, 5usize)
        } else {
            (tok(3).to_vec(), 4usize)
        };
        if flags & cell_flag::FORMAT != 0 {
            let name = String::from_utf8_lossy(tok(idx)).into_owned();
            d.font_id = services::wcm().map_or(0, |w| w.get_font_mapping_id(&name));
            d.color = convert_to_uint_ptr_a(tok(idx + 1)).trunc::<u32>();
            d.h_align = convert_to_uint_ptr_a(tok(idx + 2)).trunc::<u32>();
            d.v_align = convert_to_uint_ptr_a(tok(idx + 3)).trunc::<u32>();
            d.border = convert_to_uint_ptr_a(tok(idx + 4)).trunc::<u32>();
            d.border_color = convert_to_uint_ptr_a(tok(idx + 5)).trunc::<u32>();
        }
        // The group starts as the token count (the parse's in/out count).
        let mut group = n;
        if (last_flag_value.cast_unsigned()) & cell_flag::LITERAL == 0 {
            scan_hex_pair_08(&key, &mut group, &mut instance);
        }
        if matrix.is_none() {
            let m: CellDataMatrix = Rc::new(RefCell::new(SparseMatrix::new()));
            attach_script_data(win, param::CELL_DATA, ScriptData::Cells(m.clone()));
            matrix = Some(m);
        }
        d.flags = flags;
        let editable = flags & cell_flag::EDITABLE != 0;
        if flags & cell_flag::LITERAL == 0 {
            d.group = group;
            d.instance = instance;
            if flags & cell_flag::BITMAP != 0 {
                if let Some(buf) = script_props::load_buffer(group, instance) {
                    grid.set_cell_bitmap(col, row, Some(buf), 1);
                }
            } else if flags & cell_flag::STRING != 0
                && let Some(text) = script_props::load_string_a(group, instance)
            {
                grid.set_cell_text_value(col, row, Some(text.as_bytes()), text.len().trunc::<u32>(), 1, editable);
            }
        } else {
            d.text = String::from_utf8_lossy(&key).into_owned();
            grid.set_cell_text_value(col, row, Some(d.text.as_bytes()), d.text.len().trunc::<u32>(), 1, editable);
        }
        if d.flags & cell_flag::FORMAT != 0 {
            let mut fmt = CellFormat::default();
            if d.font_id != 0 {
                fmt.font = services::wcm().and_then(|w| w.system_font(d.font_id));
            }
            fmt.colors[0] = d.color;
            fmt.h_align = d.h_align.trunc::<u8>();
            fmt.v_align = d.v_align.trunc::<u8>();
            fmt.wrap = ((d.flags >> 19) & 2).wrapping_add(255) as u8;
            fmt.border = d.border.trunc::<u8>();
            fmt.border_color = d.border_color;
            grid.set_cell_format(col, row, &fmt);
        }
        if let Some(m) = matrix.as_ref() {
            m.borrow_mut().insert_cell(col, row, d);
        }
    }
}

/// The 5670 loop: `sscanf("%d,%d,%d") == 3` records `{col, second, width}`
/// at (col, 0) and calls SetColumnWidth(col, 1, width).
fn interpret_column_widths(win: &WinRef, grid: &dyn WinGridInterface, params: &[ScriptParam]) {
    let mut matrix: Option<ColDataMatrix> = None;
    for (id, v) in params {
        if *id != prop::COLUMN_WIDTH {
            continue;
        }
        let Some(VariantValue::String(s)) = v else { continue };
        let mut vals = [0xDEAD_BEEFu32.cast_signed(), 0xDEAD_BEEFu32.cast_signed(), 0];
        if scan_three_ints(s.as_bytes(), &mut vals) != 3 {
            continue;
        }
        if matrix.is_none() {
            let m: ColDataMatrix = Rc::new(RefCell::new(SparseMatrix::new()));
            attach_script_data(win, param::COLUMN_DATA, ScriptData::Columns(m.clone()));
            matrix = Some(m);
        }
        if let Some(m) = matrix.as_ref() {
            m.borrow_mut().insert_cell(vals[0], 0, WinGridColData { col: vals[0], second: vals[1], width: vals[2] });
        }
        grid.set_column_width(vals[0], 1, vals[2]);
    }
}

/// The 5671 loop: `sscanf("%d,%d,%d") == 3` records `{first, last, height}`
/// at (0, first) and calls SetRowHeight(first, 1 - first + last, height).
fn interpret_row_heights(win: &WinRef, grid: &dyn WinGridInterface, params: &[ScriptParam]) {
    let mut matrix: Option<RowDataMatrix> = None;
    for (id, v) in params {
        if *id != prop::ROW_HEIGHT {
            continue;
        }
        let Some(VariantValue::String(s)) = v else { continue };
        let mut vals = [0xDEAD_BEEFu32.cast_signed(), 0xDEAD_BEEFu32.cast_signed(), 0];
        if scan_three_ints(s.as_bytes(), &mut vals) != 3 {
            continue;
        }
        if matrix.is_none() {
            let m: RowDataMatrix = Rc::new(RefCell::new(SparseMatrix::new()));
            attach_script_data(win, param::ROW_DATA, ScriptData::Rows(m.clone()));
            matrix = Some(m);
        }
        if let Some(m) = matrix.as_ref() {
            m.borrow_mut().insert_cell(0, vals[0], WinGridRowData { first: vals[0], last: vals[1], height: vals[2] });
        }
        grid.set_row_height(vals[0], 1i32.wrapping_sub(vals[0]).wrapping_add(vals[1]), vals[2]);
    }
}

#[cfg(test)]
mod tests;
