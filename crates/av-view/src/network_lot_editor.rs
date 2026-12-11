//! Chooser for the city's network lot configurations. It mirrors the lot configuration chooser over the city's network lot manager. The editor is a subclass of the lot configuration editor: its base data lives in `base`, built by `new_data` with an empty `me`, so base methods that upgrade their own `me` are subclass-wiring work still to be done.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use av_iface::types::LotConfigObject;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};

use av_iface::{
    CellRegion, Demolition_PrivilegeType, GridRect, NetworkLotConfigurationInterface, NetworkLotManagerInterface,
    NetworkManager_eNetworkType, NetworkToolInterface,
};
use av_networks::network_lot::{NetworkLotConfiguration, NetworkLotManager};
use av_win::controls::r#gen::{self as wgen, WinGen, WinGenInterface};
use av_win::controls::grid::{WinGridInterface, query_grid};
use av_win::controls::text_edit::{IID_IGZWINTEXTEDIT, WinTextEditInterface, as_text_edit};
use av_win::flags::INITIALIZED;
use av_win::message::Message;
use av_win::rz::Cursor;
use av_win::win::{self, WinInterface, WinRef};
use framework::libcxx::ByAddress;
use framework::string::EngineString;

use crate::lot_configuration_editor::{LotConfigurationEditorVirtuals, WinLotConfigurationEditor};
use crate::thread_state::THREAD_STATE;
use av_iface::iface::ResourceKey;
use framework::cast::*;

/// Interface ID for the grid child window.
pub const IID_IGZWINGRID: u32 = 0xdaa6_b9be;
/// The chooser's grid child.
pub const ID_CHOOSER_GRID: u32 = 0x091c_91ba;
/// The message Init posts to the chooser and `DoMessage` handles as `PostInit` (0xe9aad665).
pub const MSG_NETWORK_CHOOSER_POST_INIT: u32 = <msg::NetworkChooserPostInit as MessageId>::ID;
/// PersistDBSegmentDirectoryFiles IID (`PostInit`'s the interface lookup, 0x856c8cf7).
pub const IID_IGZPERSISTDBSEGMENTDIRECTORYFILES: u32 = 0x856c_8cf7;
/// The button notification code of a message handled by `DoMessage` (0x287259f6).
pub const NOTIFY_BUTTON: u32 = 0x2872_59f6;
/// Button IDs in the chooser's message handler: new 0x091c91bb, edit 0x091c91bc, sort by ID 0x0942d1cb, sort by name 0x0942d1cc, close 0x42b7c353.
pub const ID_BTN_NEW: u32 = 0x091c_91bb;
pub const ID_BTN_EDIT: u32 = 0x091c_91bc;
pub const ID_BTN_SORT_ID: u32 = 0x0942_d1cb;
pub const ID_BTN_SORT_NAME: u32 = 0x0942_d1cc;
pub const ID_BTN_CLOSE: u32 = 0x42b7_c353;
/// Script key and child window ID of the editor window.
pub const NETWORK_EDITOR_SCRIPT_KEY: ResourceKey =
    ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xe9ab_008c };
pub const ID_NETWORK_EDITOR_WIN: u32 = 0xc923_5387;
/// Type and group of the network lot exemplar key.
pub const NETWORK_LOT_EXEMPLAR_TYPE: u32 = 0x6534_284a;
pub const NETWORK_LOT_EXEMPLAR_GROUP: u32 = 0x89ac_5643;
/// The caption of the chooser's error boxes: the inline short EngineString "No can do"
/// (`0x6320_6f4e`, `0x6420_6e61`, 'o' at `l104.f9`).
pub const CAPTION_NO_CAN_DO: &str = "No can do";
/// Creating a new network lot configuration sets its piece to 19200.
pub const DEFAULT_NETWORK_PIECE: i32 = 19200;
/// Script key and window ID of the tile-setting dialog, plus its text field 0x89264d48 and OK button 0x42b7c356.
pub const TILE_UI_SCRIPT_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xe926_3d4c };
pub const ID_TILE_UI_WIN: u32 = 0xc926_4be2;
pub const ID_TILE_UI_EDIT: u32 = 0x8926_4d48;
pub const ID_TILE_UI_OK: u32 = 0x42b7_c356;
/// The demolition flags of `Refresh3DView`'s `DemolishRegion` (8192).
pub const REFRESH_DEMOLISH_FLAGS: u32 = 0x2000;

fn grid_of(w: Option<&WinRef>) -> Rc<dyn WinGridInterface> {
    // The original calls the grid without a null test.
    query_grid(&**w.expect("cSC4WinNetworkLotChooser: no grid")).expect("grid")
}

fn msg_box(win: &dyn WinInterface, text: &str) {
    // Shows the text in a message box captioned "No can do" through the window manager
    // (the flags 0x1_0000, true, 0).
    win.get_window_manager().expect("cGZWin +0x8").msg_box(text, CAPTION_NO_CAN_DO, 0x1_0000);
}

/// The 3D view window, fetched as a window handle from the context. Window creation here requires a parent, so a missing global panics rather than creating an unparented window.
fn view3d_win() -> WinRef {
    ctx().view3d_win()
}

/// Network lot chooser window. Holds, after the base window: the city's network lot manager,
/// the grid, the app's lot configuration editor, the directory files (`directory_files`),
/// the sort column, the sort order, and the editors (`editors`).
pub struct WinNetworkLotChooser {
    me: Weak<WinNetworkLotChooser>,
    pub r#gen: WinGen,
    pub network_lot_manager: RefCell<Option<Rc<dyn NetworkLotManagerInterface>>>,
    pub grid: RefCell<Option<WinRef>>,
    pub app_editor: RefCell<Option<Rc<dyn LotConfigurationEditorVirtuals>>>,
    /// Ordered by pointer, which here means ordered by address.
    pub directory_files: RefCell<BTreeMap<usize, av_iface::iface::SegmentRef>>,
    pub sort_column: Cell<i32>,
    pub sort_order: Cell<i32>,
    /// Ordered by pointer, which here means ordered by address.
    pub editors: RefCell<BTreeMap<usize, Rc<WinNetworkLotEditor>>>,
}

impl WinNetworkLotChooser {
    /// Creates the chooser with its base window set up, the window pointers null, both sets empty, and the sort column and order at zero.
    pub fn new() -> Rc<WinNetworkLotChooser> {
        let rc = Rc::new_cyclic(|me| WinNetworkLotChooser {
            me: me.clone(),
            r#gen: WinGen::new_data(),
            network_lot_manager: RefCell::new(None),
            grid: RefCell::new(None),
            app_editor: RefCell::new(None),
            directory_files: RefCell::new(BTreeMap::new()),
            sort_column: Cell::new(0),
            sort_order: Cell::new(0),
            editors: RefCell::new(BTreeMap::new()),
        });
        let w: WinRef = rc.clone();
        win::Window::attach(&w);
        rc
    }

    // Destroys both sets and releases the three held pointers.

    /// One-time initialisation: sets flag `0x1_0000`, turns window flags 1 and 0x10 on and 0x100 and 4 off, initialises the base window, and posts the `PostInit` message (0xe9aad665) to itself.
    pub fn init_impl(&self) -> bool {
        if self.get_flag(INITIALIZED) {
            return true;
        }
        self.set_flag(0x1_0000, true);
        wgen::base::set_win_gen_flag(self, 1, true);
        wgen::base::set_win_gen_flag(self, 0x10, true);
        wgen::base::set_win_gen_flag(self, 0x100, false);
        wgen::base::set_win_gen_flag(self, 4, false);
        wgen::base::init(self);
        let me: WinRef = self.me.upgrade().expect("self");
        self.get_window_manager().expect("cGZWin +0x8").post_message_to_target5(
            Some(&me),
            MSG_NETWORK_CHOOSER_POST_INIT,
            0,
            0,
            0,
        );
        true
    }

    /// Rebuilds the lot list. Clears all cells, then for each configuration in the city's network lot manager adds a row: column 0 holds its ID as `0x%08x`, column 1 holds its piece ID and name as `0x%08x - %s`. Each configuration is released after its row is added. Sorts by the sort column and order only when there were configurations.
    pub fn setup_lot_configuration_list(&self) {
        let grid = self.grid.borrow().clone();
        grid_of(grid.as_ref()).clear_all_cells();
        let Some(nlm) = self.network_lot_manager.borrow().clone() else { return };
        let mut set: BTreeSet<ByAddress<Rc<dyn NetworkLotConfigurationInterface>>> = BTreeSet::new();
        nlm.get_network_lot_configuration_set(&mut set);
        if !set.is_empty() {
            for (row, c) in set.iter().enumerate() {
                let id = format!("0x{:08x}", c.0.get_id().cast_unsigned());
                let piece = c.0.get_network_piece_id().cast_unsigned();
                let mut name = EngineString::from_str("");
                c.0.get_name(&mut name);
                let text = format!("0x{:08x} - {}", piece, name.as_str());
                let g = grid_of(grid.as_ref());
                g.set_cell_text_value(0, row.trunc::<i32>(), Some(id.as_bytes()), id.len().trunc::<u32>(), 1, false);
                g.set_cell_text_value(
                    1,
                    row.trunc::<i32>(),
                    Some(text.as_bytes()),
                    text.len().trunc::<u32>(),
                    1,
                    false,
                );
            }
            if grid.is_some() {
                grid_of(grid.as_ref()).sort_column(self.sort_column.get(), self.sort_order.get(), true, None);
            }
        }
    }

    /// Post-init: makes the grid child a two-column single-selection list box, takes a reference to the city's network lot manager, collects the resource manager's directory-file segments into the segment set, then populates the list.
    pub fn post_init(&self) {
        if self.grid.borrow().is_none() {
            let g = self.get_child_as(ID_CHOOSER_GRID, IID_IGZWINGRID);
            *self.grid.borrow_mut() = g;
            grid_of(self.grid.borrow().as_ref()).act_like_a_listbox(2, 1, false);
        }
        if self.network_lot_manager.borrow().is_none() {
            let city = ctx().city();
            *self.network_lot_manager.borrow_mut() = city.get_network_lot_manager();
        }
        if self.directory_files.borrow().is_empty()
            && let Some(rm) = crate::app_statics::rm()
        {
            let n = rm.get_segment_count();
            for i in 0..n {
                let Some(seg) = rm.get_segment_by_index(i) else { continue };
                if crate::lot_configuration_editor::directory_files_qi(&seg) {
                    let k = Rc::as_ptr(&seg).cast::<()>() as usize;
                    self.directory_files.borrow_mut().entry(k).or_insert(seg);
                }
            }
        }
        self.setup_lot_configuration_list();
    }

    fn first_editor(&self) -> Option<Rc<WinNetworkLotEditor>> {
        self.editors.borrow().values().next().cloned()
    }

    fn editor_key(e: &WinNetworkLotEditor) -> usize {
        std::ptr::from_ref::<WinNetworkLotEditor>(e) as usize
    }

    /// Shutdown: closes open editors (without asking or saving), removing each one still in the set. Releases and empties the segment set and the held pointers, then shuts down the base window.
    pub fn shutdown_impl(&self) -> bool {
        if !self.editors.borrow().is_empty() {
            while let Some(e) = self.first_editor() {
                e.base.close(false, false);
                let k = Self::editor_key(&e);
                self.editors.borrow_mut().remove(&k);
            }
            self.editors.borrow_mut().clear();
        }
        if !self.directory_files.borrow().is_empty() {
            let segs = std::mem::take(&mut *self.directory_files.borrow_mut());
            drop(segs);
        }
        let a = self.app_editor.borrow_mut().take();
        drop(a);
        let g = self.grid.borrow_mut().take();
        drop(g);
        let l = self.network_lot_manager.borrow_mut().take();
        drop(l);
        wgen::base::shutdown(self)
    }

    /// Request-close: closes open editors one at a time, asking and saving, and stops if one refuses. Once none remain, returns the segment set's result. With no editor and no segment set the result is undefined, so false is returned.
    pub fn do_request_close(&self) -> bool {
        let mut r = false;
        if !self.editors.borrow().is_empty() {
            loop {
                let e = self.first_editor().expect("editor");
                r = e.base.close(true, true);
                if !r {
                    return r;
                }
                if self.editors.borrow().is_empty() {
                    break;
                }
            }
        }
        let a = self.app_editor.borrow().clone();
        let Some(a) = a else { return r };
        a.vslot_0x30(0);
        false
    }

    /// Returns the selected row's ID parsed as hex from column 0, or 0 when nothing is selected.
    pub fn get_selected_lot_configuration_type(&self) -> u32 {
        let grid = self.grid.borrow().clone();
        let Some(sel) = grid_of(grid.as_ref()).get_selection() else { return 0 };
        let text = grid_of(grid.as_ref()).get_cell_text_value(0, sel.row).unwrap_or_default();
        av_win::controls::grid::script::ato_uint32_hex_a(text.as_bytes())
    }

    /// Returns true if any open editor reports it is editing the selected lot's exemplar. The first matching editor in set order decides.
    pub fn is_selected_lot_being_edited(&self) -> bool {
        if self.editors.borrow().is_empty() {
            return false;
        }
        let t = self.get_selected_lot_configuration_type();
        self.editors.borrow().values().any(|e| e.base.is_editing_exemplar(t))
    }

    /// Opens an editor for the selected lot, or for a new lot when `new_lot` is set. Without a selection nothing happens unless it is a new lot. If that lot is already open, a message box is shown instead.
    /// The exemplar key is empty for a new lot; otherwise it is the network lot exemplar type and group with the selected type.
    /// The editor window is created from its script under the 3D view, given the chooser and focus, and opened. If opening fails, a message box is shown, the child is removed and the editor is shut down. Otherwise it joins the open editors set.
    pub fn do_request_edit_lot_configuration(&self, new_lot: bool) {
        let t = self.get_selected_lot_configuration_type();
        if t == 0 && !new_lot {
            return;
        }
        if !new_lot && self.is_selected_lot_being_edited() {
            msg_box(self, "The lot you are trying to edit is already open for editing.");
            return;
        }
        let mut key = ResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if !new_lot {
            let t = self.get_selected_lot_configuration_type();
            if t == 0 {
                return;
            }
            key = ResourceKey {
                type_id: NETWORK_LOT_EXEMPLAR_TYPE,
                group_id: NETWORK_LOT_EXEMPLAR_GROUP,
                instance_id: t,
            };
        }
        let parent = view3d_win();
        let Some(w) = crate::app_statics::create_window_from_script_key(
            &NETWORK_EDITOR_SCRIPT_KEY,
            &parent,
            ID_NETWORK_EDITOR_WIN,
        ) else {
            return;
        };
        let ed = WinNetworkLotEditor::of(&w).expect("cSC4WinNetworkLotEditor");
        // The original adds a reference to the chooser (a cycle with `editors`); a Weak here.
        *ed.chooser.borrow_mut() = self.me.clone();
        self.get_window_manager().expect("cGZWin +0x8").set_focus(Some(&w));
        if ed.base.open(&key) {
            let k = WinNetworkLotChooser::editor_key(&ed);
            self.editors.borrow_mut().entry(k).or_insert(ed);
        } else {
            msg_box(self, "Unable to open the lot for editing.");
            parent.child_remove(&w);
            w.shutdown();
        }
    }

    /// Removes the closed editor from the open editors set and releases it.
    pub fn do_lot_configuration_editor_closed(&self, e: &WinNetworkLotEditor) {
        let k = Self::editor_key(e);
        let removed = self.editors.borrow_mut().remove(&k);
        drop(removed);
    }

    /// Message handler. The `PostInit` message triggers initialisation. A button message with code 0x287259f6 dispatches the buttons. Sort buttons sort in descending order when Ctrl (key 17) or Shift (key 16) is held; keyboard state is checked before the grid test. Other messages go to the base window.
    pub fn do_message_impl(&self, m: &mut Message) -> bool {
        if m.msg_type == MSG_NETWORK_CHOOSER_POST_INIT {
            self.post_init();
            return true;
        }
        if m.msg_type != 3 {
            return wgen::base::do_message(self, m);
        }
        if m.p1.trunc::<u32>() != NOTIFY_BUTTON {
            return true;
        }
        match m.p2.trunc::<u32>() {
            ID_BTN_CLOSE => {
                self.do_request_close();
            }
            id @ (ID_BTN_SORT_ID | ID_BTN_SORT_NAME) => {
                let kb = self.get_keyboard().expect("cGZWin +0x10");
                let order = i32::from(kb.is_key_down(17) || kb.is_key_down(16));
                let grid = self.grid.borrow().clone();
                if grid.is_none() {
                    return true;
                }
                let col = i32::from(id == ID_BTN_SORT_NAME);
                self.sort_column.set(col);
                self.sort_order.set(order);
                grid_of(grid.as_ref()).sort_column(col, order, true, None);
            }
            ID_BTN_EDIT => self.do_request_edit_lot_configuration(false),
            ID_BTN_NEW => self.do_request_edit_lot_configuration(true),
            _ => {}
        }
        true
    }
}

impl WinInterface for WinNetworkLotChooser {
    av_win::win_interface_ids! { WinNetworkLotChooser { dyn WinGenInterface } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinGenInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(r#gen.win);

    /// Forwards to the base window. `AddRef` and Release also forward, so the reference count is the base window's, held via the Rc.
    fn query_interface(&self, iid: u32) -> bool {
        wgen::base::query_interface(iid)
    }
    fn do_message(&self, m: &mut Message) -> bool {
        self.do_message_impl(m)
    }
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        wgen::base::set_area(self, l, t, r, b);
    }
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        wgen::base::is_point_in_window_screen_coordinates(self, x, y)
    }
    fn set_caption(&self, caption: &str) {
        wgen::base::set_caption(self, caption);
    }
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        wgen::base::set_cursor(self, cursor, update)
    }
    fn on_paint(&self) -> bool {
        wgen::base::on_paint(self)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_up(self, key, flags)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_down_l(self, x, y, flags)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_up_l(self, x, y, flags)
    }
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_move(self, x, y, flags)
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        wgen::base::on_command(self, code, p)
    }
}

impl WinGenInterface for WinNetworkLotChooser {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

// ===========================================================================
// WinNetworkLotEditor
// ===========================================================================

/// Network lot editor window. Holds, after the base lot configuration editor window: the chooser
/// (`chooser`), the network lot configuration being edited, the city's network lot manager, and
/// the network tool (GetNetworkTool(2, true)).
pub struct WinNetworkLotEditor {
    me: Weak<WinNetworkLotEditor>,
    /// The base lot configuration editor window.
    pub base: WinLotConfigurationEditor,
    /// The original holds a reference; a Weak here, since the chooser owns the editor.
    pub chooser: RefCell<Weak<WinNetworkLotChooser>>,
    pub network_lot_configuration: RefCell<Option<Rc<NetworkLotConfiguration>>>,
    pub network_lot_manager: RefCell<Option<Rc<dyn NetworkLotManagerInterface>>>,
    pub network_tool: RefCell<Option<Rc<dyn NetworkToolInterface>>>,
}

impl WinNetworkLotEditor {
    /// The data with the fields after the base window zeroed, as the constructor does,
    /// without the constructor's services.
    pub fn new_data(me: Weak<WinNetworkLotEditor>) -> WinNetworkLotEditor {
        WinNetworkLotEditor {
            me,
            base: WinLotConfigurationEditor::new_data(Weak::new()),
            chooser: RefCell::new(Weak::new()),
            network_lot_configuration: RefCell::new(None),
            network_lot_manager: RefCell::new(None),
            network_tool: RefCell::new(None),
        }
    }

    /// A window with `new_data` (no city needed).
    pub fn blank() -> Rc<WinNetworkLotEditor> {
        let rc = Rc::new_cyclic(|me| Self::new_data(me.clone()));
        let w: WinRef = rc.clone();
        win::Window::attach(&w);
        THREAD_STATE.with(|tls| tls.network_lot_editors.publish(&rc));
        rc
    }

    /// The network lot editor behind a window handle, read from this crate's typed slot. None for a window
    /// this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinNetworkLotEditor>> {
        THREAD_STATE.with(|tls| tls.network_lot_editors.get(handle))
    }

    /// Creates an editor. The base editor's extra fields are zeroed. The lot manager is taken from the city (with a reference added), a new network lot configuration is created, and the network tool for type 2 is taken from the network manager, given an extra reference and initialised. Neither the city nor the tool is null-checked.
    pub fn new() -> Rc<WinNetworkLotEditor> {
        let rc = Self::blank();
        let city = ctx().city();
        *rc.network_lot_manager.borrow_mut() = city.get_network_lot_manager();
        *rc.network_lot_configuration.borrow_mut() = Some(NetworkLotConfiguration::new());
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() (the original does not test)");
        let tool = nm.get_network_tool(NetworkManager_eNetworkType(2), true);
        let tool = tool.expect("GetNetworkTool(2, true) as cISC4NetworkTool (the original does not test)");
        *rc.network_tool.borrow_mut() = Some(tool.clone());
        tool.init();
        rc
    }

    /// The editor behind a window (the original casts the script's window).
    pub fn of(w: &WinRef) -> Option<Rc<WinNetworkLotEditor>> {
        Self::concrete(w)
    }

    fn nlc(&self) -> Rc<NetworkLotConfiguration> {
        self.network_lot_configuration.borrow().clone().expect("+0x328 (the original does not test)")
    }

    /// If a lot configuration is set, copies its ID and name into the network lot data, then replaces the network lot data's objects with copies of the configuration's objects.
    pub fn update_network_lot_configuration(&self) {
        let Some(lc) = self.base.lot_configuration.borrow().clone() else { return };
        let nlc = self.nlc();
        nlc.id_set(lc.id.get());
        *nlc.name.borrow_mut() = EngineString::from_str(lc.name.borrow().as_str());
        let src = lc.objects.borrow().clone();
        let mut v: Vec<Rc<LotConfigObject>> = Vec::new();
        if !src.is_empty() {
            v.reserve(src.len());
            for o in src.iter() {
                v.push(copy_object(o));
            }
        }
        *nlc.objects.borrow_mut() = Rc::new(v);
    }

    /// The reverse: copies the network lot data's ID and name into the lot configuration, and its objects into the configuration's object list.
    pub fn update_regular_lot_configuration(&self) {
        let Some(lc) = self.base.lot_configuration.borrow().clone() else { return };
        let nlc = self.nlc();
        lc.id.set(nlc.id_get());
        let mut name = EngineString::from_str("");
        NetworkLotConfigurationInterface::get_name(&*nlc, &mut name);
        *lc.name.borrow_mut() = name;
        let src = nlc.objects.borrow().clone();
        let mut v: Vec<Rc<LotConfigObject>> = Vec::new();
        if !src.is_empty() {
            v.reserve(src.len());
            for o in src.iter() {
                v.push(copy_object(o));
            }
        }
        *lc.objects.borrow_mut() = Rc::new(v);
    }

    /// Refreshes the 3D view. Demolishes the 3x3 lot area at (0, 0) and deletes the lots in it. If a configuration is set, updates the network lot data, sets it as the configuration for the next piece, and places the network occupant at (1, 1) with the piece. It goes on the network tool when the piece's top byte is 2, otherwise on the base's tool.
    pub fn refresh3_d_view(&self) {
        let dem = ctx().try_demolition();
        let lm = ctx().try_lot_manager();
        let region = refresh_region();
        let dem = dem.expect("SL::spDemolition (the original does not test)");
        dem.demolish_region(
            true,
            &region,
            Demolition_PrivilegeType(0),
            REFRESH_DEMOLISH_FLAGS,
            false,
            None,
            None,
            None,
            None,
            0,
            0,
        );
        lm.expect("SL::spLotManager (the original does not test)").delete_lots(0, 0, 3, 3);
        if self.base.lot_configuration.borrow().is_none() {
            return;
        }
        self.update_network_lot_configuration();
        let nlc = self.nlc();
        let as_iface: Rc<dyn NetworkLotConfigurationInterface> = nlc.clone();
        self.network_lot_manager
            .borrow()
            .clone()
            .expect("+0x330 (the original does not test)")
            .set_lot_configuration_for_next_piece(Some(&as_iface));
        let piece = nlc.network_piece_id_get().cast_unsigned();
        if piece & 0xff00_0000 == 0x0200_0000 {
            self.network_tool.borrow().clone().expect("+0x338").place_network_occupant_by_id(
                1,
                1,
                piece,
                true,
                NetworkManager_eNetworkType(0),
            );
        } else {
            base_tool_place(&self.base, piece);
        }
    }

    /// Default path is the data directory followed by `Exemplar/Networks/Lots/`.
    pub fn get_default_path(&self, s: &mut EngineString) {
        ::av_lib::sl_accessor::data_directory(s);
        s.append("Exemplar");
        s.append("/");
        s.append("Networks");
        s.append("/");
        s.append("Lots");
        s.append("/");
    }

    /// Creates a new lot configuration with piece 19200 set, via the base. On success, updates the network lot data.
    pub fn create_new_lot_configuration(&self) -> bool {
        self.nlc().network_piece_id_set(DEFAULT_NETWORK_PIECE);
        if !self.base.create_new_lot_configuration() {
            return false;
        }
        self.update_network_lot_configuration();
        true
    }

    /// Reads a lot configuration exemplar from the resource manager into a fresh configuration through the lot manager, then releases the exemplar. On success, copies the result into the regular lot configuration.
    pub fn read_lot_configuration_exemplar(&self, key: &ResourceKey) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original does not test)");
        let Some(res) = rm.get_resource(key, av_iface::IID_ISC_RES_EXEMPLAR) else { return false };
        let ex = res.role::<dyn av_iface::ResExemplarInterface>().expect("GetResource by the cISCResExemplar IID");
        self.base.create_new_lot_configuration();
        let holder = ex.as_isc_property_holder().expect("cISCResExemplar +0x30");
        let nlm = self.network_lot_manager.borrow().clone().expect("+0x330");
        let mgr = NetworkLotManager::concrete(&nlm).expect("+0x330 is a cSC4NetworkLotManager");
        let nlc = self.nlc();
        let ok = mgr.read_lot_configuration(&holder, Some(&nlc));
        if !ok {
            return false;
        }
        self.update_regular_lot_configuration();
        true
    }

    /// Shows the tile dialog from its script under the 3D view; returns 0 if the dialog is missing. Its text field shows the piece as `0x%x`. The window location is restored and saved around a modal show, and focus returns to this editor.
    /// On OK, the field's hex text becomes the piece, the data is marked changed, and the 3D view is refreshed. The dialog is shut down and released. Returns `0x42b7c356 & ~0xff | 1` on OK, otherwise 0.
    pub fn do_set_network_tile_ui(&self) -> u32 {
        let view = view3d_win();
        let Some(w) = crate::app_statics::create_window_from_script_key(&TILE_UI_SCRIPT_KEY, &view, ID_TILE_UI_WIN)
        else {
            return 0;
        };
        if let Some(c) = w.get_child_as(ID_TILE_UI_EDIT, IID_IGZWINTEXTEDIT) {
            let t = as_text_edit(&*c).expect("GetChildAs gave the cIGZWinTextEdit");
            let s = format!("0x{:x}", self.nlc().network_piece_id_get().cast_unsigned());
            t.set_text_string(&s, false);
        }
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&w), true);
        let wm = self.get_window_manager().expect("cGZWin +0x8");
        let r = wm.do_modal_win(&w);
        saver.save_window_location(Some(&w));
        let me: WinRef = self.me.upgrade().expect("self");
        wm.set_focus(Some(&me));
        let res = if r == ID_TILE_UI_OK {
            if let Some(c) = w.get_child_as(ID_TILE_UI_EDIT, IID_IGZWINTEXTEDIT) {
                let t = as_text_edit(&*c).expect("GetChildAs gave the cIGZWinTextEdit");
                let text = t.get_text_string();
                let v = av_win::controls::grid::script::ato_uint32_hex_a(text.as_bytes());
                self.nlc().network_piece_id_set(v.cast_signed());
                self.base.set_data_has_changed(true);
                self.refresh3_d_view();
            }
            (r & 0xffff_ff00) | 1
        } else {
            0
        };
        w.shutdown();
        drop(w);
        res
    }
}

// R-O1-04b: the virtual overrides of WinNetworkLotEditor. The base editor still calls its
// own Close/SaveAs/WriteLotData directly (no subclass dispatch in lot_configuration_editor.rs),
// so these are reached through the network editor's own callers.
impl WinNetworkLotEditor {
    /// Closes the editor via the base. If it closed, tells the chooser that this editor has closed (no null check). Returns the base result.
    pub fn close(&self, ask: bool, save: bool) -> bool {
        let r = self.base.close(ask, save);
        if !r {
            return r;
        }
        let chooser = self.chooser.borrow().upgrade().expect("+0x320 (the original does not test)");
        chooser.do_lot_configuration_editor_closed(self);
        r
    }

    /// Writes the lot data: updates the network lot data, then writes the lot configuration through the lot manager using the identity's segment. Returns that result.
    pub fn write_lot_data(&self) -> bool {
        self.update_network_lot_configuration();
        let nlm = self.network_lot_manager.borrow().clone().expect("+0x330 (the original does not test)");
        let cfg: Rc<dyn NetworkLotConfigurationInterface> = self.nlc();
        let seg = identity_segment_as_persist(&self.base);
        nlm.write_lot_configuration(Some(&cfg), seg.as_ref())
    }

    /// Save-as goes through the base. If it saved, the chooser rebuilds its list. Returns the base result.
    pub fn save_as(&self, copy: bool, report: bool, report_error: bool) -> bool {
        let r = self.base.save_as(copy, report, report_error);
        if !r {
            return r;
        }
        let chooser = self.chooser.borrow().upgrade().expect("+0x320 (the original does not test)");
        chooser.setup_lot_configuration_list();
        r
    }

    /// Shows the compatibilities dialog from its script under the 3D view; does nothing if the dialog is missing. It fills the 4x4 tile buttons (captioned `col:row`, checked from the row's bitmask), the rotation buttons, the flip option group, the spinner, the zone and wealth grids, and the slope spinners, each with its flag cleared. The first tile button's position and size set the grid the others are placed on.
    /// The window location is restored and saved around a modal show, and focus returns to this editor. On OK, everything is read back in the same order and the data is marked changed. The dialog is then shut down and released.
    pub fn do_network_compatibilities_ui(&self) {
        use av_win::controls::btn::{IID_IGZWINBTN, WinBtnInterface, as_btn};
        use av_win::controls::opt_grp::{IID_IGZWINOPTGRP, WinOptGrpInterface, as_opt_grp};
        use av_win::controls::spinner::{IID_IGZWINSPINNER, WinSpinnerInterface, as_spinner};
        let view = view3d_win();
        let Some(w) = crate::app_statics::create_window_from_script_key(&COMPAT_UI_SCRIPT_KEY, &view, ID_COMPAT_UI_WIN)
        else {
            return;
        };
        let cfg = self.nlc();
        // The 4x4 tile buttons, row by row. Unlike the original game, the first button's left, top,
        // width and height are kept in locals that the original never initializes when that button
        // is missing; here they are 0.
        let (mut l, mut t, mut bw, mut bh) = (0, 0, 0, 0);
        for row in 0..4u32 {
            for col in 0..4u32 {
                let Some(c) = w.get_child_as_recursive(compat_tile_btn_id(col, row), IID_IGZWINBTN) else { continue };
                if col == 0 && row == 0 {
                    l = c.get_l();
                    t = c.get_t();
                    bw = c.get_w();
                    bh = c.get_h();
                } else {
                    c.win_move_to(
                        l.wrapping_add((col.cast_signed()).wrapping_mul(bw)),
                        t.wrapping_add(bh.wrapping_mul(row.cast_signed())),
                    );
                }
                let btn = as_btn(&*c).expect("GetChildAs gave the cIGZWinBtn");
                WinBtnInterface::iface_set_caption(btn, &format!("{col}:{row}"));
                WinBtnInterface::set_checked(btn, compat_tile_bit(cfg.cell_mask_rows_get()[row as usize], col));
            }
        }
        for i in 0..4u32 {
            if let Some(c) = w.get_child_as_recursive(COMPAT_ROTATION_BTN_BASE.wrapping_add(i), IID_IGZWINBTN) {
                WinBtnInterface::set_checked(
                    as_btn(&*c).expect("GetChildAs gave the cIGZWinBtn"),
                    (cfg.rotation_mask_get() >> i) & 1 != 0,
                );
            }
        }
        if let Some(c) = w.get_child_as_recursive(ID_COMPAT_FLIP_OPT_GRP, IID_IGZWINOPTGRP) {
            WinOptGrpInterface::set_value(
                as_opt_grp(&*c).expect("GetChildAs gave the cIGZWinOptGrp"),
                flip_rule_to_opt(cfg.flip_rule_get()),
            );
        }
        let spinner_with = |id: u32, v: i32| -> Option<WinRef> {
            let c = w.get_child_as(id, IID_IGZWINSPINNER)?;
            let s = as_spinner(&*c).expect("GetChildAs gave the cIGZWinSpinner");
            WinSpinnerInterface::set_value(s, v);
            WinSpinnerInterface::set_spinner_flag(s, COMPAT_SPINNER_FLAG, false);
            Some(c)
        };
        let period = spinner_with(ID_COMPAT_PERIOD_SPINNER, i32::from(cfg.mask_period_get()));
        let grid_with = |id: u32, names: &[&str], bits: &RefCell<Vec<bool>>| -> Option<WinRef> {
            let g = w.get_child_as(id, IID_IGZWINGRID)?;
            fill_network_compat_grid(
                &*query_grid(&*g).expect("GetChildAs gave the cIGZWinGrid"),
                names,
                &bits.borrow(),
            );
            Some(g)
        };
        let zone = grid_with(ID_COMPAT_ZONE_GRID, &NETWORK_ZONE_TYPE_NAMES, &cfg.compatible_bits_60);
        let wealth = grid_with(ID_COMPAT_WEALTH_GRID, &NETWORK_WEALTH_NAMES, &cfg.compatible_bits_78);
        let min_slope = spinner_with(ID_COMPAT_MIN_SLOPE_SPINNER, av_iface::cvttss2si(cfg.min_area_slope_get()));
        let max_slope = spinner_with(ID_COMPAT_MAX_SLOPE_SPINNER, av_iface::cvttss2si(cfg.max_area_slope_get()));
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&w), true);
        let wm = self.get_window_manager().expect("cGZWin +0x8");
        let r = wm.do_modal_win(&w);
        saver.save_window_location(Some(&w));
        let me: WinRef = self.me.upgrade().expect("self");
        wm.set_focus(Some(&me));
        if r == ID_TILE_UI_OK {
            for row in 0..4u32 {
                let mut mask = cfg.cell_mask_rows_get();
                mask[row as usize] = 0;
                cfg.cell_mask_rows_set(mask);
                for col in 0..4u32 {
                    if let Some(c) = w.get_child_as_recursive(compat_tile_btn_id(col, row), IID_IGZWINBTN)
                        && WinBtnInterface::is_checked(as_btn(&*c).expect("GetChildAs gave the cIGZWinBtn"))
                    {
                        let mut mask = cfg.cell_mask_rows_get();
                        mask[row as usize] |= 1 << col;
                        cfg.cell_mask_rows_set(mask);
                    }
                }
            }
            let spin = |s: &Option<WinRef>| {
                let s = s.as_ref().expect("the original reads the spinner without testing it");
                WinSpinnerInterface::get_value(as_spinner(&**s).expect("cIGZWinSpinner"))
            };
            cfg.mask_period_set(spin(&period).trunc::<u8>());
            let grid = |g: &Option<WinRef>, bits: &RefCell<Vec<bool>>| {
                let g = g.as_ref().expect("the original calls GetSelection on the grid without testing it");
                read_network_compat_grid(&*query_grid(&**g).expect("cIGZWinGrid"), &mut bits.borrow_mut());
            };
            grid(&zone, &cfg.compatible_bits_60);
            grid(&wealth, &cfg.compatible_bits_78);
            cfg.min_area_slope_set(spin(&min_slope).to_f32_lossy());
            cfg.max_area_slope_set(spin(&max_slope).to_f32_lossy());
            cfg.rotation_mask_set(0);
            for i in 0..4u32 {
                if let Some(c) = w.get_child_as_recursive(COMPAT_ROTATION_BTN_BASE.wrapping_add(i), IID_IGZWINBTN)
                    && WinBtnInterface::is_checked(as_btn(&*c).expect("GetChildAs gave the cIGZWinBtn"))
                {
                    cfg.rotation_mask_set(cfg.rotation_mask_get() | (1 << i));
                }
            }
            if let Some(c) = w.get_child_as_recursive(ID_COMPAT_FLIP_OPT_GRP, IID_IGZWINOPTGRP) {
                cfg.flip_rule_set(opt_to_flip_rule(WinOptGrpInterface::get_value(
                    as_opt_grp(&*c).expect("cIGZWinOptGrp"),
                )));
            }
            self.base.set_data_has_changed(true);
        }
        drop((zone, wealth, period, min_slope, max_slope));
        w.shutdown();
    }

    /// Shows the edit-area popup at the given point, converted from the view's coordinates into this window, and handles the pick:
    /// 0: save. 1: save as (no copy, with reporting). 2: save as copy (with reporting). 4: lot name dialog. 5: tile dialog. 6: compatibilities dialog. 8: add flora. 9: add prop with flags 1 and 1. 11: go to 3D view. 12: refresh 3D view. 14: help.
    /// Separators and no pick do nothing.
    pub fn do_edit_area_menu(&self, x: i32, y: i32) {
        let items: Vec<EngineString> = NETWORK_EDIT_AREA_MENU.iter().map(|s| EngineString::from_str(s)).collect();
        let me: WinRef = self.me.upgrade().expect("self");
        let (mut px, mut py) = (x, y);
        let view = self.base.view_win_bmp.borrow().clone().expect("+0x1e8 (PostInit)");
        view.window_to_window_coordinates(Some(&me), &mut px, &mut py);
        let pick = ::av_lib::utility::do_popup_string_list_menu(Some(&me), px, py, &items, None, 0);
        self.get_window_manager().expect("cGZWin +0x8").set_focus(Some(&me));
        match pick {
            0 => {
                self.base.save(true, true);
            }
            14 => {
                self.base.do_show_help_ui(0);
            }
            5 => {
                self.do_set_network_tile_ui();
            }
            6 => self.do_network_compatibilities_ui(),
            4 => {
                self.base.do_set_lot_name_ui();
            }
            2 => {
                self.save_as(true, true, true);
            }
            1 => {
                self.save_as(false, true, true);
            }
            8 => self.base.do_add_new_flora(),
            9 => self.base.do_add_new_prop(true, true),
            12 => self.refresh3_d_view(),
            11 => {
                self.base.go_to3_d_view();
            }
            _ => {}
        }
    }
}

/// Script key and window ID of the compatibilities dialog.
pub const COMPAT_UI_SCRIPT_KEY: ResourceKey =
    ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0x49d5_5c68 };
pub const ID_COMPAT_UI_WIN: u32 = 0x49d5_5c68;
/// The 4x4 tile buttons: `0x49d56570 + 4 * row + col` (1238721904).
pub const COMPAT_TILE_BTN_BASE: u32 = 0x49d5_6570;
/// The rotation buttons: `0x8c3bd6d9 + i`, bit i of the rotation mask.
pub const COMPAT_ROTATION_BTN_BASE: u32 = 0x8c3b_d6d9;
/// The flip option group (742278441, option group type -1590465344): the flip rule value + 1.
pub const ID_COMPAT_FLIP_OPT_GRP: u32 = 0x2c3e_4529;
/// The spinners (spinner type 1630331075), with ids -1434338698, -1441687442 and -1441687441.
pub const ID_COMPAT_PERIOD_SPINNER: u32 = 0xaa81_ba76;
pub const ID_COMPAT_MIN_SLOPE_SPINNER: u32 = 0xaa11_986e;
pub const ID_COMPAT_MAX_SLOPE_SPINNER: u32 = 0xaa11_986f;
/// SetSpinnerFlag(16384, false) on each spinner.
pub const COMPAT_SPINNER_FLAG: u32 = 0x4000;
/// The grids (WinGridInterface -626607682): zone types (1228952384) and wealth (1228952386).
pub const ID_COMPAT_ZONE_GRID: u32 = 0x4940_5340;
pub const ID_COMPAT_WEALTH_GRID: u32 = 0x4940_5342;

/// Zone type names shown in the zone grid.
pub const NETWORK_ZONE_TYPE_NAMES: [&str; 16] = [
    "Unzoned",
    "Low Density Residential",
    "Medium Density Residential",
    "High Density Residential",
    "Low Density Commercial",
    "Medium Density Commercial",
    "High Density Commercial",
    "Resource Industrial",
    "Light Industrial",
    "Heavy Industrial",
    "Military",
    "Airport",
    "Seaport",
    "Spaceport",
    "Landfill",
    "Plopped Building",
];
/// Rows of the wealth grid.
pub const NETWORK_WEALTH_NAMES: [&str; 4] = ["No Wealth", "Low Wealth", "Medium Wealth", "High Wealth"];

/// The fifteen entries of the edit-area menu, in display order.
pub const NETWORK_EDIT_AREA_MENU: [&str; 15] = [
    "Save (Control-S)",
    "Save As... (Control-Shift-S)",
    "Save a Copy As... (Control-Alt-S)",
    "---",
    "Set Lot Name...",
    "Set Network Piece Id",
    "Set Lot Compatibilities...",
    "---",
    "Add New Flora... (F)",
    "Add New Prop... (P)",
    "---",
    "Go To 3D View (G)",
    "Refresh 3D View (R)",
    "---",
    "Help... (F1)",
];

/// The tile button of (col, row): `0x49d56570 + 4 * row + col`.
pub fn compat_tile_btn_id(col: u32, row: u32) -> u32 {
    COMPAT_TILE_BTN_BASE.wrapping_add(4 * row).wrapping_add(col)
}

/// Bit `col` of a row's byte (`btl col`).
pub fn compat_tile_bit(mask: u8, col: u32) -> bool {
    (u32::from(mask) >> (col & 31)) & 1 != 0
}

/// The flip option group's value: the flip rule byte + 1 (an int: 255 gives 256).
pub fn flip_rule_to_opt(f99: u8) -> u32 {
    u32::from(f99) + 1
}

/// Back: `(u8)(GetValue() + 255)`.
pub fn opt_to_flip_rule(v: u32) -> u8 {
    v.wrapping_add(255).trunc::<u8>()
}

/// Sets the grid to act like a listbox (2, 32, false) and clears any selection. Each row i shows its index in column 0 and its name in column 1, with cells not editable. Row i is selected when bit i is set.
/// Bits beyond the end of `bits` are treated as false rather than read past the slice.
pub fn fill_network_compat_grid(grid: &dyn WinGridInterface, names: &[&str], bits: &[bool]) {
    grid.act_like_a_listbox(2, 32, false);
    grid.clear_selection();
    for (row, name) in names.iter().enumerate() {
        let num = format!("{row}");
        grid.set_cell_text_value(0, row.trunc::<i32>(), Some(num.as_bytes()), num.len().trunc::<u32>(), 1, false);
        grid.set_cell_text_value(1, row.trunc::<i32>(), Some(name.as_bytes()), name.len().trunc::<u32>(), 1, false);
        if bits.get(row).copied().unwrap_or(false) {
            grid.add_cell_to_selection(0, row.trunc::<i32>(), true);
        }
    }
}

/// Reads the selection of up to 32 cells. Clears all bits in `bits` up to its length, then sets bit `row` for each selected cell.
/// A row past the end of `bits`, or a negative row, is ignored rather than written outside the vector.
pub fn read_network_compat_grid(grid: &dyn WinGridInterface, bits: &mut [bool]) {
    let mut count = 32;
    let mut cells = Vec::new();
    grid.get_selection_array(Some(&mut cells), &mut count);
    bits.fill(false);
    for c in cells.iter().take(count.max(0).wrap::<usize>()) {
        if let Some(b) = usize::try_from(c.row).ok().and_then(|i| bits.get_mut(i)) {
            *b = true;
        }
    }
}

impl Drop for WinNetworkLotEditor {
    /// Releases the owned resources in a fixed order. The base editor is dropped afterwards. The chooser handle is a weak reference, so nothing needs releasing for it.
    fn drop(&mut self) {
        drop(self.network_tool.get_mut().take());
        drop(self.network_lot_manager.get_mut().take());
        drop(self.network_lot_configuration.get_mut().take());
    }
}

/// Returns the base editor's identity segment as a persist-DB segment, for writing the lot configuration.
fn identity_segment_as_persist(base: &WinLotConfigurationEditor) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
    let seg = base.identity.borrow().segment.clone()?;
    seg.as_persist_db_segment()
}

/// The copy constructor of a lot configuration object, including its list of unsigned integers.
fn copy_object(o: &Rc<LotConfigObject>) -> Rc<LotConfigObject> {
    Rc::new((**o).clone())
}

/// `Refresh3DView`'s `CellRegion`<i32>: bounds (0, 0, 3, 3), both stride fields set to 4
/// (the `17179869188` store), one word per row (stride 1), four rows filled with -1 (a row
/// table of 32, three rows of 4, and the loop from 3 to 4).
pub fn refresh_region() -> CellRegion<i32> {
    CellRegion {
        bounds: GridRect { x1: 0, y1: 0, x2: 3, y2: 3 },
        unused_10: 0,
        width: 4,
        height: 4,
        row_word_count: 1,
        rows: vec![vec![0xffff_ffff]; 4],
    }
}

/// Places the piece by id through the base tool, in the else branch of the 3D view refresh. The tool handle is not null-checked.
fn base_tool_place(base: &WinLotConfigurationEditor, piece: u32) {
    let slot = base.network_tool_0.borrow().clone().expect("+0x298 (the original does not test)");
    let tool = slot.as_network_tool().expect("+0x298 is the editor's cISC4NetworkTool");
    tool.place_network_occupant_by_id(1, 1, piece, true, NetworkManager_eNetworkType(0));
}

/// The class itself as a face keyed by its CLSID 0x29ab0142 (the C pattern (3) of
/// docs/ARCHITECTURE.md "Type-safe seams"; port-only), for the chooser, which casts the window
/// its script made to WinNetworkLotEditor.
impl framework::object::InterfaceId for WinNetworkLotEditor {
    const IID: u32 = 0x29ab_0142;
}
framework::role_slot!(WinNetworkLotEditor);

impl WinInterface for WinNetworkLotEditor {
    av_win::win_interface_ids! { WinNetworkLotEditor { dyn WinGenInterface } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinGenInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(base.r#gen.win);

    // The editor's own DoMessage/Init/Shutdown overrides are R-O1-04b's or the base's: forward
    // to the base editor's.
    fn query_interface(&self, iid: u32) -> bool {
        wgen::base::query_interface(iid)
    }
    fn do_message(&self, m: &mut Message) -> bool {
        self.base.do_message_impl(m)
    }
    fn init(&self) -> bool {
        self.base.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.base.shutdown_impl()
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        wgen::base::set_area(self, l, t, r, b);
    }
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        wgen::base::is_point_in_window_screen_coordinates(self, x, y)
    }
    fn set_caption(&self, caption: &str) {
        wgen::base::set_caption(self, caption);
    }
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        wgen::base::set_cursor(self, cursor, update)
    }
    fn on_paint(&self) -> bool {
        wgen::base::on_paint(self)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_up(self, key, flags)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_down_l(self, x, y, flags)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_up_l(self, x, y, flags)
    }
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_move(self, x, y, flags)
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        wgen::base::on_command(self, code, p)
    }
}

impl WinGenInterface for WinNetworkLotEditor {
    fn win_gen(&self) -> &WinGen {
        &self.base.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

#[cfg(test)]
mod tests_refresh_3d_view;

/// Checks the zone names and the menu and compatibility IDs against reference data.
#[cfg(test)]
mod tests_ui;
