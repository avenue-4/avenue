//! Base winproc for the region's modal dialogs. Display creates the window from the script, connects the winproc and runs the modal.
//! Layout: reference count, window, script instance, creation flags, and the ID of the control that gets the focus.
//! The object's own virtual methods (`OnAttach`, `OnDetach`, `OnButtonActivate`, `OnCancel`, `OnOK`) are the [`DialogWinProc`] trait.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;
use av_win::message::Message;
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use framework::cast::*;
use framework::string::EngineString;

/// Button IDs and messages.
/// OK and Cancel end the modal. OK is 0x8a5b9959 and Cancel is 0xca5b9966, as carried by the dialog layouts.
/// An earlier typo in these values meant no button ended a region dialog, so the UI crawler could not close them by clicking.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const ID_OK: u32 = -1973708455i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const ID_CANCEL: u32 = -899966618i32 as u32;
pub const MSG_BUTTON_P1: u64 = 678_582_774;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_ATTACH: u32 = (-1_564_505_387i32) as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_DETACH: u32 = (-1_564_505_386i32) as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_TEXT_CHANGED: u32 = (-1_693_101_352i32) as u32;
/// Type and group of the script key used by Display: 0x96a006b000000000 as a u64.
pub const SCRIPT_TYPE: u32 = 0;
pub const SCRIPT_GROUP: u32 = 0x96a0_06b0;
/// IIDs requested from `COM_Interface`.
pub const IID_IGZWIN_GEN: u32 = 1_401_345_302;
pub const IID_IGZWIN_TEXT_EDIT: u32 = 588_913_751;
pub const IID_IGZWIN_LIST_BOX: u32 = 1_093_805_099;
pub const IID_IGZWIN_BTN: u32 = 34_832;
/// Controls: 0x2000 name box, 0x1000/0x1001 terrain options, 0x1000 list/legend.
pub const ID_NAME_EDIT: u32 = 8192;
pub const ID_OPTION_A: u32 = 4096;
pub const ID_OPTION_B: u32 = 4097;
/// Key of the warning title shown when the new region's name conflicts with an existing region.
pub const NEW_REGION_CONFLICT_TITLE: (u32, u32) = (0x6a23_1eaa, 0x4a78_b7e8);
pub const NEW_REGION_CONFLICT_TEXT: (u32, u32) = (0x6a23_1eaa, 0x8a78_b80e);

/// Creates a window from a script resource key, going through the services' UI script interface.
fn create_window_from_script_key(t: u32, g: u32, i: u32, parent: Option<&WinRef>, flags: u32) -> Option<WinRef> {
    let game = ::av_lib::utility::GameServices::get();
    let util = game.util();
    let key = PersistResourceKey { type_id: t, group_id: g, instance_id: i };
    ::av_lib::utility::create_window_from_script_key(&key, parent, flags, &util)
}

/// Checks whether the name is a valid file name; no output string is produced.
fn is_file_name_valid(name: &EngineString) -> bool {
    framework::path::is_file_name_valid(name, None)
}

/// Shows a notification dialog. The title and text are resource strings looked up by group and instance key.
/// Always returns 0.
fn generic_notification_dialog(title: (u32, u32), text: (u32, u32)) -> u64 {
    let t = ::av_lib::sl_string::SLString::from_ids(title.0, title.1, true);
    let x = ::av_lib::sl_string::SLString::from_ids(text.0, text.1, true);
    let game = ::av_lib::utility::GameServices::get();
    let wm = av_win::services::wm().expect("RZ::WM()");
    let util = game.util();
    let svc = ::av_advisors::n_ui::DialogServices { util, wm: &wm };
    u64::from(::av_advisors::n_ui::generic_notification_dialog(&svc, &t.string, &x.string))
}

/// Shows a confirmation dialog, using the region dialogs' services the same way as `generic_notification_dialog`.
pub fn generic_confirmation_dialog(
    title: &EngineString,
    text: &EngineString,
    yes: Option<&EngineString>,
    no: Option<&EngineString>,
) -> bool {
    let game = ::av_lib::utility::GameServices::get();
    let wm = av_win::services::wm().expect("RZ::WM()");
    let util = game.util();
    let svc = ::av_advisors::n_ui::DialogServices { util, wm: &wm };
    ::av_advisors::n_ui::generic_confirmation_dialog(&svc, title, text, yes, no)
}

/// The data of DialogWinProcBase.
#[derive(Default)]
pub struct DialogWinProcBase {
    /// Reference count, as in the original game's reference-counted base class.
    pub ref_count: Cell<u32>,
    /// The dialog's window (recorded by the attach message)
    pub window: RefCell<Option<WinRef>>,
    /// Script instance.
    pub script_instance: Cell<u32>,
    /// Flags passed to `CreateWindowFromScript`.
    pub create_flags: Cell<u32>,
    /// Control that receives focus (0 none)
    pub focus_id: Cell<u32>,
}

impl DialogWinProcBase {
    fn win(&self) -> WinRef {
        self.window.borrow().clone().expect("cSC4DialogWinProcBase+0x18")
    }

    /// Increments the embedded reference count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the embedded reference count.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        n
    }

    /// Posts message 15 to the window manager with the window and code, which ends the modal.
    fn end_modal(&self, code: u64) -> u64 {
        let w = self.win();
        let wm = w.get_window_manager().expect("cIGZWinMgr");
        u64::from(wm.win_msg_post(15, w.win().handle(), code))
    }

    /// Replaces tokens in the control's caption with translated text, using the game's detokenizer.
    /// The child is looked up before the ID is tested against 0.
    pub fn translate_tokens_in_caption(&self, id: u32) {
        let c = self.win().get_child_window_from_id_recursive(id);
        if id == 0 {
            return;
        }
        let c = c.expect("GetChildWindowFromIDRecursive");
        let caption = EngineString::from_str(&c.get_caption());
        let mut out = EngineString::new();
        let sc4 = ctx().sc4();
        let det = sc4.get_string_detokenizer().expect("GetStringDetokenizer");
        det.detokenize(&caption, &mut out);
        c.set_caption(out.as_str());
    }

    /// Looks up the child control with this ID as a button (IID 34832).
    /// The reference is released before the pointer is returned.
    pub fn get_btn_control(&self, id: u32) -> Option<WinRef> {
        let c = self.win().get_child_window_from_id_recursive(id)?;
        av_win::controls::btn::as_btn(&*c)?;
        Some(c)
    }
}

fn btn_set_checked(w: &WinRef, on: bool) {
    use av_win::controls::btn::WinBtnInterface;
    av_win::controls::btn::as_btn(&**w).expect("cIGZWinBtn").set_checked(on);
}

fn btn_is_checked(w: &WinRef) -> bool {
    use av_win::controls::btn::WinBtnInterface;
    av_win::controls::btn::as_btn(&**w).expect("cIGZWinBtn").is_checked()
}

/// The virtual slots of DialogWinProcBase.
pub trait DialogWinProc {
    fn base(&self) -> &DialogWinProcBase;

    /// Does nothing.
    fn on_attach(&self) {}

    /// Does nothing.
    fn on_detach(&self) {}

    /// Routes the OK button to `OnOK` and the Cancel button to `OnCancel`.
    fn on_button_activate(&self, id: u32) -> bool {
        if id == ID_OK {
            self.on_ok();
            return true;
        }
        if id != ID_CANCEL {
            return false;
        }
        self.on_cancel();
        true
    }

    /// Ends the modal with a result of 0.
    fn on_cancel(&self) -> u64 {
        self.base().end_modal(0)
    }

    /// Ends the modal with a result of 1.
    fn on_ok(&self) -> u64 {
        self.base().end_modal(1)
    }

    fn dialog_do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        base_do_win_proc_message(self, win, msg)
    }
}

/// Handles window messages: detach clears the stored window and calls `OnDetach`; attach records the window and calls `OnAttach`; focus (17) moves focus to the stored focus control unless the window has flag 4096; a button message (3) calls `OnButtonActivate` and returns false.
pub fn base_do_win_proc_message<T: DialogWinProc + ?Sized>(
    this: &T,
    win: &dyn WinInterface,
    msg: &mut Message,
) -> bool {
    let b = this.base();
    match msg.msg_type {
        MSG_DETACH => {
            b.window.replace(None);
            this.on_detach();
            true
        }
        17 => {
            if win.get_flag(4096) || b.focus_id.get() == 0 {
                return false;
            }
            let Some(c) = win.get_child_window_from_id_recursive(b.focus_id.get()) else { return false };
            c.get_window_manager().expect("cIGZWinMgr").set_focus(Some(&c));
            true
        }
        MSG_ATTACH => {
            b.window.replace(win.win().this());
            this.on_attach();
            true
        }
        3 => {
            if msg.p1 != MSG_BUTTON_P1 {
                return false;
            }
            this.on_button_activate(msg.p2.trunc::<u32>());
            false
        }
        _ => false,
    }
}

/// Shows the dialog modally: creates the script's window (type 0, group 0x96a006b0, instance and flags from the script key) under `parent`, connects this winproc with the wait cursor, restores the saved position, gives focus to the main window and runs the modal.
/// Afterwards saves the position and destroys the window. Returns the modal's result.
pub fn display<T: DialogWinProc + WinProcInterface + 'static>(this: &Rc<T>, parent: Option<&WinRef>) -> u32 {
    let b = this.base();
    b.add_ref();
    let mut r = 0;
    if let Some(w) =
        create_window_from_script_key(SCRIPT_TYPE, SCRIPT_GROUP, b.script_instance.get(), parent, b.create_flags.get())
    {
        if let Some(wgen) = av_win::controls::r#gen::as_win_gen(&*w) {
            let wm = w.get_window_manager().expect("cIGZWinMgr");
            wgen.set_win_proc(Some(this.clone() as Rc<dyn WinProcInterface>));
            let saver = ctx().win_location_saver();
            saver.restore_window_location(Some(&w), true);
            let main = wm.get_main_window();
            wm.set_focus(main.as_ref());
            r = wm.do_modal_win(&w);
            saver.save_window_location(Some(&w));
        }
        w.get_window_manager().expect("cIGZWinMgr").destroy_window(&w);
    }
    b.release();
    r
}

macro_rules! dialog_win_proc {
    ($t:ty) => {
        impl WinProcInterface for $t {
            /// Answers queries for interface IDs 1 and 0x22e85d8e.
            fn query_interface(&self, iid: u32) -> bool {
                iid == 1 || iid == 0x22e8_5d8e
            }
            fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
                self.dialog_do_win_proc_message(win, msg)
            }
        }
    };
}

/// The DialogWinProcBase itself.
impl DialogWinProc for DialogWinProcBase {
    fn base(&self) -> &DialogWinProcBase {
        self
    }
}
dialog_win_proc!(DialogWinProcBase);

/// Destructor: resets the object's vtables and tears down the embedded reference count.
impl Drop for DialogWinProcBase {
    fn drop(&mut self) {}
}

// --- NewRegionDialog -------------------------------------------------------------------

#[derive(Default)]
pub struct NewRegionDialog {
    pub base: DialogWinProcBase,
}

/// Same teardown as the base dialog.
impl Drop for NewRegionDialog {
    fn drop(&mut self) {}
}

impl NewRegionDialog {
    /// Returns true if any region of the current nation already has this name, using an exact comparison (no case folding).
    /// Does not depend on the dialog instance.
    pub fn name_conflicts(name: &EngineString) -> bool {
        let nation = ctx().sc4().get_nation().expect("GetNation");
        let n = nation.get_region_count().trunc::<u32>();
        let mut i = 0u32;
        while i < n {
            let r = nation.get_region(i).expect("GetRegion");
            if r.get_name().is_equal(name, false) {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Enables the OK button only when the name box's text is a valid file name.
    pub fn enable_controls(&self) {
        let w = self.base.win();
        let ok = w.get_child_window_from_id_recursive(ID_OK);
        let edit = w.get_child_window_from_id_recursive(ID_NAME_EDIT);
        let (Some(ok), Some(edit)) = (ok, edit) else { return };
        let name = EngineString::from_str(&edit.get_caption());
        let valid = is_file_name_valid(&name);
        ok.set_flag(2, valid);
    }
}

impl DialogWinProc for NewRegionDialog {
    fn base(&self) -> &DialogWinProcBase {
        &self.base
    }

    /// Seeds the name box with the caption of box 0x2000; while the name conflicts, it becomes `name N` with N = 1, 2, ...
    /// Sets a 128-character limit, makes this dialog the notification target of the three controls, applies flag 2048, selects all the text and calls `enable_controls`.
    fn on_attach(&self) {
        let w = self.base.win();
        let edit_win = w.get_child_window_from_id_recursive(ID_NAME_EDIT).expect("0x2000");
        let edit = av_win::controls::text_edit::query_text_edit(&*edit_win);
        let _nation = ctx().sc4().get_nation();
        let orig = edit_win.get_caption();
        let mut name = EngineString::from_str(&orig);
        let mut n = 1i32;
        while Self::name_conflicts(&name) {
            name = EngineString::from_str(&format!("{orig} {n}"));
            n += 1;
        }
        edit_win.set_caption(name.as_str());
        let edit = edit.expect("cIGZWinTextEdit");
        edit.set_maximum_text_to_allow(128);
        edit_win.set_notification_target(Some(&w));
        edit.set_edit_flag(2048);
        let len = edit.get_text_length();
        edit.set_selection(0, len);
        for id in [ID_OPTION_A, ID_OPTION_B] {
            let c = w.get_child_window_from_id_recursive(id).expect("option");
            c.set_notification_target(Some(&w));
        }
        self.enable_controls();
    }

    /// The two options are mutually exclusive: checking one unchecks the other.
    /// OK and Cancel behave as in the base.
    fn on_button_activate(&self, id: u32) -> bool {
        match id {
            ID_OPTION_A | ID_OPTION_B => {
                let a = self.base.get_btn_control(ID_OPTION_A).expect("0x1000");
                btn_set_checked(&a, id == ID_OPTION_A);
                let b = self.base.get_btn_control(ID_OPTION_B).expect("0x1001");
                btn_set_checked(&b, id == ID_OPTION_B);
                true
            }
            ID_OK => {
                self.on_ok();
                true
            }
            ID_CANCEL => {
                self.on_cancel();
                true
            }
            _ => false,
        }
    }

    /// Ends the modal with a result of -1.
    fn on_cancel(&self) -> u64 {
        self.base.end_modal(u64::MAX)
    }

    /// If the name is valid and unused, creates the region, initialises it, sets its base terrain type from the state of option 0x1001, shuts it down and closes the modal with the new region's index.
    /// On a conflict, shows the conflict notice instead.
    fn on_ok(&self) -> u64 {
        let w = self.base.win();
        let edit = w.get_child_window_from_id_recursive(ID_NAME_EDIT).expect("0x2000");
        let name = EngineString::from_str(&edit.get_caption());
        let valid = is_file_name_valid(&name);
        let mut r = u64::from(valid);
        if valid {
            let nation = ctx().sc4().get_nation().expect("GetNation");
            if Self::name_conflicts(&name) {
                // Conflict warning strings, looked up in group 0x6a231eaa: instance 0x4a78b7e8 for the title and 0x8a78b80e for the text.
                r = generic_notification_dialog(NEW_REGION_CONFLICT_TITLE, NEW_REGION_CONFLICT_TEXT);
            } else {
                let idx = nation.add_new_region(&name);
                let region = nation.get_region(idx.cast_unsigned()).expect("GetRegion");
                region.init();
                let b = self.base.get_btn_control(ID_OPTION_B).expect("0x1001");
                region.set_base_terrain_type(Region_eBaseTerrainType(u32::from(btn_is_checked(&b))));
                region.shutdown();
                let wm = w.get_window_manager().expect("cIGZWinMgr");
                wm.win_msg_post(15, w.win().handle(), i64::from(idx).cast_unsigned());
            }
        }
        r
    }

    /// A text-changed message re-runs `enable_controls`; all other messages go to the base handler.
    fn dialog_do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        if msg.msg_type == MSG_TEXT_CHANGED {
            self.enable_controls();
            return true;
        }
        base_do_win_proc_message(self, win, msg)
    }
}
dialog_win_proc!(NewRegionDialog);

// --- LoadRegionDialog ------------------------------------------------------------------

#[derive(Default)]
pub struct LoadRegionDialog {
    pub base: DialogWinProcBase,
}

/// Same teardown as the base dialog.
impl Drop for LoadRegionDialog {
    fn drop(&mut self) {}
}

impl DialogWinProc for LoadRegionDialog {
    fn base(&self) -> &DialogWinProcBase {
        &self.base
    }

    /// Fills list 0x1000 with each region's name, storing its index as item data. A name starting with '#' gets an extra '#' prepended.
    /// Then selects the active region (with notification) and sorts the list.
    fn on_attach(&self) {
        let nation = ctx().sc4().get_nation().expect("GetNation");
        let w = self.base.win();
        let lw = w.get_child_window_from_id_recursive(ID_OPTION_A).expect("0x1000");
        let lb = av_win::controls::list_box::as_list_box(&*lw).expect("cIGZWinListBox");
        use av_win::controls::list_box::WinListBoxInterface;
        let n = nation.get_region_count().trunc::<u32>();
        let mut i = 0u32;
        while i < n {
            let mut name = nation.get_region(i).expect("GetRegion").get_name().as_str().to_string();
            if name.starts_with('#') {
                name.insert(0, '#');
            }
            lb.insert_string(&name, -2, i);
            i += 1;
        }
        lb.set_selection_by_id(nation.get_active_region_index().cast_unsigned(), true);
        lb.sort();
    }

    /// Ends the modal with a result of -1.
    fn on_cancel(&self) -> u64 {
        self.base.end_modal(u64::MAX)
    }

    /// Ends the modal with the selected ID of list 0x1000; the result returned is that of the posting call.
    fn on_ok(&self) -> u64 {
        let w = self.base.win();
        let lw = w.get_child_window_from_id_recursive(ID_OPTION_A).expect("0x1000");
        let lb = av_win::controls::list_box::as_list_box(&*lw).expect("cIGZWinListBox");
        use av_win::controls::list_box::WinListBoxInterface;
        let sel = lb.get_selection_id();
        self.base.end_modal(i64::from(sel.cast_signed()).cast_unsigned())
    }
}
dialog_win_proc!(LoadRegionDialog);

// --- DeleteRegionDialog / DeleteCityDialog ----------------------------------------

#[derive(Default)]
pub struct DeleteRegionDialog {
    pub base: DialogWinProcBase,
}

/// Same teardown as the base dialog.
impl Drop for DeleteRegionDialog {
    fn drop(&mut self) {}
}

impl DialogWinProc for DeleteRegionDialog {
    fn base(&self) -> &DialogWinProcBase {
        &self.base
    }

    /// Translates tokens in the caption of control 0x1000.
    fn on_attach(&self) {
        self.base.translate_tokens_in_caption(ID_OPTION_A);
    }
}
dialog_win_proc!(DeleteRegionDialog);

#[derive(Default)]
pub struct DeleteCityDialog {
    pub base: DialogWinProcBase,
}

/// Same teardown as the base dialog.
impl Drop for DeleteCityDialog {
    fn drop(&mut self) {}
}

impl DialogWinProc for DeleteCityDialog {
    fn base(&self) -> &DialogWinProcBase {
        &self.base
    }
}
dialog_win_proc!(DeleteCityDialog);

// --- RestoreBackupDialog ------------------------------------------------------------

/// This exists only in Avenue: the list of a region's backups to restore one from. It is the Load Region dialog's
/// window (its list 0x1000 and its two buttons) with its own header and OK caption.
#[derive(Default)]
pub struct RestoreBackupDialog {
    pub base: DialogWinProcBase,
    /// One line per backup, in the order shown (newest first).
    pub lines: Vec<String>,
    /// The dialog's header.
    pub title: String,
    /// The OK button's caption.
    pub accept: String,
}

impl RestoreBackupDialog {
    fn list(&self) -> Option<WinRef> {
        self.base.window.borrow().as_ref()?.get_child_window_from_id_recursive(ID_OPTION_A)
    }

    /// The index of the line picked in the list, if any.
    #[must_use]
    pub fn picked(&self) -> Option<usize> {
        use av_win::controls::list_box::WinListBoxInterface;
        let list = self.list()?;
        let id = av_win::controls::list_box::as_list_box(&*list)?.get_selection_id();
        usize::try_from(id).ok().filter(|i| *i < self.lines.len())
    }
}

/// The first text control under `w` (depth first) that reads `caption`.
fn text_reading(w: &WinRef, caption: &str) -> Option<WinRef> {
    w.win().children().iter().find_map(|c| {
        if av_win::controls::text::as_text(&**c).is_some() && c.win().caption_string() == caption {
            Some(c.clone())
        } else {
            text_reading(c, caption)
        }
    })
}

impl DialogWinProc for RestoreBackupDialog {
    fn base(&self) -> &DialogWinProcBase {
        &self.base
    }

    /// Fills list 0x1000 with the lines, each with its index as item data, in the order given, and picks the first.
    /// The header (the text that reads as the OK button does, "Load Region") and the OK button get the restore's
    /// words.
    fn on_attach(&self) {
        use av_win::controls::list_box::WinListBoxInterface;
        let w = self.base.win();
        if let Some(list) = self.list()
            && let Some(lb) = av_win::controls::list_box::as_list_box(&*list)
        {
            for (i, line) in self.lines.iter().enumerate() {
                lb.insert_string(line, -2, u32::try_from(i).unwrap_or(u32::MAX));
            }
            lb.set_selection_by_id(0, true);
        }
        if let Some(ok) = w.get_child_window_from_id_recursive(ID_OK) {
            let before = ok.win().caption_string();
            if let Some(header) = text_reading(&w, &before) {
                header.set_caption(&self.title);
            }
            ok.set_caption(&self.accept);
        }
    }

    /// Ends the modal with a result of -1.
    fn on_cancel(&self) -> u64 {
        self.base.end_modal(u64::MAX)
    }

    /// Ends the modal with the index of the line picked, or -1 when none is.
    fn on_ok(&self) -> u64 {
        let picked = self.picked().and_then(|i| u64::try_from(i).ok()).unwrap_or(u64::MAX);
        self.base.end_modal(picked)
    }
}
dialog_win_proc!(RestoreBackupDialog);

/// This exists only in Avenue: shows a notification dialog whose title and text are given as they are.
pub fn generic_notification_dialog_text(title: &EngineString, text: &EngineString) {
    let game = ::av_lib::utility::GameServices::get();
    let Some(wm) = av_win::services::wm() else { return };
    let util = game.util();
    let svc = ::av_advisors::n_ui::DialogServices { util, wm: &wm };
    ::av_advisors::n_ui::generic_notification_dialog(&svc, title, text);
}

// --- ImportCityDialog (R8-O0-35) -----------------------------------------------------------

/// Tree view control of the import dialogs, with ID 0x1000.
pub const ID_IMPORT_TREE: u32 = 0x1000;
/// Size buttons of the import dialog: 0x2000 small, 0x2001 medium, 0x2002 large.
pub const ID_IMPORT_SIZE_SMALL: u32 = 0x2000;
/// Icons are loaded as the buffer group `0x46a006b0`, with instance ids `0x1441624a + k`.
pub const IMPORT_ICON_GROUP: u32 = 0x46a0_06b0;
pub const IMPORT_ICON_INSTANCE: u32 = 0x1441_624a;
/// The label for downloaded cities is a localized string, loaded with `LoadString` from the string id `0x6a231eaa`.
pub const IMPORT_LABEL_GROUP: u32 = 0x6a23_1eaa;
pub const IMPORT_LABEL_INSTANCE: u32 = 0x2a8f_9a7d;

/// Each `CityEntry` is 0x38 bytes: the group passed to `add_cities_to_list` at offset 0, the position at offsets 4 and 8, and the save path string at offset 0x10.
#[derive(Default)]
pub struct CityEntry {
    pub group: i32,
    pub x: i32,
    pub y: i32,
    pub path: EngineString,
}

/// ImportCityDialog: the base, the accepted city size, the
/// list of city entries, the entry chosen on OK and the node icons
/// (the parent and the cities; -1 after detach).
#[derive(Default)]
pub struct ImportCityDialog {
    pub base: DialogWinProcBase,
    /// Accepted city size (width and height).
    pub city_size: Cell<(i32, i32)>,
    /// The city entries. The Box gives the stable address that becomes the node's user data.
    pub entries: RefCell<Vec<Box<CityEntry>>>,
    /// The first 12 bytes of the chosen entry.
    pub chosen: Cell<(i32, i32, i32)>,
    /// The path of the chosen entry.
    pub chosen_path: RefCell<EngineString>,
    pub icons: [Cell<i32>; 8],
}

impl ImportCityDialog {
    /// Adds a parent node with the given label and four icons (slots 0 to 3). For each city whose size matches either of the dialog's two size values, it appends a `CityEntry` to the list with the group, the city's position and, only when `with_path` is set, its save path. It also adds a child node named after the city, with its own four icons.
    pub fn add_cities_to_list(
        &self,
        tree: &dyn av_win::controls::tree_view::WinTreeViewInterface,
        cities: &[Rc<dyn RegionalCityInterface>],
        label: &str,
        group: i32,
        with_path: bool,
    ) {
        let parent = tree.insert_node(0, -4, label, 0);
        for i in 0..4 {
            tree.set_node_icon(parent, i.trunc::<u32>(), self.icons[i].get());
        }
        for city in cities {
            let mut name = EngineString::new();
            let (mut w, mut h) = (0, 0);
            city.get_city_size(&mut w, &mut h);
            if (w, h) == self.city_size.get() {
                city.get_city_name(&mut name);
                let mut e = Box::new(CityEntry { group, ..Default::default() });
                city.get_position(&mut e.x, &mut e.y);
                if with_path {
                    city.get_city_save_file_path(&mut e.path);
                }
                let data = &raw const *e as usize;
                self.entries.borrow_mut().push(e);
                let node = tree.insert_node(parent, -3, name.as_str(), data);
                for i in 0..4 {
                    tree.set_node_icon(node, i.trunc::<u32>(), self.icons[4 + i].get());
                }
            }
        }
    }

    /// The entry whose address is the user data `data` (the original reads the pointer directly).
    fn entry_at(&self, entry_addr: usize) -> Option<(i32, i32, i32, String)> {
        let entries = self.entries.borrow();
        let e = entries.iter().find(|e| &raw const ***e as usize == entry_addr)?;
        Some((e.group, e.x, e.y, e.path.as_str().to_string()))
    }

    fn tree(&self) -> Option<WinRef> {
        let w = self.base.window.borrow().clone()?;
        let c = w.get_child_window_from_id_recursive(ID_IMPORT_TREE)?;
        av_win::controls::tree_view::as_tree_view(&*c)?;
        Some(c)
    }
}

/// Dropping releases the path string and clears the city list, then releases the base reference count. The fields would be dropped automatically anyway.
impl Drop for ImportCityDialog {
    fn drop(&mut self) {}
}

impl DialogWinProc for ImportCityDialog {
    fn base(&self) -> &DialogWinProcBase {
        &self.base
    }

    /// Gets the tree control (child 0x1000) from the window and does not null-check it. Reads the active region index and the region count from the nation.
    /// A size of 1, 2 or 4 sets flag 1 on the matching child control (0x2000, 0x2001 or 0x2002).
    /// Icons that are still unset (-1) are loaded from the icon resources 0x1441624a, 0x1441624b and 0x1441624c and copied into the parent and child icon slots.
    /// Each region that is not the active one is initialized before and shut down after its cities are read. Its cities are added under its name and index, without paths.
    /// Finally, the cities in the region download directory are loaded under the label "Downloads" (used if the string fails to load), with group -1 and paths. Each one is shut down afterwards.
    fn on_attach(&self) {
        self.on_attach_with(&|cities, dir| {
            ::av_lib::load_save_help_extra::load_cities_from_directory(cities, dir.as_str())
        });
    }

    /// Does nothing if there is no window, no child control 0x1000, or that control is not a tree view. Otherwise clears the tree's image list and resets all eight icon slots to -1.
    fn on_detach(&self) {
        if self.base.window.borrow().is_none() {
            return;
        }
        let Some(c) = self.tree() else { return };
        use av_win::controls::tree_view::WinTreeViewInterface;
        av_win::controls::tree_view::as_tree_view(&*c).expect("cIGZWinTreeView").clear_image_list();
        for i in &self.icons {
            i.set(-1);
        }
    }

    /// Ends the modal dialog with result 0.
    fn on_cancel(&self) -> u64 {
        self.base.end_modal(0)
    }

    /// Takes the selected tree node. If it is valid and has user data, copies its group, x and y and its path into the result fields and ends the modal with 1. Otherwise ends it with 0.
    /// There is no null check on the tree, and the returned value is the result of the post.
    fn on_ok(&self) -> u64 {
        use av_win::controls::tree_view::WinTreeViewInterface;
        let c = self.tree().expect("cIGZWinTreeView null (the original does not test)");
        let tv = av_win::controls::tree_view::as_tree_view(&*c).expect("cIGZWinTreeView");
        let sel = tv.get_selection();
        if sel != 0 {
            let data = tv.get_node_user_data(sel);
            if data != 0 {
                let e =
                    self.entry_at(data).expect("user data of another dialog (the original reads it like this anyway)");
                self.chosen.set((e.0, e.1, e.2));
                *self.chosen_path.borrow_mut() = EngineString::from_str(&e.3);
                return self.base.end_modal(1);
            }
        }
        self.base.end_modal(0)
    }
}

/// The directory loader the import dialog calls: fills the list of regional cities for a directory.
type CityLoader<'a> = dyn Fn(&mut Vec<Rc<dyn RegionalCityInterface>>, &EngineString) -> bool + 'a;

impl ImportCityDialog {
    /// Runs `gz_on_attach` with the city loader supplied by the caller as `load_cities`. The test uses this to record calls to the region's directory loader.
    pub fn on_attach_with(&self, load_cities: &CityLoader<'_>) {
        let c = self.tree().expect("cIGZWinTreeView null (the original does not test)");
        let tv = av_win::controls::tree_view::as_tree_view(&*c).expect("cIGZWinTreeView");
        let nation = ctx().sc4().get_nation().expect("GetNation");
        let active = nation.get_active_region();
        let count = nation.get_region_count().trunc::<u32>();
        let button = match self.city_size.get().0 {
            1 => Some(ID_IMPORT_SIZE_SMALL),
            2 => Some(ID_IMPORT_SIZE_SMALL + 1),
            4 => Some(ID_IMPORT_SIZE_SMALL + 2),
            _ => None,
        };
        if let Some(id) = button {
            let b = self
                .base
                .win()
                .get_child_window_from_id_recursive(id)
                .expect("child null (the original does not test)");
            b.set_flag(1, true);
        }
        let load_icon = |instance: u32| -> i32 {
            use av_win::controls::tree_view::WinTreeViewInterface;
            let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(0, IMPORT_ICON_GROUP, instance, 1, false);
            let buf = sl
                .buffer
                .clone()
                .map(|g| Rc::new(av_win::graphic_bind::GBuf(g)) as Rc<dyn av_win::draw::BufferInterface>);
            tv.add_image(buf, &framework::math::Rect::default())
        };
        let ic = &self.icons;
        if ic[0].get() == -1 {
            ic[0].set(load_icon(IMPORT_ICON_INSTANCE));
        }
        if ic[1].get() == -1 {
            ic[1].set(load_icon(IMPORT_ICON_INSTANCE + 1));
        }
        if ic[2].get() == -1 {
            ic[2].set(ic[0].get());
        }
        if ic[3].get() == -1 {
            ic[3].set(ic[1].get());
        }
        if ic[4].get() == -1 {
            ic[4].set(load_icon(IMPORT_ICON_INSTANCE + 2));
        }
        for k in 5..8 {
            if ic[k].get() == -1 {
                ic[k].set(ic[4].get());
            }
        }
        let is_active = |r: &Rc<dyn RegionInterface>| {
            active.as_ref().is_some_and(|a| std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(r)))
        };
        let mut i = 0u32;
        while i < count {
            let region = nation.get_region(i).expect("GetRegion null (the original does not test)");
            let other = !is_active(&region);
            if other {
                region.init();
            }
            let mut cities: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
            region.get_all_cities(&mut cities);
            let name = region.get_name();
            self.add_cities_to_list(tv, &cities, name.as_str(), i.cast_signed(), false);
            // The list holds a counted reference on each city.
            for city in cities.drain(..) {
                framework::refcount::release(&*city);
            }
            if other {
                region.shutdown();
            }
            i += 1;
        }
        let mut label = EngineString::new();
        if !::av_lib::sl_string::load_string(&mut label, IMPORT_LABEL_GROUP, IMPORT_LABEL_INSTANCE, None) {
            label = EngineString::from_str("Downloads");
        }
        let dir = EngineString::from_str(nation.get_region_download_directory().as_str());
        let mut cities: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        load_cities(&mut cities, &dir);
        self.add_cities_to_list(tv, &cities, label.as_str(), -1, true);
        for city in &cities {
            city.shutdown();
        }
    }
}
dialog_win_proc!(ImportCityDialog);

#[cfg(test)]
mod generic_notification_tests {
    use super::*;
    use std::cell::Cell;

    /// Stub app answering `GetPopupDialogsEnabled` with false and counting the calls.
    struct App(Cell<u32>);
    impl framework::Object for App {}
    impl av_iface::FakeApplicationInterface for App {
        fn get_popup_dialogs_enabled(&self) -> bool {
            self.0.set(self.0.get() + 1);
            false
        }
    }

    /// The OK notice goes through the generic notification dialog. With popups disabled, it only queries that setting once and returns 0 without creating a window. The missing `ui_script` is not touched.
    #[test]
    fn notification_goes_to_generic_dialog_and_honors_popup_flag() {
        let (_wm, _gs) = av_win::testing::setup(800, 600);
        let app = Rc::new(App(Cell::new(0)));
        ctx().set_app(Some(app.clone() as Rc<dyn av_iface::ApplicationInterface>));
        assert_eq!(generic_notification_dialog(NEW_REGION_CONFLICT_TITLE, NEW_REGION_CONFLICT_TEXT), 0);
        assert_eq!(app.0.get(), 1);
        ctx().set_app(None);
        av_win::services::clear_all();
    }
}

#[cfg(test)]
mod b0286_tests {
    use super::*;

    /// Button ids are kept as they are: OK is compared with -1973708455 and Cancel with -899966618. The layouts' buttons use 0x8a5b9959 and 0xca5b9966.
    #[test]
    fn button_ids_match_the_original() {
        assert_eq!(ID_OK, 0x8a5b_9959);
        assert_eq!(ID_CANCEL, 0xca5b_9966);
    }
}

#[cfg(test)]
mod long_region_name_tests {
    use super::*;
    use av_win::platform::{CanvasEvent, WinEventQueue};
    use std::cell::RefCell;

    #[derive(Default)]
    struct Region;
    impl framework::Object for Region {}
    impl av_iface::FakeRegionInterface for Region {
        fn init(&self) -> bool {
            true
        }
        fn shutdown(&self) -> bool {
            true
        }
        fn set_base_terrain_type(&self, _kind: Region_eBaseTerrainType) {}
    }

    #[derive(Default)]
    struct Nation {
        added: RefCell<Vec<String>>,
    }
    impl framework::Object for Nation {}
    impl av_iface::FakeNationInterface for Nation {
        fn get_region_count(&self) -> u64 {
            0
        }
        fn add_new_region(&self, name: &EngineString) -> i32 {
            self.added.borrow_mut().push(name.as_str().to_string());
            3
        }
        fn get_region(&self, _index: u32) -> Option<Rc<dyn av_iface::RegionInterface>> {
            Some(Rc::new(Region))
        }
    }

    struct App(Rc<Nation>);
    impl framework::Object for App {}
    impl av_iface::FakeApplicationInterface for App {
        fn get_nation(&self) -> Option<Rc<dyn av_iface::NationInterface>> {
            Some(self.0.clone())
        }
    }

    /// OK with a name of 23 bytes or more creates the region once, asks the modal to end with the
    /// new region's index and reports success, exactly like a short name.
    #[test]
    fn long_region_name_creates_the_region_and_closes_the_dialog() {
        let (wm, _gs) = av_win::testing::setup(800, 600);
        let (queue, _sender) = WinEventQueue::new();
        wm.set_canvas(Some(queue.clone()));
        let nation = Rc::new(Nation::default());
        ctx().set_app(Some(Rc::new(App(nation.clone())) as Rc<dyn av_iface::ApplicationInterface>));

        for name in ["Short", "A region name well past twenty-three bytes"] {
            let window: WinRef = av_win::controls::r#gen::WinGen::new();
            window.set_window_manager(Some(&wm));
            let edit: WinRef = av_win::controls::r#gen::WinGen::new();
            edit.set_id(ID_NAME_EDIT);
            edit.set_caption(name);
            let option: WinRef = av_win::controls::btn::WinBtn::new();
            option.set_id(ID_OPTION_B);
            assert!(window.child_add(&edit) && window.child_add(&option));
            let dialog = NewRegionDialog::default();
            dialog.base.window.replace(Some(window.clone()));
            while queue.pop().is_some() {}

            assert_eq!(dialog.on_ok(), 1, "{name}");
            assert_eq!(nation.added.borrow_mut().pop().as_deref(), Some(name));
            let posted = std::iter::from_fn(|| queue.pop()).find_map(|event| match event {
                CanvasEvent::Private { data1, data2, .. } if data1 == window.win().handle() => Some(data2),
                _ => None,
            });
            assert_eq!(posted, Some(3), "end of modal for {name}");
        }

        ctx().set_app(None);
        av_win::services::clear_all();
    }
}
