//! Tracks advisor popups: holds the started flag, the queue of advice to show, and the currently open dialog.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_advisors::advisor_ui_image_win_proc::AdvisorUIImageWinProc;
use av_iface::AdviceInterface;
use av_win::message::Message;
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use framework::Object;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Answers the generic unknown interface.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Answers the tracker's own interface ID.
pub const IID_ADVISOR_POPUP_TRACKER: u32 = 0x4522_94aa;
/// Answers the message-target-2 interface.
pub const IID_IGZMESSAGETARGET2: u32 = 0x2a5a_754d;

/// The three message types that Init subscribes to and Shutdown cancels, in this order.
pub const NOTIFICATIONS: Subscriptions = subscriptions![msg::AdviceActivated, msg::CheckPopups, msg::CityPreShutdown];
/// The message that Init posts to itself.
pub const MSG_CHECK_POPUPS: u32 = <msg::CheckPopups as MessageId>::ID;

pub struct AdvisorPopupTracker {
    me: Weak<AdvisorPopupTracker>,
    initialized: Cell<bool>,
    /// The list of advice entries currently shown, each held as a shared reference.
    pub advice: RefCell<Vec<Rc<dyn AdviceInterface>>>,
    /// The head window proc of the open advisor dialog, set by `setup_dialog`.
    pub dialog: RefCell<Option<Rc<AdvisorUIImageWinProc>>>,
}

/// `SL::spMS2` kept as `dyn Any`: the framework's concrete service or an
/// `Rc<dyn MessageServer2Interface>` wrapped (as in av-advisors/src/advisor.rs).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

impl AdvisorPopupTracker {
    /// Starts with refcount 0, not started, an empty list and no dialog.
    pub fn new() -> Rc<AdvisorPopupTracker> {
        Rc::new_cyclic(|me| AdvisorPopupTracker {
            me: me.clone(),
            initialized: Cell::new(false),
            advice: RefCell::new(Vec::new()),
            dialog: RefCell::new(None),
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4AdvisorPopupTracker vivo") as TargetRef
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized.get()
    }

    /// If already started, returns true. Otherwise, through the message service, subscribes to the three notification types, marks itself started, and posts a check-popups message to itself.
    /// The post uses the message service without testing for null; here the `expect` takes the place of a crash.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        let ms2 = sl_ms2();
        if let Some(ms2) = &ms2 {
            let t = self.target();
            NOTIFICATIONS.add(&**ms2, &t);
        }
        self.initialized.set(true);
        let msg: MessageRef = msg::make::<msg::CheckPopups>(&msg::CheckPopups::default());
        let ms2 = ms2.expect("cSC4AdvisorPopupTracker::Init: SL::spMS2 null (the original does not test)");
        ms2.general_message_post_to_target(&msg, &self.target());
        self.initialized.get()
    }

    /// If not started, returns true. Otherwise, through the message service, removes the three subscriptions, clears the started flag and returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        if let Some(ms2) = sl_ms2() {
            let t = self.target();
            NOTIFICATIONS.remove(&*ms2, &t);
        }
        self.initialized.set(false);
        true
    }
}

impl Drop for AdvisorPopupTracker {
    /// Releases the dialog and clears the list; the Rcs do both, in that order.
    fn drop(&mut self) {
        self.dialog.borrow_mut().take();
        self.advice.borrow_mut().clear();
    }
}

/// Interface identity for this tracker.
impl framework::object::InterfaceId for AdvisorPopupTracker {
    const IID: u32 = IID_ADVISOR_POPUP_TRACKER;
}
framework::role_slot!(AdvisorPopupTracker);

impl Object for AdvisorPopupTracker {
    // Exposes the tracker's interfaces; its own interface ID maps to the concrete face.
    // AddRef and Release use the defaults, which have no side effects.
    framework::interfaces! { AdvisorPopupTracker {
        dyn Object,
        dyn MessageTarget2Interface,
        struct AdvisorPopupTracker,
    } }
}

/// The parameter of the dialog window with the advice (SetParam/GetParam -358673472).
pub const PARAM_ADVICE: u32 = 0xea9f_13c0;
/// IID of the AdviceInterface requested from the parameter's variant (-1979058699).
pub const IID_ADVICE: u32 = 0x8a09_f5f5;
/// Window messages: attach/detach (-1564505387/-1564505386, always handled), command (3,
/// button 678582774 closes), and the click on an HTML link (3836239249).
pub const MSG_ATTACH: u32 = 0xa2c0_2ad5;
pub const MSG_COMMAND: u32 = 3;
pub const BUTTON_CLOSE: u64 = 678_582_774;
pub const MSG_HTML_LINK: u32 = 0xe4a8_5d91;

/// Reads the advice from the parameter's variant: the unknown-interface value stored by `setup_dialog` (type 16).
/// Any other type, a null pointer or a refused interface ID gives None.
fn variant_advice(v: &av_win::rz::SharedVariant) -> Option<Rc<dyn AdviceInterface>> {
    v.borrow().get_val_unknown::<dyn AdviceInterface>()
}

impl MessageTarget2Interface for AdvisorPopupTracker {
    /// Delegates to [`AdvisorPopupTracker::do_message_with`], supplying the game's calls.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_with(msg, &mut RealPopupCalls)
    }
}

/// Dialog script group; the instance depends on mood: below 3 uses 0x4a5a89d4, otherwise 0x4a5a89d5.
pub const POPUP_SCRIPT_GROUP: u32 = 0x96a0_06b0;
pub const POPUP_SCRIPT_GOOD: u32 = 0x4a5a_89d4;
pub const POPUP_SCRIPT_BAD: u32 = 0x4a5a_89d5;
/// The id of the created window (`CreateWindowFromScript`, 0x4a9db60c) and the requested IID (WinGenInterface).
pub const POPUP_WINDOW_ID: u32 = 0x4a9d_b60c;
/// The new-advice message and the one that empties the queue (city pre-shutdown).
pub const MSG_ADVICE_NEW: u32 = <msg::AdviceActivated as MessageId>::ID;
pub const MSG_CLEAR_POPUPS: u32 = <msg::CityPreShutdown as MessageId>::ID;
/// Advice flag bits: 0x4000 marks advice as in the popup queue; 0x2000 (checked together with 0x4000 as 0x6000) marks it as already shown; 0x1000 requests SetFlags(8, 1) after the dialog closes.
pub const ADVICE_FLAG_QUEUED: u32 = 0x4000;

/// Opt-in switch for automated perf runs: with `AVENUE_AUTO_DISMISS_POPUPS=1` blocking advisor popups are
/// skipped (the advice is dequeued and marked closed) so the simulation keeps running. Never on by default
/// and never in deterministic mode.
pub fn auto_dismiss_popups_enabled() -> bool {
    auto_dismiss_from(framework::clock::deterministic(), std::env::var("AVENUE_AUTO_DISMISS_POPUPS").ok().as_deref())
}

/// Pure decision behind [`auto_dismiss_popups_enabled`].
fn auto_dismiss_from(deterministic: bool, var: Option<&str>) -> bool {
    !deterministic && var == Some("1")
}

/// The advice a message carries as its typed object payload. The outer `None` is a message
/// without an object; the inner one an object that is not an advice.
// The outer `None` (no object) and the inner one (not an advice) are different outcomes.
#[allow(clippy::option_option)]
fn msg_advice(msg: &MessageRef) -> Option<Option<Rc<dyn AdviceInterface>>> {
    let m = msg::AsMessage2::as_message2(&**msg);
    m.get_unknown()?;
    debug_assert_eq!(IID_ADVICE, <dyn AdviceInterface as framework::object::InterfaceId>::IID);
    Some(framework::message2::take_unknown::<dyn AdviceInterface>(m))
}

/// External calls made by `do_message` beyond its own body, reached through `av_iface::sl`.
/// Defaults stand in for the game's behaviour, or a todo! where access is not yet available; the comparison test records every call.
pub trait PopupTrackerCalls {
    /// Returns `None` if the framework or the simulator service is missing; otherwise whether the
    /// simulator is paused.
    fn simulator_paused(&mut self) -> Option<bool> {
        ctx().try_simulator().map(|s| s.is_paused())
    }
    /// Checks whether it is safe to show popup modal dialogs, using the av_win key-state query, the window manager and the city service.
    fn popup_modal_dialogs_safe(&mut self) -> bool {
        let wm = av_win::services::wm().map(WmUtil);
        let city = ctx().try_city().map(CityUtil);
        let key: &dyn Fn(i32) -> i16 = &av_win::controls::text_edit::get_key_state;
        let svc = ::av_lib::utility::UtilityServices {
            get_key_state: Some(key),
            wm: wm.as_ref().map(|w| w as &dyn ::av_lib::utility::WinMgrUtil),
            city: city.as_ref().map(|c| c as &dyn ::av_lib::utility::CityLock),
            ..Default::default()
        };
        ::av_lib::utility::get_popup_modal_dialogs_safe(&svc)
    }
    /// Checks whether popup modal dialogs are enabled, using the application service.
    fn popup_modal_dialogs_enabled(&mut self) -> bool {
        let app = ctx().try_sc4().map(AppUtilRef);
        let svc = ::av_lib::utility::UtilityServices {
            app: app.as_ref().map(|a| a as &dyn ::av_lib::utility::AppUtil),
            ..Default::default()
        };
        ::av_lib::utility::get_popup_modal_dialogs_enabled(&svc)
    }
    /// Reads the popups-enabled byte (byte 3851) from the preferences service; the pointer is read without a null check.
    /// The preferences come through the `PreferencesBytes` seam of `video_preferences`.
    fn preferences_popups(&mut self) -> bool {
        crate::video_preferences::preferences_bytes()
            .expect("SL::spPreferences (the original reads +0xf0b without testing)")
            .u8_at(0xf0b)
            != 0
    }
    /// Returns `None` if the vehicle manager is missing; otherwise whether it is in driving mode.
    fn vehicle_manager_driving(&mut self) -> Option<bool> {
        ctx().try_vehicle_manager().map(|v| v.is_driving_mode())
    }
    /// Creates a window from the popup's UI script through the UI script service supplied by [`set_services`].
    /// The window is only returned if it implements the window-generator interface.
    fn create_window_from_script(&mut self, instance: u32) -> Option<WinRef> {
        let game = ::av_lib::utility::GameServices::get();
        let svc = game.util();
        let key = av_iface::PersistResourceKey { type_id: 0, group_id: POPUP_SCRIPT_GROUP, instance_id: instance };
        let w = ::av_lib::utility::create_window_from_script_key(&key, None, POPUP_WINDOW_ID, &svc)?;
        av_win::controls::r#gen::as_win_gen(&*w)?;
        Some(w)
    }
    /// Pauses the game for its lifetime with flags (false, false, true, true) and resumes it on drop.
    /// The simulation and application come from the same services the game-pause helper uses.
    fn auto_game_pause(&mut self) -> AutoGamePause {
        AutoGamePause::new(false, false, true, true)
    }
    /// Sets this tracker as the window procedure of the window's generic control.
    fn set_win_proc(&mut self, t: &AdvisorPopupTracker, win: &WinRef) {
        if let Some(g) = av_win::controls::r#gen::as_win_gen(&**win) {
            let p: Rc<dyn WinProcInterface> = t.me.upgrade().expect("this");
            g.set_win_proc(Some(p));
        }
    }
    fn setup_dialog(&mut self, t: &AdvisorPopupTracker, win: &WinRef, advice: &Rc<dyn AdviceInterface>) {
        t.setup_dialog(win, advice);
    }
    /// Restores the saved location of the window, as a modal-style placement.
    fn restore_window_location(&mut self, win: &WinRef) {
        ctx().win_location_saver().restore_window_location(Some(win), true);
    }
    /// Shows the window as a modal window through the window manager.
    fn do_modal_win(&mut self, win: &WinRef) {
        av_win::services::wm().expect("RZ::WM()").do_modal_win(win);
    }
    /// Saves the current location of the window so it can be restored later.
    fn save_window_location(&mut self, win: &WinRef) {
        ctx().win_location_saver().save_window_location(Some(win));
    }
    /// Gives keyboard focus to the 3D view window through the window manager.
    fn focus_view3d_win(&mut self) {
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.set_focus(ctx().try_view3d_win().as_ref());
    }
}

/// The window manager, used as the game's utility code uses it: the modal check and flushing the input queue.
struct WmUtil(Rc<av_win::mgr::WindowManager>);
impl ::av_lib::utility::WinMgrUtil for WmUtil {
    fn flush_input_message_queue(&self) {
        self.0.flush_input_message_queue();
    }
    fn is_modal(&self) -> bool {
        self.0.is_modal()
    }
}
/// The city service, used as the city lock.
struct CityUtil(Rc<dyn av_iface::CityInterface>);
impl ::av_lib::utility::CityLock for CityUtil {
    fn ui_get_lock_count(&self) -> i32 {
        ::av_lib::utility::CityLock::ui_get_lock_count(&*self.0)
    }
}
/// `SL::spSC4` como `AppUtil`.
struct AppUtilRef(Rc<dyn av_iface::ApplicationInterface>);
impl ::av_lib::utility::AppUtil for AppUtilRef {
    fn get_popup_dialogs_enabled(&self) -> bool {
        ::av_lib::utility::AppUtil::get_popup_dialogs_enabled(&*self.0)
    }
    fn hidden_pause_clock(&self, pause: bool) {
        ::av_lib::utility::AppUtil::hidden_pause_clock(&*self.0, pause);
    }
}
/// `SL::spSimulator` como `SimulatorPause`.
struct SimUtil(Rc<dyn av_iface::SimulatorInterface>);
impl ::av_lib::utility::SimulatorPause for SimUtil {
    fn hidden_pause(&self) {
        ::av_lib::utility::SimulatorPause::hidden_pause(&*self.0);
    }
    fn hidden_resume(&self) {
        ::av_lib::utility::SimulatorPause::hidden_resume(&*self.0);
    }
}

/// AutoGamePause with its services owned (av_lib's borrows them; the guard
/// [`PopupTrackerCalls::auto_game_pause`] returns lives past the call).
pub struct AutoGamePause {
    flags: [bool; 4],
    sim: Option<SimUtil>,
    app: Option<AppUtilRef>,
}

impl AutoGamePause {
    /// Pauses the game with these four flags when created.
    fn new(graphics: bool, animation: bool, simulation: bool, clock: bool) -> Self {
        let p = Self {
            flags: [graphics, animation, simulation, clock],
            sim: ctx().try_simulator().map(SimUtil),
            app: ctx().try_sc4().map(AppUtilRef),
        };
        p.game_pause(true);
        p
    }
    fn game_pause(&self, pause: bool) {
        let svc = ::av_lib::utility::UtilityServices {
            sim: self.sim.as_ref().map(|s| s as &dyn ::av_lib::utility::SimulatorPause),
            app: self.app.as_ref().map(|a| a as &dyn ::av_lib::utility::AppUtil),
            ..Default::default()
        };
        let f = self.flags;
        ::av_lib::utility::pause_game(pause, f[0], f[1], f[2], f[3], &svc);
    }
}

impl Drop for AutoGamePause {
    /// Unpauses the game with the same flags when dropped.
    fn drop(&mut self) {
        self.game_pause(false);
    }
}

/// As chamadas do jogo.
pub struct RealPopupCalls;
impl PopupTrackerCalls for RealPopupCalls {}

/// The dialog's HTML child, found recursively by ID 2.
pub const POPUP_HTML_CHILD_ID: u32 = 2;
/// Interface ID of the window HTML interface.
pub const IID_IGZ_WIN_HTML: u32 = 0x4a11_fd4a;
/// Fonts for the title and text, looked up from the system font manager.
pub const FONT_POPUP_TITLE: u32 = 0x4a80_9914;
pub const FONT_POPUP_TEXT: u32 = 0x4a80_9915;
/// Initial font name used for both title and text strings.
pub const POPUP_DEFAULT_FONT: &str = "Arta";
/// Flag cleared on the HTML window.
pub const POPUP_HTML_CLEAR_FLAG: i32 = 0x40;
/// Base URL given to the HTML document.
pub const POPUP_BASE_URL: &str = "sc4://";
/// The child window, found recursively by ID 5, that moves down as the dialog grows.
pub const POPUP_MOVED_CHILD_ID: u32 = 5;
/// The window-generator child of the head, found recursively by ID 4.
pub const POPUP_IMAGE_CHILD_ID: u32 = 4;
/// Maximum height the dialog may grow to.
pub const POPUP_MAX_H: i32 = 450;

/// The dialog's HTML window, through the operations that `setup_dialog` uses.
pub trait PopupHTML {
    fn as_igz_win(&self) -> WinRef;
    fn clear_flag(&self, flag: i32);
    fn set_document(&self, html: &[u8], base_url: &str);
    /// Returns the document size as (width, height).
    fn get_document_size(&self) -> (i32, i32);
}

/// The HTML window seen through its HTML interface.
struct PopupHTMLRef(WinRef);

impl PopupHTMLRef {
    fn html(&self) -> &av_win::html::WinHTML {
        av_win::html::as_html(&*self.0).expect("cGZWinHTML")
    }
}

impl PopupHTML for PopupHTMLRef {
    /// Returns this window as a generic window.
    fn as_igz_win(&self) -> WinRef {
        self.0.clone()
    }
    fn clear_flag(&self, flag: i32) {
        self.html().clear_html_flag(flag);
    }
    fn set_document(&self, html: &[u8], base_url: &str) {
        self.html().set_document(html, base_url);
    }
    fn get_document_size(&self) -> (i32, i32) {
        self.html().get_document_size()
    }
}

/// Looks up the HTML child of the window, found recursively at the popup child id.
///  The lookup succeeds only if the child answers to the HTML window interface.
fn popup_html_child(win: &WinRef) -> Option<Rc<dyn PopupHTML>> {
    let w = win.get_child_as_recursive(POPUP_HTML_CHILD_ID, IID_IGZ_WIN_HTML)?;
    av_win::html::as_html(&*w)?;
    Some(Rc::new(PopupHTMLRef(w)))
}

/// The name, bold style (`GetStyle(1)`) and HTML size (`(GetSize() * 4 + 8) / 18`, unsigned) of a WCM font. Without a font, the name is "Arta", there is no bold and the size is `no_font_size`.
fn popup_font(font: Option<Rc<dyn av_win::draw::FontInterface>>, no_font_size: u32) -> (String, bool, u32) {
    match font {
        Some(f) => {
            let name = f.get_name();
            let bold = f.get_style_bit(1);
            let size = f.get_size().wrapping_mul(4).wrapping_add(8) / 18;
            (name, bold, size)
        }
        None => (POPUP_DEFAULT_FONT.to_string(), false, no_font_size),
    }
}

/// The document built by formatting a string: the text (red when mood is below 3, otherwise blue), the background of the HTML window, the link (yellow or blue) and two paragraphs with font, size and bold (`<B>`/`</B>`).
#[allow(clippy::too_many_arguments)]
pub fn popup_document(
    mood: i32,
    fill: (u8, u8, u8),
    title_font: &(String, bool, u32),
    title: &str,
    text_font: &(String, bool, u32),
    message: &str,
) -> String {
    let good = mood < 3;
    let (tr, tg, tb) = if good { (0x72, 0x39, 0x39) } else { (0x39, 0x44, 0x72) };
    let (lr, lb) = if good { (0xff, 0) } else { (0, 0xff) };
    let b = |on: bool| if on { "<B>" } else { "" };
    let eb = |on: bool| if on { "</B>" } else { "" };
    format!(
        "<HTML><HEAD></HEAD><BODY TEXT=\"#{tr:02x}{tg:02x}{tb:02x}\" BGCOLOR=\"#{:02x}{:02x}{:02x}\" LINK=\"#{lr:02x}{:02x}{lb:02x}\"><P><FONT FACE=\"{}\" SIZE={}>{}{}{}</FONT></P><P><FONT FACE=\"{}\" SIZE={}>{}{}{}</FONT></P></BODY></HTML>",
        fill.0,
        fill.1,
        fill.2,
        0,
        title_font.0,
        title_font.2.cast_signed(),
        b(title_font.1),
        title,
        eb(title_font.1),
        text_font.0,
        text_font.2.cast_signed(),
        b(text_font.1),
        message,
        eb(text_font.1),
    )
}

impl AdvisorPopupTracker {
    /// Finds the HTML child (`GetChildAsRecursive(2, 0x4a11fd4a)`) and does the rest in [`Self::setup_dialog_with`]. The window and advice are plain references, so no null tests are needed here.
    pub fn setup_dialog(&self, win: &WinRef, advice: &Rc<dyn AdviceInterface>) {
        let html = popup_html_child(win);
        self.setup_dialog_with(win, advice, html);
    }

    /// With the HTML child: takes the two fonts from `WCM()` (without checking it for null), takes the background color of the HTML window, clears flag 0x40, and sets the document ([`popup_document`]) with base `sc4://`. If the document's height plus 20 exceeds the HTML window's height, the dialog grows by the difference (at most 450), the HTML window grows too, and child 5 moves down by the same amount.
    /// The dialog is centered on its parent, using integer division.
    /// Sets parameter `0xea9f13c0` to a new variant holding the advice.
    /// With the image child 4: replaces and releases the stored advisor image window proc with a new one for the advisor ID, enables it, forces the mood, and sets it as the child's window proc.
    // The unit tests of this module call it with an owned `Option`.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "the owned HTML handle comes from popup_html_child and is passed down"
    )]
    pub fn setup_dialog_with(&self, win: &WinRef, advice: &Rc<dyn AdviceInterface>, html: Option<Rc<dyn PopupHTML>>) {
        if let Some(html) = &html {
            let wcm = av_win::services::wcm().expect("RZ::WCM() (the original does not test)");
            let title_font = wcm.system_font(FONT_POPUP_TITLE.cast_signed());
            let text_font = wcm.system_font(FONT_POPUP_TEXT.cast_signed());
            let title_font = popup_font(title_font, 4);
            let text_font = popup_font(text_font, 3);
            let fill = html.as_igz_win().get_fill_color_rgb3();
            html.clear_flag(POPUP_HTML_CLEAR_FLAG);
            let mood = advice.get_mood();
            let title = advice.get_text_title();
            let message = advice.get_text_message();
            let doc = popup_document(mood, fill, &title_font, title.as_str(), &text_font, message.as_str());
            html.set_document(doc.as_bytes(), POPUP_BASE_URL);
            let (_, doc_h) = html.get_document_size();
            let doc_h = doc_h.wrapping_add(20);
            let area = html.as_igz_win().get_area();
            let html_h = area.bottom.wrapping_sub(area.top);
            let mut grow = doc_h.wrapping_sub(html_h);
            if grow > 0 {
                if win.get_h().wrapping_add(grow) > POPUP_MAX_H {
                    grow = POPUP_MAX_H.wrapping_sub(win.get_h());
                }
                let w = win.get_w();
                let h = win.get_h().wrapping_add(grow);
                win.set_size(w, h);
                html.as_igz_win().set_size(area.right.wrapping_sub(area.left), html_h.wrapping_add(grow));
                if let Some(child) = win.get_child_window_from_id_recursive(POPUP_MOVED_CHILD_ID) {
                    let l = child.get_l();
                    let t = child.get_t().wrapping_add(grow);
                    child.win_move_to(l, t);
                }
            }
        }
        if let Some(parent) = win.get_parent_win() {
            let x = parent.get_w().wrapping_sub(win.get_w()) / 2;
            let y = parent.get_h().wrapping_sub(win.get_h()) / 2;
            win.win_move_to(x, y);
        }
        let unknown: Rc<dyn Object> = advice.clone();
        win.set_param(PARAM_ADVICE, Some(av_win::rz::variant(framework::variant::VariantValue::from(Some(unknown)))));
        if let Some(image) = win.get_child_as_recursive(POPUP_IMAGE_CHILD_ID, av_win::ids::IID_IGZWINGEN) {
            let proc_ = AdvisorUIImageWinProc::new(advice.get_advisor_id());
            let old = self.dialog.replace(Some(proc_.clone()));
            drop(old);
            proc_.enable(true);
            proc_.force_mood(advice.get_mood());
            if let Some(g) = av_win::controls::r#gen::as_win_gen(&*image) {
                g.set_win_proc(Some(proc_ as Rc<dyn WinProcInterface>));
            }
        }
    }

    /// Always returns true.
    /// A message's advice, unless it already has flags 0x6000 set, goes to the back of the queue and is marked with flag 0x4000. The tracker then reposts a message (check-popups) to itself through the message target, without a null check.
    /// On the check-popups message: if the queue is empty, or there is no city or no advisors' system, nothing happens. When the simulation is paused, only the repost happens. Otherwise the first queued advice is taken out and its flag 0x4000 is cleared. It is shown only if modal popups and popups are enabled in preferences, its priority is at least the advice popup threshold, the tutorial is not running and the vehicle manager is not in driving mode. Then the script's dialog (chosen by mood) is created, paused, given its window proc, set up, positioned, shown modally, has its saved position restored, and gives focus to the 3D view. If flag 0x1000 was set, flag 8 is set too. If the queue still has entries, the same message is reposted.
    /// On the city pre-shutdown message the queue is emptied.
    pub fn do_message_with(&self, msg: &MessageRef, c: &mut dyn PopupTrackerCalls) -> bool {
        match_msg!(msg {
            msg::AdviceActivated(_) => {
                let Some(a) = msg_advice(msg) else { return true };
                if let Some(a) = a
                    && !a.check_flags(0x6000)
                {
                    self.advice.borrow_mut().push(a.clone());
                    a.set_flags(ADVICE_FLAG_QUEUED.cast_signed(), true);
                    let m: MessageRef = msg::make::<msg::CheckPopups>(&msg::CheckPopups::default());
                    sl_ms2()
                        .expect("SL::spMS2 null (the original does not test)")
                        .general_message_post_to_target(&m, &self.target());
                }
                true
            }
            msg::CheckPopups(_) => {
                if self.advice.borrow().is_empty() {
                    return true;
                }
                let Some(city) = ctx().try_city() else { return true };
                let Some(advisors) = city.get_advisor_system() else { return true };
                let paused = c.simulator_paused();
                if paused != Some(true) && c.popup_modal_dialogs_safe() {
                    let a = self.advice.borrow_mut().remove(0);
                    let tutorial = city.get_tutorial_system();
                    if !auto_dismiss_popups_enabled()
                        && c.popup_modal_dialogs_enabled()
                        && c.preferences_popups()
                        && a.get_priority() >= advisors.get_advice_popup_priority_threshold()
                        && !tutorial.is_some_and(|t| t.is_tutorial())
                        && c.vehicle_manager_driving() != Some(true)
                    {
                        let inst = if a.get_mood() < 3 { POPUP_SCRIPT_GOOD } else { POPUP_SCRIPT_BAD };
                        if av_win::question::hosted() {
                            Self::ask_advice(c, inst, &a);
                        } else if let Some(w) = c.create_window_from_script(inst) {
                            let pause = c.auto_game_pause();
                            c.set_win_proc(self, &w);
                            c.setup_dialog(self, &w, &a);
                            c.restore_window_location(&w);
                            c.do_modal_win(&w);
                            c.save_window_location(&w);
                            c.focus_view3d_win();
                            if a.check_flags(0x1000) {
                                a.set_flags(8, true);
                            }
                            drop(pause);
                        }
                    }
                    a.set_flags(ADVICE_FLAG_QUEUED.cast_signed(), false);
                }
                if !self.advice.borrow().is_empty() {
                    sl_ms2()
                        .expect("SL::spMS2 null (the original does not test)")
                        .general_message_post_to_target(msg, &self.target());
                }
                true
            }
            msg::CityPreShutdown(_) => {
                self.advice.borrow_mut().clear();
                true
            }
            _ => true,
        })
    }

    /// The popup while a front end hosts the game's questions: no window is created. The question carries the
    /// advice's title and message as the advice gives them, the advisor who gives it, and the popup script's buttons;
    /// any answer closes it as the popup's Close does. The game is paused meanwhile and the 3D view gets the focus
    /// after, and the advice is marked as the closed popup marks it.
    fn ask_advice(c: &mut dyn PopupTrackerCalls, instance: u32, advice: &Rc<dyn AdviceInterface>) {
        let key = av_iface::PersistResourceKey { type_id: 0, group_id: POPUP_SCRIPT_GROUP, instance_id: instance };
        let Some(layout) = ::av_lib::utility::describe_window_from_script(&key, POPUP_WINDOW_ID) else { return };
        let Some(wm) = av_win::services::wm() else { return };
        let mut question = av_win::question::Question::from_layout(&layout);
        question.title = advice.get_text_title().as_str().to_owned();
        question.text = advice.get_text_message().as_str().to_owned();
        question.advisor = Some(advice.get_advisor_id());
        let pause = c.auto_game_pause();
        wm.ask(question);
        c.focus_view3d_win();
        if advice.check_flags(0x1000) {
            advice.set_flags(8, true);
        }
        drop(pause);
    }

    /// Disables and releases the stored advisor image window proc. The window's advice parameter is cleared, the window manager posts message 15 to that proc, and the proc is destroyed.
    /// When no dialog is stored (a second close after the dialog was already ended, or a close while none is open) nothing happens.
    pub fn end_dialog(&self, win: &dyn WinInterface) {
        let Some(d) = self.dialog.borrow().clone() else { return };
        d.enable(false);
        drop(d);
        drop(self.dialog.borrow_mut().take());
        win.set_param(PARAM_ADVICE, None);
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.win_msg_post(15, win.win().handle(), 0);
        let me = win.win().this().expect("the live window");
        wm.destroy_window(&me);
    }
}

impl WinProcInterface for AdvisorPopupTracker {
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZUNKNOWN || iid == IID_ADVISOR_POPUP_TRACKER || iid == IID_IGZMESSAGETARGET2
    }

    /// If the window's `PARAM_ADVICE` parameter holds an advice that is no longer valid (without flag 2) or has flag 8 set, the dialog is closed with [`Self::end_dialog`] and returns true.
    /// Otherwise: attach and detach return true. Command 3 with button `678582774` closes the dialog and returns true; any other button returns false. An HTML link is passed to the link handler's URL routine, the dialog closes, and the result is the negation of that routine's return value. Anything else returns false.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        if let Some(v) = win.get_param(PARAM_ADVICE) {
            let mut closed = false;
            if let Some(a) = variant_advice(&v)
                && (!a.check_flags(2) || a.check_flags(8))
            {
                self.end_dialog(win);
                closed = true;
            }
            if closed {
                return true;
            }
        }
        let t = msg.msg_type;
        if t.wrapping_sub(MSG_ATTACH) < 2 {
            return true;
        }
        if t == MSG_COMMAND {
            if msg.p1 == BUTTON_CLOSE {
                self.end_dialog(win);
                return true;
            }
            return false;
        }
        if t != MSG_HTML_LINK {
            return false;
        }
        let url = msg.text().expect("the link's cIGZString* (p2)");
        let url = &*url;
        let ok = ::av_automata::html_link_handler::HTMLLinkHandler.do_url(url, std::ptr::null_mut());
        self.end_dialog(win);
        !ok
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_auto_dismiss {
    use super::*;

    #[test]
    fn auto_dismiss_is_off_by_default_and_in_deterministic_mode() {
        assert!(!auto_dismiss_from(false, None));
        assert!(!auto_dismiss_from(false, Some("0")));
        assert!(!auto_dismiss_from(true, Some("1")));
        assert!(auto_dismiss_from(false, Some("1")));
    }

    #[test]
    fn auto_dismiss_reads_env_and_clock_mode() {
        let _live = framework::clock::deterministic_on_this_thread(false);
        // SAFETY: tests of this crate run with --test-threads=1.
        unsafe { std::env::remove_var("AVENUE_AUTO_DISMISS_POPUPS") };
        assert!(!auto_dismiss_popups_enabled());
        unsafe { std::env::set_var("AVENUE_AUTO_DISMISS_POPUPS", "1") };
        assert!(auto_dismiss_popups_enabled());
        {
            let _det = framework::clock::deterministic_on_this_thread(true);
            assert!(!auto_dismiss_popups_enabled());
        }
        unsafe { std::env::remove_var("AVENUE_AUTO_DISMISS_POPUPS") };
    }
}

#[cfg(test)]
mod tests_setup_dialog;
