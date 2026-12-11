//! Shared fixtures of the police helicopter dispatch source tests: stations with real properties, a
//! recording dispatch manager and a city that hands out the fakes.
use super::*;
use av_testkit::api::{FakeCityInterface, FakeDispatchManagerInterface, FakeOccupantManagerInterface};
use av_testkit::{FakeOccupant, FakeValue, Msg, World};
use std::collections::BTreeMap;

pub(super) type Source = PoliceHelicopterDispatchSource;
/// The dispatch type of the source under test.
pub(super) const DISPATCH_TYPE: u32 = POLICE_HELICOPTER_DISPATCH_TYPE;

/// What the dispatch manager knows about a dispatch: its station and its vehicle index.
type DispatchEntry = (Option<Rc<dyn OccupantInterface>>, u32);

/// A dispatch manager that records registrations and the dispatch ids asked about, and answers
/// the dispatches and counts the test stored.
#[derive(Default)]
pub(super) struct Dm {
    pub registered: Cell<u32>,
    pub unregistered: Cell<u32>,
    pub infos: RefCell<BTreeMap<u32, DispatchEntry>>,
    pub asked: RefCell<Vec<u32>>,
    pub counts: RefCell<BTreeMap<u32, i32>>,
    pub counted: RefCell<Vec<u32>>,
}

impl Object for Dm {}
impl FakeDispatchManagerInterface for Dm {
    fn register_dispatch_source(&self, _source: Option<&Rc<dyn DispatchSource>>) {
        self.registered.set(self.registered.get() + 1);
    }
    fn unregister_dispatch_source(&self, _source: Option<&Rc<dyn DispatchSource>>) {
        self.unregistered.set(self.unregistered.get() + 1);
    }
    fn get_dispatch_info(&self, value: u32, out: &mut DispatchManager_DispatchInfo) -> bool {
        self.asked.borrow_mut().push(value);
        let infos = self.infos.borrow();
        let Some((occupant, index)) = infos.get(&value) else { return false };
        out.id = value;
        out.occupant = occupant.clone();
        out.reserved_8 = *index;
        true
    }
    fn get_dispatch_count(&self, dispatch_type: DispatchManagerDispatchType) -> i32 {
        self.counted.borrow_mut().push(dispatch_type.0);
        self.counts.borrow().get(&dispatch_type.0).copied().unwrap_or(0)
    }
}

/// An occupant manager that releases a station list by emptying it.
#[derive(Default)]
pub(super) struct Om {
    pub released: Cell<u32>,
}

impl Object for Om {}
impl FakeOccupantManagerInterface for Om {
    fn release_occupant_list(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        self.released.set(self.released.get() + 1);
        out_occupants.clear();
    }
}

/// A city that owns the dispatch manager and the occupant manager.
pub(super) struct City {
    pub dm: Rc<Dm>,
    pub om: Rc<Om>,
}

impl Object for City {
    framework::interfaces! { City { dyn CityInterface, dyn Object } }
}
impl FakeCityInterface for City {
    fn get_dispatch_manager(&self) -> Option<Rc<dyn DispatchManagerInterface>> {
        Some(self.dm.clone())
    }
    fn get_occupant_manager(&self) -> Option<Rc<dyn OccupantManagerInterface>> {
        Some(self.om.clone())
    }
}

/// The world a source runs in: the message bus, the city and the dispatch manager.
pub(super) struct Rig {
    pub w: World,
    pub dm: Rc<Dm>,
    pub om: Rc<Om>,
}

pub(super) fn rig() -> Rig {
    let dm = Rc::new(Dm::default());
    let om = Rc::new(Om::default());
    let w = World::builder()
        .bus()
        .city(Rc::new(City { dm: dm.clone(), om: om.clone() }))
        .dispatch_manager(dm.clone())
        .build();
    Rig { w, dm, om }
}

/// A building on the city cell (x, z) with the three station properties.
pub(super) fn station(x: i32, z: i32, count: u32, mask: u32, first: u32) -> Rc<FakeOccupant> {
    FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, x, z)
        .with(PROP_DISPATCH_COUNT, FakeValue::Uint32(count))
        .with(PROP_DISPATCH_AVAILABLE_MASK, FakeValue::Uint32(mask))
        .with(PROP_DISPATCH_FIRST_INDEX, FakeValue::Uint32(first))
}

/// A building that has none of the station properties except the vehicle count.
pub(super) fn with_count(x: i32, z: i32, count: u32) -> Rc<FakeOccupant> {
    FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, x, z).with(PROP_DISPATCH_COUNT, FakeValue::Uint32(count))
}

/// A building without any station property.
pub(super) fn bare(x: i32, z: i32) -> Rc<FakeOccupant> {
    FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, x, z)
}

/// The u32 stored under `id`, read exactly.
pub(super) fn stored(o: &FakeOccupant, id: u32) -> Option<u32> {
    let p = PropertyHolderInterface::get_property(&*o.holder, id)?;
    let mut v = 0u32;
    p.get_property_value().get_val_uint32(&mut v);
    Some(v)
}

/// Hands the occupant to the source as the insert message does.
pub(super) fn add(s: &Source, o: &Rc<FakeOccupant>) {
    s.do_occupant_inserted(&o.occupant());
}

/// Puts the occupant straight into the station list, without the insert bookkeeping.
pub(super) fn push(s: &Source, o: &Rc<FakeOccupant>) {
    s.stations.borrow_mut().push(o.occupant());
}

/// Whether the occupant is in the station list.
pub(super) fn listed(s: &Source, o: &Rc<FakeOccupant>) -> bool {
    s.stations.borrow().iter().any(|x| std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(o)))
}

/// Delivers a message of type `id` to the source directly.
pub(super) fn send(s: &Rc<Source>, id: u32, m: &Msg) -> bool {
    MessageTarget2Interface::do_message(&**s, &m.message(id))
}

/// A dispatch message of the source's type for dispatch `dispatch_id`.
pub(super) fn dispatch_msg(dispatch_id: u32) -> Msg {
    Msg::new().data(1, u64::from(DISPATCH_TYPE)).data(2, u64::from(dispatch_id))
}

/// An occupant message.
pub(super) fn occupant_msg(o: &Rc<FakeOccupant>) -> Msg {
    let _ = o.occupant();
    Msg::new().unknown(o.clone())
}
