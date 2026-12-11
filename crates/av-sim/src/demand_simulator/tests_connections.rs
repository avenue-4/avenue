//! `EvaluateConnectionUtilization`: how neighbour connections are grouped by type and by the city on
//! the far side, and what each group adds to the commercial supply.
use super::*;
use ::av_lib::demand::Demand;
use av_testkit::api::{
    FakeAirportDeveloperInterface, FakeCityInterface, FakeNeighborConnectionInterface, FakeNeighborsSimulatorInterface,
    FakeRegionalCityInterface, FakeSeaportDeveloperInterface,
};

/// A neighbouring city; only its identity matters.
struct Neighbour;
impl Object for Neighbour {}
impl FakeRegionalCityInterface for Neighbour {}

/// One connection of a given type to a given neighbour.
struct Connection {
    kind: i32,
    city: Rc<dyn RegionalCityInterface>,
}
impl Object for Connection {}
impl FakeNeighborConnectionInterface for Connection {
    fn get_type(&self) -> i32 {
        self.kind
    }
    fn get_city_on_other_side_of_connection(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        Some(self.city.clone())
    }
}

/// The neighbour connections of the city; none of them carries traffic, so the traffic simulator is never asked.
struct Neighbours(Vec<Rc<Connection>>);
impl Object for Neighbours {}
impl FakeNeighborsSimulatorInterface for Neighbours {
    fn get_all_connections(&self, _out: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {}
    fn get_connected_cities(&self, _out: &mut Vec<Rc<dyn RegionalCityInterface>>, _include_unestablished: bool) {}
    fn get_connections_of_type(
        &self,
        connection_type: NeighborsSimulator_ConnectionType,
        out: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
        for c in &self.0 {
            if c.kind == connection_type.0.cast_signed() {
                out.push(c.clone());
            }
        }
    }
}

/// An airport and a seaport with no trips.
struct NoPorts;
impl Object for NoPorts {}
impl FakeAirportDeveloperInterface for NoPorts {
    fn get_num_airport_trips(&self) -> i32 {
        0
    }
}
impl FakeSeaportDeveloperInterface for NoPorts {
    fn get_num_seaport_trips(&self) -> i32 {
        0
    }
}

/// A city whose airport and seaport have no trips.
struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn get_airport_developer(&self) -> Option<Rc<dyn AirportDeveloperInterface>> {
        Some(Rc::new(NoPorts))
    }
    fn get_seaport_developer(&self) -> Option<Rc<dyn SeaportDeveloperInterface>> {
        Some(Rc::new(NoPorts))
    }
}

/// A simulator with the three connection demands, the given connections and weight vector,
/// returning the simulator and the commercial (0x3800) demand.
fn sim_with_connections(conns: Vec<Rc<Connection>>, weights: &[(usize, f32)]) -> (Rc<DemandSimulator>, Rc<Demand>) {
    let t = DemandSimulator::new();
    let mut commercial = None;
    for id in CONNECTION_DEMANDS {
        let d = Demand::gzcom_create();
        DemandInterface::set_id(&*d, id);
        if id == 0x3800 {
            commercial = Some(d.clone());
        }
        t.add_demand_to_simulator(Some(d as Rc<dyn DemandInterface>));
    }
    *t.neighbors_sim.borrow_mut() = Some(Rc::new(Neighbours(conns)));
    *t.city.borrow_mut() = Some(Rc::new(City));
    {
        for &(i, w) in weights {
            t.st.borrow_mut().connection_weights[i] = w;
        }
    }
    (t, commercial.unwrap())
}

/// Behaviour: a city reached by both a type-3 and a type-2 connection is counted in both groups:
/// the type-2 group's count is its connection plus its city, 2, and with weight entry 0 at 1 the
/// commercial supply gains log2(2) = 1.
/// Why: `DemandSimulator::EvaluateConnectionUtilization` leaves a type-2 city out of its set
/// only when that city is already in the type-3/12 set AND in the type-8 set; the type-8 set never
/// holds a type-3/12 city, so in practice every type-2 city is counted. Its sum is
/// `logf(count) * weight * 1.442695f`.
#[test]
fn type_2_group_counts_a_city_already_in_the_type_3_group() {
    let city: Rc<dyn RegionalCityInterface> = Rc::new(Neighbour);
    let conns =
        vec![Rc::new(Connection { kind: 3, city: city.clone() }), Rc::new(Connection { kind: 2, city: city.clone() })];
    let (t, commercial) = sim_with_connections(conns, &[(0, 1.0)]);
    t.evaluate_connection_utilization();
    assert_eq!(commercial.new_supply.get(), std::f32::consts::LN_2 * 1.442_695);
}

/// Behaviour: a city reached by type-3, type-2 and type-10 connections is counted in the type-10
/// group too: its count is 2 and, with weight entry 11 at 1, the commercial supply gains log2(2).
/// Why: the original leaves a type-10 city out only when it is in the type-3/12, type-8 AND type-2
/// sets at once; the type-8 set never holds a type-3/12 city, so every type-10 city is counted.
#[test]
fn type_10_group_counts_a_city_already_in_earlier_groups() {
    let city: Rc<dyn RegionalCityInterface> = Rc::new(Neighbour);
    let conns = vec![
        Rc::new(Connection { kind: 3, city: city.clone() }),
        Rc::new(Connection { kind: 2, city: city.clone() }),
        Rc::new(Connection { kind: 10, city: city.clone() }),
    ];
    let (t, commercial) = sim_with_connections(conns, &[(11, 1.0)]);
    t.evaluate_connection_utilization();
    assert_eq!(commercial.new_supply.get(), std::f32::consts::LN_2 * 1.442_695);
}

/// Behaviour: a city reached by a type-3 and a type-8 connection is left out of the type-8 set,
/// so the type-8 group's count is just its one connection and adds log2(1) = 0 with weight entry 6.
/// Why: the original inserts a type-8 city only when it is not in the type-3/12 set.
#[test]
fn type_8_group_skips_a_city_already_in_the_type_3_group() {
    let city: Rc<dyn RegionalCityInterface> = Rc::new(Neighbour);
    let conns =
        vec![Rc::new(Connection { kind: 3, city: city.clone() }), Rc::new(Connection { kind: 8, city: city.clone() })];
    let (t, commercial) = sim_with_connections(conns, &[(6, 1.0)]);
    t.evaluate_connection_utilization();
    assert_eq!(commercial.new_supply.get(), 0.0);
}
