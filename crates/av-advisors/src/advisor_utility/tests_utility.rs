//! Behaviour of the neighbor-deal advice record and of the utility advisor's neighbor-deal variables.
use super::*;
use av_testkit::{FakeAdvisorSystem, RamSegment, World};

fn le_u16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le_i32(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

const WATER_BUY: u32 = 1_198_784_482;
const WATER_SELL: u32 = 1_198_784_483;
const POWER_BUY: u32 = 1_198_784_480;
const POWER_SELL: u32 = 1_198_784_481;
const GARBAGE_EXPORT: u32 = 1_198_784_484;
const GARBAGE_IMPORT: u32 = 1_198_784_485;

struct Deal(u32);
impl Object for Deal {}
impl FakeNeighborDealInterface for Deal {
    fn get_type(&self) -> i32 {
        self.0.cast_signed()
    }
}

struct Conn(i32);
impl Object for Conn {}
impl FakeNeighborConnectionInterface for Conn {
    fn get_type(&self) -> i32 {
        self.0
    }
}

/// Deals the neighbors simulator already has, deals it could propose, and its connections.
#[derive(Default)]
struct Neighbors {
    existing: Vec<u32>,
    proposed: Vec<u32>,
    connections: Vec<i32>,
}
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn find_deals_of_type(
        &self,
        deal_type: NeighborsSimulator_DealType,
        list: &mut Vec<Rc<dyn NeighborDealInterface>>,
    ) {
        for t in self.existing.iter().filter(|t| **t == deal_type.0) {
            list.push(Rc::new(Deal(*t)));
        }
    }
    fn get_all_connections(&self, out: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {
        for c in &self.connections {
            out.push(Rc::new(Conn(*c)));
        }
    }
    fn propose_deals(&self, list: &mut Vec<Rc<dyn NeighborDealInterface>>, _mark_dirty: bool) -> bool {
        for t in &self.proposed {
            list.push(Rc::new(Deal(*t)));
        }
        true
    }
}

struct App;
impl Object for App {}
impl FakeApplicationInterface for App {
    fn get_region(&self) -> Option<Rc<dyn RegionInterface>> {
        None
    }
}

/// Runs the neighbor-deal update on a utility advisor against the given neighbors and returns the advisor system.
fn run(n: Neighbors) -> (World, Rc<FakeAdvisorSystem>, Rc<AdvisorUtility>) {
    let sys = FakeAdvisorSystem::rc();
    let w = World::builder().advisor_system(sys.clone()).neighbors_sim(Rc::new(n)).sc4(Rc::new(App)).build();
    let u = AdvisorUtility::new();
    u.update_neighbor_deal_variables();
    (w, sys, u)
}

fn g(sys: &FakeAdvisorSystem, name: &str) -> f64 {
    sys.global(name).unwrap_or_else(|| panic!("{name} was not published"))
}

const NEIGHBOR_GLOBALS: [&str; 15] = [
    "g_nd_count_buy_water",
    "g_nd_count_sell_water",
    "g_nd_count_buy_power",
    "g_nd_count_sell_power",
    "g_nd_count_export_garbage",
    "g_nd_count_import_garbage",
    "g_nd_connection_present_water",
    "g_nd_connection_present_power",
    "g_nd_connection_present_garbage",
    "g_nd_can_buy_water",
    "g_nd_can_buy_power",
    "g_nd_can_export_garbage",
    "g_nd_can_sell_water",
    "g_nd_can_sell_power",
    "g_nd_can_import_garbage",
];

fn deal_advice(advisor: i32, deal_type: i32) -> Rc<AdviceNeghborDeal> {
    let n = AdviceNeghborDeal::new();
    AdviceInterface::set_advisor_id(&*n, advisor);
    n.set_deal_type(deal_type);
    n
}

/// Behaviour: a new neighbor-deal advice has deal type 0 and the setter and getter agree, including negative values.
/// Why: the original stores the deal type in one int field that Set and Get read and write unchanged.
#[test]
fn deal_type_is_stored_as_given() {
    let n = AdviceNeghborDeal::new();
    assert_eq!(n.get_deal_type(), 0);
    n.set_deal_type(1_198_784_482);
    assert_eq!(n.get_deal_type(), 1_198_784_482);
    n.set_deal_type(-3);
    assert_eq!(AdviceNeghborDealInterface::get_deal_type(&*n), -3);
}

/// Behaviour: the neighbor-deal advice record is the version 2 as a u16, the base advice record, then the deal type as a sint32 at the very end.
/// Why: the original Write stores 2, calls the base advice Write, then SetSint32(dealType); saves must stay byte-identical.
#[test]
fn deal_advice_record_layout() {
    let _w = World::builder().build();
    let n = deal_advice(7, 1_198_784_485);
    let seg = RamSegment::new();
    assert!(seg.write(&*n, 1, 2, 3));
    let b = seg.record(1, 2, 3).unwrap();
    assert_eq!(le_u16(&b, 0), 2, "the deal advice version");
    assert_eq!(le_u16(&b, 2), 4, "the base advice version follows");
    assert_eq!(le_i32(&b, 16), 7, "the advisor ID is the fourth base field");
    assert_eq!(b.len(), 2 + 2 + 36 + 4 + 4, "base record then one sint32");
    assert_eq!(le_i32(&b, b.len() - 4), 1_198_784_485, "the deal type is last");
}

/// Behaviour: saving and loading a neighbor-deal advice restores the base fields and the deal type, and a second save is byte-identical.
/// Why: the original Read calls the base Read then GetSint32(dealType), the exact inverse of Write.
#[test]
fn deal_advice_round_trips() {
    let _w = World::builder().build();
    let n = deal_advice(9, -17);
    let seg = RamSegment::new();
    assert!(seg.write(&*n, 1, 2, 3));
    let first = seg.record(1, 2, 3).unwrap();
    let m = AdviceNeghborDeal::new();
    assert!(seg.read(&*m, 1, 2, 3));
    assert_eq!(m.get_deal_type(), -17);
    assert_eq!(AdviceInterface::get_advisor_id(&*m), 9);
    let seg2 = RamSegment::new();
    assert!(seg2.write(&*m, 1, 2, 3));
    assert_eq!(seg2.record(1, 2, 3).unwrap(), first);
}

/// Behaviour: loading a record whose version is not 2 fails and leaves the advice untouched.
/// Why: the original Read returns 0 right after reading a version other than 2, before reading anything else.
#[test]
fn deal_advice_rejects_other_versions() {
    let _w = World::builder().build();
    let seg = RamSegment::new();
    for version in [0u16, 1, 3, 4] {
        let mut bytes = version.to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0u8; 60]);
        seg.set_record(1, 2, 3, bytes);
        let m = deal_advice(5, 11);
        assert!(!seg.read(&*m, 1, 2, 3), "version {version}");
        assert_eq!(m.get_deal_type(), 11, "version {version}");
        assert_eq!(AdviceInterface::get_advisor_id(&*m), 5, "version {version}");
    }
}

/// Behaviour: the neighbor-deal advice answers to the neighbor-deal interface and a deal type survives that path.
/// Why: the original `QueryInterface` hands out itself for the neighbor-deal interface ID, and Clone uses it to copy the deal type.
#[test]
fn deal_advice_is_a_neighbor_deal_advice() {
    let n = AdviceNeghborDeal::new();
    let face = AdviceInterface::as_neighbor_deal_advice(&*n).expect("the neighbor-deal interface");
    face.set_deal_type(42);
    assert_eq!(n.get_deal_type(), 42);
}

/// Behaviour: class IDs of the utility advisor and the neighbor-deal advice.
/// Why: the original `GetCLSID` answers -903075281 and 1782073563; saves and class lookups depend on them.
#[test]
fn class_ids_match_the_original() {
    assert_eq!(CLSID_ADVISOR_UTILITY, (-903_075_281i32).cast_unsigned());
    assert_eq!(CLSID_ADVICE_NEGHBOR_DEAL, 1_782_073_563);
}

/// Behaviour: the four deal events pushed for message subtypes 3 to 6 are in the original's table order.
/// Why: the original indexes a four-entry table with the subtype minus 3.
#[test]
fn deal_event_table_order() {
    assert_eq!(DEAL_EVENTS.map(u32::cast_signed), [976_760_921, 171_454_547, -1_439_158_190, 1_245_196_361]);
}

/// Behaviour: an empty neighbor setup publishes every neighbor-deal variable as 0, in the original's order.
/// Why: the original always sets six counts, three connection flags and six can-do flags, in that order.
#[test]
fn empty_neighbors_publish_zeros_in_order() {
    let (_w, sys, _u) = run(Neighbors::default());
    let names = sys.global_names();
    assert_eq!(names, NEIGHBOR_GLOBALS.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
    for n in &names {
        assert_eq!(g(&sys, n), 0.0, "{n}");
    }
}

/// Behaviour: each count is the number of existing deals of that exact type.
/// Why: the original asks the neighbors simulator for the deals of each of the six types and publishes the list length.
#[test]
fn counts_are_per_deal_type() {
    let n = Neighbors {
        existing: vec![WATER_BUY, WATER_BUY, POWER_SELL, GARBAGE_IMPORT, GARBAGE_IMPORT, GARBAGE_IMPORT],
        ..Default::default()
    };
    let (_w, sys, _u) = run(n);
    assert_eq!(g(&sys, "g_nd_count_buy_water"), 2.0);
    assert_eq!(g(&sys, "g_nd_count_sell_water"), 0.0);
    assert_eq!(g(&sys, "g_nd_count_buy_power"), 0.0);
    assert_eq!(g(&sys, "g_nd_count_sell_power"), 1.0);
    assert_eq!(g(&sys, "g_nd_count_export_garbage"), 0.0);
    assert_eq!(g(&sys, "g_nd_count_import_garbage"), 3.0);
}

/// Behaviour: a connection of type 5 means water, type 4 means power, types 1 and 2 mean garbage; other types mean nothing.
/// Why: the original maps the connection type to bit 1, 2 or 4 and publishes the three bits.
#[test]
fn connection_types_map_to_services() {
    let cases: [(i32, [f64; 3]); 7] = [
        (5, [1.0, 0.0, 0.0]),
        (4, [0.0, 1.0, 0.0]),
        (1, [0.0, 0.0, 1.0]),
        (2, [0.0, 0.0, 1.0]),
        (3, [0.0, 0.0, 0.0]),
        (0, [0.0, 0.0, 0.0]),
        (6, [0.0, 0.0, 0.0]),
    ];
    for (ty, want) in cases {
        let (_w, sys, _u) = run(Neighbors { connections: vec![ty], ..Default::default() });
        let got = [
            g(&sys, "g_nd_connection_present_water"),
            g(&sys, "g_nd_connection_present_power"),
            g(&sys, "g_nd_connection_present_garbage"),
        ];
        assert_eq!(got, want, "connection type {ty}");
    }
}

/// Behaviour: several connections combine, so all three services can be present at once.
/// Why: the original ORs the bits of every connection in the list.
#[test]
fn connections_combine() {
    let (_w, sys, _u) = run(Neighbors { connections: vec![5, 4, 2, 5], ..Default::default() });
    assert_eq!(g(&sys, "g_nd_connection_present_water"), 1.0);
    assert_eq!(g(&sys, "g_nd_connection_present_power"), 1.0);
    assert_eq!(g(&sys, "g_nd_connection_present_garbage"), 1.0);
}

/// Behaviour: each proposed deal type switches on exactly its own can-do flag.
/// Why: the original maps buy water, buy power and garbage export to the buy side, and sell water, sell power and garbage import to the sell side.
#[test]
fn proposals_map_to_can_flags() {
    let cases: [(u32, &str); 6] = [
        (WATER_BUY, "g_nd_can_buy_water"),
        (POWER_BUY, "g_nd_can_buy_power"),
        (GARBAGE_EXPORT, "g_nd_can_export_garbage"),
        (WATER_SELL, "g_nd_can_sell_water"),
        (POWER_SELL, "g_nd_can_sell_power"),
        (GARBAGE_IMPORT, "g_nd_can_import_garbage"),
    ];
    for (ty, on) in cases {
        let (_w, sys, _u) = run(Neighbors { proposed: vec![ty], ..Default::default() });
        for (_, name) in cases {
            let want = if name == on { 1.0 } else { 0.0 };
            assert_eq!(g(&sys, name), want, "proposal {ty} flag {name}");
        }
    }
}

/// Behaviour: an unknown proposed deal type and duplicates change nothing beyond their own flag.
/// Why: the original switch ignores other types and only ORs bits.
#[test]
fn unknown_and_duplicate_proposals() {
    let (_w, sys, _u) = run(Neighbors { proposed: vec![1, WATER_BUY, WATER_BUY, 0xffff_ffff], ..Default::default() });
    assert_eq!(g(&sys, "g_nd_can_buy_water"), 1.0);
    assert_eq!(g(&sys, "g_nd_can_sell_water"), 0.0);
    assert_eq!(g(&sys, "g_nd_can_buy_power"), 0.0);
}

/// Behaviour: updating the neighbor-deal variables clears only the neighbor-deal pending bit (4) of the update flags.
/// Why: the original ANDs the flags byte with 0xfb at the end of the update.
#[test]
fn update_clears_the_neighbor_pending_bit() {
    let sys = FakeAdvisorSystem::rc();
    let _w =
        World::builder().advisor_system(sys).neighbors_sim(Rc::new(Neighbors::default())).sc4(Rc::new(App)).build();
    let u = AdvisorUtility::new();
    u.base.value_144.set(0x107);
    u.update_neighbor_deal_variables();
    assert_eq!(u.base.value_144.get(), 0x103);
}

struct Occ(u32);
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn get_type(&self) -> u32 {
        self.0
    }
}

/// Behaviour: a building or network occupant change marks both occupant update bits, keeping what was pending.
/// Why: the original ORs 3 into the flags byte when the occupant type is a building or a network.
#[test]
fn building_and_network_occupants_mark_pending() {
    for ty in [OCCUPANT_TYPE_BUILDING, OCCUPANT_TYPE_NETWORK] {
        let u = AdvisorUtility::new();
        u.base.value_144.set(4);
        u.on_occupant_changed(Some(Rc::new(Occ(ty))));
        assert_eq!(u.f144(), 7, "type {ty:#x}");
    }
}

/// Behaviour: an occupant of another type leaves the pending flags alone.
/// Why: the original only acts when the type is one of the two matched values.
#[test]
fn other_occupants_are_ignored() {
    let u = AdvisorUtility::new();
    u.base.value_144.set(4);
    u.on_occupant_changed(Some(Rc::new(Occ(0x1234_5678))));
    assert_eq!(u.f144(), 4);
}

/// Behaviour: the flags helper only touches the low byte of the advisor's value word.
/// Why: the original reads and writes the flags as one byte of that word.
#[test]
fn flags_use_the_low_byte_only() {
    let u = AdvisorUtility::new();
    u.base.value_144.set(0x1200);
    u.set_f144(0x05);
    assert_eq!(u.base.value_144.get(), 0x1205);
    assert_eq!(u.f144(), 5);
}
