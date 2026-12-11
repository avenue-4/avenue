//! The `MySims` panel (up to 5 sims), with the car/pedestrian choice dialog and the message list.
//! Holds the advice list, the advice-to-count map, the current sim index and the sim count.
//! Vehicle paging and pedestrian fields start at 0 rather than being left uninitialized.
//! The window generator is held as a [`WinRef`]; its window view is the object itself, as in `pick_sim_win_proc`.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use ::av_lib::sl_buffer::SLBuffer;
use ::av_lib::utility::UtilityServices;
use av_iface::*;
use av_win::controls::bmp::as_bmp;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::utils::{set_window_caption, set_window_enabled, set_window_visible};
use av_win::graphic_bind::GBuf;
use av_win::ids::IID_IGZWINBMP;
use av_win::message::Message;
use av_win::win::{WinInterface, WinRef};
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::pick_sim_win_proc::PickSimWinProc;
use framework::cast::*;

/// Answers queries for the message-target and window-proc interfaces.
pub const IID_IGZMESSAGETARGET2: u32 = 0x4522_94aa;
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;
/// Window class used when looking up the vehicle buttons recursively.
pub const IID_IGZWINBTN: u32 = 0x8810;

/// The dialog states; each one is also the ID of the window shown for that state.
pub const DIALOG_STATES: [u32; 6] = [0xca1f_1d9c, 0xea1f_1e4d, 0xaa1f_1ec5, 0xea1f_1e5e, 0x6a61_e29f, 0xabba_a2d3];

/// Posted by the car and pedestrian selection handlers.
pub const MSG_SELECT_CAR: u32 = <msg::SelectCar as MessageId>::ID;
pub const MSG_SELECT_PEDESTRIAN: u32 = <msg::SelectPedestrian as MessageId>::ID;
/// Messages removed from the message service on shutdown, in order.
pub const SHUTDOWN_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::SimsChanged,
    msg::AdviceDeactivated,
    msg::AdviceActivated,
    msg::AdviceRemoved,
    msg::SelectCar,
    msg::SelectPedestrian
];

/// Window IDs of each sim slot's name bitmaps, buttons (including the N and E variants) and name text.
pub const NAME_BITMAPS_ID: [u32; 5] = [0x8a1f_1df3, 0x8a1f_1e09, 0xea22_edcc, 0x2a22_eddb, 0x8a22_edec];
pub const NAME_BUTTONS_ID: [u32; 5] = [0x8a1f_1dc3, 0x8a1f_1dcc, 0xaa1f_1dd6, 0x6a1f_1de0, 0x4a1f_1dea];
pub const NAME_BUTTONS_ID_N: [u32; 5] = [0xca9d_f384, 0xca9d_f383, 0xca9d_f382, 0xca9d_f381, 0xca9d_f380];
pub const NAME_BUTTONS_ID_E: [u32; 5] = [0x8a8f_410c, 0x8a8f_410d, 0x8a8f_410e, 0x8a8f_410f, 0x8a8f_4120];
pub const NAME_TEXT_ID: [u32; 5] = [0x2a1f_1dfe, 0x0a1f_1e12, 0x6a22_edd3, 0x0a22_ede4, 0xea22_edf5];
/// Window IDs of the sim portraits: base plus slot index.
pub const ID_SIM_PORTRAIT_BASE: u32 = 0x2222_0000;
/// The empty portrait: cSLBuffer(0, 0x46a006b0, 334582364, 1, false).
pub const PORTRAIT_GROUP: u32 = 0x46a0_06b0;
pub const PORTRAIT_EMPTY: u32 = 0x13f1_525c;
/// The add-sim button (-367059526): enabled with fewer than 5 (`GetCurrentSims`).
pub const ID_ADD_SIM: u32 = 0xea1f_1dba;

/// Window IDs for the vehicle view: buttons are base plus index, icons are base plus index, and the six page buttons are a base plus 1..6.
pub const ID_VEHICLE_BUTTON_BASE: u32 = 0x3456_0000;
pub const ID_VEHICLE_ICON_BASE: u32 = 0x2345_0000;
pub const ID_VEHICLE_PAGE_BASE: u32 = 0xcc07_ea2c;
/// Properties read from the vehicle exemplar.
pub const PROP_VEHICLE_TYPE: u32 = 0xebfc_5e26;
pub const PROP_VEHICLE_ORDER: u32 = 0xebfc_5fba;
pub const PROP_PEDESTRIAN_GENDER: u32 = 0x2c0c_922e;
pub const PROP_VEHICLE_NAME: u32 = 0x899a_fbad;
pub const PROP_VEHICLE_NAME_KEY: u32 = 0x8a41_6a99;
pub const PROP_EXEMPLAR_NAME: u32 = 32;
pub const PROP_VEHICLE_ICON: u32 = 0xebfc_5e5e;
/// Icon group (1275525256).
pub const VEHICLE_ICON_GROUP: u32 = 0x4c06_f888;
/// The button's parameter that holds the exemplar (`SetParam`, -1945610796).
pub const PARAM_VEHICLE_EXEMPLAR: u32 = 0x8c08_55d4;
/// Font color of the page buttons: the current page is 0xffffffff, the others 0xff0000ff.
pub const PAGE_COLOR_CURRENT: u32 = 0xffff_ffff;
pub const PAGE_COLOR_OTHER: u32 = 0xff00_00ff;
/// Window flag bit for enabled.
const FLAG_ENABLED: u32 = 2;

/// SysServPtr<GameDataRegistryInterface, 0xebe0e860, 0xe898ed03>: `GetSystemService` of the game
/// data registry (null when the framework has none, the original's null-service path).
fn game_data_registry() -> Option<Rc<dyn GameDataRegistryInterface>> {
    ctx().try_game_data_registry()
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Reads a u32 property from the holder; returns `None` if it was not found.
fn get_property_u32(holder: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<u32> {
    let mut out: u32 = 0;
    if ::av_lib::property::PropertyHelp::get_property_value_uint32(&**holder, id, &mut out) { Some(out) } else { None }
}
/// Reads an i32 property from the holder into `out`; returns whether it was found.
fn get_property_i32(holder: &Rc<dyn PropertyHolderInterface>, id: u32, out: &mut i32) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_sint32(&**holder, id, out)
}
/// Reads a string property from the holder into `out`; returns whether it was found.
fn get_property_string(holder: &Rc<dyn PropertyHolderInterface>, id: u32, out: &mut EngineString) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_string(&**holder, id, out)
}
/// The vehicle's `ISCResExemplar` pointer is the `f48` field of `tExemplarData`.
/// In the port the `u64` is the address registered by
/// `av_automata::automata::register_exemplar_object`, and the object comes out of `exemplar_object`.
/// The original does not test null.
fn exemplar_of(e: &AutomataManagerExemplarData) -> Rc<dyn ResExemplarInterface> {
    ::av_automata::automata::exemplar_object(e.automaton_param_48)
        .expect("tExemplarData+0x48 null (the original does not test)")
}
/// Wraps the exemplar in a variant. The variant has no object-interface type, so the exemplar is stored as a void pointer; the registration that holds the exemplar's reference takes the place of an `AddRef`.
/// Only [`variant_exemplar`] reads this parameter.
fn exemplar_variant(ex: &Rc<dyn ResExemplarInterface>) -> av_win::rz::SharedVariant {
    let raw = ::av_automata::automata::register_exemplar_object(ex);
    av_win::rz::variant(framework::variant::VariantValue::VoidPtr(raw.wrap::<usize>()))
}

/// The BufferInterface of a cSLBuffer's graphic seen as av_win's (the same object in the original).
fn graphic_buffer(buf: &SLBuffer) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    buf.buffer.clone().map(|g| Rc::new(GBuf(g)) as Rc<dyn av_win::draw::BufferInterface>)
}

/// `GetChildAsRecursive(id, IID_IGZWINBMP)` and, if present, `SetBMP(buffer)`.
fn set_bmp(parent: &dyn WinInterface, id: u32, buf: Option<Rc<dyn av_win::draw::BufferInterface>>) {
    if let Some(w) = parent.get_child_as_recursive(id, IID_IGZWINBMP)
        && let Some(b) = as_bmp(&*w)
    {
        b.set_bmp(buf);
    }
}

/// Looks up the context of the registry entry. When a context exists and `get` is false, posts the select-car message (0xac08746e) and sets the variant to true. Always returns true.
pub fn s_sim_select_car(
    ctx: *mut core::ffi::c_void,
    value: &dyn VariantInterface,
    get: bool,
    gdr: &dyn GameDataRegistryInterface,
) -> bool {
    sim_select(MSG_SELECT_CAR, ctx, value, get, gdr)
}

/// Looks up the context of the registry entry. When a context exists and `get` is false, posts the select-pedestrian message (0xac08746f) and sets the variant to true. Always returns true.
pub fn s_sim_select_pedestrian(
    ctx: *mut core::ffi::c_void,
    value: &dyn VariantInterface,
    get: bool,
    gdr: &dyn GameDataRegistryInterface,
) -> bool {
    sim_select(MSG_SELECT_PEDESTRIAN, ctx, value, get, gdr)
}

fn sim_select(
    msg: u32,
    ctx: *mut core::ffi::c_void,
    value: &dyn VariantInterface,
    get: bool,
    gdr: &dyn GameDataRegistryInterface,
) -> bool {
    let entry = gdr.get_entry_id_value(ctx);
    let context = gdr.get_entry_context(entry);
    if context.is_null() || get {
        return true;
    }
    let ms2 = sl_ms2();
    let svc = UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
    ::av_lib::utility::broadcast_message2(msg, 0, 0, 0, 0, None, &svc);
    value.set_val_bool(true);
    true
}

/// Plain-data state of the My Sim panel (everything except the window and object handles).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MySimPanelState {
    /// Reference count, kept in the base object.
    pub ref_count: u32,
    /// The index of the current sim.
    pub current_sim: u32,
    /// The number of sims (`GetCurrentSims`).
    pub sim_count: u32,
    /// Set to 1 by the constructor.
    pub panel_mode: u32,
    /// Whether the large advice window is shown.
    pub large_window: bool,
    pub visible: bool,
    /// The total of listed vehicles (`DisplayVehicleIcons`).
    pub vehicle_count: i32,
    /// Icons per page.
    pub icons_per_page: i32,
    /// The current page.
    pub vehicle_page: i32,
    /// The page of the first page button.
    pub first_page_button: i32,
    /// The vehicle button last chosen (base plus index). Not initialized at construction.
    pub selected_button: u32,
    /// The filtered vehicle type (`PROP_VEHICLE_TYPE`).
    pub vehicle_type: u32,
    /// Lists pedestrians instead of vehicles.
    pub pedestrian: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<MySimPanelState>();
};

impl Default for MySimPanelState {
    /// Zeroed, with the panel mode set to 1.
    fn default() -> Self {
        Self {
            ref_count: 0,
            current_sim: 0,
            sim_count: 0,
            panel_mode: 1,
            large_window: false,
            visible: false,
            vehicle_count: 0,
            icons_per_page: 0,
            vehicle_page: 0,
            first_page_button: 0,
            selected_button: 0,
            vehicle_type: 0,
            pedestrian: false,
        }
    }
}

/// MySimWinProc.
pub struct MySimWinProc {
    pub me: Weak<Self>,
    /// Plain-data state; never borrowed across a window, sim or message call.
    pub st: RefCell<MySimPanelState>,
    /// The panel window.
    pub win: RefCell<Option<WinRef>>,
    /// Only cleared at construction and released on shutdown and drop.
    pub released_unknown_28: RefCell<Option<Rc<dyn Object>>>,
    /// The advice list.
    pub advice_list: RefCell<Option<Rc<dyn WinAdviceListInterface>>>,
    /// Five sim slots, each found by its `GetSlot`.
    pub sims: RefCell<[Option<Rc<dyn MySimInterface>>; 5]>,
    /// The pick-sim window procedure.
    pub pick_sim: RefCell<Option<Rc<PickSimWinProc>>>,
    /// The agent simulator.
    pub agent_sim: RefCell<Option<Rc<dyn MySimAgentSimulatorInterface>>>,
    /// A list of advice messages.
    pub messages: RefCell<Vec<Rc<dyn AdviceInterface>>>,
    /// Map of advice to count, ordered by advisor; this is the `CurrentAdvices` type returned by `GetCurrentAdvices`.
    pub message_map: RefCell<CurrentAdvices>,
    /// The vehicle exemplar chosen in the transport dialog; released on drop.
    pub chosen_exemplar: RefCell<Option<Rc<dyn ResExemplarInterface>>>,
}

impl MySimWinProc {
    /// Creates the panel and takes a reference to the window generator. Zeroes the state and empty lists; the panel mode starts at 1.
    /// The sim slots start empty, so there is nothing to release from them.
    pub fn new(win: Option<WinRef>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(MySimPanelState::default()),
            win: RefCell::new(win),
            released_unknown_28: RefCell::new(None),
            advice_list: RefCell::new(None),
            sims: RefCell::new(Default::default()),
            pick_sim: RefCell::new(None),
            agent_sim: RefCell::new(None),
            messages: RefCell::new(Vec::new()),
            message_map: RefCell::new(BTreeMap::new()),
            chosen_exemplar: RefCell::new(None),
        })
    }

    /// Answers queries for the message-target and window-proc interfaces; any other interface is answered by the base unknown.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZMESSAGETARGET2 || iid == IID_IGZWINPROC || iid == 1
    }

    /// Adds a reference via the embedded base counter.
    pub fn add_ref(&self) -> u32 {
        {
            let new_ref_count = self.st.borrow().ref_count.wrapping_add(1);
            self.st.borrow_mut().ref_count = new_ref_count;
        }
        self.st.borrow().ref_count
    }

    /// Releases a reference via the embedded base counter; the last `Rc` drop frees the object.
    pub fn release(&self) -> u32 {
        let n = self.st.borrow().ref_count.saturating_sub(1);
        self.st.borrow_mut().ref_count = n;
        n
    }

    /// The parent of the panel window, found with `AsWin()` and `GetParentWin()`.
    /// The original does not test either of the two.
    fn panel_parent(&self) -> WinRef {
        let w = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        w.get_parent_win().expect("GetParentWin null (the original does not test)")
    }

    /// Shows only the window whose ID equals `state` among the dialog states, hiding the others, on the panel's parent. Returns the result of the last change.
    pub fn set_dialog_state(&self, state: u32) -> bool {
        let parent = self.panel_parent();
        let mut r = false;
        for id in DIALOG_STATES {
            r = set_window_visible(&*parent, id, state == id, false);
        }
        r
    }

    /// Shuts the panel down: holds a temporary reference, clears the advice list, removes itself from the registry and the message notifications (the notification removals are not checked), destroys its window, releases the window generator, the sims and the picker, shuts the picker down, releases the agent simulator, and returns the final release result.
    pub fn shutdown(&self) -> u32 {
        self.add_ref();
        let list = self.advice_list.borrow().clone();
        if let Some(l) = list {
            l.clear_list();
        }
        if let Some(gdr) = game_data_registry() {
            // The interface lookup (1) gives the base object; the release at the end is the drop.
            let me: Rc<dyn Object> = self.me.upgrade().expect("this");
            gdr.remove_child_entry(Some(&me));
        }
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
        let target: TargetRef = self.me.upgrade().expect("this");
        SHUTDOWN_NOTIFICATIONS.remove(&*ms2, &target);
        drop(target);
        let w = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        if let Some(wm) = w.get_window_manager() {
            wm.destroy_window(&w);
        }
        drop(w);
        drop(self.win.borrow_mut().take());
        drop(self.released_unknown_28.borrow_mut().take());
        drop(self.advice_list.borrow_mut().take());
        for i in 0..5 {
            let s = self.sims.borrow_mut()[i].take();
            drop(s);
        }
        let pick = self.pick_sim.borrow_mut().take();
        if let Some(p) = pick {
            p.shutdown();
        }
        let agent = self.agent_sim.borrow_mut().take();
        drop(agent);
        self.release()
    }

    /// Fills the vehicle panel: collects exemplars from the vehicle manager (the pedestrian manager in pedestrian mode), filtered by vehicle type or, for pedestrians, by the sim's gender against the pedestrian gender property (a value of 0 matches; without the property the exemplar is kept).
    /// Exemplars are grouped in a multimap ordered by the order property (0 when missing).
    /// Clamps an out-of-range page to the valid range; a negative start stays at 0. Stores the total and fills the page's buttons and icons with names from the name property or a string lookup, falling back to '(Automata needs a name!)'.
    /// Hides leftover buttons and numbers the six page buttons from max(page - 5, 0), enabling as many as there are pages, with the current one white.
    pub fn display_vehicle_icons(&self, win: &dyn WinInterface) {
        let mgr =
            if self.st.borrow().pedestrian { ctx().try_pedestrian_manager() } else { ctx().try_vehicle_manager() };
        let mgr = mgr.expect("SL::spVehicleManager/spPedestrianManager null (the original does not test)");
        let data: Vec<Rc<AutomataManagerExemplarData>> = mgr.get_exemplar_data().clone();
        // std::multimap<int, cISCResExemplar*>: inserts after equal keys.
        let mut map: Vec<(i32, Rc<dyn ResExemplarInterface>)> = Vec::new();
        let mut is_male = false;
        let cur = self.st.borrow().current_sim as usize;
        let sim = self.sims.borrow()[cur].clone();
        if let Some(s) = sim {
            is_male = s.is_male();
        }
        for e in &data {
            let ex = exemplar_of(e);
            let holder = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original does not test)");
            let mut order: i32 = 0;
            let Some(kind) = get_property_u32(&holder, PROP_VEHICLE_TYPE) else {
                continue;
            };
            let insert = if self.st.borrow().pedestrian {
                get_property_u32(&holder, PROP_PEDESTRIAN_GENDER).is_none_or(|gender| is_male == (gender == 0))
            } else {
                kind == self.st.borrow().vehicle_type
            };
            if insert {
                get_property_i32(&holder, PROP_VEHICLE_ORDER, &mut order);
                let pos = map.partition_point(|(k, _)| *k <= order);
                map.insert(pos, (order, ex));
            }
        }

        let count = map.len().trunc::<i32>();
        let mut per = self.st.borrow().icons_per_page;
        let page = self.st.borrow().vehicle_page;
        let pages = {
            let p = count.wrapping_add(per).wrapping_sub(1) / per;
            if p != 0 { p } else { 1 }
        };
        let clamped0 = page.max(0);
        let clamped = if clamped0 < pages { clamped0 } else { pages - 1 };
        self.st.borrow_mut().vehicle_count = count;
        if page < 0 || clamped0 >= pages {
            self.st.borrow_mut().vehicle_page = clamped;
        }
        let start = clamped.wrapping_mul(per).min(count).max(0).wrap::<usize>();

        let mut i: i32 = 0;
        let mut it = start;
        if it < map.len() && per > 0 {
            loop {
                let ex = map[it].1.clone();
                let holder =
                    ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original does not test)");
                if let Some(b) =
                    win.get_child_as_recursive(ID_VEHICLE_BUTTON_BASE.wrapping_add(i.cast_unsigned()), IID_IGZWINBTN)
                {
                    let mut name = EngineString::new();
                    b.show_window();
                    if !get_property_string(&holder, PROP_VEHICLE_NAME, &mut name)
                        && !::av_lib::sl_string::load_exemplar_string_from_holder(
                            &mut name,
                            Some(&holder),
                            PROP_VEHICLE_NAME_KEY,
                            None,
                        )
                        && !get_property_string(&holder, PROP_EXEMPLAR_NAME, &mut name)
                    {
                        name = EngineString::from_str("(Automata needs a name!)");
                    }
                    if let Some(btn) = as_btn(&*b) {
                        btn.set_tip_text(name.as_str());
                    }
                    b.set_param(PARAM_VEHICLE_EXEMPLAR, Some(exemplar_variant(&ex)));
                }
                if let Some(w) =
                    win.get_child_as_recursive(ID_VEHICLE_ICON_BASE.wrapping_add(i.cast_unsigned()), IID_IGZWINBMP)
                {
                    w.show_window();
                    if let Some(icon) = get_property_u32(&holder, PROP_VEHICLE_ICON) {
                        let buf = SLBuffer::from_ids(0, VEHICLE_ICON_GROUP, icon, 1, false);
                        if buf.buffer.is_some()
                            && let Some(bmp) = as_bmp(&*w)
                        {
                            bmp.set_bmp(graphic_buffer(&buf));
                        }
                    }
                }
                it += 1;
                i += 1;
                per = self.st.borrow().icons_per_page;
                if it >= map.len() || i >= per {
                    break;
                }
            }
        }
        while i < self.st.borrow().icons_per_page {
            set_window_visible(win, ID_VEHICLE_BUTTON_BASE.wrapping_add(i.cast_unsigned()), false, false);
            set_window_visible(win, ID_VEHICLE_ICON_BASE.wrapping_add(i.cast_unsigned()), false, false);
            i += 1;
        }

        self.st.borrow_mut().first_page_button = 0;
        let mut first: u32 = if (self.st.borrow().vehicle_page.cast_unsigned()) >= 6 {
            let f = (self.st.borrow().vehicle_page.cast_unsigned()).wrapping_sub(5);
            self.st.borrow_mut().first_page_button = f.cast_signed();
            f
        } else {
            0
        };
        for k in 1..=6u32 {
            let label = format!("{}", first.wrapping_add(k).cast_signed());
            if let Some(b) = win.get_child_as_recursive(ID_VEHICLE_PAGE_BASE.wrapping_add(k), IID_IGZWINBTN) {
                b.set_caption(&label);
                let n = first.wrapping_add(k).wrapping_sub(1).cast_signed();
                b.set_flag(FLAG_ENABLED, n < pages);
                if let Some(btn) = as_btn(&*b) {
                    btn.set_font_color_rgb(
                        0,
                        if n == self.st.borrow().vehicle_page { PAGE_COLOR_CURRENT } else { PAGE_COLOR_OTHER },
                    );
                }
            }
            first = self.st.borrow().first_page_button.cast_unsigned();
        }
    }

    /// Refreshes the sim slots: clears the count and releases the sims, then hides the name controls of every slot and shows the empty portraits.
    /// If the city is available, fetches the agent simulator once and, for each active sim, stores it in its slot, sets its personal name, shows its controls and sets its portrait from the bitmap ID, or from a file in the sim's directory when the ID is 0. Counts each sim.
    /// Enables the add button when there are fewer than 5 sims and clears the tracked location.
    pub fn get_current_sims(&self) {
        let parent = self.panel_parent();
        let city = ctx().try_city();
        self.st.borrow_mut().sim_count = 0;
        for i in 0..5 {
            let s = self.sims.borrow_mut()[i].take();
            drop(s);
        }
        let empty = SLBuffer::from_ids(0, PORTRAIT_GROUP, PORTRAIT_EMPTY, 1, false);
        for i in 0..5usize {
            set_window_visible(&*parent, NAME_BITMAPS_ID[i], false, false);
            set_window_visible(&*parent, NAME_BUTTONS_ID[i], false, false);
            set_window_visible(&*parent, NAME_BUTTONS_ID_N[i], false, false);
            set_window_visible(&*parent, NAME_BUTTONS_ID_E[i], true, false);
            set_bmp(&*parent, ID_SIM_PORTRAIT_BASE + i.trunc::<u32>(), graphic_buffer(&empty));
        }
        let Some(city) = city else { return };
        if self.agent_sim.borrow().is_none() {
            // The original calls AddRef on the return value without testing for null.
            let a =
                city.get_my_sim_agent_simulator().expect("GetMySimAgentSimulator null (the original does not test)");
            *self.agent_sim.borrow_mut() = Some(a);
        }
        let agent = self.agent_sim.borrow().clone().expect("+0x68");
        let mut list: Vec<Rc<dyn MySimInterface>> = Vec::new();
        agent.get_active_my_sims(&mut list);
        for sim in &list {
            let slot = sim.get_slot().trunc::<u8>() as usize;
            {
                let mut sims = self.sims.borrow_mut();
                let same = sims[slot].as_ref().is_some_and(|s| Rc::ptr_eq(s, sim));
                if !same {
                    sims[slot] = Some(sim.clone());
                }
            }
            let cur = self.sims.borrow()[slot].clone().expect("slot");
            let advisor = cur.as_advisor().expect("AsAdvisor null (the original does not test)");
            let name = advisor.get_personal_name();
            let text = parent
                .get_child_window_from_id_recursive(NAME_TEXT_ID[slot])
                .expect("window null (the original does not test)");
            text.set_caption(name.as_str());
            let p2 = self.panel_parent();
            set_window_visible(&*p2, NAME_BITMAPS_ID[slot], true, false);
            set_window_visible(&*p2, NAME_BUTTONS_ID[slot], true, false);
            set_window_visible(&*p2, NAME_BUTTONS_ID_N[slot], true, false);
            set_window_visible(&*p2, NAME_BUTTONS_ID_E[slot], false, false);
            let id = cur.get_bitmap_id();
            let buf = if id == 0 {
                let mut path = EngineString::new();
                ctx().sc4().get_my_sim_directory(&mut path);
                let file = cur.get_bitmap_file();
                path.append(file.as_str());
                SLBuffer::from_path(&path, 8, false)
            } else {
                SLBuffer::from_ids(0, PORTRAIT_GROUP, id.cast_unsigned(), 1, false)
            };
            set_bmp(&*p2, ID_SIM_PORTRAIT_BASE | slot.trunc::<u32>(), graphic_buffer(&buf));
            {
                let new_sim_count = self.st.borrow().sim_count.wrapping_add(1);
                self.st.borrow_mut().sim_count = new_sim_count;
            }
        }
        let p3 = self.panel_parent();
        let can_add = self.st.borrow().sim_count < 5;
        set_window_enabled(&*p3, ID_ADD_SIM, can_add);
        agent.track_location(None);
    }

    /// Handles a window message by delegating to [`Self::do_message_with`] with this panel as the callees.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_with(msg, self)
    }

    /// Dispatches window messages by ID:
    /// - Sims changed, only when the gating field is set: refreshes the sims; if the count grew, re-selects the previous current sim; if the current slot is empty, shows the main window.
    /// - Advice removed: does nothing without a current sim; otherwise removes the advice whose advisor ID matches the current sim's advisor, then refreshes the body text.
    /// - Refresh body text: refreshes the body text.
    /// - Advice added: adds the advice when its advisor matches the current sim, then refreshes the body text.
    /// - Select car / pedestrian: sends a fake button click to this panel's window proc, with the panel's window.
    ///   Always returns true. The current sim slot is re-read after each call.
    pub fn do_message_with(&self, msg: &MessageRef, calls: &dyn MySimDoMessageCalls) -> bool {
        let cur_sim = || self.sims.borrow()[self.st.borrow().current_sim as usize].clone();
        let same_advisor = |a: &Rc<dyn AdviceInterface>| {
            let id = a.get_advisor_id();
            let sim = cur_sim().expect("sim");
            id == sim.as_advisor().expect("AsAdvisor null (the original does not test)").get_id()
        };
        match_msg!(msg {
            msg::SimsChanged(_) => {
                if !self.st.borrow().visible {
                    return true;
                }
                let (cur, n) = (self.st.borrow().current_sim, self.st.borrow().sim_count);
                calls.get_current_sims();
                if self.st.borrow().sim_count > n {
                    calls.set_current_sim(cur.cast_signed(), true, false);
                }
                if cur_sim().is_none() {
                    calls.set_my_sim_main_window();
                }
            }
            msg::AdviceRemoved(_) => {
                let Some(sim) = cur_sim() else { return true };
                if sim.as_advisor().is_some()
                    && let Some(a) = msg_advice(msg)
                    && cur_sim().is_some()
                    && same_advisor(&a)
                {
                    calls.remove_message(&a);
                }
                calls.update_body_text_ctrl();
            }
            msg::AdviceDeactivated(_) => calls.update_body_text_ctrl(),
            msg::AdviceActivated(_) => {
                let a = msg_advice(msg);
                if let Some(a) = &a
                    && cur_sim().is_some()
                    && same_advisor(a)
                {
                    calls.add_message(a);
                }
                calls.update_body_text_ctrl();
            }
            msg::SelectCar(_) | msg::SelectPedestrian(_) => {
                let id = if msg.get_type() == MSG_SELECT_CAR { SELECT_CAR_BUTTON } else { SELECT_PEDESTRIAN_BUTTON };
                let mut m = Message { msg_type: MSG_COMMAND, p1: CMD_BUTTON_CLICK, p2: id, p3: 0, obj: None };
                let panel = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
                calls.do_win_proc_message(&*panel, &mut m);
            }
            _ => {}
        });
        true
    }
}

/// Message: the sims changed.
pub const MSG_SIMS_CHANGED: u32 = <msg::SimsChanged as MessageId>::ID;
/// Message: an advice was removed.
pub const MSG_ADVICE_REMOVED: u32 = <msg::AdviceRemoved as MessageId>::ID;
/// Message: refresh the body text.
pub const MSG_ADVICE_UPDATED: u32 = <msg::AdviceDeactivated as MessageId>::ID;
/// Message: a new advice was added.
pub const MSG_ADVICE_ADDED: u32 = <msg::AdviceActivated as MessageId>::ID;
/// Interface ID for the advice interface, requested from a message's unknown object.
pub const IID_ADVICE: u32 = 0x8a09_f5f5;
/// Button IDs of the clicks the panel fakes when a vehicle type is selected.
pub const SELECT_CAR_BUTTON: u64 = 0x2bba_aa68;
pub const SELECT_PEDESTRIAN_BUTTON: u64 = 0xebba_aa70;

/// The advice a message carries as its typed object payload. The message must carry an object:
/// the game uses it without a check.
fn msg_advice(msg: &MessageRef) -> Option<Rc<dyn AdviceInterface>> {
    let m = av_iface::msg::AsMessage2::as_message2(&**msg);
    assert!(m.get_unknown().is_some(), "an advice message carries its advice");
    debug_assert_eq!(IID_ADVICE, <dyn AdviceInterface as framework::object::InterfaceId>::IID);
    framework::message2::take_unknown::<dyn AdviceInterface>(m)
}

/// Helper calls made by the message handler, so tests can record them.
pub trait MySimDoMessageCalls {
    fn get_current_sims(&self);
    fn set_current_sim(&self, sim: i32, show: bool, add: bool);
    fn set_my_sim_main_window(&self);
    fn update_body_text_ctrl(&self);
    fn remove_message(&self, advice: &Rc<dyn AdviceInterface>);
    fn add_message(&self, advice: &Rc<dyn AdviceInterface>);
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool;
}

impl MySimDoMessageCalls for MySimWinProc {
    fn get_current_sims(&self) {
        MySimWinProc::get_current_sims(self);
    }
    fn set_current_sim(&self, sim: i32, show: bool, add: bool) {
        MySimWinProc::set_current_sim(self, sim, show, add);
    }
    fn set_my_sim_main_window(&self) {
        MySimWinProc::set_my_sim_main_window(self);
    }
    fn update_body_text_ctrl(&self) {
        MySimWinProc::update_body_text_ctrl(self);
    }
    fn remove_message(&self, advice: &Rc<dyn AdviceInterface>) {
        MySimWinProc::remove_message(self, Some(advice));
    }
    fn add_message(&self, advice: &Rc<dyn AdviceInterface>) {
        MySimWinProc::add_message(self, Some(advice));
    }
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        MySimWinProc::do_win_proc_message(self, win, msg)
    }
}

impl MessageTarget2Interface for MySimWinProc {
    fn do_message(&self, msg: &MessageRef) -> bool {
        MySimWinProc::do_message(self, msg)
    }
}

impl Object for MySimWinProc {
    // Answers queries for `MessageTarget2Interface`, `WinProcInterface` and `Object` (see `query_interface` above). AddRef and Release are the default implementations with no side effect.
    framework::interfaces! { MySimWinProc {
        dyn MessageTarget2Interface,
        dyn av_win::win::WinProcInterface,
        dyn Object,
    } }
}

impl Drop for MySimWinProc {
    /// Drops the held references in a fixed order: one field, the map, the list, the sim entries, then the remaining fields.
    fn drop(&mut self) {
        drop(self.chosen_exemplar.get_mut().take());
        self.message_map.get_mut().clear();
        self.messages.get_mut().clear();
        for i in (0..5).rev() {
            drop(self.sims.get_mut()[i].take());
        }
        drop(self.advice_list.get_mut().take());
        drop(self.released_unknown_28.get_mut().take());
        drop(self.win.get_mut().take());
    }
}

/// Test window registered with a window manager: `ChildAdd` requires the manager to be valid (`is_valid` in av-win/src/win.rs), so one `WindowManager` per thread is set as the window's manager and the window is added to the valid list.
#[cfg(test)]
pub(crate) fn test_win() -> WinRef {
    thread_local! {
        static WM: Rc<av_win::mgr::WindowManager> = av_win::mgr::install();
    }
    let w: WinRef = av_win::controls::r#gen::WinGen::new();
    WM.with(|m| {
        w.set_window_manager(Some(m));
        m.add_window_to_valid_list(&w);
    });
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `SetDialogState`: the window whose id equals the state is shown and the other 5 are hidden; the ids are hard-coded constants.
    #[test]
    fn set_dialog_state_shows_only_the_state() {
        let parent: WinRef = test_win();
        let panel: WinRef = test_win();
        parent.child_add(&panel);
        panel.set_parent_win(Some(&parent));
        let kids: Vec<WinRef> = DIALOG_STATES
            .iter()
            .map(|&id| {
                let w: WinRef = test_win();
                w.set_id(id);
                parent.child_add(&w);
                w
            })
            .collect();
        let p = MySimWinProc::new(Some(panel));
        assert!(p.set_dialog_state(0xaa1f_1ec5));
        for (k, &id) in kids.iter().zip(DIALOG_STATES.iter()) {
            assert_eq!(k.get_flag(av_win::flags::VISIBLE), id == 0xaa1f_1ec5, "{id:#x}");
        }
    }
}

// ---- R7-O0-29b: updateBodyTextCtrl, RemoveMessage, AddMessage, AddSim, SetTransportButtonImage.

/// Markup fragments used by `update_body_text_ctrl` to build the list entries.
pub const K_EXPIRED_PRIORITY_HEADER: &str = "<FONT COLOR=\"#8e9499\"";
pub const K_LOW_PRIORITY_HEADER: &str = "<FONT COLOR=\"#3f4967\"";
pub const K_MEDIUM_PRIORITY_HEADER: &str = "<FONT COLOR=\"#095a22\"";
pub const K_HIGH_PRIORITY_HEADER: &str = "<FONT COLOR=\"#b00000\"";
pub const K_HIGHEST_PRIORITY_HEADER: &str = "<BLINK><FONT COLOR=\"#f70a0b\"";
/// Initialized but not used by the original.
pub const K_STANDARD_PRIORITY_HEADER: &str = "<FONT COLOR=\"#0f0f0f\"";
pub const K_PRIORITY_FOOTER: &str = "</B></FONT>";
pub const K_BODY_FOOTER: &str = "</I></FONT>";
pub const K_HIGHEST_PRIORITY_FOOTER: &str = "</B></FONT></BLINK>";
pub const K_HEADER_FONT: &str = " FACE=\"StocletITC TT\" SIZE=3><B>";
pub const K_BODY_FONT: &str = "<FONT COLOR=\"#3f4967\" FACE=\"Arta\" SIZE=3><I>";
pub const K_BODY_FONT_DEACTIVE: &str = "<FONT COLOR=\"#8e9499\" FACE=\"Arta\" SIZE=3><I>";
pub const K_ALARM_DOT: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416250\">";
pub const K_ALARM_RIGHT_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416251\">";
pub const K_ALARM_DOWN_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416252\">";
pub const K_ALARM_X: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416253\">";
pub const K_BAD_DOT: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416254\">";
pub const K_BAD_RIGHT_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416255\">";
pub const K_BAD_DOWN_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416256\">";
pub const K_BAD_X: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416257\">";
pub const K_NEUTRAL_DOT: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416258\">";
pub const K_NEUTRAL_RIGHT_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/14416259\">";
pub const K_NEUTRAL_DOWN_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625A\">";
pub const K_NEUTRAL_X: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625B\">";
pub const K_GOOD_DOT: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625C\">";
pub const K_GOOD_RIGHT_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625D\">";
pub const K_GOOD_DOWN_ARROW: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625E\">";
pub const K_GOOD_X: &str = "<IMG SRC=\"sc4://HTML/46a006b0/1441625F\">";
/// Background image ID for the advice list, also passed as the last argument of `AddEntry`.
pub const ADVICE_LIST_BG: u32 = 0x1441_6264;
/// Advice flags: 2 = still valid (without it, header "expired"), 0x20 = already read
/// (`AddMessage` writes SetFlags(32, false); `AddEntry` receives CheckFlags(0x20)).
pub const ADVICE_FLAG_CURRENT: i32 = 2;
pub const ADVICE_FLAG_READ: i32 = 0x20;
/// Mood value 7 gets an entry with only a title and no body.
pub const MOOD_TITLE_ONLY: i32 = 7;
/// Base ID of the transport button image; a pedestrian adds 8 to it.
pub const ID_TRANSPORT_BUTTON_IMAGE: u32 = 0x2bba_aa69;

/// Converts the string to a `&str` up to its first NUL byte.
fn c_str(s: &EngineString) -> &str {
    let t = s.as_str();
    t.split('\0').next().unwrap_or("")
}

impl MySimWinProc {
    /// Without a list, does nothing. Otherwise clears the list, sets its background image and, if the
    /// current sim exists and is active, adds one entry per advice in the advice collection.
    /// Icons and header are chosen by mood: 0 = alarm/highest, 1 = bad/high, 5 = good/medium, others
    /// neutral/low. Expired advice gets the expired header unless flag 2 is set.
    /// Title = header + heading font + title text + footer. Body = font + message text + body footer.
    /// Mood 7 enters with the title only (AddEntry(dot, dot, title, title, false, ...)); other moods use
    /// AddEntry(down arrow, right arrow, body, title, flag 0x20 set, advice, X, false, background).
    /// Finally rebuilds the HTML with true.
    /// Unlike the original game, a current-sim index of 5 or more is treated as no sim rather than
    /// reading past the sim array.
    /// Each node's reference is taken and released again on purpose, since the reference count is
    /// observable.
    pub fn update_body_text_ctrl(&self) {
        let Some(list) = self.advice_list.borrow().clone() else { return };
        list.clear_list();
        list.setbg_image(ADVICE_LIST_BG);
        let cur = self.st.borrow().current_sim as usize;
        let sim = self.sims.borrow().get(cur).cloned().flatten();
        let Some(sim) = sim else { return };
        if !sim.is_active() {
            return;
        }
        let msgs = self.messages.borrow().clone();
        for a in &msgs {
            framework::refcount::add_ref(&**a); // Adds a reference to the node.
            let mood = a.get_mood();
            let mut footer = K_PRIORITY_FOOTER;
            let (mut header, mut dot, mut right, mut down, mut x) = match mood {
                0 => {
                    footer = K_HIGHEST_PRIORITY_FOOTER;
                    (K_HIGHEST_PRIORITY_HEADER, K_ALARM_DOT, K_ALARM_RIGHT_ARROW, K_ALARM_DOWN_ARROW, K_ALARM_X)
                }
                1 => (K_HIGH_PRIORITY_HEADER, K_BAD_DOT, K_BAD_RIGHT_ARROW, K_BAD_DOWN_ARROW, K_BAD_X),
                5 => (K_MEDIUM_PRIORITY_HEADER, K_GOOD_DOT, K_GOOD_RIGHT_ARROW, K_GOOD_DOWN_ARROW, K_GOOD_X),
                _ => (K_LOW_PRIORITY_HEADER, K_NEUTRAL_DOT, K_NEUTRAL_RIGHT_ARROW, K_NEUTRAL_DOWN_ARROW, K_NEUTRAL_X),
            };
            let mut body_font = K_BODY_FONT;
            if !a.check_flags(ADVICE_FLAG_CURRENT) {
                header = K_EXPIRED_PRIORITY_HEADER;
                dot = K_NEUTRAL_DOT;
                right = K_NEUTRAL_RIGHT_ARROW;
                down = K_NEUTRAL_DOWN_ARROW;
                x = K_NEUTRAL_X;
                body_font = K_BODY_FONT_DEACTIVE;
            }
            let t = a.get_text_title();
            let title = EngineString::from_str(&format!("{header}{K_HEADER_FONT}{}{footer}", c_str(&t)));
            let x = EngineString::from_str(x);
            if mood == MOOD_TITLE_ONLY {
                let dot = EngineString::from_str(dot);
                list.add_entry(&dot, &dot, &title, &title, false, Some(a), &x, false, ADVICE_LIST_BG);
            } else {
                let m = a.get_text_message();
                let body = EngineString::from_str(&format!("{body_font}{}{K_BODY_FOOTER}", c_str(&m)));
                let read = a.check_flags(ADVICE_FLAG_READ);
                let (down, right) = (EngineString::from_str(down), EngineString::from_str(right));
                list.add_entry(&down, &right, &body, &title, read, Some(a), &x, false, ADVICE_LIST_BG);
            }
            framework::refcount::release(&**a); // Releases the node's reference.
        }
        list.rebuild_html(true);
    }

    /// Removes the advice from the list: scans the list, holding each node in a temporary reference guard (AddRef/Release). At the first match, erases it, releasing the node's reference, and releases the guard.
    pub fn remove_message(&self, advice: Option<&Rc<dyn AdviceInterface>>) {
        let msgs = self.messages.borrow().clone();
        for (i, a) in msgs.iter().enumerate() {
            framework::refcount::add_ref(&**a); // Adds a reference to the scanned node.
            if advice.is_some_and(|p| std::ptr::addr_eq(Rc::as_ptr(p), Rc::as_ptr(a))) {
                self.messages.borrow_mut().remove(i);
                framework::refcount::release(&**a); // Releases the scanned node's reference.
                framework::refcount::release(&**a); // Releases the copied reference.
                return;
            }
            framework::refcount::release(&**a); // Releases the guard copy.
        }
    }

    /// Appends the advice to the list through a temporary reference guard, adding references to the node and releasing the guard, then clears flag 32 on the list. Does not check for null.
    pub fn add_message(&self, advice: Option<&Rc<dyn AdviceInterface>>) {
        // The original leaves a null node in the list and falls into SetFlags with a null this.
        let a = advice.expect("cISC4Advice null (the original does not test)");
        framework::refcount::add_ref(&**a); // Adds a reference to the advice.
        framework::refcount::add_ref(&**a); // Adds a reference to the node.
        self.messages.borrow_mut().push(a.clone());
        framework::refcount::release(&**a); // Releases the temporary guard.
        a.set_flags(32, false);
    }

    /// On the panel's parent, hides the controls 0xaa1f1ec5 and 0xea1f1e4d by clearing their flag 1. If no pick-sim dialog is held, creates one for the sim, takes a reference and initialises it. Otherwise shuts the existing dialog down, releases it and clears the slot.
    pub fn add_sim(&self, sim: u32) {
        let parent = self.panel_parent();
        for id in [DIALOG_STATES[2], DIALOG_STATES[1]] {
            if let Some(w) = parent.get_child_window_from_id_recursive(id) {
                w.set_flag(av_win::flags::VISIBLE, false);
            }
        }
        drop(parent);
        if self.pick_sim.borrow().is_none() {
            let p = PickSimWinProc::new(sim);
            *self.pick_sim.borrow_mut() = Some(p.clone());
            p.add_ref();
            p.init();
        }
        let p = self.pick_sim.borrow().clone();
        if let Some(p) = p {
            p.shutdown();
            p.release();
            *self.pick_sim.borrow_mut() = None;
        }
    }

    /// Builds a buffer for the given instance, then finds the transport button's bitmap window under the panel's parent by ID (733653609 plus 8 for a pedestrian). If both the window and the buffer exist, sets the window's bitmap.
    pub fn set_transport_button_image(&self, instance: u32, pedestrian: bool) {
        let buf = SLBuffer::from_ids(0, VEHICLE_ICON_GROUP, instance, 1, false);
        let parent = self.panel_parent();
        let id = ID_TRANSPORT_BUTTON_IMAGE.wrapping_add(u32::from(pedestrian) * 8);
        if let Some(w) = parent.get_child_as_recursive(id, IID_IGZWINBMP)
            && let Some(g) = graphic_buffer(&buf)
            && let Some(b) = as_bmp(&*w)
        {
            b.set_bmp(Some(g));
        }
    }
}

// --- R8-O0-35 ------------------------------------------------------------------------------

/// Panel windows hidden in Init/Hide (1770558675) and shown in Show; the other one
/// (3927907918) stays always hidden.
pub const ID_MYSIM_LIST: u32 = 0x6988_94d3;
pub const ID_MYSIM_EXTRA: u32 = 0xea1f_1e4e;
/// Windows that receive the panel as their notification target in `init`, in order.
pub const INIT_NOTIFICATION_WINDOWS: [u32; 7] =
    [0xca1f_1d9c, 0xaa1f_1ec5, 0xea1f_1e5e, 0xea1f_1e4d, 0xabba_a2d3, 0x6a61_e29f, 0xea1f_1e4e];
/// Caption IDs starting at 0x8a1f1eff, covering name, wealth, sign, age, home, position, job, EQ and HQ, plus the biography text ID 2317631342.
pub const ID_STAT_CAPTION_BASE: u32 = 0x8a1f_1eff;
pub const ID_STAT_BIO: u32 = 0x8a24_3f6e;
/// The group of the zodiac signs' strings (cSLString(0x6a231eaa, mSign[sign], true)).
pub const SIGN_TEXT_GROUP: u32 = 0x6a23_1eaa;
/// Instance IDs for the 12 signs.
pub const SIGN_TEXT_IDS: [u32; 12] = [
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
/// The wealth symbol ("\302\247", '§' in UTF-8), repeated `GetWealth` times (1..3).
pub const WEALTH_SYMBOL: &str = "\u{a7}";

/// Registers the object as a node under the registry's root entry, if one exists, using its name.
fn gdr_add_node(gdr: &dyn GameDataRegistryInterface, obj: &Rc<dyn Object>, name: &str) -> u64 {
    let root = gdr.get_root_node_entry();
    if root == 0 {
        return 0;
    }
    gdr.add_child_entry(Some(obj), name, root, 0, std::ptr::null_mut())
}

/// Registers a value entry under the parent's entry ID, if there is one. Adds a child entry with the key, name, function, parent, flags with bit 0 cleared, and context.
fn gdr_add_value(
    gdr: &dyn GameDataRegistryInterface,
    key: *mut core::ffi::c_void,
    name: &str,
    f: GameDataRegistry_ValueExchangeFn,
    parent: &Rc<dyn Object>,
    flags: i32,
    context: *mut core::ffi::c_void,
) -> u64 {
    let _ = gdr.get_root_node_entry();
    let entry = gdr.get_entry_id(Some(parent));
    if entry == 0 {
        return 0;
    }
    gdr.add_child_entry_value(key, name, f, entry, flags & !1, context)
}

impl MySimWinProc {
    /// Sets up the panel on its parent: clears the stored state field, hides the list (1770558675) and control 3927907918, sets the dialog state to 0, and makes the panel the notification target of the windows in `INIT_NOTIFICATION_WINDOWS`.
    /// Empties the five sim slots as `get_current_sims` does at start: bitmaps, buttons and N hidden, E visible, empty portrait.
    /// Subscribes to the six `SHUTDOWN_NOTIFICATIONS` on `spMS2` without checking the result. If the registry is present, registers the node "`mysims_ui`" and the values "`pop_select_car_dialog`" and "`pop_select_pedestrian_dialog`" (null key, flags 2, context = this).
    pub fn init(&self) {
        let win = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        let parent = self.panel_parent();
        self.st.borrow_mut().sim_count = 0;
        set_window_visible(&*parent, ID_MYSIM_LIST, false, false);
        self.set_dialog_state(0);
        set_window_visible(&*parent, ID_MYSIM_EXTRA, false, false);
        for id in INIT_NOTIFICATION_WINDOWS {
            av_win::controls::utils::set_window_notification_target_recursive_id(&*parent, id, Some(&win));
        }
        let empty = SLBuffer::from_ids(0, PORTRAIT_GROUP, PORTRAIT_EMPTY, 1, false);
        for i in 0..5usize {
            set_window_visible(&*parent, NAME_BITMAPS_ID[i], false, false);
            set_window_visible(&*parent, NAME_BUTTONS_ID[i], false, false);
            set_window_visible(&*parent, NAME_BUTTONS_ID_N[i], false, false);
            set_window_visible(&*parent, NAME_BUTTONS_ID_E[i], true, false);
            set_bmp(&*parent, ID_SIM_PORTRAIT_BASE + i.trunc::<u32>(), graphic_buffer(&empty));
        }
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
        let target: TargetRef = self.me.upgrade().expect("this");
        SHUTDOWN_NOTIFICATIONS.add(&*ms2, &target);
        drop(target);
        let Some(gdr) = game_data_registry() else { return };
        let me: Rc<dyn Object> = self.me.upgrade().expect("this");
        let ctx = Rc::as_ptr(&me).cast::<()>() as *mut core::ffi::c_void;
        gdr_add_node(&*gdr, &me, "mysims_ui");
        gdr_add_value(&*gdr, std::ptr::null_mut(), "pop_select_car_dialog", s_sim_select_car, &me, 2, ctx);
        gdr_add_value(
            &*gdr,
            std::ptr::null_mut(),
            "pop_select_pedestrian_dialog",
            s_sim_select_pedestrian,
            &me,
            2,
            ctx,
        );
    }

    /// Sets the dialog state to 0x6a61e29f. If there is no current sim or it is inactive, stops there.
    /// Otherwise, on the panel's parent, fills the captions from 0x8a1f1eff: name (advisor name plus
    /// personal name), wealth as '§' repeated for 1..3 (empty otherwise), sign text for the sim's sign,
    /// age formatted with %d (as u8), home name, job title, job name, EQ and HQ text, all in one string.
    /// Sets the biography text and sets a field to 2.
    /// Unlike the original game, a sign index of 12 or more panics here rather than reading past the
    /// sign table.
    pub fn set_my_sim_stat_window(&self) {
        let parent = self.panel_parent();
        self.set_dialog_state(DIALOG_STATES[4]);
        let cur = self.st.borrow().current_sim as usize;
        let Some(sim) = self.sims.borrow().get(cur).cloned().flatten() else { return };
        if !sim.is_active() {
            return;
        }
        let advisor = sim.as_advisor().expect("AsAdvisor null (the original does not test)");
        let name = advisor.get_personal_name();
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE, name.as_str());
        let mut l88 = String::new();
        let n = match sim.get_wealth() {
            1 => 1,
            2 => 2,
            3 => 3,
            _ => 0,
        };
        for _ in 0..n {
            l88.push_str(WEALTH_SYMBOL);
        }
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE + 1, &l88);
        let sign = sim.get_sign().trunc::<u8>() as usize;
        let s = ::av_lib::sl_string::SLString::from_ids(SIGN_TEXT_GROUP, SIGN_TEXT_IDS[sign], true);
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE + 2, s.string.as_str());
        let l88 = format!("{}", sim.get_age().trunc::<u8>());
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE + 3, &l88);
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE + 4, sim.get_home_name().as_str());
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE + 5, sim.get_job_title().as_str());
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE + 6, sim.get_job_name().as_str());
        let mut l88 = EngineString::from_str(&l88);
        sim.get_eq_as_text(&mut l88);
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE + 7, l88.as_str());
        sim.get_hq_as_text(&mut l88);
        set_window_caption(&*parent, ID_STAT_CAPTION_BASE + 8, l88.as_str());
        av_win::controls::utils::set_edit_text(&*parent, ID_STAT_BIO, sim.get_bio().as_str());
        self.st.borrow_mut().panel_mode = 2;
    }

    /// Clears flag 32 on each advice in the list that is no longer valid (unless flag 2 is set). Replaces the stored map with a copy of the advisor's current advices, empties the list, then re-adds each advice from the map, last to first, via `add_message`, with a temporary reference around each.
    pub fn get_message_list(&self, advisor: &dyn AdvisorInterface) {
        let msgs = self.messages.borrow().clone();
        for a in &msgs {
            framework::refcount::add_ref(&**a); // Adds a temporary reference.
            if !a.check_flags(2) {
                a.set_flags(32, false);
            }
            framework::refcount::release(&**a); // Releases the temporary reference.
        }
        drop(msgs);
        self.message_map.borrow_mut().clear();
        let current = advisor.get_current_advices_nonconst();
        *self.message_map.borrow_mut() = current;
        let old = std::mem::take(&mut *self.messages.borrow_mut());
        drop(old);
        let keys: Vec<Rc<dyn AdviceInterface>> = self.message_map.borrow().keys().rev().map(|k| k.0.clone()).collect();
        for a in &keys {
            framework::refcount::add_ref(&**a); // Adds a temporary reference.
            self.add_message(Some(a));
            framework::refcount::release(&**a); // Releases the temporary reference.
        }
    }

    /// Hides the list and control 3927907918 on the panel's parent, sets the dialog state to 0, and returns the result of hiding that control. If an agent simulator is held, hides its location and cancels any move-in. Clears the flag field.
    pub fn hide(&self) -> bool {
        let parent = self.panel_parent();
        set_window_visible(&*parent, ID_MYSIM_LIST, false, false);
        self.set_dialog_state(0);
        let r = set_window_visible(&*parent, ID_MYSIM_EXTRA, false, false);
        let agent = self.agent_sim.borrow().clone();
        if let Some(a) = agent {
            a.hide_location();
            a.cancel_move_in();
        }
        self.st.borrow_mut().visible = false;
        r
    }

    /// Refreshes the current sims, then on the panel's parent shows the list (1770558675), sets the dialog state to 0xca1f1d9c and hides the return button (3927907918). With the agent simulator, calls `TrackLocation(null)`, then sets the flag to true.
    pub fn show(&self) -> bool {
        let parent = self.panel_parent();
        self.get_current_sims();
        set_window_visible(&*parent, ID_MYSIM_LIST, true, false);
        self.set_dialog_state(DIALOG_STATES[0]);
        let r = set_window_visible(&*parent, ID_MYSIM_EXTRA, false, false);
        let agent = self.agent_sim.borrow().clone();
        if let Some(a) = agent {
            a.track_location(None);
        }
        self.st.borrow_mut().visible = true;
        r
    }
}

// --- R-O0-01 -------------------------------------------------------------------------------

/// The captions that receive the current sim's name, in this order.
pub const MODE_CAPTION_IDS: [u32; 4] = [0xaa1f_1e6a, 0xaa1f_1e7b, 0x8a1f_1efa, 0x8a1f_1eff];
/// The large portrait of `SetMySimModeWindow` (GetChildAsRecursive(572653653, WinBMPInterface)).
pub const ID_SIM_PORTRAIT_LARGE: u32 = 0x2222_0055;
/// Large-window state 0xaa1f1ec5 and its list (1780424522).
pub const ID_ADVICE_LIST_LARGE: u32 = 0x6a1f_1f4a;
/// Small-window state 0xea1f1e4d and its list (-1440801099).
pub const ID_ADVICE_LIST_SMALL: u32 = 0xaa1f_1eb5;
/// Transport dialog script {0, 0x96a006b0, car 0x4bf325e8 / pedestrian 0xabfaef15}, window 0xcbf32603, as a window generator (interface id 0x5386d516).
pub const TRANSPORT_DIALOG_GROUP: u32 = 0x96a0_06b0;
pub const TRANSPORT_DIALOG_CAR: u32 = 0x4bf3_25e8;
pub const TRANSPORT_DIALOG_PEDESTRIAN: u32 = 0xabfa_ef15;
pub const TRANSPORT_DIALOG_ID: u32 = 0xcbf3_2603;
/// The caption with the sim's name in the dialog (-1410128237), looked up from the panel's parent.
pub const ID_TRANSPORT_SIM_NAME: u32 = 0xabf3_2693;
/// The 3 vehicle-type buttons (740302000 + 0..2), enabled by wealth.
pub const ID_VEHICLE_TYPE_BASE: u32 = 0x2c20_1cb0;
/// Icons per page (`icons_per_page`): 14 pedestrians or 28 vehicles.
pub const ICONS_PER_PAGE_PEDESTRIAN: i32 = 14;
pub const ICONS_PER_PAGE_VEHICLE: i32 = 28;
/// Message type 3 with p1 0x287259f6 is a button click; p2 is the button's id.
pub const MSG_COMMAND: u32 = 3;
pub const CMD_BUTTON_CLICK: u64 = 0x2872_59f6;
/// The type the panel forwards to `DoMessage` of the advice list window (`advice_list`).
pub const MSG_ADVICE_LIST_FORWARD: u32 = 0xe4a8_5d91;
/// The caption that receives the name on button 1270516385 (975118075).
pub const ID_NAME_CAPTION: u32 = 0x3a1f_1efb;
/// Posts `END_MODAL` (15) with the given code to the window.
const MSG_END_MODAL: u32 = 15;

/// Maps a click on a panel button to a command, using the button id (p2) and the large flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelCmd {
    /// Unknown id: only the earlier `CancelMoveIn`.
    Nothing,
    /// 1807395421: sets focus to the panel's parent window and enters U-drive mode on the sim.
    UDriveIt,
    StatWindow,
    /// SetCurrentSim(n, true, true).
    CurrentSim(i32),
    LargeWindow,
    SmallWindow,
    /// Sets `panel_mode` to 0 (only the low 32 bits) and shows the mode window.
    ModeWindow,
    /// Creating the change-house and change-job tools is non-virtual.
    ChangeHouseTool,
    ChangeJobTool,
    /// Creates the dispatch tool on the sim.
    DispatchTool,
    /// ShowChooseTransportDialog(pedestre).
    ChooseTransport(bool),
    /// 1270516385: SetDialogState(0xabbaa2d3) and the sim's name in 0x3a1f1efb.
    NameDialog,
    /// SetDialogState(estado).
    DialogState(u32),
    MainWindow,
    BootSim,
    /// The sim's find operation.
    Find,
}

/// Command ids for the panel. `large` is the large-window flag, read only by ids 3932326589 and 3932326590.
pub fn panel_command(id: u64, large: bool) -> PanelCmd {
    use PanelCmd::{
        BootSim, ChangeHouseTool, ChangeJobTool, ChooseTransport, CurrentSim, DialogState, DispatchTool, Find,
        LargeWindow, MainWindow, ModeWindow, NameDialog, Nothing, SmallWindow, StatWindow, UDriveIt,
    };
    match id {
        1807395421 => UDriveIt,
        1784142440 | 178385642 | 178385643 | 3932326588 => StatWindow,
        2317295043 | 2324644108 | 3399349124 => CurrentSim(0),
        2317295052 | 2324644109 | 3399349123 => CurrentSim(1),
        2324644110 | 3399349122 | 2854165974 => CurrentSim(2),
        2324644111 | 3399349121 | 1780424160 => CurrentSim(3),
        2324644128 | 3399349120 | 1243553258 => CurrentSim(4),
        2317295251 | 2861609673 => LargeWindow,
        3932326589 | 3932326590 if large => LargeWindow,
        3932326589 | 3932326590 | 2861609674 | 2854065972 => SmallWindow,
        706682660 | 2854166149 => ModeWindow,
        733653625 => ChangeHouseTool,
        2344266368 => ChangeJobTool,
        1270524496 => DispatchTool,
        733653608 => ChooseTransport(false),
        3954879088 => ChooseTransport(true),
        1270516385 => NameDialog,
        2854166179 => DialogState(0xea1f_1e5e),
        2854166166 => MainWindow,
        3931626089 => BootSim,
        3391037083 => Find,
        _ => Nothing,
    }
}

/// The calls made by the transport dialog branch, on the window that sent the message (the dialog).
pub trait TransportDialogOps {
    /// Excludes `count` buttons starting at `first` on the window, given `selected`.
    fn exclude_button_by_range(&self, first: u32, count: u32, selected: u32);
    /// Displays the vehicle icons on the window.
    fn display_vehicle_icons(&self);
    /// Posts the message (15) to `win` with the given code.
    fn end_modal(&self, code: u64);
}

struct DialogWinOps<'a> {
    proc: &'a MySimWinProc,
    win: &'a dyn WinInterface,
}

impl TransportDialogOps for DialogWinOps<'_> {
    fn exclude_button_by_range(&self, first: u32, count: u32, selected: u32) {
        av_win::controls::utils::exclude_button_by_range(self.win, first, count, selected);
    }
    fn display_vehicle_icons(&self) {
        self.proc.display_vehicle_icons(self.win);
    }
    fn end_modal(&self, code: u64) {
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.win_msg_post(MSG_END_MODAL, self.win.win().handle(), code);
    }
}

/// The exemplar stored in a button parameter: the variant holds the exemplar's registry
/// address (written by [`exemplar_variant`]), resolved through the av_automata registry.
/// `None` when the variant holds no address or the address is not a registered exemplar.
fn variant_exemplar(v: &av_win::rz::SharedVariant) -> Option<Rc<dyn ResExemplarInterface>> {
    let raw = match &*v.borrow() {
        framework::variant::VariantValue::VoidPtr(p) => *p as u64,
        _ => return None,
    };
    ::av_automata::automata::exemplar_object(raw)
}

/// `static_cast<MySim*>` of the MySimInterface (the original subtracts 0x148): in the port, through the QI
/// of `MySim` (`IID_SC4_MY_SIM`).
fn concrete_sim(sim: &Rc<dyn MySimInterface>) -> Rc<::av_advisors::my_sim::MySim> {
    ::av_advisors::my_sim::MySim::concrete(sim).expect("a cISC4MySim that is not a cSC4MySim")
}

impl MySimWinProc {
    /// The current sim (entry `current_sim` in `sims`) that the original uses without testing.
    fn current(&self) -> Rc<dyn MySimInterface> {
        let cur = self.st.borrow().current_sim as usize;
        self.sims.borrow().get(cur).cloned().flatten().expect("current sim null (the original does not test)")
    }

    /// The common body of the large and small sim window setups: `set_dialog_state(state)`; in the panel's
    /// parent, the state window and, with it, releases `advice_list` and gets the list
    /// (`get_child_as_recursive(list`, `WinAdviceListInterface`)); reads the message list of the current sim's
    /// advisor (reference taken and released around it) and `update_body_text_ctrl`.
    fn set_my_sim_list_window(&self, state: u32, list_id: u32) {
        let parent = self.panel_parent();
        self.set_dialog_state(state);
        if let Some(w) = parent.get_child_window_from_id_recursive(state) {
            drop(self.advice_list.borrow_mut().take());
            let list = w.get_child_as_recursive(list_id, IID_WIN_ADVICE_LIST).and_then(|c| {
                framework::concrete_slot::role_of::<dyn WinAdviceListInterface, _>(&c)
                    .map(|f| av_iface::advice_list_ref(&f))
            });
            *self.advice_list.borrow_mut() = list;
        }
        let advisor = self.current().as_advisor().expect("AsAdvisor null (GetMessageList does not test)");
        framework::refcount::add_ref(&*advisor); // AddRef of AutoRefCount<T>::operator= (the member it replaces)
        self.get_message_list(&*advisor);
        framework::refcount::release(&*advisor); // Release of AutoRefCount<T>::operator= (the member it replaces)
        self.update_body_text_ctrl();
    }

    /// Shows the large layout: state 0xaa1f1ec5 with list 0x6a1f1f4a. At the end the mode field and the large flag are both set to 1.
    pub fn set_my_sim_large_window(&self) {
        self.set_my_sim_list_window(DIALOG_STATES[2], ID_ADVICE_LIST_LARGE);
        self.st.borrow_mut().panel_mode = 1;
        self.st.borrow_mut().large_window = true;
    }

    /// Shows the small layout: state 0xea1f1e4d with list 0xaa1f1eb5. At the end the mode field is set to 1 and the large flag to 0.
    pub fn set_my_sim_small_window(&self) {
        self.set_my_sim_list_window(DIALOG_STATES[1], ID_ADVICE_LIST_SMALL);
        self.st.borrow_mut().panel_mode = 1;
        self.st.borrow_mut().large_window = false;
    }

    /// On the panel's parent shows 0xea1f1e4e, then writes the current sim's name (its advisor's personal name) into the 4 captions of `MODE_CAPTION_IDS`.
    /// If the mode is 2, shows the stat window. If it is 1, shows the small layout (large flag 0) or the large one. Otherwise sets the dialog state to 0.
    /// The large portrait 0x22220055 is set even with a null buffer. If its bitmap id is 0, it uses the bitmap file from the sim directory with colour type 8. Otherwise it builds a buffer from (0, 0x46a006b0, id, 1, false).
    pub fn set_my_sim_mode_window(&self) {
        let parent = self.panel_parent();
        set_window_visible(&*parent, ID_MYSIM_EXTRA, true, false);
        let name =
            self.current().as_advisor().expect("AsAdvisor null (the original does not test)").get_personal_name();
        for id in MODE_CAPTION_IDS {
            set_window_caption(&*parent, id, name.as_str());
        }
        let panel_mode = self.st.borrow().panel_mode;
        match panel_mode {
            2 => self.set_my_sim_stat_window(),
            1 if !self.st.borrow().large_window => self.set_my_sim_small_window(),
            1 => self.set_my_sim_large_window(),
            _ => {
                self.set_dialog_state(0);
            }
        }
        let sim = self.current();
        let id = sim.get_bitmap_id();
        let buf = if id == 0 {
            let mut path = EngineString::new();
            ctx().sc4().get_my_sim_directory(&mut path);
            let file = sim.get_bitmap_file();
            path.append(file.as_str());
            SLBuffer::from_path(&path, 8, false)
        } else {
            SLBuffer::from_ids(0, PORTRAIT_GROUP, id.cast_unsigned(), 1, false)
        };
        set_bmp(&*parent, ID_SIM_PORTRAIT_LARGE, graphic_buffer(&buf));
    }

    /// Sets the current sim slot. Does nothing when `sim > 4` (signed). Otherwise stores `sim`; if `show` is set and the slot holds the sim, runs `SetMySimModeWindow`. Otherwise, if `add` is set and the slot is empty, adds the sim.
    /// The agent simulator of the city (spCity is not tested; null ends here): calls `SetActiveUIPanelSim` with the sim, or -1 when there is none. With a sim, sets the transport button image from the model button bitmap id, for true and then for false.
    /// Note: a negative `sim` passes the check and would index before the array; here it panics instead.
    pub fn set_current_sim(&self, sim: i32, show: bool, add: bool) {
        if sim > 4 {
            return;
        }
        let idx = usize::try_from(sim).expect("SetCurrentSim negative reads outside the array in the original");
        self.st.borrow_mut().current_sim = sim.cast_unsigned();
        let has = self.sims.borrow()[idx].is_some();
        if show && has {
            self.set_my_sim_mode_window();
        } else if add && !has {
            self.add_sim(sim.cast_unsigned());
        }
        let city = ctx().city();
        let Some(agent) = city.get_my_sim_agent_simulator() else { return };
        let cur = self.st.borrow().current_sim;
        let s = self.sims.borrow().get(cur as usize).cloned().flatten();
        let Some(s) = s else {
            agent.set_active_ui_panel_sim(-1);
            return;
        };
        agent.set_active_ui_panel_sim(cur.cast_signed());
        let id = s.get_model_button_bitmap_id(true);
        self.set_transport_button_image(id.cast_unsigned(), true);
        let id = s.get_model_button_bitmap_id(false);
        self.set_transport_button_image(id.cast_unsigned(), false);
    }

    /// Sets the main window's dialog state to 0xca1f1d9c and stores the current sim index and its second field. Refreshes the sim list.
    /// Without a current sim, or with it inactive, it stops. Otherwise it writes the sim's name into the 4 captions of `MODE_CAPTION_IDS`. If the number of sims grew (unsigned), it calls `SetCurrentSim` with the old index, true, false.
    pub fn set_my_sim_main_window(&self) {
        let parent = self.panel_parent();
        self.set_dialog_state(DIALOG_STATES[0]);
        let prev_sim = self.st.borrow().current_sim;
        let prev_count = self.st.borrow().sim_count;
        self.get_current_sims();
        let cur = self.st.borrow().current_sim as usize;
        let Some(sim) = self.sims.borrow().get(cur).cloned().flatten() else { return };
        if !sim.is_active() {
            return;
        }
        let name = sim.as_advisor().expect("AsAdvisor null (the original does not test)").get_personal_name();
        for id in MODE_CAPTION_IDS {
            set_window_caption(&*parent, id, name.as_str());
        }
        if self.st.borrow().sim_count > prev_count {
            self.set_current_sim(prev_sim.cast_signed(), true, false);
        }
    }

    /// On the panel's parent enables the add button (`SetFlag(2, true)`, no null check), deletes the current sim from the game, then calls `SetMySimMainWindow`.
    pub fn boot_sim(&self) {
        let parent = self.panel_parent();
        parent
            .get_child_window_from_id_recursive(ID_ADD_SIM)
            .expect("window null (the original does not test)")
            .set_flag(FLAG_ENABLED, true);
        self.current().delete_from_game();
        self.set_my_sim_main_window();
    }

    /// Shows the car/pedestrian transport chooser for the current sim. Releases the stored choice and clears it. Does nothing without a current sim.
    /// With a sim: takes a reference, pauses the game automatically with (0, 1, 1, 1), and opens dialog 0xcbf32603 from script {0, 0x96a006b0, car/pedestrian} on the panel's parent, with the panel as its window proc.
    /// When created: sets the sim's name in 0xabf32693. With 740302000 in the dialog, enables the 3 transport types by wealth (`GetWealth`: the first always, the second if > 1, the third if > 2). Clamps the chosen type to wealth-1 (signed) and marks it. The dialog notifies itself. Sets the page to 0 and the button count to 14 or 28. Refreshes the vehicle icons and marks 0x34560000 among the transport buttons.
    /// Shown modally (restore window location, run modal, save window location). With a non-zero result, the chosen button's exemplar gives parameter 0x8c0855d4, read into the chosen-transport field. With the active sim, sets its car or pedestrian and the transport button image for the vehicle icon. Destroys the dialog at the end.
    pub fn show_choose_transport_dialog(&self, pedestrian: bool) {
        drop(self.chosen_exemplar.borrow_mut().take());
        self.st.borrow_mut().pedestrian = pedestrian;
        let cur = self.st.borrow().current_sim as usize;
        let Some(sim) = self.sims.borrow().get(cur).cloned().flatten() else { return };
        framework::refcount::add_ref(&*sim); // Takes a reference on the sim.
        {
            let _pause = ::av_lib::utility::GameAutoPause::new(false, true, true, true);
            let key = PersistResourceKey {
                type_id: 0,
                group_id: TRANSPORT_DIALOG_GROUP,
                instance_id: if pedestrian { TRANSPORT_DIALOG_PEDESTRIAN } else { TRANSPORT_DIALOG_CAR },
            };
            let parent = self.panel_parent();
            let game = ::av_lib::utility::GameServices::get();
            let svc = game.util();
            let created =
                ::av_lib::utility::create_window_from_script_key(&key, Some(&parent), TRANSPORT_DIALOG_ID, &svc)
                    .filter(|w| av_win::controls::r#gen::as_win_gen(&**w).is_some());
            if let Some(dlg) = created {
                self.run_transport_dialog(&*sim, &dlg, pedestrian);
            }
        }
        framework::refcount::release(&*sim); // Releases the sim reference.
    }

    /// The part of the transport chooser that runs after the dialog is created.
    fn run_transport_dialog(&self, sim: &dyn MySimInterface, dlg: &WinRef, pedestrian: bool) {
        let proc: Rc<dyn av_win::win::WinProcInterface> = self.me.upgrade().expect("this");
        av_win::controls::r#gen::as_win_gen(&**dlg).expect("cIGZWinGen").set_win_proc(Some(proc));
        let name = sim.as_advisor().expect("AsAdvisor null (the original does not test)").get_personal_name();
        set_window_caption(&*self.panel_parent(), ID_TRANSPORT_SIM_NAME, name.as_str());
        if dlg.get_child_window_from_id_recursive(ID_VEHICLE_TYPE_BASE).is_some() {
            let wealth = sim.get_wealth();
            set_window_enabled(&**dlg, ID_VEHICLE_TYPE_BASE, true);
            set_window_enabled(&**dlg, ID_VEHICLE_TYPE_BASE + 1, wealth > 1);
            set_window_enabled(&**dlg, ID_VEHICLE_TYPE_BASE + 2, wealth > 2);
            if self.st.borrow().vehicle_type.cast_signed() >= wealth {
                self.st.borrow_mut().vehicle_type = wealth.wrapping_sub(1).cast_unsigned();
            }
            let sel = self.st.borrow().vehicle_type.wrapping_add(ID_VEHICLE_TYPE_BASE);
            av_win::controls::utils::exclude_button_by_range(&**dlg, ID_VEHICLE_TYPE_BASE, 3, sel);
        }
        av_win::controls::utils::set_window_notification_target_recursive(&**dlg, Some(dlg));
        self.st.borrow_mut().vehicle_page = 0;
        self.st.borrow_mut().icons_per_page =
            if pedestrian { ICONS_PER_PAGE_PEDESTRIAN } else { ICONS_PER_PAGE_VEHICLE };
        self.display_vehicle_icons(&**dlg);
        self.st.borrow_mut().selected_button = ID_VEHICLE_BUTTON_BASE;
        let icons_per_page = self.st.borrow().icons_per_page.cast_unsigned();
        av_win::controls::utils::exclude_button_by_range(
            &**dlg,
            ID_VEHICLE_BUTTON_BASE,
            icons_per_page,
            ID_VEHICLE_BUTTON_BASE,
        );
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(dlg), true);
        let wm = av_win::services::wm().expect("RZ::WM()");
        let r = wm.do_modal_win(dlg);
        saver.save_window_location(Some(dlg));
        let selected_button = self.st.borrow().selected_button;
        if r != 0
            && let Some(btn) = dlg.get_child_as_recursive(selected_button, IID_IGZWINBTN)
            && let Some(v) = btn.get_param(PARAM_VEHICLE_EXEMPLAR)
        {
            drop(self.chosen_exemplar.borrow_mut().take());
            let ex = variant_exemplar(&v);
            *self.chosen_exemplar.borrow_mut() = ex.clone();
            if let Some(ex) = ex
                && sim.is_active()
            {
                if pedestrian {
                    sim.set_pedestrian(Some(&ex));
                } else {
                    sim.set_car(Some(&ex));
                }
                let holder =
                    ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original does not test)");
                if let Some(icon) = get_property_u32(&holder, PROP_VEHICLE_ICON) {
                    self.set_transport_button_image(icon, pedestrian);
                }
            }
        }
        wm.destroy_window(dlg);
    }

    /// Handles messages for the panel itself. The list-type message 0xe4a85d91 is forwarded to the list window's message handler. A button click (type 3, id 0x287259f6) cancels the agent's pending move-in and runs the panel command for the id. Always returns false.
    /// Clicks from other windows, such as the transport dialog, go to [`Self::transport_dialog_command`].
    pub fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let panel = self.win.borrow().clone().expect("this+0x20 null (the original does not test)");
        if panel.win().handle() == win.win().handle() {
            if msg.msg_type == MSG_ADVICE_LIST_FORWARD {
                let list = self.advice_list.borrow().clone().expect("+0x30 null (the original does not test)");
                list.as_igz_win().expect("AsIGZWin null (the original does not test)").do_message(msg);
                return false;
            }
            if msg.msg_type != MSG_COMMAND || msg.p1 != CMD_BUTTON_CLICK {
                return false;
            }
            self.agent_sim.borrow().clone().expect("+0x68 null (the original does not test)").cancel_move_in();
            let large = self.st.borrow().large_window;
            self.run_panel_command(panel_command(msg.p2, large));
            return false;
        }
        if msg.msg_type != MSG_COMMAND || msg.p1 != CMD_BUTTON_CLICK {
            return false;
        }
        self.transport_dialog_command(msg.p2, &DialogWinOps { proc: self, win })
    }

    /// Runs a [`PanelCmd`] from the panel's message handling.
    pub fn run_panel_command(&self, cmd: PanelCmd) {
        match cmd {
            PanelCmd::Nothing => {}
            PanelCmd::UDriveIt => {
                let wm = av_win::services::wm().expect("RZ::WM()");
                let parent = self.panel_parent();
                wm.set_focus(Some(&parent));
                self.current().enter_u_drive_it();
            }
            PanelCmd::StatWindow => self.set_my_sim_stat_window(),
            PanelCmd::CurrentSim(n) => self.set_current_sim(n, true, true),
            PanelCmd::LargeWindow => self.set_my_sim_large_window(),
            PanelCmd::SmallWindow => self.set_my_sim_small_window(),
            PanelCmd::ModeWindow => {
                self.st.borrow_mut().panel_mode = 0;
                self.set_my_sim_mode_window();
            }
            PanelCmd::ChangeHouseTool => {
                concrete_sim(&self.current()).create_change_house_tool();
            }
            PanelCmd::ChangeJobTool => {
                concrete_sim(&self.current()).create_change_job_tool();
            }
            PanelCmd::DispatchTool => {
                self.current().create_dispatch_tool();
            }
            PanelCmd::ChooseTransport(p) => self.show_choose_transport_dialog(p),
            PanelCmd::NameDialog => {
                self.set_dialog_state(DIALOG_STATES[5]);
                let name = self
                    .current()
                    .as_advisor()
                    .expect("AsAdvisor null (the original does not test)")
                    .get_personal_name();
                set_window_caption(&*self.panel_parent(), ID_NAME_CAPTION, name.as_str());
            }
            PanelCmd::DialogState(s) => {
                self.set_dialog_state(s);
            }
            PanelCmd::MainWindow => self.set_my_sim_main_window(),
            PanelCmd::BootSim => self.boot_sim(),
            PanelCmd::Find => self.current().find(),
        }
    }

    /// Handles a click on the transport dialog.
    /// 0x34560000..=0x3456001b sets the chosen transport id and marks it among the transport buttons, returns true. 0xcc07ea2d..=0xcc07ea32 sets the vehicle offset to id - 0xcc07ea2d plus the base field (int) and refreshes the vehicle icons, returns true.
    /// 740302000..=740302002 sets the wealth-type choice to id - 740302000, marks it among the 3 and refreshes the icons, returns false. 737355419 and 2884839130 end the modal with 0. 1811097297 ends it with 1.
    /// 1811610216 and 1811610222 move the page by -1 and +1 and refresh the icons, returns true. Everything else returns false.
    pub fn transport_dialog_command(&self, id: u64, ops: &dyn TransportDialogOps) -> bool {
        if id >= u64::from(ID_VEHICLE_BUTTON_BASE) {
            if id <= u64::from(ID_VEHICLE_BUTTON_BASE) + 0x1b {
                self.st.borrow_mut().selected_button = id.trunc::<u32>();
                let icons_per_page = self.st.borrow().icons_per_page.cast_unsigned();
                ops.exclude_button_by_range(ID_VEHICLE_BUTTON_BASE, icons_per_page, id.trunc::<u32>());
                return true;
            }
            if id.wrapping_sub(u64::from(ID_VEHICLE_PAGE_BASE) + 1) <= 5 {
                let page =
                    (id.trunc::<i32>()).wrapping_add(self.st.borrow().first_page_button).wrapping_add(871_896_531);
                self.st.borrow_mut().vehicle_page = page;
                ops.display_vehicle_icons();
                return true;
            }
        }
        match id {
            740302000..=740302002 => {
                self.st.borrow_mut().vehicle_type = (id - 740302000).trunc::<u32>();
                ops.exclude_button_by_range(ID_VEHICLE_TYPE_BASE, 3, id.trunc::<u32>());
                ops.display_vehicle_icons();
                false
            }
            737355419 | 2884839130 => {
                ops.end_modal(0);
                true
            }
            1811097297 => {
                ops.end_modal(1);
                true
            }
            1811610216 => {
                {
                    let new_vehicle_page = self.st.borrow().vehicle_page.wrapping_sub(1);
                    self.st.borrow_mut().vehicle_page = new_vehicle_page;
                }
                ops.display_vehicle_icons();
                true
            }
            1811610222 => {
                {
                    let new_vehicle_page = self.st.borrow().vehicle_page.wrapping_add(1);
                    self.st.borrow_mut().vehicle_page = new_vehicle_page;
                }
                ops.display_vehicle_icons();
                true
            }
            _ => false,
        }
    }
}

impl av_win::win::WinProcInterface for MySimWinProc {
    fn query_interface(&self, iid: u32) -> bool {
        MySimWinProc::query_interface(self, iid)
    }
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        MySimWinProc::do_win_proc_message(self, win, msg)
    }
    /// Only in Avenue (live play, the redraw skip): only button commands and the advice list's message are
    /// handled, so the paint messages are left unanswered and the panel paints its default look; there is nothing
    /// of its own to hash.
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        true
    }
}

#[cfg(test)]
mod tests_add_sim_and_picker;
#[cfg(test)]
mod tests_paint;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<MySimPanelState>();
    }

    #[test]
    fn new_panel_starts_in_mode_one_and_small() {
        let p = MySimWinProc::new(None);
        let st = *p.st.borrow();
        assert_eq!((st.panel_mode, st.current_sim, st.sim_count, st.ref_count), (1, 0, 0, 0));
        assert!(!st.large_window && !st.visible && !st.pedestrian);
        assert!(p.win.borrow().is_none() && p.pick_sim.borrow().is_none());
    }

    #[test]
    fn large_flag_gates_the_large_window_command() {
        assert!(matches!(panel_command(3932326589, true), PanelCmd::LargeWindow));
        assert!(!matches!(panel_command(3932326589, false), PanelCmd::LargeWindow));
    }
}
