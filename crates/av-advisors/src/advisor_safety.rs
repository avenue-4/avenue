//! Safety advisor (fire, police, crime, disasters). It embeds `AdvisorBase` and adds four extra bytes of state.
//! The advisor system instance is the shared `SL::spAdvisorSystem` object (see advice.rs). Subject creation goes through [`set_advice_subject_factory`] because the framework has no global service locator; by default it creates `AdviceSubject`.
//! `GetVoid1` of the 0x99ef1142/3 messages is read from the message's `Object`, as in `AdvisorBase`.

use av_api::msg::{self, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_api::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::advice_subject::AdviceSubject;
use crate::advisor::AdvisorBase;
use crate::advisors_helper::g_combine_guids;
use framework::cast::*;

/// Returns the safety advisor's class ID.
pub const CLSID_ADVISOR_SAFETY: u32 = 0xea19_e825;

/// Department ids passed to `get_department_budget`.
pub const DEPT_FIRE: u32 = 0x28f5_5a9f;
pub const DEPT_POLICE: u32 = 0xa296_3983;
/// History record id for the average crime value.
pub const HISTORY_CRIME: u32 = 0xaa66_2693;
/// Occupant type id for buildings.
const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Disaster ids from the disaster manager's `get_id`: the fire, the riot, and the id the riot test compares with.
const DISASTER_FIRE: i32 = 0x621c_da33;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
const DISASTER_RIOT: i32 = 0xca38_0b06_u32 as i32;
const DISASTER_RIOT_TEST: i32 = 0x4a13_32e8;

/// Message subscriptions: added in `init` and removed in `shutdown`, in this order.
pub const SAFETY_SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::PipeBurst,
    msg::PoliceBeginStrike,
    msg::PoliceEndStrike,
    msg::BeginJailbreak,
    msg::EndJailbreak,
    msg::ZooEscape,
    msg::FireBeginStrike,
    msg::FireEndStrike,
    msg::DisasterBegun,
    msg::DisasterEnded,
    msg::TrafficStrikeBegin,
    msg::TrafficStrikeEnd,
    msg::Msg077accd0,
    msg::HealthStrike,
    msg::PathBlocked,
    msg::PlantType5Destroyed,
];

/// What replaces `COM()->GetClassObject(0x6a26d049, 0x6a26d050, &p)`.
pub type SubjectFactory = Rc<dyn Fn() -> Option<Rc<dyn AdviceSubjectInterface>>>;

thread_local! {
    static SUBJECT_FACTORY: RefCell<Option<SubjectFactory>> = const { RefCell::new(None) };
}

/// Sets the advice subject factory (None: `AdviceSubject::new`).
pub fn set_advice_subject_factory(f: Option<SubjectFactory>) {
    SUBJECT_FACTORY.with(|s| *s.borrow_mut() = f);
}

fn new_subject() -> Rc<dyn AdviceSubjectInterface> {
    let f = SUBJECT_FACTORY.with(|s| s.borrow().clone());
    match f {
        Some(f) => f().expect("GetClassObject(0x6a26d049): the original does not test it"),
        None => AdviceSubject::new() as Rc<dyn AdviceSubjectInterface>,
    }
}

fn sys() -> Rc<dyn AdvisorSystemInterface> {
    ctx().advisor_system()
}

fn sl_ms2() -> Rc<dyn MessageServer2Interface> {
    ctx().ms2()
}

/// An occupant handed out as the bare object of an advice subject.
fn occupant_object(occ: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn Object>> {
    occ.map(|o| av_iface::occupant_handle(o.clone()))
}

/// The object in the message's unknown slot, as the sender put it.
fn msg_unknown(msg: &MessageRef) -> Option<Rc<dyn Object>> {
    msg.get_unknown()
}

/// Unsigned 64-bit to f32 conversion: the correctly rounded result, which is what Rust's `as` produces.
fn u64_f32(v: u64) -> f32 {
    v.to_f32_lossy()
}

/// AdvisorSafety (sizeof 0x150).
pub struct AdvisorSafety {
    pub base: AdvisorBase,
    /// Whether the notifications of Init have been subscribed.
    pub notifications_subscribed: Cell<bool>,
    /// Set when a fire disaster started (0xca1b1e64); cleared when disasters end (0xaa1b2002).
    pub fire_started: Cell<bool>,
    /// Whether a riot has started.
    pub riot_started: Cell<bool>,
    /// Whether a disaster event has already been pushed (also blocks the 0xea1f0dcd location
    /// event).
    pub disaster_event_pushed: Cell<bool>,
    me: Weak<AdvisorSafety>,
}

impl AdvisorSafety {
    /// The constructor builds the base advisor with `AdvisorBase::new()` and starts the four
    /// flags as false.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| AdvisorSafety {
            base: AdvisorBase::new(),
            notifications_subscribed: Cell::new(false),
            fire_started: Cell::new(false),
            riot_started: Cell::new(false),
            disaster_event_pushed: Cell::new(false),
            me: me.clone(),
        })
    }

    fn target_ref(&self) -> TargetRef {
        self.me.upgrade().expect("this") as TargetRef
    }

    /// Drop: restores the four vtables, then runs the base advisor's drop.
    /// The memory belongs to the Rc, so it is not freed here.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    /// Returns the safety advisor's class ID.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_ADVISOR_SAFETY
    }

    /// Initialises the base advisor and returns false if that fails.
    /// Marks the advisor as initialised. The first time, subscribes the message target to the 16 messages.
    pub fn init(&self, index: i32) -> bool {
        if !self.base.init(self, index) {
            return false;
        }
        self.base.update_variables_pending.set(true);
        if self.notifications_subscribed.get() {
            return true;
        }
        SAFETY_SUBSCRIPTIONS.add(&*sl_ms2(), &self.target_ref());
        self.notifications_subscribed.set(true);
        true
    }

    /// Unsubscribes the 16 messages if subscribed, then returns the base advisor's shutdown result.
    pub fn shutdown(&self) -> bool {
        if self.notifications_subscribed.get() {
            SAFETY_SUBSCRIPTIONS.remove(&*sl_ms2(), &self.target_ref());
            self.notifications_subscribed.set(false);
        }
        self.base.shutdown(self)
    }

    /// Scans the stations for two results: the one with the lowest funding (starting from 100.0, with NaN values never selected), and the first one whose lot has no road access.
    /// The road-access search continues until a match is found; a station without a lot leaves the result empty. The same loop runs for police stations.
    #[allow(clippy::type_complexity)]
    fn station_scan(
        list: &[Rc<dyn OccupantInterface>],
        funding: &dyn Fn(&Rc<dyn OccupantInterface>, &mut i32, &mut Percentage) -> bool,
    ) -> (f32, Option<Rc<dyn OccupantInterface>>, Option<Rc<dyn OccupantInterface>>) {
        let mut min = 100.0f32;
        let mut min_occ: Option<Rc<dyn OccupantInterface>> = None;
        let mut no_roads: Option<Rc<dyn OccupantInterface>> = None;
        let mut budget = 0i32; // -0x88(%rbp): written by the call, never read
        for occ in list {
            let mut pct = Percentage(0.0);
            funding(occ, &mut budget, &mut pct);
            if min > pct.0 {
                min = pct.0;
                min_occ = Some(occ.clone());
            }
            if no_roads.is_none() {
                let lots = ctx().lot_manager();
                no_roads = match lots.get_occupant_lot(Some(occ)) {
                    Some(lot) if !lot.has_road_access() => Some(occ.clone()),
                    _ => None,
                };
            }
        }
        (min, min_occ, no_roads)
    }

    /// Looks up the station's interface, then creates a new advice subject and sets its object.
    fn subject_for(occ: &Rc<dyn OccupantInterface>) -> Rc<dyn AdviceSubjectInterface> {
        let unk = av_iface::occupant_handle(occ.clone());
        let s = new_subject();
        s.set_object(Some(&unk));
        s
    }

    /// Updates the fire and police globals, then the worst-funded station (funding as value * 100) and the first station without road access (1 or 0), each with a subject on the station when there is one.
    pub fn update_occupant_variables(&self) {
        let s = sys();
        let budget = ctx().budget_sim();
        let fire = ctx().fire_protection_sim();
        let fp = budget.get_department_budget(DEPT_FIRE).expect("GetDepartmentBudget").get_funding_percentage();
        s.set_global_value("g_fire_funding_p", f64::from(fp.0 * 100.0f32));
        s.set_global_value("g_fire_station_count", f64::from(fire.get_fire_station_count().cast_unsigned()));
        let flam = ctx().flammability_sim();
        s.set_global_value("ga_flammability", f64::from(flam.get_average_flammability().trunc::<u8>()));
        s.set_global_value("ga_fire_coverage", f64::from(fire.get_average_coverage()));
        s.set_global_value("g_fire_coverage_p", f64::from(fire.get_percent_coverage().0 * 100.0f32));

        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        fire.get_fire_stations(&mut list);
        let (min, min_occ, no_roads) =
            Self::station_scan(&list, &|o, b, p| fire.get_station_funding(Some(o), Some(b), Some(p)));
        let occm = ctx().occupant_manager();
        occm.release_occupant_list(&mut list);
        let mut subj = min_occ.as_ref().map(Self::subject_for);
        s.set_local_value("l_fire_funding_p", f64::from(min * 100.0f32), subj.as_ref());
        subj = None;
        if let Some(o) = no_roads.as_ref() {
            subj = Some(Self::subject_for(o));
        }
        s.set_local_value("l_fire_station_no_roads", if no_roads.is_some() { 1.0 } else { 0.0 }, subj.as_ref());

        let police = ctx().police_sim();
        let pp = budget.get_department_budget(DEPT_POLICE).expect("GetDepartmentBudget").get_funding_percentage();
        s.set_global_value("g_police_funding_p", f64::from(pp.0 * 100.0f32));
        s.set_global_value("g_jail_capacity", f64::from(police.get_jail_capacity()));
        s.set_global_value("g_police_station_count", f64::from(police.get_police_station_count().cast_unsigned()));
        s.set_global_value("g_jail_count", f64::from(police.get_jail_count().cast_unsigned()));
        s.set_global_value("ga_police_coverage", f64::from(police.get_average_coverage()));
        s.set_global_value("g_police_coverage_p", f64::from(police.get_percent_coverage().0 * 100.0f32));

        let mut list2: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        police.get_police_stations(&mut list2);
        let (pmin, pmin_occ, pno_roads) =
            Self::station_scan(&list2, &|o, b, p| police.get_station_funding(Some(o), Some(b), Some(p)));
        occm.release_occupant_list(&mut list2);
        drop(subj.take());
        if let Some(o) = pmin_occ.as_ref() {
            subj = Some(Self::subject_for(o));
        }
        s.set_local_value("l_police_funding_p", f64::from(pmin * 100.0f32), subj.as_ref());
        subj = None;
        if let Some(o) = pno_roads.as_ref() {
            subj = Some(Self::subject_for(o));
        }
        s.set_local_value("l_police_no_roads", if pno_roads.is_some() { 1.0 } else { 0.0 }, subj.as_ref());
    }

    /// The hotspot block of `update_variables`: a new subject, the hotspot (value and cell; the
    /// locals keep the previous call's values) and SetLocation(x, z) as float (`cvtsi2ssl`).
    fn hotspot(
        v: &mut u8,
        x: &mut i32,
        z: &mut i32,
        get: &dyn Fn(&mut u8, &mut i32, &mut i32) -> bool,
    ) -> Rc<dyn AdviceSubjectInterface> {
        let subj = new_subject();
        get(v, x, z);
        subj.set_location((*x).to_f32_lossy(), (*z).to_f32_lossy());
        subj
    }

    /// Updates fire strike, population, flammability and crime hotspots, crime history, police and strike globals, then calls `update_occupant_variables`.
    pub fn update_variables(&self) {
        let s = sys();
        let budget = ctx().budget_sim();
        budget.get_department_budget(DEPT_FIRE); // The result is not used.
        let fire = ctx().fire_protection_sim();
        s.set_global_value("g_fire_strike_chance", f64::from(fire.get_chance_of_strike() * 100.0f32));
        let city = ctx().city();
        let res = city.get_residential_simulator().expect("GetResidentialSimulator");
        s.set_global_value("g_population", f64::from(res.get_population()));

        let (mut v, mut x, mut z) = (0u8, 0i32, 0i32);
        let flam = ctx().flammability_sim();
        let subj =
            Self::hotspot(&mut v, &mut x, &mut z, &|a, b, c| flam.get_flammability_hotspot(Some(a), Some(b), Some(c)));
        s.set_local_value("l_flammability_h", f64::from(v), Some(&subj));

        let crime = ctx().crime_sim();
        let avg = crime.get_average_crime().trunc::<u8>();
        s.set_global_value("ga_crime", f64::from(f32::from(avg)));
        ctx().history_warehouse().record_history_data(HISTORY_CRIME, i32::from(avg));
        drop(subj);
        let subj = Self::hotspot(&mut v, &mut x, &mut z, &|a, b, c| crime.get_crime_hotspot(Some(a), Some(b), Some(c)));
        s.set_local_value("l_crime_h", f64::from(v), Some(&subj));

        let police = ctx().police_sim();
        s.set_global_value("g_inmate_count", f64::from(police.get_jail_population()));
        s.set_global_value("g_criminal_count", f64::from(police.get_criminal_count()));
        s.set_global_value("g_crime_commited_count", f64::from(crime.get_monthly_crime_count().cast_unsigned()));
        s.set_global_value("g_arrest_count", f64::from(police.get_arrest_count()));
        s.set_global_value("g_police_strike_chance", f64::from(police.get_chance_of_strike() * 100.0f32));
        let res = ctx().residential_sim();
        s.set_global_value("g_school_strike_chance", f64::from(res.chance_of_school_strike() * 100.0f32));
        s.set_global_value("g_health_strike_chance", f64::from(res.chance_of_health_strike() * 100.0f32));
        self.update_occupant_variables();
        drop(subj);
    }

    /// New subject, SetObject(GetUnknown of the message, read after the subject), `PushEvent`.
    fn push_msg_object(s: &dyn AdvisorSystemInterface, event: u32, obj: Option<&Rc<dyn Object>>) {
        let subj = new_subject();
        subj.set_object(obj);
        s.push_event(event.cast_signed(), Some(&subj));
    }

    /// Handles an incoming message.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let s = sys();
        match_msg!(msg {
            msg::OccupantInserted(m) => self.on_building_changed(m.occupant, msg),
            msg::OccupantRemoved(m) => self.on_building_changed(m.occupant, msg),
            msg::TrafficStrikeBegin(_) => {
                s.set_global_value("g_transit_strike", 1.0);
                s.push_event(0x6924_7dc4, None);
            }
            msg::AdvisorSelfUpdate(_) => {
                if self.base.value_144.get() & 1 != 0 {
                    self.update_occupant_variables();
                }
                self.base.value_144.set(0);
                self.base.do_message(self, msg);
            }
            msg::Msg077accd0(_) => Self::civic_strike(&*s, msg, "g_school_strike", 0xea60_fabf, 0x2a60_fac7),
            msg::HealthStrike(_) => Self::civic_strike(&*s, msg, "g_health_strike", 0xaa60_faca, 0x2a60_facf),
            msg::BeginJailbreak(m) => return Self::jailbreak(&*s, occupant_object(m.jail.as_ref()), true),
            msg::EndJailbreak(m) => return Self::jailbreak(&*s, occupant_object(m.jail.as_ref()), false),
            msg::FireBeginStrike(m) => {
                s.set_global_value("g_fire_strike", 1.0);
                Self::push_msg_object(&*s, 0x0a31_a314, occupant_object(m.occupant.as_ref()).as_ref());
            }
            msg::PoliceBeginStrike(m) => {
                s.set_global_value("g_police_strike", 1.0);
                Self::push_msg_object(&*s, 0x6a31_a2fe, occupant_object(m.occupant.as_ref()).as_ref());
            }
            msg::PlantType5Destroyed(_) => Self::push_msg_object(&*s, 0xaa55_2f77, msg_unknown(msg).as_ref()),
            msg::ZooEscape(m) => {
                let Some(unk) = occupant_object(m.zoo.as_ref()) else { return true };
                let subj = new_subject();
                subj.set_object(Some(&unk));
                s.push_event(0x2a66_7fc3, Some(&subj));
            }
            msg::DisasterEnded(_) => self.disasters_ended(&*s),
            msg::PipeBurst(_) => {
                let subj = new_subject();
                let (x, z) = (u64_f32(msg.get_data(1)), u64_f32(msg.get_data(2)));
                subj.set_location(x, z);
                if !self.disaster_event_pushed.get() {
                    s.push_event(0x4a31_cf15, Some(&subj));
                }
            }
            msg::TrafficStrikeEnd(_) => {
                s.set_global_value("g_transit_strike", 0.0);
                s.push_event(0x6924_7dc5, None);
            }
            msg::FireEndStrike(_) => {
                s.set_global_value("g_fire_strike", 0.0);
                s.push_event(0x6a31_a319, None);
            }
            msg::PoliceEndStrike(_) => {
                s.set_global_value("g_police_strike", 0.0);
                s.push_event(0x8a31_a303_u32.cast_signed(), None);
            }
            msg::PathBlocked(m) => {
                if msg_unknown(msg).is_none() {
                    return true;
                }
                let ev = match m.dispatch_type {
                    1 if m.data2 >= 3 => 0xca3f_cef4_u32,
                    0 if m.data2 >= 3 => 0xca3f_cefa,
                    _ => return true,
                };
                s.push_event(ev.cast_signed(), None);
            }
            msg::DisasterBegun(_) => self.disaster_started(&*s, msg),
            _ => return self.base.do_message(self, msg),
        });
        true
    }

    /// Messages 0x99ef1142 and 0x99ef1143: the occupant is read from the message's `GetVoid1` as an `OccupantInterface`, without a null check.
    /// If it is a building and no self-update is pending, one is requested by setting the pending flag. Then delegates to the base handler.
    fn on_building_changed(&self, occupant: Option<Rc<dyn OccupantInterface>>, msg: &MessageRef) {
        let occ = occupant.expect("GetVoid1 null: the original crashes");
        if occ.get_type() == OCCUPANT_TYPE_BUILDING {
            if self.base.value_144.get() == 0 {
                self.base.post_self_update(self, 0, 0);
            }
            self.base.value_144.set(self.base.value_144.get() | 1);
        }
        self.base.do_message(self, msg);
    }

    /// `DoMessage` cases 0x077accd0 (school) / 0x077accd2 (health): the global from data2, and the
    /// event `on` with a subject holding the message's object when data2 is set, else `off`.
    fn civic_strike(s: &dyn AdvisorSystemInterface, msg: &MessageRef, name: &str, on: u32, off: u32) {
        let d2 = msg.get_data(2);
        s.set_global_value(name, if d2 != 0 { 1.0 } else { 0.0 });
        let subj = if d2 != 0 {
            let subj = new_subject();
            subj.set_object(msg_unknown(msg).as_ref());
            Some(subj)
        } else {
            None
        };
        s.push_event((if d2 != 0 { on } else { off }).cast_signed(), subj.as_ref());
    }

    /// `DoMessage` cases 0x2a614891 (`started`) / 0x2a614892: nothing without the jail (true);
    /// else `g_jailbreak` and the event 0xca616650 / 0x6a61665a with the jail as subject.
    fn jailbreak(s: &dyn AdvisorSystemInterface, jail: Option<Rc<dyn Object>>, started: bool) -> bool {
        let Some(jail) = jail else { return true };
        let subj = new_subject();
        s.set_global_value("g_jailbreak", if started { 1.0 } else { 0.0 });
        subj.set_object(Some(&jail));
        s.push_event(if started { 0xca61_6650_u32.cast_signed() } else { 0x6a61_665a }, Some(&subj));
        true
    }

    /// Handles message 0xaa1b2002: records the damage report from the disaster layer's cost block, updates the fire and riot ended globals, and fires event 0xaa31a2f7.
    fn disasters_ended(&self, s: &dyn AdvisorSystemInterface) {
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("GetDisasterLayer");
        {
            let c = layer.get_disaster_cost();
            s.set_global_value("g_disasters_in_progress", 0.0);
            s.set_global_value("g_disasters_damage_building_count", f64::from(c.count.cast_unsigned()));
            s.set_global_value("g_disasters_damage_cost", c.cost.to_f64_lossy());
            s.set_global_value(
                "g_disasters_police_dispatch_effectiveness",
                f64::from(c.police_dispatch_effectiveness * 100.0f32),
            );
            s.set_global_value(
                "g_disasters_fire_dispatch_effectiveness",
                f64::from(100.0f32 * c.fire_dispatch_effectiveness),
            );
        }
        if self.fire_started.get() {
            s.set_global_value("g_disasters_fire_ended", 1.0);
            s.set_global_value("g_disasters_fire_started", 0.0);
        }
        if self.riot_started.get() {
            s.set_global_value("g_disasters_riot_ended", 1.0);
            s.set_global_value("g_disasters_riot_started", 0.0);
        }
        self.fire_started.set(false);
        self.riot_started.set(false);
        s.push_event(0xaa31_a2f7_u32.cast_signed(), None);
        self.disaster_event_pushed.set(false);
    }

    /// The 0xca1b1e64 case of `DoMessage`: a disaster instance started.
    fn disaster_started(&self, s: &dyn AdvisorSystemInterface, msg: &MessageRef) {
        let unk = msg_unknown(msg); // AddRef'd until the end
        let inst = unk.as_ref().and_then(framework::concrete_slot::role_of::<dyn DisasterInstance, _>);
        if let Some(inst) = inst.as_ref() {
            s.set_global_value("g_disasters_in_progress", 1.0);
            let subj = new_subject();
            let id = inst.get_manager().expect("GetManager").get_id();
            let started = g_combine_guids(0xca1b_1e64_u32.cast_signed(), id);
            let (x, z) = (u64_f32(msg.get_data(2)), u64_f32(msg.get_data(3)));
            subj.set_location(x, z);
            s.set_global_value("g_disasters_fire_started", if id == DISASTER_FIRE { 1.0 } else { 0.0 });
            s.set_global_value("g_disasters_fire_ended", 0.0);
            let (riot_v, riot) = if id == DISASTER_FIRE {
                self.fire_started.set(true);
                let fi = inst.as_fire_instance().expect("cISC4DisasterInstanceFire: the original does not test it");
                s.set_global_value("g_disasters_fire_cause_arson", 0.0);
                s.set_global_value("g_disasters_fire_cause_effects", 0.0);
                s.set_global_value("g_disasters_fire_cause_flammability", 0.0);
                match fi.get_cause() {
                    2 => {
                        s.set_global_value("g_disasters_fire_cause_arson", 1.0);
                    }
                    5 => {
                        s.set_global_value("g_disasters_fire_cause_flammability", 1.0);
                    }
                    4 => {
                        s.set_global_value("g_disasters_fire_cause_effects", 1.0);
                        self.disaster_event_pushed.set(true);
                    }
                    1 | 3 => self.disaster_event_pushed.set(true),
                    _ => {}
                }
                (0.0, false)
            } else if id == DISASTER_RIOT {
                self.riot_started.set(true);
                (1.0, true)
            } else {
                (0.0, false)
            };
            s.set_global_value("g_disasters_riot_started", riot_v);
            s.set_global_value("g_disasters_riot_ended", 0.0);
            let pushed = self.disaster_event_pushed.get();
            // Evaluates to (id != riot test id) XOR riot.
            if ((id != DISASTER_RIOT_TEST) ^ riot) && id != DISASTER_FIRE && !pushed {
                self.disaster_event_pushed.set(true);
                s.push_event(g_combine_guids(0xcc32_98dc_u32.cast_signed(), id), Some(&subj));
            } else if pushed {
                s.push_event(g_combine_guids(0xcc32_98dc_u32.cast_signed(), id), Some(&subj));
            } else {
                s.push_event(started, Some(&subj));
            }
        }
        if !self.disaster_event_pushed.get() {
            s.push_event(0xca3c_0412_u32.cast_signed(), None);
        }
        drop(inst);
        drop(unk);
    }
}

impl crate::advisor::AdvisorClass for AdvisorSafety {
    /// Daily tick: delegates to the base advisor's `simulate_day`.
    fn simulate_day(&self) {
        self.base.simulate_day(self);
    }
    /// Monthly tick: delegates to the base advisor's `simulate_month`.
    fn simulate_month(&self) {
        self.base.simulate_month(self);
    }
    /// Exposed through the vtable as `update_variables`.
    fn update_variables(&self) {
        AdvisorSafety::update_variables(self);
    }
}

/// Message target entry: forwards to `do_message` via a non-virtual thunk.
impl MessageTarget2Interface for AdvisorSafety {
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorSafety::do_message(self, msg)
    }
}

// Interface query: exposes `Serializable` and `AdvisorInterface` the same way as the base advisor's interfaces.
crate::advisor::advisor_interfaces!(AdvisorSafety, base.base);
