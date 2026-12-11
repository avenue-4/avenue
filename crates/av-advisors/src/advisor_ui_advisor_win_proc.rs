//! The advisors panel (a script window) and the seven advisor heads inside it, each with its own image win proc.
//! Reference-counted members are `Rc`s. The destructor and shutdown release fields in the same order as before.
//! A `WinGenInterface` member is the window (`WinRef`), and its calls go through `av_win::controls::r#gen::as_win_gen`.
//! The constructor starts the window fields empty.
//! `SL::spView3DWin` maps to `ctx().try_view3d_win()`. The UI script service is `ctx().service`, obtained as a system service.
//! Null pointers that are dereferenced without a check use `expect`.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use av_iface::{
    AdviceInterface, AdviceKey, AdvisorInterface, CurrentAdvices, PersistResourceKey, WinAdviceListInterface,
};
use av_win::controls::r#gen::as_win_gen;
use av_win::message::Message;
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::advisor_ui_image_win_proc::AdvisorUIImageWinProc;
use crate::n_ui::{
    WinSet, align_window_set_to_window, clear_accept_focus_flag_recursive, get_window_children_not_in_set,
    get_window_children_set,
};
use framework::cast::*;

// String statics used by the advisor UI, in their original order. In Rust they are constants.
pub const K_TUTORIAL_TASK_TABLE_NAME: &str = "tutorialtasks";
/// Field name of the tutorial instruction message.
pub const K_TUTORIAL_INSTRUCTION_FIELD_NAME: &str = "instruction_msg";
/// Field name of the tutorial try-again message.
pub const K_TUTORIAL_TRY_AGAIN_MSG_FIELD_NAME: &str = "try_again_msg";
/// Field name of the tutorial congratulation message.
pub const K_TUTORIAL_CONGRATULATION_MSG_FIELD_NAME: &str = "congratulation_msg";
/// Field name of the tutorial task action.
pub const K_TUTORIAL_TASK_ACTION_NAME: &str = "task_action";
/// Field name of the tutorial task function index.
pub const K_TUTORIAL_TASK_FUNCTION_INDEX_NAME: &str = "function_index";
/// Field name of the tutorial task start X coordinate.
pub const K_TUTORIAL_TASK_START_X_NAME: &str = "startX";
/// Field name of the tutorial task start Z coordinate.
pub const K_TUTORIAL_TASK_START_Z_NAME: &str = "startZ";
/// Field name of the tutorial task end X coordinate.
pub const K_TUTORIAL_TASK_END_X_NAME: &str = "endX";
/// Field name of the tutorial task end Z coordinate.
pub const K_TUTORIAL_TASK_END_Z_NAME: &str = "endZ";
/// Field name of the buttons a tutorial task enables.
pub const K_TUTORIAL_TASK_ENABLE_BUTTONS_NAME: &str = "target_buttons";
/// Field name of the tutorial task target GUID.
pub const K_TUTORIAL_TASK_TARGET_GUID_NAME: &str = "target_guid";
/// Field name of the tutorial extra data.
pub const K_TUTORIAL_EXTRA_DATA_NAME: &str = "extraData";
/// Field name of the tutorial zoom level.
pub const K_TUTORIAL_ZOOM_LEVEL_NAME: &str = "zoomLevel";
/// Field name of the tutorial camera X position.
pub const K_TUTORIAL_CAMERA_X_NAME: &str = "cameraX";
/// Field name of the tutorial camera Z position.
pub const K_TUTORIAL_CAMERA_Z_NAME: &str = "cameraZ";
/// Field name of the tutorial task decal color.
pub const K_TUTORIAL_TASK_DECAL_COLOR_NAME: &str = "decal_color";
/// Decal color used when a tutorial task does not specify one.
pub const K_TUTORIAL_TASK_DEFAULT_DECAL_COLOR: &str = "selection_yellow";
/// Field name of the tutorial window X offset.
pub const K_TUTORIAL_WINDOW_OFFSET_X_NAME: &str = "window_offsetX";
/// Field name of the tutorial window Y offset.
pub const K_TUTORIAL_WINDOW_OFFSET_Y_NAME: &str = "window_offsetY";
/// Field name of the tutorial no-edge-scroll flag.
pub const K_TUTORIAL_NO_EDGE_SCROLL_NAME: &str = "no_edge_scroll";
/// Field name of the tutorial CSI setting.
pub const K_TUTORIAL_CSI_NAME: &str = "csi";

/// The string statics in their original build order.
pub const ADVISOR_UI_STATICS: [&str; 22] = [
    K_TUTORIAL_TASK_TABLE_NAME,
    K_TUTORIAL_INSTRUCTION_FIELD_NAME,
    K_TUTORIAL_TRY_AGAIN_MSG_FIELD_NAME,
    K_TUTORIAL_CONGRATULATION_MSG_FIELD_NAME,
    K_TUTORIAL_TASK_ACTION_NAME,
    K_TUTORIAL_TASK_FUNCTION_INDEX_NAME,
    K_TUTORIAL_TASK_START_X_NAME,
    K_TUTORIAL_TASK_START_Z_NAME,
    K_TUTORIAL_TASK_END_X_NAME,
    K_TUTORIAL_TASK_END_Z_NAME,
    K_TUTORIAL_TASK_ENABLE_BUTTONS_NAME,
    K_TUTORIAL_TASK_TARGET_GUID_NAME,
    K_TUTORIAL_EXTRA_DATA_NAME,
    K_TUTORIAL_ZOOM_LEVEL_NAME,
    K_TUTORIAL_CAMERA_X_NAME,
    K_TUTORIAL_CAMERA_Z_NAME,
    K_TUTORIAL_TASK_DECAL_COLOR_NAME,
    K_TUTORIAL_TASK_DEFAULT_DECAL_COLOR,
    K_TUTORIAL_WINDOW_OFFSET_X_NAME,
    K_TUTORIAL_WINDOW_OFFSET_Y_NAME,
    K_TUTORIAL_NO_EDGE_SCROLL_NAME,
    K_TUTORIAL_CSI_NAME,
];

// ---------------------------------------------------------------------------------------------
// AdvisorUIAdvisorWinProc (sheet R-O0-04a)
// ---------------------------------------------------------------------------------------------

/// IID of Object, answered by the message-target subobject.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// IID of MessageTarget2Interface, answered by the same subobject.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
/// IID of WinProcInterface, answered by the win proc itself.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// IID of WinGenInterface, used when creating the panel window and when querying head windows.
pub const IID_IGZWINGEN: u32 = 0x5386_d516;

/// Advisor ID for each head index.
pub const K_ADVISOR_INDEX_TO_ID_TABLE: [i32; 7] = [0x19, 0x15, 0x16, 0x17, 0x18, 0x1a, 0x1b];
/// Window ID of each head, indexed by head index.
pub const C_IMAGE_ARRAY: [u32; 7] =
    [0x0a15_c7a1, 0x6a15_c7b5, 0x4a15_c7c6, 0x0a15_c7d8, 0x6a15_c7ea, 0xea15_c7fa, 0x8a15_c80c];

/// Script key of the advisors panel: type 0, group 0x96a006b0, instance 0xcbc905cd.
pub const PANEL_SCRIPT_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: 0xcbc9_05cd };
/// The panel window ID (Init's `CreateWindowFromScript`, 1779812199).
pub const PANEL_WIN_ID: u32 = 0x6a15_c767;
/// The two other windows of the script Init and Shutdown handle (706582193, -1441403130).
pub const PANEL_WIN_ID_2: u32 = 0x2a1d_96b1;
pub const PANEL_WIN_ID_3: u32 = 0xaa15_ef06;
/// Window flag 1 (Init: `SetFlag(1, false)` on the three windows).
pub const WIN_FLAG_1: u32 = 1;
/// Window flag set on each head window.
pub const WIN_FLAG_HEAD: u32 = 0x0800_0000;

/// The five message notifications this window registers for, in order.
pub const NOTIFICATIONS: msg::Subscriptions = msg::subscriptions![
    msg::AdvisorAdvicesChanged,
    msg::AdviceDeactivated,
    msg::AdviceActivated,
    msg::AdviceToggled,
    msg::AdviceRemoved,
];

/// `SL::spMS2` (kept as `dyn Any`): the framework's concrete server or an `Rc<dyn MessageServer2Interface>`.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Gets the advisor with this id from the city's advisor system.
/// The original does no null checks here; it does not even test the city before use.
fn city_advisor(id: i32) -> Option<Rc<dyn AdvisorInterface>> {
    let city = ctx().city();
    city.get_advisor_system().expect("cISC4City::GetAdvisorSystem").get_advisor(id)
}

/// The window proc, implementing the window proc and message target interfaces.
pub struct AdvisorUIAdvisorWinProc {
    pub me: Weak<Self>,
    pub(crate) ref_count: Cell<u32>,
    /// The advisor of the individual window, held as a counted reference.
    pub(crate) advisor: RefCell<Option<Rc<dyn AdvisorInterface>>>,
    /// The advisor ID of the individual window (-1 = none).
    pub(crate) advisor_id: Cell<i32>,
    /// Starts at -1, as set by the constructor.
    pub(crate) advisor_index: Cell<i32>,
    /// The panel window, a window generator.
    pub(crate) window: RefCell<Option<WinRef>>,
    /// The window generator of each head window.
    pub(crate) head_wins: [RefCell<Option<WinRef>>; 7],
    /// The image window proc of each head.
    pub(crate) head_procs: [RefCell<Option<Rc<AdvisorUIImageWinProc>>>; 7],
    /// Whether the notifications are registered.
    pub(crate) registered: Cell<bool>,
    pub(crate) is_large_window: Cell<bool>,
    /// Whether the window is visible.
    pub(crate) is_visible: Cell<bool>,
    pub(crate) window_mode: Cell<i32>,
    /// The advice list control, held as a counted reference.
    pub(crate) advice_list: RefCell<Option<Rc<dyn WinAdviceListInterface>>>,
    /// A list of counted advice references.
    pub(crate) messages: RefCell<VecDeque<Rc<dyn AdviceInterface>>>,
    /// A map from each counted advice reference to an int.
    pub(crate) message_map: RefCell<CurrentAdvices>,
}

impl AdvisorUIAdvisorWinProc {
    /// Starts with refcount 0, empty window and advisor fields, the two index fields at -1, a zero counter, a null pointer, two false flags, and an empty list and map.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            advisor: RefCell::new(None),
            advisor_id: Cell::new(-1),
            advisor_index: Cell::new(-1),
            window: RefCell::new(None),
            head_wins: Default::default(),
            head_procs: Default::default(),
            registered: Cell::new(false),
            is_large_window: Cell::new(false),
            is_visible: Cell::new(false),
            window_mode: Cell::new(0),
            advice_list: RefCell::new(None),
            messages: RefCell::new(VecDeque::new()),
            message_map: RefCell::new(CurrentAdvices::new()),
        })
    }

    /// Answers IID 1 (Object) and MessageTarget2Interface with the message-target subobject, and WinProcInterface with self. Adds a reference on success.
    pub fn query_interface(&self, iid: u32) -> bool {
        let ok = iid == IID_IGZUNKNOWN || iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC;
        if ok {
            self.add_ref();
        }
        ok
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// When the count is below 2, returns 0 and leaves freeing to the owning `Rc`. Otherwise decrements the count.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n < 2 {
            return 0;
        }
        self.ref_count.set(n - 1);
        n - 1
    }

    /// The panel window (`window`); the original dereferences it without a check.
    fn panel(&self) -> WinRef {
        self.window.borrow().clone().expect("cSC4AdvisorUIAdvisorWinProc +0x28")
    }

    /// Used as a static function. Returns 3 if there is no advisor or no current advice.
    /// Otherwise copies the current advices into a local map, ordered by priority then address, and walks it in order. Returns the smallest mood below 7 (compared as signed), stopping early at a mood of 0.
    pub fn get_advisor_mood(advisor: Option<&Rc<dyn AdvisorInterface>>) -> i32 {
        let Some(advisor) = advisor else { return 3 };
        let current = advisor.get_current_advices();
        let mut local = CurrentAdvices::new();
        for (k, v) in &current {
            local.entry(AdviceKey::new(k.0.clone())).or_insert(*v);
        }
        if local.is_empty() {
            return 3;
        }
        let mut mood = 7;
        for k in local.keys() {
            let m = k.0.get_mood();
            if m < mood {
                if m == 0 {
                    return 0;
                }
                mood = m;
            }
        }
        mood
    }

    /// Creates the image win proc for head `i` from the advisor ID table and sets the head flag on its window.
    /// Stores the window, replacing and releasing any previous one, and makes the image win proc its win proc.
    /// Enables the head according to visibility. When a city is present, sets its mood from the advisor.
    /// Shared by the all-heads and single-head setup paths.
    fn setup_head(&self, i: usize, win: Option<WinRef>) {
        let id = K_ADVISOR_INDEX_TO_ID_TABLE[i];
        let proc_ = AdvisorUIImageWinProc::new(id);
        // AutoRefCount operator=: AddRef the new one, release the old one.
        proc_.add_ref();
        drop(self.head_procs[i].borrow_mut().replace(proc_.clone()));
        let win = win.expect("GetChildWindowFromIDRecursive (no null check)");
        win.set_flag(WIN_FLAG_HEAD, true);
        drop(self.head_wins[i].borrow_mut().take());
        let wgen = as_win_gen(&*win).is_some().then(|| win.clone());
        *self.head_wins[i].borrow_mut() = wgen.clone();
        if let Some(g) = wgen {
            as_win_gen(&*g).expect("cIGZWinGen").set_win_proc(Some(proc_.clone() as Rc<dyn WinProcInterface>));
        }
        proc_.enable(self.is_visible.get());
        if ctx().try_city().is_some() {
            let mood = Self::get_advisor_mood(city_advisor(id).as_ref());
            proc_.set_mood(mood);
        }
    }

    /// Gets the panel's parent window, then gives each head without a win proc the window from the image-array table, looked up recursively by ID.
    pub fn setup_all_advisor_win_procs(&self) {
        let parent = self.panel().get_parent_win().expect("GetParentWin (no null check)");
        // The bound is the fixed head count; `i` also indexes the image table.
        for (i, head) in self.head_procs[..7].iter().enumerate() {
            if head.borrow().is_some() {
                continue;
            }
            let win = parent.get_child_window_from_id_recursive(C_IMAGE_ARRAY[i]);
            self.setup_head(i, win);
        }
    }

    /// Creates the panel script under the 3D view window, aligns the windows it added, clears the accept-focus flags (and flag 1) of the three windows, sets this as the panel's win proc and sets up the heads.
    pub fn init(&self) {
        let view = ctx().try_view3d_win().expect("SL::spView3DWin");
        let mut set = WinSet::new();
        get_window_children_set(&view, &mut set);
        drop(self.window.borrow_mut().take());
        // Creates the panel window from the panel script under the view.
        // The window is kept only if it answers as a window generator.
        let ui_script = ::av_lib::utility::ui_script_service();
        let svc = ::av_lib::utility::UtilityServices { ui_script: ui_script.as_deref(), ..Default::default() };
        let w = ::av_lib::utility::create_window_from_script_key(&PANEL_SCRIPT_KEY, Some(&view), PANEL_WIN_ID, &svc);
        *self.window.borrow_mut() = w.filter(|w| as_win_gen(&**w).is_some());
        let before = set.clone();
        get_window_children_not_in_set(&view, &before, &mut set);
        align_window_set_to_window(&set, None);
        let panel = self.panel();
        let w1 = view.get_child_window_from_id_recursive(PANEL_WIN_ID).expect("window 0x6a15c767");
        clear_accept_focus_flag_recursive(&panel);
        w1.set_flag(WIN_FLAG_1, false);
        clear_accept_focus_flag_recursive(&w1);
        let w2 = view.get_child_window_from_id_recursive(PANEL_WIN_ID_2).expect("window 0x2a1d96b1");
        w2.set_flag(WIN_FLAG_1, false);
        clear_accept_focus_flag_recursive(&w2);
        let w3 = view.get_child_window_from_id_recursive(PANEL_WIN_ID_3).expect("window 0xaa15ef06");
        w3.set_flag(WIN_FLAG_1, false);
        clear_accept_focus_flag_recursive(&w3);
        let me = self.me.upgrade().map(|m| m as Rc<dyn WinProcInterface>);
        as_win_gen(&*panel).expect("cIGZWinGen").set_win_proc(me);
        self.setup_all_advisor_win_procs();
    }

    /// For each head with a win proc: clears the win proc on its window, disables the window and releases the win proc. The panel's other windows stay.
    pub fn remove_all_advisor_win_procs(&self) {
        // The bound is the fixed head count and `i` also indexes other tables.
        for i in 0..7 {
            let Some(proc_) = self.head_procs[i].borrow().clone() else { continue };
            if let Some(w) = self.head_wins[i].borrow().clone() {
                as_win_gen(&*w).expect("cIGZWinGen").set_win_proc(None);
            }
            proc_.enable(false);
            drop(proc_);
            drop(self.head_procs[i].borrow_mut().take());
        }
    }

    /// Flips the notification flag and adds or removes this win proc as a target for the five [`NOTIFICATIONS`] on the message server. The flag changes even without the server. If the requested state already holds, nothing happens.
    pub fn register_message_nofitication(&self, on: bool) {
        let ms2 = sl_ms2();
        let was = self.registered.get();
        if !on {
            if !was {
                return;
            }
            self.registered.set(false);
            if let Some(ms2) = &ms2 {
                let me: TargetRef = self.me.upgrade().expect("cSC4AdvisorUIAdvisorWinProc");
                NOTIFICATIONS.remove(&**ms2, &me);
            }
            return;
        }
        if was {
            return;
        }
        self.registered.set(true);
        if let Some(ms2) = &ms2 {
            let me: TargetRef = self.me.upgrade().expect("cSC4AdvisorUIAdvisorWinProc");
            NOTIFICATIONS.add(&**ms2, &me);
        }
    }

    /// Takes an extra reference, clears the advice list and removes all advisor win procs. Then, through the panel's window manager, destroys the three script windows (looked up from the panel's parent) and the panel, unregisters, releases the remaining fields and the heads, and returns the result of releasing the reference.
    pub fn shutdown(&self) -> u32 {
        self.add_ref();
        if let Some(list) = self.advice_list.borrow().clone() {
            list.clear_list();
        }
        self.remove_all_advisor_win_procs();
        let panel = self.panel();
        if let Some(wm) = panel.get_window_manager() {
            let parent = panel.get_parent_win().expect("GetParentWin (no null check)");
            // A missing window is skipped: the window manager takes a window rather than null, so there is nothing to destroy.
            for id in [PANEL_WIN_ID, PANEL_WIN_ID_3, PANEL_WIN_ID_2] {
                if let Some(w) = parent.get_child_window_from_id_recursive(id) {
                    wm.destroy_window(&w);
                }
            }
            wm.destroy_window(&panel);
        }
        drop(panel);
        self.register_message_nofitication(false);
        drop(self.advisor.borrow_mut().take());
        drop(self.window.borrow_mut().take());
        drop(self.advice_list.borrow_mut().take());
        for i in 0..7 {
            drop(self.head_wins[i].borrow_mut().take());
            drop(self.head_procs[i].borrow_mut().take());
        }
        self.release()
    }

    /// Sets up the head of `advisor`, if it has no win proc yet, on the window `win_id` under the panel's parent. Advisor `0` (none) does nothing.
    pub fn setup_single_advisor_win_proc(&self, advisor: u32, win_id: u32) {
        let Some(i) = K_ADVISOR_INDEX_TO_ID_TABLE.iter().position(|&id| id.cast_unsigned() == advisor) else { return };
        if self.head_procs[i].borrow().is_some() {
            return;
        }
        let parent = self.panel().get_parent_win().expect("GetParentWin (no null check)");
        let win = parent.get_child_window_from_id_recursive(win_id);
        self.setup_head(i, win);
    }

    /// Removes the win proc of the head of `advisor`: clears the win proc on its window and releases it. Unlike the remove-all path, the window is not disabled.
    pub fn remove_single_advisor_win_proc(&self, advisor: u32) {
        let Some(i) = K_ADVISOR_INDEX_TO_ID_TABLE.iter().position(|&id| id.cast_unsigned() == advisor) else { return };
        if let Some(w) = self.head_wins[i].borrow().clone() {
            as_win_gen(&*w).expect("cIGZWinGen").set_win_proc(None);
        }
        drop(self.head_procs[i].borrow_mut().take());
    }

    /// Sets each head's mood to the mood of its advisor. The city is not checked.
    pub fn set_all_moods(&self) {
        for (slot, &id) in self.head_procs.iter().zip(K_ADVISOR_INDEX_TO_ID_TABLE.iter()) {
            let Some(proc_) = slot.borrow().clone() else { continue };
            let mood = Self::get_advisor_mood(city_advisor(id).as_ref());
            proc_.set_mood(mood);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// AdvisorUIAdvisorWinProc: the message list and the body text (sheet R-O0-04b)
// ---------------------------------------------------------------------------------------------

// These HTML fragments are fixed string constants used by updateBodyTextCtrl. They are checked by the AddEntry strings in tests_add_message_list.
pub const K_EXPIRED_PRIORITY_HEADER: &str = "<FONT COLOR=\"#8e9499\"";
/// Header markup for low-priority advice.
pub const K_LOW_PRIORITY_HEADER: &str = "<FONT COLOR=\"#3f4967\"";
/// Header markup for medium-priority advice.
pub const K_MEDIUM_PRIORITY_HEADER: &str = "<FONT COLOR=\"#095a22\"";
/// Header markup for high-priority advice.
pub const K_HIGH_PRIORITY_HEADER: &str = "<FONT COLOR=\"#b00000\"";
/// Header markup for the highest priority, which blinks.
pub const K_HIGHEST_PRIORITY_HEADER: &str = "<BLINK><FONT COLOR=\"#f70a0b\"";
/// `updateBodyTextCtrl()::kStandardPriorityHeader`: built by the function but never used.
pub const K_STANDARD_PRIORITY_HEADER: &str = "<FONT COLOR=\"#0f0f0f\"";
/// Closing markup for a priority header.
pub const K_PRIORITY_FOOTER: &str = "</B></FONT>";
/// Closing markup for the advice body text.
pub const K_BODY_FOOTER: &str = "</I></FONT>";
/// Closing markup for a highest-priority header, including the blink tag.
pub const K_HIGHEST_PRIORITY_FOOTER: &str = "</B></FONT></BLINK>";
/// Font markup for advice headers.
pub const K_HEADER_FONT: &str = " FACE=\"StocletITC TT\" SIZE=3><B>";
/// Font markup for advice body text.
pub const K_BODY_FONT: &str = "<FONT COLOR=\"#3f4967\" FACE=\"Arta\" SIZE=3><I>";
/// Font markup for deactivated advice body text.
pub const K_BODY_FONT_DEACTIVE: &str = "<FONT COLOR=\"#8e9499\" FACE=\"Arta\" SIZE=3><I>";
/// Image markup for the alarm dot icon.
pub const K_ALARM_DOT: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416250\">";
/// Image markup for the alarm right-arrow icon.
pub const K_ALARM_RIGHT_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416251\">";
/// Image markup for the alarm down-arrow icon.
pub const K_ALARM_DOWN_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416252\">";
/// Image markup for the alarm X icon.
pub const K_ALARM_X: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416253\">";
/// Image markup for the bad-status dot icon.
pub const K_BAD_DOT: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416254\">";
/// Image markup for the bad-status right-arrow icon.
pub const K_BAD_RIGHT_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416255\">";
/// Image markup for the bad-status down-arrow icon.
pub const K_BAD_DOWN_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416256\">";
/// Image markup for the bad-status X icon.
pub const K_BAD_X: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416257\">";
/// Image markup for the neutral-status dot icon.
pub const K_NEUTRAL_DOT: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416258\">";
/// Image markup for the neutral-status right-arrow icon.
pub const K_NEUTRAL_RIGHT_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416259\">";
/// Image markup for the neutral-status down-arrow icon.
pub const K_NEUTRAL_DOWN_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625A\">";
/// Image markup for the neutral-status X icon.
pub const K_NEUTRAL_X: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625B\">";
/// Image markup for the good-status dot icon.
pub const K_GOOD_DOT: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625C\">";
/// Image markup for the good-status right-arrow icon.
pub const K_GOOD_RIGHT_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625D\">";
/// Image markup for the good-status down-arrow icon.
pub const K_GOOD_DOWN_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625E\">";
/// Image markup for the good-status X icon.
pub const K_GOOD_X: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625F\">";

/// Background image of the advice list, passed as the last argument to `AddEntry`.
pub const ADVICE_LIST_BG_IMAGE: u32 = 0x1441_6264;
/// The two windows under the panel's parent whose flag 2 updateBodyTextCtrl clears.
pub const BODY_TEXT_HIDE_WIN_IDS: [u32; 2] = [0xaa1d_969d, 0x6a1d_96c3];
/// Window flag 2, cleared with `SetFlag(2, false)`.
pub const WIN_FLAG_2: u32 = 2;
/// Advice flag 2: the advice is still active (checked in `CheckFlags` and `GetMessageList`).
pub const ADVICE_FLAG_ACTIVE: i32 = 2;
/// Advice flag 0x20: the entry is shown open (checked in `CheckFlags`). `GetMessageList` clears it on inactive entries.
pub const ADVICE_FLAG_OPEN: i32 = 0x20;

/// Returns the text of a string, stopping at the first NUL character.
fn c_str(s: &framework::EngineString) -> &str {
    s.to_char().split('\0').next().unwrap_or("")
}

impl AdvisorUIAdvisorWinProc {
    /// Does nothing without an advice list. Otherwise clears the list, sets the background image, then for each message in order adds an entry. The header, icons and footer depend on the advice's mood: 0 alarm, 1 bad, 5 good, anything else neutral. Mood 7 uses the dot as both icons and a closed state; the other moods use the down and right arrows and the flag 0x20 state. If the advice is no longer active (flag 2 off), it instead uses the expired header, neutral icons and dimmed body font. The title is header, title font, title text and footer. The body is body font, message text and body footer. Then rebuilds the HTML and clears flag 2 on the two body text hide windows under the panel's parent (no null checks).
    pub fn update_body_text_ctrl(&self) {
        let Some(list) = self.advice_list.borrow().clone() else { return };
        list.clear_list();
        list.setbg_image(ADVICE_LIST_BG_IMAGE);
        let messages: Vec<Rc<dyn AdviceInterface>> = self.messages.borrow().iter().cloned().collect();
        for advice in &messages {
            let mood = advice.get_mood();
            let mut footer = K_PRIORITY_FOOTER;
            let mut body_font = K_BODY_FONT;
            let (mut header, mut dot, mut right, mut down, mut x) = match mood {
                0 => {
                    footer = K_HIGHEST_PRIORITY_FOOTER;
                    (K_HIGHEST_PRIORITY_HEADER, K_ALARM_DOT, K_ALARM_RIGHT_ARROW, K_ALARM_DOWN_ARROW, K_ALARM_X)
                }
                1 => (K_HIGH_PRIORITY_HEADER, K_BAD_DOT, K_BAD_RIGHT_ARROW, K_BAD_DOWN_ARROW, K_BAD_X),
                5 => (K_MEDIUM_PRIORITY_HEADER, K_GOOD_DOT, K_GOOD_RIGHT_ARROW, K_GOOD_DOWN_ARROW, K_GOOD_X),
                // Cases 2, 3, 4 and the default (also negatives: `cmpl $5; ja`) are the same.
                _ => (K_LOW_PRIORITY_HEADER, K_NEUTRAL_DOT, K_NEUTRAL_RIGHT_ARROW, K_NEUTRAL_DOWN_ARROW, K_NEUTRAL_X),
            };
            if !advice.check_flags(ADVICE_FLAG_ACTIVE) {
                header = K_EXPIRED_PRIORITY_HEADER;
                dot = K_NEUTRAL_DOT;
                right = K_NEUTRAL_RIGHT_ARROW;
                down = K_NEUTRAL_DOWN_ARROW;
                x = K_NEUTRAL_X;
                body_font = K_BODY_FONT_DEACTIVE;
            }
            let t = advice.get_text_title();
            let title = framework::EngineString::from_str(&format!("{header}{K_HEADER_FONT}{}{footer}", c_str(&t)));
            let m = advice.get_text_message();
            let body = framework::EngineString::from_str(&format!("{body_font}{}{K_BODY_FOOTER}", c_str(&m)));
            let x = framework::EngineString::from_str(x);
            if mood == 7 {
                let dot = framework::EngineString::from_str(dot);
                list.add_entry(&dot, &dot, &body, &title, false, Some(advice), &x, false, ADVICE_LIST_BG_IMAGE);
            } else {
                let open = advice.check_flags(ADVICE_FLAG_OPEN);
                let down = framework::EngineString::from_str(down);
                let right = framework::EngineString::from_str(right);
                list.add_entry(&down, &right, &body, &title, open, Some(advice), &x, false, ADVICE_LIST_BG_IMAGE);
            }
        }
        list.rebuild_html(false);
        let parent = self.panel().get_parent_win().expect("GetParentWin (no null check)");
        for id in BODY_TEXT_HIDE_WIN_IDS {
            let w =
                parent.get_child_window_from_id_recursive(id).expect("GetChildWindowFromIDRecursive (no null check)");
            w.set_flag(WIN_FLAG_2, false);
        }
    }

    /// Appends the advice to the message list. The `Rc` cannot be null, so no null entry can be added; later walks of the list dereference every entry.
    pub fn add_message(&self, advice: &Rc<dyn AdviceInterface>) {
        self.messages.borrow_mut().push_back(advice.clone());
    }

    /// Clears flag 0x20 on listed messages that are no longer active (flag 2 off). Replaces the map with a copy of the advisor's current advices, using the mutable version; self-assignment cannot happen here. Rebuilds the list from the map in reverse key order, adding from the last key down to the first, then sets all moods.
    pub fn get_message_list(&self, advisor: &dyn AdvisorInterface) {
        let messages: Vec<Rc<dyn AdviceInterface>> = self.messages.borrow().iter().cloned().collect();
        for advice in &messages {
            if !advice.check_flags(ADVICE_FLAG_ACTIVE) {
                advice.set_flags(ADVICE_FLAG_OPEN, false);
            }
        }
        drop(messages);
        self.message_map.borrow_mut().clear();
        let current = advisor.get_current_advices_nonconst();
        {
            let mut map = self.message_map.borrow_mut();
            for (k, v) in &current {
                map.entry(AdviceKey::new(k.0.clone())).or_insert(*v);
            }
        }
        self.messages.borrow_mut().clear();
        let keys: Vec<Rc<dyn AdviceInterface>> = self.message_map.borrow().keys().rev().map(|k| k.0.clone()).collect();
        for advice in &keys {
            self.add_message(advice);
        }
        self.set_all_moods();
    }
}

// ---------------------------------------------------------------------------------------------
// AdvisorUIAdvisorWinProc: the window modes and the messages (sheet R-O0-04c)
// ---------------------------------------------------------------------------------------------

/// Window flag 1 (SetFlag(1, on)): shows or hides the panel windows.
pub const WIN_FLAG_VISIBLE: u32 = 1;
/// The large individual window's advice list (`GetChildAsRecursive` id, `movl $0x10_0101`).
pub const LARGE_ADVICE_LIST_ID: u32 = 0x0010_0101;
/// The small individual window's advice list (`movl $0x10_0100`).
pub const SMALL_ADVICE_LIST_ID: u32 = 0x0010_0100;
/// The head window of the small individual window (`SetupSingleAdvisorWinProc`, -367661113).
pub const SMALL_HEAD_WIN_ID: u32 = 0xea15_efc7;
/// The head window of the large individual window (-1440901153).
pub const LARGE_HEAD_WIN_ID: u32 = 0xaa1d_97df;
/// The two captions `SetIndividualAdvisorWindow` sets besides the individual window's
/// (706082280, -367159283).
pub const CAPTION_WIN_IDS: [u32; 2] = [0x2a15_f5e8, 0xea1d_980d];
/// The two windows `DoMessage` shows (SetFlag(2, true)) when an advice of the shown advisor
/// changes (-1440901475, 1780324035).
pub const ADVICE_CHANGED_WIN_IDS: [u32; 2] = [0xaa1d_969d, 0x6a1d_96c3];

/// Window message type handled by the window proc: the command message.
pub const MSG_WIN_COMMAND: u32 = 3;
pub const MSG_WIN_INIT: u32 = 0xa2bf_8ad5;
pub const MSG_WIN_SHUTDOWN: u32 = 0xa2bf_8ad6;
/// The button's command p1 value, which is the head offset.
pub const CMD_BUTTON: u64 = 0x2872_59f6;
pub const CMD_HEAD_OFFSET: u64 = 0x2872_59f8;

/// The 22 windows under the panel's parent whose notification target becomes the panel on init, in the order they are processed.
pub const NOTIFY_WIN_IDS: [u32; 22] = [
    0xca19_dd28,
    0x2a84_b45a,
    0x8a15_efe6,
    0x0a15_efbc,
    0xaa1d_9734,
    0x2a84_b45b,
    0x2a1d_973e,
    0x6a1d_97d5,
    0x4a15_efde,
    0xca1d_974a,
    0xaa15_c795,
    0x6a15_c7aa,
    0x6a15_c7be,
    0xca15_c7cf,
    0xaa15_c7e2,
    0x2a15_c7f1,
    0x8a15_c802,
    0xaa1d_969d,
    0x6a1d_96c3,
    0x6a19_d8f2,
    0xaa19_dc53,
    0x0a1d_96cc,
];

/// Advisor message types handled by the panel's message handler.
pub const MSG_ADVISOR_MOOD: u32 = <msg::AdviceToggled as MessageId>::ID;
pub const MSG_ADVICE_ADDED: u32 = <msg::AdviceActivated as MessageId>::ID;
pub const MSG_ADVICE_CHANGED_A: u32 = <msg::AdviceDeactivated as MessageId>::ID;
pub const MSG_ADVICE_CHANGED_B: u32 = <msg::AdvisorAdvicesChanged as MessageId>::ID;
pub const MSG_ADVICE_REMOVED: u32 = <msg::AdviceRemoved as MessageId>::ID;

/// Decides what to do with a message from the panel. Every branch is an equality test on the type, p1 and p2, so a flat match is equivalent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinProcCommand {
    None,
    /// 0xa2bf8ad5: RegisterMessageNofitication(true) and the notification targets.
    Init,
    /// 0xa2bf8ad6: RegisterMessageNofitication(false).
    Shutdown,
    /// Sets the offset of the head with this index, with p3.
    HeadOffset(usize, i32),
    Individual(i32),
    All,
    Large,
    Small,
    Hide,
}

/// The advice of an advisor message, found by an interface lookup on the message's unknown object.
/// Returns None when the object is not an advice (`AdvisorAdvicesChanged` carries the advisor).
/// The original dereferences the unknown without a check; the port answers None for a message without
/// one.
fn msg_advice(msg: &MessageRef) -> Option<Rc<dyn AdviceInterface>> {
    framework::message2::take_unknown::<dyn AdviceInterface>(&**msg)
}

impl AdvisorUIAdvisorWinProc {
    /// Whether the window is currently visible.
    pub fn is_visible(&self) -> bool {
        self.is_visible.get()
    }

    /// The window with this id under the panel's parent, searched recursively.
    /// The parent is dereferenced without a check.
    fn child(&self, parent: &WinRef, id: u32) -> Option<WinRef> {
        parent.get_child_window_from_id_recursive(id)
    }

    fn panel_parent(&self) -> WinRef {
        self.panel().get_parent_win().expect("GetParentWin (no null check)")
    }

    /// Fetches the advice list control from this window, searching children recursively by id.
    /// The result is stored in `advice_list`.
    fn fetch_advice_list(&self, win: &WinRef, id: u32) {
        let list = win.get_child_as_recursive(id, av_iface::IID_WIN_ADVICE_LIST).and_then(|c| {
            framework::concrete_slot::role_of::<dyn WinAdviceListInterface, _>(&c)
                .map(|f| av_iface::advice_list_ref(&f))
        });
        *self.advice_list.borrow_mut() = list;
    }

    /// Switches to the individual window of the given advisor, but only for an ID in the advisor index table. Hides the panel and removes all heads, but keeps the advisor, its ID and its index. Shows the small window (mode 1) or large window (mode 2) for the advisor, fetching its advice list if there is none yet, with the advisor's head. Sets the captions to 'name - personal name', then refreshes the message list and body text. No null checks on the city, advisor system, advisor or caption windows.
    pub fn set_individual_advisor_window(&self, advisor_id: i32) {
        let Some(index) = K_ADVISOR_INDEX_TO_ID_TABLE.iter().position(|&id| id == advisor_id) else { return };
        let system = ctx().city().get_advisor_system().expect("cISC4City::GetAdvisorSystem");
        let parent = self.panel_parent();
        let panel_win = self.child(&parent, PANEL_WIN_ID);
        self.remove_all_advisor_win_procs();
        let advisor = system.get_advisor(advisor_id);
        // AutoRefCount operator=: same pointer, nothing; otherwise the new one in, the old out.
        let same = match (&*self.advisor.borrow(), &advisor) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.advisor.replace(advisor);
            drop(old);
        }
        self.advisor_id.set(advisor_id);
        self.advisor_index.set(index.trunc::<i32>());
        if let Some(w) = &panel_win {
            w.set_flag(WIN_FLAG_VISIBLE, false);
        }
        let (win, head_win) = if self.is_large_window.get() {
            let w = self.child(&parent, PANEL_WIN_ID_2);
            self.window_mode.set(2);
            if self.advice_list.borrow().is_none() {
                self.fetch_advice_list(w.as_ref().expect("window 0x2a1d96b1 (no null check)"), LARGE_ADVICE_LIST_ID);
            }
            (w, LARGE_HEAD_WIN_ID)
        } else {
            let w = self.child(&parent, PANEL_WIN_ID_3);
            self.window_mode.set(1);
            if self.advice_list.borrow().is_none() {
                self.fetch_advice_list(w.as_ref().expect("window 0xaa15ef06 (no null check)"), SMALL_ADVICE_LIST_ID);
            }
            (w, SMALL_HEAD_WIN_ID)
        };
        self.setup_single_advisor_win_proc(self.advisor_id.get().cast_unsigned(), head_win);
        if let Some(w) = &win {
            w.set_flag(WIN_FLAG_VISIBLE, true);
        }
        let advisor = self.advisor.borrow().clone().expect("cSC4AdvisorUIAdvisorWinProc +0x18 (no null check)");
        // std::string(GetName) + " - " + std::string(GetPersonalName), into an EngineString.
        let caption = format!("{} - {}", advisor.get_name().to_char(), advisor.get_personal_name().to_char());
        for id in CAPTION_WIN_IDS {
            self.child(&parent, id).expect("caption window (no null check)").set_caption(&caption);
        }
        win.expect("individual window (no null check)").set_caption(&caption);
        self.get_message_list(&*advisor);
        self.update_body_text_ctrl();
    }

    /// Shows the all-advisors panel. Hides both individual windows, shows the panel, removes the individual head, clears the advisor and its ID and index (set to -1), sets up all the heads, and sets the mode to 0.
    pub fn set_all_advisors_window(&self) {
        let parent = self.panel_parent();
        for (id, on) in [(PANEL_WIN_ID_3, false), (PANEL_WIN_ID_2, false), (PANEL_WIN_ID, true)] {
            if let Some(w) = self.child(&parent, id) {
                w.set_flag(WIN_FLAG_VISIBLE, on);
            }
        }
        self.remove_single_advisor_win_proc(self.advisor_id.get().cast_unsigned());
        let old = self.advisor.borrow_mut().take();
        drop(old);
        self.advisor_id.set(-1);
        self.advisor_index.set(-1);
        self.setup_all_advisor_win_procs();
        self.window_mode.set(0);
    }

    /// Common body of the small and large individual window setters. Only runs for a valid individual advisor index (0 to 6, compared unsigned), so the panel's -1 returns at once. Hides `hide` and shows `show`. Clears and releases the old advice list, then fetches the list for `show` (no null check on `show`). Sets the mode, puts the head on `head_win`, refreshes the advisor's message list from the city, and updates body text.
    fn set_individual_size(&self, hide: u32, show: u32, list_id: u32, fa4: i32, large: bool, head_win: u32) {
        if self.advisor_index.get().cast_unsigned() > 6 {
            return;
        }
        let parent = self.panel_parent();
        if let Some(w) = self.child(&parent, hide) {
            w.set_flag(WIN_FLAG_VISIBLE, false);
        }
        let shown = self.child(&parent, show);
        if let Some(w) = &shown {
            w.set_flag(WIN_FLAG_VISIBLE, true);
        }
        let old = self.advice_list.borrow().clone();
        if let Some(old) = old {
            old.clear_list();
            let old = self.advice_list.borrow_mut().take();
            drop(old);
        }
        self.fetch_advice_list(shown.as_ref().expect("individual window (no null check)"), list_id);
        self.window_mode.set(fa4);
        self.is_large_window.set(large);
        self.remove_single_advisor_win_proc(self.advisor_id.get().cast_unsigned());
        self.setup_single_advisor_win_proc(self.advisor_id.get().cast_unsigned(), head_win);
        let advisor = city_advisor(self.advisor_id.get());
        self.get_message_list(&*advisor.expect("cISC4AdvisorSystem::GetAdvisor (no null check)"));
        self.update_body_text_ctrl();
    }

    /// Shows the large individual window (mode 2, with the small-window flag set to 1).
    pub fn set_large_individual_advisor_window(&self) {
        self.set_individual_size(PANEL_WIN_ID_3, PANEL_WIN_ID_2, LARGE_ADVICE_LIST_ID, 2, true, LARGE_HEAD_WIN_ID);
    }

    /// Shows the small individual window (mode 1, with the small-window flag cleared).
    pub fn set_small_individual_advisor_window(&self) {
        self.set_individual_size(PANEL_WIN_ID_2, PANEL_WIN_ID_3, SMALL_ADVICE_LIST_ID, 1, false, SMALL_HEAD_WIN_ID);
    }

    /// Enables or disables the head of the individual advisor if its index is valid (0 to 6, compared unsigned), otherwise every head. The index compare is unsigned, so the panel's -1 takes the all-heads path. Shared by showing and hiding.
    fn enable_heads(&self, on: bool) {
        if (self.advisor_index.get().cast_unsigned()) < 7 {
            let id = self.advisor_id.get();
            if let Some(i) = K_ADVISOR_INDEX_TO_ID_TABLE.iter().position(|&x| x == id)
                && let Some(p) = self.head_procs[i].borrow().clone()
            {
                p.enable(on);
            }
        } else {
            for i in 0..7 {
                if let Some(p) = self.head_procs[i].borrow().clone() {
                    p.enable(on);
                }
            }
        }
    }

    /// Hides the three windows, disables the heads and marks the window as not visible.
    pub fn hide_window(&self) {
        let parent = self.panel_parent();
        for id in [PANEL_WIN_ID, PANEL_WIN_ID_2, PANEL_WIN_ID_3] {
            if let Some(w) = self.child(&parent, id) {
                w.set_flag(WIN_FLAG_VISIBLE, false);
            }
        }
        self.enable_heads(false);
        self.is_visible.set(false);
    }

    /// Shows the window for the current mode (0 panel, 1 small, 2 large, anything else none), enables the heads, and marks the window as visible.
    pub fn show_window(&self) {
        let parent = self.panel_parent();
        let id = match self.window_mode.get() {
            0 => Some(PANEL_WIN_ID),
            2 => Some(PANEL_WIN_ID_2),
            1 => Some(PANEL_WIN_ID_3),
            _ => None,
        };
        if let Some(w) = id.and_then(|id| self.child(&parent, id)) {
            w.set_flag(WIN_FLAG_VISIBLE, true);
        }
        self.enable_heads(true);
        self.is_visible.set(true);
    }

    /// Decides what to do with a message from the panel by matching its type, then p1 and p2 as 64-bit values. Every branch is an equality test, so a flat match is equivalent.
    pub fn win_proc_command(msg: &Message) -> WinProcCommand {
        use WinProcCommand::{All, HeadOffset, Hide, Individual, Init, Large, None, Shutdown, Small};
        match msg.msg_type {
            MSG_WIN_INIT => return Init,
            MSG_WIN_SHUTDOWN => return Shutdown,
            MSG_WIN_COMMAND => {}
            _ => return None,
        }
        if msg.p1 == CMD_HEAD_OFFSET {
            let i = match msg.p2 {
                0xaa15_c795 => 0,
                0x6a15_c7aa => 1,
                0x6a15_c7be => 2,
                0xca15_c7cf => 3,
                0xaa15_c7e2 => 4,
                0x2a15_c7f1 => 5,
                0x8a15_c802 => 6,
                _ => return None,
            };
            return HeadOffset(i, (msg.p3.trunc::<u32>()).cast_signed());
        }
        if msg.p1 != CMD_BUTTON {
            return None;
        }
        match msg.p2 {
            0x6a19_d8f2 | 0x0a1d_96cc | 0xaa19_dc53 => Hide,
            0x6a15_c7aa => Individual(21),
            0x6a15_c7be => Individual(22),
            0xca15_c7cf => Individual(23),
            0xaa15_c7e2 => Individual(24),
            0xaa15_c795 => Individual(25),
            0x2a15_c7f1 => Individual(26),
            0x8a15_c802 => Individual(27),
            0x2a84_b45b | 0xaa1d_9734 => Small,
            0x2a84_b45a | 0xca19_dd28 => Large,
            0x0a15_efbc | 0x2a1d_973e | 0x6a1d_97d5 | 0x8a15_efe6 => All,
            _ => None,
        }
    }

    /// Handles messages from the panel only (its window must match `win`). Runs the tutorial filter on the message and ignores its result, then dispatches via [`Self::win_proc_command`]. On init, registers for notifications and sets the panel as the notification target of the 22 [`NOTIFY_WIN_IDS`] windows (no null checks). Always returns false.
    pub fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let panel = self.panel();
        if !std::ptr::addr_eq(
            std::ptr::from_ref::<dyn WinInterface>(&*panel),
            std::ptr::from_ref::<dyn WinInterface>(win),
        ) {
            return false;
        }
        crate::tutorial_system::filter_ui_command_message(msg);
        match Self::win_proc_command(msg) {
            WinProcCommand::None => {}
            WinProcCommand::Init => {
                self.register_message_nofitication(true);
                let parent = panel.get_parent_win().expect("GetParentWin (no null check)");
                for id in NOTIFY_WIN_IDS {
                    let w = parent
                        .get_child_window_from_id_recursive(id)
                        .expect("GetChildWindowFromIDRecursive (no null check)");
                    w.set_notification_target(Some(&panel));
                }
            }
            WinProcCommand::Shutdown => self.register_message_nofitication(false),
            WinProcCommand::HeadOffset(i, v) => {
                if let Some(p) = self.head_procs[i].borrow().clone() {
                    p.set_offset(v);
                }
            }
            WinProcCommand::Individual(id) => self.set_individual_advisor_window(id),
            WinProcCommand::All => self.set_all_advisors_window(),
            WinProcCommand::Large => self.set_large_individual_advisor_window(),
            WinProcCommand::Small => self.set_small_individual_advisor_window(),
            WinProcCommand::Hide => self.hide_window(),
        }
        false
    }

    /// The head index for a mood message: `data1` minus 0x15 when that is below 7 (unsigned 64-bit), which is the index of the ID in the advisor index table. Otherwise None.
    pub fn mood_head_index(advisor_id: u64) -> Option<usize> {
        K_ADVISOR_INDEX_TO_ID_TABLE.iter().position(|&id| id.wrap::<u64>() == advisor_id)
    }

    /// Handles advisor messages. A mood message sets the mood of the head for the advisor with `data1` (21 to 27) to `data2`. Advice messages take the advice from the message. If it belongs to the shown advisor: a changed advice shows the two [`ADVICE_CHANGED_WIN_IDS`] windows (flag 2 set, no null checks), a removed advice erases its first list entry, and an added advice is appended. Then sets all moods and updates body text. Always returns true.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        /// What the advice messages do with an advice of the shown advisor.
        enum AdviceChange {
            Changed,
            Removed,
            Added,
        }
        let change = msg::match_msg!(msg {
            msg::AdviceToggled(m) => {
                let Some(i) = Self::mood_head_index(m.advisor_id) else { return true };
                let Some(p) = self.head_procs[i].borrow().clone() else { return true };
                p.set_mood(m.mood);
                return true;
            }
            msg::AdviceDeactivated(_) | msg::AdvisorAdvicesChanged(_) => AdviceChange::Changed,
            msg::AdviceRemoved(_) => AdviceChange::Removed,
            msg::AdviceActivated(_) => AdviceChange::Added,
            _ => return true,
        });
        let advice = msg_advice(msg);
        if let Some(a) = &advice
            && a.get_advisor_id() == self.advisor_id.get()
        {
            match change {
                AdviceChange::Removed => {
                    let mut list = self.messages.borrow_mut();
                    let me = Rc::as_ptr(a).cast::<()>();
                    if let Some(pos) = list.iter().position(|x| Rc::as_ptr(x).cast::<()>() == me) {
                        let removed = list.remove(pos);
                        drop(list);
                        drop(removed);
                    }
                }
                AdviceChange::Added => self.add_message(a),
                AdviceChange::Changed => {
                    let parent = self.panel_parent();
                    for id in ADVICE_CHANGED_WIN_IDS {
                        let w = self.child(&parent, id).expect("GetChildWindowFromIDRecursive (no null check)");
                        w.set_flag(WIN_FLAG_2, true);
                    }
                }
            }
        }
        self.set_all_moods();
        self.update_body_text_ctrl();
        true
    }
}

impl Drop for AdvisorUIAdvisorWinProc {
    /// Drops the panel. Releases the map, the list and the advice list, then the heads' win procs and windows from 6 down to 0, then the remaining window handles.
    fn drop(&mut self) {
        self.message_map.get_mut().clear();
        self.messages.get_mut().clear();
        drop(self.advice_list.get_mut().take());
        for i in (0..7).rev() {
            drop(self.head_procs[i].get_mut().take());
        }
        for i in (0..7).rev() {
            drop(self.head_wins[i].get_mut().take());
        }
        drop(self.window.get_mut().take());
        drop(self.advisor.get_mut().take());
    }
}

impl WinProcInterface for AdvisorUIAdvisorWinProc {
    /// Answers interface queries without taking a reference.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZUNKNOWN || iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC
    }
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        AdvisorUIAdvisorWinProc::do_win_proc_message(self, win, msg)
    }
}

impl MessageTarget2Interface for AdvisorUIAdvisorWinProc {
    /// Non-virtual entry point that forwards to the message handler.
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorUIAdvisorWinProc::do_message(self, msg)
    }
}

#[cfg(test)]
mod tests_mood_and_registration;
