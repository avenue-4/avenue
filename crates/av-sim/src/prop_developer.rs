//! Property developer. Its wealth requester is created by [`new_wealth_requester`].
#![allow(clippy::too_many_arguments)]

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use ::av_lib::load_save_help::{
    LoadError, ScanningIterator, read_bounded_count, read_scanning_iterator, read_u32_checked, write_scanning_iterator,
};
use av_iface::msg::{MessageServer2Ext as _, Subscriptions, subscriptions};
use av_iface::*;
use framework::libcxx::UnorderedMap;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::RandomSuper;

/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::NightEnded,
    msg::NightStarted,
    msg::MinuteChanged,
    msg::DayNight,
    msg::CityPostInit,
    msg::LotStateChanged,
    msg::PoweredLotsChanged,
    msg::GlobalEffectTrigger,
    msg::Msgca5e5027,
    msg::TerrainEditA,
    msg::RectChangedB
];

/// `query_interface` returns the Serializable face of this object for the serializable IID.
pub const IID_IGZ_SERIALIZABLE_PD: u32 = 0xe4fda3d4;
/// `query_interface` returns the MessageTarget2Interface face of this object for its IID.
pub const IID_IGZ_MESSAGE_TARGET2_PD: u32 = 0x452294aa;
/// The CLSID that the `GetCLSID` of R-O0-09b returns: 0x89c48f47.
pub const CLSID_PROP_DEVELOPER: u32 = 0x89c48f47;
/// IID used when deserialising the occupant pointers stored in the lists and in the occupant vector (-377931163).
pub const IID_PROP_OCCUPANT_SER: u32 = 0xe9793a65;
/// Property stamped on each prop created by `select_and_create_prop`: the index of the requester that asked for it.
pub const PROP_REQUESTER_INDEX_PROPERTY: u32 = 0x89a1c16c;
/// Prioridade do AddTickableObject/RemoveTickableObject do ATM em Init/Shutdown (192).
pub const ANIMATION_TICK_PRIORITY: u32 = 192;
/// The 13 message types subscribed to on init and unsubscribed from on shutdown, in their registration order.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const NOTIFICATIONS: [u32; 13] = [
    -1712385726i32 as u32,
    -1712385725i32 as u32,
    -908421400i32 as u32,
    -908421399i32 as u32,
    1148682801,
    1148682804,
    651370177,
    -390225177i32 as u32,
    -1979208192i32 as u32,
    -1439211544i32 as u32,
    -899788761i32 as u32,
    663642115,
    1737387578,
];

pub type PropOccupantRef = Rc<dyn PropOccupantInterface>;

/// Node of a tract's prop list, built by `update_tract_with` and consumed by `select_and_create_prop`. It holds the cell x and z (u8), six copied bytes, the entry index and the occupant.
/// This port stores a copy of the entry's list of prop and family IDs, the only entry field `select_and_create_prop` reads.
#[derive(Clone, Default)]
pub struct PropSlot {
    /// Cell coordinates, wide enough for cities up to 65536 cells a side.
    pub x: u16,
    pub z: u16,
    pub copied_bytes: [u8; 6],
    pub entry_prop_ids: Vec<u32>,
    pub index: u32,
    pub occupant: Option<Rc<dyn OccupantInterface>>,
}

/// Most prop requesters a save record may declare; the real game registers a handful.
pub const MAX_SAVED_REQUESTERS: u32 = 1 << 16;
/// Most props any one saved list may declare. A 512x512 mega-city stays far below this; a corrupt count above it is rejected before anything grows.
pub const MAX_SAVED_PROPS: u32 = 1 << 24;

/// Plain-data core of [`PropDeveloper`]: every field is owned data with no `Cell`, `RefCell` or COM pointer, so the
/// whole struct is `Send + Sync`. The shell keeps it behind one `RefCell` and only ever borrows it for a single access.
pub struct PropDeveloperState {
    pub initialized: bool,
    /// 0 stopped, 1 about to start, 2 sweeping (`do_idle_with`).
    pub run_state: i8,
    /// The iterator's state, x, z, step, and the rectangle of tracts.
    pub it: ScanningIterator,
    pub random: RandomSuper,
    /// Whether the wealth requester has already been added.
    pub wealth_requester_added: bool,
    pub batch_start_index: u32,
    pub batch_mode: u32,
    pub batch_size: u32,
    pub tick_accumulator: u32,
    pub is_night: bool,
    /// Initial values 0.4 and -100.0, set by the constructor.
    pub time_change_threshold: f32,
    pub last_time_of_day: f32,
    /// Whether signs and labels are visible.
    pub signs_labels_visible: bool,
}

impl PropDeveloperState {
    /// The state a freshly constructed developer starts with. The tract iterator steps by 1 over the whole i32
    /// range, and the generator starts from `seed`.
    pub fn new(seed: u32) -> Self {
        let mut it = ScanningIterator { value_c: 1, ..Default::default() };
        it.rect.left = i32::MIN;
        it.rect.top = i32::MIN;
        it.rect.right = i32::MAX;
        it.rect.bottom = i32::MAX;
        Self {
            initialized: false,
            run_state: 0,
            it,
            random: RandomSuper::new(seed),
            wealth_requester_added: false,
            batch_start_index: 0,
            batch_mode: 0,
            batch_size: 0,
            tick_accumulator: 0,
            is_night: false,
            time_change_threshold: f32::from_bits(1053609165),
            last_time_of_day: f32::from_bits((-1027080192i32).cast_unsigned()),
            signs_labels_visible: true,
        }
    }
}

/// Dropping the developer frees the list nodes, the map and the vectors without releasing the occupants they hold; the fields' Drop implementations do this.
pub struct PropDeveloper {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<PropDeveloper>,
    /// The reference count, kept because the differential tests recorded from the original read it;
    /// its release has no side effect.
    pub ref_count: framework::refcount::RefCount,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<PropDeveloperState>,
    /// A list of prop requesters.
    pub requesters: RefCell<Vec<Option<Rc<dyn PropRequester>>>>,
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    pub prop_manager: RefCell<Option<Rc<dyn PropManagerInterface>>>,
    pub power_sim: RefCell<Option<Rc<dyn PowerSimulatorInterface>>>,
    /// Holds the network lot manager, obtained from the city.
    pub network_lot_manager: RefCell<Option<Rc<dyn NetworkLotManagerInterface>>>,
    /// A list of prop occupants.
    pub night_light_props: RefCell<Vec<Option<PropOccupantRef>>>,
    /// An unordered map from unsigned keys to lists of prop occupants.
    pub effect_trigger_props: RefCell<UnorderedMap<u32, Vec<PropOccupantRef>>>,
    /// Lists of prop occupants.
    pub sim_date_props: RefCell<Vec<PropOccupantRef>>,
    pub time_of_day_props: RefCell<Vec<PropOccupantRef>>,
    pub power_dependent_props: RefCell<Vec<PropOccupantRef>>,
    /// A list of prop occupants.
    pub sign_label_props: RefCell<Vec<PropOccupantRef>>,
}

/// Generates the by-value getter and the `put_` setter of every plain `Copy` field of the state, so no borrow
/// guard ever escapes a call.
macro_rules! prop_state_accessors {
    ($($f:ident, $put:ident: $ty:ty;)*) => {
        impl PropDeveloper {
            $(
                pub fn $f(&self) -> $ty {
                    self.st.borrow().$f
                }
                pub fn $put(&self, v: $ty) {
                    self.st.borrow_mut().$f = v;
                }
            )*
        }
    };
}
prop_state_accessors! {
    initialized, put_initialized: bool;
    run_state, put_run_state: i8;
    it, put_it: ScanningIterator;
    wealth_requester_added, put_wealth_requester_added: bool;
    batch_start_index, put_batch_start_index: u32;
    batch_mode, put_batch_mode: u32;
    batch_size, put_batch_size: u32;
    tick_accumulator, put_tick_accumulator: u32;
    is_night, put_is_night: bool;
    time_change_threshold, put_time_change_threshold: f32;
    last_time_of_day, put_last_time_of_day: f32;
    signs_labels_visible, put_signs_labels_visible: bool;
}

impl PropDeveloper {
    /// The tract iterator, mutably. The guard must be dropped before any other state accessor is called.
    pub fn it_mut(&self) -> std::cell::RefMut<'_, ScanningIterator> {
        std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.it)
    }
    /// The developer's own random generator, mutably. The guard must be dropped before any other state accessor is called.
    pub fn random_mut(&self) -> std::cell::RefMut<'_, RandomSuper> {
        std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.random)
    }
}

/// Creates the wealth requester, returned with a reference count of 1.
pub fn new_wealth_requester() -> Rc<dyn PropRequester> {
    WealthRequester::new() as Rc<dyn PropRequester>
}

// ---------------------------------------------------------------------------------------------
// Ficha R-O0-09b: WealthRequester, os handlers de mensagem e o __GLOBAL__sub_I.
// ---------------------------------------------------------------------------------------------

/// Class ID of the wealth requester.
pub const CLSID_WEALTH_REQUESTER: u32 = 0x89c49986;
/// Satisfaction ID reported by the wealth requester.
pub const WEALTH_REQUESTER_SATISFACTION_ID: u32 = 0x49a1e995;
/// Prop type of the signpost plate, whose height `update_signpost_heights` corrects, and of the label that `handle_remove_network_occupant` removes.
pub const PROP_TYPE_SIGNPOST: u32 = 0xab72fbb3;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const PROP_TYPE_NETWORK_LABEL: u32 = -881225317i32 as u32;
/// Holder property that makes `handle_insert_occupant` ignore the occupant.
pub const PROP_IGNORE_OCCUPANT: u32 = 43140315;
pub const PROP_NIGHT_LIGHT: u32 = 1237961020;
pub const PROP_EFFECT_TRIGGER: u32 = 1782565943;
pub const PROP_TIME_OF_DAY: u32 = 1242863153;
pub const PROP_SIM_DATE: u32 = 175445621;
pub const PROP_POWER_DEPENDENT: u32 = 1788190321;
pub const PROP_RANDOM_CHANCE: u32 = 1249188565;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const PROP_SIM_DATE_FLAGS: u32 = -898296372i32 as u32;
pub const PROP_SIM_DATE_DURATION: u32 = 1249264996;
pub const PROP_LOT_STATE: u32 = 1784547111;
/// `GetData3` of the occupant notifications: prop (0xa823821e) and network (0xc772bf98).
pub const OCCUPANT_KIND_PROP: u64 = 2820899358;
pub const OCCUPANT_KIND_NETWORK: u64 = 3346186136;

/// Shared random generator used by the wealth requester's `select_prop`. `global_init` seeds it
/// with the local time xor [`RANDOM_SEED_XOR`].
/// Unlike the original game, as in `pollution_simulator.rs`, if it was never seeded, the first use
/// seeds it from the clock.
static RANDOM: std::sync::Mutex<Option<RandomSuper>> = std::sync::Mutex::new(None);
/// Salt `XORed` into the generator seed; used alone when the julian day is 0.
pub const RANDOM_SEED_XOR: u32 = 0x4c09c51f;

/// O sRandom na ordem de chamadas do original (sequencial).
pub fn with_s_random<R>(f: impl FnOnce(&mut RandomSuper) -> R) -> R {
    let mut g = RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(g.get_or_insert_with(|| RandomSuper::new(s_random_seed()).game_static()))
}

/// Replaces the sRandom (the static initializer's assignment; the tests fix the seed).
pub fn set_s_random(r: RandomSuper) {
    *RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(r.game_static());
}

fn s_random_seed() -> u32 {
    use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
    static_random_seed(local_now(), RANDOM_SEED_XOR)
}

/// Global initialiser: sets up the module's constants and seeds the shared random generator from the local time.
pub fn global_init() {
    set_s_random(RandomSuper::new(s_random_seed()).game_static());
}

use framework::x86::cvttss2si as cvtt_i32;

use framework::x86::cvttss2si64 as cvtt_i64;

/// Truncates a cell width to an integer the way the animation-tick and power-change paths do: convert to a 64-bit integer, keep the low 32 bits, and convert back to float.
fn cell_width_int(w: f32) -> f32 {
    (cvtt_i64(w).trunc::<u32>()).to_f32_lossy()
}

use av_iface::get_property_value as prop_u8;

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_bool;
use framework::cast::*;

/// The interface lookup (0xe9793a65) of the occupant for the PropOccupantInterface, with the `AddRef` that the original's QI does (the port's
/// `qi` does not count a reference).
fn qi_prop(occ: &dyn OccupantInterface) -> Option<PropOccupantRef> {
    occ.as_prop_occupant()
}

fn same_prop(a: &PropOccupantRef, b: &PropOccupantRef) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

/// Removes the first occurrence of the prop from the list by moving the last element into its place and popping it (`swap_remove`), then releases the prop. If absent, nothing happens.
fn swap_pop_release(list: &RefCell<Vec<PropOccupantRef>>, prop: &PropOccupantRef) {
    let pos = list.borrow().iter().position(|e| same_prop(e, prop));
    if let Some(pos) = pos {
        list.borrow_mut().swap_remove(pos);
    }
}

/// Returns the 3D view window as the `View3DWinInterface` face, or None when the global window is unset or the interface query fails.
/// This port returns the face of the global 3D view; the window's `query_interface` answers the IID without returning the Rc.
fn sl_view3d_win_qi() -> Option<Rc<dyn View3DWinInterface>> {
    let win = ctx().try_view3d_win()?;
    if !win.query_interface(IID_VIEW3_D_WIN) {
        return None;
    }
    ctx().try_view3d()
}

/// `SL::spLightingManager` (`_ZN2SL17spLightingManagerE`).
fn sl_lighting_manager() -> Option<Rc<dyn LightingManagerInterface>> {
    ctx().try_lighting_manager()
}

/// `SL::sp24HourClock` (`_ZN2SL13sp24HourClockE`).
fn sl_24_hour_clock() -> Option<Rc<dyn TwentyFourHourClockInterface>> {
    ctx().try_clock_24_hour()
}

/// Reads the occupant from the notification, as `OccupantInterface`.
fn msg_occupant(msg: &MessageRef) -> Rc<dyn OccupantInterface> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
        .expect("the occupant of the notification (the original does not test)")
}

/// Reads the lot from message 0xe8bda2e7, as `LotInterface`.
fn msg_lot(msg: &MessageRef) -> Rc<dyn LotInterface> {
    framework::message2::take_unknown::<dyn LotInterface>(&**msg)
        .expect("the lot of the message (the original does not test)")
}

/// Wealth-based prop requester. Its reference count is not stored here; the trait defaults supply it.
pub struct WealthRequester {
    /// The reference count, kept because the differential tests recorded from the original read it;
    /// its release has no side effect.
    pub ref_count: framework::refcount::RefCount,
}

impl WealthRequester {
    /// Constructor. The initial reference count of 1 is not stored here, since the trait defaults handle reference counting.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { ref_count: framework::refcount::RefCount::new(0) })
    }
}

impl Object for WealthRequester {
    // Interface IDs 1 and 0x89c498be return this object and 0xe4fda3d4 returns the serializable face; these add a reference and return true. Other IDs return false.
    // `add_ref` increments the count. `release` decrements it and returns the new count if it was at least 2; otherwise the object is freed (here the owning Rc does that) and 0 is returned.
    framework::interfaces! { WealthRequester {
        dyn Object,
        dyn Serializable,
        dyn PropRequester,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.ref_count.add_ref(),
            framework::refcount::Op::Release => self.ref_count.release(|| ()),
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl Serializable for WealthRequester {
    /// Serialising writes nothing and returns true.
    fn write(&self, _a0: &dyn OStream) -> bool {
        true
    }

    /// Deserialising reads nothing and returns true.
    fn read(&self, _a0: &dyn IStream) -> bool {
        true
    }

    framework::gzclsid! {
        return CLSID_WEALTH_REQUESTER
    }
}

impl PropRequester for WealthRequester {
    /// Requests a fixed share of 10 for any rectangle.
    fn get_requested_share(&self, _a0: &GridRect<i32>) -> i32 {
        10
    }

    fn get_requester_satisfaction_id(&self) -> i32 {
        WEALTH_REQUESTER_SATISFACTION_ID.cast_signed()
    }

    /// Reports that it uses its own prop selector.
    fn uses_custom_prop_selector(&self) -> bool {
        true
    }

    /// Picks a prop from the given IDs whose profile matches the cell's wealth.
    /// Wealth comes from the lot's occupant wealth when the cell has a lot, plus 2 if the zone type is 11, 12 or 15. Without a lot it comes from the network lot manager's wealth for the cell's network.
    /// Keeps the IDs whose profile wealth byte equals that wealth and returns one of them chosen uniformly at random from the shared generator; returns 0 if none match.
    fn select_prop(&self, prop_ids: &[u32], cell_x: i32, cell_z: i32) -> u32 {
        let lm = ctx().lot_manager();
        let wealth: u8 = match lm.get_lot(cell_x, cell_z, false) {
            None => {
                let city = ctx().city();
                let nlm = city.get_network_lot_manager().expect("GetNetworkLotManager null (the original crashes)");
                nlm.get_wealth_for_network(cell_x, cell_z).trunc::<u8>()
            }
            Some(lot) => {
                let mut w = lot.get_occupant_wealth().0.trunc::<u8>();
                let zm = ctx().zone_manager();
                let zt = zm.get_zone_type(cell_x, cell_z).cast_unsigned();
                if zt <= 15 && (0x9800u32 >> zt) & 1 != 0 {
                    w = 2;
                }
                w
            }
        };
        let pm = ctx().prop_manager();
        let mut found: Vec<u32> = Vec::with_capacity(prop_ids.len());
        let mut count = 0i32;
        for &id in prop_ids {
            if pm.get_prop_profile(id).prop_m375187733 == wealth {
                found.push(id);
                count += 1;
            }
        }
        if count == 0 {
            return 0;
        }
        let i = with_s_random(|r| r.random_uint32_uniform(count.cast_unsigned()));
        found[i as usize]
    }
}

/// `SL::spMS2` como servidor de mensagens.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Returns the global animation tick manager, if one exists.
fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    ::av_lib::sl_accessor::atm_typed()
}

/// Reads one byte, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_u8_checked(s: &dyn IStream) -> Result<u8, LoadError> {
    let mut v = 0u8;
    if s.get_uint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads one signed byte, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_i8_checked(s: &dyn IStream) -> Result<i8, LoadError> {
    let mut v = 0i8;
    if s.get_sint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads a little-endian `u16`, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_u16_checked(s: &dyn IStream) -> Result<u16, LoadError> {
    let mut v = 0u16;
    if s.get_uint16(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Seed for the shared generator at construction: seconds elapsed since the reference date using local time (0 if the reference date is invalid), multiplied by 28.
fn ctor_seed() -> u32 {
    use ::av_lib::lot_base_texture_occupant::{local_now, local_time_random_seed};
    // With salt 0 the helper returns the seconds (xor 0), or 0 when the jday is 0.
    local_time_random_seed(local_now(), 0).wrapping_mul(28)
}

impl PropDeveloper {
    /// Creates a developer with counters and flags zeroed and lists empty. The tract iterator steps by 1 over the whole i32 range, and the generator is seeded from the local time.
    /// Two float fields are set to 0.4 and -100.0, the map's max load factor to 1.0, and one integer field to 1.
    pub fn new() -> Rc<Self> {
        Self::with_seed(ctor_seed())
    }

    /// O ctor com a semente dada (teste).
    pub fn with_seed(seed: u32) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            st: RefCell::new(PropDeveloperState::new(seed)),
            requesters: RefCell::new(Vec::new()),
            lot_manager: RefCell::new(None),
            prop_manager: RefCell::new(None),
            power_sim: RefCell::new(None),
            network_lot_manager: RefCell::new(None),
            night_light_props: RefCell::new(Vec::new()),
            effect_trigger_props: RefCell::new(UnorderedMap::new()),
            sim_date_props: RefCell::new(Vec::new()),
            time_of_day_props: RefCell::new(Vec::new()),
            power_dependent_props: RefCell::new(Vec::new()),
            sign_label_props: RefCell::new(Vec::new()),
        })
    }

    /// The message target sub-object.
    pub fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|me| me as TargetRef)
    }

    pub fn do_idle(&self, _ticks: u32) {
        self.do_idle_with(|x, z| self.update_tract(x, z));
    }

    /// Idle step with the tract update injectable. A state flag of 1 becomes 2; other values except
    /// 2 do nothing.
    /// In state 2 the iterator's state decides the step: 0 moves to 1 and updates the current tract; 2
    /// restarts; otherwise x advances by the step, wrapping to the left edge and advancing z past the
    /// right edge, and restarts when z passes the bottom edge.
    /// Restarting zeroes x, z and the state. If the rectangle contains (0,0) the state becomes 1 and the
    /// tract is (0,0); otherwise the state becomes 2 and the tract is (left, z).
    /// Unlike the original game, on this last path z is passed as 0, since no loaded value is
    /// available to use.
    pub fn do_idle_with(&self, mut update_tract: impl FnMut(i32, i32)) {
        match self.run_state() {
            1 => {
                self.put_run_state(2);
                return;
            }
            2 => {}
            _ => return,
        }
        let (x, z) = {
            let mut it = self.it_mut();
            let mut left = None;
            match it.byte_0 {
                0 => {
                    it.byte_0 = 1;
                }
                2 => left = Some(it.rect.left),
                _ => {
                    let step = it.value_c.cast_signed();
                    it.value_4 = it.value_4.wrapping_add(step);
                    if it.value_4 > it.rect.right {
                        it.value_4 = it.rect.left;
                        it.value_8 = step.wrapping_add(it.value_8);
                        if it.value_8 > it.rect.bottom {
                            it.byte_0 = 2;
                            left = Some(it.rect.left);
                        }
                    }
                }
            }
            match left {
                None => (it.value_4, it.value_8),
                Some(l) => {
                    it.value_4 = 0;
                    it.value_8 = 0;
                    it.byte_0 = 0;
                    if l <= 0 && it.rect.top <= 0 && it.rect.right >= 0 && it.rect.bottom >= 0 {
                        it.byte_0 = 1;
                        (0, 0)
                    } else {
                        it.byte_0 = 2;
                        (l, 0)
                    }
                }
            }
        };
        update_tract(x, z);
    }

    pub fn update_tract(&self, x: i32, z: i32) {
        self.update_tract_with(x, z, |slot, i| self.select_and_create_prop(slot, i));
    }

    /// Rebalances the props of one tract, its 8x8 block of cells starting at (x*8, z*8).
    /// The select-and-create step is injectable.
    /// 1. Each requester gives its share for the tract's rectangle; R is the sum.
    ///    A share-nonzero flag is computed but never read.
    /// 2. For each cell in the column: a livable cell with a building adds its occupancy to S and
    ///    counts its lot in C. Its configuration's objects and the lot's props are gathered; cells
    ///    without a lot use the network lot's objects and street props. Objects of type 1 with bit 0 set
    ///    are places, counted in E.
    ///    Each prop whose tag is false is skipped. A tag with no matching object is removed (K--).
    ///    A place already taken is skipped. Otherwise the place is taken, and the prop stays if its holder
    ///    carries the requester's index and the requester has no selector or its selector returns the
    ///    requester's own type; otherwise it is removed and the place is freed. Props without the index
    ///    just use a place (E--). All props are released. Unused places go to the pool;
    ///    A += K + E and B += K.
    /// 3. If C is 0 or the rectangle is inverted, only the lists are released. Otherwise the target total
    ///    is floor(A * S / C), computed with the round-to-integer trick. It is divided among requesters by
    ///    share * (total / R), and the remainder is handed out one at a time from index 1, circularly,
    ///    skipping zero shares, each share losing 1 per unit given.
    ///    Requesters with more props than their target lose random ones (uniform signed range), each freed
    ///    place returning to the pool (A++). Then, with P = A - B places, requesters with fewer props create
    ///    new ones from the pool through the select-and-create step until satisfied, a failed creation not
    ///    counting, or the places run out. Finally each prop kept is released.
    ///    Unlike the original game, the six padding bytes of the node are zero here, since nothing reads
    ///    them, and R == 0 with C != 0 panics with division by zero.
    pub fn update_tract_with(&self, x: i32, z: i32, mut select_and_create: impl FnMut(&PropSlot, u32) -> bool) {
        use ::av_networks::lot_configuration::LotConfigurationObject;
        let n = (self.requesters.borrow().len() as u64).trunc::<i32>();
        let nn = i64::from(n).wrap::<usize>();
        let requester = |i: usize| -> Rc<dyn PropRequester> {
            self.requesters.borrow()[i].clone().expect("cISC4PropRequester null (the original crashes)")
        };
        let rect = GridRect {
            x1: x.wrapping_mul(8),
            y1: z.wrapping_mul(8),
            x2: x.wrapping_mul(8).wrapping_add(7),
            y2: z.wrapping_mul(8).wrapping_add(7),
        };
        // Per-requester kept props, the pool of free places, per-requester shares and existing counts.
        let mut lists: Vec<Vec<PropSlot>> = vec![Vec::new(); nn];
        let mut pool: Vec<PropSlot> = Vec::new();
        let mut shares: Vec<u32> = vec![0; nn];
        let mut total_share = 0u32;
        for (i, share) in shares.iter_mut().enumerate() {
            *share = requester(i).get_requested_share(&rect).cast_unsigned();
            total_share = total_share.wrapping_add(*share);
        }
        let mut existing: Vec<u32> = vec![0; nn];
        // One-element vector, the argument of the requester's prop selector.
        let mut sel: Vec<u32> = vec![0];
        if rect.x1 <= rect.x2 {
            let mut sum_occupancy = 0.0f32; // S (-0x4c)
            let mut lots = 0i32; // C (ebx/-0xf0)
            let mut slots_total = 0i32; // A (-0xe0)
            let mut kept_total = 0i32; // B (r14d/-0x48)
            let mut cx = rect.x1;
            loop {
                if rect.y1 <= rect.y2 {
                    let mut cz = rect.y1;
                    loop {
                        let lm = self.lot_manager.borrow().clone().expect("+0xa38 null (the original crashes)");
                        let lot = lm.get_lot(cx, cz, true);
                        let objects = if let Some(l) = &lot {
                            if l.is_in_livable_state() && l.get_building_type(false) != 0 {
                                let occupancy = l.get_occupancy();
                                let cfg = l.get_lot_configuration();
                                lots = lots.wrapping_add(1);
                                sum_occupancy += occupancy;
                                cfg.map(|c| c.get_lot_configuration_object_array())
                            } else {
                                None
                            }
                        } else {
                            let nlm =
                                self.network_lot_manager.borrow().clone().expect("+0xa50 null (the original crashes)");
                            nlm.get_network_lot(cx, cz).map(|nl| nl.get_lot_configuration_object_array())
                        };
                        if let Some(objects) = objects {
                            let objs: Vec<&LotConfigurationObject> = objects.iter().map(|o| &**o).collect();
                            let cnt = ((objs.len() as u64).trunc::<i32>()).max(0).wrap::<usize>();
                            let mut free = vec![false; cnt];
                            let mut eligible = 0i32; // E (r9d/-0x58)
                            for (i, o) in objs.iter().enumerate().take(cnt) {
                                if o.kind == 1 && o.flags_1 & 1 != 0 {
                                    free[i] = true;
                                    eligible = eligible.wrapping_add(1);
                                }
                            }
                            let pm = self.prop_manager.borrow().clone().expect("+0xa40 null (the original crashes)");
                            let mut occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                            match &lot {
                                Some(l) => {
                                    pm.get_lot_props(&mut occs, Some(l));
                                }
                                None => {
                                    pm.get_street_props(&mut occs, cx, cz);
                                }
                            }
                            let mut kept = 0i32; // K (-0x44)
                            for occ in &occs {
                                let mut tag = 0u32;
                                if occ.get_lot_tag(&mut tag) {
                                    match (0..cnt).find(|&i| objs[i].object_id == tag) {
                                        None => kept = kept.wrapping_sub(1),
                                        Some(i) if free[i] => {
                                            free[i] = false;
                                            let holder = occ
                                                .as_property_holder()
                                                .expect("AsPropertyHolder null (the original crashes)");
                                            let mut req = 0u32;
                                            let has = prop_u32(&*holder, PROP_REQUESTER_INDEX_PROPERTY, &mut req);
                                            let dec = eligible.wrapping_sub(1);
                                            if has && (req as usize) < nn {
                                                let r = requester(req as usize);
                                                let keep = if r.uses_custom_prop_selector() {
                                                    match qi_prop(&**occ) {
                                                        None => false,
                                                        Some(p) => {
                                                            sel[0] = p.get_prop_type();
                                                            let chosen = r.select_prop(&sel, cx, cz);
                                                            let ty = sel[0];
                                                            chosen == ty
                                                        }
                                                    }
                                                } else {
                                                    true
                                                };
                                                if keep {
                                                    let req = req as usize;
                                                    lists[req].push(PropSlot {
                                                        x: cx.trunc::<u16>(),
                                                        z: cz.trunc::<u16>(),
                                                        copied_bytes: [0; 6],
                                                        entry_prop_ids: objs[i].ids.clone(),
                                                        index: i.trunc::<u32>(),
                                                        occupant: Some(occ.clone()),
                                                    });
                                                    existing[req] = existing[req].wrapping_add(1);
                                                    kept = kept.wrapping_add(1);
                                                    eligible = dec;
                                                } else {
                                                    pm.remove_prop_a(Some(occ));
                                                    free[i] = true;
                                                }
                                            } else {
                                                eligible = dec;
                                            }
                                        }
                                        Some(_) => {}
                                    }
                                }
                                // Kept as a real count (observable): the Release of GetLotProps'
                                // reference; the frozen fixture (tests_update_tract) records the
                                // occupants' AddRef-minus-Release total.
                                framework::refcount::release(&**occ); // Releases the occupant reference.
                            }
                            for (i, o) in objs.iter().enumerate().take(cnt) {
                                if free[i] {
                                    pool.push(PropSlot {
                                        x: cx.trunc::<u16>(),
                                        z: cz.trunc::<u16>(),
                                        copied_bytes: [0; 6],
                                        entry_prop_ids: o.ids.clone(),
                                        index: i.trunc::<u32>(),
                                        occupant: None,
                                    });
                                }
                            }
                            slots_total = slots_total.wrapping_add(kept).wrapping_add(eligible);
                            kept_total = kept_total.wrapping_add(kept);
                        }
                        if cz >= rect.y2 {
                            break;
                        }
                        cz += 1;
                    }
                }
                if cx >= rect.x2 {
                    break;
                }
                cx += 1;
            }
            if lots != 0 {
                let avg = sum_occupancy / lots.to_f32_lossy();
                let wanted = slots_total.to_f32_lossy() * avg;
                let t = (wanted + f32::from_bits(0xbf00_0000)) + 12_582_912.0f32;
                let lo = (t.to_bits().cast_signed()).wrapping_sub(0x4b40_0000);
                let hi = (t.to_bits().cast_signed()).wrapping_add(0xb4c0_0001u32.cast_signed());
                let total = (if hi.to_f32_lossy() == wanted { hi } else { lo }).cast_unsigned();
                // Without any share there is nobody to receive props.
                if total_share == 0 || nn == 0 {
                    return;
                }
                let mut target: Vec<u32> = vec![0; nn];
                let q = total / total_share;
                let rem = total % total_share;
                for (t, s) in target.iter_mut().zip(shares.iter()) {
                    *t = s.wrapping_mul(q);
                }
                if rem.cast_signed() > 0 {
                    let last = n.wrapping_sub(1);
                    let mut j = 0i32;
                    let mut given = 0u32;
                    loop {
                        loop {
                            j = if j == last { 0 } else { j.wrapping_add(1) };
                            if shares[j.wrap::<usize>()] != 0 {
                                break;
                            }
                        }
                        shares[j.wrap::<usize>()] -= 1;
                        target[j.wrap::<usize>()] = target[j.wrap::<usize>()].wrapping_add(1);
                        given = given.wrapping_add(1);
                        if given == rem {
                            break;
                        }
                    }
                }
                if n <= 0 {
                    return;
                }
                for i in 0..nn {
                    if target[i] < existing[i] {
                        let k = self.random_mut().random_sint32_range_uniform(0, existing[i].cast_signed());
                        let slot = lists[i].remove(k.wrap::<usize>());
                        let occ = slot.occupant.clone().expect("stored prop node without occupant");
                        let pm = self.prop_manager.borrow().clone().expect("+0xa40 null (the original crashes)");
                        pm.remove_prop_a(Some(&occ));
                        pool.push(PropSlot { occupant: None, ..slot });
                        slots_total = slots_total.wrapping_add(1);
                    }
                }
                let mut avail = slots_total.wrapping_sub(kept_total);
                for i in 0..nn {
                    let mut need = target[i].wrapping_sub(existing[i]);
                    if target[i] <= existing[i] || avail <= 0 || need == 0 {
                        continue;
                    }
                    loop {
                        let k = self.random_mut().random_sint32_range_uniform(0, avail).wrap::<usize>();
                        let ok = select_and_create(&pool[k], i.trunc::<u32>());
                        pool.remove(k);
                        let next = avail - 1;
                        if avail < 2 {
                            avail = next;
                            break;
                        }
                        need = need.wrapping_sub(u32::from(ok));
                        avail = next;
                        if need == 0 {
                            break;
                        }
                    }
                }
            }
        }
        // Release of the props that stayed in the lists (the Rc drop; a node without its
        // occupant crashes there).
        for l in &lists {
            for s in l {
                let _ = s.occupant.as_ref().expect("stored prop node without occupant");
            }
        }
    }

    /// Creates a prop for a placement slot. For each ID in the slot, a valid prop type counts when its profile's satisfaction ID matches the requester's; otherwise its family members are checked the same way.
    /// The candidates are chosen from uniformly at random, or by the requester's custom selector if it has one. With no candidates the result is ID 0 and false.
    /// The prop comes from the lot at the cell, created through the lot developer, or from the network lot when there is no lot; if neither exists the result is false. A created prop is stamped with the requester index and the result is true.
    pub fn select_and_create_prop(&self, slot: &PropSlot, requester_index: u32) -> bool {
        if slot.entry_prop_ids.is_empty() {
            return false;
        }
        let requester = self.requesters.borrow()[requester_index as usize]
            .clone()
            .expect("cISC4PropRequester null (the original crashes)");
        let satisfaction = requester.get_requester_satisfaction_id();
        let count = (slot.entry_prop_ids.len() as u64).trunc::<i32>();
        if count <= 0 {
            return false;
        }
        let pm = self.prop_manager.borrow().clone().expect("+0xa40 null (the original crashes)");
        let mut found: Vec<u32> = Vec::new();
        for i in 0..count.wrap::<usize>() {
            let id = slot.entry_prop_ids[i];
            if pm.is_prop_type_valid(id) {
                if pm.get_prop_profile(id).prop_1235345498.cast_signed() == satisfaction {
                    found.push(id);
                }
            } else {
                let mut family: Vec<u32> = Vec::new();
                if pm.get_prop_types_by_family(&mut family, id) != 0 {
                    let n = (family.len() as u64).trunc::<i32>();
                    let mut k = 0i32;
                    while k < n {
                        let member = family[k.wrap::<usize>()];
                        if pm.get_prop_profile(member).prop_1235345498.cast_signed() == satisfaction {
                            found.push(member);
                        }
                        k += 1;
                    }
                }
            }
        }
        if found.is_empty() {
            return false;
        }
        let chosen = if requester.uses_custom_prop_selector() {
            requester.select_prop(&found, i32::from(slot.x), i32::from(slot.z))
        } else {
            let i = self.random_mut().random_uint32_uniform(found.len().trunc::<u32>());
            found[i as usize]
        };
        if chosen == 0 {
            return false;
        }
        let lm = self.lot_manager.borrow().clone().expect("+0xa38 null (the original crashes)");
        let occupant = if let Some(lot) = lm.get_lot(i32::from(slot.x), i32::from(slot.z), false) {
            let bds = ctx().building_development_sim();
            let dev = bds.get_lot_developer().expect("GetLotDeveloper null (the original crashes)");
            dev.create_lot_prop(Some(&lot), slot.index, chosen)
        } else {
            let nlm = self.network_lot_manager.borrow().clone().expect("+0xa50 null (the original crashes)");
            let Some(nl) = nlm.get_network_lot(i32::from(slot.x), i32::from(slot.z)) else {
                return false;
            };
            nlm.create_prop(Some(&nl), slot.index, chosen)
        };
        let Some(occ) = occupant else { return false };
        if let Some(holder) = occ.as_property_holder() {
            ::av_lib::property::PropertyHelp::set_property_value_uint32(
                &*holder,
                PROP_REQUESTER_INDEX_PROPERTY,
                requester_index,
            );
        }
        true
    }

    /// Registers a newly inserted occupant. Holders carrying the ignore property are skipped.
    /// A night-light holder adds the occupant to the occupant list, keeping a reference. Its state is set to 0 if it differs from the stored value, or to the stored value when its position, scaled by 1/16, is powered.
    /// If the holder has one of the four timer or effect property IDs, the occupant's state is set to 1 with a random chance of 100. For each property it is added to its matching list and its timer state and ranges are set from the effect map, the time, date or power lists; if absent, the timer bit is set to true.
    /// Signs and labels are added to the sign list without taking a reference. The reference taken for the second interface query is released.
    pub fn handle_insert_occupant(&self, occ: &dyn OccupantInterface) {
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        if holder.has_property(PROP_IGNORE_OCCUPANT) {
            return;
        }
        let mut night = 0u8;
        if prop_u8(&*holder, PROP_NIGHT_LIGHT, &mut night)
            && night == 1
            && let Some(prop) = qi_prop(occ)
        {
            self.night_light_props.borrow_mut().push(Some(prop.clone()));
            let want = u32::from(self.is_night());
            if prop.get_state() != want {
                if want == 0 {
                    prop.set_state(0);
                } else {
                    let mut pos = [0f32; 3];
                    occ.get_position(&mut pos);
                    let pw = self.power_sim.borrow().clone().expect("+0xa48 null (the original crashes)");
                    let x = cvtt_i32(pos[0] * 0.0625f32);
                    if pw.is_powered(x, cvtt_i32(0.0625f32 * pos[2])) {
                        prop.set_state(want);
                    }
                }
            }
        }
        let Some(prop) = qi_prop(occ) else { return };
        if holder.has_property(PROP_EFFECT_TRIGGER)
            || holder.has_property(PROP_TIME_OF_DAY)
            || holder.has_property(PROP_SIM_DATE)
            || holder.has_property(PROP_POWER_DEPENDENT)
        {
            prop.set_state(1);
            let mut chance = 100u8;
            prop_u8(&*holder, PROP_RANDOM_CHANCE, &mut chance);
            prop.set_random_chance(chance);
            let mut key = 0u32;
            if prop_u32(&*holder, PROP_EFFECT_TRIGGER, &mut key) && key != 0 {
                {
                    if let Some(v3d) = sl_view3d_win_qi() {
                        self.effect_trigger_props.borrow_mut().get_or_insert_with(key, Vec::new).push(prop.clone());
                        let on = v3d.get_global_effect_trigger_state(key);
                        prop.set_prop_timer_state(PropOccupantPropTimerMask(4), on);
                    }
                }
            } else {
                prop.set_prop_timer_state(PropOccupantPropTimerMask(4), true);
            }
            match holder.get_property(PROP_TIME_OF_DAY) {
                None => prop.set_prop_timer_state(PropOccupantPropTimerMask(1), true),
                Some(p) => {
                    let var = p.get_property_value_mut();
                    if var.get_count() >= 2 {
                        let f = var.float32_values();
                        let a = f.first().copied().unwrap_or_default();
                        let b = f.get(1).copied().unwrap_or_default();
                        if a != b {
                            self.time_of_day_props.borrow_mut().push(prop.clone());
                            prop.set_time_of_day_range(a, b);
                        }
                    }
                }
            }
            match holder.get_property(PROP_SIM_DATE) {
                None => prop.set_prop_timer_state(PropOccupantPropTimerMask(2), true),
                Some(p) => {
                    let var = p.get_property_value_mut();
                    // The scalar accessor reads the variant's first u32 without a type check, like the original.
                    let start = var.as_uint32_2();
                    let mut duration = 1u32;
                    let (m, d) = match holder.get_property(PROP_SIM_DATE_FLAGS) {
                        None => (0u8, 0u8),
                        Some(q) => {
                            let v = q.get_property_value_mut();
                            if v.get_count() >= 2 {
                                let r = v.uint8_values();
                                (r.first().copied().unwrap_or_default(), r.get(1).copied().unwrap_or_default())
                            } else {
                                (0, 0)
                            }
                        }
                    };
                    prop_u32(&*holder, PROP_SIM_DATE_DURATION, &mut duration);
                    prop.set_simulator_date_range(start, duration, m, d);
                    self.sim_date_props.borrow_mut().push(prop.clone());
                }
            }
            let mut powered = false;
            prop_bool(&*holder, PROP_POWER_DEPENDENT, &mut powered);
            if powered {
                let o = prop.as_occupant().expect("AsOccupant null (the original crashes)");
                let mut pos = [0f32; 3];
                o.get_position(&mut pos);
                let on = match self.power_sim.borrow().clone() {
                    None => false,
                    Some(pw) => {
                        let x = cvtt_i32(pos[0] * 0.0625f32);
                        pw.is_powered(x, cvtt_i32(0.0625f32 * pos[2]))
                    }
                };
                prop.set_prop_timer_state(PropOccupantPropTimerMask(8), on);
                self.power_dependent_props.borrow_mut().push(prop.clone());
            } else {
                prop.set_prop_timer_state(PropOccupantPropTimerMask(8), true);
            }
        }
        let t = prop.get_prop_type();
        if t == PROP_TYPE_SIGNPOST || t == PROP_TYPE_NETWORK_LABEL {
            self.sign_label_props.borrow_mut().push(prop.clone());
        }
    }

    /// The inverse of `HandleInsertOccupant`: the first matching occupant is removed from the occupant vector (shifting the rest down) and released. In the map, it is removed from its key's list, and the key's entry is dropped if the list becomes empty. In the per-kind lists it is removed by swapping it with the last element and popping, and each removal releases the reference. In the network list it is removed without a release. Interface references are released.
    /// The lists here never hold null entries, so there is no path for null values.
    pub fn handle_remove_occupant(&self, occ: &dyn OccupantInterface) {
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        if holder.has_property(PROP_IGNORE_OCCUPANT) {
            return;
        }
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let mut night = 0u8;
        if prop_u8(&*holder, PROP_NIGHT_LIGHT, &mut night)
            && night == 1
            && let Some(prop) = qi_prop(occ)
        {
            let pos =
                self.night_light_props.borrow().iter().position(|e| e.as_ref().is_some_and(|e| same_prop(e, &prop)));
            if let Some(pos) = pos {
                self.night_light_props.borrow_mut().remove(pos);
            }
        }
        let Some(prop) = qi_prop(occ) else { return };
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let mut key = 0u32;
        if prop_u32(&*holder, PROP_EFFECT_TRIGGER, &mut key) && key != 0 {
            {
                if let Some(_v3d) = sl_view3d_win_qi() {
                    let mut erased = false;
                    let mut empty = false;
                    if let Some(list) = self.effect_trigger_props.borrow_mut().get_mut(&key)
                        && let Some(pos) = list.iter().position(|e| same_prop(e, &prop))
                    {
                        list.remove(pos);
                        erased = true;
                        empty = list.is_empty();
                    }
                    if erased && empty {
                        self.effect_trigger_props.borrow_mut().remove(&key);
                    }
                }
            }
        }
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        if holder.has_property(PROP_TIME_OF_DAY) {
            swap_pop_release(&self.time_of_day_props, &prop);
        }
        if holder.has_property(PROP_SIM_DATE) {
            swap_pop_release(&self.sim_date_props, &prop);
        }
        if holder.has_property(PROP_POWER_DEPENDENT) {
            swap_pop_release(&self.power_dependent_props, &prop);
        }
        let t = prop.get_prop_type();
        if t == PROP_TYPE_SIGNPOST || t == PROP_TYPE_NETWORK_LABEL {
            self.sign_label_props.borrow_mut().retain(|e| !same_prop(e, &prop));
        }
    }

    /// Removes every network sign whose position lies in the same cell as the network's bounding cell (x1, y1) from the prop manager. It iterates over a copy of the list, so removals made during the loop do not disturb the iteration.
    pub fn handle_remove_network_occupant(&self, occ: &dyn OccupantInterface) {
        let city = ctx().try_city();
        let mut rect = GridRect::<i32>::default();
        occ.get_bounding_city_cells(&mut rect);
        let (x, z) = (rect.x1, rect.y1);
        let snapshot = self.sign_label_props.borrow().clone();
        for prop in &snapshot {
            if prop.get_prop_type() != PROP_TYPE_NETWORK_LABEL {
                continue;
            }
            let o = prop.as_occupant().expect("AsOccupant null (the original crashes)");
            let mut pos = [0f32; 3];
            o.get_position(&mut pos);
            let (mut cx, mut cz) = (0i32, 0i32);
            city.as_ref()
                .expect("SL::spCity null (the original crashes)")
                .position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
            if cx == x && cz == z {
                let pm = ctx().prop_manager();
                let o2 = prop.as_occupant();
                pm.remove_prop_a(o2.as_ref());
            }
        }
    }

    /// Accumulates the animation ticks. Once the count passes 200, it resets the count and processes a batch of props starting from the saved position. The 200 ms wait is frame time, so in deterministic mode ([`framework::clock::deterministic`]) every tick processes one batch: the paused frames that follow a reload are always longer than 200 ms in the original, which lights one batch per frame there. While the lit-mode flag is set, each prop's state is set to whether its cell is powered, using cell coordinates divided by the integer-truncated cell widths ([`cell_width_int`]). Otherwise each prop's state is set to off. When the batch reaches the end of the list (signed comparison), the pass-active flag is cleared and the batch stops.
    pub fn do_animation_tick(&self, ticks: u32) {
        let acc = ticks.wrapping_add(self.tick_accumulator());
        self.put_tick_accumulator(acc);
        if acc < 201 && !framework::clock::deterministic() {
            return;
        }
        self.put_tick_accumulator(0);
        let mode = self.batch_mode();
        let city = ctx().city();
        let cwx = city.cell_width_x();
        let cwz = city.cell_width_z();
        let mut i = self.batch_start_index();
        let mut end = self.batch_size().saturating_add(i);
        let n = self.night_light_props.borrow().len().trunc::<u32>();
        if end > n {
            self.put_batch_mode(0);
            end = n;
        }
        if i >= end {
            return;
        }
        let fx = cell_width_int(cwx);
        let fz = cell_width_int(cwz);
        loop {
            let prop = self.night_light_props.borrow()[i as usize]
                .clone()
                .expect("cISC4PropOccupant null at +0xa58 (the original crashes)");
            let state = if mode == 1 {
                let o = prop.as_occupant().expect("AsOccupant null (the original crashes)");
                let mut pos = [0f32; 3];
                o.get_position(&mut pos);
                let pw = self.power_sim.borrow().clone().expect("+0xa48 null (the original crashes)");
                u32::from(pw.is_powered(cvtt_i32(pos[0] / fx), cvtt_i32(pos[2] / fz)))
            } else {
                0
            };
            prop.set_state(state);
            i = self.batch_start_index().wrapping_add(1);
            self.put_batch_start_index(i);
            if i >= end {
                return;
            }
        }
    }

    /// Applies a day/night change to every prop in the vector. Null entries are erased from the vector without advancing the iteration. With a non-zero argument, each prop's state is set to whether its cell is powered (coordinates multiplied by the inverse cell widths). Otherwise the state is set to the argument. Finally the batch position and the pass-active flag are reset to zero.
    pub fn switch_night_change_props(&self, on: u8) {
        let city = ctx().city();
        let cwx = city.cell_width_x();
        let cwz = city.cell_width_z();
        if !self.night_light_props.borrow().is_empty() {
            let rx = 1.0f32 / cwx;
            let rz = 1.0f32 / cwz;
            let mut i = 0usize;
            while i < self.night_light_props.borrow().len() {
                let p = self.night_light_props.borrow()[i].clone();
                match p {
                    None => {
                        self.night_light_props.borrow_mut().remove(i);
                    }
                    Some(prop) => {
                        let state = if on == 1 {
                            let o = prop.as_occupant().expect("AsOccupant null (the original crashes)");
                            let mut pos = [0f32; 3];
                            o.get_position(&mut pos);
                            let pw = self.power_sim.borrow().clone().expect("+0xa48 null (the original crashes)");
                            let x = cvtt_i32(pos[0] * rx);
                            u32::from(pw.is_powered(x, cvtt_i32(pos[2] * rz)))
                        } else {
                            u32::from(on)
                        };
                        prop.set_state(state);
                        i += 1;
                    }
                }
            }
        }
        self.put_batch_start_index(0);
        self.put_batch_mode(0);
    }

    /// Does nothing for a null lot or when the lot has no configuration. Otherwise it walks the lot's props. Each prop whose configuration ID equals the lot's tag, with bit 0 of the configuration's flags set, is removed from the prop manager. All references are released.
    pub fn remove_optional_props_in_lot(&self, lot: Option<&Rc<dyn LotInterface>>) {
        let Some(lot) = lot else { return };
        let Some(cfg) = lot.get_lot_configuration() else { return };
        let objects = cfg.get_lot_configuration_object_array();
        let n = objects.len().trunc::<u32>();
        let pm = self.prop_manager.borrow().clone().expect("+0xa40 null (the original crashes)");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        pm.get_lot_props(&mut list, Some(lot));
        for o in &list {
            let mut tag = 0u32;
            let has = o.get_lot_tag(&mut tag);
            if n != 0 && has {
                for obj in objects.iter() {
                    if obj.object_id == tag {
                        if obj.flags_1 & 1 != 0 {
                            pm.remove_prop_a(Some(o));
                        }
                        break;
                    }
                }
            }
        }
    }

    /// Handles a power change over a rectangle. Street props in the rectangle are updated when street props are enabled: night lights switch off when power is lost (state 1 to 0) and switch on at night when power is present (flag 0 to 1). Cell coordinates are divided by the integer-truncated cell widths. Each occupant is released. Then every prop in the list whose cell (x/16, z/16) lies inside the rectangle gets its timer state set to 8, with the powered flag as the value.
    pub fn do_power_changed(&self, rect: &GridRect<i32>) {
        let city = ctx().city();
        let cwx = city.cell_width_x();
        let cwz = city.cell_width_z();
        let pm = self.prop_manager.borrow().clone().expect("+0xa40 null (the original crashes)");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if pm.get_street_props_rect(&mut list, rect) && !list.is_empty() {
            let fx = cell_width_int(cwx);
            let fz = cell_width_int(cwz);
            for o in &list {
                let holder = o.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                let mut night = 0u8;
                let got = prop_u8(&*holder, PROP_NIGHT_LIGHT, &mut night);
                if got
                    && night == 1
                    && let Some(prop) = qi_prop(&**o)
                {
                    let mut pos = [0f32; 3];
                    o.get_position(&mut pos);
                    let pw = self.power_sim.borrow().clone().expect("+0xa48 null (the original crashes)");
                    if !pw.is_powered(cvtt_i32(pos[0] / fx), cvtt_i32(pos[2] / fz)) {
                        if prop.get_state() == 1 {
                            prop.set_state(0);
                        }
                    } else if self.is_night() && prop.get_state() == 0 {
                        prop.set_state(1);
                    }
                }
            }
        }
        // The list is read in place and only the props inside the rectangle are kept, in list order;
        // their timers are then set in that order. Reading a position touches neither the list nor
        // the power grid, so this matches a walk over a copy of the whole list, without the copy.
        let mut inside: Vec<(PropOccupantRef, i32, i32)> = Vec::new();
        for prop in self.power_dependent_props.borrow().iter() {
            let o = prop.as_occupant().expect("AsOccupant null (the original crashes)");
            let mut pos = [0f32; 3];
            o.get_position(&mut pos);
            let x = cvtt_i32(pos[0] * 0.0625f32);
            if rect.x1 <= x && rect.x2 >= x {
                let z = cvtt_i32(pos[2] * 0.0625f32);
                if rect.y1 <= z && rect.y2 >= z {
                    inside.push((prop.clone(), x, z));
                }
            }
        }
        for (prop, x, z) in inside {
            let pw = self.power_sim.borrow().clone().expect("+0xa48 null (the original crashes)");
            let on = pw.is_powered(x, z);
            prop.set_prop_timer_state(PropOccupantPropTimerMask(8), on);
        }
    }

    /// For each of the lot's props that carries the u8 property with ID 1784547111, sets the prop's state to whether that value differs from the lot's current state (as u8). Each prop is released afterwards.
    pub fn update_lot_state_props(&self, lot: &Rc<dyn LotInterface>) {
        let state = lot.get_state().0.trunc::<u8>();
        let pm = self.prop_manager.borrow().clone().expect("+0xa40 null (the original crashes)");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        pm.get_lot_props(&mut list, Some(lot));
        for o in &list {
            let holder = o.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
            let mut v = 0u8;
            if prop_u8(&*holder, PROP_LOT_STATE, &mut v)
                && let Some(prop) = qi_prop(&**o)
            {
                prop.set_state(u32::from(v != state));
            }
        }
    }

    /// The rectangle argument is not read. Each signpost in the list is moved to the terrain height at its position, which is the greater of the water level and the altitude. A signpost is only moved when its height differs by more than 0.01. Moving sets its position and tells the occupant manager to move it.
    pub fn update_signpost_heights(&self, _rect: &GridRect<f32>) {
        let terrain = ctx().try_terrain();
        let om = ctx().try_occupant_manager();
        let snapshot = self.sign_label_props.borrow().clone();
        for prop in &snapshot {
            if prop.get_prop_type() != PROP_TYPE_SIGNPOST {
                continue;
            }
            let o = prop.as_occupant().expect("AsOccupant null (the original crashes)");
            let mut pos = [0f32; 3];
            o.get_position(&mut pos);
            let t = terrain.as_ref().expect("SL::spTerrain null (the original crashes)");
            let alt = t.get_altitude(pos[0], pos[2]);
            let water = t.get_water_level_xz(pos[0], pos[2]);
            let h = if water > alt { water } else { alt };
            if (pos[1] - h).abs() > 0.01f32 {
                pos[1] = h;
                o.set_position(&pos);
                om.as_ref().expect("SL::spOccupantManager null (the original crashes)").move_occupant(Some(&o), true);
            }
        }
    }
}

impl Object for PropDeveloper {
    // Answers the three supported interface IDs with the matching pointer, and the object's own ID with itself, adding a reference in each case. Any other ID returns false.
    // AddRef increments the reference count. Release decrements it. On the last release, the object is destroyed by its owning `Rc`.
    framework::interfaces! { PropDeveloper {
        dyn Serializable,
        dyn PropDeveloperInterface,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.ref_count.add_ref(),
            framework::refcount::Op::Release => self.ref_count.release(|| ()),
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl MessageTarget2Interface for PropDeveloper {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// Dispatches on the message type. `0x8a0a0000` runs the power-changed handling for the rectangle in the message. `0x99ef1142` and `0x99ef1143` insert or remove an occupant, choosing the handler by the prop's kind (for removal, the network's kind is also used). `0x86ad10ee` runs an animation tick with the message value divided by 1000, and returns false when the animation flag is clear. `0xc9da0ee8` and `0xc9da0ee9` handle day and night: they set the night flag and the pass-active flag (2 or 1), shuffle the occupant vector, set the batch size to ceil(n / 8), and reset the batch position. `0xca5e5e27` updates the lot-state props of the lot found from the first two message values, without creating one. `0xaa36cee8` sets timer state 4 on the list for the key in the first value, using whether the second value is non-zero. `651370177` handles lighting. `1721067540` (simulator day) runs idle and date ticking on the list. `1148682801` (clock) updates the time-of-day range against hour + minute / 60, but only when the time has changed by at least the threshold. `1721067546` runs idle. `663642115` and `1737387578` update signpost heights. `0xe8bda2e7` (lot changed) removes optional props in the lot and posts a `0xca5e5e27` message. `1148682804` handles the clock mode. All other messages return true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        match t.cast_signed() {
            -1979208192 => {
                let rect = GridRect::<i32> {
                    x1: msg.get_data(1).trunc::<i32>(),
                    y1: msg.get_data(2).trunc::<i32>(),
                    x2: msg.get_data(3).trunc::<i32>(),
                    y2: msg.get_data(4).trunc::<i32>(),
                };
                self.do_power_changed(&rect);
            }
            -1712385725 => {
                if msg.get_data(3) == OCCUPANT_KIND_PROP {
                    self.handle_remove_occupant(&*msg_occupant(msg));
                } else if msg.get_data(3) == OCCUPANT_KIND_NETWORK {
                    self.handle_remove_network_occupant(&*msg_occupant(msg));
                }
            }
            -2035478290 => {
                if self.batch_mode() == 0 {
                    return false;
                }
                self.do_animation_tick((msg.get_data(2) / 1000).trunc::<u32>());
            }
            -1712385726 => {
                if msg.get_data(3) == OCCUPANT_KIND_PROP {
                    self.handle_insert_occupant(&*msg_occupant(msg));
                }
            }
            -908421400 | -908421399 => {
                let night = t.cast_signed() == -908421399;
                self.put_is_night(night);
                self.put_batch_mode(if night { 1 } else { 2 });
                framework::libcxx::random_shuffle(&mut self.night_light_props.borrow_mut()[..]);
                let n = self.night_light_props.borrow().len() as u64;
                self.put_batch_size(((n >> 3) + 1 - u64::from(n.trailing_zeros() >= 3)).trunc::<u32>());
                self.put_batch_start_index(0);
            }
            -899788761 => {
                let lm = self.lot_manager.borrow().clone().expect("+0xa38 null (the original crashes)");
                let x = msg.get_data(1).trunc::<i32>();
                let z = msg.get_data(2).trunc::<i32>();
                if let Some(lot) = lm.get_lot(x, z, false) {
                    self.update_lot_state_props(&lot);
                }
            }
            -1439211544 => {
                let key = msg.get_data(1).trunc::<u32>();
                let on = msg.get_data(2).trunc::<u32>() != 0;
                let list = self.effect_trigger_props.borrow().get(&key).cloned();
                if let Some(list) = list {
                    for prop in &list {
                        prop.set_prop_timer_state(PropOccupantPropTimerMask(4), on);
                    }
                }
            }
            651370177 => {
                let lm = sl_lighting_manager().expect("SL::spLightingManager null (the original crashes)");
                let night = lm.is_night();
                self.put_is_night(night);
                self.switch_night_change_props(u8::from(night));
            }
            1721067540 => {
                self.do_idle(0);
                let sim = ctx().simulator();
                let date = sim.get_sim_date();
                let props = self.sim_date_props.borrow().clone();
                for prop in &props {
                    prop.tick_simulator_date(&**date.as_ref().expect("GetSimDate null (the original crashes)"));
                }
            }
            1148682801 => {
                let clock = sl_24_hour_clock().expect("SL::sp24HourClock null (the original crashes)");
                let hour = clock.get_hour().to_f32_lossy();
                let minute = clock.get_minute().to_f32_lossy();
                let now = minute / 60.0f32 + hour;
                if (self.last_time_of_day() - now).abs() >= self.time_change_threshold() {
                    self.put_last_time_of_day(now);
                    let props = self.time_of_day_props.borrow().clone();
                    for prop in &props {
                        let (mut start, mut end) = (0f32, 0f32);
                        prop.get_time_of_day_range(&mut start, &mut end);
                        let on = if end >= start { now >= start && end >= now } else { end >= now || now >= start };
                        prop.set_prop_timer_state(PropOccupantPropTimerMask(1), on);
                    }
                }
            }
            1721067546 => {
                let _ = msg.get_data(3);
                self.do_idle(0);
            }
            663642115 | 1737387578 => {
                let _ = msg.get_data(1);
                let _ = msg.get_data(2);
                self.update_signpost_heights(&GridRect::<f32>::default());
            }
            -390225177 => {
                let lot = msg_lot(msg);
                let (mut x, mut z) = (0i32, 0i32);
                lot.get_location(&mut x, &mut z);
                let (mut sx, mut sz) = (0u8, 0u8);
                lot.get_size(&mut sx, &mut sz);
                let lm = self.lot_manager.borrow().clone().expect("+0xa38 null (the original crashes)");
                let Some(cur) = lm.get_lot(x, z, true) else { return true };
                let (mut cx, mut cz) = (0u8, 0u8);
                cur.get_size(&mut cx, &mut cz);
                if sx != cx || sz != cz {
                    return true;
                }
                if !lot.is_in_livable_state() {
                    self.remove_optional_props_in_lot(Some(&cur));
                }
                let d1 = msg.get_data(1).trunc::<u32>();
                let d2 = msg.get_data(2).trunc::<u32>();
                let data3 = (d1 ^ 2) | u32::from(d2.trunc::<u8>() ^ 3) == 0;
                if let Some(ms2) = sl_ms2() {
                    ms2.post(&msg::Msgca5e5027 { x, z, data3 }, false);
                }
            }
            1148682804 => {
                let Some(clock) = sl_24_hour_clock() else { return true };
                let on = match msg.get_data(2).trunc::<u32>() {
                    0 => {
                        if clock.get_visual_time_mode().0 != 2 {
                            return true;
                        }
                        1
                    }
                    1 => {
                        if clock.get_visual_time_mode().0 != 1 {
                            return true;
                        }
                        0
                    }
                    _ => return true,
                };
                self.switch_night_change_props(on);
            }
            _ => {}
        }
        true
    }
}

impl PropDeveloper {
    /// Reads the record written by `write`, reporting why a record was refused: a version below 4, a count above
    /// [`MAX_SAVED_REQUESTERS`] or [`MAX_SAVED_PROPS`], a missing requester, or a truncated stream.
    /// Every scalar read is stored back into the state.
    pub fn read_checked(&self, istream: &dyn IStream) -> Result<(), LoadError> {
        let s = istream;
        let read_occ = || -> Option<PropOccupantRef> {
            let out: Option<PropOccupantRef> =
                ::av_lib::load_save::read_serializable_as(s, IID_PROP_OCCUPANT_SER, false).ok().flatten();
            out
        };
        let version = read_u16_checked(istream)?;
        if version < 4 {
            return Err(LoadError::UnsupportedVersion { expected: 5, got: u32::from(version) });
        }
        self.put_run_state(read_i8_checked(istream)?);
        let mut it = self.it();
        read_scanning_iterator(istream, &mut it);
        self.put_it(it);
        self.put_wealth_requester_added(read_u8_checked(istream)? != 0);
        let n = read_bounded_count(istream, MAX_SAVED_REQUESTERS)?;
        {
            let mut reqs = self.requesters.borrow_mut();
            reqs.clear();
            // The count comes from the file: grow as records are actually read instead of trusting it.
            for _ in 0..n {
                let out: Option<Rc<dyn PropRequester>> =
                    ::av_lib::load_save::read_serializable(s, false).ok().flatten();
                let Some(out) = out else { return Err(LoadError::MissingRequiredObject("prop requester")) };
                reqs.push(Some(out));
                if istream.get_error() {
                    return Err(LoadError::StreamError);
                }
            }
        }
        let out: Option<Rc<dyn LotManager>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.lot_manager.borrow_mut() = out;
        let out: Option<Rc<dyn PropManagerInterface>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.prop_manager.borrow_mut() = out;
        let out: Option<Rc<dyn NetworkLotManagerInterface>> =
            ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.network_lot_manager.borrow_mut() = out;
        self.put_batch_start_index(read_u32_checked(istream)?);
        self.put_batch_mode(read_u32_checked(istream)?);
        self.put_batch_size(read_u32_checked(istream)?);
        self.put_tick_accumulator(read_u32_checked(istream)?);
        self.put_is_night(read_u8_checked(istream)? != 0);
        let n = read_bounded_count(istream, MAX_SAVED_PROPS)?;
        {
            let mut v = self.night_light_props.borrow_mut();
            v.clear();
            for _ in 0..n {
                v.push(read_occ());
                if istream.get_error() {
                    return Err(LoadError::StreamError);
                }
            }
        }
        let pairs = read_bounded_count(istream, MAX_SAVED_PROPS)?;
        for _ in 0..pairs {
            if istream.get_error() {
                return Err(LoadError::StreamError);
            }
            let key = read_u32_checked(istream)?;
            let inserted = self.effect_trigger_props.borrow_mut().insert(key, Vec::new());
            let m = read_bounded_count(istream, MAX_SAVED_PROPS)?;
            for _ in 0..m {
                if istream.get_error() {
                    return Err(LoadError::StreamError);
                }
                let o = read_occ();
                if let (true, Some(o)) = (inserted, o) {
                    self.effect_trigger_props.borrow_mut().get_mut(&key).expect("newly inserted node").push(o);
                }
            }
        }
        for list in [&self.time_of_day_props, &self.sim_date_props, &self.power_dependent_props] {
            let n = read_bounded_count(istream, MAX_SAVED_PROPS)?;
            for _ in 0..n {
                if istream.get_error() {
                    return Err(LoadError::StreamError);
                }
                if let Some(o) = read_occ() {
                    list.borrow_mut().push(o);
                }
            }
        }
        if version >= 5 {
            self.put_signs_labels_visible(read_u8_checked(istream)? != 0);
            let n = read_bounded_count(istream, MAX_SAVED_PROPS)?;
            for _ in 0..n {
                if istream.get_error() {
                    return Err(LoadError::StreamError);
                }
                if let Some(o) = read_occ() {
                    self.sign_label_props.borrow_mut().push(o);
                }
            }
        }
        if istream.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for PropDeveloper {
    /// Writes the state in this order: version 5 as u16, the signed state byte, the iterator, the sticky flag, the requester list (count and entries), the lot, prop and network-lot managers, the animation counters, the night flag, the occupant vector, the map (count, then each key with its occupant list in key order), the per-kind lists, the network-visibility flag, and the network list. Returns true only if the stream reports no error.
    fn write(&self, ostream: &dyn OStream) -> bool {
        let s = ostream;
        let w = |o: Option<Rc<dyn Object>>| {
            ::av_lib::load_save::write_serializable_rc(s, o.as_ref());
        };
        ostream.set_uint16(5);
        ostream.set_sint8(self.run_state());
        write_scanning_iterator(ostream, &self.it());
        ostream.set_uint8(u8::from(self.wealth_requester_added()));
        {
            let reqs = self.requesters.borrow();
            ostream.set_uint32(reqs.len().trunc::<u32>());
            for r in reqs.iter() {
                w(r.clone().map(|r| r as Rc<dyn Object>));
            }
        }
        w(self.lot_manager.borrow().clone().map(|r| r as Rc<dyn Object>));
        w(self.prop_manager.borrow().clone().map(|r| r as Rc<dyn Object>));
        w(self.network_lot_manager.borrow().clone().map(|r| r as Rc<dyn Object>));
        ostream.set_uint32(self.batch_start_index());
        ostream.set_uint32(self.batch_mode());
        ostream.set_uint32(self.batch_size());
        ostream.set_uint32(self.tick_accumulator());
        ostream.set_uint8(u8::from(self.is_night()));
        {
            let v = self.night_light_props.borrow();
            ostream.set_uint32(v.len().trunc::<u32>());
            for o in v.iter() {
                w(o.clone().map(|o| o as Rc<dyn Object>));
            }
        }
        {
            let map = self.effect_trigger_props.borrow();
            ostream.set_uint32(map.len().trunc::<u32>());
            for (k, list) in map.iter() {
                ostream.set_uint32(*k);
                ostream.set_uint32(list.len().trunc::<u32>());
                for o in list {
                    w(Some(o.clone() as Rc<dyn Object>));
                }
            }
        }
        for list in [&self.time_of_day_props, &self.sim_date_props, &self.power_dependent_props] {
            let l = list.borrow();
            ostream.set_uint32(l.len().trunc::<u32>());
            for o in l.iter() {
                w(Some(o.clone() as Rc<dyn Object>));
            }
        }
        ostream.set_uint8(u8::from(self.signs_labels_visible()));
        {
            let l = self.sign_label_props.borrow();
            ostream.set_uint32(l.len().trunc::<u32>());
            for o in l.iter() {
                w(Some(o.clone() as Rc<dyn Object>));
            }
        }
        !ostream.get_error()
    }

    /// Rejects versions below 4 by returning false. Otherwise it reverses the write: the requester and occupant vectors are resized and each entry is read. Each map pair is inserted with an empty list. If the key already existed, the occupants read for it are discarded. Only non-null occupants are added to the lists. The network-visibility flag and the network list are read only from version 5. Returns true only if the stream reports no error.
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_checked(istream).is_ok()
    }

    framework::gzclsid! {
        /// Returns the class identifier for the prop developer.
        return CLSID_PROP_DEVELOPER
    }
}

impl PropDeveloperInterface for PropDeveloper {
    /// Runs once: stores (with `AddRef`) the lot manager, prop manager, the city's network lot manager and the power simulator.
    /// If the wealth requester has not been set up yet, creates a wealth requester, registers it as a prop requester and releases the local reference.
    /// On the first run, sets the tract iterator to cover tracts 0 to cx/8 - 1 and cz/8 - 1 (empty when either is 0), starting at x = z = 0, with `state = (bottom | right) >> 30 & 2`.
    /// Adds agents 10 and 4 named "cSC4PropDeveloper" (with 2) to the simulator, subscribes to the 13 [`NOTIFICATIONS`] on the message system and adds tickable object 192 to the ATM. Returns true.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.put_initialized(true);
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = ctx().try_lot_manager();
        }
        if self.prop_manager.borrow().is_none() {
            *self.prop_manager.borrow_mut() = ctx().try_prop_manager();
        }
        if self.network_lot_manager.borrow().is_none() {
            let city = ctx().city();
            *self.network_lot_manager.borrow_mut() = city.get_network_lot_manager();
        }
        if self.power_sim.borrow().is_none() {
            *self.power_sim.borrow_mut() = ctx().try_power_sim();
        }
        if !self.wealth_requester_added() {
            let wealth = new_wealth_requester();
            self.add_prop_requester(Some(&wealth));
            self.put_wealth_requester_added(true);
        }
        if self.run_state() == 0 {
            self.put_run_state(1);
            let city = ctx().city();
            let tx = (city.cell_count_x().cast_unsigned() >> 3).cast_signed();
            let tz = (city.cell_count_z().cast_unsigned() >> 3).cast_signed();
            let mut it = self.it_mut();
            it.rect.left = 0;
            it.rect.top = 0;
            it.rect.right = tx.wrapping_sub(1);
            it.rect.bottom = tz.wrapping_sub(1);
            if tx == 0 {
                it.rect.right = 0;
            }
            if tz == 0 {
                it.rect.bottom = 0;
            }
            let tract_state = (it.rect.bottom | it.rect.right).cast_unsigned();
            it.value_4 = 0;
            it.value_8 = 0;
            it.byte_0 = ((tract_state >> 30) & 2) as i8;
        }
        let t = self.as_target();
        let name = EngineString::from_str("cSC4PropDeveloper");
        if let Some(sim) = ctx().try_simulator() {
            sim.add_agent(t.as_ref(), 10, &name, 2);
            sim.add_agent(t.as_ref(), 4, &name, 2);
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), &t) {
            SUBSCRIPTIONS.add(&*ms2, t);
        }
        if let Some(atm) = sl_atm() {
            atm.add_tickable_object(t.as_ref(), ANIMATION_TICK_PRIORITY);
        }
        true
    }

    /// Only does anything if the developer was started.
    /// Releases the map's occupants and clears the map, then releases and clears the two prop lists.
    /// Releases the entries of the requester list but keeps the pointers in place.
    /// Releases the vector of requesters if it is present, then clears it.
    /// Removes the agent from the city's simulator, unsubscribes the 13 [`NOTIFICATIONS`] from the message system, removes tickable object 192 from the ATM and clears the started flag.
    /// Releases the four services and, if requesters were set up, releases each one, clears the list and marks it unset. Returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        self.effect_trigger_props.borrow_mut().clear();
        for list in [&self.time_of_day_props, &self.sim_date_props] {
            drop(std::mem::take(&mut *list.borrow_mut()));
        }
        drop(std::mem::take(&mut *self.night_light_props.borrow_mut()));
        let t = self.as_target();
        if let Some(sim) = ctx().try_city().and_then(|c| c.get_simulator()) {
            sim.remove_agent_by_target(t.as_ref());
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), &t) {
            SUBSCRIPTIONS.remove(&*ms2, t);
        }
        if let Some(atm) = sl_atm() {
            atm.remove_tickable_object(t.as_ref(), ANIMATION_TICK_PRIORITY);
        }
        if self.run_state() != 0 {
            self.put_run_state(0);
        }
        drop(self.lot_manager.borrow_mut().take());
        drop(self.prop_manager.borrow_mut().take());
        drop(self.network_lot_manager.borrow_mut().take());
        drop(self.power_sim.borrow_mut().take());
        if !self.wealth_requester_added() {
            return true;
        }
        self.requesters.borrow_mut().clear();
        self.put_wealth_requester_added(false);
        true
    }

    /// Takes a reference to the requester and appends it to the requester list.
    fn add_prop_requester(&self, prop_requester: Option<&Rc<dyn PropRequester>>) {
        let r = prop_requester.expect("cISC4PropRequester null (the original falls into AddRef)");
        self.requesters.borrow_mut().push(Some(r.clone()));
    }

    /// Removes the first entry matching the requester (by identity) from the list and releases it; does nothing if it is absent.
    fn remove_prop_requester(&self, prop_requester: Option<&Rc<dyn PropRequester>>) {
        let target = prop_requester.map(|r| Rc::as_ptr(r).cast::<()>());
        let pos =
            self.requesters.borrow().iter().position(|e| e.as_ref().map(|r| Rc::as_ptr(r).cast::<()>()) == target);
        let Some(pos) = pos else { return };
        self.requesters.borrow_mut().remove(pos);
        // the original's Release through the pointer (a null one crashes); the reference is the Rc's
        let _ = prop_requester.expect("cISC4PropRequester null (the original falls into Release)");
    }

    /// Calls the tract update on every tract in the grid, whose dimensions are the cell counts divided by 8 (shifted right by 3), unsigned.
    fn update_all_optional_props(&self) {
        let city = ctx().city();
        let tx = (city.cell_count_x().cast_unsigned() >> 3).cast_signed();
        let cz = city.cell_count_z().cast_unsigned();
        let mut x = 0i32;
        while x != tx {
            let mut z = 0i32;
            while (cz >> 3).cast_signed() != z {
                self.update_tract(x, z);
                z += 1;
            }
            x += 1;
        }
    }

    /// Sets whether signs and labels are shown. If the value is unchanged, does nothing.
    /// Otherwise stores the new value and, for each prop in the list, sets flag 2 on its occupant to show it or clears flag 2 to hide it.
    fn show_signs_and_labels(&self, visible: bool) {
        if visible == self.signs_labels_visible() {
            return;
        }
        self.put_signs_labels_visible(visible);
        let props = self.sign_label_props.borrow().clone();
        for prop in &props {
            let o = prop.as_occupant().expect("AsOccupant null (the original crashes)");
            if visible {
                o.set_flag(2);
            } else {
                o.clear_flag(2);
            }
        }
    }

    /// Flips the signs-and-labels visibility.
    fn toggle_signs_and_labels(&self) {
        self.show_signs_and_labels(!self.signs_labels_visible());
    }

    /// Returns whether signs and labels are currently visible.
    fn are_signs_and_labels_visible(&self) -> bool {
        self.signs_labels_visible()
    }
}

#[cfg(test)]
mod tests_creation;
#[cfg(test)]
mod tests_lifecycle;
#[cfg(test)]
mod tests_night_power;
#[cfg(test)]
mod tests_occupants;
#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
mod tests_support;
#[cfg(test)]
mod tests_time;
