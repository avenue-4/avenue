//! The city planning advisor: a port of the original game module (task R3-O2-01).
//!
//! Embeds `AdvisorBase` and adds the fields from `subscribed` onward. It is the
//! whole COM object: the advisor trait methods are the base's virtual calls on this object.
//!
//! Unlike the original game, the `ilist`s of `update_variables` are local `Vec`s.

use av_api::msg::{self, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_api::*;
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::advisor::{Advisor, AdvisorBase, AdvisorClass, AdvisorThis, OCCUPANT_TYPE_BUILDING};
use crate::thread_state::THREAD_STATE;

/// `COM_CreateAdviceSubject`'s CLSID, the class `update_variables` asks `GetClassObject` for
/// (`movl $0x6a26d049`, with the AdviceSubjectInterface IID 0x6a26d050).
const CLSID_ADVICE_SUBJECT: u32 = 0x6a26_d049;

/// Class ID for this advisor. It is also the interface ID that interface answers with the object itself.
pub const CLSID_ADVISOR_CITY_PLANNING: u32 = 0x2a5f_877d;

/// Parks department, whose budget `update_occupant_variables` reads.
pub const DEPT_PARKS: u32 = 0x8a42_60a6;
pub const DEPT_LANDMARKS: u32 = 0x8a41_6368;
/// Occupant group that `do_message` handles for parks.
pub const OCCUPANT_GROUP_PARK: u32 = 0x1006;
pub const OCCUPANT_GROUP_LANDMARK: u32 = 0x150a;

/// Message subscriptions added in `init` and removed in `shutdown`, in the same order.
pub const CITY_PLANNING_SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::AirportSmallFirst,
    msg::AirportSmallNext,
    msg::AirportMediumFirst,
    msg::AirportMediumNext,
    msg::AirportLargeFirst,
    msg::AirportLargeNext,
    msg::SeaportUpgrade,
    msg::SeaportNoWater,
];

/// AdvisorCityPlanning (sizeof 0x170).
pub struct AdvisorCityPlanning {
    pub base: AdvisorBase,
    me: Weak<AdvisorCityPlanning>,
    /// The eight Init messages this advisor listens for.
    pub subscribed: Cell<bool>,
    /// Buildings (0x278128a0 occupants inserted minus removed).
    pub building_count: Cell<i32>,
    /// Parks (group 0x1006).
    pub park_count: Cell<i32>,
    /// Recreation (also group 0x1006: the original tests the same group twice).
    pub recreation_count: Cell<i32>,
    /// A map of landmark instance to count (plus the size).
    pub landmarks: RefCell<BTreeMap<i32, i32>>,
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

fn advisor_system() -> Rc<dyn AdvisorSystemInterface> {
    ctx().advisor_system()
}

impl AdvisorCityPlanning {
    /// The constructor is inline in the factory (no symbol of its own): the base is constructed,
    ///     `subscribed` = 0, the
    /// counters zeroed and the map empty. Registers the object as the base's host.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me: &Weak<Self>| Self {
            base: AdvisorBase::new(),
            me: me.clone(),
            subscribed: Cell::new(false),
            building_count: Cell::new(0),
            park_count: Cell::new(0),
            recreation_count: Cell::new(0),
            landmarks: RefCell::new(BTreeMap::new()),
        });
        THREAD_STATE.with(|tls| tls.city_planning_advisors.publish(&rc));
        rc
    }

    /// The city planning advisor behind an advisor interface, read from this crate's typed slot.
    /// None when the advisor is not a city planning advisor this crate created.
    pub fn concrete(advisor: &Rc<dyn AdvisorInterface>) -> Option<Rc<Self>> {
        THREAD_STATE.with(|tls| tls.city_planning_advisors.get(advisor))
    }

    fn adv(&self) -> &Advisor {
        &self.base.base
    }

    fn target_ref(&self) -> TargetRef {
        self.me.upgrade().expect("this+0x20") as TargetRef
    }

    /// Publishes park budgets and landmark figures as percentages (multiplied by 100 as f32, then widened to f64), plus three counters.
    pub fn update_occupant_variables(&self) {
        let sys = advisor_system();
        let budget = ctx().budget_sim();
        let d = budget.get_department_budget(DEPT_PARKS).expect("GetDepartmentBudget");
        let p = d.get_funding_percentage();
        sys.set_global_value("g_parks_funding_p", f64::from(p.0 * 100.0f32));
        let d = budget.get_department_budget(DEPT_LANDMARKS).expect("GetDepartmentBudget");
        let p = d.get_funding_percentage();
        sys.set_global_value("g_landmarks_funding_p", f64::from(100.0f32 * p.0));
        sys.set_global_value("g_num_buildings", f64::from(self.building_count.get()));
        sys.set_global_value("g_num_parks", f64::from(self.park_count.get()));
        sys.set_global_value("g_num_recreation", f64::from(self.recreation_count.get()));
    }

    /// Publishes to the advisor system the mayor's rating, populations and demands, zones, neighbors, regional extrapolation, city size and water, then calls `update_occupant_variables`.
    /// Conversions: the rating goes from a signed char to f32 to f64; supply and demand floats are widened to f64; job counts from `get_jobs_by_sensus` (unsigned) to f64; list sizes (unsigned long) to f64.
    pub fn update_variables(&self) {
        let sys = advisor_system();
        let demand = ctx().demand_sim();
        let aura = ctx().aura_sim();
        let city = ctx().city();
        let g = |name: &str, v: f64| {
            sys.set_global_value(name, v);
        };

        // Reads the rating as a signed byte and widens it to f64 via f32.
        let rating = aura.get_mayor_rating().trunc::<i8>();
        g("ga_mayor_rating", f64::from(f32::from(rating)));

        let mut subject: Option<Rc<dyn AdviceSubjectInterface>> = None;
        let mut pt = GridPoint::<i32>::default();
        for (hi, name) in [(false, "l_mayor_rating_l"), (true, "l_mayor_rating_h")] {
            let r = (if hi { aura.get_max_mayor_rating(&mut pt) } else { aura.get_min_mayor_rating(&mut pt) })
                .trunc::<i8>();
            // Drops the previously held subject before fetching the class object.
            drop(subject.take());
            // COM()->GetClassObject(0x6a26d049, 0x6a26d050, &p)
            subject = ctx().create::<dyn AdviceSubjectInterface>(CLSID_ADVICE_SUBJECT);
            let sj = subject.as_ref().unwrap();
            sj.set_location(pt.x.to_f32_lossy(), pt.y.to_f32_lossy());
            sys.set_local_value(name, f64::from(i32::from(r).to_f32_lossy()), Some(sj));
        }

        let dm = |kind: u32, region: u32| demand.get_demand(kind, region).expect("GetDemand");
        let supply = |kind: u32, region: u32| dm(kind, region).query_supply_value();

        for (region, names) in [
            (0u32, ["g_city_r_population", "g_city_c_population", "g_city_i_population", "g_city_rci_population"]),
            (
                0x20000,
                ["g_region_r_population", "g_region_c_population", "g_region_i_population", "g_region_rci_population"],
            ),
        ] {
            let r = f64::from(supply(0x1001, region));
            let c = f64::from(supply(0x3001, region));
            let i = f64::from(supply(0x4001, region));
            g(names[0], r);
            g(names[1], c);
            g(names[2], i);
            g(names[3], r + c + i);
            if region != 0 {
                break;
            }
            g("g_city_r1_population", f64::from(supply(0x1011, 0)));
            g("g_city_r2_population", f64::from(supply(0x1021, 0)));
            g("g_city_r3_population", f64::from(supply(0x1031, 0)));
            for (kind, name) in [
                (0x4101u32, "g_city_ir_population"),
                (0x4201, "g_city_id_population"),
                (0x4301, "g_city_im_population"),
                (0x4401, "g_city_iht_population"),
                (0x3331, "g_city_co3_population"),
                (0x3321, "g_city_co2_population"),
                (0x3111, "g_city_cs1_population"),
                (0x3121, "g_city_cs2_population"),
                (0x3131, "g_city_cs3_population"),
            ] {
                // Zero-extends the unsigned job count and converts it to f64.
                g(name, f64::from(demand.get_jobs_by_sensus(kind).trunc::<u32>()));
            }
        }
        g("g_city_workforce_population", f64::from(supply(0x2100, 0)));
        g("g_region_workforce_population", f64::from(supply(0x2100, 0x20000)));
        for (kind, name) in [
            (0x1010u32, "g_r1_demand"),
            (0x1020, "g_r2_demand"),
            (0x1030, "g_r3_demand"),
            (0x3320, "g_co2_demand"),
            (0x3330, "g_co3_demand"),
        ] {
            g(name, f64::from(dm(kind, 0x20000).query_demand_value()));
        }
        for (kind, name) in [
            (0x1010u32, "g_r1_active_demand"),
            (0x1020, "g_r2_active_demand"),
            (0x1030, "g_r3_active_demand"),
            (0x3320, "g_co2_active_demand"),
            (0x3330, "g_co3_active_demand"),
            (0x4200, "g_id_active_demand"),
            (0x4300, "g_im_active_demand"),
            (0x4400, "g_iht_active_demand"),
        ] {
            g(name, f64::from(dm(kind, 0x20000).query_active_demand_value()));
        }
        g("g_workforce_demand", f64::from(dm(0x2000, 0x20000).query_demand_value()));
        g("g_workforce_active_demand", f64::from(dm(0x2000, 0x20000).query_active_demand_value()));
        for (kind, name) in [
            (0x4200u32, "g_current_id_cap"),
            (0x4300, "g_current_im_cap"),
            (0x4400, "g_current_iht_cap"),
            (0x3320, "g_current_co2_cap"),
            (0x3330, "g_current_co3_cap"),
            (0x1010, "g_current_r1_cap"),
            (0x1020, "g_current_r2_cap"),
            (0x1030, "g_current_r3_cap"),
        ] {
            g(name, f64::from(dm(kind, 0x20000).get_demand_cap().0 * 100.0f32));
        }
        g("g_tax_rate_neutral", f64::from(demand.get_neutral_tax_rate()));

        let zm = ctx().zone_manager();
        for (zone, name) in [
            (1, "g_num_rzone_ld_tiles"),
            (2, "g_num_rzone_md_tiles"),
            (3, "g_num_rzone_hd_tiles"),
            (4, "g_num_czone_ld_tiles"),
            (5, "g_num_czone_md_tiles"),
            (6, "g_num_czone_hd_tiles"),
            (7, "g_num_izone_r_tiles"),
            (8, "g_num_izone_l_tiles"),
            (9, "g_num_izone_h_tiles"),
        ] {
            g(name, f64::from(zm.get_zone_count(zone)));
        }

        let ns = ctx().neighbors_sim();
        let mut conns: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        for (ty, name) in [(1u32, "g_num_rail_neighbors"), (2, "g_num_road_neighbors"), (8, "g_num_avenue_neighbors")] {
            conns.clear();
            ns.get_connections_of_type(NeighborsSimulator_ConnectionType(ty), &mut conns);
            g(name, (conns.len() as u64).to_f64_lossy());
        }
        let mut cities: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        ns.get_connected_cities(&mut cities, false);
        g("g_num_cities_connected", (cities.len() as u64).to_f64_lossy());
        cities.clear();
        ns.get_adjacent_cities(&mut cities, false);
        g("g_num_cities_adjacent", (cities.len() as u64).to_f64_lossy());
        cities.clear();
        ns.get_all_connected_cities(&mut cities, false);
        g("g_num_cities_connected_indirectly", (cities.len() as u64).to_f64_lossy());

        let sea = city.get_seaport_developer().expect("GetSeaportDeveloper").city_has_sea();
        g("g_city_has_sea", f64::from(u8::from(sea)));

        let rc = ctx().sc4().get_regional_city().expect("GetRegionalCity");
        // get_extrapolated_population and then get_population_by_type; sums in int.
        let ex = |kind: u32| -> i32 {
            let e = rc.get_extrapolated_population(kind);
            let p = rc.get_population_by_type(kind);
            e.wrapping_sub(p)
        };
        let r1 = ex(0x1010);
        g("g_r1_demand_extrap", f64::from(r1));
        let r2 = ex(0x1020);
        g("g_r2_demand_extrap", f64::from(r2));
        let r3 = ex(0x1030);
        g("g_r3_demand_extrap", f64::from(r3));
        g("g_r_demand_extrap", f64::from(r2.wrapping_add(r1).wrapping_add(r3)));
        let cs1 = ex(0x3110);
        g("g_cs1_demand_extrap", f64::from(cs1));
        let cs2 = ex(0x3120);
        g("g_cs2_demand_extrap", f64::from(cs2));
        let cs3 = ex(0x3130);
        g("g_cs3_demand_extrap", f64::from(cs3));
        let co2 = ex(0x3320);
        g("g_co2_demand_extrap", f64::from(co2));
        let co3 = ex(0x3330);
        g("g_co3_demand_extrap", f64::from(co3));
        g("g_c_demand_extrap", f64::from(cs3.wrapping_add(cs2.wrapping_add(cs1)).wrapping_add(co2).wrapping_add(co3)));
        let ir = ex(0x4100);
        g("g_ir_demand_extrap", f64::from(ir));
        let id = ex(0x4200);
        g("g_id_demand_extrap", f64::from(id));
        let im = ex(0x4300);
        g("g_im_demand_extrap", f64::from(im));
        let ih = ex(0x4400);
        g("g_ih_demand_extrap", f64::from(ih));
        g("g_i_demand_extrap", f64::from(id.wrapping_add(ir).wrapping_add(im).wrapping_add(ih)));

        let sx = city.size_x();
        let sz = city.size_z();
        g("g_city_tile_size", f64::from(sx * sz));
        let water = ctx().terrain().number_of_water_vertices();
        g("g_water_tile_count", f64::from(water));
        self.update_occupant_variables();
        drop(subject);
    }

    /// Occupant inserted/removed messages. A non-building occupant returns true without calling the base.
    /// For a building, the park group (0x1006) is tracked, and group 0x150a is checked: the occupant is cast to the building-occupant interface, its development simulator is checked, and its building key (from its building type) keys the instance map. Insertion creates the entry with 0 and adds 1; removal subtracts 1 only if the entry exists.
    /// If no update is pending, `post_self_update(0, 0)` is called and the pending flag is set.
    /// The occupant-update message calls `update_occupant_variables` when an update is pending, then clears the flag.
    /// Other messages go to the base `do_message`.
    /// Insertion and removal messages end by calling the base `do_message` and returning true.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let handled = match_msg!(msg {
            msg::OccupantInserted(m) => self.on_building_changed(m.occupant, 1),
            msg::OccupantRemoved(m) => self.on_building_changed(m.occupant, -1),
            msg::AdvisorSelfUpdate(_) => {
                if self.base.value_144.get() & 1 != 0 {
                    self.update_occupant_variables();
                }
                self.base.value_144.set(0);
                true
            }
            _ => return self.base.do_message(self, msg),
        });
        if handled {
            self.base.do_message(self, msg);
        }
        true
    }

    /// `DoMessage` cases 0x99ef1142 (`delta` 1) / 0x99ef1143 (-1); false for an occupant that is
    /// not a building (`DoMessage` answers true without the base).
    fn on_building_changed(&self, occupant: Option<Rc<dyn OccupantInterface>>, delta: i32) -> bool {
        {
            let occ = occupant.expect("GetVoid1 null: the original crashes");
            if occ.get_type() != OCCUPANT_TYPE_BUILDING {
                return false;
            }
            self.building_count.set(self.building_count.get().wrapping_add(delta));
            if occ.is_occupant_group(OCCUPANT_GROUP_PARK) {
                self.park_count.set(self.park_count.get().wrapping_add(delta));
            }
            if occ.is_occupant_group(OCCUPANT_GROUP_PARK) {
                self.recreation_count.set(self.recreation_count.get().wrapping_add(delta));
            }
            if occ.is_occupant_group(OCCUPANT_GROUP_LANDMARK) {
                let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                if let Some(bo) = occ.as_building_occupant()
                    && let Some(sim) = ctx().try_building_development_sim()
                {
                    let ty = bo.get_building_type();
                    if sim.get_building_key_from_type(ty.cast_unsigned(), &mut key) {
                        let k = key.instance_id.cast_signed();
                        let mut m = self.landmarks.borrow_mut();
                        if delta < 0 {
                            if let Some(v) = m.get_mut(&k) {
                                *v = v.wrapping_add(-1);
                            }
                        } else {
                            let v = m.entry(k).or_insert(0);
                            *v = v.wrapping_add(1);
                        }
                    }
                }
            }
            if self.base.value_144.get() == 0 {
                self.base.post_self_update(self, 0, 0);
            }
            self.base.value_144.set(self.base.value_144.get() | 1);
        }
        true
    }

    /// Returns the landmark count stored for the id, or 0 if there is none.
    pub fn get_landmark_count(&self, id: i32) -> i32 {
        self.landmarks.borrow().get(&id).copied().unwrap_or(0)
    }

    /// True if the id has an entry in the landmark map, even when its count is 0.
    pub fn has_landmark(&self, id: i32) -> bool {
        self.landmarks.borrow().contains_key(&id)
    }

    /// Initialises the base advisor and returns false if that fails. Sets an internal flag. On first init, subscribes to the eight messages.
    pub fn init(&self, index: i32) -> bool {
        if !self.base.init(self, index) {
            return false;
        }
        self.base.update_variables_pending.set(true);
        if self.subscribed.get() {
            return true;
        }
        self.subscribed.set(true);
        let ms2 = sl_ms2().expect("SL::spMS2");
        CITY_PLANNING_SUBSCRIPTIONS.add(&*ms2, &self.target_ref());
        true
    }

    /// Unsubscribes the eight messages if subscribed, then runs the base shutdown.
    pub fn shutdown(&self) -> bool {
        if self.subscribed.get() {
            self.subscribed.set(false);
            let ms2 = sl_ms2().expect("SL::spMS2");
            CITY_PLANNING_SUBSCRIPTIONS.remove(&*ms2, &self.target_ref());
        }
        self.base.shutdown(self)
    }

    /// Writes version 3 as a 16-bit value, then the base advisor data. If that succeeded, writes the three counters, the map's size, and each (key, value) pair in order. Returns true when the stream has no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        if self.adv().write(s) {
            s.set_sint32(self.building_count.get());
            s.set_sint32(self.park_count.get());
            s.set_sint32(self.recreation_count.get());
            let m = self.landmarks.borrow();
            s.set_sint32(m.len().trunc::<i32>());
            for (&k, &v) in m.iter() {
                s.set_sint32(k);
                s.set_sint32(v);
            }
        }
        !s.get_error()
    }

    /// Reads the version as a 16-bit value, then the base advisor data. If that succeeded, reads the three counters. For version 3 or later, clears the map and reads the count and pairs. Each pair is zeroed first and inserted only if its key is absent. Returns true when the stream has no error.
    /// The count starts at 0 rather than being left uninitialised.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver: u16 = 0;
        s.get_uint16(&mut ver);
        if self.adv().read(s) {
            for f in [&self.building_count, &self.park_count, &self.recreation_count] {
                let mut v = f.get();
                s.get_sint32(&mut v);
                f.set(v);
            }
            if ver >= 3 {
                self.landmarks.borrow_mut().clear();
                let mut n: i32 = 0;
                s.get_sint32(&mut n);
                let mut n = n.cast_unsigned();
                while n != 0 {
                    n -= 1;
                    let mut k: i32 = 0;
                    let mut v: i32 = 0;
                    s.get_sint32(&mut k);
                    s.get_sint32(&mut v);
                    self.landmarks.borrow_mut().entry(k).or_insert(v);
                }
            }
        }
        !s.get_error()
    }
}

impl Drop for AdvisorCityPlanning {
    /// Destroys the map and runs the base teardown. The memory itself is owned by the `Rc`.
    fn drop(&mut self) {
        self.landmarks.borrow_mut().clear();
        self.base.drop_d2();
    }
}

impl Object for AdvisorCityPlanning {
    // interface answers this advisor's class ID with the object itself, and otherwise defers to the base advisor. `AddRef` and `Release` use the default reference counting with no side effects.
    framework::interfaces! { AdvisorCityPlanning {
        struct AdvisorCityPlanning,
        dyn framework::message2::MessageTarget2Interface,
        dyn Serializable,
        dyn AdvisorInterface,
        dyn Object,
    } }
}

/// The concrete face 0x2a5f877d (the C pattern of ARCHITECTURE.md "Type-safe seams"): the IID
/// interface answers with `this` as the class.
impl framework::object::InterfaceId for AdvisorCityPlanning {
    const IID: u32 = CLSID_ADVISOR_CITY_PLANNING;
}
framework::role_slot!(AdvisorCityPlanning);

impl AdvisorThis for AdvisorCityPlanning {
    fn advisor_base(&self) -> &Advisor {
        self.adv()
    }
    fn as_advisor_class(&self) -> &dyn AdvisorClass {
        self
    }
    fn this_unknown(&self) -> Option<Rc<dyn Object>> {
        self.me.upgrade().map(|r| r as Rc<dyn Object>)
    }
    fn this_advisor(&self) -> Option<Rc<dyn AdvisorInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn AdvisorInterface>)
    }
    fn this_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }
}

impl Serializable for AdvisorCityPlanning {
    fn write(&self, s: &dyn OStream) -> bool {
        AdvisorCityPlanning::write(self, s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        AdvisorCityPlanning::read(self, s)
    }
    framework::gzclsid! {
        return CLSID_ADVISOR_CITY_PLANNING
    }
}

impl MessageTarget2Interface for AdvisorCityPlanning {
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorCityPlanning::do_message(self, msg)
    }
}

impl AdvisorClass for AdvisorCityPlanning {
    /// Daily simulation step, inherited from the base advisor.
    fn simulate_day(&self) {
        self.base.simulate_day(self);
    }
    /// Monthly simulation step, inherited from the base advisor.
    fn simulate_month(&self) {
        self.base.simulate_month(self);
    }
    /// Variable refresh hook; see `update_variables`.
    fn update_variables(&self) {
        AdvisorCityPlanning::update_variables(self);
    }
}

/// Implements `AdvisorInterface`: Init and Shutdown of this class, the rest from the base advisor.
impl AdvisorInterface for AdvisorCityPlanning {
    fn init(&self, index: i32) -> bool {
        AdvisorCityPlanning::init(self, index)
    }
    fn shutdown(&self) -> bool {
        AdvisorCityPlanning::shutdown(self)
    }
    framework::delegate! { to self.adv();
        fn get_id(&self) -> i32;
        fn get_name(&self) -> EngineString;
        fn set_name(&self, s: &EngineString);
        fn get_personal_name(&self) -> EngineString;
        fn set_personal_name(&self, s: &EngineString);
        fn get_current_advices(&self) -> CurrentAdvices;
    }
    fn get_current_advices_nonconst(&self) -> CurrentAdvices {
        self.adv().get_current_advices()
    }
    framework::delegate! { to self.adv();
        fn get_advice_by_guid(&self, guid: i32) -> Option<Rc<dyn AdviceInterface>>;
        fn get_advice_by_session_id(&self, id: i32) -> Option<Rc<dyn AdviceInterface>>;
        fn get_head_anim_count(&self, male: bool) -> usize;
        fn set_head_anim(&self, male: bool, index: i32) -> bool;
        fn get_head_anim_id(&self, field: i32) -> i32;
        fn push_event(&self, id: i32, s: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool;
        fn command_would_trigger(&self, cmd: u32) -> bool;
        fn retire_advice(&self, a: Option<&Rc<dyn AdviceInterface>>) -> bool;
    }
    /// Generic simulation entry point, inherited from the base advisor.
    fn simulate(&self, kind: i32) -> bool {
        self.adv().simulate(self, kind)
    }
}

#[cfg(test)]
mod tests_rating_variables;
