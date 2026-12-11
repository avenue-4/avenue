//! The window that lists the resource keys of one type in a grid and shows the view of the selected resource. Its `Window` part is the field `win`; the two interfaces are `impl WinInterface` and `impl ISCResourceCatalogView`.

use av_iface::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use ::av_lib::sl_buffer::SLBuffer;
use av_iface::*;
use av_win::com;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::grid::WinGridInterface;
use av_win::controls::text::query_text;
use av_win::ids;
use av_win::services;
use av_win::win::{WinInterface, WinRef, Window};
use framework::cast::*;

/// The system font used for the labels.
pub const LABEL_FONT_ID: i32 = -929678244;

/// Uma entrada da lista `types`: tipo, grupo, nome e a
/// vista do recurso.
#[derive(Default)]
pub struct TypeNameAssoc {
    pub type_id: u32,
    pub group: u32,
    /// Um texto (string) com o rótulo da entrada.
    pub name: String,
    /// The exemplar resource view registered for this type.
    pub view: Option<Rc<crate::exemplar_resource_view::ExemplarResourceView>>,
}

impl Clone for TypeNameAssoc {
    /// Clones the association: starts from an empty name and a null pointer, copies the first two fields, copies the name, and clones the view handle (an Rc clone).
    fn clone(&self) -> Self {
        TypeNameAssoc { type_id: self.type_id, group: self.group, name: self.name.clone(), view: self.view.clone() }
    }
}

/// Button IDs handled by the button press handler. The handler's cases are offsets from the first ID.
pub const BTN_OK: u32 = 617164824;
pub const BTN_ADD: u32 = 617164825;
pub const BTN_CANCEL: u32 = 617164826;
pub const BTN_NOP: u32 = 617164827;
/// The command code for a button press, and the change code of the type combo together with the combo's ID.
pub const CMD_BUTTON: u32 = 678582774;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CMD_COMBO_CHANGED: u32 = (-395242923i32) as u32;
pub const COMBO_TYPE_ID: u32 = 80293950;

/// The property ID of the name read from an exemplar or cohort when building the key list.
pub const PROPERTY_NAME: u32 = 0x20;
/// Grid notification messages handled by the message handler: selection and key.
pub const MSG_GRID_SELECTION: u32 = 0x9a1552d2;
pub const MSG_GRID_KEY_DOWN: u32 = 0x9a1552d5;
/// The message forwarded on to the message system (the app-focus message).
pub const MSG_FORWARDED: u32 = <msg::AppFocus as MessageId>::ID;
/// The ID of the key grid, set during init. The message handler matches on it.
pub const GRID_KEYS_ID: u32 = 80293951;

pub struct ResourceCatalogView {
    /// The `Window` window for this view.
    pub win: Window,
    /// Flag de um byte. O construtor grava 0 nele, junto com
    /// um u16 de valor 256 que tem o valor 1.
    pub read_only: Cell<bool>,
    pub standalone: Cell<bool>,
    pub filter_for_type: Cell<u32>,
    pub filter_for_group: Cell<u32>,
    /// A map from unsigned integers to unsigned integers.
    pub type_map: RefCell<BTreeMap<u32, u32>>,
    /// Índice do tipo atual na lista `types`.
    pub cur_type: Cell<u32>,
    /// Deslocamento do clique ao arrastar a janela, em x e em y.
    pub drag_dx: Cell<i32>,
    pub drag_dy: Cell<i32>,
    /// Uma lista de `TypeNameAssoc`.
    pub types: RefCell<Vec<TypeNameAssoc>>,
    /// The resource view on display (`ISCResourceView`), without its own reference.
    pub cur_view: RefCell<Option<Rc<dyn ResourceView>>>,
    /// The grid of keys (`WinGridInterface`).
    pub grid: RefCell<Option<Rc<dyn WinGridInterface>>>,
    /// The keys the grid's rows stand for, in the order `update_key_list` added them. Each cell stores the index of its key in this list (in its extra data), as a safe stand-in for a pointer to the key.
    pub key_list: RefCell<Vec<PersistResourceKey>>,
}

impl ResourceCatalogView {
    /// Creates the view with the read-only flag false and the standalone flag true, both filters at 0, an empty type map, and no type list, view or grid.
    pub fn new() -> Rc<ResourceCatalogView> {
        let rc = Rc::new(ResourceCatalogView {
            win: Window::new(),
            read_only: Cell::new(false),
            standalone: Cell::new(true),
            filter_for_type: Cell::new(0),
            filter_for_group: Cell::new(0),
            type_map: RefCell::new(BTreeMap::new()),
            cur_type: Cell::new(0),
            drag_dx: Cell::new(0),
            drag_dy: Cell::new(0),
            types: RefCell::new(Vec::new()),
            cur_view: RefCell::new(None),
            grid: RefCell::new(None),
            key_list: RefCell::new(Vec::new()),
        });
        let dynrc: WinRef = rc.clone();
        Window::attach(&dynrc);
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn ResourceCatalogViewInterface>));
        rc
    }

    fn this(&self) -> Option<WinRef> {
        self.win.this()
    }

    /// Reads the extra data of the cell (col, row) via `get_cell_extra_data`, read as the key
    /// updateKeyList stored (the index into [`Self::key_list`]); null is `None`.
    fn cell_key(&self, grid: &dyn WinGridInterface, col: i32, row: i32) -> Option<PersistResourceKey> {
        match grid.get_cell_extra_data(col, row)? {
            av_win::controls::grid::ExtraData::Raw(index) => {
                Some(*self.key_list.borrow().get(index).expect("the key list index a grid cell holds"))
            }
            av_win::controls::grid::ExtraData::Object(_) => panic!("object extra data in the key grid"),
        }
    }

    /// Creates a button with the given ID and tip. It builds an image buffer from the group and instance. Without an image, the button has an empty caption, no image and a size of 26 by 16. With an image, it is created from the buffer's area. The button is then fitted to its content, flag 0x100 is set, flags 0x200 and 0x400 are cleared, and the tip text is set. A missing window manager or button panics (expect).
    pub fn create_button(&self, instance: u32, group: u32, id: u32, tip: &str) -> Option<WinRef> {
        let image = SLBuffer::from_ids(0, group, instance, 1, false);
        let wcm = services::wcm().expect("RZ::WCM()");
        let b = match image.buffer.clone() {
            None => {
                let b = wcm
                    .create_fixed_button(id, "", None, None, 0)
                    .expect("CreateFixedButton (the original dereferences it)");
                b.set_size(26, 16);
                b
            }
            Some(buf) => {
                // Creates the button from the buffer's area, without setting its size. The buffer is wrapped by the `av_win::graphic_bind::GBuf` bridge, which forwards the same object so the window manager can use it.
                let area = buf.get_buffer_area();
                let image: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(buf));
                wcm.create_fixed_button(id, "", Some(image), Some(&area), 0)
                    .expect("CreateFixedButton (the original dereferences it)")
            }
        };
        {
            let btn = as_btn(&*b).expect("cIGZWinBtn");
            btn.fit_size_to_content();
            btn.set_btn_flag(0x100, true);
            btn.set_btn_flag(0x200, false);
            btn.set_btn_flag(0x400, false);
            btn.set_tip_text(tip);
        }
        Some(b)
    }

    /// Creates a text window, or returns None if it cannot be created. Clears text flags 2 and 4, sets the system font and the given colour, sets the caption, fits the window to the text, clears flag `0x1_0000` and sets flag 0x200000.
    pub fn create_label(&self, caption: &str, color: u32) -> Option<WinRef> {
        let w = com::get_class_object(ids::CLSID_GZWIN_TEXT, ids::IID_IGZWINTEXT)?.as_win()?;
        {
            let t = query_text(&*w).expect("cIGZWinText");
            t.set_win_text_flag(2, false);
            t.set_win_text_flag(4, false);
            let wcm = services::wcm().expect("RZ::WCM()");
            t.set_font(wcm.system_font(LABEL_FONT_ID));
            t.set_text_color_native(color);
            t.as_igz_win().set_caption(caption);
            t.fit_window_to_text(false, false);
            t.as_igz_win().set_flag(0x1_0000, false);
            t.as_igz_win().set_flag(0x200000, true);
        }
        Some(w)
    }

    /// Sets the key of the current type's view and swaps views. The view is taken from the type at the current index, which is not bounds-checked. The previous view is asked to prompt to save and is hidden; the new one is shown. If there is a view, it receives the key and keyboard focus moves to the grid.
    pub fn set_view_key(&self, key: &PersistResourceKey) {
        let mut view =
            self.types.borrow()[self.cur_type.get() as usize].view.clone().map(|v| v as Rc<dyn ResourceView>);
        let cur = self.cur_view.borrow().clone();
        let same = match (&cur, &view) {
            (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some(old) = cur {
                old.prompt_to_save();
                old.as_igz_win().expect("AsIGZWin").hide_window();
            }
            *self.cur_view.borrow_mut() = view.clone();
            let Some(v) = view else {
                return;
            };
            v.as_igz_win().expect("AsIGZWin").show_window();
            view = self.cur_view.borrow().clone();
        }
        let Some(v) = view else {
            return;
        };
        v.set_key_to_view(key);
        let wm = self.win.wm().expect("GetWindowManager (the original dereferences it)");
        let grid: WinRef = self.grid.borrow().clone().expect("grid at +0x1b0 (the original dereferences it)");
        wm.set_focus(Some(&grid));
    }

    /// Rebuilds the key list for the current type. Nothing happens without types, when the current index is outside the type list, or when there is no grid. Otherwise all cells are cleared and the available keys for the current type are requested from the resource manager; if that fails, nothing more happens.
    /// Each key in the group of the current type becomes a row. Its name is property 0x20 of the exemplar (type 0x6534284a) or the cohort (type 0x05342861), read as a string. Without a name, the row shows the instance as `0x%08X`. The name goes into column 0 and the key into the cell's extra data, then the column is sorted. With no rows, it stops there.
    /// With rows, the row height is set to 15 and the selection goes to row 0, then to the last row whose key matches `key`. The view is then set with the key of the selected row.
    /// Each cell stores the index of its key in `key_list`, which every call rebuilds together with the grid, instead of a pointer to the key.
    pub fn update_key_list(&self, key: &PersistResourceKey) {
        let (type_id, group) = {
            let types = self.types.borrow();
            if types.is_empty() {
                return;
            }
            let i = self.cur_type.get() as usize;
            if types.len() <= i {
                return;
            }
            (types[i].type_id, types[i].group)
        };
        let Some(grid) = self.grid.borrow().clone() else {
            return;
        };
        let rm = crate::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original dereferences it)");
        grid.clear_all_cells();
        self.key_list.borrow_mut().clear();
        let Some(keys) = rm.get_available_resource_list_for_type(type_id) else {
            return;
        };
        let mut rows = 0i32;
        for k in &keys {
            if k.group_id != group {
                continue;
            }
            let name_prop = if k.type_id == TYPE_EXEMPLAR {
                Some(crate::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, k).and_then(|e| {
                    e.as_isc_property_holder()
                        .expect("AsISCPropertyHolder (the original dereferences it)")
                        .get_property(PROPERTY_NAME)
                }))
            } else if k.type_id == TYPE_COHORT {
                Some(crate::exemplar_cache::rm_get::<dyn ResExemplarCohortInterface, _>(&*rm, k).and_then(|c| {
                    c.as_isc_property_holder()
                        .expect("AsISCPropertyHolder (the original dereferences it)")
                        .get_property(PROPERTY_NAME)
                }))
            } else {
                None
            };
            let mut name = framework::EngineString::new();
            match name_prop.flatten() {
                Some(p) => p.get_property_value_mut().get_val_string(&mut name),
                None => name = framework::EngineString::from_str(&format!("0x{:08X}", k.instance_id)),
            }
            grid.set_cell_text_value(0, rows, Some(name.as_str().as_bytes()), u32::MAX, 1, false);
            let index = {
                let mut list = self.key_list.borrow_mut();
                list.push(*k);
                list.len() - 1
            };
            grid.set_cell_extra_data(0, rows, Some(av_win::controls::grid::ExtraData::Raw(index)));
            rows += 1;
        }
        grid.sort_column(0, 0, true, None);
        if rows <= 0 {
            return;
        }
        grid.set_row_height(0, rows, 15);
        let mut sel = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        for row in 0..rows {
            let k = self.cell_key(&*grid, 0, row).expect("GetCellExtraData null (the original dereferences it)");
            if row == 0 || (key.type_id == k.type_id && key.group_id == k.group_id && key.instance_id == k.instance_id)
            {
                sel = k;
                grid.set_selection(0, row);
            }
        }
        self.set_view_key(&sel);
    }

    /// Adds a resource of the current type and returns whether one was added. Returns false outside the type range. Otherwise a dialog opens with the key {type, group, 1} of the current type, sized 230 by 200 and centred on the main window, shown modally. If the dialog is confirmed, its key and name are used; if cancelled, returns false.
    /// The resource manager is then used: if the key already exists, returns false; if a new resource cannot be created for the key, returns false. The group's database segment is searched and, if found, the key is saved into it. The key's segment is then looked up, and its file path is read. The resource is released. If the save succeeded, the file is renamed to the directory plus the name and extension. Finally the key list is updated and returns true.
    /// Each segment handle is released exactly once. If the lookup for the key's segment fails, this panics (expect).
    pub fn add_resource(&self) -> bool {
        let rm = crate::exemplar_cache::sp_rm_slots();
        let mut key = {
            let types = self.types.borrow();
            let cur = self.cur_type.get() as usize;
            if cur >= types.len() {
                return false;
            }
            PersistResourceKey { type_id: types[cur].type_id, group_id: types[cur].group, instance_id: 1 }
        };
        let mut name = framework::EngineString::new();
        let view = crate::res_key_input_view::ResKeyInputView::new(&key);
        let w: WinRef = view.clone();
        w.set_area(0, 0, 230, 200);
        let wm = self.get_window_manager().expect("windowManager null (the original calls through it)");
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let mw = main.get_w();
        let main = wm.get_main_window().expect("GetMainWindow null (the original calls through it)");
        let mh = main.get_h();
        w.win_move_to((mw - 230) / 2, (mh - 200) / 2);
        let ok = if wm.do_modal_win(&w) == 0 {
            key = view.key();
            name = framework::EngineString::from_str(&view.file_name());
            true
        } else {
            false
        };
        w.shutdown();
        drop(w);
        drop(view);
        if !ok {
            return false;
        }
        let rm = rm.expect("SL::spRM null (the original calls through it)");
        if rm.test_for_key(&key) {
            return false;
        }
        let Some(resource) = rm.get_new_resource(&key, persist::iface::IID_IGZ_PERSIST_RESOURCE) else {
            return false;
        };
        let mut path = framework::EngineString::new();
        let saved = match rm.find_db_segment_by_id(key.group_id) {
            None => false,
            Some(seg) => {
                let saved = rm.save(&key, &seg);
                let seg = rm
                    .find_db_segment_for_key(&key)
                    .expect("Release of the segment FindDBSegment(key) cleared (the original crashes)");
                if let Some(df) = crate::exemplar_resource_view::directory_files(&seg) {
                    df.get_file_path_from_key(&key, &mut path);
                }
                drop(seg);
                saved
            }
        };
        drop(resource);
        if !saved {
            return false;
        }
        // Builds the path from the string. The drive-and-directory part and the extension (including the dot, which splitting already keeps) come from it.
        let p = framework::path::Path::from_path(path.as_str());
        let to = format!("{}{}{}{}", p.drive(), p.directory(), name.as_str(), p.extension());
        framework::file::rename(&path, &framework::EngineString::from_str(&to));
        self.update_key_list(&key);
        true
    }

    /// Handles button presses. OK prompts to save the current view, closes with code 1 and returns false. The add button calls `add_resource` and returns true. ID 617164827 only returns true. ID 617164826 closes with code 0 and returns false. Any other ID returns false.
    pub fn do_button_press(&self, id: u32) -> bool {
        match id {
            BTN_OK => {
                let v = self.cur_view.borrow().clone();
                if let Some(v) = v {
                    v.prompt_to_save();
                }
                self.kill_self(1);
                false
            }
            BTN_ADD => {
                self.add_resource();
                true
            }
            BTN_NOP => true,
            BTN_CANCEL => {
                self.kill_self(0);
                false
            }
            _ => false,
        }
    }

    /// Closes the view. Without the modal flag 0x1000, a close message (1) is posted to the parent window. With it, the modal window ends with result 15 and the code. Returns 0.
    pub fn kill_self(&self, code: u32) -> u32 {
        if !self.get_flag(0x1000) {
            let parent = self.get_parent_win();
            self.post_msg5(parent.as_ref(), 1, self.win.handle(), 0, 0);
            return 0;
        }
        if let (Some(wm), Some(me)) = (self.win.wm(), self.this()) {
            wm.end_modal(&me, u64::from(code));
        }
        0
    }
}

/// Resource type of exemplars, registered as the first type association.
pub const TYPE_EXEMPLAR: u32 = 0x6534284a;
/// Resource type of cohorts, registered as the second type association.
pub const TYPE_COHORT: u32 = 0x05342861;
/// The section of `Sys/Ingred.ini` that lists the resource categories read by `register_types`.
pub const INI_SECTION: &str = "ExemplarCategories";

/// Parses an unsigned number with strtoul. The base is 16 if the text starts with 0x or 0X, or has a hex letter (A to F, a to f) before its first non-digit; otherwise it is 10. The caller keeps the low 32 bits.
fn convert_to_uint_ptr(s: &str) -> u64 {
    av_core::cstr::convert_to_uint_ptr(s.as_bytes())
}

/// Trim helper: only space and tab are trimmed.
fn trim_char(c: char) -> bool {
    c == ' ' || c == '\t'
}

impl ResourceCatalogView {
    /// Callback for each entry of the categories section. `key` is the type's name and `value` is `group[,cohort group]`. Tokens are read from a copy of the value, left-trimmed. Each non-empty token fills the next slot. An empty token (no comma, or a leading comma) trims the rest, stores it in the next slot and stops. Both slots are converted to numbers.
    /// An exemplar association {EXEMPLAR type, group, name, view} is added to the vector, with its resource type and cohort group set. If the cohort group is non-zero, a cohort association {COHORT type, cohort, name + ' Cohort', view} is also added, with the same setters.
    /// Only two values are read; any further tokens are discarded.
    pub fn register_types_from_ini(key: &str, value: &str, this: &ResourceCatalogView) {
        let mut rest = value.to_string();
        let mut slots: [String; 2] = [String::new(), String::new()];
        let mut i = 0usize;
        loop {
            // LTrim
            let l = rest.trim_start_matches(trim_char).len();
            rest.replace_range(..rest.len() - l, "");
            let token = av_win::controls::file_browser::props::split_token(&mut rest, ",");
            let done = token.is_empty();
            let v = if done { rest.trim_end_matches(trim_char).to_string() } else { token };
            if i < 2 {
                slots[i] = v;
            }
            i += 1;
            if done {
                break;
            }
        }
        let group = convert_to_uint_ptr(&slots[0]).trunc::<u32>();
        let cohort = convert_to_uint_ptr(&slots[1]).trunc::<u32>();

        let view = crate::exemplar_resource_view::ExemplarResourceView::new();
        view.set_resource_type(TYPE_EXEMPLAR);
        view.set_cohort_resource_group(cohort);
        let assoc = TypeNameAssoc { type_id: TYPE_EXEMPLAR, group, name: key.to_string(), view: Some(view) };
        this.types.borrow_mut().push(assoc.clone());

        if cohort != 0 {
            let view = crate::exemplar_resource_view::ExemplarResourceView::new();
            view.set_resource_type(TYPE_COHORT);
            view.set_cohort_resource_group(cohort);
            let assoc =
                TypeNameAssoc { type_id: TYPE_COHORT, group: cohort, name: format!("{key} Cohort"), view: Some(view) };
            this.types.borrow_mut().push(assoc.clone());
        }
    }

    /// Reads the categories from `Sys/Ingred.ini` in the game's data directory. If the file has the section, each entry is registered.
    pub fn register_types(&self) {
        let dir = framework::accessor::data_dir().map_or_default(|d| d.to_string_lossy().into_owned());
        let path = format!("{dir}{}{}{}", "Sys", '/', "Ingred.ini");
        self.register_types_from_path(&path);
    }

    /// Checks that the section exists and, if so, passes its entries to `register_types_from_ini` in file order. A repeated key comes again. A file that cannot be opened enumerates nothing.
    pub fn register_types_from_path(&self, path: &str) {
        let mut ini = framework::ini::IniFile::new();
        ini.set_path(path);
        if !ini.section_exists_in_file(INI_SECTION) {
            return;
        }
        ini.enum_entries(INI_SECTION, |k, v| Self::register_types_from_ini(k, v, self));
    }

    /// Initialises the view's windows and controls. Colours are black, dark blue, white, light grey and black. The left column is a third of the width, up to 200. If already initialised, returns true.
    /// The background is light grey. A flat rectangle covers the whole area with a black outline. Buttons run from right to left, 5 px apart, in the bottom corner: Done (standalone only), Add New Resource, Remove Selected Resource, and Cancel (standalone only). The 'Resource Type:' label is at (5, 5) and the current type is set to 0. Categories are registered, and the type combo (ID 1435) is filled with the views of the types that pass the filter. Those are hidden and read-only, and the map from type to index is recorded.
    /// The 'Instances:' label is added, followed by the key grid (ID 105471, one column, list style), and the 'Filename:' and '<none>' labels. The key list is updated with a zeroed key and focus goes to the grid. Returns true.
    pub fn init_view(&self) -> bool {
        use av_win::controls::combo::WinComboInterface;

        let black = self.make_fill_color(0, 0, 0);
        let navy = self.make_fill_color(0, 0, 128);
        let white = self.make_fill_color(255, 255, 255);
        let back = self.make_fill_color(240, 240, 240);
        let outline = self.make_fill_color(0, 0, 0);
        // Signed division of the width by 3.
        let third = self.get_w() / 3;
        let left_w = if third < 201 { third } else { 200 };
        if av_win::controls::value_support::get_init_flag(self) {
            return true;
        }
        let c = self.make_fill_color(240, 240, 240);
        self.set_fill_color_native(c);
        self.set_flag(0x800, false);
        self.set_flag(0x1_0000, true);
        av_win::win::base::init(self);

        if let Some(obj) =
            av_win::com::get_class_object(av_win::ids::CLSID_GZWIN_FLAT_RECT, av_win::ids::IID_IGZWINFLATRECT)
            && let Some(w) = obj.as_win()
        {
            w.set_area(0, 0, self.get_w(), self.get_h());
            w.set_fill_color_native(back);
            w.set_flag(0x800, false);
            if let Some(fr) = av_win::controls::flat_rect::as_flat_rect(&*w) {
                fr.set_outline_color_native(outline);
                fr.set_size_mode(0);
                fr.set_outline_flags(15);
            }
            self.child_add(&w);
        }

        let mut x = self.get_w();
        let mut y = self.get_h();
        let standalone = self.standalone.get();
        if standalone && let Some(b) = self.create_button(8193, 585025837, BTN_OK, "Done") {
            let w = b.get_w();
            x = x - 5 - w;
            let h = b.get_h();
            y = y - 5 - h;
            self.child_add(&b);
            b.win_move_to(x, y);
        }
        if let Some(b) = self.create_button(8197, 585025837, BTN_ADD, "Add New Resource") {
            let w = b.get_w();
            x = x - 5 - w;
            if !standalone {
                let h = b.get_h();
                y = y - 5 - h;
            }
            self.child_add(&b);
            b.win_move_to(x, y);
        }
        if let Some(b) = self.create_button(8200, 585025837, BTN_NOP, "Remove Selected Resource") {
            let w = b.get_w();
            x = x - 5 - w;
            self.child_add(&b);
            b.win_move_to(x, y);
        }
        if standalone && let Some(b) = self.create_button(8199, 585025837, BTN_CANCEL, "Cancel") {
            let w = b.get_w();
            x = x - 5 - w;
            self.child_add(&b);
            b.win_move_to(x, y);
        }

        let mut label_h = 0;
        let mut row = 0;
        if let Some(l) = self.create_label("Resource Type:", black) {
            self.child_add(&l);
            l.win_move_to(5, 5);
            label_h = l.get_h();
            row = label_h + 10;
        }
        self.cur_type.set(0);
        self.register_types();

        let mut instances_color = black;
        if let Some(obj) = av_win::com::get_class_object(av_win::ids::CLSID_GZWIN_COMBO, av_win::ids::IID_IGZWINCOMBO)
            && let Some(cw) = obj.as_win()
        {
            cw.set_id(COMBO_TYPE_ID);
            cw.set_area(5, row, left_w + 5, label_h + 28);
            let combo = av_win::controls::combo::as_combo(&*cw);
            if let Some(c) = combo {
                c.set_editable(false);
            }
            let my_w = self.get_w();
            let n = self.types.borrow().len();
            let view_h = y - 15;
            let mut shown = 0u32;
            let mut i = 0usize;
            while i < n {
                let (t, g, name, view) = {
                    let v = self.types.borrow();
                    (v[i].type_id, v[i].group, v[i].name.clone(), v[i].view.clone())
                };
                let ft = self.filter_for_type.get();
                let fg = self.filter_for_group.get();
                // The four filter cases: a resource is added when its type matches while the group filter is unset, or when its group matches while the type filter is unset.
                let add = if (fg == 0 && ft == t) || (ft == 0 && fg == g) {
                    true
                } else if ft == t {
                    (ft | fg) == 0 || fg == g
                } else {
                    (ft | fg) == 0
                };
                if add {
                    let view = view.expect("tTypeNameAssoc without view (the original reads null)");
                    view.set_read_only(self.read_only.get());
                    if let Some(w) = view.as_igz_win() {
                        w.set_area(0, 0, -20 - left_w + my_w, view_h);
                        w.win_move_to(left_w + 10, 5);
                        w.hide_window();
                        self.child_add(&w);
                    }
                    if let Some(c) = combo {
                        c.insert_string(&name, -2);
                    }
                    let k = shown;
                    shown += 1;
                    self.type_map.borrow_mut().insert(k, i.trunc::<u32>());
                }
                i += 1;
            }
            if let Some(c) = combo {
                c.set_highlight_color(navy);
            }
            cw.set_fill_color_native(back);
            if let Some(c) = combo {
                c.set_selection(0, false);
            }
            let t0 = *self.type_map.borrow_mut().entry(0).or_insert(0);
            self.cur_type.set(t0);
            self.child_add(&cw);
            if let Some(c) = combo {
                c.set_font_color(0, black);
                c.set_font_color(2, white);
            }
            row = label_h + 33;
            instances_color = black;
        }

        let mut inst_h = 0;
        if let Some(l) = self.create_label("Instances:", instances_color) {
            l.win_move_to(5, row);
            l.set_id(161184270);
            inst_h = l.get_h();
            self.child_add(&l);
        }

        if self.grid.borrow().is_none() {
            let g = av_win::controls::grid::WinGrid::new();
            let top = row + inst_h + 5;
            *self.grid.borrow_mut() = Some(g.clone() as Rc<dyn WinGridInterface>);
            g.act_like_a_listbox(1, 1, false);
            g.set_default_row_height(15);
            let h = self.get_h();
            g.as_igz_win().set_area(5, top, left_w + 5, h - 5);
            g.set_column_width(0, 1, left_w - 6);
            g.clear_grid_flag(2);
            g.clear_grid_flag(1024);
            g.as_igz_win().set_id(80293951);
            g.set_default_font_color(black, 0);
            g.set_default_font_color(white, 4);
            g.set_default_font_color(navy, 5);
            g.as_igz_win().set_fill_color_native(back);
            let gw: WinRef = g;
            self.child_add(&gw);
        }

        if let Some(l) = self.create_label("Filename:", black) {
            l.win_move_to(220, 430);
            l.set_id((-912554507i32).cast_unsigned());
            l.set_w(200);
            self.child_add(&l);
        }
        if let Some(l) = self.create_label("<none>", black) {
            l.win_move_to(230, 450);
            l.set_w(200);
            l.set_id(151992402);
            self.child_add(&l);
        }

        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        self.update_key_list(&key);
        let grid = self.grid.borrow().clone();
        if let Some(grid) = grid
            && let Some(wm) = self.win.wm()
        {
            let w: WinRef = grid;
            wm.set_focus(Some(&w));
        }
        true
    }
}

impl Drop for ResourceCatalogView {
    /// Nothing to do here: the type list, type map and window are dropped automatically.
    fn drop(&mut self) {}
}

impl Object for ResourceCatalogView {
    // Interface query: the view's own interface ID returns this. Other IDs are passed to the window's query, which provides the message target and window interfaces. Reference counting is handled by the Rc, so the unknown defaults apply.
    framework::interfaces! { ResourceCatalogView {
        dyn ResourceCatalogViewInterface,
        // av_win's windows answer MessageTarget (0xe98b2f57, av_win's
        // IID_GZWIN_BASE) with the window itself; Window has no MessageTarget impl to face
        id <dyn av_win::rz::MessageTarget as framework::object::InterfaceId>::IID => |o| Rc::clone(o) as framework::DynObj,
        dyn Object,
        dyn WinInterface,
    } }
}

impl ResourceCatalogViewInterface for ResourceCatalogView {
    /// Sets whether the view is standalone.
    fn set_standalone(&self, standalone: bool) {
        self.standalone.set(standalone);
    }
    /// Sets whether the view is read-only.
    fn set_read_only(&self, read_only: bool) {
        self.read_only.set(read_only);
    }
    /// Sets the type filter.
    fn set_filter_for_type(&self, type_id: u32) {
        self.filter_for_type.set(type_id);
    }
    /// Sets the group filter.
    fn set_filter_for_group(&self, group: u32) {
        self.filter_for_group.set(group);
    }
    /// Returns the key of the selected grid row, copying it into `out` and returning true. Returns false when nothing is selected. The selection call's return value is ignored, and the grid is used without a null check.
    fn get_selected_key(&self, out: &mut PersistResourceKey) -> bool {
        let grid = self.grid.borrow().clone().expect("grid at +0x1b0 (the original dereferences it)");
        let Some(c) = grid.get_selection() else {
            return false;
        };
        match self.cell_key(&*grid, c.col, c.row) {
            Some(k) => {
                *out = k;
                true
            }
            None => false,
        }
    }
    /// Rebuilds the key list around the currently selected key, if there is one.
    fn refresh_key_list(&self) {
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if !self.get_selected_key(&mut key) {
            return;
        }
        self.update_key_list(&key);
    }
}

impl WinInterface for ResourceCatalogView {
    av_win::impl_win_plumbing!(win);
    av_win::win_interface_ids! { ResourceCatalogView { dyn ResourceCatalogViewInterface } }

    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_ISC_RESOURCE_CATALOG_VIEW || av_win::win::base::query_interface(iid)
    }

    fn init(&self) -> bool {
        self.init_view()
    }

    /// Shuts the view down: hides the window and clears the notification target.
    /// Destroys the view list from the back to the front, releasing each view, then clears the current view.
    /// Releases the grid and shuts down the base window.
    fn shutdown(&self) -> bool {
        self.hide_window();
        self.set_notification_target(None);
        {
            let mut v = self.types.borrow_mut();
            while let Some(t) = v.pop() {
                drop(t);
            }
        }
        *self.cur_view.borrow_mut() = None;
        let g = self.grid.borrow_mut().take();
        drop(g);
        av_win::win::base::shutdown(self)
    }

    /// Handles selection or key messages from the grid. The grid is taken from the message's first parameter without a null check, and it must have the expected ID and a successful `GetCellUsedRange` call.
    /// If so, the grid's selection and the cell's extra data (when present) are passed to `setViewKey`, and the message returns true.
    /// Message 1128837393 is forwarded to the message service and returns true. All other messages go to the base window's `do_message`.
    fn do_message(&self, m: &mut av_win::Message) -> bool {
        let t = m.msg_type;
        if t == MSG_GRID_SELECTION || t == MSG_GRID_KEY_DOWN {
            let w = av_win::win::from_handle(m.p1).expect("the grid of the message (the original dereferences it)");
            if w.get_id() != GRID_KEYS_ID {
                return true;
            }
            let src = av_win::controls::grid::query_grid(&*w).expect("cIGZWinGrid of the message");
            let mut used = framework::math::Rect::default();
            if !src.get_cell_used_range(&mut used) {
                return true;
            }
            let grid = self.grid.borrow().clone().expect("grid at +0x1b0 (the original dereferences it)");
            let Some(c) = grid.get_selection() else {
                return true;
            };
            let Some(k) = self.cell_key(&*grid, c.col, c.row) else {
                return true;
            };
            self.set_view_key(&k);
            return true;
        }
        if t == MSG_FORWARDED {
            if let Some(ms) = services::ms() {
                ms.message_send(m);
            }
            return true;
        }
        av_win::win::base::do_message(self, m)
    }

    /// Button commands are passed to `do_button_press`, with the parameter truncated to 32 bits.
    /// For the type combo box, the child window is looked up by its ID; if it is missing, the command returns true.
    /// Otherwise the combo's selection selects the current type in `type_map`, inserting a default `0` entry if the type is absent, and the key list is updated with a zeroed key.
    /// If the grid exists, keyboard focus moves to it. The command returns false.
    fn on_command(&self, code: u32, data: u64) -> bool {
        if code == CMD_BUTTON {
            return self.do_button_press(data.trunc::<u32>());
        }
        if code != CMD_COMBO_CHANGED || data != u64::from(COMBO_TYPE_ID) {
            return false;
        }
        let Some(child) = self.get_child_window_from_id(COMBO_TYPE_ID) else {
            return true;
        };
        if let Some(combo) = av_win::controls::combo::as_combo(&*child) {
            use av_win::controls::combo::WinComboInterface;
            let sel = combo.get_selection().cast_unsigned();
            let t = *self.type_map.borrow_mut().entry(sel).or_insert(0);
            self.cur_type.set(t);
        }
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        self.update_key_list(&key);
        let grid = self.grid.borrow().clone();
        let Some(grid) = grid else {
            return false;
        };
        if let Some(wm) = self.win.wm() {
            let w: WinRef = grid;
            wm.set_focus(Some(&w));
        }
        false
    }

    /// Paints the view. The draw buffer is used without a null check and is locked; if the lock succeeds, the area to draw is filled with zeros and the buffer is unlocked.
    /// Then the base window paints, and the method returns true.
    fn on_paint(&self) -> bool {
        let buf = self.win.buffer_to_draw_to_ref().expect("bufferToDrawTo (the original dereferences it)");
        if buf.lock(0x8001) {
            let area = self.win.area_to_draw_to();
            buf.fill(0, &area, None);
            buf.unlock(0x8001);
        }
        true
    }

    /// Forwards a key-down event to the notification target as message 5, with the key and flags.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        match self.win.notification_target() {
            Some(t) => self.send_msg5(&t, 5, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }

    /// Forwards a key-up event to the notification target as message 6, with the key and flags.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        match self.win.notification_target() {
            Some(t) => self.send_msg5(&t, 6, u64::from(key), u64::from(flags), 0),
            None => false,
        }
    }

    /// Left mouse down captures the mouse and converts the point to screen coordinates.
    /// Stores the difference between the window's left and top edges and the point, for use when dragging.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if let (Some(wm), Some(me)) = (self.win.wm(), self.this()) {
            wm.set_capture(Some(&me));
        }
        let (mut x, mut y) = (x, y);
        self.window_to_screen_coordinates(&mut x, &mut y);
        self.drag_dx.set(self.get_l().wrapping_sub(x));
        self.drag_dy.set(self.get_t().wrapping_sub(y));
        true
    }

    /// While the window holds mouse capture, converts the point to screen coordinates and moves the window to the point plus the stored offset.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let capturing = match (self.win.wm(), self.this()) {
            (Some(wm), Some(me)) => wm.get_capture().is_some_and(|c| Rc::ptr_eq(&c, &me)),
            _ => false,
        };
        if !capturing {
            return true;
        }
        let (mut x, mut y) = (x, y);
        self.window_to_screen_coordinates(&mut x, &mut y);
        self.win_move_to(x.wrapping_add(self.drag_dx.get()), y.wrapping_add(self.drag_dy.get()));
        true
    }

    /// Left mouse up releases mouse capture.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if let (Some(wm), Some(me)) = (self.win.wm(), self.this()) {
            wm.release_capture(Some(&me));
        }
        true
    }
}

#[cfg(test)]
mod tests_o1_10 {
    use super::*;

    /// `do_button_press` returns false for any code outside a four-entry table. One specific code returns true.
    #[test]
    fn do_button_press_table() {
        let v = ResourceCatalogView::new();
        assert_eq!(BTN_OK, 0x24c93018);
        assert!(v.do_button_press(BTN_NOP));
        assert!(!v.do_button_press(BTN_OK - 1));
        assert!(!v.do_button_press(BTN_NOP + 1));
    }

    /// The command codes and the 64-bit parameter are matched against fixed constants. Without the child combo box, the command returns true.
    #[test]
    fn on_command_paths() {
        let v = ResourceCatalogView::new();
        assert!(v.on_command(CMD_BUTTON, u64::from(BTN_NOP)));
        assert!(!v.on_command(CMD_BUTTON, (1u64 << 32) | (u64::from(BTN_NOP) + 1)));
        assert!(v.on_command(CMD_BUTTON, (1u64 << 32) | u64::from(BTN_NOP)));
        assert!(!v.on_command(CMD_COMBO_CHANGED, u64::from(COMBO_TYPE_ID) + (1 << 32)));
        assert!(!v.on_command(0, u64::from(COMBO_TYPE_ID)));
        assert!(v.on_command(CMD_COMBO_CHANGED, u64::from(COMBO_TYPE_ID)));
    }
}
