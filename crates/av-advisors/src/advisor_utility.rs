//! Unlike the original game, the detokenizer's data is the address of the advisor system's `Rc`,
//! resolved back through a thread-local registry.

// The shared header constants (`k_zero`/`k_one`, `kPercentage*`) come first, then these string statics in order. They are destroyed at exit in the original; in Rust they are constants.
pub const K_ND_TOKEN_CITY: &str = "nd_city";
/// Token name for the deal amount.
pub const K_ND_TOKEN_AMOUNT: &str = "nd_amount";
/// Token name for the deal cost.
pub const K_ND_TOKEN_COST: &str = "nd_cost";

/// The string statics above, in initialisation order.
pub const ADVISOR_UTILITY_STATICS: [&str; 3] = [K_ND_TOKEN_CITY, K_ND_TOKEN_AMOUNT, K_ND_TOKEN_COST];

use av_api::msg::{self, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_api::*;
use framework::message2::{MessageRef, MessageServer2Interface, TargetRef};

use crate::advice::{Advice, AdviceVirt};
use crate::advisor::{AdviceInfo, AdvisorBase};
use crate::advisor_system::TablePropertyReader;
use framework::cast::*;

/// The class ID of the advisor utility.
pub const CLSID_ADVISOR_UTILITY: u32 = 0xca2c_2a2f;
/// The class ID of the neighbor deal advice.
pub const CLSID_ADVICE_NEGHBOR_DEAL: u32 = 0x6a38_48db;
/// The interface ID for which the neighbor deal advice returns itself.
pub const IID_ADVICE_NEGHBOR_DEAL_SELF: u32 = av_iface::IID_ADVICE_NEGHBOR_DEAL;

/// Notifications are added in `init` and removed in `shutdown`, in that order.
pub const UTILITY_SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::UtilityStatus, msg::PowerStrikeOn, msg::PowerStrikeOff];
/// Occupant type of a building; a network occupant has type `0xc772_bf98`. Both are matched in `do_message`.
const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
const OCCUPANT_TYPE_NETWORK: u32 = 0xc772_bf98;
/// Neighbor-deal event IDs for message subtypes 3 through 6 of message `0xea41e48f`.
pub const DEAL_EVENTS: [u32; 4] = [0x3a38_3059, 0x0a38_3053, 0xaa38_3052, 0x4a38_3049];

pub use av_iface::AdviceNeghborDealInterface;

/// A neighbor deal: the advice base (`base`) plus the deal type (`deal_type`).
pub struct AdviceNeghborDeal {
    pub me: Weak<AdviceNeghborDeal>,
    pub base: Advice,
    /// The deal type.
    pub deal_type: Cell<i32>,
}

impl AdviceNeghborDeal {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<AdviceNeghborDeal>| {
            let v: Weak<dyn AdviceVirt> = me.clone();
            Self { me: me.clone(), base: Advice::with_vthis(v), deal_type: Cell::new(0) }
        })
    }

    /// Runs the base advice init, then reads the `nd_type` field at offset 0x140 from entry `index` of the "advices" table. If the table is invalid, returns false and the base init result is ignored. With a valid table, the base init result holds.
    pub fn init(&self, index: i32) -> bool {
        let ok = self.base.init(index);
        let sys = ctx().advisor_system();
        let lua = sys.get_scripting_context().expect("GetScriptingContext");
        let r = TablePropertyReader::new(lua, "advices", self.base.index());
        let res = if r.valid {
            self.deal_type.set(r.get_number_str("nd_type"));
            ok
        } else {
            false
        };
        drop(r);
        res
    }

    /// Forwards to the base shutdown.
    pub fn shutdown(&self) -> bool {
        self.base.shutdown()
    }

    /// Clones the base advice, then queries the copy for the neighbor-deal interface and copies this deal type onto it.
    pub fn clone_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        let n = self.base.clone_advice()?;
        let nd = n.as_neighbor_deal_advice().expect("a cloned neighbor-deal advice is one");
        nd.set_deal_type(self.get_deal_type());
        Some(n)
    }

    /// Writes version 2 as a u16, then the base advice, then the deal type. Returns true when the stream reports no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        self.base.write(s);
        s.set_sint32(self.deal_type.get());
        !s.get_error()
    }

    /// Returns false if the stored version is not 2.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut v = 0u16;
        s.get_uint16(&mut v);
        if v != 2 {
            return false;
        }
        self.base.read(s);
        let mut t = self.deal_type.get();
        s.get_sint32(&mut t);
        self.deal_type.set(t);
        !s.get_error()
    }

    /// Returns the deal type stored at offset 0x140.
    pub fn get_deal_type(&self) -> i32 {
        self.deal_type.get()
    }
    /// Sets the deal type stored at offset 0x140.
    pub fn set_deal_type(&self, t: i32) {
        self.deal_type.set(t);
    }
}

/// Only the base advice is dropped; there is no extra cleanup.
impl Drop for AdviceNeghborDeal {
    fn drop(&mut self) {}
}

impl AdviceNeghborDealInterface for AdviceNeghborDeal {
    fn get_deal_type(&self) -> i32 {
        AdviceNeghborDeal::get_deal_type(self)
    }
    fn set_deal_type(&self, t: i32) {
        AdviceNeghborDeal::set_deal_type(self, t);
    }
}

impl Object for AdviceNeghborDeal {
    // Returns `this` for the neighbor deal interface ID. Other IIDs are handled by the base advice's query.
    framework::interfaces! { AdviceNeghborDeal {
        dyn AdviceNeghborDealInterface,
        dyn Serializable,
        dyn AdviceInterface,
        dyn Object,
    } }
}

impl AdviceInterface for AdviceNeghborDeal {
    fn as_serializable(&self) -> Option<Rc<dyn Serializable>> {
        self.me.upgrade().map(|m| m as Rc<dyn Serializable>)
    }
    fn as_neighbor_deal_advice(&self) -> Option<Rc<dyn AdviceNeghborDealInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn AdviceNeghborDealInterface>)
    }
    fn init(&self, index: i32) -> bool {
        AdviceNeghborDeal::init(self, index)
    }
    fn shutdown(&self) -> bool {
        AdviceNeghborDeal::shutdown(self)
    }
    fn clone(&self) -> Option<Rc<dyn AdviceInterface>> {
        self.clone_advice()
    }
    fn get_mood(&self) -> i32 {
        AdviceInterface::get_mood(&self.base)
    }
    fn get_priority(&self) -> i32 {
        AdviceInterface::get_priority(&self.base)
    }
    fn get_trigger(&self) -> bool {
        AdviceInterface::get_trigger(&self.base)
    }
    fn get_trigger_string(&self) -> EngineString {
        AdviceInterface::get_trigger_string(&self.base)
    }
    fn get_guid(&self) -> i32 {
        AdviceInterface::get_guid(&self.base)
    }
    fn get_advisor_id(&self) -> i32 {
        AdviceInterface::get_advisor_id(&self.base)
    }
    fn set_advisor_id(&self, advisor_id: i32) {
        AdviceInterface::set_advisor_id(&self.base, advisor_id);
    }
    fn get_session_id(&self) -> i32 {
        AdviceInterface::get_session_id(&self.base)
    }
    fn set_flags(&self, flags: i32, enabled: bool) -> bool {
        AdviceInterface::set_flags(&self.base, flags, enabled)
    }
    fn check_flags(&self, flags: i32) -> bool {
        AdviceInterface::check_flags(&self.base, flags)
    }
    fn get_frequency_in_days(&self) -> i32 {
        AdviceInterface::get_frequency_in_days(&self.base)
    }
    fn get_time_out_in_days(&self) -> i32 {
        AdviceInterface::get_time_out_in_days(&self.base)
    }
    fn get_text_title(&self) -> EngineString {
        AdviceInterface::get_text_title(&self.base)
    }
    fn get_text_title_guid(&self) -> i32 {
        AdviceInterface::get_text_title_guid(&self.base)
    }
    fn get_text_message(&self) -> EngineString {
        AdviceInterface::get_text_message(&self.base)
    }
    fn get_text_message_guid(&self) -> i32 {
        AdviceInterface::get_text_message_guid(&self.base)
    }
    fn do_link(&self, link: &EngineString) -> bool {
        AdviceInterface::do_link(&self.base, link)
    }
    fn notify_global_effect_trigger_changed(&self) {
        AdviceInterface::notify_global_effect_trigger_changed(&self.base);
    }
    fn set_event_subject(&self, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        AdviceInterface::set_event_subject(&self.base, subject)
    }
    fn get_event_subject(&self) -> Option<Rc<dyn AdviceSubjectInterface>> {
        AdviceInterface::get_event_subject(&self.base)
    }
    fn get_event_id(&self) -> i32 {
        AdviceInterface::get_event_id(&self.base)
    }
    fn get_command_id(&self) -> i32 {
        AdviceInterface::get_command_id(&self.base)
    }
    fn update_text(&self) -> bool {
        AdviceInterface::update_text(&self.base)
    }
}

impl Serializable for AdviceNeghborDeal {
    fn write(&self, ostream: &dyn OStream) -> bool {
        AdviceNeghborDeal::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        AdviceNeghborDeal::read(self, istream)
    }
    framework::gzclsid! {
        return CLSID_ADVICE_NEGHBOR_DEAL
    }
}

impl AdviceVirt for AdviceNeghborDeal {
    fn advice(&self) -> &Advice {
        &self.base
    }
    framework::delegate! { to self.base;
        fn is_current(&self) -> bool;
        fn refresh_text(&self) -> bool;
    }
}

fn sys() -> Rc<dyn AdvisorSystemInterface> {
    ctx().advisor_system()
}

fn ms2() -> Rc<dyn MessageServer2Interface> {
    ctx().ms2()
}

thread_local! {
    static SUBJECT_FACTORY: RefCell<Option<crate::advisor_safety::SubjectFactory>> = const { RefCell::new(None) };
}

/// Sets the factory used to create this file's advice subjects. `None` falls back to `AdviceSubject::new`.
pub fn set_advice_subject_factory(f: Option<crate::advisor_safety::SubjectFactory>) {
    SUBJECT_FACTORY.with(|s| *s.borrow_mut() = f);
}

/// Um AdviceSubjectInterface novo (COM `GetClassObject` 0x6a26d049/0x6a26d050).
fn new_subject() -> Rc<dyn AdviceSubjectInterface> {
    match SUBJECT_FACTORY.with(|s| s.borrow().clone()) {
        Some(f) => f().expect("GetClassObject(0x6a26d049): the original does not test"),
        None => crate::advice_subject::gzcom_new_advice_subject(),
    }
}

/// The subject with the occupant, or the previous one (already released) if there
/// is no occupant.
fn occupant_subject(occ: Option<&Rc<dyn OccupantInterface>>, l56: &mut Option<Rc<dyn AdviceSubjectInterface>>) {
    *l56 = None;
    if let Some(o) = occ {
        let s = new_subject();
        let u = av_iface::occupant_handle(o.clone());
        s.set_object(Some(&u));
        *l56 = Some(s);
    }
}

thread_local! {
    /// The AdvisorSystemInterface registered in the detokenizer, by the address passed as `void*`.
    static DETOK_DATA: RefCell<Vec<Rc<dyn AdvisorSystemInterface>>> = const { RefCell::new(Vec::new()) };
}

fn detok_ptr(s: &Rc<dyn AdvisorSystemInterface>) -> *mut c_void {
    Rc::as_ptr(s).cast::<()>() as *mut c_void
}

/// Expands the token, which is matched in lowercase. The advisor system's context advice is queried for the neighbor-deal interface, and the event subject's neighbor deal is used. `city` gives the name of the city on the other side, `amount` gives the formatted amount, and `cost` gives the formatted money string of the cost.
pub fn g_neighbor_deal_advice_detokenizer_function(
    token: &EngineString,
    out: &mut EngineString,
    detok_context: *mut c_void,
) -> bool {
    let mut t = EngineString::from_str(&token.to_char()[..token.strlen()]);
    t.make_lower();
    let sys = DETOK_DATA.with(|d| d.borrow().iter().find(|s| detok_ptr(s) == detok_context).cloned());
    let Some(sys) = sys else { return false };
    let Some(adv) = sys.get_context_advice() else { return false };
    if adv.as_neighbor_deal_advice().is_none() {
        return false;
    }
    let Some(subj) = adv.get_event_subject() else { return false };
    if subj.get_object_a().is_none() {
        return false;
    }
    let obj = subj.get_object_a().expect("GetObject");
    let Some(deal) = framework::concrete_slot::role_of::<dyn NeighborDealInterface, _>(&obj) else { return false };
    if t.is_equal_str(K_ND_TOKEN_CITY, false) {
        match deal.get_city_on_other_side_of_connection() {
            Some(c) => {
                c.get_city_name(out);
                true
            }
            None => false,
        }
    } else if t.is_equal_str(K_ND_TOKEN_AMOUNT, false) {
        let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
        let mut s = String::new();
        lu.make_number_string(i64::from(deal.get_amount()), &mut s);
        *out = EngineString::from_str(&s);
        true
    } else if t.is_equal_str(K_ND_TOKEN_COST, false) {
        let cost = deal.get_cost();
        struct Lu(Rc<dyn av_win::controls::value_support::LanguageUtility>);
        impl ::av_lib::utility::LanguageUtilityMoney for Lu {
            fn make_money_string(&self, v: i64, out: &mut EngineString, sym: Option<&EngineString>) -> bool {
                let mut s = String::new();
                let r = self.0.make_money_string(v, &mut s, sym.map(av_iface::EngineString::to_char));
                *out = EngineString::from_str(&s);
                r
            }
        }
        let lu = Lu(av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)"));
        let svc = ::av_lib::utility::UtilityServices { language_utility: Some(&lu), ..Default::default() };
        ::av_lib::utility::format_money_string(cost, out, &svc);
        true
    } else {
        false
    }
}

/// The advisor utility: the advisor base, plus a flags word whose low byte holds the update
/// flags (1|2 occupants, 4 neighbor deals), and the registration made by Init.
pub struct AdvisorUtility {
    pub me: Weak<AdvisorUtility>,
    pub base: AdvisorBase,
    pub registered: Cell<bool>,
}

impl AdvisorUtility {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<AdvisorUtility>| Self {
            me: me.clone(),
            base: AdvisorBase::new(),
            registered: Cell::new(false),
        })
    }

    fn f144(&self) -> u8 {
        self.base.value_144.get().trunc::<u8>()
    }
    fn set_f144(&self, b: u8) {
        self.base.value_144.set((self.base.value_144.get() & !0xff) | i32::from(b));
    }
    fn target(&self) -> TargetRef {
        let me: Rc<AdvisorUtility> = self.me.upgrade().expect("this");
        me as TargetRef
    }

    /// `DoMessage` cases 0x99ef1142 / 0x99ef1143: `GetVoid1` (no null test); a building or network
    /// occupant marks `|= 3`, with `post_self_update(0`, 0) when nothing was pending.
    fn on_occupant_changed(&self, occupant: Option<Rc<dyn OccupantInterface>>) {
        let occ = occupant.expect("GetVoid1 null: the original crashes");
        if occ.get_type() == OCCUPANT_TYPE_BUILDING || occ.get_type() == OCCUPANT_TYPE_NETWORK {
            if self.f144() == 0 {
                self.base.post_self_update(self, 0, 0);
            }
            self.set_f144(self.f144() | 3);
        }
    }

    /// Only the base advisor is dropped.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    pub fn update_occupant_variables(&self) {
        let s = sys();
        let pw = ctx().power_sim();
        let pl = ctx().plumbing_sim();
        let po = ctx().pollution_sim();
        let mut l56: Option<Rc<dyn AdviceSubjectInterface>> = None;
        s.set_global_value("g_power_plant_count", f64::from(pw.get_power_plant_count()));
        for (name, ty) in [
            ("g_power_plant_count_coal", 1),
            ("g_power_plant_count_gas", 3),
            ("g_power_plant_count_oil", 6),
            ("g_power_plant_count_wind", 9),
            ("g_power_plant_count_solar", 7),
            ("g_power_plant_count_nuclear", 5),
            ("g_power_plant_count_waste", 8),
            ("g_power_plant_count_fusion", 2),
        ] {
            s.set_global_value(name, f64::from(pw.get_power_plant_count_by_type(PowerSimulator_PowerSourceType(ty))));
        }
        s.set_global_value("g_aged_power_plant_count", f64::from(pw.get_aged_power_plant_count()));
        s.set_global_value("g_power_pole_count", f64::from(pw.get_power_pole_count()));
        let mut l80: Option<Rc<dyn OccupantInterface>> = None;
        let mut l88: Option<Rc<dyn OccupantInterface>> = None;
        let mut l72 = Percentage(1.0);
        let mut l92 = 0i32;
        pw.find_power_plants(&mut l80, &mut l72, &mut l88, &mut l92);
        occupant_subject(l80.as_ref(), &mut l56);
        s.set_local_value("l_power_plant_funding_pl", f64::from(l72.0 * 100.0f32), l56.as_ref());
        occupant_subject(l88.as_ref(), &mut l56);
        s.set_local_value("l_power_plant_age_h", f64::from(l92), l56.as_ref());
        s.set_global_value("g_water_source_count", f64::from(pl.get_num_water_sources()));
        s.set_global_value("g_water_pipe_count", f64::from(pl.get_num_pipes()));
        s.set_global_value("g_water_distressed_pipe_count", f64::from(pl.get_num_distressed_pipes()));
        s.set_global_value("g_water_burst_pipe_count", f64::from(pl.get_num_burst_pipes()));
        s.set_global_value("g_watered_building_count", f64::from(pl.get_num_watered_buildings()));
        s.set_global_value("g_unwatered_building_count", f64::from(pl.get_num_unwatered_buildings()));
        s.set_global_value("g_water_pollution_pump_shutdown_count", f64::from(pl.get_num_polluted_water_sources()));
        l72 = Percentage(1.0);
        l92 = 0;
        l80 = None;
        l88 = None;
        pl.find_water_buildings(&mut l80, &mut l72, &mut l88, &mut l92);
        occupant_subject(l80.as_ref(), &mut l56);
        s.set_local_value("l_water_building_funding_pl", f64::from(l72.0 * 100.0f32), l56.as_ref());
        occupant_subject(l88.as_ref(), &mut l56);
        s.set_local_value("l_water_building_age_h", f64::from(l92), l56.as_ref());
        s.set_global_value("g_incinerator_count", f64::from(po.get_incinerator_count()));
        s.set_global_value("g_waste_to_energy_building_count", f64::from(po.get_waste_to_energy_building_count()));
        s.set_global_value("g_water_treatment_plant_count", f64::from(po.get_water_treatment_plant_count()));
        s.set_global_value("g_recycling_center_count", f64::from(po.get_recycling_center_count()));
        self.set_f144(self.f144() & 0xfc);
        drop((l80, l88, l56));
    }

    pub fn update_neighbor_deal_variables(&self) {
        let s = sys();
        let ns = ctx().neighbors_sim();
        let _ = ctx().sc4().get_region();
        let mut l72: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        for (ty, name) in [
            (1198784482u32, "g_nd_count_buy_water"),
            (1198784483, "g_nd_count_sell_water"),
            (1198784480, "g_nd_count_buy_power"),
            (1198784481, "g_nd_count_sell_power"),
            (1198784484, "g_nd_count_export_garbage"),
            (1198784485, "g_nd_count_import_garbage"),
        ] {
            l72.clear();
            ns.find_deals_of_type(NeighborsSimulator_DealType(ty), &mut l72);
            s.set_global_value(name, l72.len().to_f64_lossy());
        }
        let mut l96: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        ns.get_all_connections(&mut l96);
        let mut conn_flags = 0u32;
        // Reads and removes the last element on each iteration. The vector is kept in list order.
        while let Some(last) = l96.last() {
            let t = last.get_type().cast_unsigned();
            if t.wrapping_sub(1) >= 2 {
                if t == 5 {
                    conn_flags |= 1;
                } else if t == 4 {
                    conn_flags |= 2;
                }
            } else {
                conn_flags |= 4;
            }
            l96.pop();
            if conn_flags == 7 {
                break;
            }
        }
        s.set_global_value("g_nd_connection_present_water", f64::from(conn_flags & 1));
        s.set_global_value("g_nd_connection_present_power", f64::from(conn_flags >> 1 & 1));
        s.set_global_value("g_nd_connection_present_garbage", f64::from(conn_flags >> 2 & 1));
        l72.clear();
        ns.propose_deals(&mut l72, false);
        let (mut deal_flags_out, mut deal_flags_in) = (0u32, 0u32);
        // Likewise reads and removes the last element.
        while let Some(last) = l72.last() {
            match last.get_type() {
                1198784480 => deal_flags_out |= 2,
                1198784481 => deal_flags_in |= 2,
                1198784482 => deal_flags_out |= 1,
                1198784483 => deal_flags_in |= 1,
                1198784484 => deal_flags_out |= 4,
                1198784485 => deal_flags_in |= 4,
                _ => {}
            }
            l72.pop();
            if deal_flags_in == 7 || deal_flags_out == 7 {
                break;
            }
        }
        l72.clear();
        s.set_global_value("g_nd_can_buy_water", f64::from(deal_flags_out & 1));
        s.set_global_value("g_nd_can_buy_power", f64::from(deal_flags_out >> 1 & 1));
        s.set_global_value("g_nd_can_export_garbage", f64::from(deal_flags_out >> 2 & 1));
        s.set_global_value("g_nd_can_sell_water", f64::from(deal_flags_in & 1));
        s.set_global_value("g_nd_can_sell_power", f64::from(deal_flags_in >> 1 & 1));
        s.set_global_value("g_nd_can_import_garbage", f64::from(deal_flags_in >> 2 & 1));
        self.set_f144(self.f144() & 0xfb);
    }

    /// The three "worst tract" blocks of `update_variables`: a new subject with SetLocation(x, z) and the value
    /// (negative becomes 0).
    fn worst_tract(
        &self,
        s: &dyn AdvisorSystemInterface,
        name: &str,
        l56: &mut Option<Rc<dyn AdviceSubjectInterface>>,
        f: impl Fn(&mut i32, &mut i32, &mut i32),
    ) {
        *l56 = None;
        let subj = new_subject();
        let (mut x, mut z, mut v) = (0i32, 0i32, 0i32);
        f(&mut x, &mut z, &mut v);
        subj.set_location(x.to_f32_lossy(), z.to_f32_lossy());
        if v < 0 {
            v = 0;
        }
        *l56 = Some(subj);
        s.set_local_value(name, f64::from(v), l56.as_ref());
    }

    pub fn update_variables(&self) {
        let s = sys();
        let pw = ctx().power_sim();
        let pl = ctx().plumbing_sim();
        let po = ctx().pollution_sim();
        let _ = ctx().city().get_history_warehouse();
        let mut l56: Option<Rc<dyn AdviceSubjectInterface>> = None;
        let rc = ctx().sc4().get_regional_city().expect("GetRegionalCity");
        s.set_global_value("g_power_funding_p", f64::from(pw.get_funding_percent().0 * 100.0f32));
        s.set_global_value("g_power_production_capacity", f64::from(pw.get_monthly_production()));
        s.set_global_value("g_power_consumed", f64::from(pw.get_monthly_consumption()));
        s.set_global_value("g_power_imported", rc.get_imported(1));
        s.set_global_value("g_power_exported", rc.get_exported(1));
        s.set_global_value("g_overworked_power_plant_count", f64::from(pw.get_overworked_power_plant_count()));
        s.set_global_value("g_unpowered_building_count", f64::from(pw.get_unpowered_consumer_count()));
        s.set_global_value("g_power_strike", f64::from(u8::from(pw.is_on_strike())));
        s.set_global_value("g_power_strike_chance", f64::from(pw.get_chance_of_strike() * 100.0f32));
        let bs = ctx().budget_sim();
        let d = bs.get_department_budget((-1438640972i32).cast_unsigned()).expect("GetDepartmentBudget");
        s.set_global_value("g_water_funding_p", f64::from(d.get_funding_percentage().0 * 100.0f32));
        s.set_global_value("g_water_production_capacity", f64::from(pl.get_water_production_capacity()));
        s.set_global_value("g_water_consumed", f64::from(pl.get_water_consumed()));
        s.set_global_value("g_water_imported", rc.get_imported(2));
        s.set_global_value("g_water_exported", rc.get_exported(2));
        let d = bs.get_department_budget(1782753525).expect("GetDepartmentBudget");
        s.set_global_value("g_pollution_funding_p", f64::from(d.get_funding_percentage().0 * 100.0f32));
        s.set_global_value(
            "g_incinerator_capacity_daily",
            f64::from((po.get_monthly_incinerator_capacity().cast_unsigned()).wrapping_mul(30)),
        );
        s.set_global_value(
            "g_waste_to_energy_capacity_daily",
            f64::from((po.get_monthly_waste_to_energy_capacity().cast_unsigned()).wrapping_mul(30)),
        );
        s.set_global_value("g_recycling_center_effect_p", f64::from(po.get_recycling_center_effect().0 * 100.0f32));
        for (name, v) in [
            ("ga_air_pollution", po.get_average_air_value()),
            ("ga_water_pollution", po.get_average_water_value()),
            ("ga_garbage_pollution", po.get_average_garbage_value()),
        ] {
            // cvtsi2ss: the int goes through float before the double.
            s.set_global_value(name, if v < 0 { 0.0 } else { f64::from(v.to_f32_lossy()) });
        }
        s.set_global_value("g_uncollected_garbage", f64::from(po.get_total_garbage_uncollected()));
        let (mut l76, mut l72) = (0u32, 0u32);
        ctx().landfill_developer().get_landfill_usage(&mut l76, &mut l72);
        s.set_global_value("g_landfill_capacity", f64::from(l72));
        s.set_global_value("g_available_landfill_capacity", f64::from(l72.wrapping_sub(l76)));
        s.set_global_value("g_garbage_produced", po.get_garbage_produced_prev_month().cast_signed().to_f64_lossy());
        // Known quirk, kept as-is: the garbage imported and exported values are swapped. `g_garbage_imported` reads the exported amount, and `g_garbage_exported` reads the imported amount. The argument is the kind (1, 2 or 3) and the result is a double.
        s.set_global_value("g_garbage_imported", rc.get_exported(3));
        s.set_global_value("g_garbage_exported", rc.get_imported(3));
        s.set_global_value("g_garbage_recycled", po.get_garbage_recycled_prev_month().cast_signed().to_f64_lossy());
        s.set_global_value(
            "g_garbage_to_energy",
            po.get_garbage_converted_to_energy_prev_month().cast_signed().to_f64_lossy(),
        );
        s.set_global_value(
            "g_garbage_to_landfill",
            po.get_garbage_landfilled_prev_month().cast_signed().to_f64_lossy(),
        );
        self.worst_tract(&*s, "l_air_pollution_h", &mut l56, |a, b, c| po.get_worst_air_tract(a, b, c));
        self.worst_tract(&*s, "l_water_pollution_h", &mut l56, |a, b, c| po.get_worst_water_tract(a, b, c));
        self.worst_tract(&*s, "l_uncollected_garbage_h", &mut l56, |a, b, c| po.get_worst_garbage_tract(a, b, c));
        self.update_occupant_variables();
        self.update_neighbor_deal_variables();
        drop(l56);
    }

    pub fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::OccupantInserted(m) => self.on_occupant_changed(m.occupant),
            msg::OccupantRemoved(m) => self.on_occupant_changed(m.occupant),
            msg::UtilityStatus(m) => {
                if self.f144() == 0 {
                    self.base.post_self_update(self, 0, 0);
                }
                self.set_f144(self.f144() | 4);
                // Message kinds 3 through 6, checked as an unsigned range (`kind - 3 <= 3`), select the neighbor-deal events.
                let kind = m.status;
                if kind.wrapping_sub(3) <= 3 {
                    let subj = new_subject();
                    // The deal travels as the subject's bare object; it is recorded so the advice
                    // code finds the deal again from it.
                    let deal: Option<Rc<dyn Object>> = m.deal.as_ref().map(|d| {
                        framework::concrete_slot::publish_role(d);
                        d.clone() as Rc<dyn Object>
                    });
                    subj.set_object(deal.as_ref());
                    self.base.base.push_event(DEAL_EVENTS[(kind - 3) as usize].cast_signed(), Some(&subj));
                }
                return true;
            }
            msg::PowerStrikeOn(_) => {
                let s = sys();
                s.set_global_value("g_power_strike", 1.0);
                s.push_event(0xea31_a30a_u32.cast_signed(), None);
                return true;
            }
            msg::PowerStrikeOff(_) => {
                let s = sys();
                s.set_global_value("g_power_strike", f64::from(0.0f32));
                s.push_event(0x2a31_a30f, None);
                return true;
            }
            msg::AdvisorSelfUpdate(_) => {
                let mut pending = self.f144();
                if pending & 3 != 0 {
                    self.update_occupant_variables();
                    pending = self.f144();
                }
                if pending & 4 != 0 {
                    self.update_neighbor_deal_variables();
                }
            }
            _ => return self.base.do_message(self, msg),
        });
        self.base.do_message(self, msg);
        true
    }

    pub fn init(&self, index: i32) -> bool {
        if !self.base.init(self, index) {
            return false;
        }
        self.base.update_variables_pending.set(true);
        if self.registered.get() {
            return true;
        }
        UTILITY_SUBSCRIPTIONS.add(&*ms2(), &self.target());
        let rc = ctx().sc4().get_regional_city().expect("GetRegionalCity");
        rc.set_utility_advisor_name(&self.base.base.get_personal_name());
        let det = ctx().string_detokenizer();
        let as_ = ctx().city().get_advisor_system().expect("GetAdvisorSystem");
        let p = detok_ptr(&as_);
        DETOK_DATA.with(|d| d.borrow_mut().push(as_));
        det.add_unknown_token_replacement_method(g_neighbor_deal_advice_detokenizer_function, p, true);
        self.registered.set(true);
        true
    }

    pub fn shutdown(&self) -> bool {
        if self.registered.get() {
            UTILITY_SUBSCRIPTIONS.remove(&*ms2(), &self.target());
            let det = ctx().string_detokenizer();
            let as_ = ctx().city().get_advisor_system().expect("GetAdvisorSystem");
            let p = detok_ptr(&as_);
            det.add_unknown_token_replacement_method(g_neighbor_deal_advice_detokenizer_function, p, false);
            DETOK_DATA.with(|d| d.borrow_mut().retain(|s| detok_ptr(s) != p));
            self.registered.set(false);
        }
        self.base.shutdown(self)
    }

    /// Like the base version, but the four neighbor-deal events only match advices whose deal type equals the subject's deal type. If none match, it clones the last active advice of another object and adds the copy to the advice list, to the multimap keyed by event ID, and to the secondary list.
    pub fn simulate_day_events(&self) {
        let b = &self.base.base;
        let mut n = b.events.borrow().len();
        while n != 0 {
            let (ev, subj) = b.events.borrow().first().cloned().expect("pop_front of empty list");
            let is_deal = DEAL_EVENTS.contains(&(ev.cast_unsigned()));
            let range: Vec<i32> = b.event_map.borrow().iter().filter(|(k, _)| *k == ev).map(|(_, v)| *v).collect();
            let mut matched_advice: Option<Rc<dyn AdviceInterface>> = None;
            let mut deal_done = false;
            for idx in range {
                let idx = idx.wrap::<usize>();
                let a = b.advices.borrow()[idx].advice.clone().expect("cAdviceInfo without advice");
                if !is_deal {
                    if a.check_flags(2) {
                        let old = a.get_event_subject();
                        a.set_flags(16, true);
                        a.set_event_subject(subj.as_ref());
                        if !a.get_trigger() {
                            a.set_event_subject(old.as_ref());
                        }
                    } else {
                        b.advices.borrow_mut()[idx].activation_month = b.month_count();
                        if a.get_trigger() {
                            b.current.borrow_mut().insert(AdviceKey::new(a.clone()), idx.trunc::<i32>());
                            a.set_event_subject(subj.as_ref());
                            b.on_advice_activation(self, idx);
                        }
                    }
                } else if !deal_done {
                    let nd =
                        a.as_neighbor_deal_advice().expect("the advice of a deal advisor is a neighbor-deal advice");
                    nd.get_deal_type();
                    let Some(sj) = subj.as_ref() else { continue };
                    if sj.get_object_a().is_none() {
                        continue;
                    }
                    let obj = sj.get_object_a().expect("GetObject");
                    let Some(deal) = framework::concrete_slot::role_of::<dyn NeighborDealInterface, _>(&obj) else {
                        continue;
                    };
                    if deal.get_type() != nd.get_deal_type() {
                        continue;
                    }
                    if a.check_flags(2) {
                        let old = a.get_event_subject();
                        let same = match &old {
                            None => false,
                            Some(o) => {
                                let x = sj.get_object_a();
                                let y = o.get_object_a();
                                match (x, y) {
                                    (Some(x), Some(y)) => std::ptr::addr_eq(Rc::as_ptr(&x), Rc::as_ptr(&y)),
                                    (None, None) => true,
                                    _ => false,
                                }
                            }
                        };
                        if same {
                            a.set_flags(16, true);
                            a.set_event_subject(subj.as_ref());
                            deal_done = true;
                        } else {
                            matched_advice = Some(a.clone());
                        }
                    } else {
                        b.advices.borrow_mut()[idx].activation_month = b.month_count();
                        if a.get_trigger() {
                            b.advices.borrow_mut()[idx].activation_month = b.month_count();
                            b.current.borrow_mut().insert(AdviceKey::new(a.clone()), idx.trunc::<i32>());
                            a.set_event_subject(subj.as_ref());
                            b.on_advice_activation(self, idx);
                        }
                        deal_done = true;
                    }
                }
            }
            if is_deal
                && !deal_done
                && let Some(t) = &matched_advice
                && let Some(c) = AdviceInterface::clone(t.as_ref())
                && c.get_trigger()
                && c.as_neighbor_deal_advice().is_some()
            {
                // Fields at offsets 0x8 through 0x13 of the new advice record are not copied from the source buffer. Only the first word is used as output, and the field at 0x10 is overwritten immediately below. The remaining trailing fields are zeroed because the source holds no deterministic value for them.
                b.advices.borrow_mut().push(AdviceInfo {
                    advice: None,
                    next_allowed_day: 0,
                    expire_day: 0,
                    activation_month: 0,
                });
                let key = c.get_event_id();
                let pos = b.advices.borrow().len().trunc::<i32>() - 1;
                {
                    let mut m = b.event_map.borrow_mut();
                    let at = m.partition_point(|&(k, _)| k <= key);
                    m.insert(at, (key, pos));
                }
                let last = pos.wrap::<usize>();
                b.advices.borrow_mut()[last].advice = Some(c.clone());
                b.advices.borrow_mut()[last].activation_month = b.month_count();
                b.current.borrow_mut().insert(AdviceKey::new(c.clone()), pos);
                c.set_event_subject(subj.as_ref());
                b.on_advice_activation(self, last);
            }
            let e = b.events.borrow_mut().remove(0);
            drop(e);
            n -= 1;
        }
    }
}

impl crate::advisor::AdvisorClass for AdvisorUtility {
    /// Daily simulation hook, forwarded to the base advisor's day simulation.
    fn simulate_day(&self) {
        self.base.simulate_day(self);
    }
    /// Monthly simulation hook, forwarded to the base advisor's month simulation.
    fn simulate_month(&self) {
        self.base.simulate_month(self);
    }
    /// Runs the utility advisor's daily event simulation.
    fn simulate_day_events(&self) {
        AdvisorUtility::simulate_day_events(self);
    }
    /// Refreshes the utility advisor's cached variables.
    fn update_variables(&self) {
        AdvisorUtility::update_variables(self);
    }
}

impl framework::message2::MessageTarget2Interface for AdvisorUtility {
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorUtility::do_message(self, msg)
    }
}

impl AdvisorUtility {
    /// Returns this advisor's class identifier.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_ADVISOR_UTILITY
    }
}

// Exposes the base advisor's interfaces (the interface lookup, Serializable read/write, and AdvisorInterface), along with this class's Init/Shutdown and CLSID accessor.
crate::advisor::advisor_interfaces!(AdvisorUtility, base.base);

#[cfg(test)]
mod tests_update_variables;
#[cfg(test)]
mod tests_utility;
