//! A fake derived simulator and fake station occupants for the protection simulator tests.
use super::*;
use ::av_lib::sim_grid::SimGridCity;
use av_testkit::api::{FakeOccupantInterface, FakeZoneManagerInterface};
use std::cell::Cell;

/// A square city of 4 by 4 cells, 16 m wide each.
pub struct City4;
impl SimGridCity for City4 {
    fn cell_count_x(&self) -> i32 {
        4
    }
    fn cell_count_z(&self) -> i32 {
        4
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// A station occupant that only has a type and a position.
pub struct Occ;
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn get_type(&self) -> u32 {
        K_STATION_OCCUPANT_TYPE
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = [0.0; 3];
    }
}

pub fn occ() -> Rc<dyn OccupantInterface> {
    let o: Rc<dyn OccupantInterface> = Rc::new(Occ);
    framework::concrete_slot::publish_role(&o);
    o
}

/// What a fake station reports: its availability mask, base call number and number of dispatches.
pub struct Station {
    pub occ: Rc<dyn OccupantInterface>,
    pub mask: Cell<u32>,
    pub base: u32,
    pub count: u32,
}

/// The derived class: stations are kept here and every hook is recorded.
pub struct Host {
    pub base: ProtectionSimulator,
    pub stations: RefCell<Vec<Station>>,
    /// Every availability mask the base set, in order.
    pub flags_log: RefCell<Vec<u32>>,
    /// Every cell the base processed, with its value.
    pub cells: RefCell<Vec<(i32, i32, i32)>>,
    pub cycles: Cell<u32>,
}

pub fn host() -> Host {
    Host {
        base: ProtectionSimulator::new(),
        stations: RefCell::new(Vec::new()),
        flags_log: RefCell::new(Vec::new()),
        cells: RefCell::new(Vec::new()),
        cycles: Cell::new(0),
    }
}

impl Host {
    /// Adds a station the host reports, and returns its occupant.
    pub fn station(&self, mask: u32, base: u32, count: u32) -> Rc<dyn OccupantInterface> {
        let o = occ();
        self.stations.borrow_mut().push(Station { occ: o.clone(), mask: Cell::new(mask), base, count });
        o
    }

    pub fn mask_of(&self, o: &Rc<dyn OccupantInterface>) -> u32 {
        self.stations.borrow().iter().find(|s| same_occ(Some(&s.occ), o)).map(|s| s.mask.get()).unwrap()
    }
}

impl ProtectionSimulatorHost for Host {
    fn protection_base(&self) -> &ProtectionSimulator {
        &self.base
    }
    fn as_message_target(&self) -> TargetRef {
        unreachable!("the fake is never registered")
    }
    fn as_dispatch_source(&self) -> Rc<dyn DispatchSource> {
        unreachable!("the fake is never registered")
    }
    fn protection_set_station_availability_flags(&self, occ: &Rc<dyn OccupantInterface>, flags: u32) {
        self.flags_log.borrow_mut().push(flags);
        for s in self.stations.borrow().iter() {
            if same_occ(Some(&s.occ), occ) {
                s.mask.set(flags);
            }
        }
    }
    fn protection_get_station_funding(&self, _occ: &Rc<dyn OccupantInterface>, _out: &mut i32) -> bool {
        false
    }
    fn protection_get_dispatch_effect(
        &self,
        _occ: Option<&Rc<dyn OccupantInterface>>,
        _ef: &mut ProtectionEffect,
    ) -> bool {
        false
    }
    fn protection_get_dispatch_type(&self) -> u32 {
        0
    }
    fn protection_get_station_effect(&self, _occ: &Rc<dyn OccupantInterface>, _ef: &mut ProtectionEffect) -> bool {
        false
    }
    fn protection_set_station_base_call_number(&self, _occ: &Rc<dyn OccupantInterface>, _n: u32) {}
    fn protection_process_cell(&self, x: i32, z: i32, value: i32) {
        self.cells.borrow_mut().push((x, z, value));
    }
    fn protection_end_of_cycle(&self) {
        self.cycles.set(self.cycles.get() + 1);
    }
    fn get_dispatches_at_station(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        mask: Option<&mut u32>,
        base: Option<&mut u32>,
        count: Option<&mut u32>,
    ) -> bool {
        let stations = self.stations.borrow();
        let found = occ.and_then(|o| stations.iter().find(|s| same_occ(Some(&s.occ), o)));
        let (m, b, c) = found.map_or((0, 0, 0), |s| (s.mask.get(), s.base, s.count));
        if let Some(a) = mask {
            *a = m;
        }
        if let Some(a) = base {
            *a = b;
        }
        if let Some(a) = count {
            *a = c;
        }
        true
    }
}

/// A zone manager that hands out a zone grid.
pub struct Zones(pub Rc<dyn SimGridInterface<i8>>);
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_grid(&self) -> Option<Rc<dyn SimGridInterface<i8>>> {
        Some(self.0.clone())
    }
}

/// Gives the simulator 4 by 4 tract grids (one cell per tract) and a zone grid with the given zoned cells.
pub fn with_grids(h: &Host, zoned: &[(i32, i32)]) -> (Rc<SimGrid<u8>>, Rc<SimGrid<i16>>) {
    let adj = SimGrid::<u8>::new();
    adj.set_tract_size_on(1, &City4);
    let un = SimGrid::<i16>::new();
    un.set_tract_size_on(1, &City4);
    let zg = SimGrid::<i8>::new();
    zg.set_tract_size_on(1, &City4);
    for &(x, z) in zoned {
        zg.set_tract_value(x, z, 1);
    }
    h.base.put_tract_size(1);
    *h.base.adjusted_grid.borrow_mut() = Some(adj.clone());
    *h.base.unadjusted_grid.borrow_mut() = Some(un.clone());
    let zg: Rc<dyn SimGridInterface<i8>> = zg;
    let zm: Rc<dyn ZoneManagerInterface> = Rc::new(Zones(zg));
    framework::concrete_slot::publish_role(&zm);
    *h.base.zone_manager.borrow_mut() = Some(zm);
    (adj, un)
}
