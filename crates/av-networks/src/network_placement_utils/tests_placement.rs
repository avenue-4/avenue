//! Placement helpers shared by the network tools: the 0..3 direction of a drag step, the union of
//! two cell rectangles, the highlight swap between two occupant sets, the two occupant filters,
//! and the demolition region a network placement clears (lots under the dragged cells, zoned
//! cells that block it, and the demolition request it hands on).
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use av_iface::prelude::ctx;

use super::*;
use crate::test_doubles::{Net, Occ, dyn_occ};

// ---- get_0_to_3_direction ----

/// A zero-length step and a step along x are direction 0.
#[test]
fn direction_along_x_or_in_place_is_zero() {
    assert_eq!(get_0_to_3_direction(5, 5, 5, 5), 0);
    assert_eq!(get_0_to_3_direction(5, 5, 9, 5), 0);
    assert_eq!(get_0_to_3_direction(9, 5, 5, 5), 0);
}

/// A step along z is direction 2, whichever way it goes.
#[test]
fn direction_along_z_is_two() {
    assert_eq!(get_0_to_3_direction(5, 5, 5, 9), 2);
    assert_eq!(get_0_to_3_direction(5, 9, 5, 5), 2);
}

/// A diagonal whose x and z change the same way is direction 1; one where they change opposite
/// ways is direction 3.
#[test]
fn diagonal_direction_follows_the_slope_sign() {
    assert_eq!(get_0_to_3_direction(5, 5, 6, 6), 1);
    assert_eq!(get_0_to_3_direction(6, 6, 5, 5), 1);
    assert_eq!(get_0_to_3_direction(5, 6, 6, 5), 3);
    assert_eq!(get_0_to_3_direction(6, 5, 5, 6), 3);
}

/// Only the signs count: a step that is not 45 degrees is still classed by its slope sign.
#[test]
fn uneven_diagonals_are_classed_by_sign_only() {
    assert_eq!(get_0_to_3_direction(0, 0, 1, 7), 1);
    assert_eq!(get_0_to_3_direction(0, 7, 9, 0), 3);
}

/// Reversing a step keeps its direction class: the result names an axis or a diagonal, not a
/// heading.
#[test]
fn direction_is_symmetric_under_reversal() {
    for x1 in 0..4u32 {
        for z1 in 0..4u32 {
            for x2 in 0..4u32 {
                for z2 in 0..4u32 {
                    assert_eq!(
                        get_0_to_3_direction(x1, z1, x2, z2),
                        get_0_to_3_direction(x2, z2, x1, z1),
                        "({x1},{z1})->({x2},{z2})"
                    );
                }
            }
        }
    }
}

/// Coordinates at the edges of a giant city, and at the very top of the unsigned range, are
/// compared without overflow.
#[test]
fn direction_at_extreme_coordinates() {
    assert_eq!(get_0_to_3_direction(0, 0, 4095, 4095), 1);
    assert_eq!(get_0_to_3_direction(4095, 0, 0, 4095), 3);
    assert_eq!(get_0_to_3_direction(0, 0, u32::MAX, u32::MAX), 1);
    assert_eq!(get_0_to_3_direction(u32::MAX, 0, 0, u32::MAX), 3);
    assert_eq!(get_0_to_3_direction(u32::MAX, 7, 0, 7), 0);
    assert_eq!(get_0_to_3_direction(7, u32::MAX, 7, 0), 2);
}

// ---- union_rect ----

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

fn union(a: GridRect<i32>, b: GridRect<i32>) -> GridRect<i32> {
    let mut out = rect(99, 99, 99, 99);
    union_rect(&mut out, &a, &b);
    out
}

/// Two disjoint rectangles give the rectangle covering both.
#[test]
fn union_of_disjoint_rects_covers_both() {
    assert_eq!(union(rect(0, 0, 2, 2), rect(5, 7, 6, 9)), rect(0, 0, 6, 9));
    assert_eq!(union(rect(5, 7, 6, 9), rect(0, 0, 2, 2)), rect(0, 0, 6, 9));
}

/// A rectangle inside another gives the outer one.
#[test]
fn union_with_a_nested_rect_is_the_outer() {
    assert_eq!(union(rect(0, 0, 10, 10), rect(2, 3, 4, 5)), rect(0, 0, 10, 10));
}

/// The comparisons are signed, so negative and extreme coordinates order correctly.
#[test]
fn union_compares_signed_coordinates() {
    assert_eq!(union(rect(-5, 3, -1, 4), rect(2, -8, 3, 0)), rect(-5, -8, 3, 4));
    assert_eq!(
        union(rect(i32::MIN, 0, 0, 0), rect(0, i32::MIN, i32::MAX, i32::MAX)),
        rect(i32::MIN, i32::MIN, i32::MAX, i32::MAX)
    );
}

/// The union is commutative and idempotent.
#[test]
fn union_is_commutative_and_idempotent() {
    let rects = [rect(0, 0, 1, 1), rect(-3, 2, 4, 9), rect(5, -5, 6, -4), rect(2, 2, 2, 2)];
    for a in rects {
        assert_eq!(union(a, a), a);
        for b in rects {
            assert_eq!(union(a, b), union(b, a));
        }
    }
}

// ---- update_highlights ----

type Set = BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>;

fn set_of(occs: &[&Rc<Occ>]) -> Set {
    occs.iter().map(|o| ByAddress(dyn_occ(o))).collect()
}

/// Two empty sets change nothing, and two equal non-empty sets do not touch their occupants
/// either. Why: only occupants entering or leaving the set change their highlight.
#[test]
fn highlights_of_empty_sets_change_nothing() {
    update_highlights(&Set::new(), &Set::new());
    let occs: Vec<Rc<Occ>> = (0..2).map(|_| Rc::new(Occ::default())).collect();
    let same = set_of(&[&occs[0], &occs[1]]);
    update_highlights(&same, &same.clone());
    assert!(occs.iter().all(|o| o.highlights.borrow().is_empty()));
}

/// Occupants that left the set lose their highlight (kind 0), new ones get the demolition
/// highlight (kind 5), and ones in both sets are not touched; each occupant is called at most once.
#[test]
fn highlights_swap_between_the_old_and_new_sets() {
    let occs: Vec<Rc<Occ>> = (0..5).map(|_| Rc::new(Occ::default())).collect();
    let old = set_of(&[&occs[0], &occs[1], &occs[2]]);
    let new = set_of(&[&occs[1], &occs[2], &occs[3], &occs[4]]);
    update_highlights(&old, &new);
    assert_eq!(*occs[0].highlights.borrow(), vec![(0, false)]);
    assert!(occs[1].highlights.borrow().is_empty());
    assert!(occs[2].highlights.borrow().is_empty());
    assert_eq!(*occs[3].highlights.borrow(), vec![(5, false)]);
    assert_eq!(*occs[4].highlights.borrow(), vec![(5, false)]);
}

/// With only an old set, everything loses its highlight; with only a new set, everything gets
/// one.
#[test]
fn highlights_with_one_side_empty() {
    let a = Rc::new(Occ::default());
    let b = Rc::new(Occ::default());
    update_highlights(&set_of(&[&a, &b]), &Set::new());
    assert_eq!(*a.highlights.borrow(), vec![(0, false)]);
    assert_eq!(*b.highlights.borrow(), vec![(0, false)]);
    update_highlights(&Set::new(), &set_of(&[&a, &b]));
    assert_eq!(*a.highlights.borrow(), vec![(0, false), (5, false)]);
    assert_eq!(*b.highlights.borrow(), vec![(0, false), (5, false)]);
}

// ---- NetworkORFilter ----

fn net_occ(ty: u32, net: Option<&Rc<Net>>) -> Rc<dyn OccupantInterface> {
    dyn_occ(&Rc::new(Occ { ty, network: net.cloned(), ..Occ::default() }))
}

/// The default filter has no flags; `with_flags` keeps the given ones.
#[test]
fn or_filter_construction() {
    assert_eq!(NetworkORFilter::new().flags, 0);
    assert_eq!(NetworkORFilter::with_flags(0x1f4f).flags, 0x1f4f);
}

/// An occupant of any other type is rejected before its network view is asked.
#[test]
fn or_filter_rejects_other_types_without_asking_the_network_view() {
    let net = Net::with_flags(u32::MAX);
    let f = NetworkORFilter::with_flags(u32::MAX);
    for ty in [0, NETWORK_OCCUPANT_TYPE - 1, NETWORK_OCCUPANT_TYPE + 1] {
        assert!(!f.is_occupant_included(Some(&net_occ(ty, Some(&net)))));
    }
    assert!(net.asked.borrow().is_empty());
}

/// A network-typed occupant without a network view is rejected.
#[test]
fn or_filter_rejects_a_network_type_without_a_network_view() {
    let f = NetworkORFilter::with_flags(u32::MAX);
    assert!(!f.is_occupant_included(Some(&net_occ(NETWORK_OCCUPANT_TYPE, None))));
}

/// A network piece is taken when it has any of the filter's flags (not all of them); a filter
/// without flags takes nothing.
#[test]
fn or_filter_takes_pieces_with_any_of_its_flags() {
    let net = Net::with_flags(0b0110);
    let occ = net_occ(NETWORK_OCCUPANT_TYPE, Some(&net));
    assert!(NetworkORFilter::with_flags(0b0100).is_occupant_included(Some(&occ)));
    assert!(NetworkORFilter::with_flags(0b1100).is_occupant_included(Some(&occ)));
    assert!(!NetworkORFilter::with_flags(0b1000).is_occupant_included(Some(&occ)));
    assert!(!NetworkORFilter::new().is_occupant_included(Some(&occ)));
    assert_eq!(*net.asked.borrow(), vec![0b0100, 0b1100, 0b1000, 0]);
}

/// Every occupant type and every property holder (even none) passes the type and holder checks.
#[test]
fn or_filter_type_and_holder_checks_accept_everything() {
    let f = NetworkORFilter::with_flags(1);
    for ty in [0, NETWORK_OCCUPANT_TYPE, u32::MAX] {
        assert!(f.is_occupant_type_included(ty));
    }
    assert!(f.is_property_holder_included(None));
    let h: Rc<dyn PropertyHolderInterface> = crate::test_doubles::holder_with(&[]);
    assert!(f.is_property_holder_included(Some(&h)));
}

/// A missing occupant is a caller error.
#[test]
#[should_panic(expected = "null occupant")]
fn or_filter_without_an_occupant_panics() {
    let _ = NetworkORFilter::new().is_occupant_included(None);
}

// ---- DemolishByNetworksOccupantFilter ----

fn demolish_includes(o: Occ) -> bool {
    let f = DemolishByNetworksOccupantFilter::new();
    f.is_occupant_included(Some(&dyn_occ(&Rc::new(o))))
}

/// Anything that is not itself a network piece (a building, a prop, a tree) is demolished.
#[test]
fn demolish_filter_takes_non_network_occupants() {
    assert!(demolish_includes(Occ::default()));
    assert!(demolish_includes(Occ { ty: 0x1234, ..Occ::default() }));
}

/// Network pieces, power lines and power poles are spared.
#[test]
fn demolish_filter_spares_network_pieces_and_power_lines() {
    assert!(!demolish_includes(Occ { network: Some(Net::with_flags(0)), ..Occ::default() }));
    assert!(!demolish_includes(Occ { power_line: true, ..Occ::default() }));
    assert!(!demolish_includes(Occ { power_pole: true, ..Occ::default() }));
}

/// Every underground piece (pipes, subway tunnels and both kinds of surface connection) is spared.
#[test]
fn demolish_filter_spares_every_underground_piece() {
    for kind in [
        UndergroundPieceKind::Pipe,
        UndergroundPieceKind::Subway,
        UndergroundPieceKind::PipeConnection,
        UndergroundPieceKind::SubwayConnection,
    ] {
        assert!(!demolish_includes(Occ { underground: Some(kind), ..Occ::default() }), "{kind:?}");
    }
}

/// The type and holder checks accept everything; a missing occupant is a caller error.
#[test]
#[should_panic(expected = "null occupant")]
fn demolish_filter_type_and_holder_checks_and_null_occupant() {
    let f = DemolishByNetworksOccupantFilter::new();
    assert!(f.is_occupant_type_included(0));
    assert!(f.is_occupant_type_included(u32::MAX));
    assert!(f.is_property_holder_included(None));
    let _ = f.is_occupant_included(None);
}

// ---- compute_demolition_region_for_placement_cells ----

/// A lot covering an inclusive cell rectangle.
struct Lot(GridRect<i32>);
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_bounding_rect(&self, out_rect: &mut GridRect<i32>) {
        *out_rect = self.0;
    }
}

/// The lot manager: the lot covering a cell, recording every lookup.
#[derive(Default)]
struct Lots {
    lots: Vec<Rc<Lot>>,
    asked: RefCell<Vec<(i32, i32, bool)>>,
}
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, x: i32, z: i32, include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.asked.borrow_mut().push((x, z, include_hidden));
        let r = self.lots.iter().find(|l| (l.0.x1..=l.0.x2).contains(&x) && (l.0.y1..=l.0.y2).contains(&z))?;
        Some(r.clone())
    }
}

struct City(Rc<Lots>);
impl Object for City {}
impl FakeCityInterface for City {
    fn get_lot_manager(&self) -> Option<Rc<dyn LotManager>> {
        Some(self.0.clone())
    }
}

/// Zone types per cell (0 elsewhere).
#[derive(Default)]
struct Zones(Vec<((i32, i32), i32)>);
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, x: i32, y: i32) -> i32 {
        self.0.iter().find(|(c, _)| *c == (x, y)).map_or(0, |(_, z)| *z)
    }
}

/// The occupant manager: the cells holding an occupant the caller's filter accepts. Records each
/// query and whether a filter came with it.
#[derive(Default)]
struct Occupants {
    accepted: Vec<(i32, i32)>,
    asked: RefCell<Vec<(i32, i32, bool)>>,
}
impl Object for Occupants {}
impl FakeOccupantManagerInterface for Occupants {
    fn get_first_occupant_by_standard_city_cell_filter(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        x: i32,
        z: i32,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        self.asked.borrow_mut().push((x, z, occupant_filter.is_some()));
        if self.accepted.contains(&(x, z)) {
            *out_occupant = Some(dyn_occ(&Rc::new(Occ::default())));
            true
        } else {
            false
        }
    }
}

/// What one demolition request carried.
#[derive(Debug, PartialEq)]
struct Request {
    first_pass: bool,
    region: CellRegion<i32>,
    privilege: u64,
    flags: u32,
    allow_water: bool,
    /// Whether the filter that came with the request spares a network piece.
    spares_network_pieces: Option<bool>,
    had_cost: bool,
    had_set: bool,
    had_occupant: bool,
    at: (i32, i32),
}

/// The demolition service: answers `result`, writes `cost` into the cost output when set, and adds
/// one demolished occupant to the set.
struct Demolition {
    result: bool,
    cost: Option<i64>,
    requests: RefCell<Vec<Request>>,
}
impl Object for Demolition {}
impl FakeDemolitionInterface for Demolition {
    fn demolish_region(
        &self,
        is_first_pass: bool,
        cell_region: &CellRegion<i32>,
        privilege_type: Demolition_PrivilegeType,
        flags: u32,
        allow_water: bool,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out_cost: Option<&mut i64>,
        out_occupants: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        x: i32,
        y: i32,
    ) -> bool {
        let piece = dyn_occ(&Rc::new(Occ { network: Some(Net::with_flags(1)), ..Occ::default() }));
        let spares = occupant_filter.map(|f| !f.is_occupant_included(Some(&piece)));
        let (had_cost, had_set) = (out_cost.is_some(), out_occupants.is_some());
        if let (Some(c), Some(v)) = (out_cost, self.cost) {
            *c = v;
        }
        if let Some(s) = out_occupants {
            s.insert(ByAddress(dyn_occ(&Rc::new(Occ::default()))));
        }
        self.requests.borrow_mut().push(Request {
            first_pass: is_first_pass,
            region: cell_region.clone(),
            privilege: privilege_type.0,
            flags,
            allow_water,
            spares_network_pieces: spares,
            had_cost,
            had_set,
            had_occupant: occupant.is_some(),
            at: (x, y),
        });
        self.result
    }
}

/// The city services the demolition region reads; dropping it removes them again.
struct Services {
    lots: Rc<Lots>,
    occupants: Rc<Occupants>,
    demolition: Rc<Demolition>,
}

impl Services {
    fn install(lots: Lots, zones: Zones, occupants: Occupants, result: bool, cost: Option<i64>) -> Services {
        let lots = Rc::new(lots);
        let occupants = Rc::new(occupants);
        let demolition = Rc::new(Demolition { result, cost, requests: RefCell::default() });
        ctx().set_city(Some(Rc::new(City(lots.clone())) as Rc<dyn CityInterface>));
        ctx().set_zone_manager(Some(Rc::new(zones) as Rc<dyn ZoneManagerInterface>));
        ctx().set_occupant_manager(Some(occupants.clone() as Rc<dyn OccupantManagerInterface>));
        ctx().set_demolition(Some(demolition.clone() as Rc<dyn DemolitionInterface>));
        Services { lots, occupants, demolition }
    }
}

impl Drop for Services {
    fn drop(&mut self) {
        ctx().set_city(None);
        ctx().set_zone_manager(None);
        ctx().set_occupant_manager(None);
        ctx().set_demolition(None);
    }
}

fn pts(cells: &[(i32, i32)]) -> Vec<GridPoint<i32>> {
    cells.iter().map(|&(x, y)| GridPoint { x, y }).collect()
}

/// The outputs of one region computation, starting from a cost of 999 and an empty set.
struct Outcome {
    ok: bool,
    region: Option<Box<CellRegion<i32>>>,
    cost: i64,
    demolished: usize,
}

fn compute(cells: &[(i32, i32)], filter: Option<&Rc<dyn OccupantFilterInterface>>) -> Outcome {
    let (mut region, mut cost, mut demolished) = (None, 999, BTreeSet::new());
    let ok =
        compute_demolition_region_for_placement_cells(&pts(cells), &mut region, &mut cost, &mut demolished, filter);
    Outcome { ok, region, cost, demolished: demolished.len() }
}

/// Whether the region marks cell (x, z).
fn marked(r: &CellRegion<i32>, x: i32, z: i32) -> bool {
    let dx = usize::try_from(x - r.bounds.x1).expect("inside");
    let dz = u32::try_from(z - r.bounds.y1).expect("inside");
    r.rows[dx][(dz >> 5) as usize] & (1 << (dz & 31)) != 0
}

/// No dragged cells: nothing to clear, so the placement may go ahead without a region or a
/// demolition request, and the cost is left alone.
#[test]
fn no_cells_means_nothing_to_demolish() {
    let s = Services::install(Lots::default(), Zones::default(), Occupants::default(), false, Some(5));
    let o = compute(&[], None);
    assert!(o.ok);
    assert!(o.region.is_none());
    assert_eq!(o.cost, 999);
    assert!(s.demolition.requests.borrow().is_empty());
    assert!(s.lots.asked.borrow().is_empty());
}

/// Cells on open ground: the region spans the cells (high edges exclusive), every cell is looked
/// up for a visible lot, nothing is marked, and one demolition request goes out with the city
/// privilege, the network-placement flags and a filter that spares network pieces. The cost is
/// what the demolition reports and the demolished occupants come back in the set.
#[test]
fn open_ground_cells_request_one_demolition_of_their_span() {
    let s = Services::install(Lots::default(), Zones::default(), Occupants::default(), true, Some(1234));
    let o = compute(&[(3, 4), (5, 7), (4, 5)], None);
    assert!(o.ok);
    assert_eq!(o.cost, 1234);
    assert_eq!(o.demolished, 1);
    assert_eq!(*s.lots.asked.borrow(), vec![(3, 4, false), (5, 7, false), (4, 5, false)]);
    let r = o.region.expect("a region");
    assert_eq!(r.bounds, rect(3, 4, 6, 8));
    assert_eq!((r.width, r.height, r.row_word_count), (4, 5, 1));
    assert_eq!(r.rows, vec![vec![0]; 4]);
    let reqs = s.demolition.requests.borrow();
    assert_eq!(reqs.len(), 1);
    let q = &reqs[0];
    assert_eq!(q.region, *r);
    assert_eq!((q.first_pass, q.privilege, q.flags, q.allow_water), (false, 1, 0x2001, false));
    assert_eq!(q.spares_network_pieces, Some(true));
    assert!(q.had_cost && q.had_set && !q.had_occupant);
    assert_eq!(q.at, (0, 0));
}

/// The cost is reset to 0 before the demolition runs, so a demolition that reports nothing leaves
/// a cost of 0; its refusal is the placement's answer.
#[test]
fn cost_is_reset_and_the_demolition_answer_is_returned() {
    let _s = Services::install(Lots::default(), Zones::default(), Occupants::default(), false, None);
    let o = compute(&[(1, 1)], None);
    assert!(!o.ok);
    assert_eq!(o.cost, 0);
}

/// A lot under a dragged cell widens the region to the whole lot.
#[test]
fn a_lot_under_a_cell_widens_the_region_to_the_lot() {
    let lots = Lots { lots: vec![Rc::new(Lot(rect(2, 3, 5, 4)))], ..Lots::default() };
    let _s = Services::install(lots, Zones::default(), Occupants::default(), true, Some(0));
    let r = compute(&[(3, 3)], None).region.expect("a region");
    assert_eq!(r.bounds, rect(2, 3, 6, 5));
    assert_eq!((r.width, r.height), (5, 3));
}

/// Only zoned lot cells are checked for occupants; a zoned cell (zone 1..9) with nothing the
/// caller's filter accepts is marked in the region, the caller's filter is passed on, and the
/// demolition still goes ahead.
#[test]
fn zoned_lot_cells_without_kept_occupants_are_marked() {
    let lots = Lots { lots: vec![Rc::new(Lot(rect(0, 0, 2, 1)))], ..Lots::default() };
    let zones = Zones(vec![((1, 0), 1), ((2, 1), 9)]);
    let s = Services::install(lots, zones, Occupants::default(), true, Some(0));
    let keep: Rc<dyn OccupantFilterInterface> = NetworkORFilter::with_flags(1);
    let o = compute(&[(0, 0)], Some(&keep));
    assert!(o.ok);
    let r = o.region.expect("a region");
    assert!(marked(&r, 1, 0));
    assert!(marked(&r, 2, 1));
    assert!(!marked(&r, 0, 0));
    assert_eq!(*s.occupants.asked.borrow(), vec![(1, 0, true), (2, 1, true)]);
    assert_eq!(s.demolition.requests.borrow().len(), 1);
}

/// A zone of type 10..15 with nothing the caller keeps blocks the placement: no demolition is
/// requested and the cost is left alone, but the marked region is still handed back.
#[test]
fn zone_types_ten_to_fifteen_block_the_demolition() {
    for zone in 10..=15 {
        let lots = Lots { lots: vec![Rc::new(Lot(rect(4, 4, 4, 4)))], ..Lots::default() };
        let s = Services::install(lots, Zones(vec![((4, 4), zone)]), Occupants::default(), true, Some(7));
        let o = compute(&[(4, 4)], None);
        assert!(!o.ok, "zone {zone}");
        assert_eq!(o.cost, 999);
        assert!(marked(&o.region.expect("a region"), 4, 4));
        assert!(s.demolition.requests.borrow().is_empty());
    }
}

/// A blocking zone does not block when the cell holds an occupant the caller keeps.
#[test]
fn a_kept_occupant_unblocks_its_zone() {
    let lots = Lots { lots: vec![Rc::new(Lot(rect(4, 4, 4, 4)))], ..Lots::default() };
    let occupants = Occupants { accepted: vec![(4, 4)], ..Occupants::default() };
    let s = Services::install(lots, Zones(vec![((4, 4), 12)]), occupants, true, Some(3));
    let o = compute(&[(4, 4)], None);
    assert!(o.ok);
    assert!(!marked(&o.region.expect("a region"), 4, 4));
    assert_eq!(s.demolition.requests.borrow().len(), 1);
}

/// Only zone types 10..15 block: 1..9 and 16 do not. The zone bit is shifted modulo 32, so a
/// zone type of 42 lands on bit 10 and blocks too.
#[test]
fn which_zone_types_block() {
    for (zone, blocks) in [(1, false), (7, false), (9, false), (16, false), (31, false), (42, true), (40, false)] {
        let lots = Lots { lots: vec![Rc::new(Lot(rect(0, 0, 0, 0)))], ..Lots::default() };
        let _s = Services::install(lots, Zones(vec![((0, 0), zone)]), Occupants::default(), true, Some(0));
        assert_eq!(compute(&[(0, 0)], None).ok, !blocks, "zone {zone}");
    }
}

/// A region taller than 32 cells uses more than one word per row, and a mark lands in the word for
/// its z offset.
#[test]
fn tall_regions_use_several_words_per_row() {
    let lots = Lots { lots: vec![Rc::new(Lot(rect(10, 0, 11, 40)))], ..Lots::default() };
    let _s = Services::install(lots, Zones(vec![((11, 35), 3)]), Occupants::default(), true, Some(0));
    let r = compute(&[(10, 0)], None).region.expect("a region");
    assert_eq!(r.bounds, rect(10, 0, 12, 41));
    assert_eq!((r.width, r.height, r.row_word_count), (3, 42, 2));
    assert_eq!(r.rows[1], vec![0, 1 << 3]);
    assert!(marked(&r, 11, 35));
}

/// Cells at the far corner of a giant city are handled like any other.
#[test]
fn large_city_corner_cells() {
    let _s = Services::install(Lots::default(), Zones::default(), Occupants::default(), true, Some(0));
    let r = compute(&[(4000, 4090), (4095, 4095)], None).region.expect("a region");
    assert_eq!(r.bounds, rect(4000, 4090, 4096, 4096));
    assert_eq!((r.width, r.height, r.row_word_count), (97, 7, 1));
}

/// The high corner starts at 0, so cells at negative coordinates (outside any city) keep it at 0
/// and the region reaches from them to the origin.
#[test]
fn negative_cells_keep_the_high_corner_at_the_origin() {
    let _s = Services::install(Lots::default(), Zones::default(), Occupants::default(), true, Some(0));
    let r = compute(&[(-3, -2)], None).region.expect("a region");
    assert_eq!(r.bounds, rect(-3, -2, 0, 0));
    assert_eq!((r.width, r.height), (4, 3));
}
