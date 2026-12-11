//! Module static initialiser not yet ported.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use av_iface::*;

/// Returns true (the message passes through) when there is no city, no tutorial system (`GetTutorialSystem`), or the city is not in tutorial mode (`IsTutorial`). Otherwise the decision is made by `FilterMessage`.
pub fn filter_ui_command_message(msg: &mut Message) -> bool {
    let Some(city) = ctx().try_city() else { return true };
    let Some(ts) = city.get_tutorial_system() else { return true };
    if !ts.is_tutorial() {
        return true;
    }
    ts.filter_message(msg)
}

/// Holds the same 22 name and text string constants as the tutorial task module, in the same order.
pub const SYSTEM_STRING_CONSTANTS: [(&str, &str); 22] = crate::tutorial_task::TASK_STRING_CONSTANTS;

/// Percentage constants 0.0 and 1.0, plus `k_zero` and `k_one`, are compile-time constants. The string constants above have refcount 0 and a destructor that runs at exit. Nothing needs to run at startup.
pub fn global_init() {}

use crate::tutorial_task::TutorialTask;
use crate::tutorial_ui_win_proc::TutorialUIWinProc;
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, Subscriptions, TargetRef};
use framework::{match_msg, subscriptions};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Class ID of the tutorial system: 0xaa3836fb.
pub const CLSID_TUTORIAL_SYSTEM: u32 = 0xaa38_36fb;
/// Interface ID for the first message target interface, which sits at offset 0x10 of the system.
pub const IID_IGZ_MESSAGE_TARGET: u32 = 0xe98b_2f57;
/// Interface ID for the second message target interface, which sits at offset 0x8 of the system.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// Cheat id that Init registers as "Tutorial". `DoMessage` matches on this id.
pub const K_CHEAT_TUTORIAL: u32 = 0x6a38_2baf;
/// The cheat code text is "Tutorial".
pub const K_CHEAT_CODE_TUTORIAL_STRING: &str = "Tutorial";
/// Message type used for cheat-code messages.
pub const K_MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
/// Message2 types that Init subscribes to and that `do_message` handles.
pub const K_MSG_END_TUTORIAL: u32 = <msg::EndTutorial as MessageId>::ID;
pub const K_MSG_CITY_START: u32 = <msg::CityInitC as MessageId>::ID;
pub const K_MSG_TUTORIAL_RESTART: u32 = <msg::TutorialRestart as MessageId>::ID;
/// The message types the tutorial system subscribes to, in order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::EndTutorial, msg::CityInitC, msg::TutorialRestart];
/// Message ids that `FilterMessage` forwards to the UI's button handler.
pub const K_FILTER_BUTTON_A: u32 = 0x2872_59f6;
pub const K_FILTER_BUTTON_B: u32 = 0x2872_59f7;
pub const K_FILTER_BUTTON_C: u32 = 0x49d9_93d4;

thread_local! {
    /// Singleton instance of the tutorial system.
    static INSTANCE: RefCell<Option<Weak<TutorialSystem>>> = const { RefCell::new(None) };
}

/// Returns the singleton tutorial system, if one exists.
pub fn instance() -> Option<Rc<TutorialSystem>> {
    INSTANCE.with(|s| s.borrow().as_ref().and_then(std::rc::Weak::upgrade))
}

/// Tutorial system object (0x68 bytes). Interface pointers sit at offsets 0x0 (system), 0x8 (message target 2), 0x10 (message target), 0x18 (serializable) and 0x20 (unknown base), with the refcount at 0x28.
/// Pointer members are declared first so that Rust's drop order matches the required teardown: the member at 0x60, then the vector at 0x48, then the member at 0x40.
pub struct TutorialSystem {
    me: Weak<TutorialSystem>,
    /// The tutorial UI, held as a counted reference to `TutorialUIWinProc`.
    pub ui: RefCell<Option<Rc<TutorialUIWinProc>>>,
    /// A byte vector that only the destructor frees. The constructor zeroes it on creation.
    pub unused_vector_48: RefCell<Vec<u8>>,
    /// The scripting context, held as a Lua interface.
    pub scripting_context: RefCell<Option<Rc<dyn LuaInterface>>>,
    /// The high byte of a four-byte value that the constructor zeroes. It records whether this is a
    /// tutorial.
    pub is_tutorial: Cell<u8>,
    /// The tutorial task number.
    pub task_number: Cell<i32>,
    /// The tutorial GUID. The constructor sets it to -1.
    pub guid: Cell<i32>,
    /// The constructor sets this to 3. It is never read.
    pub unused_value_38: Cell<i32>,
    /// Set by `endTutorial(false)`. While it is set, message 0x26c63343 restarts the tutorial.
    pub ended_without_deactivate: Cell<bool>,
    /// Set once message 0xea8ae29a has been handled.
    pub city_start_handled: Cell<bool>,
}

impl TutorialSystem {
    /// Constructor: sets the counter at 0x2c to 0, the current task to 0, the GUID to -1, the field at 0x38 to 3 and the flag at 0x3c to 0. Zeroes the 40 bytes at 0x40 and registers this object as the singleton instance.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ui: RefCell::new(None),
            unused_vector_48: RefCell::new(Vec::new()),
            scripting_context: RefCell::new(None),
            is_tutorial: Cell::new(0),
            task_number: Cell::new(0),
            guid: Cell::new(-1),
            unused_value_38: Cell::new(3),
            ended_without_deactivate: Cell::new(false),
            city_start_handled: Cell::new(false),
        });
        INSTANCE.with(|s| *s.borrow_mut() = Some(Rc::downgrade(&rc)));
        rc
    }

    fn target2(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4TutorialSystem alive") as TargetRef
    }

    fn ui(&self) -> Option<Rc<TutorialUIWinProc>> {
        self.ui.borrow().clone()
    }

    /// The `f60->Shutdown(); f60->Release(); f60 = 0; Release()` block of endTutorial and
    /// Shutdown: the UI is shut down while still held, then dropped.
    fn shut_down_ui(&self) {
        if let Some(ui) = self.ui() {
            ui_shutdown(&ui);
            let old = self.ui.borrow_mut().take();
            drop(old);
        }
    }

    /// Sets the tutorial index to the given value.
    pub fn reset_tutorial_index(&self, index: i32) {
        self.task_number.set(index);
    }

    /// Increments the tutorial index by one.
    pub fn increase_tutorial_number(&self) {
        self.task_number.set(self.task_number.get().wrapping_add(1));
    }

    /// Always returns true.
    /// Message 0xea8ae29a: acts once (flag at 0x3d), and only while in a tutorial. Starts the tutorial when the registry entry for the current GUID is active.
    /// Message 0xaa3840e6: if a UI is present, ends the tutorial with `Data1 == 0`.
    /// Message 0x26c63343: ends the tutorial with true while the flag at 0x3c is set.
    pub fn do_message2(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::CityInitC(_) => {
                if self.city_start_handled.get() || self.is_tutorial.get() == 0 {
                    return true;
                }
                let reg = registry();
                let active = reg.get_item(self.guid.get()).is_some_and(|i| i.active);
                if active {
                    self.start_tutorial();
                }
                self.city_start_handled.set(true);
            }
            msg::EndTutorial(m) => {
                if self.ui.borrow().is_none() {
                    return true;
                }
                self.end_tutorial(!m.completed);
            }
            msg::TutorialRestart(_) if self.ended_without_deactivate.get() => {
                self.end_tutorial(true);
            }
            _ => {}
        });
        true
    }

    /// Always returns true. Only cheat messages are handled. The message text (`String` or `EngineString`) is split into arguments the way a command line is split, and only the "Tutorial" cheat (matched as a 64-bit compare) proceeds. The first argument is lower-cased and compared exactly:
    /// - 3 args: `reset N` (with the game object: GetRegion()->ResetTutorialCity(N), startTutorial, ResetTutorialNumAndIndex(N, 0)); `save N` (N not 0 nor -1: in tutorial, GUID N, task 0, clear the flag at 0x3c, GetRegionalCity()->SetTutorialGUID(N), RequestSaveCity(true, false)); `step N` (ResetTutorialNumAndIndex(GUID, N)). N is parsed as an unsigned integer from argv[2].
    /// - 2 args: `save` (SetTutorialGUID(GUID), RequestSaveCity(true, false)); `next` (the UI's moveToNext); `quit` (with a UI, endTutorial(false)); `reset` (as above, with the GUID).
    pub fn do_message_gz(&self, msg: &Message) -> bool {
        if msg.msg_type != K_MSG_CHEAT {
            return true;
        }
        let text = cheat_text(msg);
        let args = script::lua::script_server::cmd_line(text.as_bytes());
        if msg.p1 != u64::from(K_CHEAT_TUTORIAL) {
            return true;
        }
        let lower = |i: usize| {
            let mut s = EngineString::from_str(&String::from_utf8_lossy(&args[i]));
            s.make_lower();
            s.as_str().to_string()
        };
        let num = |i: usize| (script::terp::convert_to_uint_ptr(&args[i]).trunc::<u32>()).cast_signed();
        match args.len() {
            3 => match lower(1).as_str() {
                "reset" => {
                    let n = num(2);
                    if let Some(app) = ctx().try_sc4() {
                        let region = app.get_region().expect("GetRegion null (the original crashes)");
                        region.reset_tutorial_city(n);
                        self.start_tutorial();
                        self.reset_tutorial_num_and_index(n, 0);
                    }
                }
                "save" => {
                    let n = num(2);
                    if (n.cast_unsigned()).wrapping_add(1) >= 2 {
                        self.is_tutorial.set(1);
                        self.guid.set(n);
                        self.task_number.set(0);
                        self.ended_without_deactivate.set(false);
                        let app = ctx().sc4();
                        app.get_regional_city()
                            .expect("GetRegionalCity null (the original crashes)")
                            .set_tutorial_guid(n);
                        app.request_save_city(true, false);
                    }
                }
                "step" => {
                    let n = num(2);
                    self.reset_tutorial_num_and_index(self.guid.get(), n);
                }
                _ => {}
            },
            2 => match lower(1).as_str() {
                "save" => {
                    let app = ctx().sc4();
                    let guid = self.guid.get();
                    app.get_regional_city()
                        .expect("GetRegionalCity null (the original crashes)")
                        .set_tutorial_guid(guid);
                    app.request_save_city(true, false);
                }
                "next" => {
                    if let Some(ui) = self.ui() {
                        ui_move_to_next(&ui);
                    }
                }
                "quit" => {
                    if self.ui.borrow().is_some() {
                        self.end_tutorial(false);
                    }
                }
                "reset" => {
                    if let Some(app) = ctx().try_sc4() {
                        let guid = self.guid.get();
                        let region = app.get_region().expect("GetRegion null (the original crashes)");
                        region.reset_tutorial_city(guid);
                        self.start_tutorial();
                        self.reset_tutorial_num_and_index(guid, 0);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        true
    }
}

impl Drop for TutorialSystem {
    /// Clears the singleton instance, then drops the members in the order described above.
    fn drop(&mut self) {
        INSTANCE.with(|s| {
            if let Ok(mut s) = s.try_borrow_mut() {
                *s = None;
            }
        });
    }
}

/// The text of a cheat message, read with no null check.
fn cheat_text(msg: &Message) -> String {
    msg.text().expect("cheat message without text (the original crashes)").as_str().to_string()
}

/// Returns the tutorial registry from the game context, with no null test.
fn registry() -> Rc<AppTutorialRegistry> {
    ctx().sc4().get_tutorial_registry()
}

/// `SL::spMS2` as the message server.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Sets the active flag of the tutorial registry entry for the given GUID.
fn registry_set_active(reg: &AppTutorialRegistry, guid: i32, active: bool) -> bool {
    reg.set_active(guid, active)
}

/// `SL::spView3D` (`_ZN2SL8spView3DE`).
fn sl_view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

/// The message target interface that init and shutdown hand to the component manager.
fn message_target(sys: &TutorialSystem) -> Rc<dyn av_win::rz::MessageTarget> {
    sys.me.upgrade().expect("cSC4TutorialSystem alive") as Rc<dyn av_win::rz::MessageTarget>
}

/// Registers this system's message target with the cheat code manager for the given message id.
fn ccm_add_notification(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, sys: &TutorialSystem, id: u32) {
    ccm.add_notification(&message_target(sys), id);
}

/// Registers a cheat code with the given id and text in the cheat code manager.
fn ccm_register_cheat_code(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, id: u32, text: &str) {
    ccm.register_cheat_code(id, text);
}

/// Removes the cheat code manager notification for this system's message target and the given id. Called on shutdown.
fn ccm_remove_notification(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, sys: &TutorialSystem, id: u32) {
    ccm.remove_notification(&message_target(sys), id);
}

/// Unregisters the cheat code with the given id. Called on shutdown.
fn ccm_unregister_cheat_code(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, id: u32) {
    ccm.unregister_cheat_code(id);
}

/// Initialises the tutorial UI.
fn ui_init(ui: &TutorialUIWinProc) -> bool {
    ui.init()
}

/// Shuts down the tutorial UI.
fn ui_shutdown(ui: &TutorialUIWinProc) -> bool {
    ui.shutdown()
}

/// Advances the tutorial UI to the next step.
fn ui_move_to_next(ui: &TutorialUIWinProc) {
    ui.move_to_next();
}

/// Passes a tutorial event to the UI.
fn ui_on_tutorial_event(ui: &TutorialUIWinProc, ev: TutorialSystem_eTutorialEvent) -> bool {
    ui.on_tutorial_event(ev.0.cast_signed())
}

/// Handles a button id in the UI. The result is ignored by `FilterMessage`.
fn ui_handle_buttons(ui: &TutorialUIWinProc, id: u32) -> u64 {
    ui.handle_buttons(id)
}

/// Shows UI hints to the user, and selects the disable-buttons function in the catalog window.
fn ui_show_ui_hints_for_users(ui: &TutorialUIWinProc) {
    ui.show_ui_hints_for_users(&mut TutorialUIWinProc::select_catalog_item);
}

/// A null view is not guarded against and would fault when dereferenced.
fn ui_handle_catalog_view(ui: &TutorialUIWinProc, view: Option<&Rc<dyn WinCatalogViewInterface>>) {
    let view = view.expect("HandleCatalogView(null) (the original crashes)");
    ui.handle_catalog_view(view);
}

/// Returns false when there is no 3D view. Otherwise picks the terrain under the mouse position. On a hit, converts the picked position to a cell on the city without a null check. The current task's kind and region then decide the outcome (see [`filter_left_mouse_click_decide`](crate::tutorial_ui_win_proc::filter_left_mouse_click_decide)).
fn ui_filter_left_mouse_click(ui: &TutorialUIWinProc, x: &mut i32, y: &mut i32, f: i32) -> bool {
    let Some(view) = sl_view3d() else { return false };
    let mut pos = [0.0f32; 3];
    let picked = if view.pick_terrain(*x, *y, &mut pos, false) {
        let city = ctx().city();
        let (mut cx, mut cz) = (0, 0);
        city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        Some((cx, cz))
    } else {
        None
    };
    let task = if picked.is_some() {
        ui.get_current_task().map(|t| {
            let kind = t.get_which_function().cast_unsigned();
            let r = TutorialTaskInterface::get_region(&*t);
            (kind, [r.x1, r.y1, r.x2, r.y2])
        })
    } else {
        None
    };
    let pending = std::cell::Cell::new(ui.click_pending());
    let allowed = crate::tutorial_ui_win_proc::filter_left_mouse_click_decide(&pending, picked, task, x, y, f);
    ui.put_click_pending(pending.get());
    allowed
}

/// Resets the tutorial number and index for the given GUID and index.
fn ui_reset_tutorial_num_and_index(ui: &TutorialUIWinProc, guid: i32, index: i32) -> i32 {
    ui.reset_tutorial_num_and_index(guid, index)
}

impl Object for TutorialSystem {
    // Answers the system's own interface, the serializable interface, and the two message target interfaces. Any other request falls back to the base unknown object's answer (IID 1).
    // AddRef and Release delegate to the base unknown object, with no side effect.
    framework::interfaces! { TutorialSystem {
        dyn TutorialSystemInterface,
        dyn Serializable,
        dyn av_win::rz::MessageTarget,
        dyn framework::message2::MessageTarget2Interface,
        dyn Object,
    } }
}

impl framework::message2::MessageTarget2Interface for TutorialSystem {
    /// Handles Message2 messages.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message2(msg)
    }
}

impl av_win::rz::MessageTarget for TutorialSystem {
    /// Handles messages.
    fn do_message(&self, msg: &mut Message) -> bool {
        self.do_message_gz(msg)
    }
}

impl TutorialSystemInterface for TutorialSystem {
    /// Always returns true.
    /// If the message service is present, subscribes the second message target to three message ids: 0xaa3840e6, 0xea8ae29a and 0x26c63343.
    /// If the cheat code manager is present and debug functionality is enabled, subscribes the first message target to id 0 and registers the "Tutorial" cheat (0x6a382baf).
    fn init(&self) -> bool {
        if let Some(ms2) = ms2() {
            let me = self.target2();
            SUBSCRIPTIONS.add(&*ms2, &me);
        }
        let Some(ccm) = ctx().try_ccm() else { return true };
        let app = ctx().sc4();
        if !app.get_debug_functionality_enabled() {
            return true;
        }
        ccm_add_notification(&*ccm, self, 0);
        ccm_register_cheat_code(&*ccm, K_CHEAT_TUTORIAL, K_CHEAT_CODE_TUTORIAL_STRING);
        true
    }

    /// Shuts the tutorial system down. With the CCM service present, removes its notification registration and unregisters the cheat code. Shuts down and drops the UI. With the message service present, removes notifications for the three message types. Returns true.
    fn shutdown(&self) -> bool {
        if let Some(ccm) = ctx().try_ccm() {
            ccm_remove_notification(&*ccm, self, 0);
            ccm_unregister_cheat_code(&*ccm, K_CHEAT_TUTORIAL);
        }
        self.shut_down_ui();
        if let Some(ms2) = ms2() {
            let me = self.target2();
            SUBSCRIPTIONS.remove(&*ms2, &me);
        }
        true
    }

    /// Starts a tutorial. If there is no UI, creates one and initialises it. Marks the system as in a tutorial and clears the auxiliary flag. Returns the result of marking the tutorial GUID active in the registry.
    fn start_tutorial(&self) -> bool {
        if self.ui.borrow().is_none() {
            let ui = TutorialUIWinProc::new();
            *self.ui.borrow_mut() = Some(ui.clone());
            ui_init(&ui);
        }
        if self.is_tutorial.get() == 0 {
            self.is_tutorial.set(1);
        }
        self.ended_without_deactivate.set(false);
        let reg = registry();
        registry_set_active(&reg, self.guid.get(), true)
    }

    /// Ends the tutorial. Shuts down and drops the UI. If `deactivate` is set, marks the tutorial GUID inactive in the registry. With the 3D view present, closes the tertiary menu, then the secondary menu. Clears the in-tutorial state and sets the auxiliary flag to `!deactivate`.
    fn end_tutorial(&self, deactivate: bool) {
        self.shut_down_ui();
        if deactivate {
            let reg = registry();
            registry_set_active(&reg, self.guid.get(), false);
        }
        if let Some(v) = sl_view3d() {
            v.close_tertiary_menu();
            v.close_secondary_menu();
        }
        self.is_tutorial.set(0);
        self.ended_without_deactivate.set(!deactivate);
    }

    /// Returns the scripting context. The advisor system's context from the current city is fetched on the first call and cached; later calls return the cached value. No null checks are made.
    fn get_scripting_context(&self) -> Option<Rc<dyn LuaInterface>> {
        if let Some(c) = self.scripting_context.borrow().clone() {
            return Some(c);
        }
        let city = av_iface::prelude::ctx().city();
        let adv = city.get_advisor_system().expect("GetAdvisorSystem null (the original crashes)");
        let ctx = adv.get_scripting_context();
        let old = std::mem::replace(&mut *self.scripting_context.borrow_mut(), ctx.clone());
        drop(old);
        ctx
    }

    /// Returns whether a tutorial is active.
    fn is_tutorial(&self) -> bool {
        self.is_tutorial.get() != 0
    }

    /// Edge scrolling is allowed when there is no UI or no current task. Otherwise it depends on whether the current task allows it.
    fn is_edge_scrolling_allowed(&self) -> bool {
        let Some(ui) = self.ui() else { return true };
        let Some(task) = ui.get_current_task() else { return true };
        task.is_edge_scrolling_allowed() != 0
    }

    /// Returns the UI's current task, or `None` when there is no UI.
    fn get_current_task(&self) -> Option<Rc<dyn TutorialTaskInterface>> {
        let ui = self.ui()?;
        let t: Option<Rc<TutorialTask>> = ui.get_current_task();
        t.map(|t| t as Rc<dyn TutorialTaskInterface>)
    }

    /// Returns the tutorial task number.
    fn get_tutorial_task_number(&self) -> i32 {
        self.task_number.get()
    }

    /// Returns the tutorial GUID.
    fn get_tutorial_guid(&self) -> i32 {
        self.guid.get()
    }

    /// Handles only message type 3. Messages with IDs 0x287259f6 or 0x287259f7 pass their p2 field to the UI's button handler. Message ID 0x49d993d4 passes its p3 field. Values are truncated to 32 bits. Returns true.
    fn filter_message(&self, msg: &mut Message) -> bool {
        if msg.msg_type != 3 {
            return true;
        }
        let v = match msg.p1.trunc::<u32>() {
            K_FILTER_BUTTON_A | K_FILTER_BUTTON_B => msg.p2,
            K_FILTER_BUTTON_C => msg.p3,
            _ => return true,
        };
        if let Some(ui) = self.ui() {
            ui_handle_buttons(&ui, v.trunc::<u32>());
        }
        true
    }

    /// Forwards the show-hints request to the UI, if one exists.
    fn show_ui_hints_for_users(&self) {
        if let Some(ui) = self.ui() {
            ui_show_ui_hints_for_users(&ui);
        }
    }

    /// Forwards the catalog view to the UI's catalog handler, if a UI exists. Returns true.
    fn handle_catalog_menu(&self, view: Option<&Rc<dyn WinCatalogViewInterface>>) -> bool {
        if let Some(ui) = self.ui() {
            ui_handle_catalog_view(&ui, view);
        }
        true
    }

    /// Returns true when there is no UI. Otherwise forwards the click coordinates and flags to the UI's click filter and returns its result.
    fn filter_left_mouse_click(&self, x: &mut i32, y: &mut i32, flags: i32) -> bool {
        match self.ui() {
            Some(ui) => ui_filter_left_mouse_click(&ui, x, y, flags),
            None => true,
        }
    }

    /// Returns false when there is no UI. Otherwise asks the UI to reset using the GUID and index, stores the returned value as the task number and the GUID as the tutorial GUID, and returns true.
    fn reset_tutorial_num_and_index(&self, guid: i32, index: i32) -> bool {
        let Some(ui) = self.ui() else { return false };
        let n = ui_reset_tutorial_num_and_index(&ui, guid, index);
        self.guid.set(guid);
        self.task_number.set(n);
        true
    }

    /// Forwards the event to the UI, if one exists. Returns true.
    fn on_tutorial_event(&self, ev: TutorialSystem_eTutorialEvent) -> bool {
        if let Some(ui) = self.ui() {
            ui_on_tutorial_event(&ui, ev);
        }
        true
    }
}

impl Serializable for TutorialSystem {
    /// If the stream has no error, writes version 2 as a 16-bit value, then the in-tutorial flag as a byte, then the task number and GUID as signed 32-bit values. Returns true only if the stream has no error.
    fn write(&self, s: &dyn OStream) -> bool {
        if !s.get_error() {
            s.set_uint16(2);
            s.set_uint8(self.is_tutorial.get());
            s.set_sint32(self.task_number.get());
            s.set_sint32(self.guid.get());
        }
        !s.get_error()
    }

    /// Returns false if the stored version is not 2. Otherwise, if the stream has no error, reads the in-tutorial flag, task number and GUID, then converts the GUID with `WhichToGUID`. That conversion does not use this instance, so no registry lookup is made. Returns true only if the stream has no error.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        if !s.get_error() {
            // Reads the raw byte straight into `is_tutorial`. Writing gives the same byte back
            // unchanged.
            let mut b = self.is_tutorial.get();
            s.get_uint8(&mut b);
            self.is_tutorial.set(b);
            let mut t = self.task_number.get();
            s.get_sint32(&mut t);
            self.task_number.set(t);
            let mut g = self.guid.get();
            s.get_sint32(&mut g);
            self.guid.set(AppTutorialRegistry::which_to_guid(g));
        }
        !s.get_error()
    }

    framework::gzclsid! {
        /// Returns the class identifier 0xaa3836fb.
        return CLSID_TUTORIAL_SYSTEM
    }
}
