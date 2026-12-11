//! Getaway van: a vehicle that flees town. It has no fields of its own beyond the vehicle it wraps. `post_init` picks one of two models (the robbers get away or not) and makes the van skip town. The struct, the class trait and the method bodies operate over `this`, as in the other leaf types. The object is created together with its COM director.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::automata::with_s_random;
use crate::vehicle::{Vehicle, VehicleClass};

/// Class ID for getaway vans: 0xea863423.
pub const CLSID_GETAWAY_VAN: u32 = 0xea86_3423;
/// Stream version written by `write` and required by `read`.
const STREAM_VERSION: u16 = 3;
/// The model `post_init` attaches: type/group 0xbadb57f15ad0e817 (the constant below holds its low 32 bits). The instance is 0x117c0000 when the chance test passes, otherwise 0x117b0000.
pub const GETAWAY_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const GETAWAY_MODEL_GROUP: u32 = 0xbadb_57f1;
pub const GETAWAY_MODEL_INSTANCE_YES: u32 = 0x117c_0000;
pub const GETAWAY_MODEL_INSTANCE_NO: u32 = 0x117b_0000;
/// World units to cells: multiply by 0.0625.
const CELL_SCALE: f32 = 0.0625;
/// Time argument for the attach animation: 5.0.
const ATTACH_TIME: f32 = 5.0;

use framework::cast::*;
pub use framework::x86::cvttss2si;

/// Automata flags that `skip_town` sets: 0x0201180a.
pub const SKIP_TOWN_FLAGS: u32 = 0x0201_180a;
/// Exclusive upper bound of the random cell lifespan that `skip_town` draws.
const SKIP_TOWN_LIFESPAN: u32 = 50;

/// Sets automata flag 0x0201180a to true, then sets the cell lifespan to a random value below 50, truncated to u8. Returns false. The generic vehicle code does not provide this, so the getaway van and the carjacked vehicle (the only callers, both through the `skip_town` method) use this version.
pub fn vehicle_skip_town(this: &dyn VehicleClass) -> bool {
    this.set_automata_flag(SKIP_TOWN_FLAGS, true);
    let r = with_s_random(|r| r.random_uint32_uniform(SKIP_TOWN_LIFESPAN));
    this.traffic().set_cell_lifespan(r.trunc::<u8>());
    false
}

/// GetawayVan (sizeof 0x428): the Vehicle base only.
pub struct GetawayVan {
    /// The base state inherited from `Vehicle`.
    pub vehicle: Vehicle,
}

/// The slots GetawayVan calls on `this` beyond `VehicleClass`.
pub trait GetawayVanClass: VehicleClass {
    /// The embedded class.
    fn getaway(&self) -> &GetawayVan;
    /// The object as this trait.
    fn as_getaway_class(&self) -> &dyn GetawayVanClass;
    /// Default `skip_town` behaviour: calls [`crate::getaway_van::vehicle_skip_town`].
    fn skip_town(&self) {
        crate::getaway_van::vehicle_skip_town(self.as_vehicle_class());
    }
}

impl GetawayVan {
    /// Wraps a vehicle the caller has already built (with no owner and a zero key) and sets up the class trait dispatch.
    pub fn new(vehicle: Vehicle) -> Self {
        GetawayVan { vehicle }
    }

    /// Returns the class ID for getaway vans: 0xea863423.
    pub fn get_gzclsid() -> u32 {
        CLSID_GETAWAY_VAN
    }

    /// Returns false if the base automaton post-init fails. The van then picks its model. It gets the model that shows the robbers escaping when the city situation manager's target equals this van viewed as an occupant. Otherwise, if the police and crime simulators and both of their grids are available, the cell at (x * 0.0625, z * 0.0625), truncated to integers, is checked when it lies within city bounds. The van gets the escape model when the police value is zero or at most the crime value (police is read first). If any of those pieces is missing, a random uniform draw below 0x7fffffff decides. The city manager is used without a null check. The van then skips town, attaches the model with `AttachAnim` (arguments 1, true, 5.0), and returns true.
    pub fn post_init(this: &dyn GetawayVanClass) -> bool {
        getaway_post_init(&VanHost { this, city: RefCell::new(None) })
    }

    /// Writes stream version 3 as u16, then the vehicle's data (returns false if that fails), then a false byte and a zero i32. Returns the base's result.
    pub fn write(this: &dyn GetawayVanClass, os: &dyn OStream) -> bool {
        os.set_uint16(STREAM_VERSION);
        let r = Vehicle::write(this.as_vehicle_class(), os);
        if !r {
            return r;
        }
        os.set_uint8(0);
        os.set_sint32(0);
        r
    }

    /// Returns false unless the stream version is 3 and the vehicle data reads successfully. Then it reads and discards a byte as bool and a signed 32-bit value, and returns true.
    pub fn read(this: &dyn GetawayVanClass, is: &dyn IStream) -> bool {
        let mut v = 0u16;
        is.get_uint16(&mut v);
        if v != STREAM_VERSION {
            return false;
        }
        if !Vehicle::read(this.as_vehicle_class(), is) {
            return false;
        }
        let mut b = 0u8;
        is.get_uint8(&mut b);
        let mut i = 0i32;
        is.get_sint32(&mut i);
        true
    }
}

/// What `post_init` touches, so tests can drive the body with fakes.
pub(crate) trait GetawayPostInitHost {
    type Grid;
    /// The base automaton's post-init, called directly.
    fn base_post_init(&self) -> bool;
    /// spCity slot 49 `GetCitySituationManager`; with one, its slot 9 `GetCurrentTarget` against
    /// this's `AsOccupant`. None without a manager.
    fn targeted(&self) -> Option<bool>;
    /// spPoliceSim and spCrimeSim both set (no calls).
    fn sims_present(&self) -> bool;
    /// spPoliceSim slot 5 `GetPolicePowerGrid`, then spCrimeSim slot 5 `GetCrimeGrid` (both called
    /// before either is tested).
    fn grids(&self) -> (Option<Self::Grid>, Option<Self::Grid>);
    /// The position.
    fn pos(&self) -> Vector3;
    /// Checks whether a cell lies within the city's bounds.
    fn cell_in_bounds(&self, x: i32, z: i32) -> bool;
    /// Gets the cell value from the grid.
    fn cell_value(&self, g: &Self::Grid, x: i32, z: i32) -> u8;
    fn skip_town(&self);
    fn attach_anim(&self, key: &PersistResourceKey, mode: u32, b: bool, t: f32);
}

/// The body of `post_init`; see [`GetawayVan::post_init`]. The cell test is `police == 0 || police <= crime`.
pub(crate) fn getaway_post_init<H: GetawayPostInitHost>(h: &H) -> bool {
    if !h.base_post_init() {
        return false;
    }
    let random = || with_s_random(av_iface::RandomSuper::random_uint32_uniform_raw) < 0x7fff_ffff;
    let yes = if h.targeted() == Some(true) {
        true
    } else if !h.sims_present() {
        random()
    } else {
        match h.grids() {
            (Some(pg), Some(cg)) => {
                let pos = h.pos();
                let x = cvttss2si(pos.x * CELL_SCALE);
                let z = cvttss2si(CELL_SCALE * pos.z);
                if h.cell_in_bounds(x, z) {
                    let p = h.cell_value(&pg, x, z);
                    let c = h.cell_value(&cg, x, z);
                    p == 0 || p <= c
                } else {
                    random()
                }
            }
            _ => random(),
        }
    };
    let key = PersistResourceKey {
        type_id: GETAWAY_MODEL_TYPE,
        group_id: GETAWAY_MODEL_GROUP,
        instance_id: if yes { GETAWAY_MODEL_INSTANCE_YES } else { GETAWAY_MODEL_INSTANCE_NO },
    };
    h.skip_town();
    h.attach_anim(&key, 1, true, ATTACH_TIME);
    true
}

/// [`GetawayPostInitHost`] over the real object (spCity has no null check in the original).
struct VanHost<'a> {
    this: &'a dyn GetawayVanClass,
    city: RefCell<Option<Rc<dyn CityInterface>>>,
}

impl VanHost<'_> {
    fn city(&self) -> Rc<dyn CityInterface> {
        self.city.borrow_mut().get_or_insert_with(|| ctx().city()).clone()
    }
}

impl GetawayPostInitHost for VanHost<'_> {
    type Grid = Rc<dyn SimGridInterface<u8>>;
    fn base_post_init(&self) -> bool {
        self.this.automaton().post_init(self.this.as_class())
    }
    fn targeted(&self) -> Option<bool> {
        let sm = self.city().get_city_situation_manager()?;
        let target = sm.get_current_target();
        let me = self.this.as_occupant();
        Some(match (&target, &me) {
            (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
            (None, None) => true,
            _ => false,
        })
    }
    fn sims_present(&self) -> bool {
        ctx().try_police_sim().is_some() && ctx().try_crime_sim().is_some()
    }
    fn grids(&self) -> (Option<Self::Grid>, Option<Self::Grid>) {
        let pg = ctx().try_police_sim().and_then(|p| p.get_police_power_grid());
        let cg = ctx().try_crime_sim().and_then(|c| c.get_crime_grid());
        (pg, cg)
    }
    fn pos(&self) -> Vector3 {
        self.this.automaton().position.get()
    }
    fn cell_in_bounds(&self, x: i32, z: i32) -> bool {
        self.city().cell_is_in_bounds(x, z)
    }
    fn cell_value(&self, g: &Self::Grid, x: i32, z: i32) -> u8 {
        g.get_cell_value(x, z)
    }
    fn skip_town(&self) {
        self.this.skip_town();
    }
    fn attach_anim(&self, key: &PersistResourceKey, mode: u32, b: bool, t: f32) {
        self.this.attach_anim(key, AnimInfo_ePlayMode(mode), b, t);
    }
}
