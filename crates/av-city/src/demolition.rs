//! The demolition occupant filters, which back the demolition tool's queries.

use ::av_lib::load_save_help::LoadError;
use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId, Subscriptions};
use av_iface::prelude::ctx;
use std::cell::Cell;
use std::rc::Rc;

use av_iface::*;

/// Occupant type values that the filters test.
pub const K_TYPE_BUILDING: u32 = 0x2781_28a0;
pub const K_TYPE_2890D4DE: u32 = 0x2890_d4de;
pub const K_TYPE_PROP: u32 = 0xa823_821e;
pub const K_TYPE_NETWORK: u32 = 0xc772_bf98;
pub const K_TYPE_096E763C: u32 = 0x096e_763c;
pub const K_TYPE_FLORA: u32 = 0x7475_8926;
pub const K_TYPE_FOUNDATION: u32 = 0x68fd_0c69;
/// The interface ID the network branch queries for. The object that answers it is a network occupant.
pub const IID_NETWORK_OCCUPANT_A821EF94: u32 = 0xa821_ef94;
/// `HasAnyNetworkFlag` mask of the network branch (`movl $0x1f4f`).
pub const K_NETWORK_FLAGS_NOT_DEMOLISHABLE: u32 = 0x1f4f;
/// OccupantImmovabilityFilter's property (`703599590`).
pub const K_IMMOVABLE_PROPERTY: u32 = 0x29f0_13e6;

/// DemolitionOccupantFilter (sizeof 0x40; a RealisticOccupantFilter).
#[derive(Default)]
pub struct DemolitionOccupantFilter {
    /// The occupant filter's reference count.
    pub ref_count: Cell<u32>,
    /// Flags of the realistic and default occupant filters, read and written by those filters.
    pub realistic_flag_14: u8,
    pub realistic_flag_15: u8,
    pub realistic_flag_16: u8,
    /// Whether to test the position against the rectangle below.
    pub use_bounds: bool,
    /// Minimum x, minimum z, maximum x, and maximum z.
    pub bounds: [f32; 4],
    /// Whether to ask the filter whether the occupant can be removed, using the argument below.
    pub check_can_remove: bool,
    pub can_remove_arg: i32,
    /// A filter that is asked first.
    pub filter30: Option<Rc<dyn OccupantFilterInterface>>,
    /// A filter asked for the types that pass.
    pub filter38: Option<Rc<dyn OccupantFilterInterface>>,
}

/// The realistic occupant filter's `realistic_is_occupant_included` is implemented elsewhere. Its inner `is_property_holder_included` is virtual, and the demolition filter keeps the default implementation, so a realistic filter with the same fields at the same offsets gives the same answer.
fn realistic_is_occupant_included(f: &DemolitionOccupantFilter, o: &Rc<dyn OccupantInterface>) -> bool {
    let r = ::av_lib::occupant_filter::RealisticOccupantFilter::default();
    r.always_buildings.set(f.realistic_flag_14 != 0);
    r.realistic_group_allowed.set(f.realistic_flag_15 != 0);
    r.always_props.set(f.realistic_flag_16 != 0);
    r.is_occupant_included(Some(o))
}

/// The default occupant filter's `default_is_occupant_included` is implemented elsewhere. As above, the virtual `is_property_holder_included` is the default's.
fn default_is_occupant_included(_f: &DemolitionOccupantFilter, o: &Rc<dyn OccupantInterface>) -> bool {
    ::av_lib::occupant_filter::DefaultOccupantFilter::default().is_occupant_included(Some(o))
}

/// Reads the current view filter from the 3D view. Its first member is the occupant filter that `demolish_region` keeps. The 3D view is not null-checked.
fn view3d_current_view_filter() -> Option<Rc<dyn OccupantFilterInterface>> {
    ctx().view3d().get_current_view_filter_info()
}

/// Returns the current view level reported by the 3D view.
fn view3d_current_view_level() -> i32 {
    ctx().view3d().get_current_view_level()
}

impl DemolitionOccupantFilter {
    /// Base test: an occupant the realistic filter rejects is only dropped when the default filter accepts it.
    /// A detached copy of the filter configuration (the `Copy` fields plus clones of the two chained
    /// filters), so the caller can drop its `RefCell` guard before calling out into other COM objects.
    pub fn snapshot(&self) -> DemolitionOccupantFilter {
        DemolitionOccupantFilter {
            ref_count: Cell::new(0),
            realistic_flag_14: self.realistic_flag_14,
            realistic_flag_15: self.realistic_flag_15,
            realistic_flag_16: self.realistic_flag_16,
            use_bounds: self.use_bounds,
            bounds: self.bounds,
            check_can_remove: self.check_can_remove,
            can_remove_arg: self.can_remove_arg,
            filter30: self.filter30.clone(),
            filter38: self.filter38.clone(),
        }
    }

    pub fn is_occupant_included(&self, o: &Rc<dyn OccupantInterface>) -> bool {
        if !realistic_is_occupant_included(self, o) && default_is_occupant_included(self, o) {
            return false;
        }
        if let Some(f) = &self.filter30
            && !f.is_occupant_included(Some(o))
        {
            return false;
        }
        if self.use_bounds {
            let mut p = [0.0f32; 3];
            o.get_position(&mut p);
            // ucomiss + jb: below the bound or unordered drops it.
            let inside =
                p[0] >= self.bounds[0] && p[2] >= self.bounds[1] && self.bounds[2] >= p[0] && self.bounds[3] >= p[2];
            if !inside {
                return false;
            }
        }
        if self.check_can_remove && !o.can_remove(self.can_remove_arg) {
            return false;
        }
        let t = o.get_type();
        match t {
            K_TYPE_BUILDING | K_TYPE_2890D4DE | K_TYPE_PROP | K_TYPE_NETWORK | K_TYPE_096E763C | K_TYPE_FLORA => {}
            K_TYPE_FOUNDATION => {
                // The QI result is not checked: the original calls through the null pointer.
                let f = o.as_foundation_occupant().expect("cISC4FoundationOccupant QI is dereferenced unchecked");
                return f.get_usage() == 1;
            }
            _ => return false,
        }
        let r = match &self.filter38 {
            Some(f) => f.is_occupant_included(Some(o)),
            None => true,
        };
        if t != K_TYPE_NETWORK || !r {
            return r;
        }
        if view3d_current_view_level() == 1 {
            return true;
        }
        match o.as_network_occupant() {
            Some(n) => !n.has_any_network_flag(K_NETWORK_FLAGS_NOT_DEMOLISHABLE),
            None => true,
        }
    }
}

impl Drop for DemolitionOccupantFilter {
    /// Releases `filter38`, then `filter30`, then the base occupant filter.
    fn drop(&mut self) {
        drop(self.filter38.take());
        drop(self.filter30.take());
    }
}

/// Reads a boolean property value from the property holder, via `get_val_bool`.
fn get_property_bool(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut bool) -> bool {
    match h.and_then(|h| h.get_property(id)) {
        Some(p) => p.get_property_value().get_val_bool(out) & 0xff != 0,
        None => false,
    }
}

/// OccupantImmovabilityFilter (an OccupantFilter).
#[derive(Debug, Default)]
pub struct OccupantImmovabilityFilter;

impl OccupantImmovabilityFilter {
    /// Matches props, networks, buildings, and 0x2890d4de occupants whose property 0x29f013e6 is not true.
    pub fn is_occupant_included(&self, o: &dyn OccupantInterface) -> bool {
        let t = o.get_type();
        if !matches!(t, K_TYPE_PROP | K_TYPE_NETWORK | K_TYPE_BUILDING | K_TYPE_2890D4DE) {
            return false;
        }
        let mut immovable = false;
        let h = o.as_property_holder();
        get_property_bool(h.as_ref(), K_IMMOVABLE_PROPERTY, &mut immovable);
        !immovable
    }
}

// Only the base cleanup happens here; the struct's drop handles it.

// ---------------------------------------------------------------------------------------------
// The demolition (R-O0-15a).
// Unlike the original game, the COM subobjects (message target and serializable) are trait impls
// on the same Rc, and the last release drops the object instead of deleting it.
// Unlike the original game, the data of message 0xa9ded179 (a heap block) is a `LotDemolishedData`
// kept as the message's object, read through its concrete type, which exists only in Avenue.
// ---------------------------------------------------------------------------------------------

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Weak;

use framework::libcxx::ByAddress;
use framework::message2::{
    Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};

use crate::query_helpers::OccupantFilter;
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

/// The class ID of the demolition component.
pub const CLSID_DEMOLITION: u32 = 0x0990_c38a;
/// Interface ID answered by the component's serializable subobject.
pub const IID_IGZ_SERIALIZABLE_DEMOLITION: u32 = 0xe4fd_a3d4;
/// Interface ID for the message-target interface, answered by its message-target subobject.
pub const IID_DEMOLITION_MESSAGE_TARGET: u32 = 0x4522_94aa;
/// Init registers for notifications: exemplar reload, city loaded, and lot demolished.
pub const MSG_RELOAD_PROPERTIES: u32 = <msg::ExemplarChanged as MessageId>::ID;
pub const MSG_26D31EC1: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_LOT_DEMOLISHED: u32 = <msg::LotDemolished as MessageId>::ID;
/// Message posted by `update_networks` for an occupant of type 0x2890d4de.
pub const MSG_OCCUPANT_DEMOLISHED_AA7A014D: u32 = <msg::NetworkOccupantDestroyed as MessageId>::ID;
/// The IID `ReadProperties` passes to `SL::spRM->GetResource` (cISCResExemplar).
pub const IID_ISC_RES_EXEMPLAR_DEMOLITION: u32 = 0xa521_60f5;
/// Exemplar lookup keys (type, group, instance) used by `read_properties`.
pub const KEY_MODEL_THRESHOLDS: (u32, u32, u32) = (0x6534_284a, 0x690f_693f, 0x2a8a_09ca);
pub const KEY_DEMOLISH_COSTS: (u32, u32, u32) = (0x6534_284a, 0xe7e2_c2db, 0xe8da_7677);
/// Property IDs `ReadProperties` reads (0x6a8a09d2..0x6a8a09d5, 0x2ab845e7).
pub const PROP_SMALL_MEDIUM_MODEL_THRESHOLD: u32 = 0x6a8a_09d2;
pub const PROP_MEDIUM_LARGE_MODEL_THRESHOLD: u32 = 0x6a8a_09d3;
pub const PROP_SMALL_MEDIUM_GROUP_THRESHOLD: u32 = 0x6a8a_09d4;
pub const PROP_MEDIUM_LARGE_GROUP_THRESHOLD: u32 = 0x6a8a_09d5;
pub const PROP_COST_TO_DEMOLISH_DESTROYED_LOT_TILE: u32 = 0x2ab8_45e7;
/// `DemolishLots` adds this to the flags it passes to `DemolishRegion` (`orl $0x2000`).
pub const K_DEMOLISH_FLAG_LOTS: u32 = 0x2000;

thread_local! {
    /// Cost per tile to demolish a destroyed lot. Defaults to 3.
    pub static K_COST_TO_DEMOLISH_DESTROYED_LOT_TILE: Cell<u32> = const { Cell::new(3) };
    /// Model threshold separating medium from large. Defaults to 128.
    pub static K_MEDIUM_LARGE_MODEL_THRESHOLD: Cell<u32> = const { Cell::new(128) };
    /// Model threshold separating small from medium. Defaults to 64.
    pub static K_SMALL_MEDIUM_MODEL_THRESHOLD: Cell<u32> = const { Cell::new(64) };
    /// Group threshold separating medium from large. Defaults to 100.
    pub static K_MEDIUM_LARGE_GROUP_THRESHOLD: Cell<u32> = const { Cell::new(100) };
    /// Group threshold separating small from medium. Defaults to 20.
    pub static K_SMALL_MEDIUM_GROUP_THRESHOLD: Cell<u32> = const { Cell::new(20) };
}

/// The demolition occupant filter, a COM object. It holds the occupant filter base, which carries the reference count,
/// and its fields sit in a `RefCell`. This is because `get_demolishable_rect_occupants` and `demolish_region` write fields from `use_bounds` to `filter38` through the base pointer.
#[derive(Default)]
pub struct DemolitionFilterCom {
    pub base: OccupantFilter,
    pub inner: RefCell<DemolitionOccupantFilter>,
    /// The object's own `Rc` once it is one (set by `into_rc`).
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
}
::av_lib::occupant_filter_com!(DemolitionFilterCom, base, into_rc me);

impl OccupantFilterInterface for DemolitionFilterCom {
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let o = occupant.expect("cSC4DemolitionOccupantFilter: null occupant (the original dereferences it)");
        // Copy out first: the checks below call arbitrary COM objects that may touch this filter.
        let snap = self.inner.borrow().snapshot();
        snap.is_occupant_included(o)
    }
    /// Virtual slot 4: whether an occupant of the given type is included.
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.base.is_occupant_type_included(occupant_type)
    }
    /// Virtual slot 5: the default property-holder inclusion test.
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        ::av_lib::occupant_filter::DefaultOccupantFilter::default().is_property_holder_included(holder)
    }
}

/// What a 0xa9ded179 message carries (a heap block that the original deletes on receipt):
/// `lot`: the lot.
/// `rezone`: rezone the lot's rectangle afterwards.
pub struct LotDemolishedData {
    pub lot: Option<Rc<dyn LotInterface>>,
    pub rezone: bool,
}

/// IID of [`LotDemolishedData`], which exists only in Avenue: the original has no such ID, since
/// its block is plain data.
pub const IID_PORT_LOT_DEMOLISHED_DATA: u32 = 0xffff_0d81;
impl framework::object::InterfaceId for LotDemolishedData {
    const IID: u32 = IID_PORT_LOT_DEMOLISHED_DATA;
}
framework::role_slot!(LotDemolishedData);
impl Object for LotDemolishedData {
    framework::interfaces! { LotDemolishedData { struct LotDemolishedData } }
}

impl LotDemolishedData {
    pub fn new(lot: Option<Rc<dyn LotInterface>>, rezone: bool) -> Rc<LotDemolishedData> {
        let data = Rc::new(LotDemolishedData { lot, rezone });
        THREAD_STATE.with(|tls| tls.lot_demolished_data.publish(&data));
        data
    }

    /// The block behind a generic handle, read from this crate's typed slot. None when the handle is not a block this crate created.
    pub fn concrete_of<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<LotDemolishedData>> {
        THREAD_STATE.with(|tls| tls.lot_demolished_data.get(handle))
    }
}

/// Demolition.
#[derive(Default)]
pub struct Demolition {
    /// Self handle: `init`/`shutdown` are interface methods the game calls through `&dyn` that hand the
    /// object to the message server (`target`), so no `Rc` reaches them (docs/ARCHITECTURE.md).
    me: RefCell<Weak<Demolition>>,
    /// Reference count for a counted class; its last release runs shutdown (see `COUNTED_CLASSES`).
    pub ref_count: framework::refcount::RefCount,
    /// Plain-data scalars (initialized flag and the city's cell counts).
    st: Cell<DemolitionState>,
    pub filter: RefCell<Option<Rc<DemolitionFilterCom>>>,
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The lot developer, obtained from the building development simulation.
    pub lot_developer: RefCell<Option<Rc<dyn LotDeveloperInterface>>>,
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
}

/// Plain-data scalars of the demolition service (`Copy`, so the `Cell` has no re-entrancy risk).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DemolitionState {
    initialized: bool,
    /// The city's cell count in X and in Z, read at init.
    cell_count_x: i32,
    cell_count_z: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<DemolitionState>();
};

fn demolition_ms2() -> Rc<dyn MessageServer2Interface> {
    ctx().ms2()
}

/// Reads a u32 property from a property holder into `out`, and reports whether it was found.
fn prop_u32(h: &dyn PropertyHolderInterface, id: u32, out: &Cell<u32>) -> bool {
    let mut v = out.get();
    let r = match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(&mut v) & 0xff != 0,
        None => false,
    };
    out.set(v);
    r
}

/// Gets the resource for the key from the resource manager (argument 0xa52160f5). None when it
/// fails.
fn rm_exemplar(k: (u32, u32, u32)) -> Option<Rc<dyn ResExemplarInterface>> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
    let key = PersistResourceKey { type_id: k.0, group_id: k.1, instance_id: k.2 };
    let any = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR_DEMOLITION)?;
    any.role::<dyn ResExemplarInterface>()
}

/// Creates a cell region for the rectangle: width `x2 + 1 - x1`, height `y2 + 1 - y1`, and `(h >> 5) + (h & 31 != 0)` words. Used by `do_message` and `demolish_lots`.
fn new_cell_region(bounds: GridRect<i32>, fill: u32) -> CellRegion<i32> {
    let w = (bounds.x2.cast_unsigned()).wrapping_add(1).wrapping_sub(bounds.x1.cast_unsigned());
    let h = (bounds.y2.cast_unsigned()).wrapping_add(1).wrapping_sub(bounds.y1.cast_unsigned());
    let words = (h >> 5) + 1 - u32::from((h & 0x1f) < 1);
    CellRegion {
        bounds,
        unused_10: 0,
        width: w,
        height: h,
        row_word_count: words,
        rows: (0..w).map(|_| vec![fill; words as usize]).collect(),
    }
}

/// Returns the smallest rectangle covering both inputs: the smaller minimums and the larger maximums. On ties it takes the value from `b`, which is the same either way.
fn union_rect(a: &GridRect<i32>, b: &GridRect<i32>) -> GridRect<i32> {
    GridRect { x1: a.x1.min(b.x1), y1: a.y1.min(b.y1), x2: a.x2.max(b.x2), y2: a.y2.max(b.y2) }
}

impl Demolition {
    /// The message types the demolition manager listens to, in subscription order.
    const SUBSCRIPTIONS: Subscriptions =
        msg::subscriptions![msg::ExemplarChanged, msg::CityPostInit, msg::LotDemolished];

    pub fn new() -> Rc<Self> {
        let d = Rc::new(Self::default());
        *d.me.borrow_mut() = Rc::downgrade(&d);
        d
    }

    fn target(&self) -> TargetRef {
        self.me.borrow().upgrade().expect("cSC4Demolition outside its Rc") as TargetRef
    }

    fn filter(&self) -> Rc<DemolitionFilterCom> {
        self.filter.borrow().clone().expect("cSC4Demolition +0x28 null (the original does not test)")
    }

    /// Nothing to free here. Members are released by `shutdown`, which `release` calls first.
    pub fn destroy(&self) {}

    /// Loads the four model and group thresholds from exemplar 0x690f693f/0x2a8a09ca, and the cost per destroyed lot tile from 0xe7e2c2db/0xe8da7677. A missing exemplar or property leaves the statics unchanged.
    pub fn read_properties(&self) {
        if let Some(ex) = rm_exemplar(KEY_MODEL_THRESHOLDS)
            && let Some(h) = ex.as_isc_property_holder()
        {
            K_SMALL_MEDIUM_MODEL_THRESHOLD.with(|c| prop_u32(&*h, PROP_SMALL_MEDIUM_MODEL_THRESHOLD, c));
            K_MEDIUM_LARGE_MODEL_THRESHOLD.with(|c| prop_u32(&*h, PROP_MEDIUM_LARGE_MODEL_THRESHOLD, c));
            K_SMALL_MEDIUM_GROUP_THRESHOLD.with(|c| prop_u32(&*h, PROP_SMALL_MEDIUM_GROUP_THRESHOLD, c));
            K_MEDIUM_LARGE_GROUP_THRESHOLD.with(|c| prop_u32(&*h, PROP_MEDIUM_LARGE_GROUP_THRESHOLD, c));
        }
        if let Some(ex) = rm_exemplar(KEY_DEMOLISH_COSTS)
            && let Some(h) = ex.as_isc_property_holder()
        {
            K_COST_TO_DEMOLISH_DESTROYED_LOT_TILE.with(|c| prop_u32(&*h, PROP_COST_TO_DEMOLISH_DESTROYED_LOT_TILE, c));
        }
        // Release of the second exemplar, then the first: the drops at the end of each scope.
    }

    /// Writes the serialized state, version 1.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        !s.get_error()
    }

    /// Fails unless the version is 1. If reading the version fails, it is treated as 0.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut v: u16 = 0;
        s.get_uint16(&mut v);
        if v != 1 {
            return Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(v) });
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Boolean form of [`Self::read_checked`].
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// Handles messages. An exemplar change reloads properties via `read_properties`. For a lot demolition, if the lot is initialized, it calls the lot developer's end-demolition step and, when asked, places zone type 0 over the whole lot rectangle. The block is then freed.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::ExemplarChanged(_) => {
                self.read_properties();
                true
            }
            msg::LotDemolished(_) => {
                let unk = msg.get_void_object(1).expect("LotDemolished without its block (the original dereferences it)");
                let data = LotDemolishedData::concrete_of(&unk).expect("LotDemolished block of another type");
                if let Some(lot) = &data.lot
                    && lot.is_initialized()
                {
                    let ld = self.lot_developer.borrow().clone().expect("cSC4Demolition +0x38 null");
                    ld.end_demolish_lot(Some(lot));
                    if data.rezone {
                        let mut r = GridRect::default();
                        lot.get_bounding_rect(&mut r);
                        let mut region = new_cell_region(r, u32::MAX);
                        let zm = ctx().zone_manager();
                        zm.place_zone(&mut region, 0, true, true, false, true, true, None, None, None);
                    }
                }
                true
            }
            _ => true,
        })
    }

    /// Returns the lot's occupants with those the demolition filter rejects removed (erased and released).
    /// No return value: the last filter answer is discarded because nothing reads it.
    pub fn get_demolishable_lot_occupants(&self, lot: &dyn LotInterface, list: &mut Vec<Rc<dyn OccupantInterface>>) {
        lot.get_lot_occupants(list);
        let f = self.filter();
        list.retain(|o| f.is_occupant_included(Some(o)));
    }

    /// Uses the filter's world bounds as the corners of the cell range (x1, y1) to (x2 + 1, y2 + 1).
    /// The demolition filter is switched on while the occupant manager collects occupants from those cells (any type).
    pub fn get_demolishable_rect_occupants(&self, r: &GridRect<i32>, list: &mut Vec<Rc<dyn OccupantInterface>>) {
        let city = self.city.borrow().clone().expect("cSC4Demolition +0x30 null");
        let (mut x0, mut z0, mut x1, mut z1) = (0f32, 0f32, 0f32, 0f32);
        city.cell_corner_to_position(r.x1, r.y1, &mut x0, &mut z0);
        city.cell_corner_to_position(r.x2.wrapping_add(1), r.y2.wrapping_add(1), &mut x1, &mut z1);
        let lo = [r.x1, r.y1];
        let hi = [r.x2, r.y2];
        let f = self.filter();
        {
            let mut i = f.inner.borrow_mut();
            i.use_bounds = true;
            i.bounds = [x0, z0, x1, z1];
        }
        let om = self.occupant_manager.borrow().clone().expect("cSC4Demolition +0x40 null");
        let fr: Rc<dyn OccupantFilterInterface> = f.clone();
        om.get_occupants_by_standard_city_cells_filter(list, Some(&lo), Some(&hi), Some(&fr), u32::MAX);
        f.inner.borrow_mut().use_bounds = false;
    }

    /// Builds a standard message with the given type, storing the occupant in its void and unknown-object slots. It is sent immediately when `post` is false, and otherwise queued for posting.
    pub fn post_message_a(msg_type: u32, occ: Option<&Rc<dyn OccupantInterface>>, post: bool) {
        let ms2 = demolition_ms2();
        let m = StandardMessage::new();
        m.set_type(msg_type);
        m.set_data(1, occ.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64));
        m.set_unknown(occ.map(|o| av_iface::occupant_handle(o.clone())));
        let m: MessageRef = m;
        if post {
            ms2.message_post(&m, false);
        } else {
            ms2.message_send(&m);
        }
    }

    /// For every occupant with flag 1: a 0x2890d4de occupant gets the 0xaa7a014d message sent and is removed from the occupant manager. A network occupant (0xc772bf98) is added to a list, taking a reference, and its neighbour connection is deleted. A non-empty list goes to the network manager to be destroyed, then is released from the occupant manager.
    pub fn update_networks(&self, set: &BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>) {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        for o in set {
            let o = &o.0;
            if !o.is_flag_set(1) {
                continue;
            }
            match o.get_type() {
                K_TYPE_NETWORK => {
                    list.push(o.clone());
                    ctx().neighbors_sim().delete_occupant_connection(Some(o));
                }
                K_TYPE_2890D4DE => {
                    Self::post_message_a(MSG_OCCUPANT_DEMOLISHED_AA7A014D, Some(o), false);
                    let om = self.occupant_manager.borrow().clone().expect("cSC4Demolition +0x40 null");
                    om.remove_occupant(Some(o), true, 0);
                }
                _ => {}
            }
        }
        if !list.is_empty() {
            ::av_lib::sl_accessor::network_manager()
                .expect("SL::NetworkManager() null")
                .destroy_network_occupants(&list);
            ctx().occupant_manager().release_occupant_list(&mut list);
        }
    }

    /// Returns true for an empty list. Otherwise the union of the lots' rectangles becomes a region, filled with the cells of every lot in a demolishable state.
    /// `demolish_region` then runs (virtual) with `flags | 0x2000`, no source occupant, and 0, 0.
    #[allow(clippy::too_many_arguments)]
    pub fn demolish_lots_impl(
        &self,
        this: &dyn DemolitionInterface,
        first_pass: bool,
        lots: &[Rc<dyn LotInterface>],
        privilege: Demolition_PrivilegeType,
        flags: u32,
        keep_occupants: bool,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out_cost: Option<&mut i64>,
        out_occupants: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
    ) -> bool {
        if lots.is_empty() {
            return true;
        }
        let mut u = GridRect::default();
        lots[0].get_bounding_rect(&mut u);
        for l in lots {
            let mut r = GridRect::default();
            l.get_bounding_rect(&mut r);
            u = union_rect(&u, &r);
        }
        let mut region = new_cell_region(u, 0);
        for l in lots {
            if !l.is_in_demolishable_state() {
                continue;
            }
            let mut r = GridRect::default();
            l.get_bounding_rect(&mut r);
            // `if (x1 <= x2) do { if (y1 <= y2) do { .. } while (y++ < y2) } while (x++ < x2)`.
            let mut x = r.x1;
            if x > r.x2 {
                continue;
            }
            loop {
                let mut y = r.y1;
                while y <= r.y2 {
                    let dx = (x.cast_unsigned()).wrapping_sub(region.bounds.x1.cast_unsigned());
                    let dy = (y.cast_unsigned()).wrapping_sub(region.bounds.y1.cast_unsigned());
                    region.rows[dx as usize][(dy >> 5) as usize] |= 1u32.wrapping_shl(dy);
                    let more = y < r.y2;
                    y = y.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
                let more = x < r.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        this.demolish_region(
            first_pass,
            &region,
            privilege,
            flags | K_DEMOLISH_FLAG_LOTS,
            keep_occupants,
            occupant_filter,
            out_cost,
            out_occupants,
            None,
            0,
            0,
        )
    }
}

/// Flag bits for `demolish_region`. 0x2000 (set by `demolish_lots`) keeps the view filter out and only takes occupants that belong to the lot. 0x300 explodes a lot whose configuration is not water-compatible. 0x1000 is inverted into the second argument of the lot-explosion call. 0x800 skips the 1x1 lot rebuild. The low byte requests effects.
pub const K_DEMOLISH_FLAG_EXPLODE_MASK: u32 = 0x300;
pub const K_DEMOLISH_FLAG_EXPLODE_QUIET: u32 = 0x1000;
pub const K_DEMOLISH_FLAG_NO_REBUILD: u32 = 0x800;
/// Lot zone types whose cells are dezoned after the demolition (`movl $0x9800` + `btl`).
pub const K_DEZONE_ZONE_TYPE_MASK: u32 = 0x9800;
/// Lot state values that `demolish_region` tests.
pub const K_LOT_STATE_1: u32 = 1;
pub const K_LOT_STATE_DESTROYED: u32 = 6;

fn by_addr_insert(set: &mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>, o: &Rc<dyn OccupantInterface>) -> bool {
    set.insert(ByAddress(o.clone()))
}

impl Demolition {
    /// Arms the default occupant filter: the view filter is used unless `flags & 0x2000` is set or privilege is 0, otherwise the `filter` argument is used. Removability is checked with argument 1 when privilege is 0, else 2.
    /// For every set cell (x outer, y inner): a lot not yet seen is demolished whole when it may be (its building passes the filter, or it has no building, its state is 1 or 6, and the view filter accepts buildings), with all its buildings and props passing the filter. Its demolishable occupants (with 0x2000 only the lot's own) then join the occupant set. A refused lot with privilege 1 whose building cannot be removed makes the result false. The cell's own occupants join when the default filter rejects them (and 0x2000 is off), or accepts them and the cell has no lot.
    /// Each occupant in the set (ordered by address) goes through `demolish_occupant`. With effects (`demolish` and a low flags byte) there is a dry run first, then the effect and the real demolition. The lots (last seen first) add their destroyed tile cost and are exploded, or dezoned / rebuilt as 1x1 lots. The networks the occupants left go to `update_networks`.
    /// The per-occupant cost starts at 0; the callee always overwrites it.
    #[allow(clippy::too_many_arguments)]
    pub fn demolish_region_impl(
        &self,
        this: &dyn DemolitionInterface,
        demolish: bool,
        region: &CellRegion<i32>,
        privilege: Demolition_PrivilegeType,
        flags: u32,
        dezone_all: bool,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        cost_out: Option<&mut i64>,
        mut out_set: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
        source: Option<&Rc<dyn OccupantInterface>>,
        ex: i32,
        ey: i32,
    ) -> bool {
        // `setne` on %r14b: the low byte of the flags.
        let effects_flag = flags & 0xff != 0;
        let view_filter = view3d_current_view_filter();
        view3d_current_view_level();
        let priv0 = privilege.0.trunc::<u32>() == 0;
        let lots_mode = flags & K_DEMOLISH_FLAG_LOTS != 0;
        let no_view_filter = lots_mode || priv0;
        let f28 = self.filter();
        if !no_view_filter {
            f28.inner.borrow_mut().filter38 = view_filter.clone();
        }
        {
            let mut i = f28.inner.borrow_mut();
            i.filter30 = filter.cloned();
            i.check_can_remove = true;
            i.can_remove_arg = if priv0 { 1 } else { 2 };
        }
        let default_filter = ::av_lib::occupant_filter::DefaultOccupantFilter::default();
        let lm = ctx().lot_manager();
        let om = || self.occupant_manager.borrow().clone().expect("cSC4Demolition +0x40 null");
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new(); // push_front: walked in reverse
        let mut seen_lots: BTreeSet<ByAddress<Rc<dyn LotInterface>>> = BTreeSet::new();
        let mut occs: BTreeSet<ByAddress<Rc<dyn OccupantInterface>>> = BTreeSet::new();
        let mut count: u32 = 0;
        let mut result = true;

        let b = region.bounds;
        if b.x1 <= b.x2 {
            let mut x = b.x1;
            loop {
                let mut y = b.y1;
                while y <= b.y2 {
                    let dx = (x.cast_unsigned()).wrapping_sub(b.x1.cast_unsigned());
                    let dy = (y.cast_unsigned()).wrapping_sub(b.y1.cast_unsigned());
                    if region.width > dx
                        && region.height > dy
                        && (region.rows[dx as usize][(dy >> 5) as usize] >> (dy & 31)) & 1 != 0
                    {
                        let lot = lm.get_lot(x, y, false);
                        if let Some(lot) = &lot
                            && seen_lots.insert(ByAddress(lot.clone()))
                        {
                            self.demolish_region_lot(
                                lot,
                                privilege,
                                flags,
                                no_view_filter,
                                view_filter.as_ref(),
                                &mut lots,
                                &mut occs,
                                &mut count,
                                &mut result,
                            );
                        }
                        let cell = GridRect { x1: x, y1: y, x2: x, y2: y };
                        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                        self.get_demolishable_rect_occupants(&cell, &mut list);
                        for o in &list {
                            let d = default_filter.is_occupant_included(Some(o));
                            // `(lot & d) != (!0x2000 | d)`.
                            if (lot.is_some() && d) != (!lots_mode || d) && by_addr_insert(&mut occs, o) {
                                count = count.wrapping_add(1);
                            }
                        }
                        om().release_occupant_list(&mut list);
                        list.clear();
                    }
                    if y >= b.y2 {
                        break;
                    }
                    y += 1;
                }
                let more = x < b.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }

        let effects = demolish && effects_flag;
        let first_pass = effects ^ demolish;
        let mut total: i64 = 0;
        let mut net: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        for o in &occs {
            let o = &o.0;
            let mut cost: i64 = 0;
            if !this.demolish_occupant(first_pass, Some(o), privilege, flags, Some(&mut cost), true, Some(&mut net)) {
                continue;
            }
            if effects {
                if view_filter.as_ref().is_none_or(|f| f.is_occupant_included(Some(o))) {
                    let mut p = [0f32; 3];
                    o.get_position(&mut p);
                    let city = self.city.borrow().clone().expect("cSC4Demolition +0x30 null");
                    let (mut cx, mut cz) = (0i32, 0i32);
                    city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
                    let lot = lm.get_lot(cx, cz, false);
                    let is_source = source.is_some_and(|s| std::ptr::addr_eq(Rc::as_ptr(s), Rc::as_ptr(o)));
                    this.do_demolish_occupant_effect(Some(o), flags, lot.as_ref(), is_source, ex, ey);
                }
                this.demolish_occupant(true, Some(o), privilege, flags, Some(&mut cost), true, Some(&mut net));
            }
            total = total.wrapping_add(cost);
            if let Some(set) = out_set.as_deref_mut() {
                by_addr_insert(set, o);
            }
        }
        if (count.cast_signed()) > 0 && effects {
            this.do_demolish_group_effect(flags, 0, count.cast_signed(), &region.bounds);
        }
        let network_manager = || ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() null");
        if demolish {
            network_manager().queue_removals(true);
        }
        for lot in lots.iter().rev() {
            if lot.get_state().0 == K_LOT_STATE_DESTROYED {
                let (mut w, mut h) = (0u8, 0u8);
                lot.get_size(&mut w, &mut h);
                let k = K_COST_TO_DEMOLISH_DESTROYED_LOT_TILE.with(Cell::get);
                total = total.wrapping_add(i64::from(u32::from(h).wrapping_mul(u32::from(w).wrapping_mul(k))));
            }
            if demolish {
                self.demolish_region_finish_lot(lot, flags, dezone_all, &*lm);
            }
        }
        while let Some(o) = net.pop() {
            by_addr_insert(&mut occs, &o);
            if let Some(set) = out_set.as_deref_mut() {
                by_addr_insert(set, &o);
            }
        }
        if demolish {
            self.update_networks(&occs);
            network_manager().queue_removals(false);
        }
        if let Some(c) = cost_out {
            *c = total;
        }
        {
            let mut i = f28.inner.borrow_mut();
            let f30 = i.filter30.take();
            let f38 = i.filter38.take();
            i.check_can_remove = false;
            drop(i);
            drop(f30);
            drop(f38);
        }
        drop(view_filter);
        result
    }

    /// First visit of a lot in `demolish_region`'s cell loop.
    #[allow(clippy::too_many_arguments)]
    fn demolish_region_lot(
        &self,
        lot: &Rc<dyn LotInterface>,
        privilege: Demolition_PrivilegeType,
        flags: u32,
        no_view_filter: bool,
        view_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        lots: &mut Vec<Rc<dyn LotInterface>>,
        occs: &mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>,
        count: &mut u32,
        result: &mut bool,
    ) {
        let f28 = self.filter();
        let building = lot.get_building();
        let go = match &building {
            None => {
                let st = lot.get_state().0;
                if st != K_LOT_STATE_1 && st != K_LOT_STATE_DESTROYED {
                    return;
                }
                view_filter.is_none_or(|f| f.is_occupant_type_included(K_TYPE_BUILDING))
            }
            Some(b) => lot.is_in_demolishable_state() && f28.is_occupant_included(Some(&b.as_occupant())),
        };
        if !go {
            // L1000ec1c9.
            if privilege.0.trunc::<u32>() == 1
                && let Some(b) = &building
                && !b.as_occupant().can_remove(2)
            {
                *result = false;
            }
            return;
        }
        // L1000ebf25.
        let mut lot_occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        lot.get_lot_occupants(&mut lot_occs);
        let old = f28.inner.borrow_mut().filter38.take();
        drop(old);
        let mut all = true;
        for o in &lot_occs {
            let t = o.get_type();
            if (t == K_TYPE_BUILDING || t == K_TYPE_PROP) && !f28.is_occupant_included(Some(o)) {
                all = false;
                break;
            }
        }
        if !no_view_filter {
            f28.inner.borrow_mut().filter38 = view_filter.cloned();
        }
        let om = self.occupant_manager.borrow().clone().expect("cSC4Demolition +0x40 null");
        if all {
            lots.push(lot.clone());
            let mut dl: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            self.get_demolishable_lot_occupants(&**lot, &mut dl);
            for o in &dl {
                let own = flags & K_DEMOLISH_FLAG_LOTS == 0
                    || lot_occs.iter().any(|l| std::ptr::addr_eq(Rc::as_ptr(l), Rc::as_ptr(o)));
                if own && by_addr_insert(occs, o) {
                    *count = count.wrapping_add(1);
                }
            }
            om.release_occupant_list(&mut dl);
            dl.clear();
        } else {
            *result = false;
        }
        om.release_occupant_list(&mut lot_occs);
        lot_occs.clear();
    }

    /// The end of a demolished lot in `demolish_region`.
    fn demolish_region_finish_lot(
        &self,
        lot: &Rc<dyn LotInterface>,
        flags: u32,
        dezone_all: bool,
        lm: &dyn LotManager,
    ) {
        let ld = self.lot_developer.borrow().clone().expect("cSC4Demolition +0x38 null");
        // `get_lot_configuration` and its `is_compatible_with_water` run before the flags test.
        let water = lot.get_lot_configuration().map(|c| c.is_compatible_with_water());
        let explode = flags & K_DEMOLISH_FLAG_EXPLODE_MASK != 0 && water != Some(true);
        if explode {
            ld.explode_lot(Some(lot), flags & K_DEMOLISH_FLAG_EXPLODE_QUIET == 0);
            return;
        }
        let zt = lot.get_zone_type();
        ld.start_demolish_lot(Some(lot));
        ld.end_demolish_lot(Some(lot));
        let zm = ctx().zone_manager();
        // `btl %r13d, $0x9800`: the bit index is taken mod 32.
        if dezone_all || (K_DEZONE_ZONE_TYPE_MASK >> (zt.cast_unsigned() & 31)) & 1 != 0 {
            let mut r = GridRect::default();
            lot.get_bounding_rect(&mut r);
            let mut region = new_cell_region(r, u32::MAX);
            zm.place_zone(&mut region, 0, true, true, false, true, true, None, None, None);
            return;
        }
        if flags & K_DEMOLISH_FLAG_NO_REBUILD != 0 || (zt.cast_unsigned()).wrapping_sub(7) > 2 {
            return;
        }
        let mut r = GridRect::default();
        lot.get_bounding_rect(&mut r);
        let facing = lot.get_facing();
        lm.delete_lot(Some(lot));
        if r.x1 > r.x2 {
            return;
        }
        let mut x = r.x1;
        loop {
            let mut y = r.y1;
            if y <= r.y2 {
                loop {
                    if zm.get_zone_type(x, y) == zt {
                        let mut out = None;
                        lm.create_lot_if_possible(x, y, 1, 1, facing, &mut out, false, false, None);
                        drop(out);
                    }
                    let more = y < r.y2;
                    y = y.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = x < r.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R-O0-15b: DemolishOccupant, ModifyTerrainHeight and the two demolition effects.
// ---------------------------------------------------------------------------------------------

/// Interface ID of the power pole occupant interface, which `demolish_occupant` queries for.
pub const IID_POWER_POLE_OCCUPANT_A8C86142: u32 = 0xa8c8_6142;
/// Message `demolish_occupant` sends before removing a power pole.
pub const MSG_POWER_POLE_DEMOLISHED_AA7A014D: u32 = <msg::NetworkOccupantDestroyed as MessageId>::ID;
/// Flag bit for `demolish_occupant`: skips an occupant that has flag 64.
pub const K_DEMOLISH_FLAG_SKIP_FLAG64: u32 = 0x100;
/// The effect both effect functions create (`movl $0x6a3589a0, %esi`).
pub const K_DEMOLISH_EFFECT_ID: u32 = 0x6a35_89a0;
/// Property (bool/uint) read by `do_demolish_occupant_effect`.
pub const PROP_PROP_DEMOLISH_EFFECT_8A5E5DB8: u32 = 0x8a5e_5db8;
pub const PROP_DEMOLISH_SOUND_0A93036F: u32 = 0x0a93_036f;
/// Occupant group that makes a prop's effect 0x20 instead of 0x30.
pub const K_GROUP_5004: u32 = 0x5004;
/// 50% gray, as 0.5 in each RGB channel.
pub const K_COLOR_GRAY50: [f32; 3] = [0.5, 0.5, 0.5];
/// Altitude tolerance for `modify_terrain_height` (the vertex box inset uses 1.5 and -1.5).
pub const K_ALTITUDE_TOLERANCE: f32 = 0.05;
pub const K_VERTEX_INSET: f32 = 1.5;

/// Services without a trait yet that `do_demolish_occupant_effect` reads from: render properties (minimum effect size),
/// view utilities (a field and `viewport_position_to_ray`), and a method on the sound system service.
pub trait DemolitionEffectEnv {
    /// Minimum effect size, as a float, from the render properties.
    fn min_effect_size(&self) -> f32;
    /// The view scale, as a float, from the view utilities.
    fn view_scale(&self) -> f32;
    /// Converts viewport pixel coordinates into a ray (origin and direction).
    fn viewport_position_to_ray(&self, x: i32, y: i32, origin: &mut [f32; 3], dir: &mut [f32; 3]);
    /// Whether the sound system service is present. The original takes a reference to it, calls
    /// into it, and releases it.
    fn has_sound_system(&self) -> bool;
    /// Posts `id` to the sound system service, with `a0` and zeros for the remaining arguments.
    fn sound_system_slot_50(&self, sound_arg: u32, id: u32);
}

thread_local! {
    /// The [`DemolitionEffectEnv`] DoDemolishOccupantEffect uses.
    pub static DEMOLITION_EFFECT_ENV: RefCell<Option<Rc<dyn DemolitionEffectEnv>>> = const { RefCell::new(None) };
}

fn effect_env() -> Rc<dyn DemolitionEffectEnv> {
    DEMOLITION_EFFECT_ENV.with(|e| e.borrow().clone()).unwrap_or_else(|| Rc::new(SlDemolitionEffectEnv))
}

/// The real env: the SL globals of `av_iface::sl` (none tested for null but spSS, as the
/// original).
struct SlDemolitionEffectEnv;

fn sl_view_utilities() -> Rc<dyn av_iface::ViewUtilitiesInterface> {
    ctx().view_utilities()
}

impl DemolitionEffectEnv for SlDemolitionEffectEnv {
    /// Minimum effect size: the value of record 8 in a `FloatValue` table with 0x48-byte records, read at offset 0x38.
    fn min_effect_size(&self) -> f32 {
        ctx().render_properties().float_value(8)
    }
    fn view_scale(&self) -> f32 {
        ::av_render::view_utilities::with_view_utilities(&sl_view_utilities(), |v| v.view_scale)
    }
    /// Converts viewport coordinates to a ray; the bool argument is not read.
    fn viewport_position_to_ray(&self, x: i32, y: i32, origin: &mut [f32; 3], dir: &mut [f32; 3]) {
        ::av_render::view_utilities::with_view_utilities(&sl_view_utilities(), |v| {
            v.viewport_position_to_ray(x, y, origin, dir);
        });
    }
    fn has_sound_system(&self) -> bool {
        ctx().try_ss().is_some()
    }
    /// Posts an event with an id and four data values to the sound system service, if present.
    fn sound_system_slot_50(&self, event_arg: u32, id: u32) {
        if let Some(ss) = ctx().try_ss() {
            av_iface::sl::ss_post_event_data(&*ss, event_arg, id, 0, 0, 0);
        }
    }
}

/// The immovability occupant filter object that `modify_terrain_height` allocates (24 bytes).
#[derive(Default)]
pub struct ImmovabilityFilterCom {
    pub base: OccupantFilter,
    pub inner: OccupantImmovabilityFilter,
    /// The object's own `Rc` once it is one (set by `into_rc`).
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
}
::av_lib::occupant_filter_com!(ImmovabilityFilterCom, base, into_rc me);

impl OccupantFilterInterface for ImmovabilityFilterCom {
    /// Reports whether an occupant is included by the immovability filter.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.inner
            .is_occupant_included(&**occupant.expect("cSC4OccupantImmovabilityFilter: null occupant (dereferenced)"))
    }
    /// Reports whether an occupant type is included by the filter.
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.base.is_occupant_type_included(occupant_type)
    }
    /// Property holders are always included (always returns true).
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

fn same_lot(a: Option<&Rc<dyn LotInterface>>, b: &Rc<dyn LotInterface>) -> bool {
    a.is_some_and(|a| std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)))
}

/// The lot check both branches of `modify_terrain_height` use inline: true unless a lot other than `except` has locked vertices.
/// A zero count from `get_lots_in_cell_rect` (the number of lots it added) means 'no lot'; the list is cleared afterwards.
fn lots_unlocked(lots: &[Rc<dyn LotInterface>], except: Option<&Rc<dyn LotInterface>>) -> bool {
    let mut ok = true;
    for l in lots {
        if ok && !same_lot(except, l) && l.get_vertices_are_locked() {
            ok = false;
        }
    }
    ok
}

impl Demolition {
    fn occupant_manager(&self) -> Rc<dyn OccupantManagerInterface> {
        self.occupant_manager.borrow().clone().expect("cSC4Demolition +0x40 null (the original does not test)")
    }

    fn terrain(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("cSC4Demolition +0x48 null (the original does not test)")
    }

    /// With flag 0x100, an occupant with flag 64 returns false and leaves the cost unchanged. Otherwise, by occupant type (cost, result):
    /// power pole (its cost; when demolishing, sends the power-pole-demolished message, calls `remove_occupant(o, false)`, and on success breaks all connections at its destination, shuts it down, and either adds the poles left with no connection to `list` or releases them);
    /// the 0x096e763c type (`remove_occupant(o, true)`);
    /// flora (the flora simulator's cost, `remove_occupant`, true);
    /// prop (removes the prop and shuts it down; false without a prop manager);
    /// building (the development simulator's cost with 1, true);
    /// network (its cost; a flag-1 occupant goes to `update_networks` unless `skip_networks`);
    /// foundation (as the 0x096e763c type when it has flag 1, else true).
    #[allow(clippy::too_many_arguments)]
    pub fn demolish_occupant_impl(
        &self,
        demolish: bool,
        occ: Option<&Rc<dyn OccupantInterface>>,
        _privilege: Demolition_PrivilegeType,
        flags: u32,
        cost_out: Option<&mut i64>,
        skip_networks: bool,
        mut list: Option<&mut Vec<Rc<dyn OccupantInterface>>>,
    ) -> bool {
        let o = occ.expect("DemolishOccupant: null occupant (the original dereferences it)");
        let flag64 = o.is_flag_set(64);
        if flags & K_DEMOLISH_FLAG_SKIP_FLAG64 != 0 && flag64 {
            return false;
        }
        let city = || self.city.borrow().clone().expect("cSC4Demolition +0x30 null");
        // 0x096e763c and the foundation with flag 1 (L1000ed703).
        let remove = |o: &Rc<dyn OccupantInterface>| -> (i64, bool) {
            if !demolish {
                return (0, true);
            }
            (0, self.occupant_manager().remove_occupant(Some(o), true, 0))
        };
        let (cost, r): (i64, bool) = match o.get_type() {
            K_TYPE_2890D4DE => match o.as_power_pole_occupant() {
                None => (0, false),
                Some(pole) => {
                    let cost = pole.get_cost_of_demolition().cast_signed();
                    let mut r = true;
                    if demolish {
                        let n = pole.get_number_of_connections();
                        // std::vector<AutoRefCount<PowerPoleOccupantInterface>>: null entries too.
                        let mut conns: Vec<Option<Rc<dyn PowerPoleOccupantInterface>>> = Vec::new();
                        for i in 0..n.max(0) {
                            conns.push(pole.get_connection_occupant(i));
                        }
                        Self::post_message_a(MSG_POWER_POLE_DEMOLISHED_AA7A014D, Some(o), false);
                        r = self.occupant_manager().remove_occupant(Some(o), false, 0);
                        if r {
                            pole.break_all_connections_at_destination(true);
                            o.shutdown();
                            for c in &conns {
                                let c = c.as_ref().expect("DemolishOccupant: null connection pole (dereferenced)");
                                if c.get_number_of_connections() != 0 {
                                    continue;
                                }
                                if let Some(co) = c.as_occupant() {
                                    // Without a list the QI reference is released (the drop).
                                    if let Some(l) = list.as_deref_mut() {
                                        l.push(co);
                                    }
                                }
                            }
                        }
                    }
                    (cost, r)
                }
            },
            K_TYPE_096E763C => remove(o),
            K_TYPE_FLORA => match city().get_flora_simulator() {
                None => (0, false),
                Some(fs) => {
                    // The flora simulator's cost comes back as an unsigned 32-bit value, zero-extended to 64 bits, so it is cast via unsigned to i64.
                    let cost = i64::from(fs.get_cost_of_occupant_demolition(Some(o), 0).cast_unsigned());
                    if demolish {
                        self.occupant_manager().remove_occupant(Some(o), true, 0);
                    }
                    (cost, true)
                }
            },
            // The two failure arms are separated by the guarded arms; merging them would change arm order.
            #[allow(clippy::match_same_arms)]
            K_TYPE_PROP => match ctx().try_prop_manager() {
                None => (0, false),
                Some(_) if !demolish => (0, true),
                Some(pm) if pm.remove_prop_a(Some(o)) => {
                    o.shutdown();
                    (0, true)
                }
                Some(_) => (0, false),
            },
            K_TYPE_BUILDING => match city().get_building_development_simulator() {
                None => (0, false),
                Some(bds) => {
                    // `addq $-0x8, %r12`: the static cast to BuildingOccupantInterface.
                    let b = o.as_building_occupant();
                    (bds.get_cost_of_occupant_demolition(b.as_ref(), 1), true)
                }
            },
            K_TYPE_NETWORK => match o.as_network_occupant() {
                None => (0, false),
                Some(net) => {
                    let cost = net.get_cost_of_demolition();
                    if demolish && !skip_networks && o.get_flags() & 1 != 0 {
                        let mut set = BTreeSet::new();
                        set.insert(ByAddress(o.clone()));
                        self.update_networks(&set);
                    }
                    (cost, true)
                }
            },
            K_TYPE_FOUNDATION => {
                if demolish && o.is_flag_set(1) {
                    remove(o)
                } else {
                    (0, true)
                }
            }
            _ => (0, false),
        };
        if let Some(c) = cost_out {
            *c = cost;
        }
        r
    }

    /// Collects the occupants of the cells around the vertex rectangle through an immovability filter (type mask all when `per_vertex`, otherwise 1).
    /// For the whole rectangle (`per_vertex` false): counts nothing when an occupant was found. Otherwise counts the vertices more than 0.05 off `height`; with a count, and no lot other than `lot` having locked vertices, and `apply`, sets altitude over the clamped rectangle and redisplays the terrain.
    /// Per vertex: every non-water vertex 0.05 or more off counts (and is set when `apply`), provided no locked lot is in its four cells and no collected occupant's box is over it. A count redisplays the cell rectangle grown by one.
    /// Returns the count; the cost pointer is not used.
    #[allow(clippy::too_many_arguments)]
    pub fn modify_terrain_height_impl(
        &self,
        apply: bool,
        per_vertex: bool,
        x1: i32,
        z1: i32,
        x2: i32,
        z2: i32,
        height: f32,
        lot: Option<&Rc<dyn LotInterface>>,
        redisplay_flags: u32,
        _cost: Option<&mut i64>,
    ) -> i32 {
        let ccx = self.st.get().cell_count_x;
        let ccz = self.st.get().cell_count_z;
        let mut lo = [x1.wrapping_sub(1), z1.wrapping_sub(1)];
        if x1 <= 0 {
            lo[0] = 0;
        }
        if z1 <= 0 {
            lo[1] = 0;
        }
        let mut hi = [x2, z2];
        if ccx <= x2 {
            hi[0] = ccx.wrapping_sub(1);
        }
        if ccz <= z2 {
            hi[1] = ccz.wrapping_sub(1);
        }
        let lot_mgr = ctx().try_lot_manager();
        let lots_in = |a: i32, b: i32, c: i32, d: i32| -> bool {
            let lm = lot_mgr.clone().expect("SL::spLotManager null (the original does not test)");
            let mut lots = Vec::new();
            lm.get_lots_in_cell_rect(&mut lots, a, b, c, d, false);
            lots.is_empty() || lots_unlocked(&lots, lot)
        };
        let om = self.occupant_manager();
        let mut occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        {
            let f = ImmovabilityFilterCom::default().into_rc();
            let fr: Rc<dyn OccupantFilterInterface> = f.clone();
            om.get_occupants_by_standard_city_cells_filter(
                &mut occs,
                Some(&lo),
                Some(&hi),
                Some(&fr),
                if per_vertex { u32::MAX } else { 1 },
            );
        }
        let terrain = self.terrain();
        let mut count: i32 = 0;
        if !per_vertex {
            if x1 <= x2 && occs.is_empty() {
                let mut x = x1;
                loop {
                    let mut z = z1;
                    if z <= z2 {
                        loop {
                            let d = (terrain.get_altitude_at_vertex(x, z) - height).abs();
                            count += i32::from(d > K_ALTITUDE_TOLERANCE);
                            let more = z < z2;
                            z = z.wrapping_add(1);
                            if !more {
                                break;
                            }
                        }
                    }
                    let more = x < x2;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
                if count != 0 && lots_in(lo[0], lo[1], hi[0], hi[1]) && apply {
                    let mut r = GridRect { x1, y1: z1, x2, y2: z2 };
                    if x1 < 0 {
                        r.x1 = 0;
                    }
                    if z1 < 0 {
                        r.y1 = 0;
                    }
                    if ccx < x2 {
                        r.x2 = ccx;
                    }
                    if ccz < z2 {
                        r.y2 = ccz;
                    }
                    terrain.set_altitude_rect(&mut r, height, false, redisplay_flags);
                    terrain.redisplay_terrain_rect(true, true, &r, redisplay_flags);
                }
            }
        } else if x1 <= x2 {
            let mut x = x1;
            loop {
                if z1 <= z2 {
                    let xs = x.wrapping_shl(4);
                    let xlo = xs.wrapping_sub(16).to_f32_lossy() + K_VERTEX_INSET;
                    let xhi = xs.wrapping_add(16).to_f32_lossy() + -K_VERTEX_INSET;
                    let mut z = z1;
                    loop {
                        'vertex: {
                            if terrain.is_water_vertex(x.cast_unsigned(), z.cast_unsigned()) {
                                break 'vertex;
                            }
                            let d = (terrain.get_altitude_at_vertex(x, z) - height).abs();
                            if K_ALTITUDE_TOLERANCE > d {
                                break 'vertex;
                            }
                            if !lots_in(x.wrapping_sub(1), z.wrapping_sub(1), x, z) {
                                break 'vertex;
                            }
                            if !occs.is_empty() {
                                let zs = z.wrapping_shl(4);
                                let zlo = zs.wrapping_sub(16).to_f32_lossy() + K_VERTEX_INSET;
                                let zhi = zs.wrapping_add(16).to_f32_lossy() + -K_VERTEX_INSET;
                                for o in &occs {
                                    let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
                                    o.get_bounding_box(&mut mn, &mut mx);
                                    // ucomiss + ja: any comparison true skips to the next occupant.
                                    if zlo > mx[2] || mn[2] > zhi || mn[0] > xhi || xlo > mx[0] {
                                        continue;
                                    }
                                    break 'vertex;
                                }
                            }
                            count += 1;
                            if apply {
                                terrain.set_altitude_at_vertex(x, z, height);
                            }
                        }
                        let more = z < z2;
                        z = z.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
                let more = x < x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
            if count != 0 {
                let r = GridRect { x1: lo[0], y1: lo[1], x2: hi[0].wrapping_add(1), y2: hi[1].wrapping_add(1) };
                terrain.redisplay_terrain_rect(true, true, &r, redisplay_flags);
            }
        }
        om.release_occupant_list(&mut occs);
        occs.clear();
        count
    }

    /// Does nothing when the occupant's largest extent times the view scale is below the minimum render size.
    /// The effect type is `kind << 8` (16 bits) plus type bits (flora 0x20, network 0x40/0x50, building and pole 0x10, prop 0x20/0x30 when its demolish-effect property is true, else none) and size bits (2 above the medium-large model threshold, 1 above the small-medium threshold). The occupant's demolition sound plays.
    /// Missing effects step the type down while its low nibble was set.
    pub fn do_demolish_occupant_effect_impl(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        kind: u32,
        lot: Option<&Rc<dyn LotInterface>>,
        ray: bool,
        vx: i32,
        vy: i32,
    ) {
        let o = occ.expect("DoDemolishOccupantEffect: null occupant (dereferenced)");
        let mut mn = [1.0f32, 1.0, 1.0];
        let mut mx = [0.0f32; 3];
        o.get_bounding_box(&mut mn, &mut mx);
        let dx = mx[0] - mn[0];
        let dy = mx[1] - mn[1];
        let dz = mx[2] - mn[2];
        // maxss: `a > b ? a : b`, in the original's order.
        let m = if dy > dx { dy } else { dx };
        let size = if dz > m { dz } else { m };
        let env = effect_env();
        if env.min_effect_size() > env.view_scale() * size {
            return;
        }
        let mut t: u32 = (kind << 8) & 0xffff;
        match o.get_type() {
            K_TYPE_FLORA => t |= 0x20,
            K_TYPE_NETWORK => {
                let bits = match o.as_network_occupant() {
                    None => 0x40,
                    Some(n) => {
                        if n.is_of_type(NetworkManager_eNetworkType(2)) {
                            0x40
                        } else if n.is_of_type(NetworkManager_eNetworkType(1)) {
                            0x50
                        } else {
                            0x40
                        }
                    }
                };
                t |= bits;
            }
            K_TYPE_BUILDING | K_TYPE_2890D4DE => t |= 0x10,
            K_TYPE_PROP => {
                let h = o.as_property_holder().expect("AsPropertyHolder null (cSCPropertyHelp dereferences it)");
                let mut v = false;
                if !get_property_bool(Some(&h), PROP_PROP_DEMOLISH_EFFECT_8A5E5DB8, &mut v) || !v {
                    return;
                }
                t |= if o.is_occupant_group(K_GROUP_5004) { 0x20 } else { 0x30 };
            }
            _ => {}
        }
        {
            // The property helper dereferences the holder unchecked, so a missing holder is a panic here.
            let h = o.as_property_holder().expect("AsPropertyHolder null (cSCPropertyHelp dereferences it)");
            let id = Cell::new(0u32);
            if prop_u32(&*h, PROP_DEMOLISH_SOUND_0A93036F, &id) && env.has_sound_system() {
                env.sound_system_slot_50(1, id.get());
            }
        }
        // cvtsi2ss of the zero-extended unsigned threshold.
        if size > K_MEDIUM_LARGE_MODEL_THRESHOLD.with(Cell::get).to_f32_lossy() {
            t |= 2;
        } else if size > K_SMALL_MEDIUM_MODEL_THRESHOLD.with(Cell::get).to_f32_lossy() {
            t |= 1;
        }
        let eff = loop {
            let em = ctx().effects_manager();
            let mut out = None;
            em.create_visual_effect_by_ids(K_DEMOLISH_EFFECT_ID, t, &mut out);
            if let Some(e) = out {
                break e;
            }
            let old = t;
            t = t.wrapping_sub(1);
            if old.trailing_zeros() >= 4 {
                return;
            }
        };
        if eff.set_model_from_occupant(Some(o)) & 0xff != 0 {
            if ray {
                let (mut org, mut dir) = ([0f32; 3], [0f32; 3]);
                env.viewport_position_to_ray(vx, vy, &mut org, &mut dir);
                let v = [Vector3 { x: org[0], y: org[1], z: org[2] }, Vector3 { x: dir[0], y: dir[1], z: dir[2] }];
                eff.set_vector_params(VisualEffectParamType(9), &v);
            }
            if let Some(l) = lot
                && l.get_condition().0 != 0
                && l.get_condition().0 != 1
            {
                eff.set_float_params(VisualEffectParamType(4), &K_COLOR_GRAY50);
            }
            eff.start(VisualEffectTransitionType(0));
        }
    }

    /// The effect is `(kind << 8) & 0xffff | size bits`, where size comes from unsigned comparisons of `count` against the group thresholds, placed at the rectangle's middle cell.
    /// The terrain altitude is queried at the cell indices (as floats), not at the position.
    pub fn do_demolish_group_effect_impl(&self, kind: u32, count: i32, _a2: i32, r: &GridRect<i32>) {
        let cx = r.x2.wrapping_add(r.x1) / 2;
        let cz = r.y2.wrapping_add(r.y1) / 2;
        let (mut px, mut pz) = (0f32, 0f32);
        let om = ctx().occupant_manager();
        om.standard_city_cell_to_position(cx, cz, &mut px, &mut pz);
        let alt = ctx().terrain().get_altitude(cx.to_f32_lossy(), cz.to_f32_lossy());
        let c = count.cast_unsigned();
        let size = if K_MEDIUM_LARGE_GROUP_THRESHOLD.with(Cell::get) >= c {
            u32::from(K_SMALL_MEDIUM_GROUP_THRESHOLD.with(Cell::get) < c)
        } else {
            2
        };
        // The shifted kind is masked to 16 bits.
        let t = (kind << 8) & 0xffff | size;
        let em = ctx().effects_manager();
        let mut out = None;
        if em.create_visual_effect_by_ids(K_DEMOLISH_EFFECT_ID, t, &mut out) {
            let e = out.as_ref().expect("CreateVisualEffect true without an effect (dereferenced)");
            let id = |a: f32, b: f32, c: f32| Vector3 { x: a, y: b, z: c };
            let tr = Transform {
                generation: 1,
                flags: 1,
                rot: Matrix3 { rows: [id(1.0, 0.0, 0.0), id(0.0, 1.0, 0.0), id(0.0, 0.0, 1.0)] },
                trans_scale: [px, alt, pz, 1.0],
            };
            e.set_effect_transform(&tr);
            e.start(VisualEffectTransitionType(0));
        }
        // The Release of the effect: the drop of `out`.
    }
}

impl Object for Demolition {
    // Answers the interface IDs 0xe4fda3d4, 0x452294aa, 0x26dde2ea and 1 (this) by returning `self`. The typed query does not add a reference, because the `Rc` is the reference.
    // Adding a reference increments the reference count field. Releasing decrements it while it is 2 or more; below 2 it shuts down, destroys the object (the drop of the last `Rc`) and returns 0.
    framework::interfaces! { Demolition [ref_count => |o| { DemolitionInterface::shutdown(o); o.destroy(); }] {
        dyn Serializable,
        dyn MessageTarget2Interface,
        dyn DemolitionInterface,
        dyn Object,
    } }
}

impl Serializable for Demolition {
    /// Writes this object to the output stream.
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    /// Reads this object from the input stream.
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    framework::gzclsid! {
        /// Returns this object's class ID.
        return CLSID_DEMOLITION
    }
}

impl MessageTarget2Interface for Demolition {
    /// Handles an incoming message.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl DemolitionInterface for Demolition {
    /// Initialises once: registers the three notifications, acquires the city (and its cell counts), the occupant manager, the lot developer and the terrain, creates a demolition occupant filter with zeroed fields, then reads properties.
    fn init(&self) -> bool {
        if self.st.get().initialized {
            return true;
        }
        self.st.set(DemolitionState { initialized: true, ..self.st.get() });
        let ms2 = demolition_ms2();
        let t = self.target();
        Self::SUBSCRIPTIONS.add(&*ms2, &t);
        if self.city.borrow().is_none() {
            let c = ctx().city();
            *self.city.borrow_mut() = Some(c.clone());
            let st = self.st.get();
            self.st.set(DemolitionState { cell_count_x: c.cell_count_x(), ..st });
            let st = self.st.get();
            self.st.set(DemolitionState { cell_count_z: c.cell_count_z(), ..st });
        }
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = Some(ctx().occupant_manager());
        }
        if self.lot_developer.borrow().is_none() {
            let bds = ctx().building_development_sim();
            *self.lot_developer.borrow_mut() =
                Some(bds.get_lot_developer().expect("GetLotDeveloper null (AddRef'd unchecked)"));
        }
        if self.terrain.borrow().is_none() {
            *self.terrain.borrow_mut() = Some(ctx().terrain());
        }
        if self.filter.borrow().is_none() {
            let f = DemolitionFilterCom::default().into_rc();
            *self.filter.borrow_mut() = Some(f);
        }
        self.read_properties();
        true
    }
    /// Releases the five held references in a fixed order, then removes the three notifications.
    fn shutdown(&self) -> bool {
        if !self.st.get().initialized {
            return true;
        }
        drop(self.filter.borrow_mut().take());
        drop(self.terrain.borrow_mut().take());
        drop(self.lot_developer.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        drop(self.city.borrow_mut().take());
        let ms2 = demolition_ms2();
        let t = self.target();
        Self::SUBSCRIPTIONS.remove(&*ms2, &t);
        self.st.set(DemolitionState { initialized: false, ..self.st.get() });
        true
    }
    /// Does nothing.
    fn set_default_occupant_filter(&self, _a0: Option<&Rc<dyn OccupantFilterInterface>>) {}
    /// Demolishes the cells of a region.
    fn demolish_region(
        &self,
        first_pass: bool,
        cell_region: &CellRegion<i32>,
        privilege: Demolition_PrivilegeType,
        flags: u32,
        keep_occupants: bool,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out_cost: Option<&mut i64>,
        out_occupants: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
        source_occupant: Option<&Rc<dyn OccupantInterface>>,
        offset_x: i32,
        offset_y: i32,
    ) -> bool {
        self.demolish_region_impl(
            self,
            first_pass,
            cell_region,
            privilege,
            flags,
            keep_occupants,
            occupant_filter,
            out_cost,
            out_occupants,
            source_occupant,
            offset_x,
            offset_y,
        )
    }
    /// Demolishes the given lots.
    fn demolish_lots(
        &self,
        first_pass: bool,
        targets: &[Rc<dyn LotInterface>],
        privilege: Demolition_PrivilegeType,
        flags: u32,
        keep_occupants: bool,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out_cost: Option<&mut i64>,
        out_occupants: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
    ) -> bool {
        self.demolish_lots_impl(
            self,
            first_pass,
            targets,
            privilege,
            flags,
            keep_occupants,
            occupant_filter,
            out_cost,
            out_occupants,
        )
    }
    /// Demolishes a single occupant.
    fn demolish_occupant(
        &self,
        first_pass: bool,
        target_occupant: Option<&Rc<dyn OccupantInterface>>,
        privilege: Demolition_PrivilegeType,
        flags: u32,
        out_cost: Option<&mut i64>,
        keep_source: bool,
        out_occupants: Option<&mut Vec<Rc<dyn OccupantInterface>>>,
    ) -> bool {
        self.demolish_occupant_impl(first_pass, target_occupant, privilege, flags, out_cost, keep_source, out_occupants)
    }
    /// Adjusts terrain height over a vertex rectangle.
    fn modify_terrain_height(
        &self,
        clear_occupants: bool,
        keep_source: bool,
        x1: i32,
        z1: i32,
        x2: i32,
        z2: i32,
        altitude: f32,
        lot: Option<&Rc<dyn LotInterface>>,
        flags: u32,
        out_cost: Option<&mut i64>,
    ) -> i32 {
        self.modify_terrain_height_impl(clear_occupants, keep_source, x1, z1, x2, z2, altitude, lot, flags, out_cost)
    }
    fn do_demolish_occupant_effect(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        flags: u32,
        lot: Option<&Rc<dyn LotInterface>>,
        is_source: bool,
        ex: i32,
        ey: i32,
    ) {
        self.do_demolish_occupant_effect_impl(occupant, flags, lot, is_source, ex, ey);
    }
    fn do_demolish_group_effect(&self, flags: u32, x: i32, y: i32, rect: &GridRect<i32>) {
        self.do_demolish_group_effect_impl(flags, x, y, rect);
    }
}

#[cfg(test)]
mod tests_filter;
#[cfg(test)]
mod tests_manager;
#[cfg(test)]
mod tests_support;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn demolition_state_is_send_sync_and_defaults_empty() {
        fn ok<T: Send + Sync>() {}
        ok::<DemolitionState>();
        assert_eq!(
            DemolitionState::default(),
            DemolitionState { initialized: false, cell_count_x: 0, cell_count_z: 0 }
        );
    }

    #[test]
    fn partial_update_keeps_other_fields() {
        let d = Demolition::default();
        d.st.set(DemolitionState { cell_count_x: 5, ..d.st.get() });
        d.st.set(DemolitionState { initialized: true, ..d.st.get() });
        assert_eq!(d.st.get(), DemolitionState { initialized: true, cell_count_x: 5, cell_count_z: 0 });
    }
}
