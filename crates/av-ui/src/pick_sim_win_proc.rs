//! Dialog for picking a `MySim` (face, name, gender and sign) among the models of the `MySim` pool, 21 per page, with 6 page buttons.
//! The window generator is a `WinRef`, and `AsWin` returns the window itself.
//! The sim order is a Vec<u32>.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use ::av_lib::sl_buffer::SLBuffer;
use ::av_lib::sl_string::SLString;
use av_iface::*;
use av_win::Message;
use av_win::controls::bmp::as_bmp;
use av_win::controls::combo::{WinComboInterface, as_combo};
use av_win::controls::text_edit::{WinTextEditInterface, as_text_edit};
use av_win::flags::VISIBLE;
use av_win::graphic_bind::GBuf;
use av_win::ids::{IID_IGZWINBMP, IID_IGZWINCOMBO, IID_IGZWINTEXTEDIT};
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// A `MySim` template, 96 bytes.
pub type MySimTemplate = MySimPoolMySimTemplate;

/// Templates shown per page.
pub const SIMS_PER_PAGE: u32 = 21;
/// The image buttons for the `MySims`: 0x12340000 + i.
pub const ID_SIM_IMAGE_BASE: u32 = 0x1234_0000;
/// The big image of the chosen `MySim`.
pub const ID_PICKED_IMAGE: u32 = 0x1234_0015;
/// The 6 page buttons: 0x12345000 + i (normal) and 0x12345100 + i (selected).
pub const ID_PAGE_BUTTON_BASE: u32 = 0x1234_5000;
pub const ID_PAGE_BUTTON_SELECTED_BASE: u32 = 0x1234_5100;
/// Scroll back and forward buttons.
pub const ID_SCROLL_BACK: u32 = 0x2a24_3dfa;
pub const ID_SCROLL_FORWARD: u32 = 0xca24_3e04;
/// Name (text edit), gender (text) and sign (combo).
pub const ID_NAME_EDIT: u32 = 0x8a24_3f1f;
pub const ID_GENDER_TEXT: u32 = 0xea24_3f57;
pub const ID_SIGN_COMBO: u32 = 0xaa24_3f5e;
/// Group and instances of the gender's LTEXT.
pub const GENDER_STRING_GROUP: u32 = 0xea23_1e96;
pub const GENDER_STRING_FEMALE: u32 = 0x8a57_9224;
pub const GENDER_STRING_MALE: u32 = 0x8a57_920a;
/// Group of the PNG of the models' faces with id (cSLBuffer(0, 0x46a006b0, id, 1, false)).
pub const SIM_IMAGE_GROUP: u32 = 0x46a0_06b0;
/// BufferColorType of the faces: 1 from the resource, 8 from The Sims' file.
pub const COLOR_TYPE_RESOURCE: u32 = 1;
pub const COLOR_TYPE_FILE: u32 = 8;
/// Type of the message that the tick posts to itself.
pub const MSG_TICK_SELF: u32 = <msg::TickSelf as MessageId>::ID;
/// IIDs for the message-target-2 and win-proc interfaces, which `query_interface` answers.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// The dialog's script and instance: {0, 0x96a006b0, 0x0a243d80}, id 0x6a243d9e.
pub const DIALOG_INSTANCE: u32 = 0x0a24_3d80;
pub const DIALOG_ID: u32 = 0x6a24_3d9e;
/// The import help/result window (hidden at init, shown on import) and the button that closes it.
pub const ID_IMPORT_HELP: u32 = 0x6a24_3d9f;
pub const ID_IMPORT_HELP_OK: u32 = 0xea57_da77;
/// The biography text edit, limited to 2048 characters at init.
pub const ID_BIO_EDIT: u32 = 0x8a24_3f6e;
/// The change button, enabled when the name is valid; it triggers move-in.
pub const ID_MOVE_IN: u32 = 0xca24_3e0c;
/// The texts showing '#' after importing.
pub const ID_IMPORTED_COUNT: u32 = 0x8a9f_f482;
pub const ID_TOTAL_COUNT: u32 = 0x8a9f_f484;
/// The 12 signs of the combo: LTEXT group {0x6a231eaa, instance}.
pub const SIGN_STRING_GROUP: u32 = 0x6a23_1eaa;
pub const SIGN_STRINGS: [u32; 12] = [
    0xea82_2e90,
    0xca82_2e93,
    0xca82_2e97,
    0xaa82_2e9b,
    0xca82_2ea4,
    0xaa82_2ea8,
    0xca82_2eac,
    0xca82_2eaf,
    0xca82_2eb3,
    0x6a82_2eb6,
    0x6a82_2eb9,
    0xea82_2ebd,
];
/// Click IDs handled in the window-proc message dispatch, compared as 64-bit values.
pub const ID_SORT_GENDER: u64 = 0x0a24_3dda;
pub const ID_CANCEL: u64 = 0x0a24_3dd1;
pub const ID_SORT_SIGN: u64 = 0x4a24_3de9;
pub const ID_SORT_NAME: u64 = 0x4a24_3df1;
pub const ID_IMPORT: u64 = 0x2a24_3df9;
/// The 21 faces.
pub const HEAD_BUTTONS: [u32; 21] = [
    0xaa24_3e23,
    0xaa24_3e2d,
    0x6a24_3e35,
    0xea24_3e3d,
    0x0a24_3e45,
    0x6a24_3e4e,
    0x2a24_3e56,
    0x8a24_3e6c,
    0x2a24_3f85,
    0xea24_3eb9,
    0x6a24_3ec1,
    0x8a24_3ec9,
    0xca24_3ed1,
    0x8a24_3edb,
    0xaa24_3ee2,
    0x2a24_3eec,
    0xca24_3ef3,
    0x6a24_3efe,
    0x8a24_3f08,
    0xaa24_3f10,
    0x6a24_3f17,
];
/// Message types and codes.
pub const MSG_TEXT_CHANGED: u32 = 0x9b15_52d8;
pub const MSG_CONTROL_NOTIFY: u32 = 3;
pub const NOTIFY_BUTTON_CLICK: u64 = 0x2872_59f6;
/// Posted to the window manager as an `END_MODAL` message.
pub const MSG_END_MODAL: u32 = 15;
/// Window flag value 2, meaning enabled.
const FLAG_ENABLED: u32 = 2;
/// Virtual-key code for Control, checked for whether it is held down.
const KEY_CONTROL: u32 = 17;

/// Plain-data state of the pick-sim dialog (everything except the window, pool and message handles).
#[derive(Default)]
pub struct PickSimState {
    /// Reference count.
    pub ref_count: u32,
    /// The indices of the models, in the order shown.
    pub order: Vec<u32>,
    /// The position (in `order`) of the chosen model.
    pub picked: u32,
    /// The chosen one's gender (true = male).
    pub is_male: bool,
    /// The id of the chosen template (0 = face from a file).
    pub picked_id: i32,
    pub modal_active: bool,
    /// The face file of the chosen one without id.
    pub picked_file: EngineString,
    /// The first template of the page.
    pub first: u32,
    /// The number of templates.
    pub count: u32,
    /// The first page button shown.
    pub page_scroll: u32,
    /// The current page.
    pub page: u32,
    /// The `MySim` templates, in a vector.
    pub templates: Vec<MySimTemplate>,
    /// The constructor's argument.
    pub ctor_arg: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<PickSimState>();
};

/// The pick-sim window procedure. It holds the dialog, the list of templates and the chosen
/// result.
pub struct PickSimWinProc {
    pub me: Weak<Self>,
    /// Plain-data state; never borrowed across window, pool or message-server calls.
    pub st: RefCell<PickSimState>,
    /// The dialog window.
    pub win: RefCell<Option<WinRef>>,
    /// The sim pool.
    pub pool: RefCell<Option<Rc<dyn MySimPoolInterface>>>,
    /// The `TickSelf` message.
    pub tick_msg: RefCell<Option<MessageRef>>,
}

impl PickSimWinProc {
    /// Constructor: count 0, gender 1, other fields zeroed, and the argument stored in a trailing field.
    pub fn new(ctor_arg: u32) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(PickSimState { is_male: true, ctor_arg, ..Default::default() }),
            win: RefCell::new(None),
            pool: RefCell::new(None),
            tick_msg: RefCell::new(None),
        })
    }

    /// Returns the parent window of the dialog. The dialog must be set, and the parent must
    ///     exist.
    fn dialog_parent(&self) -> WinRef {
        let dlg = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        dlg.get_parent_win().expect("GetParentWin null (the original does not test)")
    }

    /// The face of a template: without id, the file `GetMySimDirectory + bitmap` (color type 8); with
    /// id, the resource {0, 0x46a006b0, id} (color type 1). Common to `SetupPickSims` and `PickHead`.
    fn template_image(&self, index: u32) -> SLBuffer {
        let (id, file) = {
            let t = &self.st.borrow().templates[index as usize];
            (t.id, if t.id == 0 { Some(t.bitmap_file.as_str().to_owned()) } else { None })
        };
        match file {
            Some(file) => {
                let mut path = EngineString::new();
                ctx().sc4().get_my_sim_directory(&mut path);
                path.append(&file);
                SLBuffer::from_path(&path, COLOR_TYPE_FILE, false)
            }
            None => SLBuffer::from_ids(0, SIM_IMAGE_GROUP, id, COLOR_TYPE_RESOURCE, false),
        }
    }

    /// Finds the child bitmap control with the given id and, if it exists, sets its image
    ///     to the buffer.
    fn set_image(parent: &WinRef, id: u32, buf: &SLBuffer) {
        if let Some(w) = parent.get_child_as_recursive(id, IID_IGZWINBMP)
            && let Some(b) = as_bmp(&*w)
        {
            // GBuf: the graphic's BufferInterface seen as av_win's (the same object in the original).
            b.set_bmp(buf.buffer.clone().map(|g| Rc::new(GBuf(g)) as Rc<dyn av_win::draw::BufferInterface>));
        }
    }

    /// Shows the 6 page buttons: the current page uses the selected style and the others use the normal style, numbered by page; the selected-style buttons are hidden.
    /// Shows scroll-back if the page is not 0, and scroll-forward while 21 * page + 105 is less than the model count.
    /// Hides, from last to first, the buttons beyond the number of models (count <= 105, 84, 63, 42, 21).
    /// Comparisons are unsigned 32-bit.
    /// Only the caption update checks for a missing control; the flag update does not.
    /// Page numbers are formatted in full, whatever their length.
    pub fn set_scroll_buttons(&self) {
        let w = self.dialog_parent();
        let child =
            |id: u32| w.get_child_window_from_id_recursive(id).expect("window null (the original does not test)");
        for i in 0..6 {
            child(ID_PAGE_BUTTON_SELECTED_BASE + i).set_flag(VISIBLE, false);
        }
        for i in 0..6 {
            child(ID_PAGE_BUTTON_BASE + i).set_flag(VISIBLE, true);
        }
        for i in 0..6u32 {
            let label = || itoa_10(self.st.borrow().page_scroll.wrapping_add(i).wrapping_add(1).cast_signed());
            if let Some(b) = w.get_child_window_from_id_recursive(ID_PAGE_BUTTON_BASE + i) {
                b.set_caption(&label());
            }
            if self.st.borrow().page_scroll.wrapping_add(i) == self.st.borrow().page {
                child(ID_PAGE_BUTTON_SELECTED_BASE + i).set_flag(VISIBLE, true);
                child(ID_PAGE_BUTTON_BASE + i).set_flag(VISIBLE, false);
                if let Some(b) = w.get_child_window_from_id_recursive(ID_PAGE_BUTTON_SELECTED_BASE + i) {
                    b.set_caption(&label());
                }
            }
        }
        let scroll = self.st.borrow().page_scroll;
        let count = self.st.borrow().count;
        child(ID_SCROLL_BACK).set_flag(VISIBLE, scroll != 0);
        // Scroll-forward is shown while 21 * page_scroll + 105 is less than the model count (wrapping arithmetic).
        child(ID_SCROLL_FORWARD).set_flag(VISIBLE, scroll.wrapping_mul(21).wrapping_add(105) < count);
        for k in (1..=5u32).rev() {
            if count > SIMS_PER_PAGE * k {
                break;
            }
            child(ID_PAGE_BUTTON_BASE + k).set_flag(VISIBLE, false);
            child(ID_PAGE_BUTTON_SELECTED_BASE + k).set_flag(VISIBLE, false);
        }
    }

    /// Sets up a page of models: clamps the start to count - 21, or to 0 when there are up to 20 models.
    /// Puts the face of each model on the page on button `ID_SIM_IMAGE_BASE` + i, calling `set_scroll_buttons` each time.
    /// The model index is the signed start plus i.
    pub fn setup_pick_sims(&self, start: u32) {
        let mut a2 = start;
        let mut end = self.st.borrow().count;
        let last = end.wrapping_sub(SIMS_PER_PAGE);
        if last < a2 {
            self.st.borrow_mut().first = last;
            a2 = last;
        }
        if end < SIMS_PER_PAGE {
            self.st.borrow_mut().first = 0;
            a2 = 0;
        } else {
            end = a2.wrapping_add(SIMS_PER_PAGE);
        }
        if a2 >= end {
            return;
        }
        let mut i: u32 = 0;
        loop {
            let parent = self.dialog_parent();
            let pos = (i64::from(a2.cast_signed()) + i64::from(i)).wrap::<usize>();
            let index = self.st.borrow().order[pos];
            let buf = self.template_image(index);
            Self::set_image(&parent, ID_SIM_IMAGE_BASE.wrapping_add(i), &buf);
            drop(buf);
            self.set_scroll_buttons();
            i += 1;
            if end <= i.wrapping_add(a2) {
                break;
            }
        }
    }

    /// Makes model first + a2 the chosen one: its face goes to the big picked-image button and its id is stored (without an id, the file is stored instead).
    /// Its name goes to the name edit (`SetText` with false, no formatting change).
    /// Its gender text (one of two LTEXT instances) goes into the gender caption without a null check, and into the stored gender.
    /// Its sign is selected in the combo (`SetSelection` with false), and the position is stored.
    pub fn pick_head(&self, offset: u32) {
        let pos = self.st.borrow().first.wrapping_add(offset);
        let parent = self.dialog_parent();
        let index = self.st.borrow().order[pos as usize];
        let buf = self.template_image(index);
        Self::set_image(&parent, ID_PICKED_IMAGE, &buf);
        drop(buf);

        let index = self.st.borrow().order[pos as usize];
        let id = self.st.borrow().templates[index as usize].id.cast_signed();
        self.st.borrow_mut().picked_id = id;
        if id == 0 {
            let mut st = self.st.borrow_mut();
            let st = &mut *st;
            st.picked_file.copy_from(&st.templates[index as usize].bitmap_file);
        }
        if let Some(w) = parent.get_child_as_recursive(ID_NAME_EDIT, IID_IGZWINTEXTEDIT)
            && let Some(e) = as_text_edit(&*w)
        {
            let name = self.st.borrow().templates[index as usize].name.as_str().to_owned();
            e.set_text_string(&name, false);
        }
        let gender = parent
            .get_child_window_from_id_recursive(ID_GENDER_TEXT)
            .expect("window null (the original does not test)");
        let male = self.st.borrow().templates[self.st.borrow().order[pos as usize] as usize].is_male;
        let text =
            SLString::from_ids(GENDER_STRING_GROUP, if male { GENDER_STRING_MALE } else { GENDER_STRING_FEMALE }, true);
        gender.set_caption(text.string.as_str());
        self.st.borrow_mut().is_male = male;
        if let Some(w) = parent.get_child_as_recursive(ID_SIGN_COMBO, IID_IGZWINCOMBO)
            && let Some(c) = as_combo(&*w)
        {
            // The sign is read as an unsigned byte from the template.
            let sign = self.st.borrow().templates[self.st.borrow().order[pos as usize] as usize].sign;
            c.set_selection(i32::from(sign), false);
        }
        self.st.borrow_mut().picked = pos;
    }

    /// Creates the message once and posts it to the window itself via the message service.
    /// The message service is not checked before use.
    pub fn tick_self(&self) -> bool {
        if self.tick_msg.borrow().is_none() {
            *self.tick_msg.borrow_mut() = Some(msg::make::<msg::TickSelf>(&msg::TickSelf::default()));
        }
        let msg = self.tick_msg.borrow().clone().expect("+0xa0");
        let ms2: Rc<dyn MessageServer2Interface> = ctx().ms2();
        let target: TargetRef = self.me.upgrade().expect("this");
        ms2.general_message_post_to_target(&msg, &target)
    }

    /// Answers the message-target-2 interface (0x452294aa) and the win-proc interface (0x22e85d8e).
    /// Otherwise falls back to the base unknown interface (1).
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC || iid == 1
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let mut st = self.st.borrow_mut();
        st.ref_count = st.ref_count.wrapping_add(1);
        st.ref_count
    }

    /// Decrements the reference count; the object is freed when the last Rc is dropped rather than at zero here.
    pub fn release(&self) -> u32 {
        let n = self.st.borrow().ref_count.saturating_sub(1);
        self.st.borrow_mut().ref_count = n;
        n
    }

    /// Returns the dialog window. The dialog must be set.
    fn dialog(&self) -> WinRef {
        self.win.borrow().clone().expect("this+0x20 null (the original does not test)")
    }

    /// If modal, posts an `END_MODAL` message to the window manager, then destroys the
    ///     dialog window.
    /// Shared by Shutdown, `EndDialog` and `MoveIn`.
    fn end_modal_and_destroy(&self) -> bool {
        if self.st.borrow().modal_active {
            let wm = av_win::services::wm().expect("RZ::WM()");
            wm.win_msg_post(MSG_END_MODAL, self.dialog().win().handle(), 0);
            self.st.borrow_mut().modal_active = false;
        }
        let dlg = self.dialog();
        match dlg.get_window_manager() {
            Some(wm) => wm.destroy_window(&dlg),
            None => false,
        }
    }

    /// Initialises the dialog: keeps the focus, creates the dialog window and sets this as its message proc.
    /// In the dialog's parent: hides the import help window (no null check), limits the name to 128 and the biography to 2048 characters, and sends the notify message to the dialog (no check).
    /// Gives the sign combo the 12 sign texts (with argument -2).
    /// Creates the `MySim` pool, reads the models and the identity order.
    /// Enables the import button if The Sims is installed.
    /// Sets up the first page, picks the first model, sets the scroll buttons and ticks once.
    /// Sets the modal flag to 1 and runs the modal dialog with the game auto-paused, restoring and saving the window location around it.
    /// Gives the focus back if the window is still valid. Returns 0.
    pub fn init(&self) -> u32 {
        let wm = av_win::services::wm().expect("RZ::WM()");
        let focus = wm.get_focus();
        drop(self.win.borrow_mut().take());
        let created = create_window_from_script(DIALOG_INSTANCE, DIALOG_ID);
        let ok = created.is_some();
        *self.win.borrow_mut() = created;
        if ok {
            let w = self.dialog();
            let proc: Rc<dyn WinProcInterface> = self.me.upgrade().expect("this");
            av_win::controls::r#gen::as_win_gen(&*w).expect("cIGZWinGen").set_win_proc(Some(proc));
        }
        let dlg = self.dialog();
        let parent = dlg.get_parent_win().expect("GetParentWin null (the original does not test)");
        self.dialog_parent()
            .get_child_window_from_id_recursive(ID_IMPORT_HELP)
            .expect("window null (the original does not test)")
            .set_flag(VISIBLE, false);
        for (id, max) in [(ID_NAME_EDIT, 128), (ID_BIO_EDIT, 2048)] {
            if let Some(w) = parent.get_child_as_recursive(id, IID_IGZWINTEXTEDIT)
                && let Some(e) = as_text_edit(&*w)
            {
                e.set_maximum_text_to_allow(max);
            }
        }
        parent
            .get_child_window_from_id_recursive(ID_IMPORT_HELP_OK)
            .expect("window null (the original does not test)")
            .set_notification_target(Some(&dlg));
        if let Some(w) = parent.get_child_as_recursive(ID_SIGN_COMBO, IID_IGZWINCOMBO)
            && let Some(c) = as_combo(&*w)
        {
            c.remove_all_strings();
            for inst in SIGN_STRINGS {
                let text = SLString::from_ids(SIGN_STRING_GROUP, inst, true);
                c.insert_string(text.string.as_str(), -2);
            }
        }
        let pool: Rc<dyn MySimPoolInterface> = ::av_advisors::my_sim_pool::MySimPool::new();
        *self.pool.borrow_mut() = Some(pool.clone());
        let mut templates = Vec::new();
        pool.get_my_sim_templates(&mut templates);
        self.st.borrow_mut().templates = templates;
        self.reset_order();
        if let Some(b) = dlg.get_child_window_from_id_recursive(ID_IMPORT.trunc::<u32>()) {
            b.set_flag(FLAG_ENABLED, pool.find_the_sims_installation());
        }
        let first = self.st.borrow().first;
        self.setup_pick_sims(first);
        self.pick_head(0);
        self.set_scroll_buttons();
        self.tick_self();
        self.st.borrow_mut().modal_active = true;
        {
            let _pause = ::av_lib::utility::GameAutoPause::new(false, true, true, true);
            let saver = ctx().win_location_saver();
            saver.restore_window_location(Some(&dlg), true);
            wm.do_modal_win(&dlg);
            saver.save_window_location(Some(&dlg));
        }
        if wm.is_window_valid(focus.as_ref()) {
            wm.set_focus(focus.as_ref());
        }
        0
    }

    /// Resets the order to the identity permutation 0..count, where count is the number of templates.
    fn reset_order(&self) {
        let n = self.st.borrow().templates.len().trunc::<u32>();
        self.st.borrow_mut().count = n;
        self.st.borrow_mut().order = (0..n).collect();
    }

    /// Adds a reference, ends the modal and destroys the window as `end_dialog` does, and releases the dialog.
    /// Empties the models, drops the pool and the order, and returns the result of release.
    pub fn shutdown(&self) -> u32 {
        self.add_ref();
        self.end_modal_and_destroy();
        drop(self.win.borrow_mut().take());
        self.st.borrow_mut().templates.clear();
        drop(self.pool.borrow_mut().take());
        self.st.borrow_mut().order = Vec::new();
        self.release()
    }

    /// Without the dialog or without the name's text edit, returns true.
    /// Otherwise the change button is enabled without a null check if the name has a byte of 33 or more, and that is the result.
    pub fn validate_text(&self) -> bool {
        let Some(dlg) = self.win.borrow().clone() else { return true };
        let Some(w) = dlg.get_child_as_recursive(ID_NAME_EDIT, IID_IGZWINTEXTEDIT) else { return true };
        let Some(e) = as_text_edit(&*w) else { return true };
        let ok = dlg.get_child_window_from_id_recursive(ID_MOVE_IN).expect("window null (the original does not test)");
        let text = e.get_text_string();
        let r = text.as_bytes().iter().any(|&b| b >= 33);
        ok.set_flag(FLAG_ENABLED, r);
        r
    }

    /// Ends the modal run if the modal flag is set, clearing the flag, and destroys the window via the window manager.
    /// Without a manager, returns false.
    pub fn end_dialog(&self) -> bool {
        self.end_modal_and_destroy()
    }

    /// The name is read from the name edit, the biography from the bio edit, and the sign from the combo's selection.
    /// These go to the city's `MySim` agent simulator's move-in, then the dialog closes as `end_dialog` does.
    /// Without the combo, the sign passed is the biography's size, or 0 if there is none.
    pub fn move_in(&self) {
        let mut name = EngineString::new();
        let mut bio = EngineString::new();
        let parent = self.dialog_parent();
        let mut sign: u8 = 0;
        if let Some(w) = parent.get_child_as_recursive(ID_NAME_EDIT, IID_IGZWINTEXTEDIT)
            && let Some(e) = as_text_edit(&*w)
        {
            name = EngineString::from_str(&c_string(&e.get_text()));
        }
        if let Some(w) = parent.get_child_as_recursive(ID_BIO_EDIT, IID_IGZWINTEXTEDIT)
            && let Some(e) = as_text_edit(&*w)
        {
            let t = c_string(&e.get_text());
            sign = t.len().trunc::<u8>();
            bio = EngineString::from_str(&t);
        }
        if let Some(w) = parent.get_child_as_recursive(ID_SIGN_COMBO, IID_IGZWINCOMBO)
            && let Some(c) = as_combo(&*w)
        {
            sign = c.get_selection().trunc::<u8>();
        }
        if let Some(city) = ctx().try_city()
            && let Some(sim) = city.get_my_sim_agent_simulator()
        {
            let mut file = EngineString::new();
            let (is_male, picked_id, ctor_arg) = {
                let st = self.st.borrow();
                file.copy_from(&st.picked_file);
                (st.is_male, st.picked_id, st.ctor_arg)
            };
            sim.move_in(
                &mut name,
                is_male,
                sign,
                &mut bio,
                picked_id.cast_unsigned(),
                &mut file,
                ctor_arg.trunc::<u8>(),
            );
            self.st.borrow_mut().picked_file.copy_from(&file);
        }
        self.end_modal_and_destroy();
    }

    /// Sorts the order by gender, then sets up the page again at the current start.
    pub fn sort_by_gender(&self, male_first: bool) {
        {
            let mut st = self.st.borrow_mut();
            let st = &mut *st;
            sort_by_gender_order(&st.templates, st.count, &mut st.order, male_first);
        }
        let first = self.st.borrow().first;
        self.setup_pick_sims(first);
    }

    /// Sorts the order by sign, then sets up the page again at the current start.
    pub fn sort_by_sign(&self, ascending: bool) {
        {
            let mut st = self.st.borrow_mut();
            let st = &mut *st;
            sort_by_sign_order(&st.templates, st.count, &mut st.order, ascending);
        }
        let first = self.st.borrow().first;
        self.setup_pick_sims(first);
    }

    /// Bubble-sorts the sim order by name, comparing with the language utility's string comparison, then calls `SetupPickSims`.
    pub fn sort_by_name(&self, ascending: bool) {
        let lu = language_utility();
        {
            let mut st = self.st.borrow_mut();
            let st = &mut *st;
            sort_by_name_order(&st.templates, st.count, &mut st.order, ascending, &|a, b| {
                lu.compare_strings(a.as_str(), b.as_str(), false)
            });
        }
        let first = self.st.borrow().first;
        self.setup_pick_sims(first);
    }

    /// Only messages for the dialog itself are handled; the window's flag is not checked.
    /// A text-changed message calls `ValidateText` and returns false.
    /// Clicks are dispatched by the 64-bit control id. Page buttons select the face page `page_scroll+k` and set the two page-offset fields to `21*(page_scroll+k)` and `page_scroll+k`, then call `SetupPickSims`. Gender, name and sign buttons are handled next; Ctrl inverts the sign toggle. Scroll buttons adjust the scroll position and call `SetScrollButtons`. The import button runs the import flow. The close-help button closes help. The cancel button ends the dialog with true, and the change button moves in with true.
    /// Otherwise, all 21 face slots whose id matches call `PickHead` with no early exit, and the message returns false.
    pub fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        if self.dialog().win().handle() != win.win().handle() {
            return false;
        }
        if msg.msg_type == MSG_TEXT_CHANGED {
            self.validate_text();
            return false;
        }
        if msg.msg_type != MSG_CONTROL_NOTIFY || msg.p1 != NOTIFY_BUTTON_CLICK {
            return false;
        }
        let id = msg.p2;
        let scroll_buttons = match id {
            0x1234_5000..=0x1234_5005 => {
                let k = (id - 0x1234_5000).trunc::<u32>();
                let f70 = self.st.borrow().page_scroll;
                self.st.borrow_mut().first = f70.wrapping_mul(21).wrapping_add(21 * k);
                self.st.borrow_mut().page = f70.wrapping_add(k);
                let first = self.st.borrow().first;
                self.setup_pick_sims(first);
                false
            }
            ID_SORT_GENDER => {
                self.sort_by_gender(!is_key_down_now_static(KEY_CONTROL));
                false
            }
            ID_CANCEL => {
                self.end_dialog();
                return true;
            }
            ID_SORT_SIGN => {
                self.sort_by_sign(!is_key_down_now_static(KEY_CONTROL));
                false
            }
            ID_IMPORT => {
                self.import();
                true
            }
            id if id == u64::from(ID_SCROLL_BACK) => {
                if self.st.borrow().page_scroll != 0 {
                    self.st.borrow_mut().page_scroll -= 1;
                }
                true
            }
            ID_SORT_NAME => {
                self.sort_by_name(!is_key_down_now_static(KEY_CONTROL));
                false
            }
            id if id == u64::from(ID_SCROLL_FORWARD) => {
                {
                    let mut st = self.st.borrow_mut();
                    st.page_scroll = st.page_scroll.wrapping_add(1);
                }
                true
            }
            id if id == u64::from(ID_MOVE_IN) => {
                self.move_in();
                return true;
            }
            id if id == u64::from(ID_IMPORT_HELP_OK) => {
                let w = self
                    .dialog_parent()
                    .get_child_window_from_id_recursive(ID_IMPORT_HELP)
                    .expect("window null (the original does not test)");
                let wm = av_win::services::wm().expect("RZ::WM()");
                wm.win_msg_post(MSG_END_MODAL, w.win().handle(), 0);
                w.set_flag(VISIBLE, false);
                false
            }
            _ => false,
        };
        if scroll_buttons {
            self.set_scroll_buttons();
        }
        for (i, &b) in HEAD_BUTTONS.iter().enumerate() {
            if msg.p2 == u64::from(b) {
                self.pick_head(i.trunc::<u32>());
            }
        }
        false
    }

    /// Import reloads the model list and calls `Import` with the count.
    /// If anything was imported, it reloads the list and sets the total. The first '#' placeholder in the caption becomes the imported count, and the second becomes the total minus the previous count, when the window exists.
    /// It then shows the result dialog unconditionally and runs it modally with the dialog's manager, saving focus and restoring it afterward if still valid.
    /// Finally it repeats the refresh call.
    fn import(&self) {
        let dlg = self.dialog();
        let wm = dlg.get_window_manager().expect("GetWindowManager null (the original does not test)");
        let pool = self.pool.borrow().clone().expect("+0x78 null (the original does not test)");
        let mut templates = Vec::new();
        pool.get_my_sim_templates(&mut templates);
        self.st.borrow_mut().templates = templates;
        let before = self.st.borrow().templates.len().trunc::<u32>();
        let mut n: u32 = 0;
        if !pool.import(&mut n) {
            return;
        }
        let parent = dlg.get_parent_win().expect("GetParentWin null (the original does not test)");
        let mut templates = Vec::new();
        pool.get_my_sim_templates(&mut templates);
        {
            let mut st = self.st.borrow_mut();
            st.count = templates.len().trunc::<u32>();
            st.templates = templates;
        }
        let total = self.st.borrow().count.wrapping_sub(before);
        for (id, value) in [(ID_IMPORTED_COUNT, i64::from(n)), (ID_TOTAL_COUNT, i64::from(total))] {
            if let Some(w) = parent.get_child_window_from_id_recursive(id) {
                let mut s = EngineString::from_str(&w.get_caption());
                insert_number_into_string(&mut s, value);
                w.set_caption(s.as_str());
            }
        }
        let help = parent
            .get_child_window_from_id_recursive(ID_IMPORT_HELP)
            .expect("window null (the original does not test)");
        help.set_flag(VISIBLE, true);
        let focus = wm.get_focus();
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&help), true);
        wm.do_modal_win(&help);
        saver.save_window_location(Some(&help));
        if wm.is_window_valid(focus.as_ref()) {
            wm.set_focus(focus.as_ref());
        }
        self.reset_order();
    }

    /// On the `TickSelf` message, calls `ValidateText` and `TickSelf`. Always returns true.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        if msg.get_type() != MSG_TICK_SELF {
            return true;
        }
        self.validate_text();
        self.tick_self();
        true
    }
}

impl MessageTarget2Interface for PickSimWinProc {
    fn do_message(&self, msg: &MessageRef) -> bool {
        PickSimWinProc::do_message(self, msg)
    }
}

impl Drop for PickSimWinProc {
    /// Destructor: releases the models' vector, the name string and the dialog window, in that order. The remaining fields are released by `Shutdown`.
    fn drop(&mut self) {
        drop(self.tick_msg.get_mut().take());
        self.st.get_mut().templates.clear();
        self.st.get_mut().picked_file = EngineString::new();
        drop(self.win.get_mut().take());
    }
}

/// Formats the value as signed decimal, with '-' for negatives.
fn itoa_10(v: i32) -> String {
    format!("{v}")
}

impl WinProcInterface for PickSimWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        PickSimWinProc::query_interface(self, iid)
    }
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        PickSimWinProc::do_win_proc_message(self, win, msg)
    }
}

/// The text up to the first NUL byte.
fn c_string(b: &[u8]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).into_owned()
}

/// Reports whether the key is currently held down, according to the window manager's keyboard state.
fn is_key_down_now_static(key: u32) -> bool {
    av_win::services::wm().is_some_and(|m| m.keyboard().is_key_down_now(key))
}

/// Ordering by gender: when count is nonzero, entries whose gender differs from `a2` come first, then entries equal to `a2`. Each group is in ascending index order.
pub fn sort_by_gender_order(t: &[MySimTemplate], count: u32, order: &mut [u32], male_first: bool) {
    if count == 0 {
        return;
    }
    let mut k = 0usize;
    for pass_eq in [false, true] {
        for i in 0..count {
            if (t[i as usize].is_male == male_first) == pass_eq {
                order[k] = i;
                k += 1;
            }
        }
    }
}

/// Ordering by sign. If `a2` is false, signs run from 11 down to 0, and within each sign the indices run from count-1 down to 0. If `a2` is true, signs run from 0 up to 11 with indices ascending, compared unsigned against count.
pub fn sort_by_sign_order(t: &[MySimTemplate], count: u32, order: &mut [u32], ascending: bool) {
    let mut k = 0usize;
    if ascending {
        for sign in 0..12u8 {
            for i in 0..count {
                if t[i as usize].sign == sign {
                    order[k] = i;
                    k += 1;
                }
            }
        }
    } else {
        for sign in (0..=11u8).rev() {
            let mut i = count.wrapping_sub(1).cast_signed();
            while i >= 0 {
                if t[i.wrap::<usize>()].sign == sign {
                    order[k] = i.cast_unsigned();
                    k += 1;
                }
                i -= 1;
            }
        }
    }
}

/// Bubble sort: for n from count down to 2, and i from 1 to n-1, compare the names at `o[i]` and `o[i-1]`. Swap when the result is > 0 (`a2` false) or < 0 (`a2` true).
pub fn sort_by_name_order(
    t: &[MySimTemplate],
    count: u32,
    order: &mut [u32],
    ascending: bool,
    cmp: &dyn Fn(&EngineString, &EngineString) -> i32,
) {
    let mut n = count.cast_signed();
    while n >= 2 {
        let mut i = 1usize;
        loop {
            let r = cmp(&t[order[i] as usize].name, &t[order[i - 1] as usize].name);
            if (!ascending && r > 0) || (ascending && r < 0) {
                order.swap(i, i - 1);
            }
            i += 1;
            if i.trunc::<i32>() >= n {
                break;
            }
        }
        n -= 1;
    }
}

/// Replaces the first '#' in the string with the number formatted by the language utility's `MakeNumberString`. If there is no '#', the string is left unchanged.
pub fn insert_number_into_string(s: &mut EngineString, n: i64) {
    let Some(pos) = s.as_str().find('#') else { return };
    let mut num = String::new();
    language_utility().make_number_string(n, &mut num);
    let t = s.as_str();
    let out = format!("{}{}{}", &t[..pos], num, &t[pos + 1..]);
    *s = EngineString::from_str(&out);
}

/// Returns the language utility from the language manager. The language manager must provide
/// one.
fn language_utility() -> Rc<dyn av_win::controls::value_support::LanguageUtility> {
    av_win::controls::value_support::language_utility()
        .expect("RZ::LM()->GetLanguageUtility(0) (the original does not test it)")
}

/// Looks up the window in the script resource group by instance and id, returning it or none.
/// In this port the window is a `WinRef`, which also serves as the `WinInterface`.
fn create_window_from_script(instance: u32, id: u32) -> Option<WinRef> {
    let key = PersistResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: instance };
    let w = ::av_lib::utility::game_create_window_from_script(&key, None, id)?;
    av_win::controls::r#gen::as_win_gen(&*w)?;
    Some(w)
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<PickSimState>();
    }

    #[test]
    fn new_starts_male_with_ctor_arg_and_nothing_picked() {
        let p = PickSimWinProc::new(7);
        let st = p.st.borrow();
        assert!(st.is_male);
        assert_eq!(st.ctor_arg, 7);
        assert_eq!((st.count, st.picked, st.picked_id, st.first, st.page, st.page_scroll), (0, 0, 0, 0, 0, 0));
        assert!(!st.modal_active && st.order.is_empty() && st.templates.is_empty());
        assert!(p.win.borrow().is_none() && p.pool.borrow().is_none() && p.tick_msg.borrow().is_none());
    }

    #[test]
    fn add_ref_and_release_track_the_count() {
        let p = PickSimWinProc::new(0);
        assert_eq!(p.add_ref(), 1);
        assert_eq!(p.add_ref(), 2);
        assert_eq!(p.release(), 1);
        assert_eq!(p.release(), 0);
        assert_eq!(p.release(), 0);
    }
}
