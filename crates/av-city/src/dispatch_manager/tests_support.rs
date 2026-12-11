//! Shared fixtures of the dispatch manager tests: a recording pylon, a scripted dispatch source, a
//! small city (flat terrain, 16 m cells) and a rig that wires them to a manager and the message bus.
use super::*;
use av_testkit::api::{
    FakeAnimationTickManagerInterface, FakeCityInterface, FakeDispatchSource, FakeOccupantManagerInterface,
    FakePylonOccupantInterface, FakeTerrainInterface, FakeTerrainMapInterface,
};
use av_testkit::{FakeOccupant, World};

/// A pylon that records every call the manager makes on it.
pub(super) struct Pylon {
    pub call: Cell<u32>,
    pub ui: Cell<u32>,
    pub state: Cell<u32>,
    pub ty: Cell<u32>,
    pub source: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// The pylon as an occupant (its position is what the manager moves).
    pub occ: Rc<FakeOccupant>,
    pub inits: Cell<u32>,
    pub shutdowns: Cell<u32>,
    /// Every UI state set, in order.
    pub ui_log: RefCell<Vec<u32>>,
}

impl Pylon {
    pub fn new(call: u32) -> Rc<Pylon> {
        Rc::new(Pylon {
            call: Cell::new(call),
            ui: Cell::new(1),
            state: Cell::new(0),
            ty: Cell::new(0),
            source: RefCell::new(None),
            occ: FakeOccupant::at_cell(0, 0, 0),
            inits: Cell::new(0),
            shutdowns: Cell::new(0),
            ui_log: RefCell::default(),
        })
    }

    /// A pylon with a source occupant, as the dispatch tool makes them.
    pub fn at_station(call: u32, ty: u32, station: &Rc<FakeOccupant>) -> Rc<Pylon> {
        let p = Pylon::new(call);
        p.ty.set(ty);
        *p.source.borrow_mut() = Some(station.occupant());
        p
    }

    pub fn dynp(self: &Rc<Self>) -> Rc<dyn PylonOccupantInterface> {
        self.clone()
    }

    pub fn position(&self) -> [f32; 3] {
        self.occ.position.get()
    }
}

impl Object for Pylon {}
impl FakePylonOccupantInterface for Pylon {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.occ.occupant())
    }
    fn init(&self) -> bool {
        self.inits.set(self.inits.get() + 1);
        true
    }
    fn shutdown(&self) -> bool {
        self.shutdowns.set(self.shutdowns.get() + 1);
        true
    }
    fn set_ui_state(&self, ui_state: PylonOccupantUIState) {
        self.ui.set(ui_state.0);
        self.ui_log.borrow_mut().push(ui_state.0);
    }
    fn get_ui_state(&self) -> PylonOccupantUIState {
        PylonOccupantUIState(self.ui.get())
    }
    fn set_dispatch_type(&self, dispatch_type: DispatchManagerDispatchType) {
        self.ty.set(dispatch_type.0);
    }
    fn get_dispatch_type(&self) -> DispatchManagerDispatchType {
        DispatchManagerDispatchType(self.ty.get())
    }
    fn set_dispatch_state(&self, dispatch_state: DispatchManagerDispatchState) {
        self.state.set(dispatch_state.0);
    }
    fn get_dispatch_state(&self) -> DispatchManagerDispatchState {
        DispatchManagerDispatchState(self.state.get())
    }
    fn set_call_number(&self, call_number: u16) {
        self.call.set(u32::from(call_number));
    }
    fn get_call_number(&self) -> u32 {
        self.call.get()
    }
    fn set_source_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) {
        *self.source.borrow_mut() = occupant.cloned();
    }
    fn get_source_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.source.borrow().clone()
    }
}

/// The pylons the manager created through the pylon constructor, in creation order.
pub(super) type Created = Rc<RefCell<Vec<Rc<Pylon>>>>;

/// Makes the manager build [`Pylon`]s and returns the list of the ones it builds.
pub(super) fn install_factory() -> Created {
    let created: Created = Rc::default();
    let sink = created.clone();
    set_pylon_factory(Some(Rc::new(move || {
        let p = Pylon::new(0);
        sink.borrow_mut().push(p.clone());
        p as Rc<dyn PylonOccupantInterface>
    })));
    created
}

/// One station of a scripted source: the occupant and what the source reports for it.
pub(super) struct Station {
    pub occ: Rc<FakeOccupant>,
    pub mask: u32,
    pub first: u32,
    pub count: u32,
    /// False when `GetDispatchesAtStation` fails for the station.
    pub known: bool,
}

/// A dispatch source with scripted answers that logs the calls the manager makes.
pub(super) struct Source {
    pub handles: Vec<u32>,
    pub stations: Vec<Station>,
    /// False when `GetStations` fails.
    pub stations_ok: bool,
    pub can: bool,
    pub needs_pylon: bool,
    /// Index of the station `DispatchFromNearestStation` answers (none: no station found).
    pub nearest: Option<usize>,
    /// Every value `RevokeDispatchFromStation` got.
    pub revoked: RefCell<Vec<u32>>,
    /// Every call number `DispatchFromStation` got.
    pub dispatched_from: RefCell<Vec<u32>>,
    /// Every target `DispatchFromNearestStation` was asked for.
    pub asked: RefCell<Vec<(f32, f32)>>,
}

impl Source {
    pub fn new(handles: &[u32]) -> Source {
        Source {
            handles: handles.to_vec(),
            stations: Vec::new(),
            stations_ok: true,
            can: true,
            needs_pylon: false,
            nearest: None,
            revoked: RefCell::default(),
            dispatched_from: RefCell::default(),
            asked: RefCell::default(),
        }
    }

    pub fn station(mut self, occ: &Rc<FakeOccupant>, mask: u32, first: u32, count: u32) -> Source {
        self.stations.push(Station { occ: occ.clone(), mask, first, count, known: true });
        self
    }

    pub fn rc(self) -> Rc<Source> {
        Rc::new(self)
    }

    pub fn dyns(self: &Rc<Self>) -> Rc<dyn DispatchSource> {
        self.clone()
    }

    fn find(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> Option<&Station> {
        let o = occupant?;
        self.stations.iter().find(|s| ptr_of(&s.occ) == ptr_of(o))
    }
}

impl Object for Source {}
impl FakeDispatchSource for Source {
    fn can_handle_dispatch_type(&self, handle_dispatch_type: u32) -> bool {
        self.handles.contains(&handle_dispatch_type)
    }
    fn can_dispatch(&self, _x: f32, _z: f32, out_flag: &mut bool) -> bool {
        *out_flag = self.needs_pylon;
        self.can
    }
    fn get_stations(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) -> bool {
        if !self.stations_ok {
            return false;
        }
        out_occupants.extend(self.stations.iter().map(|s| s.occ.occupant()));
        true
    }
    fn get_dispatches_at_station(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_mask: Option<&mut u32>,
        out_first: Option<&mut u32>,
        out_count: Option<&mut u32>,
    ) -> bool {
        let Some(s) = self.find(occupant) else { return false };
        if !s.known {
            return false;
        }
        if let Some(m) = out_mask {
            *m = s.mask;
        }
        if let Some(f) = out_first {
            *f = s.first;
        }
        if let Some(c) = out_count {
            *c = s.count;
        }
        true
    }
    fn dispatch_from_nearest_station(&self, x: f32, z: f32, out_index: &mut u32) -> Option<Rc<dyn OccupantInterface>> {
        self.asked.borrow_mut().push((x, z));
        let s = &self.stations[self.nearest?];
        *out_index = s.first;
        Some(s.occ.occupant())
    }
    fn dispatch_from_station(&self, _occupant: Option<&Rc<dyn OccupantInterface>>, out_index: &mut u32) -> bool {
        self.dispatched_from.borrow_mut().push(*out_index);
        true
    }
    fn revoke_dispatch_from_station(&self, _occupant: Option<&Rc<dyn OccupantInterface>>, value: u32) -> bool {
        self.revoked.borrow_mut().push(value);
        true
    }
}

/// The occupant manager of the city: it only counts the released lists.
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

/// Flat terrain at a fixed altitude.
pub(super) struct Terrain {
    pub altitude: f32,
}
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        self.altitude
    }
}
impl FakeTerrainInterface for Terrain {}

/// A city of 16 m cells with flat terrain.
pub(super) struct City {
    pub terrain: Rc<Terrain>,
    pub om: Rc<Om>,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn get_terrain(&self) -> Option<Rc<dyn TerrainInterface>> {
        Some(self.terrain.clone())
    }
    fn get_occupant_manager(&self) -> Option<Rc<dyn OccupantManagerInterface>> {
        Some(self.om.clone())
    }
    fn cell_corner_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = x.to_f32_lossy() * 16.0;
        *out_z = z.to_f32_lossy() * 16.0;
    }
}

/// A manager wired to the message bus and a city, not initialized (no renderer, no vehicle view).
/// An animation tick manager that accepts every registration (a new pylon registers itself).
struct Atm;
impl Object for Atm {}
impl FakeAnimationTickManagerInterface for Atm {
    fn add_tickable_object(&self, _target: Option<&framework::message2::TargetRef>, _kind: u32) -> bool {
        true
    }
    fn remove_tickable_object(&self, _target: Option<&framework::message2::TargetRef>, _kind: u32) -> bool {
        true
    }
}

pub(super) struct Rig {
    pub mgr: Rc<DispatchManager>,
    pub world: World,
    pub city: Rc<City>,
}

impl Rig {
    pub fn new() -> Rig {
        set_pylon_factory(None);
        let world = World::builder().bus().build();
        av_iface::prelude::ctx().add_service_face_any(
            ::av_lib::sl_accessor::SID_ANIMATION_TICK_MANAGER,
            ::av_lib::sl_accessor::IID_ANIMATION_TICK_MANAGER,
            Rc::new(Atm) as Rc<dyn AnimationTickManagerInterface>,
        );
        let city = Rc::new(City { terrain: Rc::new(Terrain { altitude: 0.0 }), om: Rc::default() });
        let mgr = DispatchManager::new();
        *mgr.ms2.borrow_mut() = Some(world.ms2());
        *mgr.city.borrow_mut() = Some(city.clone() as Rc<dyn CityInterface>);
        // A new pylon asks the city service for its occupant manager.
        av_iface::prelude::ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
        // The begin-tool path reads the zoom and rotation of the view utilities; a fresh one answers.
        let vu =
            ::av_render::view_utilities::ViewUtilitiesCell::new_rc(::av_render::view_utilities::ViewUtilities::new());
        av_iface::prelude::ctx().set_view_utilities(Some(vu as Rc<dyn av_iface::ViewUtilitiesInterface>));
        world.clear_sent();
        Rig { mgr, world, city }
    }

    pub fn with_source(src: &Rc<Source>) -> Rig {
        let r = Rig::new();
        r.mgr.register_dispatch_source_impl(Some(&src.dyns()));
        r
    }

    /// Appends a dispatch to the list the way `Dispatch` does and returns it.
    pub fn push(&self, ty: u32, id: u32, f8: u32, pylon: Option<&Rc<Pylon>>) -> Rc<RefCell<DispatchInfo>> {
        let info = Rc::new(RefCell::new(DispatchInfo {
            dispatch_type: DispatchManagerDispatchType(ty),
            id,
            reserved_8: f8,
            pylon: pylon.map(Pylon::dynp),
            ..DispatchInfo::default()
        }));
        self.mgr.dispatches.borrow_mut().push(info.clone());
        info
    }

    /// `(type, data1, data2)` of every message sent through the bus, in order.
    pub fn messages(&self) -> Vec<(u32, u64, u64)> {
        self.world.sent().iter().map(|m| (m.id, m.data(1), m.data(2))).collect()
    }
}

/// True when the stored pylon is the fake `p`.
pub(super) fn is_pylon(stored: Option<&Rc<dyn PylonOccupantInterface>>, p: &Rc<Pylon>) -> bool {
    stored.is_some_and(|s| ptr_of(s) == ptr_of(p))
}
