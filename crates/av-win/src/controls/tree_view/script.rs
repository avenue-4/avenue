use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use framework::VariantValue;
use framework::math::Rect;

use super::*;
use crate::controls::tooltip::split_token;
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{WinInterface, WinRef};
use framework::cast::*;

/// UI script property IDs `InterpretPropertiesWinTreeView` reads.
pub mod props {
    /// 0x1401 (uint32): SetTVFlag(2, v != 0).
    pub const SHOW_ROOT: u32 = 5121;
    /// 0x1402 (uint32): SetTVFlag(4, v != 0).
    pub const ICONS: u32 = 5122;
    /// 0x1403 (uint32): SetTVFlag(8, v != 0).
    pub const LINES: u32 = 5123;
    /// 0x1404 (uint32): SetTVFlag(16, v != 0).
    pub const MULTI_SELECT: u32 = 5124;
    /// 0x1405 (uint32): `SetIconGutter`.
    pub const ICON_GUTTER: u32 = 5125;
    /// 0x1336 (uint32): `SetRowHeight`.
    pub const ROW_HEIGHT: u32 = 4918;
    /// 0x1406 (uint32): `SetMinMaxBoxSize`.
    pub const BOX_SIZE: u32 = 5126;
    /// 0x133F "(r,g,b)": `SetBackgroundColor(GS()` native).
    pub const BACKGROUND_COLOR: u32 = 4927;
    /// 0x408 "(r,g,b)": `SetHighlightColor(GS()` native).
    pub const HIGHLIGHT_COLOR: u32 = 1032;
    /// 0xF016 (string, repeated) "name:{group,instance}:(l,t,r,b)": an image
    /// (`AddImage`; a zero rect means the whole buffer).
    pub const IMAGE: u32 = 61462;
    /// 0x1407 (string): the root's text.
    pub const ROOT_TEXT: u32 = 5127;
    /// 0x1408..0x140B (string): the root's images by name (index
    /// 0/1/2/3 when the name is unknown).
    pub const ROOT_IMAGE: u32 = 5128;
    /// 0x140C..0x140F "(r,g,b)": the root's text colours 0..3.
    pub const ROOT_COLOR: u32 = 5132;
    /// 0x1410 (uint32 font ID, or a font name string): the root's font.
    pub const ROOT_FONT: u32 = 5136;
    /// 0x1411 (uint32): the root is expanded when 1.
    pub const ROOT_EXPANDED: u32 = 5137;
    /// 0x1412 (uint32): AddSelection(0, false) when 1.
    pub const ROOT_SELECTED: u32 = 5138;
    /// 0x1102 (string, repeated) "name:text:parent:insertAfter:image0:
    /// image1:image2:image3:(r,g,b):(r,g,b):(r,g,b):(r,g,b):font:expanded:
    /// selected": a node; `parent` is another node's name or "Root";
    /// insertAfter "first" / "last" / "sorted"; expanded and selected "yes".
    pub const NODE: u32 = 4354;
}

/// Window parameters the post pass stores (each a VariantValue(unsigned long)
/// holding a pointer to a map; see [`ScriptMap`]).
pub mod params {
    /// map<EngineString, int>: image name → image index.
    pub const IMAGE_NAME_TO_INDEX: u32 = 1_187_121_061;
    /// map<int, EngineString>: image index → name.
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const IMAGE_INDEX_TO_NAME: u32 = (-960_362_552i32) as u32;
    /// map<EngineString, pair<uint, uint>>: image name → {group, instance}.
    pub const IMAGE_NAME_TO_KEY: u32 = 1_723_992_066;
    /// map<EngineString, uint>: node name → font mapping ID.
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const NODE_NAME_TO_FONT: u32 = (-2_034_098_784i32) as u32;
    /// map<EngineString, int>: node name → node ID.
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const NODE_NAME_TO_ID: u32 = (-423_486_077i32) as u32;
    /// map<int, EngineString>: node ID → node name.
    pub const NODE_ID_TO_NAME: u32 = 650_255_925;
}

/// The name "Root" the node list starts from (`movl $0x746f6f52`).
pub const ROOT_NAME: &str = "Root";

/// The maps the post pass leaves in window parameters. The original stores
/// raw pointers to heap maps (never freed) in VariantValue(unsigned long);
/// here the variant holds a handle into a registry of these maps
/// ([`script_map`]), which the script writer (`LegacyControlExtra`'s
/// unscript) reads back.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptMap {
    ImageNameToIndex(BTreeMap<String, i32>),
    ImageIndexToName(BTreeMap<i32, String>),
    ImageNameToKey(BTreeMap<String, (u32, u32)>),
    NodeNameToFont(BTreeMap<String, u32>),
    NodeNameToId(BTreeMap<String, i32>),
    NodeIdToName(BTreeMap<i32, String>),
}

thread_local! {
    static MAPS: RefCell<(usize, BTreeMap<usize, Rc<ScriptMap>>)> = const { RefCell::new((0, BTreeMap::new())) };
}

fn store_map(m: ScriptMap) -> usize {
    MAPS.with(|r| {
        let mut r = r.borrow_mut();
        r.0 += 1;
        let h = r.0;
        r.1.insert(h, Rc::new(m));
        h
    })
}

/// The map behind a handle stored by the post pass.
pub fn script_map(handle: usize) -> Option<Rc<ScriptMap>> {
    MAPS.with(|r| r.borrow().1.get(&handle).cloned())
}

/// The map in window parameter `param` (one of [`params`]).
pub fn script_map_of(win: &dyn WinInterface, param_id: u32) -> Option<Rc<ScriptMap>> {
    let v = win.get_param(param_id)?;
    let h = match &*v.borrow() {
        VariantValue::UintPtr(h) => *h,
        _ => return None,
    };
    script_map(h)
}

fn set_map_param(win: &WinRef, param_id: u32, m: ScriptMap) {
    let h = store_map(m);
    win.set_param(param_id, Some(crate::rz::variant(VariantValue::UintPtr(h))));
}

/// Converts an RGB value to the native format used by the graphic system,
/// via `convert_rgb_value_to_native`; returns 0 without a graphic system
/// (unlike the original game, which has no null check).
fn gs_native(r: u8, g: u8, b: u8) -> u32 {
    services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
}

/// `sscanf(s, "{%x,%x}", &a, &b)`: the number of conversions and the values
/// (0 for those not converted, as the original zeroes them first).
fn scan_hex_pair_counted(s: &[u8]) -> (u32, u32, u32) {
    let mut out = [0u32; 2];
    let mut count = 0;
    if s.first() != Some(&b'{') {
        return (0, 0, 0);
    }
    let mut i = 1;
    for (n, slot) in out.iter_mut().enumerate() {
        while i < s.len() && s[i].is_ascii_whitespace() {
            i += 1;
        }
        let neg = i < s.len() && s[i] == b'-';
        if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
            i += 1;
        }
        if i + 1 < s.len()
            && s[i] == b'0'
            && (s[i + 1] == b'x' || s[i + 1] == b'X')
            && s.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
        {
            i += 2;
        }
        let start = i;
        let mut v: u32 = 0;
        while i < s.len() && s[i].is_ascii_hexdigit() {
            v = v.wrapping_mul(16).wrapping_add((s[i] as char).to_digit(16).unwrap_or(0));
            i += 1;
        }
        if i == start {
            break;
        }
        *slot = if neg { v.wrapping_neg() } else { v };
        count += 1;
        if n == 0 {
            if i < s.len() && s[i] == b',' {
                i += 1;
            } else {
                break;
            }
        }
    }
    (count, out[0], out[1])
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// A `TVNode` of the node list (0xB0 bytes in the original).
#[derive(Clone)]
struct ScriptNode {
    name: String,
    text: String,
    parent: String,
    insert_after: i32,
    icons: [i32; 4],
    colors: [u32; 4],
    font: Option<Rc<dyn crate::draw::FontInterface>>,
    expanded: bool,
    selected: bool,
}

/// Does nothing unless the window supports the tree-view interface.
/// In the `pre` pass: sets the tree-view flags, icon gutter, row height, box size, background and highlight colours.
/// In the post pass: sets the images, the root's properties, and the line properties (always black, width 1), then inserts the nodes depth first from "Root" in script order.
/// Each node becomes the parent searched for the next node as soon as it is inserted.
/// Also fills the name maps in window parameters.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(tv) = as_tree_view(&**win) else { return };
    let tv: &dyn WinTreeViewInterface = tv;
    if pre {
        if let Some(v) = script_props::get_property_u32(params, props::SHOW_ROOT) {
            tv.set_tv_flag(tv_flag::SHOW_ROOT, v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, props::ICONS) {
            tv.set_tv_flag(tv_flag::ICONS, v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, props::LINES) {
            tv.set_tv_flag(tv_flag::LINES, v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, props::MULTI_SELECT) {
            tv.set_tv_flag(tv_flag::MULTI_SELECT, v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, props::ICON_GUTTER) {
            tv.set_icon_gutter(v);
        }
        if let Some(v) = script_props::get_property_u32(params, props::ROW_HEIGHT) {
            tv.set_row_height(v);
        }
        if let Some(v) = script_props::get_property_u32(params, props::BOX_SIZE) {
            tv.set_min_max_box_size(v);
        }
        if let Some((r, g, b)) = script_props::get_property_color(params, props::BACKGROUND_COLOR) {
            tv.set_background_color(gs_native(r, g, b));
        }
        if let Some((r, g, b)) = script_props::get_property_color(params, props::HIGHLIGHT_COLOR) {
            tv.set_highlight_color(gs_native(r, g, b));
        }
        return;
    }

    // -- the images --------------------------------------------------------
    let mut name_to_index: BTreeMap<String, i32> = BTreeMap::new();
    let mut index_to_name: BTreeMap<i32, String> = BTreeMap::new();
    let mut name_to_key: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for (id, v) in params {
        if *id != props::IMAGE {
            continue;
        }
        let Some(VariantValue::String(s)) = v else { continue };
        let mut rest = s.as_bytes().to_vec();
        let name = text(&split_token(&mut rest, b":"));
        let key = split_token(&mut rest, b":");
        let rect_text = text(&rest);
        let (count, group, instance) = scan_hex_pair_counted(&key);
        let buffer = if count == 2 { script_props::load_buffer(group, instance) } else { None };
        name_to_key.entry(name.clone()).or_insert((group, instance));
        let ints = script_props::scan_ints(&rect_text);
        let at = |i: usize| ints.get(i).copied().unwrap_or(0);
        let rect = Rect::new(at(0), at(1), at(2), at(3));
        if let Some(b) = buffer {
            let index = if rect.left == 0 && rect.top == 0 && rect.right == 0 && rect.bottom == 0 {
                let area = b.get_buffer_area();
                tv.add_image(Some(b.clone()), &area)
            } else {
                tv.add_image(Some(b.clone()), &rect)
            };
            name_to_index.entry(name.clone()).or_insert(index);
            index_to_name.entry(index).or_insert(name);
        }
    }
    set_map_param(win, params::IMAGE_NAME_TO_INDEX, ScriptMap::ImageNameToIndex(name_to_index.clone()));
    set_map_param(win, params::IMAGE_INDEX_TO_NAME, ScriptMap::ImageIndexToName(index_to_name));
    set_map_param(win, params::IMAGE_NAME_TO_KEY, ScriptMap::ImageNameToKey(name_to_key));

    // -- the root ------------------------------------------------------------
    if let Some(s) = script_props::get_property_string(params, props::ROOT_TEXT) {
        tv.set_node_text(0, s);
    }
    for k in 0..4u32 {
        if let Some(s) = script_props::get_property_string(params, props::ROOT_IMAGE + k) {
            let idx = name_to_index.get(s).copied().unwrap_or(k.cast_signed());
            tv.set_node_icon(0, k, idx);
        }
    }
    for k in 0..4u32 {
        if let Some((r, g, b)) = script_props::get_property_color(params, props::ROOT_COLOR + k) {
            tv.set_node_text_color(0, k, gs_native(r, g, b));
        }
    }
    let wcm = services::wcm();
    match script_props::get_property_u32(params, props::ROOT_FONT) {
        Some(font_id) => {
            let f = wcm.as_ref().and_then(|w| w.system_font(font_id.cast_signed()));
            tv.set_node_font(0, f);
            script_props::set_gzwin_font_id(win, font_id, 0);
        }
        None => {
            if let Some(name) = script_props::get_property_string(params, props::ROOT_FONT) {
                script_props::set_gzwin_font_name(win, name, 0);
            }
        }
    }
    if let Some(v) = script_props::get_property_u32(params, props::ROOT_EXPANDED) {
        tv.set_node_expanded(0, v == 1);
    }
    if script_props::get_property_u32(params, props::ROOT_SELECTED) == Some(1) {
        tv.add_selection(0, false);
    }
    tv.set_line_properties(gs_native(0, 0, 0), 1);

    // -- the node list ---------------------------------------------------------
    let mut nodes: Vec<ScriptNode> = Vec::new();
    let mut name_to_font: BTreeMap<String, u32> = BTreeMap::new();
    // -0x168(%rbp), the TVNode's insert-after, is only written when the
    // token is "first", "last" or "sorted" and never initialised: another
    // token keeps the previous node's value (stack garbage for the first
    // node). The port starts from "last".
    let mut insert_after = insert_after::LAST;
    for (id, v) in params {
        if *id != props::NODE {
            continue;
        }
        let Some(VariantValue::String(s)) = v else { continue };
        let mut rest = s.as_bytes().to_vec();
        let name = text(&split_token(&mut rest, b":"));
        let node_text = text(&split_token(&mut rest, b":"));
        let parent = text(&split_token(&mut rest, b":"));
        let after = split_token(&mut rest, b":");
        match after.as_slice() {
            b"first" => insert_after = insert_after::FIRST,
            b"last" => insert_after = insert_after::LAST,
            b"sorted" => insert_after = insert_after::SORT,
            _ => {}
        }
        let mut icons = [0i32; 4];
        for (k, icon) in icons.iter_mut().enumerate() {
            let tok = text(&split_token(&mut rest, b":"));
            *icon = name_to_index.get(&tok).copied().unwrap_or(k.trunc::<i32>());
        }
        let mut colors = [0u32; 4];
        for c in &mut colors {
            let tok = text(&split_token(&mut rest, b":"));
            let ints = script_props::scan_ints(&tok);
            let at = |i: usize| ints.get(i).copied().unwrap_or(0);
            *c = gs_native(at(0).trunc::<u8>(), at(1).trunc::<u8>(), at(2).trunc::<u8>());
        }
        let font_name = text(&split_token(&mut rest, b":"));
        let font_id = wcm.as_ref().map_or(0, |w| w.get_font_mapping_id(&font_name));
        let font = wcm.as_ref().and_then(|w| w.system_font(font_id));
        name_to_font.entry(name.clone()).or_insert(font_id.cast_unsigned());
        let expanded = split_token(&mut rest, b":").as_slice() == b"yes";
        let selected = rest.as_slice() == b"yes";
        nodes.push(ScriptNode { name, text: node_text, parent, insert_after, icons, colors, font, expanded, selected });
    }
    set_map_param(win, params::NODE_NAME_TO_FONT, ScriptMap::NodeNameToFont(name_to_font));

    let mut name_to_id: BTreeMap<String, i32> = BTreeMap::new();
    let mut id_to_name: BTreeMap<i32, String> = BTreeMap::new();
    // list<pair<EngineString, int>>, used from the back.
    let mut stack: Vec<(String, i32)> = vec![(ROOT_NAME.to_string(), 0)];
    while let Some((parent_name, parent_id)) = stack.last().cloned() {
        let Some(i) = nodes.iter().position(|n| n.parent == parent_name) else {
            stack.pop();
            continue;
        };
        let n = nodes[i].clone();
        let id = tv.insert_node(parent_id, n.insert_after, &n.text, 0);
        for k in 0..4u32 {
            tv.set_node_icon(id, k, n.icons[k as usize]);
        }
        tv.set_node_font(id, n.font.clone());
        for k in 0..4u32 {
            tv.set_node_text_color(id, k, n.colors[k as usize]);
        }
        tv.set_node_expanded(id, n.expanded);
        if n.selected {
            tv.add_selection(id, false);
        }
        name_to_id.entry(n.name.clone()).or_insert(id);
        id_to_name.entry(id).or_insert(n.name.clone());
        stack.push((n.name, id));
        nodes.remove(i);
    }
    set_map_param(win, params::NODE_NAME_TO_ID, ScriptMap::NodeNameToId(name_to_id));
    set_map_param(win, params::NODE_ID_TO_NAME, ScriptMap::NodeIdToName(id_to_name));
}
