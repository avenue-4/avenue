//! The pursuit generator template name is a compile-time constant here: [`KSZ_PURSUIT_GENERATOR_TEMPLATE_NAME`].

use av_iface::msg::{self, MessageId, MessageServer2Ext, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::app::{DispatchVehicleView_TrackerType, DispatchVehicleViewInterface};
use framework::libcxx::{ByAddress, ByCreation, LibcxxHash, UnorderedMap, UnorderedSet};
use framework::message2::{
    MessageRef, MessageServer2Interface, MessageTarget2Interface as MessageTarget2, StandardMessage, TargetRef,
};

use ::av_lib::geometry_utilities::GeometryUtilities;
use ::av_lib::occupant_filter::{OccupantFilter, OccupantGroupOccupantFilter};
use av_iface::*;

/// A group filter plus a squared distance and a center.
/// Dropping it drops `base`, which frees the group vector.
pub struct OccupantFilterByGroupAndDistance {
    pub(crate) st: RefCell<GroupDistanceFilterState>,
    /// The group occupant filter that this struct is based on.
    pub base: OccupantGroupOccupantFilter,
}

/// Plain-data state of [`OccupantFilterByGroupAndDistance`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct GroupDistanceFilterState {
    /// Squared distance. A value of zero or less means no distance test.
    pub distance_squared: f32,
    /// The x, y, z coordinates of the center.
    pub center: [f32; 3],
}

impl OccupantFilterByGroupAndDistance {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&GroupDistanceFilterState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `distance_squared` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_distance_squared(&self, v: f32) {
        self.st.borrow_mut().distance_squared = v;
    }
    /// Stores `center` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_center(&self, v: [f32; 3]) {
        self.st.borrow_mut().center = v;
    }
}

impl OccupantFilterByGroupAndDistance {
    pub fn new(base: OccupantGroupOccupantFilter, f30: f32, f34: [f32; 3]) -> Rc<Self> {
        Rc::new(Self { base, st: RefCell::new(GroupDistanceFilterState { distance_squared: f30, center: f34 }) })
    }
}

::av_lib::occupant_filter_com!(OccupantFilterByGroupAndDistance, unknown);

impl OccupantFilterInterface for OccupantFilterByGroupAndDistance {
    /// Applies the group filter first. If the distance is greater than zero, measures the occupant's position from the zero vector, with y taken from the center, and includes the occupant when it is at or beyond the distance (NaN also passes).
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if !self.base.is_occupant_included(occupant) {
            return false;
        }
        let distance = self.rd(|s| s.distance_squared);
        if distance > 0.0 {
            let a2 = occupant.expect("cISC4Occupant*");
            let mut l48 = [0f32; 3];
            a2.get_position(&mut l48);
            let center = self.rd(|s| s.center);
            l48[1] = center[1];
            let dist_sq = GeometryUtilities::length_of_line_squared(&l48, &center);
            return !(self.rd(|s| s.distance_squared) > dist_sq);
        }
        true
    }
    framework::delegate! { to self.base;
        /// The base's IsOccupantTypeIncluded (true).
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        /// The base's IsPropertyHolderIncluded (true).
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

/// Holds network flags, a squared distance and a center.
/// No cleanup needed on drop.
pub struct OccupantFilterByNetworkFlags {
    pub(crate) st: RefCell<NetworkFlagsFilterState>,
    /// The occupant filter that this struct is based on.
    pub base: OccupantFilter,
}

/// Plain-data state of [`OccupantFilterByNetworkFlags`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct NetworkFlagsFilterState {
    /// Network flags, checked with a has-any-network-flag test.
    pub network_flags: u32,
    /// Squared distance. A value of zero or less means no distance test.
    pub distance_squared: f32,
    /// The x, y, z coordinates of the center.
    pub center: [f32; 3],
}

impl OccupantFilterByNetworkFlags {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&NetworkFlagsFilterState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `network_flags` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_network_flags(&self, v: u32) {
        self.st.borrow_mut().network_flags = v;
    }
    /// Stores `distance_squared` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_distance_squared(&self, v: f32) {
        self.st.borrow_mut().distance_squared = v;
    }
    /// Stores `center` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_center(&self, v: [f32; 3]) {
        self.st.borrow_mut().center = v;
    }
}

impl OccupantFilterByNetworkFlags {
    pub fn new(f14: u32, f18: f32, f1c: [f32; 3]) -> Rc<Self> {
        Rc::new(Self {
            base: OccupantFilter::new(),
            st: RefCell::new(NetworkFlagsFilterState { network_flags: f14, distance_squared: f18, center: f1c }),
        })
    }
}

::av_lib::occupant_filter_com!(OccupantFilterByNetworkFlags, unknown);

impl OccupantFilterInterface for OccupantFilterByNetworkFlags {
    /// A null occupant is rejected. The occupant must provide the network occupant interface, and its `HasAnyNetworkFlag` must match the stored flags. If the distance is greater than zero, the same distance test as the group filter applies, with y taken from the center. The interface is released on every path that obtained it.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(a2) = occupant else {
            return false;
        };
        let Some(l40) = a2.as_network_occupant() else {
            return false;
        };
        let included = if l40.has_any_network_flag(self.rd(|s| s.network_flags)) {
            let distance = self.rd(|s| s.distance_squared);
            if distance > 0.0 {
                let mut l56 = [0f32; 3];
                a2.get_position(&mut l56);
                let center = self.rd(|s| s.center);
                l56[1] = center[1];
                let d = GeometryUtilities::length_of_line_squared(&l56, &center);
                !(self.rd(|s| s.distance_squared) > d)
            } else {
                true
            }
        } else {
            false
        };
        drop(l40);
        included
    }
    framework::delegate! { to self.base;
        /// The base's IsOccupantTypeIncluded (true).
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        /// The base's IsPropertyHolderIncluded (true).
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

/// The pursuit generator template name, `mission_pursuit_generator`.
pub const KSZ_PURSUIT_GENERATOR_TEMPLATE_NAME: &str = "mission_pursuit_generator";

/// Static initialisation: the header constants and the name above are compile-time constants here, so nothing needs to run at startup.
pub fn global_init() {}

// `CitySituationManager`: the struct, constructor and destructor, the GDR script callbacks, Init/Shutdown, the track list and the tracked automata.
// The rest of the class is still `todo!` stubs.

/// Class ID the situation manager is registered under.
pub const CLSID_CITY_SITUATION_MANAGER: u32 = 0x0bb1_4381;
/// Message types that Init subscribes and Shutdown unsubscribes, in order.
pub const SITUATION_MANAGER_MESSAGES: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::CsmDialogClosed,
    msg::CsmSituationInitiated,
    msg::AdviceActivated,
    msg::AdviceDeactivated,
    msg::AdvisorAdvicesChanged,
    msg::Msgcc0d905f,
    msg::Sc4ActivateSituation,
    msg::CityPostInit,
];
/// The message sActivateSituation posts (data1 = situation GUID, data2 = the bool argument, data3 = 0).
pub const MSG_ACTIVATE_SITUATION: u32 = <msg::Sc4ActivateSituation as MessageId>::ID;
/// Cheat code ID that Init registers, whose text is `csitrigger`.
pub const CHEAT_CODE_TRIGGER_MISSION: u32 = 0x8c41_36db;
pub const K_CHEAT_CODE_TRIGGER_MISSION_STRING: &str = "csitrigger";
/// Tracker type of the CSI (city situation indicator) trackers.
pub const TRACKER_CSI: DispatchVehicleView_TrackerType = DispatchVehicleView_TrackerType(4);

/// A situation track, 24 bytes, stored as the value of a list node.
pub struct SituationTrack {
    /// A reference-counted city situation advice.
    pub advice: Option<Rc<dyn CitySituationAdviceInterface>>,
    /// A reference-counted automaton.
    pub automaton: Option<Rc<dyn AutomatonInterface>>,
    /// The dispatch view's tracker handle. Zero means none.
    pub tracker: u32,
}

impl SituationTrack {
    /// Starts zeroed, with a clone of the advice (Rc), no automaton and handle 0.
    pub fn new(advice: Option<&Rc<dyn CitySituationAdviceInterface>>) -> Self {
        Self { advice: advice.cloned(), automaton: None, tracker: 0 }
    }

    /// A null advice sorts before any other. Two advices compare by priority from `AsAdvice()`, this track's first. A null `AsAdvice` result is not handled and would crash.
    pub fn less(&self, other: &Self) -> bool {
        let Some(a) = &self.advice else {
            return other.advice.is_some();
        };
        let Some(b) = &other.advice else {
            return false;
        };
        let priority_a =
            a.as_advice().expect("cISC4CitySituationAdvice::AsAdvice null: the original crashes").get_priority();
        let priority_b =
            b.as_advice().expect("cISC4CitySituationAdvice::AsAdvice null: the original crashes").get_priority();
        priority_a < priority_b
    }
}

/// Hash for the `GridPoint<u16>` sets and maps; the key is x followed by y.
#[derive(Clone, Copy, Debug, Default)]
pub struct HashCellPoint;
impl LibcxxHash<(u16, u16)> for HashCellPoint {
    /// Hashes the key as `(y << 16 | x)` as an i32, sign-extended to usize.
    fn hash(key: &(u16, u16)) -> usize {
        (((u32::from(key.1) << 16 | u32::from(key.0)).cast_signed()) as isize).cast_unsigned()
    }
}

/// Hash for the set of occupants.
#[derive(Clone, Copy, Debug, Default)]
pub struct HashOccupant;
impl LibcxxHash<ByAddress<Rc<dyn OccupantInterface>>> for HashOccupant {
    /// The hash is the pointer address itself.
    fn hash(key: &ByAddress<Rc<dyn OccupantInterface>>) -> usize {
        key.address() as usize
    }
}

/// The set of tracked automata, keyed by pointer identity.
/// The original keeps raw pointers and manages their references by hand: a reference is added when an
/// automaton is tracked and released when tracking is cleared. Here the Rc in the set is that reference.
pub type TrackedAutomata = UnorderedSet<ByAddress<Rc<dyn AutomatonInterface>>, AutomataManagerAutomatonPtrHash>;

/// The automata of a pointer-keyed set in the order they were created. The original walks such a
/// set in hash order, which follows heap addresses; the port walks it in creation order, which is
/// the same on every run, so the first automaton a walk takes does not depend on the allocator.
pub fn automata_in_creation_order(set: &TrackedAutomata) -> Vec<Rc<dyn AutomatonInterface>> {
    let ordered: std::collections::BTreeSet<ByCreation<Rc<dyn AutomatonInterface>>> = set
        .iter()
        .map(|a| {
            let serial = a.0.as_occupant().map_or(0, |o| o.creation_serial());
            ByCreation(a.0.clone(), serial)
        })
        .collect();
    ordered.into_iter().map(|a| a.0).collect()
}

/// The city situation manager struct. Its trait impls cover the interfaces that the original exposed
/// through its vtables. Fields whose role is known keep the name the original gave them.
pub struct CitySituationManager {
    /// The index of the current target. Saved in the GDR as `cur_target_index`.
    pub current_target_index: Cell<u32>,
    /// The number of targets. Saved in the GDR under the same key.
    pub num_targets: Cell<u32>,
    pub(crate) st: RefCell<CitySituationState>,
    me: Weak<Self>,
    /// A date.
    pub date: RefCell<framework::date::JulianDate>,
    /// A reference-counted Lua handle, taken from the shared Lua pointer when Init runs.
    pub lua: RefCell<Option<Rc<dyn LuaInterface>>>,
    /// A random number generator, constructed with -1.
    pub random: RefCell<framework::random::RandomSuper>,
    /// The situation currently active.
    pub active_situation: RefCell<Option<Rc<dyn CitySituationAdviceInterface>>>,
    /// A list of automata managers, one each for vehicle, aircraft, pedestrian and watercraft.
    /// Empty slots are pushed too.
    pub automata_managers: RefCell<Vec<Option<Rc<dyn AutomataManagerInterface>>>>,
    /// A list of situation tracks, in list order.
    pub situation_tracks: RefCell<Vec<SituationTrack>>,
    /// The set's size is kept alongside it, as is its `max_load_factor`.
    pub tracked_automata: RefCell<TrackedAutomata>,
    /// A window procedure reference, released by the destructor and when the dialog is set up or
    /// ended.
    pub image_win_proc: RefCell<Option<Rc<crate::situation_ui_image_win_proc::SituationUIImageWinProc>>>,
    /// A reference-counted lot manager, taken from the shared lot manager pointer at Init.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The city's my-sim agent simulator, fetched when Init runs.
    pub my_sim_agent_simulator: RefCell<Option<Rc<dyn MySimAgentSimulatorInterface>>>,
    /// A window reference, used when the situation popup is shown and when the dialog ends.
    pub popup_win: RefCell<Option<av_win::WinRef>>,
    /// The dispatch vehicle view, fetched from the dispatch manager.
    pub dispatch_vehicle_view: RefCell<Option<Rc<dyn DispatchVehicleViewInterface>>>,
    /// A map from mission GUID to success count.
    pub mission_success_counts: RefCell<UnorderedMap<u32, u16>>,
    /// The automaton currently active.
    pub active_auto: RefCell<Option<Rc<dyn AutomatonInterface>>>,
    /// The occupant currently targeted.
    pub current_target: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// The red mission selection effect.
    /// The target's landfill zone is stored in `target_landfill_zone`, set when the target is chosen.
    pub target_selection_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub target_landfill_zone: RefCell<Option<Rc<LandfillZone>>>,
    /// A set of occupants, hashed with `HashOccupant`.
    pub used_targets: RefCell<UnorderedSet<ByAddress<Rc<dyn OccupantInterface>>, HashOccupant>>,
    /// A visual effect.
    /// The count down effect is `count_down_effect`.
    /// The green arrow effect is `green_arrow_effect`, set when the target is set.
    pub effect_b58: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub count_down_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub green_arrow_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The set of cells this coverage covers, keyed by cell position.
    pub coverage_cells: RefCell<UnorderedSet<(u16, u16), HashCellPoint>>,
    /// A map from cell position to the visual effect shown on that cell.
    pub coverage_cell_effects: RefCell<CoverageCellEffects>,
    /// The currently active simulated agent, if any.
    pub active_my_sim: RefCell<Option<Rc<dyn MySimInterface>>>,
}

/// Plain-data state of [`CitySituationManager`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct CitySituationState {
    /// Set to 1 by Init and to 0 by Shutdown.
    pub initialized: u8,
    /// Reference count, incremented and decremented by the add-reference and release calls.
    pub ref_count: i32,
    /// Whether the CSI window is visible.
    pub csi_visible: u8,
    /// Written by `Read` and read by `DoMessage`.
    pub flag_a19: u8,
    pub target_tracker_handle: i32,
    /// Set to 4 at construction.
    pub current_status: i32,
    pub target_created_flag: u8,
    /// Time spent inside the success distance, in milliseconds.
    /// The reach-target check reads it.
    pub success_distance_time_ms: f32,
    /// Evade time.
    /// The pursuit timer is `pursuit_timer_ms`, updated while pursuing.
    /// The end-of-situation delay is `end_delay`.
    /// The situation time is read by the current-situation-time getter.
    pub evade_time_ms: f32,
    pub pursuit_timer_ms: f32,
    pub end_delay: f32,
    pub situation_time: f32,
    /// Countdown in milliseconds. The animation tick sets it to 4000.0, and it is read as a float to see
    /// whether the countdown is in progress. Nothing reads the byte two places after it.
    /// The time limit is `time_limit_seconds`, in seconds.
    /// The countdown pending flag and the end sound effect played flag follow it. Zero at construction.
    pub countdown_ms: f32,
    pub time_limit_seconds: f32,
    pub countdown_pending: u8,
    pub end_sfx_played: u8,
    /// The covered and total cell counts.
    pub covered_cell_count: u32,
    pub total_cell_count: u32,
    /// The center cell of the coverage area, not set by the constructor and so zero here.
    pub coverage_center_cell: u32,
    /// Seven script references, each set to `LUA_NOREF` (-2) at construction.
    pub script_refs: [i32; 7],
    pub active_ui_panel_sim_index: i32,
}

impl CitySituationManager {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&CitySituationState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `initialized` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_initialized(&self, v: u8) {
        self.st.borrow_mut().initialized = v;
    }
    /// Stores `ref_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_ref_count(&self, v: i32) {
        self.st.borrow_mut().ref_count = v;
    }
    /// Stores `csi_visible` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_csi_visible(&self, v: u8) {
        self.st.borrow_mut().csi_visible = v;
    }
    /// Stores `flag_a19` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_flag_a19(&self, v: u8) {
        self.st.borrow_mut().flag_a19 = v;
    }
    /// Stores `target_tracker_handle` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_target_tracker_handle(&self, v: i32) {
        self.st.borrow_mut().target_tracker_handle = v;
    }
    /// Stores `current_status` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_current_status(&self, v: i32) {
        self.st.borrow_mut().current_status = v;
    }
    /// Stores `target_created_flag` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_target_created_flag(&self, v: u8) {
        self.st.borrow_mut().target_created_flag = v;
    }
    /// Stores `success_distance_time_ms` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_success_distance_time_ms(&self, v: f32) {
        self.st.borrow_mut().success_distance_time_ms = v;
    }
    /// Stores `evade_time_ms` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_evade_time_ms(&self, v: f32) {
        self.st.borrow_mut().evade_time_ms = v;
    }
    /// Stores `pursuit_timer_ms` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_pursuit_timer_ms(&self, v: f32) {
        self.st.borrow_mut().pursuit_timer_ms = v;
    }
    /// Stores `end_delay` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_end_delay(&self, v: f32) {
        self.st.borrow_mut().end_delay = v;
    }
    /// Stores `situation_time` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_situation_time(&self, v: f32) {
        self.st.borrow_mut().situation_time = v;
    }
    /// Stores `countdown_ms` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_countdown_ms(&self, v: f32) {
        self.st.borrow_mut().countdown_ms = v;
    }
    /// Stores `time_limit_seconds` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_time_limit_seconds(&self, v: f32) {
        self.st.borrow_mut().time_limit_seconds = v;
    }
    /// Stores `countdown_pending` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_countdown_pending(&self, v: u8) {
        self.st.borrow_mut().countdown_pending = v;
    }
    /// Stores `end_sfx_played` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_end_sfx_played(&self, v: u8) {
        self.st.borrow_mut().end_sfx_played = v;
    }
    /// Stores `covered_cell_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_covered_cell_count(&self, v: u32) {
        self.st.borrow_mut().covered_cell_count = v;
    }
    /// Stores `total_cell_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_total_cell_count(&self, v: u32) {
        self.st.borrow_mut().total_cell_count = v;
    }
    /// Stores `coverage_center_cell` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_coverage_center_cell(&self, v: u32) {
        self.st.borrow_mut().coverage_center_cell = v;
    }
    /// Stores `script_refs` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_script_refs(&self, v: [i32; 7]) {
        self.st.borrow_mut().script_refs = v;
    }
    /// Stores `active_ui_panel_sim_index` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_active_ui_panel_sim_index(&self, v: i32) {
        self.st.borrow_mut().active_ui_panel_sim_index = v;
    }
}

/// AutoRefCount<T>`::operator=(T`*): only a different pointer is stored (the old one Released).
fn assign_ref<T: ?Sized>(cell: &RefCell<Option<Rc<T>>>, v: Option<Rc<T>>) {
    let same = match (&*cell.borrow(), &v) {
        (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
        (None, None) => true,
        _ => false,
    };
    if !same {
        let old = cell.replace(v);
        drop(old);
    }
}

fn same_rc<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

/// `SL::spMS2` as the message server (as automata.rs).
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Looks up the game data registry from the framework's system services, or None. Used by Init, `SetTarget` and the script callbacks.
fn gdr_service() -> Option<Rc<dyn GameDataRegistryInterface>> {
    av_iface::services::ctx().try_game_data_registry()
}

/// Creates a u16 variant, as a fresh variant set with `SetValUint16` (type 4, count 0).
fn variant_u16(v: u16) -> Rc<dyn VariantInterface> {
    let r = ::av_lib::property::VariantCom::new();
    r.set_val_uint16(v);
    r.into_rc()
}
/// Creates a bool variant (type 1), via `SetValBool` on a fresh variant.
fn variant_bool(v: bool) -> Rc<dyn VariantInterface> {
    let r = ::av_lib::property::VariantCom::new();
    r.set_val_bool(v);
    r.into_rc()
}
/// Creates an i32 variant (type 7), via `SetValSint32` on a fresh variant.
fn variant_i32(v: i32) -> Rc<dyn VariantInterface> {
    let r = ::av_lib::property::VariantCom::new();
    r.set_val_sint32(v);
    r.into_rc()
}
/// Creates a variant wrapping an optional unknown interface.
fn variant_unknown(v: Option<Rc<dyn Object>>) -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::from_unknown(v).into_rc()
}
/// Creates a string variant via `SetValString`, storing the text as an `Char` array.
fn variant_string(v: &EngineString) -> Rc<dyn VariantInterface> {
    let r = ::av_lib::property::VariantCom::new();
    r.set_val_string(v);
    r.into_rc()
}

/// Init registers the trigger-mission cheat code `csitrigger` (ID 0x8c4136db) with the cheat code manager, and adds a notification for this manager (`AddNotification2`), both through its `CheatCodeManagerInterface` interface.
fn ccm_register_trigger_mission(ccm: &Rc<dyn av_iface::sl::CheatCodeManagerInterface>, target: &TargetRef) {
    let c = ccm;
    c.add_notification2(target, 0);
    c.register_cheat_code(CHEAT_CODE_TRIGGER_MISSION, K_CHEAT_CODE_TRIGGER_MISSION_STRING);
}
/// Shutdown removes that notification (`RemoveNotification2`) and unregisters the cheat code 0x8c4136db (`UnregisterCheatCode`), through the cheat code manager interface.
fn ccm_unregister_trigger_mission(ccm: &Rc<dyn av_iface::sl::CheatCodeManagerInterface>, target: &TargetRef) {
    let c = ccm;
    c.remove_notification2(target, 0);
    c.unregister_cheat_code(CHEAT_CODE_TRIGGER_MISSION);
}
/// Byte offset of the 64 completed-mission GUID dwords in the preferences (dword index 1229), 256 bytes in all, also cleared by the tutorial reset.
const PREFS_MISSIONS: usize = 0x1334;
const PREFS_MISSION_SLOTS: usize = 64;

fn prefs_dword(b: &[u8], i: usize) -> u32 {
    let o = PREFS_MISSIONS + 4 * i;
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Reads the completed-mission IDs from the preferences' raw byte block: the 64 dwords in order (the caller stops at the first 0).
fn preferences_mission_ids(prefs: &Rc<Preferences>) -> Vec<u32> {
    let b = av_iface::preferences_bytes(prefs).bytes_mut();
    (0..PREFS_MISSION_SLOTS).map(|i| prefs_dword(&b, i)).collect()
}

/// Scans the 64 mission slots from dword 1229. An empty (0) slot takes the GUID and returns true, so the caller saves preferences. If the GUID is already present, the scan stops and returns false. If all slots are full, returns false.
fn record_mission_in(b: &mut [u8], guid: u32) -> bool {
    for k in 0..PREFS_MISSION_SLOTS {
        let v = prefs_dword(b, k);
        if v == 0 {
            let o = PREFS_MISSIONS + 4 * k;
            b[o..o + 4].copy_from_slice(&guid.to_le_bytes());
            return true;
        }
        if v == guid {
            return false;
        }
    }
    false
}

/// Returns the animation tick manager service from `SL`, or None if unavailable.
fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    let a = ::av_lib::sl_accessor::atm_typed()?;
    Some(a)
}

/// Sorts the Vec in list order with a recursive merge sort that splices nodes, making the same comparisons in the same order (each is two priority lookups), so the stable result and the virtual calls match. Nodes are emulated by index links (sentinel = len). It lives here, not in `framework::libcxx`, which has no `std::list` sort yet; `stable_sort` compares in a different order.
fn list_sort<T>(v: &mut Vec<T>, less: impl Fn(&T, &T) -> bool) {
    struct Links {
        next: Vec<usize>,
        prev: Vec<usize>,
    }
    impl Links {
        /// __`unlink_nodes(f`, prev(l)) + __`link_nodes(pos`, f, prev(l)): [f, l) moves before pos.
        fn splice(&mut self, pos: usize, f: usize, l: usize) {
            let last = self.prev[l];
            let fp = self.prev[f];
            self.next[fp] = l;
            self.prev[l] = fp;
            let pp = self.prev[pos];
            self.next[pp] = f;
            self.prev[f] = pp;
            self.next[last] = pos;
            self.prev[pos] = last;
        }
    }
    fn sort<T>(v: &[T], k: &mut Links, f1: usize, e2: usize, n: usize, less: &dyn Fn(&T, &T) -> bool) -> usize {
        match n {
            0 | 1 => return f1,
            2 => {
                let e = k.prev[e2];
                if less(&v[e], &v[f1]) {
                    k.splice(f1, e, e2);
                    return e;
                }
                return f1;
            }
            _ => {}
        }
        let n2 = n / 2;
        let mut e1 = f1;
        for _ in 0..n2 {
            e1 = k.next[e1];
        }
        let mut f1 = sort(v, k, f1, e1, n2, less);
        let mut r = f1;
        let mut f2 = sort(v, k, e1, e2, n - n2, less);
        e1 = f2;
        if less(&v[f2], &v[f1]) {
            let mut m2 = k.next[f2];
            while m2 != e2 && less(&v[m2], &v[f1]) {
                m2 = k.next[m2];
            }
            r = f2;
            e1 = m2;
            k.splice(f1, f2, m2);
            f2 = m2;
            f1 = k.next[f1];
        } else {
            f1 = k.next[f1];
        }
        while f1 != e1 && f2 != e2 {
            if less(&v[f2], &v[f1]) {
                let mut m2 = k.next[f2];
                while m2 != e2 && less(&v[m2], &v[f1]) {
                    m2 = k.next[m2];
                }
                if e1 == f2 {
                    e1 = m2;
                }
                k.splice(f1, f2, m2);
                f2 = m2;
                f1 = k.next[f1];
            } else {
                f1 = k.next[f1];
            }
        }
        r
    }
    let n = v.len();
    if n < 2 {
        return;
    }
    let mut k = Links {
        next: (0..=n).map(|i| (i + 1) % (n + 1)).collect(),
        prev: (0..=n).map(|i| (i + n) % (n + 1)).collect(),
    };
    sort(v, &mut k, 0, n, n, &less);
    let mut items: Vec<Option<T>> = v.drain(..).map(Some).collect();
    let mut i = k.next[n];
    while i != n {
        v.push(items[i].take().expect("list node once"));
        i = k.next[i];
    }
}

/// The manager behind a GDR entry: `gdr->GetEntryContext(gdr->GetEntryID(data))` (slots 9, 18), the
/// `this` Init registered as context. Null context: none.
fn gdr_manager<'a>(entry_data: *mut c_void, gdr: &dyn GameDataRegistryInterface) -> Option<&'a CitySituationManager> {
    let ctx = gdr.get_entry_context(gdr.get_entry_id_value(entry_data));
    if ctx.is_null() {
        return None;
    }
    // SAFETY: Init registers `self` (inside its Rc) as the context and Shutdown removes the entry.
    Some(unsafe { &*(ctx as *const CitySituationManager) })
}

fn params(p: Option<&Rc<dyn CommandParameterSetInterface>>) -> &Rc<dyn CommandParameterSetInterface> {
    p.expect("cIGZCommandParameterSet null: the original crashes")
}

impl CitySituationManager {
    /// Constructor: zeroes the fields, creates a default date and a random source seeded with -1, sets csi visible to 1, leaves the list and hash containers empty with max load factor 1.0, sets current status to 4, and sets the seven script refs to -2.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(CitySituationState {
                initialized: 0,
                ref_count: 0,
                csi_visible: 1,
                flag_a19: 0,
                target_tracker_handle: 0,
                current_status: 4,
                target_created_flag: 0,
                success_distance_time_ms: 0.0,
                evade_time_ms: 0.0,
                pursuit_timer_ms: 0.0,
                end_delay: 0.0,
                situation_time: 0.0,
                countdown_ms: 0.0,
                time_limit_seconds: 0.0,
                countdown_pending: 0,
                end_sfx_played: 0,
                covered_cell_count: 0,
                total_cell_count: 0,
                coverage_center_cell: 0,
                script_refs: [-2; 7],
                active_ui_panel_sim_index: 0,
            }),
            current_target_index: Cell::new(0),
            num_targets: Cell::new(0),
            date: RefCell::new(framework::date::JulianDate::from_jday(0)),
            lua: RefCell::new(None),
            random: RefCell::new(framework::random::RandomSuper::new(u32::MAX)),
            active_situation: RefCell::new(None),
            automata_managers: RefCell::new(Vec::new()),
            situation_tracks: RefCell::new(Vec::new()),
            tracked_automata: RefCell::new(UnorderedSet::new()),
            image_win_proc: RefCell::new(None),
            lot_manager: RefCell::new(None),
            my_sim_agent_simulator: RefCell::new(None),
            popup_win: RefCell::new(None),
            dispatch_vehicle_view: RefCell::new(None),
            mission_success_counts: RefCell::new(UnorderedMap::new()),
            active_auto: RefCell::new(None),
            current_target: RefCell::new(None),
            target_selection_effect: RefCell::new(None),
            target_landfill_zone: RefCell::new(None),
            used_targets: RefCell::new(UnorderedSet::new()),
            effect_b58: RefCell::new(None),
            count_down_effect: RefCell::new(None),
            green_arrow_effect: RefCell::new(None),
            coverage_cells: RefCell::new(UnorderedSet::new()),
            coverage_cell_effects: RefCell::new(UnorderedMap::new()),
            active_my_sim: RefCell::new(None),
        })
    }

    /// `this+8` as the MessageTarget2Interface handed to spMS2/ATM/CCM and the automata callbacks.
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4CitySituationManager alive") as TargetRef
    }

    fn this_unknown(&self) -> Rc<dyn Object> {
        self.me.upgrade().expect("cSC4CitySituationManager alive") as Rc<dyn Object>
    }

    /// The number of automata tracked by `tracked_automata`.
    pub fn tracked_automata_count(&self) -> u64 {
        self.tracked_automata.borrow().len() as u64
    }

    /// Script callback returning a mission's success count. The GUID comes from the first input via `GetHexFromVariant`. With a manager and a nonzero GUID, the count is `GetMissionSuccessCount` as u16, else 0. The second output is a u16 variant. Returns true.
    pub fn s_get_success_count(
        entry_data: *mut c_void,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        out: Option<&Rc<dyn CommandParameterSetInterface>>,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let manager = gdr_manager(entry_data, gdr);
        let count: u16 = match params(input).get_parameter(0) {
            None => 0,
            Some(variant) => {
                let guid = crate::automata_scripts::AutomataScriptSystem::get_hex_from_variant(&*variant);
                match manager {
                    Some(m) if guid != 0 => m.get_mission_success_count(guid).trunc::<u16>(),
                    _ => 0,
                }
            }
        };
        params(out).set_parameter(1, &*variant_u16(count));
        true
    }

    /// Script callback that activates a situation. The GUID is read from the first input via `GetHexFromVariant`, and the flag from the second as a bool, defaulting to false if it does not convert. With a manager and a nonzero GUID, a standard message 0xac1045ef is posted with the GUID as data1, the flag as data2 and 0 as data3; the posted flag is false. The second output is a bool variant of whether it was posted. Returns true.
    pub fn s_activate_situation(
        entry_data: *mut c_void,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        out: Option<&Rc<dyn CommandParameterSetInterface>>,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let manager = gdr_manager(entry_data, gdr);
        let input = params(input);
        let guid_variant = input.index(0).expect("cIGZCommandParameterSet[0] null: the original crashes");
        let guid = crate::automata_scripts::AutomataScriptSystem::get_hex_from_variant(&*guid_variant);
        let flag_param = input.index(1).expect("cIGZCommandParameterSet[1] null: the original crashes");
        let mut flag = false;
        flag_param.get_val_bool(&mut flag);
        let posted = if manager.is_some() && guid != 0 {
            ms2()
                .expect("SL::spMS2 null: the original crashes")
                .post(&msg::Sc4ActivateSituation { situation: guid, data2: u32::from(flag), data3: 0 }, false);
            true
        } else {
            false
        };
        params(out).set_parameter(1, &*variant_bool(posted));
        true
    }

    /// Script callback wrapping the current target in a variant as the second output. The manager is not checked for null. Returns true.
    pub fn s_get_current_target(
        entry_data: *mut c_void,
        _input: Option<&Rc<dyn CommandParameterSetInterface>>,
        out: Option<&Rc<dyn CommandParameterSetInterface>>,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let m = gdr_manager(entry_data, gdr).expect("GDR context null: the original crashes");
        let target = m.get_current_target().map(|o| o as Rc<dyn Object>);
        params(out).set_parameter(1, &*variant_unknown(target));
        true
    }

    /// Script callback wrapping the active automaton in a variant as the second output. The manager is not checked for null. Returns true.
    pub fn s_get_active_auto(
        entry_data: *mut c_void,
        _input: Option<&Rc<dyn CommandParameterSetInterface>>,
        out: Option<&Rc<dyn CommandParameterSetInterface>>,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let m = gdr_manager(entry_data, gdr).expect("GDR context null: the original crashes");
        let auto = m.get_active_auto().map(|a| a as Rc<dyn Object>);
        params(out).set_parameter(1, &*variant_unknown(auto));
        true
    }

    /// Returns the current target's name as a string variant: empty when there is no manager, otherwise a copy of `GetCurrentTargetName()`. Returns true.
    pub fn s_get_target_name(
        entry_data: *mut c_void,
        _input: Option<&Rc<dyn CommandParameterSetInterface>>,
        out: Option<&Rc<dyn CommandParameterSetInterface>>,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let manager = gdr_manager(entry_data, gdr);
        let mut l72 = EngineString::new();
        if let Some(m) = manager {
            let l112 = m.get_current_target_name();
            l72 = EngineString::from_str(l112.as_str());
        }
        params(out).set_parameter(1, &*variant_string(&l72));
        true
    }

    /// Shows or hides the CSI. Without a manager the result is true. Otherwise `show` defaults to true and is read from the first input as a bool; the previous visibility is captured, then set to `show`. The second output is a bool variant of that previous value. Returns true.
    pub fn s_show_csi(
        entry_data: *mut c_void,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        out: Option<&Rc<dyn CommandParameterSetInterface>>,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let manager = gdr_manager(entry_data, gdr);
        let previous = match manager {
            None => true,
            Some(m) => {
                let mut show = true;
                let show_param = params(input).index(0).expect("cIGZCommandParameterSet[0] null: the original crashes");
                show_param.get_val_bool(&mut show);
                let visible = m.get_csi_visible();
                m.set_csi_visible(show);
                visible
            }
        };
        params(out).set_parameter(1, &*variant_bool(previous));
        true
    }

    /// Returns the number of targets remaining: 1 without a manager, otherwise `GetNumTargetsRemaining()`, as an int variant. Returns true.
    pub fn s_get_num_targets_remaining(
        entry_data: *mut c_void,
        _input: Option<&Rc<dyn CommandParameterSetInterface>>,
        out: Option<&Rc<dyn CommandParameterSetInterface>>,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let remaining = match gdr_manager(entry_data, gdr) {
            None => 1,
            Some(m) => m.get_num_targets_remaining(),
        };
        params(out).set_parameter(1, &*variant_i32(remaining));
        true
    }

    /// The GDR registrations of Init: AddNode(this, "sitmgr") and the `AddValue`'s, each with its own
    /// SysServPtr<GameDataRegistryInterface> (fetched and released per call, as the original).
    fn register_in_game_data_registry(&self) {
        use ::av_effects::ns_game_data_registry as ns;
        let me = self.this_unknown();
        let ctx = std::ptr::from_ref::<Self>(self) as *mut c_void;
        let gdr = gdr_service();
        ns::add_node_c_city_situation_manager(Some(&me), "sitmgr", None, 0, std::ptr::null_mut(), gdr.as_ref());
        drop(gdr);
        let calls: [(&str, GameDataRegistry_ValueCallFn); 4] = [
            ("get_success_count", Self::s_get_success_count),
            ("activate_situation", Self::s_activate_situation),
            ("get_current_target", Self::s_get_current_target),
            ("get_active_auto", Self::s_get_active_auto),
        ];
        for (name, cb) in calls {
            let gdr = gdr_service();
            ns::add_value_c_city_situation_manager_call(cb as *mut c_void, name, cb, Some(&me), 0, ctx, gdr.as_ref());
        }
        let gdr = gdr_service();
        ns::add_value_c_city_situation_manager_exchange(
            self.num_targets.as_ptr().cast::<c_void>(),
            "num_targets",
            ns::generic_value_exchnage_func_uint32,
            Some(&me),
            2,
            std::ptr::null_mut(),
            gdr.as_ref(),
        );
        drop(gdr);
        let gdr = gdr_service();
        ns::add_value_c_city_situation_manager_exchange(
            self.current_target_index.as_ptr().cast::<c_void>(),
            "cur_target_index",
            ns::generic_value_exchnage_func_uint32,
            Some(&me),
            2,
            std::ptr::null_mut(),
            gdr.as_ref(),
        );
        drop(gdr);
        let calls: [(&str, GameDataRegistry_ValueCallFn); 3] = [
            ("get_target_name", Self::s_get_target_name),
            ("show_CSI", Self::s_show_csi),
            ("num_targets_remaining", Self::s_get_num_targets_remaining),
        ];
        for (name, cb) in calls {
            let gdr = gdr_service();
            ns::add_value_c_city_situation_manager_call(cb as *mut c_void, name, cb, Some(&me), 0, ctx, gdr.as_ref());
        }
    }

    /// Runs once. When debug functionality and the CCM are present, registers the `csitrigger` cheat. Subscribes to the ten notifications and sets the dispatch vehicle view.
    /// Adds this as a tickable at priority 255 and pushes the four automata managers, nulls included. Caches the lot manager, the city's `GetMySimAgentSimulator` (the city is not null-checked) and the Lua state.
    /// Sets up the GDR node and values, runs `HandleTuningParametersChanged` and shows all indicators at level 4 as visible. Each mission GUID in the preferences (zero-terminated) gets a success count of 1. Releases the cached `MySim` and returns true.
    pub fn init_impl(&self) -> bool {
        if self.rd(|s| s.initialized) != 0 {
            return true;
        }
        let app = ctx().sc4();
        if app.get_debug_functionality_enabled()
            && let Some(ccm) = ctx().try_ccm()
        {
            ccm_register_trigger_mission(&ccm, &self.target());
        }
        if let Some(ms2) = ms2() {
            let t = self.target();
            SITUATION_MANAGER_MESSAGES.add(&*ms2, &t);
        }
        if let Some(dm) = ctx().try_dispatch_manager() {
            assign_ref(&self.dispatch_vehicle_view, dm.get_dispatch_vehicle_view());
        }
        if let Some(atm) = sl_atm() {
            atm.add_tickable_object(Some(&self.target()), 255);
        }
        for m in [
            ctx().try_vehicle_manager(),
            ctx().try_aircraft_manager(),
            ctx().try_pedestrian_manager(),
            ctx().try_watercraft_manager(),
        ] {
            self.automata_managers.borrow_mut().push(m);
        }
        assign_ref(&self.lot_manager, ctx().try_lot_manager());
        let city = ctx().city();
        assign_ref(&self.my_sim_agent_simulator, city.get_my_sim_agent_simulator());
        assign_ref(&self.lua, ctx().try_lua());
        self.register_in_game_data_registry();
        self.handle_tuning_parameters_changed();
        if let Some(v) = self.dispatch_vehicle_view.borrow().clone() {
            v.show_all_indicators(TRACKER_CSI, self.rd(|s| s.csi_visible) != 0);
        }
        if let Some(app) = ctx().try_sc4() {
            let prefs = app.get_preferences();
            let ids = preferences_mission_ids(&prefs);
            let mut map = self.mission_success_counts.borrow_mut();
            for id in ids.into_iter().take_while(|&id| id != 0) {
                *map.get_or_insert_with(id, || 0) = 1;
            }
        }
        let old = self.active_my_sim.borrow_mut().take();
        drop(old);
        self.put_initialized(1);
        true
    }

    /// Stops and releases each coverage effect in list order (stop type 1), then clears the map.
    pub fn free_coverage_cells(&self) {
        let effects: Vec<Option<Rc<dyn VisualEffectInterface>>> =
            self.coverage_cell_effects.borrow_mut().iter_mut().map(|(_, v)| v.take()).collect();
        for e in effects {
            let e = e.expect("cISC4VisualEffect null: the original crashes");
            e.stop(VisualEffectTransitionType(1));
            drop(e);
        }
        self.coverage_cell_effects.borrow_mut().clear();
    }

    /// Releases each tracked automaton in creation order, then clears the set.
    pub fn clear_tracked_automata(&self) {
        let items = automata_in_creation_order(&self.tracked_automata.borrow());
        self.tracked_automata.borrow_mut().clear();
        drop(items);
    }

    /// For each track in list order: releases its advice. If there is a dispatch view and the handle is nonzero, untracks the occupant without forcing. Releases the automaton and zeroes the handle. Then clears the list.
    pub fn clear_situation_track_list(&self) {
        let n = self.situation_tracks.borrow().len();
        for i in 0..n {
            let adv = self.situation_tracks.borrow_mut()[i].advice.take();
            drop(adv);
            let tracker = self.situation_tracks.borrow()[i].tracker;
            if let Some(v) = self.dispatch_vehicle_view.borrow().clone()
                && tracker != 0
            {
                v.untrack_occupant(tracker, false);
            }
            let a = self.situation_tracks.borrow_mut()[i].automaton.take();
            drop(a);
            self.situation_tracks.borrow_mut()[i].tracker = 0;
        }
        self.situation_tracks.borrow_mut().clear();
    }

    /// Only valid after Init. Releases the `MySim`, city sim, Lua state, lot manager and three other held references, then frees coverage cells.
    /// Releases each manager and empties the vector. Removes the tickable, releases the dispatch view and removes the ten notifications.
    /// Deactivates the situation, clears tracked automata and the track list, and removes this from the GDR. With debug functionality and the CCM, removes the cheat. Returns true.
    pub fn shutdown_impl(&self) -> bool {
        if self.rd(|s| s.initialized) == 0 {
            return true;
        }
        drop(self.active_my_sim.borrow_mut().take());
        drop(self.my_sim_agent_simulator.borrow_mut().take());
        drop(self.lua.borrow_mut().take());
        drop(self.lot_manager.borrow_mut().take());
        drop(self.effect_b58.borrow_mut().take());
        drop(self.popup_win.borrow_mut().take());
        drop(self.count_down_effect.borrow_mut().take());
        self.free_coverage_cells();
        let n = self.automata_managers.borrow().len();
        for i in 0..n {
            let m = self.automata_managers.borrow_mut()[i].take();
            drop(m);
        }
        self.automata_managers.borrow_mut().clear();
        if let Some(atm) = sl_atm() {
            atm.remove_tickable_object(Some(&self.target()), 255);
        }
        drop(self.dispatch_vehicle_view.borrow_mut().take());
        if let Some(ms2) = ms2() {
            let t = self.target();
            SITUATION_MANAGER_MESSAGES.remove(&*ms2, &t);
        }
        self.deactivate_situation();
        self.clear_tracked_automata();
        self.clear_situation_track_list();
        if let Some(gdr) = gdr_service() {
            let me = self.this_unknown();
            gdr.remove_child_entry(Some(&me));
        }
        let app = ctx().sc4();
        if app.get_debug_functionality_enabled()
            && let Some(ccm) = ctx().try_ccm()
        {
            ccm_unregister_trigger_mission(&ccm, &self.target());
        }
        self.put_initialized(0);
        true
    }

    /// For each group and each manager (count taken once), if the manager can create the group, adds its instances of that group to the set. Returns whether the set is non-empty. A null manager is not checked and would fault.
    pub fn get_instances_of_group(&self, groups: &[u32], set: &mut TrackedAutomata) -> bool {
        let group_count = groups.len().trunc::<u32>();
        if group_count == 0 {
            return !set.is_empty();
        }
        let managers: Vec<Option<Rc<dyn AutomataManagerInterface>>> = self.automata_managers.borrow().clone();
        let manager_count = (managers.len().trunc::<i32>()).cast_unsigned();
        for &group in groups.iter().take(group_count as usize) {
            for manager_idx in 0..manager_count {
                let manager =
                    managers[manager_idx as usize].as_ref().expect("cISC4AutomataManager null: the original crashes");
                if manager.can_create_group(group) {
                    manager.get_instances_of_group(group, set);
                }
            }
        }
        !set.is_empty()
    }

    /// Returns whether the player may drive the automaton. It requires a non-null automaton with flag 2 set and flags 1, 0x8000000 and `0x1000_0000` clear (checked in that order), and `GetBehavior() | 0x20` must not equal 52.
    /// Does not use any manager state, so it can safely be called with `None` (`FindAutomatonForSituation` does this).
    pub fn can_player_drive(a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(a) = a else {
            return false;
        };
        if !a.check_automata_flag(2) {
            return false;
        }
        if a.check_automata_flag(1) {
            return false;
        }
        if a.check_automata_flag(0x0800_0000) {
            return false;
        }
        if a.check_automata_flag(0x1000_0000) {
            return false;
        }
        (a.get_behavior() | 0x20) != 52
    }

    /// Collects the instances of the advice's automaton groups into a local set. Returns the first one in creation order that the player can drive and that is not already tracked, with an added reference. Releases the set on both paths; the vehicle manager release is not null-checked.
    pub fn find_automaton_for_situation(
        &self,
        advice: Option<&Rc<dyn CitySituationAdviceInterface>>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let advice = advice.expect("cISC4CitySituationAdvice null: the original crashes");
        let mut l104: TrackedAutomata = UnorderedSet::new();
        let groups = advice.get_automata_groups();
        self.get_instances_of_group(&groups, &mut l104);
        let mut found = None;
        for candidate in automata_in_creation_order(&l104) {
            if Self::can_player_drive(Some(&candidate))
                && !self.tracked_automata.borrow().contains(&ByAddress(candidate.clone()))
            {
                found = Some(candidate);
                break;
            }
        }
        ctx().vehicle_manager().release_automaton_set(&mut l104);
        drop(l104);
        found
    }

    /// Needs the dispatch vehicle view (not null-checked) and the automaton.
    /// Untrack: a nonzero handle is untracked without forcing and zeroed. A tracked automaton is removed from the set, its callback removed and it is released.
    /// Track: finds the first group template up the chain with a nonzero indicator id; none means nothing happens. The handle is the occupant tracked with that id. An untracked automaton joins the set, gets a callback added and gains a reference.
    pub fn track_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>, handle: &mut u32, track: bool) {
        let view = ctx().dispatch_manager().get_dispatch_vehicle_view();
        let (Some(view), Some(a)) = (view, a) else {
            return;
        };
        let key = ByAddress(a.clone());
        if !track {
            if *handle == 0 {
                return;
            }
            view.untrack_occupant(*handle, false);
            *handle = 0;
            if !self.tracked_automata.borrow().contains(&key) {
                return;
            }
            // __erase_unique: the Rc leaving the set is the Release, done here before RemoveCallback
            // (the caller still holds the automaton, so nothing is destroyed in between).
            self.tracked_automata.borrow_mut().remove(&key);
            a.remove_callback(Some(&self.target_message2()));
            return;
        }
        let mut g = crate::automata::automaton_class(a).get_automata_group_template();
        let group_id = loop {
            let Some(t) = g else {
                return;
            };
            let id = t.value_f0.get().trunc::<u32>();
            if id != 0 {
                break id;
            }
            g = t.parent.borrow().clone();
        };
        let occupant = a.as_occupant();
        *handle = view.track_occupant(occupant.as_ref(), TRACKER_CSI, group_id, None);
        if self.tracked_automata.borrow().contains(&key) {
            return;
        }
        self.tracked_automata.borrow_mut().insert(key);
        a.add_callback(Some(&self.target_message2()));
    }

    /// `this+8` as the av_iface MessageTarget2Interface the automaton callbacks take.
    fn target_message2(&self) -> Rc<dyn MessageTarget2Interface> {
        self.me.upgrade().expect("cSC4CitySituationManager alive") as Rc<dyn MessageTarget2Interface>
    }

    /// Returns nothing. A null advice does nothing. Finds the advice's track by pointer or appends one, then sorts the list (stable, using operator<; implemented as [`list_sort`] with the same comparisons in the same order) and looks it up again.
    /// A track already holding an automaton is left alone. Otherwise, uses `FindAutomatonForSituation`:
    /// - none: for each tracked automaton (set order) relevant to the advice, the first later track holding it with lower priority gives it up along with its handle.
    /// - one: if fewer than `GetMaxCSI()` automata are tracked, it is tracked on the track's handle and stored. Otherwise the first later track with an automaton and lower priority gives it up.
    pub fn handle_situation_triggered(&self, advice: Option<&Rc<dyn CitySituationAdviceInterface>>) {
        let Some(advice) = advice else {
            return;
        };
        let find =
            |l: &Vec<SituationTrack>| l.iter().position(|t| t.advice.as_ref().is_some_and(|x| same_rc(x, advice)));
        let mut idx = find(&self.situation_tracks.borrow());
        if idx.is_none() {
            {
                let mut l = self.situation_tracks.borrow_mut();
                // Inserts the new track at the front of the list.
                l.insert(0, SituationTrack::new(Some(advice)));
                list_sort(&mut l, SituationTrack::less);
            }
            idx = find(&self.situation_tracks.borrow());
        }
        let Some(i) = idx else {
            return;
        };
        if self.situation_tracks.borrow()[i].automaton.is_some() {
            return;
        }
        let l88 = self.find_automaton_for_situation(Some(advice));
        match &l88 {
            None => {
                let tracked = automata_in_creation_order(&self.tracked_automata.borrow());
                'outer: for candidate in &tracked {
                    if !advice.is_automaton_relevant(Some(candidate)) {
                        continue;
                    }
                    let n = self.situation_tracks.borrow().len();
                    for j in i + 1..n {
                        let hit = {
                            let l = self.situation_tracks.borrow();
                            l[j].automaton.as_ref().is_some_and(|x| same_rc(x, candidate)) && l[j].less(&l[i])
                        };
                        if hit {
                            let mut l = self.situation_tracks.borrow_mut();
                            l[i].automaton = Some(candidate.clone());
                            l[i].tracker = l[j].tracker;
                            let old = l[j].automaton.take();
                            l[j].tracker = 0;
                            drop(l);
                            drop(old);
                            break 'outer;
                        }
                    }
                }
            }
            Some(automaton) => {
                let tracked_count = self.tracked_automata_count();
                let max_csi = self.get_max_csi();
                if (tracked_count.trunc::<u32>()) < u32::from(max_csi) {
                    let mut h = self.situation_tracks.borrow()[i].tracker;
                    self.track_automaton(Some(automaton), &mut h, true);
                    let mut l = self.situation_tracks.borrow_mut();
                    l[i].tracker = h;
                    l[i].automaton = Some(automaton.clone());
                } else {
                    let n = self.situation_tracks.borrow().len();
                    for j in i + 1..n {
                        let hit = {
                            let l = self.situation_tracks.borrow();
                            l[j].automaton.is_some() && l[j].less(&l[i])
                        };
                        if hit {
                            let mut l = self.situation_tracks.borrow_mut();
                            l[i].automaton = l[j].automaton.clone();
                            l[i].tracker = l[j].tracker;
                            let old = l[j].automaton.take();
                            l[j].tracker = 0;
                            drop(l);
                            drop(old);
                            break;
                        }
                    }
                }
            }
        }
        drop(l88);
    }

    /// Does nothing without a situation. Otherwise frees coverage cells, clears the active automaton and target, empties the used-targets set and sets status to 4 with zero targets.
    /// Calls InitScriptRefs(null), sends the situation-deactivated message with data 0, zeroes another state field, releases the situation, zeroes the pending field and releases the `MySim`.
    pub fn deactivate_situation(&self) {
        let Some(sit) = self.situation() else {
            return;
        };
        self.free_coverage_cells();
        self.set_active_automaton(None);
        self.set_target(None);
        self.used_targets.borrow_mut().clear();
        self.put_current_status(4);
        self.num_targets.set(0);
        self.init_script_refs(None);
        Self::send_situation_message::<msg::CsmSituationActivated>(&msg::CsmSituationActivated {
            advice: Some(sit.clone()),
            active: 0,
        });
        self.put_countdown_pending(0);
        drop(sit);
        let old = self.active_situation.borrow_mut().take();
        drop(old);
        self.put_target_created_flag(0);
        let old = self.active_my_sim.borrow_mut().take();
        drop(old);
    }
}

// Target search, success checks, animation tick, and occupant/automaton notifications.

/// Holds 0.0.
const K_ZERO: f32 = 0.0;

/// Flash duration for the success checks: d / 250 * 0.3 + 0.2, clamped to the range 0.2 to 0.5. A NaN input stays NaN.
fn flash_duration(d: f32) -> f32 {
    let v = d / 250.0 * 0.3 + 0.2;
    let m = if 0.5 < v { 0.5 } else { v };
    if v < 0.2 { 0.2 } else { m }
}

use framework::cast::*;
use framework::x86::cvttsd2si64;

/// The cells covered by a visual effect, with the effect on each.
type CoverageCellEffects = UnorderedMap<(u16, u16), Option<Rc<dyn VisualEffectInterface>>, HashCellPoint>;
/// A situation track: its advice and its automaton.
type TrackPair = (Option<Rc<dyn CitySituationAdviceInterface>>, Option<Rc<dyn AutomatonInterface>>);

fn opt_same<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => same_rc(x, y),
        (None, None) => true,
        _ => false,
    }
}

/// Activates the Lua context of the cached `MySim` (the one taken from the active UI panel sim).
fn fbe8_slot68(o: &dyn MySimInterface) {
    o.activate_lua_context();
}

/// What `PostMessageToSelf`'s SetVoid1(automaton) stores: the automaton's address (0: none).
fn automaton_address(au: Option<&Rc<dyn AutomatonInterface>>) -> u64 {
    au.map_or(0, |au| Rc::as_ptr(au).cast::<()>() as usize as u64)
}

impl CitySituationManager {
    fn situation(&self) -> Option<Rc<dyn CitySituationAdviceInterface>> {
        self.active_situation.borrow().clone()
    }
    fn sit(&self) -> Rc<dyn CitySituationAdviceInterface> {
        self.situation().expect("activeSituation null: the original crashes")
    }
    fn auto(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.active_auto.borrow().clone()
    }
    fn auto_x(&self) -> Rc<dyn AutomatonInterface> {
        self.auto().expect("activeAuto null: the original crashes")
    }
    /// When the flag is set and there is a target tracker handle, flashes that indicator for `flash_duration(d)`.
    fn flash_csi(&self, d: f32) {
        let v = self.dispatch_vehicle_view.borrow().clone();
        if let Some(v) = v
            && self.rd(|s| s.target_tracker_handle) != 0
        {
            v.flash_indicator(self.rd(|s| s.target_tracker_handle).cast_unsigned(), true, flash_duration(d));
        }
    }
    fn has_csi_view(&self) -> bool {
        self.dispatch_vehicle_view.borrow().is_some() && self.rd(|s| s.target_tracker_handle) != 0
    }
    fn for_each_manager(&self, f: impl Fn(&Rc<dyn AutomataManagerInterface>)) {
        // Iterates by index. The length is re-read after each call, so the list may change during the loop.
        let mut i = 0usize;
        loop {
            let m = {
                let v = self.automata_managers.borrow();
                if i >= v.len() {
                    break;
                }
                v[i].clone()
            };
            f(m.as_ref().expect("cISC4AutomataManager null: the original crashes"));
            i += 1;
        }
    }

    /// Creates a standard message, sets its type, attaches the advice when non-null, sets its data, sends it through the message service (not null-checked) and releases it. Does not use `self`, so it can be called with null.
    /// The message type `M` ([`msg::CsmSituationActivated`], [`msg::M2MissionDone`]) determines how `data` is laid out.
    pub fn send_situation_message<M: MessageId>(msg_data: &M::Data) {
        framework::message2::send::<M>(&*ms2().expect("SL::spMS2 null: the original crashes"), msg_data);
    }

    /// Needs an active situation and automaton. Takes the current target groups and the automaton's position.
    /// If flag 0x20 is set and group 0x193a is among the groups, finds the occupant by group. Otherwise picks by success condition, reading the max target distance and (for the first target) the squared min distance.
    /// - 1 or 3: the first driveable instance in set order whose squared ground-plane distance from the automaton lies within [min², max²] is used. The used-targets check is skipped because its lookup key is always null, so it would never exclude anything. If none is found, picks a random occupant from a bounding box, excluding used targets.
    /// - 2: the automaton as a traffic automaton, then its best neighbor connection, then that occupant.
    /// - 4: calls the target script function with the groups when the script ref is not -2.
    ///   If `set` and a target is found, sets it as the target. Returns the target.
    pub fn find_target(&self, set: bool) -> Option<Rc<dyn OccupantInterface>> {
        let (Some(sit), Some(auto)) = (self.situation(), self.auto()) else {
            return None;
        };
        let mut groups: Vec<u32> = Vec::new();
        self.get_current_target_groups(&mut groups);
        let mut pos = [K_ZERO; 3];
        let mut tmp = [K_ZERO; 3];
        auto.get_position(&mut pos);
        let mut found: Option<Rc<dyn OccupantInterface>> = None;
        if sit.check_situation_flag(0x20) && groups.contains(&0x193a) {
            found = self.find_occupant_by_group(0x193a);
        }
        if found.is_none() {
            let sit = self.sit();
            let max_d = sit.get_max_target_distance();
            let min_d2 = if self.current_target_index.get() == 0 {
                let m = sit.get_min_target_distance();
                m * m
            } else {
                0.0
            };
            match sit.get_success_condition() {
                1 | 3 => {
                    let mut l248: TrackedAutomata = UnorderedSet::new();
                    self.get_instances_of_group(&groups, &mut l248);
                    if !l248.is_empty() {
                        let max_d2 = max_d * max_d;
                        let cands = automata_in_creation_order(&l248);
                        for a in &cands {
                            if Self::can_player_drive(Some(a)) {
                                a.get_position(&mut tmp);
                                tmp[1] = pos[1];
                                let d2 = GeometryUtilities::length_of_line_squared(&tmp, &pos);
                                if d2 >= min_d2 && max_d2 >= d2 {
                                    found = a.as_occupant();
                                }
                            }
                            if found.is_some() {
                                break;
                            }
                        }
                    }
                    ctx().vehicle_manager().release_automaton_set(&mut l248);
                    if found.is_none() {
                        let om = ctx().occupant_manager();
                        let mut occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                        let (x, z, r) = (pos[0], pos[2], max_d);
                        let lo = [x - r, f32::from_bits(0xff7f_ffff), z - r];
                        let hi = [r + x, f32::from_bits(0x7f7f_ffff), r + z];
                        let filter = OccupantFilterByGroupAndDistance::new(
                            OccupantGroupOccupantFilter::new(0),
                            0.0,
                            [K_ZERO; 3],
                        );
                        filter.base.set_group_id_vector(&groups);
                        filter.put_center(pos);
                        filter.put_distance_squared(min_d2);
                        let fd: Rc<dyn OccupantFilterInterface> = filter.clone();
                        if om.get_occupants_by_b_box_filter(&mut occs, Some(&lo), Some(&hi), Some(&fd), u32::MAX)
                            && !occs.is_empty()
                        {
                            {
                                let fb10 = self.used_targets.borrow();
                                occs.retain(|o| !fb10.contains(&ByAddress(o.clone())));
                            }
                            found = self.choose_random_occupant(&mut occs);
                        }
                        om.release_occupant_list(&mut occs);
                        drop(fd);
                        drop(filter);
                        occs.clear();
                    }
                    drop(l248);
                }
                2 => {
                    if let Some(ta) = crate::automata::automaton_class_of(&auto).and_then(|c| c.as_traffic_automaton())
                        && let Some(nc) = crate::traffic_automata::TrafficAutomaton::find_best_neighbor_connection(&*ta)
                    {
                        found = nc.as_occupant();
                    }
                }
                4 => {
                    let f = self.rd(|s| s.script_refs)[3];
                    if f != -2 {
                        found = self.call_target_script_function(f, &groups);
                    }
                }
                _ => {}
            }
        }
        if set && found.is_some() {
            self.set_target(found.as_ref());
        }
        found
    }

    /// If the situation has a target sequence and the sequence index is below its length, advances the index and finds a target. If found, starts the automaton's sound effect.
    /// Then always sends the situation-target message with the index. Returns whether a target was found.
    pub fn choose_next_target(&self) -> bool {
        let Some(sit) = self.situation() else {
            return false;
        };
        if !sit.has_target_sequence() {
            return false;
        }
        let cell_count = sit.get_target_sequence().len().trunc::<u32>();
        let next_index = self.current_target_index.get().wrapping_add(1);
        self.current_target_index.set(next_index);
        if next_index >= cell_count {
            return false;
        }
        let found = self.find_target(true);
        if found.is_some() {
            self.auto_x().start_sfx(0x2c22_d924);
        }
        Self::send_situation_message::<msg::M2MissionDone>(&msg::M2MissionDone {
            advice: self.situation(),
            targets: self.current_target_index.get(),
        });
        found.is_some()
    }

    /// Computes the distance to the target minus the active radius and flashes the CSI.
    /// When d is greater than the success distance, adds dt to the elapsed time. With status 1, or once elapsed * 0.001 reaches the success timeout (read first), moves to the next target: status 1 if none, else 3.
    /// Otherwise resets the elapsed time, and with status 1 requests the next target. Calls `HandleStatusChanged` and returns the status.
    pub fn check_reach_target_success(&self, dt: f32) -> i32 {
        let mut status = self.rd(|s| s.current_status);
        let dist = self.get_distance_to_target(false);
        let radius = self.sit().get_active_radius();
        let gap = dist - radius;
        self.flash_csi(gap);
        let success_dist = self.sit().get_success_distance();
        if success_dist > gap {
            let new_time = dt + self.rd(|s| s.success_distance_time_ms);
            self.put_success_distance_time_ms(new_time);
            let timeout = self.sit().get_success_timeout();
            if status == 1 || new_time * 0.001 >= timeout {
                status = (i32::from(self.choose_next_target()) << 1) + 1;
            }
        } else {
            self.put_success_distance_time_ms(0.0);
            if status == 1 {
                status = (i32::from(self.choose_next_target()) << 1) + 1;
            }
        }
        self.handle_status_changed(status);
        status
    }

    /// Flashes the CSI. With the active position, the neighbor sim and the city: a cell 2 or more away from every edge changes nothing.
    /// Otherwise the point 32 m ahead (by orientation), if outside the city (0 to 16 × count), has escaped. With automaton flag 0x2000 the status becomes 1. Otherwise any neighbor connection cell at squared distance < 5 (unsigned) gives 1. Calls `HandleStatusChanged`.
    pub fn check_escape_city_success(&self, _dt: f32) -> i32 {
        let mut status = self.rd(|s| s.current_status);
        let mut l64 = [K_ZERO; 3];
        if self.has_csi_view() {
            let d = self.get_distance_to_target(false);
            self.flash_csi(d);
        }
        if self.get_active_position(&mut l64)
            && let (Some(neighbors), Some(city)) = (ctx().try_neighbors_sim(), ctx().try_city())
        {
            let cells_x = city.cell_count_x();
            let cells_z = city.cell_count_z();
            let (mut l84, mut lfc) = (0i32, 0i32);
            city.position_to_cell(l64[0], l64[2], &mut l84, &mut lfc);
            let inside = l84 >= 2
                && lfc >= 2
                && l84 < city.cell_count_x().wrapping_sub(2)
                && lfc < city.cell_count_z().wrapping_sub(2);
            if !inside {
                let l76_4 = (cells_z << 4).to_f32_lossy();
                let mut l136 = [K_ZERO; 3];
                self.auto_x().get_orientation(&mut l136);
                let ahead_z = l136[2] * 32.0 + l64[2];
                let escape = if ahead_z > l76_4 {
                    true
                } else {
                    let max_x = (cells_x << 4).to_f32_lossy();
                    let ahead_x = 32.0 * l136[0] + l64[0];
                    ahead_x > max_x || 0.0 > ahead_x || 0.0 > ahead_z
                };
                if escape {
                    if self.auto_x().check_automata_flag(0x2000) {
                        status = 1;
                    } else {
                        let mut l120: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
                        neighbors.get_all_connections(&mut l120);
                        for c in &l120 {
                            let (mut l80, mut l76_0) = (0i32, 0i32);
                            c.get_connection_cell(&mut l80, &mut l76_0);
                            let dx = (l80.cast_unsigned()).wrapping_sub(l84.cast_unsigned());
                            let dx_sq = dx.wrapping_mul(dx);
                            let dz = (l76_0.cast_unsigned()).wrapping_sub(lfc.cast_unsigned());
                            if dz.wrapping_mul(dz).wrapping_add(dx_sq) < 5 {
                                status = 1;
                            }
                        }
                        l120.clear();
                    }
                }
            }
        }
        self.handle_status_changed(status);
        status
    }

    /// Returns the point itself when it is in the target-cell set. Otherwise returns the cell with the smallest dx² + dz², first in set order winning.
    /// The differences are taken as unsigned shorts (negatives wrap) and the sum as a wrapping int. This quirk is kept on purpose.
    pub fn find_closest_target_cell(&self, p: (u16, u16), out: &mut (u16, u16)) -> bool {
        let set = self.coverage_cells.borrow();
        if set.contains(&p) {
            *out = p;
            return true;
        }
        let mut found = false;
        let mut best_dist = i32::MAX;
        for c in set.iter() {
            let dx = i32::from(c.0.wrapping_sub(p.0));
            let dz = i32::from(c.1.wrapping_sub(p.1));
            let dist_sq = dx.wrapping_mul(dx).wrapping_add(dz.wrapping_mul(dz));
            if dist_sq < best_dist {
                *out = *c;
                best_dist = dist_sq;
                found = true;
            }
        }
        found
    }

    /// If cells remain and `find_closest_target_cell` succeeds, uses the center of the coverage target cell (not the closest cell returned). At ground or water height (depth > 0: depth + altitude), it becomes the target's position.
    /// If there is no target, creates a new prop occupant automata controller at that position and sets it as the target.
    pub fn update_coverage_target(&self) {
        if self.coverage_cells.borrow().is_empty() {
            return;
        }
        let cur = self.rd(|s| s.coverage_center_cell);
        let p = ((cur & 0xffff) as u16, (cur >> 16) as u16);
        let mut l48 = (0u16, 0u16);
        if !self.find_closest_target_cell(p, &mut l48) {
            return;
        }
        let (x, z) = (i32::from(p.0), i32::from(p.1));
        let mut l40 = [K_ZERO; 3];
        {
            let (mut px, mut pz) = (K_ZERO, K_ZERO);
            ctx().city().cell_center_to_position(x, z, &mut px, &mut pz);
            l40[0] = px;
            l40[2] = pz;
        }
        let water_depth = ctx().surface_water().get_water_depth_for_cell(x, z);
        let altitude = ctx().terrain().get_altitude(l40[0], l40[2]);
        let water_top = water_depth + altitude;
        l40[1] = if 0.0 < water_depth { water_top } else { altitude };
        let t = self.current_target.borrow().clone();
        if let Some(t) = t {
            t.set_position(&l40);
            return;
        }
        // Creates a new automata controller prop occupant, adds a reference, sets its position and uses its occupant interface as the target.
        // Then drops the local reference; the target keeps its own.
        let c = ::av_lib::prop_occupant::AutomataControllerObject::new();
        c.controller.set_position(&l40);
        let occ: Rc<dyn OccupantInterface> = c;
        self.set_target(Some(&occ));
    }

    /// Flashes the CSI. With the active position, every cell in the square of the active radius (corners converted to cells; z outer, x inner, inclusive) still in the coverage set is covered.
    /// Each covered cell's coverage effect (if present) is stopped and released. Then `mission_selection_[water_]yellow_shrink` is started with float params {x, z, x+1, z+1}, the type check (6 = water) happens before the null check, the cell leaves the set and the covered count grows.
    /// The goal is the coverage success count (or the stored count), and the success percentage is queried but unused. Below the goal, calls `UpdateCoverageTarget`; otherwise status 1.
    pub fn check_cell_coverage_success(&self, _dt: f32) -> i32 {
        let mut status = self.rd(|s| s.current_status);
        if self.has_csi_view() {
            let d = self.get_distance_to_target(false);
            self.flash_csi(d);
        }
        let mut l120 = [K_ZERO; 3];
        let r = self.sit().get_active_radius();
        if self.get_active_position(&mut l120) {
            let city = ctx().city();
            let (mut x0, mut z0, mut x1, mut z1) = (0i32, 0i32, 0i32, 0i32);
            city.position_to_cell(l120[0] - r, l120[2] - r, &mut x0, &mut z0);
            city.position_to_cell(l120[0] + r, l120[2] + r, &mut x1, &mut z1);
            let mut z = z0;
            if z0 <= z1 {
                loop {
                    let mut x = x0;
                    if x <= x1 {
                        loop {
                            let key = (x.trunc::<u16>(), z.trunc::<u16>());
                            let hit = self.coverage_cells.borrow().contains(&key);
                            if hit {
                                let has = self.coverage_cell_effects.borrow_mut().get_mut(&key).is_some();
                                if has {
                                    let old = self
                                        .coverage_cell_effects
                                        .borrow_mut()
                                        .get_mut(&key)
                                        .and_then(std::option::Option::take);
                                    old.as_ref()
                                        .expect("cISC4VisualEffect null: the original crashes")
                                        .stop(VisualEffectTransitionType(1));
                                    drop(old);
                                    let em = ctx().try_effects_manager();
                                    let ct = self.sit().get_coverage_type();
                                    if let Some(em) = em {
                                        let name = if ct == 6 {
                                            "mission_selection_water_yellow_shrink"
                                        } else {
                                            "mission_selection_yellow_shrink"
                                        };
                                        let mut ne: Option<Rc<dyn VisualEffectInterface>> = None;
                                        let ok = em.create_visual_effect_by_name(name, &mut ne);
                                        if let Some(e) = self.coverage_cell_effects.borrow_mut().get_mut(&key) {
                                            *e = ne.clone();
                                        }
                                        if ok {
                                            let e = ne.expect("CreateVisualEffect true without an effect");
                                            let (cx, cz) = (i32::from(key.0), i32::from(key.1));
                                            let l72 = [
                                                cx.to_f32_lossy(),
                                                cz.to_f32_lossy(),
                                                cx.wrapping_add(1).to_f32_lossy(),
                                                cz.wrapping_add(1).to_f32_lossy(),
                                            ];
                                            e.set_float_params(VisualEffectParamType(12), &l72);
                                            e.start(VisualEffectTransitionType(0));
                                        }
                                    }
                                }
                                self.coverage_cells.borrow_mut().remove(&key);
                                self.put_covered_cell_count(self.rd(|s| s.covered_cell_count).wrapping_add(1));
                            }
                            let more = x < x1;
                            x = x.wrapping_add(1);
                            if !more {
                                break;
                            }
                        }
                    }
                    let more = z < z1;
                    z = z.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let s = self.sit();
            let mut more_cells = s.get_coverage_success_count().cast_unsigned();
            if more_cells == 0 {
                more_cells = self.rd(|s| s.total_cell_count);
            }
            s.get_coverage_success_pct();
            if self.rd(|s| s.covered_cell_count) < more_cells {
                self.update_coverage_target();
            } else {
                status = 1;
            }
        }
        self.handle_status_changed(status);
        status
    }

    /// Returns 4 without an active situation or automaton. Otherwise reads the status and runs `CheckEvadeListSuccess` with flag 2.
    /// If still in progress (3) with no script ref, dispatches by success condition: 1 (with target) reach-target check, 5 cell-coverage check, 2 escape-city check.
    /// With the script ref and a Lua state: if flag 0x20 and the `MySim` are present, activates its Lua context. Gets the top, gets the ref and when it is a function, pushes the script table ref and calls it protected (1 arg, 1 result). A number result becomes the status. Restores the top.
    /// If still in progress, adds dt * 0.001 to the elapsed time. Once the time limit is reached, the status becomes 2 (`HandleStatusChanged` runs once more).
    /// Calls `HandleStatusChanged` and returns the status.
    pub fn check_for_success(&self, dt: f32) -> i32 {
        let mut status;
        let sit = self.situation();
        if let (Some(sit), true) = (sit, self.active_auto.borrow().is_some()) {
            status = self.rd(|s| s.current_status);
            if sit.check_situation_flag(2) {
                status = self.check_evade_list_success(dt);
            }
            if status == 3 && self.rd(|s| s.script_refs)[2] == -2 {
                match self.sit().get_success_condition() {
                    1 => {
                        if self.current_target.borrow().is_some() {
                            status = self.check_reach_target_success(dt);
                        }
                    }
                    5 => status = self.check_cell_coverage_success(dt),
                    2 => status = self.check_escape_city_success(dt),
                    _ => {}
                }
            }
            if self.rd(|s| s.script_refs)[2] != -2 {
                let lua = self.lua.borrow().clone();
                if let Some(lua) = lua {
                    if self.sit().check_situation_flag(32) {
                        let w = self.active_my_sim.borrow().clone();
                        if let Some(w) = w {
                            fbe8_slot68(&*w);
                        }
                    }
                    let top = lua.get_top();
                    lua.get_ref(self.rd(|s| s.script_refs)[2]);
                    if lua.is_function(-1) {
                        lua.get_ref(self.sit().get_script_table_ref());
                        lua.call_protected(1, 1);
                        if lua.is_number(-1) {
                            status = cvttsd2si64(lua.to_number(-1)).trunc::<i32>();
                        }
                    }
                    lua.set_top(top);
                }
            }
        } else {
            status = 4;
        }
        if status == 3 {
            let new_time = dt * 0.001 + self.rd(|s| s.situation_time);
            self.put_situation_time(new_time);
            let limit = self.rd(|s| s.time_limit_seconds);
            if limit >= 1.0 && self.rd(|s| s.situation_time) >= limit {
                status = if self.active_situation.borrow().is_none() { self.rd(|s| s.current_status) } else { 2 };
                self.handle_status_changed(status);
            }
        }
        self.handle_status_changed(status);
        status
    }

    /// When the situation has an evade list and there is an active automaton, every 5000 ms the chased automaton is chased by each manager that can create each evade group.
    /// The chased automaton is the target's automaton if flag 0x80 is set, otherwise the active one. The chase distance is the max target distance or, if that is under 16, half the city's width in meters.
    pub fn update_pursuit(&self, dt: f32) {
        let (Some(sit), Some(_)) = (self.situation(), self.auto()) else {
            return;
        };
        if !sit.has_evade_list() {
            return;
        }
        let new_timer = dt + self.rd(|s| s.pursuit_timer_ms);
        self.put_pursuit_timer_ms(new_timer);
        if !(new_timer >= 5000.0) {
            return;
        }
        self.put_pursuit_timer_ms(0.0);
        let chased = if sit.check_situation_flag(128) { self.get_target_as_automaton() } else { self.auto() };
        let Some(chased) = chased else {
            return;
        };
        let evade_groups = sit.get_evade_list();
        let max_target_dist = sit.get_max_target_distance();
        let max_dist = if max_target_dist < 16.0 {
            (ctx().city().cell_count_x() << 4).to_f32_lossy() * 0.5
        } else {
            max_target_dist
        };
        let managers = self.automata_managers.borrow().clone();
        for m in &managers {
            let m = m.clone();
            for &g in &evade_groups {
                let mm = m.as_ref().expect("cISC4AutomataManager null: the original crashes");
                if mm.can_create_group(g) {
                    mm.chase_automaton_by_group(g, max_dist, Some(&chased), true);
                }
            }
        }
    }

    /// Always returns true.
    /// - Countdown pending: pauses every manager and sets the countdown to 4000 ms. Stops and releases the old countdown effect. When the effects manager and the driven automaton exist, starts a `count_down` effect at its position (identity transform, scale 1, flags 1/1).
    /// - Counting down: subtracts dt. At zero or below, releases the effect and resumes every manager.
    /// - Otherwise, with a situation and a positive timer: subtracts 0.001 * dt. At zero or below, handles situation success (status 1) or failure (2), then posts a self message for the situation.
    ///   Releases a held reference once it is no longer started. If none of the above applied and a situation is running: with a time limit of at least 30 s, plays the warning sound once when 30 s remain, then runs CheckForSuccess(dt), `HandleStatusChanged` and UpdatePursuit(dt).
    pub fn do_animation_tick(&self, dt: f32) -> bool {
        let bl: bool;
        if self.rd(|s| s.countdown_pending) != 0 {
            self.for_each_manager(|m| m.pause());
            self.put_countdown_pending(0);
            self.put_countdown_ms(4000.0);
            let old = self.count_down_effect.borrow().clone();
            if let Some(e) = old {
                e.stop(VisualEffectTransitionType(0));
                let o = self.count_down_effect.borrow_mut().take();
                drop(o);
            }
            // With no player-drive view (the mission was cancelled meanwhile) there is nothing to count down over.
            let view = crate::automata::player_drive_view();
            if let Some(em) = ctx().try_effects_manager()
                && let Some(view) = view
            {
                if let Some(rbx) = view.driven_automaton() {
                    let o = self.count_down_effect.borrow_mut().take();
                    drop(o);
                    let mut ne: Option<Rc<dyn VisualEffectInterface>> = None;
                    let ok = em.create_visual_effect_by_name("count_down", &mut ne);
                    *self.count_down_effect.borrow_mut() = ne.clone();
                    if ok {
                        let mut p = [K_ZERO; 3];
                        rbx.get_position(&mut p);
                        let v = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
                        let t = Transform {
                            generation: 1,
                            flags: 1,
                            rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
                            trans_scale: [p[0], p[1], p[2], 1.0],
                        };
                        let e = ne.expect("CreateVisualEffect true without an effect");
                        e.set_effect_transform(&t);
                        e.start(VisualEffectTransitionType(0));
                    }
                }
            }
            bl = true;
        } else {
            let c = self.rd(|s| s.countdown_ms);
            if c > 0.0 {
                let n = c - dt;
                self.put_countdown_ms(n);
                // ucomiss + jb: also taken on NaN.
                if n <= 0.0 {
                    let o = self.count_down_effect.borrow_mut().take();
                    drop(o);
                    self.for_each_manager(|m| m.resume());
                    bl = false;
                } else {
                    bl = true;
                }
            } else if self.active_situation.borrow().is_none() {
                bl = false;
            } else {
                let c = self.rd(|s| s.end_delay);
                if c > 0.0 {
                    let n = c + -0.001 * dt;
                    self.put_end_delay(n);
                    if n <= 0.0 {
                        let s = self.situation();
                        match self.rd(|s| s.current_status) {
                            1 => self.handle_situation_success(s.as_ref()),
                            2 => self.handle_situation_failure(s.as_ref()),
                            _ => {}
                        }
                        self.post_message_to_self::<msg::CsmSituationInitiated>(&msg::CsmSituationInitiated {
                            advice: self.situation(),
                            automaton_ptr: 0,
                        });
                        bl = true;
                    } else {
                        bl = true;
                    }
                } else {
                    bl = false;
                }
            }
        }
        let e = self.effect_b58.borrow().clone();
        if let Some(e) = e
            && !e.is_started()
        {
            let o = self.effect_b58.borrow_mut().take();
            drop(o);
        }
        if self.active_situation.borrow().is_none() || bl {
            return true;
        }
        let v = CitySituationManagerInterface::get_current_time_limit_seconds(self);
        if v >= 30.0 && self.rd(|s| s.end_sfx_played) == 0 && self.rd(|s| s.situation_time) >= v + -30.0 {
            self.auto_x().start_sfx(0x6c32_871f);
            self.put_end_sfx_played(1);
        }
        let r = self.check_for_success(dt);
        self.handle_status_changed(r);
        self.update_pursuit(dt);
        true
    }

    /// For a player-drivable automaton, walks the tracks in list order. If it is already tracked, stops. Stops once the count of tracks holding automata reaches `GetMaxCSI`.
    /// The first empty track whose advice finds it relevant takes it. An untracked automaton is tracked on that track's handle. A tracked one is moved from the first later track holding it with lower priority, along with its handle (none: nothing).
    pub fn handle_insert_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) {
        if !Self::can_player_drive(a) {
            return;
        }
        let a = a.expect("CanPlayerDrive(null) is false");
        let was_tracked = self.tracked_automata.borrow().contains(&ByAddress(a.clone()));
        let max_csi = u32::from(CitySituationManagerInterface::get_max_csi(self));
        let mut auto_count = 0u32;
        let n = self.situation_tracks.borrow().len();
        for i in 0..n {
            let (cur, adv) = {
                let l = self.situation_tracks.borrow();
                (l[i].automaton.clone(), l[i].advice.clone())
            };
            if let Some(c) = &cur {
                if same_rc(c, a) {
                    return;
                }
                auto_count += 1;
                if auto_count >= max_csi {
                    return;
                }
                continue;
            }
            let adv = adv.expect("tSituationTrack advice null: the original crashes");
            if !adv.is_automaton_relevant(Some(a)) {
                continue;
            }
            if !was_tracked {
                let mut h = self.situation_tracks.borrow()[i].tracker;
                self.track_automaton(Some(a), &mut h, true);
                let mut l = self.situation_tracks.borrow_mut();
                l[i].tracker = h;
                l[i].automaton = Some(a.clone());
                return;
            }
            let j = {
                let l = self.situation_tracks.borrow();
                (i + 1..l.len()).find(|&j| l[j].automaton.as_ref().is_some_and(|x| same_rc(x, a)) && l[j].less(&l[i]))
            };
            let Some(j) = j else {
                return;
            };
            let mut l = self.situation_tracks.borrow_mut();
            l[i].automaton = Some(a.clone());
            l[i].tracker = l[j].tracker;
            let old = l[j].automaton.take();
            l[j].tracker = 0;
            drop(l);
            drop(old);
            return;
        }
    }

    /// A non-null occupant lacking property 0x029244db that is an automaton is passed to `handle_insert_automaton`.
    pub fn handle_insert_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) {
        let Some(occ) = occ else {
            return;
        };
        let ph = occ.as_property_holder().expect("AsPropertyHolder null: the original crashes");
        if ph.has_property(0x0292_44db) {
            return;
        }
        if let Some(a) = occ.as_automaton() {
            self.handle_insert_automaton(Some(&a));
        }
    }

    /// A tracked automaton leaves the first track holding it: the track untracks its handle and the automaton is released. That track's advice is then triggered again.
    /// Returns false for null or untracked; otherwise true (callers ignore it).
    pub fn handle_remove_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(a) = a else {
            return false;
        };
        if !self.tracked_automata.borrow().contains(&ByAddress(a.clone())) {
            return false;
        }
        let n = self.situation_tracks.borrow().len();
        for i in 0..n {
            let hit = self.situation_tracks.borrow()[i].automaton.as_ref().is_some_and(|x| same_rc(x, a));
            if hit {
                let mut h = self.situation_tracks.borrow()[i].tracker;
                self.track_automaton(Some(a), &mut h, false);
                let (old, adv) = {
                    let mut l = self.situation_tracks.borrow_mut();
                    l[i].tracker = h;
                    (l[i].automaton.take(), l[i].advice.clone())
                };
                drop(old);
                let Some(adv) = adv else {
                    return false;
                };
                self.handle_situation_triggered(Some(&adv));
                return true;
            }
        }
        true
    }

    /// Without the script ref: condition 1 fails (status 2) and condition 3 moves to the next target (none: status 1).
    /// With the script ref and a target in group 0x5005 or 0x5006, finds a target. If none is found, clears the target. Calls `HandleStatusChanged` and returns the status.
    pub fn handle_target_removed(&self) -> i32 {
        let mut status = self.rd(|s| s.current_status);
        if self.rd(|s| s.script_refs)[2] == -2 {
            let condition = self.sit().get_success_condition();
            if condition == 1 {
                status = 2;
            } else if condition == 3 && !self.choose_next_target() {
                status = 1;
            }
        } else {
            let t = self.current_target.borrow().clone();
            if let Some(t) = t {
                if !t.is_occupant_group(0x5005) && !t.is_occupant_group(0x5006) {
                    self.handle_status_changed(status);
                    return status;
                }
                if self.find_target(true).is_none() {
                    self.set_target(None);
                }
            }
        }
        self.handle_status_changed(status);
        status
    }

    /// With a situation in progress: if the target leaves, runs `handle_target_removed`. If the active automaton's occupant leaves, the situation fails (status 2). Calls `HandleStatusChanged`.
    /// An automaton goes to `handle_remove_automaton`. Always returns false.
    pub fn handle_remove_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occ else {
            return false;
        };
        if self.active_situation.borrow().is_some() {
            let mut status = self.rd(|s| s.current_status);
            let is_target = self.current_target.borrow().as_ref().is_some_and(|t| same_rc(t, occ));
            if status == 3 && is_target {
                status = self.handle_target_removed();
            }
            if let Some(au) = self.auto() {
                let occupant = au.as_occupant();
                if status == 3 && occupant.as_ref().is_some_and(|o| same_rc(o, occ)) {
                    let prev_status = self.rd(|s| s.current_status);
                    let failed_status = if prev_status == 3 { 2 } else { prev_status };
                    status = if self.active_situation.borrow().is_none() { prev_status } else { failed_status };
                    self.handle_status_changed(status);
                }
            }
            self.handle_status_changed(status);
        }
        if let Some(a) = occ.as_automaton() {
            self.handle_remove_automaton(Some(&a));
        }
        false
    }

    /// With a situation, when the active automaton or the target's automaton moves, runs CheckForSuccess(0) and then `HandleStatusChanged`.
    pub fn handle_automaton_moved(&self, a: Option<&Rc<dyn AutomatonInterface>>) {
        if self.active_situation.borrow().is_none() {
            return;
        }
        if !opt_same(self.auto().as_ref(), a) {
            let occupant = a.expect("cISC4Automaton null: the original crashes").as_occupant();
            let target = self.current_target.borrow().clone();
            if !opt_same(target.as_ref(), occupant.as_ref()) {
                return;
            }
        }
        let status = self.check_for_success(0.0);
        self.handle_status_changed(status);
    }

    /// Handles an automaton being disabled. Sets automata flag `0x1000_0000`, then:
    /// - With a situation: if the active automaton was disabled, the situation fails (code 2). If the target's automaton was disabled, conditions other than 1 and 3 fail and move to the next target (none left: 1).
    /// - Then calls `HandleStatusChanged`.
    ///   A tracked automaton is passed to `HandleRemoveAutomaton` and its result is returned; an untracked one returns false.
    pub fn handle_automaton_disabled(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        if let Some(a) = a {
            a.set_automata_flag(0x1000_0000, true);
        }
        if self.active_situation.borrow().is_some() {
            let status = if opt_same(self.auto().as_ref(), a) {
                2
            } else {
                let mut status = self.rd(|s| s.current_status);
                let occupant = a.expect("cISC4Automaton null: the original crashes").as_occupant();
                let tgt = self.current_target.borrow().clone();
                if opt_same(occupant.as_ref(), tgt.as_ref()) {
                    let condition = self.sit().get_success_condition();
                    if condition != 1 && condition != 3 {
                        status = 2;
                    } else if !self.choose_next_target() {
                        status = 1;
                    }
                }
                status
            };
            self.handle_status_changed(status);
        }
        let Some(a) = a else {
            return false;
        };
        if !self.tracked_automata.borrow().contains(&ByAddress(a.clone())) {
            return false;
        }
        self.handle_remove_automaton(Some(a))
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-02c: the active automaton, the situation's script refs, the player-drive automaton and the
// lot/network coverage cells, ShowSituationPopup. SetupDialog is still a todo! (the HTML window
// WinHTML 0x4a11fd4a has no port in av_win).
// ---------------------------------------------------------------------------------------------

/// Tile info from the traffic network map, as the [`TrafficTileInfo`] trait.
fn csm_tile_info(t: &Rc<TrafficNetworkMap_TileInfo>) -> Rc<dyn crate::traffic_automata::TrafficTileInfo> {
    t.clone()
}

/// The seven script function names, in the order `InitScriptRefs` loads them. One static string per name.
pub static SITUATION_SCRIPT_FUNCS: [&str; 7] =
    ["on_success", "on_failure", "check_success", "find_target", "create_target", "init", "get_time_limit"];
/// The global table `InitScriptRefs` falls back to for `get_time_limit`. The field name is the same as `SITUATION_SCRIPT_FUNCS[6]`.
pub static BASE_SITUATION_TABLE: &str = "base_citysituation_advice";

impl CitySituationManager {
    /// Does nothing if the automaton is already the active one. Otherwise the previous automaton's callback is removed and the new one becomes active, holding its own reference and releasing the old one. A non-null automaton gets flag 0x4000 set, has its callback added, and is registered in the in-game data registry.
    pub fn set_active_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) {
        let a2 = a.cloned();
        let cur = self.active_auto.borrow().clone();
        if opt_same(cur.as_ref(), a2.as_ref()) {
            return;
        }
        let prev = match cur {
            None => None,
            Some(old) => {
                old.remove_callback(Some(&self.target_message2()));
                self.active_auto.borrow().clone()
            }
        };
        let a2 = if opt_same(prev.as_ref(), a2.as_ref()) {
            prev
        } else {
            let old = self.active_auto.replace(a2);
            drop(old);
            if prev.is_some() {
                drop(prev);
                self.active_auto.borrow().clone()
            } else {
                self.active_auto.borrow().clone()
            }
        };
        let Some(a2) = a2 else { return };
        a2.set_automata_flag(0x4000, true);
        let active = self.active_auto.borrow().clone().expect("activeAuto");
        active.add_callback(Some(&self.target_message2()));
        let registered = self.active_auto.borrow().clone().expect("activeAuto");
        registered.register_in_game_data_registry();
    }

    /// Looks up `name` in the Lua table at index `table`. If the field is a function, it is stored as a registry reference in `r`. Anything else stays on the stack for the caller to pop, and `r` is left unchanged. The Lua state is not checked for null, so a null state crashes. No return value.
    pub fn init_script_func_ref(&self, name: &str, table: i32, r: &mut i32) {
        let lua = self.lua.borrow().clone().expect("+0x40 cISCLua null: the original crashes");
        if !::av_lib::lua_help::LuaHelp::get_field(&*lua, name, table) {
            return;
        }
        if !lua.is_function(-1) {
            return;
        }
        *r = lua.ref_(1);
    }

    fn set_script_ref(&self, i: usize, v: i32) {
        let mut a = self.rd(|s| s.script_refs);
        a[i] = v;
        self.put_script_refs(a);
    }

    /// With an advice and a Lua state: records the stack top, reads the advice's script table reference, and if that is a table, loads the seven script function refs in `SITUATION_SCRIPT_FUNCS` order. A `get_time_limit` still at -2 (`LUA_NOREF`) is taken from the global table `base_citysituation_advice`, and a non-function there is popped. Then the stack top is restored.
    /// Without an advice, each ref that is not -2 is unreferenced (when there is a Lua state), and all of them are set to -2.
    pub fn init_script_refs(&self, advice: Option<&Rc<dyn CitySituationAdviceInterface>>) {
        use ::av_lib::lua_help::LuaHelp;
        if let Some(advice) = advice {
            let Some(lua) = self.lua.borrow().clone() else { return };
            let saved_top = lua.get_top();
            let table_ref = advice.get_script_table_ref();
            lua.get_ref(table_ref);
            let table_idx = lua.get_top();
            if lua.is_table(table_idx) {
                for (i, name) in SITUATION_SCRIPT_FUNCS.iter().enumerate() {
                    let mut r = self.rd(|s| s.script_refs)[i];
                    self.init_script_func_ref(name, table_idx, &mut r);
                    self.set_script_ref(i, r);
                }
                if self.rd(|s| s.script_refs)[6] == -2 && LuaHelp::get_global(&*lua, BASE_SITUATION_TABLE) {
                    let field_top = lua.get_top();
                    if LuaHelp::get_field(&*lua, SITUATION_SCRIPT_FUNCS[6], field_top) {
                        if lua.is_function(-1) {
                            let func_ref = lua.ref_(1);
                            self.set_script_ref(6, func_ref);
                        } else {
                            lua.pop(1);
                        }
                    }
                    lua.pop(1);
                }
            }
            lua.set_top(saved_top);
            return;
        }
        for i in 0..7 {
            let r = self.rd(|s| s.script_refs)[i];
            let lua = self.lua.borrow().clone();
            if let Some(lua) = lua
                && r != -2
            {
                lua.unref(r);
            }
            self.set_script_ref(i, -2);
        }
    }

    /// See [`Self::create_automaton_for_player_drive_with`].
    pub fn create_automaton_for_player_drive(&self, groups: &[u32]) -> Option<Rc<dyn AutomatonInterface>> {
        self.create_automaton_for_player_drive_with(groups, &|g| self.find_occupant_by_group(g))
    }

    /// Gets the city's automata script system without checking the city for null. For each group (the size is truncated to 32 bits), finds its automaton group and walks up its parents to the first non-zero source building (0 if none), then looks up that building's occupant. With an occupant, each creation manager in order gets a random creation point near its position (range 0.0 to 64.0), and an automaton is created there. Its result replaces the one found so far, even when null. The loop over managers stops at the first non-null automaton. Later groups run again from the first manager and can replace it.
    /// The reference is released before returning, so the returned Rc belongs to the manager.
    pub fn create_automaton_for_player_drive_with(
        &self,
        groups: &[u32],
        find: &dyn Fn(u32) -> Option<Rc<dyn OccupantInterface>>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let city = ctx().city();
        let ss = city.get_automata_script_system()?;
        let group_count = groups.len().trunc::<u32>();
        if group_count == 0 {
            return None;
        }
        let mut result: Option<Rc<dyn AutomatonInterface>> = None;
        for &group in &groups[..group_count as usize] {
            let mut group_opt = ss.get_automata_group_by_id(group);
            let source_bldg = loop {
                let Some(g) = group_opt else { break 0 };
                let s = (g.value_f0.get() >> 32) as u32;
                if s != 0 {
                    break s;
                }
                group_opt = g.parent.borrow().clone();
            };
            let Some(occ) = find(source_bldg) else { continue };
            let mut l96 = [0.0f32; 3];
            let mut l80 = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            occ.get_position(&mut l96);
            if self.automata_managers.borrow().is_empty() {
                continue;
            }
            let mut i = 0usize;
            loop {
                let m = self.automata_managers.borrow()[i].clone().expect("+0xa28 manager null: the original crashes");
                let pos = Vector3 { x: l96[0], y: l96[1], z: l96[2] };
                if m.get_random_creation_point(group, &pos, 0.0, 64.0, &mut l80, 0x0201_0002, None) {
                    let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                    let created = m.create_automaton(group, &l80, 0x0201_0002, &key, None, 0xff, None);
                    if !opt_same(result.as_ref(), created.as_ref()) {
                        result = created;
                    }
                }
                if result.is_some() {
                    break;
                }
                i += 1;
                if i >= self.automata_managers.borrow().len() {
                    break;
                }
            }
        }
        result
    }

    /// Initialises the lot coverage cells. See [`Self::init_lot_coverage_cells_with`].
    pub fn init_lot_coverage_cells(&self) {
        self.init_lot_coverage_cells_with(&|g| self.find_occupant_by_group(g), &mut |r, n, m| {
            self.add_cells_to_coverage(r, n, m);
        });
    }

    /// Takes the active situation's coverage occupant group, its lot (a null lot manager or lot returns early), the min and max cell counts, and the lot's bounding rect. For columns x1..=x2 and rows y1..=y2, each cell is inserted into the coverage set and counted, even if already present. Once the count exceeds max - 1 (unsigned, so a max of 0 never stops), the current column ends, so every later column still adds its first cell. Then `add_cells_to_coverage` runs with the rect, the count and min.
    /// The hash is `(y << 16) + x` on the signed y. This matches the cell-point hash for 0 <= y < 0x8000, which always holds since lot rects lie inside the city.
    pub fn init_lot_coverage_cells_with(
        &self,
        find: &dyn Fn(u32) -> Option<Rc<dyn OccupantInterface>>,
        add_cells: &mut dyn FnMut(&mut GridRect<i32>, u32, u32),
    ) {
        let coverage_group = self.sit().get_coverage_occupant_group();
        let Some(occ) = find(coverage_group.cast_unsigned()) else { return };
        let Some(lm) = ctx().try_lot_manager() else { return };
        let Some(lot) = lm.get_occupant_lot(Some(&occ)) else { return };
        let cells_min = self.sit().get_coverage_cells_min().cast_unsigned();
        let cells_max = self.sit().get_coverage_cells_max().cast_unsigned();
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut rect);
        let mut count = 0u32;
        if rect.x1 <= rect.x2 {
            let lim = cells_max.wrapping_sub(1);
            let mut x = rect.x1;
            loop {
                let mut y = rect.y1;
                if y <= rect.y2 {
                    loop {
                        self.coverage_cells.borrow_mut().insert((x.trunc::<u16>(), y.trunc::<u16>()));
                        count = count.wrapping_add(1);
                        if lim < count {
                            break;
                        }
                        if y >= rect.y2 {
                            break;
                        }
                        y += 1;
                    }
                }
                if x >= rect.x2 {
                    break;
                }
                x += 1;
            }
        }
        add_cells(&mut rect, count, cells_min);
    }

    /// While budget remains, steps from `p` in direction `dir`: 0 is x-1, 1 is y-1, 2 is x+1, 3 is y+1, and other values do not move. Directions 0 and 1 stop at 0. Directions 2 and 3 stop when the coordinate reaches the city's cell count on that axis, so the step can land on that count itself.
    /// The target cell needs a tile whose occupant has any of the given network flags, and it must not already be in the coverage set. Such a cell is added and the shared budget drops by one. While budget remains, the walk continues from the new cell in directions `dir`, `dir+1`, `dir+2`, `dir+3` (mod 4).
    pub fn walk_coverage_network(&self, p: (u16, u16), dir: u8, flags: u32, count: &mut u32) {
        let mut p = p;
        if *count == 0 {
            return;
        }
        match dir {
            0 => {
                if p.0 == 0 {
                    return;
                }
                p.0 = p.0.wrapping_add(0xffff);
            }
            1 => {
                if p.1 == 0 {
                    return;
                }
                p.1 = p.1.wrapping_add(0xffff);
            }
            2 => {
                let x = i32::from(p.0);
                if ctx().city().cell_count_x() <= x {
                    return;
                }
                p.0 = p.0.wrapping_add(1);
            }
            3 => {
                let z = i32::from(p.1);
                if ctx().city().cell_count_z() <= z {
                    return;
                }
                p.1 = p.1.wrapping_add(1);
            }
            _ => {}
        }
        let map = ctx().traffic_network_map();
        let mut t = map.get_tile_info_at_cell(i32::from(p.0), i32::from(p.1));
        loop {
            let Some(info) = t else { return };
            let ti = csm_tile_info(&info);
            let no = ti.network_occupant().expect("TileInfo +0x0 null: the original crashes");
            if no.has_any_network_flag(flags) {
                break;
            }
            t = ti.next();
        }
        if self.coverage_cells.borrow().contains(&p) {
            return;
        }
        self.coverage_cells.borrow_mut().insert(p);
        *count -= 1;
        if *count == 0 {
            return;
        }
        for next_dir in 0..4u8 {
            self.walk_coverage_network(p, dir.wrapping_add(next_dir) & 3, flags, count);
        }
    }

    /// Grows the coverage outside the rect until `count` reaches `min`, and does nothing if it already has. The city is read once. If the rect is wider than tall (signed x2 - x1 > y2 - y1), whole rows are added: y2+1, y2+2, and so on while below the city's Z cell count (asked before the first row and again after each row), then y1-1, y1-2, down to row 0 (none when y1 <= 0). Otherwise whole columns are added the same way: x2+1, and so on below the X cell count, then x1-1 down to column 0.
    /// A row covers x1..=x2 (a column covers y1..=y2, empty when reversed). Every cell is hashed as `(y << 16) | x` and inserted into the coverage set and counted, even if already present. `count` is a 32-bit unsigned value that wraps, and it is only checked after a whole row or column. The rect is only read.
    pub fn add_cells_to_coverage(&self, rect: &mut GridRect<i32>, count: u32, min: u32) {
        let mut count = count;
        if count >= min {
            return;
        }
        let sp_city = ctx().try_city();
        let city = || sp_city.as_ref().expect("SL::spCity null: the original crashes");
        let add = |x: i32, y: i32, count: &mut u32| {
            self.coverage_cells.borrow_mut().insert((x.trunc::<u16>(), y.trunc::<u16>()));
            *count = count.wrapping_add(1);
        };
        if rect.x2.wrapping_sub(rect.x1) > rect.y2.wrapping_sub(rect.y1) {
            let mut y = rect.y2.wrapping_add(1);
            if y < city().cell_count_z() {
                loop {
                    for x in rect.x1..=rect.x2 {
                        add(x, y, &mut count);
                    }
                    let cz = city().cell_count_z();
                    if count >= min {
                        break;
                    }
                    y = y.wrapping_add(1);
                    if y >= cz {
                        break;
                    }
                }
            }
            // Rows above the rect, added one by one.
            let mut y1 = rect.y1;
            if y1 <= 0 {
                return;
            }
            while count < min {
                let y = y1 - 1;
                for x in rect.x1..=rect.x2 {
                    add(x, y, &mut count);
                }
                if y1 < 2 {
                    return;
                }
                y1 = y;
            }
            return;
        }
        let mut x = rect.x2.wrapping_add(1);
        if x < city().cell_count_x() {
            loop {
                for y in rect.y1..=rect.y2 {
                    add(x, y, &mut count);
                }
                let cx = city().cell_count_x();
                if count >= min {
                    break;
                }
                x = x.wrapping_add(1);
                if x >= cx {
                    break;
                }
            }
        }
        // Columns to the left of the rect, added one by one.
        let mut x1 = rect.x1;
        if x1 <= 0 {
            return;
        }
        while count < min {
            let x = x1 - 1;
            for y in rect.y1..=rect.y2 {
                add(x, y, &mut count);
            }
            if x1 < 2 {
                return;
            }
            x1 = x;
        }
    }

    /// Shows the situation popup for the advice and automaton. If the CSI indicators are set up, they are hidden first (all indicators, flag 4, off).
    /// The script window is built from the situation popup key with an id. With no advice, the status is set to 5 and the success dialog is used. Status 1 and 5 use the success dialog, status 2 uses the failure dialog, and any other status uses the briefing dialog. The window is created through a window generator: any sound is ended, a pause guard (0, 1, 1, 1) covers the modal part, this object is the window procedure, the dialog is set up, and the window is stored in place of the previous one.
    /// With an automaton, the tuning instance is the occupant's property 0x2be8fbf3. If there is no such property, it is 0x6be8846c for occupant type 0x480e6151 and 0x0be8824f for any other type. The exemplar {0x6534284a, 0x690f693f, instance} with property 0xec1b2361 sets the 3D view's zoom. Then the window location is restored, the window runs modally, its location is saved, and focus returns to the 3D view window. The window is released afterwards. If it could not be created, the result is false.
    pub fn show_situation_popup(
        &self,
        advice: Option<&Rc<dyn CitySituationAdviceInterface>>,
        auto: Option<&Rc<dyn AutomatonInterface>>,
    ) -> u32 {
        let v = self.dispatch_vehicle_view.borrow().clone();
        if let Some(v) = v {
            v.show_all_indicators(DispatchVehicleView_TrackerType(TRACKER_CSI_TYPE), false);
        }
        let (id, instance) = match advice {
            None => {
                self.put_current_status(5);
                (0xebbc_081e, 0x0bbc_06b6)
            }
            Some(_) => match self.rd(|s| s.current_status) {
                1 | 5 => (0xebbc_081e, 0x0bbc_06b6),
                2 => (0xebbc_081e, 0x4bbc_080f),
                _ => (0xebb1_6d71, 0x2bb1_6d50),
            },
        };
        let key = PersistResourceKey { type_id: 0, group_id: SITUATION_POPUP_GROUP, instance_id: instance };
        let game = ::av_lib::utility::GameServices::get();
        let svc = game.util();
        // Creates the window from the script key and id using the three-argument form, with the window generator interface queried for it.
        let created = ::av_lib::utility::create_window_from_script_key(&key, None, id, &svc);
        let l48 = created.filter(|w| av_win::controls::r#gen::as_win_gen(&**w).is_some());
        let Some(w) = l48 else { return 0 };
        let aems = ::av_lib::sl_accessor::aems().expect("SL::AEMS() null: the original crashes");
        aems.end_sound(AEMSEvents_AEMSEventType(0));
        {
            let game = ::av_lib::utility::GameServices::get();
            let _pause = ::av_lib::utility::AutoGamePause::new(false, true, true, true, game.util());
            let g = av_win::controls::r#gen::as_win_gen(&*w).expect("cIGZWinGen");
            g.set_win_proc(Some(self.situation_win_proc()));
            self.setup_dialog(Some(&w), advice, auto);
            *self.popup_win.borrow_mut() = Some(w.clone());
            if let Some(a) = auto {
                let occ = a.as_occupant().expect("cISC4Automaton::AsOccupant null: the original crashes");
                let h = occ.as_property_holder();
                let tuning_instance = if let Some(l52) = csm_prop_u32(h.as_deref(), PROP_SITUATION_TUNING_INSTANCE) {
                    l52
                } else {
                    let occ = a.as_occupant().expect("cISC4Automaton::AsOccupant null: the original crashes");
                    if occ.get_type() == 0x480e_6151 { 0x6be8_846c } else { 0x0be8_824f }
                };
                let k =
                    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x690f_693f, instance_id: tuning_instance };
                let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null: the original crashes");
                if let Some(res) = rm.get_resource(&k, 0xa521_60f5)
                    && let Some(ex) = res.role::<dyn ResExemplarInterface>()
                {
                    let h = ex.as_isc_property_holder();
                    if let Some(l68) = csm_prop_u32(h.as_deref(), PROP_SITUATION_VIEW_ZOOM) {
                        view3d_set_zoom(l68);
                    }
                }
            }
            let saver = ctx().win_location_saver();
            saver.restore_window_location(Some(&w), true);
            av_win::services::wm().expect("RZ::WM()").do_modal_win(&w);
            saver.save_window_location(Some(&w));
            focus_view3d_win();
        }
        drop(w);
        0
    }

    /// This object's window-procedure face, which the situation popup gives to the dialog. Its message handler is the third slot.
    fn situation_win_proc(&self) -> Rc<dyn av_win::win::WinProcInterface> {
        self.me.upgrade().expect("cSC4CitySituationManager alive") as Rc<dyn av_win::win::WinProcInterface>
    }

    /// Sets up the dialog window. Does nothing for a null window.
    /// If the window has an HTML child (child 2, found recursively), the title and text system fonts give the face (default "Arta"), bold style, and HTML size `(size * 4 + 8) / 18`. Without a font the size is 4 and the face is 3. The HTML window's fill color is applied and its flag 64 is cleared. The situation aura and money are read through their getters. The title, text, mood and image come from `situation_dialog_content`, and the page from `situation_dialog_html` is set with base URL "sc4://". The document height plus 20, over the HTML window's height, grows the dialog (height capped at 450), the HTML window, and moves child 5 down by the same amount. Without the HTML child, mood is 3 and image is 0.
    /// The dialog is centred in its parent. The advice is passed as a variant under parameter 0xea9f13c0, and with an automaton the automaton is passed under 0x8bb696c1. If the window generator child 4 exists, a new situation image window procedure is created for the image (replacing the old one), initialised, enabled, given the mood, and set as the window's procedure. If that image window's model stays null, the picture child 3 gets the fallback PNG {0x856ddbac, 0x46a006b0, image} from the resource manager as its bitmap.
    pub fn setup_dialog(
        &self,
        win: Option<&av_win::WinRef>,
        advice: Option<&Rc<dyn CitySituationAdviceInterface>>,
        auto: Option<&Rc<dyn AutomatonInterface>>,
    ) {
        let Some(win) = win else { return };
        let mut mood: i32 = 3;
        let mut image: i32 = 0;
        if let Some(hw) = win.get_child_as_recursive(2, av_win::html::IID_IGZ_WIN_HTML) {
            let html = av_win::html::as_html(&*hw).expect("GetChildAsRecursive(2, cIGZWinHTML) answered: a cGZWinHTML");
            let title_font = dialog_font(DIALOG_TITLE_FONT, 4);
            let text_font = dialog_font(DIALOG_TEXT_FONT, 3);
            let fill = hw.get_fill_color_rgb3();
            html.clear_html_flag(64);
            let mut aura_a = 0.0f32;
            let mut aura = 0.0f32;
            let mut money = 0i64;
            CitySituationManagerInterface::get_situation_aura(self, &mut aura_a, &mut aura);
            CitySituationManagerInterface::get_situation_money(self, &mut money);
            let c = self.situation_dialog_content(advice, aura, money);
            mood = c.mood;
            image = c.image;
            let page = situation_dialog_html(fill, &title_font, &text_font, &c.title, &c.body);
            html.set_document(page.as_bytes(), DIALOG_BASE_URL);
            let (_, doc_h) = html.get_document_size();
            let doc_h = doc_h.wrapping_add(20);
            let area = hw.get_area();
            let html_h = area.bottom.wrapping_sub(area.top);
            let mut grow = doc_h.wrapping_sub(html_h);
            if grow > 0 {
                if win.get_h().wrapping_add(grow) >= 451 {
                    grow = 450i32.wrapping_sub(win.get_h());
                }
                let (w, h) = (win.get_w(), win.get_h());
                win.set_size(w, h.wrapping_add(grow));
                hw.set_size(area.right.wrapping_sub(area.left), html_h.wrapping_add(grow));
                if let Some(c5) = win.get_child_window_from_id_recursive(5) {
                    let (l, t) = (c5.get_l(), c5.get_t());
                    c5.win_move_to(l, t.wrapping_add(grow));
                }
            }
        }
        if let Some(parent) = win.get_parent_win() {
            let (pw, w) = (parent.get_w(), win.get_w());
            let (ph, h) = (parent.get_h(), win.get_h());
            win.win_move_to(pw.wrapping_sub(w) / 2, ph.wrapping_sub(h) / 2);
        }
        let unknown = |u: Rc<dyn Object>| av_win::rz::variant(framework::variant::VariantValue::from_unknown(Some(u)));
        let adv_var = match advice {
            Some(a) => unknown(a.clone() as Rc<dyn Object>),
            None => av_win::rz::variant(framework::variant::VariantValue::from_unknown(None)),
        };
        win.set_param(PARAM_CSM_ADVICE, Some(adv_var));
        if let Some(a) = auto {
            framework::concrete_slot::publish_role(a);
            win.set_param(PARAM_CSM_JOYRIDE_AUTOMATON, Some(unknown(a.clone() as Rc<dyn Object>)));
        }
        let Some(gw) = win.get_child_as_recursive(4, DIALOG_IMAGE_GEN_IID) else { return };
        let proc = Rc::new(crate::situation_ui_image_win_proc::SituationUIImageWinProc::new(image));
        let old = self.image_win_proc.borrow_mut().replace(proc.clone());
        drop(old);
        proc.init(Some(&gw));
        proc.enable(true);
        proc.force_mood(mood);
        av_win::controls::r#gen::as_win_gen(&*gw)
            .expect("GetChildAsRecursive(4, cIGZWinGen) answered: a cIGZWinGen")
            .set_win_proc(Some(proc.clone() as Rc<dyn av_win::win::WinProcInterface>));
        if proc.base.has_current_instance() {
            return;
        }
        let Some(bw) = win.get_child_as_recursive(3, av_win::controls::bmp::IID_IGZWINBMP) else { return };
        let rm = ctx().rm_buffer();
        let key = PersistResourceKey {
            type_id: DIALOG_IMAGE_TYPE,
            group_id: DIALOG_IMAGE_GROUP,
            instance_id: image.cast_unsigned(),
        };
        let mut res = None;
        if rm.get_resource(&key, ::av_lib::sl_buffer::IID_BUFFER_RESOURCE, &mut res, 0) {
            let buf = res.expect("GetResource true with a null resource: the original crashes").get_buffer();
            // Unlike the original game, the resource hands out a Graphic buffer, while av_win's
            // SetBMP takes its own buffer trait, so the same buffer is passed through the
            // GBuf view of it.
            let buf = buf.map(|b| Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn av_win::draw::BufferInterface>);
            av_win::controls::bmp::as_bmp(&*bw).expect("cIGZWinBMP").set_bmp(buf);
        }
    }

    /// Title, text, mood and image of the dialog. Without an advice: the no-advice title, status set to 5, the no-advice text, mood 3 and image 23.
    /// With an advice: if situation flag 0x20 is set, the script sim's Lua context is activated. The title is the advice's text title. Then by status:
    /// - 1 (success): the success text, mood and image id. A reward GUID adds the reward part (see `situation_dialog_reward`). With no reward, the aura and money lines are added without the header.
    /// - 2 (failure): the failure text, mood and image id, plus those lines.
    /// - 5: the no-advice text, mood 3 and image 23.
    /// - other: the advice's message text and mood, the situation image id, and the lines with the results header.
    ///   The lines are added only when money or the absolute aura is at least 1. The spacer "&nbsp;<BR>&nbsp;<BR>" comes first, followed by the header and "<BR>" when the header is used. Then the aura text and the money text, each followed by "<BR>".
    pub fn situation_dialog_content(
        &self,
        advice: Option<&Rc<dyn CitySituationAdviceInterface>>,
        aura: f32,
        money: i64,
    ) -> SituationDialogContent {
        let aura_text = sl_text(DIALOG_AURA_TEXT, true);
        let money_text = sl_text(DIALOG_MONEY_TEXT, true);
        let Some(a) = advice else {
            let title = sl_text(DIALOG_NO_ADVICE_TITLE, false);
            self.put_current_status(5);
            return SituationDialogContent { title, body: sl_text(DIALOG_NO_ADVICE_TEXT, false), mood: 3, image: 23 };
        };
        if a.check_situation_flag(0x20) {
            let sim = self.active_my_sim.borrow().clone();
            if let Some(o) = sim {
                fbe8_slot68(&*o);
            }
        }
        let base = || a.as_advice().expect("cISC4CitySituationAdvice::AsAdvice null: the original crashes");
        let title = base().get_text_title().as_str().to_string();
        let lines = aura.abs() >= 1.0 || money != 0;
        let tail = |body: &mut String, header: bool| {
            if !lines {
                return;
            }
            if header {
                body.push_str(DIALOG_SPACER);
                body.push_str(&sl_text(DIALOG_RESULTS_HEADER, true));
                body.push_str("<BR>");
            } else {
                body.push_str(DIALOG_SPACER);
            }
            if aura.abs() >= 1.0 {
                body.push_str(&aura_text);
                body.push_str("<BR>");
            }
            if money != 0 {
                body.push_str(&money_text);
                body.push_str("<BR>");
            }
        };
        let (mut body, mood, mut image);
        match self.rd(|s| s.current_status) {
            1 => {
                body = a.get_success_text().as_str().to_string();
                mood = a.get_success_mood();
                image = a.get_success_image_id();
                let reward = a.get_reward_guid();
                if reward == 0 {
                    tail(&mut body, false);
                } else if let Some(civic) = ctx().try_civic_building_sim() {
                    let (text, img) = Self::situation_dialog_reward(&**a, &*civic, reward);
                    if let Some(img) = img {
                        image = img;
                    }
                    body.push_str(DIALOG_SPACER);
                    body.push_str(&text);
                }
            }
            2 => {
                body = a.get_failure_text().as_str().to_string();
                mood = a.get_failure_mood();
                image = a.get_failure_image_id();
                tail(&mut body, false);
            }
            5 => {
                body = sl_text(DIALOG_NO_ADVICE_TEXT, false);
                mood = 3;
                image = 23;
            }
            _ => {
                body = base().get_text_message().as_str().to_string();
                mood = base().get_mood();
                image = a.get_situation_image_id();
                tail(&mut body, true);
            }
        }
        SituationDialogContent { title, body, mood, image }
    }

    /// Reward part of a success. Asks the civic building simulator for the conditional building status of the GUID, then searches the advisors (in key order) for the advice with that GUID and takes its trigger.
    /// If a status is found with bit 1 of its first field set: when its second field is zero, the unlocked text and unlocked image are used; otherwise the text is empty. Without that bit, the progress text is used. Returns the text and the new image.
    pub fn situation_dialog_reward(
        a: &dyn CitySituationAdviceInterface,
        civic: &dyn CivicBuildingSimulatorInterface,
        reward: i32,
    ) -> (String, Option<i32>) {
        let status = civic.get_conditional_building_status(reward.cast_unsigned());
        let sys = ctx().advisor_system();
        let found = sys.get_advisors().values().any(|adv| {
            if let Some(ad) = adv.get_advice_by_guid(reward) {
                ad.get_trigger();
                true
            } else {
                false
            }
        });
        let unlocked = found && status.as_ref().is_some_and(|s| (s.category >> 1) & 1 != 0);
        if !unlocked {
            return (a.get_reward_progress_text().as_str().to_string(), None);
        }
        if status.as_ref().is_none_or(|s| s.value_u16_2 == 0) {
            let text = a.get_reward_unlocked_text().as_str().to_string();
            return (text, Some(a.get_reward_unlocked_image_id()));
        }
        (String::new(), None)
    }
}

/// What [`CitySituationManager::situation_dialog_content`] gives `SetupDialog`.
#[derive(Clone, Debug, PartialEq)]
pub struct SituationDialogContent {
    /// The first paragraph (the EngineString at -0x1e8).
    pub title: String,
    /// The second paragraph (the EngineString at -0x138).
    pub body: String,
    /// `ForceMood`'s argument (-0x7c).
    pub mood: i32,
    /// The image instance (-0x2c): SituationUIImageWinProc's advisor and the PNG's instance.
    pub image: i32,
}

/// One paragraph's font of `SetupDialog`: the face, the bold style and the HTML size.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogFont {
    pub face_name: String,
    pub bold: bool,
    pub size: u32,
}

/// System font used for the dialog title.
pub const DIALOG_TITLE_FONT: i32 = 0x4a80_9914;
/// System font used for the dialog text.
pub const DIALOG_TEXT_FONT: i32 = 0x4a80_9915;
/// Group of the dialog's text strings.
pub const DIALOG_TEXT_GROUP: u32 = 0x6a23_1ea4;
/// Text key of the aura line.
pub const DIALOG_AURA_TEXT: u32 = 0x2c34_e0ac;
/// Text key of the money line.
pub const DIALOG_MONEY_TEXT: u32 = 0x0c34_e0b1;
/// Title shown when there is no advice.
pub const DIALOG_NO_ADVICE_TITLE: u32 = 0x4c16_bd84;
/// Text shown when there is no advice, and in status 5.
pub const DIALOG_NO_ADVICE_TEXT: u32 = 0x2c16_bcfe;
/// Header above the aura and money lines of a running situation.
pub const DIALOG_RESULTS_HEADER: u32 = 0xec34_d5ef;
/// 20-character spacer placed before the lines.
pub const DIALOG_SPACER: &str = "&nbsp;<BR>&nbsp;<BR>";
/// Base URL given to the dialog's document.
pub const DIALOG_BASE_URL: &str = "sc4://";
/// Interface ID of the window generator used for the image child.
pub const DIALOG_IMAGE_GEN_IID: u32 = 0x5386_d516;
/// Type and group of the fallback PNG.
pub const DIALOG_IMAGE_TYPE: u32 = 0x856d_dbac;
pub const DIALOG_IMAGE_GROUP: u32 = 0x46a0_06b0;

/// Returns the localized text for `instance` in the dialog text group, passing `convert_tokens` through.
fn sl_text(instance: u32, convert_tokens: bool) -> String {
    ::av_lib::sl_string::SLString::from_ids(DIALOG_TEXT_GROUP, instance, convert_tokens).string.as_str().to_string()
}

/// Reads a system font for the dialog: its face name (default "Arta"), bold style, and HTML size `(size * 4 + 8) / 18` (unsigned). When the font is missing, the result is "Arta", not bold, with size `missing`.
fn dialog_font(id: i32, missing: u32) -> DialogFont {
    let wcm = av_win::services::wcm().expect("RZ::WCM() null: the original crashes");
    match wcm.system_font(id) {
        Some(f) => DialogFont {
            face_name: f.get_name(),
            bold: f.get_style_bit(1),
            size: f.get_size().wrapping_mul(4).wrapping_add(8) / 18,
        },
        None => DialogFont { face_name: "Arta".to_string(), bold: false, size: missing },
    }
}

/// Builds the dialog page: text color #394472, the HTML window's fill color as background, and links #0000ff. It has a title paragraph and a text paragraph, each in its font's face and size, wrapped in <B></B> when the font is bold.
pub fn situation_dialog_html(
    fill: (u8, u8, u8),
    title_font: &DialogFont,
    text_font: &DialogFont,
    title: &str,
    body: &str,
) -> String {
    let b = |on: bool| if on { ("<B>", "</B>") } else { ("", "") };
    let (b0, e0) = b(title_font.bold);
    let (b1, e1) = b(text_font.bold);
    format!(
        "<HTML><HEAD></HEAD><BODY TEXT=\"#{:02x}{:02x}{:02x}\" BGCOLOR=\"#{:02x}{:02x}{:02x}\" LINK=\"#{:02x}{:02x}{:02x}\"><P><FONT FACE=\"{}\" SIZE={}>{}{}{}</FONT></P><P><FONT FACE=\"{}\" SIZE={}>{}{}{}</FONT></P></BODY></HTML>",
        57u8,
        68u8,
        114u8,
        fill.0,
        fill.1,
        fill.2,
        0u8,
        0u8,
        255u8,
        title_font.face_name,
        title_font.size.cast_signed(),
        b0,
        title,
        e0,
        text_font.face_name,
        text_font.size.cast_signed(),
        b1,
        body,
        e1,
    )
}

/// Group of the situation dialog script windows.
pub const SITUATION_POPUP_GROUP: u32 = 0x96a0_06b0;
/// The CSI tracker type `ShowSituationPopup` hides (ShowAllIndicators(4, false)).
const TRACKER_CSI_TYPE: u32 = 4;
/// The occupant property with the situation tuning instance (`0x2be8fbf3`, `ShowSituationPopup`).
pub const PROP_SITUATION_TUNING_INSTANCE: u32 = 0x2be8_fbf3;
/// The tuning exemplar's view zoom property (`0xec1b2361`, `ShowSituationPopup`).
pub const PROP_SITUATION_VIEW_ZOOM: u32 = 0xec1b_2361;

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, unsigned int&): a
/// null holder or a missing property is false.
fn csm_prop_u32(h: Option<&dyn PropertyHolderInterface>, id: u32) -> Option<u32> {
    let p = h?.get_property(id)?;
    let mut out = 0u32;
    (p.get_property_value().get_val_uint32(&mut out) & 0xff != 0).then_some(out)
}

/// Sets the 3D view's zoom through its mission-status panel method. The view is not checked for null.
fn view3d_set_zoom(zoom: u32) {
    ctx().view3d().show_mission_status_panel(zoom);
}

/// Gives focus to the 3D view window, the last step when showing the situation popup.
fn focus_view3d_win() {
    let w = ctx().try_view3d().and_then(|v| v.as_igz_win());
    let _ = av_win::services::wm().expect("RZ::WM() null: the original crashes").set_focus(w.as_ref());
}

// The end of a situation (success, failure, untriggered, retired), the script calls, the target (its distance and position), the random occupant pick, and the evade check.

/// 1.0, set during static initialization.
const K_ONE: f32 = 1.0;
/// Interface ID asked of the target to get its automaton face, which is an occupant's automaton interface. The dispatch manager's dispatch record references the same ID.
pub const IID_TARGET_AS_AUTOMATON: u32 = 0xa9b4_0f05;
/// Cosine of a quarter turn about Y, stored as the float 1.1924881e-8 (about 1.19e-8), not exactly zero.
const QUARTER_TURN_COS: f32 = f32::from_bits(0x324c_de2e);
/// Speed used for the time limit when no group template in the chain has drive parameters.
const DEFAULT_SCRIPT_SPEED: f64 = 22.222_225_189_208_984;

fn transition(t: u32) -> VisualEffectTransitionType {
    VisualEffectTransitionType(t)
}

/// The Transform the original builds on the stack before `SetSourceTransform` /
/// `GetSourceTransform`: flags (+0, +1), the identity rotation, the position and scale 1.0.
fn effect_transform(generation: u8, flags: u8, pos: [f32; 3]) -> Transform {
    let mut t = Transform { generation, flags, ..Transform::default() };
    t.rot.rows =
        [Vector3 { x: 1.0, y: 0.0, z: 0.0 }, Vector3 { x: 0.0, y: 1.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 1.0 }];
    t.trans_scale = [pos[0], pos[1], pos[2], 1.0];
    t
}

/// Plays the success or failure effect: creates a visual effect by name, sets its source transform to identity with flags 0x101, position and scale 1, starts it, then drops the reference.
fn play_effect_at(em: &dyn EffectsManagerInterface, name: &EngineString, pos: &[f32; 3]) {
    let mut l48: Option<Rc<dyn VisualEffectInterface>> = None;
    if em.create_visual_effect_by_name(name.as_str(), &mut l48) {
        let e = l48.as_ref().expect("CreateVisualEffectByName true without an effect: the original crashes");
        e.set_source_transform(&effect_transform(1, 1, *pos));
        e.start(transition(0));
    }
    drop(l48);
}

/// Records the mission GUID as completed in the preferences: it goes into the first empty of the 64 completed-mission slots, unless it is already there, and the preferences are then saved. The preferences object is always present.
fn preferences_record_mission(app: &dyn ApplicationInterface, guid: u32) {
    let prefs = app.get_preferences();
    let stored = record_mission_in(&mut av_iface::preferences_bytes(&prefs).bytes_mut(), guid);
    if stored {
        app.save_preferences();
    }
}

/// Clears all completed-mission slots (256 bytes zeroed).
fn preferences_clear_missions(prefs: &Rc<Preferences>) {
    av_iface::preferences_bytes(prefs).bytes_mut()[PREFS_MISSIONS..PREFS_MISSIONS + 4 * PREFS_MISSION_SLOTS].fill(0);
}

/// The integer rectangle the landfill zone refers to, or None when it has none. Copied when targets are set and when distance is measured.
fn landfill_zone_rect(z: &LandfillZone) -> Option<GridRect<i32>> {
    z.region_bounds()
}

/// Adds the target occupant's game-data-registry node when the target is not an automaton. Uses the same template as the automata script node, with the occupant as owner and this manager as parent.
fn gdr_add_occupant_node(
    occ: &Rc<dyn OccupantInterface>,
    this: Option<&Rc<dyn Object>>,
    registry: Option<&Rc<dyn GameDataRegistryInterface>>,
) {
    let Some(gdr) = registry else { return };
    let owner: Rc<dyn Object> = av_iface::occupant_handle(occ.clone());
    crate::automata_scripts::gdr_add_node(&**gdr, Some(&owner), "", this, 0, std::ptr::null_mut());
}

/// Returns the occupant interface of a registry node, or None when the node is not an occupant.
fn registry_node_occupant(node: &Rc<dyn Object>) -> Option<Rc<dyn OccupantInterface>> {
    av_iface::handle_occupant(node)
}

/// Returns the occupant of the sim's residence, or None when there is no residence.
fn fbe8_occupant_of_group(o: &dyn MySimInterface, _group: u32) -> Option<Rc<dyn OccupantInterface>> {
    let r = o.get_residence()?;
    Some(r.as_occupant())
}

/// Gets the view frustum's bounding box from the view utilities.
fn view_frustum_bounding_box(a: &mut [f32; 3], b: &mut [f32; 3]) {
    ctx().view_utility_statics().get_view_frustum_bounding_box(a, b);
}

/// The speed stored in a group template's drive parameters buffer, read as a float at byte 8.
/// An empty buffer yields no speed. This is the speed that `GetTimeLimitSecondsFromScript`
/// scales by 1000.
fn drive_params_speed(t: &OccupantGroupTemplate) -> Option<f32> {
    let v = t.buffer_e8.borrow();
    (v.len() >= 12).then(|| f32::from_le_bytes([v[8], v[9], v[10], v[11]]))
}

impl CitySituationManager {
    /// A null advice does nothing. Otherwise the advice's track is found by pointer; its automaton is untracked and released, the advice is released, and the track is erased. Then, while fewer than the maximum number of automata are tracked, every other track without an automaton, in list order, is given one found for its advice. Found automata are tracked and stored until the maximum is reached.
    pub fn handle_situation_untriggered(&self, advice: Option<&Rc<dyn CitySituationAdviceInterface>>) {
        let Some(a2) = advice else {
            return;
        };
        let idx = self.situation_tracks.borrow().iter().position(|t| t.advice.as_ref().is_some_and(|x| same_rc(x, a2)));
        if let Some(i) = idx {
            let au = self.situation_tracks.borrow()[i].automaton.clone();
            if let Some(au) = au {
                let mut h = self.situation_tracks.borrow()[i].tracker;
                self.track_automaton(Some(&au), &mut h, false);
                let old = {
                    let mut l = self.situation_tracks.borrow_mut();
                    l[i].tracker = h;
                    l[i].automaton.take()
                };
                drop(old);
            }
            let old = self.situation_tracks.borrow_mut()[i].advice.take();
            drop(old);
            let node = self.situation_tracks.borrow_mut().remove(i);
            drop(node);
        }
        let mut tracked_count = self.tracked_automata_count().trunc::<u32>();
        let max_csi = u32::from(self.get_max_csi());
        if tracked_count >= max_csi {
            return;
        }
        let mut j = 0usize;
        loop {
            let (adv, has_auto) = {
                let l = self.situation_tracks.borrow();
                if j >= l.len() {
                    break;
                }
                (l[j].advice.clone(), l[j].automaton.is_some())
            };
            let other = !adv.as_ref().is_some_and(|x| same_rc(x, a2));
            if other && !has_auto {
                let l96 = self.find_automaton_for_situation(adv.as_ref());
                if let Some(au) = &l96 {
                    let mut h = self.situation_tracks.borrow()[j].tracker;
                    self.track_automaton(Some(au), &mut h, true);
                    let old = {
                        let mut l = self.situation_tracks.borrow_mut();
                        l[j].tracker = h;
                        l[j].automaton.replace(au.clone())
                    };
                    drop(old);
                    tracked_count = tracked_count.wrapping_add(1);
                }
                drop(l96);
            }
            if tracked_count >= max_csi {
                return;
            }
            j += 1;
        }
    }

    /// Does nothing when the function reference is -2 (`LUA_NOREF`) or there is no Lua state. If the active situation has flag 0x20, it first invokes the situation's hook. Then it fetches the function; if it is a function, it calls it with the table reference as its argument and no results. The stack top is restored afterwards.
    pub fn call_script_function(&self, table_ref: i32, func_ref: i32) {
        if func_ref == -2 {
            return;
        }
        let Some(lua) = self.lua.borrow().clone() else {
            return;
        };
        if let Some(sit) = self.situation()
            && sit.check_situation_flag(32)
        {
            let w = self.active_my_sim.borrow().clone();
            if let Some(w) = w {
                fbe8_slot68(&*w);
            }
        }
        let saved_top = lua.get_top();
        lua.get_ref(func_ref);
        if lua.is_function(-1) {
            lua.get_ref(table_ref);
            lua.call_protected(1, 0);
        }
        lua.set_top(saved_top);
    }

    /// Applies failure only for the active situation. The position is the active automaton's, else the target's; with neither, only the script call runs. Plays the failure effect at that position, adds a transient aura, and deposits the failure money. The aura and money values start at zero and are written whenever the lookup succeeds. Then calls the failure script function.
    pub fn handle_situation_failure(&self, advice: Option<&Rc<dyn CitySituationAdviceInterface>>) {
        let Some(a2) = advice else {
            return;
        };
        if !self.situation().is_some_and(|s| same_rc(&s, a2)) {
            return;
        }
        let mut l64 = [K_ZERO; 3];
        if let Some(au) = self.auto() {
            au.get_position(&mut l64);
        } else {
            let t = self.current_target.borrow().clone();
            let Some(t) = t else {
                let table_ref = a2.get_script_table_ref();
                self.call_script_function(table_ref, self.rd(|s| s.script_refs)[1]);
                return;
            };
            t.get_position(&mut l64);
        }
        let mut l112 = EngineString::new();
        if self.sit().get_failure_effect_name(&mut l112)
            && let Some(em) = ctx().try_effects_manager()
        {
            play_effect_at(&*em, &l112, &l64);
        }
        let (mut l48, mut l68) = (0.0f32, 0.0f32);
        if self.sit().get_failure_aura(&mut l48, &mut l68)
            && let Some(aura) = ctx().try_aura_sim()
        {
            aura.add_transient_effect(l64[0], l64[2], l48, l68);
        }
        let mut l168 = 0i64;
        if self.sit().get_failure_money(&mut l168)
            && let Some(b) = ctx().try_budget_sim()
        {
            b.deposit_funds(l168);
        }
        let table_ref = self.sit().get_script_table_ref();
        self.call_script_function(table_ref, self.rd(|s| s.script_refs)[1]);
    }

    /// For a non-null advice, retires it through the advisor for category 29 when that advisor exists, then handles it as untriggered.
    pub fn retire_situation(&self, advice: Option<&Rc<dyn CitySituationAdviceInterface>>) {
        let Some(a2) = advice else {
            return;
        };
        if let Some(sys) = ctx().try_advisor_system()
            && let Some(advisor) = sys.get_advisor(29)
        {
            let advice_handle = a2.as_advice();
            advisor.retire_advice(advice_handle.as_ref());
        }
        self.handle_situation_untriggered(Some(a2));
    }

    /// Applies success only for the active situation. Increments the per-GUID count of the advice: inserted as 1 if absent, otherwise incremented unless it is already 0xffff. With flag 0x40, also records the GUID as a completed mission in the preferences. Plays the success effect at the active automaton's position (zero without one), adds the success aura and deposits the success money, then calls the success script function and retires the situation.
    pub fn handle_situation_success(&self, advice: Option<&Rc<dyn CitySituationAdviceInterface>>) {
        let Some(a2) = advice else {
            return;
        };
        if !self.situation().is_some_and(|s| same_rc(&s, a2)) {
            return;
        }
        let l60 = a2
            .as_advice()
            .expect("cISC4CitySituationAdvice::AsAdvice null: the original crashes")
            .get_guid()
            .cast_unsigned();
        {
            let mut m = self.mission_success_counts.borrow_mut();
            let present = m.get(&l60).is_some();
            let c = m.get_or_insert_with(l60, || 1);
            if present && *c != 0xffff {
                *c += 1;
            }
        }
        if a2.check_situation_flag(64)
            && let Some(app) = ctx().try_sc4()
        {
            preferences_record_mission(&*app, l60);
        }
        let mut l72 = [K_ZERO; 3];
        if let Some(au) = self.auto() {
            au.get_position(&mut l72);
        }
        let mut l136 = EngineString::new();
        if self.sit().get_success_effect_name(&mut l136)
            && let Some(em) = ctx().try_effects_manager()
        {
            play_effect_at(&*em, &l136, &l72);
        }
        let (mut l56, mut l2c) = (0.0f32, 0.0f32);
        if self.sit().get_success_aura(&mut l56, &mut l2c)
            && let Some(aura) = ctx().try_aura_sim()
        {
            aura.add_transient_effect(l72[0], l72[2], l56, l2c);
        }
        let mut l192 = 0i64;
        if self.sit().get_success_money(&mut l192)
            && let Some(b) = ctx().try_budget_sim()
        {
            b.deposit_funds(l192);
        }
        let table_ref = self.sit().get_script_table_ref();
        self.call_script_function(table_ref, self.rd(|s| s.script_refs)[0]);
        self.retire_situation(Some(a2));
    }

    /// Posts a message to this manager. Creates a standard message with the given type, sets the advice when present, and sets the automaton's address as data (0 for none). The message type determines how the advice and automaton are carried. The automaton address is a raw value without a reference, and the receiver treats 0 as no automaton. The message service is used without a null check.
    pub fn post_message_to_self<M: MessageId>(&self, msg_data: &M::Data) {
        framework::message2::post::<M>(&*ms2().expect("SL::spMS2 null: the original crashes"), msg_data, false);
    }

    /// Stores the new status. For statuses 1 or 2 with an active situation, sets the end delay to 1.0, or to the active automaton's delay after being disabled when that automaton has flag 0x8000000 and the delay exceeds 1.0.
    pub fn handle_status_changed(&self, status: i32) {
        if self.rd(|s| s.current_status) == status {
            return;
        }
        self.put_current_status(status);
        if (status.wrapping_sub(1).cast_unsigned()) <= 1 {
            let Some(sit) = self.situation() else {
                return;
            };
            let delay = match self.auto() {
                Some(a) if a.check_automata_flag(0x0800_0000) => {
                    let disabled_delay = sit.get_delay_after_disabled();
                    if disabled_delay > 1.0 { disabled_delay } else { 1.0 }
                }
                // No automaton, or one without the flag.
                _ => 1.0,
            };
            self.put_end_delay(delay);
        }
    }

    /// Returns false with no active situation. Without flag 8, gives the active automaton's position (false without one). With flag 8, if the tracked effect is started and not stopping, fills a transform (flags 0, identity, zero position, scale 1) from its source; the fill's result is ignored and the transform's position is the answer.
    pub fn get_active_position(&self, pos: &mut [f32; 3]) -> bool {
        let Some(sit) = self.situation() else {
            return false;
        };
        if !sit.check_situation_flag(8) {
            let Some(au) = self.auto() else {
                return false;
            };
            au.get_position(pos);
            return true;
        }
        let Some(e) = self.effect_b58.borrow().clone() else {
            return false;
        };
        if !e.is_started() {
            return false;
        }
        if e.is_stopping() {
            return false;
        }
        let mut l88 = effect_transform(0, 0, [0.0; 3]);
        e.get_source_transform(&mut l88);
        *pos = [l88.trans_scale[0], l88.trans_scale[1], l88.trans_scale[2]];
        true
    }

    /// Tests the 2D position against a rectangle in metres (cells are 16 m, so the bounds are cell*16 to cell*16+16). Inside gives 0. Otherwise the segment from the position toward the target is tested against the four edges in order; the first hit gives the distance from the hit to the position. `FLT_MAX` when no edge is hit.
    fn distance_to_rect(l104: &[f32; 3], l120: &[f32; 3], r: &GridRect<i32>) -> f32 {
        let l64 = [l104[0], l104[2]];
        let l72 = [l120[0], l120[2]];
        let lo = [r.x1.wrapping_shl(4).to_f32_lossy(), r.y1.wrapping_shl(4).to_f32_lossy()];
        let hi = [
            r.x2.wrapping_shl(4).wrapping_add(16).to_f32_lossy(),
            r.y2.wrapping_shl(4).wrapping_add(16).to_f32_lossy(),
        ];
        if GeometryUtilities::point_in_rectangle_2d(&l64, &lo, &hi) {
            return 0.0;
        }
        let c = [[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]];
        let mut l56 = [0.0f32; 2];
        let hit =
            (0..4).any(|i| GeometryUtilities::lines_intersect_2d(&l64, &l72, &c[i], &c[(i + 1) % 4], Some(&mut l56)));
        if !hit {
            return f32::MAX;
        }
        GeometryUtilities::length_of_line_2d(&l56, &l64)
    }

    /// Returns `FLT_MAX` without an active automaton. The start point is the active automaton's position when `use_auto` is set, else the active position (`FLT_MAX` if none). With no target: success condition 2 gives the distance to the nearest city edge (the minimum of x, 16*`cells_x` - x, z and 16*`cells_z` - z); condition 5 gives the distance to the centre of the first cell in the coverage set (`FLT_MAX` when the set is empty); other conditions give `FLT_MAX`. With a target, its y is replaced by the position's y. Flag 0x10 requires a second field to be set (otherwise `FLT_MAX`). If the landfill zone's rectangle or the target lot's bounding rectangle is available, the rectangle test is used; otherwise the 3D distance is returned as the square root of the sum of squares.
    pub fn get_distance_to_target(&self, use_auto: bool) -> f32 {
        let Some(automaton) = self.auto() else {
            return f32::MAX;
        };
        let mut l104 = [K_ZERO; 3];
        let mut l120 = [K_ZERO; 3];
        if use_auto {
            automaton.get_position(&mut l104);
        } else if !self.get_active_position(&mut l104) {
            return f32::MAX;
        }
        let target = self.current_target.borrow().clone();
        let result = match target {
            None => {
                let success_cond = self.sit().get_success_condition();
                if success_cond != 5 {
                    if success_cond != 2 {
                        return f32::MAX;
                    }
                    let city = ctx().city();
                    let city_width = city.cell_count_x().wrapping_shl(4).to_f32_lossy();
                    let city_height = city.cell_count_z().wrapping_shl(4).to_f32_lossy();
                    let (start_x, start_z) = (l104[0], l104[2]);
                    let right_gap = city_width - start_x;
                    let min_x = if start_x < right_gap { start_x } else { right_gap };
                    let top_gap = city_height - start_z;
                    let min_z = if start_z < top_gap { start_z } else { top_gap };
                    return if min_x < min_z { min_x } else { min_z };
                }
                let first = self.coverage_cells.borrow().iter().next().copied();
                let Some((x, y)) = first else {
                    return f32::MAX;
                };
                let city = ctx().city();
                let (mut cx, mut cz) = (K_ZERO, K_ZERO);
                city.cell_center_to_position(i32::from(x), i32::from(y), &mut cx, &mut cz);
                let start_y = l104[1];
                let dx = cx - l104[0];
                // Deliberate `v21 - v21`: a NaN or infinity must propagate.
                #[allow(clippy::eq_op)]
                let dy = start_y - start_y;
                let dz = cz - l104[2];
                dx * dx + dy * dy + dz * dz
            }
            Some(t) => {
                t.get_position(&mut l120);
                l120[1] = l104[1];
                let mut rect: Option<GridRect<i32>> = None;
                if self.sit().check_situation_flag(16) {
                    let Some(lm) = self.lot_manager.borrow().clone() else {
                        return f32::MAX;
                    };
                    let faf8 = self.target_landfill_zone.borrow().clone();
                    match faf8 {
                        None => {
                            if let Some(lot) = lm.get_occupant_lot(Some(&t)) {
                                let mut r = GridRect::default();
                                lot.get_bounding_rect(&mut r);
                                rect = Some(r);
                            }
                        }
                        Some(z) => rect = landfill_zone_rect(&*z),
                    }
                }
                if let Some(r) = rect {
                    return Self::distance_to_rect(&l104, &l120, &r);
                }
                let extent_x = l120[0] - l104[0];
                let extent_y = l120[1] - l104[1];
                let extent_z = l120[2] - l104[2];
                extent_x * extent_x + extent_y * extent_y + extent_z * extent_z
            }
        };
        result.sqrt()
    }

    /// Returns 60.0 without an active situation, an active automaton, a time-limit function reference of -2, or a Lua state. With flag 0x20, the situation's hook runs first. The time-limit function is called with the table, the distance to the target (`use_auto` set), and the speed; it must return one number, which is the limit. The speed is the first drive-parameter speed times 1000.0 along the automaton's group-template chain, else 22.222225189208984. The group template is read from the automaton directly here.
    pub fn get_time_limit_seconds_from_script(&self) -> f32 {
        let refs = self.rd(|s| s.script_refs);
        let (Some(sit), Some(au)) = (self.situation(), self.auto()) else {
            return 60.0;
        };
        if refs[6] == -2 {
            return 60.0;
        }
        let Some(lua) = self.lua.borrow().clone() else {
            return 60.0;
        };
        if sit.check_situation_flag(32) {
            let w = self.active_my_sim.borrow().clone();
            if let Some(w) = w {
                fbe8_slot68(&*w);
            }
        }
        let top = lua.get_top();
        lua.get_ref(refs[6]);
        let mut limit = 60.0f32;
        if lua.is_function(-1) {
            lua.get_ref(self.sit().get_script_table_ref());
            let distance = self.get_distance_to_target(true);
            lua.push_number(f64::from(distance));
            let mut speed = DEFAULT_SCRIPT_SPEED;
            let mut g = crate::automata::automaton_class(&au).get_automata_group_template();
            while let Some(t) = g {
                if let Some(s) = drive_params_speed(&t) {
                    speed = f64::from(s * 1000.0);
                    break;
                }
                g = t.parent.borrow().clone();
            }
            lua.push_number(speed);
            lua.call_protected(3, 1);
            if lua.is_number(-1) {
                limit = lua.to_number(-1).to_f32_lossy();
            }
        }
        lua.set_top(top);
        limit
    }

    /// Returns the target viewed as an automaton, or None, without keeping an extra reference.
    pub fn get_target_as_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        let t = self.current_target.borrow().clone()?;
        t.as_automaton()
    }

    /// Does nothing if the target is unchanged. Otherwise the old target is cleaned up: it is untracked in the situation indicator; an automaton target has its callback dropped, and any other target is removed from the data registry; the two effects are stopped and dropped; the target is stored, its counter is reset to 0, and the landfill zone is cleared. For a new target: it is tracked in the indicator (kind 5) and the indicator is flashed. The 'greenarrow' effect is created and, when the active automaton is farther than 0.001 away, aligned toward the target, turned a quarter about Y, placed 10 above the automaton, given flags (3, 5), and started. An automaton target gets flag 0x4000 set, a callback added and a registry registration; another target is added to the registry. For group 0x1406 with a landfill developer, the landfill zone of the target's cell is looked up. The zone's or lot's rectangle is shown with the '`mission_selection_red`' effect, given float parameters (x1, y1, x2 + 1, y2 + 1), and started. Finally the time limit is computed, a second counter is reset to 0, and the target is added to the target set.
    pub fn set_target(&self, occ: Option<&Rc<dyn OccupantInterface>>) {
        let old_target = self.current_target.borrow().clone();
        if opt_same(old_target.as_ref(), occ) {
            return;
        }
        let effects = ctx().try_effects_manager();
        let old_auto = match &old_target {
            None => None,
            Some(cur) => {
                let view = self.dispatch_vehicle_view.borrow().clone();
                if let Some(view) = view {
                    view.untrack_occupant(self.rd(|s| s.target_tracker_handle).cast_unsigned(), true);
                }
                match self.get_target_as_automaton() {
                    None => {
                        let l184 = gdr_service();
                        if let Some(gdr) = &l184 {
                            // The interface lookup (1, Object) of the old target, RemoveChildEntry, Release.
                            let unk: Rc<dyn Object> = cur.clone();
                            gdr.remove_child_entry(Some(&unk));
                        }
                        None
                    }
                    Some(a) => {
                        a.remove_callback(Some(&self.target_message2()));
                        Some(a)
                    }
                }
            }
        };
        let e = self.target_selection_effect.borrow().clone();
        if let Some(e) = e {
            e.stop(transition(0));
            drop(self.target_selection_effect.borrow_mut().take());
        }
        let e = self.green_arrow_effect.borrow().clone();
        if let Some(e) = e {
            e.stop(transition(0));
            drop(self.green_arrow_effect.borrow_mut().take());
        }
        drop(old_auto);
        assign_ref(&self.current_target, occ.cloned());
        self.put_target_tracker_handle(0);
        drop(self.target_landfill_zone.borrow_mut().take());
        let Some(cur) = self.current_target.borrow().clone() else {
            return;
        };
        let view = self.dispatch_vehicle_view.borrow().clone();
        if let Some(view) = view {
            let tracker = view.track_occupant(Some(&cur), DispatchVehicleView_TrackerType(5), 0, None);
            self.put_target_tracker_handle(tracker.cast_signed());
            view.flash_indicator(tracker, true, 1.0);
        }
        if let Some(em) = &effects {
            drop(self.green_arrow_effect.borrow_mut().take());
            let mut e: Option<Rc<dyn VisualEffectInterface>> = None;
            let ok = em.create_visual_effect_by_name("greenarrow", &mut e);
            *self.green_arrow_effect.borrow_mut() = e;
            if ok {
                let mut l152 = [K_ZERO; 3];
                let mut l256 = [K_ZERO; 3];
                cur.get_position(&mut l256);
                if let Some(au) = self.auto() {
                    au.get_position(&mut l152);
                    let zone = l256[0] - l152[0];
                    let cell_x = l256[1] - l152[1];
                    let cell_y = l256[2] - l152[2];
                    let half_w = (cell_y * cell_y + (zone * zone + cell_x * cell_x)).sqrt();
                    if half_w > 0.001 {
                        let half_h = K_ONE / half_w;
                        let m = ::av_scene3d::utilities::align_z_to_dir_with_y_up(&[
                            zone * half_h,
                            cell_x * half_h,
                            cell_y * half_h,
                        ]);
                        let c = QUARTER_TURN_COS;
                        let row = |r: usize| Vector3 {
                            x: m[3 * r] * c + m[3 * r + 2],
                            y: m[3 * r + 1],
                            z: m[3 * r + 2] * c - m[3 * r],
                        };
                        let mut l120 = effect_transform(3, 5, [l152[0], l152[1] + 10.0, l152[2]]);
                        l120.rot.rows = [row(0), row(1), row(2)];
                        let e = self
                            .green_arrow_effect
                            .borrow()
                            .clone()
                            .expect("CreateVisualEffectByName true without an effect: the original crashes");
                        e.set_source_transform(&l120);
                        e.start(transition(0));
                    }
                }
            }
        }
        let flag = self.get_target_as_automaton();
        match &flag {
            None => {
                let l176 = gdr_service();
                let me: Option<Rc<dyn Object>> = self.me.upgrade().map(|m| m as Rc<dyn Object>);
                gdr_add_occupant_node(&cur, me.as_ref(), l176.as_ref());
            }
            Some(a) => {
                a.set_automata_flag(0x4000, true);
                a.add_callback(Some(&self.target_message2()));
                a.register_in_game_data_registry();
            }
        }
        if cur.is_occupant_group(0x1406)
            && let Some(ld) = ctx().try_landfill_developer()
        {
            let mut l120 = [K_ZERO; 3];
            cur.get_position(&mut l120);
            let city = ctx().city();
            let (mut x, mut z) = (0i32, 0i32);
            city.position_to_cell(l120[0], l120[2], &mut x, &mut z);
            let time_limit = ld.get_landfill_zone_from_cell(x, z);
            assign_ref(&self.target_landfill_zone, time_limit);
        }
        let mut rect: Option<GridRect<i32>> = None;
        let faf8 = self.target_landfill_zone.borrow().clone();
        match faf8 {
            None => {
                if let Some(lm) = ctx().try_lot_manager()
                    && let Some(lot) = lm.get_occupant_lot(Some(&cur))
                {
                    let mut r = GridRect::default();
                    lot.get_bounding_rect(&mut r);
                    rect = Some(r);
                }
            }
            Some(z) => rect = landfill_zone_rect(&*z),
        }
        if let (Some(r), Some(em)) = (rect, &effects) {
            drop(self.target_selection_effect.borrow_mut().take());
            let mut e: Option<Rc<dyn VisualEffectInterface>> = None;
            let ok = em.create_visual_effect_by_name("mission_selection_red", &mut e);
            *self.target_selection_effect.borrow_mut() = e;
            if ok {
                let p = [
                    r.x1.to_f32_lossy(),
                    r.y1.to_f32_lossy(),
                    r.x2.wrapping_add(1).to_f32_lossy(),
                    r.y2.wrapping_add(1).to_f32_lossy(),
                ];
                let e = self
                    .target_selection_effect
                    .borrow()
                    .clone()
                    .expect("CreateVisualEffectByName true without an effect: the original crashes");
                e.set_float_params(VisualEffectParamType(12), &p);
                e.start(transition(1));
            }
        }
        let counter = self.get_time_limit_seconds_from_script();
        self.put_time_limit_seconds(counter);
        self.put_situation_time(0.0);
        self.used_targets.borrow_mut().insert(ByAddress(cur.clone()));
        drop(flag);
    }

    /// Draws a random index into the list (also for an empty list) and returns the occupant there, or None past the end.
    pub fn choose_random_occupant(
        &self,
        list: &mut Vec<Rc<dyn OccupantInterface>>,
    ) -> Option<Rc<dyn OccupantInterface>> {
        let idx = self.random.borrow_mut().random_uint32_uniform(list.len().trunc::<u32>());
        list.get(idx as usize).cloned()
    }

    /// Group 0x193a is answered from the sim's residence occupant when there is one. Otherwise, occupants are filtered by group at distance 0; with no occupant manager the answer is none. The filter first searches the view frustum's bounding box over all types; if that finds nothing, it searches everywhere (null box, type mask 10). If still nothing, returns None without releasing the list. Otherwise picks one at random and releases the list.
    pub fn find_occupant_by_group(&self, group: u32) -> Option<Rc<dyn OccupantInterface>> {
        if group == 0x193a {
            let w = self.active_my_sim.borrow().clone();
            if let Some(w) = w
                && let Some(picked) = fbe8_occupant_of_group(&*w, group)
            {
                return Some(picked);
            }
        }
        let groups = vec![group];
        let filter = OccupantFilterByGroupAndDistance::new(OccupantGroupOccupantFilter::new(0), 0.0, [K_ZERO; 3]);
        filter.base.set_group_id_vector(&groups);
        let fd: Rc<dyn OccupantFilterInterface> = filter.clone();
        let om = ctx().try_occupant_manager()?;
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let (mut a, mut b) = ([0.0f32; 3], [0.0f32; 3]);
        view_frustum_bounding_box(&mut a, &mut b);
        om.get_occupants_by_b_box_filter(&mut list, Some(&a), Some(&b), Some(&fd), u32::MAX);
        if list.is_empty() {
            om.get_occupants_by_b_box_filter(&mut list, None, None, Some(&fd), 10);
            if list.is_empty() {
                return None;
            }
        }
        let picked = self.choose_random_occupant(&mut list);
        om.release_occupant_list(&mut list);
        picked
    }

    /// Does nothing without an active situation. With no target sequence, uses the situation's target groups. With a sequence, the current index wraps to 0 when past its end, and the groups become just the sequence entry at that index. An empty sequence is not guarded.
    pub fn get_current_target_groups(&self, groups: &mut Vec<u32>) {
        let Some(sit) = self.situation() else {
            return;
        };
        if !sit.has_target_sequence() {
            let target_groups = sit.get_target_groups();
            groups.clear();
            groups.extend_from_slice(&target_groups);
            return;
        }
        let sequence = sit.get_target_sequence();
        if self.current_target_index.get() as usize >= sequence.len() {
            self.current_target_index.set(0);
        }
        groups.resize(1, 0);
        groups[0] = *sequence
            .get(self.current_target_index.get() as usize)
            .expect("empty target sequence: the original reads past the end");
    }

    /// Returns None without an active situation. Otherwise calls the function with the table and a new table holding the groups, expecting one result. The result is a registry node; it yields the occupant if it is one. The stack top is restored.
    pub fn call_target_script_function(&self, func_ref: i32, groups: &[u32]) -> Option<Rc<dyn OccupantInterface>> {
        let sit = self.situation()?;
        let lua = self.lua.borrow().clone().expect("+0x40 cISCLua null: the original crashes");
        let top = lua.get_top();
        lua.get_ref(func_ref);
        let mut l56: Option<Rc<dyn OccupantInterface>> = None;
        if lua.is_function(-1) {
            lua.get_ref(sit.get_script_table_ref());
            lua.new_table();
            let table_idx = lua.get_top();
            for &g in groups {
                lua.push_number(f64::from(g));
                lua.set_table(table_idx);
            }
            lua.call_protected(2, 1);
            let l64 = gdr_service();
            let node = lua.to_data_registry_node(l64.as_ref(), -1);
            if let Some(n) = node.as_ref() {
                l56 = registry_node_occupant(n);
            }
            drop(l64);
        }
        lua.set_top(top);
        l56
    }

    /// With an active situation and automaton: collects the instances of the evade-list groups into a set. For each instance, in set order, with behaviour 52 whose state chases the active automaton (other states never match), at the automaton's height and within the squared evade distance, the evade timer grows by dt; when timer * 0.001 reaches the evade timeout, the status becomes 2. With no chaser in range, the timer is reset to 0. The automaton set is released on every path, `HandleStatusChanged` is called, and the status is returned.
    pub fn check_evade_list_success(&self, dt: f32) -> i32 {
        let mut status = self.rd(|s| s.current_status);
        if let (Some(sit), Some(automaton)) = (self.situation(), self.auto()) {
            let mut l72_f14 = dt;
            let mut l88 = [K_ZERO; 3];
            automaton.get_position(&mut l88);
            let mut l136: TrackedAutomata = UnorderedSet::new();
            let evade_list = sit.get_evade_list();
            self.get_instances_of_group(&evade_list, &mut l136);
            let evade_dist = self.sit().get_evade_distance();
            let vm = || ctx().vehicle_manager();
            if !l136.is_empty() {
                let d2 = evade_dist * evade_dist;
                let mut l72 = [K_ZERO; 3];
                let cands = automata_in_creation_order(&l136);
                for cand in &cands {
                    if cand.get_behavior() != 52 {
                        continue;
                    }
                    let st = cand.get_state().expect("tAutomataState null: the original crashes");
                    let chased =
                        st.borrow().as_state::<crate::automata::AutomataStateChase>().and_then(|s| s.target.clone());
                    if !opt_same(chased.as_ref(), self.auto().as_ref()) {
                        continue;
                    }
                    cand.get_position(&mut l72);
                    l72[1] = l88[1];
                    let evade_dist = GeometryUtilities::length_of_line_squared(&l72, &l88);
                    if d2 >= evade_dist {
                        let new_timer = l72_f14 + self.rd(|s| s.evade_time_ms);
                        l72_f14 = new_timer;
                        self.put_evade_time_ms(new_timer);
                        let evade_dist = self.sit().get_evade_timeout();
                        let timeout_s = l72_f14 * 0.001;
                        if timeout_s >= evade_dist {
                            status = 2;
                        }
                        vm().release_automaton_set(&mut l136);
                        drop(l136);
                        self.handle_status_changed(status);
                        return status;
                    }
                }
            }
            self.put_evade_time_ms(0.0);
            vm().release_automaton_set(&mut l136);
            drop(l136);
        }
        self.handle_status_changed(status);
        status
    }
}

// =============================================================================================
// R-O1-02d: the network and zone coverage cells (InitNetworkCoverageCells, InitZoneCoverageCells,
// FloodFillWaterZone, FloodFillIsGoodCell).
// =============================================================================================

/// A set of cell positions, used for the coverage cells and for the per-candidate local set
/// built by `InitZoneCoverageCells`.
pub type CellSet = UnorderedSet<(u16, u16), HashCellPoint>;

/// Models the node order of a libc++-style hash set under multi-insert, rehash and a max load factor of 1.0, so that `assign_cell_set` reproduces the same iteration order. The framework's set type does not expose multi-insert, so the same steps are modelled here.
struct CellMultiInsertModel {
    /// Nodes: key, hash, next. Index 0 is the before-begin anchor (`__p1_.first()`).
    nodes: Vec<((u16, u16), usize, usize)>,
    /// Per bucket, the node before the bucket's run.
    buckets: Vec<usize>,
    size: usize,
}

const CELL_NIL: usize = usize::MAX;
/// `max_load_factor` of both sets (the libc++ default; the framework's sets have no other).
const CELL_MLF: f32 = 1.0;

impl CellMultiInsertModel {
    /// The detached table of `__assign_multi`: `bc` buckets, all empty, no nodes.
    fn new(bc: usize) -> Self {
        Self { nodes: vec![((0, 0), 0, CELL_NIL)], buckets: vec![CELL_NIL; bc], size: 0 }
    }
    /// `__constrain_hash`.
    fn constrain(h: usize, bc: usize) -> usize {
        if bc.is_power_of_two() { h & (bc - 1) } else { h % bc }
    }
    /// `__is_hash_power2`.
    fn is_hash_power2(bc: usize) -> bool {
        bc > 2 && bc.is_power_of_two()
    }
    /// `rehash(n)` on the growth path (n is always above the bucket count there): 1 becomes 2,
    /// other non-powers of two the next prime.
    fn rehash(&mut self, mut n: usize) {
        if n == 1 {
            n = 2;
        } else if n & n.wrapping_sub(1) != 0 {
            n = framework::libcxx::next_prime(n);
        }
        if n > self.buckets.len() {
            self.do_rehash(n);
        }
    }
    /// `__rehash(nbc)`: one walk; a node whose bucket already started moves (with its run of equal
    /// keys) to the front of that bucket.
    fn do_rehash(&mut self, nbc: usize) {
        self.buckets = vec![CELL_NIL; nbc];
        let mut pp = 0;
        let mut cp = self.nodes[pp].2;
        if cp == CELL_NIL {
            return;
        }
        let mut chash = Self::constrain(self.nodes[cp].1, nbc);
        self.buckets[chash] = pp;
        let mut phash = chash;
        pp = cp;
        cp = self.nodes[cp].2;
        while cp != CELL_NIL {
            chash = Self::constrain(self.nodes[cp].1, nbc);
            if chash == phash {
                pp = cp;
            } else if self.buckets[chash] == CELL_NIL {
                self.buckets[chash] = pp;
                pp = cp;
                phash = chash;
            } else {
                let mut np = cp;
                while self.nodes[np].2 != CELL_NIL && self.nodes[cp].0 == self.nodes[self.nodes[np].2].0 {
                    np = self.nodes[np].2;
                }
                self.nodes[pp].2 = self.nodes[np].2;
                let b = self.buckets[chash];
                self.nodes[np].2 = self.nodes[b].2;
                self.nodes[b].2 = cp;
            }
            cp = self.nodes[pp].2;
        }
    }
    /// `__node_insert_multi`: grows first (`size + 1 > bc * 1.0` or no buckets), then the node goes
    /// after the last of a run of equal keys in its bucket, at the end of the bucket's run without
    /// one, or at the front of the list into an empty bucket.
    fn insert_multi(&mut self, k: (u16, u16)) {
        let hash = HashCellPoint::hash(&k);
        let bc = self.buckets.len();
        if (self.size + 1).to_f32_lossy() > bc.to_f32_lossy() * CELL_MLF || bc == 0 {
            let want = ((self.size + 1).to_f32_lossy() / CELL_MLF).ceil().trunc_sat::<usize>();
            self.rehash((2 * bc + usize::from(!Self::is_hash_power2(bc))).max(want));
        }
        let bc = self.buckets.len();
        let chash = Self::constrain(hash, bc);
        let cp = self.nodes.len();
        self.nodes.push((k, hash, CELL_NIL));
        let mut pn = self.buckets[chash];
        if pn == CELL_NIL {
            self.nodes[cp].2 = self.nodes[0].2;
            self.nodes[0].2 = cp;
            self.buckets[chash] = 0;
            let nx = self.nodes[cp].2;
            if nx != CELL_NIL {
                let h = Self::constrain(self.nodes[nx].1, bc);
                self.buckets[h] = cp;
            }
        } else {
            let mut found = false;
            loop {
                let nx = self.nodes[pn].2;
                if nx == CELL_NIL || Self::constrain(self.nodes[nx].1, bc) != chash {
                    break;
                }
                let eq = self.nodes[nx].1 == hash && self.nodes[nx].0 == k;
                if found != eq {
                    if found {
                        break;
                    }
                    found = true;
                }
                pn = nx;
            }
            self.nodes[cp].2 = self.nodes[pn].2;
            self.nodes[pn].2 = cp;
            let nx = self.nodes[cp].2;
            if nx != CELL_NIL {
                let nh = Self::constrain(self.nodes[nx].1, bc);
                if nh != chash {
                    self.buckets[nh] = cp;
                }
            }
        }
        self.size += 1;
    }
    /// The keys in list order.
    fn order(&self) -> Vec<(u16, u16)> {
        let mut out = Vec::with_capacity(self.size);
        let mut i = self.nodes[0].2;
        while i != CELL_NIL {
            out.push(self.nodes[i].0);
            i = self.nodes[i].2;
        }
        out
    }
}

/// Copies a cell set with the original's iteration order. Self-assignment does nothing. Otherwise the destination keeps its bucket count and is emptied, then each source element is multi-inserted in source order. The set is rebuilt in the resulting order: emptied, rehashed to the final bucket count, then each bucket's run is re-inserted from the last run to the first, and within a run from the last node to the first. Both sets have max load factor 1.0, so the copied value changes nothing.
pub fn assign_cell_set(dst: &mut CellSet, src: &CellSet) {
    let mut m = CellMultiInsertModel::new(dst.bucket_count());
    for k in src.iter() {
        m.insert_multi(*k);
    }
    let bc = m.buckets.len();
    let order = m.order();
    dst.clear();
    dst.rehash(bc);
    let mut runs: Vec<&[(u16, u16)]> = Vec::new();
    let mut s = 0;
    for i in 1..=order.len() {
        if i == order.len()
            || CellMultiInsertModel::constrain(HashCellPoint::hash(&order[i]), bc)
                != CellMultiInsertModel::constrain(HashCellPoint::hash(&order[s]), bc)
        {
            runs.push(&order[s..i]);
            s = i;
        }
    }
    for run in runs.iter().rev() {
        for k in run.iter().rev() {
            dst.insert(*k);
        }
    }
    debug_assert_eq!(dst.bucket_count(), bc);
    debug_assert!(dst.iter().eq(order.iter()));
}

impl CitySituationManager {
    /// False once the count has reached the limit, or when x or y is outside the grid (a step left of 0 wraps to 65535 and fails here). The grid value at the cell must equal the zone type. The answer is then whether the surface water is navigable at that cell; a missing surface water would crash. The set is not read.
    #[allow(clippy::too_many_arguments)]
    pub fn flood_fill_is_good_cell(
        &self,
        p: &(u16, u16),
        zone: ZoneManager_ZoneType,
        _set: &CellSet,
        count: &u32,
        max: u32,
        width: i32,
        height: i32,
        grid: &dyn SimGridInterface<i8>,
    ) -> bool {
        if *count >= max || i32::from(p.0) >= width || i32::from(p.1) >= height {
            return false;
        }
        if i32::from(grid.get_cell_value(i32::from(p.0), i32::from(p.1))) != zone.0.cast_signed() {
            return false;
        }
        ctx().surface_water().is_navigable(i32::from(p.0), i32::from(p.1), 2, None)
    }

    /// Flood-fills water cells outward from (x, y). The cell must pass the good-cell test, else false. If it is not yet in the set, it is inserted and counted. Then its neighbours at x-1, y-1, x+1 and y+1 (each truncated to 16 bits) that pass the test are inserted and counted, even if already present. The same four neighbours are then recursed into without their own test; recursion ends because each call stops at the good-cell test as the count grows. The result is that of the last recursive call, which ends false, and callers ignore it.
    #[allow(clippy::too_many_arguments)]
    pub fn flood_fill_water_zone(
        &self,
        x: i32,
        y: i32,
        zone: ZoneManager_ZoneType,
        set: &mut CellSet,
        count: &mut u32,
        max: u32,
        width: i32,
        height: i32,
        grid: &dyn SimGridInterface<i8>,
    ) -> bool {
        let p = (x.trunc::<u16>(), y.trunc::<u16>());
        if !self.flood_fill_is_good_cell(&p, zone, set, count, max, width, height, grid) {
            return false;
        }
        if !set.contains(&p) {
            set.insert(p);
            *count = count.wrapping_add(1);
        }
        let near = [
            (x.wrapping_sub(1).trunc::<u16>(), y.trunc::<u16>()),
            (x.trunc::<u16>(), y.wrapping_sub(1).trunc::<u16>()),
            (x.wrapping_add(1).trunc::<u16>(), y.trunc::<u16>()),
            (x.trunc::<u16>(), y.wrapping_add(1).trunc::<u16>()),
        ];
        for q in near {
            if self.flood_fill_is_good_cell(&q, zone, set, count, max, width, height, grid) {
                set.insert(q);
                *count = count.wrapping_add(1);
            }
        }
        self.flood_fill_water_zone(x.wrapping_sub(1), y, zone, set, count, max, width, height, grid);
        self.flood_fill_water_zone(x, y.wrapping_sub(1), zone, set, count, max, width, height, grid);
        self.flood_fill_water_zone(x.wrapping_add(1), y, zone, set, count, max, width, height, grid);
        self.flood_fill_water_zone(x, y.wrapping_add(1), zone, set, count, max, width, height, grid)
    }

    /// Fills the network coverage cells around the active automaton. Queries occupants of the coverage network type in a box around the automaton, bounded by the squared minimum and maximum target distances, spanning the full height. If none are found, stops without releasing the list. Otherwise picks one at random; if it is a network occupant, its cell becomes the start. A random budget is drawn between the coverage cell min and max, raised to at least 8 and capped at 50. A random starting direction is then picked, and the coverage network is walked from the start cell in that direction and the next directions (mod 4), at most four, while budget remains. The occupant list is released last. The traffic network map is held for the duration but not used.
    pub fn init_network_coverage_cells(&self) {
        let max_dist = self.sit().get_max_target_distance();
        let min_dist = self.sit().get_min_target_distance();
        let om = ctx().try_occupant_manager();
        let net_type = self.sit().get_coverage_network_type().cast_unsigned();
        let filter = OccupantFilterByNetworkFlags::new(0, 0.0, [K_ZERO; 3]);
        let min_sq = min_dist * min_dist;
        filter.put_distance_squared(min_sq);
        filter.put_network_flags(net_type);
        let mut center = [0f32; 3];
        self.auto_x().get_position(&mut center);
        filter.put_center(center);
        let mut lo = [0f32; 3];
        self.auto_x().get_position(&mut lo);
        let mut hi = [0f32; 3];
        self.auto_x().get_position(&mut hi);
        let max_sq = max_dist * max_dist;
        lo[0] -= max_sq;
        lo[1] = f32::from_bits(0xff7f_ffff);
        lo[2] -= max_sq;
        hi[0] += max_sq;
        hi[1] = f32::from_bits(0x7f7f_ffff);
        hi[2] += max_sq;
        let om = om.expect("SL::spOccupantManager null: the original crashes");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let fd: Rc<dyn OccupantFilterInterface> = filter.clone();
        let ok = om.get_occupants_by_b_box_filter(&mut list, Some(&lo), Some(&hi), Some(&fd), 0xffff_ffff);
        if list.is_empty() || !ok {
            return;
        }
        let _tnm = ctx().try_traffic_network_map();
        if let Some(occ) = self.choose_random_occupant(&mut list)
            && let Some(net) = occ.as_network_occupant()
        {
            let (mut x, mut y) = (0u32, 0u32);
            net.get_occupied_cell(&mut x, &mut y);
            let p = (x.trunc::<u16>(), y.trunc::<u16>());
            self.coverage_cells.borrow_mut().insert(p);
            let cells_min = self.sit().get_coverage_cells_min();
            let cells_max = self.sit().get_coverage_cells_max();
            let mut budget = self.random.borrow_mut().random_sint32_range_uniform(cells_min, cells_max).cast_unsigned();
            if budget <= 7 {
                budget = 8;
            } else if budget >= 51 {
                budget = 50;
            }
            let start_dir = self.random.borrow_mut().random_uint32_uniform(4);
            let mut i = 1u32;
            loop {
                self.walk_coverage_network(
                    p,
                    (start_dir.wrapping_add(i).wrapping_sub(1) & 3) as u8,
                    net_type,
                    &mut budget,
                );
                if i > 3 {
                    break;
                }
                i += 1;
                if budget == 0 {
                    break;
                }
            }
        }
        om.release_occupant_list(&mut list);
    }

    /// Builds the zone coverage cells around the active automaton's cell. The radius is the maximum target distance, or the city width when that is below 1.0. The coverage type is read and, for type 1, the coverage zone. The cell count is bounded between the minimum and maximum coverage cells, with the maximum capped at the map size. The centre and corner cells come from the automaton's position and are clamped to the map. A spiral from the centre over the radius rectangle skips cells inside the minimum-distance rectangle and looks for cells with the zone; each one seeds a set. For type 6 the set is a water flood fill. Otherwise a second spiral over the whole map collects cells that have the zone, no water and, for type 5, no traffic-network tile, up to the maximum; a cell that fails pulls that side of the spiral's bounds in, unless it lies on the start's row or column. A set whose size is within [min, max] becomes the coverage cells and the search stops; otherwise it is dropped and the search goes on. A null grid, terrain or (for type 5) traffic network crashes. Nothing is returned.
    pub fn init_zone_coverage_cells(&self) {
        let zm = ctx().zone_manager();
        let grid = zm.get_zone_grid();
        let tnm = ctx().try_traffic_network_map();
        let city = ctx().city();
        let w = city.cell_count_x();
        let h = city.cell_count_z();
        let min_d = self.sit().get_min_target_distance();
        let mut r = self.sit().get_max_target_distance();
        if 1.0f32 > r {
            let fw = w.to_f32_lossy();
            r = city.cell_width_x() * fw;
        }
        let ctype = self.sit().get_coverage_type();
        let zone = if ctype == 1 { self.sit().get_coverage_zone() } else { 0 };
        let cmin = self.sit().get_coverage_cells_min().cast_unsigned();
        let cmax = self.sit().get_coverage_cells_max().cast_unsigned();
        let total = (h.cast_unsigned()).wrapping_mul(w.cast_unsigned());
        let max_cells = if cmax.wrapping_sub(1) < total { cmax } else { total };
        let min_cells = if cmin > max_cells { max_cells } else { cmin };
        let mut pos = [K_ZERO; 3];
        self.auto_x().get_position(&mut pos);
        let (mut cx, mut cy) = (0i32, 0i32);
        city.position_to_cell(pos[0], pos[2], &mut cx, &mut cy);
        let (mut ax1, mut ay1, mut ax2, mut ay2) = (0i32, 0i32, 0i32, 0i32);
        city.position_to_cell(pos[0] - r, pos[2] - r, &mut ax1, &mut ay1);
        city.position_to_cell(pos[0] + r, r + pos[2], &mut ax2, &mut ay2);
        let (mut bx1, mut by1, mut bx2, mut by2) = (0i32, 0i32, 0i32, 0i32);
        city.position_to_cell(pos[0] - min_d, pos[2] - min_d, &mut bx1, &mut by1);
        city.position_to_cell(pos[0] + min_d, pos[2] + min_d, &mut bx2, &mut by2);
        let wm1 = w.wrapping_sub(1);
        let hm1 = h.wrapping_sub(1);
        let clamp = |v: i32, m: i32| {
            if v < 0 {
                0
            } else if v > m {
                m
            } else {
                v
            }
        };
        let (ax1, ay1, ax2, ay2) = (clamp(ax1, wm1), clamp(ay1, hm1), clamp(ax2, wm1), clamp(ay2, hm1));
        let (bx1, by1, bx2, by2) = (clamp(bx1, wm1), clamp(by1, hm1), clamp(bx2, wm1), clamp(by2, hm1));
        let x2 = if ax1 > ax2 { ax1 } else { ax2 };
        let y2 = if ay2 < ay1 { ay1 } else { ay2 };
        let mut it = crate::watercraft::SpiralIterator {
            cur_x: cx,
            cur_z: cy,
            leg_end_x: cx.wrapping_add(1),
            leg_end_z: cy,
            min_x: ax1,
            min_z: ay1,
            max_x: x2,
            max_z: y2,
            mode: 1,
            leg_len: 1,
            state: 0,
            axis: 1,
            blocked_mask: 0,
            ring_counter: 0,
        };
        if ax1 > cx || ay1 > cy || x2 < cx || y2 < cy {
            it.state = 2;
            it.blocked_mask = 15;
        }
        let (mut x, mut y) = (0i32, 0i32);
        loop {
            if !it.get_next(&mut x, &mut y) {
                return;
            }
            if x >= bx1 && x <= bx2 && y >= by1 && y <= by2 {
                continue;
            }
            let g = grid.as_ref().expect("GetZoneGrid null: the original crashes");
            if i32::from(g.get_cell_value(x, y)) != zone {
                continue;
            }
            let mut local = CellSet::new();
            let mut count = 0u32;
            if ctype == 6 {
                self.flood_fill_water_zone(
                    x,
                    y,
                    ZoneManager_ZoneType(zone.cast_unsigned()),
                    &mut local,
                    &mut count,
                    max_cells,
                    w,
                    h,
                    &**g,
                );
            } else {
                let mut it2 = crate::watercraft::SpiralIterator {
                    cur_x: x,
                    cur_z: y,
                    leg_end_x: x.wrapping_add(1),
                    leg_end_z: y,
                    min_x: 0,
                    min_z: 0,
                    max_x: if w > 0 { wm1 } else { 0 },
                    max_z: if h > 0 { hm1 } else { 0 },
                    mode: 1,
                    leg_len: 1,
                    state: 0,
                    axis: 1,
                    blocked_mask: 0,
                    ring_counter: 0,
                };
                // -0x68..-0x5c: x1, y1, x2, y2.
                let mut rect = [0i32, 0, wm1, hm1];
                let (mut nx, mut ny) = (0i32, 0i32);
                loop {
                    let got = it2.get_next(&mut nx, &mut ny);
                    if !(got && count < max_cells) {
                        break;
                    }
                    let good = i32::from(g.get_cell_value(nx, ny)) == zone
                        && !ctx().terrain().cell_has_water(nx.cast_unsigned(), ny.cast_unsigned())
                        && (ctype != 5
                            || tnm
                                .as_ref()
                                .expect("SL::spTrafficNetworkMap null: the original crashes")
                                .safe_get_tile_info_at_cell(nx, ny)
                                .is_none());
                    if good {
                        local.insert((nx.trunc::<u16>(), ny.trunc::<u16>()));
                        count = count.wrapping_add(1);
                        continue;
                    }
                    if nx > x {
                        rect[2] = nx;
                    } else if nx < x {
                        rect[0] = nx;
                    }
                    if ny > y {
                        rect[3] = ny;
                    } else if ny < y {
                        rect[1] = ny;
                    }
                    it2.min_x = rect[0];
                    it2.min_z = rect[1];
                    it2.max_x = rect[2];
                    it2.max_z = rect[3];
                    if rect[2] < rect[0] {
                        it2.max_x = rect[0];
                    }
                    if rect[3] < rect[1] {
                        it2.max_z = rect[1];
                    }
                }
            }
            if count >= min_cells && count <= max_cells {
                assign_cell_set(&mut self.coverage_cells.borrow_mut(), &local);
                return;
            }
        }
    }
}

// =============================================================================================
// R-O1-02e: InitCoverageCells, CreateTarget, InitiateSituation, ActivateSituation, EndSituation,
// InitiatePlayerDriveMode, HandleSituationCancelled, HandleJoyride, DoWinProcMessage, Write, Read.
// =============================================================================================

/// Message posted to self when a situation is initiated.
pub const MSG_CSM_SITUATION_INITIATED: u32 = <msg::CsmSituationInitiated as MessageId>::ID;
/// Message sent to activate a situation, with data 1.
pub const MSG_CSM_SITUATION_ACTIVATED: u32 = <msg::CsmSituationActivated as MessageId>::ID;
/// Message posted when the dialog is closed during the countdown.
pub const MSG_CSM_DIALOG_CLOSED: u32 = <msg::CsmDialogClosed as MessageId>::ID;
/// Window parameter key holding the joyride automaton in the dialog.
pub const PARAM_CSM_JOYRIDE_AUTOMATON: u32 = 0x8bb6_96c1;
/// Window parameter key under which the dialog stores its advice.
pub const PARAM_CSM_ADVICE: u32 = 0xea9f_13c0;
/// The id of the player drive view input control (InitiatePlayerDriveMode(false)).
pub const VIEW_INPUT_CONTROL_PLAYER_DRIVE_ID: u32 = 0x2b70_9676;
/// The flags `CreateTarget` hands to `GetRandomCreationPoint` and `CreateAutomaton` (0x02010002).
const CREATE_TARGET_FLAGS: u32 = 0x0201_0002;
/// The command message of the dialog buttons (type 3, p1 0x287259f6, p2 = the button).
const DIALOG_COMMAND_P1: u64 = 0x2872_59f6;
/// The HTML link message (type 0xe4a85d91, p2 = the StringInterface* URL, `Message::obj` here).
const DIALOG_HTML_LINK: u32 = 0xe4a8_5d91;

/// Enters player drive view for the given automaton, reporting to the target. Called when player drive mode starts, with this manager as the target.
fn enter_player_drive_view(a: Option<&Rc<dyn AutomatonInterface>>, target: &TargetRef) {
    crate::automata::AutomataManager::enter_player_drive_view(a, Some(target));
}

/// Leaves player drive mode: if the 3D view and its current view input control exist, removes the control with id 0x2b709676 without the flag set.
fn view3d_leave_player_drive() {
    let Some(v) = ctx().try_view3d() else { return };
    let Some(c) = v.get_current_view_input_control() else { return };
    if c.get_id() == VIEW_INPUT_CONTROL_PLAYER_DRIVE_ID {
        v.remove_current_view_input_control(false);
    }
}

/// Hides the mission status panel of the 3D view window. The 3D view is assumed present; there is no null check.
fn view3d_slot57() {
    ctx().view3d().hide_mission_status_panel();
}

/// The joyride dialog param holds the automaton as a generic unknown pointer, stored there by `SetupDialog`, which also publishes the automaton so that this lookup finds it again.
fn joyride_automaton(v: &av_win::rz::SharedVariant) -> Option<Rc<dyn AutomatonInterface>> {
    let u = v.borrow().as_unknown()?;
    framework::concrete_slot::role_of::<dyn AutomatonInterface, _>(&u)
}

/// Midpoint of min and max: `(u32)(max - min)` is halved, with the sign bit added first so a negative difference rounds toward zero, then min is added.
fn coverage_center(min: i32, max: i32) -> u16 {
    let d = max.wrapping_sub(min).cast_unsigned();
    ((d.wrapping_add(d >> 31) >> 1).wrapping_add(min.cast_unsigned())).trunc::<u16>()
}

impl CitySituationManager {
    pub fn init_coverage_cells(&self) -> bool {
        self.init_coverage_cells_with(&|s: &Self| s.update_coverage_target())
    }

    /// The update callback is supplied by the caller (tests pass a stub). The coverage cell set is cleared. With no situation or automaton the result is false.
    /// Cells are chosen by coverage type: 1, 5 and 6 use zone cells; 2 uses lot cells; 3 uses network cells; 4 uses every cell of the coverage rect, with x as the outer loop and y as the inner loop, both inclusive, compared as u16; 7 uses the coverage cell list points shifted by half the city's cell count in x and z (the set is cleared again). Other types add nothing.
    /// The cell count is stored and a companion field is zeroed.
    /// With cells and an effects manager, each cell in the set's order gets its min and max of x and y. The 'max y' is deliberately computed as a second minimum, and that is kept. The coverage type is read again: type 6 uses the `mission_selection_water_yellow` effect, other types use `mission_selection_yellow`. The previous effect is released, a new visual effect is created, and when one is returned its float params are set to {x, y, x+1, y+1} at index 12 with a count of 4 and it is started. Each effect is inserted into the effects map only if not already present.
    /// The centers are computed, the update callback runs, and the result is whether the cell count is non-zero. Without an effects manager the result is just whether the count is non-zero.
    pub fn init_coverage_cells_with(&self, update: &dyn Fn(&Self)) -> bool {
        self.coverage_cells.borrow_mut().clear();
        let (Some(sit), Some(_)) = (self.situation(), self.auto()) else {
            return false;
        };
        match sit.get_coverage_type() {
            1 | 5 | 6 => self.init_zone_coverage_cells(),
            2 => self.init_lot_coverage_cells(),
            3 => self.init_network_coverage_cells(),
            4 => {
                let r = sit.get_coverage_rect();
                let mut x = r.x1;
                if x <= r.x2 {
                    loop {
                        if r.y1 <= r.y2 {
                            let mut y = r.y1;
                            loop {
                                self.coverage_cells.borrow_mut().insert((x, y));
                                y = y.wrapping_add(1);
                                if y > r.y2 {
                                    break;
                                }
                            }
                        }
                        x = x.wrapping_add(1);
                        if x > r.x2 {
                            break;
                        }
                    }
                }
            }
            7 => {
                let city = ctx().city();
                let w = city.cell_count_x();
                let h = city.cell_count_z();
                self.coverage_cells.borrow_mut().clear();
                let list = sit.get_cell_coverage_list();
                let (hw, hh) = (w / 2, h / 2);
                for p in &list {
                    let key = ((i32::from(p.x) + hw).trunc::<u16>(), (hh + i32::from(p.y)).trunc::<u16>());
                    if !self.coverage_cells.borrow().contains(&key) {
                        self.coverage_cells.borrow_mut().insert(key);
                    }
                }
            }
            _ => {}
        }
        let n = self.coverage_cells.borrow().len().trunc::<u32>();
        self.put_total_cell_count(n);
        self.put_covered_cell_count(0);
        if n == 0 {
            return false;
        }
        let Some(em) = ctx().try_effects_manager() else {
            return true;
        };
        let cells: Vec<(u16, u16)> = self.coverage_cells.borrow().iter().copied().collect();
        let mut effect: Option<Rc<dyn VisualEffectInterface>> = None;
        let (x0, y0) = (i32::from(cells[0].0), i32::from(cells[0].1));
        let (mut minx, mut maxx, mut miny, mut maxy) = (x0, x0, y0, y0);
        for &(x, y) in &cells {
            let (xi, yi) = (i32::from(x), i32::from(y));
            if minx > xi {
                minx = xi;
            }
            if maxx < xi {
                maxx = xi;
            }
            if miny > yi {
                miny = yi;
            }
            if maxy > yi {
                maxy = yi;
            }
            let t = self.sit().get_coverage_type();
            effect = None;
            let name = if t == 6 { "mission_selection_water_yellow" } else { "mission_selection_yellow" };
            if em.create_visual_effect_by_name(name, &mut effect) {
                let e = effect.clone().expect("CreateVisualEffect true with a null effect: the original crashes");
                e.set_float_params(
                    VisualEffectParamType(12),
                    &[xi.to_f32_lossy(), yi.to_f32_lossy(), (xi + 1).to_f32_lossy(), (yi + 1).to_f32_lossy()],
                );
                e.start(VisualEffectTransitionType(0));
                self.coverage_cell_effects.borrow_mut().insert((x, y), Some(e));
            }
        }
        let cx = coverage_center(minx, maxx);
        let cy = coverage_center(miny, maxy);
        self.put_coverage_center_cell(u32::from(cx) | u32::from(cy) << 16);
        update(self);
        drop(effect);
        self.rd(|s| s.total_cell_count) != 0
    }

    /// Returns null when there is no situation or automaton. Otherwise it gets the target groups. If the script reference is set (not -2), the target script function picks the occupant.
    /// Otherwise, or when that gives nothing, each automata manager is tried in order. The position comes from the active automaton, with `k_zero` as the source. For each group a random creation point is found between the min and max target distances, and an automaton is created there. The first automaton created ends the search, and its occupant is the result. A null manager with groups present is not handled and would crash.
    /// With `set`, the result becomes the target. Any result also sets a related flag. The occupant is returned as an `Rc`.
    pub fn create_target(&self, set: bool) -> Option<Rc<dyn OccupantInterface>> {
        let (Some(_), Some(_)) = (self.situation(), self.auto()) else {
            return None;
        };
        let mut groups: Vec<u32> = Vec::new();
        self.get_current_target_groups(&mut groups);
        let fbdc = self.rd(|s| s.script_refs)[4];
        let mut target = if fbdc == -2 { None } else { self.call_target_script_function(fbdc, &groups) };
        if target.is_none() {
            let managers: Vec<Option<Rc<dyn AutomataManagerInterface>>> = self.automata_managers.borrow().clone();
            let mut created: Option<Rc<dyn AutomatonInterface>> = None;
            for manager in &managers {
                let mut pos = [K_ZERO; 3];
                self.auto_x().get_position(&mut pos);
                let mut out = Vector3 { x: K_ZERO, y: K_ZERO, z: K_ZERO };
                for &g in &groups {
                    let m = manager.as_ref().expect("null automata manager: the original crashes");
                    let min_d = self.sit().get_min_target_distance();
                    let max_d = self.sit().get_max_target_distance();
                    let p = Vector3 { x: pos[0], y: pos[1], z: pos[2] };
                    created = if m.get_random_creation_point(g, &p, min_d, max_d, &mut out, CREATE_TARGET_FLAGS, None) {
                        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                        m.create_automaton(g, &out, CREATE_TARGET_FLAGS, &key, None, 255, None)
                    } else {
                        None
                    };
                    if created.is_some() {
                        break;
                    }
                }
                if created.is_some() {
                    break;
                }
            }
            target = created.and_then(|a| a.as_occupant());
        }
        if let Some(o) = &target {
            if set {
                self.set_target(Some(o));
            }
            self.put_target_created_flag(1);
        }
        target
    }

    /// If the same situation is already active the result is false. Otherwise the old situation is deactivated and the new one stored. A null situation gives false.
    /// Status is set to 4, two fields are zeroed, and with flag 32 the active UI sim index is saved from the agent simulator.
    /// `SetActiveAutomaton` is called. With no automaton, status becomes 5, message `0xebb67ef7` is posted with no automaton, and the result is false.
    /// Script references are initialised, then by success condition: 5 runs `InitCoverageCells`, 2 gives true, and anything else sets numTargets to 1 (or the target sequence size when a sequence exists) and zeroes a field. With flag 0x100, CreateTarget(true) is used. Otherwise FindTarget(true) is tried, and if that fails with flag 1, CreateTarget(true) is tried. The result is whether a target exists.
    /// With `post`, message `0xebb67ef7` is posted with the automaton. Otherwise status becomes 5 and the message is posted with no automaton.
    pub fn initiate_situation(
        &self,
        advice: Option<&Rc<dyn CitySituationAdviceInterface>>,
        a: Option<&Rc<dyn AutomatonInterface>>,
        post: bool,
    ) -> bool {
        if opt_same(self.situation().as_ref(), advice) {
            return false;
        }
        self.deactivate_situation();
        assign_ref(&self.active_situation, advice.cloned());
        let Some(sit) = self.situation() else {
            return false;
        };
        self.put_current_status(4);
        self.put_end_delay(0.0);
        self.put_end_sfx_played(0);
        if sit.check_situation_flag(32) {
            let sim = self.my_sim_agent_simulator.borrow().clone().expect("+0xa90 null: the original crashes");
            let mut idx = self.rd(|s| s.active_ui_panel_sim_index);
            let panel_sim = sim.get_active_ui_panel_sim(&mut idx);
            self.put_active_ui_panel_sim_index(idx);
            // AutoRefCount<MySimInterface>::operator=.
            *self.active_my_sim.borrow_mut() = panel_sim;
        }
        self.set_active_automaton(a);
        if self.auto().is_none() {
            self.put_current_status(5);
            self.post_message_to_self::<msg::CsmSituationInitiated>(&msg::CsmSituationInitiated {
                advice: self.situation(),
                automaton_ptr: 0,
            });
            return false;
        }
        self.init_script_refs(self.situation().as_ref());
        let success = match self.sit().get_success_condition() {
            5 => self.init_coverage_cells(),
            2 => true,
            _ => {
                self.num_targets.set(1);
                if self.sit().has_target_sequence() {
                    self.num_targets.set(self.sit().get_target_sequence().len().trunc::<u32>());
                }
                self.current_target_index.set(0);
                let flags = self.sit().get_situation_flags();
                if (flags >> 8) & 1 == 0 {
                    if self.find_target(true).is_none() && self.sit().get_situation_flags() & 1 != 0 {
                        self.create_target(true);
                    }
                } else {
                    self.create_target(true);
                }
                self.current_target.borrow().is_some()
            }
        };
        if success && post {
            self.post_message_to_self::<msg::CsmSituationInitiated>(&msg::CsmSituationInitiated {
                advice: self.situation(),
                automaton_ptr: automaton_address(self.auto().as_ref()),
            });
            return success;
        }
        self.put_current_status(5);
        self.post_message_to_self::<msg::CsmSituationInitiated>(&msg::CsmSituationInitiated {
            advice: self.situation(),
            automaton_ptr: 0,
        });
        success
    }

    /// With no situation nothing happens. Otherwise status becomes 3, two fields are zeroed, the situation's script function runs, and the situation fields are updated.
    /// With flag 2, the evade groups that the vehicle manager can create are collected. If there are any, they are given to the `mission_pursuit_generator` controller on the automaton's occupant.
    /// The time limit is read from the script, a field is zeroed, message `0xabbbca64` is sent for the situation with value 1, player drive mode is entered, and a flag is set to 1.
    pub fn activate_situation(&self) {
        let Some(sit) = self.situation() else {
            return;
        };
        self.put_current_status(3);
        self.put_end_delay(0.0);
        self.put_end_sfx_played(0);
        let script_ref = sit.get_script_table_ref();
        self.call_script_function(script_ref, self.rd(|s| s.script_refs)[5]);
        self.sit().update_situation_fields();
        if self.sit().check_situation_flag(2) {
            let city = ctx().city();
            if let Some(automata_ctrl) = city.get_automata_controller_manager()
                && let Some(vehicle_mgr) = ctx().try_vehicle_manager()
            {
                let evade = self.sit().get_evade_list();
                let mut l72: Vec<u32> = Vec::new();
                for &g in &evade {
                    if vehicle_mgr.can_create_group(g) {
                        l72.push(g);
                    }
                }
                if !l72.is_empty() {
                    let occ = self.auto_x().as_occupant();
                    let name = EngineString::from_str(KSZ_PURSUIT_GENERATOR_TEMPLATE_NAME);
                    if let Some(controller) = automata_ctrl.add_controller_from_template_name(occ.as_ref(), &name, None)
                    {
                        controller.set_automata_groups(&l72);
                    }
                }
            }
        }
        self.put_time_limit_seconds(self.get_time_limit_seconds_from_script());
        self.put_situation_time(0.0);
        Self::send_situation_message::<msg::CsmSituationActivated>(&msg::CsmSituationActivated {
            advice: self.situation(),
            active: 1,
        });
        self.initiate_player_drive_mode(true);
        self.put_countdown_pending(1);
    }

    /// The advice field is released, the time limit is cleared, and the `0xb60` effect is stopped and released.
    /// With a situation and an automaton, the first matching track for the situation has its tracker removed for that automaton, and the automaton is released. With a situation, `DeactivateSituation` runs.
    /// The dispatch view then shows the CSI indicators according to the visibility flag.
    pub fn end_situation(&self) {
        self.abort_countdown();
        let advice_taken = self.effect_b58.borrow_mut().take();
        drop(advice_taken);
        self.put_time_limit_seconds(0.0);
        let effect = self.count_down_effect.borrow().clone();
        if let Some(e) = effect {
            e.stop(VisualEffectTransitionType(1));
            let old = self.count_down_effect.borrow_mut().take();
            drop(old);
        }
        if let Some(sit) = self.situation() {
            if let Some(auto) = self.auto() {
                let pos = self
                    .situation_tracks
                    .borrow()
                    .iter()
                    .position(|t| t.advice.as_ref().is_some_and(|x| same_rc(x, &sit)));
                if let Some(i) = pos {
                    let mut handle = self.situation_tracks.borrow()[i].tracker;
                    self.track_automaton(Some(&auto), &mut handle, false);
                    let old = {
                        let mut l = self.situation_tracks.borrow_mut();
                        l[i].tracker = handle;
                        l[i].automaton.take()
                    };
                    drop(old);
                }
            }
            self.deactivate_situation();
        }
        if let Some(v) = self.dispatch_vehicle_view.borrow().clone() {
            v.show_all_indicators(TRACKER_CSI, self.rd(|s| s.csi_visible) != 0);
        }
    }

    /// Setting `enter` to true sets the drive mode flag and enters the player drive view with the active automaton. Setting it to false takes player drive control off the 3D view.
    pub fn initiate_player_drive_mode(&self, enter: bool) {
        if enter {
            self.put_countdown_pending(1);
            enter_player_drive_view(self.auto().as_ref(), &self.target());
            return;
        }
        view3d_leave_player_drive();
    }

    /// If a target automaton is set, it is removed without notifying. The situation is retired, and then the situation is ended.
    pub fn handle_situation_cancelled(&self) {
        if self.rd(|s| s.target_created_flag) != 0
            && let Some(target_auto) = self.get_target_as_automaton()
        {
            target_auto.remove(false);
        }
        self.retire_situation(self.situation().as_ref());
        self.end_situation();
    }

    /// A mission cancelled while its countdown is pending or running: forgets the countdown, drops the countdown effect and resumes the managers the countdown paused, so the city does not stay frozen.
    fn abort_countdown(&self) {
        self.put_countdown_pending(0);
        if self.rd(|s| s.countdown_ms) > 0.0 {
            self.put_countdown_ms(0.0);
            let effect = self.count_down_effect.borrow_mut().take();
            if let Some(e) = effect {
                e.stop(VisualEffectTransitionType(0));
            }
            self.for_each_manager(|m| m.resume());
        }
    }

    /// The joyride automaton is read from the dialog's parameter. The situation is cancelled, and if there is an automaton, joyride starts on it with the flag set to true and no extra value.
    pub fn handle_joyride(&self, win: &dyn av_win::win::WinInterface) {
        let automaton = win.get_param(PARAM_CSM_JOYRIDE_AUTOMATON).and_then(|v| joyride_automaton(&v));
        self.handle_situation_cancelled();
        if let Some(a) = automaton {
            CitySituationManagerInterface::start_joyride(self, Some(&a), true, None);
        }
    }

    /// The situation UI image proc is disabled and released. Each window parameter present (the advice and the joyride automaton) is released and removed. A matching window field is released. The window is sent message 15 and destroyed. The stored variants hold each object's `Rc`, so erasing the parameter drops it.
    pub fn end_dialog(&self, win: &dyn av_win::win::WinInterface) {
        let image_proc = self.image_win_proc.borrow().clone();
        if let Some(p) = image_proc {
            p.enable(false);
            drop(p);
            let old = self.image_win_proc.borrow_mut().take();
            drop(old);
        }
        for id in [PARAM_CSM_ADVICE, PARAM_CSM_JOYRIDE_AUTOMATON] {
            if win.get_param(id).is_some() {
                win.set_param(id, None);
            }
        }
        let same = self.popup_win.borrow().as_ref().is_some_and(|w| {
            std::ptr::addr_eq(Rc::as_ptr(w), std::ptr::from_ref::<dyn av_win::win::WinInterface>(win))
        });
        if same {
            let old = self.popup_win.borrow_mut().take();
            drop(old);
        }
        let wm = av_win::services::wm().expect("RZ::WM() null: the original crashes");
        wm.win_msg_post(15, win.win().handle(), 0);
        let me = win.win().this().expect("EndDialog's window is alive");
        wm.destroy_window(&me);
    }

    /// Messages of types `0xa2bf8ad5` and `0xa2bf8ad6` return true. Type 3 with parameter `0x287259f6` (otherwise false) handles button 6 by activating the situation, button 7 by starting the joyride, and button 1 through the close path. Then the dialog ends and the result is true.
    /// Type `0xe4a85d91` opens the HTML link. The result is 'not handled', then the close path runs. The close path notifies the 3D view. With a situation in status 1 or 2, the dialog ends and message `0x6bb350e4` is posted. Otherwise the situation is cancelled and the dialog ends.
    /// Other message types return false.
    pub fn do_win_proc_message_impl(
        &self,
        win: &dyn av_win::win::WinInterface,
        msg: &av_win::message::Message,
    ) -> bool {
        let msg_type = msg.msg_type;
        if msg_type.wrapping_add(0x5d40_752b) < 2 {
            return true;
        }
        let mut handled = true;
        if msg_type == 3 {
            if msg.p1 != DIALOG_COMMAND_P1 {
                return false;
            }
            match msg.p2.trunc::<u32>() {
                6 => self.activate_situation(),
                1 => return self.dialog_close(win, handled),
                7 => self.handle_joyride(win),
                _ => {}
            }
            self.end_dialog(win);
            return handled;
        }
        if msg_type != DIALOG_HTML_LINK {
            return false;
        }
        let url = &*msg.text().expect("cIGZString* p2 (not checked)");
        let link_handled = crate::html_link_handler::HTMLLinkHandler.do_url(url, std::ptr::null_mut());
        handled = !link_handled;
        self.dialog_close(win, handled)
    }

    fn dialog_close(&self, win: &dyn av_win::win::WinInterface, result: bool) -> bool {
        view3d_slot57();
        if self.situation().is_some() && (self.rd(|s| s.current_status).cast_unsigned()).wrapping_sub(1) <= 1 {
            self.end_dialog(win);
            self.post_message_to_self::<msg::CsmDialogClosed>(&msg::CsmDialogClosed {
                advice: self.situation(),
                automaton_ptr: 0,
            });
            return result;
        }
        self.handle_situation_cancelled();
        self.end_dialog(win);
        result
    }

    /// Writes version 2 as a u16, then the size of the per-situation count map as a u32. Each entry is written in map order as a GUID (u32) and a count (u16). The CSI visibility flag is written as a u8. Returns true unless the stream reports an error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        let m = self.mission_success_counts.borrow();
        s.set_uint32(m.len().trunc::<u32>());
        for (k, v) in m.iter() {
            s.set_uint32(*k);
            s.set_uint16(*v);
        }
        drop(m);
        s.set_uint8(self.rd(|s| s.csi_visible));
        !s.get_error()
    }

    /// Reads a u16 version; a version above 2 returns false. A field is set to 1 and the map is cleared. Reads a u32 count, then that many pairs of GUID (u32) and value (u16), each inserted only when the GUID is new. For version above 1, reads the CSI visibility flag as a u8 that is non-zero when true. Returns true unless the stream reports an error.
    /// A failed read keeps the value left by the previous pair, or 0 for the first read.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version > 2 {
            return false;
        }
        self.put_flag_a19(1);
        self.mission_success_counts.borrow_mut().clear();
        let mut count = 0u32;
        s.get_uint32(&mut count);
        let (mut key, mut val) = (0u32, 0u16);
        for _ in 0..count {
            s.get_uint32(&mut key);
            s.get_uint16(&mut val);
            self.mission_success_counts.borrow_mut().insert(key, val);
        }
        if version > 1 {
            let mut b = 0u8;
            s.get_uint8(&mut b);
            self.put_csi_visible(u8::from(b != 0));
        }
        !s.get_error()
    }
}

impl Serializable for CitySituationManager {
    fn write(&self, stream: &dyn OStream) -> bool {
        self.write_impl(stream)
    }
    fn read(&self, stream: &dyn IStream) -> bool {
        self.read_impl(stream)
    }
    framework::gzclsid! {
        return CLSID_CITY_SITUATION_MANAGER
    }
}

impl av_win::win::WinProcInterface for CitySituationManager {
    /// Window-procedure entry point; the message handling is in [`CitySituationManager::do_win_proc_message_impl`].
    fn do_win_proc_message(&self, win: &dyn av_win::win::WinInterface, msg: &mut av_win::message::Message) -> bool {
        self.do_win_proc_message_impl(win, msg)
    }
}

/// Owned objects are released in a fixed order: the effects, the maps and sets, the target and active automaton, the advice maps, the tracker list, the managers, and the active situation.
/// The set of raw occupant pointers is not released again here, since shutdown already released them. The `Rc` held in the Rust set is simply dropped.
impl Drop for CitySituationManager {
    fn drop(&mut self) {
        drop(self.active_my_sim.get_mut().take());
        self.coverage_cell_effects.get_mut().clear();
        self.coverage_cells.get_mut().clear();
        drop(self.green_arrow_effect.get_mut().take());
        drop(self.count_down_effect.get_mut().take());
        drop(self.effect_b58.get_mut().take());
        self.used_targets.get_mut().clear();
        drop(self.target_landfill_zone.get_mut().take());
        drop(self.target_selection_effect.get_mut().take());
        drop(self.current_target.get_mut().take());
        drop(self.active_auto.get_mut().take());
        self.mission_success_counts.get_mut().clear();
        drop(self.dispatch_vehicle_view.get_mut().take());
        drop(self.popup_win.get_mut().take());
        drop(self.my_sim_agent_simulator.get_mut().take());
        drop(self.lot_manager.get_mut().take());
        drop(self.image_win_proc.get_mut().take());
        self.tracked_automata.get_mut().clear();
        self.situation_tracks.get_mut().clear();
        self.automata_managers.get_mut().clear();
        drop(self.active_situation.get_mut().take());
        drop(self.lua.get_mut().take());
    }
}

impl Object for CitySituationManager {
    // Supported interfaces are Object, MessageTarget2Interface (`0x452294aa`), CitySituationManagerInterface (`0x6bb1437a`, this object), Serializable (`0xe4fda3d4`), and MessageTarget (`0xe98b2f57`). For each of these the reference count is increased and the result is true. Any other interface, including the window-procedure one, returns false without changing the count.
    framework::interfaces! { CitySituationManager {
        dyn Object,
        dyn MessageTarget2,
        dyn CitySituationManagerInterface,
        dyn Serializable,
        dyn av_win::rz::MessageTarget,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increases the reference count and returns the new count.
            framework::refcount::Op::AddRef => {
                let v = self.rd(|s| s.ref_count).wrapping_add(1);
                self.put_ref_count(v);
                v.cast_unsigned()
            }
            // If the count is at least 2 it is decremented and the new count is returned. Otherwise the object is shut down and deleted (the owner's last `Rc` frees it here), 0 is returned, and the count is left unchanged.
            framework::refcount::Op::Release => {
                let n = self.rd(|s| s.ref_count).cast_unsigned();
                if n >= 2 {
                    let v = n - 1;
                    self.put_ref_count(v.cast_signed());
                    return v;
                }
                CitySituationManagerInterface::shutdown(self);
                0
            }
            framework::refcount::Op::Get => self.rd(|s| s.ref_count).cast_unsigned(),
        }
    }
}

impl av_win::rz::MessageTarget for CitySituationManager {
    /// Message entry for the message-target interface; handled by [`CitySituationManager::do_message_gz`].
    fn do_message(&self, _msg: &mut av_win::message::Message) -> bool {
        self.do_message_gz()
    }
}

impl MessageTarget2 for CitySituationManager {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// Message2 entry point; handled by [`CitySituationManager::do_message_with`].
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_with(msg, &CsmRealCalls)
    }
}

impl MessageTarget2Interface for CitySituationManager {
    /// Entry point for the older message type, which carries only type and data 1..3. The message is copied into a standard message2 with the three data flagged as present and no unknown object, then handled as a message2.
    fn do_message(&mut self, msg: &dyn Message2) -> bool {
        use framework::message2::Message2 as _;
        let m = StandardMessage::with_type(msg.get_type());
        m.set_data(1, msg.get_data1());
        m.set_data(2, msg.get_data2());
        m.set_data(3, msg.get_data3());
        let mr: MessageRef = m;
        self.do_message_with(&mr, &CsmRealCalls)
    }
}

/// The automaton callback message (AddCallback(this+8), Automaton): void1 = the automaton (its
/// address in data 1 here), data 2 = the event, data 3 = its detail.
pub const MSG_AUTOMATON_NOTIFICATION: u32 = <msg::AutomatonCallback as MessageId>::ID;
/// spCCM's cheat code message: data 1 = the cheat id, void 2 = its StringInterface (the `Object` here).
pub const MSG_CHEAT_CODE: u32 = <msg::Cheat as MessageId>::ID;
/// Animation tick message passed to the animation handler. Data 3 holds the float's raw bits, read without conversion.
pub const MSG_CSM_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;

/// The calls that message dispatch and the Initiate entry points make into the rest of the class, including virtual ones, go through this trait. The default implementation calls the real methods ([`CsmRealCalls`]). The test overrides them to log the calls.
pub trait SituationCalls {
    fn handle_insert_occupant(&self, m: &CitySituationManager, o: Option<&Rc<dyn OccupantInterface>>) {
        m.handle_insert_occupant(o);
    }
    fn handle_remove_occupant(&self, m: &CitySituationManager, o: Option<&Rc<dyn OccupantInterface>>) {
        m.handle_remove_occupant(o);
    }
    fn handle_situation_triggered(&self, m: &CitySituationManager, a: Option<&Rc<dyn CitySituationAdviceInterface>>) {
        m.handle_situation_triggered(a);
    }
    fn handle_situation_untriggered(&self, m: &CitySituationManager, a: Option<&Rc<dyn CitySituationAdviceInterface>>) {
        m.handle_situation_untriggered(a);
    }
    fn end_situation(&self, m: &CitySituationManager) {
        m.end_situation();
    }
    fn initiate_situation_by_guid(&self, m: &CitySituationManager, guid: u32, by_occupant: bool, group: u32) -> bool {
        CitySituationManagerInterface::initiate_situation_by_guid(m, guid, by_occupant, group)
    }
    fn initiate_situation_for_occupant(
        &self,
        m: &CitySituationManager,
        o: Option<&Rc<dyn OccupantInterface>>,
        a: Option<&Rc<dyn CitySituationAdviceInterface>>,
    ) -> bool {
        CitySituationManagerInterface::initiate_situation_for_occupant(m, o, a)
    }
    fn start_joyride(&self, m: &CitySituationManager, a: Option<&Rc<dyn AutomatonInterface>>, b: bool) {
        CitySituationManagerInterface::start_joyride(m, a, b, None);
    }
    fn initiate_player_drive_mode(&self, m: &CitySituationManager, enter: bool) {
        m.initiate_player_drive_mode(enter);
    }
    fn initiate_situation(
        &self,
        m: &CitySituationManager,
        a: Option<&Rc<dyn CitySituationAdviceInterface>>,
        au: Option<&Rc<dyn AutomatonInterface>>,
        post: bool,
    ) -> bool {
        m.initiate_situation(a, au, post)
    }
    fn activate_situation(&self, m: &CitySituationManager) {
        m.activate_situation();
    }
    fn create_automaton_for_player_drive(
        &self,
        m: &CitySituationManager,
        groups: &[u32],
    ) -> Option<Rc<dyn AutomatonInterface>> {
        m.create_automaton_for_player_drive(groups)
    }
    fn view3d_slot57(&self, _m: &CitySituationManager) {
        view3d_slot57();
    }
    /// Ends the dialog for the window that `ShowSituationPopup` stored.
    fn end_dialog(&self, m: &CitySituationManager, w: &av_win::WinRef) {
        m.end_dialog(&**w);
    }
    fn show_situation_popup(
        &self,
        m: &CitySituationManager,
        a: Option<&Rc<dyn CitySituationAdviceInterface>>,
        au: Option<&Rc<dyn AutomatonInterface>>,
    ) {
        m.show_situation_popup(a, au);
    }
    fn do_animation_tick(&self, m: &CitySituationManager, dt: f32) {
        m.do_animation_tick(dt);
    }
    fn handle_automaton_moved(&self, m: &CitySituationManager, a: Option<&Rc<dyn AutomatonInterface>>) {
        m.handle_automaton_moved(a);
    }
    fn handle_automaton_disabled(&self, m: &CitySituationManager, a: Option<&Rc<dyn AutomatonInterface>>) {
        m.handle_automaton_disabled(a);
    }
    fn handle_status_changed(&self, m: &CitySituationManager, status: i32) {
        m.handle_status_changed(status);
    }
}

/// The real calls of [`SituationCalls`].
pub struct CsmRealCalls;
impl SituationCalls for CsmRealCalls {}

/// The interface lookup (0x6beb1e8a) of an AdviceInterface (the advisor map's keys): the CitySituationAdviceInterface face.
fn advice_as_situation(a: &dyn AdviceInterface) -> Option<Rc<dyn CitySituationAdviceInterface>> {
    a.as_city_situation_advice()
}

/// GetUnknown()->the interface lookup (0x6beb1e8a) of the situation messages: the `Object` slot as the
/// CitySituationAdviceInterface face ([`framework::message2::take_unknown`]).
fn msg_advice(msg: &MessageRef) -> Option<Rc<dyn CitySituationAdviceInterface>> {
    framework::message2::take_unknown::<dyn av_iface::AdviceInterface>(&**msg)?.as_city_situation_advice()
}

/// Reads the occupant for insert and remove occupant messages (0x99ef1142 / 0x99ef1143) from the message's `Object`.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// `GetVoid2()->ToChar()` of the cheat code message: the StringInterface travels in the string slot
/// (`GetString`); a missing one crashes in the original.
fn msg_cheat_text(msg: &MessageRef) -> String {
    msg.get_string().expect("GetVoid2 null: the original crashes")
}

/// strtoul(s, 0, 16) of libc: leading isspace, an optional sign, an optional 0x/0X before a hex digit,
/// then hex digits; overflow gives `ULONG_MAX`, a minus negates.
fn strtoul_hex(s: &str) -> u64 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    if i + 2 < b.len() + 1
        && i + 1 < b.len()
        && b[i] == b'0'
        && (b[i + 1] | 0x20) == b'x'
        && i + 2 < b.len()
        && (b[i + 2] as char).is_ascii_hexdigit()
    {
        i += 2;
    }
    let mut v: u64 = 0;
    let mut over = false;
    while i < b.len() {
        let Some(d) = (b[i] as char).to_digit(16) else { break };
        match v.checked_mul(16).and_then(|x| x.checked_add(u64::from(d))) {
            Some(x) => v = x,
            None => over = true,
        }
        i += 1;
    }
    if over {
        return u64::MAX;
    }
    if neg { v.wrapping_neg() } else { v }
}

/// Enters the player-drive view for the automaton with the message target the caller supplied, as `start_joyride` does.
fn enter_player_drive_view_joyride(a: Option<&Rc<dyn AutomatonInterface>>, target: Option<&TargetRef>) {
    crate::automata::AutomataManager::enter_player_drive_view(a, target);
}

impl CitySituationManager {
    /// The automaton behind a message's address. The address is a raw pointer value here, and it
    /// is matched against the automata that hold this manager's callback: `active_auto`, the target
    /// as an automaton, and the `tracked_automata` set. An address matching none of them, including
    /// zero, yields no automaton.
    fn automaton_at(&self, addr: u64) -> Option<Rc<dyn AutomatonInterface>> {
        let is = |a: &Rc<dyn AutomatonInterface>| Rc::as_ptr(a).cast::<()>() as usize as u64 == addr;
        if addr == 0 {
            return None;
        }
        if let Some(a) = self.active_auto.borrow().clone().filter(|a| is(a)) {
            return Some(a);
        }
        if let Some(a) = self.get_target_as_automaton().filter(|a| is(a)) {
            return Some(a);
        }
        self.tracked_automata.borrow().iter().find(|k| is(&k.0)).map(|k| k.0.clone())
    }

    /// Message dispatch; calls go through `c`. Returns true for each type below and false for the rest:
    /// - 0xebb67ef7: takes the situation advice from the `Object` and, when data 1 is present (`has_data1`), the void1 automaton. Ends any existing popup via `end_dialog`, then calls `show_situation_popup(advice, automaton)`.
    /// - 0x99ef1142 / 0x99ef1143: `handle_insert_occupant` / `handle_remove_occupant(void1)`.
    /// - 0x26d31ec1: if the flag is set and the advisor system exists, each situation among advisor 29's current advices (in map order) goes to `handle_situation_triggered`.
    /// - 0x8a09fa64 / 0x8a09fa65: the situation in the `Object` goes to `handle_situation_triggered` / `handle_situation_untriggered`.
    /// - 0x0bb324bd: `end_situation` when the situation's status is neither 1 nor 2.
    /// - 0xac1045ef: `initiate_situation_by_guid(data1, data2 != 0, data3)`.
    /// - 0x6bb350e4: for a situation in the `Object`, `initiate_player_drive_mode(false)`, then `end_situation` if it is the active one.
    /// - 0xcc0d905f: with a situation of flag 8, a non-null `Object` other than the stored one replaces it.
    /// - 0x230e27ac: cheat 0x8c4136db. The text's command line, argv[1] parsed as hex (32 bits); if nonzero, posts 0xac1045ef (data1 = value, data2 = 1, data3 = 0) to the message service via `MessagePost` with `false`.
    /// - 0x86ad10ee: `do_animation_tick` with the float held in data 3's bits.
    /// - 0x09d92fc3, by data 2 (32 bits): 9 calls `handle_automaton_moved(void1)`; 11, and 12 with data 3 == 20 (64 bits), calls `handle_automaton_disabled`; 2 with void1 equal to the active automaton calls `handle_status_changed(status)`, with 3 turned into 2 when there is a situation.
    /// - 0x2c16bde7: ends any existing popup via `end_dialog`, then calls `show_situation_popup(None, None)`.
    /// - 0x8a09fa67: does nothing.
    pub fn do_message_with(&self, msg: &MessageRef, c: &dyn SituationCalls) -> bool {
        let advice = || msg_advice(msg);
        msg::match_msg!(msg {
            msg::CsmSituationInitiated(_) => {
                let l168 = advice();
                let v7 = if msg.get_has_data(1) {
                    self.automaton_at(
                        <msg::CsmSituationInitiated as MessageId>::take(msg::AsMessage2::as_message2(msg))
                            .unwrap()
                            .automaton_ptr,
                    )
                } else {
                    None
                };
                c.view3d_slot57(self);
                let w = self.popup_win.borrow().clone();
                if let Some(w) = w {
                    c.end_dialog(self, &w);
                }
                c.show_situation_popup(self, l168.as_ref(), v7.as_ref());
                true
            }
            msg::OccupantInserted(_) => {
                let v10 = msg_occupant(msg);
                c.handle_insert_occupant(self, v10.as_ref());
                true
            }
            msg::CityPostInit(_) => {
                if self.rd(|s| s.flag_a19) == 0 {
                    return true;
                }
                let Some(sys) = ctx().try_advisor_system() else {
                    return true;
                };
                let Some(v11) = sys.get_advisor(29) else {
                    return true;
                };
                let v12 = v11.get_current_advices_nonconst();
                for k in v12.keys() {
                    if let Some(a) = advice_as_situation(&*k.0) {
                        c.handle_situation_triggered(self, Some(&a));
                    }
                }
                true
            }
            msg::AdviceDeactivated(_) => {
                if let Some(a) = advice() {
                    c.handle_situation_untriggered(self, Some(&a));
                }
                true
            }
            msg::PlayerDriveCallback(_) => {
                if self.situation().is_some() && (self.rd(|s| s.current_status).cast_unsigned()).wrapping_sub(1) >= 2 {
                    c.end_situation(self);
                }
                true
            }
            msg::Sc4ActivateSituation(_) => {
                let v21 = <msg::Sc4ActivateSituation as MessageId>::take(msg::AsMessage2::as_message2(msg))
                    .unwrap()
                    .situation;
                let v23 = msg.get_data(2) != 0;
                let v24 =
                    <msg::Sc4ActivateSituation as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().data3;
                c.initiate_situation_by_guid(self, v21, v23, v24);
                true
            }
            msg::CsmDialogClosed(_) => {
                if let Some(v27) = advice() {
                    c.initiate_player_drive_mode(self, false);
                    if self.situation().is_some_and(|s| same_rc(&s, &v27)) {
                        c.end_situation(self);
                    }
                }
                true
            }
            msg::Msgcc0d905f(_) => {
                let Some(sit) = self.situation() else {
                    return true;
                };
                if !sit.check_situation_flag(8) {
                    return true;
                }
                // The original stores GetUnknown() as the VisualEffectInterface without an interface lookup;
                // here the payload is read through the port-only VisualEffectInterface face
                // (av_api IID_PORT_ISC4_VISUAL_EFFECT; another payload counts as null). Nothing sends
                // 0xcc0d905f.
                let Some(v29) = framework::message2::take_unknown::<dyn VisualEffectInterface>(&**msg) else {
                    return true;
                };
                if self.effect_b58.borrow().as_ref().is_some_and(|x| same_rc(x, &v29)) {
                    return true;
                }
                let old = self.effect_b58.replace(Some(v29));
                drop(old);
                true
            }
            msg::Cheat(_) => {
                if <msg::Cheat as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().cheat_id
                    != CHEAT_CODE_TRIGGER_MISSION
                {
                    return true;
                }
                let text = msg_cheat_text(msg);
                let l168 = framework::cmdline::CmdLine::from_command_line(&text);
                if l168.argc() >= 2 {
                    let v36 = strtoul_hex(l168.argv(1).unwrap_or("")).trunc::<u32>();
                    if v36 != 0 {
                        ms2().expect("SL::spMS2 null: the original crashes").post(
                            &msg::Sc4ActivateSituation { situation: v36, data2: 1, data3: 0 },
                            false,
                        );
                    }
                }
                true
            }
            msg::AnimationTick(_) => {
                let v38 =
                    <msg::AnimationTick as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().elapsed_s;
                c.do_animation_tick(self, f32::from_bits(v38));
                true
            }
            msg::AdviceActivated(_) => {
                if let Some(a) = advice() {
                    c.handle_situation_triggered(self, Some(&a));
                }
                true
            }
            msg::AutomatonCallback(_) => {
                let addr = <msg::AutomatonCallback as MessageId>::take(msg::AsMessage2::as_message2(msg))
                    .unwrap()
                    .automaton_ptr;
                match (<msg::AutomatonCallback as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().event)
                    .cast_signed()
                {
                    9 => c.handle_automaton_moved(self, self.automaton_at(addr).as_ref()),
                    12 => {
                        if msg.get_data(3) == 20 {
                            c.handle_automaton_disabled(self, self.automaton_at(addr).as_ref());
                        }
                    }
                    11 => c.handle_automaton_disabled(self, self.automaton_at(addr).as_ref()),
                    2 => {
                        let cur = self
                            .active_auto
                            .borrow()
                            .as_ref()
                            .map_or(0, |a| Rc::as_ptr(a).cast::<()>() as usize as u64);
                        if cur == addr {
                            let v44 = self.rd(|s| s.current_status);
                            let v45 = if v44 == 3 { 2 } else { v44 };
                            c.handle_status_changed(self, if self.situation().is_none() { v44 } else { v45 });
                        }
                    }
                    _ => {}
                }
                true
            }
            msg::OccupantRemoved(_) => {
                let v46 = msg_occupant(msg);
                c.handle_remove_occupant(self, v46.as_ref());
                true
            }
            msg::Msg2c16bde7(_) => {
                c.view3d_slot57(self);
                let w = self.popup_win.borrow().clone();
                if let Some(w) = w {
                    c.end_dialog(self, &w);
                }
                c.show_situation_popup(self, None, None);
                true
            }
            msg::AdvisorAdvicesChanged(_) => true,
            _ => false,
        })
    }

    /// The situation tracks, copied in reverse order before use, since the calls made while looping
    /// do not modify the list.
    fn tracks_reversed(&self) -> Vec<TrackPair> {
        self.situation_tracks.borrow().iter().rev().map(|t| (t.advice.clone(), t.automaton.clone())).collect()
    }

    /// Initiates a situation for an occupant's automaton. A null occupant, or one without an automaton, gives false. With an advice, calls `initiate_situation(advice, automaton, true)`. Without one, walks the tracks from the back; the first with an advice that holds this automaton, or finds it relevant (`is_automaton_relevant`, asked only when it does not hold it), is initiated the same way. If none qualifies, returns false.
    pub fn initiate_situation_for_occupant_with(
        &self,
        o: Option<&Rc<dyn OccupantInterface>>,
        a: Option<&Rc<dyn CitySituationAdviceInterface>>,
        c: &dyn SituationCalls,
    ) -> bool {
        let Some(o) = o else {
            return false;
        };
        let Some(l56) = o.as_automaton() else {
            return false;
        };
        if let Some(a) = a {
            return c.initiate_situation(self, Some(a), Some(&l56), true);
        }
        for (adv, au) in self.tracks_reversed() {
            let Some(r12) = adv else {
                continue;
            };
            if au.as_ref().is_some_and(|x| same_rc(x, &l56)) || r12.is_automaton_relevant(Some(&l56)) {
                return c.initiate_situation(self, Some(&r12), Some(&l56), true);
            }
        }
        false
    }

    /// End of `initiate_situation_by_guid` for an automaton created by `create_automaton_for_player_drive`. With no automaton: `initiate_situation(advice, None, true)` and false. With an occupant: `initiate_situation_for_occupant(occupant, advice)`; otherwise `initiate_situation(advice, automaton, false)`, then `activate_situation` if that worked. A failure removes the automaton (`remove(false)`).
    fn by_guid_created(
        &self,
        adv: &Rc<dyn CitySituationAdviceInterface>,
        automaton: Option<Rc<dyn AutomatonInterface>>,
        by_occupant: bool,
        c: &dyn SituationCalls,
    ) -> bool {
        let Some(automaton) = automaton else {
            c.initiate_situation(self, Some(adv), None, true);
            return false;
        };
        let ok = if by_occupant {
            let occ = automaton.as_occupant();
            c.initiate_situation_for_occupant(self, occ.as_ref(), Some(adv))
        } else {
            let r = c.initiate_situation(self, Some(adv), Some(&automaton), false);
            if r {
                c.activate_situation(self);
            }
            r
        };
        if !ok {
            automaton.remove(false);
        }
        ok
    }

    /// Initiates a situation by GUID. Needs advisor 29 from the advisor system (not null-checked), its `get_advice_by_guid` and the advice's situation interface; if any is missing, returns false. Groups are the advice's automata groups for group 0, otherwise just the given group. A local set collects the instances of those groups; if it is empty, the created automaton is used (see [`Self::by_guid_created`]). Otherwise, in set order, each automaton that can be player-driven is tried: by occupant via `initiate_situation_for_occupant`; else `initiate_situation(advice, automaton, false)` and `activate_situation`. The first that works ends the loop. The automaton set is then released through the automata manager. If none worked, returns the created automaton as above, or true.
    pub fn initiate_situation_by_guid_with(
        &self,
        guid: u32,
        by_occupant: bool,
        group: u32,
        c: &dyn SituationCalls,
    ) -> bool {
        let sys = ctx().advisor_system();
        let Some(advisor) = sys.get_advisor(29) else {
            return false;
        };
        let Some(advice) = advisor.get_advice_by_guid(guid.cast_signed()) else {
            return false;
        };
        let Some(adv) = advice_as_situation(&*advice) else {
            return false;
        };
        let groups: Vec<u32> = if group == 0 { adv.get_automata_groups() } else { vec![group] };
        let mut l136: TrackedAutomata = UnorderedSet::new();
        let result = if self.get_instances_of_group(&groups, &mut l136) {
            let items = automata_in_creation_order(&l136);
            let mut found_any = false;
            for automaton in items {
                if !Self::can_player_drive(Some(&automaton)) {
                    continue;
                }
                if by_occupant {
                    let occ = automaton.as_occupant();
                    if c.initiate_situation_for_occupant(self, occ.as_ref(), Some(&adv)) {
                        found_any = true;
                        break;
                    }
                } else if c.initiate_situation(self, Some(&adv), Some(&automaton), false) {
                    c.activate_situation(self);
                    found_any = true;
                    break;
                }
            }
            let m0 = self
                .automata_managers
                .borrow()
                .first()
                .cloned()
                .flatten()
                .expect("+0xa28[0] null: the original crashes");
            m0.release_automaton_set(&mut l136);
            if found_any {
                true
            } else {
                let created = c.create_automaton_for_player_drive(self, &groups);
                self.by_guid_created(&adv, created, by_occupant, c)
            }
        } else {
            let created = c.create_automaton_for_player_drive(self, &groups);
            self.by_guid_created(&adv, created, by_occupant, c)
        };
        drop(l136);
        result
    }

    /// Initiates a situation by automata group. The first advice in the tracks (from the back) relevant to the group (`is_group_relevant`) gives `initiate_situation_by_guid` with that advice's GUID, `by_occupant` and the group, and its result is returned. If there is none, returns false unless `joyride` is set. With it, the group's instances go into a local set. The first one in set order that can be player-driven, after the set is released (an empty set skips the release), gets `start_joyride(it, true, None)`, and true is returned. If none qualifies, `create_automaton_for_player_drive` is used and the same joyride start applies; if that yields nothing, returns false.
    pub fn initiate_situation_by_automata_group_with(
        &self,
        group: u32,
        by_occupant: bool,
        joyride: bool,
        c: &dyn SituationCalls,
    ) -> bool {
        let l88 = vec![group];
        for (adv, _) in self.tracks_reversed() {
            let Some(track_advice) = adv else {
                continue;
            };
            if track_advice.is_group_relevant(&l88) {
                let advice_ref =
                    track_advice.as_advice().expect("cISC4CitySituationAdvice::AsAdvice null: the original crashes");
                let advice_guid = advice_ref.get_guid();
                return c.initiate_situation_by_guid(self, advice_guid.cast_unsigned(), by_occupant, group);
            }
        }
        if !joyride {
            return false;
        }
        let mut l136: TrackedAutomata = UnorderedSet::new();
        let target = if self.get_instances_of_group(&l88, &mut l136) {
            let found = automata_in_creation_order(&l136).into_iter().find(|a| Self::can_player_drive(Some(a)));
            let m0 = self
                .automata_managers
                .borrow()
                .first()
                .cloned()
                .flatten()
                .expect("+0xa28[0] null: the original crashes");
            m0.release_automaton_set(&mut l136);
            match found {
                Some(a) => Some(a),
                None => c.create_automaton_for_player_drive(self, &l88),
            }
        } else {
            c.create_automaton_for_player_drive(self, &l88)
        };
        let r = match target {
            Some(a) => {
                c.start_joyride(self, Some(&a), true);
                true
            }
            None => false,
        };
        drop(l136);
        r
    }
}

impl CitySituationManager {
    /// Generic message handling: always returns false.
    pub fn do_message_gz(&self) -> bool {
        false
    }
}

impl CitySituationManagerInterface for CitySituationManager {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Returns the stored mission success count for the GUID (unsigned short), or 0 when absent.
    fn get_mission_success_count(&self, guid: u32) -> i32 {
        self.mission_success_counts.borrow().get(&guid).map_or(0, |v| i32::from(*v))
    }
    /// Returns the active situation.
    fn get_active_situation(&self) -> Option<Rc<dyn CitySituationAdviceInterface>> {
        self.active_situation.borrow().clone()
    }
    /// Returns the current status.
    fn get_current_status(&self) -> i32 {
        self.rd(|s| s.current_status)
    }
    /// Returns the active automaton.
    fn get_active_auto(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.active_auto.borrow().clone()
    }
    /// Returns the current target.
    fn get_current_target(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.current_target.borrow().clone()
    }
    /// Returns the current target index.
    fn get_current_target_index(&self) -> i32 {
        self.current_target_index.get().cast_signed()
    }
    /// Returns the number of targets.
    fn get_num_targets(&self) -> i32 {
        self.num_targets.get().cast_signed()
    }
    /// Returns the number of targets remaining: the number of targets minus the current target index, wrapping at 32 bits.
    fn get_num_targets_remaining(&self) -> i32 {
        let n = CitySituationManagerInterface::get_num_targets(self);
        n.wrapping_sub(CitySituationManagerInterface::get_current_target_index(self))
    }
    /// Returns the current time limit in seconds.
    fn get_current_time_limit_seconds(&self) -> f32 {
        self.rd(|s| s.time_limit_seconds)
    }
    /// Returns the current situation time.
    fn get_current_situation_time(&self) -> f32 {
        self.rd(|s| s.situation_time)
    }
    /// Returns the time remaining: the current time limit minus the current situation time.
    fn get_current_time_remaining_seconds(&self) -> f32 {
        CitySituationManagerInterface::get_current_time_limit_seconds(self) - self.rd(|s| s.situation_time)
    }
    /// Returns the current target's building name, or an empty string. The name is only copied when the target supports the building occupant interface; that interface is released afterwards.
    fn get_current_target_name(&self) -> EngineString {
        let mut a1 = EngineString::new();
        let Some(target) = self.current_target.borrow().clone() else {
            return a1;
        };
        if let Some(l32) = target.as_building_occupant() {
            let building_name = l32.get_building_name();
            a1 = EngineString::from_str(building_name.as_str());
        }
        a1
    }
    /// Fills the aura values from the active situation and returns true. Returns false without an active situation. Status 2 (failure) uses the failure aura, otherwise the success aura; the lookup's own result is ignored.
    fn get_situation_aura(&self, out_aura_a: &mut f32, out_aura_b: &mut f32) -> bool {
        let Some(s) = self.active_situation.borrow().clone() else {
            return false;
        };
        if self.rd(|s| s.current_status) == 2 {
            s.get_failure_aura(out_aura_a, out_aura_b);
        } else {
            s.get_success_aura(out_aura_a, out_aura_b);
        }
        true
    }
    /// As with the aura, fills the money value from the failure money for status 2, otherwise from the success money. Returns false without an active situation.
    fn get_situation_money(&self, out_money: &mut i64) -> bool {
        let Some(s) = self.active_situation.borrow().clone() else {
            return false;
        };
        if self.rd(|s| s.current_status) == 2 {
            s.get_failure_money(out_money);
        } else {
            s.get_success_money(out_money);
        }
        true
    }
    /// Whether a situation is available for an occupant. A null occupant, or one without an automaton, gives false. Also false without the advisor system's advisor 29. Walks advisor 29's current advices in map order: each situation asks `is_automaton_relevant` for the automaton, and the first true ends the walk. Returns the result of the last check.
    fn is_situation_available(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(o) = occupant else {
            return false;
        };
        let Some(l64) = o.as_automaton() else {
            return false;
        };
        let sys = ctx().advisor_system();
        let Some(advisor) = sys.get_advisor(29) else {
            return false;
        };
        let current_advices = advisor.get_current_advices_nonconst();
        let mut available = false;
        for k in current_advices.keys() {
            if let Some(l56) = advice_as_situation(&*k.0) {
                available = l56.is_automaton_relevant(Some(&l64));
            }
            if available {
                break;
            }
        }
        available
    }
    /// Whether a situation is available for a group. Returns false without advisor 29 (the advisor system is not null-checked). Walks advisor 29's current advices in map order until a situation lists the group among its automata groups.
    fn is_situation_available_by_guid(&self, group: u32) -> bool {
        let sys = ctx().advisor_system();
        let Some(advisor) = sys.get_advisor(29) else {
            return false;
        };
        let current_advices = advisor.get_current_advices_nonconst();
        for k in current_advices.keys() {
            if let Some(l56) = advice_as_situation(&*k.0)
                && l56.get_automata_groups().contains(&group)
            {
                return true;
            }
        }
        false
    }
    /// Delegates to [`CitySituationManager::initiate_situation_by_guid_with`].
    fn initiate_situation_by_guid(&self, guid: u32, by_occupant: bool, group: u32) -> bool {
        self.initiate_situation_by_guid_with(guid, by_occupant, group, &CsmRealCalls)
    }
    /// Delegates to [`CitySituationManager::initiate_situation_for_occupant_with`].
    fn initiate_situation_for_occupant(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        city_situation_advice: Option<&Rc<dyn CitySituationAdviceInterface>>,
    ) -> bool {
        self.initiate_situation_for_occupant_with(occupant, city_situation_advice, &CsmRealCalls)
    }
    /// Delegates to [`CitySituationManager::initiate_situation_by_automata_group_with`].
    fn initiate_situation_by_automata_group(&self, group: u32, by_occupant: bool, by_automaton: bool) -> bool {
        self.initiate_situation_by_automata_group_with(group, by_occupant, by_automaton, &CsmRealCalls)
    }
    /// Sets the joyride flag to the given value, sends the situation message 0xabbbca64 (null, 1), then enters the player-drive view for the automaton with the target.
    fn start_joyride(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, enabled: bool, target: Option<&TargetRef>) {
        self.put_countdown_pending(u8::from(enabled));
        Self::send_situation_message::<msg::CsmSituationActivated>(&msg::CsmSituationActivated {
            advice: None,
            active: 1,
        });
        enter_player_drive_view_joyride(automaton, target);
    }
    /// For a non-null automaton, adds the group to its occupant's groups, then calls `handle_insert_automaton`.
    fn treat_automaton_as_group(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, group: u32) {
        let Some(a) = automaton else {
            return;
        };
        let occupant = a.as_occupant().expect("cISC4Automaton::AsOccupant null: the original crashes");
        occupant.add_occupant_group(group);
        self.handle_insert_automaton(Some(a));
    }
    /// Stores the max CSI in the automata tuning parameters, then updates the dispatch view's indicator maximum (index 4) when there is one.
    fn set_max_csi(&self, max_csi: u8) {
        crate::automata::with_tuning_params(|p| p.byte_1f0 = max_csi);
        let v = self.dispatch_vehicle_view.borrow().clone();
        if let Some(v) = v {
            v.set_indicator_max(TRACKER_CSI, u32::from(max_csi));
        }
    }
    /// Returns the max CSI from the automata tuning parameters.
    fn get_max_csi(&self) -> u8 {
        crate::automata::with_tuning_params(|p| p.byte_1f0)
    }
    /// Returns the tracked automata count, which is the size of the tracked-automata collection.
    fn get_tracked_automata_count(&self) -> i32 {
        self.tracked_automata_count().trunc::<i32>()
    }
    /// Stores the CSI visibility flag, then forwards it to the dispatch view's `ShowAllIndicators(4, b)` when a dispatch view exists.
    fn set_csi_visible(&self, visible: bool) {
        self.put_csi_visible(u8::from(visible));
        let v = self.dispatch_vehicle_view.borrow().clone();
        if let Some(v) = v {
            v.show_all_indicators(TRACKER_CSI, visible);
        }
    }
    /// Returns the CSI visibility flag.
    fn get_csi_visible(&self) -> bool {
        self.rd(|s| s.csi_visible) != 0
    }
    /// Reapplies the max CSI value from the global tuning parameters via `SetMaxCSI`, then returns `true`.
    fn handle_tuning_parameters_changed(&self) -> bool {
        let v = crate::automata::with_tuning_params(|p| p.byte_1f0);
        CitySituationManagerInterface::set_max_csi(self, v);
        true
    }
    /// Returns `true` while the countdown timer is above zero.
    fn countdown_is_in_progress(&self) -> bool {
        self.rd(|s| s.countdown_ms) > 0.0
    }
    /// Clears the success counts. Then, through the global `SL::spSC4` service, zeroes the 256-byte block of its preferences and saves them with `SavePreferences`. The preferences pointer is never null at this point.
    fn reset_tutorials(&self) {
        self.mission_success_counts.borrow_mut().clear();
        let Some(sc4) = ctx().try_sc4() else {
            return;
        };
        let preferences = sc4.get_preferences();
        preferences_clear_missions(&preferences);
        sc4.save_preferences();
    }
}

#[cfg(test)]
mod tests_coverage_cells;

#[cfg(test)]
mod tests_countdown_cancel;
#[cfg(test)]
mod tests_creation_order;

#[cfg(test)]
mod tests_mission_slots;

#[cfg(test)]
mod tests_setup_dialog;

#[cfg(test)]
mod tests_coverage_target;

#[cfg(test)]
mod tests_a5_landfill_zone {
    //! The landfill zone used by `SetTarget` gets its rectangle from the zone's region, read through the av_iface interface. No hook is needed for that read.
    use super::*;
    use av_iface::LandfillZoneInterface;

    struct Zone(Cell<Option<GridRect<i32>>>, Cell<u32>);
    impl LandfillZoneInterface for Zone {
        fn region_bounds(&self) -> Option<GridRect<i32>> {
            self.1.set(self.1.get() + 1);
            self.0.get()
        }
    }

    #[test]
    fn landfill_zone_rect_reads_the_region_through_the_face() {
        let z = Rc::new(Zone(Cell::new(Some(GridRect { x1: 4, y1: 5, x2: 6, y2: 9 })), Cell::new(0)));
        let face: Rc<LandfillZone> = z.clone();
        assert_eq!(landfill_zone_rect(&*face), Some(GridRect { x1: 4, y1: 5, x2: 6, y2: 9 }));
        z.0.set(None);
        assert_eq!(landfill_zone_rect(&*face), None, "null +0x10 region: no rectangle");
        assert_eq!(z.1.get(), 2);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<CitySituationState>();
        ok::<GroupDistanceFilterState>();
        ok::<NetworkFlagsFilterState>();
    };

    #[test]
    fn default_state_values() {
        let m = CitySituationManager::new();
        assert_eq!(m.rd(|s| s.current_status), 4);
        assert_eq!(m.rd(|s| s.csi_visible), 1);
    }

    #[test]
    fn accessor_round_trip_without_borrow_panics() {
        let m = CitySituationManager::new();
        m.put_situation_time(m.rd(|s| s.situation_time) + 1.5);
        m.put_script_refs([1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(m.rd(|s| s.situation_time), 1.5);
        assert_eq!(m.rd(|s| s.script_refs[6]), 7);
    }
}
