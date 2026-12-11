//! Transport advisor: publishes traffic simulator statistics (`TrafficStats`), seaport statistics and neighbor connection statistics to the advisor system, and counts car zots in a set of pointers.
//! Occupant messages carry their object in the message's `Object`, read via `GetVoid1`.

use av_api::msg::{self, MessageId, MessageServer2Ext as _, match_msg};
use av_api::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};

use av_api::*;
use framework::cast::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::advisor::{AdvisorBase, OCCUPANT_TYPE_BUILDING};

/// Returns the advisor's class ID.
pub const CLSID_ADVISOR_TRAFFIC: u32 = 0x4a3a_d3e1;
/// The car-zot message (`DoMessage` `cmpl $0x4c04de69`, Init/Shutdown `AddNotification`).
pub const MSG_CAR_ZOT: u32 = <msg::ZotRoadAccess as MessageId>::ID;
/// `GetType` of the network occupant (`DoMessage` `cmpl $0xc772bf98`).
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772_bf98;
/// Estrada, avenida and trilho neighbor connections count as roads (`CONN_ROAD`).
const CONN_ROAD: u32 = 2;
const CONN_AVENUE: u32 = 8;
const CONN_RAIL: u32 = 1;

/// The traffic advisor: the base advisor, plus the set of living car zots and
/// the car zot subscription flag.
pub struct AdvisorTraffic {
    me: Weak<AdvisorTraffic>,
    pub base: AdvisorBase,
    /// The living car zots, keyed by object address; the count is kept alongside the set.
    pub car_zots: RefCell<BTreeSet<usize>>,
    /// Whether the car zot notification 0x4c04de69 is subscribed.
    pub car_zot_subscribed: Cell<bool>,
}

impl AdvisorTraffic {
    /// Creates the base advisor and an empty set, with `car_zot_subscribed` starting false.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self {
            me: me.clone(),
            base: AdvisorBase::new(),
            car_zots: RefCell::new(BTreeSet::new()),
            car_zot_subscribed: Cell::new(false),
        })
    }

    fn target_ref(&self) -> TargetRef {
        let me: Rc<dyn MessageTarget2Interface> = self.me.upgrade().expect("this+0x20");
        me
    }

    /// Returns the class ID.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_ADVISOR_TRAFFIC
    }

    /// Recomputes occupant counts: stations and tiles (as u16), seaports by size and stage, and the seaport trip volume (as u32).
    pub fn update_occupant_variables(&self) {
        let city = ctx().city();
        let sys = ctx().advisor_system();
        let st = traffic_stats();
        let g = |n: &str, v: f64| {
            sys.set_global_value(n, v);
        };
        let s = &st.station_stats;
        g("g_monorail_station_count", f64::from(s[4].station_count));
        g("g_elevated_station_count", f64::from(s[3].station_count));
        g("g_bus_station_count", f64::from(s[0].station_count));
        g("g_train_station_count", f64::from(s[1].station_count));
        g("g_subway_station_count", f64::from(s[2].station_count));
        g("g_elevated_station_count", f64::from(s[3].station_count));
        g("g_train_freight_depot_count", f64::from(s[5].station_count));
        g("g_num_rapidtransit_transitions", f64::from(s[6].station_count));
        g("g_pothole_count", f64::from(st.potholes));
        let t = |i: usize| st.tile_count(i);
        g("g_road_tile_count", f64::from(t(0)));
        g("g_rail_tile_count", f64::from(t(1)));
        g("g_subway_tile_count", f64::from(t(7)));
        g("g_highway_tile_count", f64::from(t(2)));
        g("g_street_tile_count", f64::from(t(3)));
        g("g_avenue_tile_count", f64::from(t(6)));
        g("g_elevated_rail_tile_count", f64::from(t(8)));
        g("g_monorail_tile_count", f64::from(t(9)));
        g("g_dirtroad_tile_count", f64::from(t(11)));
        g("g_groundhighway_tile_count", f64::from(t(12)));

        let air = city
            .get_airport_developer()
            .expect("GetAirportDeveloper")
            .as_port_developer()
            .expect("AsISC4PortDeveloper");
        for (n, a, b) in [
            ("g_airport_count", 14, 31),
            ("g_medium_airport_count", 4, 31),
            ("g_small_airport_count", 2, 31),
            ("g_large_airport_count", 8, 31),
            ("g_medium_airport_s1_count", 4, 1),
            ("g_small_airport_s1_count", 2, 1),
            ("g_large_airport_s1_count", 8, 1),
            ("g_medium_airport_s2_count", 4, 2),
            ("g_small_airport_s2_count", 2, 2),
            ("g_large_airport_s2_count", 8, 2),
            ("g_medium_airport_s3_count", 4, 4),
            ("g_small_airport_s3_count", 2, 4),
            ("g_large_airport_s3_count", 8, 4),
        ] {
            g(n, f64::from(air.get_num_ports(a, b)));
        }
        let sea = city
            .get_seaport_developer()
            .expect("GetSeaportDeveloper")
            .as_port_developer()
            .expect("AsISC4PortDeveloper");
        for (n, a, b) in [
            ("g_seaport_count", 14, 31),
            ("g_seaport_s1_count", 14, 1),
            ("g_seaport_s2_count", 14, 2),
            ("g_seaport_s3_count", 14, 4),
        ] {
            g(n, f64::from(sea.get_num_ports(a, b)));
        }
        let vol = city.get_seaport_developer().expect("GetSeaportDeveloper").get_num_seaport_trips().cast_unsigned();
        g("g_seaport_volume", f64::from(vol));
    }

    /// Computes statistics in f32 (scaled by 100.0), converted to f64; station utilization is truncated to an integer.
    pub fn update_variables(&self) {
        let sys = ctx().advisor_system();
        let traffic = ctx().traffic_sim();
        let st = traffic_stats();
        let g = |n: &str, v: f64| {
            sys.set_global_value(n, v);
        };
        let local = |name: &str, v: f64, subj: &Option<Rc<dyn AdviceSubjectInterface>>| {
            sys.set_local_value(name, v, subj.as_ref());
        };
        let n = |i: usize| st.network(i);
        let s = &st.station_stats;
        g("g_road_funding_p", f64::from(st.road_funding.0 * 100.0f32));
        g("g_masstransit_funding_p", f64::from(st.transit_funding.0 * 100.0f32));
        g("g_transit_strike", f64::from(st.transit_strike.cast_signed()));
        g("ga_freight_trip_length", f64::from(st.freight_trip_length));
        g("ga_rail_congestion", f64::from(n(1).mean_congestion * 100.0f32));
        g("ga_monorail_station_utilization_p", f64::from(s[4].mean_utilization.0 * 100.0f32));
        g("ga_elevated_station_utilization_p", f64::from(s[3].mean_utilization.0 * 100.0f32));
        g("ga_bus_station_utilization_p", f64::from(s[0].mean_utilization.0 * 100.0f32));
        g("ga_train_station_utilization_p", f64::from(s[1].mean_utilization.0 * 100.0f32));
        g("ga_subway_station_utilization_p", f64::from(s[2].mean_utilization.0 * 100.0f32));
        g("ga_elevated_station_utilization_p", f64::from(s[3].mean_utilization.0 * 100.0f32));
        g("ga_monorail_station_utilization_p", f64::from(100.0f32 * s[4].mean_utilization.0));

        // l56: the current AdviceSubject; each new one releases the previous one.
        let mut subj: Option<Rc<dyn AdviceSubjectInterface>> = None;
        for (name, k) in [
            ("l_monorail_station_utilization_pl", 4),
            ("l_elevated_station_utilization_pl", 3),
            ("l_bus_station_utilization_pl", 0),
            ("l_train_station_utilization_pl", 1),
            ("l_subway_station_utilization_pl", 2),
            ("l_elevated_station_utilization_pl", 3),
            ("l_monorail_station_utilization_pl", 4),
        ] {
            drop(subj.take());
            subj = Some(new_subject());
            let worst = s[k].most_used_utilization.0;
            subj.as_ref()
                .unwrap()
                .set_location(s[k].most_used_cell_x.to_f32_lossy(), s[k].most_used_cell_y.to_f32_lossy());
            let v = (worst * 100.0f32).trunc_sat::<i32>();
            local(name, f64::from(v), &subj);
        }

        for (ga, gc, k) in [
            ("ga_road_congestion", "g_road_congestion_tile_count", 0),
            ("ga_rail_congestion", "g_rail_congestion_tile_count", 1),
            ("ga_subway_congestion", "g_subway_congestion_tile_count", 7),
            ("ga_elevated_congestion", "g_elevated_congestion_tile_count", 8),
            ("ga_monorail_congestion", "g_monorail_congestion_tile_count", 9),
            ("ga_street_congestion", "g_street_congestion_tile_count", 3),
            ("ga_avenue_congestion", "g_avenue_congestion_tile_count", 6),
            ("ga_bridge_congestion", "g_bridge_congestion_tile_count", 13),
        ] {
            g(ga, f64::from(n(k).mean_congestion * 100.0f32));
            g(gc, f64::from(n(k).congested_tiles));
        }
        for (name, k) in [
            ("l_road_congestion_h", 0),
            ("l_rail_congestion_h", 1),
            ("l_subway_congestion_h", 7),
            ("l_street_congestion_h", 3),
            ("l_avenue_congestion_h", 6),
            ("l_elevated_congestion_h", 8),
            ("l_monorail_congestion_h", 9),
            ("l_bridge_congestion_h", 13),
        ] {
            drop(subj.take());
            subj = Some(new_subject());
            subj.as_ref().unwrap().set_location(n(k).worst_cell_x.to_f32_lossy(), n(k).worst_cell_y.to_f32_lossy());
            local(name, f64::from(n(k).worst_congestion * 100.0f32), &subj);
        }

        let city = ctx().city();
        let eff = city.get_airport_developer().expect("GetAirportDeveloper").get_avg_efficiency();
        g("ga_airport_efficiency", f64::from(eff * 100.0f32));
        let eff = city.get_seaport_developer().expect("GetSeaportDeveloper").get_avg_efficiency();
        g("ga_seaport_efficiency", f64::from(eff * 100.0f32));

        // Seaport lots, from the end to the start: the first one without road access becomes the local.
        let no_road_access =
            |name: &str, mut lots: Vec<Rc<dyn LotInterface>>, subj: &mut Option<Rc<dyn AdviceSubjectInterface>>| {
                let mut found = false;
                while let Some(lot) = lots.pop() {
                    if !found && !lot.has_road_access() {
                        *subj = None;
                        *subj = Some(new_subject());
                        let (mut x, mut z) = (0i32, 0i32);
                        lot.get_location(&mut x, &mut z);
                        subj.as_ref().unwrap().set_location(x.to_f32_lossy(), z.to_f32_lossy());
                        sys.set_local_value(name, 1.0, subj.as_ref());
                        found = true;
                    }
                    drop(lot);
                }
                if !found {
                    sys.set_local_value(name, 0.0, None);
                }
            };
        let mut lots = Vec::new();
        ctx().airport_developer().get_all_port_lots(&mut lots);
        no_road_access("l_airport_no_road_access", lots, &mut subj);
        let mut lots = Vec::new();
        ctx().seaport_developer().get_all_port_lots(&mut lots);
        no_road_access("l_seaport_no_road_access", lots, &mut subj);

        // Neighbor connections: the most congested inner cell (from the end of the list to the start; a tie
        // keeps the first). x and z are not reset to zero between road and avenue.
        let nsim = ctx().neighbors_sim();
        let mut list: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        let cmap = traffic.get_congestion_map().expect("GetCongestionMap");
        let worst_conn = |list: &mut Vec<Rc<dyn NeighborConnectionInterface>>, bx: &mut i32, bz: &mut i32| -> i32 {
            let mut best = 0i32;
            while let Some(c) = list.pop() {
                let (mut x, mut z) = (0i32, 0i32);
                if c.get_connection_inner_cell(&mut x, &mut z) {
                    let v = i32::from(cmap.get_cell_value(x, z));
                    if best < v {
                        best = v;
                        *bx = x;
                        *bz = z;
                    }
                }
            }
            best
        };
        let (mut bx, mut bz) = (0i32, 0i32);
        nsim.get_connections_of_type(NeighborsSimulator_ConnectionType(CONN_ROAD), &mut list);
        let best = worst_conn(&mut list, &mut bx, &mut bz);
        drop(subj.take());
        subj = Some(new_subject());
        subj.as_ref().unwrap().set_location(bx.to_f32_lossy(), bz.to_f32_lossy());
        local("l_road_connection_congestion_h", f64::from(best), &subj);
        nsim.get_connections_of_type(NeighborsSimulator_ConnectionType(CONN_AVENUE), &mut list);
        let best = worst_conn(&mut list, &mut bx, &mut bz);
        drop(subj.take());
        subj = Some(new_subject());
        subj.as_ref().unwrap().set_location(bx.to_f32_lossy(), bz.to_f32_lossy());
        local("l_avenue_connection_congestion_h", f64::from(best), &subj);
        nsim.get_connections_of_type(NeighborsSimulator_ConnectionType(CONN_RAIL), &mut list);
        g("g_rail_neighbor_connection_count", (list.len() as u64).to_f64_lossy());
        self.update_occupant_variables();
        list.clear();
        drop(subj);
    }

    /// - Building or network occupant (`0x278128a0`, `0xc772bf98`) sets flag bit 3; if it was clear, posts a self-update. Then runs the base handler.
    /// - `0x4c04de69`: Data1 of 2 removes, 1 inserts the `Object` into the car-zot set; with an instance, `g_car_zot_count` is set to the set size. Base is not called.
    /// - `0xca8f3db6`: if flag bits 0-1 are set, updates occupant variables; clears flags; then base.
    /// - Otherwise: base only.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        // Building and network occupant message IDs (`0x99ef1142`, `0x99ef1143`).
        match_msg!(msg {
            msg::OccupantInserted(m) => self.on_occupant_changed(m.occupant),
            msg::OccupantRemoved(m) => self.on_occupant_changed(m.occupant),
            msg::ZotRoadAccess(_) => {
                if msg.get_data(1) == 2 {
                    let k = unk_address(msg);
                    self.car_zots.borrow_mut().remove(&k);
                } else if msg.get_data(1) == 1 {
                    let k = unk_address(msg);
                    self.car_zots.borrow_mut().insert(k);
                }
                if let Some(sys) = ctx().try_advisor_system() {
                    let n = self.car_zots.borrow().len() as u64;
                    sys.set_global_value("g_car_zot_count", n.to_f64_lossy());
                }
                return true;
            }
            msg::AdvisorSelfUpdate(_) => {
                if self.base.value_144.get() & 3 != 0 {
                    self.update_occupant_variables();
                }
                self.base.value_144.set(0);
            }
            _ => return self.base.do_message(self, msg),
        });
        self.base.do_message(self, msg);
        true
    }

    /// Handles messages 0x99ef1142 and 0x99ef1143. When a building (0x278128a0) or network
    /// (0xc772bf98) occupant changes, it sets the occupant flag bits with 3, and posts
    /// `post_self_update(0, 0)` when those bits were previously clear.
    fn on_occupant_changed(&self, occupant: Option<Rc<dyn OccupantInterface>>) {
        let occ = occupant.expect("GetVoid1 null: the original crashes");
        if occ.get_type() == OCCUPANT_TYPE_BUILDING || occ.get_type() == OCCUPANT_TYPE_NETWORK {
            if self.base.value_144.get() == 0 {
                self.base.post_self_update(self, 0, 0);
            }
            self.base.value_144.set(self.base.value_144.get() | 3);
        }
    }

    /// On first init, subscribes to the `0x4c04de69` notification and sets the initialized flag; then runs base init.
    pub fn init(&self, index: i32) -> bool {
        if !self.car_zot_subscribed.get() {
            sl_ms2().expect("SL::spMS2").subscribe::<msg::ZotRoadAccess>(&self.target_ref());
            self.car_zot_subscribed.set(true);
        }
        self.base.update_variables_pending.set(true);
        self.base.init(self, index)
    }

    /// Unsubscribes from notifications if subscribed, then runs base shutdown.
    pub fn shutdown(&self) -> bool {
        if self.car_zot_subscribed.get() {
            sl_ms2().expect("SL::spMS2").unsubscribe::<msg::ZotRoadAccess>(&self.target_ref());
            self.car_zot_subscribed.set(false);
        }
        self.base.shutdown(self)
    }
}

/// Frees the car-zot set, then runs the base destructor.
impl Drop for AdvisorTraffic {
    fn drop(&mut self) {
        self.car_zots.borrow_mut().clear();
        self.base.drop_d2();
    }
}

impl crate::advisor::AdvisorClass for AdvisorTraffic {
    /// Daily simulation tick, handled by the base advisor.
    fn simulate_day(&self) {
        self.base.simulate_day(self);
    }
    /// Monthly simulation tick, handled by the base advisor.
    fn simulate_month(&self) {
        self.base.simulate_month(self);
    }
    /// Refreshes published variables (see `update_variables`).
    fn update_variables(&self) {
        AdvisorTraffic::update_variables(self);
    }
}

impl MessageTarget2Interface for AdvisorTraffic {
    fn do_message(&self, msg: &MessageRef) -> bool {
        AdvisorTraffic::do_message(self, msg)
    }
}

/// COM()->GetClassObject(0x6a26d049, 0x6a26d050): a new AdviceSubject.
fn new_subject() -> Rc<dyn AdviceSubjectInterface> {
    crate::advice_subject::gzcom_new_advice_subject()
}

/// Returns the traffic statistics from the traffic simulator.
fn traffic_stats() -> Rc<TrafficStats> {
    let t = ctx().traffic_sim();
    t.get_traffic_stats()
}

/// `SL::spMS2` as MessageServer2Interface (the same one advisor.rs uses).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The set key: the address of the object returned by `get_unknown`, the same
/// between the insert and the erase.
fn unk_address(msg: &MessageRef) -> usize {
    msg.get_unknown().map_or(0, |u| Rc::as_ptr(&u).cast::<()>() as usize)
}

// Exposes the base advisor's COM interfaces (Serializable, AdvisorInterface).
crate::advisor::advisor_interfaces!(AdvisorTraffic, base.base);
