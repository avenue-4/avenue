//! The game UI helpers: window sets, property access, catalog construction, window alignment and dialogs, plus money formatting.
//! Conventions:
//! - Window sets are `BTreeSet<ByAddress<WinRef>>`, ordered by window address.
//! - `LM()->GetLanguageUtility(0)` is the language manager's utility, which av_win's `value_support` holds. The three slots used here take StringInterface, so the `lu_make_*` helpers convert to the `String` of the av_win trait.
//! - The `void*` context of the property token replacement function is a `*const Rc<dyn ISCPropertyHolder>`.

use av_iface::prelude::ctx;
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::{
    CatalogItemInterface, PersistResourceKey, PropertyHolderInterface, ResExemplarInterface,
    StringDetokenizerInterface, WinCatalogViewInterface,
};
use av_win::controls::value_support::LanguageUtility;
use av_win::mgr::WindowManager;
use av_win::win::{WinInterface, WinRef};
use framework::EngineString;
use framework::libcxx::ByAddress;

use crate::catalog_item::CatalogItem;
use crate::generic_dialog_win_proc::GenericDialogWinProc;
use crate::win_catalog_view::WinCatalogView;

/// WinInterface (0x22ba0121): the IID of every `EnumChildren` here.
pub const IID_IGZWIN: u32 = 0x22ba_0121;
/// WinTextInterface (0x212cdc1f).
pub const IID_IGZWINTEXT: u32 = 0x212c_dc1f;
/// WinBtnInterface (0x8810).
pub const IID_IGZWINBTN: u32 = 0x8810;
/// Flag 0x200000: the window does not receive the cursor (`GetChildWindowForCursorPosEnumProc`).
pub const WIN_FLAG_IGNORE_MOUSE: u32 = 0x20_0000;
/// Flag 0x8000: accepts focus (`ClearAcceptFocusFlagRecursive`).
pub const WIN_FLAG_ACCEPT_FOCUS: u32 = 0x8000;

// ---------------------------------------------------------------------------------------------
// LM()->GetLanguageUtility(0)
// ---------------------------------------------------------------------------------------------

/// The utility of the language manager, which av_win's `value_support` holds. None when there is no manager.
fn language_utility() -> Option<Rc<dyn LanguageUtility>> {
    av_win::controls::value_support::language_utility()
}

/// Money-string conversion into a StringInterface, via the language utility.
fn lu_make_money_string(
    lu: &dyn LanguageUtility,
    value: i64,
    out: &mut EngineString,
    symbol: Option<&EngineString>,
) -> bool {
    let mut s = String::new();
    let r = lu.make_money_string(value, &mut s, symbol.map(av_iface::EngineString::to_char));
    *out = EngineString::from_str(&s);
    r
}

/// Formatted money-string conversion into a StringInterface, via the language utility.
fn lu_make_formatted_money_string(
    lu: &dyn LanguageUtility,
    value: f64,
    out: &mut EngineString,
    fmt: &EngineString,
    symbol: Option<&EngineString>,
) -> bool {
    let mut s = String::new();
    let r = lu.make_formatted_money_string(value, &mut s, fmt.to_char(), symbol.map(av_iface::EngineString::to_char));
    *out = EngineString::from_str(&s);
    r
}

/// Number-string conversion into a StringInterface, via the language utility.
fn lu_make_number_string(lu: &dyn LanguageUtility, value: i64, out: &mut EngineString) -> bool {
    let mut s = String::new();
    let r = lu.make_number_string(value, &mut s);
    *out = EngineString::from_str(&s);
    r
}

/// The money symbol: `EngineString("\302\247")` ("§").
fn money_symbol() -> EngineString {
    EngineString::from_str("\u{a7}")
}

/// Formats `value` into `out` with `fmt` and the "§" money symbol, through the language utility. Unlike the helpers, there is no null check on the utility.
pub fn make_formatted_money_string(value: f64, out: &mut EngineString, fmt: &EngineString) {
    let symbol = money_symbol();
    let lu = language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
    lu_make_formatted_money_string(&*lu, value, out, fmt, Some(&symbol));
}

/// Formats an integer amount into `out` with the "§" symbol, through the same money-string path as `lu_make_money_string`.
fn format_money_string(value: i64, out: &mut EngineString) {
    let symbol = money_symbol();
    let lu = language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
    lu_make_money_string(&*lu, value, out, Some(&symbol));
}

// ---------------------------------------------------------------------------------------------
// Propriedades
// ---------------------------------------------------------------------------------------------

use framework::x86::cvttsd2si as cvtt_i32;

/// Reads a float property. Only Float32 (10) and Float64 (11) types are accepted. For arrays (bit 15 set), element 0 is read if `GetCount` is non-zero. Float64 is narrowed to f32 with `as f32`, which rounds the same way.
pub fn get_float_property(holder: &dyn PropertyHolderInterface, id: u32) -> Option<f32> {
    let prop = holder.get_property(id)?;
    let v = prop.get_property_value_mut();
    let t = (v.get_type() & 0x7fff) as u16;
    let f = if t != 11 {
        if t != 10 {
            return None;
        }
        if (v.get_type().trunc::<i16>()) < 0 {
            if v.get_count() == 0 {
                return None;
            }
            // Reads element 0 directly.
            return Some(v.float32_values().first().copied().unwrap_or_default());
        }
        v.as_float32_2()
    } else if (v.get_type().trunc::<i16>()) < 0 {
        if v.get_count() == 0 {
            return None;
        }
        v.float64_values().first().copied().unwrap_or_default().to_f32_lossy()
    } else {
        v.as_float64_2().to_f32_lossy()
    };
    Some(f)
}

/// Reads a property as i32. Scalars use `GetValSint32`. For arrays, element 0 is read by the type's ref accessor without checking the count. 64-bit values keep the low 32 bits; floats truncate toward zero.
pub fn get_property_as_sint32(holder: &dyn PropertyHolderInterface, id: u32) -> Option<i32> {
    let prop = holder.get_property(id)?;
    let v = prop.get_property_value_mut();
    if (v.get_type().trunc::<i16>()) >= 0 {
        let mut out = 0i32;
        return (v.get_val_sint32(&mut out) & 0xff != 0).then_some(out);
    }
    // The original looks the property up again and calls GetType twice (the first discarded).
    let prop = holder.get_property(id)?;
    let v = prop.get_property_value_mut();
    let _ = v.get_type();
    let t = v.get_type();
    // A short array reads as 0.
    fn first<T: Default + Copy>(v: &[T]) -> T {
        v.first().copied().unwrap_or_default()
    }
    let r = {
        match ((t & 0x7fff) as u16).wrapping_sub(1) {
            0 => i32::from(first(&v.bool_values())),
            1 => i32::from(first(&v.uint8_values())),
            2 => i32::from(first(&v.sint8_values())),
            3 => i32::from(first(&v.uint16_values())),
            4 => i32::from(first(&v.sint16_values())),
            5 => first(&v.uint32_values()).cast_signed(),
            6 => first(&v.sint32_values()),
            7 => first(&v.uint64_values()).trunc::<i32>(),
            8 => first(&v.sint64_values()).trunc::<i32>(),
            9 => cvtt_i32(f64::from(first(&v.float32_values()))),
            10 => cvtt_i32(first(&v.float64_values())),
            // The low 32 bits of the first pointer-sized element.
            16 => first(&v.uint_ptr_values()).trunc::<i32>(),
            _ => return None,
        }
    };
    Some(r)
}

/// Parses a hex u32: skips leading spaces, accepts an optional "0x" prefix, then up to 8 hex digits.
fn atou32_hex(s: &[u8]) -> u32 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut p = 0;
    while matches!(at(p), b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        p += 1;
    }
    if at(p) == b'0' && (at(p + 1) | 0x20) == b'x' {
        p += 2;
    }
    let mut v = 0u32;
    for k in 0..8 {
        let Some(d) = (at(p + k) as char).to_digit(16) else { break };
        v = (v << 4) | d;
    }
    v
}

/// Formats `d` as `%.2f`; infinite and NaN values print in lowercase.
fn sprintf_2f(d: f64) -> String {
    if d.is_nan() {
        if d.is_sign_negative() { "-nan".into() } else { "nan".into() }
    } else if d.is_infinite() {
        if d < 0.0 { "-inf".into() } else { "inf".into() }
    } else {
        format!("{d:.2}")
    }
}

/// Replaces a 10-byte token "X:hhhhhhhh" with a property value from the holder in `ctx`. `m`/`M` formats as money, `d`/`D` as a number.
/// Floats print as "%.2f" (money goes through the formatted money string). Integers use the money or number string routine.
pub fn property_token_replacement_function(token: &EngineString, out: &mut EngineString, ctx: *mut c_void) -> bool {
    // LM()->GetLanguageUtility(0) comes before everything (v5).
    let lu = language_utility();
    if token.strlen() != 10 {
        return false;
    }
    let s = token.as_str().as_bytes();
    if s[1] != b':' {
        return false;
    }
    // SAFETY: whoever registers passes a `*const Rc<dyn ISCPropertyHolder>` alive during the Detokenize.
    let holder: &dyn PropertyHolderInterface = unsafe { &**(ctx as *const Rc<dyn PropertyHolderInterface>) };
    match s[0] {
        b'M' | b'm' => {
            let id = atou32_hex(&s[2..]);
            let Some(f) = get_float_property(holder, id) else {
                let Some(i) = get_property_as_sint32(holder, id) else {
                    return false;
                };
                format_money_string(i64::from(i), out);
                return true;
            };
            let fmt = EngineString::from_str("%.2f");
            make_formatted_money_string(f64::from(f), out, &fmt);
        }
        b'D' | b'd' => {
            let id = atou32_hex(&s[2..]);
            if let Some(f) = get_float_property(holder, id) {
                let tmp = EngineString::from_str(&sprintf_2f(f64::from(f)));
                out.copy_from(&tmp);
            } else {
                let Some(i) = get_property_as_sint32(holder, id) else {
                    return false;
                };
                let mut tmp = EngineString::new();
                lu_make_number_string(&*lu.expect("RZ::LM()->GetLanguageUtility(0)"), i64::from(i), &mut tmp);
                out.copy_from(&tmp);
            }
        }
        _ => return false,
    }
    true
}

/// The `void*` that the detokenizer forwards to [`property_token_replacement_function`].
fn holder_ctx(h: &Rc<dyn PropertyHolderInterface>) -> *mut c_void {
    std::ptr::from_ref::<Rc<dyn PropertyHolderInterface>>(h) as *mut c_void
}

/// Reads a property's string value into `out`. Returns true if the property exists.
fn get_property_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) -> bool {
    match h.get_property(id) {
        Some(p) => {
            p.get_property_value().get_val_string(out);
            true
        }
        None => false,
    }
}

use av_iface::get_property_value as get_property_u32;
use framework::cast::*;

// ---------------------------------------------------------------------------------------------
// Catalog
// ---------------------------------------------------------------------------------------------

/// The icon instance an item whose own icon is missing gets: the `missing_menu_icon` rule's (a mod's choice
/// through the rule values), else `None` (the original).
fn missing_icon_fallback() -> Option<u32> {
    framework::extension::rules::with_current(|r| r.missing_menu_icon)
}

/// With the `missing_menu_icon` rule set, an icon instance missing from the resources is replaced by its fallback
/// icon ([`missing_icon_fallback`]). Without it the item has no icon and the catalog view, which only advances a row for
/// items with an icon, draws every following icon one row above its own item. With no fallback the instance is
/// returned unchanged.
fn fallback_icon_instance(instance: u32, exists: impl Fn(&PersistResourceKey) -> bool) -> u32 {
    let Some(fallback) = missing_icon_fallback() else { return instance };
    let key = PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x6a38_6d26, instance_id: instance };
    if exists(&key) { instance } else { fallback }
}

/// Builds a catalog item from an exemplar. Name: exemplar string 0x8a416a99, else properties 0x899afbad or 0x20; null if none. Description: 0xca416ab5 or 0x8a2602a9. Icon: 0x8a2602b8 (default 0x144161ec; type 0x856ddbac, group 0x6a386d26). ID: 0x8a2602bb (default -1, the exemplar's instance). Cost 0, enabled.
pub fn create_catalog_item_from_exemplar(
    exemplar: &dyn ResExemplarInterface,
    win: &WinRef,
    item_type: u32,
    detok: &Rc<dyn StringDetokenizerInterface>,
) -> Option<Rc<CatalogItem>> {
    let holder = exemplar.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
    let mut name = EngineString::new();
    detok.add_unknown_token_replacement_method(property_token_replacement_function, holder_ctx(&holder), true);
    let found =
        ::av_lib::sl_string::load_exemplar_string_from_holder(&mut name, Some(&holder), 0x8a41_6a99, Some(detok))
            || get_property_string(&*holder, 0x899a_fbad, &mut name)
            || get_property_string(&*holder, 0x20, &mut name);
    if !found {
        return None;
    }
    let mut desc = EngineString::new();
    let mut icon_instance: u32 = 0x1441_61ec;
    let mut item_id: u32 = u32::MAX;
    if !::av_lib::sl_string::load_exemplar_string_from_holder(&mut desc, Some(&holder), 0xca41_6ab5, Some(detok)) {
        get_property_string(&*holder, 0x8a26_02a9, &mut desc);
    }
    get_property_u32(&*holder, 0x8a26_02b8, &mut icon_instance);
    get_property_u32(&*holder, 0x8a26_02bb, &mut item_id);
    detok.add_unknown_token_replacement_method(property_token_replacement_function, holder_ctx(&holder), false);
    let icon_instance = fallback_icon_instance(icon_instance, |k| {
        av_res::exemplar_cache::sp_rm_slots().is_none_or(|rm| rm.test_for_key(k))
    });
    let icon_key = PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x6a38_6d26, instance_id: icon_instance };
    let buffer = ::av_lib::sl_buffer::SLBuffer::from_key(&icon_key, 1, false);
    let icon = buffer.buffer.clone();
    let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    exemplar.get_key(&mut key);
    let item = CatalogItem::new();
    item.item_type.set(item_type.cast_signed());
    item.item_id.set(if item_id == u32::MAX { key.instance_id.cast_signed() } else { item_id.cast_signed() });
    item.name.borrow_mut().copy_from(&name);
    item.description.borrow_mut().copy_from(&desc);
    if let Some(icon) = icon {
        // Sets transparency (`set_transparency`) with the window's color (255, 0, 255) from
        // `make_fill_color`.
        icon.set_transparency(win.make_fill_color(255, 0, 255));
        let same = item.icon.borrow().as_ref().is_some_and(|o| Rc::ptr_eq(o, &icon));
        if !same {
            let old = item.icon.replace(Some(icon));
            drop(old);
        }
    }
    item.cost.set(0);
    item.set_enabled(true);
    drop(buffer);
    Some(item)
}

/// Collects catalog items from the exemplars of type 0x6534284a in group `group`, in resource list order. Only those whose 0x8a2602ba equals `kind` are included. If `required` is non-zero, they must also have the `required` property.
/// Items are keyed by 0x8a2602b9 (default 1000). Items with equal keys keep insertion order.
pub fn create_catalog_item_list(
    out: &mut Vec<(i32, Rc<CatalogItem>)>,
    view: &dyn WinCatalogViewInterface,
    group: u32,
    item_type: u32,
    kind: u32,
    required: u32,
) {
    let detok: Rc<dyn StringDetokenizerInterface> = new_string_detokenizer_default();
    if let Some(rm) = av_res::exemplar_cache::sp_rm_slots() {
        let keys = catalog_keys(resource_key_list_by_type_and_group(&*rm, 0x6534_284a, group));
        for key in keys {
            // GetResource(key, cISCResExemplar 0xa52160f5)
            let Some(ex) = av_api::sl::get_resource::<dyn ResExemplarInterface>(&key) else { continue };
            let holder = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
            let mut k = 0u32;
            get_property_u32(&*holder, 0x8a26_02ba, &mut k);
            if k != kind {
                continue;
            }
            if required != 0 && !holder.has_property(required) {
                continue;
            }
            let win = view.as_igz_win().expect("cISC4WinCatalogView::AsIGZWin");
            if let Some(item) = create_catalog_item_from_exemplar(&*ex, &win, item_type, &detok) {
                let mut order: u32 = 1000;
                get_property_u32(&*holder, 0x8a26_02b9, &mut order);
                let order = order.cast_signed();
                let at = out.partition_point(|(o, _)| *o <= order);
                out.insert(at, (order, item));
            }
        }
    }
    // Drops the `Rc` at the end (the detokenizer's count has no side effect).
    drop(detok);
}

/// This exists only in Avenue: an edit of the keys the catalog item list walks, which the host installs for the
/// mods that edit the build menus (`BuildMenuItems`). It edits the keys as the resource manager lists them ([`catalog_keys`]).
pub type CatalogKeysEdit = fn(&mut Vec<PersistResourceKey>);

/// The installed catalog keys edit; none (the original) until the host installs one.
static CATALOG_KEYS_EDIT: std::sync::RwLock<Option<CatalogKeysEdit>> = std::sync::RwLock::new(None);

/// This exists only in Avenue: installs the catalog keys edit, or removes it with `None`.
pub fn set_catalog_keys_edit(edit: Option<CatalogKeysEdit>) {
    *CATALOG_KEYS_EDIT.write().unwrap_or_else(std::sync::PoisonError::into_inner) = edit;
}

/// Only the first key of each instance id, in order (the keys of one catalog share their type and group): one item
/// per exemplar, however many segments hold it.
#[must_use]
pub fn first_key_per_instance(keys: Vec<PersistResourceKey>) -> Vec<PersistResourceKey> {
    let mut seen = BTreeSet::new();
    keys.into_iter().filter(|key| seen.insert(key.instance_id)).collect()
}

/// The keys the catalog item list walks. The resource manager lists a key once for each segment that holds it, so a
/// plugin loaded twice gives two equal items. Every key is kept. An installed
/// [`CatalogKeysEdit`] then edits the keys.
fn catalog_keys(keys: Vec<PersistResourceKey>) -> Vec<PersistResourceKey> {
    let mut keys = keys;
    let edit = *CATALOG_KEYS_EDIT.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(edit) = edit {
        edit(&mut keys);
    }
    keys
}

/// Creates a default string detokenizer with empty strings and takes a reference, as the start of the catalog item list does.
fn new_string_detokenizer_default() -> Rc<dyn StringDetokenizerInterface> {
    // the AddRef is the returned `Rc`
    ::av_lib::string_detokenizer::StringDetokenizerDefault::new().into_rc()
}

/// Lists resource keys matching the type and group filter. If the lookup fails, the list is empty and the loop does not run.
fn resource_key_list_by_type_and_group(
    rm: &dyn av_res::exemplar_cache::PersistResourceManagerSlots,
    type_id: u32,
    group: u32,
) -> Vec<PersistResourceKey> {
    let filter = crate::persist_resource_key_filter_by_type_and_group::PersistResourceKeyFilterByTypeAndGroup::new(
        type_id, group,
    );
    let f: &dyn Fn(&PersistResourceKey) -> bool = &|k| filter.is_key_included(k);
    rm.get_available_resource_list(Some(f)).unwrap_or_default()
}

/// Creates a catalog view and adds the items in multimap order, releasing the reference held on each item after it is added.
pub fn create_catalog_view(group: u32, item_type: u32, kind: u32, required: u32) -> Rc<WinCatalogView> {
    let view = WinCatalogView::new();
    let mut items = Vec::new();
    create_catalog_item_list(&mut items, &*view, group, item_type, kind, required);
    for (_, item) in items {
        let it: Rc<dyn CatalogItemInterface> = item;
        view.add_item(Some(&it));
    }
    view
}

// ---------------------------------------------------------------------------------------------
// Paleta
// ---------------------------------------------------------------------------------------------

/// Fills a palette by interpolating a ramp of (index, colour) pairs; `ramp_len` counts words. Before the first index, the first colour; after the last, `ramp[ramp_len - 1]`; between, 8.8 fixed-point interpolation of R/B and G with rounding by 0x800080.
/// Arithmetic is u32, so intermediate values may overflow.
pub fn interpolate_ramp_to_palette(out: &mut [u32], n: i32, ramp: &[u32], ramp_len: i32) {
    let mut pos: i32 = 0;
    while pos < n {
        if pos.cast_unsigned() >= ramp[0] {
            break;
        }
        out[pos.wrap::<usize>()] = ramp[1];
        pos += 1;
    }
    let limit = ramp_len - 2;
    let mut j: i32 = 0;
    'outer: while pos < n {
        if j >= limit {
            break;
        }
        loop {
            let k = j.wrap::<usize>();
            if ramp[k + 2] > pos.cast_unsigned() {
                let hi = ramp[k + 3];
                let lo = ramp[k + 1];
                let i_lo = ramp[k];
                let t = ((pos.cast_unsigned()).wrapping_sub(i_lo) << 8) / ramp[k + 2].wrapping_sub(i_lo);
                let rb_hi = hi & 0x00ff_00ff;
                let rb_lo = lo & 0x00ff_00ff;
                let g_lo = lo & 0xff00_ff00;
                let rb = ((rb_hi.wrapping_sub(rb_lo).wrapping_mul(t).wrapping_add(0x0080_0080) >> 8)
                    .wrapping_add(rb_lo))
                    & 0x00ff_00ff;
                let g = ((hi >> 8 & 0x00ff_00ff).wrapping_sub(g_lo >> 8))
                    .wrapping_mul(t)
                    .wrapping_add(g_lo)
                    .wrapping_add(0x0080_0080)
                    & 0xff00_ff00;
                out[pos.wrap::<usize>()] = rb | g;
                pos += 1;
                continue 'outer;
            }
            j += 2;
            if j >= limit {
                break 'outer;
            }
        }
    }
    while pos < n {
        out[pos.wrap::<usize>()] = ramp[(ramp_len - 1).wrap::<usize>()];
        pos += 1;
    }
}

// ---------------------------------------------------------------------------------------------
// Janelas
// ---------------------------------------------------------------------------------------------

/// The `S2_207` of `GetChildWindowForCursorPosRecursive`: x, y and the window found.
pub struct CursorPosCtx {
    pub x: i32,
    pub y: i32,
    pub found: Option<WinRef>,
}

/// Enumeration callback; always returns true. The first visible child without flag 0x200000 that contains the point is kept in ctx. The recursive `EnumChildren` that follows finds nothing, since ctx already holds a window, so it is kept as is. Descent is done by the loop in `get_child_window_for_cursor_pos_recursive`.
pub fn get_child_window_for_cursor_pos_enum_proc(child: &WinRef, ctx: &mut CursorPosCtx) -> bool {
    if ctx.found.is_some() {
        return true;
    }
    if !child.is_visible() {
        return true;
    }
    if child.get_flag(WIN_FLAG_IGNORE_MOUSE) {
        return true;
    }
    if !child.is_point_in_window_screen_coordinates(ctx.x, ctx.y) {
        return true;
    }
    ctx.found = Some(child.clone());
    child.enum_children(IID_IGZWIN, &mut |_, _, c| get_child_window_for_cursor_pos_enum_proc(c, ctx));
    true
}

/// Descends through child windows under the cursor to the deepest one. Returns None if not even the first child matches.
pub fn get_child_window_for_cursor_pos_recursive(win: &WinRef, x: i32, y: i32) -> Option<WinRef> {
    let mut cur = win.clone();
    let mut last = None;
    loop {
        let mut ctx = CursorPosCtx { x, y, found: None };
        cur.enum_children(IID_IGZWIN, &mut |_, _, c| get_child_window_for_cursor_pos_enum_proc(c, &mut ctx));
        match ctx.found {
            None => return last,
            Some(w) => {
                last = Some(w.clone());
                cur = w;
            }
        }
    }
}

/// The original's `std::set<WinInterface*>`.
pub type WinSet = BTreeSet<ByAddress<WinRef>>;

/// Moves window `w` so that the screen origin of `align` (a child of `w`) matches that of `target`. Converts (0, 0) to screen coordinates for both, `target` first, and offsets `w` by the difference. Always true.
pub fn align_window_to_windows(w: &dyn WinInterface, align: &dyn WinInterface, target: &dyn WinInterface) -> bool {
    let (mut tx, mut ty) = (0i32, 0i32);
    target.window_to_screen_coordinates(&mut tx, &mut ty);
    let (mut ax, mut ay) = (0i32, 0i32);
    align.window_to_screen_coordinates(&mut ax, &mut ay);
    w.win_offset(tx.wrapping_sub(ax), ty.wrapping_sub(ay));
    true
}

/// `memchr(s, c, 4)` in one of the tables "tmb"/"lcr" (with the NUL): the index found.
fn memchr4(table: [u8; 4], c: u8) -> Option<i32> {
    table.iter().position(|&x| x == c).map(framework::cast::IntCast::trunc::<i32>)
}

/// Aligns window `id` (a descendant of `parent`, or the main window if null) against `align_id`. `align_id` is looked up before `id` is checked, so a missing `id` panics via `expect`.
/// With `mode` 0 the caption of the align window decides. "-" optionally followed by top/middle/bottom and left/centre/right letters aligns its absolute area to the matching edge or centre of the main window (halved with signed division) and moves `id` by the offset, returning true. "-" with an unrecognised letter only returns true.
/// Any other caption is parsed as a hex target ID (0 means false). With a target, it is looked up under `parent` using `mode` and the three windows are aligned; false if it does not exist.
pub fn align_window_to_window(id: u32, align_id: u32, mode: u32, parent: Option<&WinRef>) -> bool {
    let wm = || av_win::services::wm().expect("RZ::WM()");
    let parent: WinRef = match parent {
        Some(p) => p.clone(),
        None => wm().get_main_window().expect("cIGZWinMgr::GetMainWindow"),
    };
    let w = parent.get_child_window_from_id_recursive(id);
    let a = w
        .as_ref()
        .expect("AlignWindowToWindow: null window (the original reads the vptr)")
        .get_child_window_from_id_recursive(align_id);
    let (Some(w), Some(a)) = (w, a) else { return false };
    let mut mode = mode;
    if mode == 0 {
        let cap = a.get_caption();
        let c = cap.as_bytes();
        if c.len() >= 3 && c[0] == b'-' {
            let v = memchr4(*b"tmb\0", c[1]);
            let h = memchr4(*b"lcr\0", c[2]);
            let (Some(v), Some(h)) = (v, h) else { return true };
            let main = wm().get_main_window().expect("cIGZWinMgr::GetMainWindow");
            let m = main.get_area_absolute();
            let mw = m.right.wrapping_sub(m.left);
            let mh = m.bottom.wrapping_sub(m.top);
            let r = a.get_area_absolute();
            let x = mw.wrapping_add(r.left).wrapping_sub(r.right).wrapping_mul(h) / 2;
            let y = mh.wrapping_add(r.top).wrapping_sub(r.bottom).wrapping_mul(v) / 2;
            w.win_offset(x.wrapping_sub(r.left), y.wrapping_sub(r.top));
            return true;
        }
        mode = atou32_hex(c);
        if mode == 0 {
            return false;
        }
    }
    let Some(target) = parent.get_child_window_from_id_recursive(mode) else { return false };
    align_window_to_windows(&*w, &*a, &*target)
}

/// Aligns each window in the set, in address order, to `win` using the window's own ID, align ID 0xaaaa and mode 0. Always true.
pub fn align_window_set_to_window(set: &WinSet, win: Option<&WinRef>) -> bool {
    for w in set {
        let id = w.0.get_id();
        align_window_to_window(id, 0xaaaa, 0, win);
    }
    true
}

/// Enumeration callback that inserts the child into the set if not already present. Always true.
pub fn get_window_children_set_enum(child: &WinRef, set: &mut WinSet) -> bool {
    set.insert(ByAddress(child.clone()));
    true
}

/// Clears the set, fills it with the window's children, and returns the set's size.
pub fn get_window_children_set(win: &WinRef, set: &mut WinSet) -> u32 {
    set.clear();
    win.enum_children(IID_IGZWIN, &mut |_, _, c| get_window_children_set_enum(c, set));
    set.len().trunc::<u32>()
}

/// Sets `out` to the window's children minus `exclude`, and returns its size.
pub fn get_window_children_not_in_set(win: &WinRef, exclude: &WinSet, out: &mut WinSet) -> u32 {
    let mut children = WinSet::new();
    win.enum_children(IID_IGZWIN, &mut |_, _, c| get_window_children_set_enum(c, &mut children));
    *out = children.into_iter().filter(|w| !exclude.contains(w)).collect();
    out.len().trunc::<u32>()
}

/// Enumeration callback: clears flag 0x8000 and recurses into the child. Returns false so the caller's enumeration decides whether to continue.
pub fn set_no_focus_flag_callback(child: &WinRef) -> bool {
    child.set_flag(WIN_FLAG_ACCEPT_FOCUS, false);
    child.enum_children(IID_IGZWIN, &mut |_, _, c| set_no_focus_flag_callback(c));
    false
}

pub fn clear_accept_focus_flag_recursive(win: &WinRef) -> bool {
    win.set_flag(WIN_FLAG_ACCEPT_FOCUS, false);
    win.enum_children(IID_IGZWIN, &mut |_, _, c| set_no_focus_flag_callback(c))
}

// ---------------------------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------------------------

/// What the generic dialogs look up: `Utility` (popups, pause, window script) and the
/// WinMgrInterface (`WM()` and the service 0xa417445e/0x5a4: the same object).
pub struct DialogServices<'a> {
    pub util: ::av_lib::utility::UtilityServices<'a>,
    pub wm: &'a WindowManager,
}

/// Common body of `GenericNotificationDialog` / `GenericConfirmationDialog`: creates the window
/// (group 0x96a006b0), centers (x/2, y/3), sets the GenericDialogWinProc, the legends and runs the
/// `DoModalWin` between Restore/SaveWindowLocation. None if the script did not create the window.
fn generic_dialog(
    svc: &DialogServices,
    instance: u32,
    win_id: u32,
    texts: &[(u32, &EngineString)],
    buttons: &[(u32, Option<&EngineString>)],
) -> Option<u32> {
    let wm = svc.wm;
    let key = PersistResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: instance };
    if av_win::question::hosted() {
        return hosted_generic_dialog(svc, &key, win_id, texts, buttons);
    }
    let parent = wm.get_main_window();
    let focus = wm.get_focus();
    let dlg = ::av_lib::utility::create_window_from_script_key(&key, parent.as_ref(), win_id, &svc.util)?;
    let pause = ::av_lib::utility::AutoGamePause::new(false, false, true, true, svc.util);
    dlg.pull_to_front();
    let p = parent.as_ref().expect("cIGZWinMgr::GetMainWindow");
    let x = p.get_w().wrapping_sub(dlg.get_w()) / 2;
    let y = p.get_h().wrapping_sub(dlg.get_h()) / 3;
    dlg.win_move_to(x, y);
    let win_gen = av_win::controls::r#gen::as_win_gen(&*dlg);
    let proc = win_gen.clone().map(|g| {
        let proc = Rc::new(GenericDialogWinProc::new());
        proc.add_ref();
        g.set_win_proc(Some(proc.clone()));
        proc
    });
    for &(id, text) in texts {
        if let Some(t) = dlg.get_child_as_recursive(id, IID_IGZWINTEXT) {
            t.set_caption(text.as_str());
        }
    }
    for &(id, text) in buttons {
        if let Some(text) = text
            && let Some(b) = dlg.get_child_as_recursive(id, IID_IGZWINBTN)
        {
            b.set_caption(text.as_str());
        }
    }
    let saver = ctx().win_location_saver();
    saver.restore_window_location(Some(&dlg), true);
    let result = wm.do_modal_win(&dlg);
    saver.save_window_location(Some(&dlg));
    // The original calls SetWinProc(0) without testing the WinGenInterface.
    win_gen.expect("cIGZWinGen of the dialog").set_win_proc(None);
    if let Some(proc) = proc {
        proc.release();
    }
    wm.destroy_window(&dlg);
    if wm.is_window_valid(focus.as_ref()) {
        wm.set_focus(focus.as_ref());
    }
    drop(dlg);
    drop(pause);
    Some(result)
}

/// The generic dialog while a front end hosts the game's questions: no window is created. The script's layout,
/// with the caller's texts and button captions, is asked as a question; it answers with the id of the button
/// pressed, or on Escape with the code the dialog's Escape gives. The game stays paused and the focus is kept, as
/// around the dialog. None if the script has no such window.
fn hosted_generic_dialog(
    svc: &DialogServices,
    key: &PersistResourceKey,
    win_id: u32,
    texts: &[(u32, &EngineString)],
    buttons: &[(u32, Option<&EngineString>)],
) -> Option<u32> {
    let mut layout = svc.util.ui_script?.describe_window_from_script(key, win_id)?;
    for &(id, text) in texts {
        layout.set_caption(id, text.as_str());
    }
    for &(id, text) in buttons {
        if let Some(text) = text {
            layout.set_caption(id, text.as_str());
        }
    }
    let wm = svc.wm;
    let focus = wm.get_focus();
    let pause = ::av_lib::utility::AutoGamePause::new(false, false, true, true, svc.util);
    let reply = wm.ask(av_win::question::Question::from_layout(&layout));
    if wm.is_window_valid(focus.as_ref()) {
        wm.set_focus(focus.as_ref());
    }
    drop(pause);
    Some(reply.code)
}

/// Shows a scripted modal dialog. Returns 0 when there are no popups.
/// Otherwise creates the window (group 0x96a006b0, instance `instance`, ID `id`) from the script. The window is obtained by querying interface 0x22ba0121, which is the window itself. It runs through the same body as `generic_notification_dialog`, without captions.
/// Returns the modal result, or 0 if the script did not create the window.
pub fn do_scripted_modal_dialog(svc: &DialogServices, instance: u32, id: u32) -> u32 {
    if !::av_lib::utility::get_popup_modal_dialogs_enabled(&svc.util) {
        return 0;
    }
    generic_dialog(svc, instance, id, &[], &[]).unwrap_or(0)
}

/// Shows a notification dialog using window 0xca8cbf0f (ID 0xaa8def97) with title 0xca8cc4b6 and text 0x4a8cc4a9. Always returns false.
pub fn generic_notification_dialog(svc: &DialogServices, title: &EngineString, text: &EngineString) -> bool {
    if !::av_lib::utility::get_popup_modal_dialogs_enabled(&svc.util) {
        return false;
    }
    generic_dialog(svc, 0xca8c_bf0f, 0xaa8d_ef97, &[(0xca8c_c4b6, title), (0x4a8c_c4a9, text)], &[]);
    false
}

/// Shows a confirmation dialog using window 0xea8cc3c6 (ID 0x8a8dfcf5), title 0x8a91e4fd, text 0x6a8cc495, and buttons 0x8a8dfd4e (yes) and 0x8a8dfd4a (no). Returns true if the modal closed with yes.
pub fn generic_confirmation_dialog(
    svc: &DialogServices,
    title: &EngineString,
    text: &EngineString,
    yes: Option<&EngineString>,
    no: Option<&EngineString>,
) -> bool {
    if !::av_lib::utility::get_popup_modal_dialogs_enabled(&svc.util) {
        return false;
    }
    let r = generic_dialog(
        svc,
        0xea8c_c3c6,
        0x8a8d_fcf5,
        &[(0x8a91_e4fd, title), (0x6a8c_c495, text)],
        &[(0x8a8d_fd4e, yes), (0x8a8d_fd4a, no)],
    );
    r == Some(0x8a8d_fd4e)
}
