//! The value editor for a resource key table. It implements the `WinInterface`, `ISCValueEditView` and `ISCValueEditResKeyTableView` interfaces over one object, with the window state in the field `base`. A list grid (ID `0x3a0f0f21`) shows the keys. The buttons add (through the catalog picker), edit, delete and save the table into the variant. The table's reference count is handled by `Rc`, and the variant is created through `property_view::new_variant`.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::com;
use av_win::controls::flat_rect::as_flat_rect;
use av_win::controls::grid::{self, WinGridInterface};
use av_win::flags::INITIALIZED;
use av_win::ids;
use av_win::message::Message;
use av_win::services;
use av_win::win::{WinInterface, WinRef, Window, base};
use framework::math::Rect;
use framework::string::EngineString;

use crate::property_view::{PropertyView, new_variant};
use crate::res_cat_base_view::ResCatBaseView;
use crate::res_catalog_picker_view::ResCatalogPickerView;
use crate::res_key_table::ResKeyTable;
use ::av_lib::property::Property;
use framework::cast::*;

/// Registers the class with the COM director under its class id, so instances can be created by that id through `create()`.
pub const CLSID_SC_RES_KEY_TABLE_ENTRY_VIEW: u32 = 0xa7847d6a;
/// Querying for the `ISCValueEditView` interface id returns this object.
pub const IID_ISC_VALUE_EDIT_VIEW: u32 = 0x06c5ff7b;
/// Querying for the `ISCValueEditResKeyTableView` interface id returns the secondary interface pointer.
pub const IID_ISC_VALUE_EDIT_RES_KEY_TABLE_VIEW: u32 = 0x0787ecc4;
/// Each instance is 0x1b0 bytes.
pub const SIZEOF_SC_RES_KEY_TABLE_ENTRY_VIEW: usize = 0x1b0;
/// Command code sent when a button is pressed.
pub const CMD_BUTTON: u32 = 0x2872_59f6;
/// Control id of the add button, handled by `do_button_press` and created in `init_impl`.
pub const ID_ADD_KEY: u32 = 0xda0a_dba8;
pub const ID_DELETE_KEY: u32 = 0xda0a_dba9;
pub const ID_SAVE_TABLE: u32 = 0xda0a_dbaa;
pub const ID_EDIT_KEY: u32 = 0xda0a_dbad;
/// The key grid (974065441).
pub const ID_KEY_GRID: u32 = 0x3a0f_0f21;
/// The group of the button images (585025837).
const BUTTON_GROUP: u32 = 585025837;
/// `WCM()->SystemFont(-929678244)` do título.
const FONT_TITLE: i32 = -929678244;
/// CLSID 1731420805 / IID 657679010 do COM()->CreateInstance do ctor: cSCResKeyTable.
pub const CLSID_RES_KEY_TABLE: u32 = 0x6733_6285;

/// A PersistResourceKey zerada.
fn key_zero() -> PersistResourceKey {
    PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
}

/// O contexto que updateView/Init passam a `EnumEntries`: {this, grade,
/// keyPropDefId}.
struct EnumCtx<'a> {
    grid: &'a dyn WinGridInterface,
    key_prop_def_id: u32,
}

/// cSCResKeyTableEntryView.
pub struct ResKeyTableEntryView {
    me: Weak<ResKeyTableEntryView>,
    /// Vista da categoria (a janela dentro dela; as cores dela).
    pub base: ResCatBaseView,
    /// O tipo de recurso.
    pub resource_type: Cell<u32>,
    /// The id of the key's property definition.
    pub key_prop_def_id: Cell<u32>,
    /// Tipo, grupo e instância da chave.
    pub default_key: Cell<PersistResourceKey>,
    /// A tabela de chaves, como um `ISCResKeyTable` opcional e compartilhado.
    pub table: RefCell<Option<Rc<dyn ResKeyTableInterface>>>,
    /// Variante: a tabela salva como u32 (grupo, tipo, instância) por chave.
    pub value: Rc<dyn VariantInterface>,
    /// Only the constructor writes this (0): without it, Init creates the buttons and the grid
    /// accepts selection.
    pub initialized: Cell<bool>,
    /// changed (turns on the Save Table button)
    pub dirty: Cell<bool>,
}

impl ResKeyTableEntryView {
    /// Builds the view with its base window initialised and the resource type, default key, table and trailing field zeroed. Creates an empty variant to hold the value and obtains a new key table. The table is created with `SCResKeyTable::create()`.
    pub fn new() -> Rc<ResKeyTableEntryView> {
        let table: Rc<dyn ResKeyTableInterface> = ResKeyTable::create();
        Self::with_parts(Some(table), new_variant())
    }

    /// The same constructor with the given table and VariantValue (test seam).
    pub fn with_parts(
        table: Option<Rc<dyn ResKeyTableInterface>>,
        value: Rc<dyn VariantInterface>,
    ) -> Rc<ResKeyTableEntryView> {
        let rc = Rc::new_cyclic(|me| ResKeyTableEntryView {
            me: me.clone(),
            base: ResCatBaseView::new_data(),
            resource_type: Cell::new(0),
            key_prop_def_id: Cell::new(0),
            default_key: Cell::new(key_zero()),
            table: RefCell::new(table),
            value,
            initialized: Cell::new(false),
            dirty: Cell::new(false),
        });
        let dynrc: WinRef = rc.clone();
        Window::attach(&dynrc);
        rc
    }

    /// Allocates a new view (432 bytes) and runs the constructor.
    pub fn create() -> Rc<ResKeyTableEntryView> {
        Self::new()
    }

    fn table(&self) -> Rc<dyn ResKeyTableInterface> {
        self.table.borrow().clone().expect("cISCResKeyTable null at +0x188 (the original calls through it)")
    }

    /// `*(u32*)(variant.data + 4 * i)`. Unlike the original game, it reads past the end when the
    /// count is not a multiple of 3 (SetValue/revertTable); this version reads 0 there.
    fn value_at(&self, i: u32) -> u32 {
        if i >= self.value.get_count() {
            return 0;
        }
        self.value.uint32_values().get(i as usize).copied().unwrap_or_default()
    }

    /// Common loop for `set_value` and `revert_table`: reads the keys as (group, type, instance) triples and adds one entry per triple. The first iteration only checks that the count is non-zero, and the loop continues while `i + 3 < count`.
    fn add_entries_from_value(&self) {
        let count = self.value.get_count();
        if count == 0 {
            return;
        }
        let t = self.table();
        let mut idx: u32 = 1;
        loop {
            let key = PersistResourceKey {
                group_id: self.value_at(idx - 1),
                type_id: self.value_at(idx),
                instance_id: self.value_at(idx + 1),
            };
            t.add_entry(&key);
            if idx.wrapping_add(2) >= count {
                break;
            }
            idx += 3;
        }
    }

    /// Builds the (group, type, instance) vector: each entry is read into a key that is zeroed once before the loop, and the entry count is re-read on each pass.
    fn table_as_u32s(&self) -> Vec<u32> {
        let t = self.table();
        let mut v: Vec<u32> = Vec::new();
        let mut key = key_zero();
        let mut i: u32 = 0;
        while i < t.size().cast_unsigned() {
            t.get_entry(i, &mut key);
            v.push(key.group_id);
            v.push(key.type_id);
            v.push(key.instance_id);
            i += 1;
        }
        v
    }

    /// Stores the resource type.
    pub fn set_resource_type(&self, t: u32) {
        self.resource_type.set(t);
    }

    /// Copies the value into the view's variant, clears the table and adds one entry per (group, type, instance) triple.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
        self.table().clear();
        self.add_entries_from_value();
    }

    /// Writes the table as a list of u32 values into `out` via `RefUint32`.
    pub fn get_value(&self, out: &dyn VariantInterface) {
        let v = self.table_as_u32s();
        out.set_uint32_values(&v);
    }

    /// Copies the key into the default key field.
    pub fn set_default_key(&self, k: &PersistResourceKey) {
        self.default_key.set(*k);
    }

    /// Stores the key property definition id.
    pub fn set_key_prop_def_id(&self, id: u32) {
        self.key_prop_def_id.set(id);
    }

    /// No-op: additional view parameters are ignored.
    pub fn set_additional_view_parameters(&self, _p: &EngineString) {}

    /// No-op: setting the property id does nothing.
    pub fn set_property_id(&self, _id: u32) {}

    /// No-op: leaves `out` untouched.
    pub fn get_property_id(&self, _out: &mut u32) {}

    /// Returns the base window interface of this view.
    pub fn as_igz_win(&self) -> Option<WinRef> {
        self.me.upgrade().map(|me| me as WinRef)
    }

    /// Replaces the table only if it differs from the current one, taking a reference on the new one and dropping the old one, then calls `update_view(false)`.
    pub fn set_table_to_view(&self, t: Option<Rc<dyn ResKeyTableInterface>>) {
        let same = match (&*self.table.borrow(), &t) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.table.replace(t);
            drop(old);
        }
        self.update_view(false);
    }

    /// The Save Table button (-636822614): `get_child_window_from_id`, `dirty = d`, and it sets
    /// the button's flag 2 to d.
    fn set_dirty(&self, d: bool) {
        let b = self.get_child_window_from_id(ID_SAVE_TABLE);
        self.dirty.set(d);
        if let Some(b) = b {
            b.set_flag(2, d);
        }
    }

    /// Writes the table as u32 values into the variant via `RefUint32`, turns the Save button off, clears the dirty flag and calls `update_view(true)`.
    pub fn save_table(&self) {
        let v = self.table_as_u32s();
        self.value.set_uint32_values(&v);
        self.set_dirty(false);
        self.update_view(true);
    }

    /// Clears the table and refills it from the variant's triples, turns the Save button off and calls `update_view(true)`.
    pub fn revert_table(&self) {
        self.table().clear();
        self.add_entries_from_value();
        self.set_dirty(false);
        self.update_view(true);
    }

    /// A grade (GetChildWindowFromID(974065441) e the interface lookup (WinGridInterface)).
    fn key_grid(&self) -> Option<WinRef> {
        let w = self.get_child_window_from_id(ID_KEY_GRID)?;
        grid::query_grid(&*w)?;
        Some(w)
    }

    /// Refreshes the list grid: finds the used cell range, deletes the rows from the top through bottom + 1 (ignoring the return value of the range query), then enumerates the entries and adds each as a row.
    pub fn update_view(&self, _keep: bool) {
        let Some(w) = self.key_grid() else { return };
        let g = grid::query_grid(&*w).expect("cIGZWinGrid");
        let mut r = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        g.get_cell_used_range(&mut r);
        g.delete_rows(r.top, r.bottom.wrapping_add(1), 3);
        self.enum_into(&*g);
    }

    fn enum_into(&self, g: &dyn WinGridInterface) {
        let mut ctx = EnumCtx { grid: g, key_prop_def_id: self.key_prop_def_id.get() };
        self.table().enum_entries(Self::add_key_to_list_box, (&raw mut ctx).cast::<c_void>());
    }

    /// Creates a temporary property whose value holds the key's group, type and instance, sets its property id and value, adds it as a row, then releases it. The value buffer is three zeroed words, which the three writes overwrite.
    pub fn add_key_to_list_box(key: &PersistResourceKey, ctx: *mut c_void) {
        // SAFETY: ctx is the EnumCtx that enum_into passed to EnumEntries, alive for the duration
        // of the call.
        let ctx = unsafe { &*(ctx as *const EnumCtx) };
        let prop = Property::new(0);
        let v = new_variant();
        v.set_uint32_values(&[key.group_id, key.type_id, key.instance_id]);
        prop.set_property_id(ctx.key_prop_def_id);
        prop.set_property_value(&*v);
        Self::add_property_to_list_box(ctx.grid, &prop, true, true);
    }

    /// Adds one row to the grid: the name in column 0 (with "(L)" appended when both flags are set) and the value string in column 1. The row goes after the last used cell, or at row 0 when there are no cells. Does not depend on the view.
    pub fn add_property_to_list_box(
        grid: &dyn WinGridInterface,
        prop: &dyn PropertyInterface,
        a4: bool,
        both_flags: bool,
    ) {
        let id = prop.get_property_id();
        let v = prop.get_property_value_mut();
        let mut name = EngineString::new();
        let mut value = EngineString::new();
        PropertyView::get_property_name_str(id, &mut name);
        if a4 && both_flags {
            name.append("(L)");
        }
        PropertyView::get_property_value_str(id, &*v, &mut value);
        let mut r = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        let row = if grid.get_cell_used_range(&mut r) { r.bottom.wrapping_add(1) } else { 0 };
        grid.set_cell_text_value(0, row, Some(name.as_str().as_bytes()), u32::MAX, 1, false);
        grid.set_cell_text_value(1, row, Some(value.as_str().as_bytes()), u32::MAX, 1, false);
    }

    /// The modal key picker common to addKey and editKey: a `SCResCatalogPickerView` shared through an `Rc`,
    /// set with the key (as group, type, instance), set read-only (true) and standalone (true),
    /// SetArea(0, 0, 575, 475), centered on the main window (signed division), run modally,
    /// read the result into `out`, and shut down.
    fn pick_key(&self, k: &PersistResourceKey, out: &dyn VariantInterface) -> u32 {
        let picker = ResCatalogPickerView::new();
        let v = new_variant();
        v.set_uint32_values(&[k.group_id, k.type_id, k.instance_id]);
        picker.set_value(&*v);
        picker.base.set_read_only(true);
        picker.base.set_standalone(true);
        let w: WinRef = picker.as_igz_win();
        w.set_area(0, 0, 575, 475);
        let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let mw = main.get_w();
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let mh = main.get_h();
        w.win_move_to(mw.wrapping_sub(575) / 2, mh.wrapping_sub(475) / 2);
        let r = wm.do_modal_win(&w);
        picker.get_value(out);
        w.shutdown();
        r
    }

    fn variant_key(v: &dyn VariantInterface) -> PersistResourceKey {
        // The picker's variant has 3 u32 (GetValue writes all three); a short array reads as 0.
        let d = v.uint32_values();
        let at = |i: usize| d.get(i).copied().unwrap_or_default();
        let (group_id, type_id, instance_id) = (at(0), at(1), at(2));
        PersistResourceKey { group_id, type_id, instance_id }
    }

    /// Opens the catalog picker with the default key. If the picker result is non-zero, adds the chosen key, turns the Save button on, marks the table dirty and refreshes the view.
    pub fn add_key(&self) {
        let out = new_variant();
        let r = self.pick_key(&self.default_key.get(), &*out);
        if r != 0 {
            let k = Self::variant_key(&*out);
            self.table().add_entry(&k);
            self.set_dirty(true);
            self.update_view(true);
        }
    }

    /// The grid selection: without a selection nothing is written, which is -1, and the number of
    /// rows comes from the used cell range: bottom + 1 - top, or 0.
    fn selection(&self) -> Option<(i32, i32)> {
        let w = self.key_grid()?;
        let g = grid::query_grid(&*w).expect("cIGZWinGrid");
        let row = g.get_selection().map_or(-1, |c| c.row);
        let mut r = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        let rows = if g.get_cell_used_range(&mut r) { r.bottom.wrapping_add(1).wrapping_sub(r.top) } else { 0 };
        Some((row, rows))
    }

    /// If a valid row is selected (below the entry count), opens the picker with that row's key. The entry is replaced only when the picker result is zero, the opposite test to `add_key`. If the key changed, the Save button goes on, the table is marked dirty and the view is refreshed.
    pub fn edit_key(&self) {
        let Some((row, rows)) = self.selection() else { return };
        if rows <= 0 || row < 0 {
            return;
        }
        let t = self.table();
        if row.cast_unsigned() >= t.size().cast_unsigned() {
            return;
        }
        let mut old = key_zero();
        t.get_entry(row.cast_unsigned(), &mut old);
        let out = new_variant();
        let r = self.pick_key(&old, &*out);
        if r != 0 {
            return;
        }
        let k = Self::variant_key(&*out);
        t.set_entry(row.cast_unsigned(), &k);
        if k.type_id == old.type_id && k.group_id == old.group_id && k.instance_id == old.instance_id {
            return;
        }
        self.set_dirty(true);
        self.update_view(true);
    }

    /// If a valid row is selected (not negative and below the entry count), removes it. The Save button is turned on, the table is marked dirty and the view is refreshed, even if the row was out of range.
    pub fn delete_key(&self) {
        let Some((row, _)) = self.selection() else { return };
        if row < 0 {
            return;
        }
        let t = self.table();
        if (t.size().cast_unsigned()) > row.cast_unsigned() {
            t.remove_entry(row.cast_unsigned());
        }
        self.set_dirty(true);
        self.update_view(true);
    }

    pub fn do_button_press(&self, id: u32) -> bool {
        match id {
            ID_ADD_KEY => self.add_key(),
            ID_DELETE_KEY => self.delete_key(),
            ID_SAVE_TABLE => {
                self.save_table();
                self.update_view(true);
            }
            ID_EDIT_KEY => self.edit_key(),
            _ => return false,
        }
        true
    }

    /// Sets up the window using the "systemloadsave" font and a second system font. On first start, sets the text colour to a fixed fill colour, clears one flag and sets another, and builds a black flat-rect background sized to the window with an outline in the low 16 bits of the text colour. If the trailing field is not yet set, creates the four footer buttons from right to left, the labels and the list grid (ID 974065441), which is filled from the entries. Turns the Save button off, then initialises the base window.
    fn init_impl(&self) -> bool {
        let mut footer_y = self.get_h();
        let wcm = services::wcm().expect("RZ::WCM() null (the original calls through it)");
        let fid = wcm.get_font_mapping_id("systemloadsave");
        let font = wcm.system_font(fid);
        let font_title = wcm.system_font(FONT_TITLE);
        if self.get_flag(INITIALIZED) {
            return true;
        }
        self.base.text_color.set(self.make_fill_color(206, 125, 24));
        self.set_flag(0x800, false);
        self.set_flag(0x1_0000, true);
        if let Some(fw) =
            com::get_class_object(ids::CLSID_GZWIN_FLAT_RECT, ids::IID_IGZWINFLATRECT).and_then(|o| o.as_win())
        {
            let fr = as_flat_rect(&*fw).expect("cIGZWinFlatRect");
            let w = fr.as_igz_win().expect("AsIGZWin");
            let black = w.make_fill_color(0, 0, 0);
            let outline = self.base.text_color.get() & 0xffff; // The outline colour is the low 16 bits of the text colour.
            let w = fr.as_igz_win().expect("AsIGZWin");
            w.set_area(0, 0, self.get_w(), self.get_h());
            w.set_fill_color_native(black);
            w.set_flag(0x800, false);
            fr.set_outline_color_native(outline);
            fr.set_size_mode(0);
            fr.set_outline_flags(15);
            self.child_add(&w);
        }
        let w = self.get_w();
        let h = self.get_h();
        let button = |id: u32, kind: u32, caption: &str| -> WinRef {
            self.base
                .create_button(0, 0, kind, BUTTON_GROUP, id, caption)
                .expect("createButton null (the original calls through it)")
        };
        if !self.initialized.get() {
            let b = button(ID_SAVE_TABLE, 8196, "Save Table");
            let bw = b.get_w();
            let bh = b.get_h();
            let mut x = w.wrapping_sub(5).wrapping_sub(bw);
            footer_y = h.wrapping_sub(5).wrapping_sub(bh);
            b.win_move_to(x, footer_y);
            for (id, kind, caption) in [
                (ID_ADD_KEY, 8194, "Add Key"),
                (ID_EDIT_KEY, 8206, "Edit Selected Key"),
                (ID_DELETE_KEY, 8195, "Delete Selected Key"),
            ] {
                let b = button(id, kind, caption);
                x = x.wrapping_sub(5).wrapping_sub(b.get_w());
                b.win_move_to(x, footer_y);
            }
        }
        let w40 = self.get_w();
        let w41 = self.get_w();
        let label = |x: i32, y: i32, s: &str, f: &Option<Rc<dyn av_win::draw::FontInterface>>| -> WinRef {
            self.base.create_label(x, y, s, f.clone()).expect("createLabel null (the original calls through it)")
        };
        let title = label(5, 0, "ResKey Table", &font_title);
        let th = title.get_h();
        let y = th.wrapping_add(3);
        let _ = self.base.create_label(5, y, "Debug Name", font.clone());
        let col0 = w40 / 2;
        let head = label(col0.wrapping_add(10), y, "ResKey", &font);
        let hh = head.get_h();
        if let Some(gw) = com::get_class_object(grid::CLSID_GZWIN_GRID, grid::IID_IGZWINGRID).and_then(|o| o.as_win()) {
            let g = grid::query_grid(&*gw).expect("GZCOM devolveu um cIGZWinGrid");
            g.act_like_a_listbox(2, 1, false);
            g.set_grid_flag(256);
            g.set_column_width(0, 1, col0);
            g.set_column_width(1, 1, w41 / 2);
            g.as_igz_win().set_area(
                5,
                th.wrapping_add(hh).wrapping_add(6),
                self.get_w().wrapping_sub(5),
                footer_y.wrapping_sub(35),
            );
            let _ = g.as_igz_win().get_h();
            g.set_default_font_color(self.make_fill_color(0, 0, 0), 0);
            g.set_default_font_color(self.make_fill_color(240, 240, 240), 1);
            g.set_default_font_color(self.make_fill_color(240, 240, 240), 4);
            g.set_default_font_color(self.make_fill_color(0, 0, 0), 5);
            g.as_igz_win().set_fill_color_native(self.make_fill_color(240, 240, 240));
            g.as_igz_win().set_id(ID_KEY_GRID);
            if self.initialized.get() {
                g.clear_grid_flag(1);
            } else {
                g.set_grid_flag(1);
            }
            self.enum_into(&*g);
            self.child_add(&gw);
            g.set_selection(0, 1);
        }
        self.set_dirty(false);
        base::init(self)
    }

    /// Hides the window, clears the notification target and runs the base window's shutdown.
    fn shutdown_impl(&self) -> bool {
        self.hide_window();
        self.set_notification_target(None);
        base::shutdown(self)
    }
}

// The key table is released, and the variant and base window are dropped. In Rust this is the automatic drop of the fields.

impl Object for ResKeyTableEntryView {
    // Answers the `ISCValueEditResKeyTableView` id with the secondary interface and the `ISCValueEditView` id with this object. Other ids are delegated to the base window's interfaces (message target, id 1 and window). Reference counting comes from the base window, which the `Rc` replaces, so the defaults apply.
    framework::interfaces! { ResKeyTableEntryView {
        dyn ValueEditResKeyTableView,
        dyn ValueEditView,
        // av_win's windows answer MessageTarget (0xe98b2f57, av_win's
        // IID_GZWIN_BASE) with the window itself; Window has no MessageTarget impl to face
        id <dyn av_win::rz::MessageTarget as framework::object::InterfaceId>::IID => |o| Rc::clone(o) as framework::DynObj,
        dyn Object,
        dyn WinInterface,
    } }
}

impl ValueEditView for ResKeyTableEntryView {
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        ResKeyTableEntryView::as_igz_win(self)
    }
    fn set_property_id(&self, id: u32) {
        ResKeyTableEntryView::set_property_id(self, id);
    }
    fn get_property_id(&self, id: &mut u32) {
        ResKeyTableEntryView::get_property_id(self, id);
    }
    fn set_value(&self, value: &dyn VariantInterface) {
        ResKeyTableEntryView::set_value(self, value);
    }
    fn get_value(&self, value: &dyn VariantInterface) {
        ResKeyTableEntryView::get_value(self, value);
    }
    fn set_additional_view_parameters(&self, params: &EngineString) {
        ResKeyTableEntryView::set_additional_view_parameters(self, params);
    }
}

impl ValueEditResKeyTableView for ResKeyTableEntryView {
    /// Forwards to the default-key setter implementation.
    fn set_default_key(&self, key: &PersistResourceKey) {
        ResKeyTableEntryView::set_default_key(self, key);
    }
    /// Forwards to the key-prop-def-id setter implementation.
    fn set_key_prop_def_id(&self, id: u32) {
        ResKeyTableEntryView::set_key_prop_def_id(self, id);
    }
}

impl WinInterface for ResKeyTableEntryView {
    av_win::impl_win_plumbing!(base.win);

    /// Interface query is delegated to the base window implementation.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_ISC_VALUE_EDIT_VIEW || iid == IID_ISC_VALUE_EDIT_RES_KEY_TABLE_VIEW || base::query_interface(iid)
    }

    fn init(&self) -> bool {
        self.init_impl()
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Message handling is delegated to the base window's handler, using the base-window subobject at `self + 0x10`.
    fn do_message(&self, m: &mut Message) -> bool {
        base::do_message(self, m)
    }

    /// Only handles command code `678582774`, passing the low 32 bits of the parameter to `doButtonPress`.
    fn on_command(&self, code: u32, data: u64) -> bool {
        if code != CMD_BUTTON {
            return false;
        }
        self.do_button_press(data.trunc::<u32>())
    }

    framework::delegate! { to self.base;
        /// Painting is inherited from the base category view.
        fn on_paint(&self) -> bool;
        /// Key-down handling is inherited from the base category view.
        fn on_key_down(&self, key: u32, flags: u32) -> bool;
        /// Key-up handling is inherited from the base category view.
        fn on_key_up(&self, key: u32, flags: u32) -> bool;
    }
}
