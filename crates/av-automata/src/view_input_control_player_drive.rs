use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::rc::Rc;

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;

/// Occupant type the filter asks for (`GetType` == -948781160).
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772bf98;
/// Network flags passed to `HasAnyNetworkFlag` (8143).
pub const PLAYER_DRIVE_NETWORK_FLAGS: u32 = 0x1fcf;

/// The cell-vector table starts as 16 zeroed vectors (48 floats), since the header constants are compile-time values here.
/// This is only the starting value; see [`kf_cell_vectors`].
pub const K_F_CELL_VECTORS: [Vector3; 16] = [Vector3 { x: 0.0, y: 0.0, z: 0.0 }; 16];

thread_local! {
    /// The table holds zeros until [`train_junction_cell_vectors`] fills it with the normalized cell edges during initialisation.
    /// The path-bitmap and arrow-bitmap-quad lookups read it.
    static KF_CELL_VECTORS: Cell<[Vector3; 16]> = const { Cell::new(K_F_CELL_VECTORS) };
}

/// The current `kfCellVectors` (`[a * 4 + b]`).
pub fn kf_cell_vectors() -> [Vector3; 16] {
    KF_CELL_VECTORS.with(std::cell::Cell::get)
}

/// Writes `kfCellVectors` (`TrainJunctionView::Init`).
pub fn set_kf_cell_vectors(v: [Vector3; 16]) {
    KF_CELL_VECTORS.with(|c| c.set(v));
}

/// Entry `[a * 4 + b]` is `p[b] - p[a]` over the edge midpoints p = (0,0,8), (8,0,0), (16,0,8), (8,0,16), normalized by the reciprocal of its length when a != b.
/// x and y are multiplied by `k`, and z by `k * z`, before normalizing. The diagonal stays zero.
pub fn train_junction_cell_vectors() -> [Vector3; 16] {
    let p = [[0.0f32, 0.0, 8.0], [8.0, 0.0, 0.0], [16.0, 0.0, 8.0], [8.0, 0.0, 16.0]];
    let one = ::av_scene3d::utilities::SCENE_K_ONE;
    let mut out = [Vector3 { x: 0.0, y: 0.0, z: 0.0 }; 16];
    for a in 0..4 {
        for b in 0..4 {
            let x = p[b][0] - p[a][0];
            let y = p[b][1] - p[a][1];
            let z = p[b][2] - p[a][2];
            out[a * 4 + b] = if a == b {
                Vector3 { x, y, z }
            } else {
                let k = one / (z * z + (y * y + x * x)).sqrt();
                Vector3 { x: x * k, y: y * k, z: k * z }
            };
        }
    }
    out
}

/// Nothing left to run at startup: the constants are compile-time values and the cell vectors start at zero.
pub fn global_init() {}

/// An occupant filter with no state. Its destructor does nothing, so there is no `Drop` impl.
pub struct TrafficNetworkFilterPlayerDrive {
    pub base: OccupantFilter,
}

impl TrafficNetworkFilterPlayerDrive {
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new() })
    }
}

impl Object for TrafficNetworkFilterPlayerDrive {
    // Answers the serializable, unknown and occupant-filter interfaces, checked in that order.
    framework::interfaces! { TrafficNetworkFilterPlayerDrive {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
    // AddRef/Release: OccupantFilter's (no side effect), the Object defaults.
}

impl OccupantFilterInterface for TrafficNetworkFilterPlayerDrive {
    /// Includes an occupant only if its type is the network type and it has any network flag in the mask 8143.
    /// Returns the result as a plain bool.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        if occ.get_type() != OCCUPANT_TYPE_NETWORK {
            return false;
        }
        let Some(net) = occ.as_network_occupant() else {
            return false;
        };
        net.has_any_network_flag(PLAYER_DRIVE_NETWORK_FLAGS)
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

impl Serializable for TrafficNetworkFilterPlayerDrive {
    framework::delegate! { to self.base;
        fn write(&self, ostream: &dyn OStream) -> bool;
        fn read(&self, istream: &dyn IStream) -> bool;
        fn get_gzclsid(&self) -> u32;
    }
}

// =============================================================================================
// ViewInputControlPlayerDrive / TrainJunctionView (sheet R8-O0-19)
// =============================================================================================
//
// The structure differs from the original game in these ways (the rest of both types comes in
// R9-O0-18 and R10-*):
// - Members are Cell/RefCell fields. Pointers held with a reference count are `Rc`s: releasing one
//   is dropping the taken value, in the original's order.
// - The command server and the renderer come typed from the context: the command server as `Rc<dyn
//   CommandServerExecute>` (for the ExecuteCommand call only), the renderer as `Rc<dyn
//   Render3DInterface>`.
// - The list of callback targets is a Vec in list order (index 0 is the first element).

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use ::av_lib::view_input_control::ViewInputControl;
use ::av_scene3d::texture_binding::TextureBindingRef;
use ::framework::message2::{Message2, StandardMessage, TargetRef};

use crate::view_input_control_automata_debug::ViewObject3D;

/// The control ID assigned on construction.
pub const PLAYER_DRIVE_ID: u32 = 0x2b70_9676;
pub const PLAYER_DRIVE_CURSOR_ID: u32 = 0xc16c_4e1b;
/// Queried before the base class's interfaces; answers with this object.
pub const IID_PLAYER_DRIVE_MESSAGE_TARGET: u32 = 0x4522_94aa;
/// Message type posted by the callback sender.
pub const MSG_PLAYER_DRIVE_CALLBACK: u32 = <msg::PlayerDriveCallback as MessageId>::ID;
/// Event code carried as the second data field of the callback message.
pub type ECallbackEvent = u32;
/// Window message type for command messages.
pub const WIN_MSG_COMMAND: u32 = 3;
pub const WIN_MSG_BUTTON_CLICKED: u32 = 0x2872_59f6;
/// Button ID of the message -> command for the command server's `ExecuteCommand` call.
pub const DRIVE_UI_BUTTON_COMMANDS: [(u64, u32); 4] =
    [(0x4992_046a, 0x6a93_5cb7), (0x2c16_c9cb, 0xac1f_0449), (0xe992_0494, 0x6a93_5cba), (0x4c1a_5cc9, 0xcc1f_0457)];

/// Command server `ExecuteCommand`, always called with two null parameter sets.
/// The command server handle is held as an `Rc<dyn CommandServerExecute>`.
pub use av_iface::sl::CommandServerInterface as CommandServerExecute;

/// Three command entries (id and name, no description) that Init registers and Shutdown unregisters, along with their notifications.
pub const COMMAND_TABLE: [(u32, &str); 3] =
    [(0xac1f_0449, "MinimizeDrivingPanel"), (0xcc1f_0457, "MaximizeDrivingPanel"), (0xac1f_045d, "ToggleDrivingPanel")];
/// The message2 notification of the target subobject besides the commands (`DoMessage`: the
/// zoom buttons).
pub const MSG_ZOOM_BUTTONS: u32 = <msg::ViewChanged as MessageId>::ID;
/// Tracker type value 4, passed to show-all-indicators on shutdown.
pub const TRACKER_CSI: u32 = 4;

/// The realtime debug display, which is not ported, so this always returns `None` and its line calls are skipped.
fn rdd() -> Option<Rc<dyn sl::RealtimeDebugDisplay>> {
    ctx().try_rdd_service()
}

/// `SL::spMS2` as the message server (the helper of automata.rs).
fn ms2() -> Option<Rc<dyn ::framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The animation tick manager service, as an optional handle.
fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    let a = ::av_lib::sl_accessor::atm_typed()?;
    Some(&a).cloned()
}

/// Shows or hides all indicators for a tracker type on the dispatch vehicle view, which is the one the dispatch manager returns and Init stores.
fn dispatch_vehicle_view_show_all_indicators(view: &dyn DispatchVehicleViewInterface, tracker: u32, show: bool) {
    view.show_all_indicators(DispatchVehicleView_TrackerType(tracker), show);
}

fn command_server() -> Rc<dyn CommandServerExecute> {
    ctx().command_server()
}

fn renderer() -> Rc<dyn Render3DInterface> {
    ctx().renderer()
}

/// Plain-data state of [`ViewInputControlPlayerDrive`], kept in one `RefCell` so it is
/// `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerDriveViewState {
    /// The occupant being tracked; zero at first.
    pub tracked_occupant_id: u32,
    /// Set to 1 by the constructor.
    pub byte_64: u8,
    /// Top speed of the speed gauge; 0.042 at first.
    pub max_speed: f32,
    /// Two flag bytes, zero at first.
    pub toggle_6c: u8,
    pub toggle_6d: u8,
    /// Width of one cell, and the reciprocal of it; both 1.0 at first.
    pub cell_width: f32,
    pub inv_cell_width: f32,
}

impl Default for PlayerDriveViewState {
    fn default() -> Self {
        PlayerDriveViewState {
            tracked_occupant_id: 0,
            byte_64: 1,
            max_speed: f32::from_bits(0x3d2c_0831),
            toggle_6c: 0,
            toggle_6d: 0,
            cell_width: 1.0,
            inv_cell_width: 1.0,
        }
    }
}

plain_state_accessors!(ViewInputControlPlayerDrive, st, {
    tracked_occupant_id / put_tracked_occupant_id: u32,
    byte_64 / put_byte_64: u8,
    max_speed / put_max_speed: f32,
    toggle_6c / put_toggle_6c: u8,
    toggle_6d / put_toggle_6d: u8,
    cell_width / put_cell_width: f32,
    inv_cell_width / put_inv_cell_width: f32,
});

/// ViewInputControlPlayerDrive (sizeof 0x148).
pub struct ViewInputControlPlayerDrive {
    /// The view input control this type builds on. Its 3D view is the `view3d` field.
    pub base: ViewInputControl,
    pub me: Weak<ViewInputControlPlayerDrive>,
    /// The driven object as an `AutomatonInterface`, held as a shared reference.
    pub automaton: RefCell<Option<Rc<dyn AutomatonInterface>>>,
    /// The `DispatchVehicleViewInterface`, held as a shared reference, taken from the dispatch
    /// manager.
    pub dispatch_vehicle_view: RefCell<Option<Rc<dyn DispatchVehicleViewInterface>>>,
    /// The plain-data members (tracked occupant, speed gauge, toggles, cell width).
    pub(crate) st: RefCell<PlayerDriveViewState>,
    /// A `Timer`, 4 bytes.
    pub timer: ::av_win::controls::text_edit::timer::Timer,
    /// The shared object, released when input ends or on shutdown.
    pub hovered_automaton: RefCell<Option<Rc<dyn Object>>>,
    /// A list of message targets, each held as a shared reference and added when a callback
    /// target is registered.
    pub callback_targets: RefCell<Vec<TargetRef>>,
    /// The `TerrainInterface` interface, held as a shared reference.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// Four strings, each created by Init and registered with the realtime debug display. The
    /// constructor zeroes the first string and the last two; the second is left as it was (None
    /// here).
    pub strings: [RefCell<Option<Rc<dyn framework::string::StringInterface>>>; 4],
    /// Occupant filter for `PickAutomaton`, held as a shared reference.
    pub automaton_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// Occupant filter for `PickNetworkOccupant`, held as a shared reference.
    pub network_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// The city's vehicle, pedestrian, aircraft and watercraft managers, held as shared
    /// references.
    pub vehicle_manager: RefCell<Option<Rc<dyn AutomataManagerInterface>>>,
    pub pedestrian_manager: RefCell<Option<Rc<dyn AutomataManagerInterface>>>,
    pub aircraft_manager: RefCell<Option<Rc<dyn AutomataManagerInterface>>>,
    pub watercraft_manager: RefCell<Option<Rc<dyn AutomataManagerInterface>>>,
    /// `TrainJunctionView`, held as a shared reference.
    pub junction_view: RefCell<Option<Rc<TrainJunctionView>>>,
    /// The `SimulatorInterface` interface, held as a shared reference.
    pub simulator: RefCell<Option<Rc<dyn SimulatorInterface>>>,
    /// The two windows `ShowUI` creates, of type `WinInterface`.
    pub drive_ui: RefCell<Option<Rc<dyn WinInterface>>>,
    pub status_ui: RefCell<Option<Rc<dyn WinInterface>>>,
    /// The `TrafficNetworkMapInterface` interface, held as a shared reference.
    pub traffic_network_map: RefCell<Option<Rc<dyn TrafficNetworkMapInterface>>>,
    /// The `AutomataScriptSystemInterface` interface of the city, held as a shared reference.
    pub script_system: RefCell<Option<Rc<dyn AutomataScriptSystemInterface>>>,
    /// The view's previous key accelerator, and the one Init creates.
    pub prev_key_accelerator: RefCell<Option<Rc<dyn WinKeyAcceleratorInterface>>>,
    pub key_accelerator: RefCell<Option<Rc<dyn WinKeyAcceleratorInterface>>>,
}

impl ViewInputControlPlayerDrive {
    /// Builds the view with default state: the base view, one flag set to 1, the value 0.042, two scale values of 1.0, a zeroed 128-byte buffer, an empty callback list and a timer of 4.
    /// Sets the control ID and cursor ID.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| {
            let s = ViewInputControlPlayerDrive {
                base: ViewInputControl::new(),
                me: me.clone(),
                automaton: RefCell::new(None),
                dispatch_vehicle_view: RefCell::new(None),
                st: RefCell::new(PlayerDriveViewState::default()),
                timer: ::av_win::controls::text_edit::timer::Timer::new(4),
                hovered_automaton: RefCell::new(None),
                callback_targets: RefCell::new(Vec::new()),
                terrain: RefCell::new(None),
                strings: Default::default(),
                automaton_filter: RefCell::new(None),
                network_filter: RefCell::new(None),
                vehicle_manager: RefCell::new(None),
                pedestrian_manager: RefCell::new(None),
                aircraft_manager: RefCell::new(None),
                watercraft_manager: RefCell::new(None),
                junction_view: RefCell::new(None),
                simulator: RefCell::new(None),
                drive_ui: RefCell::new(None),
                status_ui: RefCell::new(None),
                traffic_network_map: RefCell::new(None),
                script_system: RefCell::new(None),
                prev_key_accelerator: RefCell::new(None),
                key_accelerator: RefCell::new(None),
            };
            s.base.id.set(PLAYER_DRIVE_ID);
            s.base.cursor_id.set(PLAYER_DRIVE_CURSOR_ID);
            s
        })
    }

    /// Answers the message-target interface with this object, adding a reference. Any other interface is passed to the base view input control.
    pub fn accepts_iid(&self, iid: u32) -> bool {
        if iid == IID_PLAYER_DRIVE_MESSAGE_TARGET {
            self.base.add_ref();
            return true;
        }
        self.base.accepts_iid(iid)
    }

    /// Delegates to the base class's `add_ref`.
    pub fn add_ref(&self) -> u32 {
        self.base.add_ref()
    }

    /// Delegates to the base class's release. When the last reference goes, the base calls this view's shutdown, and dropping the last Rc frees the object.
    pub fn release(&self) -> u32 {
        self.base.release_with(|| {
            self.shutdown();
        })
    }

    /// Shuts the view down once; a repeat call returns true immediately. Steps, in order:
    /// - Unregisters the three commands from the command server.
    /// - Clears the key accelerator on the view, if any.
    /// - If there is a dispatch vehicle view, shows all indicators for tracker 4, visible only when the city's situation indicators are visible (true when there is no city or manager).
    /// - Clears the callback list, stops tracking, clears cursor text, resumes the simulation and hides the UI.
    /// - Restores the minimized UI, ends sound, and removes this view's notifications for the message ID and three commands, if the MS2 service exists.
    /// - Removes the view object from the renderer and shuts down the junction view.
    /// - Removes the debug lines, if the debug display exists, and clears cursor text again.
    /// - Removes the view from the animation tick manager with ID 255, exits the automata drive view and shuts down the base input control.
    ///   Some members are dropped rather than explicitly released, and the base shutdown is skipped on this path, so some members are not released.
    ///   The command server comes from the shared service handle. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        self.base.initialized.set(false);
        let cs = command_server();
        cs.unregister_commands(&COMMAND_TABLE);
        let view = self.base.view3d.borrow().clone();
        if let Some(view) = view {
            let prev = self.prev_key_accelerator.borrow().clone();
            view.set_key_accelerator(prev.as_ref());
            let old = self.key_accelerator.borrow_mut().take();
            drop(old);
            let old = self.prev_key_accelerator.borrow_mut().take();
            drop(old);
        }
        let dv = self.dispatch_vehicle_view.borrow().clone();
        if let Some(dv) = dv {
            let show = match ctx().try_city() {
                None => true,
                Some(city) => match city.get_city_situation_manager() {
                    None => true,
                    Some(csm) => csm.get_csi_visible(),
                },
            };
            dispatch_vehicle_view_show_all_indicators(&*dv, TRACKER_CSI, show);
        }
        let targets = std::mem::take(&mut *self.callback_targets.borrow_mut());
        for t in targets {
            drop(t);
        }
        self.stop_tracking();
        let f88 = self.hovered_automaton.borrow_mut().take();
        if let Some(f88) = f88 {
            drop(f88);
            self.view3d_unchecked().clear_cursor_text(PLAYER_DRIVE_CURSOR_TEXT);
        }
        self.pause_everything(false);
        self.hide_ui();
        self.view3d_unchecked().minimize_ui(false);
        let old = self.simulator.borrow_mut().take();
        drop(old);
        let old = self.traffic_network_map.borrow_mut().take();
        drop(old);
        aems().end_sound(AEMSEvents_AEMSEventType(0));
        if let Some(ms2) = ms2() {
            let me = self.target2_40();
            ms2.unsubscribe::<msg::ViewChanged>(&me);
            for (id, _) in COMMAND_TABLE {
                ms2.remove_notification(&me, id);
            }
        }
        let jv = self.junction_view.borrow().clone();
        if let Some(jv) = jv {
            renderer().remove_view_object(Some(&(jv.clone() as Rc<dyn ViewObject3DInterface>)));
            jv.shutdown();
            drop(jv);
            let old = self.junction_view.borrow_mut().take();
            drop(old);
        }
        if let Some(rdd) = rdd() {
            for i in [3, 0, 2, 1] {
                let s = self.strings[i].borrow().clone();
                rdd.remove_line(s.as_ref());
            }
        }
        for (i, off) in [(0, "+0xb8"), (3, "+0xd0"), (1, "+0xc0"), (2, "+0xc8")] {
            let old = self.strings[i].borrow_mut().take();
            drop(old.unwrap_or_else(|| panic!("{off} null: the original releases it without a test")));
        }
        self.view3d_unchecked().clear_cursor_text(PLAYER_DRIVE_CURSOR_TEXT);
        let old = self.automaton_filter.borrow_mut().take();
        drop(old);
        let old = self.network_filter.borrow_mut().take();
        drop(old);
        let old = self.terrain.borrow_mut().take();
        drop(old);
        let atm = sl_atm().expect("SL::ATM() null: the original crashes");
        atm.remove_tickable_object(Some(&self.target2_40()), 255);
        for m in [&self.vehicle_manager, &self.pedestrian_manager, &self.aircraft_manager, &self.watercraft_manager] {
            let old = m.borrow_mut().take();
            drop(old);
        }
        let old = self.automaton.borrow_mut().take();
        drop(old);
        let old = self.dispatch_vehicle_view.borrow_mut().take();
        drop(old);
        let old = self.script_system.borrow_mut().take();
        drop(old);
        crate::automata::AutomataManager::exit_player_drive_view();
        self.base.shutdown();
        drop(cs);
        true
    }

    /// Calls the view without a null test, as the original does.
    fn view3d_unchecked(&self) -> Rc<dyn View3DWinInterface> {
        self.base.view3d.borrow().clone().expect("+0x28 null: the original crashes")
    }

    /// The message target subobject as the message server and the animation tick manager see it
    /// (the `framework::message2` target: the object itself, see its impl). Init has to register
    /// with this same pointer.
    fn target2_40(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4ViewInputControlPlayerDrive alive") as TargetRef
    }

    /// Always reports that this view scrolls itself.
    pub fn is_self_scrolling_view(&self) -> bool {
        true
    }

    /// Pausing pauses the simulator only when it is not already paused, then pauses the four automata managers.
    /// Resuming resumes the simulator only when it is paused, then resumes the managers.
    /// Missing members are skipped.
    pub fn pause_everything(&self, pause: bool) {
        let sim = self.simulator.borrow().clone();
        let managers =
            [&self.vehicle_manager, &self.pedestrian_manager, &self.aircraft_manager, &self.watercraft_manager];
        if !pause {
            if let Some(sim) = sim
                && sim.is_paused()
            {
                sim.resume();
            }
            for m in managers {
                let m = m.borrow().clone();
                if let Some(m) = m {
                    m.resume();
                }
            }
            return;
        }
        if let Some(sim) = sim
            && !sim.is_paused()
        {
            sim.pause();
        }
        for m in managers {
            let m = m.borrow().clone();
            if let Some(m) = m {
                m.pause();
            }
        }
    }

    /// Removes the two UI windows from the view's window if they exist, clearing each one, then hides the mission status panel.
    pub fn hide_ui(&self) {
        let view = || self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin");
        for slot in [&self.drive_ui, &self.status_ui] {
            let w = slot.borrow().clone();
            if let Some(w) = w {
                let parent = view().as_igz_win().expect("cISC4View3DWin::AsIGZWin");
                parent.child_remove(&w);
                let old = slot.borrow_mut().take();
                drop(old);
            }
        }
        view().hide_mission_status_panel();
    }

    /// Handles a command message for a button click on one of the four drive buttons: runs that button's command with no parameters and returns true. Anything else returns false.
    /// The button value is compared as an unsigned 64-bit value.
    pub fn do_win_proc_message(
        &self,
        _win: Option<&Rc<dyn WinInterface>>,
        msg_type: u32,
        what: u32,
        button: u64,
    ) -> bool {
        if msg_type != WIN_MSG_COMMAND || what != WIN_MSG_BUTTON_CLICKED {
            return false;
        }
        // The original's compare tree: <= 0x4c1a5cc8 tests 0x4992046a then 0x2c16c9cb;
        // above it, 0xe9920494 then 0x4c1a5cc9.
        let cmd = if button <= 0x4c1a_5cc8 {
            if button == 0x4992_046a {
                0x6a93_5cb7
            } else if button == 0x2c16_c9cb {
                0xac1f_0449
            } else {
                return false;
            }
        } else if button == 0xe992_0494 {
            0x6a93_5cba
        } else if button == 0x4c1a_5cc9 {
            0xcc1f_0457
        } else {
            return false;
        };
        command_server().execute_command_id(cmd);
        true
    }

    /// Does nothing if there are no callback targets.
    /// Otherwise builds a standard message of type 0x0bb324bd with this object as its void field, the event as data2 and the value as data3.
    /// Sends it to each non-null target in list order, reading the next node before each call, then releases it.
    /// The void field holds the address of this object (`Rc::as_ptr`).
    pub fn send_callback_message(&self, event: ECallbackEvent, value: u32) {
        if self.callback_targets.borrow().is_empty() {
            return;
        }
        let msg = StandardMessage::new();
        msg.set_type(MSG_PLAYER_DRIVE_CALLBACK);
        msg.set_data(1, std::ptr::from_ref::<Self>(self) as u64);
        msg.set_data(2, u64::from(event));
        msg.set_data(3, u64::from(value));
        let msg: Rc<dyn Message2> = msg;
        let targets = self.callback_targets.borrow().clone();
        for t in targets {
            t.do_message(&msg);
        }
    }

    /// False if there is no automaton or if automata flag 0x8000000 is set. Otherwise true only when automata flag 1 is not set.
    pub fn is_drive_auto_valid(&self) -> bool {
        let Some(a) = self.automaton.borrow().clone() else { return false };
        if a.check_automata_flag(0x0800_0000) {
            return false;
        }
        !a.check_automata_flag(1)
    }

    /// Picks the network occupant under the given screen point using the network-occupant filter. A miss gives `None`.
    /// Otherwise asks the model's owner for the network-occupant interface and returns it if it answers.
    /// The model instance is released in either case.
    pub fn pick_network_occupant(&self, x: i32, y: i32) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let filter = self.network_filter.borrow().clone();
        pick_owner_as(x, y, filter.as_ref())
    }

    /// As `pick_network_occupant`, but using the automaton filter and the automaton interface ID 0xa9b40f05.
    pub fn pick_automaton(&self, x: i32, y: i32) -> Option<Rc<dyn AutomatonInterface>> {
        let filter = self.automaton_filter.borrow().clone();
        pick_owner_as(x, y, filter.as_ref())
    }

    /// Does nothing if the drive UI window already exists, or if the UI script resource is not found.
    /// Reads the drive UI instance and mission panel ID from the resource's properties, defaulting to 0.
    /// Creates the drive window from the script under the view's window, then for each knob sets its icon image and frame count from the matching lists.
    /// Sets the window's proc, sets the minimap flags to 17 and 16, and centres the window horizontally at the bottom of the view.
    /// Creates a second window the same way, hides it initially, and centres it with the same proc.
    /// If a mission panel ID is set, shows the mission status panel with it.
    /// Unlike the original game, the window-creation service is the one registered in the context,
    /// and the window interface is taken from the created window. The icon and frame lists are read
    /// up to the knob count, so shorter lists panic.
    pub fn show_ui(&self, instance: u32) {
        if self.drive_ui.borrow().is_some() {
            return;
        }
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x690f_693f, instance_id: instance };
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original does not test it)");
        let Some(res) = rm.get_resource(&key, 0xa521_60f5) else { return };
        let ex = res.role::<dyn ResExemplarInterface>().expect("GetResource(cISCResExemplar) gave another face");
        let holder = ex.as_isc_property_holder();
        let ui_instance = property_value_u32(holder.as_ref(), PROP_DRIVE_UI_INSTANCE).unwrap_or(0);
        let mission = property_value_u32(holder.as_ref(), PROP_MISSION_PANEL_ID).unwrap_or(0);
        let h = holder.expect("AsPropertyHolder null: the original crashes");
        let parent = self.view3d().as_igz_win();
        let old = self.drive_ui.borrow_mut().take();
        drop(old);
        let k1 = PersistResourceKey { type_id: 0, group_id: DRIVE_UI_SCRIPT_GROUP, instance_id: ui_instance };
        let w = create_window_from_script(&k1, parent.as_ref(), DRIVE_UI_WINDOW_ID);
        *self.drive_ui.borrow_mut() = w.clone();
        if let Some(ui) = w {
            let p9 = h.get_property(PROP_DRIVE_UI_KNOB_IDS);
            let p10 = h.get_property(PROP_DRIVE_UI_KNOB_ICONS);
            let p11 = h.get_property(PROP_DRIVE_UI_KNOB_FRAMES);
            if let (Some(p9), Some(p10), Some(p11)) = (p9, p10, p11) {
                let count = p9.get_property_value().get_count();
                for i in 0..count {
                    let id = variant_u32_at(&*p9.get_property_value(), i);
                    let icon = variant_u32_at(&*p10.get_property_value(), i);
                    let frames = variant_u32_at(&*p11.get_property_value(), i);
                    with_knob(&*ui, id, |k| {
                        let buf = ::av_lib::sl_buffer::SLBuffer::from_ids(0, DRIVE_UI_ICON_GROUP, icon, 1, false);
                        k.set_knob_image(buf.buffer.clone());
                        k.set_frame_count(frames);
                        drop(buf);
                    });
                }
            }
            self.set_win_proc_of(&ui);
            if let Some(mm) = ui.get_child_as(DRIVE_UI_MINI_MAP_ID, IID_WIN_MINI_MAP) {
                let m = framework::concrete_slot::role_of::<dyn WinMiniMapInterface, _>(&mm)
                    .expect("GetChildAs answered cISC4WinMiniMap");
                m.set_flags(17, 16);
            }
            self.center_bottom(&*ui);
            let parent = self.view3d().as_igz_win();
            let old = self.status_ui.borrow_mut().take();
            drop(old);
            let k2 =
                PersistResourceKey { type_id: 0, group_id: DRIVE_UI_SCRIPT_GROUP, instance_id: STATUS_UI_INSTANCE };
            let st = create_window_from_script(&k2, parent.as_ref(), STATUS_UI_WINDOW_ID);
            *self.status_ui.borrow_mut() = st.clone();
            if let Some(st) = st {
                st.hide_window();
                self.center_bottom(&*st);
                self.set_win_proc_of(&st);
            }
        }
        drop(h);
        drop(ex);
        if mission != 0 {
            self.view3d().show_mission_status_panel(mission);
        }
    }

    /// `ShowUI`'s centering moves the window to ((view W - W) / 2, view H - H), the view's window
    /// asked anew for each size (`as_igz_win`) as in the original; `/ 2` rounds toward zero (`shr
    /// $0x1f; add; sar`).
    fn center_bottom(&self, w: &dyn WinInterface) {
        let vw = self.view3d().as_igz_win().expect("cISC4View3DWin::AsIGZWin").get_w();
        let ww = w.get_w();
        let vh = self.view3d().as_igz_win().expect("cISC4View3DWin::AsIGZWin").get_h();
        let wh = w.get_h();
        w.win_move_to(vw.wrapping_sub(ww) / 2, vh.wrapping_sub(wh));
    }

    /// The `as_win_gen` lookup (IID 0x5386d516) of a `ShowUI` window, and setting its window proc
    /// to this object.
    fn set_win_proc_of(&self, w: &Rc<dyn WinInterface>) {
        if let Some(g) = ::av_win::controls::r#gen::as_win_gen(&**w) {
            let me: Rc<dyn ::av_win::win::WinProcInterface> =
                self.me.upgrade().expect("cSC4ViewInputControlPlayerDrive alive");
            g.set_win_proc(Some(me));
        }
    }

    /// Ignores a null target or one already in the list. Otherwise takes a reference and appends the target to the list, growing the count.
    pub fn add_callback_target(&self, target: Option<&TargetRef>) {
        let Some(t) = target else { return };
        let mut l = self.callback_targets.borrow_mut();
        if l.iter().any(|x| same_target(x, t)) {
            return;
        }
        l.push(t.clone());
    }
}

/// Exemplar property holding the drive UI instance used by `show_ui`.
pub const PROP_DRIVE_UI_INSTANCE: u32 = 0x2be8_e61b;
pub const PROP_MISSION_PANEL_ID: u32 = 0xec1b_2361;
pub const PROP_DRIVE_UI_KNOB_IDS: u32 = 0x2be8_e834;
pub const PROP_DRIVE_UI_KNOB_ICONS: u32 = 0x2be8_e6cb;
pub const PROP_DRIVE_UI_KNOB_FRAMES: u32 = 0xabe8_e6cc;
pub const DRIVE_UI_SCRIPT_GROUP: u32 = 0x96a0_06b0;
pub const DRIVE_UI_WINDOW_ID: u32 = 0x4bcb_938a;
pub const STATUS_UI_INSTANCE: u32 = 0x8c1a_5c9f;
pub const STATUS_UI_WINDOW_ID: u32 = 0xec1a_5cbf;
pub const DRIVE_UI_ICON_GROUP: u32 = 0x46a0_06b0;
pub const DRIVE_UI_MINI_MAP_ID: u32 = 0x0bc3_b559;

/// Creates a window from a UI script through the UI script service. Returns false if the service is not registered.
/// Otherwise asks the service to create the window and gets the window's `WinInterface` interface.
fn create_window_from_script(
    key: &PersistResourceKey,
    parent: Option<&Rc<dyn WinInterface>>,
    id: u32,
) -> Option<Rc<dyn WinInterface>> {
    ::av_lib::utility::create_window_from_script(key, parent, id)
        .filter(|w| w.query_interface(::av_win::ids::IID_IGZWIN))
}

/// `RefUint32()[i]` of a variant, bounded by its `GetCount` (see `ShowUI`).
fn variant_u32_at(v: &dyn VariantInterface, i: u32) -> u32 {
    assert!(
        i < v.get_count(),
        "ShowUI: RefUint32()[{i}] past the variant's {} values (the original reads beyond)",
        v.get_count()
    );
    let r = v.uint32_values();
    r[i as usize]
}

fn same_target(a: &TargetRef, b: &TargetRef) -> bool {
    Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>()
}

/// The body `PickNetworkOccupant` and `PickAutomaton` share: spRenderer->Pick with the
/// filter, the owner of the model, and the owner viewed as `T`. `None` unless the owner answers as `T`; the model is released at the end (the drop of `model`).
fn pick_owner_as<T: framework::object::InterfaceId + ?Sized>(
    x: i32,
    y: i32,
    filter: Option<&Rc<dyn OccupantFilterInterface>>,
) -> Option<Rc<T>> {
    let r = renderer();
    let mut model: Option<Rc<dyn ModelInstanceInterface>> = None;
    if !r.pick(x, y, filter, &mut model) {
        return None;
    }
    let model = model.expect("Pick answered true with a null model (the original dereferences it)");
    // The model owner is an untyped handle; it answers as `T`.
    let found = model.get_owner().and_then(|owner| framework::object::role::<T, _>(&owner));
    drop(model);
    found
}

impl Drop for ViewInputControlPlayerDrive {
    /// Releases the handles this view holds, clears the callback list (its targets are dropped here rather than released), then drops the timer and remaining members, and the base.
    fn drop(&mut self) {
        self.script_system.get_mut().take();
        self.traffic_network_map.get_mut().take();
        self.status_ui.get_mut().take();
        self.drive_ui.get_mut().take();
        self.simulator.get_mut().take();
        self.junction_view.get_mut().take();
        self.watercraft_manager.get_mut().take();
        self.aircraft_manager.get_mut().take();
        self.pedestrian_manager.get_mut().take();
        self.vehicle_manager.get_mut().take();
        self.callback_targets.get_mut().clear();
        self.hovered_automaton.get_mut().take();
        self.dispatch_vehicle_view.get_mut().take();
        self.automaton.get_mut().take();
    }
}

// ---------------------------------------------------------------------------------------------
// TrainJunctionView
// ---------------------------------------------------------------------------------------------

/// `sVF_V3F_T2F`: position and texture coordinate (20 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct VFV3FT2F {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub u: f32,
    pub v: f32,
}

/// Plain-data state of [`TrainJunctionView`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrainJunctionViewState {
    /// Set by `init` and by Shutdown.
    pub initialized: bool,
    /// Holds the render state in packed form; zero at first.
    pub packed_render_state: u64,
    /// Amount added to the arrows; written by Update.
    pub height_offset: f32,
    /// Filled with -1 (0xff bytes) at first.
    pub hovered_and_selected_cells: [i32; 4],
}

impl Default for TrainJunctionViewState {
    fn default() -> Self {
        TrainJunctionViewState {
            initialized: false,
            packed_render_state: 0,
            height_offset: 0.0,
            hovered_and_selected_cells: [-1; 4],
        }
    }
}

plain_state_accessors!(TrainJunctionView, st, {
    initialized / put_initialized: bool,
    packed_render_state / put_packed_render_state: u64,
    height_offset / put_height_offset: f32,
    hovered_and_selected_cells / put_hovered_and_selected_cells: [i32; 4],
});

/// `TrainJunctionView`: built on a `ViewObject3D`.
pub struct TrainJunctionView {
    pub base: ViewObject3D,
    /// The plain-data members (initialised flag, packed render state, arrow height, cells).
    pub(crate) st: RefCell<TrainJunctionViewState>,
    /// Six `TextureBindingRef` slots, held in order.
    pub textures: [RefCell<Option<TextureBindingRef>>; 6],
    /// Two `ModelInstanceAnimatedInterface` objects, released through their base interface.
    pub model_68: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    pub model_70: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
}

impl TrainJunctionView {
    /// Builds the view with its base object, zeroes two fields, fills one 16-byte block with 0xff and zeroes another.
    pub fn new() -> Rc<Self> {
        Rc::new(TrainJunctionView {
            base: ViewObject3D::default(),
            st: RefCell::new(TrainJunctionViewState::default()),
            textures: Default::default(),
            model_68: RefCell::new(None),
            model_70: RefCell::new(None),
        })
    }

    /// Returns true if already initialised. Otherwise packs the render state if the renderer is
    /// present, marks it initialised, computes the cell vectors from the four edge midpoints, binds
    /// textures from the texture binding factory into their slots, and loads the two animated models
    /// into their slots when they load. Returns true.
    /// Unlike the original game, the texture binding factory is the shared texture-binding service,
    /// the same one other readers use.
    pub fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        if let Some(r) = ctx().try_renderer() {
            drop(r.get_draw_context());
            let mut prs = ::av_scene3d::packed_render_state::PackedRenderStateBits::default();
            prs.pack_render_state(true, true, true, true, true, 1, true, 3, 4, 5, 4, 0.0, 1, -1);
            self.put_packed_render_state((u64::from(prs.mask) << 32) | u64::from(prs.state));
        }
        self.put_initialized(true);
        set_kf_cell_vectors(train_junction_cell_vectors());
        let f = ctx().texture_binding_factory();
        for (i, slot) in self.textures.iter().enumerate() {
            let key = PersistResourceKey {
                type_id: 0x7ab5_0e44,
                group_id: 0x1abe_787d,
                instance_id: 0x6be0_9921 + i.trunc::<u32>(),
            };
            let b = f.get_binding_by_key(&key);
            *slot.borrow_mut() = b.map(|b| (*b).clone());
        }
        for (inst, slot) in [(0x8bb7_0000u32, &self.model_68), (0x8bb8_0000, &self.model_70)] {
            let key = PersistResourceKey { type_id: 0x5ad0_e817, group_id: 0xbadb_57f1, instance_id: inst };
            if let Some(m) = crate::automata::animated_model_from_key(&key) {
                let old = slot.borrow_mut().replace(m);
                drop(old);
            }
        }
        true
    }

    /// Does nothing when not initialized. Otherwise clears the initialized flag, releases and clears six texture bindings in a fixed order, then clears and releases the two models.
    pub fn shutdown(&self) {
        if !self.initialized() {
            return;
        }
        self.put_initialized(false);
        for i in [2, 3, 0, 1, 4, 5] {
            let old = self.textures[i].borrow_mut().take();
            drop(old);
        }
        let old = self.model_68.borrow_mut().take();
        drop(old);
        let old = self.model_70.borrow_mut().take();
        drop(old);
    }

    /// Returns the texture binding for the turn the path makes in the cell at (a, b); see [`path_bitmap_slot`].
    pub fn get_path_bitmap(
        &self,
        a: u8,
        b: u8,
        _path: Option<&Rc<dyn PathInfoInterface>>,
        points: &[Vector3],
        alt: bool,
    ) -> Option<TextureBindingRef> {
        let off = path_bitmap_slot(&kf_cell_vectors(), 1.0, a, b, points, alt);
        self.textures[(off - 0x38) / 8].borrow().clone()
    }

    /// Builds the arrow quad; see [`arrow_bitmap_quad`]. The altitude comes from the terrain service and is not checked for null.
    pub fn get_arrow_bitmap_quad(
        &self,
        quad: &mut [VFV3FT2F; 4],
        pos: &Vector3,
        a: u8,
        b: u8,
        _path: Option<&Rc<dyn PathInfoInterface>>,
        _points: Option<&[Vector3]>,
        flags: u32,
    ) {
        let terrain = ctx().terrain();
        arrow_bitmap_quad(
            &kf_cell_vectors(),
            |x, z| terrain.get_altitude(x, z),
            self.height_offset(),
            quad,
            pos,
            a,
            b,
            flags,
        );
    }
}

/// Picks the texture binding for the path's turn direction, over a 16-entry cell table indexed `a * 4 + b`.
/// n = number of points; p = points[n - 3] when n > 3, else points[0]; l = the last point.
/// d = (l.x - p.x, 0, l.z - p.z), with the vertical delta zero. When sqrt(dz² + dx² + dy²) is below 0.25, the x and z deltas come from points[0] instead.
/// inv = `k_one` / length; c = (dx * inv) * cell.z - (inv * dz) * cell.x.
/// c < -0.25 selects pair A, c > 0.25 pair B, otherwise pair C. Within each pair the second binding is used when `alt` is set.
/// All arithmetic is f32. An empty point list panics.
pub fn path_bitmap_slot(cells: &[Vector3; 16], k_one: f32, a: u8, b: u8, points: &[Vector3], alt: bool) -> usize {
    let n = points.len().trunc::<u32>();
    let last = points[points.len() - 1];
    let p = points[if n > 3 { (n - 3) as usize } else { 0 }];
    let mut dx = last.x - p.x;
    // Deliberate `last.y - last.y`: keeps the float result (NaN for a non-finite coordinate) of the original.
    #[allow(clippy::eq_op)]
    let dy = last.y - last.y;
    let dz0 = last.z - p.z;
    let dy2 = dy * dy;
    let len = (dz0 * dz0 + (dx * dx + dy2)).sqrt();
    let dz = if 0.25f32 > len {
        dx = last.x - points[0].x;
        last.z - points[0].z
    } else {
        dz0
    };
    let inv = k_one / (dz * dz + (dx * dx + dy2)).sqrt();
    let nx = dx * inv;
    let nz = inv * dz;
    let cell = cells[a as usize * 4 + b as usize];
    let c = nx * cell.z - nz * cell.x;
    let (first, second) = if -0.25f32 > c {
        (0x48, 0x50)
    } else if c > 0.25f32 {
        (0x38, 0x40)
    } else {
        (0x58, 0x60)
    };
    if alt { second } else { first }
}

/// Builds the four corners of the arrow quad for cell `cells[a * 4 + b]`: dz12 = cell.z * 12, dx12 = cell.x * 12, w = cell.z * -12.
/// Height is the larger of pos.y and the altitude at (pos.x + dx12, pos.z + dz12), plus `height`, and plus 3.0 when `flags & 0x0f000000 == 0x07000000`.
/// Corners start at (w * 0.5 + pos.x, 0.5 * dx12 + pos.z) and step by (dx12, dz12), (-w, -dx12), (-dx12, -dz12).
/// UVs are (0,0), (0,1), (1,1), (1,0); the last vertex stores only its u and v.
#[allow(clippy::too_many_arguments)]
pub fn arrow_bitmap_quad(
    cells: &[Vector3; 16],
    alt: impl FnOnce(f32, f32) -> f32,
    height: f32,
    quad: &mut [VFV3FT2F; 4],
    pos: &Vector3,
    a: u8,
    b: u8,
    flags: u32,
) {
    let cell = cells[a as usize * 4 + b as usize];
    let cz = cell.z;
    let y = pos.y;
    let dz12 = cz * 12.0f32;
    let dx12 = 12.0f32 * cell.x;
    let ground = alt(pos.x + dx12, pos.z + dz12);
    let mut h = if y > ground { y } else { ground };
    h += height;
    if flags & 0x0f00_0000 == 0x0700_0000 {
        h += 3.0f32;
    }
    let w = cz * -12.0f32;
    let mut x = w * 0.5f32;
    let mut z = 0.5f32 * dx12;
    x += pos.x;
    z += pos.z;
    quad[0] = VFV3FT2F { x, y: h, z, u: 0.0, v: 0.0 };
    x += dx12;
    z += dz12;
    quad[1] = VFV3FT2F { x, y: h, z, u: 0.0, v: 1.0 };
    x -= w;
    z -= dx12;
    quad[2] = VFV3FT2F { x, y: h, z, u: 1.0, v: 1.0 };
    x -= dx12;
    z -= dz12;
    quad[3] = VFV3FT2F { x, y: h, z, u: 1.0, v: 0.0 };
}

impl Object for TrainJunctionView {
    // Answers only the Object interface, delegated to the base unknown object.
    framework::interfaces! { TrainJunctionView {
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release(),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

/// The junction view as the renderer's view object (spRenderer Add/RemoveViewObject).
impl ViewObject3DInterface for TrainJunctionView {
    /// Per-frame update over the draw context the renderer passes, through [`JunctionDrawContextImpl`].
    fn update(&self, draw_context: &DrawContext) -> bool {
        let mut dc = JunctionDrawContextImpl { dc: draw_context };
        TrainJunctionView::update(self, &mut dc)
    }
    fn pick(
        &self,
        ray_start: &Vector3,
        ray_end: &Vector3,
        draw_context: Option<&DrawContext>,
        out_hit_point: Option<&mut [f32; 3]>,
    ) -> bool {
        self.base.pick(ray_start, ray_end, draw_context, out_hit_point)
    }
}

impl Drop for TrainJunctionView {
    /// Releases the second and then the first model, then the base unknown. Textures are released only by shutdown; the Rc drop here frees any that remain.
    fn drop(&mut self) {
        self.model_70.get_mut().take();
        self.model_68.get_mut().take();
    }
}

// ---------------------------------------------------------------------------------------------
// R9-O0-18: StopTracking, HandleKeyEffects, HandleDriveCommandKeyDown/Up and the input handlers.
// ---------------------------------------------------------------------------------------------

/// WinBtnInterface IID of the drive UI's toggle buttons (`GetChildAs`, `movl $0x8810, %edx`).
pub const IID_DRIVE_UI_BTN: u32 = 0x8810;
/// Drive UI buttons HandleDriveCommandKeyDown/Up check and uncheck for the commands 2 and 3.
pub const DRIVE_UI_BTN_CMD2: u32 = 0x8bcc_5cfc;
pub const DRIVE_UI_BTN_CMD3: u32 = 0x6bcb_9df5;
/// Sound bank loaded for the player-drive automaton, unloaded when tracking stops.
pub const PLAYER_DRIVE_SOUND_BANK: u32 = 0xcbbb_a52f;
/// Cursor-text key cleared on mouse move, when input ends and at shutdown.
pub const PLAYER_DRIVE_CURSOR_TEXT: u32 = 0xab73_510c;
/// The automaton state `FindState` looks up (tAutomataStatePlayerDrive).
const STATE_PLAYER_DRIVE: u32 = 16;

/// The AEMS service is not checked for null.
fn aems() -> Rc<dyn AEMSEvents> {
    ::av_lib::sl_accessor::aems().expect("SL::AEMS() null: the original crashes")
}

/// Untracks an occupant (id and flag given) on the dispatch vehicle view, the `DispatchVehicleViewInterface` interface. The return value is not read.
fn dispatch_vehicle_view_untrack_occupant(view: &dyn DispatchVehicleViewInterface, id: u32, is_tracked: bool) {
    view.untrack_occupant(id, is_tracked);
}

/// The tAutomataStatePlayerDrive of FindState(16), when the state is one.
fn with_player_drive_state<R>(
    a: &dyn AutomatonInterface,
    f: impl FnOnce(&mut crate::automata::AutomataStatePlayerDrive) -> R,
) -> Option<R> {
    let st = a.find_state(STATE_PLAYER_DRIVE)?;
    let mut st = st.borrow_mut();
    st.as_state_mut::<crate::automata::AutomataStatePlayerDrive>().map(f)
}

impl ViewInputControlPlayerDrive {
    /// Ends player-drive input: sends callback message 1 with argument 0.
    /// A disabled automaton is removed without the flag, then tracking stops.
    /// If the hovered automaton is set, it is cleared and released, and cursor text is cleared on the view (the view is not checked for null).
    /// If the city has a disaster layer, disasters are re-enabled; the city is not checked for null.
    /// Then the base input's `end_input` runs.
    pub fn end_input(&self) {
        self.send_callback_message(1, 0);
        let a = self.automaton.borrow().clone();
        if let Some(a) = a
            && a.get_disabled()
        {
            a.remove(false);
        }
        self.stop_tracking();
        let f88 = self.hovered_automaton.borrow_mut().take();
        if let Some(f88) = f88 {
            drop(f88);
            self.view3d_unchecked().clear_cursor_text(PLAYER_DRIVE_CURSOR_TEXT);
        }
        let city = ctx().city();
        if let Some(layer) = city.get_disaster_layer() {
            layer.enable_disasters(true);
        }
        self.base.end_input();
    }

    /// The message-target sub-object that automaton callbacks go to is the object itself, so adding and removing callbacks use the same pointer.
    fn message_target_40(&self) -> Rc<dyn MessageTarget2Interface> {
        self.me.upgrade().expect("cSC4ViewInputControlPlayerDrive alive") as Rc<dyn MessageTarget2Interface>
    }

    /// The driven automaton, or `None` when it was removed (for example its network was demolished under it).
    fn automaton_rc(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.automaton.borrow().clone()
    }

    /// `spCity->GetCitySituationManager()->CountdownIsInProgress()` (slots 49 and 32, neither tested
    /// for null in the original).
    fn countdown_in_progress() -> bool {
        let city = ctx().city();
        city.get_city_situation_manager()
            .expect("GetCitySituationManager null: the original crashes")
            .countdown_is_in_progress()
    }

    /// The drive UI's child `id`, looked up as a button (IID 0x8810), gets SetChecked(on);
    /// the reference is released.
    fn check_drive_ui_button(&self, id: u32, on: bool) {
        let ui = self.drive_ui.borrow().clone();
        if let Some(ui) = ui
            && let Some(c) = ui.get_child_as(id, IID_DRIVE_UI_BTN)
            && let Some(b) = ::av_win::controls::btn::as_btn(&*c)
        {
            ::av_win::controls::btn::WinBtnInterface::set_checked(b, on);
        }
    }

    /// Does nothing without an automaton. Otherwise removes the callback and, if there is a dispatch view, untracks the occupant with the flag false.
    /// Clears the vehicle manager's camera follow, sets the view's zoom limits to 0..5, ends sound 1 (type 0), and unloads the player-drive sound bank for the automaton.
    /// For behavior 16: if the automaton has the flag 0x8000000, the state is popped; otherwise an occupant in group 0x4003 is popped; any other occupant is removed with the flag false.
    /// The automaton is then released and cleared. The return value is unused.
    pub fn stop_tracking(&self) {
        let Some(a) = self.automaton.borrow().clone() else { return };
        a.remove_callback(Some(&self.message_target_40()));
        let view = self.dispatch_vehicle_view.borrow().clone();
        if let Some(view) = view {
            dispatch_vehicle_view_untrack_occupant(&*view, self.tracked_occupant_id(), false);
        }
        let vm = self.vehicle_manager.borrow().clone().expect("+0xe8 null: the original crashes");
        vm.set_camera_follow(None);
        let v3d = self.base.view3d.borrow().clone().expect("+0x28 null: the original crashes");
        v3d.set_zoom_limits(0, 5);
        aems().end_sound(AEMSEvents_AEMSEventType(0));
        let ev = aems();
        let holder = a.as_occupant().expect("AsOccupant null: the original crashes").as_property_holder();
        ev.unload_sound_bank(holder.as_ref(), PLAYER_DRIVE_SOUND_BANK);
        if a.get_behavior() == 16 {
            if a.check_automata_flag(0x0800_0000) {
                a.pop_state();
            } else {
                let occ = a.as_occupant().expect("AsOccupant null: the original crashes");
                if occ.is_occupant_group(0x4003) {
                    a.pop_state();
                } else {
                    a.remove(false);
                }
            }
        }
        self.automaton.borrow_mut().take();
    }

    /// Returns false unless drive auto is valid, the player-drive state exists, and the automaton's group template has a key effect for the command.
    /// With the key effect's flags: bit 2 clears the state byte for the command (keeping the down flag); otherwise the byte becomes (bit 1 ? 0 : byte) XOR down, and the down flag is dropped.
    /// When the down flag is left set or the byte changed: bit 0x10 drives the named effects with the transition: down -> recreate, byte set -> start, otherwise stop.
    /// Bit 0x20 drives the controller named by the key effect through the city's controller manager: it is looked up, added from its template when the byte is set (or down) and missing, then activated when the byte is set and deactivated when neither is.
    /// Returns bit 8 of the key effect's flags.
    pub fn handle_key_effects(&self, cmd: Automaton_ePlayerDriveCommand, down: bool) -> bool {
        if !self.is_drive_auto_valid() {
            return false;
        }
        let Some(a) = self.automaton_rc() else { return false };
        let has_state = a.find_state(STATE_PLAYER_DRIVE).is_some();
        let group = crate::automata::automaton_class(&a).get_automata_group_template();
        let mut e = tKeyEffect::default();
        let (true, Some(g)) = (has_state, group) else { return false };
        if !g.get_key_effect(cmd.0, &mut e) {
            return false;
        }
        let i = cmd.0 as usize;
        let mut a3 = u8::from(down);
        let flags = e.last_tick;
        let (old_byte, new_byte) = with_player_drive_state(&*a, |st| {
            let old_byte = st.command_flags[i];
            let stored = if flags & 2 == 0 {
                let base_byte = if flags & 1 == 0 { old_byte } else { 0 };
                let r = base_byte ^ a3;
                a3 = 0;
                r
            } else {
                0
            };
            st.command_flags[i] = stored;
            (old_byte, stored)
        })
        .expect("FindState(16) is a tAutomataStatePlayerDrive");
        if a3 != 0 || new_byte != old_byte {
            if flags & 0x10 != 0 {
                let tt = VisualEffectTransitionType((flags >> 2) & 1);
                let name = EngineString::from_str(&e.s0);
                if a3 == 0 {
                    if new_byte == 0 {
                        a.stop_named_effects(&name, tt);
                    } else {
                        a.start_named_effects(&name, tt, true);
                    }
                } else {
                    a.recreate_named_effects(&name, tt, true);
                }
            }
            if e.last_tick & 0x20 != 0 {
                let city = ctx().city();
                if let Some(acm) = city.get_automata_controller_manager() {
                    let name = EngineString::from_str(&e.s50);
                    let mut c = acm.get_controller_by_name(a.as_occupant().as_ref(), &name);
                    if (u8::from(new_byte != 0) | a3) == 1 && c.is_none() {
                        c = acm.add_controller_from_template_name(a.as_occupant().as_ref(), &name, None);
                    }
                    if let Some(c) = c {
                        if new_byte != 0 {
                            c.activate(true);
                        } else if a3 == 0 {
                            c.activate(false);
                        }
                    }
                }
            }
        }
        (e.last_tick & 8) != 0
    }

    /// Handles a drive command press. Commands 0 to 12, except 8, answer true; 8 and anything above 12 answer false.
    /// Commands 2 and 3 first check their drive UI button. Commands 4 and 10 toggle their stored flag bytes.
    /// If drive auto is valid, the player-drive command handler runs with `on` (true, or the toggled byte for 4 and 10), and the AEMS service starts a sound: command 0 -> sound 1, 1 -> 2, 2 and 3 -> 3, 7 -> 4, 5 -> 6.
    /// Command 9 then toggles a flag on the player-drive state.
    pub fn handle_drive_command_key_down(&self, cmd: Automaton_ePlayerDriveCommand) -> bool {
        let sound = match cmd.0 {
            0 => Some(1),
            1 => Some(2),
            2 | 3 => Some(3),
            5 => Some(6),
            7 => Some(4),
            4 | 6 | 9..=12 => None,
            _ => return false,
        };
        let mut on = true;
        match cmd.0 {
            2 => self.check_drive_ui_button(DRIVE_UI_BTN_CMD2, true),
            3 => self.check_drive_ui_button(DRIVE_UI_BTN_CMD3, true),
            4 => {
                self.put_toggle_6c(self.toggle_6c() ^ 1);
                on = self.toggle_6c() != 0;
            }
            10 => {
                self.put_toggle_6d(self.toggle_6d() ^ 1);
                on = self.toggle_6d() != 0;
            }
            _ => {}
        }
        if !self.is_drive_auto_valid() {
            return true;
        }
        let Some(a) = self.automaton_rc() else { return true };
        a.handle_player_drive_command(cmd, on);
        if let Some(t) = sound {
            aems().start_sound(AEMSEvents_AEMSEventType(t));
        }
        if cmd.0 == 9 {
            with_player_drive_state(&*a, |st| st.toggle_255 ^= 1);
        }
        true
    }

    /// Handles a drive command release. The same commands answer true (4 and 10 do nothing extra).
    /// Commands 2 and 3 uncheck their drive UI button. If drive auto is valid, the command is handled with false and the matching AEMS end sound plays.
    pub fn handle_drive_command_key_up(&self, cmd: Automaton_ePlayerDriveCommand) -> bool {
        let sound = match cmd.0 {
            0 => Some(1),
            1 => Some(2),
            2 | 3 => Some(3),
            5 => Some(6),
            7 => Some(4),
            6 | 9 | 11 | 12 => None,
            4 | 10 => return true,
            _ => return false,
        };
        match cmd.0 {
            2 => self.check_drive_ui_button(DRIVE_UI_BTN_CMD2, false),
            3 => self.check_drive_ui_button(DRIVE_UI_BTN_CMD3, false),
            _ => {}
        }
        if !self.is_drive_auto_valid() {
            return true;
        }
        if let Some(a) = self.automaton_rc() {
            a.handle_player_drive_command(cmd, false);
        }
        if let Some(t) = sound {
            aems().end_sound(AEMSEvents_AEMSEventType(t));
        }
        true
    }

    /// If any modifier bit in 0x60000000 is set, returns true. Escape ends input and returns true. A countdown in progress returns true.
    /// Without a script system, returns false. A key with no drive command returns false.
    /// Otherwise the key effects are handled with down = true, and the drive command key-down handler runs when those return false; returns true.
    pub fn on_key_down(&self, key: u32, modifiers: u32) -> bool {
        if modifiers & 0x6000_0000 != 0 {
            return true;
        }
        if key == 27 {
            self.end_input();
            return true;
        }
        if Self::countdown_in_progress() {
            return true;
        }
        let Some(ss) = self.script_system.borrow().clone() else { return false };
        let cmd = ss.get_drive_command(key);
        if cmd.0 == 13 {
            return false;
        }
        if self.handle_key_effects(cmd, true) {
            return true;
        }
        self.handle_drive_command_key_down(cmd);
        true
    }

    /// Key release: returns true when the modifier 0x20000000 is set or a countdown is in progress.
    /// Otherwise as on key press, with key effects released (down = false) and the drive command key-up handler.
    pub fn on_key_up(&self, key: u32, modifiers: u32) -> bool {
        let countdown = Self::countdown_in_progress();
        if modifiers & 0x2000_0000 != 0 || countdown {
            return true;
        }
        let Some(ss) = self.script_system.borrow().clone() else { return false };
        let cmd = ss.get_drive_command(key);
        if cmd.0 == 13 {
            return false;
        }
        if self.handle_key_effects(cmd, false) {
            return true;
        }
        self.handle_drive_command_key_up(cmd);
        true
    }

    /// Left mouse release resets the junction view's stored cell coordinates to -1. When drive auto is valid and no countdown is running, drive command 7 is handled as released. Returns true.
    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if let Some(jv) = self.junction_view.borrow().as_ref() {
            let mut c = jv.hovered_and_selected_cells();
            if c[2] != -1 || c[3] != -1 {
                c[2] = -1;
                c[3] = -1;
                jv.put_hovered_and_selected_cells(c);
            }
        }
        if !self.is_drive_auto_valid() || Self::countdown_in_progress() {
            return true;
        }
        self.handle_drive_command_key_up(Automaton_ePlayerDriveCommand(7));
        true
    }

    /// Right mouse press: when drive auto is valid and no countdown is running, handles drive command 8 as pressed. Returns true.
    pub fn on_mouse_down_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if !self.is_drive_auto_valid() || Self::countdown_in_progress() {
            return true;
        }
        if let Some(a) = self.automaton_rc() {
            a.handle_player_drive_command(Automaton_ePlayerDriveCommand(8), true);
        }
        true
    }

    /// Right mouse release: as the press, with command 8 handled as released.
    pub fn on_mouse_up_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if !self.is_drive_auto_valid() || Self::countdown_in_progress() {
            return true;
        }
        if let Some(a) = self.automaton_rc() {
            a.handle_player_drive_command(Automaton_ePlayerDriveCommand(8), false);
        }
        true
    }

    /// Mouse move picks the terrain under the cursor. A miss sets the junction view's stored cell to -1 (the view is not checked for null); a hit stores the city cell for the picked position.
    /// While driving, the player-drive state stores the x and y coordinates; returns true.
    /// Otherwise picks an automaton under the cursor: a miss releases the held automaton and clears the cursor text; a hit replaces the held automaton (taking a reference and releasing the old one) and releases the pick's reference. Returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let v3d = self.base.view3d.borrow().clone().expect("+0x28 null: the original crashes");
        let mut pos = [0f32; 3];
        let hit = v3d.pick_terrain(x, y, &mut pos, false);
        let jv = self.junction_view.borrow().clone().expect("+0x108 null: the original crashes");
        let mut c = jv.hovered_and_selected_cells();
        let (cx, cz) = if hit {
            let city = ctx().city();
            let (mut cx, mut cz) = (0i32, 0i32);
            city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
            (cx, cz)
        } else {
            (-1, -1)
        };
        if c[0] != cx || c[1] != cz {
            c[0] = cx;
            c[1] = cz;
            jv.put_hovered_and_selected_cells(c);
        }
        if self.is_drive_auto_valid()
            && let Some(a) = self.automaton_rc()
        {
            with_player_drive_state(&*a, |st| {
                st.mouse_x = x;
                st.mouse_y = y;
            });
            return true;
        }
        let Some(picked) = self.pick_automaton(x, y) else {
            self.hovered_automaton.borrow_mut().take();
            v3d.clear_cursor_text(PLAYER_DRIVE_CURSOR_TEXT);
            return true;
        };
        let same = self
            .hovered_automaton
            .borrow()
            .as_ref()
            .is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&picked)));
        if !same {
            framework::concrete_slot::publish_role(&picked);
            let old = self.hovered_automaton.replace(Some(picked as Rc<dyn Object>));
            drop(old);
        }
        true
    }
}

// Update, enter driving mode, left mouse down, enter choosing mode, message handling and train junction drawing.
// Seams (the classes live in crates av_automata does not depend on):
// - The knob window interface is av_iface's WinKnobInterface, reached from the child window by `role::<dyn DriveKnob>()`.
// - The traffic network map tile info is av_iface's TrafficNetworkMap_TileInfo, read as [`crate::traffic_automata::TrafficTileInfo`].
// - The draw context: [`JunctionDrawContext`], its non-virtual members, over the context in [`JunctionDrawContextImpl`].
// - The player-drive state members Update reads: [`player_drive_gauges`], over automata.rs' arrays.

/// Interface IDs for the window knob and text, and the drive UI's knobs, texts and buttons that Update fills in (found as direct or recursive children).
pub const IID_IGZ_WIN_KNOB: u32 = 0x0bcb_f1df;
pub const IID_IGZ_WIN_TEXT: u32 = 0x212c_dc1f;
pub const KNOB_SPEED: u32 = 0xebcb_9403;
pub const KNOB_THROTTLE: u32 = 0x2bcb_940b;
pub const KNOB_ALTITUDE: u32 = 0x2bcb_ce68;
pub const TEXT_ALTITUDE: u32 = 0xec0e_a996;
pub const KNOB_ROLL: u32 = 0x6bcb_ce73;
pub const KNOB_F274: u32 = 0x2bf9_8d69;
pub const KNOB_F280: u32 = 0xebf9_8d37;
pub const KNOB_F268: u32 = 0x6c0a_e7b1;
pub const KNOB_F28C: u32 = 0x2c0c_1c8c;
pub const BTN_F6C: u32 = 0x0c16_c9b9;
pub const TEXT_FUNDS: u32 = 0xac0e_a9db;
pub const TEXT_COUNT: u32 = 0x8c39_23ae;
pub const BTN_F22B: u32 = 0x6c3a_0a6f;
/// Drive UI buttons enabled from CanZoomIn/CanZoomOut (`EnterDrivingMode`, `DoMessage` 0xa6b79602).
pub const BTN_ZOOM_IN: u32 = 0x4992_046a;
pub const BTN_ZOOM_OUT: u32 = 0xe992_0494;
/// Value meaning no drive command is active; compared with the state's command float.
pub const K_DRIVE_COMMAND_INACTIVE: f32 = -1.0;

/// WinKnobInterface slots Update and `ShowUI` call (`av_api::gz::WinKnobInterface`).
pub use av_iface::gz::WinKnobInterface as DriveKnob;
use framework::cast::*;

/// Looks up the child window with the given id as a knob on the drive UI; `f` runs with the knob
/// when found.
fn with_knob(ui: &dyn WinInterface, id: u32, f: impl FnOnce(&dyn DriveKnob)) {
    let Some(c) = ui.get_child_as(id, IID_IGZ_WIN_KNOB) else { return };
    let knob = framework::concrete_slot::role_of::<dyn DriveKnob, _>(&c).expect("GetChildAs answered cIGZWinKnob");
    f(&*knob);
}

/// The three-knob pattern of Update: SetMinValue(min), SetMaxValue(max), SetValue(value).
fn knob3(ui: &dyn WinInterface, id: u32, min: f32, max: f32, value: f32) {
    with_knob(ui, id, |k| {
        k.set_min_value(min);
        k.set_max_value(max);
        k.set_value(value);
    });
}

/// The tAutomataStatePlayerDrive members Update reads (offset in the name).
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerDriveGauges {
    pub drive_command: f32,
    pub cursor_id: u32,
    pub throttle: f32,
    pub throttle_min: f32,
    pub throttle_max: f32,
    pub count_170: i32,
    pub count_1a4: i32,
    pub flag_22b: u8,
    pub roll: f32,
    pub knob_268_min: f32,
    pub knob_268_max: f32,
    pub knob_268_value: f32,
    pub knob_274_min: f32,
    pub knob_274_max: f32,
    pub knob_274_value: f32,
    pub knob_280_min: f32,
    pub knob_280_max: f32,
    pub knob_280_value: f32,
    pub knob_28c_min: f32,
    pub knob_28c_max: f32,
    pub knob_28c_value: f32,
}

/// Returns None without the player-drive state (state 16). Update reads these fields: `terrain[8]`, `f120[8]`, `f3c`, `f40`, `f44`, `cmds.f154[7]`, `cmds.f188[7]`, `cmds.f224[7]` and `roll[0..13]` in `crate::automata::AutomataStatePlayerDrive`.
/// State 16 is always created as a player-drive state; if another class sits there, the read would run past its block, so this panics.
fn player_drive_gauges(a: &dyn AutomatonInterface) -> Option<PlayerDriveGauges> {
    let st = a.find_state(STATE_PLAYER_DRIVE)?;
    let st = st.borrow();
    let p = st
        .as_state::<crate::automata::AutomataStatePlayerDrive>()
        .expect("FindState(16): tAutomataStatePlayerDrive (Update reads up to +0x294)");
    Some(player_drive_gauges_of(p))
}

/// The [`PlayerDriveGauges`] of a tAutomataStatePlayerDrive (see [`player_drive_gauges`]).
pub fn player_drive_gauges_of(p: &crate::automata::AutomataStatePlayerDrive) -> PlayerDriveGauges {
    let f = &p.gauges;
    PlayerDriveGauges {
        drive_command: p.command_press_times[8],
        cursor_id: p.ints_120[8].cast_unsigned(),
        throttle: p.speed,
        throttle_min: p.value_40,
        throttle_max: p.value_44,
        count_170: p.cmds.repeat_limit[7],
        count_1a4: p.cmds.repeat_count[7],
        flag_22b: p.cmds.active[7],
        roll: f[0],
        knob_268_min: f[1],
        knob_268_max: f[2],
        knob_268_value: f[3],
        knob_274_min: f[4],
        knob_274_max: f[5],
        knob_274_value: f[6],
        knob_280_min: f[7],
        knob_280_max: f[8],
        knob_280_value: f[9],
        knob_28c_min: f[10],
        knob_28c_max: f[11],
        knob_28c_value: f[12],
    }
}

/// Formats a money value through the language utility, using § as the currency mark. The utility is not checked for null.
fn make_money_string(value: i64) -> String {
    let lu = ::av_win::controls::value_support::language_utility()
        .expect("RZ::LM()->GetLanguageUtility(0) null: the original crashes");
    let mut out = String::new();
    lu.make_money_string(value, &mut out, Some("\u{a7}"));
    out
}

/// Reads property `id` from the holder as a u32 (`EnterDrivingMode` tests its low byte). A null holder is not guarded against.
fn property_value_u32(holder: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<u32> {
    let h = holder.expect("AsPropertyHolder null: the original crashes");
    let p = h.get_property(id)?;
    let mut v = 0u32;
    if p.get_property_value_mut().get_val_uint32(&mut v) & 0xff != 0 { Some(v) } else { None }
}

/// Returns 4 when the preferences flag byte is 0, otherwise 5. The preferences handle always exists (the getter returns an Rc), so the null fallback cannot occur.
fn zoom_limit_from_preferences() -> i32 {
    let app = ctx().sc4();
    let prefs = app.get_preferences();
    let b = prefs.u8_at(0xf10);
    if b < 1 { 4 } else { 5 }
}

/// Starts tracking an occupant on the dispatch vehicle view with the given tracker, flag 0 and no name, keeping the returned handle on the view.
fn dispatch_vehicle_view_track_occupant(
    view: &dyn DispatchVehicleViewInterface,
    occ: Option<&Rc<dyn OccupantInterface>>,
    tracker: u32,
) -> u32 {
    view.track_occupant(occ, DispatchVehicleView_TrackerType(tracker), 0, None)
}

/// Finds the first track for key `id` (low byte) in the dispatch view's track map and sets its 0x400 flag. The view is the dispatch-vehicle interface; the map walk is its `mark_first_track_of_key`.
fn dispatch_vehicle_view_mark_track(view: &dyn DispatchVehicleViewInterface, id: u8) {
    view.mark_first_track_of_key(id);
}

/// The non-virtual `DrawContext` members `DrawTrainJunction` calls.
pub trait JunctionDrawContext {
    fn reset_model_view_transform(&mut self);
    fn reset_transparency(&mut self);
    fn set_render_state(&mut self, state: u64);
    fn set_transparency(&mut self, alpha: f32);
    fn set_texture(&mut self, id: u32, stage: u32);
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[VFV3FT2F; 4]);
    /// The draw context the model instance's draw call receives.
    fn as_draw_context(&self) -> &DrawContext;
}

/// The draw context the view object's update receives, as the [`JunctionDrawContext`] that train junction drawing uses. `as_draw_context` returns the same context for model instance drawing.
pub struct JunctionDrawContextImpl<'a> {
    pub dc: &'a DrawContext,
}

impl JunctionDrawContextImpl<'_> {
    fn dc(&self) -> &::av_scene3d::draw_context::DrawContext {
        self.dc
    }
}

impl JunctionDrawContext for JunctionDrawContextImpl<'_> {
    fn reset_model_view_transform(&mut self) {
        self.dc().reset_model_view_transform();
    }
    fn reset_transparency(&mut self) {
        self.dc().reset_transparency();
    }
    /// The packed state as [`TrainJunctionView::init`] stores it: mask in the high 32 bits.
    fn set_render_state(&mut self, state: u64) {
        let rs = ::av_scene3d::packed_render_state::PackedRenderStateBits {
            state: state.trunc::<u32>(),
            mask: (state >> 32) as u32,
        };
        self.dc().set_render_state(&rs);
    }
    fn set_transparency(&mut self, alpha: f32) {
        self.dc().set_transparency(alpha);
    }
    fn set_texture(&mut self, id: u32, stage: u32) {
        self.dc().set_texture(id.cast_signed(), stage.cast_signed());
    }
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[VFV3FT2F; 4]) {
        assert!(count <= 4, "DrawPrims: {count} vertices of a 4-vertex quad");
        // SAFETY: `verts` is #[repr(C)] sVF_V3F_T2F x 4, alive for the call (InterleavedArrays +
        // DrawArrays run inside it).
        unsafe { self.dc().draw_prims_buffer(prim, format, count, verts.as_ptr().cast::<u8>()) }
    }
    fn as_draw_context(&self) -> &DrawContext {
        self.dc
    }
}

impl ViewInputControlPlayerDrive {
    fn view3d(&self) -> Rc<dyn View3DWinInterface> {
        self.base.view3d.borrow().clone().expect("+0x28 null: the original crashes")
    }

    /// Update calls this cursor-by-id hook after storing the id. The base control only has a setter that takes a cursor object, and this class does not override the id form, so the base control's version applies.
    fn set_cursor_by_id(&self, id: u32) {
        <ViewInputControl as ViewInputControlInterface>::set_cursor_by_id(&self.base, id);
    }

    /// Releases `hovered_automaton` (when set) and clears the cursor text.
    fn release_hover(&self) {
        let old = self.hovered_automaton.borrow_mut().take();
        if let Some(old) = old {
            drop(old);
            self.view3d().clear_cursor_text(PLAYER_DRIVE_CURSOR_TEXT);
        }
    }

    /// `SetWindowEnabled` of the zoom buttons from `CanZoomIn` / `CanZoomOut`.
    fn enable_zoom_buttons(&self) {
        let ui = self.drive_ui.borrow().clone();
        if let Some(ui) = ui {
            let v = self.view3d();
            ::av_win::controls::utils::set_window_enabled(&*ui, BTN_ZOOM_IN, v.can_zoom_in());
            ::av_win::controls::utils::set_window_enabled(&*ui, BTN_ZOOM_OUT, v.can_zoom_out());
        }
    }

    /// While driving (when drive auto is valid), reads the automaton's position and destination and sets the cursor from the player-drive state. A fixed cursor id is used when the drive command is inactive.
    /// Also refreshes the drive UI's knobs, texts and buttons, the mission status panel, and the velocity (absolute speed divided by the max speed) and throttle parameters.
    /// If the timer is running, 9000 ms or more ends the input. Returns nothing; callers ignore any return value.
    /// The elapsed time is read as a float in timer units (always 4 for this class).
    pub fn update(&self) {
        if self.is_drive_auto_valid()
            && let Some(a) = self.automaton_rc()
        {
            let mut p232 = [0f32; 3];
            a.get_position(&mut p232);
            let mut p200 = [0f32; 3];
            a.get_destination(&mut p200);
            let g = player_drive_gauges(&*a);
            if let Some(g) = &g {
                let cursor = if g.drive_command != K_DRIVE_COMMAND_INACTIVE && g.cursor_id != 0 {
                    g.cursor_id
                } else {
                    PLAYER_DRIVE_CURSOR_ID
                };
                self.base.cursor_id.set(cursor);
                self.set_cursor_by_id(cursor);
            }
            let ui = self.drive_ui.borrow().clone();
            if let Some(ui) = ui {
                if let Some(g) = &g {
                    self.update_gauges(&*ui, &*a, g);
                }
                self.view3d().update_mission_status_panel();
            }
            if let Some(g) = &g {
                let f68 = self.max_speed();
                let vel = if f68 > 0.0f32 { a.get_current_speed().abs() / self.max_speed() } else { 0.0 };
                aems().set_param_velocity(Percentage(vel));
                let f44 = g.throttle_max;
                let thr = if f44 > 0.0f32 {
                    let (mut n, mut d) = (g.throttle.abs(), f44);
                    if !(g.throttle_min >= f44) {
                        n -= g.throttle_min;
                        d -= g.throttle_min;
                    }
                    n / d
                } else {
                    0.0
                };
                aems().set_param_throttle(Percentage(thr));
            }
        }
        if !self.timer.is_timer_running() {
            return;
        }
        let elapsed = self.timer.get_elapsed_time().to_f32_lossy();
        if elapsed >= 9000.0f32 {
            self.end_input();
        }
    }

    /// The drive UI part of Update (run when a value is nonzero and a player-drive state is
    /// present).
    fn update_gauges(&self, ui: &dyn WinInterface, a: &dyn AutomatonInterface, g: &PlayerDriveGauges) {
        with_knob(ui, KNOB_SPEED, |k| {
            let speed = a.get_current_speed();
            k.set_min_value(0.0);
            k.set_max_value(self.max_speed());
            k.set_value(speed);
        });
        with_knob(ui, KNOB_THROTTLE, |k| {
            k.set_min_value(g.throttle_min);
            k.set_max_value(g.throttle_max);
            // Branchless minimum: picks the smaller of the throttle and its maximum.
            let lo = if g.throttle_max < g.throttle { g.throttle_max } else { g.throttle };
            k.set_value(if g.throttle < g.throttle_min { g.throttle_min } else { lo });
        });
        with_knob(ui, KNOB_ALTITUDE, |k| {
            let mut p = [0f32; 3];
            a.get_position(&mut p);
            let t = ctx().terrain();
            let inb = t.location_is_in_bounds(p[0], p[2]);
            if inb {
                t.get_altitude(p[0], p[2]);
            } else {
                t.get_sea_level();
            }
            let occ = a.as_occupant().expect("AsOccupant null: the original crashes");
            let ground = if !occ.is_occupant_group(0x4004) {
                let city = ctx().city();
                let (mut cx, mut cz) = (0i32, 0i32);
                city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
                if inb {
                    ctx().terrain_map().get_max_surface_level(cx.cast_unsigned(), cz.cast_unsigned())
                } else {
                    t.get_sea_level()
                }
            } else if !inb {
                t.get_sea_level()
            } else {
                t.get_altitude(p[0], p[2])
            };
            let h = p[1] - ground;
            if let Some(txt) = ui.get_child_as(TEXT_ALTITUDE, IID_IGZ_WIN_TEXT) {
                txt.set_caption(&format!("{:.0}", f64::from(h)));
            }
            k.set_min_value(0.0);
            k.set_max_value(100.0);
            let mut v = h;
            if v > 100.0f32 {
                loop {
                    v += -100.0f32;
                    if !(v > 100.0f32) {
                        break;
                    }
                }
            }
            k.set_value(v);
        });
        knob3(ui, KNOB_ROLL, f32::from_bits(0xbf06_0a92), f32::from_bits(0x3f06_0a92), g.roll);
        knob3(ui, KNOB_F274, g.knob_274_min, g.knob_274_max, g.knob_274_value);
        knob3(ui, KNOB_F280, g.knob_280_min, g.knob_280_max, g.knob_280_value);
        knob3(ui, KNOB_F268, g.knob_268_min, g.knob_268_max, g.knob_268_value);
        knob3(ui, KNOB_F28C, g.knob_28c_min, g.knob_28c_max, g.knob_28c_value);
        if let Some(c) = ui.get_child_as(BTN_F6C, IID_DRIVE_UI_BTN)
            && let Some(b) = ::av_win::controls::btn::as_btn(&*c)
        {
            ::av_win::controls::btn::WinBtnInterface::set_btn_flag(b, 1, self.toggle_6c() != 0);
        }
        if let Some(txt) = ui.get_child_as(TEXT_FUNDS, IID_IGZ_WIN_TEXT) {
            let city = ctx().city();
            let funds =
                city.get_budget_simulator().expect("GetBudgetSimulator null: the original crashes").get_total_funds();
            txt.set_caption(&make_money_string(funds));
        }
        if let Some(txt) = ui.get_child_as_recursive(TEXT_COUNT, IID_IGZ_WIN_TEXT) {
            txt.set_caption(&format!("{}", g.count_170.wrapping_sub(g.count_1a4)));
            if let Some(c) = ui.get_child_as_recursive(BTN_F22B, IID_DRIVE_UI_BTN)
                && let Some(b) = ::av_win::controls::btn::as_btn(&*c)
            {
                ::av_win::controls::btn::WinBtnInterface::set_checked(b, g.flag_22b != 0);
            }
        }
    }

    /// A null automaton does nothing. Otherwise disables disasters on the city and looks up the driving automaton; if none is found, nothing further happens.
    /// Stops tracking, releases the hovered occupant's cursor text, minimizes the UI, and hides window 67. Shows the UI with a property chosen by the occupant type, or a default.
    /// Loads and starts the driving sound, and resets velocity, throttle and wobble to zero. Records the driving automaton, pushes state 16, and sets the camera to follow.
    /// Sets a fixed 0.042 value. Takes the zoom limits from the first group template with player-drive parameters: minimum and start are reduced by one, plus the template's speed.
    /// Wires the zoom buttons, sets the mode flag to 1, tracks the occupant, and registers the callback. Stops and resets the timer, then resumes everything.
    pub fn enter_driving_mode(&self, a: Option<&Rc<dyn AutomatonInterface>>, _flag: bool) {
        let Some(a) = a else { return };
        let city = ctx().city();
        if let Some(dl) = city.get_disaster_layer() {
            dl.enable_disasters(false);
        }
        let Some(driving_auto) = a.find_driving_automaton() else { return };
        self.stop_tracking();
        self.release_hover();
        let v3d = self.view3d();
        v3d.minimize_ui(true);
        let win = v3d.as_igz_win().expect("cISC4View3DWin::AsIGZWin");
        ::av_win::controls::utils::set_window_visible(&*win, 67, false, false);
        let holder = || driving_auto.as_occupant().expect("AsOccupant null: the original crashes").as_property_holder();
        let inst = if let Some(v) = property_value_u32(holder().as_ref(), 0x2be8_fbf3) {
            v
        } else {
            let ty = driving_auto.as_occupant().expect("AsOccupant null: the original crashes").get_type();
            if ty == 0x480e_6151 { 0x6be8_846c } else { 0x0be8_824f }
        };
        self.show_ui(inst);
        aems().load_sound_bank(holder().as_ref(), PLAYER_DRIVE_SOUND_BANK);
        aems().start_sound(AEMSEvents_AEMSEventType(0));
        let zero = Percentage(0.0);
        aems().set_param_velocity(zero);
        aems().set_param_throttle(zero);
        aems().set_param_wobble(zero);
        let same = self
            .automaton
            .borrow()
            .as_ref()
            .is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&driving_auto)));
        if !same {
            let old = self.automaton.replace(Some(driving_auto.clone()));
            drop(old);
        }
        let Some(cur) = self.automaton_rc() else { return };
        cur.push_state(STATE_PLAYER_DRIVE, None, -1.0, false, 0, 0, None);
        let vm = self.vehicle_manager.borrow().clone().expect("+0xe8 null: the original crashes");
        vm.set_camera_follow(Some(&cur));
        self.put_max_speed(f32::from_bits(0x3d2c_0831));
        let (mut zmin, mut zcur) = (0i32, 4i32);
        let mut t = crate::automata::automaton_class(&cur).get_automata_group_template();
        while let Some(g) = t {
            if let Some(p) = crate::automata_scripts::group_player_drive_params(&g) {
                self.put_max_speed(p.f[0]);
                zmin = p.min_zoom.wrapping_sub(1);
                zcur = p.starting_zoom.wrapping_sub(1);
                break;
            }
            t = g.parent.borrow().clone();
        }
        let zmax = zoom_limit_from_preferences();
        v3d.set_zoom_limits(zmin, zmax);
        v3d.set_zoom(zcur);
        self.enable_zoom_buttons();
        self.put_toggle_6c(1);
        let dv = self.dispatch_vehicle_view.borrow().clone();
        if let Some(dv) = dv {
            let id = dispatch_vehicle_view_track_occupant(&*dv, cur.as_occupant().as_ref(), 6);
            self.put_tracked_occupant_id(id);
        }
        driving_auto.add_callback(Some(&self.message_target_40()));
        self.timer.stop();
        self.timer.reset();
        self.pause_everything(false);
    }

    /// When a picked network occupant's train junction toggles, plays the junction sound at its position, releases the pick, and sets the junction view's selected cell to the occupant's cell (after the release). Returns true.
    /// When not driving: returns true if an automaton is already set, otherwise picks an automaton and enters driving mode.
    /// When driving, with no countdown and the occupant group 0x4006, handles key-down command 7. Always returns true.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if let Some(picked) = self.pick_network_occupant(x, y) {
            let tnm = self.traffic_network_map.borrow().clone().expect("+0x128 null: the original crashes");
            if tnm.toggle_train_junction(Some(&picked)) {
                if let Some(sm) = ::av_audio::audio_sound_manager::sfx::sound_manager() {
                    let id = ::av_audio::audio_sound_manager::AudioSoundManager::generate_new_instance_id();
                    sm.start_sound(0x8be8_d9ac, id);
                    let mut p = [0f32; 3];
                    picked.as_occupant().expect("AsOccupant null: the original crashes").get_position(&mut p);
                    sm.set_sound_position(id, p[0], p[1], p[2]);
                }
                let (mut cx, mut cz) = (0u32, 0u32);
                picked.get_occupied_cell(&mut cx, &mut cz);
                drop(picked);
                let jv = self.junction_view.borrow().clone().expect("+0x108 null: the original crashes");
                let mut c = jv.hovered_and_selected_cells();
                if c[2] != cx.cast_signed() || c[3] != cz.cast_signed() {
                    c[2] = cx.cast_signed();
                    c[3] = cz.cast_signed();
                    jv.put_hovered_and_selected_cells(c);
                }
                return true;
            }
            drop(picked);
        }
        if !self.is_drive_auto_valid() {
            if self.automaton.borrow().is_some() {
                return true;
            }
            let Some(p) = self.pick_automaton(x, y) else {
                return true;
            };
            self.enter_driving_mode(Some(&p), false);
            drop(p);
            return true;
        }
        if Self::countdown_in_progress() {
            return true;
        }
        let Some(occ) = self.automaton_rc().and_then(|a| a.as_occupant()) else { return true };
        if !occ.is_occupant_group(0x4006) {
            return true;
        }
        self.handle_drive_command_key_down(Automaton_ePlayerDriveCommand(7));
        true
    }

    /// Finds the automaton that sent a callback, given its address. Callbacks are delivered synchronously and only the driven automaton sends them to this control, so the sender is the driving automaton.
    /// The message carries only the sender's address, so the automaton is looked up among the ones this control holds: the hovered occupant, when it is that automaton. Any other address (an automaton the control no longer follows) yields `None`.
    fn callback_sender(&self, addr: u64) -> Option<Rc<dyn AutomatonInterface>> {
        let hover = self.hovered_automaton.borrow().clone();
        if let Some(h) = hover
            && let Some(a) = framework::concrete_slot::role_of::<dyn AutomatonInterface, _>(&h)
            && Rc::as_ptr(&a).cast::<()>() as u64 == addr
        {
            return Some(a);
        }
        // A callback from an automaton the control no longer follows: ignore it.
        None
    }

    /// Stops tracking, releases the hovered occupant's cursor text, and pauses everything.
    pub fn enter_choosing_mode(&self) {
        self.stop_tracking();
        self.release_hover();
        self.pause_everything(true);
    }

    /// Always returns true.
    /// Message 0xac1f0449 hides the drive UI and shows the status UI. Message 0xac1f045d toggles them based on whether the drive UI is visible. Message 0xcc1f0457 shows the drive UI and hides the status UI. These apply only when the UI flag is set.
    /// Automaton callbacks: type 3 from the driving automaton stops tracking and ends input. Type 13 with data3 16 and no state 16 ends the sound. Type 11 ends the sound, sets the dispatch track flag, and restarts the timer in units of 4.
    /// Message 0x86ad10ee triggers update, and 0xa6b79602 handles the zoom buttons. The payload is read through `get_data(1..3)`.
    pub fn do_message(&self, msg: &::framework::message2::MessageRef) -> bool {
        self.do_message_parts(msg.get_type(), msg.get_data(1), msg.get_data(2), msg.get_data(3))
    }

    /// Reads the message type and the three payload values. Each payload is only read in the branch that uses it.
    pub fn do_message_parts(&self, ty: u32, void1: u64, sub_type: u64, sub_value: u64) -> bool {
        let ui = || self.drive_ui.borrow().clone();
        let status = || self.status_ui.borrow().clone().expect("+0x120 null: the original crashes");
        match ty {
            0xac1f_0449 => {
                let Some(ui) = ui() else { return true };
                ui.hide_window();
                status().show_window();
            }
            0x09d9_2fc3 => {
                let sender_addr = void1;
                let cur = self.automaton.borrow().clone();
                let is_cur = cur.as_ref().is_some_and(|c| Rc::as_ptr(c).cast::<()>() as u64 == sender_addr);
                match sub_type.trunc::<u32>() {
                    3 => {
                        if !is_cur {
                            return true;
                        }
                        self.stop_tracking();
                        self.end_input();
                    }
                    13 => {
                        if sub_value != 16 {
                            return true;
                        }
                        let a = match cur {
                            Some(c) if is_cur => c,
                            _ => match self.callback_sender(sender_addr) {
                                Some(a) => a,
                                None => return true,
                            },
                        };
                        if a.find_state(STATE_PLAYER_DRIVE).is_some() {
                            return true;
                        }
                        aems().end_sound(AEMSEvents_AEMSEventType(0));
                    }
                    11 => {
                        aems().end_sound(AEMSEvents_AEMSEventType(0));
                        let dv = self.dispatch_vehicle_view.borrow().clone();
                        if let Some(dv) = dv {
                            dispatch_vehicle_view_mark_track(&*dv, self.tracked_occupant_id().trunc::<u8>());
                        }
                        self.timer.set_units(4);
                        self.timer.restart();
                    }
                    _ => {}
                }
            }
            0x86ad_10ee => self.update(),
            0xa6b7_9602 => self.enable_zoom_buttons(),
            0xac1f_045d => {
                let Some(ui) = ui() else { return true };
                if ui.is_visible() {
                    ui.hide_window();
                    status().show_window();
                } else {
                    ui.show_window();
                    status().hide_window();
                }
            }
            0xcc1f_0457 => {
                let Some(ui) = ui() else { return true };
                ui.show_window();
                status().hide_window();
            }
            _ => {}
        }
        true
    }
}

/// The resource key of the drive-mode key accelerator loaded at init. It is the same key as the drive command key map, and the resource interface ID requested for it is 0x42e3ea4b.
pub const PLAYER_DRIVE_KEY_ACCELERATOR_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0xa2e3_d533, group_id: 0x6a23_1eaa, instance_id: 0x0c0e_aad0 };
pub const IID_KEY_ACCELERATOR_RES: u32 = 0x42e3_ea4b;

impl ViewInputControlPlayerDrive {
    /// Initializes the control once. Returns true on success, and returns true early if already initialized.
    /// Runs the base control's init and registers as a tickable object with priority 255. When no terrain is held yet, takes the terrain and stores its inverse cell width (1.0 / width).
    /// Creates the occupant filters for automata and for the traffic network when they are missing. Creates four strings for the drive UI lines and adds them to the UI in a fixed order when the UI exists.
    /// Gets the city's vehicle, pedestrian, aircraft and watercraft managers without checking the city. Clears the driving automaton, creates and initializes the train junction view, and adds it to the renderer as a view object (layer 5, priority 1000).
    /// If a dispatch manager exists, keeps its dispatch vehicle view. If the message service exists, subscribes to the drive notifications and commands. If the view state exists, hides all indicators.
    /// Stores the traffic network map, the simulator, and the city's automata script system.
    /// With a 3D view, loads the drive key accelerator resource. If it loads, takes the view's key accelerator and creates a new accelerator that the resource fills in. Either way, installs it on the view, then releases the resource.
    /// Finally registers the command table with the command server and returns true.
    /// The command server is taken from the service locator, as shutdown also does. The four lines are string objects behind shared interface pointers, the same kind `RemoveLine` returns in shutdown.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.init();
        let atm = sl_atm().expect("SL::ATM() null: the original crashes");
        atm.add_tickable_object(Some(&self.target2_40()), 255);
        if self.terrain.borrow().is_none() {
            let t = ctx().terrain();
            *self.terrain.borrow_mut() = Some(t.clone());
            let w = t.cell_width();
            self.put_cell_width(w);
            self.put_inv_cell_width(1.0 / w);
        }
        if self.automaton_filter.borrow().is_none() {
            let f: Rc<dyn OccupantFilterInterface> =
                crate::view_input_control_automata_debug::AutomataOccupantFilter::new();
            *self.automaton_filter.borrow_mut() = Some(f);
        }
        if self.network_filter.borrow().is_none() {
            let f: Rc<dyn OccupantFilterInterface> = TrafficNetworkFilterPlayerDrive::new();
            *self.network_filter.borrow_mut() = Some(f);
        }
        for slot in &self.strings {
            *slot.borrow_mut() =
                Some(framework::string::SharedString::new("") as Rc<dyn framework::string::StringInterface>);
        }
        if let Some(rdd) = rdd() {
            for i in [3, 0, 2, 1] {
                let s = self.strings[i].borrow().clone();
                rdd.add_line(s.as_ref());
            }
        }
        let city = ctx().city();
        *self.vehicle_manager.borrow_mut() = city.get_vehicle_manager();
        *self.pedestrian_manager.borrow_mut() = city.get_pedestrian_manager();
        *self.aircraft_manager.borrow_mut() = city.get_aircraft_manager();
        *self.watercraft_manager.borrow_mut() = city.get_watercraft_manager();
        let old = self.automaton.borrow_mut().take();
        drop(old);
        let jv = TrainJunctionView::new();
        let old = self.junction_view.borrow_mut().replace(jv.clone());
        drop(old);
        jv.init();
        renderer().add_view_object(Some(&(jv as Rc<dyn ViewObject3DInterface>)), 5, 1000);
        if let Some(dm) = ctx().try_dispatch_manager() {
            *self.dispatch_vehicle_view.borrow_mut() = dm.get_dispatch_vehicle_view();
        }
        if let Some(ms2) = ms2() {
            let me = self.target2_40();
            ms2.subscribe::<msg::ViewChanged>(&me);
            for (id, _) in COMMAND_TABLE {
                ms2.add_notification(&me, id);
            }
        }
        let dv = self.dispatch_vehicle_view.borrow().clone();
        if let Some(dv) = dv {
            dispatch_vehicle_view_show_all_indicators(&*dv, TRACKER_CSI, false);
        }
        *self.traffic_network_map.borrow_mut() = ctx().try_traffic_network_map();
        *self.simulator.borrow_mut() = ctx().try_simulator();
        *self.script_system.borrow_mut() = city.get_automata_script_system();
        let view = self.base.view3d.borrow().clone();
        if let Some(view) = view {
            self.load_key_accelerator(&*view);
        }
        let table: Vec<(u32, &str, Option<&str>)> = COMMAND_TABLE.iter().map(|&(id, name)| (id, name, None)).collect();
        command_server().register_commands(&table, 3);
        true
    }

    /// The key accelerator part of init: see [`Self::init`].
    fn load_key_accelerator(&self, view: &dyn View3DWinInterface) {
        use av_win::key_accelerator::WinKeyAcceleratorResInterface;
        let rm = ctx().rm();
        let mut out = None;
        if !rm.get_resource(&PLAYER_DRIVE_KEY_ACCELERATOR_KEY, IID_KEY_ACCELERATOR_RES, &mut out, 0, None) {
            return;
        }
        let res = out.and_then(|b| b.role::<dyn WinKeyAcceleratorResInterface>());
        let prev = ctx().view3d().get_key_accelerator();
        *self.prev_key_accelerator.borrow_mut() = prev;
        let acc = match av_win::com::get_class_object(
            av_win::ids::CLSID_GZWIN_KEY_ACCELERATOR,
            av_win::ids::IID_IGZWINKEYACCELERATOR,
        ) {
            Some(av_win::com::WinObject::KeyAccelerator(a)) => Some(a as Rc<dyn WinKeyAcceleratorInterface>),
            _ => None,
        };
        if let Some(a) = &acc {
            let res = res.as_ref().expect("cRZWinKeyAcceleratorRes (GetResource gave it)");
            res.register_resources(&**a);
        }
        *self.key_accelerator.borrow_mut() = acc.clone();
        view.set_key_accelerator(acc.as_ref());
        drop(res);
    }
}

impl crate::automata::PlayerDriveView for ViewInputControlPlayerDrive {
    fn driven_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.automaton.borrow().clone()
    }
}

/// The input control interface: the methods this class overrides are its own, and the rest come from the base control.
impl ViewInputControlInterface for ViewInputControlPlayerDrive {
    fn init(&self) -> bool {
        ViewInputControlPlayerDrive::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlPlayerDrive::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
        ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>) {
        ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, win: Option<&Rc<dyn WinInterface>>) {
        ViewInputControlInterface::set_window(&self.base, win);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ViewInputControlPlayerDrive::is_self_scrolling_view(self)
    }
    fn should_stack(&self) -> bool {
        ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, ch: i8) -> bool {
        ViewInputControlInterface::on_character(&self.base, ch)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlPlayerDrive::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlPlayerDrive::on_key_up(self, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlPlayerDrive::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlPlayerDrive::on_mouse_down_r(self, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlPlayerDrive::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlPlayerDrive::on_mouse_up_r(self, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlPlayerDrive::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlInterface::on_mouse_exit(&self.base)
    }
    fn activate(&self) {
        ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ViewInputControlInterface::am_capturing(&self.base)
    }
}

impl Object for ViewInputControlPlayerDrive {
    // Answers the message-target interface first, then the base control's interfaces: the input control interface and the base unknown interface. See [`Self::accepts_iid`].
    framework::interfaces! { ViewInputControlPlayerDrive {
        dyn ::framework::message2::MessageTarget2Interface,
        dyn ViewInputControlInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => ViewInputControlPlayerDrive::add_ref(self),
            framework::refcount::Op::Release => ViewInputControlPlayerDrive::release(self),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

impl ::av_win::win::WinProcInterface for ViewInputControlPlayerDrive {
    /// The window procedure that `ShowUI` installs on its windows. It reads the message's first, second (compared as 32 bits) and third fields.
    fn do_win_proc_message(&self, _win: &dyn WinInterface, msg: &mut ::av_win::message::Message) -> bool {
        ViewInputControlPlayerDrive::do_win_proc_message(self, None, msg.msg_type, msg.p1.trunc::<u32>(), msg.p2)
    }
}

impl MessageTarget2Interface for ViewInputControlPlayerDrive {
    /// Message entry point for the message interface. Forwards to the main message handler.
    fn do_message(&mut self, msg: &dyn ::framework::message::Message2) -> bool {
        self.do_message_parts(msg.get_type(), msg.get_data1(), msg.get_data2(), msg.get_data3())
    }
}

impl ::framework::message2::MessageTarget2Interface for ViewInputControlPlayerDrive {
    /// Message entry point registered with the message service during init and shutdown. Forwards to the main message handler.
    fn do_message(&self, msg: &::framework::message2::MessageRef) -> bool {
        ViewInputControlPlayerDrive::do_message(self, msg)
    }
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
}

impl TrainJunctionView {
    /// Draws train junctions. Returns true without doing anything when there is no traffic network. Sets the view's 0.1 value.
    /// For every cell in the visible rectangle (x outer, z inner, both inclusive), every tile info in the cell, and each of the 4 directions, fetches the junction keys for the occupant and draws the junction if any were found.
    /// The key list is kept per tile. The 16-bit index is never reset and carries across the whole call. Returns true.
    pub fn update(&self, dc: &mut dyn JunctionDrawContext) -> bool {
        let city = ctx().city();
        let Some(tnm) = city.get_traffic_network() else { return true };
        self.put_height_offset(f32::from_bits(0x3dcc_cccd));
        let r = tnm.get_visible_cell_rect();
        let mut idx: u16 = 0;
        let mut x = r.x1;
        if x > r.x2 {
            return true;
        }
        loop {
            let mut z = r.y1;
            if z <= r.y2 {
                loop {
                    let mut ti = tnm.get_tile_info_at_cell(x, z);
                    while let Some(t) = ti {
                        let info: &dyn crate::traffic_automata::TrafficTileInfo = &*t;
                        let occ = info.network_occupant();
                        let mut keys: Vec<u32> = Vec::new();
                        for dir in 0..4u8 {
                            let n = tnm.get_train_junction_keys(occ.as_ref(), dir, &mut keys, &mut idx);
                            if n != 0 {
                                let o = occ.as_ref().expect("TileInfo without occupant");
                                self.draw_train_junction(dc, x, z, &**o, n.trunc::<u32>(), &keys, idx);
                            }
                        }
                        ti = info.next();
                    }
                    let more = z < r.y2;
                    z += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = x < r.x2;
            x += 1;
            if !more {
                break;
            }
        }
        true
    }

    /// Draws one train junction. Transparency is 0.7 or 0.8 for the selected or hovered cell, otherwise 0.4 or 0.5.
    /// Draws the arrows of every path except the index path first, then the index path's arrows at the second transparency. Each arrow raises the view's height field by 0.01.
    /// Then draws the model (the selected model when selected, otherwise the normal one) at the midpoint of the first key's path. Its height is the height offset plus 0.2 plus y, plus 3.0 when the high flag bits are set. It is rotated to the path's direction vector, aligning Z to the direction with Y up, and uses the second transparency as its opacity.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_train_junction(
        &self,
        dc: &mut dyn JunctionDrawContext,
        x: i32,
        z: i32,
        occ: &dyn NetworkOccupantInterface,
        count: u32,
        keys: &[u32],
        idx: u16,
    ) {
        let pi = occ.get_path_info().expect("GetPathInfo null: the original crashes");
        let mut pos = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let c = self.hovered_and_selected_cells();
        let (t1, t2, selected) = if c[2] == x && c[3] == z {
            (0.7f32, 0.8f32, true)
        } else if c[0] == x && c[1] == z {
            (0.7, 0.8, false)
        } else {
            (0.4, 0.5, false)
        };
        let k0 = keys[0];
        let p0 = pi.get_path_by_key(k0, None);
        pi.get_path_midpoint(p0.as_ref().map(|p| &p.points[..]), &mut pos);
        let cell = kf_cell_vectors()[((k0 >> 8) & 0xff) as usize * 4 + (k0 & 0xff) as usize];
        dc.reset_model_view_transform();
        dc.reset_transparency();
        dc.set_render_state(self.packed_render_state());
        dc.set_transparency(t1);
        let draw_arrow = |dc: &mut dyn JunctionDrawContext, k: u32, alt: bool| {
            let Some(p) = pi.get_path_by_key(k, None) else { return };
            let (a, b) = ((k >> 8).trunc::<u8>(), k.trunc::<u8>());
            let Some(tex) = self.get_path_bitmap(a, b, None, &p.points, alt) else { return };
            let mut q = [VFV3FT2F::default(); 4];
            self.get_arrow_bitmap_quad(&mut q, &pos, a, b, None, None, k);
            self.put_height_offset(self.height_offset() + 0.01f32);
            dc.set_texture(tex.texture(0), 0);
            dc.draw_prims(6, 2, 4, &q);
        };
        for i in 0..count {
            if u32::from(idx) != i {
                draw_arrow(dc, keys[i as usize], false);
            }
        }
        dc.set_transparency(t2);
        let ks = keys[idx as usize];
        draw_arrow(dc, ks, true);
        let model = if selected { self.model_70.borrow().clone() } else { self.model_68.borrow().clone() };
        let Some(m) = model else { return };
        let base_y = self.height_offset() + 0.2f32 + pos.y;
        let h = if ks & 0x0f00_0000 == 0x0700_0000 { 3.0f32 + base_y } else { base_y };
        let mat = ::av_scene3d::utilities::align_z_to_dir_with_y_up(&[cell.x, cell.y, cell.z]);
        let row = |i: usize| Vector3 { x: mat[3 * i], y: mat[3 * i + 1], z: mat[3 * i + 2] };
        let rot = Matrix3 { rows: [row(0), row(1), row(2)] };
        let tr = Transform { generation: 2, flags: 5, rot, trans_scale: [pos.x, h, pos.z, 1.0] };
        m.set_transform(&tr);
        m.set_opacity(true, t2);
        m.draw(dc.as_draw_context(), false);
        drop(m);
    }
}

#[cfg(test)]
mod tests_enter_player_drive;

#[cfg(test)]
mod tests_gauges_and_show_ui;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<PlayerDriveViewState>();
        ok::<TrainJunctionViewState>();
    };

    #[test]
    fn default_state_matches_constructors() {
        let v = ViewInputControlPlayerDrive::new();
        assert_eq!(v.tracked_occupant_id(), 0);
        assert_eq!(v.byte_64(), 1);
        assert_eq!(v.max_speed(), f32::from_bits(0x3d2c_0831));
        assert_eq!((v.toggle_6c(), v.toggle_6d()), (0, 0));
        assert_eq!((v.cell_width(), v.inv_cell_width()), (1.0, 1.0));
        let j = TrainJunctionView::new();
        assert!(!j.initialized());
        assert_eq!(j.packed_render_state(), 0);
        assert_eq!(j.height_offset(), 0.0);
        assert_eq!(j.hovered_and_selected_cells(), [-1; 4]);
    }

    #[test]
    fn accessor_round_trip_without_borrow_panics() {
        let v = ViewInputControlPlayerDrive::new();
        v.put_toggle_6c(v.toggle_6c() ^ 1);
        assert_eq!(v.toggle_6c(), 1);
        v.put_cell_width(4.0);
        v.put_inv_cell_width(1.0 / v.cell_width());
        assert_eq!(v.inv_cell_width(), 0.25);
        v.put_tracked_occupant_id(0x1_0203);
        assert_eq!(v.tracked_occupant_id(), 0x1_0203);
        let j = TrainJunctionView::new();
        j.put_height_offset(j.height_offset() + 0.01);
        assert_eq!(j.height_offset(), 0.01);
        let mut c = j.hovered_and_selected_cells();
        c[2] = 7;
        j.put_hovered_and_selected_cells(c);
        assert_eq!(j.hovered_and_selected_cells()[2], 7);
        j.put_initialized(true);
        j.put_packed_render_state(9);
        assert!(j.initialized());
        assert_eq!(j.packed_render_state(), 9);
    }
}
