//! The airports that send fire planes (dispatch type 5). Every station keeps its planes in three properties: the plane count, the mask of planes at home, and the first dispatch index. The highest-index field is one past the highest index handed out.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::thread_state::THREAD_STATE;
use ::av_lib::geometry_utilities::GeometryUtilities;
use ::av_lib::load_save_help::{read_occupant_list, write_occupant_list};
use ::av_lib::property::PropertyHelp;
use av_iface::*;
use framework::cast::*;
use framework::message2::{Message2 as Msg2, MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Interface ID for `MessageTarget2Interface`, matched by the interface lookup.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID for `Serializable`, matched by the interface lookup.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fd_a3d4;
/// Class ID reported for this dispatch source.
pub const FIRE_PLANE_DISPATCH_SOURCE_CLSID: u32 = 0x4c0a_e114;
/// Dispatch type of the fire planes (set by the constructor).
pub const FIRE_PLANE_DISPATCH_TYPE: u32 = 5;
/// Station properties.
pub const PROP_DISPATCH_COUNT: u32 = 0x0c0a_fdd7;
pub const PROP_DISPATCH_AVAILABLE_MASK: u32 = 0xcc0a_fddb;
pub const PROP_DISPATCH_FIRST_INDEX: u32 = 0x0c0a_ff3f;
/// The property whose presence makes `DoMessage` ignore an inserted/removed occupant.
pub const PROP_IGNORED_OCCUPANT: u32 = 0x0292_44db;
/// Occupant type value for a building.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Messages (Init's `AddNotification` order).
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_DISPATCH_BEGIN: u32 = <msg::DispatchBegun as MessageId>::ID;
pub const MSG_DISPATCH_END: u32 = <msg::DispatchEnded as MessageId>::ID;
pub const MSG_DISPATCH_ACTIVATED: u32 = <msg::DispatchState5 as MessageId>::ID;
pub const MSG_DISPATCH_DEACTIVATED: u32 = <msg::DispatchDeactivated as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::DispatchBegun,
    msg::DispatchEnded,
    msg::DispatchState5,
    msg::DispatchDeactivated
];
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS_2: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::DispatchBegun,
    msg::DispatchState5,
    msg::DispatchDeactivated,
    msg::DispatchEnded
];

/// Group identifier used when reporting dispatch automata properties.
pub const AUTOMATA_GROUP: u32 = 0x4303;
pub const AUTOMATA_COUNT: u32 = 0x1_1882;

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `GetVoid1` of the occupant messages, as OccupantInterface.
fn msg_occupant(msg: &dyn Msg2) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(msg)
}

/// Reads a u32 property from the property holder.
/// Gets the property with `GetProperty`, then takes its value as a u32; `out` is left untouched
/// when it fails.
fn get_property_u32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut u32) -> bool {
    let Some(h) = h else { return false };
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
        None => false,
    }
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, int&): `GetValSint32`.
fn get_property_i32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<i32> {
    let h = h?;
    let p = h.get_property(id)?;
    let mut v = 0i32;
    if p.get_property_value().get_val_sint32(&mut v) & 0xff != 0 { Some(v) } else { None }
}

/// Writes a u32 value into the given property of an occupant.
fn set_property_u32(occ: &Rc<dyn OccupantInterface>, id: u32, v: u32) {
    if let Some(h) = occ.as_property_holder() {
        PropertyHelp::set_property_value_uint32(&*h, id, v);
    }
}

/// The bit vector behind `DoOccupantInserted`, sized to `ref_count` bits and initialized to false:
/// 64-bit words, the last one zeroed whole. The original sets and tests bits with no
/// bounds check; past its allocation that is heap corruption / garbage. Here a set grows the
/// words and a test past them reads 0.
struct BitWords(Vec<u64>);

impl BitWords {
    fn new(bits: u32) -> Self {
        BitWords(vec![0; (bits as usize).div_ceil(64)])
    }
    fn set(&mut self, i: u64) {
        let w = (i >> 6) as usize;
        if w >= self.0.len() {
            self.0.resize(w + 1, 0);
        }
        self.0[w] |= 1u64 << (i & 63);
    }
    fn test(&self, i: u64) -> bool {
        self.0.get((i >> 6) as usize).is_some_and(|w| (w >> (i & 63)) & 1 != 0)
    }
}

/// The fire plane dispatch source. Unlike the original game, the layout is not fixed at 0x58 bytes.
pub struct FirePlaneDispatchSource {
    /// Self handle: `as_target`, `init`, `shutdown` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    pub initialized: Cell<bool>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    /// Dispatch type of the fire planes (5).
    pub dispatch_type: Cell<u32>,
    /// The city, held with a reference.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The stations, a list of occupants stored front to back. Its size is kept in `stations`.
    pub stations: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    /// The message server, held with a reference.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// One past the highest dispatch index in use.
    pub next_dispatch_index: Cell<u32>,
}

impl FirePlaneDispatchSource {
    /// Starts with the init flag and reference count at zero, dispatch type 5, no city or MS2 handle, an empty station list, and the highest-index field at 1.
    pub fn new() -> Rc<Self> {
        let src = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            initialized: Cell::new(false),
            ref_count: framework::refcount::RefCount::new(0),
            dispatch_type: Cell::new(FIRE_PLANE_DISPATCH_TYPE),
            city: RefCell::new(None),
            stations: RefCell::new(Vec::new()),
            ms2: RefCell::new(None),
            next_dispatch_index: Cell::new(1),
        });
        THREAD_STATE.with(|tls| tls.plane_sources.publish(&src));
        src
    }

    /// The dispatch source behind an interface handle, read from this crate's typed slot. None when the handle is not a source this crate created.
    pub fn concrete_of(src: &Rc<dyn DispatchSource>) -> Option<Rc<Self>> {
        THREAD_STATE.with(|tls| tls.plane_sources.get(src))
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// The first call sets the init flag. If the city and MS2 handles are empty, it takes them (adding a reference to MS2) and subscribes to notifications 0x99ef1142, 0x99ef1143, 0xe94671eb, 0x894671f6, 0xe94671ec and 0xe94671ed. It then registers itself with the dispatch manager without a null check. Returns true.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(ctx().city());
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            if let Some(t) = self.as_target() {
                SUBSCRIPTIONS.add(&*ms2, &t);
            }
        }
        let me = self.me.upgrade().map(|r| r as Rc<dyn DispatchSource>);
        ctx().dispatch_manager().register_dispatch_source(me.as_ref());
        true
    }

    /// Clears the init flag and unregisters from the city's dispatch manager. Releases the station list through the occupant manager and removes the six notifications, in this order: 0x99ef1142, 0x99ef1143, 0xe94671eb, 0xe94671ec, 0xe94671ed, 0x894671f6. Releases MS2 and the city, then returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        let city = ctx().city();
        let me = self.me.upgrade().map(|r| r as Rc<dyn DispatchSource>);
        city.get_dispatch_manager().expect("GetDispatchManager").unregister_dispatch_source(me.as_ref());
        let om = city.get_occupant_manager().expect("GetOccupantManager");
        om.release_occupant_list(&mut self.stations.borrow_mut());
        if let Some(ms2) = self.ms2.borrow_mut().take()
            && let Some(t) = self.as_target()
        {
            SUBSCRIPTIONS_2.remove(&*ms2, &t);
        }
        self.city.borrow_mut().take();
        true
    }

    /// Writes format version 1 as a u16, then the station list, then the highest-index field as a u32. Returns false if the stream reports an error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let list: Vec<Option<Rc<dyn OccupantInterface>>> = self.stations.borrow().iter().cloned().map(Some).collect();
        write_occupant_list(s, &list);
        s.set_uint32(self.next_dispatch_index.get());
        !s.get_error()
    }

    /// Reads the format version, which must be 1, then the station list, then the highest-index field as a u32. Returns false on a stream error.
    /// A null occupant read back is dropped here rather than kept.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        let mut list: Vec<Option<Rc<dyn OccupantInterface>>> =
            self.stations.borrow().iter().cloned().map(Some).collect();
        if !read_occupant_list(s, &mut list) {
            self.stations.borrow_mut().clear();
            return false;
        }
        *self.stations.borrow_mut() = list.into_iter().flatten().collect();
        let mut v = self.next_dispatch_index.get();
        s.get_uint32(&mut v);
        self.next_dispatch_index.set(v);
        !s.get_error()
    }

    /// Occupant inserted and removed messages for occupants whose property holder lacks property 0x29244db are forwarded to occupant insert and remove handling.
    /// Dispatch messages whose first data value (64-bit compare) equals this source's dispatch type are routed by message id, with the second data value as the dispatch id: 0xe94671eb calls `do_dispatch_begin`, 0xe94671ec calls `do_dispatch_activated` with true, 0xe94671ed calls it with false, and 0x894671f6 calls `do_dispatch_end`. Known message types return true, others return false.
    pub fn do_message_impl(&self, msg: &dyn Msg2) -> bool {
        let t = msg.get_type();
        match_msg!(msg {
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                let occ = msg_occupant(msg).expect("GetVoid1");
                let ph = occ.as_property_holder().expect("AsPropertyHolder");
                if ph.has_property(PROP_IGNORED_OCCUPANT) {
                    return true;
                }
                if t == MSG_OCCUPANT_INSERTED {
                    self.do_occupant_inserted(&occ);
                } else {
                    self.do_occupant_removed(&occ);
                }
                true
            }
            msg::DispatchDeactivated(_) | msg::DispatchEnded(_) | msg::DispatchBegun(_) | msg::DispatchState5(_) => {
                if msg.get_data(1) != u64::from(self.dispatch_type.get()) {
                    return true;
                }
                let id = msg.get_data(2).trunc::<u32>();
                match t {
                    MSG_DISPATCH_DEACTIVATED => self.do_dispatch_activated(id, false),
                    MSG_DISPATCH_ACTIVATED => self.do_dispatch_activated(id, true),
                    MSG_DISPATCH_END => self.do_dispatch_end(id),
                    _ => self.do_dispatch_begin(id),
                }
                true
            }
            _ => false,
        })
    }

    /// Clears dst, appends a new reference to each occupant in src, and returns the count.
    pub fn copy_occupant_list(dst: &mut Vec<Rc<dyn OccupantInterface>>, src: &[Rc<dyn OccupantInterface>]) -> i32 {
        dst.clear();
        let mut n = 0i32;
        for o in src {
            dst.push(o.clone());
            n += 1;
        }
        n
    }

    /// Given the station's mask, first index and count (zero when the station lacks them), returns false if the mask already has `count` bits set or bit `index - first` is set. Otherwise sets that bit in the mask property and returns true.
    pub fn return_dispatch_to_station(&self, occ: Option<&Rc<dyn OccupantInterface>>, index: u32) -> bool {
        let mut count = 0u32;
        let mut mask = 0u32;
        let mut first = 0u32;
        self.get_dispatches_at_station(occ, Some(&mut mask), Some(&mut first), Some(&mut count));
        let set_bits = mask.count_ones();
        if set_bits >= count {
            return false;
        }
        let bit = index.wrapping_sub(first);
        if (mask >> (bit & 31)) & 1 != 0 {
            return false;
        }
        let mask = mask | 1u32.wrapping_shl(bit);
        set_property_u32(occ.expect("cISC4Occupant*"), PROP_DISPATCH_AVAILABLE_MASK, mask);
        true
    }

    /// Does nothing.
    pub fn do_dispatch_begin(&self, _id: u32) {}

    /// Queries the dispatch manager for the dispatch's info and discards the result.
    pub fn do_dispatch_activated(&self, id: u32, _activated: bool) {
        let Some(dm) = ctx().try_dispatch_manager() else { return };
        let mut info = DispatchManager_DispatchInfo::default();
        dm.get_dispatch_info(id, &mut info);
    }

    /// If the dispatch manager returns info for this id, the plane goes back to its station via `return_dispatch_to_station`, using the station and index from that info.
    pub fn do_dispatch_end(&self, id: u32) {
        let Some(dm) = ctx().try_dispatch_manager() else { return };
        let mut info = DispatchManager_DispatchInfo::default();
        if !dm.get_dispatch_info(id, &mut info) {
            return;
        }
        self.return_dispatch_to_station(info.occupant.as_ref(), info.reserved_8);
    }

    /// Only a building whose plane count is above zero is tracked. It is added to the station list with a new reference, and all its planes are marked at home (mask `(1 << count) - 1`).
    /// It gets the lowest first index >= 1 whose `count` slots no other station uses. The bits of every other station's range [first, first + count) are kept in a bit set sized to the highest-index field. The scan restarts past each used slot while that is below the highest-index field, otherwise it takes the slot. With a highest-index field below 2, the index is 1.
    /// The highest-index field becomes max(itself, index + count).
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        if occ.get_type() != OCCUPANT_TYPE_BUILDING {
            return;
        }
        let ph = occ.as_property_holder();
        let n = get_property_i32(ph.as_ref(), PROP_DISPATCH_COUNT).unwrap_or(0);
        if n <= 0 {
            return;
        }
        let mut count = 0u32;
        self.stations.borrow_mut().push(occ.clone());
        self.get_dispatches_at_station(Some(occ), None, None, Some(&mut count));
        let all = 1u32.wrapping_shl(count & 0xff).wrapping_sub(1);
        set_property_u32(occ, PROP_DISPATCH_AVAILABLE_MASK, all);
        let limit = self.next_dispatch_index.get();
        let mut used = BitWords::new(limit);
        let stations = self.stations.borrow().clone();
        for s in &stations {
            if Rc::ptr_eq(s, occ) {
                continue;
            }
            let mut first = 0u32;
            let mut cnt = 0u32;
            self.get_dispatches_at_station(Some(s), None, Some(&mut first), Some(&mut cnt));
            for i in 0..cnt {
                used.set(u64::from(i) + u64::from(first));
            }
        }
        let index = if limit >= 2 {
            let mut start = 1u32;
            'scan: loop {
                let mut found = 1u32;
                let mut i = 0u32;
                while i < count {
                    if used.test(u64::from(i) + u64::from(start)) {
                        let next = start.wrapping_add(i).wrapping_add(1);
                        if next < self.next_dispatch_index.get() {
                            start = next;
                            continue 'scan;
                        }
                        found = next;
                        break;
                    }
                    i += 1;
                    found = start;
                }
                break found;
            }
        } else {
            1
        };
        set_property_u32(occ, PROP_DISPATCH_FIRST_INDEX, index);
        let end = index.wrapping_add(count);
        let cur = self.next_dispatch_index.get();
        self.next_dispatch_index.set(if cur >= end { cur } else { end });
    }

    /// A building in the list is removed (first match) and its reference released.
    pub fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        if occ.get_type() != OCCUPANT_TYPE_BUILDING {
            return;
        }
        let mut st = self.stations.borrow_mut();
        if let Some(pos) = st.iter().position(|s| Rc::ptr_eq(s, occ)) {
            st.remove(pos);
        }
    }
}

// Dropping the station list frees its entries without releasing their references.

impl Object for FirePlaneDispatchSource {
    // Interface IDs are checked in order; ID 1 is not accepted.
    // AddRef increments the reference count. Release decrements a count of 2 or more and returns it. Otherwise it shuts down, drops the object, and returns 0.
    framework::interfaces! { FirePlaneDispatchSource [ref_count => FirePlaneDispatchSource::shutdown] {
        dyn MessageTarget2Interface,
        dyn Serializable,
        dyn DispatchSource,
        // The class is also registered under its CLSID. This face exists only in Avenue; the
        // original's interface lookup does not answer it.
        // The owning simulator calls Init and Shutdown on the concrete class directly, and its Read
        // creates the object by this CLSID.
        struct FirePlaneDispatchSource,
    } }
}

impl framework::object::InterfaceId for FirePlaneDispatchSource {
    const IID: u32 = FIRE_PLANE_DISPATCH_SOURCE_CLSID;
}
framework::role_slot!(FirePlaneDispatchSource);

impl DispatchSource for FirePlaneDispatchSource {
    /// Whether the given dispatch type is handled by this source.
    fn can_handle_dispatch_type(&self, dispatch_type_id: u32) -> bool {
        self.dispatch_type.get() == dispatch_type_id
    }
    /// Returns true when the max possible dispatch count is positive and the dispatch manager is present. Sets the output flag to whether the current dispatch count is at least the max (unsigned comparison). Otherwise returns false and leaves the flag untouched.
    fn can_dispatch(&self, _a0: f32, _a1: f32, out_at_max: &mut bool) -> bool {
        let max = self.get_max_possible_dispatch_count();
        if max <= 0 {
            return false;
        }
        let Some(dm) = ctx().try_dispatch_manager() else { return false };
        let n = dm.get_dispatch_count(DispatchManagerDispatchType(self.dispatch_type.get()));
        *out_at_max = n.cast_unsigned() >= max.cast_unsigned();
        true
    }
    /// Sum of the stations' counts. The accumulator is initialised once before the loop, so a station missing the property adds the previous station's count again.
    fn get_max_possible_dispatch_count(&self) -> i32 {
        let stations = self.stations.borrow().clone();
        let mut n = 0u32;
        let mut total = 0i32;
        for s in &stations {
            self.get_dispatches_at_station(Some(s), None, None, Some(&mut n));
            total = total.wrapping_add(n.cast_signed());
        }
        total
    }
    /// Copies the station list into the output and returns whether the copy is non-empty.
    fn get_stations(&self, out_stations: &mut Vec<Rc<dyn OccupantInterface>>) -> bool {
        let src = self.stations.borrow().clone();
        Self::copy_occupant_list(out_stations, &src) != 0
    }
    /// Reads the plane count into `a3`, the mask `& ((1 << count) - 1)` into `a1`, and the first index into `a2`. Each requested property that is missing makes it return false, though earlier outputs stay written.
    fn get_dispatches_at_station(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_mask: Option<&mut u32>,
        out_first: Option<&mut u32>,
        out_count: Option<&mut u32>,
    ) -> bool {
        let ph = occupant.expect("cISC4Occupant*").as_property_holder();
        let mut count = 0u32;
        if !get_property_u32(ph.as_ref(), PROP_DISPATCH_COUNT, &mut count) {
            return false;
        }
        if let Some(c) = out_count {
            *c = count;
        }
        if let Some(m) = out_mask {
            let mut mask = 0u32;
            if !get_property_u32(ph.as_ref(), PROP_DISPATCH_AVAILABLE_MASK, &mut mask) {
                return false;
            }
            *m = mask & 1u32.wrapping_shl(count & 0xff).wrapping_sub(1);
        }
        let Some(f) = out_first else { return true };
        let mut first = 0u32;
        if !get_property_u32(ph.as_ref(), PROP_DISPATCH_FIRST_INDEX, &mut first) {
            return false;
        }
        *f = first;
        true
    }
    /// Among stations with a plane at home, picks the one nearest to (x, z) by 2D distance; the first one wins ties. Sets the index to 0. If a station is found, dispatches from it, fills the index, and returns the station.
    fn dispatch_from_nearest_station(&self, x: f32, z: f32, out_index: &mut u32) -> Option<Rc<dyn OccupantInterface>> {
        let target = [x, z];
        let stations = self.stations.borrow().clone();
        if stations.is_empty() {
            *out_index = 0;
            return None;
        }
        let mut best_dist = f32::MAX;
        let mut best: Option<Rc<dyn OccupantInterface>> = None;
        for s in &stations {
            let mut avail = 0u32;
            self.get_dispatches_at_station(Some(s), Some(&mut avail), None, None);
            if avail != 0 {
                let mut pos = [0f32; 3];
                s.get_position(&mut pos);
                let p = [pos[0], pos[2]];
                let d = GeometryUtilities::length_of_line_2d(&p, &target);
                let cur = best_dist;
                if cur > d {
                    best = Some(s.clone());
                }
                best_dist = if d < cur { d } else { cur };
            }
        }
        *out_index = 0;
        let best = best?;
        self.dispatch_from_station(Some(&best), out_index);
        Some(best)
    }
    /// Given the station's mask, first index and count (zeros when absent): if the requested index is 0, takes the lowest set bit below count. If none is set, the index is count and the bit cleared is the last one tried, `1 << (count - 1)`; a count of 0 clears nothing.
    /// Otherwise clears bit `requested - first`, and returns false if that is above count (unsigned; count itself passes).
    /// Clears the bit in the mask property, sets the index to first + bit index, and returns true.
    fn dispatch_from_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>, out_index: &mut u32) -> bool {
        let mut mask = 0u32;
        let mut first = 0u32;
        let mut count = 0u32;
        self.get_dispatches_at_station(occupant, Some(&mut mask), Some(&mut first), Some(&mut count));
        let index;
        let bit;
        if *out_index == 0 {
            let mut i = 0u32;
            let mut b = 0u32;
            while i < count {
                b = 1u32.wrapping_shl(i);
                if (mask >> (i & 31)) & 1 != 0 {
                    break;
                }
                i += 1;
            }
            index = i;
            bit = b;
        } else {
            index = out_index.wrapping_sub(first);
            if index > count {
                return false;
            }
            bit = 1u32.wrapping_shl(index);
        }
        let mask = !bit & mask;
        set_property_u32(occupant.expect("cISC4Occupant*"), PROP_DISPATCH_AVAILABLE_MASK, mask);
        *out_index = first.wrapping_add(index);
        true
    }
    /// Revoking a dispatch from a station returns it the same way as `return_dispatch_to_station`.
    fn revoke_dispatch_from_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>, index: u32) -> bool {
        self.return_dispatch_to_station(occupant, index)
    }
    /// Reports the automata group constant, a zero resource key, and the value 0x11882; returns true.
    fn get_dispatch_automata_properties(
        &self,
        _a0: Option<&Rc<dyn OccupantInterface>>,
        out_group: &mut u32,
        out_key: &mut PersistResourceKey,
        out_count: &mut u32,
        _a4: &Vector3,
    ) -> bool {
        *out_group = AUTOMATA_GROUP;
        *out_key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        *out_count = AUTOMATA_COUNT;
        true
    }
}

impl Serializable for FirePlaneDispatchSource {
    fn write(&self, ostream: &dyn OStream) -> bool {
        FirePlaneDispatchSource::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        FirePlaneDispatchSource::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns this source's class ID (0x4c0ae114).
        return FIRE_PLANE_DISPATCH_SOURCE_CLSID
    }
}

impl framework::message2::MessageTarget2Interface for FirePlaneDispatchSource {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(&**msg)
    }
}

#[cfg(test)]
mod tests_dispatch;
#[cfg(test)]
mod tests_identity;
#[cfg(test)]
mod tests_lifecycle;
#[cfg(test)]
mod tests_messages;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
mod tests_stations;
#[cfg(test)]
mod tests_support;
