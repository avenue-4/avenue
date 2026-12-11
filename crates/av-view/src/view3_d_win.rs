//! The tooltip manager is the game's tooltip manager. Instead of a plain `Window` tip window, it shows a callout box child of the main window.
//! It receives the messages the controls send to the message server (`av_win::services::ms()`): start (`583012560`), update (`583012561`), and hide (`583012562`/`583012568`). It also receives the tick of its 750 ms callback timer, which is posted by `static_tip_timer_callback`.
//! The tip text has the form 'title|text'. When the titled-tips preference is on and both parts are non-empty, the balloon shows a title with the titled background image. Otherwise it shows only the text, with the plain background image.
//! Deviations:
//! - The callout box is created by a factory that lives in another crate. Tests replace it with [`install_new_callout_box`].
//! - Where a missing object would otherwise be read without a check (the window manager on the tick, `f10` on hide, the preferences, the main window, the tip info of the message), this port skips the call instead of crashing.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId};
#[cfg(test)]
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::ui_api::WinCalloutBoxInterface;
use av_iface::{BufferInterface, EngineString, IntPoint, IntRect, PersistResourceKey};
use av_win::Message;
use av_win::controls::tooltip::{WinToolTipMgrInterface, split_token, tip_info_of};
use av_win::draw::FontInterface;
use av_win::rz::{CallbackTimer, MessageTarget};
use framework::Object;
use framework::message2::StandardMessage;

// ---------------------------------------------------------------------------
// IDs and constants
// ---------------------------------------------------------------------------

/// `InterfaceId` ID the tooltip manager answers to in its query-interface lookup.
pub const IID_IGZ_WIN_TOOL_TIP_MGR: u32 = 0x22c0_10cd;
/// Base unknown interface ID, which the tooltip manager also answers to.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;

/// Message ID posted by `static_tip_timer_callback` on each timer tick.
pub const MSG_TIMER_TICK: u32 = <msg::ToolTipTimer as MessageId>::ID;
/// Tip start / update (`{type, tTipInfo*}`), `DoMessage` case 583012560/583012561.
pub const MSG_TIP_START: u32 = 583_012_560;
pub const MSG_TIP_UPDATE: u32 = 583_012_561;
/// Hide / hide all, `DoMessage` case 583012562/583012568.
pub const MSG_TIP_HIDE: u32 = 583_012_562;
pub const MSG_TIP_HIDE_ALL: u32 = 583_012_568;
/// Registered by Init but not handled by `DoMessage` (default: 0).
pub const MSG_TIP_TEXT_COLOR: u32 = 583_012_565;
pub const MSG_TIP_BACKGROUND_COLOR: u32 = 583_012_566;

/// Messages registered with `AddNotification` during init, in this order.
pub const REGISTERED_MESSAGES: [u32; 7] = [
    MSG_TIMER_TICK,
    MSG_TIP_START,
    MSG_TIP_UPDATE,
    MSG_TIP_HIDE,
    MSG_TIP_HIDE_ALL,
    MSG_TIP_TEXT_COLOR,
    MSG_TIP_BACKGROUND_COLOR,
];
/// Messages unregistered with `RemoveNotification` during shutdown, in this order.
pub const UNREGISTERED_MESSAGES: [u32; 7] = [
    MSG_TIMER_TICK,
    MSG_TIP_START,
    MSG_TIP_HIDE,
    MSG_TIP_HIDE_ALL,
    MSG_TIP_UPDATE,
    MSG_TIP_TEXT_COLOR,
    MSG_TIP_BACKGROUND_COLOR,
];

pub const TEXT_FONT_STYLE: u32 = 0xA85F_1A83;
pub const TITLE_FONT_STYLE: u32 = 0xE9C8_6C9D;
/// Init: PersistResourceKey {0x856ddbac, 0x46a006b0, ...} (`l144.f0 = 5089074934151240620`).
pub const BACKGROUND_TYPE: u32 = 0x856D_DBAC;
pub const BACKGROUND_GROUP: u32 = 0x46A0_06B0;
/// Background of the titled callout (instance 339829136).
pub const TITLED_BACKGROUND_INSTANCE: u32 = 0x1441_6190;
/// Background of the plain callout (instance 339829138).
pub const PLAIN_BACKGROUND_INSTANCE: u32 = 0x1441_6192;
/// CallbackTimer SetPeriod(750) / SetResolution(750).
pub const TIMER_PERIOD_MS: u32 = 750;
/// Byte offset of the titled-tips flag in the preferences block. Tips get titles when it is non-zero.
pub const PREF_TITLED_TIPS: usize = 0xf0a;
/// Delimiter separating the title from the body of a tip string.
pub const TITLE_DELIMITER: &[u8] = b"|";
/// A title containing this tag makes the tip show at once.
pub const SHOW_NOW_TAG: &str = "ESRB";
/// Avoidance rectangle set on the titled callout box.
pub const TITLED_AVOIDANCE: IntRect = IntRect { left: -28, top: -28, right: 28, bottom: 28 };
/// Avoidance rectangle set on the plain callout box.
pub const PLAIN_AVOIDANCE: IntRect = IntRect { left: -4, top: -4, right: 20, bottom: 20 };

// ---------------------------------------------------------------------------
// `new WinCalloutBox` (av_advisors)
// ---------------------------------------------------------------------------

/// Creates the callout box.
type CalloutBoxFactory = fn() -> Rc<dyn WinCalloutBoxInterface>;

thread_local! {
    static NEW_CALLOUT_BOX: Cell<Option<CalloutBoxFactory>> = const { Cell::new(None) };
}

/// Test hook: replaces the callout box factory used by init, so tests can supply fakes.
pub fn install_new_callout_box(factory: fn() -> Rc<dyn WinCalloutBoxInterface>) {
    NEW_CALLOUT_BOX.with(|f| f.set(Some(factory)));
}

/// Default callout box factory used by init, unless a test installed another with [`install_new_callout_box`].
fn new_callout_box() -> Rc<dyn WinCalloutBoxInterface> {
    let f = NEW_CALLOUT_BOX.with(std::cell::Cell::get);
    match f {
        Some(f) => f(),
        None => ::av_advisors::win_callout_box::WinCalloutBox::new(),
    }
}

// Only exists in Avenue: the test harness's switch that turns drawing off (av_e2e run_months).

/// Test tooling only. While on, painting skips the renderer's frame draw and its composition under the GUI, but still runs everything else: the cost indicator, the scroll, the hidden-pause timer, the animation tick (which advances construction occupants) and the deferred messages.
/// The end-to-end tests turn it on while the simulation runs unobserved, to spend the frame on the simulation. tests/time.rs checks that the simulation's result is unchanged.
pub fn set_render_suppressed(on: bool) {
    THREAD_STATE.with(|tls| tls.render_suppressed.set(on));
}

/// See [`set_render_suppressed`].
pub fn render_suppressed() -> bool {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.render_suppressed))
}

/// Whether the HTML HUD stands in for the classic panels: it installs the window manager's gate at boot (never in
/// deterministic runs), and with it on the panels it replaces are not created at all.
pub fn classic_panels_replaced() -> bool {
    av_win::services::wm().is_some_and(|wm| wm.window_gate().is_some())
}

// Records calls made on the concrete services (message server, window manager) and on the timer, for comparison in the tests.
#[cfg(test)]
thread_local! {
    static TRACE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

#[inline]
fn trace(f: impl FnOnce() -> String) {
    #[cfg(test)]
    TRACE.with(|t| t.borrow_mut().push(f()));
    #[cfg(not(test))]
    drop(f);
}

// ---------------------------------------------------------------------------
// ToolTipManager
// ---------------------------------------------------------------------------

/// The tooltip manager object, 96 bytes in size.
pub struct ToolTipManager {
    me: Weak<ToolTipManager>,
    /// Reference count.
    pub(crate) ref_count: Cell<u32>,
    /// Whether initialization is done.
    pub inited: Cell<bool>,
    /// Whether a tip is up (set on start, cleared on hide, read by the tick).
    pub(crate) showing: Cell<bool>,
    /// The callout box.
    pub callout: RefCell<Option<Rc<dyn WinCalloutBoxInterface>>>,
    /// Buffer of the titled callout (instance 0x14416190).
    pub(crate) titled_background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Buffer of the plain callout (instance 0x14416192).
    pub(crate) plain_background: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The callout display timer.
    pub(crate) timer: CallbackTimer,
}

impl ToolTipManager {
    /// Starts with refcount 0. Clears the bytes at offsets 0xc and 0xd with a single 16-bit store, zeroes offsets 0x10 to 0x28, and creates a default callback timer at offset 0x28.
    pub fn new() -> Rc<ToolTipManager> {
        Rc::new_cyclic(|me| ToolTipManager {
            me: me.clone(),
            ref_count: Cell::new(0),
            inited: Cell::new(false),
            showing: Cell::new(false),
            callout: RefCell::new(None),
            titled_background: RefCell::new(None),
            plain_background: RefCell::new(None),
            timer: CallbackTimer::new(),
        })
    }

    fn as_target(&self) -> Option<Rc<dyn MessageTarget>> {
        let me = self.me.upgrade()?;
        Some(me)
    }

    fn callout(&self) -> Option<Rc<dyn WinCalloutBoxInterface>> {
        self.callout.borrow().clone()
    }

    fn timer_stop(&self) {
        trace(|| "timer.Stop".into());
        self.timer.stop();
    }

    /// Timer callback: posts the tick message, with the timer's message ID and zeroed fields, to the message server (`av_win::services::ms()`). The second argument is false.
    pub fn static_tip_timer_callback() {
        let Some(ms) = av_win::services::ms() else { return };
        trace(|| format!("ms.MessagePost {MSG_TIMER_TICK:x}"));
        ms.message_post(Message::new(MSG_TIMER_TICK, 0, 0, 0));
    }

    /// Initialises the tooltip manager. The font and margins are not used. Without a window manager it returns true but leaves the manager uninitialised.
    pub fn init(&self, _font: Option<Rc<dyn FontInterface>>, _margin_x: i8, _margin_y: i8) -> bool {
        if self.inited.get() {
            return true;
        }
        let Some(wm) = av_win::services::wm() else { return true };
        if let Some(ms) = av_win::services::ms()
            && let Some(me) = self.as_target()
        {
            for t in REGISTERED_MESSAGES {
                trace(|| format!("ms.AddNotification {t:x}"));
                ms.add_notification(&me, t);
            }
        }
        // Creates a new callout box and stores it in `callout`, replacing the old one.
        let callout = new_callout_box();
        *self.callout.borrow_mut() = Some(callout.clone());
        callout.set_text_font_style(TEXT_FONT_STYLE);
        callout.set_title_font_style(TITLE_FONT_STYLE);
        if let Some(w) = callout.as_igz_win() {
            w.hide_window();
        }
        let titled = ::av_lib::sl_buffer::SLBuffer::from_key(&background_key(TITLED_BACKGROUND_INSTANCE), 1, false);
        *self.titled_background.borrow_mut() = titled.buffer.clone();
        callout.set_background_image(self.titled_background.borrow().as_ref(), -1, -1);
        trace(|| "wm.GetMainWindow".into());
        if let (Some(main), Some(w)) = (wm.get_main_window(), callout.as_igz_win()) {
            main.child_add(&w);
        }
        let plain = ::av_lib::sl_buffer::SLBuffer::from_key(&background_key(PLAIN_BACKGROUND_INSTANCE), 1, false);
        *self.plain_background.borrow_mut() = plain.buffer.clone();
        trace(|| format!("timer.SetPeriod {TIMER_PERIOD_MS}"));
        self.timer.set_period(TIMER_PERIOD_MS);
        trace(|| format!("timer.SetResolution {TIMER_PERIOD_MS}"));
        self.timer.set_resolution(TIMER_PERIOD_MS);
        trace(|| "timer.SetCallbackFunction".into());
        self.timer.set_callback_function(Some(Box::new(ToolTipManager::static_tip_timer_callback)));
        self.inited.set(true);
        true
    }

    /// Shuts the manager down: stops the timer, unregisters the seven messages, removes the callout box from the main window, and releases the callout box and both background images.
    pub fn shutdown(&self) -> bool {
        if !self.inited.get() {
            return true;
        }
        self.timer_stop();
        if let Some(ms) = av_win::services::ms()
            && let Some(me) = self.as_target()
        {
            for t in UNREGISTERED_MESSAGES {
                trace(|| format!("ms.RemoveNotification {t:x}"));
                ms.remove_notification(&me, t);
            }
        }
        if let (Some(wm), Some(callout)) = (av_win::services::wm(), self.callout()) {
            trace(|| "wm.GetMainWindow".into());
            if let (Some(main), Some(w)) = (wm.get_main_window(), callout.as_igz_win()) {
                main.child_delete(&w);
            }
            self.callout.borrow_mut().take();
        }
        self.titled_background.borrow_mut().take();
        self.plain_background.borrow_mut().take();
        self.inited.set(false);
        true
    }

    /// Destructor: runs shutdown, destroys the timer, then releases the fields at offsets 0x20, 0x18 and 0x10 that shutdown left set.
    pub fn destroy(&self) {
        self.shutdown();
        self.timer.stop();
        self.plain_background.borrow_mut().take();
        self.titled_background.borrow_mut().take();
        self.callout.borrow_mut().take();
    }

    /// Handles the start and update messages (`583012560`, `583012561`).
    fn on_tip_start(&self, m: &Message) {
        // a2->f8 (tTipInfo*) ->f8 (StringInterface*); a null text returns at once.
        let Some(info) = tip_info_of(m) else { return };
        let Some(text) = info.borrow().text.clone() else { return };
        let Some(callout) = self.callout() else { return };
        // EngineString(text), then SplitToken("|"): the title before the first '|', the rest after.
        let mut rest = text.into_bytes();
        let title = split_token(&mut rest, TITLE_DELIMITER);
        let titled = crate::app_statics::preferences().is_some_and(|p| p.u8_at(PREF_TITLED_TIPS) != 0);
        if titled && !rest.is_empty() && !title.is_empty() {
            callout.set_title(&rz(&title));
            callout.set_text(&rz(&rest));
            callout.set_background_image(self.titled_background.borrow().as_ref(), 8, 8);
            callout.set_avoidance_rect(&TITLED_AVOIDANCE);
        } else {
            callout.set_title(&EngineString::new());
            // cmoveq: the title when it is not empty, the rest otherwise.
            callout.set_text(&rz(if title.is_empty() { &rest } else { &title }));
            callout.set_background_image(self.plain_background.borrow().as_ref(), 5, 3);
            callout.set_avoidance_rect(&PLAIN_AVOIDANCE);
        }
        // Looks for the tag in the title as a case-sensitive substring search.
        let tag = SHOW_NOW_TAG.as_bytes();
        if title.windows(tag.len()).any(|w| w == tag) {
            self.showing.set(true);
            Self::static_tip_timer_callback();
        } else {
            self.timer_stop();
            trace(|| "timer.StartPeriodic 0".into());
            self.timer.start_periodic(0, None);
            self.showing.set(true);
        }
    }
}

fn background_key(instance: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: BACKGROUND_TYPE, group_id: BACKGROUND_GROUP, instance_id: instance }
}

fn rz(bytes: &[u8]) -> EngineString {
    EngineString::from_str(&String::from_utf8_lossy(bytes))
}

impl MessageTarget for ToolTipManager {
    /// Dispatches an incoming message to the tooltip manager's handlers.
    fn do_message(&self, m: &mut Message) -> bool {
        match m.msg_type {
            MSG_TIP_START | MSG_TIP_UPDATE => {
                self.on_tip_start(m);
                true
            }
            MSG_TIP_HIDE | MSG_TIP_HIDE_ALL => {
                self.timer_stop();
                if let Some(w) = self.callout().and_then(|c| c.as_igz_win()) {
                    w.hide_window();
                    w.invalidate_self_and_parents();
                }
                self.showing.set(false);
                true
            }
            MSG_TIMER_TICK => {
                if !self.showing.get() {
                    return true;
                }
                let (Some(wm), Some(callout)) = (av_win::services::wm(), self.callout()) else { return true };
                trace(|| "wm.GetCursorScreenPosition".into());
                let (x, y) = wm.get_cursor_screen_position();
                callout.set_point_of_interest(&IntPoint { x, y });
                if let Some(w) = callout.as_igz_win() {
                    w.pull_to_front();
                    if !w.is_visible() {
                        w.show_window();
                    }
                }
                true
            }
            _ => false,
        }
    }
}

impl WinToolTipMgrInterface for ToolTipManager {
    /// `InterfaceId` slot 4: initialises the manager.
    fn init(&self, font: Option<Rc<dyn FontInterface>>, margin_x: i8, margin_y: i8) -> bool {
        ToolTipManager::init(self, font, margin_x, margin_y)
    }
    /// `InterfaceId` slot 5: shuts the manager down.
    fn shutdown(&self) -> bool {
        ToolTipManager::shutdown(self)
    }
}

impl Object for ToolTipManager {
    // Answers the tooltip-manager and base unknown interface IDs with this object (the legacy `query_interface` path), adding a reference each time.
    framework::interfaces! { ToolTipManager {
        dyn WinToolTipMgrInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count and returns it. Kept alongside release: the last release runs the destructor, so the count is observable behaviour (see `release`).
            framework::refcount::Op::AddRef => {
                let n = self.ref_count.get().wrapping_add(1);
                self.ref_count.set(n);
                n
            }
            // Decrements the count and returns it while it is 2 or more. Otherwise runs the destructor (the memory belongs to the Rc) and returns 0.
            framework::refcount::Op::Release => {
                let n = self.ref_count.get();
                if n.cast_signed() >= 2 {
                    self.ref_count.set(n - 1);
                    return n - 1;
                }
                self.destroy();
                0
            }
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl Drop for ToolTipManager {
    /// Runs when the last Rc is dropped. The self Weak no longer upgrades here, so `RemoveNotification` is skipped. The message server only holds Weak targets, which die with this object.
    fn drop(&mut self) {
        self.destroy();
    }
}

// ---------------------------------------------------------------------------
// Message2ChangeInputControl
// ---------------------------------------------------------------------------

/// The change-input-control message: a standard message (88 bytes) carrying the new input control (an `Object`) at offset 0x50. The 3D view builds it inline.
pub struct Message2ChangeInputControl {
    /// The input control, released when this is dropped.
    pub input_control: RefCell<Option<Rc<dyn av_iface::ViewInputControlInterface>>>,
    /// The base message object, covering the first 0x50 bytes.
    pub base: StandardMessage,
}

impl Drop for Message2ChangeInputControl {
    /// Destructor: releases the input control at offset 0x50 if it is set. The base message is then dropped.
    fn drop(&mut self) {
        self.input_control.borrow_mut().take();
    }
}

/// The new input control this message carries (offset 0x50). It is the object receivers get from `GetVoid2()`, and the sender writes both. Lower crates see the message only as `MessageRef` and read the same face with `query_message_face`. Returns None for another message class or a null field.
pub fn changed_input_control_of(
    msg: &framework::message2::MessageRef,
) -> Option<Rc<dyn av_iface::ViewInputControlInterface>> {
    use framework::object::InterfaceId;
    msg.query_message_face(<dyn av_iface::ViewInputControlInterface>::IID)?
        .role::<dyn av_iface::ViewInputControlInterface>()
}

#[cfg(test)]
mod tests_changed_input_control;

/// Static initialiser for this module. It only sets up copies of header constants (colours, `k_zero`/`k_one`, string resources, tutorial name constants). In Rust these are `const`s in the owning crates, so there is nothing to run.
pub fn global_init() {}

/// The four network tool commands that `ProcessCommand` handles but the shipped city key config binds no key to, so
/// they are only reachable from the menus. A registered key config ([`crate::extension_seams::register_key_config`])
/// may bind keys that send them.
pub const NETWORK_TOOL_COMMANDS: [u32; 4] = [0x8be0_98f4, 0x6be0_98fa, 0x4be0_98f7, 0x4be0_98fd];

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_network_tool_keys;

/// Whether the view listens for the four network tool commands: a registered key config
/// ([`crate::extension_seams::register_key_config`]) may add keys that send them. With none (the original game) no key
/// sends them and the view does not listen.
fn network_tool_commands_wanted() -> bool {
    crate::extension_seams::any_key_config()
}

/// The icon instance a menu item whose icon is missing from the resources shows instead: the `missing_menu_icon`
/// rule. `None` (the original game) shows none.
#[must_use]
pub fn missing_menu_icon() -> Option<u32> {
    framework::extension::rules::with_current(|rules| rules.missing_menu_icon)
}

/// A key config as the resource manager holds it.
fn key_config(
    key: &persist::iface::PersistResourceKey,
) -> Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorResInterface>> {
    av_iface::sl::get_resource::<dyn av_win::key_accelerator::WinKeyAcceleratorResInterface>(key)
}

// ---------------------------------------------------------------------------
// View3DWin (fichas R8-O0-08a/b/c): struct, COM plumbing and the 08a methods
// ---------------------------------------------------------------------------

pub use self::view3d_win::*;
use crate::thread_state::THREAD_STATE;

mod view3d_win {
    use av_api::prelude::RoleLookup;
    use av_iface::msg::{self, MessageId, MessageServer2Ext};
    use av_iface::prelude::ctx;
    use av_iface::ui_api::WinCalloutBoxInterface;
    use av_iface::{BufferInterface, IntPoint, IntRect, PersistResourceKey, ResExemplarInterface, ResponseCurve};
    use framework::cast::*;
    #[cfg(test)]
    use std::any::Any;
    use std::cell::{Cell, RefCell};
    use std::rc::{Rc, Weak};

    use crate::com_macros::{tool_add_ref, tool_release};
    #[cfg(test)]
    use av_iface::RenderPropertiesInterface;
    use av_iface::{
        CoverageRadiusEffectHelper, EngineString, LightingManagerInterface, ModelMaker, OccupantInterface,
        PersistDBSegment, Render3DInterface, SimulatorInterface, VariantInterface, Vector3, ViewFilterInformation,
        ViewInputControlInterface, ViewLevelInfo, ViewManager, WinKeyAcceleratorInterface,
    };
    use av_win::win::{WinInterface, WinRef, Window};
    use framework::Object;
    use framework::libcxx::UnorderedMap;
    use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};

    use super::Message2ChangeInputControl;
    use ::av_city::twenty_four_hour_clock::Timer;

    /// `InterfaceId` ID for the base unknown interface, which resolves to the view's own base at offset 0.
    pub const IID_IGZUNKNOWN_3D: u32 = 0x0000_0001;
    /// Only exists in Avenue: the IID of the concrete view window face. The original binary has no
    /// such IID.
    pub const IID_PORT_VIEW3D_WIN: u32 = 0xffff_0d40;
    /// `InterfaceId` ID for the window interface, which resolves to the window sub-object at offset 0x18.
    pub const IID_IGZ_WIN: u32 = 0x22ba_0121;
    /// `InterfaceId` ID for the message-target interface, which resolves to the sub-object at offset 0x8.
    pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
    /// `InterfaceId` ID for the window message filter interface, which resolves to the sub-object at offset 0x10.
    pub const IID_IGZ_WIN_MESSAGE_FILTER: u32 = 0xc6ae_7085;
    /// `InterfaceId` ID the view window answers to. It is compared against the object's own identity, which is stored in its first field.
    pub const IID_VIEW3_D_WIN: u32 = 0xfa47_b3f9;
    /// Interface ID requested from `map_view` when getting the view manager.
    pub const IID_VIEW_MANAGER: u32 = 1_741_012_702;
    /// `InterfaceId` ID queried on the model's owner when picking an occupant.
    pub const IID_OCCUPANT: u32 = 649_819_774;
    /// Message ID sent before the current view filter changes. The post-change message uses the next ID.
    pub const MSG_VIEW_FILTER_CHANGING: u32 = 114_144_858;
    pub const MSG_VIEW_FILTER_CHANGED: u32 = 114_144_859;
    /// Message ID sent before the current view level changes. The post-change message is one higher.
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const MSG_VIEW_LEVEL_CHANGING: u32 = -959_594_726i32 as u32;
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const MSG_VIEW_LEVEL_CHANGED: u32 = -959_594_725i32 as u32;
    /// Message type sent when the view input control changes.
    pub const MSG_VIEW_INPUT_CONTROL_CHANGED: u32 = 164_149_482;
    /// Control ID of the zoom-in button, refreshed by the zoom button update. The zoom-out button uses -376306540.
    pub const ID_ZOOM_IN_BUTTON: u32 = 1_234_306_154;
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const ID_ZOOM_OUT_BUTTON: u32 = -376_306_540i32 as u32;
    /// Child index 2 of the main panel, whose caption shows the city name.
    pub const ID_CITY_NAME: u32 = 2;
    /// Byte offset of the preference flag that disables mouse edge scrolling.
    pub const PREF_NO_EDGE_SCROLL: usize = 0xf09;
    /// Base of the power curve that scales scroll velocity, 1.2.
    pub const SCROLL_ZOOM_BASE: f32 = f32::from_bits(0x3f99_999a);
    /// Table of scroll angles, indexed as `(dy + 1) * 3 + 1 + dx`.
    pub const SCROLL_ANGLES: [u32; 9] = [
        0x407b_53d2,
        0x4096_cbe4,
        0x40af_ede0,
        0x4049_0fdb,
        0x0000_0000,
        0x0000_0000,
        0x4016_cbe4,
        0x3fc9_0fdb,
        0x3f49_0fdb,
    ];

    /// The camera control as the view uses it; the tests put fakes here.
    pub trait CameraZoom {
        fn virtual_zoom(&self) -> i32;
        /// This exists only in Avenue: the lowest zoom the camera steps out to, 0 (zoom 1) or, on an open giant
        /// city, one of its zoomed-out levels below it (-1, -2). The view's floor of 0 reaches down to it.
        fn lowest_zoom(&self) -> i32 {
            0
        }
        /// The camera's Object interface, obtained through its Rc. This is what saving passes to the serializer.
        fn as_unknown_rc(self: Rc<Self>) -> Option<Rc<dyn Object>>;
        /// Scrolls the camera by the given distance along the given viewport angle. Returns true when the camera moved.
        fn scroll_by_viewport_angle(&self, _angle: f32, _dist: f32) -> bool;
        /// Sets the camera's view target to the given 3D position.
        fn set_view_target_position(&self, _p: [f32; 3]);
        /// Sets a custom magnification on the camera. Used by the cheat-code handler.
        fn set_custom_magnification(&self, _m: f32);
        /// Sends the view-changed message. Called after city initialisation.
        fn send_view_change_message(&self);
        /// Sets the city size in x and z. Called after city initialisation.
        fn set_city_size(&self, _x: f32, _z: f32);
    }

    /// The real camera control as the view's `camera`.
    impl CameraZoom for ::av_render::camera_control::CameraControlImpl {
        fn virtual_zoom(&self) -> i32 {
            self.get_virtual_zoom()
        }
        fn lowest_zoom(&self) -> i32 {
            ::av_render::camera_control::CameraControlImpl::lowest_zoom(self)
        }
        fn as_unknown_rc(self: Rc<Self>) -> Option<Rc<dyn Object>> {
            Some(self)
        }
        /// Returns the result of updating the camera position in mode 3. It is false only when the camera pointer is null, which the paint path checks.
        fn scroll_by_viewport_angle(&self, angle: f32, dist: f32) -> bool {
            ::av_render::camera_control::CameraControlImpl::scroll_by_viewport_angle(self, angle, dist);
            self.camera.borrow().is_some()
        }
        fn set_view_target_position(&self, p: [f32; 3]) {
            ::av_render::camera_control::CameraControlImpl::set_view_target_position(
                self,
                &Vector3 { x: p[0], y: p[1], z: p[2] },
            );
        }
        fn set_custom_magnification(&self, m: f32) {
            ::av_render::camera_control::CameraControlImpl::set_custom_magnification(self, m);
        }
        fn set_city_size(&self, x: f32, z: f32) {
            ::av_render::camera_control::CameraControlImpl::set_open_city_size(self, x, z);
        }
        fn send_view_change_message(&self) {
            ::av_render::camera_control::CameraControlImpl::send_view_change_message(self);
        }
    }

    /// Render properties value. Only the values of the three vectors (bool, int, float) are kept, since their names and ranges are the same in every instance.
    /// The reference count is not kept. Nothing reads it except the saved-references test fixture, which the Rc replaced.
    #[derive(Clone, Default, Debug, PartialEq)]
    pub struct SavedRenderProperties {
        pub bools: Vec<bool>,
        pub ints: Vec<i32>,
        pub floats: Vec<f32>,
    }

    impl SavedRenderProperties {
        /// Builds the default render properties (zero count, registered defaults) used when the view is constructed.
        pub fn constructed() -> Self {
            let rp = ::av_render::render_properties::RenderProperties::new();
            Self {
                bools: rp.bools.borrow().clone(),
                ints: rp.ints.borrow().clone(),
                floats: rp.floats.borrow().clone(),
            }
        }
    }

    /// DoScrollBegin/End: the value of bool record 30 in the render properties, which holds records
    /// of 0x40 bytes each.
    pub const RP_BOOL_SCROLL_SIMPLIFY: u32 = 30;
    /// Scroll start turns off the boolean render properties 9, 10, 32 and 13. It then sets float property 9 to the value of property 10.
    pub const RP_SCROLL_BOOLS_OFF: [u32; 4] = [9, 10, 32, 13];
    pub const RP_FLOAT_SET: u32 = 9;
    pub const RP_FLOAT_GET: u32 = 10;
    /// Message posted when scrolling begins.
    pub const MSG_SCROLL_BEGIN: u32 = <msg::ScrollBegin as MessageId>::ID;
    /// Message posted when scrolling ends.
    pub const MSG_SCROLL_END: u32 = <msg::ScrollEnd as MessageId>::ID;
    /// Yellow lighting tint applied while scrolling, with a strength of 0.1.
    pub const SCROLL_TINT_COLOR: [f32; 3] = [1.0, 1.0, 0.0];
    pub const SCROLL_TINT_ALPHA: f32 = f32::from_bits(0x3dcc_cccd);
    /// Type tag for the auto-load and auto-save stream. Data is written as version 4 and read back up to version 4.
    pub const SAVE_TYPE: u32 = 0xa9c8_647c;
    pub const SAVE_GROUP: u32 = 0xe9c8_647e;
    pub const SAVE_INSTANCE: u32 = 1;
    pub const SAVE_VERSION: u16 = 4;
    /// The IIDs used when loading `camera`, `renderer`, `model_maker`, and `simulator`.
    pub const IID_CAMERA_CONTROL: u32 = 0xc9c6_28ec;
    pub const IID_3_D_RENDER: u32 = 0xe9c6_22d8;
    pub const IID_MODEL_MAKER: u32 = 0xa9c7_41b3;
    pub const IID_SIMULATOR: u32 = 0x8695_664e;

    fn lighting_manager() -> Option<Rc<dyn LightingManagerInterface>> {
        ctx().try_lighting_manager()
    }

    fn post_message2(t: u32) {
        let ms2 = sl_ms2();
        let svc = av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
        av_lib::utility::broadcast_message2(t, 0, 0, 0, 0, None, &svc);
    }

    /// ViewLevelInfo as the view uses it (`T16285`): the av_iface record.
    pub use av_iface::ViewLevelInfo as ViewLevelInformation;

    /// Plain-data members of [`View3DWin`]; `Send + Sync`.
    #[derive(Debug, Clone)]
    pub struct View3DWinState {
        pub sim_hidden_paused: bool,
        /// Set while loading a new city. Cleared once a load has read successfully.
        pub loading_new_city: bool,
        /// The current view level.
        pub current_view_level: u32,
        pub scroll_stop_base: f32,
        pub scroll_stop_scaled: bool,
        /// Whether scrolling is stopping (`ScrollStop` sets it; `RecalcScrollVelocity` reads it).
        pub scroll_stopping: bool,
        pub scroll_decel: f32,
        /// Mouse scroll speed.
        pub mouse_scroll_speed: f32,
        /// Speed used when scrolling with the keyboard.
        pub key_scroll_speed: f32,
        /// Mouse edge scroll direction, x and y.
        pub mouse_scroll_x: i32,
        pub mouse_scroll_y: i32,
        /// Where the right mouse button went down, x and y,
        /// and whether the right button has been dragged.
        pub mouse_down_r_x: i32,
        pub mouse_down_r_y: i32,
        pub mouse_r_dragged: bool,
        /// The ids of the open secondary and tertiary menus.
        pub secondary_menu_id: u32,
        pub tertiary_menu_id: u32,
        /// Set (a byte) when `ShowMayorSubPanel` opened the advisors.
        pub advisor_window_shown: bool,
        /// The mayor sub panel shown; its lock (`ShowMayorSubPanel`).
        pub mayor_sub_panel: u32,
        pub mayor_sub_panel_lock: u32,
        /// The cost indicator value, kind and state.
        pub cost_indicator_value: u32,
        pub cost_indicator_kind: i32,
        pub cost_indicator_on: i32,
        /// The last selected building (and whether it is set); the lot.
        pub last_selected_building: u32,
        pub last_selected_building_set: bool,
        pub last_selected_lot: u32,
        pub last_selected_lot_set: bool,
        pub init_result: bool,
        /// The constructor sets the u16 0x100, so the first flag is 0 and the second is 1;
        /// Init sets the second.
        pub all_rewards_flag_1c8: bool,
        pub flag_1c9: bool,
        /// Cleared by Init.
        pub paint_enabled: bool,
        /// Set to 2000 by the constructor.
        pub hidden_pause_limit_ms: u32,
        /// The `MySim` panel shown; panel 4 shown (`advisor_window_shown` is the flag before them).
        pub my_sim_panel_shown: bool,
        pub panel4_shown: bool,
        /// The scroll angle (`SetScrolling`).
        pub scroll_angle: f32,
        /// The cost indicator fade time (ms left, starts at 1500.0f).
        pub cost_fade: f32,
        /// The cursor position (`UpdateCursorTextPositions`); where the fade started
        /// (`ClearCostIndicator` copies the cursor position as 8 bytes).
        pub cursor_x: i32,
        pub cursor_y: i32,
        pub cost_fade_x: i32,
        pub cost_fade_y: i32,
        /// Whether the contour display is on; the terrain view's contour id (constructor: -1).
        pub contour_on: bool,
        pub contour_id: i32,
    }

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<View3DWinState>();
    };

    /// The view window. Only the members the ported methods touch are here; the other fields add
    /// theirs.
    pub struct View3DWin {
        pub base: Window,
        pub me: Weak<Self>,
        /// The camera control.
        pub camera: RefCell<Option<Rc<dyn CameraZoom>>>,
        /// The 3D renderer.
        pub renderer: RefCell<Option<Rc<dyn Render3DInterface>>>,
        /// The model maker.
        pub model_maker: RefCell<Option<Rc<ModelMaker>>>,
        /// The modifier flags of the last key or mouse event.
        pub modifiers: Cell<u32>,
        /// The key accelerator.
        pub key_accelerator: RefCell<Option<Rc<dyn WinKeyAcceleratorInterface>>>,
        pub terrain_query_enabled: Cell<bool>,
        /// The stack of view input controls; the back is the current one.
        pub view_input_controls: RefCell<Vec<Rc<dyn ViewInputControlInterface>>>,
        /// The persistent view input controls.
        pub persistent_view_input_controls: RefCell<Vec<Rc<dyn ViewInputControlInterface>>>,
        /// The simulator.
        pub simulator: RefCell<Option<Rc<dyn SimulatorInterface>>>,
        /// Timer for the hidden pause.
        pub hidden_pause_timer: RefCell<Timer>,
        /// The main panel.
        pub main_panel: RefCell<Option<WinRef>>,
        /// The map view that `AddGUI` creates; `GetViewManager` asks it for the view manager.
        pub map_view: RefCell<Option<WinRef>>,
        /// The render properties copy that `DoScrollBegin` saves and `DoScrollEnd` puts back.
        pub scroll_render_properties: RefCell<SavedRenderProperties>,
        /// View filter information (refcounted).
        pub view_filter_info: RefCell<Option<Rc<ViewFilterInformation>>>,
        /// Scroll multiplier (set by `ScrollStop`).
        pub scroll_speed: Cell<f32>,
        /// Whether scrolling is active.
        pub scrolling: Cell<bool>,
        /// Keyboard scroll direction, x and y.
        pub key_scroll_x: Cell<i32>,
        pub key_scroll_y: Cell<i32>,
        /// The window shown in the secondary menu slot.
        pub secondary_menu: RefCell<Option<WinRef>>,
        /// The window shown in the tertiary menu slot.
        pub tertiary_menu: RefCell<Option<WinRef>>,
        /// The catalog state of the currently open catalog menu, if any.
        pub catalog_state: RefCell<Option<Rc<CatalogState>>>,
        /// The panel that `ShowMayorSubPanel` and `UpdateBudget` drive.
        pub panel_468: RefCell<Option<Rc<dyn SubPanel468>>>,
        /// The graphs view window procedure.
        pub graphs_panel: RefCell<Option<Rc<av_ui::graphs_view_win_proc::GraphsViewWinProc>>>,
        /// The building select window procedure.
        pub building_select_panel: RefCell<Option<Rc<av_ui::building_select_win_proc::BuildingSelectWinProc>>>,
        /// A window panel, opened by `ShowMayorSubPanel` with id 0x15200003.
        pub panel_4b0: RefCell<Option<WinRef>>,
        /// The date, funds and population texts.
        pub clock_text: RefCell<Option<WinRef>>,
        pub budget_text: RefCell<Option<WinRef>>,
        pub population_text: RefCell<Option<WinRef>>,
        /// The mission status panel (a window).
        pub mission_panel: RefCell<Option<WinRef>>,
        /// The coverage radius effect helper, stored inline.
        pub coverage_helper: Rc<CoverageRadiusEffectHelper>,
        /// The progress screen.
        pub progress_screen: RefCell<Option<Rc<av_ui::progress_screen::ProgressScreen>>>,
        /// A map from u32 to u32 (global effect triggers).
        pub global_effect_triggers: RefCell<UnorderedMap<u32, u32>>,
        // Result returned by window initialisation. A separate flag sits next to it.
        /// A timer (`Timer`), in units 3, started by Init.
        pub frame_timer: RefCell<Timer>,
        /// Message types the view is automatically notified about (132 of them).
        pub auto_notification: RefCell<Vec<u32>>,
        /// Five lists of windows, one for each panel: the windows of panel i
        /// (`Show/HidePanel`).
        pub panel_windows: RefCell<Vec<Vec<WinRef>>>,
        /// What Show/HidePanel call a method on when no panel is up.
        pub panel_host: RefCell<Option<Rc<dyn PanelHost450>>>,
        /// The `MySim` window procedure.
        pub my_sim_panel: RefCell<Option<Rc<::av_ui::my_sim_win_proc::MySimWinProc>>>,
        /// The zoom limits (constructor: 0 and 5).
        pub zoom_min: Cell<i32>,
        pub zoom_max: Cell<i32>,
        /// The buffer of the cost indicator.
        pub cost_buffer: RefCell<Option<Rc<dyn av_win::draw::BufferInterface>>>,
        /// The bitmap of the cost indicator (a subobject of the bitmap window).
        pub cost_bmp: RefCell<Option<Rc<dyn av_win::controls::bmp::WinBMPInterface>>>,
        /// The callout box of the cursor text.
        pub cursor_callout: RefCell<Option<Rc<dyn av_iface::ui_api::WinCalloutBoxInterface>>>,
        /// Cursor text entries in order. The front is the first entry.
        pub cursor_texts: RefCell<Vec<CursorTextInfo>>,
        // ---- R-O2-02a ----
        /// The members only RemoveGUI/Paint/ProcessCheatCode/AddBackgroundImageToRenderer touch.
        pub o2a: O2aMembers,
        // ---- R-O2-02c ----
        /// The members only DoPanelCommandGUI/HandleButtonActivated/ObliterateCity add.
        pub o2c: O2cMembers,
        // ---- R-O2-02b ----
        /// The `CatalogStates` of the menus and the mayor-rating members.
        pub o2b: O2bMembers,
        st: RefCell<View3DWinState>,
    }

    plain_state_accessors!(View3DWin, st, {
        sim_hidden_paused / put_sim_hidden_paused: bool,
        /// Set while loading a new city. Cleared once a load has read successfully.
        loading_new_city / put_loading_new_city: bool,
        /// The current view level.
        current_view_level / put_current_view_level: u32,
        scroll_stop_base / put_scroll_stop_base: f32,
        scroll_stop_scaled / put_scroll_stop_scaled: bool,
        /// Whether scrolling is stopping (`ScrollStop` sets it; `RecalcScrollVelocity` reads it).
        scroll_stopping / put_scroll_stopping: bool,
        scroll_decel / put_scroll_decel: f32,
        /// Mouse scroll speed.
        mouse_scroll_speed / put_mouse_scroll_speed: f32,
        /// Speed used when scrolling with the keyboard.
        key_scroll_speed / put_key_scroll_speed: f32,
        /// Mouse edge scroll direction, x and y.
        mouse_scroll_x / put_mouse_scroll_x: i32,
        mouse_scroll_y / put_mouse_scroll_y: i32,
        /// Where the right mouse button went down, x and y,
        /// and whether the right button has been dragged.
        mouse_down_r_x / put_mouse_down_r_x: i32,
        mouse_down_r_y / put_mouse_down_r_y: i32,
        mouse_r_dragged / put_mouse_r_dragged: bool,
        /// The ids of the open secondary and tertiary menus.
        secondary_menu_id / put_secondary_menu_id: u32,
        tertiary_menu_id / put_tertiary_menu_id: u32,
        /// Set (a byte) when `ShowMayorSubPanel` opened the advisors.
        advisor_window_shown / put_advisor_window_shown: bool,
        /// The mayor sub panel shown; its lock (`ShowMayorSubPanel`).
        mayor_sub_panel / put_mayor_sub_panel: u32,
        mayor_sub_panel_lock / put_mayor_sub_panel_lock: u32,
        /// The cost indicator value, kind and state.
        cost_indicator_value / put_cost_indicator_value: u32,
        cost_indicator_kind / put_cost_indicator_kind: i32,
        cost_indicator_on / put_cost_indicator_on: i32,
        /// The last selected building (and whether it is set); the lot.
        last_selected_building / put_last_selected_building: u32,
        last_selected_building_set / put_last_selected_building_set: bool,
        last_selected_lot / put_last_selected_lot: u32,
        last_selected_lot_set / put_last_selected_lot_set: bool,
        init_result / put_init_result: bool,
        /// The constructor sets the u16 0x100, so the first flag is 0 and the second is 1;
        /// Init sets the second.
        all_rewards_flag_1c8 / put_all_rewards_flag_1c8: bool,
        flag_1c9 / put_flag_1c9: bool,
        /// Cleared by Init.
        paint_enabled / put_paint_enabled: bool,
        /// Set to 2000 by the constructor.
        hidden_pause_limit_ms / put_hidden_pause_limit_ms: u32,
        /// The `MySim` panel shown; panel 4 shown (`advisor_window_shown` is the flag before them).
        my_sim_panel_shown / put_my_sim_panel_shown: bool,
        panel4_shown / put_panel4_shown: bool,
        /// The scroll angle (`SetScrolling`).
        scroll_angle / put_scroll_angle: f32,
        /// The cost indicator fade time (ms left, starts at 1500.0f).
        cost_fade / put_cost_fade: f32,
        /// The cursor position (`UpdateCursorTextPositions`); where the fade started
        /// (`ClearCostIndicator` copies the cursor position as 8 bytes).
        cursor_x / put_cursor_x: i32,
        cursor_y / put_cursor_y: i32,
        cost_fade_x / put_cost_fade_x: i32,
        cost_fade_y / put_cost_fade_y: i32,
        /// Whether the contour display is on; the terrain view's contour id (constructor: -1).
        contour_on / put_contour_on: bool,
        contour_id / put_contour_id: i32,
    });

    /// Members of View3DWin the R-O2-02c methods add (offsets in the docs).
    pub struct O2cMembers {
        /// The panel currently shown. It is -1 when none is shown, which is the value set at construction.
        pub current_panel: Cell<i32>,
        /// Catalog states for the six building menus, zeroed at construction.
        pub building_catalog_states: [Rc<CatalogState>; 6],
        /// True while the mouse is inside the view. Set on message type 19 and cleared on type 20.
        pub mouse_inside: Cell<bool>,
        /// The 3D camera. It is shut down and released when the view shuts down.
        pub scene_camera: RefCell<Option<Rc<RefCell<av_iface::Camera>>>>,
    }

    impl Default for O2cMembers {
        fn default() -> Self {
            O2cMembers {
                current_panel: Cell::new(-1),
                building_catalog_states: std::array::from_fn(|_| Rc::new(CatalogState::default())),
                mouse_inside: Cell::new(false),
                scene_camera: RefCell::new(None),
            }
        }
    }

    /// Members of View3DWin used by the R-O2-02a methods (offsets in the docs).
    #[derive(Default)]
    pub struct O2aMembers {
        /// When set, `Paint` gives the draw context 0 instead of the animation tick manager's value.
        pub no_animation_tick: Cell<bool>,
        /// The animation tick manager: `Paint` gives its `DoAnimationTick` to the draw context.
        pub animation_tick_manager: RefCell<Option<Rc<dyn av_iface::AnimationTickManagerInterface>>>,
        /// The frame period, a float (`Paint` draws when 0 or when the elapsed us pass it).
        pub frame_period: Cell<f32>,
        /// A list of messages `Paint` sends
        /// one per paint once modal dialogs are safe.
        pub deferred_messages: RefCell<std::collections::VecDeque<Option<MessageRef>>>,
        /// The image loader, an image factory. `AddBackgroundImageToRenderer` calls its
        /// LoadFromFile(path, &buf, 8).
        pub image_loader: RefCell<Option<Rc<dyn av_iface::gz::GimexFactoryInterface>>>,
        /// The background mode (0 none yet, 1 2D, 2 3D).
        pub background_mode: Cell<i32>,
        /// The main panel as a dialog window interface that `AddGUI` looks up; released by
        /// `RemoveGUI`.
        pub main_panel_gen: RefCell<Option<Rc<dyn av_win::controls::r#gen::WinGenInterface>>>,
        /// A window (destroyed by `RemoveGUI`).
        pub window_290: RefCell<Option<WinRef>>,
        /// A list of windows that got the view's message filter (`msg_filter`) as their message
        /// filter.
        pub filtered_windows: RefCell<Vec<WinRef>>,
        /// The five side panels as dialog window interfaces (`AddGUI`); released by `RemoveGUI`.
        pub a328: RefCell<[Option<Rc<dyn av_win::controls::r#gen::WinGenInterface>>; 5]>,
        /// The side-panel UI window procedure that `AddGUI` gives the panels; released by
        /// `RemoveGUI`.
        pub panel_win_proc: RefCell<Option<Rc<dyn av_win::win::WinProcInterface>>>,
        /// A window (Shutdown + Release in `RemoveGUI`).
        pub window_470: RefCell<Option<WinRef>>,
        /// Released by `RemoveGUI`.
        pub unknown_478: RefCell<Option<Rc<dyn Object>>>,
        /// Two windows (destroyed by `RemoveGUI`).
        pub graphs_window: RefCell<Option<WinRef>>,
        pub building_select_window: RefCell<Option<WinRef>>,
        /// `RemoveGUI` calls its `f38` method and releases it (not null-checked).
        pub advisor_popup_tracker: RefCell<Option<Rc<dyn Member4d0>>>,
        /// A buffer (the one `AddGUI` keeps): the icon `CursorTextChanged` gives the callout;
        /// released by `RemoveGUI`.
        pub cursor_icon: RefCell<Option<Rc<dyn BufferInterface>>>,
        /// Set by cheat 1250043198.
        pub all_rewards_cheat: Cell<bool>,
        /// The view's message filter face (one object per view; see `ViewWinFilter`).
        pub msg_filter: RefCell<Option<Rc<dyn av_win::win::WinMessageFilter>>>,
    }

    /// The object held in `advisor_popup_tracker`; `RemoveGUI` calls its `f38` method.
    pub trait Member4d0 {
        fn f38(&self);
    }

    /// Offsets and colour indices for the cost indicator's outline. Eight black outline offsets come first, then the centre drawn in colour 0.
    pub const OUTLINE_EFFECT: [(i32, i32, u32); 9] =
        [(1, 1, 1), (1, 2, 1), (1, 3, 1), (2, 1, 1), (2, 3, 1), (3, 1, 1), (3, 2, 1), (3, 3, 1), (2, 2, 0)];

    /// Cursor text entry. Layout: id at offset 0, priority at 4, title at 8, text at 0x30, icon at 0x58.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct CursorTextInfo {
        pub id: u32,
        pub priority: u32,
        pub title: String,
        pub text: String,
        pub icon: u32,
    }

    /// The object that Show/HidePanel use when no panel is up: they call its `f40` method
    /// (its class is not in the RTTI of this member).
    pub trait PanelHost450 {
        /// `DoPanelCommandGUI` calls this when a panel (`MySim`, mayor) is up.
        fn f38(&self);
        fn f40(&self);
        /// Shuts down the news ticker window. Called when the GUI is removed.
        fn shutdown(&self);
    }

    // ---- R8-O0-08b: ids, member types and helpers ----------------------------------------

    /// Control ID of the alert border, found by a recursive child lookup.
    pub const ID_ALERT_BORDER: u32 = 0x6a5e_44b6;
    /// Class ID of the alert border window.
    pub const CLSID_WIN_ALERT_BORDER: u32 = 0xca5d_3294;
    pub const IID_WIN_ALERT_BORDER: u32 = 0xca5d_3290;
    /// `UpdateAlertBorder`: cSLBuffer(0, 0x46a006b0, instance, 1, false).
    pub const ALERT_BORDER_GROUP: u32 = 0x46a0_06b0;
    pub const ALERT_BORDER_DISASTER: u32 = 0x1431_5e60;
    pub const ALERT_BORDER_PAUSED: u32 = 0x1431_5e61;
    pub const ALERT_BORDER_SITUATION: u32 = 0x1431_5e62;
    /// Refreshes the mission panel's child windows and their strings.
    pub const ID_MISSION_FRAME: u32 = 0x1000_0005;
    pub const ID_MISSION_PROGRESS: u32 = 0x0c3c_b614;
    pub const ID_MISSION_TITLE: u32 = 0x8c08_7e51;
    pub const ID_MISSION_PROGRESS_TEXT: u32 = 0x6c3c_b626;
    pub const STR_NO_MISSION_GROUP: u32 = 0x6a23_1ea4;
    pub const STR_NO_MISSION_INSTANCE: u32 = 0xac2b_d618;
    /// Shows the budget failure dialog: a scripted modal dialog with instance 173864733 and id 710736684.
    pub const BUDGET_FAILURE_DIALOG: u32 = 0x0a5c_f71d;
    pub const BUDGET_FAILURE_DIALOG_ID: u32 = 0x2a5c_fb2c;
    /// Sets up the day/night buttons: button 0xca35cb74 is set with mode 0 (immediate).
    /// Buttons 0xca35cb76 and 0xca35cb78 come from the trend bar IDs, with modes 1 and 2.
    pub const DAY_NIGHT_BUTTONS: [(u32, u32); 3] = [(0xca35_cb74, 0), (0xca35_cb76, 1), (0xca35_cb78, 2)];
    /// Shows the mayor sub-panel. The panel IDs compared below and after determine which panel is shown.
    pub const PANEL_ADVISORS: u32 = 0x49ed_f9b7;
    pub const PANEL_468: u32 = 65;
    pub const PANEL_498: u32 = 0x9988_7755;
    pub const PANEL_GRAPHS: u32 = 0x1520_0002;
    pub const PANEL_4B0: u32 = 0x1520_0003;
    pub const PANEL_BUILDING_SELECT: u32 = 0xabc5_4125;
    /// Opens the secondary menu under key (type 0, group 0x96a006b0, instance). Queries the window for interface 0x5386d516 and aligns it to the window with id 43690, using the alignment and flags 0.
    pub const UI_GROUP: u32 = 0x96a0_06b0;
    pub const IID_IGZ_WIN_GEN: u32 = 0x5386_d516;
    pub const ALIGN_TO_ID: u32 = 0xaaaa;
    /// Sets the message type to -906529349.
    pub const MSG_RENDER_PROPERTIES_CHANGED: u32 = <msg::EffectsParsed as MessageId>::ID;

    /// Closing the tertiary menu writes the catalog's scroll position (offset 0) and selection (offset 4) back into this state.
    #[derive(Default, Debug)]
    pub struct CatalogState {
        pub scroll_position: Cell<i32>,
        pub selected_item: Cell<i32>,
    }

    /// The panel held in `panel_468` (its class is not in the binary's RTTI for this member):
    /// its show, hide, refresh and is-visible methods, as `ShowMayorSubPanel` and `UpdateBudget`
    /// call them.
    pub trait SubPanel468 {
        fn show(&self);
        fn hide(&self);
        fn update(&self);
        fn is_visible(&self) -> bool;
        /// Shuts down the budget UI window proc. Called when the GUI is removed.
        fn shutdown(&self);
        /// The dialog's window interface seen as a window, as `HandleAdviceLinkMessage` reads it.
        fn window(&self) -> Option<WinRef>;
    }

    /// Returns the 24-hour clock service, if one is available.
    fn sp_24_hour_clock() -> Option<Rc<dyn av_iface::TwentyFourHourClockInterface>> {
        ctx().try_clock_24_hour()
    }

    /// minute / 60.0f + (float)hour (cvtsi2ss of the unsigned values, divss, addss).
    pub fn time_of_day(hour: u32, minute: u32) -> f32 {
        let h = hour.to_f32_lossy();
        minute.to_f32_lossy() / 60.0f32 + h
    }

    /// Computes the year argument for the simulation clock: years since the start year, modulo 10000, using wrapping integer arithmetic. The clamp at -10001 is included.
    pub fn clock_year_arg(year: i32, start_year: i32) -> u32 {
        let clamped_base = start_year.wrapping_sub(1).wrapping_sub(year);
        let rel_year = year.wrapping_sub(start_year);
        let sum = year.wrapping_add(clamped_base.max(-10001)).wrapping_add(10000).wrapping_sub(start_year);
        ((sum.cast_unsigned()) % 10000).wrapping_sub(sum.cast_unsigned()).wrapping_add(rel_year.cast_unsigned())
    }

    /// Formats a number through the language utility's `MakeNumberString` call, reached via
    /// av_win's `value_support::language_utility` (not checked in the original).
    fn make_number_string(v: i64) -> String {
        let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
        let mut s = String::new();
        lu.make_number_string(v, &mut s);
        s
    }

    /// `LM()->GetLanguageUtility(0)` as `MakeMoneyString` takes it: av_win's
    /// `value_support::language_utility` (as av_networks' `network_tool_ui` does); the original
    /// does not check it (a null call there, a panic here).
    fn language_utility_money() -> Rc<dyn ::av_lib::utility::LanguageUtilityMoney> {
        struct Lu(Rc<dyn av_win::controls::value_support::LanguageUtility>);
        impl ::av_lib::utility::LanguageUtilityMoney for Lu {
            fn make_money_string(&self, v: i64, out: &mut EngineString, sym: Option<&EngineString>) -> bool {
                let mut s = String::new();
                let r = self.0.make_money_string(v, &mut s, sym.map(av_api::EngineString::to_char));
                *out = EngineString::from_str(&s);
                r
            }
        }
        Rc::new(Lu(av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)")))
    }

    /// `SL::spGS` as GraphicSystemInterface.
    fn graphic_system() -> Rc<dyn av_iface::sl::GraphicSystemInterface> {
        ctx().gs()
    }

    /// Sets the text colour index on a text window, such as the budget or mission status text. The window is looked up as a text window and its text face is queried. Both the base text class and registered derived classes work. A window without that face panics.
    fn text_set_color_idx(w: &WinRef, idx: u32, native: u32) {
        let t = av_win::controls::text::query_text(&**w)
            .expect("cIGZWinText (the window came through its InterfaceLookup)");
        t.set_text_color_idx_native(idx, native);
    }

    /// The show, hide and is-visible advisor window calls come after the 22 methods of
    /// `AdvisorSystemInterface`, so they go to the concrete
    /// `::av_advisors::advisor_system::AdvisorSystem`
    /// (its face keyed by the CLSID).
    fn advisor_concrete(
        a: &Rc<dyn av_iface::AdvisorSystemInterface>,
    ) -> Rc<::av_advisors::advisor_system::AdvisorSystem> {
        ::av_advisors::advisor_system::AdvisorSystem::concrete(a)
            .expect("the cISC4AdvisorSystem is a cSC4AdvisorSystem (the original calls its vtable)")
    }
    fn advisor_show_window(a: &Rc<dyn av_iface::AdvisorSystemInterface>) {
        advisor_concrete(a).show_advisor_window();
    }
    fn advisor_hide_window(a: &Rc<dyn av_iface::AdvisorSystemInterface>) {
        advisor_concrete(a).hide_advisor_window();
    }
    fn advisor_is_window_visible(a: &Rc<dyn av_iface::AdvisorSystemInterface>) -> bool {
        advisor_concrete(a).is_advisor_window_visible()
    }
    /// Before showing the sim panel, ShowPanel(2) hides the advisor window through advisor system slot 28.
    fn advisor_system_e0(a: &Rc<dyn av_iface::AdvisorSystemInterface>) {
        advisor_concrete(a).hide_advisor_window();
    }
    /// When a city is present, its tutorial system is given the catalog menu, if a tutorial is active. Returns true when that call was made.
    fn catalog_tutorial(catalog: &Rc<dyn av_iface::WinCatalogViewInterface>) -> bool {
        let Some(city) = ctx().try_city() else { return false };
        let Some(ts) = city.get_tutorial_system() else { return false };
        if !ts.is_tutorial() {
            return false;
        }
        ts.handle_catalog_menu(Some(catalog));
        true
    }

    /// Reads a boolean property from the property holder: the value's bool getter, as the other
    /// property getters of av_lib do (`GetProperty`, `GetPropertyValue`, the getter's low byte).
    /// Not in av_lib's `SCPropertyHelp` yet.
    fn read_tunable_bool(h: &dyn av_iface::PropertyHolderInterface, id: u32) -> Option<bool> {
        let p = h.get_property(id)?;
        let mut out = false;
        (p.get_property_value_mut().get_val_bool(&mut out) & 0xff != 0).then_some(out)
    }

    /// Returns true when the situation manager has no active situation, i.e. the active-situation lookup yields null.
    fn situation_current_mission_is_none(sm: &dyn av_iface::CitySituationManagerInterface) -> bool {
        sm.get_active_situation().is_none()
    }

    /// Shows a scripted modal dialog through the app's dialog services and returns the result.
    fn do_scripted_modal_dialog(instance: u32, id: u32) -> u32 {
        crate::app_statics::do_scripted_modal_dialog(instance, id)
    }

    // ---- R8-O0-08c: ids and helpers ----------------------------------------------------

    /// Closing the tertiary menu looks up the catalog view as a recursive child, with arguments -1976783477 and 1238991460.
    pub const ID_CATALOG_VIEW: u32 = 0x8a2c_ad8b;
    pub const IID_WIN_CATALOG_VIEW: u32 = 0x49d9_8264;
    /// Assert/RetractGlobalEffectTrigger: SetType(-1439211544).
    pub const MSG_GLOBAL_EFFECT_TRIGGER: u32 = <msg::GlobalEffectTrigger as MessageId>::ID;
    /// Looks up the mission status text as a recursive child, with arguments 1275599502 and 556588063.
    pub const ID_MISSION_STATUS_TEXT: u32 = 0x4c08_1a8e;
    pub const IID_IGZ_WIN_TEXT: u32 = 0x212c_dc1f;
    /// The colors as `v4 | v5`: 0xffffffff (white) and 0xffff0000 (red).
    pub const MISSION_COLOR_WHITE: u32 = 0xffff_ff00 | 0xff;
    pub const MISSION_COLOR_RED: u32 = 0xffff_0000;

    /// The catalog view of a tertiary menu (scroll position, selected item): its
    /// WinCatalogViewInterface face (the interface lookup 0x49d98264).
    fn catalog_view_state(w: &WinRef) -> Option<(i32, i32)> {
        use av_iface::WinCatalogViewInterface;
        let c = w.get_child_as_recursive(ID_CATALOG_VIEW, IID_WIN_CATALOG_VIEW)?;
        let v = framework::concrete_slot::role_of::<dyn WinCatalogViewInterface, _>(&c)?;
        Some((v.get_scroll_position(), v.get_selected_item_id()))
    }

    /// The 0xaa375fe8 message of Assert/RetractGlobalEffectTrigger: `SetType`, SetData1(id),
    /// SetData2(state), then the message is sent through spMS2->MessageSend (spMS2 not checked).
    fn send_global_effect_message(id: u32, state: u64) {
        let ms2 = sl_ms2().expect("SL::spMS2 (not checked)");
        let m = new_message();
        m.set_type(MSG_GLOBAL_EFFECT_TRIGGER);
        m.set_data(1, id.cast_signed().wrap::<u64>());
        m.set_data(2, state);
        let m: MessageRef = m;
        ms2.message_send(&m);
    }

    /// `UpdateMissionStatusPanel`'s text and color from `GetCurrentTimeRemainingSeconds` and
    /// `GetCurrentTimeLimitSeconds`: both truncated to integers; with a limit > 0,
    /// "%02.2d:%02.2d" of max(remaining, 0) % 3600 as minutes and seconds, red when
    /// remaining <= 59 unless (remaining < 21 and even).
    pub fn mission_status_text(remaining: f32, limit: f32) -> (String, u32) {
        if (limit.trunc_sat::<i32>()) <= 0 {
            return (String::new(), MISSION_COLOR_WHITE);
        }
        let r = remaining.trunc_sat::<i32>();
        let t = (r.max(0).cast_unsigned()) % 3600;
        let text = format!("{:02}:{:02}", t / 60, t - t / 60 * 60);
        let color = if r <= 59 {
            if r < 21 && (r & 1) == 0 { MISSION_COLOR_WHITE } else { MISSION_COLOR_RED }
        } else {
            MISSION_COLOR_WHITE
        };
        (text, color)
    }

    fn same<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> bool {
        std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
    }

    fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
        ctx().try_ms2()
    }

    /// Wraps the window manager. The utility uses it to check whether a window is modal.
    struct WmUtil(Rc<av_win::mgr::WindowManager>);
    impl av_lib::utility::WinMgrUtil for WmUtil {
        fn flush_input_message_queue(&self) {
            self.0.flush_input_message_queue();
        }
        fn is_modal(&self) -> bool {
            self.0.is_modal()
        }
    }
    /// The city as `CityLock`, through its UI lock count call (`ui_get_lock_count`).
    struct CityUtil(Rc<dyn av_iface::CityInterface>);
    impl av_lib::utility::CityLock for CityUtil {
        fn ui_get_lock_count(&self) -> i32 {
            av_lib::utility::CityLock::ui_get_lock_count(&*self.0)
        }
    }
    /// `SL::spSC4` as `AppUtil`.
    struct AppUtilRef(Rc<dyn av_iface::ApplicationInterface>);
    impl av_lib::utility::AppUtil for AppUtilRef {
        fn get_popup_dialogs_enabled(&self) -> bool {
            av_lib::utility::AppUtil::get_popup_dialogs_enabled(&*self.0)
        }
        fn hidden_pause_clock(&self, pause: bool) {
            av_lib::utility::AppUtil::hidden_pause_clock(&*self.0, pause);
        }
    }

    /// Runs `f` with the utility services that popup-dialog checks need: key state, the window manager, and the city, the game and MS2 services. The popup check calls key state and the window manager unconditionally, so none may be omitted. Same wiring as `advisor_popup` in av_ui.
    fn with_utility_services<R>(f: impl FnOnce(&av_lib::utility::UtilityServices) -> R) -> R {
        let ms2 = sl_ms2();
        let wm = av_win::services::wm().map(WmUtil);
        let city = ctx().try_city().map(CityUtil);
        let app = ctx().try_sc4().map(AppUtilRef);
        let key: &dyn Fn(i32) -> i16 = &av_win::controls::text_edit::get_key_state;
        let svc = av_lib::utility::UtilityServices {
            ms2: ms2.as_deref(),
            get_key_state: Some(key),
            wm: wm.as_ref().map(|w| w as &dyn av_lib::utility::WinMgrUtil),
            city: city.as_ref().map(|c| c as &dyn av_lib::utility::CityLock),
            app: app.as_ref().map(|a| a as &dyn av_lib::utility::AppUtil),
            ..Default::default()
        };
        f(&svc)
    }

    /// The model maker's Object for `WriteSerializable` (the `ModelMakerInterface` face is one).
    fn model_maker_unknown(m: &Rc<ModelMaker>) -> Rc<dyn Object> {
        m.clone()
    }

    fn new_message() -> Rc<StandardMessage> {
        StandardMessage::new()
    }

    // ---- R9-O1-01a/b: ids, tables and helpers -------------------------------------------

    /// Message type IDs used by the view: 132 entries copied from the game's constant data.
    pub const VIEW3D_MESSAGE_TYPES: [u32; 132] = [
        <msg::ViewChanged as MessageId>::ID,
        <msg::ViewRotated as MessageId>::ID,
        <msg::PostViewRefresh as MessageId>::ID,
        <msg::ViewFilterChanged as MessageId>::ID,
        <msg::Pause as MessageId>::ID,
        <msg::HiddenPause as MessageId>::ID,
        <msg::SimSpeed as MessageId>::ID,
        <msg::CsmSituationActivated as MessageId>::ID,
        <msg::CityPreInit as MessageId>::ID,
        <msg::CityPostInit as MessageId>::ID,
        <msg::AdvisorSystemB as MessageId>::ID,
        <msg::SeedingOn as MessageId>::ID,
        <av_api::msg::CityNameChanged as av_api::msg::MessageId>::ID,
        <av_api::msg::LoadCityRead as av_api::msg::MessageId>::ID,
        <msg::TutorialRestart as MessageId>::ID,
        <av_api::msg::SaveCityWritten as av_api::msg::MessageId>::ID,
        <msg::FundsChanged as MessageId>::ID,
        <msg::NeededFundingChanged as MessageId>::ID,
        <msg::FundingPercentageChanged as MessageId>::ID,
        <msg::GraphsView as MessageId>::ID,
        <msg::Daily as MessageId>::ID,
        <msg::MinuteChanged as MessageId>::ID,
        <msg::VisualMinuteChanged as MessageId>::ID,
        <msg::CityPreShutdown as MessageId>::ID,
        <msg::FundsBelowMinimum as MessageId>::ID,
        <msg::DisasterBegun as MessageId>::ID,
        <msg::DisasterEnded as MessageId>::ID,
        <av_api::msg::Sc4MessageProgress as av_api::msg::MessageId>::ID,
        <msg::M2MissionDone as MessageId>::ID,
        <av_api::msg::Msg6a935c34 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ca4 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ca8 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cab as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cad as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cb0 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cb2 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cb5 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cb7 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cba as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cbd as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cbf as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cc2 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cc4 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cc7 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2bcbd5f1 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cc9 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ccc as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cd5 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cd1 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cd8 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a9484da as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a948275 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cdd as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a9484f2 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a948272 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ce0 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a9484ff as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a94826e as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ce2 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a94850b as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a94826b as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ce5 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ce8 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cf1 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cf3 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cf4 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935cf7 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d0b as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d0e as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d11 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d17 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d1a as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d1d as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d25 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d2b as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d28 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d2e as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d36 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935d39 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msgca935dbd as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935dc0 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935dc2 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935dc5 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6b730f78 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935dc9 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935dda as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2b79e72b as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ddd as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935ddf as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2bfe11c9 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935de3 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935de6 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935deb as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935dee as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935df1 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935df4 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2bfe0bea as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935df7 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935dfa as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935dfd as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e0a as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e0d as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e14 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e11 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e17 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2bfe1095 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msgec3e82f8 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e1e as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e21 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e27 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e2a as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e2d as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e34 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e45 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e4b as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e36 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e37 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e39 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e3c as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a935e3f as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a94a04b as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg2a94a5b6 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6aa9fe51 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg0b980581 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg0b980587 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6b98058a as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a9391a0 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a9753ea as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a9753ed as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a9757c2 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msgcab22c64 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msgabcdee11 as av_api::msg::MessageId>::ID,
    ];

    /// Command table: 104 entries of {id, name, description}. All descriptions are null. Copied from the game's data section.
    pub const VIEW3D_COMMAND_TABLE: [(u32, &str); 104] = [
        (0x6a935c34, "ToggleGodPanel"),
        (0x6a935ca4, "ToggleMayorPanel"),
        (0x6a935ca8, "ToggleMySimPanel"),
        (0x6a935cab, "ToggleOptionsPanel"),
        (0x6a935cad, "SimSpeedPause"),
        (0x6a935cb0, "SimSpeedSlow"),
        (0x6a935cb2, "SimSpeedMedium"),
        (0x6a935cb5, "SimSpeedFast"),
        (0x6a935cb7, "ZoomIn"),
        (0x6a935cba, "ZoomOut"),
        (0x6a935cbd, "Zoom0"),
        (0x6a935cbf, "Zoom1"),
        (0x6a935cc2, "Zoom2"),
        (0x6a935cc4, "Zoom3"),
        (0x6a935cc7, "Zoom4"),
        (0x2bcbd5f1, "Zoom5"),
        (0x6a935cc9, "RotateCW"),
        (0x6a935ccc, "RotateCCW"),
        (0x6a935cd5, "RotateLotCW"),
        (0x6a935cd1, "RotateLotCCW"),
        (0x6a935cd8, "ScrollLeft"),
        (0x2a9484da, "ScrollLeftOnce"),
        (0x2a948275, "ScrollLeftStop"),
        (0x6a935cdd, "ScrollUp"),
        (0x2a9484f2, "ScrollUpOnce"),
        (0x2a948272, "ScrollUpStop"),
        (0x6a935ce0, "ScrollRight"),
        (0x2a9484ff, "ScrollRightOnce"),
        (0x2a94826e, "ScrollRightStop"),
        (0x6a935ce2, "ScrollDown"),
        (0x2a94850b, "ScrollDownOnce"),
        (0x2a94826b, "ScrollDownStop"),
        (0x6a935ce5, "CenterOnCursor"),
        (0x6a935ce8, "ToggleGridVisibility"),
        (0x6a935cf1, "Cancel"),
        (0x6a935cf3, "QueryTool"),
        (0x6a935cf4, "TrafficQueryTool"),
        (0x6a935cf7, "ZoneLowResidentialTool"),
        (0x6a935d0b, "ZoneMediumResidentialTool"),
        (0x6a935d0e, "ZoneHighResidentialTool"),
        (0x6a935d11, "ZoneLowCommercialTool"),
        (0x6a935d17, "ZoneMediumCommercialTool"),
        (0x6a935d1a, "ZoneHighCommercialTool"),
        (0x6a935d1d, "ZoneAgriculturalTool"),
        (0x6a935d25, "ZoneMediumIndustrialTool"),
        (0x6a935d2b, "ZoneHighIndustrialTool"),
        (0x6a935d28, "ZoneLandfillTool"),
        (0x6a935d2e, "DeZoneTool"),
        (0x6a935d36, "DemolishTool"),
        (0x6a935d39, "DispatchFireTool"),
        (0xca935dbd, "DispatchPoliceTool"),
        (0x6a935dc0, "RoadTool"),
        (0x6a935dc2, "StreetTool"),
        (0x6a935dc5, "HighwayTool"),
        (0x6b730f78, "AvenueTool"),
        (0x6a935dc9, "PlaceBusStopTool"),
        (0x6a935dda, "RailTool"),
        (0x2b79e72b, "LightRailTool"),
        (0x6a935ddd, "PlacePassengerDepotTool"),
        (0x6a935ddf, "PlaceFreightDepotTool"),
        (0x2bfe11c9, "PlaceLightRailStationTool"),
        (0x6a935de3, "SubwayTool"),
        (0x6a935de6, "PlaceSubwayStationTool"),
        (0x6a935deb, "PowerLinesTool"),
        (0x6a935dee, "PipesTool"),
        (0x6a935df1, "PlaceSmallPoliceStationTool"),
        (0x6a935df4, "PlaceLargePoliceStationTool"),
        (0x2bfe0bea, "PlacePoliceKioskTool"),
        (0x6a935df7, "PlaceJailTool"),
        (0x6a935dfa, "PlaceSmallFireStationTool"),
        (0x6a935dfd, "PlaceLargeFireStationTool"),
        (0x6a935e0a, "PlaceClinicTool"),
        (0x6a935e0d, "PlaceHospitalTool"),
        (0x6a935e14, "PlaceElementarySchoolTool"),
        (0x6a935e11, "PlaceHighSchoolTool"),
        (0x6a935e17, "PlaceCollegeTool"),
        (0x2bfe1095, "PlaceFerryTerminalTool"),
        (0xec3e82f8, "PlaceLotTool"),
        (0x6a935e1e, "EnableDayOnly"),
        (0x6a935e21, "EnableNightOnly"),
        (0x6a935e27, "EnableDayAndNight"),
        (0x6a935e2a, "OpenPlayOptionsDialog"),
        (0x6a935e2d, "OpenGraphicOptionsDialog"),
        (0x6a935e34, "OpenAudioOptionsDialog"),
        (0x6a935e45, "OpenPhotoAlbumDialog"),
        (0x6a935e4b, "OpenSnapshotDialog"),
        (0x6a935e36, "SaveCity"),
        (0x6a935e37, "SaveCityQuick"),
        (0x6a935e39, "QuitCity"),
        (0x6a935e3c, "QuitGame"),
        (0x6a935e3f, "ToggleUIVisibility"),
        (0x2a9496c9, "OpenCheatCodeDialog"),
        (0x2a94a04b, "ToggleTerrainContourDisplay"),
        (0x2a94a5b6, "OpenObliterateCityDialog"),
        (0x6aa9fe51, "SetExpandedToolTips"),
        (0x0b980581, "SignTool"),
        (0x0b980587, "LabelTool"),
        (0x6b98058a, "ToggleSignsAndLabels"),
        (0xabcdee11, "DemolishSignsAndLabels"),
        (0x6a9391a0, "FullScreenRefresh"),
        (0x6a9753ea, "PauseAnimation"),
        (0x6a9753ed, "StepAnimation"),
        (0x6a9757c2, "RegionBitmapLoad"),
        (0xcab22c64, "AnimationRecorder"),
    ];

    /// Init's cheat codes in order (ids from the calls, texts from the cheat code string constants
    /// in the binary); the last three only with debug functionality (spSC4's debug functionality).
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const CHEAT_CODES: [(u32, &str); 13] = [
        (-1_988_909_412i32 as u32, "GOL"),
        (-897_858_123i32 as u32, "SizeOf"),
        (-1_434_835_130i32 as u32, "TastyZots"),
        (1_786_390_382, "Zoneria"),
        (-1_967_705_938i32 as u32, "TerrainQuery"),
        (-1_997_286_213i32 as u32, "RenderProp"),
        (-1_997_286_212i32 as u32, "RP"),
        (1_769_385_888, "Recorder"),
        (1_251_422_007, "WatchMeMove"),
        (1_250_043_198, "You don't deserve it"),
        (1_254_135_494, "LotPlop"),
        (1_254_135_498, "BuildingPlop"),
        (201_162_852, "toll"),
    ];

    /// Init: SetID(-1706576873).
    pub const VIEW3D_WIN_ID: u32 = 0x9a47_b417;
    /// The default cursor (Init, RemoveCurrentViewInputControl): -1049866725.
    pub const DEFAULT_CURSOR_ID: u32 = 0xc16c_4e1b;
    /// `AddWinAnimationRecorder`: the recorder's window id (-1476217621).
    pub const ANIMATION_RECORDER_ID: u32 = 0xa802_b4eb;
    /// The establish-city dialog's script key is type 0, group 0x96a006b0, instance 0x2a41436b. Its window ID is 0x6a414973.
    pub const ESTABLISH_DIALOG_GROUP: u32 = 0x96a0_06b0;
    pub const ESTABLISH_DIALOG_INSTANCE: u32 = 0x2a41_436b;
    pub const ESTABLISH_DIALOG_ID: u32 = 0x6a41_4973;
    /// The `Preferences` block (from spSC4's `GetPreferences`) as `DoEstablishCityDialog` reads it:
    /// char[512] city name, char[512] mayor name, the difficulty int.
    pub const PREF_CITY_NAME: usize = 0x6c;
    pub const PREF_MAYOR_NAME: usize = 0x26c;
    pub const PREF_DIFFICULTY: usize = 0x46c;

    /// The int at `off` of the preferences block.
    fn pref_i32(p: &av_iface::app::Preferences, off: usize) -> i32 {
        let b = p.bytes();
        i32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
    }

    /// The C string at `off` of the preferences block (up to its NUL).
    fn pref_cstr(p: &av_iface::app::Preferences, off: usize) -> Vec<u8> {
        let b = p.bytes();
        b[off..].iter().take_while(|&&c| c != 0).copied().collect()
    }

    /// `strcpy(prefs + off, s)`: the bytes and the NUL (the original has no bound; the caller cut
    /// the string to 511 bytes).
    fn pref_strcpy(p: &av_iface::app::Preferences, off: usize, s: &[u8]) {
        let mut b = p.bytes_mut();
        b[off..off + s.len()].copy_from_slice(s);
        b[off + s.len()] = 0;
    }
    /// `SetZoomLimits`: `v4[3856]` of `spSC4->GetPreferences()`.
    pub const PREF_ZOOM5: usize = 0xf10;
    /// `InvokeDisaster`: `a2 == 2849933188u` is the torch.
    pub const DISASTER_TORCH: u32 = 0xa9de_8784;
    /// Disaster exemplar key: type 0x6534284a, group 0x29b6c670, instance = the disaster id.
    pub const DISASTER_EXEMPLAR_TYPE: u32 = 0x6534_284a;
    /// When adding buildings to the item list, the properties are: menu IDs 0xaa1dd396, lot configuration 0xea260589, and ferry type 0x0bd86fd3.
    pub const PROP_BUILDING_MENU_IDS: u32 = 0xaa1d_d396;
    pub const PROP_LOT_CONFIG: u32 = 0xea26_0589;
    pub const PROP_FERRY_TYPE: u32 = 0x0bd8_6fd3;
    pub const DISASTER_EXEMPLAR_GROUP: u32 = 0x29b6_c670;
    /// `InvokeDisaster`'s properties: disaster manager (0x4a08c701), effect name (0x4a08c700) and
    /// effect group (0x4a08c702).
    pub const PROP_DISASTER_MANAGER: u32 = 0x4a08_c701;
    pub const PROP_DISASTER_EFFECT_NAME: u32 = 0x4a08_c700;
    pub const PROP_DISASTER_EFFECT_GROUP: u32 = 0x4a08_c702;
    /// `HandleAdviceLinkMessage`: main panel child -913785735 as 34832, then the message types.
    pub const ADVICE_LINK_PANEL: u32 = 0xc988_bc79;
    pub const ADVICE_LINK_IID: u32 = 0x8810;
    pub const ADVICE_BUDGET: u32 = 0xea5b_dfbc;
    pub const ADVICE_SUB_PANEL: u32 = 0x6a5b_dfcd;
    pub const ADVICE_GRAPH: u32 = 0x6a72_0993;
    /// `DoCityEstablished`: SetWindowEnabled(-1719109786 / -1953056962 / 1233697898).
    pub const CITY_ESTABLISHED_BUTTONS: [u32; 3] = [0x9988_7766, 0x8b96_b73e, 0x4988_bc6a];
    /// `Update24HourClock`: the time text 703465176, the face -376924299 as 1401345302, the main
    /// panel's bitmap 1784996691 as -1054021101.
    pub const CLOCK_TEXT_ID: u32 = 0x29ee_06d8;
    pub const CLOCK_FACE_ID: u32 = 0xe988_9775;
    /// Updates the 24-hour clock hover: the clock button, the hover window and its text.
    pub const CLOCK_HOVER_BUTTON_ID: u32 = 0xaa75_ca06;
    pub const CLOCK_HOVER_WINDOW_ID: u32 = 0xaa77_1fd7;
    pub const CLOCK_HOVER_TEXT_ID: u32 = 0xaa77_1fc7;
    pub const CLOCK_FACE_IID: u32 = 0x5386_d516;
    pub const CLOCK_BMP_ID: u32 = 0x6a64_e353;
    pub const CLOCK_BMP_IID: u32 = 0xc12c_ea13;
    /// `ToggleContourDisplay`: the overlay 133775877.
    pub const CONTOUR_OVERLAY: u32 = 0x07f9_4205;
    /// `ShowMissionStatusPanel`: SetWindowVisible(panel, 3424283011, false).
    pub const MISSION_HIDDEN_BUTTON: u32 = 0xcc1b_2d83;
    /// `ShowMissionStatusPanel`: CreateWindowFromScript(key, view, 268435462, WinInterface).
    pub const MISSION_PANEL_ID: u32 = 0x1000_0006;

    /// `Update24HourClock`'s strip frame: `((minute > 29) + hour * 2) * 37`, 37 px square, as
    /// the rect {x, 0, x + 37, 37}.
    pub fn clock_face_frame(hour: u32, minute: u32) -> (i32, i32, i32, i32) {
        let x = (i32::from(minute > 29) + (hour.cast_signed()) * 2) * 37;
        (x, 0, x + 37, 37)
    }

    /// The overlay manager 0 of `SL::TerrainView()` as `ToggleContourDisplay` uses it.
    pub trait ContourOverlay {
        /// Adds the overlay, its id.
        fn add_overlay(&self, overlay: u32) -> i32;
        /// Removes it.
        fn remove_overlay(&self, id: i32);
    }

    /// Toggles the contour display on overlay manager 0 of the terrain view. Shows contours with `AddHeightMap` and hides them with `RemoveOverlay`. The manager is fetched before it is known whether it is needed, and it is not checked: a null manager panics at the call.
    struct SlContourOverlay(Option<Rc<dyn av_iface::OverlayManagerInterface>>);
    impl SlContourOverlay {
        fn manager(&self) -> &Rc<dyn av_iface::OverlayManagerInterface> {
            self.0.as_ref().expect("cISTETerrainView::GetOverlayManager(0) (not checked)")
        }
    }
    impl ContourOverlay for SlContourOverlay {
        fn add_overlay(&self, overlay: u32) -> i32 {
            self.manager().add_height_map(overlay)
        }
        fn remove_overlay(&self, id: i32) {
            self.manager().remove_overlay(id.cast_unsigned());
        }
    }

    /// Looks up overlay manager 0 of the terrain view. Returns None if there is no terrain service. The manager is returned as its contour-overlay face.
    fn sl_terrain_view_overlay() -> Option<Rc<dyn ContourOverlay>> {
        let terrain = ctx().try_terrain()?;
        let view = terrain.get_view()?;
        let m = view.get_overlay_manager(av_iface::TerrainViewOverlayManagerType(0));
        Some(Rc::new(SlContourOverlay(m)))
    }

    /// The view's message target face, which handles incoming messages. Kept so `RemoveAllNotifications` passes the same target that `AddAllNotifications` added. Only one view exists, so a thread-local is enough.
    struct ViewMessageTarget2(std::rc::Weak<View3DWin>);
    impl framework::message2::MessageTarget2Interface for ViewMessageTarget2 {
        fn do_message(&self, m: &MessageRef) -> bool {
            match self.0.upgrade() {
                Some(v) => v.do_message2(m),
                None => false,
            }
        }
    }
    thread_local! {
        static VIEW_MSG2_TARGET: std::cell::RefCell<Option<framework::message2::TargetRef>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Adds all message types in the sorted set (ascending, no duplicates) to the message server. A null server means the framework's server is used.
    fn init_add_all_notifications(v: &View3DWin) {
        let t: framework::message2::TargetRef = Rc::new(ViewMessageTarget2(v.me.clone()));
        VIEW_MSG2_TARGET.with(|x| *x.borrow_mut() = Some(t.clone()));
        let ms2 = ctx().ms2();
        let types: std::collections::BTreeSet<u32> = v.auto_notification.borrow().iter().copied().collect();
        for ty in types {
            ms2.add_notification(&t, ty);
        }
    }

    /// Registers the command table with the command server service. The service comes from the shared lookup that app init sets, and it is not checked for null.
    fn init_register_commands() {
        let cs = ctx().command_server();
        let table: Vec<(u32, &str, Option<&str>)> = VIEW3D_COMMAND_TABLE.iter().map(|&(id, n)| (id, n, None)).collect();
        cs.register_commands(&table, 104);
    }

    /// The view's message target face (the window part, whose `DoMessage` is the window's):
    /// kept so Shutdown's `RemoveNotification` passes the same pointer Init added.
    /// One view exists, so a thread-local is enough.
    struct ViewMessageTarget(std::rc::Weak<dyn av_win::win::WinInterface>);
    impl av_win::rz::MessageTarget for ViewMessageTarget {
        fn do_message(&self, m: &mut av_win::Message) -> bool {
            match self.0.upgrade() {
                Some(w) => w.do_message(m),
                None => false,
            }
        }
    }
    thread_local! {
        static VIEW_CCM_TARGET: std::cell::RefCell<Option<Rc<dyn av_win::rz::MessageTarget>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Registers this window for notifications from the cheat-code manager.
    fn ccm_register_notification(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, w: &WinRef) {
        let t: Rc<dyn av_win::rz::MessageTarget> = Rc::new(ViewMessageTarget(Rc::downgrade(w)));
        VIEW_CCM_TARGET.with(|v| *v.borrow_mut() = Some(t.clone()));
        ccm.add_notification(&t, 0);
    }

    /// Registers a cheat code with the cheat-code manager, given an id and a string.
    fn ccm_add_cheat_code(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, id: u32, s: &str) {
        ccm.register_cheat_code(id, s);
    }

    /// Sets up the key accelerator. The key config {0xa2e3d533, 0x6a231eaa, 0x6a9362ef} is loaded through the resource manager, a new accelerator is created and stored in the view, and resources are registered. Registered key configs are added next.
    fn init_key_accelerator(v: &View3DWin) {
        if let Some(acc) = crate::app_statics::load_key_accelerator(0x6a93_62ef) {
            crate::extension_seams::register_key_configs_with(&*acc, super::key_config);
            *v.key_accelerator.borrow_mut() = Some(acc);
        }
    }

    /// Whether the new city specification's `obliterated_segment` is set (the obliterated city's
    /// segment).
    fn new_city_spec_f208(spec: &av_iface::NewCitySpec) -> bool {
        spec.obliterated_segment.borrow().is_some()
    }

    /// Creates the win animation recorder for the parent window. Output goes to the `RecordedAnimations` folder in the user data directory, and the recorder is given ID -1476217621 and attached to the parent. Dropping the Rc releases it.
    fn new_win_animation_recorder(parent: &WinRef) {
        let r = ::av_ui::win_animation_recorder::WinAnimationRecorder::new();
        let mut dir = EngineString::new();
        ::av_lib::sl_accessor::user_data_directory(&mut dir);
        let mut dir = dir.as_str().to_string();
        dir.push_str("RecordedAnimations");
        dir.push('/');
        r.set_animation_output_directory(&dir, true);
        let w: WinRef = r;
        w.set_id(ANIMATION_RECORDER_ID);
        parent.child_add(&w);
    }

    fn callout_is_visible(w: &WinRef) -> bool {
        w.is_visible()
    }

    fn new_view_input_control_zone(t: u32) -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_zone::ViewInputControlZone::new_rc(av_iface::ZoneManager_ZoneType(t))
    }

    fn new_view_input_control_torch() -> Rc<dyn ViewInputControlInterface> {
        ::av_disasters::view_input_control_torch::ViewInputControlTorch::new()
    }

    fn new_view_input_control_terrain_scrubber(brush: u32, scrubber_flag: bool) -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_terrain_scrubber::ViewInputControlTerrainScrubber::new_rc(brush, scrubber_flag)
    }

    fn new_view_input_control_dispatch(mode: u32) -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_dispatch::ViewInputControlDispatch::new_rc(mode)
    }

    /// Shows the advice link by setting flag 1 on the link button to true.
    fn advice_link_show(link: &WinRef) {
        use av_win::controls::btn::WinBtnInterface;
        av_win::controls::btn::as_btn(&**link).expect("cIGZWinBtn (the QI gave it)").set_btn_flag(1, true);
    }

    /// Returns the budget dialog window from the sub-panel, as a generic window.
    fn budget_panel_window(p: &dyn SubPanel468) -> Option<WinRef> {
        p.window()
    }

    /// Sends two type-3 messages to the advice view manager. The first has the fixed payload {0x287259f6, 0x4a32ca92}. The second repeats the send with the advice message's data in the second slot.
    fn advice_view_manager_messages(v: &View3DWin, advice_data: u64) {
        let w = v.map_view.borrow().clone().expect("+0x498 (not checked)");
        let mut m = av_win::Message { msg_type: 3, p1: 0x2872_59f6, p2: 0x4a32_ca92, ..Default::default() };
        w.do_message(&mut m);
        m.p2 = advice_data;
        w.do_message(&mut m);
    }

    /// Shows the given graph type in the graphs view.
    fn graphs_show_graph_type(g: &av_ui::graphs_view_win_proc::GraphsViewWinProc, t: u32) {
        g.show_graph_type(t);
    }

    fn set_window_enabled(panel: Option<&WinRef>, id: u32, on: bool) {
        let p = panel.expect("+0x280 (not checked)");
        av_win::controls::utils::set_window_enabled(&**p, id, on);
    }

    fn set_window_visible(panel: Option<&WinRef>, id: u32, on: bool) {
        let p = panel.expect("panel");
        av_win::controls::utils::set_window_visible(&**p, id, on, false);
    }

    fn set_window_notification_target_recursive(w: &WinRef, target: &WinRef) {
        av_win::controls::utils::set_window_notification_target_recursive(&**w, Some(target));
    }

    fn create_window_from_script(group: u32, instance: u32, parent: &WinRef) -> Option<WinRef> {
        debug_assert_eq!(group, UI_GROUP);
        crate::app_statics::create_window_from_script_instance(instance, parent, MISSION_PANEL_ID, IID_IGZ_WIN)
    }

    /// Adds the view's message filter to the window.
    fn add_view_message_filter(v: &View3DWin, w: &WinRef) {
        w.add_message_filter(view_win_filter(v));
    }

    /// Formats an hour and minute as a time string via the language utility, with third argument -1.
    fn make_time_string(h: u32, m: u32) -> String {
        let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
        let mut s = EngineString::default();
        lu.make_time_string(h.cast_signed(), m.cast_signed(), -1, &mut s);
        s.as_str().to_string()
    }

    /// Copies the clock frame into a new buffer over the clock's image area, then sets that buffer as the clock bitmap.
    fn clock_blit_frame(bmp: &WinRef, frame: (i32, i32, i32, i32)) {
        let b = av_win::controls::bmp::as_bmp(&**bmp).expect("InterfaceLookup 0xc12cea13 answered");
        let area = b.get_image_area();
        let src = ::av_lib::sl_buffer::SLBuffer::from_ids(0, 0x46a0_06b0, 0x13d1_4ca3, 1, false);
        let dst = ::av_lib::sl_buffer::SLBuffer::from_ids(0, 0x46a0_06b0, 0x13d1_4ca3, 1, false);
        let (Some(sb), Some(db)) = (src.buffer.clone(), dst.buffer.clone()) else {
            panic!("cSLBuffer 0x13d14ca3 (the original calls through it unchecked)")
        };
        let r = framework::math::Rect { left: frame.0, top: frame.1, right: frame.2, bottom: frame.3 };
        db.blt(&*sb, &r, &area, None);
        b.set_bmp(Some(Rc::new(av_win::graphic_bind::GBuf(db)) as Rc<dyn av_win::draw::BufferInterface>));
    }

    /// The `my_sim_panel` as the `MySim` window procedure (the original calls through it unchecked).
    fn my_sim_proc(v: &View3DWin) -> Rc<::av_ui::my_sim_win_proc::MySimWinProc> {
        v.my_sim_panel.borrow().clone().expect("+0x460 cSC4MySimWinProc (not checked)")
    }

    /// Hides the My Sim window proc.
    fn my_sim_hide(v: &View3DWin) {
        let p = my_sim_proc(v);
        p.hide();
    }

    /// Shows the My Sim window proc.
    fn my_sim_show(v: &View3DWin) {
        let p = my_sim_proc(v);
        p.show();
    }

    thread_local! {
        /// The city views this crate created, kept typed next to the interfaces they are held through.
        static VIEWS: av_iface::concrete_slot::ConcreteSlot<View3DWin> =
            const { av_iface::concrete_slot::ConcreteSlot::new() };
    }

    impl View3DWin {
        /// All members zero or empty, with the base window built. Not the full constructor; this is the starting point for it and for tests.
        pub fn blank() -> Rc<Self> {
            let rc = Rc::new_cyclic(|me| Self {
                st: RefCell::new(View3DWinState {
                    sim_hidden_paused: false,
                    loading_new_city: false,
                    current_view_level: 0,
                    scroll_stop_base: 0.0,
                    scroll_stop_scaled: false,
                    scroll_stopping: false,
                    scroll_decel: 0.0,
                    mouse_scroll_speed: 0.0,
                    key_scroll_speed: 0.0,
                    mouse_scroll_x: 0,
                    mouse_scroll_y: 0,
                    mouse_down_r_x: 0,
                    mouse_down_r_y: 0,
                    mouse_r_dragged: false,
                    secondary_menu_id: 0,
                    tertiary_menu_id: 0,
                    advisor_window_shown: false,
                    mayor_sub_panel: 0,
                    mayor_sub_panel_lock: 0,
                    cost_indicator_value: 0,
                    cost_indicator_kind: 0,
                    cost_indicator_on: 0,
                    last_selected_building: 0,
                    last_selected_building_set: false,
                    last_selected_lot: 0,
                    last_selected_lot_set: false,
                    init_result: false,
                    all_rewards_flag_1c8: false,
                    flag_1c9: false,
                    paint_enabled: false,
                    hidden_pause_limit_ms: 0,
                    my_sim_panel_shown: false,
                    panel4_shown: false,
                    scroll_angle: 0.0,
                    cost_fade: 0.0,
                    cursor_x: 0,
                    cursor_y: 0,
                    cost_fade_x: 0,
                    cost_fade_y: 0,
                    contour_on: false,
                    contour_id: 0,
                }),
                base: Window::new(),
                me: me.clone(),
                camera: RefCell::new(None),
                renderer: RefCell::new(None),
                model_maker: RefCell::new(None),
                modifiers: Cell::new(0),
                key_accelerator: RefCell::new(None),
                terrain_query_enabled: Cell::new(false),
                view_input_controls: RefCell::new(Vec::new()),
                persistent_view_input_controls: RefCell::new(Vec::new()),
                simulator: RefCell::new(None),
                hidden_pause_timer: RefCell::new(Timer::new(0)),
                main_panel: RefCell::new(None),
                map_view: RefCell::new(None),
                view_filter_info: RefCell::new(None),
                scroll_speed: Cell::new(0.0),
                scrolling: Cell::new(false),
                key_scroll_x: Cell::new(0),
                key_scroll_y: Cell::new(0),
                secondary_menu: RefCell::new(None),
                tertiary_menu: RefCell::new(None),
                catalog_state: RefCell::new(None),
                panel_468: RefCell::new(None),
                graphs_panel: RefCell::new(None),
                building_select_panel: RefCell::new(None),
                panel_4b0: RefCell::new(None),
                clock_text: RefCell::new(None),
                budget_text: RefCell::new(None),
                population_text: RefCell::new(None),
                mission_panel: RefCell::new(None),
                coverage_helper: Rc::new(CoverageRadiusEffectHelper::new()),
                progress_screen: RefCell::new(None),
                scroll_render_properties: RefCell::new(SavedRenderProperties::constructed()),
                global_effect_triggers: RefCell::new(UnorderedMap::new()),
                frame_timer: RefCell::new(Timer::new(3)),
                auto_notification: RefCell::new(Vec::new()),
                panel_windows: RefCell::new(vec![Vec::new(); 5]),
                panel_host: RefCell::new(None),
                my_sim_panel: RefCell::new(None),
                zoom_min: Cell::new(0),
                zoom_max: Cell::new(0),
                cost_buffer: RefCell::new(None),
                cost_bmp: RefCell::new(None),
                cursor_callout: RefCell::new(None),
                cursor_texts: RefCell::new(Vec::new()),
                o2a: O2aMembers::default(),
                o2c: O2cMembers::default(),
                o2b: O2bMembers::default(),
            });
            let w: WinRef = rc.clone();
            Window::attach(&w);
            VIEWS.with(|s| s.publish(&rc));
            rc
        }

        /// The city view behind any handle to it (its window, its view interface), read from this
        /// crate's typed slot. None for an object this crate did not create (a test double).
        pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<View3DWin>> {
            VIEWS.with(|s| s.get(handle))
        }

        fn as_win(&self) -> Option<Rc<dyn WinInterface>> {
            self.me.upgrade().map(|r| r as Rc<dyn WinInterface>)
        }

        // ---- trivial ones -------------------------------------------------------------------

        /// Does nothing; the error report string is discarded.
        pub fn set_error_report_string(&self, _s: &str) {}

        /// Returns this window as a base window handle.
        pub fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
            self.as_win()
        }

        /// Returns the renderer, if one is set.
        pub fn get_renderer(&self) -> Option<Rc<dyn Render3DInterface>> {
            self.renderer.borrow().clone()
        }

        /// Returns the key accelerator, if one is set.
        pub fn get_key_accelerator(&self) -> Option<Rc<dyn WinKeyAcceleratorInterface>> {
            self.key_accelerator.borrow().clone()
        }

        /// Returns the current view level.
        pub fn get_current_view_level(&self) -> i32 {
            self.current_view_level().cast_signed()
        }

        /// Does not handle key down; always returns false.
        pub fn on_key_down_3d(&self, _key: u32, _mods: u32) -> bool {
            false
        }

        /// Does not handle key up; always returns false.
        pub fn on_key_up_3d(&self, _key: u32, _mods: u32) -> bool {
            false
        }

        /// Does nothing.
        pub fn display_terrain_pick_debug_string(&self, _x: i32, _y: i32) {}

        /// Reports whether terrain query is enabled.
        pub fn get_terrain_query_enabled(&self) -> bool {
            self.terrain_query_enabled.get()
        }

        // ---- R8-O0-08a ------------------------------------------------------------------

        /// Creates a progress screen covering this window's area, initializes it, and stores it in place of any previous one. The replaced screen is released by dropping its Rc.
        pub fn create_progress_screen(&self, progress_flag: bool) {
            let area = self.base_area();
            let ps = av_ui::progress_screen::ProgressScreen::new(&area, progress_flag);
            self.progress_screen.replace(Some(ps.clone()));
            ps.init();
        }

        fn base_area(&self) -> framework::math::Rect {
            self.get_area()
        }

        /// Queries the stored manager for the view manager interface and returns it, or None if it is missing.
        pub fn get_view_manager(&self) -> Option<Rc<dyn ViewManager>> {
            let w = self.map_view.borrow().clone()?;
            // The map view is its own view manager.
            ::av_ui::win_map_view::WinMapView::concrete(&w).map(|m| m as Rc<dyn ViewManager>)
        }

        /// Performs the temporary pause used while the simulation is hidden.
        pub fn do_temporary_sim_hidden_pause(&self) {
            if !self.sim_hidden_paused()
                && let Some(sim) = self.simulator.borrow().clone()
            {
                self.put_sim_hidden_paused(true);
                sim.hidden_pause();
            }
            self.hidden_pause_timer.borrow_mut().restart();
        }

        /// Performs the matching resume after a temporary sim-hidden pause.
        pub fn do_temporary_sim_hidden_resume(&self) {
            if self.sim_hidden_paused() {
                self.put_sim_hidden_paused(false);
                if let Some(sim) = self.simulator.borrow().clone() {
                    sim.hidden_resume();
                }
            }
            self.hidden_pause_timer.borrow_mut().reset();
        }

        /// Sets the key accelerator. Setting the same accelerator again does nothing; otherwise the new one replaces the old, and the Rc handles the reference counts.
        pub fn set_key_accelerator(&self, acc: Option<&Rc<dyn WinKeyAcceleratorInterface>>) {
            let mut cur = self.key_accelerator.borrow_mut();
            let unchanged = match (cur.as_ref(), acc) {
                (Some(a), Some(b)) => same(a, b),
                (None, None) => true,
                _ => false,
            };
            if unchanged {
                return;
            }
            *cur = acc.cloned();
        }

        /// Stops scrolling.
        pub fn scroll_stop(&self) -> bool {
            if !self.scrolling.get() {
                return true;
            }
            self.put_scroll_stopping(true);
            let mut decel = self.scroll_stop_base();
            if self.scroll_stop_scaled() {
                decel *= self.scroll_speed.get();
            }
            self.put_scroll_decel(decel);
            true
        }

        /// Returns the (angle, speed) scroll arguments, or None when no scrolling should happen.
        /// If the no-edge-scroll preference is on, the stored scroll offsets are zeroed after being read, so the returned values are the old ones.
        pub fn recalc_scroll_args(&self, pref_no_edge_scroll: bool) -> Option<(f32, f32)> {
            let kx = self.key_scroll_x.get();
            let mut mx = self.mouse_scroll_x();
            let mut my = self.mouse_scroll_y();
            let keyboard = kx != 0 || self.key_scroll_y.get() != 0;
            let zoom = self.camera.borrow().as_ref().map_or(0, |c| c.virtual_zoom());
            // cvtsi2ss, cvttss2si, cvtsi2ss: (float)(int)(float)zoom.
            let z = ((zoom.to_f32_lossy()).trunc_sat::<i32>()).to_f32_lossy();
            let speed = SCROLL_ZOOM_BASE.powf(z);
            if pref_no_edge_scroll {
                self.put_mouse_scroll_x(0);
                self.put_mouse_scroll_y(0);
            }
            if kx != 0 {
                mx = kx;
            }
            let ky = self.key_scroll_y.get();
            if ky != 0 {
                my = ky;
            }
            if (my | mx) == 0 {
                return None;
            }
            let idx = ((i64::from(my) + 1) * 3 + 1 + i64::from(mx)).wrap::<usize>();
            let angle = f32::from_bits(SCROLL_ANGLES[idx]);
            let base = if keyboard { self.key_scroll_speed() } else { self.mouse_scroll_speed() };
            Some((angle, speed * base))
        }

        /// Recalculates scroll velocity. If a direction is set, starts scrolling with that angle and speed; otherwise stops scrolling unless already stopping.
        pub fn recalc_scroll_velocity(&self) {
            let pref = crate::app_statics::preferences().is_some_and(|p| p.u8_at(PREF_NO_EDGE_SCROLL) != 0);
            match self.recalc_scroll_args(pref) {
                Some((angle, speed)) => self.set_scrolling(true, angle, speed),
                None => {
                    if !self.scroll_stopping() {
                        self.scroll_stop();
                    }
                }
            }
        }

        /// The view filter currently applied to picking and drawing, if any.
        pub fn current_view_filter_info(&self) -> Option<Rc<ViewFilterInformation>> {
            self.view_filter_info.borrow().clone()
        }

        /// Sets the current view filter info and returns true. Keeps the old info, sends a change message carrying the old and new values, swaps in the new info, then sends a second change message.
        /// Both sends are skipped when the message service is absent.
        pub fn set_current_view_filter_info(&self, info: &Option<Rc<ViewFilterInformation>>) -> bool {
            let old: Option<Rc<ViewFilterInformation>> = self.view_filter_info.borrow().clone();
            let ms2 = sl_ms2();
            let send = |t: u32| {
                if let Some(ms2) = &ms2 {
                    let m = new_message();
                    m.set_type(t);
                    m.set_data(1, &raw const old as u64);
                    m.set_data(2, std::ptr::from_ref(info) as u64);
                    let m: MessageRef = m;
                    ms2.message_send(&m);
                }
            };
            send(MSG_VIEW_FILTER_CHANGING);
            {
                let mut cur = self.view_filter_info.borrow_mut();
                let unchanged = match (cur.as_ref(), info.as_ref()) {
                    (Some(a), Some(b)) => same(a, b),
                    (None, None) => true,
                    _ => false,
                };
                if !unchanged {
                    *cur = info.clone();
                }
            }
            send(MSG_VIEW_FILTER_CHANGED);
            true
        }

        /// Copies the current view level info into the output.
        pub fn get_current_view_level_info(&self, out: &mut ViewLevelInfo) {
            out.level = self.current_view_level();
        }

        /// Sets the view level info. Does nothing if the level is unchanged; otherwise stores the new info and sends two change messages carrying the old and new levels.
        /// Both sends are skipped when the message service is absent.
        pub fn set_current_view_level_info(&self, info: &mut ViewLevelInfo) {
            let new = info.level;
            let old = self.current_view_level();
            if old == new {
                return;
            }
            let (l40, l32) = (old, new);
            self.put_current_view_level(new);
            if let Some(ms2) = sl_ms2() {
                for t in [MSG_VIEW_LEVEL_CHANGING, MSG_VIEW_LEVEL_CHANGED] {
                    let m = new_message();
                    m.set_type(t);
                    m.set_data(1, &raw const l40 as u64);
                    m.set_data(2, &raw const l32 as u64);
                    let m: MessageRef = m;
                    ms2.message_send(&m);
                }
            }
        }

        /// Sets the current view level.
        pub fn set_current_view_level(&self, level: u32) {
            if self.current_view_level() == level {
                return;
            }
            let mut info = ViewLevelInformation { level, reserved: 0 };
            self.set_current_view_level_info(&mut info);
        }

        /// Returns the top entry of the input control stack, if any.
        pub fn get_current_view_input_control(&self) -> Option<Rc<dyn ViewInputControlInterface>> {
            self.view_input_controls.borrow().last().cloned()
        }

        /// Posts an input control change message carrying the old and new controls.
        /// Does nothing when the message service is absent.
        pub fn send_view_input_control_change_message(
            &self,
            old: Option<&Rc<dyn ViewInputControlInterface>>,
            new: Option<&Rc<dyn ViewInputControlInterface>>,
        ) {
            let Some(ms2) = sl_ms2() else { return };
            let ptr =
                |c: Option<&Rc<dyn ViewInputControlInterface>>| c.map_or(0, |c| Rc::as_ptr(c).cast::<()>() as u64);
            let base = Rc::try_unwrap(new_message()).ok().expect("fresh message");
            let m = Rc::new(Message2ChangeInputControl { input_control: RefCell::new(None), base });
            m.set_type(MSG_VIEW_INPUT_CONTROL_CHANGED);
            m.set_data(1, ptr(old));
            m.set_unknown(old.map(|c| framework::concrete_slot::published(c.clone()) as Rc<dyn Object>));
            m.set_data(2, ptr(new));
            *m.input_control.borrow_mut() = new.cloned();
            let m: MessageRef = m;
            ms2.message_post(&m, false);
        }

        /// Removes current input controls until removal fails; returns false.
        pub fn remove_all_view_input_controls(&self, b: bool) -> bool {
            while self.remove_current_view_input_control(b) {}
            false
        }

        pub fn add_persistent_view_input_control(&self, ctrl: Option<&Rc<dyn ViewInputControlInterface>>) -> bool {
            let Some(ctrl) = ctrl else { return true };
            if !ctrl.init() {
                return true;
            }
            ctrl.set_window(self.as_win().as_ref());
            tool_add_ref(ctrl);
            self.persistent_view_input_controls.borrow_mut().push(ctrl.clone());
            ctrl.activate();
            true
        }

        /// Removes every matching persistent control: each match is deactivated, shut down, released and erased. The scan stays on the same slot, so repeated entries are removed too.
        pub fn remove_persistent_view_input_control(&self, ctrl: Option<&Rc<dyn ViewInputControlInterface>>) -> bool {
            let mut found = false;
            let mut i = 0;
            loop {
                let cur = {
                    let v = self.persistent_view_input_controls.borrow();
                    if i >= v.len() {
                        break;
                    }
                    v[i].clone()
                };
                let hit = ctrl.is_some_and(|c| same(c, &cur));
                if !hit {
                    i += 1;
                    continue;
                }
                cur.deactivate();
                cur.shutdown();
                tool_release(&cur);
                self.persistent_view_input_controls.borrow_mut().remove(i);
                found = true;
            }
            found
        }

        /// Removes all persistent controls from last to first: each is deactivated, shut down, released and popped. Returns true.
        pub fn remove_all_persistent_view_input_controls(&self) -> bool {
            loop {
                let last = {
                    let v = self.persistent_view_input_controls.borrow();
                    match v.last() {
                        Some(c) => c.clone(),
                        None => break,
                    }
                };
                last.deactivate();
                last.shutdown();
                tool_release(&last);
                self.persistent_view_input_controls.borrow_mut().pop();
            }
            true
        }

        /// Picks the terrain point at x, y into out by delegating to the renderer with b. With no renderer, zeroes the point and returns false.
        pub fn pick_terrain(&self, x: i32, y: i32, out: &mut [f32; 3], b: bool) -> bool {
            let r = self.renderer.borrow().clone();
            match r {
                None => {
                    *out = [0.0; 3];
                    false
                }
                Some(r) => r.pick_terrain_screen(x, y, out, false, b),
            }
        }

        /// The occupant under screen point (`x`, `y`): an unfiltered renderer pick whose model
        /// owner is returned when it is an occupant. `None` without a renderer or a hit.
        pub fn pick_occupant_at(&self, x: i32, y: i32) -> Option<Rc<dyn OccupantInterface>> {
            let r = self.renderer.borrow().clone()?;
            let mut inst = None;
            if !r.pick(x, y, None, &mut inst) {
                return None;
            }
            av_iface::handle_occupant(&inst?.get_owner()?)
        }

        /// Offers the character to stacked controls from last; the first taker wins. Then offers it to persistent controls from last, OR-ing the results.
        /// The persistent loop is bounded by the stack's size, so with fewer stack controls than the index it stops early; this quirk is kept.
        pub fn on_character(&self, c: i8) -> bool {
            let stack_len = || self.view_input_controls.borrow().len();
            let mut i = stack_len().wrap::<i64>() - 1;
            while i >= 0 && (i.wrap::<usize>()) < stack_len() {
                let ctl = self.view_input_controls.borrow()[i.wrap::<usize>()].clone();
                tool_add_ref(&ctl);
                let r = ctl.on_character(c);
                tool_release(&ctl);
                if r {
                    return true;
                }
                i -= 1;
            }
            let mut acc = false;
            let mut j = self.persistent_view_input_controls.borrow().len().wrap::<i64>() - 1;
            while j >= 0 {
                if j.wrap::<usize>() >= stack_len() {
                    break;
                }
                let ctl = self.persistent_view_input_controls.borrow()[j.wrap::<usize>()].clone();
                tool_add_ref(&ctl);
                let r = ctl.on_character(c);
                acc = acc || r;
                tool_release(&ctl);
                j -= 1;
            }
            acc
        }

        /// The shared body of ProcessKeyDown/ProcessKeyUp: stack from the back (the first that
        /// takes it stops that loop), then every persistent control from the back, `ORed` in.
        fn process_key(&self, key: u32, mods: u32, f: impl Fn(&dyn ViewInputControlInterface) -> bool) -> bool {
            self.modifiers.set(mods);
            let _ = key;
            let mut res = false;
            let stack_len = || self.view_input_controls.borrow().len();
            let mut i = stack_len().wrap::<i64>() - 1;
            while i >= 0 && (i.wrap::<usize>()) < stack_len() {
                let ctl = self.view_input_controls.borrow()[i.wrap::<usize>()].clone();
                tool_add_ref(&ctl);
                let r = f(&*ctl);
                tool_release(&ctl);
                if r {
                    res = true;
                    break;
                }
                i -= 1;
            }
            let pers_len = || self.persistent_view_input_controls.borrow().len();
            let mut j = pers_len().wrap::<i64>() - 1;
            while j >= 0 && (j.wrap::<usize>()) < pers_len() {
                let ctl = self.persistent_view_input_controls.borrow()[j.wrap::<usize>()].clone();
                tool_add_ref(&ctl);
                let r = f(&*ctl);
                res = res || r;
                tool_release(&ctl);
                j -= 1;
            }
            res
        }

        pub fn process_key_down(&self, key: u32, mods: u32) -> bool {
            self.process_key(key, mods, |c| c.on_key_down(key, mods))
        }

        pub fn process_key_up(&self, key: u32, mods: u32) -> bool {
            self.process_key(key, mods, |c| c.on_key_up(key, mods))
        }

        /// Calls `f` on the controls of `v` from the back while the index is in bounds; true
        /// at the first that takes it.
        fn dispatch_back(
            &self,
            v: &RefCell<Vec<Rc<dyn ViewInputControlInterface>>>,
            f: impl Fn(&dyn ViewInputControlInterface) -> bool,
        ) -> bool {
            let len = || v.borrow().len();
            let mut i = len().wrap::<i64>() - 1;
            while i >= 0 && (i.wrap::<usize>()) < len() {
                let ctl = v.borrow()[i.wrap::<usize>()].clone();
                tool_add_ref(&ctl);
                let r = f(&*ctl);
                tool_release(&ctl);
                if r {
                    return true;
                }
                i -= 1;
            }
            false
        }

        /// Left mouse down: with a city in a tutorial, the tutorial system may consume the click and may also move it. Then the persistent controls, then the stack, both from last. Always returns true.
        pub fn on_mouse_down_l(&self, x: i32, y: i32, mods: u32) -> bool {
            let (mut x, mut y) = (x, y);
            self.modifiers.set(mods);
            if let Some(city) = ctx().try_city()
                && let Some(t) = city.get_tutorial_system()
                && t.is_tutorial()
                && !t.filter_left_mouse_click(&mut x, &mut y, -1)
            {
                return true;
            }
            if self.dispatch_back(&self.persistent_view_input_controls, |c| c.on_mouse_down_l(x, y, mods)) {
                return true;
            }
            self.dispatch_back(&self.view_input_controls, |c| c.on_mouse_down_l(x, y, mods));
            true
        }

        /// Right mouse down: captures the mouse and offers the click to persistent controls, then the stack; the first taker wins and the method returns true.
        /// If nobody takes the click, records the point and pushes a new city-scroll input control in mouse scroll mode, returning true.
        pub fn on_mouse_down_r(&self, x: i32, y: i32, mods: u32) -> bool {
            self.modifiers.set(mods);
            if let (Some(m), Some(me)) = (self.base.wm(), self.base.this()) {
                m.set_capture(Some(&me));
            }
            if self.dispatch_back(&self.persistent_view_input_controls, |c| c.on_mouse_down_r(x, y, mods)) {
                return true;
            }
            if self.dispatch_back(&self.view_input_controls, |c| c.on_mouse_down_r(x, y, mods)) {
                return true;
            }
            self.put_mouse_down_r_x(x);
            self.put_mouse_down_r_y(y);
            self.put_mouse_r_dragged(false);
            // Creates a city-scroll input control, makes it the current control at level 0, and sets its mouse scroll position to x, y.
            let scroll = crate::view_input_control_city_scroll::ViewInputControlCityScroll::new().into_rc();
            let ctrl: Rc<dyn ViewInputControlInterface> = scroll.clone();
            self.set_current_view_input_control(Some(&ctrl), 0);
            scroll.set_mouse_scroll(x, y);
            true
        }

        /// Mouse wheel: offers the event to the stack from last, first taker wins, and returns true. Then every persistent control from last, ignoring results. Then zooms in for a positive delta, otherwise zooms out. Returns true.
        pub fn on_mouse_wheel(&self, x: i32, y: i32, mods: u32, delta: i32) -> bool {
            self.modifiers.set(mods);
            if self.dispatch_back(&self.view_input_controls, |c| c.on_mouse_wheel(x, y, mods, delta)) {
                return true;
            }
            self.dispatch_back(&self.persistent_view_input_controls, |c| {
                c.on_mouse_wheel(x, y, mods, delta);
                false
            });
            if delta > 0 {
                self.zoom_in();
            } else {
                self.zoom_out();
            }
            true
        }

        /// Sets the caption of the main panel's second child to the city name. Neither the panel nor the child is checked for presence.
        pub fn update_city_name(&self) {
            let Some(city) = ctx().try_city() else { return };
            let mut name = EngineString::default();
            city.get_city_name(&mut name);
            if let Some(p) = self.main_panel.borrow().clone() {
                av_win::controls::utils::set_window_caption(&*p, ID_CITY_NAME, name.as_str());
            }
        }

        pub fn update_zoom_buttons(&self) -> bool {
            let p = self.main_panel.borrow().clone();
            let can_in = self.can_zoom_in();
            if let Some(p) = &p {
                av_win::controls::utils::set_window_enabled(&**p, ID_ZOOM_IN_BUTTON, can_in);
            }
            let can_out = self.can_zoom_out();
            match &p {
                Some(p) => av_win::controls::utils::set_window_enabled(&**p, ID_ZOOM_OUT_BUTTON, can_out),
                None => false,
            }
        }

        /// Posts the scroll-end message. When render-property flag 30 is set, it restores the saved render-property snapshot (its vectors, but not its reference count, since an `Rc` has no writable count), resets the lighting tint, and forces a full redraw.
        pub fn do_scroll_end(&self) {
            post_message2(MSG_SCROLL_END);
            let Some(rp) = ctx().try_render_properties() else { return };
            if !rp.bool_value(RP_BOOL_SCROLL_SIMPLIFY) {
                return;
            }
            if let Some(app) = ctx().try_sc4() {
                let _ = app.get_render_properties();
            }
            {
                let saved = self.scroll_render_properties.borrow();
                for (i, v) in saved.bools.iter().enumerate() {
                    rp.set_bool_value(i.trunc::<u32>(), *v);
                }
                for (i, v) in saved.ints.iter().enumerate() {
                    rp.set_int_value(i.trunc::<u32>(), *v);
                }
                for (i, v) in saved.floats.iter().enumerate() {
                    rp.set_float_value(i.trunc::<u32>(), *v);
                }
            }
            if let Some(lm) = lighting_manager() {
                lm.reset_lighting_tint();
            }
            if let Some(r) = self.renderer.borrow().clone() {
                r.force_full_redraw();
            }
        }

        /// Posts the scroll-begin message. When render-property flag 30 is set, it snapshots the current render properties, clears flags 9, 10, 32 and 13, copies float 10 into float 9, and sets the lighting tint to yellow at strength 0.1.
        pub fn do_scroll_begin(&self) {
            post_message2(MSG_SCROLL_BEGIN);
            let Some(rp) = ctx().try_render_properties() else { return };
            if !rp.bool_value(RP_BOOL_SCROLL_SIMPLIFY) {
                return;
            }
            // The original calls through the result with no null test.
            let Some(src) = ctx().try_sc4().and_then(|a| a.get_render_properties()) else { return };
            *self.scroll_render_properties.borrow_mut() = SavedRenderProperties {
                bools: (0..src.num_bool_properties().trunc::<u32>()).map(|i| src.bool_value(i)).collect(),
                ints: (0..src.num_int_properties().max(0).cast_unsigned()).map(|i| src.int_value(i)).collect(),
                floats: (0..src.num_float_properties().max(0).cast_unsigned()).map(|i| src.float_value(i)).collect(),
            };
            for id in RP_SCROLL_BOOLS_OFF {
                src.set_bool_value(id, false);
            }
            let f = src.float_value(RP_FLOAT_GET);
            src.set_float_value(RP_FLOAT_SET, f);
            if let Some(lm) = lighting_manager() {
                let c = Vector3 { x: SCROLL_TINT_COLOR[0], y: SCROLL_TINT_COLOR[1], z: SCROLL_TINT_COLOR[2] };
                lm.set_lighting_tint(&c, SCROLL_TINT_ALPHA);
            }
        }

        /// When the stream opens and its version is 4 or lower, reads the user-data variant and the camera, renderer, model maker and simulator by deserialization, without adding references, so the previous pointers are replaced rather than released.
        /// Then reads a count and that many key/value pairs into the map, and clears the secondary map.
        /// A failed read yields 0 for the count and keeps the last value read.
        pub fn do_load(&self, seg: Option<&Rc<dyn PersistDBSegment>>, variant: Option<&Rc<dyn VariantInterface>>) {
            let ls = av_lib::load_save::AutoLoadStream::new(seg, SAVE_TYPE, SAVE_GROUP, SAVE_INSTANCE);
            if !ls.is_open() || ls.version > SAVE_VERSION {
                return;
            }
            let Some(is) = ls.stream.clone() else { return };
            is.set_user_data(variant);
            let u = &*is;
            // Querying the camera control for its typed interface returns the same object, which leads back to the concrete control.
            let cam: Option<Rc<dyn av_iface::CameraControlInterface>> =
                ::av_lib::load_save::read_serializable::<dyn av_iface::CameraControlInterface>(u, false).ok().flatten();
            *self.camera.borrow_mut() =
                cam.and_then(|c| ::av_render::render_3d::camera_control_from_any(&c)).map(|c| c as Rc<dyn CameraZoom>);
            let r = ::av_lib::load_save::read_serializable_as::<dyn Render3DInterface>(u, IID_3_D_RENDER, false)
                .ok()
                .flatten();
            *self.renderer.borrow_mut() = r;
            let mm = ::av_lib::load_save::read_serializable::<ModelMaker>(u, false).ok().flatten();
            *self.model_maker.borrow_mut() = mm;
            let sim = ::av_lib::load_save::read_serializable::<dyn SimulatorInterface>(u, false).ok().flatten();
            *self.simulator.borrow_mut() = sim;
            let mut count = 0u32;
            is.get_uint32(&mut count);
            let (mut key, mut value) = (0u32, 0u32);
            let mut i = 0u32;
            if count != 0 {
                loop {
                    is.get_uint32(&mut key);
                    is.get_uint32(&mut value);
                    *self.global_effect_triggers.borrow_mut().get_or_insert_with(key, || 0) = value;
                    i += 1;
                    if i >= count {
                        break;
                    }
                }
            }
            self.put_loading_new_city(false);
        }

        /// Writes the view's state to the save segment as a version 4 stream: the camera, renderer, model maker and simulator are serialized first, then the map's size and each key and value in list order. Write results are not checked.
        pub fn do_save(&self, seg: Option<&Rc<dyn PersistDBSegment>>) {
            let ss = av_lib::load_save::AutoSaveStream::new(seg, SAVE_TYPE, SAVE_GROUP, SAVE_INSTANCE, SAVE_VERSION);
            if !ss.is_open() {
                return;
            }
            let Some(os) = ss.output_stream.clone() else { return };
            let u = &*os;
            let cam = self.camera.borrow().clone();
            let cam_unknown = cam.and_then(CameraZoom::as_unknown_rc);
            av_lib::load_save::write_serializable_rc(u, cam_unknown.as_ref());
            let r = self.renderer.borrow().clone();
            av_lib::load_save::write_serializable_rc(u, r.as_ref());
            let mm = self.model_maker.borrow().clone();
            let mm_unknown = mm.as_ref().map(|m| model_maker_unknown(m));
            av_lib::load_save::write_serializable_rc(u, mm_unknown.as_ref());
            let sim = self.simulator.borrow().clone();
            av_lib::load_save::write_serializable_rc(u, sim.as_ref());
            let map = self.global_effect_triggers.borrow();
            os.set_uint32(map.len().trunc::<u32>());
            for (k, v) in map.iter() {
                os.set_uint32(*k);
                os.set_uint32(*v);
            }
        }

        // ---- R8-O0-08b ------------------------------------------------------------------

        /// Passes the command to the base window handler, which returns false.
        pub fn on_command_3d(&self, _code: u32, _param: u64) -> bool {
            false
        }

        /// The alert border image for the city's state: a disaster wins over an active situation, which wins over the
        /// pause; with none of them the border is empty. Each state is only asked for while the earlier ones are false.
        pub(crate) fn alert_border_for(
            disaster: impl FnOnce() -> bool,
            situation: impl FnOnce() -> bool,
            paused: impl FnOnce() -> bool,
        ) -> Option<u32> {
            if disaster() {
                Some(ALERT_BORDER_DISASTER)
            } else if situation() {
                Some(ALERT_BORDER_SITUATION)
            } else if paused() {
                Some(ALERT_BORDER_PAUSED)
            } else {
                None
            }
        }

        /// Sets the alert border to red during a disaster, to the situation border while a situation is active, to the pause border when paused, or hides it otherwise. The city is not checked for presence.
        pub fn update_alert_border(&self) {
            let Some(child) = WinInterface::get_child_as_recursive(self, ID_ALERT_BORDER, IID_WIN_ALERT_BORDER) else {
                return;
            };
            let Some(border) = ::av_ui::win_alert_border::WinAlertBorder::concrete(&child) else {
                return;
            };
            let border: Rc<dyn av_iface::WinAlertBorderInterface> = border;
            let city = ctx().city();
            let disaster = city.get_disaster_layer();
            let situation = city.get_city_situation_manager();
            let sim = ctx().try_simulator();
            let instance = Self::alert_border_for(
                || disaster.as_ref().is_some_and(|d| d.is_a_disaster_ongoing()),
                || situation.as_ref().is_some_and(|s| s.get_active_situation().is_some()),
                || sim.as_ref().is_some_and(|s| s.is_paused()),
            );
            match instance {
                None => border.set_image(None),
                Some(i) => {
                    let b = ::av_lib::sl_buffer::SLBuffer::from_ids(0, ALERT_BORDER_GROUP, i, 1, false);
                    if let Some(img) = b.buffer.as_ref() {
                        border.set_image(Some(img));
                    }
                }
            }
        }

        /// With the mission panel and a situation manager present, sets the title and progress text of the panel. The panel's height follows the progress text, and the panel is hidden when there is no progress text. `advice` is only checked for presence.
        pub fn update_mission_progress(&self, advice: bool, show_progress: u32) {
            let Some(panel) = self.mission_panel.borrow().clone() else { return };
            let city = ctx().city();
            let Some(csm) = city.get_city_situation_manager() else { return };
            let active = csm.get_active_situation();
            let frame = panel.get_child_window_from_id(ID_MISSION_FRAME).expect("child 0x1000_0005 (not checked)");
            let progress_win =
                frame.get_child_window_from_id(ID_MISSION_PROGRESS).expect("child 0xc3cb614 (not checked)");
            let mut progress = EngineString::default();
            if !advice {
                let s = ::av_lib::sl_string::SLString::from_ids(STR_NO_MISSION_GROUP, STR_NO_MISSION_INSTANCE, true);
                av_win::controls::utils::set_window_caption(&*panel, ID_MISSION_TITLE, s.string.as_str());
            } else if show_progress != 0 {
                let adv = active.expect("GetActiveSituation (not checked)");
                let mut title = EngineString::default();
                if adv.get_success_condition_text(&mut title) {
                    av_win::controls::utils::set_window_caption(&*panel, ID_MISSION_TITLE, title.as_str());
                    let idx = csm.get_current_target_index().trunc::<u16>();
                    progress = adv.get_progress_text(idx);
                    av_win::controls::utils::set_window_caption(&*panel, ID_MISSION_PROGRESS_TEXT, progress.as_str());
                }
            }
            if progress.as_str().is_empty() {
                frame.set_h(progress_win.get_t() + 8);
                progress_win.hide_window();
            } else {
                frame.set_h(progress_win.get_b() + 8);
                progress_win.show_window();
            }
        }

        /// Sets the date text from the language utility's date string for the month, day and year, using the year from [`clock_year_arg`].
        pub fn update_simulation_clock(&self) {
            if self.clock_text.borrow().is_none() || self.simulator.borrow().is_none() {
                return;
            }
            let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
            let sim = self.simulator.borrow().clone().expect("+0x238");
            let date = sim.get_sim_date().expect("GetSimDate (not checked)");
            let start = framework::date::SharedDate::default();
            ctx().simulator().get_sim_start_date(&start);
            let year =
                clock_year_arg(date.year().cast_signed(), framework::date::DateInterface::year(&start).cast_signed());
            let mut s = String::new();
            lu.make_date_string(date.month().cast_signed(), date.day_of_month().cast_signed(), year, &mut s, 0);
            let text = self.clock_text.borrow().clone().expect("+0x4b8");
            text.set_caption(&s);
        }

        /// Sets the residential population text, formatted as a number by the language utility. The population is 0 when there is no residential simulator.
        pub fn update_population(&self) {
            let Some(text) = self.population_text.borrow().clone() else { return };
            let pop = ctx().try_residential_sim().map_or(0, |r| i64::from(r.get_population().cast_unsigned()));
            let s = make_number_string(pop);
            text.set_caption(&s);
        }

        /// Shows the funds as money in the budget text, in red (119, 0, 0) when negative and (68, 85, 102) otherwise. Refreshes the cost indicator when it is up, then refreshes the budget panel if it is visible.
        pub fn update_budget(&self) {
            if let Some(text) = self.budget_text.borrow().clone() {
                let Some(city) = ctx().try_city() else { return };
                let funds = city.get_budget_simulator().expect("GetBudgetSimulator (not checked)").get_total_funds();
                let mut s = EngineString::default();
                let lu = language_utility_money();
                let svc = ::av_lib::utility::UtilityServices { language_utility: Some(&*lu), ..Default::default() };
                ::av_lib::utility::format_money_string(funds, &mut s, &svc);
                text.set_caption(s.as_str());
                let gs = graphic_system();
                let native = if funds < 0 {
                    gs.convert_rgb_value_to_native(119, 0, 0)
                } else {
                    gs.convert_rgb_value_to_native(68, 85, 102)
                };
                text_set_color_idx(&text, 0, native);
                if self.cost_indicator_kind() == 1 && self.cost_indicator_on() == 1 {
                    self.set_cost_indicator(self.cost_indicator_value());
                }
            }
            let panel = self.panel_468.borrow().clone().expect("+0x468 (not checked)");
            if panel.is_visible() {
                panel.update();
            }
        }

        /// Sets the renderer's time of day from the clock's hour and minute (minute / 60 + hour). If that reports a change, forces a full view redraw (see `update_ambient_light_level_with`). The preferences lookup is unused.
        pub fn update_ambient_light_level(&self) {
            // The renderer is checked before the clock is read.
            if self.renderer.borrow().is_none() {
                return;
            }
            let clock = sp_24_hour_clock().expect("SL::sp24HourClock (not checked)");
            self.update_ambient_light_level_with(clock.get_visual_hour(), clock.get_visual_minute());
        }

        /// The body of `UpdateAmbientLightLevel` after the clock reads (`hour`, `minute`).
        pub fn update_ambient_light_level_with(&self, hour: u32, minute: u32) {
            let Some(r) = self.renderer.borrow().clone() else { return };
            if let Some(sc4) = ctx().try_sc4() {
                let _ = sc4.get_preferences();
            }
            let Some(lm) = r.get_lighting_manager() else { return };
            if lm.set_time_of_day(time_of_day(hour, minute)) {
                // This exists only in Avenue: on the live renderer the redraw goes through
                // `port_lighting_full_view_update`: in live play a lighting step keeps every zoom's
                // retained scene (their replays relight to the new global light) instead of marking
                // them all stale every few visual minutes; deterministic runs and every other case
                // do `ForceFullRedraw` (reason 10) as the original.
                match av_render::render_3d::port_live_render() {
                    Some(live) if std::ptr::addr_eq(Rc::as_ptr(&live), Rc::as_ptr(&r)) => {
                        live.port_lighting_full_view_update();
                    }
                    _ => r.force_full_redraw(),
                }
            }
        }

        /// Runs the scripted budget-failure modal dialog under an automatic game pause (arguments false, false, true, true), then requests the region view with `false`.
        pub fn do_budget_failure(&self) {
            {
                let _pause = ::av_lib::utility::AutoGamePause::new(
                    false,
                    false,
                    true,
                    true,
                    ::av_lib::utility::UtilityServices::default(),
                );
                do_scripted_modal_dialog(BUDGET_FAILURE_DIALOG, BUDGET_FAILURE_DIALOG_ID);
            }
            if let Some(sc4) = ctx().try_sc4() {
                sc4.request_go_to_region_view(false);
            }
        }

        /// Sets the first caption of the progress screen to empty.
        pub fn update_progress_message(&self) {
            let Some(ps) = self.progress_screen.borrow().clone() else { return };
            let s = EngineString::default();
            ps.set_caption(1, &s);
        }

        /// Sets the toggle state of the three day/night buttons in the secondary menu.
        pub fn update_day_night_buttons(&self) {
            let clock = sp_24_hour_clock().expect("SL::sp24HourClock (not checked)");
            self.update_day_night_buttons_with(clock.get_visual_time_mode().0);
        }

        /// `UpdateDayNightButtons` after `GetVisualTimeMode` (`mode`).
        pub fn update_day_night_buttons_with(&self, mode: u32) {
            let Some(menu) = self.secondary_menu.borrow().clone() else { return };
            av_win::controls::utils::set_button_toggle_state(
                &*menu,
                DAY_NIGHT_BUTTONS[0].0,
                mode == DAY_NIGHT_BUTTONS[0].1,
            );
            for &(id, m) in &DAY_NIGHT_BUTTONS[1..] {
                av_win::controls::utils::set_button_toggle_state(&*menu, id, mode == m);
            }
        }

        /// Shows the mayor sub-panel identified by `panel`.
        pub fn show_mayor_sub_panel(&self, panel: u32) {
            let mut all_hidden = true;
            if self.mayor_sub_panel_lock() == 0 {
                let city = ctx().city();
                let adv = city.get_advisor_system().expect("GetAdvisorSystem (not checked)");
                if panel == PANEL_ADVISORS {
                    advisor_show_window(&adv);
                    self.put_advisor_window_shown(true);
                    all_hidden = true;
                } else if !advisor_is_window_visible(&adv) {
                    all_hidden = true;
                } else {
                    let adv = city.get_advisor_system().expect("GetAdvisorSystem");
                    advisor_hide_window(&adv);
                    all_hidden = false;
                }
                if let Some(p) = self.panel_468.borrow().clone() {
                    if panel == PANEL_468 {
                        p.show();
                    } else if p.is_visible() {
                        p.hide();
                        all_hidden = false;
                    }
                }
                if let Some(w) = self.f498_win() {
                    if panel == PANEL_498 {
                        w.show_window();
                    } else {
                        w.hide_window();
                        all_hidden = false;
                    }
                }
                if let Some(g) = self.graphs_panel.borrow().clone() {
                    if panel == PANEL_GRAPHS {
                        g.show_window();
                    } else if g.is_visible() {
                        g.hide_window();
                        all_hidden = false;
                    }
                }
                if let Some(w) = self.panel_4b0.borrow().clone() {
                    if panel == PANEL_4B0 {
                        w.show_window();
                    } else {
                        w.hide_window();
                        all_hidden = false;
                    }
                }
                if let Some(b) = self.building_select_panel.borrow().clone() {
                    if panel == PANEL_BUILDING_SELECT {
                        b.show_window();
                    } else if b.is_visible() {
                        b.hide_window();
                        all_hidden = false;
                    }
                }
            }
            if panel == 0 {
                if !all_hidden {
                    return;
                }
                self.put_mayor_sub_panel_lock(1);
            } else {
                self.put_mayor_sub_panel(panel);
                self.put_mayor_sub_panel_lock(0);
            }
        }

        /// Closes the open secondary menu (stopping if it was this one), then builds the menu window for `instance` under the view with id `id`. The view becomes the notification target of the window's generator, with flags 4 and 1 cleared. The menu is aligned to a fixed reference window using `align`, brought to front and shown.
        pub fn invoke_secondary_menu(&self, instance: u32, id: u32, _anchor: Option<&WinRef>, align: u32) {
            self.remove_all_view_input_controls(false);
            let open = self.secondary_menu_id();
            if open != 0 {
                self.close_secondary_menu();
                if open == id {
                    return;
                }
            }
            let Some(w) = self.create_menu_window(instance, id) else { return };
            self.align_and_show(&w, align);
            *self.secondary_menu.borrow_mut() = Some(w);
            self.put_secondary_menu_id(id);
        }

        /// Shared by the secondary and tertiary menu paths: creates the menu window from script and sets up its window generator.
        fn create_menu_window(&self, instance: u32, id: u32) -> Option<WinRef> {
            let me: WinRef = self.me.upgrade()?;
            let key = av_iface::iface::ResourceKey { type_id: 0, group_id: UI_GROUP, instance_id: instance };
            let w = crate::app_statics::create_window_from_script_key(&key, &me, id)?;
            self.setup_menu_window(&w);
            Some(w)
        }

        /// Sets up the menu window's generator when it has one: the view's message filter is added so button notifications reach the view's message handler, and generator flags 4 and 1 are cleared. The generator reference is then released.
        fn setup_menu_window(&self, w: &WinRef) {
            if let Some(g) = av_win::controls::r#gen::as_win_gen(&**w) {
                add_view_message_filter(self, w);
                g.set_win_gen_flag(4, false);
                g.set_win_gen_flag(1, false);
            }
        }

        fn align_and_show(&self, w: &WinRef, align: u32) {
            ::av_advisors::n_ui::align_window_to_window(w.get_id(), ALIGN_TO_ID, align, None);
            w.pull_to_front();
            w.show_window();
        }

        /// Opens the catalog's callout box, then the tertiary menu frame around the catalog. The callout is attached to the catalog before the open-menu check.
        pub fn invoke_secondary_menu_catalog(
            &self,
            id: u32,
            anchor: Option<&WinRef>,
            anchor_child: u32,
            catalog: &Rc<dyn av_iface::WinCatalogViewInterface>,
            image: u32,
            state: Option<Rc<CatalogState>>,
        ) {
            let me: WinRef = self.me.upgrade().expect("this");
            catalog.set_item_size(44, 44, 5);
            catalog.as_igz_win().expect("AsIGZWin").set_notification_target(Some(&me));
            let n = catalog.get_item_count().cast_unsigned();
            let n = if n != 0 { n } else { 1 };
            let size = catalog.calc_preferred_size(n.min(6));
            self.catalog_callout(&**catalog);
            self.remove_all_view_input_controls(false);
            let open = self.secondary_menu_id();
            if open != 0 {
                self.close_secondary_menu();
                if open == id {
                    return;
                }
            }
            let anchor = anchor.expect("cIGZWin* (not checked)");
            let child = anchor.get_child_window_from_id(anchor_child).expect("GetChildWindowFromID (not checked)");
            let anchor_left = anchor.get_l();
            let child_left = child.get_l();
            let child_width = child.get_w();
            let anchor_top = anchor.get_t();
            let child_top = child.get_t();
            let child_height = child.get_h();
            let panel_top = self.main_panel.borrow().clone().expect("+0x280 (not checked)").get_t();
            let key = PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x46a0_06b0, instance_id: image };
            let buf = ::av_lib::sl_buffer::SLBuffer::from_key(&key, 1, false);
            let frame = ::av_ui::win_catalog_view::WinTertiaryMenuFrame::new();
            use av_iface::WinTertiaryMenuFrameInterface;
            let fw: WinRef = frame.as_igz_win().expect("AsIGZWin");
            WinInterface::child_add(self, &fw);
            frame.set_background_image(buf.buffer.as_ref(), 53, 25, 94, 62, 6, 40, 34);
            let x = (child_width / 2).wrapping_add(anchor_left.wrapping_add(child_left)).wrapping_sub(1);
            let y = anchor_top.wrapping_add(child_top).wrapping_add(child_height / 2);
            frame.position_frame(size.x, size.y, x, y, 10, panel_top.wrapping_sub(10));
            fw.pull_to_front();
            fw.show_window();
            let mut r = IntRect::default();
            frame.get_content_rect(&mut r);
            let cw = catalog.as_igz_win().expect("AsIGZWin");
            cw.set_area_rect(&r);
            fw.child_add(&cw);
            fw.set_notification_target(Some(&cw));
            let shown = state.clone();
            *self.catalog_state.borrow_mut() = state;
            if let Some(st) = &shown {
                catalog.set_scroll_position(st.scroll_position.get());
                catalog.set_selected_item_by_id(st.selected_item.get().cast_unsigned());
            }
            catalog_tutorial(catalog);
            *self.secondary_menu.borrow_mut() = Some(fw);
            self.put_secondary_menu_id(id);
        }

        /// Configures the catalog's callout box: the text and title fonts are set, it is hidden, its background is (8, 5), and the cursor callout's constraint rect is applied (not checked). It is then attached to the catalog.
        fn catalog_callout(&self, catalog: &dyn av_iface::WinCatalogViewInterface) -> Rc<dyn WinCalloutBoxInterface> {
            let cb: Rc<dyn WinCalloutBoxInterface> = ::av_advisors::win_callout_box::WinCalloutBox::new();
            cb.set_text_font_style((-1_470_162_301i32).cast_unsigned());
            cb.set_title_font_style((-372_740_963i32).cast_unsigned());
            cb.as_igz_win().expect("AsIGZWin").hide_window();
            let cursor = self.cursor_callout.borrow().clone().expect("+0x5d0 (not checked)");
            cb.set_background_image(cursor.get_background_image().as_ref(), 8, 5);
            cb.set_constraint_rect(&cursor.get_constraint_rect());
            catalog.set_callout_box(Some(&cb));
            cb
        }

        /// Removes all view input controls and closes the open tertiary menu (stopping if it was this id). Then builds the menu as the secondary path does, into the tertiary slots.
        pub fn invoke_tertiary_menu(&self, instance: u32, id: u32, _anchor: Option<&WinRef>, align: u32) {
            self.remove_all_view_input_controls(false);
            let open = self.tertiary_menu_id();
            if open != 0 {
                self.close_tertiary_menu();
                if open == id {
                    return;
                }
            }
            let Some(w) = self.create_menu_window(instance, id) else { return };
            self.align_and_show(&w, align);
            *self.tertiary_menu.borrow_mut() = Some(w);
            self.put_tertiary_menu_id(id);
        }

        /// Shows the establish-city dialog from script under the view, returning false if there is none. The city gets the difficulty from the preferences. The dialog is brought to front and placed at x = (view width - dialog width) / 2, y = (view height - dialog height) / 3. It gets its own win proc.
        /// City name edit: flag 2048, a filter over the dialog, at most 128 characters, all selected and focused.
        /// Mayor name edit: pre-filled from the preferences when a name is set, with the same flag, filter and limit, then a text-changed notification is sent to the dialog.
        /// The saved window location is restored before the modal run and saved afterwards.
        /// On OK: the difficulty and both names (each cut to 511 bytes) are stored in the preferences and the city. The city name is marked changed, the mayor name is set, preferences are saved and the city is marked established.
        /// Always: the win proc is shut down, the dialog is destroyed, and focus returns to the view. Returns true when the dialog was accepted.
        /// No borrow of the view is held while the modal loop runs. The window in the text-changed notification is the edit's handle.
        pub fn do_establish_city_dialog(&self) -> bool {
            let app = ctx().sc4();
            let prefs = app.get_preferences();
            let me = self.as_win().expect("view alive");
            let key = PersistResourceKey {
                type_id: 0,
                group_id: ESTABLISH_DIALOG_GROUP,
                instance_id: ESTABLISH_DIALOG_INSTANCE,
            };
            let Some(dlg) = crate::app_statics::create_window_from_script_key(&key, &me, ESTABLISH_DIALOG_ID) else {
                return false;
            };
            establish_city_dialog(&app, &prefs, &me, &dlg)
        }
    }

    /// Body of the establish-city dialog: `me` is the view's window and `dlg` is the dialog's window. See [`View3DWin::do_establish_city_dialog`].
    pub(crate) fn establish_city_dialog(
        app: &Rc<dyn av_iface::ApplicationInterface>,
        prefs: &Rc<av_iface::app::Preferences>,
        me: &WinRef,
        dlg: &WinRef,
    ) -> bool {
        {
            use ::av_ui::establish_city_win_proc as ec;
            use av_win::controls::text_edit::WinTextEditInterface;
            let (app, prefs, me, dlg) = (app.clone(), prefs, me.clone(), dlg.clone());
            let city = || ctx().city();
            let difficulty = pref_i32(&**prefs, PREF_DIFFICULTY);
            city().set_difficulty_level(av_iface::City_DifficultyLevel(difficulty.cast_unsigned()));
            dlg.pull_to_front();
            dlg.win_move_to((me.get_w() - dlg.get_w()) / 2, (me.get_h() - dlg.get_h()) / 3);
            let wgen = av_win::controls::r#gen::as_win_gen_rc(&dlg);
            let proc = wgen.clone().map(|g| {
                let p = ec::EstablishCityWinProc::new(Some(g.clone()));
                p.add_ref();
                g.set_win_proc(Some(p.clone() as Rc<dyn av_win::win::WinProcInterface>));
                p
            });
            let wm = me.get_window_manager().expect("cGZWin+0x20 window manager (not checked)");
            if let Some(e) = dlg.get_child_as_recursive(ec::ID_CITY_NAME, ec::IID_IGZWINTEXTEDIT) {
                let te = av_win::controls::text_edit::as_text_edit(&*e).expect("cIGZWinTextEdit (the QI gave it)");
                te.set_edit_flag(2048);
                let filter = Rc::new(::av_ui::ctabfilter::CtabFilter::new(Some(dlg.clone())));
                filter.add_ref();
                e.add_message_filter(filter.clone());
                te.set_maximum_text_to_allow(128);
                let n = te.get_text_length();
                te.set_selection(0, n);
                // Sets focus to the given window, but only if it is valid.
                if wm.is_window_valid(Some(&e)) {
                    wm.set_focus(Some(&e));
                }
                filter.release();
            }
            if let Some(e) = dlg.get_child_as_recursive(ec::ID_MAYOR_NAME, ec::IID_IGZWINTEXTEDIT) {
                let te = av_win::controls::text_edit::as_text_edit(&*e).expect("cIGZWinTextEdit (the QI gave it)");
                let mayor = pref_cstr(&**prefs, PREF_MAYOR_NAME);
                if !mayor.is_empty() {
                    te.set_text_string(&String::from_utf8_lossy(&mayor), false);
                }
                te.set_edit_flag(2048);
                let filter = Rc::new(::av_ui::ctabfilter::CtabFilter::new(Some(dlg.clone())));
                filter.add_ref();
                e.add_message_filter(filter.clone());
                te.set_maximum_text_to_allow(128);
                let mut m =
                    av_win::Message { msg_type: ec::MSG_TEXT_CHANGED, p1: e.win().handle(), ..Default::default() };
                let gw = wgen
                    .as_ref()
                    .expect("cIGZWinGen (+0x18 on the null InterfaceLookup result)")
                    .as_igz_win()
                    .expect("AsIGZWin");
                gw.do_message(&mut m);
                filter.release();
            }
            let saver = ctx().win_location_saver();
            saver.restore_window_location(Some(&dlg), true);
            let r = wm.do_modal_win(&dlg);
            saver.save_window_location(Some(&dlg));
            let accepted = r == 0;
            if accepted {
                let p = proc.as_ref().expect("cSC4EstablishCityWinProc (null in the original: +0x2c of 0)");
                let d = p.difficulty.get();
                city().set_difficulty_level(av_iface::City_DifficultyLevel(d.cast_unsigned()));
                prefs.bytes_mut()[PREF_DIFFICULTY..PREF_DIFFICULTY + 4].copy_from_slice(&d.to_le_bytes());
                for (id, off, set) in
                    [(ec::ID_CITY_NAME, PREF_CITY_NAME, 0u8), (ec::ID_MAYOR_NAME, PREF_MAYOR_NAME, 1u8)]
                {
                    let Some(e) = dlg.get_child_as_recursive(id, ec::IID_IGZWINTEXTEDIT) else { continue };
                    let te = av_win::controls::text_edit::as_text_edit(&*e).expect("cIGZWinTextEdit (the QI gave it)");
                    let mut name = EngineString::from_str(&te.get_text_string());
                    ::av_lib::utility::limit_string_length(
                        &mut name,
                        511,
                        &av_win::controls::value_support::get_char_length,
                    );
                    pref_strcpy(&**prefs, off, name.as_str().as_bytes());
                    if set == 0 {
                        city().set_city_name(&name);
                        city().set_city_name_changed(true);
                    } else {
                        city().set_mayor_name(&name);
                    }
                }
                app.save_preferences();
                city().set_established(true);
            }
            proc.as_ref().expect("cSC4EstablishCityWinProc (null in the original: Shutdown on 0)").shutdown();
            wm.destroy_window(&dlg);
            // Sets focus to this window.
            wm.set_focus(Some(&me));
            if let Some(p) = &proc {
                p.release();
            }
            accepted
        }
    }

    impl View3DWin {
        /// Sets a render property by name, trying a bool, then an int, then a float. An empty bool value toggles it. Returns false when there are no render properties or the name is unknown. Otherwise posts a change message when the message sender exists, and returns true.
        pub fn set_render_properties(&self, name: &EngineString, value: &EngineString) -> bool {
            let Some(rp) = ctx().try_render_properties() else { return false };
            let parse = |s: &EngineString| EngineString::from_str(s.as_str());
            let b = rp.bool_property_id_from_name(name.as_str());
            if b < 0 {
                let i = rp.int_property_id_from_name(name.as_str());
                if i < 0 {
                    let f = rp.float_property_id_from_name(name.as_str());
                    if f < 0 {
                        return false;
                    }
                    let v =
                        ::av_res::res_command_parser::parse_float(&parse(value)).expect("nSCRes::ParseFloat throws");
                    rp.set_float_value(f.cast_unsigned(), v);
                } else {
                    let v = ::av_res::res_command_parser::parse_int(&parse(value)).expect("nSCRes::ParseInt throws");
                    rp.set_int_value(i.cast_unsigned(), v);
                }
            } else if value.as_str().is_empty() {
                let cur = rp.bool_value(b.cast_unsigned());
                rp.set_bool_value(b.cast_unsigned(), !cur);
            } else {
                let v = ::av_res::res_command_parser::parse_bool(&parse(value)).expect("nSCRes::ParseBool throws");
                rp.set_bool_value(b.cast_unsigned(), v);
            }
            let Some(ms2) = sl_ms2() else { return true };
            ms2.post(&msg::EffectsParsed {}, false);
            true
        }

        /// The map view as the window that `ShowMayorSubPanel` shows and hides.
        fn f498_win(&self) -> Option<WinRef> {
            self.map_view.borrow().clone()
        }

        // ---- R8-O0-08c ------------------------------------------------------------------

        /// Returns the model maker.
        pub fn get_model_maker(&self) -> Option<Rc<ModelMaker>> {
            self.model_maker.borrow().clone()
        }

        /// Returns the coverage radius helper.
        pub fn get_coverage_helper(&self) -> &CoverageRadiusEffectHelper {
            &self.coverage_helper
        }

        /// Adds the city situation manager's automata to the item list. Nothing is added without a situation manager (the city is not checked).
        /// Each exemplar entry with the relevant property gets a name (the exemplar string, falling back to string properties) and a description. Named entries become items with an icon: the situation-available icon when the group is available, otherwise a fallback icon, drawn into a buffer with magenta (255, 0, 255) transparency.
        /// The multimap key is the sort property, or 0 when missing. The description stays empty when the group has source buildings. The item is enabled only when that count is non-zero. The item records the exemplar's instance and a fixed type code.
        /// The multimap is a Vec in insertion order. The caller sorts it stably by key, matching the multimap's upper-bound insert order.
        pub fn add_automata_to_item_list(
            &self,
            mgr: &dyn av_iface::AutomataManagerInterface,
            items: &mut Vec<(i32, Rc<dyn av_iface::CatalogItemInterface>)>,
        ) {
            use ::av_lib::property::PropertyHelp;
            let csm = ctx().city().get_city_situation_manager();
            let Some(csm) = csm else { return };
            // begin/end are read once, as the original's iterator pair
            let data: Vec<_> = mgr.get_exemplar_data().clone();
            for d in &data {
                let ex = ::av_automata::automata::exemplar_object(d.automaton_param_48)
                    .expect("tExemplarData +0x48 (not checked)");
                let holder = ex.as_isc_property_holder().expect("AsISCPropertyHolder (not checked)");
                let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                ex.get_key(&mut key);
                if !holder.has_property(0x8bbd_735e) {
                    continue;
                }
                let mut name = EngineString::default();
                if !::av_lib::sl_string::load_exemplar_string_from_holder(&mut name, Some(&holder), 0x8a41_6a99, None)
                    && !PropertyHelp::get_property_value_string(&*holder, 0x899a_fbad, &mut name)
                {
                    PropertyHelp::get_property_value_string(&*holder, 0x20, &mut name);
                }
                let mut desc = EngineString::default();
                if !::av_lib::sl_string::load_exemplar_string_from_holder(&mut desc, Some(&holder), 0xca41_6ab5, None)
                    && !PropertyHelp::get_property_value_string(&*holder, 0x8a26_02a9, &mut desc)
                {
                    PropertyHelp::get_property_value_string(&*holder, 0x20, &mut desc);
                }
                if name.as_str().is_empty() {
                    continue;
                }
                let mut icon = 0x1441_61ecu32;
                if csm.is_situation_available_by_guid(d.default_group) {
                    PropertyHelp::get_property_value_uint32(&*holder, 0xabe1_af70, &mut icon);
                } else {
                    PropertyHelp::get_property_value_uint32(&*holder, 0x8a26_02b8, &mut icon);
                }
                let icon_key = PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x6a38_6d26, instance_id: icon };
                let count = mgr.get_source_building_count_for_automata_group(d.default_group);
                let item = ::av_advisors::catalog_item::CatalogItem::new();
                let buf = ::av_lib::sl_buffer::SLBuffer::from_key(&icon_key, 1, false);
                if let Some(b) = &buf.buffer {
                    b.set_transparency(WinInterface::make_fill_color(self, 255, 0, 255));
                    let same = item.icon.borrow().as_ref().is_some_and(|o| Rc::ptr_eq(o, b));
                    if !same {
                        *item.icon.borrow_mut() = Some(b.clone());
                    }
                }
                let mut cost = 0u32;
                PropertyHelp::get_property_value_uint32(&*holder, 0x8a26_02b9, &mut cost);
                *item.name.borrow_mut() = EngineString::from_str(name.as_str());
                if count == 0 {
                    *item.description.borrow_mut() = EngineString::from_str(desc.as_str());
                } else {
                    *item.description.borrow_mut() = EngineString::default();
                }
                item.item_id.set(key.instance_id.cast_signed());
                item.item_type.set(0x0bb2_e43e);
                av_iface::CatalogItemInterface::set_enabled(&*item, count != 0);
                let item: Rc<dyn av_iface::CatalogItemInterface> = item;
                items.push((cost.cast_signed(), item));
                drop(buf);
            }
        }

        /// Updates the cursor text callout. With no cursor text, the callout is hidden and the view and its parents are invalidated. Otherwise the front entry's title, text and icon are used (the icon only when its flag is set). If the callout is not already visible, it is placed at the cursor position relative to the view and shown.
        pub fn cursor_text_changed(&self) {
            let cb = self.cursor_callout.borrow().clone().expect("+0x5d0 (not checked)");
            let front = self.cursor_texts.borrow().first().cloned();
            let Some(e) = front else {
                let w = cb.as_igz_win().expect("AsIGZWin");
                w.hide_window();
                w.invalidate_self_and_parents();
                return;
            };
            cb.set_title(&EngineString::from_str(&e.title));
            cb.set_text(&EngineString::from_str(&e.text));
            let icon = if e.icon == 1 { self.o2a.cursor_icon.borrow().clone() } else { None };
            cb.set_icon(icon.as_ref());
            let w = cb.as_igz_win().expect("AsIGZWin");
            if w.is_visible() {
                return;
            }
            let me: WinRef = self.me.upgrade().expect("this");
            let (x, y) =
                self.base.wm().expect("this+0x20 window manager (not checked)").get_cursor_relative_position(&me);
            cb.set_point_of_interest(&IntPoint { x, y });
            w.show_window();
        }

        /// Draws the cost indicator when it is up. The value is formatted as money and measured in the system font, or the fallback font; nothing is drawn if neither exists. The buffer is then cleared and the text is drawn 9 times with the outline offsets, right-aligned at x 124.
        /// The outline is black. The centre colour depends on state: yellow (255, 255, 40) for 0, red (255, 40, 40) for 1, and white for 2.
        pub fn render_cost_indicator(&self) {
            if self.cost_indicator_kind() == 0 {
                return;
            }
            let Some(buf) = self.cost_buffer.borrow().clone() else { return };
            if self.cost_bmp.borrow().is_none() {
                return;
            }
            let wcm = av_win::services::wcm().expect("RZ::WCM() (not checked)");
            let mut font = wcm.system_font(0xe2b1_4587u32.cast_signed());
            let mut r = framework::math::Rect { left: 0, top: 0, right: 0, bottom: 0 };
            let mut s = EngineString::default();
            let lu = language_utility_money();
            let svc = ::av_lib::utility::UtilityServices { language_utility: Some(&*lu), ..Default::default() };
            ::av_lib::utility::format_money_string(i64::from(self.cost_indicator_value()), &mut s, &svc);
            if font.is_none() {
                font = av_win::services::wcm().expect("RZ::WCM() (not checked)").system_font(0x6896_3c4c);
            }
            let Some(font) = font else { return };
            let text = s.as_str().as_bytes();
            font.calculate_text_area(text, &mut r, false, true);
            let (l0, r0) = (r.left, r.right);
            if buf.lock(0x8001) {
                buf.fill_all(0, None);
                buf.unlock(0x8001);
            }
            if !font.lock_surface_for_font_use(&buf) {
                return;
            }
            let gs = || av_win::services::gs().expect("RZ::GS() (not checked)");
            // l64[0] is not written for other states (stack garbage); the states are 0..2.
            let mut colors = [0u32; 2];
            match self.cost_indicator_on() {
                0 => colors[0] = gs().convert_rgb_value_to_native(255, 255, 40),
                2 => colors[0] = gs().convert_rgb_value_to_native(255, 255, 255),
                1 => colors[0] = gs().convert_rgb_value_to_native(255, 40, 40),
                _ => {}
            }
            colors[1] = gs().convert_rgb_value_to_native(0, 0, 0);
            let base = 124i32.wrapping_sub(r0).wrapping_add(l0);
            for &(dx, dy, idx) in &OUTLINE_EFFECT {
                let nl = dx.wrapping_add(base);
                let dl = nl.wrapping_sub(r.left);
                let dt = dy.wrapping_sub(r.top);
                r.left = nl;
                r.right = r.right.wrapping_add(dl);
                r.top = dy;
                r.bottom = r.bottom.wrapping_add(dt);
                font.draw_text_paragraph(&buf, &r, text, 2, colors[idx as usize], 0x0800_0000, None, None);
            }
            font.unlock_surface_for_font_use(&buf);
        }

        /// Sets the cost indicator's alpha by giving its buffer a white shade with the given alpha. Does nothing without that buffer's base interface.
        pub fn set_cost_indicator_alpha(&self, alpha: u8) {
            let buf = self.cost_buffer.borrow().clone().expect("+0x5c0 (not checked)");
            buf.set_shade_color(255, 255, 255, alpha);
        }

        /// Closes the secondary menu if one is open: closes the tertiary menu, hides and releases the secondary menu, removes it from the view and clears its ids.
        pub fn close_secondary_menu(&self) {
            let Some(w) = self.secondary_menu.borrow().clone() else { return };
            self.close_tertiary_menu();
            w.hide_window();
            WinInterface::child_remove(self, &w);
            *self.secondary_menu.borrow_mut() = None;
            self.put_secondary_menu_id(0);
        }

        /// Adds the buildings that can be built to the item list. Every building type is checked; types whose profile flags (`flags & 7`) are not all zero are skipped. A building needs a key and an exemplar. Its uint32 array property (with count > 0) must contain an id from `include` and none from `exclude`. Its lot configuration must be known to the lot configuration manager.
        /// Name and description come from the exemplar string or string properties, with property token replacement around them. Both must be non-empty. The item gets its cost, reward flag, icon (with a fallback) and an icon buffer with magenta transparency.
        /// An excluded civic building gets a blank line, then fixed text, appended to its description, and is disabled.
        /// Otherwise a reward building (flag set) checks its conditional building status: none means not available; bit 1 clear appends a blank line and its text and disables it; it is shown when bit 0 is clear. The all-rewards cheat shows and enables it.
        /// A ferry building is disabled when more than 15 terminals of its type exist.
        /// Each shown item becomes a new catalog item with its icon, name, description, cost, a fixed type code, the lot configuration as id, and its enabled flag. The multimap key is the cost plus the order property in the high 16 bits, so equal keys go after existing ones. `_a2` is unused.
        /// Note: the flags are read from the extended profile in av_sim, because the interface struct ends before them. The profile is still fetched first.
        pub fn add_buildings_to_item_list(
            &self,
            _a2: u32,
            include: &std::collections::BTreeSet<u32>,
            exclude: &std::collections::BTreeSet<u32>,
            items: &mut Vec<(i32, Rc<::av_advisors::catalog_item::CatalogItem>)>,
        ) {
            use ::av_lib::property::PropertyHelp;
            use av_iface::{PropertyHolderInterface, StringDetokenizerInterface};
            let civic = ctx().try_civic_building_sim();
            let bds = ctx().building_development_sim();
            let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (not checked)");
            let detok: Rc<dyn StringDetokenizerInterface> =
                ::av_lib::string_detokenizer::StringDetokenizerDefault::new().into_rc();
            let mut buttons: Option<Vec<super::submenus::SubmenuButton>> = None;
            let mut count = 0u32;
            bds.get_all_building_types(None, &mut count);
            let mut types: Vec<u32> = Vec::with_capacity(count as usize);
            bds.get_all_building_types_vec(&mut types);
            for t in types {
                let _ = bds.get_building_profile(t);
                let flags =
                    ::av_sim::building_development_simulator::BuildingDevelopmentSimulator::building_profile_ext(t)
                        .map_or(0, |e| e.category_flags);
                if flags & 7 != 0 {
                    continue;
                }
                let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                if !bds.get_building_key_from_type(t, &mut key) {
                    continue;
                }
                let Some(res) = rm.get_resource(&key, 0xa521_60f5) else { continue };
                let ex = res.role::<dyn ResExemplarInterface>().expect("GetResource(0xa52160f5): cISCResExemplar");
                let holder = ex.as_isc_property_holder().expect("AsISCPropertyHolder (not checked)");
                let Some(prop) = holder.get_property(PROP_BUILDING_MENU_IDS) else { continue };
                // The property hands out its variant through the interface lookup.
                let var = prop.get_property_value();
                let mut show = false;
                let mut menu_ids: Vec<u32> = Vec::new();
                if var.get_type() == 0x8006 {
                    let n = var.get_count().cast_signed();
                    if n > 0 {
                        let ids = var.uint32_values();
                        show = ids.iter().any(|i| include.contains(i)) && !ids.iter().any(|i| exclude.contains(i));
                        menu_ids = ids;
                    }
                }
                drop(var);
                if !show {
                    continue;
                }
                let h: &dyn PropertyHolderInterface = &*holder;
                // A building that belongs to a submenu button of the menu is listed in that submenu instead.
                let mut groups: Vec<u32> = Vec::new();
                if let Some(p) = holder.get_property(super::submenus::PROP_BUILDING_SUBMENUS) {
                    groups = p.get_property_value().uint32_values();
                }
                if !groups.is_empty() {
                    let buttons = buttons.get_or_insert_with(|| submenu_buttons(&rm));
                    if !listed_in_menu(include, &menu_ids, &groups, buttons) {
                        continue;
                    }
                }
                let mut name = EngineString::new();
                let mut desc = EngineString::new();
                let mut lot = 0u32;
                PropertyHelp::get_property_value_uint32(h, PROP_LOT_CONFIG, &mut lot);
                if lot == 0 {
                    continue;
                }
                let lcm = av_iface::prelude::ctx().lot_configuration_manager();
                if lcm.get_lot_configuration(lot).is_none() {
                    continue;
                }
                let ctx = &raw const holder as *mut std::ffi::c_void;
                let tok = ::av_advisors::n_ui::property_token_replacement_function;
                detok.add_unknown_token_replacement_method(tok, ctx, true);
                if !::av_lib::sl_string::load_exemplar_string_from_holder(
                    &mut name,
                    Some(&holder),
                    0x8a41_6a99,
                    Some(&detok),
                ) && !PropertyHelp::get_property_value_string(h, 0x899a_fbad, &mut name)
                {
                    PropertyHelp::get_property_value_string(h, 0x20, &mut name);
                }
                if !::av_lib::sl_string::load_exemplar_string_from_holder(
                    &mut desc,
                    Some(&holder),
                    0xca41_6ab5,
                    Some(&detok),
                ) && !PropertyHelp::get_property_value_string(h, 0x8a26_02a9, &mut desc)
                {
                    PropertyHelp::get_property_value_string(h, 0x20, &mut desc);
                }
                detok.add_unknown_token_replacement_method(tok, ctx, false);
                if name.as_str().is_empty() || desc.as_str().is_empty() {
                    continue;
                }
                let mut ex_key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                ex.get_key(&mut ex_key);
                let mut cost = 0u32;
                let mut reward = false;
                let mut icon = 0x1441_61ecu32;
                PropertyHelp::get_property_value_uint32(h, 0x49ca_c341, &mut cost);
                PropertyHelp::get_property_value_bool(h, 0xea32_09f8, &mut reward);
                PropertyHelp::get_property_value_uint32(h, 0x8a26_02b8, &mut icon);
                let mut icon_key =
                    PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x6a38_6d26, instance_id: icon };
                // An icon missing from the resources is replaced by the fallback icon, when there is one (the
                // `missing_menu_icon` rule). Without one the item has no icon, and the catalog view moves down a
                // row only for items with an icon, so every following icon would sit one row above its own item.
                if let Some(fallback) = super::missing_menu_icon() {
                    if !rm.test_for_key(&icon_key) {
                        icon_key.instance_id = fallback;
                    }
                }
                let mut civic_id = 0u32;
                let civic_sim = || civic.clone().expect("SL::spCivicBuildingSim (not checked)");
                let excluded = PropertyHelp::get_property_value_uint32(h, 0xea2e_078b, &mut civic_id)
                    && civic_sim().is_building_excluded(civic_id);
                let (add, enabled) = if excluded {
                    desc.append("\n\n");
                    let s = ::av_lib::sl_string::SLString::from_ids(0x6a23_1eaa, 0x0a76_5619, true);
                    desc.append(s.string.as_str());
                    (true, false)
                } else {
                    // Ferry check: enabled unless there are more than 15 terminals of the building's ferry type.
                    let ferry_ok = |h: &dyn PropertyHolderInterface| -> bool {
                        if !h.has_property(PROP_FERRY_TYPE) {
                            return true;
                        }
                        let mut ft = 0u8;
                        PropertyHelp::get_property_value_uint8(h, PROP_FERRY_TYPE, &mut ft);
                        let ts = av_iface::prelude::ctx().traffic_sim();
                        ts.get_ferry_terminal_count(av_iface::TrafficSimulator_FerryType(u32::from(ft))) <= 15
                    };
                    if reward {
                        let status = civic_sim().get_conditional_building_status(ex_key.instance_id);
                        let (mut avail, shown) = match &status {
                            None => (false, true),
                            Some(st) => {
                                let mut a = true;
                                if st.category & 2 == 0 {
                                    desc.append("\n\n");
                                    desc.append(st.name.as_str());
                                    a = false;
                                }
                                (a, st.category & 1 == 0)
                            }
                        };
                        let cheat = self.o2a.all_rewards_cheat.get();
                        if cheat {
                            avail = true;
                        }
                        (shown || cheat, avail && ferry_ok(h))
                    } else {
                        (true, ferry_ok(h))
                    }
                };
                if !add {
                    continue;
                }
                let item = ::av_advisors::catalog_item::CatalogItem::new();
                let buffer = ::av_lib::sl_buffer::SLBuffer::from_key(&icon_key, 1, false);
                if let Some(b) = buffer.buffer.clone() {
                    b.set_transparency(WinInterface::make_fill_color(self, 255, 0, 255));
                    let same = item.icon.borrow().as_ref().is_some_and(|o| Rc::ptr_eq(o, &b));
                    if !same {
                        let old = item.icon.replace(Some(b));
                        drop(old);
                    }
                }
                let mut order = 0u32;
                PropertyHelp::get_property_value_uint32(h, 0x8a26_02b9, &mut order);
                item.name.borrow_mut().copy_from(&name);
                item.description.borrow_mut().copy_from(&desc);
                item.cost.set(cost.cast_signed());
                item.item_id.set(lot.cast_signed());
                item.item_type.set(CAT_LOT.cast_signed());
                av_iface::CatalogItemInterface::set_enabled(&*item, enabled);
                let k = (cost.cast_signed()).wrapping_add((order << 16).cast_signed());
                let at = items.partition_point(|(o, _)| *o <= k);
                items.insert(at, (k, item));
                drop(buffer);
            }
        }

        /// Closes the tertiary menu. If a catalog state exists, the catalog's scroll position and selected item are saved into it. The menu is then hidden and released, removed from the view, and its id cleared.
        pub fn close_tertiary_menu(&self) {
            let Some(w) = self.tertiary_menu.borrow().clone() else { return };
            if let Some(state) = self.catalog_state.borrow().clone()
                && let Some((scroll, selected)) = catalog_view_state(&w)
            {
                state.scroll_position.set(scroll);
                state.selected_item.set(selected);
            }
            w.hide_window();
            WinInterface::child_remove(self, &w);
            *self.tertiary_menu.borrow_mut() = None;
            self.put_tertiary_menu_id(0);
        }

        /// Changes the terrain type. Does nothing without terrain. Runs the terrain-change dialog on a copy of the current terrain type (its result is ignored), then sets the terrain type to that copy, whether or not it changed.
        pub fn change_terrain_type(&self) {
            let Some(terrain) = ctx().try_terrain() else { return };
            let mut t = terrain.terrain_type();
            let ui = ::av_terrain::change_terrain_ui::ChangeTerrainUI::new();
            ui.add_ref();
            ui.do_dialog(&mut t);
            ui.release();
            terrain.set_terrain_type(t);
        }

        /// Returns the state of the global effect trigger `id`, read from the trigger map.
        pub fn get_global_effect_trigger_state(&self, id: u32) -> bool {
            self.global_effect_triggers.borrow().get(&id).is_some()
        }

        /// Asserts a global effect trigger. An existing trigger's count goes up. A new trigger is stored with count 1, and a notification with the id and value 1 is sent to the message sender.
        pub fn assert_global_effect_trigger(&self, id: u32) {
            {
                let mut m = self.global_effect_triggers.borrow_mut();
                if let Some(n) = m.get_mut(&id) {
                    *n = n.wrapping_add(1);
                    return;
                }
                m.insert(id, 1);
            }
            send_global_effect_message(id, 1);
        }

        /// Retracts a global effect trigger. A count of 2 or more is decremented. Otherwise the trigger is removed and a notification with value 0 is sent.
        pub fn retract_global_effect_trigger(&self, id: u32) {
            {
                let mut m = self.global_effect_triggers.borrow_mut();
                let Some(n) = m.get_mut(&id) else { return };
                if *n >= 2 {
                    *n -= 1;
                    return;
                }
                m.remove(&id);
            }
            send_global_effect_message(id, 0);
        }

        /// Hides the mission status panel: removes it from the view, releases it and clears the reference.
        pub fn hide_mission_status_panel(&self) {
            let Some(p) = self.mission_panel.borrow().clone() else { return };
            WinInterface::child_delete(self, &p);
            *self.mission_panel.borrow_mut() = None;
        }

        /// Updates the mission status panel text to the time left of the active situation, formatted as `%02.2d:%02.2d`. The text is white, but red on odd seconds during the last 20 seconds, and red throughout the last minute when more than 20 seconds remain.
        pub fn update_mission_status_panel(&self) {
            let Some(panel) = self.mission_panel.borrow().clone() else { return };
            let city = ctx().city();
            let csm = city.get_city_situation_manager().expect("GetCitySituationManager (not checked)");
            let (text, color) = if csm.get_active_situation().is_none() {
                (String::new(), MISSION_COLOR_WHITE)
            } else {
                let remaining = csm.get_current_time_remaining_seconds();
                let limit = csm.get_current_time_limit_seconds();
                mission_status_text(remaining, limit)
            };
            let Some(child) = panel.get_child_as_recursive(ID_MISSION_STATUS_TEXT, IID_IGZ_WIN_TEXT) else { return };
            child.set_caption(&text);
            text_set_color_idx(&child, 0, color);
        }

        pub fn set_cost_indicator(&self, v: u32) {
            self.set_cost_indicator2(v, v);
        }

        /// Returns the last selected building, valid only while its flag is set.
        pub fn get_last_selected_building(&self) -> u32 {
            if self.last_selected_building_set() { self.last_selected_building() } else { 0 }
        }

        /// Returns the last selected lot, valid only while its flag is set.
        pub fn get_last_selected_lot(&self) -> u32 {
            if self.last_selected_lot_set() { self.last_selected_lot() } else { 0 }
        }

        pub fn set_last_selected_building(&self, id: u32) {
            self.put_last_selected_building(id);
            self.put_last_selected_building_set(true);
        }

        pub fn set_last_selected_lot(&self, id: u32) {
            self.put_last_selected_lot(id);
            self.put_last_selected_lot_set(true);
        }

        // ---- R9-O1-01a ---------------------------------------------------------------------

        /// Creates the view with its default member values, registers the 132 notification message types, then notifies the shell that the 3D view was created.
        pub fn new() -> Rc<Self> {
            let w = Self::new_members();
            ::av_lib::sl_accessor::on_view3d_create(Some(w.clone() as Rc<dyn av_iface::View3DWinInterface>));
            w
        }

        /// Sets the view's member fields to their default values, before registration with the shell in `new`.
        pub fn new_members() -> Rc<Self> {
            let w = Self::blank();
            w.put_init_result(false);
            w.put_all_rewards_flag_1c8(false);
            w.put_flag_1c9(true);
            w.put_hidden_pause_limit_ms(2000);
            *w.hidden_pause_timer.borrow_mut() = Timer::new(4);
            *w.frame_timer.borrow_mut() = Timer::new(3);
            w.put_scroll_stop_base(1.0);
            w.put_scroll_stop_scaled(false);
            w.put_scroll_stopping(false);
            w.put_mouse_scroll_speed(f32::from_bits(0x3e4c_cccd));
            w.put_key_scroll_speed(f32::from_bits(0x3e4c_cccd));
            w.zoom_min.set(0);
            // Sets the maximum zoom to 5 and the neighbouring zoom fields to their defaults.
            w.zoom_max.set(5);
            w.put_mayor_sub_panel(PANEL_4B0);
            w.put_mayor_sub_panel_lock(0);
            w.put_cost_fade(0.0);
            w.put_contour_on(false);
            w.put_contour_id(-1);
            w.put_loading_new_city(true);
            w.put_current_view_level(1);
            // Accelerator commands reach the view only as messages of each command's own type, and the standard message list lacks the four network tool commands, so with a registered key config the view also listens for those (see `NETWORK_TOOL_COMMANDS`).
            // `init` registers this set and `shutdown` removes it.
            let mut types = VIEW3D_MESSAGE_TYPES.to_vec();
            if super::network_tool_commands_wanted() {
                types.extend(super::NETWORK_TOOL_COMMANDS);
            }
            *w.auto_notification.borrow_mut() = types;
            w
        }

        /// Initializes the view once; later calls return the stored result.
        /// Registers the notification types and the command table (104 entries) with the command server, and the cheat codes with the cheat manager (the last three only with debug functionality).
        /// Initializes the window base, sets its name and id (0x9a47b417), matches the parent's size, sets the default cursor (-1049866725), and creates the coverage helper, frame timer, key accelerator from resource 0x6a2309b3, and progress screen.
        pub fn init(&self) -> bool {
            let me = self.as_win().expect("view alive");
            if av_win::controls::value_support::get_init_flag(&*me) {
                return self.init_result();
            }
            // rzAutoMsg2Notification.AddAllNotifications(this+8, 0)
            init_add_all_notifications(self);
            // SysServPtr<CommandServerInterface>, AddCommands(commandTable, 104)
            init_register_commands();
            if let Some(ccm) = ctx().try_ccm() {
                ccm_register_notification(&*ccm, &me);
                for &(id, s) in &CHEAT_CODES[..10] {
                    ccm_add_cheat_code(&*ccm, id, s);
                }
                let debug = ctx().sc4().get_debug_functionality_enabled();
                if debug {
                    for &(id, s) in &CHEAT_CODES[10..] {
                        ccm_add_cheat_code(&*ccm, id, s);
                    }
                }
            }
            let ok = av_win::win::base::init(&*me);
            self.put_init_result(ok);
            // Sets the window caption to "cSC4View3DWin".
            me.set_caption("cSC4View3DWin");
            me.set_id(VIEW3D_WIN_ID);
            let parent = me.get_parent_win().expect("parent (not checked)");
            me.set_area(0, 0, parent.get_w(), parent.get_h());
            let cursor = av_win::controls::value_support::get_cursor_manager(&*me)
                .expect("cursor manager (not checked)")
                .get_cursor(DEFAULT_CURSOR_ID);
            me.set_cursor(cursor, false);
            self.coverage_helper.init();
            self.put_paint_enabled(false);
            self.frame_timer.borrow_mut().start();
            init_key_accelerator(self);
            self.put_flag_1c9(true);
            self.create_progress_screen(new_city_spec_f208(
                &av_iface::services::ctx().try_sc4().expect("SL::spSC4").get_new_city_specification(),
            ));
            self.init_result()
        }

        /// Adds or removes the window animation recorder child, identified by id -1476217621.
        /// If it exists and `add` is false, it is removed. If it is absent, a new recorder is created, writing to the user data directory's "`RecordedAnimations`/" folder, and added as a child. Returns true.
        pub fn add_win_animation_recorder(&self, add: bool) -> bool {
            let me = self.as_win().expect("view alive");
            let child = me.get_child_window_from_id(ANIMATION_RECORDER_ID);
            if !add {
                match &child {
                    None => return true,
                    Some(c) => {
                        me.child_remove(c);
                    }
                }
            }
            if child.is_some() {
                return true;
            }
            new_win_animation_recorder(&me);
            true
        }

        /// Does nothing without the cost indicator bitmap.
        /// While fading, the remaining time drops by dt*1000 (in double precision). When it reaches zero or below, the fade ends and the window hides. Otherwise the alpha is t*255/1500 and the point rises 200 px over the fade.
        /// The window is placed at (x - 15 - w, y - 15) to (x - 15, y - 15 + h) in the buffer, and the image area is set to its size.
        pub fn update_cost_indicator(&self, dt: f32) {
            let Some(bmp) = self.cost_bmp.borrow().clone() else { return };
            let (x, y);
            if self.cost_indicator_kind() == 2 {
                let t = (f64::from(dt) * -1000.0 + f64::from(self.cost_fade())).to_f32_lossy();
                self.put_cost_fade(t);
                if t <= 0.0 {
                    self.put_cost_indicator_kind(0);
                    if let Some(w) = bmp.as_igz_win() {
                        w.hide_window();
                    }
                    return;
                }
                x = self.cost_fade_x();
                y = ((1500.0f32 - t) * -200.0f32 / 1500.0f32 + self.cost_fade_y().to_f32_lossy()).trunc_sat::<i32>();
                self.set_cost_indicator_alpha((t * 255.0f32 / 1500.0f32).trunc_sat::<i32>().trunc::<u8>());
            } else {
                x = self.cursor_x();
                y = self.cursor_y();
            }
            let buf = self.cost_buffer.borrow().clone().expect("+0x5c0 (not checked)");
            let bw = buf.width().cast_signed();
            let bh = buf.height().cast_signed();
            let right = x - 15;
            let mut r = framework::math::Rect { left: right - bw, top: y - 15, right, bottom: bh + y - 15 };
            bmp.as_igz_win().expect("AsIGZWin").set_area_rect(&r);
            let (l, t) = (r.left, r.top);
            r.left = 0;
            r.top = 0;
            r.right -= l;
            r.bottom -= t;
            bmp.set_image_area(&r);
        }

        pub fn set_scrolling(&self, on: bool, angle: f32, speed: f32) {
            if !self.scrolling.get() && on {
                self.do_scroll_begin();
            } else if self.scrolling.get() && !on {
                self.do_scroll_end();
            }
            self.scrolling.set(on);
            self.put_scroll_angle(angle);
            self.scroll_speed.set(speed);
            self.put_scroll_stopping(false);
        }

        pub fn kill_keyboard_scrolling(&self) {
            self.key_scroll_x.set(0);
            self.key_scroll_y.set(0);
            self.recalc_scroll_velocity();
        }

        /// This exists only in Avenue: the lower zoom limit in force. A limit of 0 (zoom 1, the original's floor)
        /// reaches down to the camera's zoomed-out levels on an open giant city ([`CameraZoom::lowest_zoom`]); any
        /// other limit, and every limit on an original city, is `zoom_min` itself.
        fn zoom_floor(&self) -> i32 {
            let lo = self.zoom_min.get();
            if lo != 0 {
                return lo;
            }
            self.camera.borrow().as_ref().map_or(lo, |c| lo.min(c.lowest_zoom()))
        }

        fn clamp_zoom(&self, z: i32) -> i32 {
            let lo = self.zoom_floor();
            if lo <= z {
                let hi = self.zoom_max.get();
                if hi < z { hi } else { z }
            } else {
                lo
            }
        }

        fn renderer(&self) -> Rc<dyn Render3DInterface> {
            self.renderer.borrow().clone().expect("+0x188 renderer (not checked)")
        }

        fn virtual_zoom(&self) -> i32 {
            self.camera.borrow().as_ref().expect("+0x180 camera (not checked)").virtual_zoom()
        }

        /// Clamps the zoom to the zoom limits and sets it on the renderer; a change briefly pauses the simulation.
        /// The renderer's zoom call returns nothing in the interface, so this reports true until the trait returns a bool.
        pub fn set_zoom(&self, z: i32) -> bool {
            let z = self.clamp_zoom(z);
            self.renderer().set_zoom(z);
            self.do_temporary_sim_hidden_pause();
            true
        }

        /// When the upper limit is at least 5, it is capped at 5, or at 4 when the preferences' flag byte is 0 (no preferences: 5).
        /// A zoom outside the new limits is moved within them (the lower one as [`Self::zoom_floor`] reads it). Preferences come from the app's preferences via `crate::app_statics`.
        pub fn set_zoom_limits(&self, lo: i32, hi: i32) -> bool {
            self.zoom_min.set(lo);
            self.zoom_max.set(hi);
            if hi >= 5 {
                let v = match crate::app_statics::preferences() {
                    Some(p) if p.u8_at(PREF_ZOOM5) < 1 => 4,
                    // No preferences, or the zoom-5 preference is set.
                    _ => 5,
                };
                self.zoom_max.set(v);
            }
            let z = self.virtual_zoom();
            let clamped = if z < hi { z } else { hi };
            let lo = self.zoom_floor();
            let final_zoom = if z < lo { lo } else { clamped };
            if final_zoom == z {
                return true;
            }
            self.set_zoom(final_zoom);
            true
        }

        pub fn can_zoom_in(&self) -> bool {
            self.virtual_zoom() < self.zoom_max.get()
        }

        pub fn can_zoom_out(&self) -> bool {
            self.virtual_zoom() > self.zoom_floor()
        }

        pub fn set_rotation(&self, r: i32) -> bool {
            let ok = self.renderer().set_rotation(r);
            if ok {
                self.do_temporary_sim_hidden_pause();
            }
            ok
        }

        pub fn rotate_left(&self) -> bool {
            let ok = self.renderer().rotate_left();
            if ok {
                self.do_temporary_sim_hidden_pause();
            }
            ok
        }

        pub fn rotate_right(&self) -> bool {
            let ok = self.renderer().rotate_right();
            if ok {
                self.do_temporary_sim_hidden_pause();
            }
            ok
        }

        /// Returns false at the maximum zoom; otherwise zooms the renderer in and returns true (the renderer's result is not available, see [`set_zoom`]).
        pub fn zoom_in(&self) -> bool {
            if self.virtual_zoom() >= self.zoom_max.get() {
                return false;
            }
            self.renderer().zoom_in();
            self.do_temporary_sim_hidden_pause();
            true
        }

        /// Returns false at the minimum zoom ([`Self::zoom_floor`]); otherwise zooms the renderer out and returns true (see [`set_zoom`]).
        pub fn zoom_out(&self) -> bool {
            if self.virtual_zoom() <= self.zoom_floor() {
                return false;
            }
            self.renderer().zoom_out();
            self.do_temporary_sim_hidden_pause();
            true
        }

        /// Clamps the zoom as [`set_zoom`] does, sets zoom and rotation on the renderer, and returns true (see [`set_zoom`]).
        pub fn set_zoom_and_rotation(&self, z: i32, r: i32) -> bool {
            let z = self.clamp_zoom(z);
            self.renderer().set_zoom_and_rotation(z, r);
            self.do_temporary_sim_hidden_pause();
            true
        }

        /// Gives the new control the window and sends a change message (old current, new).
        /// Op 1 pops the current control, op 2 clears the stack. The current control then gets mouse-exit and deactivate notifications.
        /// A new control that initializes is pushed, activated, and its cursor is set on the window. Returns true.
        pub fn set_current_view_input_control(
            &self,
            ctrl: Option<&Rc<dyn ViewInputControlInterface>>,
            op: u32,
        ) -> bool {
            if let Some(c) = ctrl {
                c.set_window(self.as_win().as_ref());
            }
            let old_ctrl = self.get_current_view_input_control();
            if let Some(c) = &old_ctrl {
                tool_add_ref(c);
            }
            self.send_view_input_control_change_message(old_ctrl.as_ref(), ctrl);
            if op == 1 {
                self.remove_current_view_input_control(false);
            } else if op == 2 {
                self.remove_all_view_input_controls(false);
            }
            let mut cur_ctrl = self.get_current_view_input_control();
            let unchanged = match (&old_ctrl, &cur_ctrl) {
                (Some(a), Some(b)) => same(a, b),
                (None, None) => true,
                _ => false,
            };
            if unchanged {
                cur_ctrl = old_ctrl.clone();
            } else {
                if let Some(c) = &cur_ctrl {
                    tool_add_ref(c);
                }
                if let Some(c) = &old_ctrl {
                    tool_release(c);
                }
            }
            if let Some(c) = &cur_ctrl {
                c.on_mouse_exit();
                c.deactivate();
            }
            if let Some(c) = ctrl
                && c.init()
            {
                tool_add_ref(c);
                self.view_input_controls.borrow_mut().push(c.clone());
                c.activate();
                if let Some(cur) = c.get_cursor() {
                    self.set_win_cursor(Some(cur));
                }
            }
            if let Some(c) = &cur_ctrl {
                tool_release(c);
            }
            true
        }

        /// Applies a control's cursor to the window. Controls supply a cursor from the cursor manager, which the window takes as its own cursor object.
        fn set_win_cursor(&self, cursor: Option<Rc<dyn av_iface::CursorInterface>>) {
            let me = self.as_win().expect("view alive");
            match cursor {
                None => {
                    me.set_cursor(None, true);
                }
                Some(c) => {
                    let gz = ::av_lib::view_input_control::WmCursor::from_interface(&*c)
                        .expect("cIGZWin::SetCursor: a cursor that is not from RZ::WM()'s cursor manager");
                    me.set_cursor(Some(gz), true);
                }
            }
        }

        /// Returns false when there is no current control.
        /// Otherwise releases mouse capture, pops the control, deactivates and shuts it down, and releases it.
        /// Unless `keep` is set, the window cursor becomes the new current control's cursor, or the default cursor (-1049866725) when the stack is empty, and the change message is sent. Returns true.
        pub fn remove_current_view_input_control(&self, keep: bool) -> bool {
            let Some(ctrl) = self.get_current_view_input_control() else { return false };
            tool_add_ref(&ctrl);
            let me = self.as_win().expect("view alive");
            av_win::controls::value_support::release_capture(&*me);
            self.view_input_controls.borrow_mut().pop();
            ctrl.deactivate();
            ctrl.shutdown();
            tool_release(&ctrl);
            if !keep {
                match self.get_current_view_input_control() {
                    None => {
                        let cm = av_win::controls::value_support::get_cursor_manager(&*me);
                        let cur = cm.expect("cursor manager (not checked)").get_cursor(DEFAULT_CURSOR_ID);
                        if cur.is_some() {
                            me.set_cursor(cur, true);
                        }
                    }
                    Some(next) => {
                        tool_add_ref(&next);
                        self.set_win_cursor(next.get_cursor());
                        self.send_view_input_control_change_message(Some(&ctrl), Some(&next));
                        tool_release(&next);
                    }
                }
            }
            tool_release(&ctrl);
            true
        }

        /// If the current control is capturing and is neither self-scrolling nor capturing itself, the scroll velocity is recalculated.
        /// A tutorial may consume the click first. Then the persistent controls and the control stack are offered the click, from the back of the stack; the first to take it wins and the loop stops. Returns true.
        pub fn on_mouse_up_l(&self, x: i32, y: i32, mods: u32) -> bool {
            let (mut x, mut y) = (x, y);
            self.modifiers.set(mods);
            let active_ctrl = self.get_current_view_input_control();
            let me = self.as_win().expect("view alive");
            if av_win::controls::value_support::am_capturing(&*me)
                && let Some(c) = &active_ctrl
                && !c.is_self_scrolling_view()
                && c.am_capturing()
            {
                self.recalc_scroll_velocity();
            }
            if let Some(city) = ctx().try_city()
                && let Some(t) = city.get_tutorial_system()
                && t.is_tutorial()
                && !t.filter_left_mouse_click(&mut x, &mut y, 1)
            {
                return true;
            }
            if self.dispatch_back(&self.persistent_view_input_controls, |c| c.on_mouse_up_l(x, y, mods)) {
                return true;
            }
            self.dispatch_back(&self.view_input_controls, |c| c.on_mouse_up_l(x, y, mods));
            true
        }

        /// If the callout is visible, its point of interest is set to the cursor position. The cursor position is stored and the cost indicator is updated with a zero time step.
        pub fn update_cursor_text_positions(&self, x: i32, y: i32) {
            if let Some(cb) = self.cursor_callout.borrow().clone()
                && cb.as_igz_win().is_some_and(|w| callout_is_visible(&w))
            {
                cb.set_point_of_interest(&av_iface::IntPoint { x, y });
            }
            self.put_cursor_x(x);
            self.put_cursor_y(y);
            self.update_cost_indicator(0.0);
        }

        /// Makes a zoning control for this zone type current (op 2, clearing the stack).
        /// Intended only for an established city; that condition is not checked here.
        pub fn invoke_zoning_tool(&self, zone_type: u32) -> bool {
            let city = ctx().city();
            if !city.get_established() {
                return false;
            }
            let c = new_view_input_control_zone(zone_type);
            tool_add_ref(&c);
            self.set_current_view_input_control(Some(&c), 2);
            tool_release(&c);
            true
        }

        /// Id 0xa9de8784 selects the torch.
        /// Otherwise the exemplar for the id is fetched from the resource manager (none: returns false). If it names an effect disaster, the disaster manager id (0x4a08c701; 0 when absent) and either the effect name (0x4a08c700) or effect group id (0x4a08c702) are read; with neither, no control is made.
        /// The disaster control is created from the exemplar, made current (op 2), given the name or group, and given the disaster manager when its id is not 0. The exemplar is released and the result is false.
        pub fn invoke_disaster(&self, id: u32) -> bool {
            if id == DISASTER_TORCH {
                let c = new_view_input_control_torch();
                tool_add_ref(&c);
                self.set_current_view_input_control(Some(&c), 2);
                tool_release(&c);
                return false;
            }
            use ::av_disasters::view_input_control_effect_disaster::ViewInputControlEffectDisaster;
            use ::av_lib::property::PropertyHelp;
            let key = PersistResourceKey {
                type_id: DISASTER_EXEMPLAR_TYPE,
                group_id: DISASTER_EXEMPLAR_GROUP,
                instance_id: id,
            };
            let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (not checked)");
            let Some(res) = rm.get_resource(&key, 0xa521_60f5) else { return false };
            let ex = res.role::<dyn ResExemplarInterface>().expect("GetResource(0xa52160f5): cISCResExemplar");
            let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (not checked)");
            let mut manager = 0u32;
            PropertyHelp::get_property_value_uint32(&*h, PROP_DISASTER_MANAGER, &mut manager);
            let mut name = EngineString::new();
            let start = |c: &Rc<ViewInputControlEffectDisaster>| -> Rc<dyn ViewInputControlInterface> {
                let v: Rc<dyn ViewInputControlInterface> = c.clone();
                tool_add_ref(&v);
                self.set_current_view_input_control(Some(&v), 2);
                v
            };
            if PropertyHelp::get_property_value_string(&*h, PROP_DISASTER_EFFECT_NAME, &mut name) {
                let c = ViewInputControlEffectDisaster::new_rc(Some(&ex));
                let v = start(&c);
                c.base.set_effect_name(name.as_str());
                if manager != 0 {
                    c.set_disaster_manager(manager);
                }
                tool_release(&v);
            } else {
                let mut group = 0u32;
                if PropertyHelp::get_property_value_uint32(&*h, PROP_DISASTER_EFFECT_GROUP, &mut group) {
                    let c = ViewInputControlEffectDisaster::new_rc(Some(&ex));
                    let v = start(&c);
                    c.base.set_effect_group_id(group);
                    if manager != 0 {
                        c.set_disaster_manager(manager);
                    }
                    tool_release(&v);
                }
            }
            false
        }

        /// Makes a terrain scrubber control for the brush and flag the current control, clearing the stack.
        pub fn invoke_landscape_tool(&self, brush: u32, tool_flag: bool) {
            let c = new_view_input_control_terrain_scrubber(brush, tool_flag);
            tool_add_ref(&c);
            self.set_current_view_input_control(Some(&c), 2);
            tool_release(&c);
        }

        /// Shows the main panel's advice child first.
        /// Then by message type: 0xea5bbabc posts the data to the budget panel's window (two ids map to sub panel 65 first); 0x6a5bbcd and 0x6a71f293 open their sub panels, the second with its graph type.
        pub fn handle_advice_link_message(&self, msg: &av_win::Message) {
            let Some(panel) = self.main_panel.borrow().clone() else { return };
            let Some(link) = panel.get_child_as_recursive(ADVICE_LINK_PANEL, ADVICE_LINK_IID) else { return };
            advice_link_show(&link);
            match msg.msg_type {
                ADVICE_BUDGET => {
                    let target = self.panel_468.borrow().clone().and_then(|p| budget_panel_window(&*p));
                    let mut sub_panel = msg.p1.trunc::<u32>();
                    if sub_panel == 0xca5b_dfb0 {
                        self.show_mayor_sub_panel(PANEL_468);
                        sub_panel = 0xaa3a_c40f;
                    } else if sub_panel == 1_247_535_032 {
                        self.show_mayor_sub_panel(PANEL_468);
                        sub_panel = 0xaa3a_c40e;
                    }
                    if let Some(t) = target {
                        let m = av_win::Message {
                            msg_type: 3,
                            p1: 678_582_774,
                            p2: u64::from(sub_panel),
                            ..Default::default()
                        };
                        self.as_win().expect("view alive").post_msg(Some(&t), &m);
                    }
                }
                ADVICE_SUB_PANEL => {
                    self.show_mayor_sub_panel(PANEL_498);
                    advice_view_manager_messages(self, msg.p1);
                }
                ADVICE_GRAPH => {
                    self.show_mayor_sub_panel(PANEL_GRAPHS);
                    if let Some(g) = self.graphs_panel.borrow().clone() {
                        graphs_show_graph_type(&g, msg.p1.trunc::<u32>());
                    }
                }
                _ => {}
            }
        }

        /// Enables three main panel buttons, and clears the current control, budget and city name.
        pub fn do_city_established(&self) {
            let panel = self.main_panel.borrow().clone();
            for id in CITY_ESTABLISHED_BUTTONS {
                set_window_enabled(panel.as_ref(), id, true);
            }
            if self.get_current_view_input_control().is_some() {
                self.remove_current_view_input_control(false);
            }
            self.update_budget();
            self.update_city_name();
        }

        /// This exists only in Avenue: when a converted giant city is founded automatically during city load, closes
        /// the God Mode panel (`0`) that `add_gui` opened while the tile was still unfounded, leaving the HUD in the
        /// exact Mayor Mode state of an established save.
        pub fn close_god_mode_panel_for_established_city(&self) {
            if self.o2c.current_panel.get() == 0 {
                self.hide_panel(0);
                self.o2c.current_panel.set(-1);
                if let Some(main) = self.main_panel.borrow().clone() {
                    av_win::controls::utils::set_button_toggle_state(&*main, PANEL_BUTTONS[0], false);
                }
            }
        }

        // ---- R9-O1-01b ---------------------------------------------------------------------

        /// An hour of 24 or more is replaced by the clock's current hour.
        /// Sets the time text from the hour and minute, redraws the clock face with the frame for the hour from the clock strip image ([`clock_face_frame`]), then updates the hover.
        pub fn update_24_hour_clock(&self, hour: u32, minute: u32) {
            let clock = sp_24_hour_clock().expect("SL::sp24HourClock (not checked)");
            let mut hour = hour;
            if hour >= 24 {
                hour = clock.get_hour();
            }
            let me = self.as_win().expect("view alive");
            if let Some(t) = me.get_child_window_from_id_recursive(CLOCK_TEXT_ID) {
                let s = make_time_string(hour, minute);
                t.set_caption(&s);
            }
            if me.get_child_as_recursive(CLOCK_FACE_ID, CLOCK_FACE_IID).is_some() {
                let panel = self.main_panel.borrow().clone().expect("+0x280 (not checked)");
                if let Some(bmp) = panel.get_child_as_recursive(CLOCK_BMP_ID, CLOCK_BMP_IID) {
                    let frame = clock_face_frame(clock.get_hour(), clock.get_minute());
                    clock_blit_frame(&bmp, frame);
                }
            }
            self.update_24_hour_clock_hover();
        }

        /// Sets the time text from the clock's hour alone.
        /// If the main panel's hover button has flag 0x2000 set, the hover window is brought to the front, shown, and its caption set to the hour text; otherwise the hover window is hidden.
        pub fn update_24_hour_clock_hover(&self) {
            use av_win::controls::btn::WinBtnInterface;
            let clock = sp_24_hour_clock().expect("SL::sp24HourClock (not checked)");
            let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
            let mut text = EngineString::default();
            lu.make_time_string(clock.get_hour().cast_signed(), -1, -1, &mut text);
            let panel = self.main_panel.borrow().clone().expect("+0x280 (not checked)");
            let Some(bw) = panel.get_child_as_recursive(CLOCK_HOVER_BUTTON_ID, 0x8810) else { return };
            let Some(btn) = av_win::controls::btn::as_btn(&*bw) else { return };
            if btn.get_btn_flag(0x2000) {
                let w =
                    panel.get_child_window_from_id_recursive(CLOCK_HOVER_WINDOW_ID).expect("0xaa771fd7 (not checked)");
                w.set_flag(0x800, true);
                w.pull_to_front();
                w.set_flag(0x800, false);
                w.set_flag(1, true);
                av_win::controls::utils::set_window_caption(&*panel, CLOCK_HOVER_TEXT_ID, text.as_str());
            } else {
                av_win::controls::utils::set_window_visible(&*panel, CLOCK_HOVER_WINDOW_ID, false, false);
            }
        }

        /// Reads four tunable values (three floats and a bool) from the render settings resource.
        /// Applies every entry of the app ini's "Render Properties" section as static render properties.
        /// Then, from a copy of the command line, each `-RenderProp:<value>` argument is split on ',' (or else ' ') into exactly two fields and applied as a render property; the argument is then removed.
        pub fn read_tunable_values(&self) {
            use av_iface::ResExemplarInterface;
            let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x690f_693f, instance_id: 0xe90f_6c84 };
            let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (not checked)");
            if let Some(res) = rm.get_resource(&key, 0xa521_60f5) {
                let ex = res.role::<dyn ResExemplarInterface>().expect("GetResource(0xa52160f5): cISCResExemplar");
                let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (not checked)");
                use ::av_lib::property::PropertyHelp;
                let mut f = self.scroll_stop_base();
                PropertyHelp::get_property_value_float32(&*h, 1_232_461_088, &mut f);
                self.put_scroll_stop_base(f);
                let b = read_tunable_bool(&*h, 1_232_461_093).unwrap_or_else(|| self.scroll_stop_scaled());
                self.put_scroll_stop_scaled(b);
                let mut f = self.mouse_scroll_speed();
                PropertyHelp::get_property_value_float32(&*h, 1_239_765_551, &mut f);
                self.put_mouse_scroll_speed(f);
                let mut f = self.key_scroll_speed();
                PropertyHelp::get_property_value_float32(&*h, (-1_444_576_773i32).cast_unsigned(), &mut f);
                self.put_key_scroll_speed(f);
            }
            let mut path = EngineString::default();
            ctx().sc4().get_app_ini_file_path(&mut path);
            if let Ok(ini) = framework::ini::IniFile::from_file(path.as_str()) {
                ini.enum_entries("Render Properties", |k, v| {
                    Self::set_render_properties_static(&EngineString::from_str(k), &EngineString::from_str(v), self);
                });
            }
            // CmdLine(GetFramework()->CommandLine()): a copy (erasing does not touch the
            // framework's).
            let mut args: Vec<String> = ctx().try_fw().map(|f| f.command_line()).unwrap_or_default();
            while let Some(value) = framework::cmdline::CmdLine::new(args.clone()).get_switch_value("RenderProp") {
                let value = value.into_bytes();
                for delim in *b", " {
                    let t = av_win::controls::grid::script::parse_delimited_text(&value, delim, 2);
                    if t.len() == 2 {
                        let a = EngineString::from_str(&String::from_utf8_lossy(&t[0]));
                        let b = EngineString::from_str(&String::from_utf8_lossy(&t[1]));
                        // The original calls it on a null `this` (SetRenderProperties does not
                        // read it).
                        self.set_render_properties(&a, &b);
                        break;
                    }
                }
                if let Some(i) =
                    args.iter().position(|a| a.as_bytes().windows(10).position(|w| w == b"RenderProp") == Some(1))
                {
                    args.remove(i);
                }
            }
        }

        /// Ini callback: applies the name and value as a render property on the view passed in.
        pub fn set_render_properties_static(name: &EngineString, value: &EngineString, view: &View3DWin) -> bool {
            view.set_render_properties(name, value)
        }

        /// Closes the secondary menu and hides the panel's windows that lack flag 0x1000.
        /// Panel 2 also hides `MySim`, panel 1 drops the sub panel, and panel 4 clears a state field.
        /// When nothing is open, bit 0x40 of the panel-state field is affected.
        pub fn hide_panel(&self, panel: u32) {
            self.close_secondary_menu();
            let wins = self.panel_windows.borrow().get(panel as usize).cloned().unwrap_or_default();
            for w in &wins {
                if !w.get_flag(0x1000) {
                    w.set_flag(1, false);
                }
            }
            match panel {
                2 => {
                    my_sim_hide(self);
                    self.put_my_sim_panel_shown(false);
                }
                1 => {
                    self.show_mayor_sub_panel(0);
                    self.put_advisor_window_shown(false);
                }
                4 => self.put_panel4_shown(false),
                _ => {}
            }
            self.panel_host_if_none_up();
        }

        fn panel_host_if_none_up(&self) {
            if self.my_sim_panel_shown() || self.advisor_window_shown() || self.panel4_shown() {
                return;
            }
            self.panel_host.borrow().clone().expect("+0x450 (not checked)").f40();
        }

        /// Shows the panel's windows (`SetFlag(1, true)`). Panel 1 shows the mayor sub panel. Panel 2 shows `MySim`, with the advisor system shown first. Panel 4 sets a flag and falls through to panel 0, which hides `MySim` when there is one.
        pub fn show_panel(&self, panel: u32) {
            let wins = self.panel_windows.borrow().get(panel as usize).cloned().unwrap_or_default();
            for w in &wins {
                w.set_flag(1, true);
            }
            match panel {
                1 => {
                    self.put_my_sim_panel_shown(false);
                    self.put_panel4_shown(false);
                    self.show_mayor_sub_panel(self.mayor_sub_panel());
                    self.put_advisor_window_shown(true);
                }
                2 => {
                    let city = ctx().city();
                    let adv = city.get_advisor_system().expect("advisor system (not checked)");
                    advisor_system_e0(&adv);
                    self.put_advisor_window_shown(false);
                    self.put_panel4_shown(false);
                    my_sim_show(self);
                    self.put_my_sim_panel_shown(true);
                }
                4 | 0 => {
                    if panel == 4 {
                        self.put_panel4_shown(true);
                    }
                    if self.my_sim_panel.borrow().is_some() {
                        my_sim_hide(self);
                        self.put_my_sim_panel_shown(false);
                    }
                    self.put_advisor_window_shown(false);
                }
                _ => {}
            }
            self.panel_host_if_none_up();
        }

        /// Turns day/night transition notifications on and sets the button's mode from the id: the three button ids map to modes 0, 1 and 2. Stores the clock's mode in the first preferences byte, then refreshes the buttons.
        pub fn do_day_night_menu(&self, id: u32) {
            let clock = sp_24_hour_clock().expect("SL::sp24HourClock (not checked)");
            let prefs = crate::app_statics::preferences().expect("spSC4->GetPreferences (not checked)");
            clock.enable_day_night_transition_notifications(true);
            if let Some(&(_, mode)) = DAY_NIGHT_BUTTONS.iter().find(|(b, _)| *b == id) {
                clock.set_visual_time_mode(av_iface::VisualTimeMode(mode));
            }
            let m = clock.get_visual_time_mode();
            prefs.set_u8(0, m.0.trunc::<u8>());
            self.update_day_night_buttons();
        }

        /// Creates a catalog view and fills it. A catalog item list is created when `a5` is set, and a second one when `a6` is greater than 0. Buildings are added to the item list. Then every item of the multimap, in key order, is added to the view and released.
        pub fn create_building_menu(
            &self,
            _id: u32,
            a: &std::collections::BTreeSet<u32>,
            b: &std::collections::BTreeSet<u32>,
            list_flag: u32,
            second_count: i32,
        ) -> Rc<dyn av_iface::WinCatalogViewInterface> {
            let view: Rc<dyn av_iface::WinCatalogViewInterface> =
                ::av_advisors::win_catalog_view::WinCatalogView::new();
            let mut list: Vec<(i32, Rc<::av_advisors::catalog_item::CatalogItem>)> = Vec::new();
            if list_flag != 0 {
                ::av_advisors::n_ui::create_catalog_item_list(
                    &mut list,
                    &*view,
                    708_335_844,
                    1_244_341_351,
                    0,
                    list_flag,
                );
            }
            if second_count > 0 {
                ::av_advisors::n_ui::create_catalog_item_list(
                    &mut list,
                    &*view,
                    708_335_844,
                    1_244_341_350,
                    0,
                    second_count.cast_unsigned(),
                );
            }
            // The first argument is always 0, since nothing sets it.
            self.add_buildings_to_item_list(0, a, b, &mut list);
            for (_, item) in list {
                let item: Rc<dyn av_iface::CatalogItemInterface> = item;
                view.add_item(Some(&item));
            }
            view
        }

        /// Dispatches on the message's p2: 0x9930a36 selects the next disaster. 0x4bfc3f2f and 0x6bfc0055 dispatch modes 6 and 5. 51 and 0x69a2a479 select modes 0 and 1 (as current, with op 2). 1 opens the tertiary menu, using 0x9de3002 and 0x9de8798.
        pub fn do_disaster_coping_menu(&self, _win: Option<&WinRef>, msg: &av_win::Message) {
            let p2_id = msg.p2.trunc::<u32>();
            let mode = match p2_id {
                160_628_022 => {
                    let city = ctx().city();
                    city.get_disaster_layer().expect("disaster layer (not checked)").go_to_next_disaster();
                    return;
                }
                1_274_842_159 | 1_811_713_109 => {
                    if p2_id == 1_274_842_159 {
                        6
                    } else {
                        5
                    }
                }
                51 | 1_772_291_705 => u32::from(p2_id != 51),
                1 => {
                    // rcx (the anchor) is whatever the caller left there; the Rust menu ignores it.
                    self.invoke_tertiary_menu(0x09de_3002, 0x09de_8798, None, 1);
                    return;
                }
                _ => return,
            };
            let c = new_view_input_control_dispatch(mode);
            tool_add_ref(&c);
            self.set_current_view_input_control(Some(&c), 2);
            tool_release(&c);
        }

        /// Flips the contour display flag. When the terrain view exists, its overlay manager adds the contour overlay (0x7f94a05) and stores its id, or removes the stored overlay and resets the id to -1.
        pub fn toggle_contour_display(&self) -> bool {
            let overlay = sl_terrain_view_overlay();
            self.toggle_contour_display_with(overlay.as_deref())
        }

        /// `ToggleContourDisplay` with the overlay manager (None: no `SL::TerrainView`).
        pub fn toggle_contour_display_with(&self, overlay: Option<&dyn ContourOverlay>) -> bool {
            self.put_contour_on(!self.contour_on());
            let Some(o) = overlay else { return self.contour_on() };
            let overlay_id = if self.contour_on() {
                self.contour_id()
            } else {
                let overlay_id = self.contour_id();
                if overlay_id == -1 {
                    return self.contour_on();
                }
                o.remove_overlay(overlay_id);
                self.put_contour_id(-1);
                // falls into the check below with the old id (!= -1): returns.
                return self.contour_on();
            };
            if overlay_id != -1 {
                return self.contour_on();
            }
            self.put_contour_id(o.add_overlay(CONTOUR_OVERLAY));
            self.contour_on()
        }

        /// Does nothing for brush 7 or when there is no terrain. Otherwise applies the brush's exemplar (from `GetBrushExemplarID`) as the landscape tool.
        pub fn apply_default_terrain_brush(&self, brush: i32, tool_flag: bool) {
            if brush == 7 {
                return;
            }
            let Some(t) = ctx().try_terrain() else { return };
            let mut id = 0u32;
            if !t.get_brush_exemplar_id(av_iface::TerrainBrushTypes(brush.cast_unsigned()), &mut id) {
                return;
            }
            self.invoke_landscape_tool(id, tool_flag);
        }

        /// If both texts are empty or null, the id is cleared via `clear_cursor_text`, then the change is signalled once more. An existing entry with the id is updated: a null title erases the title, and a null text also erases the title (a known bug, kept). Otherwise a new entry is inserted before the first entry whose priority is less than or equal to the new one. Then the change is signalled.
        pub fn set_cursor_text(
            &self,
            id: u32,
            priority: u32,
            title: Option<&EngineString>,
            text: Option<&EngineString>,
            icon: u32,
        ) {
            if self.set_cursor_text_list(id, priority, title, text, icon) {
                self.cursor_text_changed();
            } else {
                self.clear_cursor_text(id);
                self.cursor_text_changed();
            }
        }

        /// The list part of `SetCursorText`: false when both texts are empty (nothing changed).
        pub fn set_cursor_text_list(
            &self,
            id: u32,
            priority: u32,
            title: Option<&EngineString>,
            text: Option<&EngineString>,
            icon: u32,
        ) -> bool {
            let has = |s: Option<&EngineString>| s.is_some_and(|s| s.strlen() != 0);
            if !has(title) && !has(text) {
                return false;
            }
            let mut l = self.cursor_texts.borrow_mut();
            if let Some(e) = l.iter_mut().find(|e| e.id == id) {
                match title {
                    None => e.title.clear(),
                    Some(t) => e.title = t.as_str().to_string(),
                }
                match text {
                    None => e.title.clear(),
                    Some(t) => e.text = t.as_str().to_string(),
                }
                e.icon = icon;
            } else {
                let pos = l.iter().position(|e| e.priority <= priority).unwrap_or(l.len());
                let e = CursorTextInfo {
                    id,
                    priority,
                    title: title.map(|t| t.as_str().to_string()).unwrap_or_default(),
                    text: text.map(|t| t.as_str().to_string()).unwrap_or_default(),
                    icon,
                };
                l.insert(pos, e);
            }
            true
        }

        /// Removes the first entry with the id, then signals the change.
        pub fn clear_cursor_text(&self, id: u32) {
            self.clear_cursor_text_list(id);
            self.cursor_text_changed();
        }

        /// The list part of `ClearCursorText`.
        pub fn clear_cursor_text_list(&self, id: u32) {
            let mut l = self.cursor_texts.borrow_mut();
            if let Some(i) = l.iter().position(|e| e.id == id) {
                l.remove(i);
            }
        }

        /// Shows "too expensive" when the cost is non-zero and the budget simulator's total funds are below it. Stops any fade. If the kind is 1 and the state and value are unchanged, nothing else happens. Otherwise renders with alpha 255 when too expensive, else 150, and shows the window.
        pub fn set_cost_indicator2(&self, value: u32, cost: u32) {
            let funds: i64 = match ctx().try_city().and_then(|c| c.get_budget_simulator()) {
                Some(b) => b.get_total_funds(),
                None => 0,
            };
            let red = i32::from(cost != 0 && funds < i64::from(cost));
            self.put_cost_fade(0.0);
            if self.cost_indicator_kind() == 1
                && self.cost_indicator_on() == red
                && self.cost_indicator_value() == value
            {
                return;
            }
            self.put_cost_indicator_kind(1);
            self.put_cost_indicator_on(red);
            self.put_cost_indicator_value(value);
            self.render_cost_indicator();
            self.set_cost_indicator_alpha(if red == 0 { 150 } else { 255 });
            let Some(bmp) = self.cost_bmp.borrow().clone() else { return };
            bmp.as_igz_win().expect("AsIGZWin").show_window();
        }

        /// Without fading, hides the window immediately (the bitmap is not checked). With fading, sets kind 2 and state 2, starts from the cursor position over 1500 ms, and renders.
        pub fn clear_cost_indicator(&self, fade: bool) {
            self.put_cost_indicator_kind(1);
            if !fade {
                self.put_cost_fade(0.0);
                self.put_cost_indicator_kind(0);
                let bmp = self.cost_bmp.borrow().clone().expect("+0x5c8 (not checked)");
                bmp.as_igz_win().expect("AsIGZWin").hide_window();
                return;
            }
            self.put_cost_indicator_kind(2);
            self.put_cost_indicator_on(2);
            self.put_cost_fade_x(self.cursor_x());
            self.put_cost_fade_y(self.cursor_y());
            self.put_cost_fade(f32::from_bits(1_153_138_688));
            self.render_cost_indicator();
        }

        /// Does nothing for id 0 or when a panel is already shown. Otherwise shows the script window for the id under this view, with its button hidden. It is placed in the top-right corner, 8 px in from the edges, and wired to this view's notifications and filter. The frame is made as tall as the child's top plus 8, and that child is hidden. Keyboard scrolling is off. The status text is set and, without a current mission, the progress is set too.
        pub fn show_mission_status_panel(&self, id: u32) {
            if id == 0 || self.mission_panel.borrow().is_some() {
                return;
            }
            let me = self.as_win().expect("view alive");
            let Some(p) = create_window_from_script(UI_GROUP, id, &me) else { return };
            *self.mission_panel.borrow_mut() = Some(p.clone());
            set_window_visible(Some(&p), MISSION_HIDDEN_BUTTON, false);
            p.win_move_to(me.get_w() - 8 - p.get_w(), 8);
            set_window_notification_target_recursive(&p, &p);
            add_view_message_filter(self, &p);
            let frame = p.get_child_window_from_id(ID_MISSION_FRAME).expect("0x1000_0005 (not checked)");
            let bar = frame.get_child_window_from_id(ID_MISSION_PROGRESS).expect("0xc3cb614 (not checked)");
            frame.set_h(bar.get_t() + 8);
            bar.hide_window();
            self.kill_keyboard_scrolling();
            self.update_mission_status_panel();
            let city = ctx().city();
            if let Some(sm) = city.get_city_situation_manager()
                && situation_current_mission_is_none(&*sm)
            {
                self.update_mission_progress(false, 1);
            }
        }
    }

    /// Field drops handle the memory. What remains here is the COM Release of the refcounted members, in the required order. Only one such member exists so far, and later additions go onto that list in order. The coverage helper and render-properties copy are plain field drops (no `todo!`, since this runs on every drop).    ///
    /// Place-lot input control, built from `(a, id, 0, 0)`: not yet ported.
    fn new_view_input_control_place_lot(a: u32, id: u32) -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_place_lot::ViewInputControlPlaceLot::new_rc(a.cast_signed(), id, 0, false)
    }
    /// Network-tool input control for `type`.
    fn new_view_input_control_network_tool(t: u32) -> Rc<dyn ViewInputControlInterface> {
        ::av_networks::view_input_control_network_tool::ViewInputControlNetworkTool::new(
            av_iface::NetworkManager_eNetworkType(t),
        )
    }
    /// Input control for the network intersection tool, taking a u16 id.
    fn new_view_input_control_network_intx_tool(id: u16) -> Rc<dyn ViewInputControlInterface> {
        ::av_networks::view_input_control_network_intx_tool::ViewInputControlNetworkIntxTool::new(u32::from(id))
    }
    /// Input control for flora, taking an id.
    fn new_view_input_control_flora(id: u32) -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_flora::ViewInputControlFlora::new(id).into_rc()
    }
    /// Input control for the Game of Life tool.
    fn new_view_input_control_game_of_life() -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_game_of_life::ViewInputControlGameOfLife::new_rc()
    }
    /// Input control for the toll booth tool.
    fn new_view_input_control_toll_booth() -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_toll_booth::ViewInputControlTollBooth::new().into_rc()
    }
    /// Input control for the level-terrain tool.
    fn new_view_input_control_level_terrain() -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_level_terrain::ViewInputControlLevelTerrain::new().into_rc()
    }
    /// Toggles the realistic occupant view filter. Creates a new filter with flags 0. If the current filter is of the same class, its flags are copied: with `flip_15`, bytes 0x14 and 0x16 are copied and 0x15 is flipped; otherwise 0x15 is copied, 0x14 is flipped, and 0x16 stays 0 (this asymmetry is kept). The new filter is then set as current, and the temporary references are released.
    fn realistic_filter_toggle(v: &View3DWin, flip_15: bool) {
        use ::av_lib::occupant_filter::RealisticOccupantFilter;
        use av_iface::OccupantFilterInterface;
        let cur = v.view_filter_info.borrow().clone().expect("+0x4d8 (not checked)");
        let f = RealisticOccupantFilter::default().into_rc();
        // The toggles only act on a realistic filter; any other filter is replaced by the fresh one.
        if let Some(c) = RealisticOccupantFilter::concrete(&cur) {
            if flip_15 {
                f.realistic_group_allowed.set(!c.realistic_group_allowed.get());
                f.always_props.set(c.always_props.get());
                f.always_buildings.set(c.always_buildings.get());
            } else {
                f.realistic_group_allowed.set(c.realistic_group_allowed.get());
                f.always_buildings.set(!c.always_buildings.get());
            }
        }
        let filter: Rc<dyn OccupantFilterInterface> = f.clone();
        v.set_current_view_filter_info(&Some(filter));
    }
    /// The class id the view filter toggles compare against.
    pub const REALISTIC_OCCUPANT_FILTER_CLSID: u32 = 0x8a7a_1c2c;
    /// One global terrain effect sound per zoom level, indexed 0 to 4.
    pub const GLOBAL_TERRAIN_SOUND_PER_ZOOM: [u32; 5] =
        [0xea8b_965c, 0x0a8b_96a0, 0x4a8b_96d4, 0x0a8b_96f1, 0xca8b_9720];
    /// Adds a reference to the sound system, then plays the zoom-level sound (chosen by the view utilities' zoom value) through the sound manager on a newly generated instance id.
    fn play_global_terrain_sound(ss: &dyn av_iface::sl::SndSysInterface) {
        let zoom = view_utilities().expect("SL::spViewUtilities (not checked)").zoom_f14();
        let instance = ::av_audio::audio_sound_manager::AudioSoundManager::generate_new_instance_id();
        ss.do_event_data(1, GLOBAL_TERRAIN_SOUND_PER_ZOOM[zoom.wrap::<usize>()], instance, 0, 0);
    }
    /// Reports whether the graphics system is in full-screen mode. Called from mouse-move handling.
    fn gs_f60() -> bool {
        graphic_system().is_full_screen_mode()
    }
    /// Sets the draw context's value at offset 0x1c, which paint uses. The draw context is fetched from the renderer and is not null-checked.
    fn draw_context_set_f1c(r: &dyn Render3DInterface, v: i32) {
        let dc = r.get_draw_context().expect("GetDrawContext (not checked)");
        let mut f = dc.view_params.get();
        f[6] = v.cast_unsigned();
        dc.view_params.set(f);
    }
    /// Calls `RemoveMessageFilter` with the view's message filter on a window from
    /// `filtered_windows`.
    fn remove_view_message_filter(v: &View3DWin, w: &WinRef) {
        w.remove_message_filter(&view_win_filter(v));
    }
    /// Shuts down the `MySim` window procedure held by the view.
    fn my_sim_shutdown(p: &::av_ui::my_sim_win_proc::MySimWinProc) {
        p.shutdown();
    }
    /// Centers the view on a picked occupant. Its bounding box (on the 1/128 grid) is read into min and max, starting from min (1, 1, 1) and max (0, 0, 0). The terrain's altitude and water level are sampled at the box's x/z center (0.5), with the results unused. The view target is then set to the midpoint of min and max. The terrain is not null-checked.
    fn center_on_picked_occupant(v: &View3DWin, m: &dyn av_iface::ModelInstanceInterface) {
        let mut bb =
            av_iface::BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        m.get_world_bounds(&mut bb);
        let cx = (bb.min.x + bb.max.x) * 0.5f32;
        let cz = (bb.min.z + bb.max.z) * 0.5f32;
        let t = ctx().terrain();
        let _ = t.get_altitude(cx, cz);
        let _ = t.get_water_level_xz(cx, cz);
        let c = [(bb.min.x + bb.max.x) * 0.5f32, (bb.min.y + bb.max.y) * 0.5f32, (bb.min.z + bb.max.z) * 0.5f32];
        v.camera.borrow().clone().expect("+0x180 (not checked)").set_view_target_position(c);
    }
    /// Finds the automata group for a vehicle instance. Each of the vehicle, aircraft and watercraft managers (referenced while in use) is searched for the first exemplar entry whose key matches `instance`, and a later manager's match overrides an earlier one. A non-zero group closes the tertiary menu and, when the city's situation manager exists (the city is not null-checked), starts that situation with flags 1, 1. Managers are released last to first.
    fn invoke_vehicle(v: &View3DWin, instance: u32) {
        let managers = [ctx().try_vehicle_manager(), ctx().try_aircraft_manager(), ctx().try_watercraft_manager()];
        let mut group = 0u32;
        for m in managers.iter().flatten() {
            let data = m.get_exemplar_data();
            for e in data.iter() {
                let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                if let Some(ex) = ::av_automata::automata::exemplar_object(e.automaton_param_48) {
                    ex.get_key(&mut key);
                    if key.instance_id == instance {
                        group = e.default_group;
                        break;
                    }
                }
            }
        }
        if group != 0 {
            v.close_tertiary_menu();
            let city = ctx().city();
            if let Some(sm) = city.get_city_situation_manager() {
                sm.initiate_situation_by_automata_group(group, true, true);
            }
        }
    }
    /// Parses the string as a float and clamps it to the range 0.9 to 64.0. A NaN value passes through the clamp unchanged.
    pub fn cheat_magnification(s: &str) -> f32 {
        unsafe extern "C" {
            fn atof(s: *const std::ffi::c_char) -> f64;
        }
        let c = std::ffi::CString::new(s.split('\0').next().unwrap_or("")).expect("no NUL");
        // SAFETY: a valid NUL-terminated string; atof only reads it.
        let v = (unsafe { atof(c.as_ptr()) }).to_f32_lossy();
        let r = if CHEAT_MAGNIFICATION_MIN > v { CHEAT_MAGNIFICATION_MIN } else { v };
        if CHEAT_MAGNIFICATION_MAX < r { CHEAT_MAGNIFICATION_MAX } else { r }
    }
    /// The clamp constants of `ProcessCheatCode` -897858123 (bits 0x3f666666 and 0x42800000).
    pub const CHEAT_MAGNIFICATION_MIN: f32 = 0.9;
    pub const CHEAT_MAGNIFICATION_MAX: f32 = 64.0;
    /// Reads the cursor's screen position and finds the child window under it, searching
    /// recursively from the main window; when that is this view, the new control gets
    /// OnMouseMove(x, y, 0) (`InvokeCatalogItemCommand`, lots). The parent (`GetParentWin`, not
    /// checked) is where the search starts; the hit is compared with the view's window.
    fn cursor_over_view(v: &View3DWin) -> Option<(i32, i32)> {
        let me = v.as_win().expect("view alive");
        let (x, y) = av_win::services::wm().expect("RZ::WM()").get_cursor_screen_position();
        let parent = me.get_parent_win().expect("GetParentWin (not checked)");
        let hit = ::av_advisors::n_ui::get_child_window_for_cursor_pos_recursive(&parent, x, y)?;
        std::ptr::addr_eq(Rc::as_ptr(&hit), Rc::as_ptr(&me)).then_some((x, y))
    }
    /// Reports whether a file exists at `path`.
    fn file_exists(path: &str) -> bool {
        std::path::Path::new(path).is_file()
    }

    /// The extensions `AddBackgroundImageToRenderer` tries, 6 bytes apart on the stack
    /// (`l144.f28..f44`: ".bmp", ".jpg", ".png", ".gif", ".tga"; the 6th entry starts with two
    /// zero bytes, so it is "").
    pub const BACKGROUND_EXTS: [&str; 6] = [".bmp", ".jpg", ".png", ".gif", ".tga", ""];
    /// `Paint`: the elapsed microseconds / 1000000.0, capped at 0.5.
    pub const PAINT_MAX_DT: f64 = 0.5;
    /// Scrolls the viewport angle (`scroll_angle`) by dt * `scroll_speed` * 25.0f.
    pub const PAINT_SCROLL_FACTOR: f32 = 25.0;
    /// `RunGlobalTerrainTool` cases 5/6: StandardMessage type 1191957012, data1 0/1.
    pub const MSG_GLOBAL_TERRAIN: u32 = 1_191_957_012;
    /// `InvokeCatalogItemCommand`: the catalog command ids.
    pub const CAT_LANDSCAPE_ON: u32 = 1_244_341_346;
    pub const CAT_VEHICLE: u32 = 196_273_214;
    pub const CAT_LOT: u32 = 1_781_212_255;
    pub const CAT_NETWORK: u32 = 1_244_341_351;
    pub const CAT_DISASTER: u32 = 1_244_341_348;
    pub const CAT_ZONE: u32 = 1_244_341_350;
    pub const CAT_LANDSCAPE_OFF: u32 = 2_318_482_514;
    pub const CAT_FLORA: u32 = 3_931_820_173;
    pub const CAT_GLOBAL_TERRAIN: u32 = 1_784_333_432;
    /// Maps each network tool id to its network type, as used by the network catalog command.
    pub const NETWORK_TOOLS: [(u32, u32); 13] = [
        (729_408_408, 8),
        (41, 1),
        (697_497_388, 4),
        (199_268_751, 12),
        (1_273_010_654, 9),
        (728_960_091, 6),
        (736_139_689, 11),
        (199_268_801, 10),
        (697_448_383, 7),
        (2_352_126_263, 0),
        (49, 2),
        (3_933_091_741, 3),
        (50, 5),
    ];
    /// Otherwise `(id & 0xffff0000) == 1783037952` gives a ViewInputControlNetworkIntxTool.
    pub const NETWORK_INTX_MASK_VALUE: u32 = 1_783_037_952;

    impl View3DWin {
        fn wm_destroy(&self, w: &WinRef) {
            if let Some(m) = self.base.wm() {
                m.destroy_window(w);
            }
        }

        /// Takes down the UI in order. The window is destroyed, shut down and released; the procs are shut down and released; the text windows are destroyed through their window interface; the callout is removed from the view's children. The last member gets a final call and is released, with no null check (this port skips it when empty).
        pub fn remove_gui(&self) {
            if let Some(p) = self.main_panel.borrow_mut().take() {
                self.wm_destroy(&p);
                p.shutdown();
            }
            self.o2a.main_panel_gen.borrow_mut().take();
            if let Some(w) = self.o2a.window_290.borrow_mut().take() {
                self.wm_destroy(&w);
                w.shutdown();
            }
            let wins: Vec<WinRef> = self.o2a.filtered_windows.borrow().clone();
            if !wins.is_empty() {
                for w in &wins {
                    remove_view_message_filter(self, w);
                    self.wm_destroy(w);
                    w.shutdown();
                }
                // Released from the back.
                let mut v = self.o2a.filtered_windows.borrow_mut();
                while v.pop().is_some() {}
            }
            self.o2a.filtered_windows.borrow_mut().clear();
            for i in 0..5 {
                self.o2a.a328.borrow_mut()[i].take();
            }
            if let Some(n) = self.panel_host.borrow_mut().take() {
                n.shutdown();
            }
            if let Some(m) = self.my_sim_panel.borrow_mut().take() {
                my_sim_shutdown(&m);
            }
            self.o2a.panel_win_proc.borrow_mut().take();
            if let Some(w) = self.o2a.window_470.borrow_mut().take() {
                w.shutdown();
            }
            self.o2a.unknown_478.borrow_mut().take();
            // The if-let scrutinee's Ref lives through the block: cloned first, so the takes
            // below do not hit `RefCell already borrowed`.
            let panel_4b0 = self.panel_4b0.borrow().clone();
            if let Some(w) = panel_4b0 {
                self.wm_destroy(&w);
                w.shutdown();
                self.panel_4b0.borrow_mut().take();
            }
            if let Some(w) = self.f498_win() {
                self.wm_destroy(&w);
                w.shutdown();
                self.map_view.borrow_mut().take();
            }
            for slot in [&self.o2a.graphs_window, &self.o2a.building_select_window] {
                // The borrow ends before the body releases the slot (if-let keeps it alive).
                let held = slot.borrow().clone();
                if let Some(w) = held {
                    self.wm_destroy(&w);
                    w.shutdown();
                }
                slot.borrow_mut().take();
            }
            let graphs_panel = self.graphs_panel.borrow().clone();
            if let Some(g) = graphs_panel {
                g.shutdown();
                self.graphs_panel.borrow_mut().take();
            }
            let building_select_panel = self.building_select_panel.borrow().clone();
            if let Some(b) = building_select_panel {
                b.shutdown();
                self.building_select_panel.borrow_mut().take();
            }
            if let Some(p) = self.panel_468.borrow_mut().take() {
                p.shutdown();
            }
            for slot in [&self.clock_text, &self.budget_text, &self.population_text] {
                if let Some(w) = slot.borrow_mut().take() {
                    self.wm_destroy(&w);
                    w.shutdown();
                }
            }
            let cursor_callout = self.cursor_callout.borrow().clone();
            if let Some(cb) = cursor_callout {
                if let (Some(me), Some(w)) = (self.as_win(), cb.as_igz_win()) {
                    me.child_delete(&w);
                }
                self.cursor_callout.borrow_mut().take();
            }
            self.cost_buffer.borrow_mut().take();
            self.cost_bmp.borrow_mut().take();
            self.cursor_texts.borrow_mut().clear();
            self.o2a.cursor_icon.borrow_mut().take();
            if let Some(o) = self.o2a.advisor_popup_tracker.borrow_mut().take() {
                o.f38();
            }
        }

        /// When the scroll flag is set and the frame period has elapsed (or is zero), restarts the timer and computes dt as the elapsed seconds, capped at 0.5, then updates the cost indicator with it. While scrolling, the view moves by the scroll speed times dt times 25. While stopping, the speed decays until it reaches zero, which ends scrolling. A scroll that moved the camera pauses the hidden sim, which resumes once the hidden pause timer passes its limit in ms. The draw context value is set from a sub-field, or 0 when a flag is set, and the renderer draws. One deferred message is sent per paint once modal dialogs are safe. Always returns true.
        pub fn on_paint(&self) -> bool {
            if self.paint_enabled() {
                let us = self.frame_timer.borrow().get_elapsed_time();
                let period = self.o2a.frame_period.get();
                let elapsed = us.to_f32_lossy();
                if period == 0.0 || !(period >= elapsed) {
                    self.frame_timer.borrow_mut().restart();
                    let d = f64::from(elapsed) / 1_000_000.0;
                    let dt = (if d < PAINT_MAX_DT { d } else { PAINT_MAX_DT }).to_f32_lossy();
                    self.update_cost_indicator(dt);
                    if self.scrolling.get() {
                        let cam = self.camera.borrow().clone().expect("+0x180 (not checked)");
                        let moved = cam.scroll_by_viewport_angle(
                            self.scroll_angle(),
                            dt * self.scroll_speed.get() * PAINT_SCROLL_FACTOR,
                        );
                        if self.scroll_stopping() {
                            let v = self.scroll_speed.get() - self.scroll_decel();
                            self.scroll_speed.set(v);
                            if v <= 0.0 {
                                if self.scrolling.get() {
                                    self.do_scroll_end();
                                }
                                self.scrolling.set(false);
                            }
                        }
                        if moved {
                            self.do_temporary_sim_hidden_pause();
                        }
                    }
                    if self.sim_hidden_paused() {
                        let ms = self.hidden_pause_timer.borrow().get_elapsed_time();
                        if ms > self.hidden_pause_limit_ms() {
                            self.do_temporary_sim_hidden_resume();
                        }
                    }
                    let anim_tick = if self.o2a.no_animation_tick.get() {
                        0
                    } else {
                        let _anim_span = framework::perf::span(framework::perf::Phase::AnimTick);
                        self.o2a
                            .animation_tick_manager
                            .borrow()
                            .as_ref()
                            .expect("+0x170 (not checked)")
                            .do_animation_tick()
                            .cast_signed()
                    };
                    let r = self.renderer.borrow().clone().expect("+0x188 (not checked)");
                    draw_context_set_f1c(&*r, anim_tick);
                    // This exists only in Avenue: the test harness's drawing-off switch skips the
                    // renderer's frame
                    // and nothing else (super::set_render_suppressed).
                    if !super::render_suppressed() {
                        // This exists only in Avenue (B0330): the frame's draw allocates apart in
                        // the test kernel.
                        let _presentation = framework::clock::begin_presentation();
                        let _perf = framework::perf::span(framework::perf::Phase::Walk3d); // port-only frame-log phase
                        r.draw();
                        // Port: the driver's frame goes under the GUI (platform::set_compose_3d).
                        if let Some(me) = self.as_win() {
                            crate::app_statics::compose_3d(me.get_area_absolute());
                        }
                    }
                }
            }
            if self.o2a.deferred_messages.borrow().is_empty() {
                return true;
            }
            let ms2 = sl_ms2();
            if !with_utility_services(av_lib::utility::get_popup_modal_dialogs_safe) {
                return true;
            }
            let m = self.o2a.deferred_messages.borrow_mut().pop_front().flatten();
            if with_utility_services(av_lib::utility::get_popup_modal_dialogs_enabled)
                && let (Some(ms2), Some(m)) = (&ms2, &m)
            {
                ms2.message_send(m);
            }
            true
        }

        /// The persistent controls from the back, every one (results ignored), then the stack
        /// from the back until one takes it (`OnMouseMove` / `OnMouseExit` loops).
        fn dispatch_all_back(
            &self,
            v: &RefCell<Vec<Rc<dyn ViewInputControlInterface>>>,
            f: &dyn Fn(&dyn ViewInputControlInterface) -> bool,
        ) {
            let len = || v.borrow().len();
            let mut i = len().wrap::<i64>() - 1;
            while i >= 0 && (i.wrap::<usize>()) < len() {
                let ctl = v.borrow()[i.wrap::<usize>()].clone();
                tool_add_ref(&ctl);
                f(&*ctl);
                tool_release(&ctl);
                i -= 1;
            }
        }

        /// Releases mouse capture. With no button bits set in the modifiers and no drag in progress, picks a model. If none is picked, picks the terrain and centers the camera there; if a model is picked, centers on it. Then the persistent controls and the control stack get the event, from the back, and the first taker wins. Returns true.
        pub fn on_mouse_up_r(&self, x: i32, y: i32, mods: u32) -> bool {
            self.modifiers.set(mods);
            let me = self.as_win().expect("view alive");
            if av_win::controls::value_support::am_capturing(&*me) {
                av_win::controls::value_support::release_capture(&*me);
            }
            if mods.trailing_zeros() >= 3 && !self.mouse_r_dragged() {
                let r = self.renderer.borrow().clone().expect("+0x188 (not checked)");
                let mut pos = [0.0f32; 3];
                let mut model: Option<Rc<dyn av_iface::ModelInstanceInterface>> = None;
                if !r.pick(x, y, None, &mut model) {
                    if r.pick_terrain_screen(x, y, &mut pos, false, true) {
                        let cam = self.camera.borrow().clone().expect("+0x180 (not checked)");
                        cam.set_view_target_position(pos);
                    }
                } else if let Some(m) = &model {
                    center_on_picked_occupant(self, &**m);
                }
            }
            if self.dispatch_back(&self.persistent_view_input_controls, |c| c.on_mouse_up_r(x, y, mods)) {
                return true;
            }
            self.dispatch_back(&self.view_input_controls, |c| c.on_mouse_up_r(x, y, mods));
            true
        }

        /// A tutorial may consume the event or move it, and it decides edge scrolling. A move of 4 pixels from the right-button point counts as a drag. Cursor texts follow the mouse. Every persistent control receives the event, then the control stack until one takes it. With edge scrolling and the matching preference enabled, the scroll edges are set per axis: -1 below 2, 1 at or beyond size - 1, otherwise 0. This is skipped if the current control scrolls itself, in which case the edges are cleared, or nothing changes when the full-screen check is set or both edges are zero (no velocity recalc). Returns true.
        pub fn on_mouse_move(&self, x: i32, y: i32, mods: u32) -> bool {
            let (mut x, mut y) = (x, y);
            self.modifiers.set(mods);
            let mut edge = true;
            if let Some(city) = ctx().try_city()
                && let Some(t) = city.get_tutorial_system()
                && t.is_tutorial()
            {
                if !t.filter_left_mouse_click(&mut x, &mut y, 0) {
                    return true;
                }
                edge = t.is_edge_scrolling_allowed();
            }
            if (self.mouse_down_r_x() - x).abs() >= 4 || (self.mouse_down_r_y() - y).abs() >= 4 {
                self.put_mouse_r_dragged(true);
            }
            self.update_cursor_text_positions(x, y);
            self.dispatch_all_back(&self.persistent_view_input_controls, &|c| c.on_mouse_move(x, y, mods));
            self.dispatch_back(&self.view_input_controls, |c| c.on_mouse_move(x, y, mods));
            let cur = self.get_current_view_input_control();
            let pref = crate::app_statics::preferences().is_some_and(|p| p.u8_at(PREF_NO_EDGE_SCROLL) != 0);
            if edge && pref {
                if cur.as_ref().is_some_and(|c| c.is_self_scrolling_view()) {
                    if gs_f60() || (self.mouse_scroll_x() == 0 && self.mouse_scroll_y() == 0) {
                        return true;
                    }
                    self.put_mouse_scroll_x(0);
                    self.put_mouse_scroll_y(0);
                } else {
                    let w = self.base.get_w();
                    let h = self.base.get_h();
                    self.put_mouse_scroll_x(if x >= 2 { i32::from(x >= w - 1) } else { -1 });
                    self.put_mouse_scroll_y(if y >= 2 { i32::from(y >= h - 1) } else { -1 });
                }
            } else {
                self.put_mouse_scroll_x(0);
                self.put_mouse_scroll_y(0);
            }
            self.recalc_scroll_velocity();
            true
        }

        /// Clears edge scrolling and recalculates the scroll velocity. Moves cursor texts to a far off-screen point (-10000, -10000). Calls the exit handler on the current control and on every persistent control, from the back. Returns true.
        pub fn on_mouse_exit(&self, _w: Option<&WinRef>) -> bool {
            self.put_mouse_scroll_x(0);
            self.put_mouse_scroll_y(0);
            self.recalc_scroll_velocity();
            self.update_cursor_text_positions(-10000, -10000);
            let cur = self.view_input_controls.borrow().last().cloned();
            if let Some(c) = cur {
                c.on_mouse_exit();
            }
            self.dispatch_all_back(&self.persistent_view_input_controls, &|c| c.on_mouse_exit());
            true
        }

        /// Plays the global terrain sound, then runs the tool. 0 changes the terrain type. 1 creates flat areas. 2 creates shore cliffs. 3 and 4 change the terrain level (3 raises it, by the default amount). 5 and 6 send message 1191957012 with data 0 or 1. 7 opens a new level-terrain input control (op 2).
        pub fn run_global_terrain_tool(&self, tool: i32) {
            if let Some(ss) = ctx().try_ss() {
                play_global_terrain_sound(&*ss);
            }
            match tool {
                0 => self.change_terrain_type(),
                1 => {
                    if let Some(t) = ctx().try_terrain() {
                        t.create_flat_areas(true);
                    }
                }
                2 => {
                    if let Some(t) = ctx().try_terrain() {
                        t.create_shore_cliffs(true);
                    }
                }
                3 | 4 => {
                    if let Some(t) = ctx().try_terrain() {
                        let amount = t.get_default_terrain_raise_lower_amount();
                        t.change_terrain_level(tool == 3, amount);
                    }
                }
                5 | 6 => {
                    if let Some(ms2) = sl_ms2() {
                        let m = new_message();
                        m.set_type(MSG_GLOBAL_TERRAIN);
                        m.set_data(1, u64::from(tool == 6));
                        let m: MessageRef = m;
                        ms2.message_send(&m);
                    }
                }
                7 => {
                    let c = new_view_input_control_level_terrain();
                    self.set_current_view_input_control(Some(&c), 2);
                }
                _ => {}
            }
        }

        /// Runs catalog command `cmd` for item `id`. When `close` is set, the tertiary menu is closed first (the secondary menu for the global terrain tools). Lots, networks and zones are only handled in an established city.
        pub fn invoke_catalog_item_command(&self, cmd: u32, id: u32, close: bool) {
            let established = || ctx().city().get_established();

            let ctl: Option<Rc<dyn ViewInputControlInterface>> = match cmd {
                CAT_LANDSCAPE_ON | CAT_LANDSCAPE_OFF => {
                    if close {
                        self.close_tertiary_menu();
                    }
                    self.invoke_landscape_tool(id, cmd == CAT_LANDSCAPE_ON);
                    return;
                }
                CAT_VEHICLE => {
                    invoke_vehicle(self, id);
                    return;
                }
                CAT_LOT => {
                    if close {
                        self.close_tertiary_menu();
                    }
                    if !established() {
                        return;
                    }
                    let c = new_view_input_control_place_lot(0, id);
                    self.set_current_view_input_control(Some(&c), 2);
                    if let Some((cx, cy)) = cursor_over_view(self) {
                        c.on_mouse_move(cx, cy, 0);
                    }
                    return;
                }
                CAT_NETWORK => {
                    if close {
                        self.close_tertiary_menu();
                    }
                    if !established() {
                        return;
                    }
                    let c = if let Some((_, t)) = NETWORK_TOOLS.iter().find(|(k, _)| *k == id) {
                        new_view_input_control_network_tool(*t)
                    } else {
                        if id & 0xffff_0000 != NETWORK_INTX_MASK_VALUE {
                            return;
                        }
                        new_view_input_control_network_intx_tool(id.trunc::<u16>())
                    };
                    Some(c)
                }
                CAT_DISASTER => {
                    if close {
                        self.close_tertiary_menu();
                    }
                    self.invoke_disaster(id);
                    return;
                }
                CAT_ZONE => {
                    if close {
                        self.close_tertiary_menu();
                    }
                    if id <= 15 && established() {
                        self.invoke_zoning_tool(id);
                    }
                    return;
                }
                CAT_FLORA => {
                    if close {
                        self.close_tertiary_menu();
                    }
                    Some(new_view_input_control_flora(id))
                }
                CAT_GLOBAL_TERRAIN => {
                    if close {
                        self.close_secondary_menu();
                    }
                    self.run_global_terrain_tool(id.cast_signed());
                    return;
                }
                _ => return,
            };
            if let Some(c) = ctl {
                self.set_current_view_input_control(Some(&c), 2);
            }
        }

        /// `args` holds the command line's arguments, and `args[0]` is the cheat code itself. Unknown codes return false.
        pub fn process_cheat_code(&self, code: u32, args: &[EngineString]) -> bool {
            let push = |c: Rc<dyn ViewInputControlInterface>| {
                self.set_current_view_input_control(Some(&c), 2);
                true
            };
            match code.cast_signed() {
                // -1997286213 + {0, 1}: renderprop <name> [value]
                -1_997_286_213 | -1_997_286_212 => {
                    if args.len() >= 3 {
                        View3DWin::set_render_properties_static(&args[1], &args[2], self);
                        return true;
                    }
                    if args.len() >= 2 {
                        View3DWin::set_render_properties_static(&args[1], &EngineString::new(), self);
                        return true;
                    }
                    self.set_error_report_string("Cheat code usage: renderprop <property name> [0|1] [true|false]");
                    false
                }
                -1_988_909_412 => push(new_view_input_control_game_of_life()),
                -1_967_705_938 => {
                    // terrain query on, "off" (lower case) turns it back off
                    self.terrain_query_enabled.set(true);
                    if args.len() >= 2 && args[1].as_str().to_lowercase() == "off" {
                        self.terrain_query_enabled.set(false);
                    }
                    true
                }
                201_162_852 => push(new_view_input_control_toll_booth()),
                -1_434_835_130 => {
                    realistic_filter_toggle(self, true);
                    false
                }
                -897_858_123 => {
                    if args.len() < 2 {
                        return false;
                    }
                    // Parses the argument as a float and clamps it to the range 0.9 to 64.0 before it is applied as the custom camera magnification.
                    let m = cheat_magnification(args[1].as_str());
                    self.camera.borrow().clone().expect("+0x180 (not checked)").set_custom_magnification(m);
                    true
                }
                1_254_135_494 => push(new_view_input_control_place_lot(0, 0)),
                1_786_390_382 => {
                    realistic_filter_toggle(self, false);
                    false
                }
                1_250_043_198 => {
                    self.o2a.all_rewards_cheat.set(true);
                    true
                }
                1_254_135_498 => push(new_view_input_control_place_lot(1, 0)),
                1_251_422_007 => {
                    self.put_all_rewards_flag_1c8(true);
                    true
                }
                1_769_385_888 => {
                    self.add_win_animation_recorder(true);
                    true
                }
                _ => false,
            }
        }

        /// The extension loop: `base + ext` for each extension;
        /// an existing file that loads with flags 8 as a square power of two is kept.
        fn find_background(&self, base: &str) -> Option<Rc<dyn av_iface::BufferInterface>> {
            for ext in BACKGROUND_EXTS {
                let path = format!("{base}{ext}");
                if !file_exists(&path) {
                    continue;
                }
                let loader = self.o2a.image_loader.borrow().clone().expect("+0x230 (not checked)");
                let mut buf: Option<Rc<dyn av_iface::BufferInterface>> = None;
                if !loader.load_from_file_2(&EngineString::from_str(&path), &mut buf, 8) {
                    if buf.is_some() {
                        return buf;
                    }
                    continue;
                }
                let b = buf.clone().expect("loaded buffer");
                let (w, h) = (b.width().cast_signed(), b.height().cast_signed());
                if w == h && (w - 1) & w == 0 {
                    return buf;
                }
            }
            None
        }

        /// Looks for a background image in the plugin directory. Unless the mode is 3D, it tries `Background2D.*` (mode becomes 1); otherwise, unless the mode is 2D, it tries `Background3D<zoom digit>.*` (mode becomes 2). The found image is passed to the renderer, with the flag set when the mode is 2. Returns true when one was set.
        /// The search has no end condition: running out of extensions is taken as none found.
        pub fn add_background_image_to_renderer(&self) -> bool {
            let mut dir = EngineString::new();
            ctx().sc4().get_plugin_directory(&mut dir);
            let dir = dir.as_str().to_string();
            let set = |buf: &Rc<dyn av_iface::BufferInterface>, mode: i32| {
                let r = self.renderer.borrow().clone().expect("+0x188 (not checked)");
                r.set_background_picture(Some(buf), mode == 2);
                true
            };
            let mut buf: Option<Rc<dyn av_iface::BufferInterface>> = None;
            if self.o2a.background_mode.get() != 2 {
                let base = format!("{dir}Background2D");
                if framework::directory::DirectoryListing::does_any_entry_exist_that_matches_pattern(&format!(
                    "{base}.*"
                )) {
                    buf = self.find_background(&base);
                }
                if let Some(b) = &buf
                    && self.o2a.background_mode.get() == 0
                {
                    self.o2a.background_mode.set(1);
                    return set(b, 1);
                }
                if self.o2a.background_mode.get() == 1 {
                    return match &buf {
                        Some(b) => set(b, 1),
                        None => false,
                    };
                }
            }
            let zoom = self.camera.borrow().as_ref().expect("+0x180 (not checked)").virtual_zoom();
            // This exists only in Avenue: a giant city's zoomed-out levels below zoom 1 (-1, -2) use zoom 1's
            // picture (digit 0).
            let digit = (zoom.max(0) + 48).trunc::<u8>() as char;
            let base = format!("{dir}Background3D{digit}");
            let exists =
                framework::directory::DirectoryListing::does_any_entry_exist_that_matches_pattern(&format!("{base}.*"));
            if exists && buf.is_none() {
                buf = self.find_background(&base);
            }
            let Some(b) = buf else { return false };
            let mut mode = self.o2a.background_mode.get();
            if mode == 0 {
                self.o2a.background_mode.set(2);
                mode = 2;
            }
            set(&b, mode)
        }
    }

    // Message handling for panel buttons, panel commands and city obliteration. The tests check the constants used here.

    /// Handles button-activated messages.
    pub const MSG_TYPE_WIN_NOTIFY: u32 = 3;
    pub const MSG_TYPE_18: u32 = 18;
    pub const NOTIFY_BUTTON_ACTIVATED: u64 = 678_582_774;
    pub const NOTIFY_PANEL_BUTTON: u64 = 678_582_775;
    /// The window flag `DoMessage` tests first (`(*a2)->f218(a2, 4096)`, `GetFlag`).
    pub const WIN_FLAG_1000: u32 = 0x1000;
    /// The panel buttons and the panel command each one triggers.
    pub const PANEL_BUTTON_COMMANDS: [(u64, u32); 4] = [
        (1_233_697_898, CMD_PANEL_2),
        (696_827_013, CMD_PANEL_0_OR_4),
        (3_381_181_561, CMD_PANEL_1),
        (2_307_439_764, CMD_PANEL_3),
    ];
    /// Panel commands handled by the GUI panel command routine.
    pub const CMD_PANEL_1: u32 = 1_788_042_404;
    pub const CMD_PANEL_3: u32 = 1_788_042_411;
    pub const CMD_PANEL_0_OR_4: u32 = 1_788_042_292;
    pub const CMD_PANEL_2: u32 = 1_788_042_408;
    /// Main-panel button of each panel, untoggled when a panel command swaps panels.
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const PANEL_BUTTONS: [u32; 5] =
        [696_827_013, -913_785_735i32 as u32, 1_233_697_898, -1_987_527_532i32 as u32, 696_827_013];
    /// Confirmation dialog shown when obliterating the city: the dialog id, plus the scripted modal dialog call with id 668927422, whose 'yes' answer is 1782692789.
    pub const OBLITERATE_DIALOG: u32 = 708_920_172;
    pub const OBLITERATE_DIALOG_ID: u32 = 668_927_422;
    pub const OBLITERATE_DIALOG_YES: u32 = 1_782_692_789;
    /// The main-panel button `ObliterateCity` disables.
    pub const OBLITERATE_DISABLED_BUTTON: u32 = 1_233_697_898;
    /// `HandleButtonActivated`: the view input control id that gets OnKeyDown(27 = escape, 0).
    pub const ESCAPABLE_INPUT_CONTROL_ID: u32 = 728_798_838;
    /// `HandleButtonActivated`: CreateBuildingMenu(3369847994, ...) and `InvokeTertiaryMenu`'s image.
    pub const BUILDING_MENU_ID: u32 = 3_369_847_994;
    pub const BUILDING_MENU_IMAGE: u32 = 337_731_284;

    /// Executes the command through the command server with two null parameter sets. The global is
    /// `dyn Any` in av_iface: it holds an `Rc<dyn CommandServerExecute>` (av_automata), as the
    /// player-drive control reads it. Not null-checked in the original.
    fn execute_command(cmd: u32) {
        let cs = ctx().command_server();
        cs.execute_command_id(cmd);
    }

    /// Posts an event with a1, id and zeros for the other parameters, on the sound system
    /// (`SL::spSS`).
    fn ss_slot10(ss: &dyn av_iface::sl::SndSysInterface, event_id: u32, id: u32) {
        ss.post_event_data(event_id, id, 0, 0, 0);
    }

    /// `new ObliterateCity()` as a ViewInputControlInterface: `obliterate_city.rs` keeps the
    /// control slots as inherent methods (no `ViewInputControlInterface` impl yet).
    fn new_obliterate_city() -> Rc<dyn ViewInputControlInterface> {
        ::av_city::obliterate_city::ObliterateCity::new_rc()
    }

    impl View3DWin {
        /// Blocks messages while the tutorial filter applies (returns true). A window with flag 0x1000 returns false. For type 3, notification 678582774 goes to `handle_button_activated` and 678582775 runs the panel button commands; both return true. Type 18 returns true; anything else returns false.
        /// `win` is not null-checked.
        pub fn do_message_win(&self, win: Option<&WinRef>, msg: &mut av_win::Message) -> bool {
            if !::av_advisors::tutorial_system::filter_ui_command_message(msg) {
                return true;
            }
            let w = win.expect("cIGZWin* (not checked)");
            if w.get_flag(WIN_FLAG_1000) {
                return false;
            }
            match msg.msg_type {
                MSG_TYPE_WIN_NOTIFY => {
                    if msg.p1 == NOTIFY_BUTTON_ACTIVATED {
                        self.handle_button_activated(win, msg);
                        return true;
                    }
                    if msg.p1 == NOTIFY_PANEL_BUTTON {
                        if let Some(&(_, cmd)) = PANEL_BUTTON_COMMANDS.iter().find(|(b, _)| *b == msg.p2) {
                            self.do_panel_command_gui(cmd);
                        }
                        return true;
                    }
                    false
                }
                MSG_TYPE_18 => true,
                _ => false,
            }
        }

        /// The button id picks the menu, panel or command sent to the command server. The id search is flattened since each case lies in its own range. Last, when a city is present, the tutorial system shows its UI hints if a tutorial is running.
        /// The menus and catalog calls take `win` as their anchor and run only when a window is present.
        pub fn handle_button_activated(&self, win: Option<&WinRef>, msg: &av_win::Message) {
            let _keep = self.me.upgrade();
            let button_id = msg.p2.trunc::<u32>().cast_signed();
            let id = button_id.cast_unsigned();
            let graphs = |v: &Self| {
                v.show_mayor_sub_panel(354_418_690);
                if let Some(g) = v.graphs_panel.borrow().clone() {
                    graphs_show_graph_type(&g, 14);
                }
            };
            match button_id {
                // L10078b362
                354_562_547
                | 697_446_933
                | 1_240_030_507
                | 1_782_408_076
                | 1_243_802_118
                | 1_244_847_559
                | 1_247_091_307
                | 54
                | 178_537_730..=178_537_733
                | 171_105_746
                | -1_986_925_048
                | -1_986_907_674
                | -1_976_377_893
                | -913_165_862
                | -365_765_189
                | -365_765_147 => {
                    if win.is_some() {
                        self.do_landscape_menu(win, msg);
                    }
                }
                // L10078b7a4
                697_436_313 | 48 | -1_449_611_454 | -912_740_608 => {
                    if win.is_some() {
                        self.do_zoning_menu(win, msg);
                    }
                }
                // L10078b913
                697_448_383 | 728_960_091 | 729_408_408 | 1_771_683_670 | 41 | 49 | -1_450_036_058 | -376_294_221
                | -361_875_555 => {
                    if win.is_some() {
                        self.do_transport_menu(win, msg);
                    }
                }
                // L10078b98b
                1_274_842_159 | 1_772_291_705 | 1_811_713_109 | 51 | 160_628_022 | 165_578_670 | -371_292_249 | 1 => {
                    if win.is_some() {
                        self.do_disaster_coping_menu(win, msg);
                    }
                }
                // L10078b47d
                -1_414_366_598 | -1_414_366_319 | -335_944_894 | -335_886_569 | -335_886_568 | -335_886_567
                | -335_886_560 => {
                    if win.is_some() {
                        self.do_vehicle_menu(win, msg);
                    }
                }
                50 | 53 | 57 | 64 => {
                    if win.is_some() {
                        self.do_utilities_menu(win, msg);
                    }
                }
                // L10078b5c8
                52 | 55 | 56 | 66 | 160_630_537 | -1_981_983_739 | 3 => {
                    if let Some(w) = win {
                        self.building_menu(w, msg.p2.cast_signed(), id);
                    }
                }
                354_418_690 | 354_418_691 | 1_240_332_727 | 65 | -1_719_109_803 | -1_413_136_091 => {
                    self.show_mayor_sub_panel(id);
                }
                701_660_864 | 1_238_531_792 | 164_789_936 | -1_433_267_789 => graphs(self),
                697_497_388 => {
                    self.close_tertiary_menu();
                    execute_command(1_788_042_734);
                }
                1_234_306_154 => execute_command(1_788_042_423),
                709_868_296 => execute_command(1_788_042_441),
                1_783_610_161 => execute_command(1_788_042_416),
                1_246_739_296 => execute_command(1_788_042_418),
                160_386_924 => execute_command(1_788_042_797),
                194_330_915 => execute_command(194_512_257),
                -1_986_479_137 => execute_command(1_788_042_421),
                -1_719_109_786 => execute_command(1_788_042_483),
                -1_974_486_294 => execute_command(1_788_042_444),
                -1_953_056_962 => execute_command(1_788_042_484),
                -1_450_225_784 => execute_command(1_788_042_804),
                -1_437_252_703 => execute_command(714_384_822),
                -1_415_058_166 => execute_command((-1_412_567_535i32).cast_unsigned()),
                -912_737_407 => execute_command(1_788_042_413),
                -879_410_900 => execute_command(194_512_263),
                -900_142_153 => execute_command(1_788_042_794),
                -376_293_452 => execute_command(1_788_042_697),
                -376_306_540 => execute_command(1_788_042_426),
                -375_797_728 => execute_command(1_788_042_550),
                -342_539_797 => execute_command(1_805_125_002),
                67 | 68 => {
                    if button_id == 67
                        && let Some(ss) = ctx().try_ss()
                    {
                        ss_slot10(&*ss, 1, 1_247_556_055);
                    }
                    execute_command(1_788_042_815);
                }
                1_270_426_655 => {
                    if let Some(c) = self.get_current_view_input_control()
                        && c.get_id() == ESCAPABLE_INPUT_CONTROL_ID
                    {
                        c.on_key_down(27, 0);
                    }
                }
                1_270_426_657 | 1_270_426_656 => {
                    if let Some(p) = self.mission_panel.borrow().clone() {
                        let first = button_id == 1_270_426_657;
                        av_win::controls::utils::set_window_visible(&*p, 3_424_283_011, first, false);
                        av_win::controls::utils::set_window_visible(&*p, 268_435_461, !first, false);
                    }
                }
                -361_780_938 => {
                    self.panel_4b0.borrow().clone().expect("+0x4b0 (not checked)").hide_window();
                }
                1_771_171_394 => {
                    if win.is_some() {
                        self.invoke_secondary_menu((-1_986_854_148i32).cast_unsigned(), 160_627_991, win, id);
                    }
                }
                160_558_649 => {
                    if win.is_some() {
                        self.invoke_secondary_menu((-913_111_423i32).cast_unsigned(), 1_771_243_245, win, id);
                    }
                }
                160_558_611 => {
                    if win.is_some() {
                        self.invoke_secondary_menu((-376_137_418i32).cast_unsigned(), 1_771_189_369, win, id);
                    }
                }
                -1_449_885_107 => {
                    if win.is_some() {
                        self.invoke_secondary_menu(
                            (-376_293_377i32).cast_unsigned(),
                            (-913_164_384i32).cast_unsigned(),
                            win,
                            id,
                        );
                    }
                }
                -376_312_273 => {
                    if win.is_some() {
                        self.invoke_secondary_menu(1_234_368_356, (-376_244_463i32).cast_unsigned(), win, id);
                    }
                }
                -1_444_063_721 => {
                    if win.is_some() {
                        self.invoke_secondary_menu(
                            (-1_439_341_310i32).cast_unsigned(),
                            (-902_444_051i32).cast_unsigned(),
                            win,
                            id,
                        );
                        self.update_day_night_buttons();
                    }
                }
                1_773_744_714 => {
                    if win.is_some() {
                        let menu_id: Rc<dyn av_iface::WinCatalogViewInterface> =
                            ::av_advisors::n_ui::create_catalog_view(
                                699_844_208,
                                1_244_341_348,
                                0,
                                (-1_975_424_359i32).cast_unsigned(),
                            );
                        self.invoke_secondary_menu_catalog(
                            1_244_344_290,
                            win,
                            id,
                            &menu_id,
                            (-1_977_260_894i32).cast_unsigned(),
                            None,
                        );
                    }
                }
                -1_416_284_233 => {
                    if win.is_some() {
                        self.invoke_tertiary_menu(
                            (-879_411_138i32).cast_unsigned(),
                            (-1_416_282_077i32).cast_unsigned(),
                            win,
                            id,
                        );
                        if let Some(menu) = self.tertiary_menu.borrow().clone() {
                            let pd = ctx().prop_developer();
                            let on = pd.are_signs_and_labels_visible();
                            av_win::controls::utils::set_button_toggle_state(
                                &*menu,
                                (-342_539_797i32).cast_unsigned(),
                                on,
                            );
                        }
                    }
                }
                // v5 + 902444172 in {0, 2, 4} (the 21 bit mask).
                -902_444_172 | -902_444_170 | -902_444_168 => self.do_day_night_menu(id),
                _ => {}
            }
            if let Some(city) = ctx().try_city()
                && let Some(ts) = city.get_tutorial_system()
                && ts.is_tutorial()
            {
                ts.show_ui_hints_for_users();
            }
        }

        /// The building-menu case of `HandleButtonActivated` (L10078b5c8): the `std::set`<uint> of
        /// building types and the `CatalogState` of the button (`wide` is the 64-bit p2, the
        /// original compares it so), then the same button closes the open tertiary menu,
        /// another opens CreateBuildingMenu(3369847994, set, {}, 0, -1) as the tertiary menu.
        fn building_menu(&self, win: &WinRef, wide: i64, id: u32) {
            let (set, state) = building_menu_set(wide);
            let st = state.map(|i| self.o2c.building_catalog_states[i].clone());
            if self.tertiary_menu_id() == id {
                self.close_tertiary_menu();
            } else {
                let empty = std::collections::BTreeSet::new();
                let building_menu = self.create_building_menu(BUILDING_MENU_ID, &set, &empty, 0, -1);
                self.invoke_tertiary_menu_catalog(id, Some(win), id, &building_menu, BUILDING_MENU_IMAGE, st);
                drop(building_menu);
            }
        }

        /// The main-panel button for the command (its flag 1 means on) decides the action. If the panel is not shown, it is shown, hiding and untoggling the one currently shown first. If it is the shown one, it is hidden.
        /// Panel 1 first runs the establish-city dialog in an unestablished city; cancelling turns the button off and does nothing else. Panel 0 or 4 is chosen as 4 in an established city, and as 0 when shift+ctrl+alt is held with a particular state flag set. With a panel open, the panel host is also notified.
        /// Returns nothing, since no caller reads a return value.
        pub fn do_panel_command_gui(&self, cmd: u32) {
            let panel_button = |child: u32| -> Option<WinRef> {
                let main = self.main_panel.borrow().clone().expect("+0x280 (not checked)");
                main.get_child_as_recursive(child, av_win::ids::IID_IGZWINBTN)
                    .filter(|w| av_win::controls::btn::as_btn(&**w).is_some())
            };
            let btn_on = |w: &WinRef| -> bool {
                use av_win::controls::btn::WinBtnInterface;
                av_win::controls::btn::as_btn(&**w).expect("cIGZWinBtn").get_btn_flag(1)
            };
            let established = || ctx().city().get_established();
            let (panel_id, is_on): (i32, bool) = match cmd {
                CMD_PANEL_1 => {
                    let l48 = panel_button((-913_785_735i32).cast_unsigned());
                    let mut is_on = false;
                    if let Some(b) = &l48
                        && btn_on(b)
                    {
                        is_on = true;
                        if !established() && !self.do_establish_city_dialog() {
                            use av_win::controls::btn::WinBtnInterface;
                            av_win::controls::btn::as_btn(&**b).expect("cIGZWinBtn").set_btn_flag(1, false);
                            return;
                        }
                    }
                    (1, is_on)
                }
                CMD_PANEL_3 => {
                    let l48 = panel_button((-1_987_527_532i32).cast_unsigned());
                    (3, l48.as_ref().is_some_and(btn_on))
                }
                CMD_PANEL_0_OR_4 => {
                    let l48 = panel_button(696_827_013);
                    let is_on = l48.as_ref().is_some_and(btn_on);
                    let kb = WinInterface::get_keyboard(self).expect("+0x28 cRZKeyboard (not checked)");
                    let panel_id = if kb.is_key_down_now(16) && kb.is_key_down_now(17) {
                        let alt = kb.is_key_down_now(18);
                        if self.flag_1c9() && alt { 0 } else { i32::from(established()) << 2 }
                    } else {
                        i32::from(established()) << 2
                    };
                    (panel_id, is_on)
                }
                CMD_PANEL_2 => {
                    let l48 = panel_button(1_233_697_898);
                    (2, l48.as_ref().is_some_and(btn_on))
                }
                _ => return,
            };
            self.close_secondary_menu();
            if is_on {
                let shown_panel = self.o2c.current_panel.get();
                if shown_panel != -1 {
                    self.hide_panel(shown_panel.cast_unsigned());
                    let cur = self.o2c.current_panel.get();
                    let toggle_button =
                        if (0..=4).contains(&cur) { PANEL_BUTTONS[cur.wrap::<usize>()] } else { u32::MAX };
                    let main = self.main_panel.borrow().clone().expect("+0x280 (not checked)");
                    av_win::controls::utils::set_button_toggle_state(&*main, toggle_button, false);
                }
                self.o2c.current_panel.set(panel_id);
                self.show_panel(panel_id.cast_unsigned());
            } else if panel_id == self.o2c.current_panel.get() {
                self.o2c.current_panel.set(-1);
                self.hide_panel(panel_id.cast_unsigned());
            }
            if !self.my_sim_panel_shown() && !self.advisor_window_shown() && !self.panel4_shown() {
                return;
            }
            self.panel_host.borrow().clone().expect("+0x450 (not checked)").f38();
        }

        /// Shows the confirmation dialog; any answer other than 'yes' is returned as is. On 'yes', disables the main-panel button 1233697898, hides panel 4 if it is shown, and pushes a new city-obliteration input control as the current view input control. Returns that control's release result.
        pub fn obliterate_city(&self) -> u32 {
            let answer = do_scripted_modal_dialog(OBLITERATE_DIALOG, OBLITERATE_DIALOG_ID);
            if answer != OBLITERATE_DIALOG_YES {
                return answer;
            }
            set_window_enabled(self.main_panel.borrow().as_ref(), OBLITERATE_DISABLED_BUTTON, false);
            if self.o2c.current_panel.get() == 4 {
                self.hide_panel(4);
            }
            let control = new_obliterate_city();
            tool_add_ref(&control);
            self.set_current_view_input_control(Some(&control), 2);
            tool_release(&control)
        }

        // ---- R-O2-02d ----

        /// The condition the minimize-UI and panel-command paths test before calling the panel host:
        /// `my_sim_panel_shown`, `advisor_window_shown` or `panel4_shown`.
        fn any_side_panel_up(&self) -> bool {
            self.my_sim_panel_shown() || self.advisor_window_shown() || self.panel4_shown()
        }

        /// Shows or hides the main UI. `v3` is the main panel's visibility, and the early exits return it.
        /// Showing (when `minimize` is false, and only when hidden) shows the main panel, the active side panel when set, and the other window; it hides the other window's counterpart and, when a side panel is up, notifies the panel host.
        /// Minimizing (only when visible) does the reverse: hides the main panel and the side panel, closes the secondary menu, and swaps the two windows' visibility.
        /// Both paths end by setting window visibility and return that result. The main panel, the other window and the panel host are not null-checked.
        pub fn minimize_ui(&self, minimize: bool) -> bool {
            let main = self.main_panel.borrow().clone().expect("+0x280 (not checked)");
            let was_visible = main.is_visible();
            let f290 = || self.o2a.window_290.borrow().clone().expect("+0x290 (not checked)");
            let host = || self.panel_host.borrow().clone().expect("+0x450 (not checked)");
            let now_visible = if minimize {
                if !was_visible {
                    return was_visible;
                }
                main.hide_window();
                let p = self.o2c.current_panel.get();
                if p != -1 {
                    self.hide_panel(p.cast_unsigned());
                }
                host().f40();
                self.close_secondary_menu();
                let w470 = self.o2a.window_470.borrow().clone();
                if let Some(w) = w470 {
                    w.hide_window();
                }
                f290().show_window();
                false
            } else {
                if was_visible {
                    return was_visible;
                }
                main.show_window();
                let p = self.o2c.current_panel.get();
                if p != -1 {
                    self.show_panel(p.cast_unsigned());
                }
                let w470 = self.o2a.window_470.borrow().clone();
                if let Some(w) = w470 {
                    w.show_window();
                }
                if self.any_side_panel_up() {
                    host().f38();
                }
                f290().hide_window();
                true
            };
            av_win::controls::utils::set_window_visible(self, MINIMIZE_UI_WINDOW, now_visible, false)
        }

        /// Projects the 3D point onto viewport coordinates in place, then updates the cursor text positions with x and y truncated to int. Only runs when the view utilities are present.
        pub fn set_cursor_text_position_3d(&self, p: &[f32; 3]) {
            let mut l40 = *p;
            let Some(vu) = view_utilities() else { return };
            vu.project_point_to_viewport_coordinates_2d(&mut l40);
            self.update_cursor_text_positions(l40[0].trunc_sat::<i32>(), l40[1].trunc_sat::<i32>());
        }

        /// The tail of the network-tool cases: only in an established city (`SL::spCity`,
        /// not checked), a new network tool for the type set as current (op 2).
        fn pc_network_tool(&self, ty: u32) {
            if !established_city() {
                return;
            }
            self.pc_push_control(&new_view_input_control_network_tool(ty), 2);
        }

        /// Adds a reference to the control, sets it as the current view input control with op, then
        /// releases the control.
        fn pc_push_control(&self, c: &Rc<dyn ViewInputControlInterface>, op: u32) {
            tool_add_ref(c);
            self.set_current_view_input_control(Some(c), op);
            tool_release(c);
        }

        /// The main-panel toggle buttons (ids 1233697898.. and the four panels):
        /// `get_child_as_recursive` finds the child button (IID 0x8810, the button interface) of
        /// the main panel (not checked); a found button toggles: if its button flag 1 is on, toggle
        /// it off, else toggle it on.
        fn pc_toggle_button(&self, id: u32) {
            use av_win::controls::btn::WinBtnInterface;
            let main = self.main_panel.borrow().clone().expect("+0x280 (not checked)");
            let Some(w) = main.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN) else { return };
            let b = av_win::controls::btn::as_btn(&*w).expect("cIGZWinBtn");
            if b.get_btn_flag(1) {
                b.toggle_off();
            } else {
                b.toggle_on();
            }
        }

        /// The keyboard-scroll cases: nothing while a key direction (`key_scroll_x` /
        /// `key_scroll_y`) is held;
        /// else one of them set and the scroll velocity recalculated.
        fn pc_key_scroll(&self, x: i32, y: i32) {
            if self.key_scroll_x.get() != 0 || self.key_scroll_y.get() != 0 {
                return;
            }
            if x != 0 {
                self.key_scroll_x.set(x);
            }
            if y != 0 {
                self.key_scroll_y.set(y);
            }
            self.recalc_scroll_velocity();
        }

        /// The arrow-scroll cases: with no key direction held, the camera (`camera`, not checked)
        /// scrolls the viewport angle by `angle` with a factor of 1.0.
        fn pc_camera_scroll(&self, angle: f32) {
            if self.key_scroll_x.get() != 0 || self.key_scroll_y.get() != 0 {
                return;
            }
            self.camera.borrow().clone().expect("+0x180 (not checked)").scroll_by_viewport_angle(angle, 1.0);
        }

        /// The simulator speed cases (`simulator`, null: nothing): `set_sim_speed`, resume when
        /// paused, then update the speed buttons.
        fn pc_sim_speed(&self, speed: i32) {
            let Some(sim) = self.simulator.borrow().clone() else { return };
            sim.set_sim_speed(speed);
            if sim.is_paused() {
                sim.resume();
            }
            self.update_speed_buttons();
        }

        /// The command switch for the 3D view, covering key accelerator and menu commands. Always returns false. Each object created here is reference-counted and released at the end.
        pub fn process_command(
            &self,
            cmd: u32,
            params: &dyn av_iface::CommandParameterSetInterface,
            _out: &dyn av_iface::CommandParameterSetInterface,
        ) -> bool {
            let param_bool = |i: u32| params.index(i).expect("parameter (not checked)").get_val_bool_2();
            let app = || ctx().sc4();
            // The catalog-item cases (label L10000000000): InvokeCatalogItemCommand when the id
            // is not 0.
            let catalog = |id: u32| {
                if id != 0 {
                    self.invoke_catalog_item_command(PC_CATALOG_ITEM_COMMAND, id, false);
                }
            };
            match cmd.cast_signed() {
                714383435 => {
                    self.toggle_contour_display();
                }
                1788042717 => catalog(1787442575),
                1788042408 => self.pc_toggle_button(1233697898),
                1788042292 => self.pc_toggle_button(696827013),
                1788042411 => self.pc_toggle_button((-1987527532i32).cast_unsigned()),
                1788042404 => self.pc_toggle_button((-913785735i32).cast_unsigned()),
                1788042806 | 1788042807 => {
                    let save_flag = param_bool(0);
                    let skip_confirm = if cmd.cast_signed() == 1788042807 { true } else { is_key_down_now_static(18) };
                    app().request_save_city(!save_flag, skip_confirm);
                }
                714375788 | 714375789 | 714375791 | 714375792 | 714375793 => {}
                1788042513 => {
                    self.invoke_zoning_tool(4);
                }
                1788042487 => {
                    self.invoke_zoning_tool(1);
                }
                1788042507 => {
                    self.invoke_zoning_tool(2);
                }
                1788042510 => {
                    self.invoke_zoning_tool(3);
                }
                1788042519 => {
                    self.invoke_zoning_tool(5);
                }
                1788042522 => {
                    self.invoke_zoning_tool(6);
                }
                1788042525 => {
                    self.invoke_zoning_tool(7);
                }
                1788042533 => {
                    self.invoke_zoning_tool(8);
                }
                1788042539 => {
                    self.invoke_zoning_tool(9);
                }
                1788042536 => {
                    self.invoke_zoning_tool(14);
                }
                1788042542 => {
                    self.invoke_zoning_tool(0);
                }
                1788042785 => self.do_day_night_menu((-902444168i32).cast_unsigned()),
                1788042782 => self.do_day_night_menu((-902444170i32).cast_unsigned()),
                1788042791 => self.do_day_night_menu((-902444172i32).cast_unsigned()),
                1788042461 => self.pc_key_scroll(0, -1),
                1788042466 => self.pc_key_scroll(0, 1),
                1788042456 => self.pc_key_scroll(-1, 0),
                1788042464 => self.pc_key_scroll(1, 0),
                714375787 | 714375790 | 714375794 | 714375797 => {
                    self.key_scroll_x.set(0);
                    self.key_scroll_y.set(0);
                    self.recalc_scroll_velocity();
                }
                1273010423 => self.pc_network_tool(10),
                1802702712 => self.pc_network_tool(6),
                1788042731 => self.pc_network_tool(5),
                1788042688 => self.pc_network_tool(0),
                729409323 => self.pc_network_tool(8),
                1809881338 => self.pc_network_tool(11),
                1788042714 => self.pc_network_tool(1),
                1788042734 => self.pc_network_tool(4),
                1788042690 => self.pc_network_tool(3),
                1788042693 => self.pc_network_tool(2),
                1788042723 => self.pc_network_tool(7),
                1273010429 => self.pc_network_tool(12),
                -1948215052 => self.pc_network_tool(9),
                -1412567535 => self.pc_push_control(&new_view_input_control_sign_label_demolish(), 2),
                -1945432506 | -334819734 => {
                    let mode = if cmd.cast_signed() == -334819734 { 6 } else { 5 };
                    self.pc_push_control(&new_view_input_control_dispatch(mode), 2);
                }
                1788042553 | -896311875 => {
                    if established_city() {
                        let mode = u32::from(cmd.cast_signed() != -896311875);
                        self.pc_push_control(&new_view_input_control_dispatch(mode), 2);
                    }
                }
                1788042797 => {
                    // Creates the video preferences window proc, shows it as a modal dialog, then sets focus back on the view and releases it.
                    let p = av_ui::video_preferences::VideoPreferencesWinProc::new();
                    p.add_ref();
                    p.show_dialog(0);
                    p.do_modal_win();
                    self.set_focus_self();
                    p.release();
                }
                1788042804 => {
                    // Creates the audio preferences window proc, shows it as a modal dialog, then sets focus back on the view and releases it.
                    let p = av_audio::audio_preferences::AudioPreferencesWinProc::new();
                    p.add_ref();
                    p.show_dialog();
                    p.do_modal_win();
                    self.set_focus_self();
                    p.release();
                }
                1788042794 => {
                    // Creates the game preferences window proc, shows it as a modal dialog, then sets focus back on the view and releases it.
                    let p = av_ui::game_preferences::GamePreferencesWinProc::new();
                    p.add_ref();
                    p.show_dialog(0);
                    p.do_modal_win();
                    self.set_focus_self();
                    p.release();
                }
                714376447 => self.pc_camera_scroll(0.0),
                714376459 => self.pc_camera_scroll(1.5707964),
                714376434 => self.pc_camera_scroll(4.712389),
                714376410 => self.pc_camera_scroll(3.1415927),
                738070677 => catalog(194424420),
                1788042772 => catalog((-1982002866i32).cast_unsigned()),
                1788042746 => catalog((-1445126580i32).cast_unsigned()),
                1788042762 => catalog(707212704),
                1788042737 => catalog(1776173675),
                1788042740 => catalog(16777221),
                1788042697 => catalog(83886081),
                1788042719 => catalog(1782076884),
                1788042726 => catalog(83886082),
                738070985 => catalog(1269807775),
                1788042749 => catalog(16777223),
                1788042769 => catalog(1244329025),
                1788042765 => catalog((-366528409i32).cast_unsigned()),
                738069482 => catalog(1807303383),
                1788042775 => catalog(1244146129),
                1788042743 => catalog(16777219),
                -331447560 => {
                    let v = params.index(0).expect("parameter (not checked)");
                    // SAFETY: `as_uint32` points into the variant, alive in `v`.
                    let id = unsafe { *v.as_uint32() };
                    catalog(id);
                }
                194512263 => self.pc_push_control(&new_view_input_control_label_tool(), 2),
                194512257 => self.pc_push_control(&new_view_input_control_sign_tool(), 2),
                1788302317 => {
                    if self.all_rewards_flag_1c8()
                        && let Some(atm) = sl_atm()
                    {
                        atm.step_animation_system();
                    }
                }
                1788302314 => {
                    if self.all_rewards_flag_1c8()
                        && let Some(atm) = sl_atm()
                    {
                        let paused = sl_atm().expect("SL::ATM()").is_animation_system_paused();
                        atm.pause_animation_system(!paused);
                    }
                }
                1788042483 | 1788042484 | 1788042550 => {
                    if !established_city() {
                        return false;
                    }
                    let mut speed_flag = self.get_current_view_input_control();
                    if let Some(c) = &speed_flag
                        && !c.should_stack()
                    {
                        self.remove_current_view_input_control(false);
                        speed_flag = self.get_current_view_input_control();
                    }
                    let (id, ctrl): (u32, fn() -> Rc<dyn ViewInputControlInterface>) = match cmd.cast_signed() {
                        1788042550 => (1188935153, new_view_input_control_demolish),
                        1788042484 => ((-944794993i32).cast_unsigned(), || new_view_input_control_query(1, 50)),
                        _ => ((-944794994i32).cast_unsigned(), || new_view_input_control_query(0, 50)),
                    };
                    if speed_flag.as_ref().is_some_and(|c| c.get_id() == id) {
                        return false;
                    }
                    self.pc_push_control(&ctrl(), 0);
                }
                1788042827 => {
                    let me: WinRef = self.me.upgrade().expect("this");
                    av_ui::win_snapshot::WinSnapshotTaker::create_win_snapshot_taker(&me, 0);
                }
                1788042469 => {
                    let mut l64 = [0.0f32; 3];
                    let me: WinRef = self.me.upgrade().expect("this");
                    let wm = av_win::services::wm().expect("RZ::WM() (not checked)");
                    let (x, y) = wm.get_cursor_relative_position(&me);
                    let r = self.renderer.borrow().clone().expect("+0x188 (not checked)");
                    if !r.pick_terrain_screen(x, y, &mut l64, false, true) {
                        return false;
                    }
                    self.camera.borrow().clone().expect("+0x180 (not checked)").set_view_target_position(l64);
                }
                1788042472 => {
                    let Some(ms2) = sl_ms2() else { return false };
                    let m = new_message();
                    m.set_type(PC_MESSAGE_662344548);
                    let m: MessageRef = m;
                    ms2.message_post(&m, false);
                }
                1788042481 => {
                    if !self.view_input_controls.borrow().is_empty() {
                        self.remove_all_view_input_controls(false);
                    } else if self.tertiary_menu.borrow().is_some() {
                        self.close_tertiary_menu();
                    } else if self.secondary_menu.borrow().is_some() {
                        self.close_secondary_menu();
                    }
                }
                1788042815 => {
                    let main = self.main_panel.borrow().clone().expect("+0x280 (not checked)");
                    let ctrl_held = main.is_visible();
                    self.minimize_ui(ctrl_held);
                }
                1788042809 => {
                    let target_id = param_bool(0);
                    app().request_go_to_region_view(!target_id);
                }
                1788042812 => {
                    if !with_utility_services(av_lib::utility::get_popup_modal_dialogs_safe) {
                        return false;
                    }
                    let sim_flag = param_bool(0);
                    let param_value = param_bool(1);
                    app().request_quit(!sim_flag, param_value);
                }
                714384822 => {
                    if established_city() {
                        self.obliterate_city();
                    }
                }
                1789525585 => {
                    let p = crate::app_statics::preferences().expect("SL::spPreferences (not checked)");
                    let v = p.u8_at(PREF_3850);
                    p.set_u8(PREF_3850, u8::from(v == 0));
                }
                1805125002 => {
                    let pd = || ctx().prop_developer();
                    if let Some(c) = self.get_current_view_input_control() {
                        let id = c.get_id().cast_signed();
                        if pd().are_signs_and_labels_visible() && matches!(id, -1958943722 | -875784066 | -1957894752) {
                            self.remove_all_view_input_controls(false);
                        }
                    }
                    pd().toggle_signs_and_labels();
                }
                -894292892 => {
                    self.add_win_animation_recorder(true);
                }
                734778865 => {
                    self.set_zoom(5);
                }
                1788042436 => {
                    self.set_zoom(3);
                }
                1788042434 => {
                    self.set_zoom(2);
                }
                1788042431 => {
                    self.set_zoom(1);
                }
                1788042429 => {
                    self.set_zoom(0);
                }
                1788042439 => {
                    self.set_zoom(4);
                }
                1788042441 => {
                    self.rotate_left();
                }
                1788042444 => {
                    self.rotate_right();
                }
                1788042423 => {
                    self.zoom_in();
                }
                1788042426 => {
                    self.zoom_out();
                }
                1788055968 => {
                    let r = self.renderer.borrow().clone();
                    if let Some(r) = r {
                        r.force_full_redraw();
                    }
                }
                1788042821 => self.show_snapshot_album_for_city(),
                1788042418 => self.pc_sim_speed(1),
                1788042416 => self.pc_sim_speed(0),
                1788042421 => self.pc_sim_speed(2),
                1788042413 => {
                    let Some(sim) = self.simulator.borrow().clone() else { return false };
                    if sim.is_paused() {
                        sim.resume();
                    } else {
                        sim.pause();
                    }
                }
                _ => {}
            }
            false
        }

        /// Gives this window focus through the window manager.
        fn set_focus_self(&self) {
            let me: WinRef = self.me.upgrade().expect("this");
            av_win::services::wm().expect("RZ::WM()").set_focus(Some(&me));
        }

        /// Shows the snapshot album for the current city. Saves the window manager's modal state, goes to the city's album, runs it modally, releases the album, then restores the saved modal state if it is still valid.
        /// The album is opened through the UI module's `ShowSnapshotAlbum`, which returns an `Rc<SnapshotAlbumWinProc>`.
        fn show_snapshot_album_for_city(&self) {
            let me: WinRef = self.me.upgrade().expect("this");
            let Some(album) = av_ui::win_snapshot::WinSnapshotTaker::show_snapshot_album(true, true, Some(&me), None)
            else {
                return;
            };
            let wm = av_win::services::wm().expect("RZ::WM()");
            let focus = wm.get_focus();
            album.go_to_album_for_current_city(false);
            album.do_modal_win();
            album.release();
            if wm.is_window_valid(focus.as_ref()) {
                wm.set_focus(focus.as_ref());
            }
        }

        /// Closes any open tertiary menu (and stops if it was this id). Sizes the catalog to at most 8 items, or 6 when the view is under 601 high, and places the callout and the tertiary menu frame (id 0x8a6e61e0) next to the anchor's child. Places the catalog (id 0x8a2cad8b) in its content rect and runs the tutorial's catalog handler.
        /// Sets the state's scroll and selection. With no tutorial handling and a selected item, runs that item's command if its view level is the current one; otherwise the selection is cleared.
        pub fn invoke_tertiary_menu_catalog(
            &self,
            id: u32,
            anchor: Option<&WinRef>,
            anchor_child: u32,
            catalog: &Rc<dyn av_iface::WinCatalogViewInterface>,
            image: u32,
            state: Option<Rc<CatalogState>>,
        ) {
            let open = self.tertiary_menu_id();
            if open != 0 {
                self.close_tertiary_menu();
                if open == id {
                    return;
                }
            }
            let me: WinRef = self.me.upgrade().expect("this");
            catalog.set_item_size(44, 44, 5);
            catalog.as_igz_win().expect("AsIGZWin").set_notification_target(Some(&me));
            let n = catalog.get_item_count().cast_unsigned();
            let n = if n != 0 { n } else { 1 };
            let capped_count = n.min(8);
            let view_h = WinInterface::get_h(self);
            let small_count = capped_count.min(6);
            let size = catalog.calc_preferred_size(if view_h < 601 { small_count } else { capped_count });
            let _callout = self.catalog_callout(&**catalog);
            self.remove_all_view_input_controls(false);
            let anchor = anchor.expect("cIGZWin* (not checked)");
            let child = anchor.get_child_window_from_id(anchor_child).expect("GetChildWindowFromID (not checked)");
            let anchor_l = anchor.get_l();
            let child_l = child.get_l();
            let child_w = child.get_w();
            let anchor_t = anchor.get_t();
            let child_t = child.get_t();
            let child_h = child.get_h();
            let main_t = self.main_panel.borrow().clone().expect("+0x280 (not checked)").get_t();
            let key = PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x46a0_06b0, instance_id: image };
            let buf = ::av_lib::sl_buffer::SLBuffer::from_key(&key, 1, false);
            let frame = ::av_ui::win_catalog_view::WinTertiaryMenuFrame::new();
            use av_iface::WinTertiaryMenuFrameInterface;
            let fw: WinRef = frame.as_igz_win().expect("AsIGZWin");
            fw.set_id((-1_972_477_472i32).cast_unsigned());
            WinInterface::child_add(self, &fw);
            frame.set_background_image(buf.buffer.as_ref(), 53, 25, 80, 53, 4, 27, 29);
            let x = child_l.wrapping_add(anchor_l).wrapping_add(child_w / 2);
            let y = (child_h / 2).wrapping_add(child_t.wrapping_add(anchor_t));
            frame.position_frame(size.x, size.y, x, y, 10, main_t.wrapping_sub(10));
            fw.pull_to_front();
            fw.show_window();
            *self.tertiary_menu.borrow_mut() = Some(fw.clone());
            self.put_tertiary_menu_id(id);
            let mut r = IntRect::default();
            frame.get_content_rect(&mut r);
            let cw = catalog.as_igz_win().expect("AsIGZWin");
            cw.set_area_rect(&r);
            cw.set_id((-1_976_783_477i32).cast_unsigned());
            fw.child_add(&cw);
            fw.set_notification_target(Some(&cw));
            let handled = catalog_tutorial(catalog);
            let shown = state.clone();
            *self.catalog_state.borrow_mut() = state;
            if let Some(st) = &shown {
                catalog.set_scroll_position(st.scroll_position.get());
                catalog.set_selected_item_by_id(st.selected_item.get().cast_unsigned());
                if !handled && st.selected_item.get() != 0 {
                    let item = catalog.get_selected_item().expect("GetSelectedItem (not checked)");
                    let ty = item.get_item_type().cast_unsigned();
                    let item_id = item.get_item_id().cast_unsigned();
                    if item.get_enabled() {
                        let level: i32 = if ty == 1_244_341_351 {
                            if item_id == 697_497_388 {
                                3
                            } else if item_id == 697_448_383 {
                                2
                            } else {
                                1
                            }
                        } else {
                            1
                        };
                        if level == self.current_view_level().cast_signed() {
                            self.invoke_catalog_item_command(ty, item_id, false);
                        } else {
                            catalog.set_selected_item_by_id(0);
                        }
                    } else {
                        catalog.set_selected_item_by_id(0);
                    }
                }
            }
        }
    }

    // ---- R-O2-02b: the menus, the catalog views, the speed buttons -------------------------

    /// Members of View3DWin the R-O2-02b methods use (offsets in the docs).
    #[derive(Default)]
    pub struct O2bMembers {
        /// Catalog state of each menu (8 bytes each, zeroed at construction). The zoning, utilities, transport and landscape menus each have a block here; the building catalog states are kept in their own field.
        pub catalog_states: RefCell<std::collections::BTreeMap<usize, Rc<CatalogState>>>,
        /// The mayor-rating bar row that is computed after the city is set up and read by the
        /// mayor-rating bar update.
        pub mayor_rating_row: Cell<i32>,
        /// The position of the rating arrow, set after the city is set up.
        pub arrow_x: Cell<i32>,
        pub arrow_y: Cell<i32>,
    }

    /// Updates the three speed buttons against their speed values 0, 1 and 2 from the trend bar's table.
    pub const SPEED_BUTTONS: [(u32, i32); 3] = [(0x6a4f_bb31, 0), (0x4a4f_bb60, 1), (0x8998_bbdf, 2)];
    /// Disables the main-panel window and untoggles its button when the city is obliterated.
    pub const ID_CITY_OBLITERATED_DISABLE: u32 = 1_233_697_898;
    pub const ID_CITY_OBLITERATED_BUTTON: u32 = 696_827_013;
    /// The CSI button of the vehicle menu.
    pub const ID_CSI_BUTTON: u32 = 0xebfa_c720;
    /// `DoVehicleMenu`: `SL::spAdvisorSystem->GetAdvisor(30)`, the interface lookup 0x0bf61276.
    pub const MY_STREET_SIM_ADVISOR: i32 = 30;

    /// Which of the catalog views of the original.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum CatalogKind {
        /// Landscape catalog view.
        Landscape,
        /// Flora catalog view.
        Flora,
        /// Zone catalog view.
        Zone,
    }

    /// Creates the catalog view for the group, then invokes the tertiary menu with that view and image. Returns (group, tertiary id, image).
    /// Constants per kind: landscape uses group 0x6a01fc2a, delta 0 and image 0x14215ed0; flora uses group 0xe83e0437, delta 0xea5ada53 and image 0x14215ed0; zone uses group 0x2a3858e4, delta 0x8a3f003f and image 0x14215ed1.
    pub fn catalog_view_call(kind: CatalogKind, base_id: u32) -> (u32, u32, u32) {
        match kind {
            CatalogKind::Landscape => (0x6a01_fc2a, base_id, 0x1421_5ed0),
            CatalogKind::Flora => (0xe83e_0437, base_id.wrapping_add(0xea5a_da53), 0x1421_5ed0),
            CatalogKind::Zone => (0x2a38_58e4, base_id.wrapping_add(0x8a3f_003f), 0x1421_5ed1),
        }
    }

    /// One call a menu case makes, in the original's order.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum MenuStep {
        CloseSecondary,
        CloseTertiary,
        /// Opens a secondary menu with the given instance, id and alignment.
        Secondary {
            instance: u32,
            id: u32,
            align: u32,
        },
        /// Do*CatalogView(win, a3, a4, a5, this + state)
        Catalog {
            kind: CatalogKind,
            a3: u32,
            a4: u32,
            a5: u32,
            state: usize,
        },
        /// Runs a global terrain tool.
        GlobalTerrainTool(i32),
        /// Invokes a landscape tool with the given brush and no extra flag.
        LandscapeTool(u32),
        /// Applies a default terrain brush; the flag is passed through.
        DefaultBrush(i32, bool),
        /// Reconciles the edges with neighboring cities with arguments 1, 1, 1, on the terrain
        /// service (`SL::spTerrain`, checked).
        ReconcileEdges,
        /// Invokes a zoning tool of the given type.
        ZoningTool(u32),
    }

    /// The steps for each landscape menu button id. Every id is distinct. The global terrain tools 5, 6, 3 and 4 are selected by a jump table.
    pub fn landscape_menu_steps(id: u32) -> Vec<MenuStep> {
        use MenuStep::{
            Catalog, CloseSecondary, CloseTertiary, DefaultBrush, GlobalTerrainTool, LandscapeTool, ReconcileEdges,
            Secondary,
        };
        let cat = |kind, a4, a5, state| Catalog { kind, a3: id, a4, a5, state };
        match id {
            0x0aa4_4502 => vec![GlobalTerrainTool(5)],
            0x0aa4_4503 => vec![GlobalTerrainTool(6)],
            0x0aa4_4504 => vec![GlobalTerrainTool(3)],
            0x0aa4_4505 => vec![GlobalTerrainTool(4)],
            0x1522_31f3 => vec![cat(CatalogKind::Landscape, 0xea33_d694, 0x4a2b_2462, 0x418)],
            0x2992_3215 => vec![cat(CatalogKind::Landscape, 0x8a31_43b7, 0x4a2b_2462, 0x428)],
            0x6a3d_638c => vec![cat(CatalogKind::Landscape, 0x8a3f_131b, 0x4a2b_2462, 0x420)],
            0xc992_31da => vec![cat(CatalogKind::Landscape, 0x6a33_d682, 0x4a2b_2462, 0x410)],
            0x4a22_ea06 => vec![cat(CatalogKind::Flora, 0x8a26_02bb, 0xea5a_d08d, 0x438)],
            0x49e9_5d2b => vec![Secondary { instance: 0xe992_3283, id: 0x4992_3239, align: id }],
            0x8991_ee08 => vec![Secondary { instance: 0x0992_3283, id: 0x4992_3239, align: id }],
            0x8a32_dddb | 0x36 => vec![Secondary { instance: 0xaaa4_4448, id: 0xca35_cbed, align: id }],
            0x4a32_ddc7 => vec![CloseTertiary, LandscapeTool(0x0a33_e37b)],
            0xea32_ddbb => vec![CloseTertiary, LandscapeTool(0xea33_e2fd)],
            0xea32_dde5 => vec![CloseTertiary, LandscapeTool(0x4a52_4342)],
            0x4a55_1a6b => vec![CloseSecondary, ReconcileEdges],
            // Both ids close the tertiary menu and apply default terrain brush 6. The flag is set only for the first id.
            0x8992_31e6 | 0x0a32_ddd2 => vec![CloseTertiary, DefaultBrush(6, id == 0x8992_31e6)],
            _ => vec![],
        }
    }

    /// The steps for each zoning menu button id.
    pub fn zoning_menu_steps(id: u32) -> Vec<MenuStep> {
        use MenuStep::{Catalog, Secondary, ZoningTool};
        let cat = |a4: i32, state| Catalog {
            kind: CatalogKind::Zone,
            a3: id,
            a4: a4.cast_unsigned(),
            a5: 1_244_341_350,
            state,
        };
        match id.cast_signed() {
            160_558_611 => {
                vec![Secondary { instance: (-376_137_418i32).cast_unsigned(), id: 1_771_189_369, align: id }]
            }
            -912_740_608 => vec![cat(-1_975_577_342, 0x388)],
            48 => vec![ZoningTool(0)],
            697_436_313 => vec![cat(-1_975_577_339, 0x378)],
            -1_449_611_454 => vec![cat(-1_975_577_380, 0x380)],
            _ => vec![],
        }
    }

    /// The building menu a DoTransportMenu/DoUtilitiesMenu case opens:
    /// CreateBuildingMenu(menu, &a, &b, a5, a6), then InvokeTertiaryMenu(id, win, id, view,
    /// image, this + state) (state 0 is a null `CatalogState`*).
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct BuildingMenuCall {
        pub menu: u32,
        pub a: std::collections::BTreeSet<u32>,
        pub b: std::collections::BTreeSet<u32>,
        pub a5: u32,
        pub a6: i32,
        pub image: u32,
        pub state: usize,
    }

    /// Every transport menu id opens a building menu. An unknown id opens one with empty sets, zero and no state.
    /// The `transport_menu_extra_groups` rule adds groups to the menus its items name.
    pub fn transport_menu_call(id: u32) -> BuildingMenuCall {
        let (a, state, a5): (&[u32], usize, u32) = match id {
            1_771_683_670 => (&[], 0x3e0, 16384),
            728_960_091 => (&[], 0, 16384),
            3_918_673_075 => (&[5384], 0x400, 0),
            2_844_931_238 => (&[5401], 0x408, 0),
            697_448_383 => (&[4874], 0x3f8, 16386),
            41 => (&[4864], 0x3f0, 16385),
            49 => (&[], 0x3e8, 16389),
            _ => (&[], 0, 0),
        };
        let mut a: std::collections::BTreeSet<u32> = a.iter().copied().collect();
        // The `transport_menu_extra_groups` rule: each extra group joins the menus whose id its items name.
        framework::extension::rules::with_current(|rules| {
            a.extend(rules.transport_menu_extra_groups.iter().filter(|g| g.items.contains(&id)).map(|g| g.id));
        });
        BuildingMenuCall {
            menu: 129_883_932,
            a,
            b: std::collections::BTreeSet::default(),
            a5,
            a6: -1,
            image: 337_731_282,
            state,
        }
    }

    /// Returns the building menu for utilities ids 53, 57 and 64. Only id 53 asks whether the ordinance is on, via `ordinance`. Other ids return nothing; id 50 is the network tool.
    pub fn utilities_menu_call(id: u32, ordinance: impl FnOnce() -> bool) -> Option<BuildingMenuCall> {
        let (a, b, a5, a6, state): (Vec<u32>, Vec<u32>, u32, i32, usize) = match id {
            53 => {
                let mut b = vec![5122];
                if ordinance() {
                    b.push(1_785_008_126);
                }
                (vec![5120], b, 16387, -1, 0x3c8)
            }
            57 => (vec![5121], vec![], 16388, -1, 0x3d0),
            64 => (vec![5122], vec![5121], 0, 709_482_442, 0x3d8),
            _ => return None,
        };
        Some(BuildingMenuCall {
            menu: 3_369_847_994,
            a: a.into_iter().collect(),
            b: b.into_iter().collect(),
            a5,
            a6,
            image: 337_731_283,
            state,
        })
    }

    /// The ordinance id asked of the ordinance simulator (`spOrdinanceSim`) in case 53.
    pub const UTILITIES_ORDINANCE: u32 = 0xe0d0_722e;

    /// Vehicle menu cases: ids 0xebfac717 through 0xebfac720 are dispatched by a jump table, and only 717 to 720 do anything. Also handles 0xebf9e342 and 0xabb27a7a.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum VehicleCase {
        /// DoEarnedVehicleCatalogView(win, id, manager, null): 0 vehicle, 1 aircraft, 2 watercraft
        Earned(usize),
        CsiMenu,
        CsiToggle,
        MyStreetSim,
        Nothing,
    }

    pub fn vehicle_menu_case(id: u32) -> VehicleCase {
        match id {
            0xebfa_c717 => VehicleCase::Earned(0),
            0xebfa_c718 => VehicleCase::Earned(1),
            0xebfa_c719 => VehicleCase::Earned(2),
            0xebfa_c720 => VehicleCase::CsiToggle,
            0xabb2_7a7a => VehicleCase::CsiMenu,
            0xebf9_e342 => VehicleCase::MyStreetSim,
            _ => VehicleCase::Nothing,
        }
    }

    impl View3DWin {
        /// The `CatalogState` at `this + off` (0 = a null pointer).
        pub fn catalog_state_at(&self, off: usize) -> Option<Rc<CatalogState>> {
            if off == 0 {
                return None;
            }
            if (0x390..=0x3b8).contains(&off) {
                return Some(self.o2c.building_catalog_states[(off - 0x390) / 8].clone());
            }
            Some(self.o2b.catalog_states.borrow_mut().entry(off).or_default().clone())
        }

        /// Runs the steps of a menu case.
        fn run_menu_steps(&self, win: Option<&WinRef>, steps: Vec<MenuStep>) {
            for s in steps {
                match s {
                    MenuStep::CloseSecondary => self.close_secondary_menu(),
                    MenuStep::CloseTertiary => self.close_tertiary_menu(),
                    MenuStep::Secondary { instance, id, align } => self.invoke_secondary_menu(instance, id, win, align),
                    MenuStep::Catalog { kind, a3, a4, a5, state } => {
                        let st = self.catalog_state_at(state);
                        match kind {
                            CatalogKind::Landscape => self.do_landscape_catalog_view(win, a3, a4, a5, st),
                            CatalogKind::Flora => self.do_flora_catalog_view(win, a3, a4, a5, st),
                            CatalogKind::Zone => self.do_zone_catalog_view(win, a3, a4, a5, st),
                        }
                    }
                    MenuStep::GlobalTerrainTool(t) => self.run_global_terrain_tool(t),
                    MenuStep::LandscapeTool(b) => self.invoke_landscape_tool(b, false),
                    MenuStep::DefaultBrush(b, f) => self.apply_default_terrain_brush(b, f),
                    MenuStep::ReconcileEdges => {
                        if let Some(t) = ctx().try_terrain() {
                            t.reconcile_edges_with_neighboring_cities(true, true, true);
                        }
                    }
                    MenuStep::ZoningTool(z) => {
                        self.invoke_zoning_tool(z);
                    }
                }
            }
        }

        /// The catalog views share their body: CreateCatalogView(group, a5, 0, a4) (`AddRef`'d;
        /// the Rc here), InvokeTertiaryMenu(tertiary id, win, a3, view, image, state), Release.
        fn do_catalog_view(
            &self,
            kind: CatalogKind,
            win: Option<&WinRef>,
            menu_id: u32,
            base_id: u32,
            view_flag: u32,
            state: Option<Rc<CatalogState>>,
        ) {
            let (group, id, image) = catalog_view_call(kind, base_id);
            let view: Rc<dyn av_iface::WinCatalogViewInterface> =
                ::av_advisors::n_ui::create_catalog_view(group, view_flag, 0, base_id);
            self.invoke_tertiary_menu_catalog(id, win, menu_id, &view, image, state);
        }

        pub fn do_landscape_catalog_view(
            &self,
            win: Option<&WinRef>,
            menu_id: u32,
            base_id: u32,
            view_flag: u32,
            state: Option<Rc<CatalogState>>,
        ) {
            self.do_catalog_view(CatalogKind::Landscape, win, menu_id, base_id, view_flag, state);
        }

        pub fn do_flora_catalog_view(
            &self,
            win: Option<&WinRef>,
            menu_id: u32,
            base_id: u32,
            view_flag: u32,
            state: Option<Rc<CatalogState>>,
        ) {
            self.do_catalog_view(CatalogKind::Flora, win, menu_id, base_id, view_flag, state);
        }

        pub fn do_zone_catalog_view(
            &self,
            win: Option<&WinRef>,
            menu_id: u32,
            base_id: u32,
            view_flag: u32,
            state: Option<Rc<CatalogState>>,
        ) {
            self.do_catalog_view(CatalogKind::Zone, win, menu_id, base_id, view_flag, state);
        }

        /// Dispatches the landscape menu using the steps from `landscape_menu_steps` for the message's id.
        pub fn do_landscape_menu(&self, win: Option<&WinRef>, msg: &av_win::Message) {
            self.run_menu_steps(win, landscape_menu_steps(msg.p2.trunc::<u32>()));
        }

        /// Dispatches the zoning menu using the steps from `zoning_menu_steps` for the message's id.
        pub fn do_zoning_menu(&self, win: Option<&WinRef>, msg: &av_win::Message) {
            self.run_menu_steps(win, zoning_menu_steps(msg.p2.trunc::<u32>()));
        }

        /// The tail of the transport and utilities menu handlers: the open tertiary menu
        /// (`tertiary_menu_id`) with this id closes, otherwise a building menu is created and the
        /// tertiary menu invoked (id, win, id, view, image, state), view released.
        fn open_building_menu(&self, win: Option<&WinRef>, id: u32, c: &BuildingMenuCall) {
            if self.tertiary_menu_id() == id {
                self.close_tertiary_menu();
            } else {
                let view = self.create_building_menu(c.menu, &c.a, &c.b, c.a5, c.a6);
                let st = self.catalog_state_at(c.state);
                self.invoke_tertiary_menu_catalog(id, win, id, &view, c.image, st);
            }
        }

        pub fn do_transport_menu(&self, win: Option<&WinRef>, msg: &av_win::Message) {
            let id = msg.p2.trunc::<u32>();
            self.open_building_menu(win, id, &transport_menu_call(id));
        }

        /// Message 50 closes the tertiary menu and makes a new network tool control (type 5) the current input control (op 2).
        /// Messages 53, 57 and 64 open the building menu of `utilities_menu_call`. The ordinance simulator is not null-checked.
        pub fn do_utilities_menu(&self, win: Option<&WinRef>, msg: &av_win::Message) {
            let id = msg.p2.trunc::<u32>();
            if id == 50 {
                self.close_tertiary_menu();
                self.pc_push_control(&new_view_input_control_network_tool(5), 2);
                return;
            }
            let ordinance = || ctx().ordinance_sim().is_ordinance_on(UTILITIES_ORDINANCE);
            if let Some(c) = utilities_menu_call(id, ordinance) {
                self.open_building_menu(win, id, &c);
            }
        }

        /// Opens the earned-vehicle catalog. With a manager, a new catalog view receives the items from `add_automata_to_item_list`, in multimap order. Each item is added and then released.
        /// The tertiary menu is then invoked for this view and state.
        pub fn do_earned_vehicle_catalog_view(
            &self,
            win: Option<&WinRef>,
            menu_id: u32,
            mgr: Option<&Rc<dyn av_iface::AutomataManagerInterface>>,
            state: Option<Rc<CatalogState>>,
        ) {
            let Some(mgr) = mgr else { return };
            let view = ::av_advisors::win_catalog_view::WinCatalogView::new();
            let mut items = Vec::new();
            self.add_automata_to_item_list(&**mgr, &mut items);
            // the multimap<int, CatalogItemInterface*> walks in key order, equal keys in insertion order
            items.sort_by_key(|(k, _)| *k);
            for (_, it) in items {
                av_iface::WinCatalogViewInterface::add_item(&*view, Some(&it));
            }
            let view: Rc<dyn av_iface::WinCatalogViewInterface> = view;
            self.invoke_tertiary_menu_catalog(
                menu_id.wrapping_add(1_806_886_076),
                win,
                menu_id,
                &view,
                337_731_293,
                state,
            );
        }

        /// Message 0xebfac717, 0xebfac718 or 0xebfac719 opens the earned-vehicle catalog of the vehicle, aircraft or watercraft manager, with no state.
        /// Message 0xabb27a7a (when a window is present) opens the secondary menu (0x6bb27447 / 0x8bb27c12). If it opens, its CSI button (0xebfac720) is toggled to match the city's situation manager `GetCSIVisible`.
        /// Message 0xebfac720 sets CSI visibility from that button.
        /// Message 0xebf9e342 creates the `MyStreet` sim tool for advisor 30.
        /// The city and advisor-system handles are not null-checked.
        pub fn do_vehicle_menu(&self, win: Option<&WinRef>, msg: &av_win::Message) {
            let id = msg.p2.trunc::<u32>();
            let csi = || ctx().city().get_city_situation_manager().expect("GetCitySituationManager (not checked)");
            match vehicle_menu_case(id) {
                VehicleCase::Earned(i) => {
                    let c = av_iface::prelude::ctx();
                    let mgr =
                        [c.try_vehicle_manager(), c.try_aircraft_manager(), c.try_watercraft_manager()][i].clone();
                    self.do_earned_vehicle_catalog_view(win, id, mgr.as_ref(), None);
                }
                VehicleCase::CsiMenu => {
                    if win.is_none() {
                        return;
                    }
                    self.invoke_secondary_menu(0x6bb2_7447, 0x8bb2_7c12, win, id);
                    let Some(menu) = self.secondary_menu.borrow().clone() else { return };
                    let on = csi().get_csi_visible();
                    av_win::controls::utils::set_button_toggle_state(&*menu, ID_CSI_BUTTON, on);
                }
                VehicleCase::CsiToggle => {
                    let m = csi();
                    let menu = self.secondary_menu.borrow().clone().expect("+0x358 (not checked)");
                    m.set_csi_visible(av_win::controls::utils::get_button_toggle_state(&*menu, ID_CSI_BUTTON));
                }
                VehicleCase::MyStreetSim => {
                    let sys = ctx().advisor_system();
                    let Some(adv) = sys.get_advisor(MY_STREET_SIM_ADVISOR) else { return };
                    if let Some(s) = adv.as_my_street_sim() {
                        s.create_my_street_sim_tool();
                    }
                }
                VehicleCase::Nothing => {}
            }
        }

        /// Handles the city being obliterated: disables the main-panel window 1233697898, hides panel 4 if it is the one currently shown, and untoggles button 696827013.
        pub fn do_city_obliterated(&self) {
            let main = self.main_panel.borrow().clone();
            set_window_enabled(main.as_ref(), ID_CITY_OBLITERATED_DISABLE, false);
            if self.o2c.current_panel.get() == 4 {
                self.hide_panel(4);
            }
            let main = main.expect("+0x280 (not checked)");
            av_win::controls::utils::set_button_toggle_state(&*main, ID_CITY_OBLITERATED_BUTTON, false);
        }

        /// Refreshes the speed buttons on the main panel. The speed and paused state come from the speed-state object; if it is absent, the speed is 0 and the city is not paused.
        /// Each speed button is toggled on when its speed matches. Its image area moves to the paused half of the strip when paused (top = half the height, otherwise 0; bottom = top plus half the height; left 0; right the buffer width), but only when the top or bottom changes. The existing style is re-applied with the new area.
        pub fn update_speed_buttons(&self) {
            use av_win::controls::btn::WinBtnInterface;
            let (speed, paused) = match self.simulator.borrow().clone() {
                Some(s) => (s.get_sim_speed(), s.is_paused()),
                None => (0, true),
            };
            for &(id, sp) in &SPEED_BUTTONS {
                let Some(main) = self.main_panel.borrow().clone() else { return };
                let Some(w) = main.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN) else { continue };
                let b = av_win::controls::btn::as_btn(&*w).expect("cIGZWinBtn");
                b.set_btn_flag(1, speed == sp);
                let mut area = b.get_image_area();
                let buf = b.get_buffer().expect("GetBuffer (not checked)");
                let half = (buf.height() >> 1).cast_signed();
                let top = if paused { half } else { 0 };
                let bottom = half.wrapping_add(top);
                if area.top != top || area.bottom != bottom {
                    area.left = 0;
                    area.top = top;
                    area.bottom = bottom;
                    area.right = buf.width().cast_signed();
                    let style = b.get_style();
                    b.set_style(style, Some(buf), Some(&area));
                }
            }
        }

        /// Rebuilds the mayor-rating bar. The strip buffer (group 0x46a006b0, id 0x14015549) is used without a null check.
        /// A new buffer of the strip's width and the given height is created. The row from `mayor_rating_row` is copied into every row of it, and it becomes the image of the bar in panel 0xe9889775. That image (0x8a517556) is not checked, and the window and its parents are invalidated.
        /// Arrows are then updated from the clamped change since the stored last row (`mayor_arrow_delta`), and the stored last row is set to the new row.
        pub fn update_mayor_rating_bar(&self) {
            let strip = ::av_lib::sl_buffer::SLBuffer::from_ids(0, MAYOR_BAR_GROUP, MAYOR_BAR_INSTANCE, 1, false);
            let gs = graphic_system();
            let Some(bar) = gs.create_buffer() else { return };
            let src: Rc<dyn graphic::BufferInterface> = strip.buffer.clone().expect("cSLBuffer +0x8 (not checked)");
            // Initialises the buffer with the source's width and height and packed colour type 1, which means 0 bits per pixel.
            if !bar.init(src.width(), src.height(), graphic::BufferColorType::from_packed(1)) {
                return;
            }
            let city = ctx().city();
            let aura = city.get_aura_simulator().expect("GetAuraSimulator (not checked)");
            let row = mayor_rating_row(aura.get_mayor_rating().trunc::<i8>(), src.height());
            let w = src.width().cast_signed();
            let src_rect = framework::math::Rect { left: 0, top: row, right: w, bottom: row.wrapping_add(1) };
            let mut r: u32 = 1;
            while r - 1 < src.height() {
                let dst_rect = framework::math::Rect {
                    left: 0,
                    top: (r - 1).cast_signed(),
                    right: src.width().cast_signed(),
                    bottom: r.cast_signed(),
                };
                r += 1;
                bar.blt(&*src, &src_rect, &dst_rect, None);
            }
            let bar: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(bar));
            let me = self.as_win().expect("view alive");
            let mut bmp: Option<WinRef> = None;
            if let Some(win_gen) = me.get_child_as_recursive(MAYOR_PANEL_ID, IID_IGZ_WIN_GEN) {
                bmp = win_gen.get_child_as_recursive(MAYOR_BAR_BMP_ID, CLOCK_BMP_IID);
                if let Some(b) = bmp.as_ref() {
                    win_bmp(b).set_bmp(Some(bar.clone()));
                }
            }
            bmp.expect("the bar BMP (not checked)").invalidate_self_and_parents();
            let delta = mayor_arrow_delta(row, self.o2b.mayor_rating_row.get());
            let (f534, f538) = (self.o2b.arrow_x.get(), self.o2b.arrow_y.get());
            let arrow = |id: u32| -> Option<Option<WinRef>> {
                let win_gen = me.get_child_as_recursive(MAYOR_PANEL_ID, IID_IGZ_WIN_GEN)?;
                Some(win_gen.get_child_as_recursive(id, CLOCK_BMP_IID))
            };
            let reset_down = |d: &WinRef| {
                d.set_w(1);
                d.win_move_to(f534, f538);
                d.hide_window();
            };
            let reset_up = |u: &WinRef| {
                u.set_w(1);
                u.hide_window();
            };
            if delta == 0 {
                if let Some(down) = arrow(MAYOR_ARROW_DOWN_ID) {
                    if let Some(d) = down {
                        reset_down(&d);
                    }
                    if let Some(Some(u)) = arrow(MAYOR_ARROW_UP_ID) {
                        reset_up(&u);
                    }
                }
            } else if delta < 0 {
                if let Some(down) = arrow(MAYOR_ARROW_DOWN_ID) {
                    if let Some(d) = down {
                        let change = delta.wrapping_mul(7);
                        d.set_w(change.wrapping_neg());
                        d.win_move_to(change.wrapping_add(f534).wrapping_add(21), f538);
                        d.show_window();
                    }
                    if let Some(Some(u)) = arrow(MAYOR_ARROW_UP_ID) {
                        reset_up(&u);
                    }
                }
            } else if let Some(up) = arrow(MAYOR_ARROW_UP_ID) {
                if let Some(u) = up {
                    u.set_w(delta.wrapping_mul(7));
                    u.show_window();
                }
                if let Some(Some(d)) = arrow(MAYOR_ARROW_DOWN_ID) {
                    reset_down(&d);
                }
            }
            self.o2b.mayor_rating_row.set(row);
        }

        pub fn do_post_city_init(&self) {
            self.update_progress_message();
            let me = self.as_win().expect("view alive");
            me.send_to_back();
            me.set_flag(0x800, false);
            self.set_zoom_limits(0, 5);
            let cam = self.camera.borrow().clone().expect("+0x180 (not checked)");
            cam.send_view_change_message();
            self.put_paint_enabled(true);
            let city = ctx().city();
            if self.simulator.borrow().is_none() {
                *self.simulator.borrow_mut() = ctx().try_simulator();
            }
            let sx = city.size_x();
            cam.set_city_size(sx, city.size_z());
            let clock = sp_24_hour_clock().expect("SL::sp24HourClock (not checked)");
            let prefs = ctx().sc4().get_preferences();
            clock.enable_day_night_transition_notifications(true);
            let mode = u32::from(prefs.u8_at(0));
            clock.set_visual_time_mode(av_iface::VisualTimeMode(mode));
            let (hour, minute) = (clock.get_hour(), clock.get_minute());
            self.update_24_hour_clock(hour, minute);
            self.update_ambient_light_level();
            self.update_zoom_buttons();
            self.update_simulation_clock();
            self.update_population();
            self.update_day_night_buttons();
            let strip = ::av_lib::sl_buffer::SLBuffer::from_ids(0, MAYOR_BAR_GROUP, MAYOR_BAR_INSTANCE, 1, false);
            let rating =
                city.get_aura_simulator().expect("GetAuraSimulator (not checked)").get_mayor_rating().trunc::<i8>();
            let h = strip.buffer.as_ref().expect("cSLBuffer +0x8 (not checked)").height();
            self.o2b.mayor_rating_row.set(mayor_rating_initial_row(rating, h));
            let mut gen_holder: Option<WinRef> = None;
            if let Some(win_gen) = me.get_child_as_recursive(MAYOR_PANEL_ID, IID_IGZ_WIN_GEN) {
                if let Some(down) = win_gen.get_child_as_recursive(MAYOR_ARROW_DOWN_ID, CLOCK_BMP_IID) {
                    self.o2b.arrow_x.set(down.get_l());
                    self.o2b.arrow_y.set(down.get_t());
                }
                gen_holder = Some(win_gen);
            }
            self.update_mayor_rating_bar();
            if city.get_established() {
                self.do_city_established();
            } else {
                self.do_city_obliterated();
            }
            for rec in &RCI_METERS {
                if let Some(w) = me.get_child_as_recursive(rec.id, IID_WIN_RCI) {
                    use av_iface::WinRCIInterface;
                    let rci: Rc<dyn WinRCIInterface> =
                        ::av_ui::win_rci::WinRCI::concrete(&w).expect("GetChildAsRecursive answered cISC4WinRCI");
                    rci.set_color(rci_color(&rec.color));
                    rci.set_demand_type(&rec.demand[..rec.count.wrap::<usize>()], rec.count);
                    w.set_notification_target(Some(&me));
                }
            }
            let art_a = ::av_lib::sl_buffer::SLBuffer::from_key(&trend_art_key(TREND_ART_A), 1, false);
            let art_b = ::av_lib::sl_buffer::SLBuffer::from_key(&trend_art_key(TREND_ART_B), 1, false);
            let panel = self.panel_4b0.borrow().clone();
            for &id in &TREND_BAR_IDS {
                let panel = panel.as_ref().expect("+0x4b0 (not checked)");
                let Some(w) = panel.get_child_as_recursive(id, IID_WIN_TREND_BAR) else { continue };
                use av_iface::WinTrendBarInterface;
                let tb: Rc<dyn WinTrendBarInterface> = ::av_ui::win_trend_bar::WinTrendBar::concrete(&w)
                    .expect("GetChildAsRecursive answered cISC4WinTrendBar");
                tb.set_artwork(art_a.buffer.as_ref(), art_b.buffer.as_ref());
                let mut source = TREND_DEFAULT_SOURCE;
                let key = PersistResourceKey {
                    type_id: TREND_CURVE_TYPE,
                    group_id: TREND_CURVE_GROUP,
                    instance_id: w.get_id(),
                };
                let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (not checked)");
                if let Some(res) = rm.get_resource(&key, TREND_CURVE_IID) {
                    let ex = res.role::<dyn ResExemplarInterface>().expect("GetResource(0xa52160f5): cISCResExemplar");
                    let mut curve = ResponseCurve::new();
                    let holder = ex.as_isc_property_holder().expect("AsISCPropertyHolder (not checked)");
                    if ::av_lib::property::PropertyHelp::get_property_value_uint32(
                        &*holder,
                        PROP_TREND_SOURCE,
                        &mut source,
                    ) && curve.set_response_curve_data_from_key(&key, PROP_TREND_CURVE)
                    {
                        tb.set_data_source_curve(source, &curve);
                    }
                }
            }
            self.o2a.no_animation_tick.set(false);
            let situations = new_city_situations_control();
            self.add_persistent_view_input_control(Some(&situations));
            set_focus_win(&me);
            if !av_ui::tip_of_the_day_win_proc::TipOfTheDayWinProc::has_been_shown_already()
                && av_ui::tip_of_the_day_win_proc::TipOfTheDayWinProc::entries_present()
            {
                av_ui::tip_of_the_day_win_proc::TipOfTheDayWinProc::do_modeless_win();
            }
            self.update_progress_message();
            if let Some(ps) = self.progress_screen.borrow_mut().take() {
                ps.shutdown();
            }
            drop(gen_holder);
        }

        /// Sets up the view before the city is created. It reads the view's width and height and sets the pre-city flag to 1.
        /// It creates the 3D camera (reusing an existing one) and initialises it. The camera control (reused or new) gets its viewport size set and is initialised with the target (512, 0, 512) and the camera.
        /// It sets the realistic occupant filter if missing, then creates the renderer (reusing an existing one or making a new one), connected to the graphics system's object 0xc47b747c.
        /// It sets up the image loader, adds the background image to the renderer, shows the progress caption, and sets up the animation tick manager and the model maker (initialised).
        /// Finally it notifies the view-3D init hook, reads tunable values, sends progress message 2 with an empty string, and calls `add_gui`.
        pub fn do_pre_city_init(&self) {
            let me = self.as_win().expect("view alive");
            let (w, h) = (me.get_w(), me.get_h());
            self.o2a.no_animation_tick.set(true);
            pre_city_create_cameras(self, w, h);
            pre_city_create_view_filter(self);
            pre_city_create_renderer(self, w, h);
            pre_city_create_image_loader(self);
            self.add_background_image_to_renderer();
            if let Some(ps) = self.progress_screen.borrow().clone() {
                let caption = if self.loading_new_city() {
                    let label = ::av_lib::sl_string::SLString::from_ids(PROGRESS_GROUP, PROGRESS_NEW_CITY, true);
                    EngineString::from_str(label.string.as_str())
                } else {
                    let mut name = EngineString::default();
                    ctx().city().get_city_name(&mut name);
                    let label = ::av_lib::sl_string::SLString::from_ids(PROGRESS_GROUP, PROGRESS_LOADING_CITY, true);
                    let mut s = label.string.as_str().to_string();
                    s.push(' ');
                    s.push_str(name.as_str());
                    EngineString::from_str(&s)
                };
                ps.set_caption(0, &caption);
            }
            self.update_progress_message();
            pre_city_animation_tick_manager(self);
            self.update_progress_message();
            pre_city_model_maker_init(self);
            ::av_lib::sl_accessor::on_view3d_init();
            self.update_progress_message();
            self.read_tunable_values();
            pre_city_send_progress_message(2);
            pre_city_add_gui(self);
            self.update_progress_message();
        }
    }

    // ---- T-App-02: DoPreCityInit / DoPostCityInit / UpdateMayorRatingBar ----

    /// The mayor-rating strip buffer: group 0x46a006b0, id 0x14015549.
    pub const MAYOR_BAR_GROUP: u32 = 0x46a0_06b0;
    pub const MAYOR_BAR_INSTANCE: u32 = 0x1401_5549;
    /// The panel holding the bar, found by recursive child lookup of id 0xe9889775 as a generic window.
    pub const MAYOR_PANEL_ID: u32 = 0xe988_9775;
    /// The bar BMP (0x8a517556 as WinBMPInterface 0xc12cea13) and the two arrows (0xca5a415e grows
    /// left on a drop, 0x6a5a4156 grows right on a rise).
    pub const MAYOR_BAR_BMP_ID: u32 = 0x8a51_7556;
    pub const MAYOR_ARROW_DOWN_ID: u32 = 0xca5a_415e;
    pub const MAYOR_ARROW_UP_ID: u32 = 0x6a5a_4156;

    /// Maps a rating to a row. The rating plus 100 is clamped to 0..=200, multiplied by the height in u64 and divided by 200 (unsigned). A negative result becomes 0, and a row at or past the height becomes height - 1.
    pub fn mayor_rating_row(rating: i8, height: u32) -> i32 {
        let clamped = (i64::from(rating) + 100).clamp(0, 200).cast_unsigned();
        let q = ((clamped.wrapping_mul(u64::from(height)) / 200).trunc::<u32>()).cast_signed();
        let row = q.max(0);
        if (row.cast_unsigned()) >= height { (height.cast_signed()).wrapping_sub(1) } else { row }
    }

    /// Gives the starting row: the rating plus 100 times the height as i64, divided by 200 with signed division rounding toward zero. Only the low 32 bits are kept.
    pub fn mayor_rating_initial_row(rating: i8, height: u32) -> i32 {
        ((i64::from(rating) + 100).wrapping_mul(i64::from(height)) / 200).trunc::<i32>()
    }

    /// The change from the last row, clamped to -3..=3.
    pub fn mayor_arrow_delta(row: i32, last: i32) -> i32 {
        row.wrapping_sub(last).clamp(-3, 3)
    }

    /// WinBMPInterface of a child window.
    fn win_bmp(c: &WinRef) -> Rc<dyn av_win::controls::bmp::WinBMPInterface> {
        av_win::controls::bmp::as_bmp(&**c).expect("the window answers cIGZWinBMP")
    }

    /// Gives focus to the window through the window manager.
    fn set_focus_win(w: &WinRef) {
        if let (Some(m), Some(me)) = (w.win().wm(), w.win().this()) {
            m.set_focus(Some(&me));
        }
    }

    /// The RCI meters: three records of 36 bytes, each holding an id, a count, that many u32 demand types, and colour bytes at byte 0x20.
    pub struct RciMeter {
        pub id: u32,
        pub count: i32,
        pub demand: [u32; 6],
        pub color: [u8; 4],
    }
    pub const RCI_METERS: [RciMeter; 3] = [
        RciMeter {
            id: 0x09d2_7eb0,
            count: 3,
            demand: [0x1010, 0x1020, 0x1030, 0, 0, 0],
            color: [0x00, 0xc8, 0x00, 0x00],
        },
        RciMeter {
            id: 0x29d2_7ec0,
            count: 5,
            demand: [0x3110, 0x3120, 0x3320, 0x3130, 0x3330, 0],
            color: [0x00, 0x00, 0xc8, 0x00],
        },
        RciMeter {
            id: 0x49d2_7ed0,
            count: 3,
            demand: [0x4200, 0x4300, 0x4400, 0, 0, 0],
            color: [0xc8, 0xc8, 0x00, 0x00],
        },
    ];
    /// The RCI window interface, found by recursive child lookup.
    pub const IID_WIN_RCI: u32 = 0x89e1_574c;

    /// Packs three colour bytes into a u32: the first shifted left 16 bits, the second shifted left 8 bits, the third as is, with alpha set to 0xff.
    pub fn rci_color(c: &[u8; 4]) -> u32 {
        let v = u32::from_le_bytes(*c) << 16;
        v | u32::from(c[1]) << 8 | u32::from(c[2]) | 0xff00_0000
    }

    /// The six trend bar windows of the panel, by id.
    pub const TREND_BAR_IDS: [u32; 6] = [0x6a5e_6edc, 0x6a5e_6edd, 0x6a5e_6ede, 0x6a5e_6edf, 0x6a5e_6ee0, 0x6a5e_6ee1];
    pub const IID_WIN_TREND_BAR: u32 = 0xca5c_2f84;
    /// Trend bar artwork is a buffer with group 0x856ddbac or 0x46a006b0 and id 0x14015580 (or 0x14015584).
    pub const TREND_ART_A: u32 = 0x1401_5580;
    pub const TREND_ART_B: u32 = 0x1401_5584;
    fn trend_art_key(instance: u32) -> PersistResourceKey {
        PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x46a0_06b0, instance_id: instance }
    }
    /// The exemplar of each bar: {0x6534284a, 0x690f693f, `GetID`} as cISCResExemplar (0xa52160f5);
    /// property 0x6a6564f4 the data source (default 0x0a5cbf37), 0x6a6564f6 the curve.
    pub const TREND_CURVE_TYPE: u32 = 0x6534_284a;
    pub const TREND_CURVE_GROUP: u32 = 0x690f_693f;
    pub const TREND_CURVE_IID: u32 = 0xa521_60f5;
    pub const TREND_DEFAULT_SOURCE: u32 = 0x0a5c_bf37;
    pub const PROP_TREND_SOURCE: u32 = 0x6a65_64f4;
    pub const PROP_TREND_CURVE: u32 = 0x6a65_64f6;

    /// The progress captions shown before the city is created: a string (0x6a231eaa, 0xaa765647) +
    /// " " + city name
    /// when the flag is clear, a string (0x6a231eaa, 0xaa76563a) otherwise.
    pub const PROGRESS_GROUP: u32 = 0x6a23_1eaa;
    pub const PROGRESS_LOADING_CITY: u32 = 0xaa76_5647;
    pub const PROGRESS_NEW_CITY: u32 = 0xaa76_563a;

    /// Creates the city situations input control and takes a reference. The control does not implement the input-control trait yet.
    fn new_city_situations_control() -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_city_situations::ViewInputControlCitySituations::new_rc()
    }

    /// Creates, when missing: the 3D camera (COM `CreateInstance` 0xe9c6262a or new, then Init)
    /// and the camera control (COM 0xc9c628ec or new; SetViewportSize(w, h), Init((512, 0, 512),
    /// camera)).
    ///
    /// Unlike the original game, the 3D camera is always created by the `new` branch. The COM
    /// class 0xe9c6262a of the port (`av_scene3d::com::CameraCom`) wraps the camera in a struct, and
    /// the 3D renderer and camera control share the camera slot as `Rc<RefCell<Camera>>`; both
    /// branches build the same `Camera::new()`, since the port's creation function is a plain
    /// `new`.
    fn pre_city_create_cameras(v: &View3DWin, w: i32, h: i32) {
        if v.o2c.scene_camera.borrow().is_none() {
            let c = Rc::new(RefCell::new(av_iface::Camera::new()));
            v.o2c.scene_camera.replace(Some(c));
        }
        let cam = v.o2c.scene_camera.borrow().clone().expect("+0x178");
        cam.borrow_mut().init();
        if v.camera.borrow().is_none() {
            let clsid = ::av_render::camera_control::CLSID_CAMERA_CONTROL;
            let cc = ctx()
                .create_any::<dyn av_iface::CameraControlInterface>(clsid, clsid)
                .and_then(|c| ::av_render::render_3d::camera_control_from_any(&c))
                .unwrap_or_default();
            v.camera.replace(Some(cc as Rc<dyn CameraZoom>));
        }
        let cc = camera_control_of(&v.camera.borrow().clone().expect("+0x180"));
        cc.set_viewport_size(w, h);
        cc.init(
            &Vector3 { x: 512.0, y: 0.0, z: 512.0 },
            Some(cam as Rc<dyn ::av_render::camera_control::ControlCamera>),
        );
    }

    /// Creates the realistic occupant filter when none exists. Its three flags are set, then a reference is taken. It is stored as `Rc<dyn OccupantFilterInterface>` inside the `dyn Any`, which is how the readers (`construction_occupant`, `text_decal_occupant`, city2) expect it.
    fn pre_city_create_view_filter(v: &View3DWin) {
        if v.view_filter_info.borrow().is_some() {
            return;
        }
        let f = ::av_lib::occupant_filter::RealisticOccupantFilter::default();
        f.always_buildings.set(true);
        f.realistic_group_allowed.set(true);
        f.always_props.set(true);
        let filter: Rc<dyn av_iface::OccupantFilterInterface> = f.into_rc();
        v.view_filter_info.replace(Some(filter));
    }

    /// Creates the renderer when missing (COM 0xe9c622d8/0x681bd529 or new 3D renderer), then,
    /// with `SL::spGS`'s 0xc47b747c: sets the graphics system, the size (w, h), the camera and the
    /// camera control, then calls Init.
    /// The query interface of `SL::spGS` for 0xc47b747c is `SL::spGS2` (avenue sl.rs puts the same
    /// graphic system's second interface there).
    fn pre_city_create_renderer(v: &View3DWin, w: i32, h: i32) {
        if v.renderer.borrow().is_none() {
            let r = ctx()
                .create_any::<dyn Render3DInterface>(0xe9c6_22d8, 0x681b_d529)
                .unwrap_or_else(|| ::av_render::render_3d::Render3D::new() as Rc<dyn Render3DInterface>);
            v.renderer.replace(Some(r));
        }
        let Some(gs2) = ctx().try_gs2() else { return };
        let gdriver = gs2.get_gdriver();
        let r = v.renderer.borrow().clone().expect("+0x188");
        r.set_graphic_system(Some(&gs2));
        r.set_viewport_size(w.cast_unsigned(), h.cast_unsigned());
        r.set_g_driver(gdriver.as_ref());
        let cam = v.o2c.scene_camera.borrow().clone();
        r.set_camera(cam.as_ref());
        let cc = v.camera.borrow().clone().map(|c| camera_control_of(&c) as Rc<av_iface::CameraControlImpl>);
        r.set_camera_control(cc.as_ref());
        r.init();
    }

    /// Creates the image loader with COM `CreateInstance` (0xa2ffb5d3, 0x2ffbb60) when it is
    /// null.
    /// (No `new` fallback in the original: a missing class leaves the image loader null.)
    fn pre_city_create_image_loader(v: &View3DWin) {
        if v.o2a.image_loader.borrow().is_none() {
            let gf = ctx().create_any::<dyn av_iface::gz::GimexFactoryInterface>(0xa2ff_b5d3, 0x02ff_bb60);
            v.o2a.image_loader.replace(gf);
        }
    }

    /// Creates the animation tick manager (COM 0xa9c73857/0x86ad10ed or new), then Init.
    fn pre_city_animation_tick_manager(v: &View3DWin) {
        if v.o2a.animation_tick_manager.borrow().is_none() {
            let atm = ctx()
                .create_any::<dyn av_iface::AnimationTickManagerInterface>(0xa9c7_3857, 0x86ad_10ed)
                .unwrap_or_else(|| {
                    ::av_render::animation_tick_manager::AnimationTickManager::new()
                        as Rc<dyn av_iface::AnimationTickManagerInterface>
                });
            v.o2a.animation_tick_manager.replace(Some(atm));
        }
        let atm = v.o2a.animation_tick_manager.borrow().clone().expect("+0x170");
        atm.init();
    }

    /// Creates the model maker if none exists (otherwise reuses the existing one), then initialises it.
    fn pre_city_model_maker_init(v: &View3DWin) {
        if v.model_maker.borrow().is_none() {
            let clsid = ::av_render::model_maker::CLSID_MODEL_MAKER;
            let mm = ctx()
                .create_any::<ModelMaker>(clsid, clsid)
                .unwrap_or_else(|| ::av_render::model_maker::ModelMaker::new_rc() as Rc<ModelMaker>);
            v.model_maker.replace(Some(mm));
        }
        let mm = v.model_maker.borrow().clone().expect("+0x190");
        mm.init();
    }

    /// `DoPreCityInit`: SendProgressMessage(value, `EngineString()`) (`av_lib::utility`, needs the
    /// `Utilities` service).
    fn pre_city_send_progress_message(value: u32) {
        let ms2 = sl_ms2();
        let svc = av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
        av_lib::utility::send_progress_message(value, &EngineString::default(), &svc);
    }

    /// Builds the city GUI. Called from the pre-city setup.
    fn pre_city_add_gui(v: &View3DWin) {
        v.add_gui();
    }

    /// `AddGUI`: the layout group of every `CreateWindowFromScript` key ({0, 0x96a006b0, i}).
    const ADD_GUI_LAYOUT_GROUP: u32 = 0x96a0_06b0;
    /// WinGenInterface (0x5386d516) and WinInterface (0x22ba0121).
    const ADD_GUI_IID_WIN_GEN: u32 = 0x5386_d516;
    const ADD_GUI_IID_WIN: u32 = 0x22ba_0121;
    /// Ids of the five side panels added by the GUI build.
    const ADD_GUI_PANEL_IDS: [u32; 5] = [0xc991_eda8, 0x69e4_0a1f, 0xca1f_1d9c, 0xc98f_49f1, 0x0a78_827a];
    const ADD_GUI_PANEL_INSTANCES: [u32; 5] = [0x69e3_d347, 0x2bc9_0671, 0xaa1f_1f57, 0x4988_9894, 0xaa53_e3ea];

    fn add_gui_key(instance: u32) -> av_iface::iface::ResourceKey {
        av_iface::iface::ResourceKey { type_id: 0, group_id: ADD_GUI_LAYOUT_GROUP, instance_id: instance }
    }

    /// The view's window message filter. There is one per view, so removing the filter finds the one that was added. It handles window messages for the view.
    struct ViewWinFilter(Weak<View3DWin>);
    impl av_win::win::WinMessageFilter for ViewWinFilter {
        fn do_message(&self, win: Option<&WinRef>, msg: &mut av_win::Message) -> bool {
            match self.0.upgrade() {
                Some(v) => v.do_message_win(win, msg),
                None => false,
            }
        }
    }

    fn view_win_filter(v: &View3DWin) -> Rc<dyn av_win::win::WinMessageFilter> {
        v.o2a
            .msg_filter
            .borrow_mut()
            .get_or_insert_with(|| Rc::new(ViewWinFilter(v.me.clone())) as Rc<dyn av_win::win::WinMessageFilter>)
            .clone()
    }

    /// The news ticker sits in the view's 0x450 slot. It implements showing, hiding and shutdown.
    impl PanelHost450 for ::av_ui::news_ticker_win_proc::NewsTickerWinProc {
        fn f38(&self) {
            self.show_ticker();
        }
        fn f40(&self) {
            self.hide_ticker();
        }
        fn shutdown(&self) {
            ::av_ui::news_ticker_win_proc::NewsTickerWinProc::shutdown(self);
        }
    }

    /// The budget UI sits in the view's 0x468 slot. It implements showing and hiding, plus the rest of the panel interface.
    impl SubPanel468 for ::av_ui::budget_ui_win_proc::BudgetUIWinProc {
        fn show(&self) {
            self.show_window();
        }
        fn hide(&self) {
            self.hide_window();
        }
        fn update(&self) {
            ::av_ui::budget_ui_win_proc::BudgetUIWinProc::update(self);
        }
        fn is_visible(&self) -> bool {
            ::av_ui::budget_ui_win_proc::BudgetUIWinProc::is_visible(self)
        }
        fn shutdown(&self) {
            ::av_ui::budget_ui_win_proc::BudgetUIWinProc::shutdown(self);
        }
        fn window(&self) -> Option<WinRef> {
            self.win.borrow().clone()
        }
    }

    /// The advisor popup tracker sits in the view's 0x4d0 slot. It implements shutdown.
    impl Member4d0 for ::av_ui::advisor_popup::AdvisorPopupTracker {
        fn f38(&self) {
            ::av_ui::advisor_popup::AdvisorPopupTracker::shutdown(self);
        }
    }

    impl View3DWin {
        /// Adds a window of a side panel to the filtered windows and to the panel vector at
        /// `panel_windows` + 24 * i.
        fn add_gui_keep(&self, panel: Option<usize>, w: &WinRef) {
            self.o2a.filtered_windows.borrow_mut().push(w.clone());
            if let Some(i) = panel {
                self.panel_windows.borrow_mut()[i].push(w.clone());
            }
        }

        /// Adding panels 1 and 2: `get_child_as_recursive`(id, the window generator) of the view;
        /// found: its window kept (in the filtered windows and the panel's vector), the panel proc
        /// `panel_win_proc` as its win proc, the message filter, set flag 0x800 on, send to back,
        /// flag 0x800 off and clear the accept-focus flag recursively.
        fn add_gui_panel_child(&self, me: &WinRef, i: usize, id: u32, proc_: &Rc<dyn av_win::win::WinProcInterface>) {
            let Some(c) = me.get_child_as_recursive(id, ADD_GUI_IID_WIN_GEN) else { return };
            self.add_gui_keep(Some(i), &c);
            if let Some(g) = av_win::controls::r#gen::as_win_gen(&*c) {
                g.set_win_proc(Some(proc_.clone()));
            }
            add_view_message_filter(self, &c);
            c.set_flag(0x800, true);
            c.send_to_back();
            c.set_flag(0x800, false);
            ::av_advisors::n_ui::clear_accept_focus_flag_recursive(&c);
        }

        /// Builds the city UI. The button is constructed directly as the button window class, without a class-factory lookup.
        pub fn add_gui(&self) {
            use ::av_advisors::n_ui::{
                WinSet, align_window_set_to_window, clear_accept_focus_flag_recursive, get_window_children_not_in_set,
                get_window_children_set,
            };
            use av_win::controls::r#gen::as_win_gen;
            let me = self.as_win().expect("view alive");
            let zero = framework::math::Rect { left: 0, top: 0, right: 0, bottom: 0 };
            // The main panel (key {0, 0x96a006b0, 0xc973b411}, id 0x987b48f).
            let main = crate::app_statics::create_window_from_script_key(&add_gui_key(0xc973_b411), &me, 0x0987_b48f);
            *self.main_panel.borrow_mut() = main.clone();
            if let Some(mp) = &main {
                let g = av_win::controls::r#gen::as_win_gen_rc(mp);
                *self.o2a.main_panel_gen.borrow_mut() = g.clone();
                add_view_message_filter(self, mp);
                // The main panel's window generator is used without a check in the original.
                let g = g.expect("+0x288 cIGZWinGen of the main panel (not checked)");
                g.set_win_proc(None);
                g.set_user_area(&zero);
                let width = me.get_w().cast_unsigned();
                let height = me.get_h().cast_unsigned();
                let _ = mp.get_w();
                let panel_h = mp.get_h().cast_unsigned();
                let panel_x = if width > height.wrapping_mul(3) { width / 3 + 5 } else { 5 };
                mp.win_move_to(panel_x.cast_signed(), height.wrapping_add(11).wrapping_sub(panel_h).cast_signed());
                mp.show_window();
                mp.set_flag(0x800, false);
                clear_accept_focus_flag_recursive(mp);
            }
            // The button of COM 0x22ecfc47 (a window button), its button interface (0x8810).
            {
                use av_win::controls::btn::{WinBtn, WinBtnInterface};
                let btn = WinBtn::new();
                let bw: WinRef = btn.clone();
                *self.o2a.window_290.borrow_mut() = Some(bw.clone());
                let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(0x856d_dbac, 0x46a0_06b0, 0x5324_4588, 1, false);
                let gb = sl.buffer.clone().map(|b| {
                    b.set_transparency(b.convert_rgb_value_to_native(255, 0, 255));
                    Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn av_win::draw::BufferInterface>
                });
                btn.set_style(2, gb, None);
                btn.set_btn_flag(32, true);
                bw.set_flag(4, true);
                // The string (id 0x6a231eaa / 0x8a51545d) is set as the button's tip text, not its caption. The button shows only its image.
                let tip = crate::app_statics::sl_string(0x6a23_1eaa, 0x8a51_545d).unwrap_or_default();
                btn.set_tip_text(&tip);
                bw.set_notification_target(main.as_ref());
                bw.set_id(67);
                bw.win_move_to(12, me.get_h() - 28);
                me.child_add(&bw);
                bw.hide_window();
                clear_accept_focus_flag_recursive(&bw);
            }
            let mut set = WinSet::new();
            let panel_proc: Rc<dyn av_win::win::WinProcInterface> =
                Rc::new(::av_ui::panel_ui_win_proc::PanelUIWinProc::new());
            *self.o2a.panel_win_proc.borrow_mut() = Some(panel_proc.clone());
            let ticker = ::av_ui::news_ticker_win_proc::NewsTickerWinProc::new();
            *self.panel_host.borrow_mut() = Some(ticker.clone() as Rc<dyn PanelHost450>);
            {
                let mut pw = self.panel_windows.borrow_mut();
                if pw.len() < 5 {
                    pw.resize_with(5, Vec::new);
                }
            }
            for i in 0..5usize {
                get_window_children_set(&me, &mut set);
                let key = add_gui_key(ADD_GUI_PANEL_INSTANCES[i]);
                let Some(w) = crate::app_statics::create_window_from_script_key(&key, &me, ADD_GUI_PANEL_IDS[i]) else {
                    continue;
                };
                self.add_gui_keep(Some(i), &w);
                let g = av_win::controls::r#gen::as_win_gen_rc(&w);
                self.o2a.a328.borrow_mut()[i] = g.clone();
                add_view_message_filter(self, &w);
                // The panel's window generator at index i is used without a check in the original.
                let g = g.expect("+0x328 cIGZWinGen of a panel (not checked)");
                g.set_win_proc(Some(panel_proc.clone()));
                g.set_user_area(&zero);
                clear_accept_focus_flag_recursive(&w);
                match i {
                    1 => self.add_gui_panel_child(&me, 1, 0xe988_9775, &panel_proc),
                    2 => {
                        let ms = ::av_ui::my_sim_win_proc::MySimWinProc::new(Some(w.clone()));
                        *self.my_sim_panel.borrow_mut() = Some(ms.clone());
                        ms.init();
                        if let Some(g) = as_win_gen(&*w) {
                            g.set_win_proc(Some(ms.clone() as Rc<dyn av_win::win::WinProcInterface>));
                        }
                        self.add_gui_panel_child(&me, 2, 0xabb2_6b0e, &panel_proc);
                    }
                    4 => {
                        if let Some(g) = as_win_gen(&*w) {
                            g.set_win_proc(Some(panel_proc.clone()));
                        }
                    }
                    _ => {}
                }
                let before = std::mem::take(&mut set);
                get_window_children_not_in_set(&me, &before, &mut set);
                align_window_set_to_window(&set, None);
                w.hide_window();
            }
            // The date, funds and population texts (WinTextInterface 0x212cdc1f).
            if let Some(mp) = &main {
                *self.clock_text.borrow_mut() = mp.get_child_as_recursive(1, 0x212c_dc1f);
            }
            *self.budget_text.borrow_mut() = me.get_child_as_recursive(0x09e4_18fe, 0x212c_dc1f);
            *self.population_text.borrow_mut() = me.get_child_as_recursive(0xc9e4_1918, 0x212c_dc1f);
            // The news ticker (key 0x2a2aed99, id 0xca2aedc0, as WinGenInterface).
            get_window_children_set(&me, &mut set);
            let tw = crate::app_statics::create_window_from_script_iid(
                &add_gui_key(0x2a2a_ed99),
                &me,
                0xca2a_edc0,
                ADD_GUI_IID_WIN_GEN,
            );
            ticker_init(&ticker, tw.as_ref());
            let before = std::mem::take(&mut set);
            get_window_children_not_in_set(&me, &before, &mut set);
            align_window_set_to_window(&set, None);
            let tw = tw.expect("the ticker window (not checked)");
            tw.hide_window();
            self.add_gui_keep(None, &tw);
            self.panel_windows.borrow_mut()[1].push(tw.clone());
            self.panel_windows.borrow_mut()[2].push(tw.clone());
            let tc = tw
                .get_parent_win()
                .and_then(|p| p.get_child_window_from_id_recursive(0xaa23_1508))
                .expect("the ticker's sibling 0xaa231508 (not checked)");
            tc.hide_window();
            clear_accept_focus_flag_recursive(&tc);
            self.add_gui_keep(None, &tc);
            // The five panels: SetFlag(0x800, 1), PullToFront, SetFlag(0x800, 0) on each first window.
            for i in 0..5 {
                let w = self.panel_windows.borrow()[i].first().cloned().expect("panel window (not checked)");
                w.set_flag(0x800, true);
                w.pull_to_front();
                w.set_flag(0x800, false);
            }
            // The panel held in `panel_4b0` (0x4bc906b5, id 0x6a64e3c0).
            get_window_children_set(&me, &mut set);
            let w = crate::app_statics::create_window_from_script_iid(
                &add_gui_key(0x4bc9_06b5),
                &me,
                0x6a64_e3c0,
                ADD_GUI_IID_WIN,
            );
            *self.panel_4b0.borrow_mut() = w.clone();
            let before = std::mem::take(&mut set);
            get_window_children_not_in_set(&me, &before, &mut set);
            align_window_set_to_window(&set, None);
            if let Some(w) = &w {
                clear_accept_focus_flag_recursive(w);
                w.pull_to_front();
                w.hide_window();
            }
            // The map view (0x2bc9060f, id 0x4200), held in `map_view`.
            get_window_children_set(&me, &mut set);
            let w = if super::classic_panels_replaced() {
                add_gui_windowless_map_view(&me)
            } else {
                crate::app_statics::create_window_from_script_iid(
                    &add_gui_key(0x2bc9_060f),
                    &me,
                    0x4200,
                    ADD_GUI_IID_WIN,
                )
            };
            let before = std::mem::take(&mut set);
            get_window_children_not_in_set(&me, &before, &mut set);
            align_window_set_to_window(&set, None);
            if let Some(w) = &w {
                w.pull_to_front();
                if let Some(mv) = ::av_ui::win_map_view::WinMapView::concrete(w) {
                    mv.init_window();
                }
                w.hide_window();
                clear_accept_focus_flag_recursive(w);
            }
            add_gui_set_map_view(self, w);
            // The graphs (0x6bc9065a, id 0xa4a8176).
            get_window_children_set(&me, &mut set);
            let w = crate::app_statics::create_window_from_script_iid(
                &add_gui_key(0x6bc9_065a),
                &me,
                0x0a4a_8176,
                ADD_GUI_IID_WIN,
            );
            *self.o2a.graphs_window.borrow_mut() = w.clone();
            let before = std::mem::take(&mut set);
            get_window_children_not_in_set(&me, &before, &mut set);
            align_window_set_to_window(&set, None);
            if let Some(w) = &w {
                w.pull_to_front();
                w.hide_window();
                clear_accept_focus_flag_recursive(w);
                let gp = ::av_ui::graphs_view_win_proc::GraphsViewWinProc::new(Some(w.clone()));
                *self.graphs_panel.borrow_mut() = Some(gp.clone());
                gp.init();
            }
            // The building select (0x6bc61f19, id 0xabc619d2).
            get_window_children_set(&me, &mut set);
            let w = crate::app_statics::create_window_from_script_iid(
                &add_gui_key(0x6bc6_1f19),
                &me,
                0xabc6_19d2,
                ADD_GUI_IID_WIN,
            );
            *self.o2a.building_select_window.borrow_mut() = w.clone();
            let before = std::mem::take(&mut set);
            get_window_children_not_in_set(&me, &before, &mut set);
            align_window_set_to_window(&set, None);
            if let Some(w) = &w {
                w.pull_to_front();
                w.hide_window();
                clear_accept_focus_flag_recursive(w);
                let bs = ::av_ui::building_select_win_proc::BuildingSelectWinProc::new(Some(w.clone()));
                *self.building_select_panel.borrow_mut() = Some(bs.clone());
                bs.init();
            }
            // The budget UI window proc, held in `panel_468`.
            let budget = ::av_ui::budget_ui_win_proc::BudgetUIWinProc::new();
            *self.panel_468.borrow_mut() = Some(budget.clone() as Rc<dyn SubPanel468>);
            budget.init();
            // The cursor callout (`cursor_callout`): text/title font styles, hidden, background
            // 0x14416190, the icon 0x14416160 (`cursor_icon`), then added as a child.
            let callout = ::av_advisors::win_callout_box::WinCalloutBox::new();
            let co: Rc<dyn WinCalloutBoxInterface> = callout.clone();
            *self.cursor_callout.borrow_mut() = Some(co.clone());
            co.set_text_font_style(0xa85f_1a83);
            co.set_title_font_style(0xe9c8_6c9d);
            let cw = co.as_igz_win().expect("callout AsIGZWin");
            cw.hide_window();
            let bg = ::av_lib::sl_buffer::SLBuffer::from_ids(0x856d_dbac, 0x46a0_06b0, 0x1441_6190, 1, false);
            if let Some(b) = bg.buffer.clone() {
                co.set_background_image(Some(&b), -1, -1);
            }
            let icon = ::av_lib::sl_buffer::SLBuffer::from_ids(0x856d_dbac, 0x46a0_06b0, 0x1441_6160, 1, false);
            *self.o2a.cursor_icon.borrow_mut() = icon.buffer.clone();
            me.child_add(&cw);
            // The cost indicator bitmap window and its 128x32 buffer (`cost_buffer`).
            {
                use av_win::controls::bmp::{WinBMP, WinBMPInterface};
                let bmp = WinBMP::new();
                *self.cost_bmp.borrow_mut() = Some(bmp.clone() as Rc<dyn WinBMPInterface>);
                bmp.set_win_bmp_flag(6, true);
                let bw = bmp.as_igz_win().expect("cGZWinBMP AsIGZWin");
                bw.set_flag(0x200000, true);
                bw.set_flag(4, true);
                bw.hide_window();
                *self.cost_buffer.borrow_mut() = None;
                if let Some(b) = ctx().try_gs().and_then(|gs| gs.create_buffer()) {
                    b.init(128, 32, graphic::color_type::BufferColorType::from_packed(1));
                    let a = b.get_buffer_area();
                    let r =
                        framework::math::Rect { left: 0, top: 0, right: a.right - a.left, bottom: a.bottom - a.top };
                    let gb: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(b));
                    *self.cost_buffer.borrow_mut() = Some(gb.clone());
                    bmp.set_bmp(Some(gb));
                    bmp.set_image_area(&r);
                }
                me.child_add(&bw);
            }
            // The advisor popup tracker, then Init.
            let tracker = ::av_ui::advisor_popup::AdvisorPopupTracker::new();
            *self.o2a.advisor_popup_tracker.borrow_mut() = Some(tracker.clone() as Rc<dyn Member4d0>);
            tracker.init();
            // Builds the alert border from its class object (id 0xca5d3294), sized to the view, with id 0x6a5e44b6. If creation fails, nothing is added.
            if let Some(aw) =
                av_win::com::get_class_object(CLSID_WIN_ALERT_BORDER, IID_WIN_ALERT_BORDER).and_then(|o| o.as_win())
            {
                aw.set_area(0, 0, me.get_w(), me.get_h());
                aw.set_id(ID_ALERT_BORDER);
                aw.set_flag(0x1_0000, false);
                aw.set_flag(0x200000, true);
                aw.set_flag(4, true);
                me.child_add(&aw);
            }
            // The compass (0xea8cad14 as WinGenInterface) gets a new CompassWinProc.
            if let Some(c) = me.get_child_as_recursive(0xea8c_ad14, ADD_GUI_IID_WIN_GEN)
                && let Some(g) = as_win_gen(&*c)
            {
                g.set_win_proc(Some(
                    ::av_ui::compass_win_proc::CompassWinProc::new() as Rc<dyn av_win::win::WinProcInterface>
                ));
            }
            let established = ctx().city().get_established();
            if !established {
                self.o2c.current_panel.set(0);
                self.show_panel(0);
                if let Some(mp) = &main {
                    av_win::controls::utils::set_window_enabled(&**mp, 0x9988_7766, false);
                    av_win::controls::utils::set_window_enabled(&**mp, 0x8b96_b73e, false);
                }
            }
        }
    }

    /// Initialises the news ticker on the ticker window. The window is handled through the general window interface, obtained by querying the window.
    fn ticker_init(t: &::av_ui::news_ticker_win_proc::NewsTickerWinProc, w: Option<&WinRef>) {
        t.init(w.and_then(av_win::controls::r#gen::as_win_gen_rc));
    }

    /// The data panel's root window id.
    const DATA_PANEL_ROOT_ID: u32 = 0xaa32_bce6;
    /// The map view's window id.
    const MAP_VIEW_ID: u32 = 0x4200;

    /// The map view for the HTML HUD: the data-view state and the city overlay without the data panel. No UI script
    /// is loaded; an empty hidden holder with the panel root's id stands where the panel was, so the map view's
    /// lookups of its panel windows stay inside it and find nothing.
    fn add_gui_windowless_map_view(view: &WinRef) -> Option<WinRef> {
        let holder: WinRef = av_win::win::new_gzwin();
        holder.set_id(DATA_PANEL_ROOT_ID);
        holder.set_flag(av_win::flags::VISIBLE, false);
        if !view.child_add(&holder) {
            return None;
        }
        let map: WinRef = ::av_ui::win_map_view::WinMapView::new_windowless();
        map.set_id(MAP_VIEW_ID);
        holder.child_add(&map).then_some(map)
    }

    /// The map view window goes into `map_view`; the member is an object here.
    /// The out pointer of the window-from-script creation is `map_view` itself (released first).
    fn add_gui_set_map_view(v: &View3DWin, w: Option<WinRef>) {
        *v.map_view.borrow_mut() = w;
    }

    // ---- R-O2-02d: ids and helpers of ProcessCommand / MinimizeUI / SetCursorTextPosition3D ----

    /// `MinimizeUI`: the child of the view `SetWindowVisible` shows when minimized (0xea8c5a14).
    pub const MINIMIZE_UI_WINDOW: u32 = 3_935_087_892;
    /// `ProcessCommand`: the `InvokeCatalogItemCommand` command of the catalog-item cases.
    pub const PC_CATALOG_ITEM_COMMAND: u32 = 1_781_212_255;
    /// `ProcessCommand` 1788042472: the StandardMessage type posted to `SL::spMS2`.
    pub const PC_MESSAGE_662344548: u32 = 662_344_548;
    /// `ProcessCommand` 1789525585: the `SL::spPreferences` byte it flips (`v66[3850]`).
    pub const PREF_3850: usize = 3850;

    /// Returns whether the city is established. The city is not null-checked.
    fn established_city() -> bool {
        ctx().city().get_established()
    }

    /// Reports whether the given key is held down right now, read through the window manager's keyboard.
    fn is_key_down_now_static(key: u32) -> bool {
        av_win::services::wm().is_some_and(|m| m.keyboard().is_key_down_now(key))
    }

    /// Service accessor for the animation tick manager (`::av_lib::sl_accessor::atm`).
    fn sl_atm() -> Option<Rc<dyn av_iface::AnimationTickManagerInterface>> {
        ::av_lib::sl_accessor::atm_typed()
    }

    /// Projects a point to 2D viewport coordinates (out-parameters as float arrays) and reads
    /// the zoom field on the view-utilities service, the renderer's `view_utilities::ViewUtilitiesCell`.
    pub trait ViewUtilitiesProject {
        fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]);
        /// The zoom.
        fn zoom_f14(&self) -> i32;
    }
    impl ViewUtilitiesProject for ::av_render::view_utilities::ViewUtilitiesCell {
        fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]) {
            self.borrow().project_point_to_viewport_coordinates_2d(p);
        }
        fn zoom_f14(&self) -> i32 {
            self.borrow().zoom
        }
    }
    /// `SL::spViewUtilities` as the renderer's `ViewUtilities`.
    fn view_utilities() -> Option<Rc<dyn ViewUtilitiesProject>> {
        ::av_render::view_utilities::ViewUtilitiesCell::concrete(&ctx().try_view_utilities()?)
            .map(|c| c as Rc<dyn ViewUtilitiesProject>)
    }

    fn new_view_input_control_sign_label_demolish() -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_sign_label_demolish::ViewInputControlSignLabelDemolish::new().into_rc()
    }
    fn new_view_input_control_label_tool() -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_label_tool::ViewInputControlLabelTool::new_rc()
    }
    fn new_view_input_control_sign_tool() -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_sign_tool::ViewInputControlSignTool::new_rc()
    }
    fn new_view_input_control_demolish() -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_demolish::ViewInputControlDemolish::new().into_rc()
    }
    fn new_view_input_control_query(ty: u32, radius: u32) -> Rc<dyn ViewInputControlInterface> {
        crate::view_input_control_query::ViewInputControlQuery::new_rc(ty.cast_signed(), radius)
    }

    /// The set and the catalog state index (0 through 5) of a building-menu button.
    /// `v5` is p2 as a 64-bit value, compared against `v5 > 55` and `v5 == 2312983557`.
    pub fn building_menu_set(value: i64) -> (std::collections::BTreeSet<u32>, Option<usize>) {
        let (types, state): (&[u32], Option<usize>) = if value > 55 {
            if value <= 160_630_536 {
                match value {
                    66 => (&[5379, 5380, 5381, 5382], Some(3)),
                    56 => (&[5378], Some(1)),
                    _ => (&[], None),
                }
            } else {
                match value {
                    2_312_983_557 => (&[5383], Some(2)),
                    160_630_537 => (&[5386], Some(5)),
                    _ => (&[], None),
                }
            }
        } else {
            match value {
                55 => (&[5376, 5377], Some(0)),
                3 => (&[4102], Some(4)),
                52 => (&[5387], None),
                _ => (&[], None),
            }
        };
        (types.iter().copied().collect(), state)
    }

    // ---- R-O2-02c redo: Shutdown, DoMessage(Message&), DoMessage(Message2*) --------

    /// Window message type codes handled by the view's message dispatch.
    pub const MSG_MOUSE_EXIT_VIEW: u32 = 16;
    pub const MSG_CHEAT_CODE: u32 = <msg::Cheat as MessageId>::ID;
    pub const MSG_CATALOG_ITEM: u64 = 0x49d9_93d4;
    pub const MSG_ADVICE_LINKS: [u32; 3] = [
        <av_api::msg::Msg6a5bdfcd as av_api::msg::MessageId>::ID,
        <av_api::msg::Msg6a720993 as av_api::msg::MessageId>::ID,
        <av_api::msg::Msgea5bdfbc as av_api::msg::MessageId>::ID,
    ];
    pub const MSG_CLOCK_HOVER: u32 = 13;
    pub const MSG_MOUSE_ENTER_VIEW: u32 = 19;
    pub const MSG_MOUSE_LEAVE_VIEW: u32 = 20;
    pub const MSG_HTML_LINK: u32 = 0xe4a8_5d91;
    /// The key envelope `{27, target, kind, &original}`: kinds 4 (char, sent as a key down with 0x20000000), 5 (down) and 6 (up).
    pub const KEY_KIND_CHAR: u64 = 4;
    pub const KEY_KIND_DOWN: u64 = 5;
    pub const KEY_KIND_UP: u64 = 6;
    pub const KEY_CHAR_FLAG: u32 = 0x2000_0000;

    /// `InterfaceId` ID that marks a command-dispatcher message when querying a message for an interface.
    pub const IID_COMMAND_DISPATCHER_MESSAGE: u32 = 0x4b99_446a;
    pub const M2_REDRAW_ZOOM: u32 = 0xa6b7_9602;
    pub const M2_REDRAW: u32 = 0xa6b7_9612;
    pub const M2_HIDDEN_PAUSE: u32 = 0xa6b7_9621;
    pub const M2_ALERT_ON: u32 = 0xaa1b_2002;
    pub const M2_ALERT_OFF: u32 = 0xca1b_1e64; // Alert-off message id.
    pub const M2_BUDGET_FAILURE: u32 = 0xaa5c_f1e3;
    pub const M2_PAUSE_CHANGED: [u32; 3] = [0xaa7f_b7e0, 0xabbb_ca64, 0x4a7f_b7e2];
    pub const M2_MISSION_PROGRESS: u32 = 0xabbb_ca64;
    pub const M2_MISSION_DONE: u32 = 0xac08_3d7d;
    pub const M2_LOAD: u32 = 0x26c6_3341;
    pub const M2_REMOVE_CONTROLS: u32 = 0x26c6_3343;
    pub const M2_SAVE: u32 = 0x26c6_3344;
    pub const M2_BUDGET: [u32; 3] = [0x0772_fad4, 0x08da_c3e7, 0x08da_c3e8];
    pub const M2_CITY_NAME: u32 = 0x0ab9_9380;
    pub const M2_FORCE_REDRAW: u32 = 0x06cd_b65b;
    pub const M2_PRE_CITY_INIT: u32 = 0x26d3_1ec0;
    pub const M2_POST_CITY_INIT: u32 = 0x26d3_1ec1;
    pub const M2_CITY_SHUTDOWN: u32 = 0x26d3_1ec2;
    pub const M2_CITY_ESTABLISHED: u32 = 0x26d3_1ec4;
    pub const M2_CITY_OBLITERATED: u32 = 0x26d3_1ec5;
    pub const M2_SPEED_BUTTONS: u32 = 0x4a7f_b7e9;
    pub const M2_PROGRESS_CAPTION: u32 = 0x4a44_667f;
    pub const M2_MAYOR_RATING: u32 = 0x6695_6816;
    pub const M2_CLOCK_24: u32 = 0x4477_8231;
    pub const M2_AMBIENT_LIGHT: u32 = 0x4477_8233;
    pub const M2_SIM_CLOCK: u32 = 0x6695_6814;
    /// Index of the render-property boolean that the city sets around its load. Records are 64
    /// bytes with the value in a fixed slot, so the byte position 0x738 maps to index
    /// (0x738 - 0x38) / 64 = 28.
    pub const RP_BOOL_1848: u32 = (0x738 - 0x38) / 64;
    /// The main-panel child GetChildAs(0xc998bb81, WinBtnInterface 0x8810) that flashes while paused.
    pub const PAUSE_BUTTON: u32 = 0xc998_bb81;
    pub const PAUSE_FLASH_COUNT: u32 = 0xffff_fff0;
    pub const PAUSE_FLASH_PERIOD: u32 = 1000;
    /// The alert border child (`GetChildWindowFromIDRecursive` 0x8991ee08, SetFlag(2, ..)).
    pub const ALERT_BORDER_CHILD: u32 = 0x8991_ee08;
    pub const ALERT_BORDER_FLAG: u32 = 2;
    /// The secondary menu that 0xca1b1e64 closes (`cmpl $0x49923239, 0x368(%r14)`).
    pub const ALERT_SECONDARY_MENU: u32 = 0x4992_3239;
    /// The `GetString` IID of 0x4a44667f, requested as a string.
    pub const IID_PROGRESS_CAPTION_STRING: u32 = 0x089b_7dc8;

    /// Cheat codes unregistered from the cheat-code manager at shutdown, in order.
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const SHUTDOWN_CHEAT_CODES: [u32; 13] = [
        -1_988_909_412i32 as u32,
        -897_858_123i32 as u32,
        -1_434_835_130i32 as u32,
        1_786_390_382,
        -1_997_286_213i32 as u32,
        -1_997_286_212i32 as u32,
        1_251_422_007,
        -1_967_705_938i32 as u32,
        1_769_385_888,
        1_250_043_198,
        1_254_135_494,
        1_254_135_498,
        201_162_852,
    ];
    /// Shutdown: the child window found by its ID is removed.
    pub const SHUTDOWN_CHILD: u32 = (-1_476_217_621i32).cast_unsigned();

    /// Splits a command-line string into its arguments, as the framework's command-line type does.
    fn cheat_cmd_line_args(s: &EngineString) -> Vec<EngineString> {
        framework::cmdline::CmdLine::from_command_line(s.as_str())
            .args()
            .iter()
            .map(|a| EngineString::from_str(a))
            .collect()
    }

    /// After an accelerator matches, a new parameter set is created on the command server. The message's p1, p2 and p3 are appended as unsigned-long variants (`UintPtr`), the command is executed with no output, and the parameter set is released.
    fn execute_accelerator_command(m: &av_win::Message) {
        let cs = ctx().command_server();
        let p = cs.create_command_parameter_set();
        for x in [m.p1, m.p2, m.p3] {
            let v = ::av_lib::property::VariantCom::new().into_rc();
            v.set_val_uint_ptr(x.wrap::<usize>());
            p.append_parameter(&*v);
        }
        cs.execute_command_params(m.msg_type, Some(p), None);
    }

    // The message-void registry (register_message_* / message_*) moved to av_city (step 3a);
    // callers move in step 6.
    pub use ::av_city::message_voids::{
        message_segment, message_string, message_variant, register_message_segment, register_message_string,
        register_message_variant,
    };

    /// At shutdown, removes the view's notification from the cheat-code manager, using the view's
    /// notification target, and unregisters each code in [`SHUTDOWN_CHEAT_CODES`].
    fn ccm_unregister(ccm: &dyn av_iface::sl::CheatCodeManagerInterface) {
        if let Some(t) = VIEW_CCM_TARGET.with(|v| v.borrow_mut().take()) {
            ccm.remove_notification(&t, 0);
        }
        for id in SHUTDOWN_CHEAT_CODES {
            ccm.unregister_cheat_code(id);
        }
    }

    /// At shutdown, unregisters the view's command table from the command server.
    fn command_server_remove_commands() {
        let cs = ctx().command_server();
        cs.unregister_commands(&VIEW3D_COMMAND_TABLE);
    }

    /// At shutdown, removes all auto-message notifications registered for the view's target, in
    /// ascending type order.
    fn auto_notification_remove_all(v: &View3DWin) {
        let Some(t) = VIEW_MSG2_TARGET.with(|x| x.borrow().clone()) else { return };
        let ms2 = ctx().ms2();
        let types: std::collections::BTreeSet<u32> = v.auto_notification.borrow().iter().copied().collect();
        for ty in types {
            ms2.remove_notification(&t, ty);
        }
    }

    /// At shutdown, shuts down the animation tick manager held by the view.
    fn f170_shutdown(o: &dyn av_iface::AnimationTickManagerInterface) {
        o.shutdown();
    }

    /// At shutdown, shuts down the 3D camera held by the view.
    fn shutdown_camera(o: &Rc<RefCell<av_iface::Camera>>) {
        o.borrow_mut().shutdown();
    }

    /// The camera control behind `camera` (every writer stores a `camera_control.rs` object).
    fn camera_control_of(c: &Rc<dyn CameraZoom>) -> Rc<::av_render::camera_control::CameraControlImpl> {
        ::av_render::camera_control::CameraControlImpl::concrete(c).expect("the view's camera is a camera control")
    }

    /// At shutdown, shuts down the camera control held in `camera`.
    fn camera_shutdown(c: &Rc<dyn CameraZoom>) {
        camera_control_of(c).shutdown();
    }

    impl View3DWin {
        /// Shuts the view down. Returns true at once if Init never ran. Otherwise it clears
        /// `paint_enabled`, runs the cleanup, removes the cheat-code manager notification and cheat codes,
        /// empties both view-input-control stacks, releases the key accelerator, removes child
        /// [`SHUTDOWN_CHILD`], shuts down the two lot configuration editors and the coverage helper,
        /// removes the GUI and progress screen, unregisters the command table and message notifications,
        /// and notifies the simulation service. It then shuts down the model maker, the animation tick
        /// manager, the renderer, `view_filter_info`, the camera control, the 3D camera and the simulator,
        /// clears the init flag, and returns the base window's shutdown result. Releasing is done by
        /// dropping the Rc.
        pub fn shutdown_view(&self) -> bool {
            if !self.init_result() {
                return true;
            }
            self.put_paint_enabled(false);
            // The cleanup and the lot configuration editors are not modelled. Those fields are only ever
            // null, so the corresponding branches never run and have no fields here.
            if let Some(ccm) = ctx().try_ccm() {
                ccm_unregister(&*ccm);
            }
            self.remove_all_view_input_controls(true);
            self.remove_all_persistent_view_input_controls();
            drop(self.key_accelerator.borrow_mut().take());
            if let Some(c) = WinInterface::get_child_window_from_id(self, SHUTDOWN_CHILD) {
                WinInterface::child_remove(self, &c);
            }
            self.coverage_helper.shutdown();
            self.remove_gui();
            let ps = self.progress_screen.borrow_mut().take();
            if let Some(ps) = ps {
                ps.shutdown();
            }
            command_server_remove_commands();
            auto_notification_remove_all(self);
            av_lib::sl_accessor::on_view3d_shutdown();
            drop(self.o2a.image_loader.borrow_mut().take());
            let mm = self.model_maker.borrow_mut().take();
            if let Some(mm) = mm {
                mm.shutdown();
            }
            let f170 = self.o2a.animation_tick_manager.borrow_mut().take();
            if let Some(o) = f170 {
                f170_shutdown(&*o);
            }
            let r = self.renderer.borrow_mut().take();
            if let Some(r) = r {
                r.shutdown();
            }
            drop(self.view_filter_info.borrow_mut().take());
            let cam = self.camera.borrow_mut().take();
            if let Some(c) = cam {
                camera_shutdown(&c);
            }
            let s3d = self.o2c.scene_camera.borrow_mut().take();
            if let Some(c) = s3d {
                shutdown_camera(&c);
            }
            drop(self.simulator.borrow_mut().take());
            self.put_init_result(false);
            av_win::win::base::shutdown(self)
        }

        /// Window message dispatch. The tutorial filter runs first and its result is ignored. Message 16
        /// (mouse exit): with a city, disables keyboard and edge scrolling, recalculates scroll velocity,
        /// stops scrolling and sends mouse-exit with 0; returns true (also without a city). Message
        /// 0x230e27ac runs cheat-code processing on p1 with p2's text as a command line. Message 3 with p1
        /// 0x49d993d4: sets focus, invokes the catalog item command (p2, p3, true) and returns true. The
        /// three advice-link messages go to the advice handler, then the base. Messages 19 and 20 set or
        /// clear the 24-hour clock hover flag. Message 13 updates the 24-hour clock hover, then the base.
        /// Message 27 (key envelope) sends key down or up to the controls; if taken it returns true.
        /// Otherwise, for down and up kinds, it runs the key accelerator (`key_accelerator`): a match runs
        /// the command and returns true, anything else returns false. Message 0xe4a85d91 returns the
        /// negation of the URL handler's result for p2. Everything else goes to the base window.
        pub fn do_message_gz(&self, msg: &mut av_win::Message) -> bool {
            ::av_advisors::tutorial_system::filter_ui_command_message(msg);
            let t = msg.msg_type;
            match t {
                MSG_MOUSE_EXIT_VIEW => {
                    if ctx().try_city().is_none() {
                        return true;
                    }
                    self.key_scroll_x.set(0);
                    self.key_scroll_y.set(0);
                    self.put_mouse_scroll_x(0);
                    self.put_mouse_scroll_y(0);
                    self.recalc_scroll_velocity();
                    self.scroll_stop();
                    self.on_mouse_exit(None);
                    return true;
                }
                MSG_CHEAT_CODE => {
                    let text = &*msg.text().expect("cIGZString* p2 (not checked)");
                    let args = cheat_cmd_line_args(text);
                    return self.process_cheat_code(msg.p1.trunc::<u32>(), &args);
                }
                MSG_TYPE_WIN_NOTIFY if msg.p1 == MSG_CATALOG_ITEM => {
                    self.set_focus_self();
                    self.invoke_catalog_item_command(msg.p2.trunc::<u32>(), msg.p3.trunc::<u32>(), true);
                    return true;
                }
                _ if MSG_ADVICE_LINKS.contains(&t) => self.handle_advice_link_message(msg),
                MSG_MOUSE_ENTER_VIEW | MSG_MOUSE_LEAVE_VIEW => {
                    self.o2c.mouse_inside.set(t == MSG_MOUSE_ENTER_VIEW);
                    self.update_24_hour_clock_hover();
                }
                MSG_CLOCK_HOVER => self.update_24_hour_clock_hover(),
                av_win::message::msg::KEY_FILTER_POST if (KEY_KIND_CHAR..=KEY_KIND_UP).contains(&msg.p2) => {
                    let kind = msg.p2;
                    let inner = msg.envelope_inner().expect("the original key message (p3, not checked)");
                    let (key, mut mods) = {
                        let i = inner.borrow();
                        (i.p1.trunc::<u32>(), i.p2.trunc::<u32>())
                    };
                    let is_down = if kind == KEY_KIND_UP {
                        if self.process_key_up(key, mods) {
                            return true;
                        }
                        false
                    } else {
                        if kind == KEY_KIND_CHAR {
                            mods |= KEY_CHAR_FLAG;
                        }
                        if self.process_key_down(key, mods) {
                            return true;
                        }
                        true
                    };
                    if kind == KEY_KIND_DOWN || kind == KEY_KIND_UP {
                        let acc = self.key_accelerator.borrow().clone().expect("+0x1c0 key accelerator (not checked)");
                        if let Some(m) = acc.test_for_accelerator(key, mods, is_down) {
                            execute_accelerator_command(&m);
                            return true;
                        }
                    }
                    return false;
                }
                MSG_HTML_LINK => {
                    let url = &*msg.text().expect("cIGZString* p2 (not checked)");
                    return !::av_automata::html_link_handler::HTMLLinkHandler.do_url(url, std::ptr::null_mut());
                }
                _ => {}
            }
            av_win::win::base::do_message(self, msg)
        }

        /// When a simulator is present, the pause button [`PAUSE_BUTTON`] gets its flag 1 set to the paused state and flashes (0xfffffff0 while paused, otherwise 0, over 1000 ms). Then the speed buttons and the alert border are updated.
        fn do_message2_pause_changed(&self) {
            let sim = self.simulator.borrow().clone();
            if let Some(sim) = sim {
                let panel = self.main_panel.borrow().clone().expect("+0x280 main panel (not checked)");
                if let Some(w) = panel.get_child_as(PAUSE_BUTTON, av_win::ids::IID_IGZWINBTN)
                    && let Some(b) = av_win::controls::btn::as_btn(&*w)
                {
                    use av_win::controls::btn::WinBtnInterface;
                    b.set_btn_flag(1, sim.is_paused());
                    b.flash(if sim.is_paused() { PAUSE_FLASH_COUNT } else { 0 }, PAUSE_FLASH_PERIOD);
                }
            }
            self.update_speed_buttons();
            self.update_alert_border();
        }

        /// Sets flag 2 on the alert-border child [`ALERT_BORDER_CHILD`] without a null check, then updates the alert border.
        fn do_message2_alert(&self, on: bool) {
            let c = WinInterface::get_child_window_from_id_recursive(self, ALERT_BORDER_CHILD)
                .expect("child 0x8991ee08 (not checked)");
            c.set_flag(ALERT_BORDER_FLAG, on);
            self.update_alert_border();
        }

        /// Second-message target of the view. Command messages go to `process_command`; otherwise the message type is matched, each case handling a single type. Always returns true.
        pub fn do_message2(&self, m: &MessageRef) -> bool {
            let t = m.get_type();
            if let Some(c) = av_iface::sl::command_message_face(m) {
                // Takes the command's parameters and output from the message.
                self.process_command(t, &*c.command_parameters(), &*c.command_output());
                return true;
            }
            match t {
                M2_REDRAW_ZOOM | M2_REDRAW => {
                    let rp = ctx().render_properties();
                    if !rp.bool_value(RP_BOOL_1848) {
                        if t == M2_REDRAW_ZOOM {
                            self.update_zoom_buttons();
                            self.add_background_image_to_renderer();
                        }
                        self.do_temporary_sim_hidden_pause();
                        if self.o2c.mouse_inside.get() {
                            let wm = av_win::services::wm().expect("this+0x20 window manager (not checked)");
                            let (x, y) = wm.get_cursor_screen_position();
                            self.on_mouse_move(x, y, self.modifiers.get());
                        }
                    }
                }
                M2_HIDDEN_PAUSE => self.do_temporary_sim_hidden_pause(),
                M2_ALERT_ON => self.do_message2_alert(true),
                M2_ALERT_OFF => {
                    if self.secondary_menu_id() == ALERT_SECONDARY_MENU {
                        self.close_secondary_menu();
                    }
                    self.do_message2_alert(false);
                }
                M2_BUDGET_FAILURE => {
                    if with_utility_services(av_lib::utility::get_popup_modal_dialogs_safe) {
                        self.do_budget_failure();
                    } else {
                        let mut q = self.o2a.deferred_messages.borrow_mut();
                        let queued =
                            q.iter().any(|e| e.as_ref().expect("cRZAutoRefCount (not checked)").get_type() == t);
                        if !queued {
                            q.push_back(Some(m.clone()));
                        }
                    }
                }
                _ if M2_PAUSE_CHANGED.contains(&t) => {
                    self.do_message2_pause_changed();
                    if t == M2_MISSION_PROGRESS {
                        self.update_mission_progress(m.get_unknown().is_some(), m.get_data(1).trunc::<u32>());
                    }
                }
                M2_MISSION_DONE => self.update_mission_progress(m.get_unknown().is_some(), 1),
                M2_LOAD => {
                    let seg = message_segment(&**m, 1);
                    let var = message_variant(&**m, 3);
                    self.do_load(seg.as_ref(), var.as_ref());
                }
                _ if M2_BUDGET.contains(&t) => self.update_budget(),
                M2_CITY_NAME => self.update_city_name(),
                M2_FORCE_REDRAW => {
                    if let Some(r) = self.renderer.borrow().clone() {
                        r.force_full_redraw();
                    }
                }
                M2_PRE_CITY_INIT => self.do_pre_city_init(),
                M2_SPEED_BUTTONS => self.update_speed_buttons(),
                M2_PROGRESS_CAPTION => {
                    if let Some(s) = m.get_string() {
                        let index = m.get_data(1).trunc::<u32>();
                        let ps = self.progress_screen.borrow().clone();
                        if let Some(ps) = ps {
                            ps.set_caption(index, &EngineString::from(s.as_str()));
                        }
                    }
                }
                M2_SAVE => {
                    let seg = message_segment(&**m, 1);
                    self.do_save(seg.as_ref());
                }
                M2_MAYOR_RATING => self.update_mayor_rating_bar(),
                M2_POST_CITY_INIT => self.do_post_city_init(),
                M2_CITY_SHUTDOWN => {
                    self.o2a.deferred_messages.borrow_mut().clear();
                    self.remove_all_view_input_controls(true);
                    self.remove_all_persistent_view_input_controls();
                }
                M2_CITY_ESTABLISHED => self.do_city_established(),
                M2_CITY_OBLITERATED => self.do_city_obliterated(),
                M2_CLOCK_24 => self.update_24_hour_clock(m.get_data(2).trunc::<u32>(), m.get_data(3).trunc::<u32>()),
                M2_AMBIENT_LIGHT => self.update_ambient_light_level(),
                M2_SIM_CLOCK => {
                    self.update_simulation_clock();
                    self.update_population();
                }
                M2_REMOVE_CONTROLS => {
                    self.remove_all_view_input_controls(false);
                }
                _ => {}
            }
            true
        }
    }

    impl Drop for View3DWin {
        fn drop(&mut self) {
            // Release of `map_view`: the Rc drop.
            self.map_view.borrow_mut().take();
        }
    }

    impl framework::object::InterfaceId for View3DWin {
        const IID: u32 = IID_PORT_VIEW3D_WIN;
    }
    framework::role_slot!(View3DWin);

    impl Object for View3DWin {
        // InterfaceId lookup, checked in order: the unknown interface, the window interface, the
        // message-target-2 interface, the window message filter, and the view interface. A matched
        // interface is returned with a reference added through the legacy `query_interface`. Anything
        // else returns false, with no fallback to the base window. The last arm is the concrete class.
        // Unlike the original game, `IID_PORT_SC4_VIEW3D_WIN` is an IID that only this port has. It
        // returns the concrete `View3DWin` so the port's own code can read its members.
        framework::interfaces! { View3DWin {
            dyn Object,
            dyn WinInterface,
            dyn framework::message2::MessageTarget2Interface => |o| {
                Rc::new(ViewMessageTarget2(o.me.clone())) as framework::message2::TargetRef
            },
            dyn av_win::win::WinMessageFilter => |o| view_win_filter(o),
            dyn av_iface::View3DWinInterface,
            struct View3DWin,
        } }
    }

    /// Implements the `View3DWinInterface` interface. Each slot delegates to the inherent method of the same name.
    impl av_iface::View3DWinInterface for View3DWin {
        fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
            View3DWin::as_igz_win(self)
        }
        fn get_renderer(&self) -> Option<Rc<dyn Render3DInterface>> {
            View3DWin::get_renderer(self)
        }
        fn get_model_maker(&self) -> Option<Rc<ModelMaker>> {
            View3DWin::get_model_maker(self)
        }
        fn get_view_manager(&self) -> Option<Rc<dyn ViewManager>> {
            View3DWin::get_view_manager(self)
        }
        fn process_command(
            &self,
            command_id: u32,
            command_parameters: &dyn av_iface::CommandParameterSetInterface,
            command_output: &dyn av_iface::CommandParameterSetInterface,
        ) -> bool {
            View3DWin::process_command(self, command_id, command_parameters, command_output)
        }
        fn set_zoom(&self, zoom: i32) -> bool {
            View3DWin::set_zoom(self, zoom)
        }
        fn zoom_in(&self) -> bool {
            View3DWin::zoom_in(self)
        }
        fn zoom_out(&self) -> bool {
            View3DWin::zoom_out(self)
        }
        fn set_zoom_limits(&self, min_zoom: i32, max_zoom: i32) -> bool {
            View3DWin::set_zoom_limits(self, min_zoom, max_zoom)
        }
        fn can_zoom_in(&self) -> bool {
            View3DWin::can_zoom_in(self)
        }
        fn can_zoom_out(&self) -> bool {
            View3DWin::can_zoom_out(self)
        }
        fn set_rotation(&self, rotation: i32) -> bool {
            View3DWin::set_rotation(self, rotation)
        }
        fn rotate_left(&self) -> bool {
            View3DWin::rotate_left(self)
        }
        fn rotate_right(&self) -> bool {
            View3DWin::rotate_right(self)
        }
        fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> bool {
            View3DWin::set_zoom_and_rotation(self, zoom, rotation)
        }
        fn get_current_view_filter_info(&self) -> Option<Rc<ViewFilterInformation>> {
            self.current_view_filter_info()
        }
        fn set_current_view_filter_info(&self, view_filter_information: Option<&Rc<ViewFilterInformation>>) -> bool {
            let info = view_filter_information.cloned();
            View3DWin::set_current_view_filter_info(self, &info)
        }
        fn get_current_view_level_info(&self, out_view_level_information: &mut ViewLevelInfo) {
            View3DWin::get_current_view_level_info(self, out_view_level_information);
        }
        fn set_current_view_level_info(&self, view_level_information: &mut ViewLevelInfo) {
            View3DWin::set_current_view_level_info(self, view_level_information);
        }
        fn get_current_view_level(&self) -> i32 {
            View3DWin::get_current_view_level(self)
        }
        fn set_current_view_level(&self, view_level: u32) {
            View3DWin::set_current_view_level(self, view_level);
        }
        fn get_current_view_input_control(&self) -> Option<Rc<dyn ViewInputControlInterface>> {
            View3DWin::get_current_view_input_control(self)
        }
        fn set_current_view_input_control(
            &self,
            view_input_control: Option<&Rc<dyn ViewInputControlInterface>>,
            stack_operation: av_iface::View3DWin_ViewInputControlStackOperation,
        ) -> bool {
            View3DWin::set_current_view_input_control(self, view_input_control, stack_operation.0)
        }
        fn remove_current_view_input_control(&self, keep_persistent: bool) -> bool {
            View3DWin::remove_current_view_input_control(self, keep_persistent)
        }
        fn remove_all_view_input_controls(&self, keep_persistent: bool) -> bool {
            View3DWin::remove_all_view_input_controls(self, keep_persistent)
        }
        fn add_persistent_view_input_control(
            &self,
            view_input_control: Option<&Rc<dyn ViewInputControlInterface>>,
        ) -> bool {
            View3DWin::add_persistent_view_input_control(self, view_input_control)
        }
        fn remove_persistent_view_input_control(
            &self,
            view_input_control: Option<&Rc<dyn ViewInputControlInterface>>,
        ) -> bool {
            View3DWin::remove_persistent_view_input_control(self, view_input_control)
        }
        fn remove_all_persistent_view_input_controls(&self) -> bool {
            View3DWin::remove_all_persistent_view_input_controls(self)
        }
        fn get_key_accelerator(&self) -> Option<Rc<dyn WinKeyAcceleratorInterface>> {
            View3DWin::get_key_accelerator(self)
        }
        fn set_key_accelerator(&self, accelerator: Option<&Rc<dyn WinKeyAcceleratorInterface>>) {
            View3DWin::set_key_accelerator(self, accelerator);
        }
        fn set_scrolling(&self, enabled: bool, angle: f32, speed: f32) {
            View3DWin::set_scrolling(self, enabled, angle, speed);
        }
        fn scroll_stop(&self) -> bool {
            View3DWin::scroll_stop(self)
        }
        fn kill_keyboard_scrolling(&self) {
            View3DWin::kill_keyboard_scrolling(self);
        }
        fn pick_terrain(&self, x: i32, y: i32, out_position: &mut [f32; 3], include_occupants: bool) -> bool {
            View3DWin::pick_terrain(self, x, y, out_position, include_occupants)
        }
        fn pick_occupant(&self, x: i32, y: i32) -> Option<Rc<dyn OccupantInterface>> {
            self.pick_occupant_at(x, y)
        }
        fn display_terrain_pick_debug_string(&self, x: i32, y: i32) {
            View3DWin::display_terrain_pick_debug_string(self, x, y);
        }
        fn get_terrain_query_enabled(&self) -> bool {
            View3DWin::get_terrain_query_enabled(self)
        }
        fn set_cursor_text(
            &self,
            x: u32,
            y: u32,
            string: Option<&EngineString>,
            string_2: Option<&EngineString>,
            cursor_text_icon: av_iface::View3DWin_CursorTextIcon,
        ) {
            View3DWin::set_cursor_text(self, x, y, string, string_2, cursor_text_icon.0);
        }
        fn clear_cursor_text(&self, cursor_text_id: u32) {
            View3DWin::clear_cursor_text(self, cursor_text_id);
        }
        fn set_cost_indicator(&self, cost: u32) {
            View3DWin::set_cost_indicator(self, cost);
        }
        fn set_cost_indicator_with_cost(&self, cost: u32, cost_2: u32) {
            View3DWin::set_cost_indicator2(self, cost, cost_2);
        }
        fn clear_cost_indicator(&self, clear_pending: bool) {
            View3DWin::clear_cost_indicator(self, clear_pending);
        }
        fn set_error_report_string(&self, report: &str) {
            View3DWin::set_error_report_string(self, report);
        }
        fn get_global_effect_trigger_state(&self, global_effect_id: u32) -> bool {
            View3DWin::get_global_effect_trigger_state(self, global_effect_id)
        }
        fn assert_global_effect_trigger(&self, global_effect_id: u32) {
            View3DWin::assert_global_effect_trigger(self, global_effect_id);
        }
        fn retract_global_effect_trigger(&self, global_effect_id: u32) {
            View3DWin::retract_global_effect_trigger(self, global_effect_id);
        }
        fn get_coverage_helper(&self) -> Option<Rc<CoverageRadiusEffectHelper>> {
            Some(self.coverage_helper.clone())
        }
        fn set_cursor_text_position3_d(&self, position: &Vector3) {
            View3DWin::set_cursor_text_position_3d(self, &[position.x, position.y, position.z]);
        }
        fn get_last_selected_building(&self) -> i32 {
            View3DWin::get_last_selected_building(self).cast_signed()
        }
        fn get_last_selected_lot(&self) -> i32 {
            View3DWin::get_last_selected_lot(self).cast_signed()
        }
        fn set_last_selected_building(&self, building_id: u32) {
            View3DWin::set_last_selected_building(self, building_id);
        }
        fn set_last_selected_lot(&self, lot_id: u32) {
            View3DWin::set_last_selected_lot(self, lot_id);
        }
        fn minimize_ui(&self, hidden: bool) -> bool {
            View3DWin::minimize_ui(self, hidden)
        }
        fn show_mission_status_panel(&self, mission_id: u32) {
            View3DWin::show_mission_status_panel(self, mission_id);
        }
        fn hide_mission_status_panel(&self) {
            View3DWin::hide_mission_status_panel(self);
        }
        fn update_mission_status_panel(&self) {
            View3DWin::update_mission_status_panel(self);
        }
        fn close_secondary_menu(&self) {
            View3DWin::close_secondary_menu(self);
        }
        fn close_tertiary_menu(&self) {
            View3DWin::close_tertiary_menu(self);
        }
    }

    impl WinInterface for View3DWin {
        av_win::impl_win_plumbing!(base);
        // InterfaceId faces exposed by the view: the `View3DWinInterface` face, then the window message filter face (the view's single filter object), then the base window's faces.
        av_win::win_interface_ids! { View3DWin { dyn av_iface::View3DWinInterface, dyn av_win::win::WinMessageFilter } }
        fn as_message_filter(self: Rc<Self>) -> Option<Rc<dyn av_win::win::WinMessageFilter>> {
            Some(view_win_filter(&self))
        }
        /// Base-window slot for message handling. The dispatch logic is in `do_message_gz`.
        fn do_message(&self, m: &mut av_win::Message) -> bool {
            self.do_message_gz(m)
        }
        /// Base-window slot for shutdown. See `shutdown_view`.
        fn shutdown(&self) -> bool {
            self.shutdown_view()
        }
        /// Base-window slot for initialisation. The base window calls it when the view is added as a child.
        fn init(&self) -> bool {
            View3DWin::init(self)
        }
        /// Base-window paint slot.
        fn on_paint(&self) -> bool {
            View3DWin::on_paint(self)
        }
        /// Base-window character-input slot.
        fn on_character(&self, ch: i8) -> bool {
            View3DWin::on_character(self, ch)
        }
        /// Base-window key-down slot. Keys reach the controls through the key envelope (message type 27) in `do_message_gz`, which calls the key-down handler and the key accelerator.
        fn on_key_down(&self, key: u32, flags: u32) -> bool {
            self.on_key_down_3d(key, flags)
        }
        /// Base-window key-up slot.
        fn on_key_up(&self, key: u32, flags: u32) -> bool {
            self.on_key_up_3d(key, flags)
        }
        /// Base-window left mouse-down slot.
        fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
            View3DWin::on_mouse_down_l(self, x, y, flags)
        }
        /// Base-window right mouse-down slot.
        fn on_mouse_down_r(&self, x: i32, y: i32, flags: u32) -> bool {
            View3DWin::on_mouse_down_r(self, x, y, flags)
        }
        /// Base-window left mouse-up slot.
        fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
            View3DWin::on_mouse_up_l(self, x, y, flags)
        }
        /// Base-window right mouse-up slot.
        fn on_mouse_up_r(&self, x: i32, y: i32, flags: u32) -> bool {
            View3DWin::on_mouse_up_r(self, x, y, flags)
        }
        /// Base-window mouse-move slot.
        fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
            View3DWin::on_mouse_move(self, x, y, flags)
        }
        /// Base-window mouse-wheel slot.
        fn on_mouse_wheel(&self, x: i32, y: i32, flags: u32, delta: i32) -> bool {
            View3DWin::on_mouse_wheel(self, x, y, flags, delta)
        }
        /// Handles the pointer leaving this view; `next` is the window it moved onto, if any.
        fn on_mouse_exit(&self, next: Option<&WinRef>) -> bool {
            View3DWin::on_mouse_exit(self, next)
        }
        /// Handles a command code with a 64-bit parameter and returns a bool.
        fn on_command(&self, code: u32, param_value: u64) -> bool {
            self.on_command_3d(code, param_value)
        }
        fn query_interface(&self, iid: u32) -> bool {
            matches!(
                iid,
                IID_IGZ_MESSAGE_TARGET2
                    | IID_IGZUNKNOWN_3D
                    | IID_VIEW3_D_WIN
                    | IID_IGZ_WIN
                    | IID_IGZ_WIN_MESSAGE_FILTER
            )
        }
    }

    impl Message2 for Message2ChangeInputControl {
        framework::delegate! { to self.base;
            fn get_type(&self) -> u32;
            fn set_type(&self, t: u32);
            fn get_has_data(&self, n: usize) -> bool;
            fn get_data(&self, n: usize) -> u64;
            fn set_data(&self, n: usize, v: u64);
            fn get_string(&self) -> Option<String>;
            fn set_string(&self, s: Option<String>);
            fn get_unknown(&self) -> Option<Rc<dyn Object>>;
            fn set_unknown(&self, u: Option<Rc<dyn Object>>);
        }
        /// This face exists only in Avenue. Unlike the original game, the receivers cast
        /// `GetVoid2()` to a
        /// view input control pointer; here the message answers the view input control IID with its
        /// `input_control` (the same object), so a reader holding only the `MessageRef` gets it
        /// typed.
        fn query_message_face(&self, iid: u32) -> Option<framework::DynObj> {
            use framework::object::InterfaceId;
            if iid != <dyn ViewInputControlInterface>::IID {
                return None;
            }
            self.input_control.borrow().clone().map(|o| framework::answer!(dyn ViewInputControlInterface, o))
        }
    }

    #[cfg(test)]
    mod tests_08a {
        use super::*;
        use av_iface::CursorInterface;

        type Log = Rc<RefCell<Vec<String>>>;

        struct Ctl {
            name: &'static str,
            log: Log,
            yes: Vec<usize>,
        }
        impl Ctl {
            // A test double that is handed out as the trait object.
            #[allow(clippy::new_ret_no_self)]
            fn new(name: &'static str, log: &Log, yes: &[usize]) -> Rc<dyn ViewInputControlInterface> {
                Rc::new(Ctl { name, log: log.clone(), yes: yes.to_vec() })
            }
            fn hit(&self, what: &str, slot: usize) -> bool {
                self.log.borrow_mut().push(format!("{}.{}", self.name, what));
                self.yes.contains(&slot)
            }
        }
        impl Object for Ctl {
            // AddRef / Release / RefCount kept as written: they do more than count (a forward
            // to a base, a last-release action, a fake that logs the call)
            fn count_op(&self, op: framework::refcount::Op) -> u32 {
                match op {
                    framework::refcount::Op::AddRef => {
                        self.hit("AddRef", 1);
                        1
                    }
                    framework::refcount::Op::Release => {
                        self.hit("Release", 2);
                        1
                    }
                    framework::refcount::Op::Get => 1,
                }
            }
        }
        impl ViewInputControlInterface for Ctl {
            fn init(&self) -> bool {
                self.hit(&format!("AddSystemService {}", self.name), 3)
            }
            fn shutdown(&self) -> bool {
                self.hit("RemoveSystemService", 4)
            }
            fn get_id(&self) -> u32 {
                unreachable!()
            }
            fn set_id(&self, _a0: u32) {
                unreachable!()
            }
            fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
                unreachable!()
            }
            fn set_cursor(&self, _a0: Option<&Rc<dyn CursorInterface>>) {
                unreachable!()
            }
            fn set_cursor_by_id(&self, _a0: u32) {
                unreachable!()
            }
            fn set_window(&self, window: Option<&Rc<dyn WinInterface>>) {
                assert!(window.is_some());
                self.hit("RemoveFromTick ptr", 10);
            }
            fn is_self_scrolling_view(&self) -> bool {
                unreachable!()
            }
            fn should_stack(&self) -> bool {
                unreachable!()
            }
            fn on_character(&self, _a0: i8) -> bool {
                self.hit("GetOnIdleInterval", 13)
            }
            fn on_key_down(&self, vkey: u32, _a1: u32) -> bool {
                self.hit(&format!("SetOnIdleInterval 0x{vkey:x}"), 14)
            }
            fn on_key_up(&self, vkey: u32, _a1: u32) -> bool {
                self.hit(&format!("OnTick 0x{vkey:x}"), 15)
            }
            fn on_mouse_down_l(&self, _a0: i32, _a1: i32, _a2: u32) -> bool {
                self.hit("OnIdle", 16)
            }
            fn on_mouse_down_r(&self, _a0: i32, _a1: i32, _a2: u32) -> bool {
                unreachable!()
            }
            fn on_mouse_up_l(&self, _a0: i32, _a1: i32, _a2: u32) -> bool {
                unreachable!()
            }
            fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
                self.hit(&format!("OnMouseUpR {x} {y} {modifiers}"), 19)
            }
            fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
                self.hit(&format!("OnMouseMove {x} {y} {modifiers}"), 20)
            }
            fn on_mouse_wheel(&self, _a0: i32, _a1: i32, _a2: u32, _a3: i32) -> bool {
                unreachable!()
            }
            fn on_mouse_exit(&self) -> bool {
                self.hit("OnMouseExit", 22)
            }
            fn activate(&self) {
                self.hit("GetCOMObject", 23);
            }
            fn deactivate(&self) {
                self.hit("GetState", 24);
            }
            fn am_capturing(&self) -> bool {
                unreachable!()
            }
        }

        struct Cam(i32);
        impl CameraZoom for Cam {
            fn virtual_zoom(&self) -> i32 {
                self.0
            }
            fn as_unknown_rc(self: Rc<Self>) -> Option<Rc<dyn Object>> {
                None
            }
            fn scroll_by_viewport_angle(&self, _: f32, _: f32) -> bool {
                unreachable!()
            }
            fn set_view_target_position(&self, _: [f32; 3]) {
                unreachable!()
            }
            fn set_custom_magnification(&self, _: f32) {
                unreachable!()
            }
            fn send_view_change_message(&self) {
                unreachable!()
            }
            fn set_city_size(&self, _: f32, _: f32) {
                unreachable!()
            }
        }

        /// Mouse move handling has no early exit in the persistent control loop, while the stack loop stops at the first control that takes the event. A move of at least 4 pixels from the recorded mouse position sets the drag flag. Without the edge-scroll preference, the edge-scroll fields stay at 0.
        /// On exit, the top of the stack is notified first, then every persistent control from the back.
        #[test]
        fn mouse_move_and_exit_follow_decompile() {
            let log: Log = Rc::new(RefCell::new(Vec::new()));
            let w = View3DWin::blank();
            *w.camera.borrow_mut() = Some(Rc::new(Cam(1)));
            w.put_scroll_stopping(true);
            *w.persistent_view_input_controls.borrow_mut() =
                vec![Ctl::new("p0", &log, &[]), Ctl::new("p1", &log, &[20])];
            *w.view_input_controls.borrow_mut() = vec![Ctl::new("s0", &log, &[]), Ctl::new("s1", &log, &[20])];
            w.put_mouse_down_r_x(10);
            w.put_mouse_down_r_y(10);
            w.put_mouse_scroll_x(1);
            assert!(w.on_mouse_move(13, 7, 5));
            assert!(!w.mouse_r_dragged());
            assert_eq!((w.mouse_scroll_x(), w.mouse_scroll_y()), (0, 0));
            let calls = |log: &Log| -> Vec<String> {
                log.borrow().iter().filter(|l| !l.ends_with(".AddRef") && !l.ends_with(".Release")).cloned().collect()
            };
            assert_eq!(calls(&log), ["p1.OnMouseMove 13 7 5", "p0.OnMouseMove 13 7 5", "s1.OnMouseMove 13 7 5"]);
            log.borrow_mut().clear();
            assert!(w.on_mouse_move(10, 14, 0));
            assert!(w.mouse_r_dragged());
            log.borrow_mut().clear();
            assert!(w.on_mouse_exit(None));
            assert_eq!(calls(&log), ["s1.OnMouseExit", "p1.OnMouseExit", "p0.OnMouseExit"]);
            assert_eq!((w.cursor_x(), w.cursor_y()), (-10000, -10000));
        }
    }

    // Tests zoom and rotation with a stub renderer. Also covers setting zoom limits without a zoom change (a change goes through the view's own dispatch, which a bare test buffer lacks), scrolling without begin/end, and cost indicator paths that do not render.
    #[cfg(test)]
    mod tests_r9 {
        use super::*;

        /// Computes years since the start, with a clamp and a modulo of 10000.
        #[test]
        fn clock_year_arg_formula() {
            assert_eq!(clock_year_arg(2000, 2000), 0);
            assert_eq!(clock_year_arg(2013, 2000), 13);
            assert_eq!(clock_year_arg(12000, 2000), 10000); // the clamp keeps 10000 here
            assert_eq!(clock_year_arg(12001, 2000), 1);
        }

        /// Strip frame index: `((v18 > 29) + v17 * 2) * 37`.
        #[test]
        fn clock_face_frame_formula() {
            assert_eq!(clock_face_frame(0, 0), (0, 0, 37, 37));
            assert_eq!(clock_face_frame(0, 30), (37, 0, 74, 37));
            assert_eq!(clock_face_frame(13, 29), (962, 0, 999, 37));
        }
    }

    /// Pins the constants used by `DoMessage`, `HandleButtonActivated` and `DoPanelCommandGUI`.
    #[cfg(test)]
    mod tests_o2c {
        use super::*;
        use ::av_automata::view_input_control_player_drive::CommandServerExecute;
        use av_iface::prelude::ctx;

        struct Cs(RefCell<Vec<u32>>);
        impl CommandServerExecute for Cs {
            fn execute_command_id(&self, command: u32) -> bool {
                self.0.borrow_mut().push(command);
                true
            }
            fn unregister_commands(&self, _table: &[(u32, &str)]) {
                unreachable!("UnregisterCommands")
            }
            fn convert_command_to_string(
                &self,
                _: u32,
                _: &(dyn av_iface::CommandParameterSetInterface + 'static),
                _: &mut framework::EngineString,
            ) -> bool {
                unreachable!("test fake: convert_command_to_string outside this test")
            }
            fn create_command_parameter_set(
                &self,
            ) -> std::rc::Rc<dyn av_iface::CommandParameterSetInterface + 'static> {
                unreachable!("test fake: create_command_parameter_set outside this test")
            }
            fn enumerate_commands(&self, _: &mut Vec<u32>) {
                unreachable!("test fake: enumerate_commands outside this test")
            }
            fn execute_command(
                &self,
                _: &str,
                _: u32,
                _: Option<&Rc<dyn av_iface::CommandParameterSetInterface>>,
            ) -> i32 {
                unreachable!("test fake: execute_command outside this test")
            }
            fn execute_command_formatted(
                &self,
                _: &str,
                _: Option<&Rc<dyn av_iface::CommandParameterSetInterface>>,
                _: &[i32],
            ) -> i32 {
                unreachable!("test fake: execute_command_formatted outside this test")
            }
            fn execute_command_params(
                &self,
                _: u32,
                _: Option<std::rc::Rc<dyn av_iface::CommandParameterSetInterface + 'static>>,
                _: Option<std::rc::Rc<dyn av_iface::CommandParameterSetInterface + 'static>>,
            ) -> i32 {
                unreachable!("test fake: execute_command_params outside this test")
            }
            fn get_command_dispatcher(&self) -> Option<std::rc::Rc<dyn av_iface::sl::CommandDispatcher + 'static>> {
                unreachable!("test fake: get_command_dispatcher outside this test")
            }
            fn get_command_id(&self, _: &framework::EngineString) -> u32 {
                unreachable!("test fake: get_command_id outside this test")
            }
            fn get_command_info(
                &self,
                _: u32,
                _: &mut framework::EngineString,
                _: Option<&mut framework::EngineString>,
            ) -> bool {
                unreachable!("test fake: get_command_info outside this test")
            }
            fn register_command(&self, _: u32, _: &str, _: Option<&str>) -> bool {
                unreachable!("test fake: register_command outside this test")
            }
            fn register_command_generator(
                &self,
                _: Option<std::rc::Rc<dyn av_iface::sl::CommandGeneratorInterface + 'static>>,
            ) -> bool {
                unreachable!("test fake: register_command_generator outside this test")
            }
            fn register_command_parameter_info(&self, _: u32, _: Option<&str>) -> bool {
                unreachable!("test fake: register_command_parameter_info outside this test")
            }
            fn register_commands(&self, _: &[(u32, &str, Option<&str>)], _: u32) -> bool {
                unreachable!("test fake: register_commands outside this test")
            }
            fn set_command_dispatcher(
                &self,
                _: Option<std::rc::Rc<dyn av_iface::sl::CommandDispatcher + 'static>>,
            ) -> bool {
                unreachable!("test fake: set_command_dispatcher outside this test")
            }
            fn unregister_command(&self, _: u32) -> bool {
                unreachable!("test fake: unregister_command outside this test")
            }
            fn unregister_command_generator(
                &self,
                _: Option<std::rc::Rc<dyn av_iface::sl::CommandGeneratorInterface + 'static>>,
            ) -> bool {
                unreachable!("test fake: unregister_command_generator outside this test")
            }
        }

        fn with_cs(f: impl FnOnce(&Rc<View3DWin>)) -> Vec<u32> {
            let cs = Rc::new(Cs(RefCell::new(Vec::new())));
            ctx().set_command_server(Some(cs.clone() as Rc<dyn CommandServerExecute>));
            ctx().set_city(None);
            let v = View3DWin::blank();
            f(&v);
            ctx().set_command_server(None);

            cs.0.borrow().clone()
        }

        fn button(p2: u32) -> av_win::Message {
            av_win::Message { msg_type: 3, p1: NOTIFY_BUTTON_ACTIVATED, p2: u64::from(p2), p3: 0, obj: None }
        }

        /// Every button in `handle_button_activated` that sends a command (button to command, with zero arguments) is covered. Button 67 maps to command 68.
        #[test]
        fn handle_button_activated_commands() {
            let cases: &[(i32, u32)] = &[
                (1_234_306_154, 1_788_042_423),
                (709_868_296, 1_788_042_441),
                (1_783_610_161, 1_788_042_416),
                (1_246_739_296, 1_788_042_418),
                (160_386_924, 1_788_042_797),
                (194_330_915, 194_512_257),
                (-1_986_479_137, 1_788_042_421),
                (-1_719_109_786, 1_788_042_483),
                (-1_974_486_294, 1_788_042_444),
                (-1_953_056_962, 1_788_042_484),
                (-1_450_225_784, 1_788_042_804),
                (-1_437_252_703, 714_384_822),
                (-1_415_058_166, (-1_412_567_535i32).cast_unsigned()),
                (-912_737_407, 1_788_042_413),
                (-879_410_900, 194_512_263),
                (-900_142_153, 1_788_042_794),
                (-376_293_452, 1_788_042_697),
                (-376_306_540, 1_788_042_426),
                (-375_797_728, 1_788_042_550),
                (-342_539_797, 1_805_125_002),
                (68, 1_788_042_815),
            ];
            for &(b, cmd) in cases {
                let got = with_cs(|v| v.handle_button_activated(None, &button(b.cast_unsigned())));
                assert_eq!(got, vec![cmd], "button {b}");
            }
            // Button 697497388 closes the tertiary menu (none open) and then issues command 1788042734.
            assert_eq!(with_cs(|v| v.handle_button_activated(None, &button(697_497_388))), vec![1_788_042_734]);
            // Button 67 without the service available falls through to command 68.
            assert_eq!(with_cs(|v| v.handle_button_activated(None, &button(67))), vec![1_788_042_815]);
            // Unknown ids and the menu cases without a window do nothing.
            for b in [0u32, 40, 1_270_426_658, 1_771_171_394, 697_436_313, 52, 1, (-335_886_566i32).cast_unsigned()] {
                assert!(with_cs(|v| v.handle_button_activated(None, &button(b))).is_empty(), "button {b}");
            }
        }

        /// Building-menu sets, each with its own catalog state: button 66 covers items 5379 to 5382; 56 covers 5378; 0x89dc4505 covers 5383; 160630537 covers 5386; 55 covers 5376 and 5377; 3 covers 4102; 52 covers 5387 and has no state.
        #[test]
        fn building_menu_sets() {
            let s = |v: &[u32]| v.iter().copied().collect::<std::collections::BTreeSet<u32>>();
            assert_eq!(building_menu_set(66), (s(&[5379, 5380, 5381, 5382]), Some(3)));
            assert_eq!(building_menu_set(56), (s(&[5378]), Some(1)));
            assert_eq!(building_menu_set(i64::from((-1_981_983_739i32).cast_unsigned())), (s(&[5383]), Some(2)));
            assert_eq!(building_menu_set(160_630_537), (s(&[5386]), Some(5)));
            assert_eq!(building_menu_set(55), (s(&[5376, 5377]), Some(0)));
            assert_eq!(building_menu_set(3), (s(&[4102]), Some(4)));
            assert_eq!(building_menu_set(52), (s(&[5387]), None));
            // A sign-extended second argument fails the 64-bit comparison against 2312983557.
            assert_eq!(building_menu_set(-1_981_983_739), (s(&[]), None));
        }

        /// Flag 0x1000 returns false. Type 3 with 678582774 calls `handle_button_activated` and returns true. Type 3 with 678582775 returns true even for an unknown button. Other type-3 messages return false. Type 18 returns true. All other types return false.
        #[test]
        fn do_message_win_dispatch() {
            let w: WinRef = Rc::new(Window::new());
            let mut out = Vec::new();
            let cmds = with_cs(|v| {
                let mut m = button(1_234_306_154);
                out.push(v.do_message_win(Some(&w), &mut m));
                let mut m = av_win::Message { msg_type: 3, p1: NOTIFY_PANEL_BUTTON, p2: 5, p3: 0, obj: None };
                out.push(v.do_message_win(Some(&w), &mut m));
                let mut m = av_win::Message { msg_type: 3, p1: 7, p2: 0, p3: 0, obj: None };
                out.push(v.do_message_win(Some(&w), &mut m));
                let mut m = av_win::Message { msg_type: 18, p1: 0, p2: 0, p3: 0, obj: None };
                out.push(v.do_message_win(Some(&w), &mut m));
                let mut m = av_win::Message { msg_type: 4, p1: 0, p2: 0, p3: 0, obj: None };
                out.push(v.do_message_win(Some(&w), &mut m));
                w.set_flag(WIN_FLAG_1000, true);
                let mut m = button(1_234_306_154);
                out.push(v.do_message_win(Some(&w), &mut m));
            });
            assert_eq!(out, vec![true, true, false, true, false, false]);
            assert_eq!(cmds, vec![1_788_042_423]);
        }

        /// A generic-window menu opened by the secondary or tertiary menu invoke gets the view's message filter, so its button notifications reach `handle_button_activated`. Generic-window flags 4 and 1 are cleared, while its window flags and notification target are left unchanged. A window without the generic-window interface gets nothing.
        #[test]
        fn setup_menu_window_adds_the_view_filter() {
            use av_win::controls::r#gen::{WinGenInterface, as_win_gen};
            let menu = av_win::controls::r#gen::WinGen::new();
            let mw: WinRef = menu.clone();
            menu.set_win_gen_flag(0x5, true);
            let flags_before = (mw.get_flag(1), mw.get_flag(4));
            let plain: WinRef = Rc::new(Window::new());
            let mut handled = Vec::new();
            let cmds = with_cs(|v| {
                v.setup_menu_window(&mw);
                v.setup_menu_window(&plain);
                // A button notifying the menu is translated by the view's filter: 1234306154 becomes command 1788042423.
                let mut m = button(1_234_306_154);
                handled.push(mw.do_message(&mut m));
                let mut m = button(1_234_306_154);
                handled.push(plain.do_message(&mut m));
            });
            assert_eq!(cmds, vec![1_788_042_423]);
            assert_eq!(handled, vec![true, false]);
            let g = as_win_gen(&*mw).expect("cGZWinGen");
            assert!(!g.get_win_gen_flag(4));
            assert!(!g.get_win_gen_flag(1));
            assert_eq!((mw.get_flag(1), mw.get_flag(4)), flags_before);
            assert!(mw.win().notification_target().is_none());
        }

        /// Panel button handling in `DoMessage`.
        #[test]
        fn panel_tables() {
            assert_eq!(PANEL_BUTTON_COMMANDS[0], (1_233_697_898, 1_788_042_408));
            assert_eq!(PANEL_BUTTON_COMMANDS[1], (696_827_013, 1_788_042_292));
            assert_eq!(PANEL_BUTTON_COMMANDS[2], (3_381_181_561, 1_788_042_404));
            assert_eq!(PANEL_BUTTON_COMMANDS[3], (2_307_439_764, 1_788_042_411));
            assert_eq!(
                PANEL_BUTTONS.map(u32::cast_signed),
                [696_827_013, -913_785_735, 1_233_697_898, -1_987_527_532, 696_827_013]
            );
            assert_eq!(O2cMembers::default().current_panel.get(), -1);
        }
    }

    /// Covers setting the text color on the text windows, the first overlay manager used when toggling contour display, and the end of adding the animation recorder.
    #[cfg(test)]
    mod tests_f13 {
        use super::*;
        use ::av_networks::fakes::{
            FakeApplicationInterface, FakeCityInterface, FakeISLWinLocationSaver, FakeOverlayManagerInterface,
            FakeTerrainInterface, FakeTerrainViewInterface,
        };
        use av_iface::prelude::ctx;
        use av_win::controls::text::WinTextInterface;

        struct Prefs(RefCell<Vec<u8>>);
        impl av_iface::app::PreferencesBytesInterface for Prefs {
            fn bytes_mut(&self) -> std::cell::RefMut<'_, [u8]> {
                std::cell::RefMut::map(self.0.borrow_mut(), |v| &mut v[..])
            }
            fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
                std::cell::Ref::map(self.0.borrow(), |v| &v[..])
            }
        }

        /// The dialog of `DoEstablishCityDialog` under a test window manager with an event pump:
        /// the idle hook (the modal loop calls it after every pump) types `city` into the city
        /// edit and ends the modal run with `code`; past 200 turns it ends it with 99, so a
        /// broken loop fails instead of hanging.
        fn run_dialog(
            code: u64,
            city: &str,
            mayor_pref: &str,
        ) -> (bool, Rc<Prefs>, String, Rc<dyn av_iface::ApplicationInterface>) {
            use ::av_ui::establish_city_win_proc as ec;
            use av_win::controls::text_edit::WinTextEditInterface;
            let (wm, _gs) = av_win::testing::setup(800, 600);
            let main = wm.get_main_window().unwrap();
            let me: WinRef = av_win::win::finish_new(Window::new());
            assert!(main.child_add(&me));
            me.set_area(0, 0, 800, 600);
            let g = av_win::controls::r#gen::WinGen::new();
            let dlg: WinRef = g.clone();
            assert!(me.child_add(&dlg));
            dlg.set_area(0, 0, 200, 100);
            let mut edits = Vec::new();
            for id in [ec::ID_CITY_NAME, ec::ID_MAYOR_NAME] {
                let e = av_win::controls::text_edit::new_text_edit(4607);
                e.set_id(id);
                let ew: WinRef = e.clone();
                assert!(dlg.child_add(&ew));
                edits.push(e);
            }
            let mut raw = vec![0u8; 0x470];
            raw[PREF_DIFFICULTY..PREF_DIFFICULTY + 4].copy_from_slice(&1i32.to_le_bytes());
            raw[PREF_MAYOR_NAME..PREF_MAYOR_NAME + mayor_pref.len()].copy_from_slice(mayor_pref.as_bytes());
            let prefs = Rc::new(Prefs(RefCell::new(raw)));
            let app = FakeApplicationInterface::new("app");
            app.ret("GetPreferences", ::av_networks::fakes::Val::obj(prefs.clone() as Rc<av_iface::app::Preferences>));
            let cityf = FakeCityInterface::new("city");
            cityf.ret("GetDifficultyLevel", 2u64);
            let saver = FakeISLWinLocationSaver::new("saver");
            ctx().set_app(Some(app.clone() as Rc<dyn av_iface::ApplicationInterface>));
            ctx().set_city(Some(cityf as Rc<dyn av_iface::CityInterface>));
            ctx().set_win_location_saver(Some(saver as Rc<dyn av_iface::ISLWinLocationSaver>));
            let (canvas, _sender) = av_win::platform::WinEventQueue::new();
            wm.set_canvas(Some(canvas.clone()));
            let step = Rc::new(Cell::new(0));
            {
                let (wm2, dlg2, step, city_edit, city) =
                    (wm.clone(), dlg.clone(), step.clone(), edits[0].clone(), city.to_string());
                av_win::testing::framework_with_idle(&wm, &canvas, move || {
                    step.set(step.get() + 1);
                    match step.get() {
                        1 => {
                            city_edit.set_text_string(&city, false);
                            wm2.end_modal(&dlg2, code);
                        }
                        n if n > 200 => {
                            wm2.end_modal(&dlg2, 99);
                            wm2.process_posted_messages();
                        }
                        _ => wm2.process_posted_messages(),
                    }
                });
            }
            ::av_networks::fakes::log_take();
            let app_dyn = app.clone() as Rc<dyn av_iface::ApplicationInterface>;
            let prefs_dyn = prefs.clone() as Rc<av_iface::app::Preferences>;
            let r = establish_city_dialog(&app_dyn, &prefs_dyn, &me, &dlg);
            let log = ::av_networks::fakes::log_take();
            assert!(step.get() <= 200, "the modal loop did not end with the posted EndModal");
            // The dialog left the view and the focus is back on the view.
            assert!(dlg.get_parent_win().is_none());
            assert!(wm.get_focus().is_some_and(|f| Rc::ptr_eq(&f, &me)));
            assert_eq!(edits[0].get_text_length() as usize, city.len().min(128));
            ctx().set_app(None);
            ctx().set_city(None);
            ctx().set_win_location_saver(None);
            (r, prefs, log, app_dyn)
        }

        fn cstr(b: &[u8], off: usize) -> String {
            String::from_utf8(b[off..].iter().take_while(|&&c| c != 0).copied().collect()).unwrap()
        }

        /// OK (modal result 0): the names and the chosen difficulty into the preferences and the
        /// city, the preferences saved, the city established.
        #[test]
        fn establish_city_dialog_accepted() {
            let (r, prefs, log, _app) = run_dialog(0, "Springfield", "Quimby");
            assert!(r);
            let b = prefs.0.borrow();
            assert_eq!(cstr(&b, PREF_CITY_NAME), "Springfield");
            assert_eq!(cstr(&b, PREF_MAYOR_NAME), "Quimby");
            assert_eq!(i32::from_le_bytes(b[PREF_DIFFICULTY..PREF_DIFFICULTY + 4].try_into().unwrap()), 2);
            let calls: Vec<&str> = log.lines().filter(|l| !l.starts_with("city.GetDifficultyLevel")).collect();
            assert_eq!(
                calls,
                [
                    "city.SetDifficultyLevel(0x1)",
                    "saver.RestoreWindowLocation(ptr,0x1)",
                    "saver.SaveWindowLocation(ptr)",
                    "city.SetDifficultyLevel(0x2)",
                    "city.SetCityName(ptr)",
                    "city.SetCityNameChanged(0x1)",
                    "city.SetMayorName(ptr)",
                    "app.SavePreferences()",
                    "city.SetEstablished(0x1)",
                ],
                "{log}"
            );
        }

        /// Cancel (any other result): nothing written, nothing saved.
        #[test]
        fn establish_city_dialog_cancelled() {
            let (r, prefs, log, _app) = run_dialog(1, "Shelbyville", "");
            assert!(!r);
            let b = prefs.0.borrow();
            assert_eq!(cstr(&b, PREF_CITY_NAME), "");
            assert_eq!(i32::from_le_bytes(b[PREF_DIFFICULTY..PREF_DIFFICULTY + 4].try_into().unwrap()), 1);
            assert!(!log.contains("SavePreferences"), "{log}");
            assert!(!log.contains("SetEstablished"), "{log}");
            assert!(log.contains("saver.SaveWindowLocation"), "{log}");
        }

        #[test]
        fn preference_block_helpers() {
            let p: Rc<av_iface::app::Preferences> = Rc::new(Prefs(RefCell::new(vec![0xaa; 16])));
            pref_strcpy(&*p, 2, b"abc");
            assert_eq!(pref_cstr(&*p, 2), b"abc");
            assert_eq!(p.bytes()[5], 0);
            assert_eq!(p.bytes()[6], 0xaa);
            p.bytes_mut()[8..12].copy_from_slice(&(-7i32).to_le_bytes());
            assert_eq!(pref_i32(&*p, 8), -7);
        }

        #[test]
        fn text_color_goes_to_the_text_face() {
            let t = av_win::controls::text::new_text();
            let w: WinRef = t.clone();
            text_set_color_idx(&w, 0, 0x1234);
            // Without a buffer or GS() the packed colour is 0xff000000 (ConvertNativeToPackedRGB).
            assert_eq!(t.get_text_color_idx(0), Some(0xff00_0000));
        }

        #[test]
        #[should_panic(expected = "cIGZWinText")]
        fn text_color_on_a_plain_window_panics() {
            let w: WinRef = Rc::new(Window::new());
            text_set_color_idx(&w, 0, 0);
        }

        #[test]
        fn terrain_view_overlay_without_terrain() {
            ctx().set_terrain(None);
            assert!(sl_terrain_view_overlay().is_none());
            // A terrain without a view: none either.
            let ter = FakeTerrainInterface::new("ter");
            ctx().set_terrain(Some(ter as Rc<dyn av_iface::TerrainInterface>));
            assert!(sl_terrain_view_overlay().is_none());
            ctx().set_terrain(None);
        }

        #[test]
        fn terrain_view_overlay_adds_and_removes_the_contours() {
            let om = FakeOverlayManagerInterface::new("om");
            om.ret("AddHeightMap", 42u64);
            let view = FakeTerrainViewInterface::new("view");
            view.ret(
                "GetOverlayManager",
                ::av_networks::fakes::Val::obj(om.clone() as Rc<dyn av_iface::OverlayManagerInterface>),
            );
            let ter = FakeTerrainInterface::new("ter");
            ter.ret("GetView", ::av_networks::fakes::Val::obj(view.clone() as Rc<dyn av_iface::TerrainViewInterface>));
            ctx().set_terrain(Some(ter as Rc<dyn av_iface::TerrainInterface>));
            ::av_networks::fakes::log_take();
            let o = sl_terrain_view_overlay().expect("the overlay manager 0");
            assert_eq!(o.add_overlay(CONTOUR_OVERLAY), 42);
            o.remove_overlay(42);
            ctx().set_terrain(None);
            let log = ::av_networks::fakes::log_take();
            assert_eq!(
                log,
                "ter.GetView()\nview.GetOverlayManager(0x0)\nom.AddHeightMap(0x7f94205)\nom.RemoveOverlay(0x2a)\n"
            );
        }

        /// GetOverlayManager(0) null: only a call through it fails (the original's null call).
        #[test]
        #[should_panic(expected = "GetOverlayManager(0)")]
        fn terrain_view_overlay_null_manager_panics_on_call() {
            let view = FakeTerrainViewInterface::new("view");
            let ter = FakeTerrainInterface::new("ter");
            ter.ret("GetView", ::av_networks::fakes::Val::obj(view as Rc<dyn av_iface::TerrainViewInterface>));
            ctx().set_terrain(Some(ter as Rc<dyn av_iface::TerrainInterface>));
            let o = sl_terrain_view_overlay();
            ctx().set_terrain(None);
            o.expect("a wrapper even with a null manager").add_overlay(CONTOUR_OVERLAY);
        }

        /// A parent that keeps each child window it is given (the recorder's Init needs the whole
        /// UI).
        struct Parent {
            win: Window,
            added: RefCell<Vec<WinRef>>,
        }
        impl WinInterface for Parent {
            av_win::impl_win_plumbing!(win);
            fn child_add(&self, child: &WinRef) -> bool {
                self.added.borrow_mut().push(child.clone());
                true
            }
        }

        #[test]
        fn animation_recorder_joins_the_parent() {
            ctx().set_app(None);
            let p = av_win::win::finish_new(Parent { win: Window::new(), added: RefCell::new(Vec::new()) });
            let parent: WinRef = p.clone();
            new_win_animation_recorder(&parent);
            assert_eq!(p.added.borrow().len(), 1);
            let child = p.added.borrow()[0].clone();
            let r = (&*child as &dyn Any)
                .downcast_ref::<::av_ui::win_animation_recorder::WinAnimationRecorder>()
                .expect("a cSC4WinAnimationRecorder");
            // No SL::spSC4: an empty user directory, then "RecordedAnimations/".
            assert_eq!(*r.output_directory.borrow(), "RecordedAnimations/");
            assert_eq!(child.get_id(), ANIMATION_RECORDER_ID);
        }
    }

    #[cfg(test)]
    mod tests_f14 {
        //! F14: `ChangeTerrainType`, `InvokeDisaster`, the realistic filter toggles, the vehicle
        //! catalog command and `AddBuildingsToItemList` with the generated fakes and a real
        //! cSCResExemplar.
        use super::*;
        use ::av_lib::property::PropertyHelp;
        use ::av_networks::fakes::Val;
        use av_iface::prelude::ctx;
        use av_iface::*;

        use ::av_networks::fakes::{
            FakeAutomataManagerInterface, FakeBuildingDevelopmentSimulatorInterface, FakeCityInterface,
            FakeCitySituationManagerInterface, FakeLotConfigurationInterface, FakeLotConfigurationManagerInterface,
            FakeRenderPropertiesInterface, FakeTerrainInterface,
        };

        /// cSLBuffer's `SL::spRM`: no icon resources.
        struct NoIcons;
        impl ::av_lib::sl_buffer::SLBufferResourceManager for NoIcons {
            fn test_for_key(&self, _k: &mut PersistResourceKey) -> bool {
                false
            }
            fn get_resource(
                &self,
                _k: &PersistResourceKey,
                _i: u32,
                _o: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
                _a: u32,
            ) -> bool {
                false
            }
            fn get_private_resource(
                &self,
                _k: &PersistResourceKey,
                _i: u32,
                _o: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
                _a: u32,
            ) -> bool {
                false
            }
        }

        /// `SL::spRM` over a few exemplars, by key instance.
        struct Rm(Vec<(PersistResourceKey, Rc<dyn ResExemplarInterface>)>, Rc<Cell<u32>>);
        impl ::av_res::exemplar_cache::PersistResourceManagerSlots for Rm {
            fn get_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
                self.1.set(self.1.get() + 1);
                assert_eq!(iid, 0xa521_60f5);
                self.0
                    .iter()
                    .find(|(k, _)| k == key)
                    .map(|(_, e)| framework::answer!(dyn ResExemplarInterface, e.clone()))
            }
            fn db_segment_keys(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
                unreachable!()
            }
            fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
                unreachable!()
            }
            fn find_db_segment_for_key(&self, _: &PersistResourceKey) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
                unreachable!()
            }
            fn force_garbage_collection(&self) -> bool {
                unreachable!()
            }
            fn get_available_resource_list(
                &self,
                _: Option<&dyn for<'a> Fn(&'a PersistResourceKey) -> bool>,
            ) -> Option<Vec<PersistResourceKey>> {
                unreachable!()
            }
            fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
                unreachable!()
            }
            fn get_new_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
                unreachable!()
            }
            fn get_private_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
                unreachable!()
            }
            fn register_db_segment_back(&self, _: &Rc<dyn av_iface::PersistDBSegment>) -> bool {
                unreachable!()
            }
            fn save_resource(
                &self,
                _: &Rc<dyn av_iface::PersistResourceInterface>,
                _: &PersistResourceKey,
                _: Option<&Rc<dyn av_iface::PersistDBSegment>>,
            ) -> bool {
                unreachable!()
            }
            fn test_for_key(&self, key: &PersistResourceKey) -> bool {
                self.0.iter().any(|(k, _)| k == key)
            }
            fn unregister_db_segment(&self, _: &Rc<dyn av_iface::PersistDBSegment>) -> bool {
                unreachable!()
            }
        }
        fn install_rm(list: Vec<(PersistResourceKey, Rc<dyn ResExemplarInterface>)>) -> Rc<Cell<u32>> {
            let n = Rc::new(Cell::new(0));
            let rm: Rc<dyn ::av_res::exemplar_cache::PersistResourceManagerSlots> = Rc::new(Rm(list, n.clone()));
            ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(rm))));
            n
        }
        fn key(t: u32, g: u32, i: u32) -> PersistResourceKey {
            PersistResourceKey { type_id: t, group_id: g, instance_id: i }
        }
        fn exemplar(k: PersistResourceKey) -> Rc<::av_lib::sc_res_exemplar::ResExemplar> {
            let e = ::av_lib::sc_res_exemplar::ResExemplar::new();
            e.key.set(k);
            e
        }
        fn holder(e: &::av_lib::sc_res_exemplar::ResExemplar) -> Rc<dyn av_iface::PropertyHolderInterface> {
            e.as_isc_property_holder().expect("holder")
        }

        #[test]
        fn change_terrain_type_sets_the_type_back() {
            ctx().set_terrain(None);
            let v = View3DWin::new_members();
            v.change_terrain_type(); // no SL::spTerrain: nothing
            let t = FakeTerrainInterface::new("terrain");
            t.ret("TerrainType", Val::Int(3));
            ctx().set_terrain(Some(t.clone() as Rc<dyn TerrainInterface>));
            let _ = ::av_networks::fakes::log_take();
            // No spWinAppWin: DoDialog fails and the type read goes back unchanged.
            v.change_terrain_type();
            let log = ::av_networks::fakes::log_take();
            assert!(log.contains("terrain.TerrainType()"), "{log}");
            assert!(log.contains("terrain.SetTerrainType(0x3)"), "{log}");
            ctx().set_terrain(None);
        }

        #[test]
        fn invoke_disaster_without_effect_properties_makes_no_control() {
            let v = View3DWin::new_members();
            let n = install_rm(vec![]);
            assert!(!v.invoke_disaster(0x1234));
            assert_eq!(n.get(), 1);
            // An exemplar with neither the effect name nor the group: no control either.
            let k = key(DISASTER_EXEMPLAR_TYPE, DISASTER_EXEMPLAR_GROUP, 0x55);
            let e = exemplar(k);
            PropertyHelp::set_property_value_uint32(&*holder(&e), PROP_DISASTER_MANAGER, 9);
            install_rm(vec![(k, e.clone() as Rc<dyn ResExemplarInterface>)]);
            assert!(!v.invoke_disaster(0x55));
            assert!(v.get_current_view_input_control().is_none());
            ctx().set_rm(None);
        }

        fn realistic(
            f14: bool,
            realistic_group_allowed: bool,
            always_props: bool,
        ) -> Rc<::av_lib::occupant_filter::RealisticOccupantFilter> {
            let f = ::av_lib::occupant_filter::RealisticOccupantFilter::default().into_rc();
            f.always_buildings.set(f14);
            f.realistic_group_allowed.set(realistic_group_allowed);
            f.always_props.set(always_props);
            f
        }
        fn current_flags(v: &View3DWin) -> (bool, bool, bool) {
            let info = v.view_filter_info.borrow().clone().expect("filter info");
            let f = info;
            let r = framework::object::RoleLookup::role::<::av_lib::occupant_filter::RealisticOccupantFilter>(&f)
                .expect("realistic");
            (r.always_buildings.get(), r.realistic_group_allowed.get(), r.always_props.get())
        }

        #[test]
        fn realistic_filter_toggles() {
            let v = View3DWin::new_members();
            let set = |f: Rc<::av_lib::occupant_filter::RealisticOccupantFilter>| {
                let f: Rc<dyn av_iface::OccupantFilterInterface> = f;
                v.view_filter_info.replace(Some(f));
            };
            // -1434835130: the second flag flipped, the first and third copied.
            set(realistic(true, false, true));
            realistic_filter_toggle(&v, true);
            assert_eq!(current_flags(&v), (true, true, true));
            // 1786390382: the first flag flipped, the second copied, the third left at 0.
            set(realistic(false, true, true));
            realistic_filter_toggle(&v, false);
            assert_eq!(current_flags(&v), (true, true, false));
            // A filter of another class: the new one keeps its zero flags.
            let other: Rc<dyn av_iface::OccupantFilterInterface> =
                ::av_lib::occupant_filter::DefaultOccupantFilter::default().into_rc();
            v.view_filter_info.replace(Some(other));
            realistic_filter_toggle(&v, true);
            assert_eq!(current_flags(&v), (false, false, false));
        }

        fn exemplar_data(ex: u64, group: u32) -> Rc<AutomataManagerExemplarData> {
            Rc::new(AutomataManagerExemplarData {
                filter_a: 0,
                filter_b: 0,
                filter_c: 0,
                layer_mask: 0,
                model_key: key(0, 0, 0),
                name: EngineString::default(),
                automaton_param_48: ex,
                sets_automaton_flag: 0,
                zeroed_54: 0,
                a58: [0; 10],
                occupant_count: 0,
                default_group: group,
            })
        }

        #[test]
        fn invoke_vehicle_starts_the_matching_situation() {
            let v = View3DWin::new_members();
            let e1 = exemplar(key(1, 2, 0x77));
            let e2 = exemplar(key(1, 2, 0x88));
            let r1 = ::av_automata::automata::register_exemplar_object(&(e1.clone() as Rc<dyn ResExemplarInterface>));
            let r2 = ::av_automata::automata::register_exemplar_object(&(e2.clone() as Rc<dyn ResExemplarInterface>));
            let veh = FakeAutomataManagerInterface::new("veh");
            veh.ret(
                "GetExemplarData",
                Val::obj(vec![exemplar_data(0, 5), exemplar_data(r1, 11), exemplar_data(r2, 12)]),
            );
            let air = FakeAutomataManagerInterface::new("air");
            air.ret("GetExemplarData", Val::obj(Vec::<Rc<AutomataManagerExemplarData>>::new()));
            ctx().set_vehicle_manager(Some(veh.clone() as Rc<dyn AutomataManagerInterface>));
            ctx().set_aircraft_manager(Some(air.clone() as Rc<dyn AutomataManagerInterface>));
            ctx().set_watercraft_manager(None);
            let city = FakeCityInterface::new("city");
            let sm = FakeCitySituationManagerInterface::new("sm");
            city.ret("GetCitySituationManager", Val::obj(sm.clone() as Rc<dyn CitySituationManagerInterface>));
            ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
            let _ = ::av_networks::fakes::log_take();
            invoke_vehicle(&v, 0x88);
            let log = ::av_networks::fakes::log_take();
            assert!(log.contains("sm.InitiateSituationByAutomataGroup(0xc,0x1,0x1)"), "{log}");
            // No match: nothing reaches the city.
            invoke_vehicle(&v, 0x99);
            assert_eq!(city.count("GetCitySituationManager"), 1);
            ::av_automata::automata::release_exemplar_object(r1);
            ::av_automata::automata::release_exemplar_object(r2);
            ctx().set_vehicle_manager(None);
            ctx().set_aircraft_manager(None);
            ctx().set_city(None);
        }

        #[test]
        fn add_buildings_to_item_list_filters_and_orders() {
            let v = View3DWin::new_members();
            let bds = FakeBuildingDevelopmentSimulatorInterface::new("bds");
            let types = vec![1u32, 2, 3, 4, 5, 6];
            bds.on("GetAllBuildingTypes", |c| c.out(1, 6));
            bds.on("GetAllBuildingTypes_2", move |c| *c.any_mut::<Vec<u32>>(0).expect("vector") = types.clone());
            bds.on("GetBuildingKeyFromType", |c| {
                let t = c.int(0).trunc::<u32>();
                *c.any_mut::<PersistResourceKey>(1).expect("key") = key(0x6534_284a, 0x99, 0x100 + t);
                c.ret = Val::Int(1);
            });
            ctx().set_building_development_sim(Some(bds.clone() as Rc<dyn BuildingDevelopmentSimulatorInterface>));
            let mut list = vec![];
            let mk = |t: u32, ids: &[u32], lot: u32, name: &str, desc: Option<&str>, cost: u32, order: u32| {
                let k = key(0x6534_284a, 0x99, 0x100 + t);
                let e = exemplar(k);
                let h = holder(&e);
                PropertyHelp::set_property_value_uint32_array(&*h, PROP_BUILDING_MENU_IDS, ids);
                PropertyHelp::set_property_value_uint32(&*h, PROP_LOT_CONFIG, lot);
                PropertyHelp::set_property_value_string(&*h, 0x20, &EngineString::from_str(name));
                if let Some(d) = desc {
                    PropertyHelp::set_property_value_string(&*h, 0x8a26_02a9, &EngineString::from_str(d));
                }
                PropertyHelp::set_property_value_uint32(&*h, 0x49ca_c341, cost);
                PropertyHelp::set_property_value_uint32(&*h, 0x8a26_02b9, order);
                (k, e as Rc<dyn ResExemplarInterface>)
            };
            list.push(mk(1, &[5], 0x100, "Alpha", Some("Desc A"), 50, 2)); // shown
            list.push(mk(2, &[5, 9], 0x100, "Beta", Some("B"), 1, 0)); // 9 is excluded
            list.push(mk(3, &[7], 0x100, "Gamma", Some("C"), 1, 0)); // not included
            list.push(mk(4, &[5], 0, "Delta", Some("D"), 1, 0)); // no lot configuration
            list.push(mk(5, &[5], 0x200, "Eps", None, 10, 2)); // description falls back to 0x20
            list.push(mk(6, &[5], 0x300, "Zeta", Some("Z"), 1, 0)); // unknown lot configuration
            install_rm(list);
            let lcm = FakeLotConfigurationManagerInterface::new("lcm");
            let cfg = FakeLotConfigurationInterface::new("cfg");
            let cfg2 = cfg.clone();
            lcm.on("GetLotConfiguration", move |c| {
                if c.int(0) != 0x300 {
                    c.ret = Val::obj(cfg2.clone() as Rc<dyn LotConfigurationInterface>);
                }
            });
            ctx().set_lot_configuration_manager(Some(lcm.clone() as Rc<dyn LotConfigurationManagerInterface>));
            ctx().set_sp_rm_buffer(Some(Rc::new(NoIcons)));
            let rp = FakeRenderPropertiesInterface::new("rp");
            ctx().set_render_properties(Some(rp.clone() as Rc<dyn RenderPropertiesInterface>));
            let include: std::collections::BTreeSet<u32> = [5].into();
            let exclude: std::collections::BTreeSet<u32> = [9].into();
            let mut items = Vec::new();
            v.add_buildings_to_item_list(0, &include, &exclude, &mut items);
            let got: Vec<(i32, String, String, i32, i32, i32, bool)> = items
                .iter()
                .map(|(k, i)| {
                    (
                        *k,
                        i.name.borrow().as_str().to_string(),
                        i.description.borrow().as_str().to_string(),
                        i.cost.get(),
                        i.item_type.get(),
                        i.item_id.get(),
                        av_iface::CatalogItemInterface::get_enabled(&**i),
                    )
                })
                .collect();
            assert_eq!(
                got,
                vec![
                    (10 + (2 << 16), "Eps".into(), "Eps".into(), 10, CAT_LOT.cast_signed(), 0x200, true),
                    (50 + (2 << 16), "Alpha".into(), "Desc A".into(), 50, CAT_LOT.cast_signed(), 0x100, true),
                ]
            );
            // A profile with a category bit of 7 drops the type.
            use ::av_sim::building_development_simulator::{BUILDING_PROFILE_EXT, BuildingProfileExt};
            BUILDING_PROFILE_EXT
                .with(|m| m.borrow_mut().insert(1, BuildingProfileExt { category_flags: 4, ..Default::default() }));
            let mut items = Vec::new();
            v.add_buildings_to_item_list(0, &include, &exclude, &mut items);
            assert_eq!(items.iter().map(|(_, i)| i.name.borrow().as_str().to_string()).collect::<Vec<_>>(), ["Eps"]);
            BUILDING_PROFILE_EXT.with(|m| m.borrow_mut().remove(&1));
            ctx().set_rm(None);
            ctx().set_sp_rm_buffer(None);
            ctx().set_render_properties(None);
            ctx().set_building_development_sim(None);
            ctx().set_lot_configuration_manager(None);
        }

        /// The icon buffers of the missing-thumbnail icon (0x144161ec) and of icon 0x888, by key instance.
        struct Icons(Rc<dyn av_iface::BufferInterface>, Rc<dyn av_iface::BufferInterface>);
        struct IconRes(Rc<dyn av_iface::BufferInterface>);
        impl ::av_lib::sl_buffer::BufferResource for IconRes {
            fn get_buffer(&self) -> Option<Rc<dyn av_iface::BufferInterface>> {
                Some(self.0.clone())
            }
        }
        impl ::av_lib::sl_buffer::SLBufferResourceManager for Icons {
            fn test_for_key(&self, _k: &mut PersistResourceKey) -> bool {
                false
            }
            fn get_resource(
                &self,
                k: &PersistResourceKey,
                _i: u32,
                o: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
                _a: u32,
            ) -> bool {
                let b = match k.instance_id {
                    0x1441_61ec => &self.0,
                    0x888 => &self.1,
                    _ => return false,
                };
                *o = Some(Rc::new(IconRes(b.clone())));
                true
            }
            fn get_private_resource(
                &self,
                _k: &PersistResourceKey,
                _i: u32,
                _o: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
                _a: u32,
            ) -> bool {
                false
            }
        }

        /// Behaviour: of two buildings whose icon properties name icon 0x777 (not in the resources) and icon 0x888
        /// (in them), the first gets no icon with community fix B0579 off and the missing-thumbnail icon (0x144161ec)
        /// with it on; the second gets icon 0x888 either way. Why: the original's `AddBuildingsToItemList` loads the
        /// named icon only, and `WinCatalogView::Paint` moves down a row only for an item with an icon, so a
        /// missing icon shifts every following icon up one row; the fix (memo33's submenus DLL) uses the
        /// missing-thumbnail icon when the icon key is not in the resource manager.
        #[test]
        fn b0579_a_missing_icon_shows_the_missing_thumbnail() {
            let v = View3DWin::new_members();
            let bds = FakeBuildingDevelopmentSimulatorInterface::new("bds");
            bds.on("GetAllBuildingTypes", |c| c.out(1, 2));
            bds.on("GetAllBuildingTypes_2", |c| *c.any_mut::<Vec<u32>>(0).expect("vector") = vec![1, 2]);
            bds.on("GetBuildingKeyFromType", |c| {
                let t = c.int(0).trunc::<u32>();
                *c.any_mut::<PersistResourceKey>(1).expect("key") = key(0x6534_284a, 0x99, 0x100 + t);
                c.ret = Val::Int(1);
            });
            ctx().set_building_development_sim(Some(bds.clone() as Rc<dyn BuildingDevelopmentSimulatorInterface>));
            let mk = |t: u32, icon: u32| {
                let k = key(0x6534_284a, 0x99, 0x100 + t);
                let e = exemplar(k);
                let h = holder(&e);
                PropertyHelp::set_property_value_uint32_array(&*h, PROP_BUILDING_MENU_IDS, &[5]);
                PropertyHelp::set_property_value_uint32(&*h, PROP_LOT_CONFIG, 0x100);
                PropertyHelp::set_property_value_string(&*h, 0x20, &EngineString::from_str("Name"));
                PropertyHelp::set_property_value_uint32(&*h, 0x49ca_c341, t);
                PropertyHelp::set_property_value_uint32(&*h, 0x8a26_02b8, icon);
                (k, e as Rc<dyn ResExemplarInterface>)
            };
            let present_icon = key(0x856d_dbac, 0x6a38_6d26, 0x888);
            install_rm(vec![
                mk(1, 0x777),
                mk(2, 0x888),
                (present_icon, exemplar(present_icon) as Rc<dyn ResExemplarInterface>),
            ]);
            let lcm = FakeLotConfigurationManagerInterface::new("lcm");
            let cfg = FakeLotConfigurationInterface::new("cfg");
            lcm.on("GetLotConfiguration", move |c| c.ret = Val::obj(cfg.clone() as Rc<dyn LotConfigurationInterface>));
            ctx().set_lot_configuration_manager(Some(lcm.clone() as Rc<dyn LotConfigurationManagerInterface>));
            let missing_thumb = graphic::buffer::PixelBuffer::new() as Rc<dyn av_iface::BufferInterface>;
            let icon_888 = graphic::buffer::PixelBuffer::new() as Rc<dyn av_iface::BufferInterface>;
            ctx().set_sp_rm_buffer(Some(Rc::new(Icons(missing_thumb.clone(), icon_888.clone()))));
            let rp = FakeRenderPropertiesInterface::new("rp");
            ctx().set_render_properties(Some(rp.clone() as Rc<dyn RenderPropertiesInterface>));
            let include: std::collections::BTreeSet<u32> = [5].into();
            // Per case: the `missing_menu_icon` rule and the icon the first item shows.
            let cases = [(None, None), (Some(0x888), Some(&icon_888))];
            for (rule, want) in cases {
                let _rules = crate::extension_seams::test_lock::publish(framework::extension::rules::RuleSet {
                    missing_menu_icon: rule,
                    ..Default::default()
                });
                let mut items = Vec::new();
                v.add_buildings_to_item_list(0, &include, &std::collections::BTreeSet::new(), &mut items);
                let icons: Vec<Option<Rc<dyn av_iface::BufferInterface>>> =
                    items.iter().map(|(_, i)| i.icon.borrow().clone()).collect();
                assert_eq!(icons.len(), 2, "rule {rule:?}");
                match (&icons[0], want) {
                    (Some(b), Some(w)) => assert!(Rc::ptr_eq(b, w), "the missing icon, rule {rule:?}"),
                    (None, None) => {}
                    (got, _) => panic!("the missing icon, rule {rule:?}: got {}", got.is_some()),
                }
                assert!(icons[1].as_ref().is_some_and(|b| Rc::ptr_eq(b, &icon_888)), "the present icon, rule {rule:?}");
            }
            ctx().set_rm(None);
            ctx().set_sp_rm_buffer(None);
            ctx().set_render_properties(None);
            ctx().set_building_development_sim(None);
            ctx().set_lot_configuration_manager(None);
        }
    }

    /// The Airport and Seaport transport menus list building groups, plus those of the `transport_menu_extra_groups` rule.
    #[cfg(test)]
    mod tests_transport_menu {
        use super::*;

        /// The messages that open the Airport and the Seaport menu.
        const AIRPORT: u32 = 3_918_673_075;
        const SEAPORT: u32 = 2_844_931_238;
        /// Every transport menu id handled by `transport_menu_call`.
        const IDS: [u32; 7] = [1_771_683_670, 728_960_091, AIRPORT, SEAPORT, 697_448_383, 41, 49];

        fn groups(id: u32) -> Vec<u32> {
            transport_menu_call(id).a.into_iter().collect()
        }

        /// Behaviour: with no extra group the two menus list building groups 5384 and 5401 only; the other
        /// transport menus list their own.
        #[test]
        fn original_rules_keep_the_building_groups() {
            let _rules = crate::extension_seams::test_lock::hold();
            assert_eq!(groups(AIRPORT), [5384]);
            assert_eq!(groups(SEAPORT), [5401]);
            assert_eq!(groups(41), [4864]);
            assert_eq!(groups(697_448_383), [4874]);
        }

        /// Behaviour: an extra group of the `transport_menu_extra_groups` rule joins exactly the transport menus its
        /// items name, next to their own groups, and changes nothing else of those menus; with no extra group (the
        /// original) every menu lists its own groups only.
        /// Why: the rule is how a mod adds a group without the engine knowing the mod.
        #[test]
        fn extra_groups_join_the_menus_they_name() {
            use framework::extension::rules::{MenuGroup, RuleSet};
            let vanilla: Vec<_> = {
                let _rules = crate::extension_seams::test_lock::hold();
                IDS.iter().map(|&id| transport_menu_call(id)).collect()
            };
            let group = |id: u32, items: Vec<u32>| MenuGroup { id, label: String::new(), icon: None, items };
            let _rules = crate::extension_seams::test_lock::publish(RuleSet {
                transport_menu_extra_groups: vec![group(0x4007, vec![AIRPORT]), group(0x4100, vec![SEAPORT, 41])],
                ..RuleSet::default()
            });
            assert_eq!(groups(AIRPORT), [5384, 0x4007]);
            assert_eq!(groups(SEAPORT), [5401, 0x4100]);
            assert_eq!(groups(41), [4864, 0x4100]);
            for (&id, van) in IDS.iter().zip(&vanilla) {
                let with = transport_menu_call(id);
                if ![AIRPORT, SEAPORT, 41].contains(&id) {
                    assert_eq!(with.a, van.a, "menu {id} names no extra group");
                }
                assert_eq!(
                    (with.b, with.a5, with.a6, with.state, with.image),
                    (van.b.clone(), van.a5, van.a6, van.state, van.image)
                );
            }
        }
    }

    /// End-to-end check of a key-down post-filter message (code 27, kind 5) on the view. The message handler runs key processing, then accelerator testing and command execution. The command server's dispatcher sends the command's message type, and the view's subscription to command processing handles it. Its network-tool cases first check whether the city is established.
    #[cfg(test)]
    mod tests_network_tool_key_path {
        use super::*;
        use crate::view3_d_win::NETWORK_TOOL_COMMANDS;
        use ::av_networks::fakes::FakeCityInterface;
        use av_iface::prelude::ctx;
        use av_win::key_accelerator::WinKeyAccelerator;
        use framework::message2::{MessageServer2, MessageServer2Interface};

        /// The keys a key config binds to the four network tool commands (Control Y, Control E, Shift E, Alt E).
        const NETWORK_TOOL_KEYS: [(u32, u32); 4] = [
            (1 << 17 | b'Y' as u32, 0x8be0_98f4),
            (1 << 17 | b'E' as u32, 0x6be0_98fa),
            (1 << 16 | b'E' as u32, 0x4be0_98f7),
            (1 << 18 | b'E' as u32, 0x4be0_98fd),
        ];

        /// The view as the game builds it (its notification set), subscribed to a fresh MS2,
        /// with an accelerator holding those keys and an unestablished city
        /// fake that counts `GetEstablished`.
        fn view_with_keys(v: &View3DWin) -> Rc<FakeCityInterface> {
            ctx().set_ms2(Some(MessageServer2::new() as Rc<dyn MessageServer2Interface>));
            let cs = ::av_lib::command::CommandServerImpl::new(Rc::new(|| ctx().try_ms2()));
            cs.init();
            ctx().set_command_server(Some(cs as Rc<dyn av_iface::sl::CommandServerInterface>));
            let city = FakeCityInterface::new("city");
            ctx().set_city(Some(city.clone() as Rc<dyn av_iface::CityInterface>));
            let acc = WinKeyAccelerator::new();
            for (key, cmd) in NETWORK_TOOL_KEYS {
                acc.register_accelerator_cmd(key, cmd);
            }
            *v.key_accelerator.borrow_mut() = Some(acc as Rc<dyn WinKeyAcceleratorInterface>);
            init_add_all_notifications(v);
            city
        }

        fn teardown(v: &View3DWin) {
            auto_notification_remove_all(v);
            ctx().set_city(None);
            ctx().set_command_server(None);
            ctx().set_ms2(None);
        }

        /// The envelope the window manager's key post-filter hands the view for a key down.
        fn key_down(vkey: u8, mods: u32) -> av_win::Message {
            let inner = av_win::Message::new(av_win::message::msg::KEY_DOWN, u64::from(vkey), u64::from(mods), 0);
            av_win::Message::new(av_win::message::msg::KEY_FILTER_POST, 0, KEY_KIND_DOWN, 0)
                .with_payload(av_win::message::WinPayload::Envelope(Rc::new(RefCell::new(inner))))
        }

        /// Control Y, Control E, Shift E and Alt E (modifier bits Shift 1, Control 2, Alt 4 of the
        /// canvas key flags) each reach the network-tool case of `ProcessCommand`.
        #[test]
        fn network_tool_keys_reach_process_command() {
            let v = View3DWin::new_members();
            let mut types = VIEW3D_MESSAGE_TYPES.to_vec();
            types.extend(NETWORK_TOOL_COMMANDS);
            *v.auto_notification.borrow_mut() = types;
            let city = view_with_keys(&v);
            for (n, (vk, mods)) in [(b'Y', 2u32), (b'E', 2), (b'E', 1), (b'E', 4)].into_iter().enumerate() {
                assert!(
                    v.do_message_gz(&mut key_down(vk, mods)),
                    "key {} mods {mods}: the accelerator took it",
                    vk as char
                );
                assert_eq!(
                    city.count("GetEstablished"),
                    u32::try_from(n + 1).unwrap(),
                    "key {} mods {mods}",
                    vk as char
                );
            }
            // A plain E is not one of them: no accelerator in this table, no command.
            assert!(!v.do_message_gz(&mut key_down(b'E', 0)));
            assert_eq!(city.count("GetEstablished"), 4);
            teardown(&v);
        }

        /// The bug: with only sMessageTypeArray subscribed (what the view had before), the
        /// accelerator still matches but the dispatcher's MS2 message reaches nobody.
        #[test]
        fn without_the_subscription_the_command_is_lost() {
            let v = View3DWin::new_members();
            *v.auto_notification.borrow_mut() = VIEW3D_MESSAGE_TYPES.to_vec();
            let city = view_with_keys(&v);
            assert!(v.do_message_gz(&mut key_down(b'Y', 2)));
            assert_eq!(city.count("GetEstablished"), 0);
            teardown(&v);
        }
    }

    #[cfg(test)]
    mod tests_b0001;

    #[cfg(test)]
    mod tests_giant_zoom;

    #[cfg(test)]
    mod tests_alert_border;

    /// Whether a building with the given menu ids and submenu groups is listed directly in one of the `shown` menus,
    /// that is, in a menu that has no submenu button taking the building over. A building without submenu groups is
    /// always listed, so a game without submenu exemplars builds the menus it always did.
    fn listed_in_menu(
        shown: &std::collections::BTreeSet<u32>,
        menus: &[u32],
        groups: &[u32],
        buttons: &[super::submenus::SubmenuButton],
    ) -> bool {
        let building =
            [super::submenus::MenuBuilding { building: (), menus: menus.to_vec(), submenus: groups.to_vec() }];
        menus
            .iter()
            .filter(|m| shown.contains(m))
            .any(|&m| !super::submenus::layout_menu(m, buttons, &building).items.is_empty())
    }

    /// Every submenu button the building exemplars declare (`Submenu Parent ID` and `Submenu Button ID` both present).
    fn submenu_buttons(
        rm: &Rc<dyn ::av_res::exemplar_cache::PersistResourceManagerSlots>,
    ) -> Vec<super::submenus::SubmenuButton> {
        use ::av_lib::property::PropertyHelp;
        let Some(keys) = rm.get_available_resource_list_for_type(0x6534_284a) else { return Vec::new() };
        let mut out: Vec<super::submenus::SubmenuButton> = Vec::new();
        for k in keys {
            let key = k;
            let Some(res) = rm.get_resource(&key, 0xa521_60f5) else { continue };
            let Some(ex) = res.role::<dyn ResExemplarInterface>() else { continue };
            let Some(holder) = ex.as_isc_property_holder() else { continue };
            let h: &dyn av_iface::PropertyHolderInterface = &*holder;
            let (mut parent, mut button) = (0u32, 0u32);
            let p = PropertyHelp::get_property_value_uint32(h, super::submenus::PROP_SUBMENU_PARENT_ID, &mut parent);
            let b = PropertyHelp::get_property_value_uint32(h, super::submenus::PROP_SUBMENU_BUTTON_ID, &mut button);
            if let Some(sb) = super::submenus::parse_button(p.then_some(parent), b.then_some(button))
                && !out.contains(&sb)
            {
                out.push(sb);
            }
        }
        out
    }

    #[cfg(test)]
    mod tests_submenu_wiring {
        use super::*;
        use std::collections::BTreeSet;

        /// Behaviour: with no submenu buttons every building of a shown menu is listed; with a button of the shown menu
        /// the buildings of its group move out of the menu.
        /// Why: port-only; vanilla data has no buttons and must list exactly what it always listed.
        #[test]
        fn buildings_move_into_a_submenu_only_when_a_button_takes_them() {
            let shown: BTreeSet<u32> = [5].into();
            assert!(listed_in_menu(&shown, &[5], &[9], &[]));
            let button = crate::view3_d_win::submenus::SubmenuButton { parent_menu: 5, button_id: 9 };
            assert!(!listed_in_menu(&shown, &[5], &[9], &[button]));
            assert!(listed_in_menu(&shown, &[5], &[8], &[button]));
            let other_menu = crate::view3_d_win::submenus::SubmenuButton { parent_menu: 6, button_id: 9 };
            assert!(listed_in_menu(&shown, &[5], &[9], &[other_menu]));
        }
    }
}

/// Rechecks `DoMessage` for both message types and Shutdown.
#[cfg(test)]
mod tests_do_message_gz;

pub mod submenus;

#[cfg(test)]
mod tests_mayor_rating_bar;

#[cfg(test)]
mod tests_view_records;

#[cfg(test)]
mod state_tests {
    use super::view3d_win::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<View3DWinState>();
    }

    #[test]
    fn accessor_round_trips_do_not_double_borrow() {
        let w = View3DWin::new_members();
        let base = w.current_view_level();
        w.put_current_view_level(base + 3);
        assert_eq!(w.current_view_level(), base + 3);
        w.put_sim_hidden_paused(true);
        assert!(w.sim_hidden_paused());
    }
}
