//! Exemplar resource view window. The base window lives in the `base` field, and the `WinInterface` and `ISCResourceView` interfaces are implemented on this type. Resource manager calls go through `PersistResourceManagerSlots`.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::Cell;
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::com;
use av_win::controls::grid::types::ExtraData;
use av_win::controls::grid::{self, WinGridInterface};
use av_win::flags::INITIALIZED;
use av_win::message::Message;
use av_win::services;
use av_win::win::{WinInterface, WinRef, Window, base};
use framework::string::EngineString;

use crate::edit_value_dialog::EditValueDlg;
use crate::exemplar_cache::sp_rm_slots;
use crate::property_view::PropertyView;
use crate::res_cat_base_view::ResCatBaseView;
use ::av_lib::property::Property;

/// Tipo de recurso do cohort (o `resourceType == 87304289` de deleteProperty/assignCohort).
pub const TYPE_COHORT: u32 = 0x05342861;
/// Tipo de recurso do exemplar (o `== 1697917002` de updateView).
pub const TYPE_EXEMPLAR: u32 = 0x6534284a;
/// ID of the properties grid, used by `init_impl` and `update_view`.
pub const ID_PROPERTY_GRID: u32 = 0x3a0f0f21;
/// ID do rótulo do cohort pai/atribuído (Init e updateView).
pub const ID_COHORT_LABEL: u32 = 0x3a0f0f23;
/// A propriedade do nome do exemplar (GetProperty(32) em updateView).
const PROPERTY_EXEMPLAR_NAME: u32 = 0x20;
/// A propriedade "Exemplar Type" (GetProperty(16) em addProperty).
const PROPERTY_EXEMPLAR_TYPE: u32 = 0x10;
/// `init_impl` uses two fonts: the WCM's `SystemFont` and a second one.
const FONT_NORMAL: u32 = 0x68963c4c;
const FONT_BOLD: u32 = 0xc8963c5c;

/// Dropping the view only drops the `base` field, which runs its own cleanup.
pub struct ExemplarResourceView {
    me: Weak<ExemplarResourceView>,
    /// The base category view. The window object lives inside it.
    pub base: ResCatBaseView,
    /// The resource type.
    pub resource_type: Cell<u32>,
    /// The cohort resource group.
    pub cohort_resource_group: Cell<u32>,
    /// The key being edited, with its type, group and instance.
    pub key: Cell<PersistResourceKey>,
    /// Whether the view is read only.
    pub read_only: Cell<bool>,
    /// Whether the entry has changed. `PromptToSave` asks only when it is on.
    pub dirty: Cell<bool>,
}

impl ExemplarResourceView {
    /// Creates the view with its base window and zeroes its 22 bytes of state: the resource type, cohort resource group, key, read-only flag and changed flag.
    pub fn new() -> Rc<ExemplarResourceView> {
        let rc = Rc::new_cyclic(|me| ExemplarResourceView {
            me: me.clone(),
            base: ResCatBaseView::new_data(),
            resource_type: Cell::new(0),
            cohort_resource_group: Cell::new(0),
            key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
            read_only: Cell::new(false),
            dirty: Cell::new(false),
        });
        let dynrc: WinRef = rc.clone();
        Window::attach(&dynrc);
        rc
    }

    /// Stores the resource type.
    pub fn set_resource_type(&self, t: u32) {
        self.resource_type.set(t);
    }

    /// Stores the cohort resource group.
    pub fn set_cohort_resource_group(&self, g: u32) {
        self.cohort_resource_group.set(g);
    }

    /// Sets the read-only flag.
    pub fn set_read_only(&self, b: bool) {
        self.read_only.set(b);
    }

    /// Changes the key being viewed. If the type, group or instance differs from the current key, prompts to save first. Then stores the new key and refreshes the view without keeping the selection.
    pub fn set_key_to_view(&self, k: &PersistResourceKey) {
        let cur = self.key.get();
        if cur.type_id != k.type_id || cur.group_id != k.group_id || cur.instance_id != k.instance_id {
            self.prompt_to_save();
        }
        self.key.set(*k);
        self.update_view(false);
    }

    /// Only prompts when there are unsaved changes. Shows a 'Save it or lose it?' message box. Choosing save (`MSGBOX_RESULT_SAVE`) saves the resource; any other answer reverts it. Afterwards clears the changed flag. This port's `MsgBox` does not take the last two arguments.
    pub fn prompt_to_save(&self) {
        if !self.dirty.get() {
            return;
        }
        let wm = services::wm().expect("RZ::WM() null (the original calls through it)");
        let r = wm.msg_box(MSG_PROMPT_TO_SAVE, CAPTION_PROMPT_TO_SAVE, 3);
        if r == MSGBOX_RESULT_SAVE {
            self.save_resource();
        } else {
            self.revert_resource();
        }
        self.dirty.set(false);
    }

    /// Shows the resource's file name in the caption text. Without a DB segment for the group, nothing is shown. With a segment that supports directory files, uses the file name for the key; if that fails, shows 'Missing Res Key: G:%08X T:%08X I:%08X'. Without that interface, shows 'G:%08X T:%08X I:%08X'. The text is set on the recursive child label of the main window. Callers do not use the return value.
    pub fn show_file_name(&self) {
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let key = self.key.get();
        let Some(seg) = find_db_segment_by_id(&*rm, key.group_id) else { return };
        let (g, t, i) = (key.group_id, key.type_id, key.instance_id);
        let mut s = EngineString::new();
        match directory_files(&seg) {
            None => s = EngineString::from_str(&format!("G:{g:08X} T:{t:08X} I:{i:08X}")),
            Some(df) => {
                if !df.get_file_name_from_key(&key, &mut s) {
                    s = EngineString::from_str(&format!("Missing Res Key: G:{g:08X} T:{t:08X} I:{i:08X}"));
                }
            }
        }
        drop(seg);
        let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        if let Some(w) = main.get_child_as_recursive(ID_FILE_NAME_TEXT, IID_IGZWIN_TEXT) {
            w.set_caption(s.as_str());
        }
    }

    /// Creates the two fonts and a (240, 240, 240) background, then runs the base window's init. Without read-only, lays out six footer buttons right to left with 5 px gaps. Adds the type label, the 'Name' and 'Value' headings, and the property grid with two half-width columns. Adds the cohort label, which shows '(none)' (ID 0x3a0f0f23) when there is no cohort.
    fn init_impl(&self) -> bool {
        // Reads the height and discards it.
        let _ = self.get_h();
        let wcm = services::wcm().expect("RZ::WCM() null (the original calls through it)");
        let font_normal = wcm.system_font(FONT_NORMAL.cast_signed());
        let font_bold = wcm.system_font(FONT_BOLD.cast_signed());
        if self.get_flag(INITIALIZED) {
            return true;
        }
        let c = self.make_fill_color(240, 240, 240);
        self.set_fill_color_native(c);
        if !WinInterface::init(&self.base) {
            return false;
        }
        let w = self.get_w();
        let h = self.get_h();
        if !self.read_only.get() {
            let btn = |id: u32, tip: u32, caption: &str| -> WinRef {
                self.base
                    .create_button(0, 0, id, 0x22dec92d, tip, caption)
                    .expect("createButton null (the original calls through it)")
            };
            let b = btn(0x2004, 0xda0adbaa, "Save Resource");
            let y = h.wrapping_sub(5).wrapping_sub(b.get_h());
            let mut x = w.wrapping_sub(5).wrapping_sub(b.get_w());
            b.win_move_to(x, y);
            for (id, tip, caption) in [
                (0x2002, 0xda0adba8, "Add New Property"),
                (0x200e, 0xda0adbad, "Edit Selected Property"),
                (0x2003, 0xda0adba9, "Delete Selected Property"),
                (0x2006, 0xda0adbab, "Assign Cohort"),
                (0x200a, 0xda0adbac, "Unassign Cohort"),
            ] {
                let b = btn(id, tip, caption);
                x = x.wrapping_sub(5).wrapping_sub(b.get_w());
                b.win_move_to(x, y);
            }
        }
        let w_name = self.get_w();
        let w_value = self.get_w();
        let is_cohort = self.resource_type.get() == TYPE_COHORT;
        let label = |x: i32, y: i32, s: &str, font: &Option<Rc<dyn av_win::draw::FontInterface>>| -> WinRef {
            self.base.create_label(x, y, s, font.clone()).expect("createLabel null (the original calls through it)")
        };
        let title = label(5, 0, if is_cohort { "Cohort Properties" } else { "Exemplar Properties" }, &font_bold);
        let title_h = title.get_h();
        let y_head = title_h.wrapping_add(3);
        label(5, y_head, "Name", &font_normal);
        let col0 = w_name / 2;
        let value = label(col0.wrapping_add(10), y_head, "Value", &font_normal);
        let mut y = title_h.wrapping_add(value.get_h()).wrapping_add(6);
        let obj = com::get_class_object(grid::CLSID_GZWIN_GRID, grid::IID_IGZWINGRID).and_then(|o| o.as_win());
        if let Some(gw) = obj {
            let g = grid::query_grid(&*gw).expect("GZCOM devolveu um cIGZWinGrid");
            let col1 = w_value / 2;
            let gwin = g.as_igz_win();
            gwin.set_area(5, y, self.get_w().wrapping_sub(5), y.wrapping_add(self.get_h()).wrapping_sub(115));
            y = y.wrapping_add(gwin.get_h()).wrapping_add(5);
            gwin.set_id(ID_PROPERTY_GRID);
            g.act_like_a_listbox(2, i32::from(!self.read_only.get()), false);
            g.set_column_width(0, 1, col0);
            g.set_column_width(1, 1, col1);
            g.set_grid_flag(256);
            g.set_default_font_color(self.make_fill_color(0, 0, 0), 0);
            g.set_default_font_color(self.make_fill_color(240, 240, 240), 1);
            g.set_default_font_color(self.make_fill_color(240, 240, 240), 4);
            g.set_default_font_color(self.make_fill_color(0, 0, 0), 5);
            g.as_igz_win().set_fill_color_native(self.make_fill_color(240, 240, 240));
            self.child_add(&gw);
        }
        let assigned =
            label(5, y, if is_cohort { "Parent Cohort Properties" } else { "Assigned Cohort Properties" }, &font_bold);
        let ah = assigned.get_h();
        let y_none = y.wrapping_add(ah).wrapping_add(3);
        let x_none = assigned.get_w().wrapping_add(10);
        let none = label(x_none, y_none, "(none)", &font_normal);
        none.set_area(0, 0, 250, 20);
        none.set_id(ID_COHORT_LABEL);
        let nh = none.get_h();
        none.win_move_to(x_none, y.wrapping_add(ah).wrapping_sub(nh));
        let _ = none.get_h();
        base::init(self)
    }

    /// Looks up the holder for the key, filtered by property 0x10 (0 if absent). Opens a new property dialog (400x450, centred on the main window). If the dialog returns 0, adds the new property to the holder, marks the view changed and refreshes it keeping the selection. Returns 0, including when the resource can't be fetched.
    pub fn add_property(&self) -> u32 {
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let Some(holder) = crate::exemplar_cache::rm_get::<dyn PropertyHolderInterface, _>(&*rm, &self.key.get())
        else {
            return 0;
        };
        let filter = match holder.get_property(PROPERTY_EXEMPLAR_TYPE) {
            None => 0,
            // The uint32 value is read without a null test, as in the original.
            // SAFETY: the property value's `as_uint32` points at its live scalar; the original dereferences it unchecked.
            Some(p) => unsafe { *p.get_property_value_mut().as_uint32() },
        };
        let prop: Rc<dyn PropertyInterface> = Property::new(0).into_rc();
        let view = PropertyView::new(prop.clone(), filter);
        view.set_area(0, 0, 400, 450);
        let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let x = main.get_w().wrapping_sub(400) / 2;
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let y = main.get_h().wrapping_sub(450) / 2;
        view.win_move_to(x, y);
        let vref: WinRef = view.clone();
        let r = wm.do_modal_win(&vref);
        view.shutdown();
        drop(vref);
        drop(view);
        if r == 0 {
            holder.add_property(Some(&prop), false);
            self.dirty.set(true);
            self.update_view(true);
        }
        0
    }

    /// Adds one row to the grid for a property. The name is the property's name, with ' (C)' appended when it is inherited from a cohort and not local. The value is the property's value string. Both go into columns 0 and 1, and the row index is stored as the cell's extra data. Does not use the view instance.
    pub fn add_property_to_list_box(
        grid: &dyn WinGridInterface,
        prop: &dyn PropertyInterface,
        from_cohort: bool,
        local: bool,
    ) {
        let id = prop.get_property_id();
        let v = prop.get_property_value_mut();
        let mut name = EngineString::new();
        let mut value = EngineString::new();
        PropertyView::get_property_name_str(id, &mut name);
        if from_cohort && !local {
            name.append(" (C)");
        }
        PropertyView::get_property_value_str(id, &*v, &mut value);
        let n = name.as_str().as_bytes();
        grid.set_cell_text_value(0, 0x7fffffff, Some(n), n.len().trunc::<u32>(), 1, false);
        let s = value.as_str().as_bytes();
        grid.set_cell_text_value(1, 0x7fffffff, Some(s), s.len().trunc::<u32>(), 1, false);
        let (mut col, mut row) = (0, 0);
        grid.get_most_recently_added_cell(&mut col, &mut row);
        grid.set_cell_extra_data(0, row, Some(ExtraData::Raw(i64::from(row).wrap::<usize>())));
    }

    /// Refreshes the property grid. Remembers the selected row, clears the grid and refills it with the properties of the key's cohort or exemplar. Sorts column 0, then reselects the kept row (clamped to the last row) if `keep_selection` is set, otherwise row 0. With no selection, the row is treated as -1, which selects row 0. The label shows the parent cohort's name, or '(0x%08X, 0x%08X)' with group and instance; it is hidden when there is no parent.
    pub fn update_view(&self, keep_selection: bool) {
        let Some(gw) = self.get_child_window_from_id(ID_PROPERTY_GRID) else {
            return;
        };
        let rtype = self.resource_type.get();
        let is_cohort = rtype == TYPE_COHORT;
        // l160.f48 (exemplar) e l160.f50 (cohort), soltos no fim.
        let mut exemplar: Option<Rc<dyn ResExemplarInterface>> = None;
        let mut cohort: Option<Rc<dyn ResExemplarCohortInterface>> = None;
        if let Some(g) = grid::query_grid(&*gw) {
            let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
            let sel_row = g.get_selection().map_or(-1, |c| c.row);
            g.clear_all_cells();
            let key = self.key.get();
            let mut count: u32 = 0;
            let holder = if is_cohort {
                cohort = crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, &key);
                cohort.as_ref().map(|c| {
                    self.show_file_name();
                    c.as_isc_property_holder()
                })
            } else {
                exemplar = crate::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &key);
                exemplar.as_ref().map(|e| {
                    self.show_file_name();
                    e.as_isc_property_holder()
                })
            };
            if let Some(holder) = holder {
                let holder = holder.expect("AsISCPropertyHolder null (the original calls through it)");
                if let Some(list) = holder.get_property_list() {
                    count = list.size();
                    for _ in 0..count {
                        let Some(unk) = list.pop_front(IID_ISC_PROPERTY) else {
                            continue;
                        };
                        let prop = ::av_lib::property::property_of(&unk).expect("Pop_Front gives the cISCProperty");
                        let id = prop.get_property_id();
                        let local = match &cohort {
                            Some(c) if is_cohort => c.is_property_local(id),
                            _ => exemplar.as_ref().expect("exemplar").is_property_local(id),
                        };
                        Self::add_property_to_list_box(&*g, &*prop, true, local);
                    }
                }
            }
            g.sort_column(0, 0, true, None);
            if sel_row >= 0 && keep_selection {
                let last = (count.cast_signed()).wrapping_sub(1);
                let row = if last > sel_row { sel_row } else { last };
                g.set_selection(0, row);
                g.make_cell_visible(0, row);
            } else {
                g.set_selection(0, 0);
                g.make_cell_visible(0, 0);
            }
        }
        let label = self.get_child_window_from_id(ID_COHORT_LABEL);
        let parent = if is_cohort {
            // Reads the parent through the cohort without a null test.
            cohort.as_ref().expect("cohort null (the original calls through it)").get_parent()
        } else {
            match &exemplar {
                None => {
                    if let Some(l) = &label {
                        l.hide_window();
                    }
                    return;
                }
                Some(e) => e.get_cohort(),
            }
        };
        let Some(l) = label else {
            return;
        };
        let Some(p) = parent else {
            l.hide_window();
            return;
        };
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        p.get_key(&mut k);
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let name_prop = if k.type_id == TYPE_EXEMPLAR {
            crate::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &k).and_then(|e| {
                e.as_isc_property_holder().expect("AsISCPropertyHolder null").get_property(PROPERTY_EXEMPLAR_NAME)
            })
        } else if k.type_id == TYPE_COHORT {
            crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, &k).and_then(|c| {
                c.as_isc_property_holder().expect("AsISCPropertyHolder null").get_property(PROPERTY_EXEMPLAR_NAME)
            })
        } else {
            None
        };
        let mut text = EngineString::new();
        match name_prop {
            Some(np) => np.get_property_value_mut().get_val_string(&mut text),
            None => text = EngineString::from_str(&format!("(0x{:08X}, 0x{:08X})", k.group_id, k.instance_id)),
        }
        l.set_caption(text.as_str());
        l.show_window();
    }

    /// The grid's row as editProperty/deleteProperty read it: the current selection (starts at -1
    /// and only changes with a selection), the used cell range (result not used) and the extra data
    /// of cell (0, row). `None`: no grid or the interface lookup (0xdaa6b9be) failed.
    fn selected_row(&self) -> Option<i32> {
        let gw = self.get_child_window_from_id(ID_PROPERTY_GRID)?;
        let g = grid::query_grid(&*gw)?;
        let mut row: i32 = -1;
        if let Some(c) = g.get_selection() {
            row = c.row;
        }
        let mut used = framework::math::Rect::default();
        let _ = g.get_cell_used_range(&mut used);
        Some(g.get_cell_extra_data(0, row).map_or(0, |d| d.as_ptr().trunc::<i32>()))
    }

    /// Does nothing without the grid or when the selected row is negative. Otherwise finds the cohort or exemplar holder for the key. If the resource can't be fetched, marks the view changed and refreshes it. Otherwise removes the selected row's property from the holder by property ID, if the row is in range. If removal returns false, stops without marking. A failed list or element lookup still marks the view changed.
    pub fn delete_property(&self) {
        let Some(row) = self.selected_row() else { return };
        if row < 0 {
            return;
        }
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let key = self.key.get();
        let holder = if self.resource_type.get() == TYPE_COHORT {
            crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, &key)
                .map(|c| c.as_isc_property_holder())
        } else {
            crate::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &key).map(|e| e.as_isc_property_holder())
        };
        if let Some(holder) = holder {
            let holder = holder.expect("AsISCPropertyHolder null (the original calls through it)");
            let mut removed = true;
            if let Some(list) = holder.get_property_list()
                && (row.cast_unsigned()) < list.size()
                && let Some(unk) = list.get_element(row.cast_unsigned(), IID_ISC_PROPERTY)
            {
                let prop = ::av_lib::property::property_of(&unk).expect("GetElement gives the cISCProperty");
                removed = holder.remove_property(prop.get_property_id(), false);
            }
            if !removed {
                return;
            }
        }
        self.dirty.set(true);
        self.update_view(true);
    }

    /// Opens a read-only resource catalog filtered to cohorts of the same group, sized 500x350 and centred on the main window. If a key is selected when it closes, loads that cohort and assigns it. Returns 0, which callers ignore.
    pub fn select_and_assign_cohort(&self) {
        use crate::resource_catalog_view::ResourceCatalogView;
        let view = ResourceCatalogView::new();
        view.set_read_only(true);
        view.set_filter_for_type(TYPE_COHORT);
        view.set_filter_for_group(self.cohort_resource_group.get());
        view.set_area(0, 0, 500, 350);
        let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let x = main.get_w().wrapping_sub(500) / 2;
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let y = main.get_h().wrapping_sub(350) / 2;
        view.win_move_to(x, y);
        let vref: WinRef = view.clone();
        let r = wm.do_modal_win(&vref);
        if r == 0 {
            view.shutdown();
            return;
        }
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let got = view.get_selected_key(&mut k);
        view.shutdown();
        drop(vref);
        drop(view);
        if !got {
            return;
        }
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let Some(cohort) = crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, &k) else {
            return;
        };
        self.assign_cohort(Some(&cohort));
    }

    /// Assigns a cohort to the key's resource; the argument is optional. If the key is a cohort, loads it and sets its parent to the given cohort, then marks the view changed and refreshes keeping the selection. If the key is an exemplar, loads it and sets its cohort, then marks changed and refreshes without keeping the selection. If the exemplar can't be loaded, refreshes keeping the selection.
    pub fn assign_cohort(&self, cohort: Option<&Rc<dyn ResExemplarCohortInterface>>) {
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let key = self.key.get();
        let keep = if self.resource_type.get() == TYPE_COHORT {
            if let Some(c) = crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, &key) {
                c.set_parent(cohort, false);
                self.dirty.set(true);
            }
            true
        } else if let Some(e) = crate::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &key) {
            e.set_cohort(cohort, false);
            self.dirty.set(true);
            false
        } else {
            true
        };
        self.update_view(keep);
    }

    /// Only acts when the key is the one being viewed. Loads the saved copy from disk and the cached copy, both through the type's interface. If both exist: clears the cached copy's properties, copies the parent (for a cohort) or the cohort (for an exemplar) from disk, then copies every property from the disk copy into the cache copy. No return value is used.
    pub fn revert_resource(&self) {
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let key = self.key.get();
        if !rm.test_for_key(&key) {
            return;
        }
        // Chooses the branch by the key's type id, not the view's resource type field.
        let (src, dst) = if key.type_id == TYPE_COHORT {
            let Some(disk) = crate::exemplar_cache::rm_get_private::<dyn ResExemplarCohortInterface, _>(&*rm, &key)
            else {
                return;
            };
            let Some(live) = crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, &key) else {
                return;
            };
            let dst = live.as_isc_property_holder().expect("AsISCPropertyHolder null");
            dst.remove_all_properties(false);
            live.set_parent(disk.get_parent().as_ref(), false);
            (disk.as_isc_property_holder(), dst)
        } else {
            let Some(disk) = crate::exemplar_cache::rm_get_private::<dyn ResExemplarInterface, _>(&*rm, &key) else {
                return;
            };
            let Some(live) = crate::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &key) else {
                return;
            };
            let dst = live.as_isc_property_holder().expect("AsISCPropertyHolder null");
            dst.remove_all_properties(false);
            live.set_cohort(disk.get_cohort().as_ref(), false);
            (disk.as_isc_property_holder(), dst)
        };
        let src = src.expect("AsISCPropertyHolder null");
        let Some(list) = src.get_property_list() else {
            return;
        };
        let n = list.size().cast_signed();
        for _ in 0..n {
            if let Some(unk) = list.pop_front(IID_ISC_PROPERTY) {
                let prop = ::av_lib::property::property_of(&unk).expect("cISCProperty");
                dst.add_property(Some(&prop), false);
            }
        }
    }

    /// Only acts when the key is the one being viewed. Finds the key's DB segment, or falls back to the group's segment. Without a segment, nothing is saved. Otherwise saves the resource: success clears the changed flag; failure shows a 'Save failed...' message with the instance number, captioned 'Unable to Save'. The file path is built for that message but not otherwise used. Then notifies the cache: for a cohort, loads it, adds it as a cohort and posts a message with group, instance and the cohort; for an exemplar, loads it, adds it with the flag set and posts an exemplar message. The cache's result is ignored.
    pub fn save_resource(&self) {
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let key = self.key.get();
        if !rm.test_for_key(&key) {
            return;
        }
        let seg = rm.find_db_segment_for_key(&key).or_else(|| find_db_segment_by_id(&*rm, key.group_id));
        if let Some(seg) = seg {
            if rm_save(&*rm, &key, &seg) {
                self.dirty.set(false);
            } else {
                if let Some(df) = directory_files(&seg) {
                    let mut name = EngineString::new();
                    if df.get_file_name_from_key(&key, &mut name) {
                        let mut dir = EngineString::new();
                        seg.get_path(&mut dir);
                        // Builds the path by concatenation, but the result is never read.
                        let _path = format!("{}{}", dir.as_str(), name.as_str());
                    }
                }
                let msg = format!(
                    "Save failed. You may need to open the file ({:08x}) for edit in Perforce",
                    key.instance_id
                );
                let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
                wm.msg_box(&msg, CAPTION_SAVE_FAILED, 0);
            }
        }
        let cache = exemplar_cache_service();
        if self.resource_type.get() == TYPE_COHORT {
            if let Some(c) = crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, &key) {
                cache.as_ref().expect("cISCExemplarCache null (the original calls through it)").add_cohort(Some(&c));
                send_message(MSG_COHORT_CHANGED, key.group_id, key.instance_id, as_serializable(&c).as_ref());
            }
        } else if let Some(e) = crate::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &key) {
            cache
                .as_ref()
                .expect("cISCExemplarCache null (the original calls through it)")
                .add_exemplar(Some(&e), true);
            send_message(MSG_EXEMPLAR_CHANGED, key.group_id, key.instance_id, as_serializable(&e).as_ref());
        }
    }

    /// Opens the value editor for the property in a 400x350 dialog centred on the main window, then shuts it down. A non-zero dialog result means edited. If the name property (ID 0x20) was edited, the parent catalog view is asked to refresh its key list. Returns whether the property was edited.
    pub fn edit_property_value(&self, prop: &Rc<dyn PropertyInterface>) -> bool {
        let dlg = EditValueDlg::new(prop.clone());
        let keep = dlg.clone(); // AddRef (+0x8)
        dlg.set_area(0, 0, 400, 350);
        let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let x = main.get_w().wrapping_sub(400) / 2;
        let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let y = main.get_h().wrapping_sub(350) / 2;
        dlg.win_move_to(x, y);
        let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
        let dref: WinRef = dlg.clone();
        let r = wm.do_modal_win(&dref);
        dlg.shutdown();
        drop(dref);
        drop(keep); // Release (+0x10)
        drop(dlg);
        if r == 0 {
            return false;
        }
        if prop.get_property_id() != PROPERTY_EXEMPLAR_NAME {
            return true;
        }
        let me = ResourceView::as_igz_win(self).expect("AsIGZWin null (the original calls through it)");
        let parent = me.get_parent_win().expect("GetParentWin null (the original calls through it)");
        if let Some(cat) = query_catalog_view(&*parent) {
            cat.refresh_key_list();
        }
        true
    }

    /// Opens the editor for the selected grid row. The selected row starts at -1 and changes only on an actual selection. Does nothing for a negative or out-of-range row. Inherited properties (not local) cannot be edited: a warning message box is shown instead. Local properties open in the editor; if edited, marks the view changed and refreshes keeping the selection.
    pub fn edit_property(&self) {
        let Some(gw) = self.get_child_window_from_id(ID_PROPERTY_GRID) else {
            return;
        };
        let mut row: i32 = -1;
        if let Some(g) = grid::query_grid(&*gw) {
            if let Some(c) = g.get_selection() {
                row = c.row;
            }
            let mut used = framework::math::Rect::default();
            let _ = g.get_cell_used_range(&mut used);
            row = g.get_cell_extra_data(0, row).map_or(0, |d| d.as_ptr().trunc::<i32>());
        }
        if row < 0 {
            return;
        }
        let rtype = self.resource_type.get();
        let is_cohort = rtype == TYPE_COHORT;
        let rm = sp_rm_slots().expect("SL::spRM null (the original calls through it)");
        let key = self.key.get();
        let mut cohort: Option<Rc<dyn ResExemplarCohortInterface>> = None;
        let mut exemplar: Option<Rc<dyn ResExemplarInterface>> = None;
        let holder = if is_cohort {
            cohort = crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, &key);
            match &cohort {
                None => return,
                Some(c) => c.as_isc_property_holder(),
            }
        } else {
            exemplar = crate::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &key);
            match &exemplar {
                None => return,
                Some(e) => e.as_isc_property_holder(),
            }
        };
        let holder = holder.expect("AsISCPropertyHolder null (the original calls through it)");
        let mut edited = false;
        if let Some(list) = holder.get_property_list()
            && (row.cast_unsigned()) < list.size()
            && let Some(unk) = list.get_element(row.cast_unsigned(), IID_ISC_PROPERTY)
        {
            let prop = ::av_lib::property::property_of(&unk).expect("GetElement gives the cISCProperty");
            let id = prop.get_property_id();
            let local = if is_cohort {
                cohort.as_ref().expect("cohort").is_property_local(id)
            } else {
                exemplar.as_ref().expect("exemplar").is_property_local(id)
            };
            if local {
                edited = self.edit_property_value(&prop);
            } else {
                let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
                // MsgBox(text, title, 0, true, 0): the result is not used.
                let _ = wm.msg_box(MSG_COHORT_PROPERTY, "Cohort property", 0);
            }
        }
        drop(exemplar);
        drop(cohort);
        if !edited {
            return;
        }
        self.dirty.set(true);
        self.update_view(true);
    }

    /// Handles the six footer button commands (same IDs as Init). Returns false for any other ID.
    pub fn do_button_press(&self, id: u32) -> bool {
        match id {
            CMD_ADD_PROPERTY => {
                self.add_property();
            }
            CMD_DELETE_PROPERTY => self.delete_property(),
            CMD_SAVE_RESOURCE => {
                self.save_resource();
                self.update_view(true);
            }
            CMD_ASSIGN_COHORT => self.select_and_assign_cohort(),
            CMD_UNASSIGN_COHORT => self.assign_cohort(None),
            CMD_EDIT_PROPERTY => self.edit_property(),
            _ => return false,
        }
        true
    }
}

/// Warning shown when an inherited property is edited. The `\r` characters are line breaks within the message.
const MSG_COHORT_PROPERTY: &str = "You cannot edit this property because it is inherited from a cohort and is not local to this object.\rYou may go edit the cohort, or create a new property here with the same name to override it.\rCohort properties are indicated by the letter 'C' following their name.";

/// `PromptToSave`: o texto (EngineString longo de 41 B) e o título (19 B) do `MsgBox`.
const MSG_PROMPT_TO_SAVE: &str = "Do you want to save the current resource?";
const CAPTION_PROMPT_TO_SAVE: &str = "Save it or lose it?";
/// Message-box result meaning the user chose to save.
pub const MSGBOX_RESULT_SAVE: i32 = 0x5301_814c;
/// Caption of the save-failure message box.
const CAPTION_SAVE_FAILED: &str = "Unable to Save";
/// O WinTextInterface do nome do arquivo (showFileName: GetChildAsRecursive(0x90f3852, 0x212cdc1f)).
pub const ID_FILE_NAME_TEXT: u32 = 0x090f_3852;
const IID_IGZWIN_TEXT: u32 = 0x212c_dc1f;
/// Os tipos de mensagem do sendMessage de saveResource: cohort e exemplar alterados.
pub const MSG_COHORT_CHANGED: u32 = <msg::CohortChanged as MessageId>::ID;
pub const MSG_EXEMPLAR_CHANGED: u32 = <msg::ExemplarChanged as MessageId>::ID;
/// Interface ID of the persist DB segment's directory-files interface, used to get file names from keys.
pub const IID_IGZ_PERSIST_DB_SEGMENT_DIRECTORY_FILES: u32 = 0x856c_8cf7;

use framework::cast::*;
/// PersistDBSegmentDirectoryFiles, the interface saveResource/showFileName call (persist's,
/// the one DBSegmentDirectoryFiles answers).
pub use persist::iface::PersistDBSegmentDirectoryFiles as DirectoryFilesSegment;

/// The interface lookup (0x856c8cf7) de um segmento.
pub(crate) fn directory_files(seg: &Rc<dyn PersistDBSegment>) -> Option<Rc<dyn DirectoryFilesSegment>> {
    framework::object::role::<dyn DirectoryFilesSegment, _>(seg)
}

/// Looks up the DB segment for a group through the resource manager's `FindDBSegment`.
fn find_db_segment_by_id(
    rm: &dyn crate::exemplar_cache::PersistResourceManagerSlots,
    segment_id: u32,
) -> Option<Rc<dyn PersistDBSegment>> {
    rm.find_db_segment_by_id(segment_id)
}

/// Saves a resource key into a DB segment through the resource manager.
fn rm_save(
    rm: &dyn crate::exemplar_cache::PersistResourceManagerSlots,
    key: &PersistResourceKey,
    seg: &Rc<dyn PersistDBSegment>,
) -> bool {
    rm.save(key, seg)
}

/// The exemplar cache service used by saveResource, looked up from the context's service registry
/// with the ids 0x2533df21 and 0xa52ea0c8.
fn exemplar_cache_service() -> Option<Rc<dyn ExemplarCacheInterface>> {
    ctx().service::<dyn ExemplarCacheInterface>(crate::exemplar_cache::SERVICE_SC_EXEMPLAR_CACHE)
}

/// Gets the serializable interface of a cohort or exemplar for sending with a message, by querying for it. The traits here do not extend the serializable interface, so this query replaces a direct pointer pass. Cohorts do not provide the interface, so for a cohort this returns None and the message goes out without its extra data.
fn as_serializable<U: Object + ?Sized>(u: &Rc<U>) -> Option<Rc<dyn Serializable>> {
    framework::object::role::<dyn Serializable, _>(u)
}

/// Creates a message with the given type, the group as data 1 and the instance as data 2. If data is given, attaches it as the extra. Posts the message through the message server.
pub fn send_message(msg_type: u32, group: u32, instance: u32, extra: Option<&Rc<dyn Serializable>>) {
    use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};
    let msg = StandardMessage::new();
    let ms2: Option<Rc<dyn MessageServer2Interface>> = ctx().try_ms2();
    msg.set_type(msg_type);
    msg.set_data(1, u64::from(group));
    msg.set_data(2, u64::from(instance));
    if let Some(d) = extra {
        msg.set_has_bits(0x20);
        *msg.extra.borrow_mut() = Some(d.clone() as Rc<dyn framework::Object>);
    }
    let ms2 = ms2.expect("cIGZMessageServer2 null (the original calls through it)");
    let m: MessageRef = msg;
    ms2.message_post(&m, false);
}

/// Command ID of the Add Property button.
pub const CMD_ADD_PROPERTY: u32 = 0xda0adba8;
pub const CMD_DELETE_PROPERTY: u32 = 0xda0adba9;
pub const CMD_SAVE_RESOURCE: u32 = 0xda0adbaa;
pub const CMD_ASSIGN_COHORT: u32 = 0xda0adbab;
pub const CMD_UNASSIGN_COHORT: u32 = 0xda0adbac;
pub const CMD_EDIT_PROPERTY: u32 = 0xda0adbad;
/// Command code sent by the buttons' click handler.
pub const CMD_BUTTON: u32 = 0x287259f6;

/// The interface lookup (0x7a368ee3) on a window: the cISCResourceCatalogView it implements.
fn query_catalog_view(w: &dyn WinInterface) -> Option<Rc<dyn ResourceCatalogViewInterface>> {
    framework::concrete_slot::role_at::<dyn ResourceCatalogViewInterface, _>(w)
}

impl Object for ExemplarResourceView {
    // Answers interface queries. `ISCResourceView` returns this view's second interface with a reference added. Other queries go to the base window, which provides the message target and window interfaces. Reference counting uses the window's count, which the `Rc` provides, so add and release use the defaults.
    framework::interfaces! { ExemplarResourceView {
        dyn ResourceView,
        // av_win's windows answer MessageTarget (0xe98b2f57, av_win's
        // IID_GZWIN_BASE) with the window itself; Window has no MessageTarget impl to face
        id <dyn av_win::rz::MessageTarget as framework::object::InterfaceId>::IID => |o| Rc::clone(o) as framework::DynObj,
        dyn Object,
        dyn WinInterface,
    } }
}

impl ResourceView for ExemplarResourceView {
    /// Returns the base window as `WinInterface`, without adding a reference.
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        self.me.upgrade().map(|me| me as Rc<dyn WinInterface>)
    }
    /// Forwarding entry for `set_key_to_view`.
    fn set_key_to_view(&self, k: &PersistResourceKey) {
        ExemplarResourceView::set_key_to_view(self, k);
    }
    /// Forwarding entry for `prompt_to_save`.
    fn prompt_to_save(&self) {
        ExemplarResourceView::prompt_to_save(self);
    }
    /// Forwarding stub for `SetReadOnly`.
    fn set_read_only(&self, b: bool) {
        ExemplarResourceView::set_read_only(self, b);
    }
}

impl WinInterface for ExemplarResourceView {
    av_win::impl_win_plumbing!(base.win);

    /// Reports support for the resource-view and window interfaces.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_ISC_RESOURCE_VIEW || base::query_interface(iid)
    }

    fn init(&self) -> bool {
        self.init_impl()
    }

    /// Hides the window, clears its notification target, then returns the result of the base window shutdown.
    fn shutdown(&self) -> bool {
        self.hide_window();
        self.set_notification_target(None);
        base::shutdown(self)
    }

    /// Only forwards the message to the base window's message handler.
    fn do_message(&self, m: &mut Message) -> bool {
        base::do_message(self, m)
    }

    /// Only command code 0x287259f6 is handled. It passes the low 32 bits of the parameter to `doButtonPress`.
    fn on_command(&self, code: u32, button_id: u64) -> bool {
        if code != CMD_BUTTON {
            return false;
        }
        self.do_button_press(button_id.trunc::<u32>())
    }

    framework::delegate! { to self.base;
        /// Paint handler inherited from the base category view.
        fn on_paint(&self) -> bool;
        /// Key-down handler inherited from the base category view.
        fn on_key_down(&self, key: u32, flags: u32) -> bool;
        /// Key-up handler inherited from the base category view.
        fn on_key_up(&self, key: u32, flags: u32) -> bool;
    }
}

#[cfg(test)]
mod tests_o0_13 {
    //! Overrides `Shutdown`, `DoMessage` and `AsWin` on top of the base category view.
    use super::*;

    /// Hides the window, clears its notification target, then shuts down the base window. A window that never went through `Init` makes the base shutdown return true, since its INITIALIZED flag is clear.
    #[test]
    fn shutdown_hides_and_drops_target() {
        let v = ExemplarResourceView::new();
        let t: WinRef = ResCatBaseView::new();
        v.set_notification_target(Some(&t));
        v.show_window();
        assert!(v.is_visible());
        assert!(v.get_notification_target().is_some());
        assert!(WinInterface::shutdown(&*v));
        assert!(!v.is_visible());
        assert!(v.get_notification_target().is_none());
    }

    /// Returns the object itself as the window interface.
    #[test]
    fn as_igz_win_is_this() {
        let v = ExemplarResourceView::new();
        let w = ResourceView::as_igz_win(&*v).unwrap();
        assert!(std::ptr::addr_eq(Rc::as_ptr(&w), Rc::as_ptr(&v)));
    }
}

#[cfg(test)]
mod tests_file_path_from_key;
