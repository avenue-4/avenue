//! Editor shutdown, the blocking-lot occupant filter and this unit's statics. The editor window and its file browser are covered elsewhere.

use av_api::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};

use framework::libcxx::UnorderedMap;
use framework::string::EngineString;

/// The two virtuals of the lot configuration editor that Shutdown calls on itself.
/// The class has no runtime type information in the original binary, so the slots keep their
/// numbers as names.
pub trait LotConfigurationEditorVirtuals {
    /// Asked first; returns a bool.
    fn vslot_0x28(&self) -> bool;
    /// Called with 0 when the first check says yes.
    fn vslot_0x30(&self, a: u32);
}

/// The lot configuration editor. Its initialized flag is kept at a small offset from the start of
/// the struct.
#[derive(Debug, Default)]
pub struct LotConfigurationEditor {
    pub initialized: bool,
}

impl LotConfigurationEditor {
    /// When initialized, calls `vslot_0x28()` and, if that returns true, `vslot_0x30(0)`; then clears the initialized flag.
    pub fn shutdown(&mut self, v: &dyn LotConfigurationEditorVirtuals) -> bool {
        if !self.initialized {
            return true;
        }
        if v.vslot_0x28() {
            v.vslot_0x30(0);
        }
        self.initialized = false;
        true
    }
}

/// Occupant type codes checked by the blocking-lot filter.
pub const K_TYPE_PROP: u32 = 0xa823_821e;
pub const K_TYPE_BUILDING: u32 = 0x2781_28a0;
pub const K_TYPE_FLORA: u32 = 0x7475_8926;
pub const K_TYPE_NETWORK: u32 = 0xc772_bf98;

/// cLCEBlockingLotOccupantFilter (an OccupantFilter).
#[derive(Debug, Default)]
pub struct LCEBlockingLotOccupantFilter;

impl LCEBlockingLotOccupantFilter {
    /// Whether an occupant of the given type blocks the lot: props, buildings, flora and networks.
    pub fn is_occupant_type_included(&self, t: u32) -> bool {
        matches!(t, K_TYPE_PROP | K_TYPE_BUILDING | K_TYPE_FLORA | K_TYPE_NETWORK)
    }
}

// Nothing beyond the base destructors; the struct's drop handles the rest.

thread_local! {
    /// Prop family name lookup from unsigned key to EngineString, with a max load factor of 1.0.
    pub static PROP_FAMILY_NAME_MAP: RefCell<UnorderedMap<u32, EngineString>> = RefCell::new(UnorderedMap::new());
    /// Building family name lookup.
    pub static BUILDING_FAMILY_NAME_MAP: RefCell<UnorderedMap<u32, EngineString>> = RefCell::new(UnorderedMap::new());
    /// Flora family name lookup.
    pub static FLORA_FAMILY_NAME_MAP: RefCell<UnorderedMap<u32, EngineString>> = RefCell::new(UnorderedMap::new());
}

/// Initializes the three empty family name maps above. The header constants are defined once, where their types live.
pub fn global_init() {
    PROP_FAMILY_NAME_MAP.with(|_| ());
    BUILDING_FAMILY_NAME_MAP.with(|_| ());
    FLORA_FAMILY_NAME_MAP.with(|_| ());
}

// ===========================================================================
// R-O0-16a: WinLotConfigurationChooser and the first WinLotConfigurationEditor methods.
// ===========================================================================

use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_iface::LotConfigurationHash;
use av_iface::LotConfigurationInterface;
use av_networks::lot_configuration::{LotConfiguration, LotConfigurationObject};
use av_win::controls::r#gen::{self as wgen, WinGen, WinGenInterface};
use av_win::controls::grid::{WinGridInterface, query_grid};
use av_win::flags::INITIALIZED;
use av_win::message::Message;
use av_win::rz::Cursor;
use av_win::win::{self, WinInterface, WinRef};
use framework::libcxx::{ByAddress, UnorderedSet};

use av_iface::iface::ResourceKey;

/// Interface ID of the grid window class, looked up at post-init.
pub const IID_IGZWINGRID: u32 = 0xdaa6_b9be;
/// The chooser's grid child (`GetChildAs`, 0x91c91ba).
pub const ID_CHOOSER_GRID: u32 = 0x091c_91ba;
/// The message the chooser posts to itself from Init and handles as `PostInit` (0x920b687).
pub const MSG_CHOOSER_POST_INIT: u32 = 0x0920_b687;
/// PersistDBSegmentDirectoryFiles IID (0x856c8cf7).
pub const IID_IGZPERSISTDBSEGMENTDIRECTORYFILES: u32 = 0x856c_8cf7;
/// The button notification code of the chooser's message handler.
pub const NOTIFY_BUTTON: u32 = 0x2872_59f6;
/// Buttons: delete (0x91c91bd), new (0x91c91bb), edit (0x91c91bc), sort by ID (0x942d1cb),
/// sort by name (0x942d1cc), close (0x42b7c353).
pub const ID_BTN_DELETE: u32 = 0x091c_91bd;
pub const ID_BTN_NEW: u32 = 0x091c_91bb;
pub const ID_BTN_EDIT: u32 = 0x091c_91bc;
pub const ID_BTN_SORT_ID: u32 = 0x0942_d1cb;
pub const ID_BTN_SORT_NAME: u32 = 0x0942_d1cc;
pub const ID_BTN_CLOSE: u32 = 0x42b7_c353;
/// The editor window: script key {0, 0x96a006b0, 0x9234182}, child ID 0xc9235387.
pub const EDITOR_SCRIPT_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0x0923_4182 };
pub const ID_EDITOR_WIN: u32 = 0xc923_5387;
/// Lot configuration exemplar key: type 0x6534284a, group 0xa8fbd372 (`GetSelectedLotConfigurationKey`).
pub const LOT_EXEMPLAR_TYPE: u32 = 0x6534_284a;
pub const LOT_EXEMPLAR_GROUP: u32 = 0xa8fb_d372;
/// WinMsgBox "Yes" button ID (0x5301814a).
pub const MSGBOX_YES: i32 = 0x5301_814a;
/// The caption of the error boxes ("No can do", inline in the code).
pub const CAPTION_NO_CAN_DO: &str = "No can do";

/// Fixed part of the message box shown when a lot's exemplar is read.
pub const LOT_CHANGED_TEXT: &str = "This lot has components that have changed since the last edit.";

/// The lot configuration manager behind `SL::spLotConfigurationManager`: `ReadLotConfiguration` and
/// `WriteLotConfiguration` are not virtual. Unlike the original game, the `dyn` reaches the
/// concrete type through a concrete interface that exists only in Avenue.
fn concrete_lcm(
    lcm: &std::rc::Rc<dyn av_iface::LotConfigurationManagerInterface>,
) -> std::rc::Rc<::av_city::lot_configuration_manager::LotConfigurationManager> {
    ::av_city::lot_configuration_manager::LotConfigurationManager::concrete(lcm)
        .expect("SL::spLotConfigurationManager is not a cSC4LotConfigurationManager")
}

/// The segment calls the chooser makes through the lot configuration identity info:
/// delete the exemplar's record. The segment interface in avenue has no such call.
pub trait LotExemplarSegment {
    /// Deletes the record of the exemplar with the given key.
    fn delete_record(&self, key: &ResourceKey) -> bool;
    /// Returns the persist-DB segment that the lot data writer is passed.
    fn as_persist_db_segment(&self) -> Option<Rc<dyn av_iface::PersistDBSegment>>;
}

/// The lot configuration identity info: the ID, the exemplar key, the EngineString file path,
/// the segment, and the segment as the directory files interface.
#[derive(Default)]
pub struct LotConfigurationIdentityInfo {
    pub id: u32,
    pub key: Option<ResourceKey>,
    pub path: String,
    pub segment: Option<Rc<dyn LotExemplarSegment>>,
    pub directory_files: Option<Rc<dyn LotExemplarDirectoryFiles>>,
}

/// The directory files calls that `GetIdentityInfoForLotConfigurationExemplarKey` makes:
/// the file path of a key (written into the string out-parameter).
pub trait LotExemplarDirectoryFiles {
    /// Returns the file path for the key.
    fn get_path_for_key(&self, key: &ResourceKey, path: &mut String);
    /// The segment's directory (`GetIdentityInfoForLotConfigurationExemplarPath`).
    fn get_directory(&self, out: &mut EngineString);
    /// The key of the file `name`.`ext` (written in place), true when found.
    fn get_key_for_file_name(&self, name: &EngineString, ext: &EngineString, key: &mut ResourceKey) -> bool;
}

/// The segment for a key, and the segment as the directory files interface (None when the query
/// fails).
pub struct FoundLotExemplarSegment {
    pub segment: Rc<dyn LotExemplarSegment>,
    pub directory_files: Option<Rc<dyn LotExemplarDirectoryFiles>>,
}

/// Queries the segment for the directory-files interface (0x856c8cf7). None of the port's segments provide it: the packed-file segments answer only their own IDs, and the directory-files segment is not ported. The failed query makes the caller return false or skip the segment, which is what `None` gives.
fn directory_files_segment(_seg: &av_iface::iface::SegmentRef) -> Option<FoundLotExemplarSegment> {
    None
}

/// Test the chooser's post-init applies before keeping a segment: it queries for the directory-files interface (0x856c8cf7). As with [`directory_files_segment`], none of the port's segments provides it.
pub fn directory_files_qi(seg: &av_iface::iface::SegmentRef) -> bool {
    directory_files_segment(seg).is_some()
}

/// Finds the first resource-manager segment, front to back, whose record test accepts the key, then queries it for the directory-files interface (0x856c8cf7).
fn find_lot_exemplar_segment(key: &ResourceKey) -> Option<FoundLotExemplarSegment> {
    let rm = crate::app_statics::rm()?;
    let seg =
        (0..rm.get_segment_count()).filter_map(|i| rm.get_segment_by_index(i)).find(|s| s.test_for_record(key))?;
    directory_files_segment(&seg)
}

/// Lists the segments from `SL::spRM` (the count and then the list, in the deque's order) and
/// queries the directory files interface of each; only the ones that answer go in (the caller skips
/// the others). None: no `SL::spRM`.
fn lot_exemplar_segments() -> Option<Vec<FoundLotExemplarSegment>> {
    let rm = crate::app_statics::rm()?;
    let segs: Vec<av_iface::iface::SegmentRef> =
        (0..rm.get_segment_count()).filter_map(|i| rm.get_segment_by_index(i)).collect();
    Some(segs.iter().filter_map(directory_files_segment).collect())
}

/// Child windows the editor's post-init looks up: the 2D view (a bitmap window), a flat rect and the status text.
pub const ID_EDITOR_VIEW_BMP: u32 = 0x6923_52b5;
pub const ID_EDITOR_FLAT_RECT: u32 = 0x6946_da25;
pub const ID_EDITOR_STATUS_TEXT: u32 = 0x2923_5446;
/// Colour type {3, 16} for the 2D view's buffer, set at post-init.
pub const EDITOR_VIEW_COLOR_TYPE: u32 = 3;

/// The network tools `PostInit` gets: Shutdown calls each tool's Shutdown.
pub struct EditorNetworkTool(pub Rc<dyn av_iface::NetworkToolInterface>);

impl EditorShutdownSlot for EditorNetworkTool {
    fn vslot_0x20(&self) {
        self.0.shutdown();
    }
    fn as_network_tool(&self) -> Option<Rc<dyn av_iface::NetworkToolInterface>> {
        Some(self.0.clone())
    }
}

fn grid_of(w: Option<&WinRef>) -> Rc<dyn WinGridInterface> {
    // The original calls the grid without a null test.
    query_grid(&**w.expect("cSC4WinLotConfigurationChooser: no grid")).expect("grid")
}

fn msg_box(win: &dyn WinInterface, text: &str, caption: &str, style: u32) -> i32 {
    // Shows a message box through the window manager of the window.
    win.get_window_manager().expect("cGZWin +0x8").msg_box(text, caption, style)
}

/// The lot configuration chooser window: the general window base, then the app's lot configuration
/// editor, the grid, the lot configuration manager, the set of directory files, the set of editors,
/// the sort column, and the sort order.
pub struct WinLotConfigurationChooser {
    me: Weak<WinLotConfigurationChooser>,
    pub r#gen: WinGen,
    pub app_editor: RefCell<Option<Rc<dyn LotConfigurationEditorVirtuals>>>,
    pub grid: RefCell<Option<WinRef>>,
    pub lcm: RefCell<Option<Rc<dyn av_iface::LotConfigurationManagerInterface>>>,
    /// Ordered by pointer; here ordered by address.
    pub directory_files: RefCell<BTreeMap<usize, av_iface::iface::SegmentRef>>,
    /// Ordered by pointer; here ordered by address.
    pub editors: RefCell<BTreeMap<usize, Rc<WinLotConfigurationEditor>>>,
    /// The sort column and sort order.
    pub sort_column: Cell<i32>,
    pub sort_order: Cell<i32>,
}

impl WinLotConfigurationChooser {
    /// Creates the chooser with an empty window base, null pointers, both sets empty, and the sort column and order at 0.
    pub fn new() -> Rc<WinLotConfigurationChooser> {
        let rc = Rc::new_cyclic(|me| WinLotConfigurationChooser {
            me: me.clone(),
            r#gen: WinGen::new_data(),
            app_editor: RefCell::new(None),
            grid: RefCell::new(None),
            lcm: RefCell::new(None),
            directory_files: RefCell::new(BTreeMap::new()),
            editors: RefCell::new(BTreeMap::new()),
            sort_column: Cell::new(0),
            sort_order: Cell::new(0),
        });
        let w: WinRef = rc.clone();
        win::Window::attach(&w);
        rc
    }

    // Releases the held pointers and drops both sets; the rest is the fields' drop.

    /// Clears the grid. If the manager is present, adds one row per lot configuration, gathered by filter into an unordered set so rows follow that set's iteration order. Column 0 holds the ID formatted as `0x%08x`, column 1 the name. Then sorts by the stored sort column and order.
    pub fn setup_lot_configuration_list(&self) {
        let grid = self.grid.borrow().clone();
        grid_of(grid.as_ref()).clear_all_cells();
        let Some(lcm) = self.lcm.borrow().clone() else { return };
        let mut set: UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash> =
            UnorderedSet::new();
        lcm.get_lot_configurations_by_filter(&mut set, None);
        if !set.is_empty() {
            for (row, lc) in set.iter().enumerate() {
                let id = format!("0x{:08x}", lc.0.get_id().cast_unsigned());
                let mut name = EngineString::from_str("");
                lc.0.get_name(&mut name);
                let g = grid_of(grid.as_ref());
                g.set_cell_text_value(0, row.trunc::<i32>(), Some(id.as_bytes()), id.len().trunc::<u32>(), 1, false);
                let n = name.as_str().as_bytes().to_vec();
                g.set_cell_text_value(1, row.trunc::<i32>(), Some(&n), n.len().trunc::<u32>(), 1, false);
            }
        }
        if grid.is_some() {
            grid_of(grid.as_ref()).sort_column(self.sort_column.get(), self.sort_order.get(), true, None);
        }
    }

    /// Sets the grid child as a two-column single-selection list box and takes a reference to the lot configuration manager. Collects the resource manager's segments that provide the directory-files interface (0x856c8cf7) into the directory set, then populates the list.
    pub fn post_init(&self) {
        if self.grid.borrow().is_none() {
            let g = self.get_child_as(ID_CHOOSER_GRID, IID_IGZWINGRID);
            *self.grid.borrow_mut() = g;
            grid_of(self.grid.borrow().as_ref()).act_like_a_listbox(2, 1, false);
        }
        if self.lcm.borrow().is_none()
            && let Some(l) = ctx().try_lot_configuration_manager()
        {
            *self.lcm.borrow_mut() = Some(l);
        }
        if self.directory_files.borrow().is_empty()
            && let Some(rm) = crate::app_statics::rm()
        {
            let n = rm.get_segment_count();
            for i in 0..n {
                let Some(seg) = rm.get_segment_by_index(i) else { continue };
                if directory_files_qi(&seg) {
                    let k = Rc::as_ptr(&seg).cast::<()>() as usize;
                    self.directory_files.borrow_mut().entry(k).or_insert(seg);
                }
            }
        }
        self.setup_lot_configuration_list();
    }

    fn first_editor(&self) -> Option<Rc<WinLotConfigurationEditor>> {
        self.editors.borrow().values().next().cloned()
    }

    fn editor_key(e: &WinLotConfigurationEditor) -> usize {
        std::ptr::from_ref::<WinLotConfigurationEditor>(e) as usize
    }

    /// While editors remain, closes the first one with `Close(false, false)`; if it is still in the set, releases and erases it. Then empties the sets, releases the held pointers and shuts down the base window.
    pub fn shutdown_impl(&self) -> bool {
        if !self.editors.borrow().is_empty() {
            while let Some(e) = self.first_editor() {
                e.close(false, false);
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
        let l = self.lcm.borrow_mut().take();
        drop(l);
        wgen::base::shutdown(self)
    }

    /// Asks each open editor to close in turn with `Close(true, true)`, stopping at the first refusal, then notifies the held object with 0. Returns the close result, or false after the notification; with no editor and no held object the result is false.
    pub fn do_request_close(&self) -> bool {
        let mut r = false;
        if !self.editors.borrow().is_empty() {
            loop {
                let e = self.first_editor().expect("editor");
                r = e.close(true, true);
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

    /// Parses the selected row's column-0 text as a hex number, or returns 0 when nothing is selected.
    pub fn get_selected_lot_configuration_type(&self) -> u32 {
        let grid = self.grid.borrow().clone();
        let Some(sel) = grid_of(grid.as_ref()).get_selection() else { return 0 };
        let text = grid_of(grid.as_ref()).get_cell_text_value(0, sel.row).unwrap_or_default();
        av_win::controls::grid::script::ato_uint32_hex_a(text.as_bytes())
    }

    /// True when an open editor's lot type matches the selected type.
    pub fn is_selected_lot_being_edited(&self) -> bool {
        if self.editors.borrow().is_empty() {
            return false;
        }
        let t = self.get_selected_lot_configuration_type();
        self.editors.borrow().values().any(|e| e.lot_configuration_id.get() == t)
    }

    /// Looks up the selected type through the lot configuration manager. The key is built from the fixed values 0x6534284a and 0xa8fbd372 and the selected type's ID.
    pub fn selected_lot_configuration_key(&self) -> Option<ResourceKey> {
        let t = self.get_selected_lot_configuration_type();
        let lcm = ctx().try_lot_configuration_manager()?;
        if t == 0 {
            return None;
        }
        let lc = lcm.get_lot_configuration(t)?;
        Some(ResourceKey {
            type_id: LOT_EXEMPLAR_TYPE,
            group_id: LOT_EXEMPLAR_GROUP,
            instance_id: lc.get_id().cast_unsigned(),
        })
    }

    /// If the selection is not already open, builds the key (none for a new lot) and creates the editor window from its script under the 3D view window. Hands it the chooser and the held pointer, gives it focus and opens it. If opening fails, shows a message box and removes and shuts down the window; otherwise keeps it in the open-editors set. If the selection is already open, shows a message box instead.
    pub fn do_request_edit_lot_configuration(&self, new_lot: bool) {
        if self.get_selected_lot_configuration_type() == 0 {
            return;
        }
        if self.is_selected_lot_being_edited() {
            msg_box(self, "The lot you are trying to edit is already open for editing.", CAPTION_NO_CAN_DO, 0x1_0000);
            return;
        }
        let mut key = ResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if !new_lot {
            let Some(selected) = self.selected_lot_configuration_key() else { return };
            key = selected;
        }
        let parent = view3d_win();
        let Some(w) = crate::app_statics::create_window_from_script_key(&EDITOR_SCRIPT_KEY, &parent, ID_EDITOR_WIN)
        else {
            return;
        };
        let ed = WinLotConfigurationEditor::of(&w).expect("cSC4WinLotConfigurationEditor");
        *ed.chooser.borrow_mut() = self.me.clone();
        *ed.app_editor.borrow_mut() = self.app_editor.borrow().clone();
        self.get_window_manager().expect("cGZWin +0x8").set_focus(Some(&w));
        if ed.open(&key) {
            let k = Self::editor_key(&ed);
            self.editors.borrow_mut().entry(k).or_insert(ed);
        } else {
            msg_box(self, "Unable to open the lot for editing.", CAPTION_NO_CAN_DO, 0x1_0000);
            parent.child_remove(&w);
            w.shutdown();
        }
    }

    /// Finds the row whose column-0 text equals the formatted ID and deletes that row on a match. Returns 0.
    pub fn remove_lot_configuration_type_from_grid(&self, t: u32) -> i32 {
        let s = format!("0x{t:08x}");
        let grid = self.grid.borrow().clone();
        let (mut c, mut r) = (0, 0);
        if grid_of(grid.as_ref()).find_cell_text(
            Some(s.as_bytes()),
            s.len().trunc::<u32>(),
            0,
            1,
            0,
            i32::MAX,
            &mut c,
            &mut r,
            true,
        ) {
            grid_of(grid.as_ref()).delete_rows(r, 1, 0);
        }
        0
    }

    /// Refuses if the lot is open for editing. Otherwise gets the identity info and asks Yes/No. On Yes: a missing or read-only file produces an error naming it; a failed record delete shows "Unknown error"; success removes the grid row and the manager's entry.
    pub fn do_request_delete_lot_configuration(&self) {
        if self.get_selected_lot_configuration_type() == 0 {
            return;
        }
        if self.is_selected_lot_being_edited() {
            msg_box(
                self,
                "The lot you are trying to delete is currently open for editing.",
                CAPTION_NO_CAN_DO,
                0x1_0000,
            );
            return;
        }
        let mut info = LotConfigurationIdentityInfo::default();
        let t = self.get_selected_lot_configuration_type();
        if !WinLotConfigurationEditor::get_identity_info_for_lot_configuration_type(t, &mut info) {
            return;
        }
        let r = msg_box(self, "Are you sure you want to delete the selected item?", "Are you sure", 1);
        if r != MSGBOX_YES {
            return;
        }
        if !framework::file::DiskFile::exists(&info.path) || !file_is_writable(&info.path) {
            let text = format!(
                "The exemplar you are trying to delete is either non-existant or write-protected.\n\n{}",
                info.path
            );
            msg_box(self, &text, CAPTION_NO_CAN_DO, 0x1_0000);
            return;
        }
        let key = info.key.unwrap_or(ResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
        if !info.segment.as_ref().expect("info +0x38").delete_record(&key) {
            msg_box(self, "Unknown error trying to delete item.", CAPTION_NO_CAN_DO, 0);
            return;
        }
        self.remove_lot_configuration_type_from_grid(info.id);
        let lcm = ctx().lot_configuration_manager();
        if lcm.get_lot_configuration(t).is_some() {
            lcm.remove_lot_configuration(t);
        }
    }

    /// Releases and erases the given editor if it is in the set.
    pub fn do_lot_configuration_editor_closed(&self, e: &WinLotConfigurationEditor) {
        let k = Self::editor_key(e);
        let removed = self.editors.borrow_mut().remove(&k);
        drop(removed);
    }

    /// The post-init message dispatches the buttons. A type-3 message with code 0x287259f6 handles the sort buttons, sorting descending when Ctrl (17) or Shift (16) is held. Every other message goes to the base window.
    pub fn do_message_impl(&self, m: &mut Message) -> bool {
        if m.msg_type == MSG_CHOOSER_POST_INIT {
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
            ID_BTN_DELETE => self.do_request_delete_lot_configuration(),
            ID_BTN_NEW => self.do_request_edit_lot_configuration(true),
            ID_BTN_EDIT => self.do_request_edit_lot_configuration(false),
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
            _ => {}
        }
        true
    }

    /// Runs once: sets the window's flag bit `0x1_0000`, turns window flags 1 and 0x10 on and 0x100 and 4 off, runs the base window's init, and posts the post-init message to this window.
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
            MSG_CHOOSER_POST_INIT,
            0,
            0,
            0,
        );
        true
    }
}

/// Reports whether the file opens for writing, based on the owner's permission bits.
fn file_is_writable(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| !m.permissions().readonly())
}

/// The 3D view window, from the context's `try_view3d_win`. Window creation from script takes a parent, so a missing 3D view window panics. Same as in the network lot editor.
fn view3d_win() -> WinRef {
    ctx().view3d_win()
}

impl WinInterface for WinLotConfigurationChooser {
    av_win::win_interface_ids! { WinLotConfigurationChooser { dyn WinGenInterface } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinGenInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(r#gen.win);

    /// Delegates to the base window. `AddRef` and Release also delegate to it; the Rc does the reference counting.
    fn query_interface(&self, iid: u32) -> bool {
        wgen::base::query_interface(iid)
    }
    /// Message handler entry point.
    fn do_message(&self, m: &mut Message) -> bool {
        self.do_message_impl(m)
    }
    /// Init entry point.
    fn init(&self) -> bool {
        self.init_impl()
    }
    /// Shutdown entry point.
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

impl WinGenInterface for WinLotConfigurationChooser {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

/// Plain-data members of [`WinLotConfigurationEditor`]; `Send + Sync`.
#[derive(Debug, Clone)]
pub struct LotConfigEditorState {
    /// The placement mode (`DoAddNewBuilding` sets 1, `DoAddNewLotBaseTexture` sets 5). (R-O0-16c)
    pub place_mode: i32,
    /// The selected object's index (`SetSelectedLotConfigurationObject`). (R-O0-16d)
    pub selected_index: i32,
    /// The view mode 'C' cycles through 0 to 6. (R-O0-16d)
    pub view_mode: u8,
    /// The building type `CycleSelectedObject` put on the lot (0 after deleting a
    /// building). (R-O0-16d)
    pub current_building_type: u32,
    /// The 3D view's slope in degrees. The slope dialog's setter formats it as "%d", then stores
    /// the accepted value; the constructor's value is another sheet's, 0 here. (R-O0-16g)
    pub view_slope: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<LotConfigEditorState>();
};

/// The lot configuration editor window: the fields the methods ported so far use.
/// The modified flag, the app's lot configuration editor, the chooser,
/// the lot configuration ID, and the lot configuration being edited.
pub struct WinLotConfigurationEditor {
    me: Weak<WinLotConfigurationEditor>,
    pub r#gen: WinGen,
    pub modified: Cell<bool>,
    pub app_editor: RefCell<Option<Rc<dyn LotConfigurationEditorVirtuals>>>,
    pub chooser: RefCell<Weak<WinLotConfigurationChooser>>,
    pub lot_configuration_id: Cell<u32>,
    pub lot_configuration: RefCell<Option<Rc<LotConfiguration>>>,
    /// The editor's font (Init opens "Arial" at size 12 through the font service). (R-O0-16b)
    pub font: RefCell<Option<Rc<dyn av_win::draw::FontInterface>>>,
    /// The view's window, a bitmap window, and the 3D view objects `PostInit` makes;
    /// Shutdown only releases them. (R-O0-16b)
    pub view_win_bmp: RefCell<Option<WinRef>>,
    pub status_text_win: RefCell<Option<WinRef>>,
    /// The seven cursors of `LoadCursors` (index 0 is the first). (R-O0-16b)
    pub cursors: [RefCell<Option<Rc<dyn av_iface::CursorInterface>>>; 7],
    /// The cursor resource instance of each slot of `cursors` (port bookkeeping: the window
    /// side of a cursor is the av_win cursor of that instance, see [`win_cursor`]).
    pub cursor_instances: [Cell<u32>; 7],
    /// `SL::spLotConfigurationManager` (taken with a reference in Init). (R-O0-16b)
    pub lcm: RefCell<Option<Rc<dyn LotConfigurationManagerInterface>>>,
    /// The identity info of the lot configuration: its ID is `lot_configuration_id` above (kept
    /// in sync), the key, the path, the segment, and the directory files. (R-O0-16b)
    pub identity: RefCell<LotConfigurationIdentityInfo>,
    /// The objects `PostInit` creates that Shutdown shuts down and releases. (R-O0-16b)
    pub network_tool_3: RefCell<Option<Rc<dyn EditorShutdownSlot>>>,
    pub network_tool_0: RefCell<Option<Rc<dyn EditorShutdownSlot>>>,
    /// The 2D scale (the constructor sets it to 1.0, and `SetLotSize` recomputes it). (R-O0-16b)
    pub scale: Cell<f32>,
    /// The lot base texture thumbnails, released by Shutdown. (R-O0-16b)
    pub base_texture_buffers: RefCell<Vec<Option<Rc<dyn av_win::draw::BufferInterface>>>>,
    /// The types picked for placement. (R-O0-16c)
    pub place_types: RefCell<Vec<u32>>,
    /// The lot base texture types (the cache of `GetAllLotBaseTextureTypes`, one entry per
    ///
    ///  thumbnail in `base_texture_buffers`). (R-O0-16c)
    pub base_texture_types: RefCell<Vec<u32>>,
    /// The selected lot configuration object, kept as its index into the object list, the slot it
    /// points to after an insert or erase. (R-O0-16d)
    pub selected: Cell<Option<usize>>,
    /// A mouse drag in progress (cleared by `OnKeyDown` and a new selection). (R-O0-16d)
    pub dragging: Cell<bool>,
    /// The drag's grab offset: the click (x * scale, scale * y) minus the object's position
    /// (`DoEditMouseDownL`). (R-O0-16e)
    pub drag_offset_x: Cell<f32>,
    pub drag_offset_z: Cell<f32>,
    st: RefCell<LotConfigEditorState>,
}

plain_state_accessors!(WinLotConfigurationEditor, st, {
    /// The placement mode (`DoAddNewBuilding` sets 1, `DoAddNewLotBaseTexture` sets 5). (R-O0-16c)
    place_mode / put_place_mode: i32,
    /// The selected object's index (`SetSelectedLotConfigurationObject`). (R-O0-16d)
    selected_index / put_selected_index: i32,
    /// The view mode 'C' cycles through 0 to 6. (R-O0-16d)
    view_mode / put_view_mode: u8,
    /// The building type `CycleSelectedObject` put on the lot (0 after deleting a
    /// building). (R-O0-16d)
    current_building_type / put_current_building_type: u32,
    /// The 3D view's slope in degrees. The slope dialog's setter formats it as "%d", then stores
    /// the accepted value; the constructor's value is another sheet's, 0 here. (R-O0-16g)
    view_slope / put_view_slope: u32,
});

/// Window title prefix (`SetTitle`, inline "Lot Editor -- ").
pub const EDITOR_TITLE_PREFIX: &str = "Lot Editor -- ";

impl WinLotConfigurationEditor {
    /// Builds the editor's data with its fields zeroed; the constructor is covered elsewhere.
    pub fn new_data(me: Weak<WinLotConfigurationEditor>) -> WinLotConfigurationEditor {
        WinLotConfigurationEditor {
            st: RefCell::new(LotConfigEditorState {
                place_mode: 0,
                selected_index: 0,
                view_mode: 0,
                current_building_type: 0,
                view_slope: 0,
            }),
            me,
            r#gen: WinGen::new_data(),
            modified: Cell::new(false),
            app_editor: RefCell::new(None),
            chooser: RefCell::new(Weak::new()),
            lot_configuration_id: Cell::new(0),
            lot_configuration: RefCell::new(None),
            font: RefCell::new(None),
            view_win_bmp: RefCell::new(None),
            status_text_win: RefCell::new(None),
            cursors: Default::default(),
            cursor_instances: Default::default(),
            lcm: RefCell::new(None),
            identity: RefCell::new(LotConfigurationIdentityInfo::default()),
            network_tool_3: RefCell::new(None),
            network_tool_0: RefCell::new(None),
            scale: Cell::new(1.0),
            base_texture_buffers: RefCell::new(Vec::new()),
            place_types: RefCell::new(Vec::new()),
            base_texture_types: RefCell::new(Vec::new()),
            selected: Cell::new(None),
            dragging: Cell::new(false),
            drag_offset_x: Cell::new(0.0),
            drag_offset_z: Cell::new(0.0),
        }
    }

    /// `new WinLotConfigurationEditor()` as a window.
    pub fn new() -> Rc<WinLotConfigurationEditor> {
        let rc = Rc::new_cyclic(|me| Self::new_data(me.clone()));
        let w: WinRef = rc.clone();
        win::Window::attach(&w);
        THREAD_STATE.with(|tls| tls.lot_editors.publish(&rc));
        rc
    }

    /// The lot editor behind a window handle, read from this crate's typed slot. None for a window
    /// this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinLotConfigurationEditor>> {
        THREAD_STATE.with(|tls| tls.lot_editors.get(handle))
    }

    /// The editor behind a window (the original casts the script's window).
    pub fn of(w: &WinRef) -> Option<Rc<WinLotConfigurationEditor>> {
        Self::concrete(w)
    }

    /// Sets the window title to "Lot Editor -- " followed by the lot's name, adding " *" when the lot has unsaved changes. Then updates the caption and invalidates this window and its parents.
    pub fn set_title(&self) {
        let mut s = String::from(EDITOR_TITLE_PREFIX);
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let mut name = EngineString::from_str("");
        LotConfigurationInterface::get_name(&*lc, &mut name);
        s.push_str(name.as_str());
        if self.modified.get() {
            s.push_str(" *");
        }
        WinInterface::set_caption(self, &s);
        self.invalidate_self_and_parents();
    }

    /// Drops objects of kind 0, 1 or 4 whose rect extends outside [0, size*16] on either axis. NaN coordinates are kept, because the comparison fails for them.
    /// Then drops fences whose signed x2/y2 corner lies past the lot size. If anything was removed, marks the data modified and updates the title. Returns the number removed.
    pub fn remove_out_of_bounds_lot_configuration_objects(&self) -> i32 {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let mut removed = 0;
        let objects = lc.objects.borrow().clone();
        if !objects.is_empty() {
            let sx = (i32::from(lc.size_x.get()) << 4).to_f32_lossy();
            let sz = (i32::from(lc.size_z.get()) << 4).to_f32_lossy();
            let mut kept = Vec::with_capacity(objects.len());
            for o in objects.iter() {
                let d = o;
                let out = d.kind <= 4
                    && (0x13u32 >> d.kind) & 1 != 0
                    && (d.rect_18 > sx || d.rect_14 < 0.0 || d.rect_1c > sz || d.rect_10 < 0.0);
                if out {
                    removed += 1;
                } else {
                    kept.push(o.clone());
                }
            }
            if removed != 0 {
                *lc.objects.borrow_mut() = Rc::new(kept);
            }
        }
        let fences = lc.fence_positions.borrow().clone();
        let (x, z) = (i32::from(lc.size_x.get()), i32::from(lc.size_z.get()));
        let kept: Vec<_> = fences.iter().filter(|r| i32::from(r.x2) <= x && i32::from(r.y2) <= z).copied().collect();
        if kept.len() != fences.len() {
            removed += (fences.len() - kept.len()).trunc::<i32>();
            *lc.fence_positions.borrow_mut() = Rc::new(kept);
        }
        if removed == 0 {
            return 0;
        }
        self.modified.set(true);
        self.set_title();
        removed
    }
}

// Forwards release to the base window's release, which handles the reference count.

/// The class itself as a face keyed by its CLSID 0x4918c704 (the C pattern (3) of
/// docs/ARCHITECTURE.md "Type-safe seams"; port-only), for the chooser, which casts the window
/// its script made to WinLotConfigurationEditor.
impl framework::object::InterfaceId for WinLotConfigurationEditor {
    const IID: u32 = 0x4918_c704;
}
framework::role_slot!(WinLotConfigurationEditor);

impl WinInterface for WinLotConfigurationEditor {
    av_win::win_interface_ids! { WinLotConfigurationEditor { dyn WinGenInterface } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinGenInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(r#gen.win);

    /// Answers the message-filter interface from the embedded message-filter subobject. All other interface IDs go to the base window.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZWINMESSAGEFILTER_LCE || wgen::base::query_interface(iid)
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
        self.on_key_down_impl(key, flags)
    }
    /// Handling is in `gz_on_mouse_down_l_impl`.
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        self.on_mouse_down_l_impl(x, y, flags)
    }
    /// Always returns true.
    fn on_key_up(&self, _key: u32, _flags: u32) -> bool {
        true
    }
    /// Handling is in `gz_on_mouse_down_r_impl`.
    fn on_mouse_down_r(&self, x: i32, y: i32, flags: u32) -> bool {
        self.on_mouse_down_r_impl(x, y, flags)
    }
    /// Handling is in `gz_on_mouse_up_l_impl`.
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        self.on_mouse_up_l_impl(x, y, flags)
    }
    /// Handling is in `gz_on_mouse_move_impl`.
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        self.on_mouse_move_impl(x, y, flags)
    }
}

impl WinGenInterface for WinLotConfigurationEditor {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

// ===========================================================================
// R-O0-16b: WinLotConfigurationEditor lifetime, statics, Open/Save/Close and the bounds checks.
// ===========================================================================

use av_iface::LotConfigurationManagerInterface;

/// Interface ID of the message-filter interface, as matched by `query_interface`.
pub const IID_IGZWINMESSAGEFILTER_LCE: u32 = 0xc6ae_7085;
/// Group identifier under which the editor's cursors are loaded.
pub const EDITOR_CURSOR_GROUP: u32 = 0x46a0_06b0;
/// The first cursor instance (0x4a5cdc3a; the seven are consecutive).
pub const EDITOR_CURSOR_INSTANCE: u32 = 0x4a5c_dc3a;
/// WinMsgBox results that Close tests (0x53018147, 0x53018149, 0x5301814c).
pub const MSGBOX_RESULT_47: i32 = 0x5301_8147;
pub const MSGBOX_RESULT_49: i32 = 0x5301_8149;
pub const MSGBOX_RESULT_4C: i32 = 0x5301_814c;
/// Inline strings of Verify/Save/Close (lengths from the code: 91, 24, 31, 43).
pub const TEXT_OBJECTS_OUT_OF_BOUNDS: &str =
    "One or more lot objects don't fit within the lot bounds. Do you want to continue or cancel?";
pub const TEXT_SAVED: &str = "Lot configuration saved.";
pub const TEXT_SAVE_ERROR: &str = "Error saving lot configuration.";
pub const TEXT_ASK_SAVE: &str = "Do you want to save this lot configuration?";

/// Shutdown calls a shutdown method on each of the two objects before releasing it.
pub trait EditorShutdownSlot {
    fn vslot_0x20(&self);
    /// Returns the object's network tool interface when the object is one, and None otherwise. The 3D refresh calls the tool's placement method.
    fn as_network_tool(&self) -> Option<Rc<dyn av_iface::NetworkToolInterface>> {
        None
    }
}

fn add_family_name(
    map: &'static std::thread::LocalKey<RefCell<UnorderedMap<u32, EngineString>>>,
    key: &str,
    value: &str,
) {
    // ConvertToUintPtrA(key.ToChar()) truncated to the map's unsigned key; operator[] then
    // std::string::operator=.
    let id = av_win::controls::grid::script::convert_to_uint_ptr_a(key.as_bytes()).trunc::<u32>();
    map.with(|m| *m.borrow_mut().get_or_insert_with(id, EngineString::new) = EngineString::from_str(value));
}

impl WinLotConfigurationEditor {
    /// Stores `value` in the prop family name map, keyed by the converted `key`.
    pub fn add_prop_family_name(key: &str, value: &str) {
        add_family_name(&PROP_FAMILY_NAME_MAP, key, value);
    }

    /// Stores `value` in the building family name map, keyed the same way.
    pub fn add_building_family_name(key: &str, value: &str) {
        add_family_name(&BUILDING_FAMILY_NAME_MAP, key, value);
    }

    /// Stores `value` in the flora family name map, keyed the same way.
    pub fn add_flora_family_name(key: &str, value: &str) {
        add_family_name(&FLORA_FAMILY_NAME_MAP, key, value);
    }

    /// Runs once. Reads `FamilyNames.ini` from the Sys folder of the game's data directory and fills the prop, building and flora family name maps from the `PropFamilies`, `BuildingFamilies` and `FloraFamilies` sections.
    pub fn static_init() {
        if THREAD_STATE.with(|tls| tls.sb_static_init.replace(true)) {
            return;
        }
        let mut path = EngineString::new();
        ::av_lib::sl_accessor::data_directory(&mut path);
        path.append("Sys");
        path.append("/");
        path.append("FamilyNames.ini");
        let mut ini = framework::ini::IniFile::new();
        ini.set_path(path.as_str());
        ini.enum_entries("PropFamilies", Self::add_prop_family_name);
        ini.enum_entries("BuildingFamilies", Self::add_building_family_name);
        ini.enum_entries("FloraFamilies", Self::add_flora_family_name);
    }

    /// Loads cursors n = 0 to 6 from the editor cursor group, storing them in the members in the order n = 5, 0, 2, 4, 1, 3, 6. A cursor that fails to load leaves its member null.
    pub fn load_cursors(&self) {
        let c: Vec<::av_lib::sl_cursor::SLCursor> = (0..7)
            .map(|n| ::av_lib::sl_cursor::SLCursor::from_ids(EDITOR_CURSOR_GROUP, EDITOR_CURSOR_INSTANCE + n))
            .collect();
        // (member index, cursor n)
        for (slot, n) in [(0usize, 5usize), (1, 0), (2, 2), (3, 4), (6, 1), (5, 3), (4, 6)] {
            *self.cursors[slot].borrow_mut() = c[n].cursor.clone();
            self.cursor_instances[slot].set(c[n].key.instance_id);
        }
    }

    /// Runs static initialization once. If not yet initialized:
    /// sets window flag `0x1_0000`, turns window-generator flags 1 and 0x10 on and 0x100 and 4 off, and initializes the base window.
    /// Acquires the Arial 12pt font when no font is set yet, and stores the lot configuration manager.
    /// Posts message 0x920b687 to itself, loads the cursors and makes the first loaded cursor the default.
    pub fn init_impl(&self) -> bool {
        if !THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.sb_static_init)) {
            Self::static_init();
        }
        if self.get_flag(INITIALIZED) {
            return true;
        }
        self.set_flag(0x1_0000, true);
        wgen::base::set_win_gen_flag(self, 1, true);
        wgen::base::set_win_gen_flag(self, 0x10, true);
        wgen::base::set_win_gen_flag(self, 0x100, false);
        wgen::base::set_win_gen_flag(self, 4, false);
        wgen::base::init(self);
        if self.font.borrow().is_none() {
            let fo = av_win::controls::graph::fo().expect("RZ::FO()");
            *self.font.borrow_mut() = fo.font_acquire("Arial", 0, 12, 0, true);
        }
        *self.lcm.borrow_mut() = ctx().try_lot_configuration_manager();
        let me: WinRef = self.me.upgrade().expect("self");
        self.get_window_manager().expect("cGZWin +0x8").post_message_to_target5(
            Some(&me),
            MSG_CHOOSER_POST_INIT,
            0,
            0,
            0,
        );
        self.load_cursors();
        set_editor_cursor(self, 0);
        true
    }

    /// When initialized, tells the chooser the editor closed and releases the lot configuration references, the identity's segment and directory files, and each base texture buffer. Then shuts down the base window.
    /// The texture buffers are dropped by clearing their vector, since the Rc's are released with it.
    pub fn shutdown_impl(&self) -> bool {
        if self.get_flag(INITIALIZED) {
            let chooser = self.chooser.borrow().upgrade();
            if let Some(c) = chooser {
                c.do_lot_configuration_editor_closed(self);
            }
            self.font.borrow_mut().take();
            self.app_editor.borrow_mut().take();
            self.view_win_bmp.borrow_mut().take();
            self.status_text_win.borrow_mut().take();
            *self.chooser.borrow_mut() = Weak::new();
            self.lcm.borrow_mut().take();
            {
                let mut id = self.identity.borrow_mut();
                id.segment = None;
                id.directory_files = None;
            }
            for s in [&self.network_tool_3, &self.network_tool_0] {
                let o = s.borrow_mut().take();
                if let Some(o) = o {
                    o.vslot_0x20();
                }
            }
            self.base_texture_buffers.borrow_mut().clear();
        }
        wgen::base::shutdown(self)
    }

    // Construction zeroes every member, sets the scale to 1.0 and leaves the identity's path empty. Dropping releases the same members and frees the vectors.

    /// True when the identity's ID equals `id`.
    pub fn is_editing_exemplar(&self, id: u32) -> bool {
        self.lot_configuration_id.get() == id
    }

    /// Looks up the lot configuration for `t` in the lot configuration manager. Then builds the identity info from an exemplar key made of type 0x6534284a, group 0xa8fbd372 and the configuration's ID.
    pub fn get_identity_info_for_lot_configuration_type(t: u32, info: &mut LotConfigurationIdentityInfo) -> bool {
        let Some(lcm) = ctx().try_lot_configuration_manager() else { return false };
        let Some(lc) = lcm.get_lot_configuration(t) else { return false };
        let key = ResourceKey {
            type_id: LOT_EXEMPLAR_TYPE,
            group_id: LOT_EXEMPLAR_GROUP,
            instance_id: lc.get_id().cast_unsigned(),
        };
        Self::get_identity_info_for_lot_configuration_exemplar_key(&key, info)
    }

    /// Runs post-init. A key of type 0 creates a new lot configuration. Any other key reads the exemplar and fills in the identity's ID.
    /// Then sets the title, sets the current lot size without marking it changed, removes out-of-bounds objects, and prepares, switches to and refreshes the 3D view.
    pub fn open(&self, key: &ResourceKey) -> bool {
        self.post_init();
        let ok = if key.type_id == 0 {
            self.create_new_lot_configuration()
        } else {
            self.read_lot_configuration_exemplar(key)
        };
        if !ok {
            return false;
        }
        if key.type_id != 0 {
            let found = {
                let mut info = self.identity.borrow_mut();
                info.id = self.lot_configuration_id.get();
                let r = Self::get_identity_info_for_lot_configuration_exemplar_key(key, &mut info);
                self.lot_configuration_id.set(info.id);
                r
            };
            if !found {
                return false;
            }
        }
        self.set_title();
        let (x, z) = {
            let lc = self.lot_configuration.borrow().clone().expect("+0x288");
            (u32::from(lc.size_x.get()), u32::from(lc.size_z.get()))
        };
        self.set_lot_size(x, z, false);
        self.remove_out_of_bounds_lot_configuration_objects();
        self.prepare3_d_view();
        self.go_to3_d_view();
        self.refresh3_d_view();
        true
    }

    /// Shows a message box with the given text and style. The caption is the lot's name, or empty when there is no lot.
    pub fn message_box_a(&self, text: &str, style: u32) -> i32 {
        let mut caption = EngineString::new();
        let lc = self.lot_configuration.borrow().clone();
        if let Some(lc) = lc {
            LotConfigurationInterface::get_name(&*lc, &mut caption);
        }
        msg_box(self, text, caption.as_str(), style)
    }

    /// The lot's extent is its size times 16 on each axis. When `rotated`, the rect's third and fourth fields must be non-negative, and the lot's x and z extents must be at least the first and second fields.
    /// Otherwise the first and second fields must be non-negative, and the extents must be at least the third and fourth fields. NaN fails every test.
    pub fn is_object_within_lot_bounds(&self, o: &LotConfigurationObject, rotated: bool) -> bool {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let x = (i32::from(lc.size_x.get()) << 4).to_f32_lossy();
        let z = (i32::from(lc.size_z.get()) << 4).to_f32_lossy();
        if rotated {
            o.rect_18 >= 0.0 && o.rect_1c >= 0.0 && x >= o.rect_10 && z >= o.rect_14
        } else {
            o.rect_10 >= 0.0 && o.rect_14 >= 0.0 && x >= o.rect_18 && z >= o.rect_1c
        }
    }

    /// Returns false at the first object of kind 0, 1 or 4 that is out of bounds. The exception is when `ask` is set and the user answers 0x5301814a to the prompt, which accepts the layout.
    pub fn verify_objects_are_within_lot_bounds(&self, rotated: bool, ask: bool) -> bool {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let objects = lc.objects.borrow().clone();
        for o in objects.iter() {
            let d = o;
            if d.kind <= 4 && (0x13u32 >> d.kind) & 1 != 0 && !self.is_object_within_lot_bounds(d, rotated) {
                if ask && self.message_box_a(TEXT_OBJECTS_OUT_OF_BOUNDS, 1) == MSGBOX_YES {
                    return true;
                }
                return false;
            }
        }
        true
    }

    /// With no key yet (type 0), hands off to save-as instead.
    /// Otherwise verifies object bounds, asking first, then writes the lot data. If the write succeeds, clears the modified flag, updates the title, registers the lot configuration with the city's manager, and shows a saved box when `report` is set.
    /// A failed write shows an error box when `report_error` is set.
    pub fn save(&self, report: bool, report_error: bool) -> bool {
        let key = self.identity.borrow().key;
        let Some(key) = key.filter(|k| k.type_id != 0) else {
            return self.save_as(false, report, report_error);
        };
        if !self.verify_objects_are_within_lot_bounds(true, true) {
            return false;
        }
        if ctx().try_lot_configuration_manager().is_some() && self.write_lot_data() {
            self.modified.set(false);
            self.set_title();
            let city = ctx().city();
            city.get_lot_configuration_manager().expect("+0x128").add_lot_configuration_by_key(&key);
            if report {
                self.message_box_a(TEXT_SAVED, 0);
            }
            return true;
        }
        if report_error {
            self.message_box_a(TEXT_SAVE_ERROR, 0x1_0000);
        }
        false
    }

    /// When asking with unsaved changes, shows a prompt. Answers 0x5301814c or 0x53018149 close as is.
    /// Unless the answer is 0x53018147 or 0x53018149, saves if still modified, and the save result decides the outcome.
    /// Without asking, saves when modified if `save` is set.
    /// Then notifies the chooser and has the parent delete the window.
    pub fn close(&self, ask: bool, save: bool) -> bool {
        let mut ok;
        if ask && self.modified.get() {
            let r = self.message_box_a(TEXT_ASK_SAVE, 4);
            ok = r == MSGBOX_RESULT_4C || r == MSGBOX_RESULT_49;
            if r != MSGBOX_RESULT_47 && r != MSGBOX_RESULT_49 && save && self.modified.get() {
                ok = self.save(false, true);
            }
            if !ok {
                return false;
            }
        } else if save {
            ok = true;
            if self.modified.get() {
                ok = self.save(false, true);
            }
            if !ok {
                return false;
            }
        }
        let chooser = self.chooser.borrow().upgrade();
        if let Some(c) = chooser {
            c.do_lot_configuration_editor_closed(self);
        }
        let me: WinRef = self.me.upgrade().expect("self");
        self.get_parent_win().expect("cGZWin +0x58").child_delete(&me);
        true
    }

    /// Sets the modified flag, then updates the title.
    pub fn set_data_has_changed(&self, changed: bool) {
        self.modified.set(changed);
        self.set_title();
    }

    /// Sets the path to the lot templates folder under the game's data directory.
    pub fn get_default_path(&self, s: &mut EngineString) {
        ::av_lib::sl_accessor::data_directory(s);
        s.append("Exemplar");
        s.append("/");
        s.append("Lot Templates");
        s.append("/");
    }

    /// Static. Resolves an exemplar file path into identity info. The path's directory must exist and the resource manager must be set.
    /// Then, comparing lowercased paths, it finds the first segment whose directory matches, testing each segment that answers the required interface query in order.
    /// On a match, it splits off the name and extension. If the segment's directory files contain the key, it fills in the path, the key's instance, the segment and the directory files, each reference-counted; assigning replaces and drops the old values.
    /// Lengths are compared before bytes. Every acquired interface and segment is released.
    pub fn get_identity_info_for_lot_configuration_exemplar_path(
        path: &EngineString,
        info: &mut LotConfigurationIdentityInfo,
    ) -> bool {
        Self::identity_info_for_exemplar_path_in(path, info, lot_exemplar_segments)
    }

    /// Core of the exemplar-path lookup over an explicit segment list. Tests can pass in segments that answer the interface query.
    fn identity_info_for_exemplar_path_in(
        path: &EngineString,
        info: &mut LotConfigurationIdentityInfo,
        segments: impl FnOnce() -> Option<Vec<FoundLotExemplarSegment>>,
    ) -> bool {
        // Gets a path's directory through the file helper `rz_file_get_path_directory`.
        let mut dir = EngineString::from_str(&file_get_path_directory(path.as_str()));
        if !framework::directory::DirectoryListing::does_directory_exist(dir.as_str()) {
            return false;
        }
        let Some(segments) = segments() else {
            return false;
        };
        dir.make_lower();
        let mut found = false;
        for seg in segments {
            if found {
                continue;
            }
            let Some(df) = seg.directory_files.clone() else { continue };
            let mut seg_dir = EngineString::new();
            df.get_directory(&mut seg_dir);
            seg_dir.make_lower();
            if dir.as_str().as_bytes() != seg_dir.as_str().as_bytes() {
                continue;
            }
            let mut name = EngineString::new();
            let mut ext = EngineString::new();
            splitpath(path, &mut name, &mut ext);
            let mut key = info.key.unwrap_or(ResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
            let ok = df.get_key_for_file_name(&name, &ext, &mut key);
            info.key = Some(key);
            if ok {
                info.path = path.as_str().to_string();
                info.id = key.instance_id;
                info.segment = Some(seg.segment.clone());
                info.directory_files = Some(df);
                found = true;
            }
        }
        found
    }

    /// If `mark` is set and the size is unchanged, does nothing.
    /// When either dimension shrinks, removes out-of-bounds objects after storing the new size.
    /// The view scale is computed from x = sx*16 and z = sz*16 and the view's width and height minus 7. Aspect ratios decide which axis is used. The lot is wide when the view ratio exceeds 1.0 and the lot ratio exceeds it, or when the view ratio is at most 1.0 and the view ratio exceeds the lot ratio.
    /// The scale is x/w when wide, and z/h otherwise.
    /// A child flat rect, if present, keeps its left and top. Its right and bottom become the scaled lot size plus a margin of 2d + 7, where d is the view's left minus the rect's left.
    /// With `mark` and a new size, sets the modified flag and updates the title. Then redraws the current lot configuration and invalidates the window and its parents.
    pub fn set_lot_size(&self, x: u32, z: u32, mark: bool) {
        self.set_lot_size_with(x, z, mark, &EditorLotSizeEnv(self));
    }

    /// Same as `set_lot_size`, but its side effects go through the `LotSizeEnv` trait so tests can substitute them.
    pub fn set_lot_size_with(&self, x: u32, z: u32, mark: bool, env: &dyn LotSizeEnv) {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288 (the original does not test)");
        let (ox, oz) = (u32::from(lc.size_x.get()), u32::from(lc.size_z.get()));
        if ox == x && mark && oz == z {
            return;
        }
        let shrink = ox > x || oz > z;
        let same = ox == x && oz == z;
        lc.size_x.set(x.trunc::<u8>());
        lc.size_z.set(z.trunc::<u8>());
        if shrink {
            env.remove_out_of_bounds();
        }
        let (vw, vh, view_left) = env.view_size_and_left();
        let w = vw.wrapping_sub(7);
        let h = vh.wrapping_sub(7);
        let xf = x.wrapping_shl(4).to_f32_lossy();
        let zf = z.wrapping_shl(4).to_f32_lossy();
        let r0 = xf / zf;
        let r1 = w.to_f32_lossy() / h.to_f32_lossy();
        let wide = if r1 > 1.0 { r0 > r1 } else { r1 > r0 };
        let div = if wide { w } else { h };
        let num = if wide { xf } else { zf };
        let scale = num / div.to_f32_lossy();
        self.scale.set(scale);
        if let Some(fa) = env.flat_rect_area() {
            let d = view_left.wrapping_sub(fa.left);
            let right = cvtt(xf / scale).wrapping_add(fa.left.wrapping_add(d.wrapping_mul(2))).wrapping_add(7);
            let bottom = cvtt(zf / scale).wrapping_add(fa.top.wrapping_add(d.wrapping_mul(2))).wrapping_add(7);
            env.set_flat_rect_area(&framework::math::Rect { left: fa.left, top: fa.top, right, bottom });
        }
        if mark && !same {
            self.modified.set(true);
            env.set_title();
        }
        env.draw_current();
        env.invalidate_self_and_parents();
    }

    /// Demolishes the 27x27 region `refresh_3d_region` with demolition flags 0x2000 and no filter, then zones it with zone type 15 through the game's demolition and zone managers.
    /// A blocking occupant filter is created around the demolition, but the demolition is given null in its place.
    /// Finds the highest of the sea level and the 28x28 vertex altitudes, ignoring NaN values, and sets h to that plus 16.
    /// Without a slope, the 26x26 vertices are set to h. With a slope, d = tan(slope in degrees) * 400. h becomes sea level + 16 + d when the sea level is above h - d. Successive rows step down by d/25 from h.
    /// Redisplays the terrain over the 0,0 to 26,26 area.
    /// The tangent uses `prepare_3d_tanf`, which matches the x86 math library bit for bit.
    pub fn prepare3_d_view(&self) {
        let dem = ctx().demolition();
        let terrain = ctx().terrain();
        let zm = ctx().zone_manager();
        let mut region = refresh_3d_region();
        let _filter = blocking_lot_filter();
        dem.demolish_region(
            true,
            &region,
            av_iface::Demolition_PrivilegeType(0),
            REFRESH_3D_DEMOLISH_FLAGS,
            false,
            None,
            None,
            None,
            None,
            0,
            0,
        );
        zm.place_zone(&mut region, 15, true, true, false, true, false, None, None, None);
        let mut m = terrain.get_sea_level();
        for x in 0..=27 {
            for z in 0..=27 {
                let a = terrain.get_altitude_at_vertex(x, z);
                m = if a > m { a } else { m };
            }
        }
        let mut h = m + 16.0;
        let slope = self.view_slope();
        if slope == 0 {
            for x in 0..=25 {
                for z in 0..=25 {
                    terrain.set_altitude_at_vertex(x, z, h);
                }
            }
        } else {
            let t = prepare_3d_tanf(slope);
            let sea = terrain.get_sea_level();
            let d = t * 400.0;
            if sea > h - d {
                h = (terrain.get_sea_level() + 16.0) + d;
            }
            let step = d / 25.0;
            for x in 0..=25 {
                for z in 0..=25 {
                    terrain.set_altitude_at_vertex(x, z, h);
                }
                h -= step;
            }
        }
        terrain.redisplay_terrain_rect(true, true, &av_iface::types::GridRect { x1: 0, y1: 0, x2: 26, y2: 26 }, 0);
    }

    /// Moves the 3D view to the centre of the lot. The target cell is (size x >> 1) + 2, (size z >> 1) + 2, or (3, 3) when there is no lot. The camera points at (x << 4, terrain altitude at vertex (x, z), z << 4), and the result of the camera's `SetViewTargetPosition` is returned.
    pub fn go_to3_d_view(&self) -> bool {
        let r = ctx().renderer();
        let r = r.clone();
        let cc = r.get_camera_control().expect("GetCameraControl (the original does not test)");
        let cc = ::av_render::camera_control::CameraControlImpl::concrete(&cc).expect("cSC4CameraControl");
        let terrain = ctx().terrain();
        let lc = self.lot_configuration.borrow().clone();
        let (x, z) = match lc {
            Some(lc) => (
                i32::from((u32::from(lc.size_x.get() >> 1) + 2).trunc::<u8>()),
                i32::from((u32::from(lc.size_z.get() >> 1) + 2).trunc::<u8>()),
            ),
            None => (3, 3),
        };
        let fx = (x << 4).to_f32_lossy();
        let y = terrain.get_altitude_at_vertex(x, z);
        let fz = (z << 4).to_f32_lossy();
        cc.set_view_target_position(&av_iface::types::Vector3 { x: fx, y, z: fz })
    }

    /// Draws the lot preview into the view's buffer: fills the background grey (192), draws the 128-grey grid up to the lot size in 16-unit cells, then the black border, then each object from last to first, then the fence rects in red (220, 0, 0).
    /// Sets the BMP's image area to (0, 0, x * 16 + 7, z * 16 + 7), invalidates the view and releases the buffer.
    /// If the buffer cannot be obtained, this returns early with 0 instead of dereferencing a null pointer.
    pub fn draw_current_lot_configuration(&self) -> u32 {
        let view = self.view_win_bmp.borrow().clone().expect("+0x1e8 (PostInit)");
        let bmp = av_win::controls::bmp::as_bmp(&*view).expect("+0x1e8 is a cIGZWinBMP");
        let Some(buf) = bmp.get_bmp(IID_EDITOR_VIEW_BUFFER) else { return 0 };
        let area =
            self.draw_current_lot_configuration_with(&*buf, &mut |i| self.draw_lot_configuration_object(i, &buf));
        bmp.set_image_area(&area);
        view.invalidate_self_and_parents();
        // Release of the buffer: the Rc drops here.
        0
    }

    /// Same as `draw_current_lot_configuration`, but the object drawer is a parameter so tests can substitute it. Returns the BMP's new image area.
    pub fn draw_current_lot_configuration_with(
        &self,
        buf: &dyn av_win::draw::BufferInterface,
        draw_object: &mut dyn FnMut(usize),
    ) -> framework::math::Rect {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288 (the original does not test)");
        let grey = self.make_fill_color(192, 192, 192);
        if buf.lock(0x8001) {
            buf.fill_all(grey, None);
            buf.unlock(0x8001);
        }
        if buf.lock(0x8004) {
            let c = self.make_fill_color(128, 128, 128);
            let z16 = (i32::from(lc.size_z.get()) << 4).to_f32_lossy();
            let s = self.scale.get();
            let top = cvtt(0.0 / s);
            let bottom = cvtt(z16 / s);
            let (mut i, mut v) = (0u32, 0i32);
            let mut s = s;
            loop {
                let t = cvtt(v.to_f32_lossy() / s);
                buf.draw_line(t, top, t, bottom, c, 1);
                if i >= u32::from(lc.size_x.get()) {
                    break;
                }
                i += 1;
                s = self.scale.get();
                v = v.wrapping_add(16);
            }
            let x16 = (i32::from(lc.size_x.get()) << 4).to_f32_lossy();
            let s = self.scale.get();
            let left = cvtt(0.0 / s);
            let right = cvtt(x16 / s);
            let (mut i, mut v) = (0u32, 0i32);
            let mut s = s;
            loop {
                let t = cvtt(v.to_f32_lossy() / s);
                buf.draw_line(left, t, right, t, c, 1);
                if i >= u32::from(lc.size_z.get()) {
                    break;
                }
                i += 1;
                s = self.scale.get();
                v = v.wrapping_add(16);
            }
            buf.unlock(0x8004);
        }
        let black = self.make_fill_color(0, 0, 0);
        let (sx, sz) = (i32::from(lc.size_x.get()), i32::from(lc.size_z.get()));
        let s = self.scale.get();
        if buf.lock(0x8004) {
            let a = cvtt(0.0 / s);
            let x = cvtt((sx << 4).to_f32_lossy() / s);
            let z = cvtt((sz << 4).to_f32_lossy() / s);
            let (x6, z6, a6) = (x.wrapping_add(6), z.wrapping_add(6), a.wrapping_add(6));
            buf.draw_line(x, a, x6, a6, black, 1);
            buf.draw_line(x6, a6, x6, z6, black, 1);
            buf.draw_line(x, z, x6, z6, black, 1);
            buf.draw_line(a, z, a6, z6, black, 1);
            buf.draw_line(a6, z6, x6, z6, black, 1);
            buf.draw_line(x, z, x6, z6, black, 1);
            buf.unlock(0x8004);
        }
        let n = lc.objects.borrow().len();
        for i in (0..n).rev() {
            draw_object(i);
        }
        let fences = lc.fence_positions.borrow().clone();
        if !fences.is_empty() {
            let red = self.make_fill_color(220, 0, 0);
            if buf.lock(0x8004) {
                let count = fences.len().trunc::<i32>();
                for r in fences.iter().take(count.max(0).wrap::<usize>()) {
                    let s = self.scale.get();
                    let f = |v: i8| cvtt((i32::from(v) << 4).to_f32_lossy() / s);
                    buf.draw_line(f(r.x1), f(r.y1), f(r.x2), f(r.y2), red, 1);
                }
            }
            buf.unlock(0x8004);
        }
        let s = self.scale.get();
        let right = cvtt((i32::from(lc.size_x.get()) << 4).to_f32_lossy() / s).wrapping_add(7);
        let bottom = cvtt((i32::from(lc.size_z.get()) << 4).to_f32_lossy() / s).wrapping_add(7);
        framework::math::Rect { left: 0, top: 0, right, bottom }
    }
}

/// `set_lot_size` removes objects that fall outside the new lot, reads the view's size and left edge, resizes the flat rect child to match, sets the title, redraws the preview and invalidates the view.
pub trait LotSizeEnv {
    fn remove_out_of_bounds(&self);
    fn view_size_and_left(&self) -> (i32, i32, i32);
    fn flat_rect_area(&self) -> Option<framework::math::Rect>;
    fn set_flat_rect_area(&self, r: &framework::math::Rect);
    fn set_title(&self);
    fn draw_current(&self);
    fn invalidate_self_and_parents(&self);
}

struct EditorLotSizeEnv<'a>(&'a WinLotConfigurationEditor);

impl LotSizeEnv for EditorLotSizeEnv<'_> {
    fn remove_out_of_bounds(&self) {
        self.0.remove_out_of_bounds_lot_configuration_objects();
    }
    fn view_size_and_left(&self) -> (i32, i32, i32) {
        let v = self.0.view_win();
        let (w, h) = (v.get_w(), v.get_h());
        (w, h, v.get_area().left)
    }
    fn flat_rect_area(&self) -> Option<framework::math::Rect> {
        self.0.get_child_as(ID_EDITOR_FLAT_RECT, av_win::ids::IID_IGZWINFLATRECT).map(|f| f.get_area())
    }
    fn set_flat_rect_area(&self, r: &framework::math::Rect) {
        let f = self.0.get_child_as(ID_EDITOR_FLAT_RECT, av_win::ids::IID_IGZWINFLATRECT).expect("the flat rect");
        f.set_area_rect(r);
    }
    fn set_title(&self) {
        self.0.set_title();
    }
    fn draw_current(&self) {
        self.0.draw_current_lot_configuration();
    }
    fn invalidate_self_and_parents(&self) {
        WinInterface::invalidate_self_and_parents(self.0);
    }
}

/// Interface ID of the view buffer, used when fetching the BMP.
pub const IID_EDITOR_VIEW_BUFFER: u32 = 0x2073_2180;
/// Degrees-to-radians factor (1 degree as f32) used when preparing the 3D view.
pub const PREPARE_3D_DEG_TO_RAD_BITS: u32 = 0x3c8e_fa35;

/// Splits a path into its name and extension. The drive and directory are not requested.
fn splitpath(path: &EngineString, name: &mut EngineString, ext: &mut EngineString) {
    framework::path::splitpath(path, None, None, Some(name), Some(ext));
}

impl WinLotConfigurationEditor {}

/// Methods of other fichas that the R-O0-16b ones call (signatures for their owners; the bodies
/// are theirs).
impl WinLotConfigurationEditor {
    /// One-time setup of the view. The view child is fetched as a BMP, flagged, and given a 16 bpp buffer sized to the window, which is set as the BMP and used to initialise the alpha system. The flat rect child is flagged, the text child is looked up if missing, and the network tool is fetched, reference-counted and initialised if missing.
    /// The buffer's init takes only the colour type (16 bpp is implied by type 3). The alpha system gets the buffer's colour type and bits per pixel. The view is kept as its `WinRef`.
    pub fn post_init(&self) {
        if self.view_win_bmp.borrow().is_none() {
            let w = self
                .get_child_as(ID_EDITOR_VIEW_BMP, av_win::ids::IID_IGZWINBMP)
                .expect("GetChildAs(0x692352b5, cIGZWinBMP) (the original does not test)");
            *self.view_win_bmp.borrow_mut() = Some(w.clone());
            w.set_flag(0x20_0000, true);
            let bmp = av_win::controls::bmp::as_bmp(&*w).expect("+0x1e8 is a cIGZWinBMP");
            bmp.set_win_bmp_flag(2, true);
            let gs = crate::app_statics::gs().expect("SL::spGS (the original does not test)");
            if let Some(b) = gs.create_buffer() {
                b.init(w.get_w().cast_unsigned(), w.get_h().cast_unsigned(), EDITOR_VIEW_COLOR_TYPE);
                bmp.set_bmp(Some(b.clone()));
                let ct = graphic::color_type::BufferColorType::new(b.get_color_type(), b.get_bits_per_pixel());
                graphic::blt::tables::init_alpha_system(&ct);
            }
        }
        if let Some(r) = self.get_child_as(ID_EDITOR_FLAT_RECT, av_win::ids::IID_IGZWINFLATRECT) {
            r.set_flag(0x20_0000, true);
        }
        if self.status_text_win.borrow().is_none() {
            let t = self.get_child_as(ID_EDITOR_STATUS_TEXT, av_win::ids::IID_IGZWINTEXT);
            *self.status_text_win.borrow_mut() = t;
        }
        for (slot, kind) in [(&self.network_tool_3, 3u32), (&self.network_tool_0, 0u32)] {
            if slot.borrow().is_some() {
                continue;
            }
            let nm =
                ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() (the original does not test)");
            let tool = nm
                .get_network_tool(av_iface::NetworkManager_eNetworkType(kind), true)
                .expect("GetNetworkTool(n, true) as cISC4NetworkTool (the original does not test)");
            *slot.borrow_mut() = Some(Rc::new(EditorNetworkTool(tool.clone())));
            tool.init();
        }
    }
    /// Clears the current identity and replaces the configuration with a new one: ID 0, name 'New Lot', size 1x1, and the default values for 5.0, 90.0 and the other fields. The old configuration is released, the title is set, and this always returns true.
    pub fn create_new_lot_configuration(&self) -> bool {
        {
            let mut id = self.identity.borrow_mut();
            id.id = 0;
            id.key = Some(ResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
            id.path.clear();
            id.segment = None;
            id.directory_files = None;
        }
        self.lot_configuration_id.set(0);
        let new = LotConfiguration::new();
        *self.lot_configuration.borrow_mut() = Some(new.clone());
        new.id.set(0);
        *new.name.borrow_mut() = EngineString::from_str(NEW_LOT_NAME);
        new.size_x.set(1);
        new.size_z.set(1);
        new.maximum_slope_before_foundation.set(f32::from_bits(1_084_227_584));
        new.maximum_slope.set(f32::from_bits(1_119_092_736));
        new.minimum_slope.set(0.0);
        new.is_compatible_with_water.set(0);
        self.modified.set(false);
        self.set_title();
        true
    }
    /// Reads a lot configuration from an exemplar key. Returns false if there is no configuration manager or the read fails.
    /// A different configuration replaces the current one, with reference counts updated. `fix_lot_configuration` is then run: code 0 returns true at once. Any other code sets the error flag, sets the title, and shows a message box with the fixed text and, for codes 1 to 6, the reason. Returns true on every path past the read.
    pub fn read_lot_configuration_exemplar(&self, key: &ResourceKey) -> bool {
        let Some(lcm) = ctx().try_lot_configuration_manager() else { return false };
        let mut out = None;
        if !concrete_lcm(&lcm).read_lot_configuration(key, &mut out) {
            return false;
        }
        let new = out;
        *self.lot_configuration.borrow_mut() = new.clone();
        let fixed: Option<Rc<dyn LotConfigurationInterface>> = new.map(|c| c as Rc<dyn LotConfigurationInterface>);
        let code = lcm.fix_lot_configuration(fixed.as_ref());
        if code == 0 {
            return true;
        }
        self.modified.set(true);
        self.set_title();
        let mut text = String::from(LOT_CHANGED_TEXT);
        match code {
            1 => text.push_str("\n\nReason: The family has changed."),
            2 => text.push_str("\n\nReason: The family is now empty."),
            3 => text.push_str("\n\nReason: The footprint has changed."),
            4 => text.push_str("\n\nReason: The footprint was out of bounds and needs to be fixed."),
            5 => text.push_str("\n\nReason: The center has changed."),
            6 => text.push_str("\n\nReason: The retaining walls have changed."),
            _ => {}
        }
        self.message_box_a(&text, 0);
        true
    }
    /// Static lookup of identity info for a lot exemplar key. Returns false if there is no resource manager, if no segment holds the key, or if the segment does not answer the interface query (the segment is released in that case).
    /// Otherwise it fills the info with the key's path, the key fields, the instance, and the segment and directory files (each reference-counted), then returns true.
    /// The resource manager here has no direct segment lookup, and segments have no interface query. `find_lot_exemplar_segment` performs both steps, and the segments in this port never answer the query.
    pub fn get_identity_info_for_lot_configuration_exemplar_key(
        key: &ResourceKey,
        info: &mut LotConfigurationIdentityInfo,
    ) -> bool {
        Self::identity_info_for_exemplar_key_in(key, info, find_lot_exemplar_segment)
    }

    /// The identity lookup over an injected segment lookup, `find`. Tests use this seam, and their segments answer the query.
    fn identity_info_for_exemplar_key_in(
        key: &ResourceKey,
        info: &mut LotConfigurationIdentityInfo,
        find: impl FnOnce(&ResourceKey) -> Option<FoundLotExemplarSegment>,
    ) -> bool {
        if crate::app_statics::rm().is_none() {
            return false;
        }
        let Some(found) = find(key) else { return false };
        let Some(df) = found.directory_files else { return false };
        df.get_path_for_key(key, &mut info.path);
        info.key = Some(*key);
        info.id = key.instance_id;
        info.segment = Some(found.segment);
        info.directory_files = Some(df);
        true
    }
    /// Refreshes the 3D editing area. Demolishes the 27x27 region and deletes the lots in it. Without a lot configuration, that is all.
    /// With a configuration, a blocking-lot filter is built, but a null filter is passed to the demolition (see below). When the view slope is 0, four network occupants are placed along the lot border at size + 1. A lot is then created if possible; on success the developer constructs a default lot, the lot's condition is set and the lot is released.
    /// The lot returned by lot creation is not checked. A true result with no lot would crash, and here it panics.
    pub fn refresh3_d_view(&self) {
        let dem = ctx().demolition();
        let lm = ctx().lot_manager();
        let region = refresh_3d_region();
        let priv0 = av_iface::Demolition_PrivilegeType(0);
        let lc = self.lot_configuration.borrow().clone();
        let Some(lc) = lc else {
            dem.demolish_region(true, &region, priv0, REFRESH_3D_DEMOLISH_FLAGS, false, None, None, None, None, 0, 0);
            lm.delete_lots(0, 0, 26, 26);
            return;
        };
        // The filter is built and its reference handled around the call, but it is never passed: the demolition receives null. This is a known bug, kept deliberately.
        let _filter = blocking_lot_filter();
        dem.demolish_region(true, &region, priv0, REFRESH_3D_DEMOLISH_FLAGS, false, None, None, None, None, 0, 0);
        lm.delete_lots(0, 0, 26, 26);
        let bds = ctx().try_building_development_sim();
        let mut lot: Option<Rc<dyn av_iface::LotInterface>> = None;
        let water = LotConfigurationInterface::is_compatible_with_water(&*lc);
        if self.view_slope() == 0 {
            let tool = self.network_tool_0.borrow().clone().expect("+0x298 (the original does not test)");
            let tool = tool.as_network_tool().expect("+0x298 is the editor's cISC4NetworkTool");
            for (x1, z1, x2, z2) in lot_border_segments(lc.size_x.get(), lc.size_z.get()) {
                tool.place_network_occupants(x1, z1, x2, z2, 9, Some(&tool), true, -1);
            }
        }
        let lc_dyn: Rc<dyn LotConfigurationInterface> = lc.clone();
        let ok = lm.create_lot_if_possible(
            1,
            1,
            i32::from(lc.size_x.get()),
            i32::from(lc.size_z.get()),
            2,
            &mut lot,
            true,
            water,
            Some(&lc_dyn),
        );
        if ok {
            let dev = bds
                .expect("SL::spBuildingDevelopmentSim (the original does not test)")
                .get_lot_developer()
                .expect("GetLotDeveloper (the original does not test)");
            dev.construct_default_lot(lot.as_ref(), Some(&lc_dyn), self.current_building_type(), false);
            let lot = lot.expect("the lot CreateLotIfPossible made (the original does not test)");
            lot.set_condition(av_iface::Lot_BuildingCondition(u32::from(self.view_mode())));
            // Release of the lot: the Rc drops here.
        }
    }
    /// Writes the lot data. Returns false if there is no configuration manager; otherwise writes the configuration with its key and segment.
    pub fn write_lot_data(&self) -> bool {
        let Some(lcm) = ctx().try_lot_configuration_manager() else { return false };
        let (key, seg) = {
            let id = self.identity.borrow();
            (
                id.key.unwrap_or(ResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
                id.segment.as_ref().and_then(|s| s.as_persist_db_segment()),
            )
        };
        let lc = self.lot_configuration.borrow().clone();
        concrete_lcm(&lcm).write_lot_configuration(&key, lc.as_ref(), seg.as_ref())
    }
}

// ===========================================================================
// R-O0-16c: SaveAs, the dialog boxes' message filter, the name helpers and the "add new" pickers.
// ===========================================================================

use av_iface::{BuildingDevelopmentSimulatorInterface, PropManagerInterface};
use av_win::win::WinMessageFilter;

/// The editor's message notification code for buttons (a type 3 message, code 0x287259f6).
const LCE_NOTIFY_BUTTON: u32 = 0x2872_59f6;
/// Message code of the editor's close button.
const LCE_ID_CLOSE: u32 = 0x42b7_c353;
/// `DoModalWin`'s result for OK in the pickers (`cmp $0x42b7c356`).
const MODAL_OK: u32 = 0x42b7_c356;
/// The pickers' grid child ID (0xe9264e71, the family picker) and the texture picker's (0x6987b3f9).
const ID_FAMILY_GRID: u32 = 0xe926_4e71;
const ID_TEXTURE_GRID: u32 = 0x6987_b3f9;
/// The script window of the building family picker: {0, 0x96a006b0, 0xe9263d4f}, ID 0x89264bf9.
const FAMILY_PICKER_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xe926_3d4f };
const FAMILY_PICKER_ID: u32 = 0x8926_4bf9;
/// The script window of the texture picker: {0, 0x96a006b0, 0x6987b3f7}, ID 0x6987b3f8.
const TEXTURE_PICKER_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0x6987_b3f7 };
const TEXTURE_PICKER_ID: u32 = 0x6987_b3f8;
/// The lot base textures: type 0x7ab50e44, group 0x0986135e (the key filter of
/// `GetAllLotBaseTextureTypes` and the thumbnail key, instance + 3).
const BASE_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
const BASE_TEXTURE_GROUP: u32 = 0x0986_135e;

/// The inline strings (lengths from the code: 32, 23, 42, 10, 6, 8).
const TEXT_UNKNOWN_SELECTION_ERROR: &str = "Unknown error in file selection.";
const TEXT_NO_FILE_SELECTED: &str = "You must select a file.";
const TEXT_INVALID_FILE: &str = "The file you selected was somehow invalid.";
const NAME_UNKNOWN_BUILDING: &str = "<Building>";
const NAME_UNKNOWN_PROP: &str = "<Prop>";
const NAME_UNKNOWN_FAMILY: &str = "<Family>";

/// Maps a sort button to its grid and column.
fn grid_sort_target(button: u32) -> Option<(u32, i32)> {
    Some(match button {
        0x6943_3011 => (0x6943_3083, 0),
        0x6943_3012 => (0x6943_3083, 1),
        0x097c_efb2 => (0x097c_efb1, 0),
        0x097c_efb3 => (0x097c_efb1, 1),
        0x6987_b3fa => (ID_TEXTURE_GRID, 0),
        0xe943_2dd7 => (ID_FAMILY_GRID, 0),
        0xe943_2dd8 => (ID_FAMILY_GRID, 1),
        _ => return None,
    })
}

/// Message filter for the pickers. A sort button's type-3 message with the sort code is accepted.
/// Otherwise, for type 3 or 5 messages, the low byte of the message's value is used as a letter
/// when it is 'A' to 'Z'.
#[derive(Debug, PartialEq, Eq)]
enum FilterAction {
    Sort(u32),
    Letter(i8),
    Pass,
}

fn filter_action(msg_type: u32, p1: u64, p2: u64) -> FilterAction {
    if msg_type != 5 && msg_type != 3 {
        return FilterAction::Pass;
    }
    let code = p1.trunc::<u32>();
    if msg_type == 3 && code == LCE_NOTIFY_BUTTON && grid_sort_target(p2.trunc::<u32>()).is_some() {
        return FilterAction::Sort(p2.trunc::<u32>());
    }
    if code.wrapping_sub(65) <= 25 {
        return FilterAction::Letter((code.trunc::<u8>()).cast_signed());
    }
    FilterAction::Pass
}

/// Sorts the texture types, then removes each entry that is less than the previous kept entry plus 5. The following entry is compared against the same kept base.
fn collapse_lot_base_texture_types(v: &mut Vec<u32>) {
    if v.len() <= 1 {
        return;
    }
    framework::libcxx::sort(v, |a: &u32, b: &u32| a < b);
    let mut i = 0usize;
    while v.len() - 1 > i {
        if v[i + 1] < v[i].wrapping_add(5) {
            v.remove(i + 1);
        } else {
            i += 1;
        }
    }
}

/// Tangent of a slope in degrees, computed as the slope times the degrees-to-radians factor. It uses the x86 math library's tangent so results match bit for bit (the platform's own tan differs by one ulp at some angles).
/// Checked against recorded reference output for every slope from 1 to 89, and for slopes far outside the UI's range.
pub fn prepare_3d_tanf(slope: u32) -> f32 {
    framework::x86_libm::tanf(slope.to_f32_lossy() * f32::from_bits(PREPARE_3D_DEG_TO_RAD_BITS))
}

/// Returns the directory part of a path, including its trailing '/'. The drive is always empty. The callers ignore the success flag, so only the string is returned.
/// This lives here because the framework has no file type yet.
fn file_get_path_directory(path: &str) -> String {
    let p = framework::path::Path::from_path(path);
    let mut out = String::with_capacity(p.drive().len() + p.directory().len());
    out.push_str(p.drive());
    out.push_str(p.directory());
    out
}

/// The file browser the Save As dialog creates. Its send-message handling is
/// [`lce_file_browser_send_msg`] (av_win's subclass slot of the browser).
fn new_lce_file_browser() -> Rc<av_win::controls::file_browser::WinFileBrowser> {
    let b = av_win::controls::file_browser::WinFileBrowser::new();
    b.set_send_msg_override(Some(Rc::new(|b, target, m| lce_file_browser_send_msg(b, target, m))));
    b
}

/// Handles messages for the lot file browser. A double click on a file (0x7abe7204) ends the dialog with 1 and then passes the message on to the base window handler.
/// A button message from OK (0xbaa55d58) ends the dialog with 1 when a file is selected, and is otherwise swallowed. Cancel (0xbaa55d59) ends it with 0. Every other message goes to the base window handler.
pub fn lce_file_browser_send_msg(
    browser: &dyn av_win::controls::file_browser::WinFileBrowserInterface,
    target: &WinRef,
    m: &mut Message,
) -> bool {
    use av_win::controls::file_browser::{NOTIFY_SELECTION_DOUBLE_CLICK, control};
    if m.msg_type == 3 {
        if m.p2 == u64::from(control::OK_BUTTON) {
            if browser.get_selection().kind != 2 {
                return true;
            }
            browser.end_dialog(1);
            return true;
        }
        if m.p2 == u64::from(control::CANCEL_BUTTON) {
            browser.end_dialog(0);
            return true;
        }
    } else if m.msg_type == NOTIFY_SELECTION_DOUBLE_CLICK {
        let kind = m.file_browser_selection().map(|s| s.kind).expect("0x7abe7204 carries the Selection");
        if kind == 2 {
            browser.end_dialog(1);
        }
    }
    win::base::send_msg(browser.as_win(), target, m)
}

/// Sets the cursor from the i-th cursor slot and updates it on screen.
fn set_editor_cursor(e: &WinLotConfigurationEditor, i: usize) {
    let c = e.cursors[i].borrow().clone();
    let gz = c.and_then(|c| win_cursor(&*c, e.cursor_instances[i].get()));
    WinInterface::set_cursor(e, gz, true);
}

/// The window's cursor for an `av_iface::CursorInterface` (the same object in the original). The window
/// manager's cursor manager (`WmCursor`) is its av_win cursor; a SL cursor's av_win cursor (loaded
/// from the cursor resource) is the cursor manager's cursor of that resource instance, added when
/// missing (the port's cursors are IDs the winit adapter maps, as `SetupCursors` registers them,
/// `app/ctrl_font.rs`). No cursor manager: no cursor.
///
/// Unlike the original game, the image the cursor loaded is not what the window shows; the winit
/// adapter shows the cursor of the ID.
fn win_cursor(c: &dyn av_iface::CursorInterface, instance: u32) -> Option<Rc<av_win::rz::Cursor>> {
    if let Some(gz) = ::av_lib::view_input_control::WmCursor::from_interface(c) {
        return Some(gz);
    }
    let cm = av_win::services::wm().and_then(|wm| wm.get_cursor_manager())?;
    Some(cm.get_cursor(instance).unwrap_or_else(|| cm.add_cursor(instance)))
}

/// A thumbnail from `base_texture_buffers` as the grid's buffer (the slot holds
/// `Rc<dyn av_win::draw::BufferInterface>`).
fn thumbnail_for_grid(
    b: Option<&Rc<dyn av_win::draw::BufferInterface>>,
) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    b.cloned()
}

/// Loads the thumbnail for a lot base texture from the resource (type 0x7ab50e44, group 0x0986135e, texture index + 3). If loading fails, a red 32x32 buffer is returned.
fn lot_base_texture_thumbnail(t: u32) -> Rc<dyn av_win::draw::BufferInterface> {
    let key = av_iface::PersistResourceKey {
        type_id: BASE_TEXTURE_TYPE,
        group_id: BASE_TEXTURE_GROUP,
        instance_id: t.wrapping_add(3),
    };
    if let Some(b) = ::av_lib::texture_util::texture_resource_to_gz_buffer(&key) {
        // The graphic PixelBuffer as the av_win buffer the grid takes (same object, port plumbing).
        return Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn av_win::draw::BufferInterface>;
    }
    // Asks the graphics system for a new buffer: here the graphic crate's PixelBuffer as a
    //         av_win buffer
    // (what av_win's graphic system hands out, so the grid can take it as is). Then
    //         `Init(32, 32, 3)`,
    // and `Fill(ConvertRGBValueToNative(255, 0, 0), NULL)`. The original pushes NULL
    //         when the
    // creation fails, which cannot happen here.
    red_fallback_thumbnail()
}

/// Fallback thumbnail: a 32x32 buffer filled red, used when the texture does not load.
fn red_fallback_thumbnail() -> Rc<dyn av_win::draw::BufferInterface> {
    let buf: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(graphic::PixelBuffer::new()));
    buf.init(32, 32, 3);
    let red = buf.convert_rgb_value_to_native(255, 0, 0);
    buf.fill_all(red, None);
    buf
}

/// The picker grid of a script window (the child with this id and interface 0xdaa6b9be).
fn picker_grid(w: &WinRef, id: u32) -> Option<WinRef> {
    w.get_child_as(id, IID_IGZWINGRID)
}

impl WinLotConfigurationEditor {
    /// Handles messages for the editor. Message 0x920b687 is the post-init message. The close button's type-3 message (0x287259f6) closes the dialog with true. Other type-3 messages are swallowed. Everything else goes to the base window handler.
    pub fn do_message_impl(&self, m: &mut Message) -> bool {
        if m.msg_type == MSG_CHOOSER_POST_INIT {
            self.post_init();
            return true;
        }
        if m.msg_type != 3 {
            return wgen::base::do_message(self, m);
        }
        if m.p1.trunc::<u32>() == LCE_NOTIFY_BUTTON && m.p2 == u64::from(LCE_ID_CLOSE) {
            self.close(true, true);
        }
        true
    }

    /// Sorts a picker grid by a column. The button is found under the 3D view window, along with its parent. The sort order comes from the Ctrl key (0x11) or Shift key (0x10), and the button's grid is sorted by its column.
    pub fn do_dialog_box_grid_sort(&self, button: u32) {
        let Some(b) = view3d_win().get_child_window_from_id_recursive(button) else { return };
        let Some(parent) = b.get_parent_win() else { return };
        let kb = self.get_keyboard().expect("cGZWin +0x10");
        let order = i32::from(kb.is_key_down(0x11) || kb.is_key_down(0x10));
        let Some((grid_id, col)) = grid_sort_target(button) else { return };
        let Some(g) = picker_grid(&parent, grid_id) else { return };
        query_grid(&*g).expect("grid").sort_column(col, order, true, None);
    }

    /// Scrolls the dialog's grid (0x97cefb1) to the first row in its used range whose column-1 text starts with the given letter.
    pub fn do_dialog_box_scroll_to_letter(&self, win: Option<&WinRef>, letter: i8) {
        let Some(win) = win else { return };
        let Some(g) = picker_grid(win, 0x097c_efb1) else { return };
        let grid = query_grid(&*g).expect("grid");
        let mut r = framework::math::Rect::default();
        grid.get_cell_used_range(&mut r);
        let mut row = r.top;
        if row > r.bottom {
            return;
        }
        loop {
            let hit = match grid.get_cell_text_value(1, row) {
                Some(t) => t.as_bytes().first().copied().unwrap_or(0) == letter.cast_unsigned(),
                None => false,
            };
            if hit {
                grid.scroll_to_row(row);
                return;
            }
            if row >= r.bottom {
                return;
            }
            row += 1;
        }
    }

    /// Returns the building's exemplar name if the type is valid, otherwise '<Building>'.
    pub fn get_building_name(t: u32, out: &mut EngineString, bds: &dyn BuildingDevelopmentSimulatorInterface) {
        if bds.is_building_type_valid(t) {
            *out = EngineString::from_str(bds.get_exemplar_name(t).as_str());
        } else {
            *out = EngineString::from_str(NAME_UNKNOWN_BUILDING);
        }
    }

    /// Returns the family's name from the name map. If there is none, it looks up the building types in the family: with none, the result is '<Family>'. Otherwise up to 8 names are joined with ', ' and appended to the output; a 9th adds ', ...' and stops. The order is the set's iteration order.
    pub fn get_building_family_name(fam: u32, out: &mut EngineString, bds: &dyn BuildingDevelopmentSimulatorInterface) {
        let hit = BUILDING_FAMILY_NAME_MAP.with(|m| m.borrow().get(&fam).map(|s| EngineString::from_str(s.as_str())));
        if let Some(n) = hit {
            *out = n;
            return;
        }
        let mut set: UnorderedSet<u32> = UnorderedSet::new();
        if bds.get_building_types_by_family(&mut set, fam).trunc::<u32>() == 0 {
            *out = EngineString::from_str(NAME_UNKNOWN_FAMILY);
            return;
        }
        let mut name = EngineString::new();
        for (i, t) in set.iter().enumerate() {
            if i > 7 {
                out.append(", ...");
                break;
            }
            Self::get_building_name(*t, &mut name, bds);
            if i != 0 {
                out.append(", ");
            }
            out.append(name.as_str());
        }
    }

    /// Returns the prop's name if the type is valid, otherwise '<Prop>'.
    pub fn get_prop_name(t: u32, out: &mut EngineString, pm: &dyn PropManagerInterface) {
        if pm.is_prop_type_valid(t) {
            *out = EngineString::from_str(pm.get_prop_name(t).as_str());
        } else {
            *out = EngineString::from_str(NAME_UNKNOWN_PROP);
        }
    }

    /// Works like the building family name, using the prop family map and the prop types in the family.
    pub fn get_prop_family_name(fam: u32, out: &mut EngineString, pm: &dyn PropManagerInterface) {
        let hit = PROP_FAMILY_NAME_MAP.with(|m| m.borrow().get(&fam).map(|s| EngineString::from_str(s.as_str())));
        if let Some(n) = hit {
            *out = n;
            return;
        }
        let mut v: Vec<u32> = Vec::new();
        if pm.get_prop_types_by_family(&mut v, fam) == 0 {
            *out = EngineString::from_str(NAME_UNKNOWN_FAMILY);
            return;
        }
        let mut name = EngineString::new();
        for (i, t) in v.iter().enumerate() {
            if i > 7 {
                out.append(", ...");
                break;
            }
            Self::get_prop_name(*t, &mut name, pm);
            if i != 0 {
                out.append(", ");
            }
            out.append(name.as_str());
        }
    }

    /// Sort comparator for lot textures. Compares the cells' text as hex numbers, first by the 0xf000 bits, and breaks ties so it never returns equal.
    pub fn lot_texture_sort(
        a: Option<&av_win::controls::grid::CellData>,
        b: Option<&av_win::controls::grid::CellData>,
    ) -> i32 {
        fn hex(c: Option<&av_win::controls::grid::CellData>) -> u32 {
            match c.map(|c| &c.data) {
                Some(av_win::controls::grid::CellValue::Text(t)) => av_win::controls::grid::script::ato_uint32_hex_a(t),
                // The original reads the cell's text as a string without a
                //                 check.
                _ => panic!("LotTextureSort: a cell without text"),
            }
        }
        lot_texture_compare(hex(a), hex(b))
    }

    /// Runs the modal part shared by the pickers. Adds a message filter, restores saved state, runs the modal dialog, saves state, sets focus, and removes the filter.
    /// On OK, pushes the hex value of column 0 of each selected row (up to 32, zeros skipped).
    fn run_picker(&self, w: &WinRef, grid: &dyn WinGridInterface, out: &mut Vec<u32>) -> bool {
        let me = self.me.upgrade().expect("self");
        let filter: Rc<dyn WinMessageFilter> = me.clone();
        w.add_message_filter(filter.clone());
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(w), true);
        let wm = self.get_window_manager().expect("cGZWin +0x8");
        let r = wm.do_modal_win(w);
        saver.save_window_location(Some(w));
        let mw: WinRef = me;
        wm.set_focus(Some(&mw));
        w.remove_message_filter(&filter);
        if r != MODAL_OK {
            return false;
        }
        let mut sel = Vec::new();
        let mut n = 32;
        grid.get_selection_array(Some(&mut sel), &mut n);
        let mut text = String::new();
        for c in sel.iter().take(n.max(0).wrap::<usize>()) {
            if let Some(t) = grid.get_cell_text_value(0, c.row) {
                text = t;
            }
            let v = av_win::controls::grid::script::ato_uint32_hex_a(text.as_bytes());
            if v != 0 {
                out.push(v);
            }
        }
        true
    }

    /// Shows the building family picker, with a script list of three entries. The grid lists the families first, then the buildings, with the preselected ones selected, and is sorted by column 0. Up to 32 selections are allowed. The window is shut down and released at the end.
    pub fn do_select_building_families_ui(&self, out: &mut Vec<u32>, preselected: Option<&[u32]>) -> bool {
        let Some(w) =
            crate::app_statics::create_window_from_script_key(&FAMILY_PICKER_KEY, &view3d_win(), FAMILY_PICKER_ID)
        else {
            return false;
        };
        let ok = match picker_grid(&w, ID_FAMILY_GRID) {
            None => false,
            Some(g) => {
                let grid = query_grid(&*g).expect("grid");
                grid.act_like_a_listbox(2, 32, false);
                grid.clear_selection();
                let bds = ctx().building_development_sim();
                let mut types: Vec<u32> = Vec::new();
                bds.get_all_building_family_types(&mut types);
                let mut row = 0i32;
                for &t in &types {
                    let mut name = EngineString::new();
                    Self::get_building_family_name(t, &mut name, &*bds);
                    Self::add_picker_row(&*grid, row, t, &format!("Family: {}", name.as_str()), preselected);
                    row += 1;
                }
                bds.get_all_building_types_vec(&mut types);
                for &t in &types {
                    let mut name = EngineString::new();
                    Self::get_building_name(t, &mut name, &*bds);
                    Self::add_picker_row(&*grid, row, t, &format!("Bldg: {}", name.as_str()), preselected);
                    row += 1;
                }
                grid.sort_column(0, 0, true, None);
                self.run_picker(&w, &*grid, out)
            }
        };
        w.shutdown();
        ok
    }

    /// One picker row: "0x%08x" in column 0, `label` in column 1 (`SetCellTextValue`(.., 1,
    /// false)), AddCellToSelection(0, row, true) when the type is in `preselected`.
    fn add_picker_row(grid: &dyn WinGridInterface, row: i32, t: u32, label: &str, preselected: Option<&[u32]>) {
        let id = format!("0x{t:08x}");
        grid.set_cell_text_value(0, row, Some(id.as_bytes()), id.len().trunc::<u32>(), 1, false);
        grid.set_cell_text_value(1, row, Some(label.as_bytes()), label.len().trunc::<u32>(), 1, false);
        if preselected.is_some_and(|p| p.contains(&t)) {
            grid.add_cell_to_selection(0, row, true);
        }
    }

    /// Adds a new building: unless the editor is already in building-add mode, the user picks building families via `do_select_building_families_ui`. Any pick switches to that mode and sets the building cursor.
    pub fn do_add_new_building(&self) {
        if self.place_mode() == 1 {
            return;
        }
        self.place_types.borrow_mut().clear();
        let mut v = std::mem::take(&mut *self.place_types.borrow_mut());
        let ok = self.do_select_building_families_ui(&mut v, None);
        let empty = v.is_empty();
        *self.place_types.borrow_mut() = v;
        if !ok || empty {
            return;
        }
        self.put_place_mode(1);
        set_editor_cursor(self, 1);
    }

    /// Collects the lot base texture types on first use, when the cache is empty and the resource manager is available. It gathers instances of the keys 0x7ab50e44 and 0x0986135e and any type in the group, sorts them, and drops an entry that falls below the kept one plus 5. It creates one thumbnail per type, then copies the cached types into `out`.
    pub fn get_all_lot_base_texture_types(&self, out: &mut Vec<u32>) {
        if self.base_texture_types.borrow().is_empty()
            && let Some(rm) = crate::app_statics::rm()
        {
            let mut v: Vec<u32> = rm
                .get_resource_key_list(Some(BASE_TEXTURE_TYPE))
                .iter()
                .filter(|k| k.group_id == BASE_TEXTURE_GROUP)
                .map(|k| k.instance_id)
                .collect();
            collapse_lot_base_texture_types(&mut v);
            *self.base_texture_types.borrow_mut() = v.clone();
            for t in v {
                let b = lot_base_texture_thumbnail(t);
                self.base_texture_buffers.borrow_mut().push(Some(b));
            }
        }
        *out = self.base_texture_types.borrow().clone();
    }

    /// Shows the texture picker: a script picker keyed {0, 0x96a006b0, 0x6987b3f7} with a two-column list (grid 0x6987b3f9), cleared. Each cached texture type becomes a row labelled "0x%08x", with its thumbnail bitmap in column 1. The `preselected` rows are selected, the rows are sorted by column 0 with `compare`, and the picker then runs modally.
    pub fn do_select_textures_ui(
        &self,
        out: &mut Vec<u32>,
        preselected: Option<&[u32]>,
        compare: Option<av_win::controls::grid::SortFunction>,
    ) -> bool {
        let Some(w) =
            crate::app_statics::create_window_from_script_key(&TEXTURE_PICKER_KEY, &view3d_win(), TEXTURE_PICKER_ID)
        else {
            return false;
        };
        let ok = match picker_grid(&w, ID_TEXTURE_GRID) {
            None => false,
            Some(g) => {
                let grid = query_grid(&*g).expect("grid");
                grid.act_like_a_listbox(2, 32, false);
                grid.clear_selection();
                let types = self.base_texture_types.borrow().clone();
                for (i, &t) in types.iter().enumerate() {
                    let row = i.trunc::<i32>();
                    let id = format!("0x{t:08x}");
                    grid.set_cell_text_value(0, row, Some(id.as_bytes()), id.len().trunc::<u32>(), 1, false);
                    let b = self.base_texture_buffers.borrow().get(i).cloned().flatten();
                    grid.set_cell_bitmap(1, row, thumbnail_for_grid(b.as_ref()), 1);
                    if preselected.is_some_and(|p| p.contains(&t)) {
                        grid.add_cell_to_selection(0, row, true);
                    }
                }
                grid.sort_column(0, 0, true, compare);
                self.run_picker(&w, &*grid, out)
            }
        };
        w.shutdown();
        ok
    }

    /// Lets the user pick lot base textures: loads the available texture types into a local list, then shows the texture picker sorted with `lot_texture_compare`.
    pub fn do_select_lot_base_textures_ui(&self, out: &mut Vec<u32>, preselected: Option<&[u32]>) -> bool {
        let mut all = Vec::new();
        self.get_all_lot_base_texture_types(&mut all);
        self.do_select_textures_ui(out, preselected, Some(Self::lot_texture_sort))
    }

    /// Adds a new lot base texture: works like `do_add_new_building`, but switches to texture-add mode (5) and sets the texture cursor.
    pub fn do_add_new_lot_base_texture(&self) {
        if self.place_mode() == 5 {
            return;
        }
        self.place_types.borrow_mut().clear();
        let mut v = std::mem::take(&mut *self.place_types.borrow_mut());
        let ok = self.do_select_lot_base_textures_ui(&mut v, None);
        let empty = v.is_empty();
        *self.place_types.borrow_mut() = v;
        if !ok || empty {
            return;
        }
        self.put_place_mode(5);
        set_editor_cursor(self, 5);
    }

    /// Saves the lot under a new file. A modal save browser opens (200x200), starting at the default path when there is no key yet, or else in the file's directory. A picked file gives a new identity via the exemplar path lookup, or an error box is shown.
    /// With an identity, the old key, path and segments are kept while the new ones are installed (the lot's ID becomes the new instance), then the lot is saved with `report` and `report_error`. A failed save restores the old identity. A successful save adds the lot to the configuration manager if it is missing and refreshes the chooser. When `copy` is set, the old identity is restored too, so the editor keeps editing the original file.
    pub fn save_as(&self, copy: bool, report: bool, report_error: bool) -> bool {
        let mut info = LotConfigurationIdentityInfo::default();
        let browser = new_lce_file_browser();
        let bw: WinRef = browser.clone();
        bw.set_size(200, 200);
        bw.set_flag(0x100, true);
        av_win::controls::file_browser::WinFileBrowserInterface::set_browser_flag(&*browser, 2);
        let mut dir = EngineString::new();
        let key_type = self.identity.borrow().key.map_or(0, |k| k.type_id);
        if key_type == 0 {
            self.get_default_path(&mut dir);
        } else {
            dir = EngineString::from_str(&file_get_path_directory(&self.identity.borrow().path));
        }
        av_win::controls::file_browser::WinFileBrowserInterface::set_current_directory_location(
            &*browser,
            dir.as_str(),
        );
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&bw), true);
        let wm = self.get_window_manager().expect("cGZWin +0x8");
        let mut picked = false;
        if wm.do_modal_win(&bw) != 0 {
            let sel = av_win::controls::file_browser::WinFileBrowserInterface::get_selection(&*browser);
            if sel.kind != 2 {
                self.message_box_a(TEXT_NO_FILE_SELECTED, 0);
            } else if Self::get_identity_info_for_lot_configuration_exemplar_path(
                &EngineString::from_str(&sel.path),
                &mut info,
            ) {
                picked = true;
            } else {
                self.message_box_a(TEXT_INVALID_FILE, 0);
            }
            // The kind test fails before reading the path when the selection lookup
            //             fails (reports false):
            // "Unknown error in file selection." (the port's selection lookup cannot
            //             fail).
            let _ = TEXT_UNKNOWN_SELECTION_ERROR;
        }
        saver.save_window_location(Some(&bw));
        wm.destroy_window(&bw);
        drop(browser);
        let me: WinRef = self.me.upgrade().expect("self");
        wm.set_focus(Some(&me));
        if !picked {
            return false;
        }
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        // Old identity (id, key and path) and segments.
        let (old_id, old_key, old_path, old_seg, old_df) = {
            let mut cur = self.identity.borrow_mut();
            let old = (cur.id, cur.key, std::mem::take(&mut cur.path), cur.segment.take(), cur.directory_files.take());
            cur.id = info.id;
            cur.key = info.key;
            cur.path = std::mem::take(&mut info.path);
            cur.segment = info.segment.take();
            cur.directory_files = info.directory_files.take();
            old
        };
        self.lot_configuration_id.set(self.identity.borrow().id);
        let new_instance = self.identity.borrow().key.map_or(0, |k| k.instance_id);
        lc.id.set(new_instance);
        let ok = self.save(report, report_error);
        let restore = |s: &Self| {
            let mut cur = s.identity.borrow_mut();
            cur.id = old_id;
            cur.key = old_key;
            cur.path = old_path.clone();
            cur.segment = old_seg.clone();
            cur.directory_files = old_df.clone();
            drop(cur);
            s.lot_configuration_id.set(old_id);
            lc.id.set(old_key.map_or(0, |k| k.instance_id));
        };
        if !ok {
            restore(self);
            return false;
        }
        let lcm = ctx().lot_configuration_manager();
        if lcm.get_lot_configuration(lc.get_id().cast_unsigned()).is_none() {
            let l: Rc<dyn LotConfigurationInterface> = lc.clone();
            lcm.add_lot_configuration(Some(&l), true);
        }
        let chooser = self.chooser.borrow().upgrade();
        if let Some(c) = chooser {
            c.setup_lot_configuration_list();
        }
        if copy {
            restore(self);
        }
        true
    }
}

/// Compares the parsed hex values of two lot texture entries for sorting.
fn lot_texture_compare(a: u32, b: u32) -> i32 {
    let d = (a & 0xf000).cast_signed() - (b & 0xf000).cast_signed();
    if d == 0 { if a > b { 1 } else { -1 } } else { d }
}

impl WinMessageFilter for WinLotConfigurationEditor {
    /// Window message filter for the pickers, handling messages routed to the editor's picker windows.
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        match filter_action(msg.msg_type, msg.p1, msg.p2) {
            FilterAction::Sort(b) => {
                self.do_dialog_box_grid_sort(b);
                true
            }
            FilterAction::Letter(c) => {
                self.do_dialog_box_scroll_to_letter(win, c);
                true
            }
            FilterAction::Pass => false,
        }
    }
}

/// Test: checks lot texture sorting over `CellData` in a buffer, and the name lookups for buildings, props, building families and prop families. It uses generated fakes: an invalid type, a family without members, and a family with a count and an empty list, where the output is not cleared. Expected output is in `tests/fixtures/r_o0_16c_names.expected`.
#[cfg(test)]
mod tests_names_and_sort;

/// Test: reads directories of any length by writing the path into a string in long mode (capacity 0x200 backed by a script buffer). It also checks the placeholder thumbnail for texture types: a 32x32 image (`Init(32, 32, 3)`) filled with `ConvertRGBValueToNative(255, 0, 0)`.
#[cfg(test)]
mod tests_base_texture_types;

// ===========================================================================
// R-O0-16d: the prop/flora pickers, the keyboard and the object edits (move, rotate, mirror,
// duplicate, delete, cycle).
// ===========================================================================

use av_iface::OccupantInterface;

/// The prop picker's script key {0, 0x96a006b0, 0x697cef4c}, its window ID 0x97cefb0 and its grid control 0x97cefb1.
const PROP_PICKER_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0x697c_ef4c };
const PROP_PICKER_ID: u32 = 0x097c_efb0;
const PROP_PICKER_GRID: u32 = 0x097c_efb1;
/// The flora picker's script key {0, 0x96a006b0, 0x89404462}, its window 0x89264bfa and its grid 0x69433083.
const FLORA_PICKER_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0x8940_4462 };
const FLORA_PICKER_ID: u32 = 0x8926_4bfa;
const FLORA_PICKER_GRID: u32 = 0x6943_3083;
/// Label suffixes for the prop picker: " (F)" for families and " (P)" for props.
const PROP_FAMILY_SUFFIX: &str = " (F)";
const PROP_TYPE_SUFFIX: &str = " (P)";
/// Label for a flora family without a known name, and for flora types: `<Flora>`.
const NAME_UNKNOWN_FLORA: &str = "<Flora>";
/// Text of the help box shown by `do_show_help_ui`.
const HELP_TEXT: &str = "The answer to all your questions is:\nAsk Paul Pedriana";
const HELP_CAPTION: &str = "Help System";
/// Question asked before a lot configuration object is deleted. The `%s` placeholder is filled in at display time.
const DELETE_QUESTION_FMT: &str = "Are you sure you want to delete this %s?";
/// Margin kept between a lot object and the lot's edges when the object is clamped inside the lot bounds.
const LOT_EDGE_MARGIN: f32 = 0.05;

/// Creates a fresh GUID through the framework's global COM services, used when duplicating an object.
fn editor_create_guid() -> u32 {
    ctx().fw().com_ref().create_guid()
}

/// Reports whether a key is currently held down, queried through the window manager's keyboard.
fn is_key_down_now_static(key: u32) -> bool {
    av_win::services::wm().is_some_and(|m| m.keyboard().is_key_down_now(key))
}

/// Movement step per key press: 0.5 when Ctrl is held, 0.25 otherwise.
const MOVE_STEP: [f32; 2] = [0.5, 0.25];

fn move_step(index: usize) -> f32 {
    MOVE_STEP[index]
}

/// Moves the selected object in a lot of `sx` x `sz`. The base step is 0.5 with Ctrl and 0.25 without, multiplied by 4 with Shift and by 8 with Alt (only the low flag bits are tested). The object is then moved by key and clamped within the lot bounds, with `rotated` set to `kind != 4`.
pub fn move_object_in_lot(
    o: &mut LotConfigurationObject,
    key: u32,
    flags: u32,
    sx: f32,
    sz: f32,
    space_down: impl Fn() -> bool,
) {
    let f = flags.trunc::<u8>();
    let mut step = move_step(usize::from(f & 2 == 0));
    if f & 1 != 0 {
        step *= 4.0;
    }
    if f & 4 != 0 {
        step *= 8.0;
    }
    move_object_by_key(o, key, step, space_down);
    let rotated = o.kind != 4;
    clamp_object_to_lot(o, sx, sz, rotated);
}

/// Returns the entry after the first occurrence of `cur`, wrapping to the first entry after the last one. If `cur` is absent, returns the first entry.
fn next_in_cycle(v: &[u32], cur: u32) -> u32 {
    let i = match v.iter().position(|&t| t == cur) {
        Some(i) if i != v.len() - 1 => i + 1,
        _ => 0,
    };
    v[i]
}

/// Returns the display name of a lot configuration object kind, and the capital letter to write over its first byte (kinds 3 and 4 both use 'F'). Kinds 5, 6 and above 7 are named "unknown".
fn object_kind_name(kind: u8) -> (&'static str, u8) {
    match kind {
        0 => ("building", b'B'),
        1 => ("prop", b'P'),
        2 => ("lot texture", b'L'),
        3 => ("foundation", b'F'),
        4 => ("flora", b'F'),
        7 => ("network", b'N'),
        _ => ("unknown", b'U'),
    }
}

/// Clamps an object within a lot of `sx` x `sz`. When `rotated`, the bounding rectangle is kept inside the lot, respecting the margin from the near edges. Otherwise the position is clamped. Each correction moves the position and the rectangle together. Finally, a negative x position is set to 0.
pub fn clamp_object_to_lot(o: &mut LotConfigurationObject, sx: f32, sz: f32, rotated: bool) {
    let m = LOT_EDGE_MARGIN;
    if rotated {
        let rect_min_x = o.rect_18;
        if rect_min_x < m {
            let d = m - rect_min_x;
            o.x += d;
            o.rect_18 = rect_min_x + d;
            o.rect_10 += d;
        }
        let rect_min_x_new = o.rect_18;
        let rect_min_z = o.rect_1c;
        if rect_min_z < m {
            let d = m - rect_min_z;
            o.z += d;
            o.rect_1c = rect_min_z + d;
            o.rect_14 += d;
        }
        let rect_min_z_new = o.rect_1c;
        let rect_max_x = o.rect_10;
        let limit_x = sx + -m;
        if rect_max_x > limit_x {
            let d = rect_max_x - limit_x;
            o.x -= d;
            o.rect_18 = rect_min_x_new - d;
            o.rect_10 = rect_max_x - d;
        }
        let rect_max_z = o.rect_14;
        let limit_z = sz + -m;
        if rect_max_z > limit_z {
            let d = rect_max_z - limit_z;
            o.z -= d;
            o.rect_1c = rect_min_z_new - d;
            o.rect_14 = rect_max_z - d;
        }
    } else {
        let pos_x = o.x;
        if pos_x < m {
            let d = m - pos_x;
            o.x = pos_x + d;
            o.rect_18 += d;
            o.rect_10 += d;
        }
        let x_after = o.x;
        let pos_z = o.z;
        if pos_z < m {
            let d = m - pos_z;
            o.z = pos_z + d;
            o.rect_1c += d;
            o.rect_14 += d;
        }
        let z_after = o.z;
        let max_x = sx + -m;
        if x_after > max_x {
            let d = x_after - max_x;
            o.x = x_after - d;
            o.rect_18 -= d;
            o.rect_10 -= d;
        }
        let max_z = sz + -m;
        if z_after > max_z {
            let d = z_after - max_z;
            o.z = z_after - d;
            o.rect_1c -= d;
            o.rect_14 -= d;
        }
    }
    if o.x < 0.0 {
        o.x = 0.0;
    }
}

/// Moves an object by one step for a key. Left and right change x, along with the rectangle's x edges. Up and down change z, or, while Space is held, change a prop's height. The Space check is made only for those two keys.
pub fn move_object_by_key(o: &mut LotConfigurationObject, key: u32, step: f32, space_down: impl Fn() -> bool) {
    match key {
        37 => {
            let (x, f10) = (o.x, o.rect_10);
            o.x = x - step;
            o.rect_18 -= step;
            o.rect_10 = f10 - step;
        }
        39 => {
            o.x += step;
            o.rect_18 += step;
            o.rect_10 += step;
        }
        40 => {
            if !space_down() {
                o.z += step;
                o.rect_1c += step;
                o.rect_14 += step;
            } else if o.kind == 1 {
                o.y -= step;
            }
        }
        38 => {
            if !space_down() {
                let (z, f14) = (o.z, o.rect_14);
                o.z = z - step;
                o.rect_1c -= step;
                o.rect_14 = f14 - step;
            } else if o.kind == 1 {
                o.y += step;
            }
        }
        _ => {}
    }
}

/// Turns an object a quarter turn: its rotation value advances by one, modulo 4. Its rectangle turns a quarter about its position by swapping the half extents on x and z.
pub fn rotate_object_quarter(o: &mut LotConfigurationObject) {
    o.byte_2 = o.byte_2.wrapping_add(1) & 3;
    let width = o.rect_10 - o.rect_18;
    let depth = o.rect_14 - o.rect_1c;
    let center_x = o.x;
    let half_depth = depth * 0.5;
    o.rect_18 = center_x - half_depth;
    let center_z = o.z;
    let half_width = width * 0.5;
    o.rect_1c = center_z - half_width;
    o.rect_10 = half_depth + center_x;
    o.rect_14 = half_width + center_z;
}

/// Places a duplicate in a lot of `sx` x `sz`. It is offset by 4 on x and z, along with the rectangle. Adding 0.0 turns a negative zero into zero.
/// If the copy is outside the lot (its x maximum passes `sx`, its z minimum is below 0, its x minimum is below 0, or its z maximum passes `sz`), it moves back by 8 on all axes. If still outside, it moves +4 on x and on the rectangle's x edges, keeping z. If still outside, it moves the x edges back by 8 and the z edges forward by 8, without a further check.
pub fn place_duplicate(o: &mut LotConfigurationObject, sx: f32, sz: f32) {
    let out = |o: &LotConfigurationObject| o.rect_18 > sx || o.rect_14 < 0.0 || o.rect_10 < 0.0 || o.rect_1c > sz;
    o.x += 4.0;
    o.y += 0.0;
    o.z += 4.0;
    o.rect_10 += 4.0;
    o.rect_14 += 4.0;
    o.rect_18 += 4.0;
    o.rect_1c += 4.0;
    if out(o) {
        o.x += -8.0;
        o.z += -8.0;
        o.rect_10 += -8.0;
        o.rect_14 += -8.0;
        o.rect_18 += -8.0;
        o.rect_1c += -8.0;
    }
    if out(o) {
        o.x += 4.0;
        o.z += 0.0;
        o.rect_10 += 4.0;
        o.rect_14 += 0.0;
        o.rect_18 += 4.0;
        o.rect_1c += 0.0;
    }
    if out(o) {
        o.x += -8.0;
        o.z += 8.0;
        o.rect_10 += -8.0;
        o.rect_14 += 8.0;
        o.rect_18 += -8.0;
        o.rect_1c += 8.0;
    }
}

/// Maps a key press, with modifier flags (1 Shift, 2 Ctrl, 4 Alt), to the editor action it triggers.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum EditorKeyAction {
    Nothing,
    AddNewBuilding,
    /// Esc: placement mode 0 and the cursor slot.
    CancelPlacement,
    /// 'C': `view_mode` = (`view_mode` + 1) % 7, then `Refresh3DView`.
    CycleViewMode,
    Refresh3DView,
    AddNewFlora,
    /// Shift/Ctrl+'F': placement mode 8 with the cursor slot (unless already 8).
    FloraBrushMode,
    GoTo3DView,
    AddNewProp {
        families: bool,
        props: bool,
    },
    Save,
    SaveAs {
        copy: bool,
    },
    AddNewLotBaseTexture,
    ShowHelp,
    Move(u32),
    Rotate,
    Delete,
    Mirror,
    Duplicate,
    /// Home: height set to 0.
    Ground,
    CycleSelected,
}

/// Decides the editor action for a key press. Keys that act on the selected object apply only when there is a selection.
pub fn editor_key_action(key: u32, flags: u32, has_selection: bool) -> EditorKeyAction {
    use EditorKeyAction as A;
    let f = flags.trunc::<u8>();
    match key {
        66 => A::AddNewBuilding,
        27 => A::CancelPlacement,
        67 => A::CycleViewMode,
        82 => A::Refresh3DView,
        70 => {
            if f.trailing_zeros() >= 2 {
                A::AddNewFlora
            } else {
                A::FloraBrushMode
            }
        }
        71 => A::GoTo3DView,
        80 => {
            let shift = flags & 1;
            A::AddNewProp { families: shift == 0, props: shift != 0 || f & 2 == 0 }
        }
        83 => {
            if f & 2 == 0 {
                A::Nothing
            } else if f & 1 == 0 {
                if f & 4 == 0 { A::Save } else { A::SaveAs { copy: true } }
            } else {
                A::SaveAs { copy: false }
            }
        }
        84 => A::AddNewLotBaseTexture,
        112 => A::ShowHelp,
        _ if !has_selection => A::Nothing,
        37..=40 => A::Move(key),
        33 | 34 => A::Rotate,
        8 | 46 => A::Delete,
        77 => A::Mirror,
        68 => {
            if f & 2 == 0 {
                A::Nothing
            } else {
                A::Duplicate
            }
        }
        36 => A::Ground,
        78 => A::CycleSelected,
        _ => A::Nothing,
    }
}

impl WinLotConfigurationEditor {
    /// The lot size as the move and duplicate operations read it: the floats of
    /// `size_x << 4` and `size_z << 4`.
    fn lot_extent(&self) -> (f32, f32) {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        ((i32::from(lc.size_x.get()) << 4).to_f32_lossy(), (i32::from(lc.size_z.get()) << 4).to_f32_lossy())
    }

    /// A copy of the object at `i` in the lot's object vector: the original edits it in
    ///     place.
    pub fn object_at(&self, i: usize) -> LotConfigurationObject {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let objects = lc.objects.borrow().clone();
        (*objects[i]).clone()
    }

    /// Writes back the object at `i` (the in-place edit of the original).
    pub fn store_object(&self, i: usize, o: LotConfigurationObject) {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let mut v: Vec<_> = (**lc.objects.borrow()).clone();
        v[i] = Rc::new(o);
        *lc.objects.borrow_mut() = Rc::new(v);
    }

    /// The tail every edit shares: `modified` = true, `SetTitle`,
    ///     `DrawCurrentLotConfiguration` and
    /// `InvalidateSelfAndParents`.
    fn object_edited(&self) {
        self.modified.set(true);
        self.set_title();
        self.draw_current_lot_configuration();
        self.invalidate_self_and_parents();
    }

    /// Runs the modal for the prop and flora pickers. Selected rows are read as for the building picker, but each row's first column is read into a fresh string.
    fn run_picker_fresh(&self, w: &WinRef, grid: &dyn WinGridInterface, out: &mut Vec<u32>) -> bool {
        let me = self.me.upgrade().expect("self");
        let filter: Rc<dyn WinMessageFilter> = me.clone();
        w.add_message_filter(filter.clone());
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(w), true);
        let wm = self.get_window_manager().expect("cGZWin +0x8");
        let r = wm.do_modal_win(w);
        saver.save_window_location(Some(w));
        let mw: WinRef = me;
        wm.set_focus(Some(&mw));
        w.remove_message_filter(&filter);
        if r != MODAL_OK {
            return false;
        }
        let mut sel = Vec::new();
        let mut n = 32;
        grid.get_selection_array(Some(&mut sel), &mut n);
        for c in sel.iter().take(n.max(0).wrap::<usize>()) {
            let text = grid.get_cell_text_value(0, c.row).unwrap_or_default();
            let v = av_win::controls::grid::script::ato_uint32_hex_a(text.as_bytes());
            if v != 0 {
                out.push(v);
            }
        }
        true
    }

    /// Shows the prop picker, opened from the 3D view window: a script key {0, 0x96a006b0, 0x697cef4c} and a two-column list (grid 0x97cefb1, 32 selections), cleared. With `families`, one row per prop family, labelled "0x%08x" or the family name plus " (F)". With `props`, one row per prop type, labelled with the prop name plus " (P)". The `preselected` entries are selected and the rows are sorted by column 0. The picker then runs modally, and the window is shut down and released at the end.
    pub fn do_select_prop_families_ui(
        &self,
        out: &mut Vec<u32>,
        preselected: Option<&[u32]>,
        families: bool,
        props: bool,
    ) -> bool {
        let Some(w) =
            crate::app_statics::create_window_from_script_key(&PROP_PICKER_KEY, &view3d_win(), PROP_PICKER_ID)
        else {
            return false;
        };
        let ok = match picker_grid(&w, PROP_PICKER_GRID) {
            None => false,
            Some(g) => {
                let grid = query_grid(&*g).expect("grid");
                grid.act_like_a_listbox(2, 32, false);
                grid.clear_selection();
                let pm = ctx().prop_manager();
                let mut types: Vec<u32> = Vec::new();
                let mut row = 0i32;
                if families {
                    pm.get_all_prop_family_types(&mut types);
                    for &t in &types {
                        let mut name = EngineString::new();
                        Self::get_prop_family_name(t, &mut name, &*pm);
                        Self::add_picker_row(
                            &*grid,
                            row,
                            t,
                            &format!("{}{PROP_FAMILY_SUFFIX}", name.as_str()),
                            preselected,
                        );
                        row += 1;
                    }
                }
                if props {
                    pm.get_all_prop_types(&mut types);
                    for &t in &types {
                        let mut name = EngineString::new();
                        Self::get_prop_name(t, &mut name, &*pm);
                        Self::add_picker_row(
                            &*grid,
                            row,
                            t,
                            &format!("{}{PROP_TYPE_SUFFIX}", name.as_str()),
                            preselected,
                        );
                        row += 1;
                    }
                }
                grid.sort_column(0, 0, true, None);
                self.run_picker_fresh(&w, &*grid, out)
            }
        };
        w.shutdown();
        ok
    }

    /// Adds a new prop: unless the editor is already in prop-add mode, the user picks prop families and props with `do_select_prop_families_ui`. Any pick switches to that mode and sets the prop cursor.
    pub fn do_add_new_prop(&self, families: bool, props: bool) {
        if self.place_mode() == 3 {
            return;
        }
        self.place_types.borrow_mut().clear();
        let mut v = std::mem::take(&mut *self.place_types.borrow_mut());
        let ok = self.do_select_prop_families_ui(&mut v, None, families, props);
        let empty = v.is_empty();
        *self.place_types.borrow_mut() = v;
        if !ok || empty {
            return;
        }
        self.put_place_mode(3);
        set_editor_cursor(self, 3);
    }

    /// Gets a flora family's name from the name map, or "<Flora>" if it has none. The result replaces the output string rather than appending to it.
    pub fn get_flora_family_name(fam: u32, out: &mut EngineString) {
        let hit = FLORA_FAMILY_NAME_MAP.with(|m| m.borrow().get(&fam).map(|s| EngineString::from_str(s.as_str())));
        *out = hit.unwrap_or_else(|| EngineString::from_str(NAME_UNKNOWN_FLORA));
    }

    /// Shows the flora picker (script key {0, 0x96a006b0, 0x89404462}, window 0x89264bfa, grid 0x69433083). It has one row per flora family, labelled with its name, then one row per flora type, labelled "<Flora>". Otherwise it works like the prop picker.
    pub fn do_select_flora_families_ui(&self, out: &mut Vec<u32>, preselected: Option<&[u32]>) -> bool {
        let Some(w) =
            crate::app_statics::create_window_from_script_key(&FLORA_PICKER_KEY, &view3d_win(), FLORA_PICKER_ID)
        else {
            return false;
        };
        let ok = match picker_grid(&w, FLORA_PICKER_GRID) {
            None => false,
            Some(g) => {
                let grid = query_grid(&*g).expect("grid");
                grid.act_like_a_listbox(2, 32, false);
                grid.clear_selection();
                let fs = ctx().flora_sim();
                let mut types: Vec<u32> = Vec::new();
                fs.get_all_flora_family_types(&mut types);
                let mut row = 0i32;
                for &t in &types {
                    let mut name = EngineString::new();
                    Self::get_flora_family_name(t, &mut name);
                    Self::add_picker_row(&*grid, row, t, name.as_str(), preselected);
                    row += 1;
                }
                fs.get_all_flora_types_vec(&mut types);
                for &t in &types {
                    Self::add_picker_row(&*grid, row, t, NAME_UNKNOWN_FLORA, preselected);
                    row += 1;
                }
                grid.sort_column(0, 0, true, None);
                self.run_picker_fresh(&w, &*grid, out)
            }
        };
        w.shutdown();
        ok
    }

    /// Adds new flora: works like `do_add_new_prop`, but switches to flora-add mode (2) and sets the flora cursor.
    pub fn do_add_new_flora(&self) {
        if self.place_mode() == 2 {
            return;
        }
        self.place_types.borrow_mut().clear();
        let mut v = std::mem::take(&mut *self.place_types.borrow_mut());
        let ok = self.do_select_flora_families_ui(&mut v, None);
        let empty = v.is_empty();
        *self.place_types.borrow_mut() = v;
        if !ok || empty {
            return;
        }
        self.put_place_mode(2);
        set_editor_cursor(self, 2);
    }

    /// Shows the help box with the help text, under the title "Help System", as a standard message box. The page argument is unused.
    pub fn do_show_help_ui(&self, _page: i32) -> bool {
        msg_box(self, HELP_TEXT, HELP_CAPTION, 0);
        true
    }

    /// Keeps an object within the lot's bounds, using the lot's current size.
    pub fn move_object_to_within_lot_bounds(&self, o: &mut LotConfigurationObject, rotated: bool) {
        let (sx, sz) = self.lot_extent();
        clamp_object_to_lot(o, sx, sz, rotated);
    }

    /// Moves the object at index `i` by one key press. The step is 0.5 with Ctrl or 0.25 without, multiplied by 4 with Shift and by 8 with Alt. The object is moved by key, then clamped within the lot bounds with `rotated` set to `kind != 4`, and the common edit follow-up runs.
    pub fn move_object(&self, i: usize, key: u32, flags: u32) {
        let mut o = self.object_at(i);
        let (sx, sz) = self.lot_extent();
        move_object_in_lot(&mut o, key, flags, sx, sz, || is_key_down_now_static(32));
        self.store_object(i, o);
        self.object_edited();
    }

    /// Turns the object at index `i` a quarter turn with no bounds check, then runs the common edit follow-up. The key and flags arguments are unused.
    pub fn rotate_object(&self, i: usize, _key: u32, _flags: u32) {
        let mut o = self.object_at(i);
        rotate_object_quarter(&mut o);
        self.store_object(i, o);
        self.object_edited();
    }

    /// Mirrors the object at index `i`, but only lot textures (kind 2): toggles its flag byte, then runs the common edit follow-up. The key and flags arguments are unused.
    pub fn mirror_object(&self, i: usize, _key: u32, _flags: u32) {
        let mut o = self.object_at(i);
        if o.kind != 2 {
            return;
        }
        o.flags_3 = u8::from(o.flags_3 == 0);
        self.store_object(i, o);
        self.object_edited();
    }

    /// Selects the given object, or clears the selection. If a drag is in progress it ends and releases mouse capture. The selection stores the object's index in the object list (none when there is no object or it is not in the list).
    pub fn set_selected_lot_configuration_object(&self, sel: Option<usize>) {
        if self.selected.get() == sel {
            return;
        }
        if self.dragging.get() {
            self.dragging.set(false);
            if av_win::controls::value_support::am_capturing(self) {
                av_win::controls::value_support::release_capture(self);
            }
        }
        self.selected.set(sel);
        if let Some(i) = sel {
            let n = self.lot_configuration.borrow().as_ref().expect("+0x288").objects.borrow().len();
            if i < n {
                self.put_selected_index(i.trunc::<i32>());
                return;
            }
        }
        self.put_selected_index(0);
    }

    /// Duplicates buildings, props, lot textures and flora only. The copy gets a new GUID and is placed by `place_duplicate`, inserted at the front of the list and selected, then the edit tail runs.
    pub fn duplicate_object(&self, i: usize, _key: u32, _flags: u32) {
        let mut o = self.object_at(i);
        if !matches!(o.kind, 0 | 1 | 2 | 4) {
            return;
        }
        o.object_id = editor_create_guid();
        let (sx, sz) = self.lot_extent();
        place_duplicate(&mut o, sx, sz);
        {
            let lc = self.lot_configuration.borrow().clone().expect("+0x288");
            let mut v: Vec<_> = (**lc.objects.borrow()).clone();
            v.insert(0, Rc::new(o));
            *lc.objects.borrow_mut() = Rc::new(v);
        }
        self.set_selected_lot_configuration_object(Some(0));
        self.object_edited();
    }

    /// Returns the display name for an object kind: "building", "prop", "lot texture", "foundation" (3), "flora" (4), "network" (7), or "unknown". With `capital`, the first letter is uppercased.
    pub fn get_lot_configuration_object_name(o: &LotConfigurationObject, out: &mut EngineString, capital: bool) {
        let (name, cap) = object_kind_name(o.kind);
        let mut s = name.as_bytes().to_vec();
        if capital {
            s[0] = cap;
        }
        *out = EngineString::from_str(std::str::from_utf8(&s).expect("ascii"));
    }

    /// Deletes an object from the list if it is present. When `ask` is set, the user is first asked "Are you sure you want to delete this %s?" (style 3), and answering no keeps it. Deleting a building clears its building field. If the deleted object was selected, the selection is cleared. Then the lot is redrawn and the window invalidated, without updating the title.
    pub fn delete_lot_configuration_object(&self, i: usize, ask: bool) {
        let o = self.object_at(i);
        if ask {
            let mut name = EngineString::new();
            Self::get_lot_configuration_object_name(&o, &mut name, false);
            let text = DELETE_QUESTION_FMT.replace("%s", name.as_str());
            if self.message_box_a(&text, 3) == MSGBOX_RESULT_49 {
                return;
            }
        }
        if o.kind == 0 {
            self.put_current_building_type(0);
        }
        {
            let lc = self.lot_configuration.borrow().clone().expect("+0x288");
            let mut v: Vec<_> = (**lc.objects.borrow()).clone();
            if i < v.len() {
                v.remove(i);
                *lc.objects.borrow_mut() = Rc::new(v);
            }
        }
        if self.selected.get() == Some(i) {
            self.selected.set(None);
        }
        self.draw_current_lot_configuration();
        self.invalidate_self_and_parents();
    }

    /// Cycles the selected object to its next variant. This uses the lot at (1, 1) and the IDs the lot configuration manager lists for the object. For a building, the lot's building is swapped for the next ID and the new building is stored in the object's building field. For flora, the occupant is replaced by a new one of the next flora type at the same position, tagged with the object's index.
    pub fn cycle_selected_object(&self) {
        let Some(sel) = self.selected.get() else { return };
        let Some(lot) = ctx().lot_manager().get_lot(1, 1, false) else { return };
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let objects = lc.objects.borrow().clone();
        let obj = objects[sel].clone();
        let mut ids: Vec<u32> = Vec::new();
        self.lcm.borrow().clone().expect("+0x238").get_object_id_array(Some(&*obj), &mut ids);
        if ids.is_empty() {
            return;
        }
        let kind = obj.kind;
        let bds = || ctx().building_development_sim();
        match kind {
            0 => {
                let Some(b) = lot.get_building() else { return };
                let next = next_in_cycle(&ids, b.get_building_type().cast_unsigned());
                bds().get_lot_developer().expect("GetLotDeveloper").change_building(Some(&lot), next);
                self.put_current_building_type(next);
            }
            4 => {
                let idx = sel.trunc::<u32>();
                let mut occ: Option<Rc<dyn OccupantInterface>> = None;
                let dev = bds().get_lot_developer().expect("GetLotDeveloper");
                if !dev.get_lot_configuration_object_occupant(Some(&lot), idx, &mut occ) {
                    return;
                }
                let occ = occ.expect("occupant");
                let Some(flora) = occ.as_flora_occupant() else { return };
                let next = next_in_cycle(&ids, flora.get_flora_type().cast_unsigned());
                let mut pos = [0f32; 3];
                occ.get_position(&mut pos);
                let fs = ctx().flora_sim();
                fs.demolish_flora_occupant(Some(&occ), 0);
                if let Some(n) = fs.add_new_flora_occupant_at(next, &mut pos, false) {
                    n.set_lot_tag(idx);
                }
            }
            _ => {}
        }
    }

    /// Handles a key press. While a capture is active the key is consumed. Otherwise the drag flag is cleared and the key goes to `editor_key_action`. Always returns true.
    pub fn on_key_down_impl(&self, key: u32, flags: u32) -> bool {
        use EditorKeyAction as A;
        if av_win::controls::value_support::am_capturing(self) {
            return true;
        }
        self.dragging.set(false);
        let sel = self.selected.get();
        match editor_key_action(key, flags, sel.is_some()) {
            A::Nothing => {}
            A::AddNewBuilding => self.do_add_new_building(),
            A::CancelPlacement => {
                self.put_place_mode(0);
                set_editor_cursor(self, 0);
            }
            A::CycleViewMode => {
                let mut v = self.view_mode().wrapping_add(1);
                if v == 7 {
                    v = 0;
                }
                self.put_view_mode(v);
                self.refresh3_d_view();
            }
            A::Refresh3DView => self.refresh3_d_view(),
            A::AddNewFlora => self.do_add_new_flora(),
            A::FloraBrushMode => {
                if self.place_mode() != 8 {
                    self.put_place_mode(8);
                    set_editor_cursor(self, 6);
                }
            }
            A::GoTo3DView => {
                self.go_to3_d_view();
            }
            A::AddNewProp { families, props } => self.do_add_new_prop(families, props),
            A::Save => {
                self.save(true, true);
            }
            A::SaveAs { copy } => {
                self.save_as(copy, true, true);
            }
            A::AddNewLotBaseTexture => self.do_add_new_lot_base_texture(),
            A::ShowHelp => {
                self.do_show_help_ui(0);
            }
            A::Move(k) => self.move_object(sel.expect("+0x2c8"), k, flags),
            A::Rotate => self.rotate_object(sel.expect("+0x2c8"), key, flags),
            A::Delete => self.delete_lot_configuration_object(sel.expect("+0x2c8"), true),
            A::Mirror => self.mirror_object(sel.expect("+0x2c8"), key, flags),
            A::Duplicate => self.duplicate_object(sel.expect("+0x2c8"), key, flags),
            A::Ground => {
                let i = sel.expect("+0x2c8");
                let mut o = self.object_at(i);
                if o.y != 0.0 {
                    o.y = 0.0;
                    self.store_object(i, o);
                    self.object_edited();
                }
            }
            A::CycleSelected => self.cycle_selected_object(),
        }
        true
    }
}

#[cfg(test)]
mod tests_move_object_within_bounds;

// ===========================================================================
// R-O0-16e: hit test, placement, foundation, fences and the edit menus.
// ===========================================================================

/// Key of the foundation picker script {0, 0x96a006b0, 0xe9263d4e} and its window ID 0xa9264c0e.
const FOUNDATION_PICKER_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xe926_3d4e };
const FOUNDATION_PICKER_ID: u32 = 0xa926_4c0e;
/// Its grid child (looked up by id, -383365519).
const FOUNDATION_PICKER_GRID: u32 = 0xe926_4e71;
/// Key of the network node path dialog {0, 0x96a006b0, 0xe9263d4c}, its window ID 0xc9264be2, and its text edit ID 0x89264d48.
const NODE_PATH_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xe926_3d4c };
const NODE_PATH_ID: u32 = 0xc926_4be2;
const NODE_PATH_EDIT: u32 = 0x8926_4d48;
const NODE_PATH_CAPTION: &str = "Set path ID for connection";
/// Property holder interface IID 0x25216283, the property tested with `HasProperty` (0x68fcff37), and the name read at offset 0x20.
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_ISC_PROPERTY_HOLDER_LCE: u32 = 0x2521_6283;
const PROPERTY_ALGORITHMIC_FOUNDATION: u32 = 0x68fc_ff37;
const PROPERTY_EXEMPLAR_NAME: u32 = 0x20;
const TEXT_UNKNOWN_IMPLEMENTATION: &str = "Unknown implementation type";
/// Entries of the lot foundation popup menu. "---" is a separator.
const FOUNDATION_MENU: [&str; 4] = ["Set Lot Foundation...", "Delete Lot Foundation", "---", "Help... (F1)"];
const TEXT_REMOVE_FOUNDATION: &str = "Are you sure you want to remove the lot foundation?";
/// Entries of the fence popup menu. "---" is a separator.
const FENCE_MENU: [&str; 3] = ["Set Fence Type...", "---", "Help... (F1)"];
const TEXT_FENCE_MENU_NOT_DONE: &str = "Sorry, the fence options menu isn't implemented yet and won't be implemented until fence functionality is in place.";

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si as cvtt;

/// Display names for the eight lot configuration object kinds, from "Building" through "Network".
const LOT_CONFIGURATION_OBJECT_TYPE_NAME: [&str; 8] =
    ["Building", "Prop", "Texture", "Foundation", "Flora", "Water constraint", "Terrain constraint", "Network"];

/// Looks up the display name for an object kind. Kinds past 7 have no name, and this port panics on them rather than reading unrelated memory.
fn lot_configuration_object_type_name(kind: u8) -> &'static str {
    LOT_CONFIGURATION_OBJECT_TYPE_NAME[kind as usize]
}

/// Rectangle test for one object. Its bounds (max x, max z, min x, min z) are scaled and truncated, then the point is checked against them.
fn object_hit(o: &LotConfigurationObject, scale: f32, x: i32, y: i32) -> bool {
    y <= cvtt(o.rect_14 / scale)
        && x <= cvtt(o.rect_10 / scale)
        && x >= cvtt(o.rect_18 / scale)
        && y >= cvtt(o.rect_1c / scale)
}

/// Result when no object is under the point, for a lot of `sx` by `sz` cells at `scale`: 3 on a cell line (within 3 pixels), 2 on the 6-pixel band past the right or bottom edge, 1 inside, 0 outside. The 32-bit offset arithmetic wraps, so scale 0 gives 0x80000000 from the float-to-int conversion.
pub fn hit_test_lot_area(sx: u8, sz: u8, scale: f32, x: i32, y: i32) -> u32 {
    let w = (i32::from(sx) << 4).to_f32_lossy();
    let h = (i32::from(sz) << 4).to_f32_lossy();
    let left = cvtt(0.0f32 / scale);
    let right = cvtt(w / scale);
    let bottom = cvtt(h / scale);
    let mut px = 0i32;
    let mut i: u32 = u32::MAX;
    loop {
        let c = cvtt(px.to_f32_lossy() / scale);
        if x >= c.wrapping_sub(3) && x <= c.wrapping_add(3) && y <= bottom {
            return 3;
        }
        i = i.wrapping_add(1);
        px += 16;
        if i >= u32::from(sx) {
            break;
        }
    }
    let mut pz = 0i32;
    let mut j: u32 = u32::MAX;
    loop {
        let c = cvtt(pz.to_f32_lossy() / scale);
        if y >= c.wrapping_sub(3) && y <= c.wrapping_add(3) && x <= right {
            return 3;
        }
        j = j.wrapping_add(1);
        pz += 16;
        if j >= u32::from(sz) {
            break;
        }
    }
    let r6 = right.wrapping_add(6);
    let b6 = bottom.wrapping_add(6);
    if b6 >= y && r6 >= x && x >= right && y >= left {
        2
    } else if x < left {
        0
    } else if b6 >= y && r6 >= x && y >= bottom {
        2
    } else {
        u32::from(y >= left && x <= right && y <= bottom)
    }
}

/// Hit test over the objects. `selected` is the currently selected object and its index. `popup` receives "%d: %s" items (index, type name) and returns the row the user picked.
pub fn hit_test_objects(
    objects: &[LotConfigurationObject],
    selected: Option<(&LotConfigurationObject, usize, u32)>,
    sx: u8,
    sz: u8,
    scale: f32,
    x: i32,
    y: i32,
    flags: u32,
    popup: &mut dyn FnMut(&[EngineString]) -> i32,
) -> (u32, Option<usize>) {
    if flags.trunc::<u8>() & 2 == 0
        && let Some((o, sel, index)) = selected
        && cvtt(o.rect_14 / scale) >= y
        && cvtt(o.rect_10 / scale) >= x
        && cvtt(o.rect_18 / scale) <= x
        && cvtt(o.rect_1c / scale) <= y
    {
        return (index.wrapping_add(100), Some(sel));
    }
    let hits: Vec<u32> =
        objects.iter().enumerate().filter(|(_, o)| object_hit(o, scale, x, y)).map(|(i, _)| i.trunc::<u32>()).collect();
    if !hits.is_empty() {
        let pick = if hits.len() >= 2 && flags & 2 != 0 {
            let items: Vec<EngineString> = hits
                .iter()
                .map(|&i| {
                    EngineString::from_str(&format!(
                        "{}: {}",
                        i,
                        lot_configuration_object_type_name(objects[i as usize].kind)
                    ))
                })
                .collect();
            let r = popup(&items);
            // The result is zero-extended from a 32-bit value, so -1 fails the bounds check.
            if u64::from(r.cast_unsigned()) < hits.len() as u64 {
                hits[r.cast_unsigned() as usize]
            } else {
                return (0, None);
            }
        } else {
            hits[0]
        };
        return (pick.wrapping_add(100), Some(pick as usize));
    }
    (hit_test_lot_area(sx, sz, scale, x, y), None)
}

/// Fence segment for a click at (x, y) on a lot of `sx` by `sz` cells. Within 3 pixels of a column line it gives a vertical segment {i, y*s/16, i, y*s/16 + 1}. Otherwise it gives a horizontal segment {x*s/16, j, x*s/16 + 1, j}. Off all lines it returns None. Byte values wrap.
pub fn fence_segment_at(sx: u8, sz: u8, scale: f32, x: i32, y: i32) -> Option<av_iface::types::GridRect<i8>> {
    let mut px = 0i32;
    let mut i: u32 = 0;
    loop {
        let c = cvtt(px.to_f32_lossy() / scale);
        if c - 3 <= x && c + 3 >= x {
            let t = cvtt(scale * y.to_f32_lossy() * 0.0625f32);
            return Some(av_iface::types::GridRect {
                x1: (i.trunc::<u8>()).cast_signed(),
                y1: (t.trunc::<u8>()).cast_signed(),
                x2: (i.trunc::<u8>()).cast_signed(),
                y2: (t.wrapping_add(1).trunc::<u8>()).cast_signed(),
            });
        }
        px += 16;
        let more = i < u32::from(sx);
        i += 1;
        if !more {
            break;
        }
    }
    let mut pz = 0i32;
    let mut j: u32 = 0;
    loop {
        let c = cvtt(pz.to_f32_lossy() / scale);
        if c - 3 <= y && c + 3 >= y {
            let t = cvtt(scale * x.to_f32_lossy() * 0.0625f32);
            return Some(av_iface::types::GridRect {
                x1: (t.trunc::<u8>()).cast_signed(),
                y1: (j.trunc::<u8>()).cast_signed(),
                x2: (t.wrapping_add(1).trunc::<u8>()).cast_signed(),
                y2: (j.trunc::<u8>()).cast_signed(),
            });
        }
        pz += 16;
        let more = j < u32::from(sz);
        j += 1;
        if !more {
            break;
        }
    }
    None
}

/// Toggles a segment in the fence list. If an equal segment is already present, the first one is removed. Otherwise the segment is appended.
pub fn toggle_fence_segment(v: &mut Vec<av_iface::types::GridRect<i8>>, r: &av_iface::types::GridRect<i8>) {
    match v.iter().position(|f| f.x1 == r.x1 && f.y1 == r.y1 && f.x2 == r.x2 && f.y2 == r.y2) {
        Some(i) => {
            v.remove(i);
        }
        None => v.push(*r),
    }
}

/// Returns the type of the first foundation object, or 0 if there is none.
pub fn lot_foundation_in(v: &[LotConfigurationObject]) -> u32 {
    v.iter().find(|o| o.kind == 3).map_or(0, |o| o.dword_20)
}

/// Adds a lot foundation object to the list. Returns false, and changes nothing, when that type is already present. The new object's unused trailing field is set to 0.
pub fn add_lot_foundation_in(v: &mut Vec<LotConfigurationObject>, t: u32, add: bool) -> bool {
    if let Some(i) = v.iter().position(|o| o.kind == 3) {
        if add && v[i].dword_20 == t {
            return false;
        }
        v.remove(i);
    }
    if add {
        v.push(LotConfigurationObject {
            kind: 3,
            flags_1: 0,
            byte_2: 0,
            flags_3: 0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            rect_10: 0.0,
            rect_14: 0.0,
            rect_18: 0.0,
            rect_1c: 0.0,
            dword_20: t,
            object_id: 0,
            ids: Vec::new(),
        });
    }
    true
}

/// The object created for placement mode `mode` (1..7) at (x * scale, y * scale). Kinds: building (0), flora (4), prop (1), network node (7, with its second field set to 2), lot texture (2), and modes 6 and 7 map to kinds 5 and 6. Modes 1, 2, 3 and 5 need picked types, so they return None without them. Footprint and bounds are applied afterwards.
pub fn new_placed_object(mode: i32, x: f32, z: f32, types: &[u32], guid: u32) -> Option<LotConfigurationObject> {
    let mut o = LotConfigurationObject {
        kind: 0,
        flags_1: 0,
        byte_2: 0,
        flags_3: 0,
        x,
        y: 0.0,
        z,
        rect_10: 0.0,
        rect_14: 0.0,
        rect_18: 1.0,
        rect_1c: 1.0,
        dword_20: 0,
        object_id: guid,
        ids: Vec::new(),
    };
    match mode {
        6 | 7 => {
            o.kind = 6 - u8::from(mode == 6);
            o.ids = types.to_vec();
        }
        1 | 2 | 3 | 5 => {
            if types.is_empty() {
                return None;
            }
            o.kind = match mode {
                1 => 0,
                2 => 4,
                3 => 1,
                _ => 2,
            };
            o.ids = types.to_vec();
        }
        4 => {
            // The first word is set to `0x20007`; the vector is resized to 3, then
            //             four stores follow
            // ({0, 0}, {0x2000000, 0} as two qwords): the fourth one is past the
            //             vector's end (dropped here).
            o.kind = 7;
            o.byte_2 = 2;
            o.ids = vec![0, 0, 0x0200_0000];
        }
        _ => return None,
    }
    if matches!(mode, 4..=7) {
        o.rect_10 = o.x + 8.0;
        o.rect_14 = o.z + 8.0;
        o.rect_18 = o.x + -8.0;
        o.rect_1c = o.z + -8.0;
    }
    Some(o)
}

/// Footprint for modes 1..3. The manager's max-footprint lookups for the families are queried with the rect {0, 0, 1, 1}. The half sizes `(f0 - f8) * 0.5` and `(f4 - fc) * 0.5` are then set around the position.
pub fn apply_footprint(o: &mut LotConfigurationObject, r: &av_iface::types::Rect2D) {
    let hx = (r.right - r.left) * 0.5f32;
    let hz = (r.bottom - r.top) * 0.5f32;
    let (x, z) = (o.x, o.z);
    o.rect_18 = x - hx;
    o.rect_1c = z - hz;
    o.rect_10 = hx + x;
    o.rect_14 = hz + z;
}

/// Appends " (" only after a non-empty name, then the type's word and a closing ")". Returns the type: 0 unknown, 1 custom, 3 algorithmic. Type 2 ("Generic") is never produced.
fn append_implementation_type(out: &mut EngineString, named: bool, kind: u8) -> i32 {
    if named {
        out.append(" (");
    }
    let r = match kind & 3 {
        2 => {
            out.append("Generic");
            2
        }
        1 => {
            out.append("Custom");
            1
        }
        3 => {
            out.append("Algorithmic");
            3
        }
        _ => {
            out.append(TEXT_UNKNOWN_IMPLEMENTATION);
            0
        }
    };
    if named {
        out.append(")");
    }
    r
}

impl WinLotConfigurationEditor {
    /// The window of the view (`view_win_bmp`, its slot 3): the window of interface
    ///     0xc12d4d13
    /// that the child lookup gave `PostInit`. `PostInit` keeps it as a `WinRef`.
    fn view_win(&self) -> WinRef {
        self.view_win_bmp.borrow().clone().expect("+0x1e8 (PostInit)")
    }

    fn me_win(&self) -> WinRef {
        self.me.upgrade().expect("self")
    }

    fn objects_vec(&self) -> Vec<LotConfigurationObject> {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let objects = lc.objects.borrow().clone();
        objects.iter().map(|o| (**o).clone()).collect()
    }

    fn set_objects_vec(&self, v: Vec<LotConfigurationObject>) {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let rcs: Vec<Rc<av_iface::types::LotConfigObject>> = v.into_iter().map(Rc::new).collect();
        *lc.objects.borrow_mut() = Rc::new(rcs);
    }

    /// Hit test for a point. Without flag 2, the selected object is checked first and reports `100 + index`. Otherwise every object whose rectangle holds the point is collected. With two or more hits and flag 2, a popup of "%d: %s" (index, type name) is shown at the point, in editor coordinates. A pick gives focus back to this editor, and cancelling gives 0. A single hit returns the first object as `100 + index`. With no object hit, `hit_test_lot_area` decides the result. The object is returned as its index.
    pub fn do_hit_test(&self, x: i32, y: i32, flags: u32) -> (u32, Option<usize>) {
        let objects = self.objects_vec();
        let selected = self.selected.get().map(|i| (&objects[i], i, self.selected_index().cast_unsigned()));
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let (sx, sz) = (lc.size_x.get(), lc.size_z.get());
        let mut picked = false;
        let mut popup = |items: &[EngineString]| {
            let me = self.me_win();
            let (mut px, mut py) = (x, y);
            self.view_win().window_to_window_coordinates(Some(&me), &mut px, &mut py);
            let r = ::av_lib::utility::do_popup_string_list_menu(Some(&me), px, py, items, None, 0);
            picked = u64::from(r.cast_unsigned()) < items.len() as u64;
            r
        };
        let res = hit_test_objects(&objects, selected, sx, sz, self.scale.get(), x, y, flags, &mut popup);
        if picked {
            let me = self.me_win();
            self.get_window_manager().expect("cGZWin +0x8").set_focus(Some(&me));
        }
        res
    }

    /// Adds a new object at the click point. A GUID is generated first, and always drawn. In modes 1..7 the object comes from `new_placed_object` at (x * scale, y * scale). Modes 1..3 are sized by the manager's footprint for the building, flora and prop families. The object is moved within lot bounds unless its kind is 4. Lot textures go to the back of the list and other objects to the front. The first object becomes selected, including after a `push_back`. The window is marked modified, its title is updated, the lot is redrawn, and the window and its parents are invalidated. The return value is not ported.
    pub fn add_new_lot_configuration_object(&self, x: i32, y: i32) {
        let guid = editor_create_guid();
        let mode = self.place_mode();
        if !(1..=7).contains(&mode) {
            return;
        }
        let scale = self.scale.get();
        let px = x.to_f32_lossy() * scale;
        let pz = y.to_f32_lossy() * scale;
        let types = self.place_types.borrow().clone();
        let Some(mut o) = new_placed_object(mode, px, pz, &types, guid) else { return };
        if matches!(mode, 1..=3) {
            let lcm = self.lcm.borrow().clone().expect("+0x238");
            let mut r = av_iface::types::Rect2D { right: 0.0, bottom: 0.0, left: 1.0, top: 1.0 };
            match mode {
                1 => lcm.get_max_footprint_for_building_families(&o.ids, &mut r),
                2 => lcm.get_max_footprint_for_flora_families(&o.ids, &mut r),
                _ => lcm.get_max_footprint_for_prop_families(&o.ids, &mut r),
            }
            apply_footprint(&mut o, &r);
        }
        let rotated = o.kind != 4;
        self.move_object_to_within_lot_bounds(&mut o, rotated);
        let mut v = self.objects_vec();
        if o.kind == 2 {
            v.push(o);
        } else {
            v.insert(0, o);
        }
        self.set_objects_vec(v);
        self.set_selected_lot_configuration_object(Some(0));
        self.modified.set(true);
        self.set_title();
        self.draw_current_lot_configuration();
        self.invalidate_self_and_parents();
    }

    /// Returns the type of the first foundation object, or 0 if there is none.
    pub fn lot_foundation_is_present(&self) -> u32 {
        lot_foundation_in(&self.objects_vec())
    }

    /// Sets the lot foundation. The existing foundation is removed first, and if the same type is requested nothing changes. When `add` is set, a zeroed foundation object with the type stored in its type field is appended. Its unused trailing field is set to 0 (see `add_lot_foundation_in`).
    pub fn add_lot_foundation(&self, t: u32, add: bool) {
        let mut v = self.objects_vec();
        if add_lot_foundation_in(&mut v, t, add) {
            self.set_objects_vec(v);
        }
    }

    /// Looks up the foundation's key from its type, then its exemplar from the resource manager, then its property holder (IID 0x25216283). The name goes into `out`. The type is 3 if property 0x68fcff37 is present, otherwise 1. Then `append_implementation_type` adds the suffix. Without a key, resource manager or exemplar, "Unknown implementation type" is appended and 0 is returned. `this` is unused, and callers pass null.
    pub fn get_foundation_name_and_implementation_type(
        t: u32,
        out: &mut EngineString,
        bds: &dyn BuildingDevelopmentSimulatorInterface,
    ) -> i32 {
        let mut key = av_iface::PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if bds.get_foundation_key_from_type(t, &mut key)
            && let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots()
            && let Some(ex) = rm
                .get_resource(&key, av_iface::IID_ISC_RES_EXEMPLAR)
                .and_then(|b| b.role::<dyn av_iface::ResExemplarInterface>())
        {
            let (named, kind) = match ex.as_isc_property_holder() {
                None => (false, 0u8),
                Some(h) => {
                    let algorithmic = h.has_property(PROPERTY_ALGORITHMIC_FOUNDATION);
                    crate::view_input_control_query::get_property_string(&*h, PROPERTY_EXEMPLAR_NAME, out);
                    (out.strlen() != 0, if algorithmic { 3 } else { 1 })
                }
            };
            return append_implementation_type(out, named, kind);
        }
        out.append(TEXT_UNKNOWN_IMPLEMENTATION);
        0
    }

    /// Opens the foundation picker over the 3D view window. The grid is a two-column list with the selection cleared, with one row per foundation type showing its hex ID and its name and implementation type. The current type is selected. The dialog runs modally, then the window gets focus. On OK, the selected row's hex value (0 with no selection) becomes the object's type, or with no object `add_lot_foundation` is called with add set. The window is marked modified, its title updated, and the lot redrawn. The result is the raw value `v & ~0xff | 1`. Otherwise, or without a grid, the result is 0. The window is then shut down and released.
    pub fn do_set_foundation_ui(&self, t: u32, obj: Option<usize>) -> u32 {
        let Some(w) = crate::app_statics::create_window_from_script_key(
            &FOUNDATION_PICKER_KEY,
            &view3d_win(),
            FOUNDATION_PICKER_ID,
        ) else {
            return 0;
        };
        let res = match w.get_child_as(FOUNDATION_PICKER_GRID, IID_IGZWINGRID) {
            None => 0,
            Some(g) => {
                let grid = query_grid(&*g).expect("GetChildAs gave the cIGZWinGrid");
                grid.act_like_a_listbox(2, 1, false);
                grid.clear_selection();
                let bds = ctx().building_development_sim();
                let mut types: Vec<u32> = Vec::new();
                bds.get_all_foundation_types(&mut types);
                for (row, &ft) in types.iter().enumerate() {
                    let row = row.trunc::<i32>();
                    let id = format!("0x{ft:08x}");
                    let mut name = EngineString::new();
                    Self::get_foundation_name_and_implementation_type(ft, &mut name, &*bds);
                    grid.set_cell_text_value(0, row, Some(id.as_bytes()), id.len().trunc::<u32>(), 1, false);
                    grid.set_cell_text_value(
                        1,
                        row,
                        Some(name.as_str().as_bytes()),
                        name.strlen().trunc::<u32>(),
                        1,
                        false,
                    );
                    if ft == t {
                        grid.set_selection(0, row);
                    }
                }
                let saver = ctx().win_location_saver();
                saver.restore_window_location(Some(&w), true);
                let wm = self.get_window_manager().expect("cGZWin +0x8");
                let r = wm.do_modal_win(&w);
                saver.save_window_location(Some(&w));
                let me = self.me_win();
                wm.set_focus(Some(&me));
                if r == MODAL_OK {
                    let v = if grid.get_selection_count() == 0 {
                        0
                    } else {
                        let row = grid.get_selection().map_or(0, |c| c.row);
                        let text = grid.get_cell_text_value(0, row).unwrap_or_default();
                        av_win::controls::grid::script::ato_uint32_hex_a(text.as_bytes())
                    };
                    match obj {
                        None => self.add_lot_foundation(v, true),
                        Some(i) => {
                            let mut o = self.object_at(i);
                            o.dword_20 = v;
                            self.store_object(i, o);
                        }
                    }
                    self.modified.set(true);
                    self.set_title();
                    self.draw_current_lot_configuration();
                    self.invalidate_self_and_parents();
                    (v & 0xffff_ff00) | 1
                } else {
                    0
                }
            }
        };
        w.shutdown();
        res
    }

    /// Toggles a segment in the fence list. If an equal segment is present, the first one is removed, otherwise the segment is appended. The lot is then redrawn and the window and its parents are invalidated.
    pub fn toggle_fence_rect(&self, r: &av_iface::types::GridRect<i8>) {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let mut v: Vec<_> = (**lc.fence_positions.borrow()).clone();
        toggle_fence_segment(&mut v, r);
        *lc.fence_positions.borrow_mut() = Rc::new(v);
        self.draw_current_lot_configuration();
        self.invalidate_self_and_parents();
    }

    /// Toggles the fence segment found by `fence_segment_at` for the click. The window is then marked modified and its title updated. Nothing happens when the click is off the lines.
    pub fn toggle_fence(&self, x: i32, y: i32) {
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let (sx, sz) = (lc.size_x.get(), lc.size_z.get());
        if let Some(r) = fence_segment_at(sx, sz, self.scale.get(), x, y) {
            self.toggle_fence_rect(&r);
            self.modified.set(true);
            self.set_title();
        }
    }

    /// Handles a left mouse press according to the hit test result. The cases fall through from 1 to 3 to 0. Result 1 places an object in a placement mode. Result 3 toggles a fence in mode 8. Result 0 clears the selection, and so do 1 and 3 outside a mode. Result 2, and 1 and 3 in a mode other than 8 when it returns, opens the foundation picker outside a mode. Outside a mode, an object is selected and, unless flag 2 is set, a drag starts for kinds 0, 1, 2, 4 and 7 (mask 151). The drag flag is set, the mouse is captured, and the grab offset is recorded. Inside a mode the press places an object. Always returns true.
    pub fn do_edit_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        let (r, hit) = self.do_hit_test(x, y, flags);
        let mode = self.place_mode();
        if r <= 3 {
            let clear = match r {
                1 | 3 if mode != 0 => {
                    if r == 1 {
                        self.add_new_lot_configuration_object(x, y);
                    } else if mode == 8 {
                        self.toggle_fence(x, y);
                    }
                    return true;
                }
                1 | 3 | 0 => true,
                _ => false,
            };
            if clear {
                if self.selected.get().is_none() {
                    return true;
                }
                self.set_selected_lot_configuration_object(None);
                self.draw_current_lot_configuration();
                self.invalidate_self_and_parents();
                return true;
            }
            if mode != 0 {
                return true;
            }
            let t = self.lot_foundation_is_present();
            self.do_set_foundation_ui(t, None);
            self.set_selected_lot_configuration_object(None);
            return true;
        }
        if (r.cast_signed()) < 100 {
            return true;
        }
        if mode != 0 {
            self.add_new_lot_configuration_object(x, y);
            return true;
        }
        self.set_selected_lot_configuration_object(hit);
        let i = hit.expect("DoHitTest gave the object");
        let o = self.object_at(i);
        if flags.trunc::<u8>() & 2 == 0 && o.kind <= 7 && (151u32 >> o.kind) & 1 != 0 {
            self.dragging.set(true);
            if !av_win::controls::value_support::am_capturing(self) {
                av_win::controls::value_support::set_capture(self);
            }
            let scale = self.scale.get();
            let dx = x.to_f32_lossy() * scale;
            let dz = scale * y.to_f32_lossy();
            self.drag_offset_x.set(dx - o.x);
            self.drag_offset_z.set(dz - o.z);
        }
        self.draw_current_lot_configuration();
        self.invalidate_self_and_parents();
        true
    }

    /// Handles a left mouse press. The point is converted to the view window's coordinates. If it lies inside the view, `do_edit_mouse_down_l` handles it. Otherwise it is converted back to this window's coordinates and passed to the base class handler. Always returns true.
    pub fn on_mouse_down_l_impl(&self, x: i32, y: i32, flags: u32) -> bool {
        let (mut px, mut py) = (x, y);
        let view = self.view_win();
        self.window_to_window_coordinates(Some(&view), &mut px, &mut py);
        if (px | py) >= 0 && px < view.get_w() && py < view.get_h() {
            self.do_edit_mouse_down_l(px, py, flags);
            return true;
        }
        let me = self.me_win();
        self.view_win().window_to_window_coordinates(Some(&me), &mut px, &mut py);
        wgen::base::on_mouse_down_l(self, px, py, flags);
        true
    }

    /// The popup both menus open (the foundation and fence menus): the point from the view's to
    /// this window's coordinates, the string list menu popup with (this, x, y, items, null, 0),
    /// then sets focus to this window.
    fn edit_popup(&self, x: i32, y: i32, items: &[&str]) -> i32 {
        let items: Vec<EngineString> = items.iter().map(|s| EngineString::from_str(s)).collect();
        let me = self.me_win();
        let (mut px, mut py) = (x, y);
        self.view_win().window_to_window_coordinates(Some(&me), &mut px, &mut py);
        let r = ::av_lib::utility::do_popup_string_list_menu(Some(&me), px, py, &items, None, 0);
        self.get_window_manager().expect("cGZWin +0x8").set_focus(Some(&me));
        r
    }

    /// Shows the lot foundation popup. "Set Lot Foundation..." opens the picker for the current foundation. "Delete Lot Foundation" appears only when a foundation exists. It asks for confirmation, and on Yes it removes the foundation with `add_lot_foundation(0, false)`. The window is marked modified, its title updated, the lot redrawn, and the window invalidated. "Help... (F1)" shows help topic 0.
    pub fn do_lot_foundation_menu(&self, x: i32, y: i32) {
        match self.edit_popup(x, y, &FOUNDATION_MENU) {
            0 => {
                let t = self.lot_foundation_is_present();
                self.do_set_foundation_ui(t, None);
            }
            1 => {
                if self.lot_foundation_is_present() != 0
                    && self.message_box_a(TEXT_REMOVE_FOUNDATION, 3) == MSGBOX_RESULT_4C
                {
                    self.add_lot_foundation(0, false);
                    self.modified.set(true);
                    self.set_title();
                    self.draw_current_lot_configuration();
                    self.invalidate_self_and_parents();
                }
            }
            3 => {
                self.do_show_help_ui(0);
            }
            _ => {}
        }
    }

    /// Shows the fence popup. "Set Fence Type..." only shows a message that it is not implemented yet. "Help... (F1)" shows help topic 0.
    pub fn do_fence_menu(&self, x: i32, y: i32) {
        match self.edit_popup(x, y, &FENCE_MENU) {
            0 => {
                self.message_box_a(TEXT_FENCE_MENU_NOT_DONE, 0);
            }
            2 => {
                self.do_show_help_ui(0);
            }
            _ => {}
        }
    }

    /// Opens the network node path dialog over the 3D view window. Its text box shows the object's fourth ID as 8-digit hex, or 0 when it has fewer than four IDs. The caption is "Set path ID for connection". The dialog runs modally, then the window gets focus. On OK, the text is parsed as hex and becomes the fourth ID, growing the list to four first. The window is then shut down and released.
    pub fn do_set_network_node_path_ui(&self, obj: usize) {
        let Some(w) = crate::app_statics::create_window_from_script_key(&NODE_PATH_KEY, &view3d_win(), NODE_PATH_ID)
        else {
            return;
        };
        if let Some(c) = w.get_child_as(NODE_PATH_EDIT, av_win::controls::text_edit::IID_IGZWINTEXTEDIT) {
            let te = av_win::controls::text_edit::as_text_edit(&*c).expect("GetChildAs gave the cIGZWinTextEdit");
            let o = self.object_at(obj);
            let v = if o.ids.len() >= 4 { o.ids[3] } else { 0 };
            av_win::controls::text_edit::WinTextEditInterface::set_text_string(te, &format!("{v:08x}"), false);
        }
        w.set_caption(NODE_PATH_CAPTION);
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&w), true);
        let wm = self.get_window_manager().expect("cGZWin +0x8");
        let r = wm.do_modal_win(&w);
        saver.save_window_location(Some(&w));
        let me = self.me_win();
        wm.set_focus(Some(&me));
        if r == MODAL_OK
            && let Some(c) = w.get_child_as(NODE_PATH_EDIT, av_win::controls::text_edit::IID_IGZWINTEXTEDIT)
        {
            let te = av_win::controls::text_edit::as_text_edit(&*c).expect("GetChildAs gave the cIGZWinTextEdit");
            let text = av_win::controls::text_edit::WinTextEditInterface::get_text_string(te);
            let mut o = self.object_at(obj);
            if o.ids.len() <= 3 {
                o.ids.resize(4, 0);
            }
            o.ids[3] = av_win::controls::grid::script::ato_uint32_hex_a(text.as_bytes());
            self.store_object(obj, o);
        }
        w.shutdown();
    }
}

#[cfg(test)]
mod tests_hit_test;

// ---- R-O0-16f: DoLotConfigurationObjectMenu ----

/// The detail items of the prop, lot texture and flora menus: "Enable in Low/Medium/High City
/// Detail", the one equal to `f1 & 0x30` (0, 0x10, 0x20) marked " <-- Current" (none with 0x30).
fn detail_menu_items(f1: u8) -> [String; 3] {
    let d = f1 & 0x30;
    let item = |name: &str, v: u8| {
        if d == v {
            format!("Enable in {name} City Detail <-- Current")
        } else {
            format!("Enable in {name} City Detail")
        }
    };
    [item("Low", 0), item("Medium", 0x10), item("High", 0x20)]
}

/// Detail choices for these menus, with Low, Medium and High as 0, 1 and 2. Low keeps only bit 0 (`f1 & 1`). Medium keeps bit 0 and sets bit 4 (`f1 & 1 | 0x10`). High keeps bit 0 and sets bit 5 (`f1 & 1 | 0x20`). The same applies to props, lot textures and flora.
fn apply_detail_pick(f1: u8, level: u8) -> u8 {
    match level {
        0 => f1 & 1,
        1 => f1 & 1 | 0x10,
        _ => f1 & 1 | 0x20,
    }
}

/// The message the rotation item of the building, prop and lot texture menus shows (`MessageBoxA`,
/// style 0).
const TEXT_ROTATION_HELP: &str = "To set the rotation, use the \"page up\" and \"page down\" keys.";
/// The message of the prop menu's elevation item (`MessageBoxA`, style 0).
const TEXT_ELEVATION_HELP: &str = "To set the elevation, hold the spacebar while using the up and down arrow keys.";

/// The items the object's popup menu offers, chosen by its kind; None for kind 6 and kinds past 7 (no menu).
/// `type_name` gives the English network name, used in the network node's "Change Network Type [%s]..." item.
/// The network items read ids[0..3] without a bounds check (ids[3] only when there are 4); indices past the vector's end read as 0.
pub fn object_menu_items(o: &LotConfigurationObject, type_name: &dyn Fn(u32) -> String) -> Option<Vec<String>> {
    let id = |k: usize| o.ids.get(k).copied().unwrap_or(0);
    let s = |v: &[&str]| v.iter().map(std::string::ToString::to_string).collect::<Vec<String>>();
    let items = match o.kind {
        0 => s(&[
            "Set Building Family(s)...",
            "Set Building Foundation...",
            "Delete Building Foundation",
            "Set Building Rotation... (PageUp/PageDn)",
            "Duplicate Building (Control-D)",
            "Delete Building (Del)",
            "---",
            "Help... (F1)",
        ]),
        5 => {
            let on = !o.ids.is_empty() && o.ids[0] != 0;
            s(&["---", if on { "Docking constraint on" } else { "Docking constraint off" }])
        }
        1 => {
            let mut v = s(&[
                "Set Prop Family(s)...",
                "Set Prop Rotation... (PageUp/PageDn)",
                "Set Prop Elevation... (<spacebar-arrow>)",
            ]);
            v.push(if o.flags_1 & 1 == 0 { "Set Prop to Optional" } else { "Set Prop to Mandatory" }.to_string());
            v.extend(s(&["Duplicate Prop (Control-D)", "Delete Prop (Del)", "---"]));
            v.extend(detail_menu_items(o.flags_1));
            v.extend(s(&["---", "Help... (F1)"]));
            v
        }
        7 => {
            let mut v = s(&["Delete Network Node (Del)"]);
            v.push(format!("Change Network Type [{}]...", type_name(id(0))));
            v.push(format!("Change Minimal Edges [{:08x}]...", id(1)));
            v.push(format!("Change Maximal Edges [{:08x}]...", id(2)));
            v.push(format!("Set path [{:08x}]...", if o.ids.len() >= 4 { o.ids[3] } else { 0 }));
            v.extend(s(&["---", "Help... (F1)"]));
            v
        }
        2 => {
            let mut v = s(&[
                "Set Lot Texture(s)...",
                "Set Lot Texture Rotation... (PageUp/PageDn)",
                "Set Lot Texture Mirroring (M)",
                "Duplicate Lot Texture (Control-D)",
                "Delete Lot Texture (Del)",
                "---",
            ]);
            v.extend(detail_menu_items(o.flags_1));
            v.extend(s(&["---", "Help... (F1)"]));
            v
        }
        3 => s(&["---", "Help... (F1)"]),
        4 => {
            let mut v = s(&["Set Flora Family(s)...", "Duplicate Flora (Control-D)", "Delete Flora (Del)", "---"]);
            v.extend(detail_menu_items(o.flags_1));
            v.extend(s(&["---", "Help... (F1)"]));
            v
        }
        _ => return None,
    };
    Some(items)
}

/// The network node's "Set network type" submenu: `Set network type to "%s"` for the types 0..12
/// (`GetEnglishNetworkName`), "---", "Uncertain, try again later".
pub fn network_type_menu_items(type_name: &dyn Fn(u32) -> String) -> Vec<String> {
    let mut v: Vec<String> = (0..=12u32).map(|t| format!("Set network type to \"{}\"", type_name(t))).collect();
    v.push("---".to_string());
    v.push("Uncertain, try again later".to_string());
    v
}

/// The 20 (value, name) entries of the edge configurations submenu, in order.
fn precooked_edge_configurations() -> &'static [(u32, &'static str); 20] {
    static TABLE: [(u32, &str); 20] = [
        (0x0000_0000, "parking lot"),
        (0x0000_0200, "south"),
        (0x0200_0000, "north"),
        (0x0000_0002, "east"),
        (0x0002_0000, "west"),
        (0x0002_0200, "south-west 90"),
        (0x0202_0000, "north-west 90"),
        (0x0200_0002, "north-east 90"),
        (0x0000_0202, "south-east 90"),
        (0x0200_0200, "north-south (vertical)"),
        (0x0002_0002, "east-west (horizontal)"),
        (0x0002_0202, "SEW tee"),
        (0x0200_0202, "NSE tee"),
        (0x0202_0002, "NEW tee"),
        (0x0202_0200, "NSW tee"),
        (0x0202_0202, "4-way intersection"),
        (0x0204_0200, "NS west side (ave/hwy)"),
        (0x0200_0204, "NS east side (ave/hwy)"),
        (0x0402_0002, "EW north side (ave/hwy)"),
        (0x0002_0402, "EW south side (ave/hwy)"),
    ];
    &TABLE
}

/// The network node's edges submenu: "%08lx: %s" of each precooked configuration, "---", "Oops".
pub fn edge_menu_items(table: &[(u32, &str)]) -> Vec<String> {
    let mut v: Vec<String> = table.iter().map(|(e, name)| format!("{e:08x}: {name}")).collect();
    v.push("---".to_string());
    v.push("Oops".to_string());
    v
}

/// What `run_object_menu` reaches outside the object it edits: popups, pickers, the lot configuration footprints and the editor's own operations.
/// The editor implements this trait itself; tests implement it with logging stubs.
/// The object is given by its index in the editor's object list.
pub trait ObjectMenuHost {
    fn object_at(&self, obj: usize) -> LotConfigurationObject;
    fn store_object(&self, obj: usize, o: LotConfigurationObject);
    /// The edit tail: `modified` = 1, `SetTitle`, `DrawCurrentLotConfiguration`,
    ///     `InvalidateSelfAndParents`.
    fn object_edited(&self);
    /// The object menu at the click (`edit_popup`).
    fn menu_popup(&self, x: i32, y: i32, items: &[String]) -> i32;
    /// The network submenus at the cursor (`cursor_popup`).
    fn cursor_popup(&self, items: &[String]) -> i32;
    /// The network manager's English network name lookup; the original does not test
    /// the manager.
    fn network_type_name(&self, t: u32) -> String;
    /// `DoSelectBuildingFamiliesUI`, `DoSelectFloraFamiliesUI`, `DoSelectPropFamiliesUI`(.., true,
    /// true) and `DoSelectLotBaseTexturesUI`.
    fn select(&self, what: ObjectPick, out: &mut Vec<u32>, cur: &[u32]) -> bool;
    /// The max footprint lookups for building, flora and prop families on the manager
    ///     (`lcm`).
    fn max_footprint(&self, what: ObjectPick, ids: &[u32], r: &mut av_iface::types::Rect2D);
    fn set_foundation_ui(&self, t: u32, obj: usize);
    fn message_box(&self, text: &str, style: u32);
    fn show_help(&self, page: i32);
    fn duplicate(&self, obj: usize);
    fn mirror(&self, obj: usize);
    fn delete(&self, obj: usize, ask: bool);
    fn network_node_path_ui(&self, obj: usize);
}

/// The pickers of the object menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectPick {
    Buildings,
    Flora,
    Props,
    LotTextures,
}

/// The family pick's tail shared by buildings, props and flora: ids = the pick, the rect
/// {0, 0, 1, 1} given to the manager's `GetMaxFootprintFor`*Families, the half sizes around the
/// position (`apply_footprint`), then the edit tail.
fn apply_family_pick(h: &dyn ObjectMenuHost, obj: usize, picked: Vec<u32>, what: ObjectPick) {
    let mut o = h.object_at(obj);
    o.ids = picked;
    let mut r = av_iface::types::Rect2D { right: 0.0, bottom: 0.0, left: 1.0, top: 1.0 };
    h.max_footprint(what, &o.ids, &mut r);
    apply_footprint(&mut o, &r);
    h.store_object(obj, o);
    h.object_edited();
}

fn set_detail(h: &dyn ObjectMenuHost, obj: usize, level: u8) {
    let mut o = h.object_at(obj);
    o.flags_1 = apply_detail_pick(o.flags_1, level);
    h.store_object(obj, o);
}

/// The object's menu (`object_menu_items`, shown like `edit_popup`) and the chosen action, by kind:
/// - building (0): family picker on the ids, then footprint refresh; foundation (sets the foundation UI on the object); delete foundation (clears the foundation when set, then the edit tail); rotation help, duplicate, delete (asking), help;
/// - docking (5): item 1 toggles ids[0] (an empty vector gets a 0 first);
/// - prop (1): family picker (both flags set), footprint refresh, rotation and elevation help, optional (toggles the flag), duplicate, delete, the detail picks, help;
/// - network node (7): delete; the type submenu (ids[0] = pick when <= 12); the edge submenus (minimal: ids[1], maximal: ids[2] = the precooked configuration picked, when <= 19); path (node path picker); help. The submenus pop up at the cursor;
/// - lot texture (2): texture picker, then the rect position shifted by +-8, rotation help, mirror, duplicate, delete, the detail picks, help;
/// - foundation (3): help; flora (4): family picker, footprint refresh, duplicate, delete, the detail picks, help. Kind 6 and kinds past 7: nothing.
///   The detail picks, the optional toggle and the docking and network edits change the object only: no changed flag, title update or redraw.
///   Unused integer arguments of the duplicate, mirror and help calls are passed as 0.
pub fn run_object_menu(h: &dyn ObjectMenuHost, x: i32, y: i32, obj: usize) {
    let o = h.object_at(obj);
    let type_name = |t: u32| h.network_type_name(t);
    let Some(items) = object_menu_items(&o, &type_name) else { return };
    let r = h.menu_popup(x, y, &items);
    match (o.kind, r) {
        (0, 0) => {
            let mut picked = Vec::new();
            if h.select(ObjectPick::Buildings, &mut picked, &o.ids) {
                apply_family_pick(h, obj, picked, ObjectPick::Buildings);
            }
        }
        (0, 1) => h.set_foundation_ui(o.dword_20, obj),
        (0, 2) => {
            if o.dword_20 != 0 {
                let mut o = o;
                o.dword_20 = 0;
                h.store_object(obj, o);
                h.object_edited();
            }
        }
        (1 | 2, 1) | (0, 3) => h.message_box(TEXT_ROTATION_HELP, 0),
        (0 | 1, 4) | (2, 3) | (4, 1) => h.duplicate(obj),
        (0 | 1, 5) | (2, 4) | (4, 2) | (7, 0) => h.delete(obj, true),
        (0, 7) | (1, 11) | (2, 10) | (3, 1) | (4, 8) | (7, 6) => h.show_help(0),
        (5, 1) => {
            let mut o = o;
            if o.ids.is_empty() {
                o.ids.push(0);
            }
            o.ids[0] = u32::from(o.ids[0] == 0);
            h.store_object(obj, o);
        }
        (1, 0) => {
            let mut picked = Vec::new();
            if h.select(ObjectPick::Props, &mut picked, &o.ids) {
                apply_family_pick(h, obj, picked, ObjectPick::Props);
            }
        }
        (1, 2) => h.message_box(TEXT_ELEVATION_HELP, 0),
        (1, 3) => {
            let mut o = o;
            o.flags_1 ^= 1;
            h.store_object(obj, o);
        }
        (1, 7..=9) => set_detail(h, obj, (r - 7).trunc::<u8>()),
        (2, 6..=8) => set_detail(h, obj, (r - 6).trunc::<u8>()),
        (4, 4..=6) => set_detail(h, obj, (r - 4).trunc::<u8>()),
        (7, 1) => {
            let pick = h.cursor_popup(&network_type_menu_items(&type_name));
            if pick.cast_unsigned() <= 12 {
                let mut o = h.object_at(obj);
                o.ids[0] = pick.cast_unsigned();
                h.store_object(obj, o);
            }
        }
        (7, 2 | 3) => {
            let table = precooked_edge_configurations();
            let pick = h.cursor_popup(&edge_menu_items(table));
            if pick.cast_unsigned() <= 19 {
                let mut o = h.object_at(obj);
                o.ids[r.wrap::<usize>() - 1] = table[pick.wrap::<usize>()].0;
                h.store_object(obj, o);
            }
        }
        (7, 4) => h.network_node_path_ui(obj),
        (2, 0) => {
            let mut picked = Vec::new();
            if h.select(ObjectPick::LotTextures, &mut picked, &o.ids) {
                let mut o = h.object_at(obj);
                o.ids = picked;
                o.rect_10 = o.x + 8.0f32;
                o.rect_14 = o.z + 8.0f32;
                o.rect_18 = o.x + -8.0f32;
                o.rect_1c = o.z + -8.0f32;
                h.store_object(obj, o);
                h.object_edited();
            }
        }
        (2, 2) => h.mirror(obj),
        (4, 0) => {
            let mut picked = Vec::new();
            if h.select(ObjectPick::Flora, &mut picked, &o.ids) {
                apply_family_pick(h, obj, picked, ObjectPick::Flora);
            }
        }
        _ => {}
    }
}

impl ObjectMenuHost for WinLotConfigurationEditor {
    fn object_at(&self, obj: usize) -> LotConfigurationObject {
        WinLotConfigurationEditor::object_at(self, obj)
    }
    fn store_object(&self, obj: usize, o: LotConfigurationObject) {
        WinLotConfigurationEditor::store_object(self, obj, o);
    }
    fn object_edited(&self) {
        WinLotConfigurationEditor::object_edited(self);
    }
    fn menu_popup(&self, x: i32, y: i32, items: &[String]) -> i32 {
        let refs: Vec<&str> = items.iter().map(std::string::String::as_str).collect();
        self.edit_popup(x, y, &refs)
    }
    /// At the cursor (the window manager, then the cursor position relative to this window), the
    /// string list menu popup with (this, x, y, items, null, 0), then sets focus to this window on
    /// the window manager.
    fn cursor_popup(&self, items: &[String]) -> i32 {
        let items: Vec<EngineString> = items.iter().map(|s| EngineString::from_str(s)).collect();
        let me = self.me_win();
        let wm = self.get_window_manager().expect("cGZWin +0x8");
        let (px, py) = wm.get_cursor_relative_position(&me);
        let r = ::av_lib::utility::do_popup_string_list_menu(Some(&me), px, py, &items, None, 0);
        wm.set_focus(Some(&me));
        r
    }
    fn network_type_name(&self, t: u32) -> String {
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() (the original does not test)");
        nm.get_english_network_name(av_iface::NetworkManager_eNetworkType(t)).to_string()
    }
    fn select(&self, what: ObjectPick, out: &mut Vec<u32>, cur: &[u32]) -> bool {
        match what {
            ObjectPick::Buildings => self.do_select_building_families_ui(out, Some(cur)),
            ObjectPick::Flora => self.do_select_flora_families_ui(out, Some(cur)),
            ObjectPick::Props => self.do_select_prop_families_ui(out, Some(cur), true, true),
            ObjectPick::LotTextures => self.do_select_lot_base_textures_ui(out, Some(cur)),
        }
    }
    fn max_footprint(&self, what: ObjectPick, ids: &[u32], r: &mut av_iface::types::Rect2D) {
        let lcm = self.lcm.borrow().clone().expect("+0x238");
        match what {
            ObjectPick::Buildings => lcm.get_max_footprint_for_building_families(ids, r),
            ObjectPick::Flora => lcm.get_max_footprint_for_flora_families(ids, r),
            _ => lcm.get_max_footprint_for_prop_families(ids, r),
        }
    }
    fn set_foundation_ui(&self, t: u32, obj: usize) {
        self.do_set_foundation_ui(t, Some(obj));
    }
    fn message_box(&self, text: &str, style: u32) {
        self.message_box_a(text, style);
    }
    fn show_help(&self, page: i32) {
        self.do_show_help_ui(page);
    }
    fn duplicate(&self, obj: usize) {
        self.duplicate_object(obj, 0, 0);
    }
    fn mirror(&self, obj: usize) {
        self.mirror_object(obj, 0, 0);
    }
    fn delete(&self, obj: usize, ask: bool) {
        self.delete_lot_configuration_object(obj, ask);
    }
    fn network_node_path_ui(&self, obj: usize) {
        self.do_set_network_node_path_ui(obj);
    }
}

impl WinLotConfigurationEditor {
    /// Shows the object menu for this editor (see `run_object_menu`).
    pub fn do_lot_configuration_object_menu(&self, x: i32, y: i32, obj: usize) {
        run_object_menu(self, x, y, obj);
    }
}

#[cfg(test)]
mod tests_menus;

// ===========================================================================
// R-O0-16g: the right click and drag handlers, MoveObject(float, float) and the lot's
// name/size/slope/retaining wall dialogs.
// ===========================================================================

/// The five items of the outside-area menu, in order: Save, Save As..., and Help... (F1), with a "---" separator.
const OUTSIDE_AREA_MENU: [&str; 5] =
    ["Save (Control-S)", "Save As... (Control-Shift-S)", "Save a Copy As... (Control-Alt-S)", "---", "Help... (F1)"];
/// The slope dialog is built on the node path dialog's layout, with its own resource keys for the window and text edit.
const VIEW_SLOPE_CAPTION: &str = "Set Slope of Displayed Lot";
/// One of the two slope error messages.
const TEXT_SLOPE_OUT_OF_RANGE: &str = "Slope is outside min/max values for this lot";
const TEXT_SLOPE_LIMITED: &str = "Slope limited to 80 degrees";
/// Name used when a lot's name is left empty.
const TEXT_UNNAMED: &str = "<unnamed>";
/// The lot size dialog's key; its window and x/z size combos use their own keys.
const LOT_SIZE_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xe926_3de5 };
const LOT_SIZE_ID: u32 = 0x8926_eebe;
const LOT_SIZE_COMBO_X: u32 = 0x0926_ecd9;
const LOT_SIZE_COMBO_Z: u32 = 0xe926_ed2e;
/// Default name for a retaining wall whose name is unknown.
const TEXT_UNKNOWN: &str = "unknown";

/// Outcome of validating a typed slope value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlopeVerdict {
    /// Outside [min, max] of the lot: "Slope is outside min/max values for this lot".
    OutOfRange,
    /// Inside but 81 or more: "Slope limited to 80 degrees".
    Limited,
    /// Accepted: `view_slope` = v, `Prepare3DView`, `Refresh3DView`.
    Accepted,
}

/// Checks the typed slope: the value, converted to float, must not exceed the lot's maximum or fall below its minimum (a NaN bound lets it through), and the integer must be below 81.
pub fn slope_verdict(v: u32, max: f32, min: f32) -> SlopeVerdict {
    let f = v.to_f32_lossy();
    if !(f > max) && !(min > f) {
        if v >= 81 { SlopeVerdict::Limited } else { SlopeVerdict::Accepted }
    } else {
        SlopeVerdict::OutOfRange
    }
}

/// Moves the object to (x, z) by adding the difference to its position and to its rect's x and z bounds.
pub fn translate_object_to(o: &mut LotConfigurationObject, x: f32, z: f32) {
    let dx = x - o.x;
    let old_z = o.z;
    let max_x = o.rect_10;
    let max_z = o.rect_14;
    let min_x = o.rect_18;
    let dz = z - old_z;
    o.x += dx;
    o.rect_1c += dz;
    let new_max_x = dx + max_x;
    let new_max_z = dz + max_z;
    let new_min_x = dx + min_x;
    o.z = dz + old_z;
    o.rect_10 = new_max_x;
    o.rect_14 = new_max_z;
    o.rect_18 = new_min_x;
}

/// Target point for a drag: the mouse point in world units, minus the object's position and the grab offset, plus the position again.
pub fn drag_target(o: &LotConfigurationObject, x: i32, y: i32, scale: f32, off_x: f32, off_z: f32) -> (f32, f32) {
    let world_x = x.to_f32_lossy() * scale;
    let world_z = y.to_f32_lossy() * scale;
    let obj_x = o.x;
    let obj_z = o.z;
    let target_x = (world_x - obj_x) - off_x;
    let target_z = (world_z - obj_z) - off_z;
    (target_x + obj_x, target_z + obj_z)
}

/// Status text for the mouse position: the selected object's id (0 without one), the pixel coordinates, and the world coordinates scaled by the view scale.
pub fn mouse_status_text(id: u32, x: i32, y: i32, scale: f32) -> String {
    let wx = x.to_f32_lossy() * scale;
    let wz = y.to_f32_lossy() * scale;
    format!("{id:08x}: Pixel: ({x},{y}) World: ({:.1},{:.1})", f64::from(wx), f64::from(wz))
}

impl WinLotConfigurationEditor {
    /// The point in the view window's coordinates and whether it is inside it (the test of the
    /// mouse down, mouse up and mouse move handlers: `(x | y) >= 0`, x < `GetW`, y < `GetH`).
    fn to_view(&self, view: &WinRef, x: i32, y: i32) -> (i32, i32, bool) {
        let (mut px, mut py) = (x, y);
        self.window_to_window_coordinates(Some(view), &mut px, &mut py);
        let inside = (px | py) >= 0 && px < view.get_w() && py < view.get_h();
        (px, py, inside)
    }

    /// Back from the view's coordinates to this window's (the view's `view_win_bmp` with
    ///     this).
    // The name follows the original's method; it converts coordinates and is not a constructor.
    #[allow(clippy::wrong_self_convention)]
    fn from_view(&self, x: i32, y: i32) -> (i32, i32) {
        let (mut px, mut py) = (x, y);
        let me = self.me_win();
        self.view_win().window_to_window_coordinates(Some(&me), &mut px, &mut py);
        (px, py)
    }

    /// Right mouse down in the editor view: does nothing while placing; otherwise, by what is under the cursor: 0 or 1 opens the edit-area menu, 2 the lot foundation menu, 3 the fence menu, 100 and up the object menu for that object.
    /// Always returns true.
    pub fn do_edit_mouse_down_r(&self, x: i32, y: i32, flags: u32) -> bool {
        if self.place_mode() != 0 {
            return true;
        }
        let (r, hit) = self.do_hit_test(x, y, flags);
        match r {
            0 | 1 => self.do_edit_area_menu(x, y),
            2 => self.do_lot_foundation_menu(x, y),
            3 => self.do_fence_menu(x, y),
            _ if (r.cast_signed()) >= 100 => {
                self.do_lot_configuration_object_menu(x, y, hit.expect("DoHitTest gave the object"));
            }
            _ => {}
        }
        true
    }

    /// Converts the point from the view's to this window's coordinates; the mouse-down handler already did this once.
    /// Opens the outside-area menu at the point and focuses this window. 0 saves; 1 runs Save As with its first flag false; 2 runs Save As with it true; 4 shows help.
    pub fn do_outside_area_menu(&self, x: i32, y: i32) {
        match self.edit_popup(x, y, &OUTSIDE_AREA_MENU) {
            0 => {
                self.save(true, true);
            }
            2 => {
                self.save_as(true, true, true);
            }
            1 => {
                self.save_as(false, true, true);
            }
            4 => {
                self.do_show_help_ui(0);
            }
            _ => {}
        }
    }

    /// Right mouse down: inside the view, passes the point (in view coordinates) to `do_edit_mouse_down_r`; otherwise converts to this window's coordinates and opens the outside-area menu.
    /// Always true.
    pub fn on_mouse_down_r_impl(&self, x: i32, y: i32, flags: u32) -> bool {
        let view = self.view_win();
        let (px, py, inside) = self.to_view(&view, x, y);
        if inside {
            self.do_edit_mouse_down_r(px, py, flags);
            return true;
        }
        let (px, py) = self.from_view(px, py);
        self.do_outside_area_menu(px, py);
        true
    }

    /// Left mouse up: during a size drag on the base window, the base window's handler gets the event.
    /// Inside the view, ends an object drag (clears the drag flag and releases the capture); otherwise converts to this window's coordinates and passes the event to the base handler.
    /// Returns the base handler's result during a size drag, otherwise true.
    pub fn on_mouse_up_l_impl(&self, x: i32, y: i32, flags: u32) -> bool {
        let view = self.view_win();
        if self.r#gen.drag_mode() != 0 {
            return wgen::base::on_mouse_up_l(self, x, y, flags);
        }
        let (px, py, inside) = self.to_view(&view, x, y);
        if inside {
            if self.dragging.get() {
                self.dragging.set(false);
                if av_win::controls::value_support::am_capturing(self) {
                    av_win::controls::value_support::release_capture(self);
                }
            }
            return true;
        }
        let (px, py) = self.from_view(px, py);
        wgen::base::on_mouse_up_l(self, px, py, flags);
        true
    }

    /// Moves object `i` to (x, z) with `translate_object_to`, then keeps it within the lot bounds (the flag is off for kind 4 objects).
    /// Sets the changed flag, updates the title, redraws the lot and invalidates this window and its parents.
    pub fn move_object_to(&self, i: usize, x: f32, z: f32) {
        let mut o = self.object_at(i);
        translate_object_to(&mut o, x, z);
        let rotated = o.kind != 4;
        self.move_object_to_within_lot_bounds(&mut o, rotated);
        self.store_object(i, o);
        self.object_edited();
    }

    /// Mouse move in the editor view: while dragging with the capture, moves the selected object to the drag target; then sets the status caption from `mouse_status_text`.
    /// Returns true.
    pub fn do_edit_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let scale = self.scale.get();
        if self.dragging.get() && av_win::controls::value_support::am_capturing(self) {
            let i = self.selected.get().expect("+0x2c8 (the original reads through it)");
            let o = self.object_at(i);
            let (tx, tz) = drag_target(&o, x, y, scale, self.drag_offset_x.get(), self.drag_offset_z.get());
            self.move_object_to(i, tx, tz);
        }
        let id = self.selected.get().map_or(0, |i| self.object_at(i).object_id);
        let text = mouse_status_text(id, x, y, self.scale.get());
        // `status_text_win` is the text window PostInit gets (the child with id
        //         0x29239f46 and
        // interface 0x212cdc1f); kept as its `WinRef`, like `view_win_bmp`.
        let status = self.status_text_win.borrow().clone().expect("+0x1f0 (PostInit)");
        status.set_caption(&text);
        true
    }

    /// Mouse move, handled like the mouse-up handler: inside the view it goes to `do_edit_mouse_move`; outside, to the base window's mouse move handler.
    pub fn on_mouse_move_impl(&self, x: i32, y: i32, flags: u32) -> bool {
        let view = self.view_win();
        if self.r#gen.drag_mode() != 0 {
            return wgen::base::on_mouse_move(self, x, y, flags);
        }
        let (px, py, inside) = self.to_view(&view, x, y);
        if inside {
            self.do_edit_mouse_move(px, py, flags);
            return true;
        }
        let (px, py) = self.from_view(px, py);
        wgen::base::on_mouse_move(self, px, py, flags);
        true
    }

    /// The modal of the dialogs: restore the window location (with true), run the modal window,
    /// save the window location, then set focus to this window; the result.
    fn run_dialog(&self, w: &WinRef) -> u32 {
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(w), true);
        let wm = self.get_window_manager().expect("cGZWin +0x8");
        let r = wm.do_modal_win(w);
        saver.save_window_location(Some(w));
        let me = self.me_win();
        wm.set_focus(Some(&me));
        r
    }

    /// The dialog's text edit (GetChildAs(0x89264d48, WinTextEditInterface)).
    fn with_node_path_edit<R>(
        w: &WinRef,
        f: impl FnOnce(&dyn av_win::controls::text_edit::WinTextEditInterface) -> R,
    ) -> Option<R> {
        let c = w.get_child_as(NODE_PATH_EDIT, av_win::controls::text_edit::IID_IGZWINTEXTEDIT)?;
        let te = av_win::controls::text_edit::as_text_edit(&*c).expect("GetChildAs gave the cIGZWinTextEdit");
        Some(f(te))
    }

    /// Shows the node path dialog with the current slope and the caption "Set Slope of Displayed Lot".
    /// On OK, the typed text is converted to an integer and checked with `slope_verdict` against the lot's maximum and minimum slope. Each error is shown as a message box; a valid value is stored, then the 3D view is prepared and refreshed.
    /// The dialog is then shut down and released.
    pub fn do_set3_d_view_slope_ui(&self) {
        let Some(w) = crate::app_statics::create_window_from_script_key(&NODE_PATH_KEY, &view3d_win(), NODE_PATH_ID)
        else {
            return;
        };
        let slope = self.view_slope().cast_signed();
        Self::with_node_path_edit(&w, |te| te.set_text_string(&format!("{slope}"), false));
        w.set_caption(VIEW_SLOPE_CAPTION);
        if self.run_dialog(&w) == MODAL_OK {
            Self::with_node_path_edit(&w, |te| {
                let text = te.get_text_string();
                let v = av_win::controls::grid::script::convert_to_uint_ptr_a(text.as_bytes()).trunc::<u32>();
                let (max, min) = {
                    let lc = self.lot_configuration.borrow().clone().expect("+0x288");
                    (lc.maximum_slope.get(), lc.minimum_slope.get())
                };
                match slope_verdict(v, max, min) {
                    SlopeVerdict::OutOfRange => {
                        self.message_box_a(TEXT_SLOPE_OUT_OF_RANGE, 0);
                    }
                    SlopeVerdict::Limited => {
                        self.message_box_a(TEXT_SLOPE_LIMITED, 0);
                    }
                    SlopeVerdict::Accepted => {
                        self.put_view_slope(v);
                        self.prepare3_d_view();
                        self.refresh3_d_view();
                    }
                }
            });
        }
        w.shutdown();
    }

    /// Shows the node path dialog with the lot's name and no caption.
    /// On OK, the text becomes the lot's name ("<unnamed>" if empty), the changed flag is set, and the title is updated twice.
    /// Returns true on OK (even without a text edit), otherwise false.
    pub fn do_set_lot_name_ui(&self) -> bool {
        let Some(w) = crate::app_statics::create_window_from_script_key(&NODE_PATH_KEY, &view3d_win(), NODE_PATH_ID)
        else {
            return false;
        };
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        Self::with_node_path_edit(&w, |te| te.set_text_string(lc.name.borrow().as_str(), false));
        let ok = self.run_dialog(&w) == MODAL_OK;
        if ok {
            Self::with_node_path_edit(&w, |te| {
                let mut text = te.get_text_string();
                if text.is_empty() {
                    text = TEXT_UNNAMED.to_string();
                }
                *lc.name.borrow_mut() = EngineString::from_str(&text);
                self.modified.set(true);
                self.set_title();
                self.set_title();
            });
        }
        w.shutdown();
        ok
    }

    /// Shows the two size combos set to the lot's current size minus 1.
    /// On OK, sets the lot size from each combo's selection plus 1 (1 when a combo is missing). Returns true on OK, otherwise false.
    pub fn do_set_lot_size_ui(&self) -> bool {
        let Some(w) = crate::app_statics::create_window_from_script_key(&LOT_SIZE_KEY, &view3d_win(), LOT_SIZE_ID)
        else {
            return false;
        };
        let combo = |id: u32, f: &dyn Fn(&av_win::controls::combo::WinCombo) -> i32| -> Option<i32> {
            let c = w.get_child_as(id, av_win::ids::IID_IGZWINCOMBO)?;
            let cb = av_win::controls::combo::as_combo(&*c).expect("GetChildAs gave the cIGZWinCombo");
            Some(f(cb))
        };
        let (sx, sz) = {
            let lc = self.lot_configuration.borrow().clone().expect("+0x288");
            (lc.size_x.get(), lc.size_z.get())
        };
        use av_win::controls::combo::WinComboInterface;
        combo(LOT_SIZE_COMBO_X, &|c| i32::from(c.set_selection(i32::from(sx) - 1, true)));
        combo(LOT_SIZE_COMBO_Z, &|c| i32::from(c.set_selection(i32::from(sz) - 1, true)));
        let ok = self.run_dialog(&w) == MODAL_OK;
        if ok {
            let x = combo(LOT_SIZE_COMBO_X, &|c| c.get_selection() + 1).unwrap_or(1);
            let z = combo(LOT_SIZE_COMBO_Z, &|c| c.get_selection() + 1).unwrap_or(1);
            self.set_lot_size(x.cast_unsigned(), z.cast_unsigned(), true);
        }
        w.shutdown();
        ok
    }

    /// Writes the display name of retaining wall type `t` into `out`: "unknown" by default, or the name from the wall's exemplar property holder when it has one.
    /// Works without an editor instance.
    pub fn get_retaining_wall_name(t: u32, out: &mut EngineString, bds: &dyn BuildingDevelopmentSimulatorInterface) {
        *out = EngineString::from_str(TEXT_UNKNOWN);
        let mut key = av_iface::PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if !bds.get_lot_retaining_wall_key_from_type(t, &mut key) {
            return;
        }
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
        let Some(ex) = rm
            .get_resource(&key, av_iface::IID_ISC_RES_EXEMPLAR)
            .and_then(|b| b.role::<dyn av_iface::ResExemplarInterface>())
        else {
            return;
        };
        if let Some(h) = ex.as_isc_property_holder() {
            crate::view_input_control_query::get_property_string(&*h, PROPERTY_EXEMPLAR_NAME, out);
        }
    }

    /// Shows the retaining wall picker: a modal two-column grid of up to 32 rows, one per wall type (hex id and name), with the lot's current walls preselected.
    /// On OK, every selected non-zero id becomes one of the lot's walls; the changed flag is set, the title updated, the lot redrawn and the parent invalidated; returns true.
    /// Otherwise (cancelled, or no grid) returns false.
    pub fn do_set_retaining_wall_ui(&self) -> bool {
        let Some(w) = crate::app_statics::create_window_from_script_key(
            &FOUNDATION_PICKER_KEY,
            &view3d_win(),
            FOUNDATION_PICKER_ID,
        ) else {
            return false;
        };
        let res = match w.get_child_as(FOUNDATION_PICKER_GRID, IID_IGZWINGRID) {
            None => false,
            Some(g) => {
                let grid = query_grid(&*g).expect("GetChildAs gave the cIGZWinGrid");
                grid.act_like_a_listbox(2, 32, false);
                grid.clear_selection();
                let bds = ctx().building_development_sim();
                let mut types: Vec<u32> = Vec::new();
                bds.get_all_lot_retaining_wall_types(&mut types);
                let lc = self.lot_configuration.borrow().clone().expect("+0x288");
                for (row, &wt) in types.iter().enumerate() {
                    let row = row.trunc::<i32>();
                    let id = format!("0x{wt:08x}");
                    let mut name = EngineString::new();
                    Self::get_retaining_wall_name(wt, &mut name, &*bds);
                    grid.set_cell_text_value(0, row, Some(id.as_bytes()), id.len().trunc::<u32>(), 1, false);
                    grid.set_cell_text_value(
                        1,
                        row,
                        Some(name.as_str().as_bytes()),
                        name.strlen().trunc::<u32>(),
                        1,
                        false,
                    );
                    if lc.retaining_wall_ids.borrow().contains(&wt) {
                        grid.add_cell_to_selection(0, row, true);
                    }
                }
                if self.run_dialog(&w) == MODAL_OK {
                    let mut picked: Vec<u32> = Vec::new();
                    if grid.get_selection_count() != 0 {
                        let mut count = 32;
                        let mut cells = Vec::new();
                        grid.get_selection_array(Some(&mut cells), &mut count);
                        for c in cells.iter().take(count.max(0).wrap::<usize>()) {
                            let text = grid.get_cell_text_value(0, c.row).unwrap_or_default();
                            let v = av_win::controls::grid::script::ato_uint32_hex_a(text.as_bytes());
                            if v != 0 {
                                picked.push(v);
                            }
                        }
                    }
                    *lc.retaining_wall_ids.borrow_mut() = Rc::new(picked);
                    self.modified.set(true);
                    self.set_title();
                    self.draw_current_lot_configuration();
                    self.invalidate_self_and_parents();
                    true
                } else {
                    false
                }
            }
        };
        w.shutdown();
        res
    }
}

// ===========================================================================
// R-O0-16i: DoEditAreaMenu, CreateNewLotConfiguration and Refresh3DView (their bodies sit in
// the R-O0-16b block above), AddRef.
// ===========================================================================

// Adds a reference by forwarding to the base window's AddRef (the shared reference count).

/// Name given to a newly created lot configuration.
pub const NEW_LOT_NAME: &str = "New Lot";

/// Flags used when demolishing the region on 3D view refresh.
pub const REFRESH_3D_DEMOLISH_FLAGS: u32 = 0x2000;

/// The region demolished on 3D view refresh: bounds (0, 0, 26, 26), 27 rows of 27 cells, each row a single -1 word.
pub fn refresh_3d_region() -> av_iface::types::CellRegion<i32> {
    av_iface::types::CellRegion {
        bounds: av_iface::types::GridRect { x1: 0, y1: 0, x2: 26, y2: 26 },
        unused_10: 0,
        width: 27,
        height: 27,
        row_word_count: 1,
        rows: vec![vec![0xffff_ffff]; 27],
    }
}

/// The four border rects around a lot of `sx` by `sz` cells, in order: (0, 0, sx+1, 0), (0, 0, 0, sz+1), (0, sz+1, sx+1, sz+1), (sx+1, 0, sx+1, sz+1).
pub fn lot_border_segments(sx: u8, sz: u8) -> [(i32, i32, i32, i32); 4] {
    let (x, z) = (i32::from(sx) + 1, i32::from(sz) + 1);
    [(0, 0, x, 0), (0, 0, 0, z), (0, z, x, z), (x, 0, x, z)]
}

/// Blocking-lot occupant filter, used by the 3D view refresh and prepare.
/// Its occupant-type test is its own; everything else comes from the base occupant filter. It is created without passing the demolish region.
#[derive(Default)]
pub struct LCEBlockingLotOccupantFilterCom {
    pub base: crate::view_input_control_query::OccupantFilter,
}
::av_lib::occupant_filter_com!(LCEBlockingLotOccupantFilterCom, base, into_rc);

impl av_iface::OccupantFilterInterface for LCEBlockingLotOccupantFilterCom {
    /// Occupant filter test: checks the occupant's type through the type test; the occupant itself is not examined.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn av_iface::OccupantInterface>>) -> bool {
        let t = occupant.expect("null cISC4Occupant* (the original crashes)").get_type();
        av_iface::OccupantFilterInterface::is_occupant_type_included(self, t)
    }
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        LCEBlockingLotOccupantFilter.is_occupant_type_included(occupant_type)
    }
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn av_iface::PropertyHolderInterface>>) -> bool {
        self.base.is_property_holder_included(holder)
    }
}

/// `new cLCEBlockingLotOccupantFilter` (`Refresh3DView` and `Prepare3DView`).
pub fn blocking_lot_filter() -> Rc<dyn av_iface::OccupantFilterInterface> {
    LCEBlockingLotOccupantFilterCom::default().into_rc()
}

/// The 25 items of the edit-area menu, in order.
pub const EDIT_AREA_MENU: [&str; 25] = [
    "Save (Control-S)",
    "Save As... (Control-Shift-S)",
    "Save a Copy As... (Control-Alt-S)",
    "---",
    "Set Lot Name...",
    "Set Lot Size...",
    "Set Lot Foundation...",
    "Set Lot Retaining Walls...",
    "Set Lot Compatibilities...",
    "---",
    "Add New Building... (B)",
    "Add New Flora... (F)",
    "Add New Prop... (P)",
    "Add New Lot Texture... (T)",
    "Add New Network Node... (N)",
    "Add Water Constraint",
    "Add Terrain Constraint",
    "Edit Fences... (Control-F)",
    "---",
    "Go To 3D View (G)",
    "Refresh 3D View (R)",
    "Cycle Lot Condition (C)",
    "Set 3D View Slope...",
    "---",
    "Help... (F1)",
];

/// What the edit-area menu touches outside its own dispatch: the popup, the placement mode and types, the placement condition, the cursor, and the editor's other operations.
/// The editor implements this trait itself; tests use logging stubs.
pub trait EditAreaMenuHost {
    /// The menu at the click (`edit_popup`).
    fn menu_popup(&self, x: i32, y: i32, items: &[&str]) -> i32;
    fn place_mode(&self) -> i32;
    fn set_place_mode(&self, m: i32);
    /// Empties `place_types`.
    fn clear_place_types(&self);
    fn view_mode(&self) -> u8;
    fn set_view_mode(&self, v: u8);
    /// Sets cursor `i` (`cursors[i]`), returns true.
    fn set_cursor(&self, i: usize);
    fn save(&self, report: bool, report_error: bool);
    /// The Save As operation (`save_as`).
    fn save_as(&self, copy: bool, report: bool, report_error: bool);
    fn set_lot_name_ui(&self);
    fn set_lot_size_ui(&self);
    fn lot_foundation_is_present(&self) -> u32;
    fn set_foundation_ui(&self, t: u32);
    fn set_retaining_wall_ui(&self);
    fn set_lot_compatibilities_ui(&self);
    fn add_new_building(&self);
    fn add_new_flora(&self);
    fn add_new_prop(&self, families: bool, props: bool);
    fn add_new_lot_base_texture(&self);
    fn go_to_3d_view(&self);
    fn refresh_3d_view(&self);
    fn set_3d_view_slope_ui(&self);
    fn show_help(&self, page: i32);
}

/// Enters a placement mode from one of the edit-area menu items.
/// If the mode is not already `mode`, optionally empties the placement types, stores `place_types`, sets the mode, and sets the cursor.
fn enter_place_mode<H: EditAreaMenuHost + ?Sized>(h: &H, mode: i32, clear_types: bool, cursor: usize) {
    if h.place_mode() == mode {
        return;
    }
    if clear_types {
        h.clear_place_types();
    }
    h.set_place_mode(mode);
    h.set_cursor(cursor);
}

/// Opens the edit-area popup menu at the given window position and runs the chosen entry.
/// The menu is positioned from view window coordinates, shown as a string-list menu, and focus is then set on the editor.
/// Entries: 0 Save(1, 1); 1 SaveAs(0, 1, 1); 2 SaveAs(1, 1, 1); 4 set lot name; 5 set lot size;
/// 6 set foundation (`LotFoundationIsPresent()`, 0); 7 set retaining wall; 8 set lot compatibilities;
/// 10 add new building; 11 add new flora; 12 add new prop (1, 1); 13 add new lot base texture;
/// 14 mode 4 with the cursor position set; 15 and 16 modes 6 and 7 with the types emptied and the cursor position set;
/// 17 mode 8 with the cursor position set; 19 go to 3D view; 20 refresh 3D view;
/// 21 increments `view_mode`, wrapping 7 to 0 (255 wraps to 0 through the byte), then refreshes the 3D view;
/// 22 set 3D view slope; 24 show help. Any other index, including separators, does nothing.
/// The unused argument of help is passed as 0; the callee does not read it.
pub fn run_edit_area_menu<H: EditAreaMenuHost + ?Sized>(h: &H, x: i32, y: i32) {
    match h.menu_popup(x, y, &EDIT_AREA_MENU) {
        0 => h.save(true, true),
        1 => h.save_as(false, true, true),
        2 => h.save_as(true, true, true),
        4 => h.set_lot_name_ui(),
        5 => h.set_lot_size_ui(),
        6 => {
            let t = h.lot_foundation_is_present();
            h.set_foundation_ui(t);
        }
        7 => h.set_retaining_wall_ui(),
        8 => h.set_lot_compatibilities_ui(),
        10 => h.add_new_building(),
        11 => h.add_new_flora(),
        12 => h.add_new_prop(true, true),
        13 => h.add_new_lot_base_texture(),
        14 => enter_place_mode(h, 4, false, 4),
        15 => enter_place_mode(h, 6, true, 3),
        16 => enter_place_mode(h, 7, true, 3),
        17 => enter_place_mode(h, 8, false, 6),
        19 => h.go_to_3d_view(),
        20 => h.refresh_3d_view(),
        21 => {
            let mut v = h.view_mode().wrapping_add(1);
            if v == 7 {
                v = 0;
            }
            h.set_view_mode(v);
            h.refresh_3d_view();
        }
        22 => h.set_3d_view_slope_ui(),
        24 => h.show_help(0),
        _ => {}
    }
}

impl EditAreaMenuHost for WinLotConfigurationEditor {
    fn menu_popup(&self, x: i32, y: i32, items: &[&str]) -> i32 {
        self.edit_popup(x, y, items)
    }
    fn place_mode(&self) -> i32 {
        self.place_mode()
    }
    fn set_place_mode(&self, m: i32) {
        self.put_place_mode(m);
    }
    fn clear_place_types(&self) {
        self.place_types.borrow_mut().clear();
    }
    fn view_mode(&self) -> u8 {
        self.view_mode()
    }
    fn set_view_mode(&self, v: u8) {
        self.put_view_mode(v);
    }
    fn set_cursor(&self, i: usize) {
        set_editor_cursor(self, i);
    }
    fn save(&self, report: bool, report_error: bool) {
        WinLotConfigurationEditor::save(self, report, report_error);
    }
    fn save_as(&self, copy: bool, report: bool, report_error: bool) {
        WinLotConfigurationEditor::save_as(self, copy, report, report_error);
    }
    fn set_lot_name_ui(&self) {
        self.do_set_lot_name_ui();
    }
    fn set_lot_size_ui(&self) {
        self.do_set_lot_size_ui();
    }
    fn lot_foundation_is_present(&self) -> u32 {
        WinLotConfigurationEditor::lot_foundation_is_present(self)
    }
    fn set_foundation_ui(&self, t: u32) {
        self.do_set_foundation_ui(t, None);
    }
    fn set_retaining_wall_ui(&self) {
        self.do_set_retaining_wall_ui();
    }
    fn set_lot_compatibilities_ui(&self) {
        self.do_set_lot_compatibilities_ui();
    }
    fn add_new_building(&self) {
        self.do_add_new_building();
    }
    fn add_new_flora(&self) {
        self.do_add_new_flora();
    }
    fn add_new_prop(&self, families: bool, props: bool) {
        self.do_add_new_prop(families, props);
    }
    fn add_new_lot_base_texture(&self) {
        self.do_add_new_lot_base_texture();
    }
    fn go_to_3d_view(&self) {
        self.go_to3_d_view();
    }
    fn refresh_3d_view(&self) {
        self.refresh3_d_view();
    }
    fn set_3d_view_slope_ui(&self) {
        self.do_set3_d_view_slope_ui();
    }
    fn show_help(&self, page: i32) {
        self.do_show_help_ui(page);
    }
}

impl WinLotConfigurationEditor {
    /// Runs the edit-area menu with this editor as its host: see [`run_edit_area_menu`].
    pub fn do_edit_area_menu(&self, x: i32, y: i32) {
        run_edit_area_menu(self, x, y);
    }
}

#[cfg(test)]
mod tests_edit_area_menu;

#[cfg(test)]
mod tests_move_object_and_slope;

/// The compatibilities dialog: key {0, 0x96a006b0, 0xe9263d4d} (`movabs 0x96a006b000000000`,
/// -383369907), window 0xe9264b49 (-383366327).
const COMPAT_KEY: ResourceKey = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xe926_3d4d };
const COMPAT_ID: u32 = 0xe926_4b49;
/// The water check box (692081627, button 34832): `IsCompatibleWithWater`.
const COMPAT_WATER_BTN: u32 = 0x2940_53db;
/// The four spinners (spinner 1630331075):
/// `GetMaximumSlopeBeforeFoundation` (692081626), `GetMaximumSlope` (-373717403),
/// `GetMinimumSlope` (-373717402), `GetGrowthStage` (-910589495).
const COMPAT_SLOPE_BEFORE_FOUNDATION: u32 = 0x2940_53da;
const COMPAT_MAX_SLOPE: u32 = 0xe9b9_8665;
const COMPAT_MIN_SLOPE: u32 = 0xe9b9_8666;
const COMPAT_GROWTH_STAGE: u32 = 0xc9b9_81c9;
/// SetSpinnerFlag(16384, false) on each spinner.
const COMPAT_SPINNER_FLAG: u32 = 0x4000;
/// The three grids (WinGridInterface -626607682): zone (1228952384), wealth (1228952386) and purpose
/// (1228952387) types.
const COMPAT_ZONE_GRID: u32 = 0x4940_5340;
const COMPAT_WEALTH_GRID: u32 = 0x4940_5342;
const COMPAT_PURPOSE_GRID: u32 = 0x4940_5343;
/// The required road buttons: ids `i - 901082470` (0xca4a929a + i), i in 0..4, and bit i of the
/// stored flags.
const COMPAT_ROAD_BTN_BASE: u32 = 0xca4a_929a;

/// The zone grid's rows: row i is "%d" of i + 1 and this name, selected by bit i + 1 of the zone
/// flags.
pub const LOT_COMPAT_ZONE_NAMES: [&str; 15] = [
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
    // The leading space is the original's (18 = 9 << 1, 1851870240 = " Lan").
    " Landfill",
    "Plopped Building",
];
/// The wealth grid's rows (bit i + 1 of the wealth flags).
pub const LOT_COMPAT_WEALTH_NAMES: [&str; 3] = ["Low Wealth", "Medium Wealth", "High Wealth"];
/// The purpose grid's rows (bit i + 1 of the purpose flags).
pub const LOT_COMPAT_PURPOSE_NAMES: [&str; 8] =
    ["Residence", "Services", "Office", "Tourism", "Agriculture", "Processing", "Manufacturing", "High Tech"];

/// Bit `row + 1` of a lot compatibility vector of bools, as `DoSetLotCompatibilitiesUI` tests it
/// (the storage word read with no size check). Unlike the original game, a bit past the vector's
/// size reads false here (the original reads whatever the word holds there).
pub fn lot_compat_bit(bits: &[bool], row: usize) -> bool {
    bits.get(row + 1).copied().unwrap_or(false)
}

/// Configures the grid with `ActLikeAListbox(2, 32, false)` and clears its selection.
/// Each row gets its number (row + 1, formatted as %d) in column 0 and its name in column 1, set as non-editable text. Rows where `lot_compat_bit(bits, row)` is set are added to the selection.
pub fn fill_lot_compat_grid(grid: &dyn WinGridInterface, names: &[&str], bits: &[bool]) {
    grid.act_like_a_listbox(2, 32, false);
    grid.clear_selection();
    for (row, name) in names.iter().enumerate() {
        let num = format!("{}", row + 1);
        grid.set_cell_text_value(0, row.trunc::<i32>(), Some(num.as_bytes()), num.len().trunc::<u32>(), 1, false);
        grid.set_cell_text_value(1, row.trunc::<i32>(), Some(name.as_bytes()), name.len().trunc::<u32>(), 1, false);
        if lot_compat_bit(bits, row) {
            grid.add_cell_to_selection(0, row.trunc::<i32>(), true);
        }
    }
}

/// Reads back one grid on OK: takes up to 32 selected cells via `GetSelection`, clears all bits of the vector, then sets bit `row + 1` for each selected row.
/// Bits whose index falls outside the vector (a row past its size, or below -1) are dropped rather than written.
pub fn read_lot_compat_grid(grid: &dyn WinGridInterface, bits: &mut [bool]) {
    let mut count = 32;
    let mut cells = Vec::new();
    grid.get_selection_array(Some(&mut cells), &mut count);
    bits.fill(false);
    for c in cells.iter().take(count.max(0).wrap::<usize>()) {
        let i = (i64::from(c.row) + 1).cast_unsigned();
        if let Some(b) = usize::try_from(i).ok().and_then(|i| bits.get_mut(i)) {
            *b = true;
        }
    }
}

/// The growth stage of `DoSetLotCompatibilitiesUI`'s OK: the spinner's int stored as a byte, raised
/// to 1 when it is 0 or 1 (`if (v407 <= 1) v407 = 1`, v407 unsigned char).
pub fn lot_compat_growth_stage(v: i32) -> u8 {
    let g = v.trunc::<u8>();
    if g <= 1 { 1 } else { g }
}

impl WinLotConfigurationEditor {
    /// Runs the lot compatibilities dialog over the 3D view window; returns false when there is no 3D view window.
    /// Before running, fills the dialog: the water checkbox from `IsCompatibleWithWater`, the four spinners (slopes truncated to integers, and the growth stage) with spinner flag 0x4000 cleared, the zone, wealth and purpose grids via `fill_lot_compat_grid`, and the four road buttons from the road bits.
    /// On OK, reads the grids back (a missing grid panics), stores the spinners as floats, rebuilds the road bits from the checked buttons, sets the flag to 1, updates the title, and returns true. The water checkbox is not read back. Cancel returns false. The dialog is closed and released either way.
    pub fn do_set_lot_compatibilities_ui(&self) -> bool {
        use av_win::controls::btn::{IID_IGZWINBTN, WinBtnInterface, as_btn};
        use av_win::controls::spinner::{IID_IGZWINSPINNER, WinSpinnerInterface, as_spinner};
        let Some(w) = crate::app_statics::create_window_from_script_key(&COMPAT_KEY, &view3d_win(), COMPAT_ID) else {
            return false;
        };
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let water = w.get_child_as(COMPAT_WATER_BTN, IID_IGZWINBTN);
        if let Some(b) = &water {
            let btn = as_btn(&**b).expect("GetChildAs gave the cIGZWinBtn");
            WinBtnInterface::set_checked(btn, LotConfigurationInterface::is_compatible_with_water(&*lc));
        }
        // GetChildAs first; the getter of the lot only when the spinner is there.
        let spinner_with = |id: u32, v: &dyn Fn() -> i32| -> Option<WinRef> {
            let c = w.get_child_as(id, IID_IGZWINSPINNER)?;
            let s = as_spinner(&*c).expect("GetChildAs gave the cIGZWinSpinner");
            WinSpinnerInterface::set_value(s, v());
            WinSpinnerInterface::set_spinner_flag(s, COMPAT_SPINNER_FLAG, false);
            Some(c)
        };
        let cvt = av_iface::cvttss2si;
        let before_foundation = spinner_with(COMPAT_SLOPE_BEFORE_FOUNDATION, &|| {
            cvt(LotConfigurationInterface::get_maximum_slope_before_foundation(&*lc))
        });
        let max_slope = spinner_with(COMPAT_MAX_SLOPE, &|| cvt(LotConfigurationInterface::get_maximum_slope(&*lc)));
        let min_slope = spinner_with(COMPAT_MIN_SLOPE, &|| cvt(LotConfigurationInterface::get_minimum_slope(&*lc)));
        let growth = spinner_with(COMPAT_GROWTH_STAGE, &|| LotConfigurationInterface::get_growth_stage(&*lc));
        let grid_with = |id: u32, names: &[&str], bits: &RefCell<Vec<bool>>| -> Option<WinRef> {
            let g = w.get_child_as(id, IID_IGZWINGRID)?;
            let grid = query_grid(&*g).expect("GetChildAs gave the cIGZWinGrid");
            fill_lot_compat_grid(&*grid, names, &bits.borrow());
            Some(g)
        };
        let zone = grid_with(COMPAT_ZONE_GRID, &LOT_COMPAT_ZONE_NAMES, &lc.zone_types);
        let wealth = grid_with(COMPAT_WEALTH_GRID, &LOT_COMPAT_WEALTH_NAMES, &lc.wealth_types);
        let purpose = grid_with(COMPAT_PURPOSE_GRID, &LOT_COMPAT_PURPOSE_NAMES, &lc.purpose_types);
        let mut roads: [Option<WinRef>; 4] = Default::default();
        for (i, slot) in roads.iter_mut().enumerate() {
            *slot = w.get_child_as(COMPAT_ROAD_BTN_BASE.wrapping_add(i.trunc::<u32>()), IID_IGZWINBTN);
            if let Some(b) = slot {
                let btn = as_btn(&**b).expect("GetChildAs gave the cIGZWinBtn");
                WinBtnInterface::set_checked(btn, (lc.required_roads.get() >> i) & 1 != 0);
            }
        }
        let ok = self.run_dialog(&w) == MODAL_OK;
        if ok {
            let read = |g: &Option<WinRef>, bits: &RefCell<Vec<bool>>| {
                let g = g.as_ref().expect("the original calls GetSelection on the grid without testing it");
                let grid = query_grid(&**g).expect("GetChildAs gave the cIGZWinGrid");
                read_lot_compat_grid(&*grid, &mut bits.borrow_mut());
            };
            read(&zone, &lc.zone_types);
            read(&wealth, &lc.wealth_types);
            read(&purpose, &lc.purpose_types);
            let value = |s: &Option<WinRef>| {
                s.as_ref().map(|c| WinSpinnerInterface::get_value(as_spinner(&**c).expect("cIGZWinSpinner")))
            };
            if let Some(v) = value(&before_foundation) {
                lc.maximum_slope_before_foundation.set(v.to_f32_lossy());
            }
            if let Some(v) = value(&max_slope) {
                lc.maximum_slope.set(v.to_f32_lossy());
            }
            if let Some(v) = value(&min_slope) {
                lc.minimum_slope.set(v.to_f32_lossy());
            }
            if let Some(v) = value(&growth) {
                lc.growth_stage.set(lot_compat_growth_stage(v));
            }
            lc.required_roads.set(0);
            for (i, slot) in roads.iter().enumerate() {
                if let Some(b) = slot
                    && WinBtnInterface::is_checked(as_btn(&**b).expect("cIGZWinBtn"))
                {
                    lc.required_roads.set(lc.required_roads.get() | (1u8 << i));
                }
            }
            self.modified.set(true);
            self.set_title();
        }
        drop(water);
        w.shutdown();
        ok
    }
}

#[cfg(test)]
mod tests_inline_store_tables;

// ---- R-O0-16a (refeitura): DrawLotConfigurationObject -----------------------------------------

/// Alpha for the fill, and the centre factor used when drawing a lot configuration object (0.5).
const DRAW_HALF: f32 = 0.5;
/// The square drawn around a point, as offsets {-1, -1, 2, 2}.
const DRAW_DOT: [i32; 4] = [-1, -1, 2, 2];

/// The two routines `draw_lot_configuration_object` calls on the buffer: `AlphaFill` and `DrawFloodFill`.
/// [`GraphicDrawRoutines`] provides the real implementations; tests use a recorder instead (see `draw_lot_configuration_object_with`).
pub trait LceDrawRoutines {
    fn alpha_fill(
        &self,
        color: u32,
        alpha: f32,
        buf: &Rc<dyn av_win::draw::BufferInterface>,
        rect: &framework::math::Rect,
        clip: &framework::math::Rect,
    ) -> bool;
    fn flood_fill(&self, buf: &Rc<dyn av_win::draw::BufferInterface>, x: i32, y: i32, color: u32) -> bool;
}

/// Implements `AlphaFill` and `DrawFloodFill` for `draw_lot_configuration_object` on the buffer, via the graphic binding that wraps it (`GBuf`).
pub struct GraphicDrawRoutines;

impl LceDrawRoutines for GraphicDrawRoutines {
    fn alpha_fill(
        &self,
        color: u32,
        alpha: f32,
        buf: &Rc<dyn av_win::draw::BufferInterface>,
        rect: &framework::math::Rect,
        clip: &framework::math::Rect,
    ) -> bool {
        match buf.graphic_buffer() {
            Some(g) => graphic::blt::alpha_draw::alpha_fill(color, alpha, &*g, rect, Some(clip)),
            // Every BufferInterface of the game is a graphic buffer, which av_win wraps as GBuf; av_win's
            // own trait has no pixel access to blend into, so another implementation (only test
            // doubles) cannot be filled.
            None => {
                unreachable!("AlphaFill on a buffer that is not graphic's (av_win::graphic_bind::GBuf)")
            }
        }
    }
    fn flood_fill(&self, buf: &Rc<dyn av_win::draw::BufferInterface>, x: i32, y: i32, color: u32) -> bool {
        av_win::controls::graph::rzdraw::draw_flood_fill(buf, x, y, color)
    }
}

/// Formats as "+%.1f" using the C library's formatting, so the rounding matches.
fn sprintf_plus_1f(v: f64) -> Vec<u8> {
    let mut out = [0u8; 512];
    // SAFETY: the buffer is 512 bytes and the formatter writes at most that many, NUL included; "+%.1f" takes one double.
    let n = unsafe {
        framework::string::c_locale::snprintf_f64(
            out.as_mut_ptr().cast::<std::ffi::c_char>(),
            out.len(),
            c"+%.1f".as_ptr(),
            v,
        )
    };
    out[..(n.max(0).wrap::<usize>()).min(out.len() - 1)].to_vec()
}

fn draw_dot(x: i32, z: i32) -> framework::math::Rect {
    framework::math::Rect {
        left: x.wrapping_add(DRAW_DOT[0]),
        top: z.wrapping_add(DRAW_DOT[1]),
        right: x.wrapping_add(DRAW_DOT[2]),
        bottom: z.wrapping_add(DRAW_DOT[3]),
    }
}

impl WinLotConfigurationEditor {
    /// Draws the lot configuration object at index `obj` into `buf`. `s` is the scale from the lot size's
    /// bytes; every float-to-int conversion truncates.
    /// - Foundation (kind 3): under Lock(0x8400), two flood fills in colour (0, 72, 72), at
    ///   (sx*16/s + 2, 6) and at (6, sz*16/s + 2), then Unlock.
    /// - Otherwise the clip is (0, 0, sx*16/s, sz*16/s) and the rect (x0, y0, x1, y1) is the object's
    ///   rectangle divided by s. The colour is `MakeFillColor` of (kind << 7, 0x8080800000 >> 8*kind,
    ///   0x80808080 >> 8*kind), as bytes, for kinds up to 4; other kinds use (128, 128, 128).
    ///   `AlphaFill` fills the rect with that colour at alpha 0.5.
    /// - With Lock(0x8008), the outline is drawn with `DrawRectangleOutline` (width 1), in white for the
    ///   selected object, via a (int64)(float)(uint64) conversion.
    /// - With the docking value set and Lock(0x8004), five `DrawLine` calls draw the docking marks.
    /// - The centre, the midpoint of the rect divided by s, is filled as a 4x4 square under Lock(0x8001).
    ///   The rotation point is another square, offset by the side field: 1 left side - 1, 2 top - 1,
    ///   3 right + 1, otherwise bottom + 1.
    /// - With the arrow flag set and Lock(0x8004), an arrow of five lines is drawn around the centre.
    /// - When the height is not 0 (NaN counts as non-zero), it is formatted as "+%.1f". When negative,
    ///   the leading '+' becomes '-' (giving e.g. "--1.5"). The text is drawn with the font `font` via
    ///   `DrawTextLine` at the centre, with flags 0x8000000.
    ///   Each Lock is paired with an Unlock using the same flags. `obj` is the object's index in its vector.
    pub fn draw_lot_configuration_object(&self, obj: usize, buf: &Rc<dyn av_win::draw::BufferInterface>) {
        self.draw_lot_configuration_object_with(obj, buf, &GraphicDrawRoutines);
    }

    /// Like `draw_lot_configuration_object`, but its `AlphaFill` and `DrawFloodFill` calls are supplied through `draw`, so tests can intercept them.
    pub fn draw_lot_configuration_object_with(
        &self,
        obj: usize,
        buf: &Rc<dyn av_win::draw::BufferInterface>,
        draw: &dyn LceDrawRoutines,
    ) {
        let o = self.object_at(obj);
        let lc = self.lot_configuration.borrow().clone().expect("+0x288");
        let (sx, sz) = (i32::from(lc.size_x.get()), i32::from(lc.size_z.get()));
        if o.kind == 3 {
            let color = self.make_fill_color(0, 72, 72);
            let s = self.scale.get();
            if !buf.lock(0x8400) {
                return;
            }
            let h = cvtt((sz << 4).to_f32_lossy() / s);
            let x = cvtt((sx << 4).to_f32_lossy() / s).wrapping_add(2);
            let y = cvtt(0.0 / s).wrapping_add(6);
            draw.flood_fill(buf, x, y, color);
            draw.flood_fill(buf, y, h.wrapping_add(2), color);
            buf.unlock(0x8400);
            return;
        }
        let s = self.scale.get();
        let clip = framework::math::Rect {
            left: 0,
            top: 0,
            right: cvtt((sx << 4).to_f32_lossy() / s),
            bottom: cvtt((sz << 4).to_f32_lossy() / s),
        };
        let l = [cvtt(o.rect_18 / s), cvtt(o.rect_1c / s), cvtt(o.rect_10 / s), cvtt(o.rect_14 / s)];
        let rect = framework::math::Rect { left: l[0], top: l[1], right: l[2], bottom: l[3] };
        let (r, g, b) = if o.kind <= 4 {
            let sh = u32::from(o.kind) * 8;
            (
                (u32::from(o.kind) << 7).trunc::<u8>(),
                (0x80_8080_0000u64 >> sh).trunc::<u8>(),
                (0x8080_8080u64 >> sh).trunc::<u8>(),
            )
        } else {
            (128, 128, 128)
        };
        let color = self.make_fill_color(r, g, b);
        draw.alpha_fill(color, DRAW_HALF, buf, &rect, &clip);
        if buf.lock(0x8008) {
            let white = self.make_fill_color(255, 255, 255);
            let c = if self.selected.get() == Some(obj) {
                ((u64::from(white).cast_signed().to_f32_lossy()).trunc_sat::<i64>()).trunc::<u32>()
            } else {
                color
            };
            av_win::draw_support::draw_rectangle_outline_buffer(&**buf, &rect, c, 1);
            buf.unlock(0x8008);
        }
        if o.dword_20 != 0 && buf.lock(0x8004) {
            let [x0, y0, x1, y1] = l;
            buf.draw_line(x1, y0.wrapping_add(1), x1.wrapping_add(3), y0.wrapping_add(4), color, 1);
            buf.draw_line(x1.wrapping_add(3), y0.wrapping_add(4), x1.wrapping_add(3), y1.wrapping_add(3), color, 1);
            buf.draw_line(x1, y1, x1.wrapping_add(3), y1.wrapping_add(3), color, 1);
            buf.draw_line(x0.wrapping_add(1), y1, x0.wrapping_add(4), y1.wrapping_add(3), color, 1);
            buf.draw_line(x0.wrapping_add(4), y1.wrapping_add(3), x1.wrapping_add(3), y1.wrapping_add(3), color, 1);
            buf.unlock(0x8004);
        }
        let cx = (o.rect_18 + o.rect_10) * DRAW_HALF;
        let cz = (o.rect_1c + o.rect_14) * DRAW_HALF;
        let s = self.scale.get();
        let icx = cvtt(cx / s);
        let icz = cvtt(cz / s);
        if buf.lock(0x8001) {
            buf.fill(color, &draw_dot(icx, icz), Some(&clip));
            buf.unlock(0x8001);
        }
        let s = self.scale.get();
        let (px, pz) = match o.byte_2 {
            1 => (cvtt(o.rect_10 / s).wrapping_sub(1), cvtt(cz / s)),
            2 => (cvtt(cx / s), cvtt(o.rect_14 / s).wrapping_sub(1)),
            3 => (cvtt(o.rect_18 / s).wrapping_add(1), cvtt(cz / s)),
            _ => (cvtt(cx / s), cvtt(o.rect_1c / s).wrapping_add(1)),
        };
        if buf.lock(0x8001) {
            buf.fill(color, &draw_dot(px, pz), Some(&clip));
            buf.unlock(0x8001);
        }
        if o.flags_3 != 0 && buf.lock(0x8004) {
            let (a, b) = (icx, icz);
            buf.draw_line(a.wrapping_sub(7), b, a.wrapping_add(7), b, color, 1);
            buf.draw_line(a.wrapping_sub(7), b, a.wrapping_sub(4), b.wrapping_sub(3), color, 1);
            buf.draw_line(a.wrapping_sub(7), b, a.wrapping_sub(4), b.wrapping_add(3), color, 1);
            buf.draw_line(a.wrapping_add(4), b.wrapping_sub(3), a.wrapping_add(7), b, color, 1);
            buf.draw_line(a.wrapping_add(4), b.wrapping_add(3), a.wrapping_add(7), b, color, 1);
            buf.unlock(0x8004);
        }
        if o.y != 0.0 {
            let mut text = sprintf_plus_1f(f64::from(o.y));
            if 0.0 > o.y {
                text[0] = b'-';
            }
            let font = self.font.borrow().clone().expect("+0x1d8 (the original does not test)");
            font.draw_text_line(buf, icx, icz, &text, color, 0x800_0000, None, None);
        }
    }
}

/// Test-only notes on external dependencies: the editor's window cursor (set in init and by the tools), the 3D view window, the lot configuration identity lookup and the exemplar path lookup, reached through their hooks and the app's adapters, and the interface query applied by the choosers' post-init.
#[cfg(test)]
mod tests_cursors_and_identity_info;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<LotConfigEditorState>();
    }

    #[test]
    fn accessor_round_trips_do_not_double_borrow() {
        let e = WinLotConfigurationEditor::new_data(Weak::new());
        e.put_place_mode(e.place_mode() + 2);
        assert_eq!(e.place_mode(), 2);
        e.put_selected_index(-1);
        assert_eq!(e.selected_index(), -1);
        e.put_view_mode(3);
        assert_eq!(e.view_mode(), 3);
    }
}
