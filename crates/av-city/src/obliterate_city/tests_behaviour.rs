//! Behaviour of the obliterate sequence: the occupant filter it demolishes with, the cell regions
//! it builds, the randomized cluster order, the isolated-removal, smoke-forming and final-cleanup
//! states, the tuning it reads and the messages that drive it.

use super::*;
use ::av_lib::load_save_help::RandomIterator;
use av_api::types::ResponseCurve_ResponseCurveData;
use av_testkit::{FakeOccupant, FakePropertyHolder, FakeValue, Msg, World};
use framework::libcxx::ByAddress;
use std::collections::BTreeSet;

/// Demolition calls: the region's bounds, width, height, word count, whether every bit is set, privilege, flags, water and whether a filter was passed.
#[derive(Default)]
struct Demolition {
    calls: RefCell<Vec<(GridRect<i32>, u32, u32, u32, bool, u64, u32, bool, bool)>>,
}
impl Object for Demolition {}
impl av_iface::FakeDemolitionInterface for Demolition {
    fn demolish_region(
        &self,
        first: bool,
        region: &CellRegion<i32>,
        privilege: Demolition_PrivilegeType,
        flags: u32,
        water: bool,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        cost: Option<&mut i64>,
        out: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        x: i32,
        y: i32,
    ) -> bool {
        assert!(first && cost.is_none() && out.is_none() && occupant.is_none() && (x, y) == (0, 0));
        let full = region.rows.iter().all(|r| r.iter().all(|w| *w == u32::MAX));
        self.calls.borrow_mut().push((
            region.bounds,
            region.width,
            region.height,
            region.row_word_count,
            full,
            privilege.0,
            flags,
            water,
            filter.is_some(),
        ));
        true
    }
}
impl Demolition {
    fn rects(&self) -> Vec<[i32; 4]> {
        self.calls.borrow().iter().map(|c| [c.0.x1, c.0.y1, c.0.x2, c.0.y2]).collect()
    }
}

/// Zone placements: bounds, zone type and the five flags.
#[derive(Default)]
struct Zones {
    calls: RefCell<Vec<(GridRect<i32>, i32, [bool; 5])>>,
}
impl Object for Zones {}
impl av_iface::FakeZoneManagerInterface for Zones {
    fn place_zone(
        &self,
        region: &mut CellRegion<i32>,
        zone_type: i32,
        a: bool,
        b: bool,
        c: bool,
        d: bool,
        e: bool,
        cost: Option<&mut i64>,
        count: Option<&mut i32>,
        lots: Option<&mut BTreeSet<ByAddress<Rc<dyn LotInterface>>>>,
    ) -> bool {
        assert!(cost.is_none() && count.is_none() && lots.is_none());
        self.calls.borrow_mut().push((region.bounds, zone_type, [a, b, c, d, e]));
        true
    }
}

/// An occupant manager whose cell queries find `found` occupants.
#[derive(Default)]
struct Occupants {
    found: Cell<usize>,
    queries: RefCell<Vec<([i32; 2], [i32; 2], bool, u32)>>,
    releases: Cell<u32>,
    removals: RefCell<Vec<(bool, bool, u32)>>,
}
impl Object for Occupants {}
impl av_iface::FakeOccupantManagerInterface for Occupants {
    fn get_occupants_by_standard_city_cells_filter(
        &self,
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        value: u32,
    ) -> bool {
        self.queries.borrow_mut().push((*cell.unwrap(), *cell2.unwrap(), filter.is_some(), value));
        for i in 0..self.found.get() {
            out.push(FakeOccupant::at_cell(1, i32::try_from(i).unwrap(), 0).occupant());
        }
        true
    }
    fn release_occupant_list(&self, _out: &mut Vec<Rc<dyn OccupantInterface>>) {
        self.releases.set(self.releases.get() + 1);
    }
    fn remove_occupants_filter(
        &self,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        shutdown: bool,
        value: u32,
    ) -> bool {
        self.removals.borrow_mut().push((filter.is_some(), shutdown, value));
        true
    }
}

/// A visual effect that records its stops.
#[derive(Default)]
struct Effect {
    stops: RefCell<Vec<u32>>,
}
impl Object for Effect {}
impl av_iface::FakeVisualEffectInterface for Effect {
    fn stop(&self, t: VisualEffectTransitionType) {
        self.stops.borrow_mut().push(t.0);
    }
}

struct Rig {
    world: World,
    city: Rc<ObliterateCity>,
    demolition: Rc<Demolition>,
    zones: Rc<Zones>,
    occupants: Rc<Occupants>,
}

/// An obliterate tool wired to fake services by hand (as init would), on a city of `cells` x `cells`, with a recording bus.
fn rig(cells: i32) -> Rig {
    let world = World::builder().bus().build();
    let city = ObliterateCity::new_rc();
    let demolition = Rc::new(Demolition::default());
    let zones = Rc::new(Zones::default());
    let occupants = Rc::new(Occupants::default());
    *city.filter.borrow_mut() = Some(ObliterateOccupantFilter::new() as Rc<dyn OccupantFilterInterface>);
    *city.demolition.borrow_mut() = Some(demolition.clone() as Rc<dyn DemolitionInterface>);
    *city.zone_manager.borrow_mut() = Some(zones.clone() as Rc<dyn ZoneManagerInterface>);
    *city.occupant_manager.borrow_mut() = Some(occupants.clone() as Rc<dyn OccupantManagerInterface>);
    city.set_s_max_cell_x((cells - 1).cast_unsigned());
    city.set_s_max_cell_z(cells - 1);
    city.set_s_city_rect(GridRect { x1: 0, y1: 0, x2: cells - 1, y2: cells - 1 });
    Rig { world, city, demolition, zones, occupants }
}

fn sent_ids(w: &World) -> Vec<u32> {
    w.sent().iter().map(|s| s.id).collect()
}

fn set_tuning(width: i32, smoke_us: i32, max_secs: f32) {
    THREAD_STATE.with(|t| {
        t.k_cluster_window_width.set(width);
        t.k_smoke_screen_formation_time.set(smoke_us);
        t.k_max_secs_before_total_blow_up.set(max_secs);
    });
}

/// A one-point curve: the wanted cluster count is `n` at any time.
fn want_clusters(n: f32) {
    K_NUM_CLUSTERS_VS_TIME.with(|c| {
        *c.borrow_mut() = ResponseCurve {
            data: vec![ResponseCurve_ResponseCurveData { x: 100.0, y: n, ..Default::default() }],
            count: 1,
        };
    });
}

/// A vector-mode iterator over the given clusters of a grid `grid` clusters wide.
fn vector_iterator(clusters: &[(u16, u16)], grid: i32) -> RandomIterator {
    let mut it = RandomIterator { valid: 1, flags: 0, ..Default::default() };
    it.cells = clusters.iter().map(|&(x, y)| (x << 8) | y).collect();
    it.rect.right = grid - 1;
    it
}

/// Behaviour: the filter leaves out exactly the two excluded occupant types and keeps every other type and every property holder.
/// Why: the obliterate sequence spares those two kinds of occupants and demolishes everything else.
#[test]
fn filter_excludes_exactly_two_types() {
    let f = ObliterateOccupantFilter::new();
    for t in OBLITERATE_EXCLUDED_TYPES {
        assert!(!f.is_occupant_type_included(t));
        assert!(f.is_occupant_type_included(t + 1));
        assert!(f.is_occupant_type_included(t - 1));
    }
    for t in [0, 1, 0x2781_28a0, 0xa823_821e, u32::MAX] {
        assert!(f.is_occupant_type_included(t));
    }
    assert!(f.is_property_holder_included(None));
}

/// Behaviour: an occupant is included by its type alone.
/// Why: the per-occupant check only forwards the occupant's type to the type check.
#[test]
fn filter_includes_occupants_by_type() {
    let f = ObliterateOccupantFilter::new();
    let spared = FakeOccupant::at_cell(OBLITERATE_EXCLUDED_TYPES[1], 0, 0).occupant();
    let doomed = FakeOccupant::at_cell(0x2781_28a0, 0, 0).occupant();
    assert!(!f.is_occupant_included(Some(&spared)));
    assert!(f.is_occupant_included(Some(&doomed)));
}

/// Behaviour: a null occupant is a crash, as in the original.
/// Why: the original reads the type without a check.
#[test]
#[should_panic(expected = "null cISC4Occupant")]
fn filter_panics_on_a_null_occupant() {
    ObliterateOccupantFilter::new().is_occupant_included(None);
}

/// Behaviour: a one-cell rectangle gives a 1 x 1 region of one full word.
/// Why: the region covers every cell of the rectangle.
#[test]
fn region_of_one_cell() {
    let r = GridRect { x1: 3, y1: 4, x2: 3, y2: 4 };
    let g = obliterate_region(&r);
    assert_eq!((g.bounds, g.width, g.height, g.row_word_count, g.unused_10), (r, 1, 1, 1, 0));
    assert_eq!(g.rows, vec![vec![u32::MAX]]);
}

/// Behaviour: each row has ceil(height / 32) words, all bits set, and there is one row per column.
/// Why: the region is a bit set of 32 cells per word.
#[test]
fn region_word_counts_follow_the_height() {
    for (h, words) in [(1, 1), (31, 1), (32, 1), (33, 2), (64, 2), (65, 3), (256, 8)] {
        let g = obliterate_region(&GridRect { x1: 5, y1: 10, x2: 7, y2: 9 + h });
        assert_eq!((g.width, g.height, g.row_word_count), (3, h.cast_unsigned(), words), "height {h}");
        assert_eq!(g.rows.len(), 3);
        assert!(g.rows.iter().all(|r| r.len() == words as usize && r.iter().all(|w| *w == u32::MAX)));
    }
}

/// Behaviour: an empty height (bottom just above top) gives rows of no words.
/// Why: the word count formula gives 0 for a height of 0.
#[test]
fn region_of_empty_height_has_no_words() {
    let g = obliterate_region(&GridRect { x1: 0, y1: 5, x2: 1, y2: 4 });
    assert_eq!((g.width, g.height, g.row_word_count), (2, 0, 0));
    assert_eq!(g.rows, vec![Vec::<u32>::new(), Vec::new()]);
}

/// Behaviour: a new tool carries the obliterate id and cursor, an idle state, no services and an iterator in its constructor setup.
/// Why: the view manager finds the tool by id, and init expects the constructor's iterator setup.
#[test]
fn new_tool_is_idle() {
    for c in [ObliterateCity::new(), ObliterateCity::default()] {
        assert_eq!((c.base.id.get(), c.base.cursor_id.get()), (OBLITERATE_ID, OBLITERATE_CURSOR_ID));
        assert_eq!(c.st.get(), ObliterateState::default());
        assert!(c.filter.borrow().is_none() && c.demolition.borrow().is_none());
        assert!(c.finale_effect.borrow().is_none());
        let it = c.ri.borrow();
        assert_eq!((it.valid, it.flags, it.state, it.step), (1, 1, 1, 1));
        assert!(c.target().is_none(), "outside an Rc there is no message target");
    }
    assert!(ObliterateCity::new_rc().target().is_some());
}

/// Behaviour: the message-target IID is accepted without a reference; the base IIDs add one; anything else is refused.
/// Why: the message-target face is an embedded subobject in the original.
#[test]
fn accepts_iid() {
    let c = ObliterateCity::new();
    assert!(c.accepts_iid(IID_OBLITERATE_MESSAGE_TARGET));
    assert_eq!(c.base.ref_count.get(), 0);
    assert!(c.accepts_iid(framework::object::IID_OBJECT));
    assert_eq!(c.base.ref_count.get(), 1);
    assert!(!c.accepts_iid(0xdead_beef));
    assert!(!c.accepts_iid(0));
    assert_eq!(c.base.ref_count.get(), 1);
    assert_eq!(c.add_ref(), 2);
    assert_eq!(c.release(), 1);
}

/// Behaviour: every key and left-mouse event is swallowed, Escape included (it ends input, a no-op without a view).
/// Why: the player cannot interact with the city while it is obliterated.
#[test]
fn input_is_swallowed() {
    let c = ObliterateCity::new();
    for k in [27, 13, 0, u32::MAX] {
        assert!(c.on_key_down(k, 0));
    }
    assert!(c.on_mouse_down_l(1, 2, 0) && c.on_mouse_move(-1, -1, 7) && c.on_mouse_up_l(0, 0, 0));
}

/// Behaviour: in the end state ticks are ignored; in an unknown state they only add to the elapsed time, wrapping at 32 bits.
/// Why: once the sequence ended nothing must run; the timer is a 32-bit microsecond counter.
#[test]
fn ticks_in_end_and_idle_states() {
    let c = ObliterateCity::new();
    c.set_s_state(4);
    c.do_animation_tick(1000);
    assert_eq!(c.s_elapsed_us(), 0);
    c.set_s_state(0);
    c.do_animation_tick(5);
    c.do_animation_tick(u32::MAX);
    assert_eq!((c.s_state(), c.s_elapsed_us()), (0, 4));
}

/// Behaviour: going to the end state posts the end message once; a second call does nothing.
/// Why: the game leaves the obliterate mode on that single message.
#[test]
fn end_state_posts_once() {
    let r = rig(4);
    r.city.go_to_end_state();
    r.city.go_to_end_state();
    assert_eq!(r.city.s_state(), 4);
    assert_eq!(sent_ids(&r.world), vec![MSG_OBLITERATE_END]);
    assert!(r.world.sent()[0].posted);
}

/// Behaviour: without a message server the end state is still reached, silently.
/// Why: posting is skipped when the bus is absent.
#[test]
fn end_state_without_bus() {
    let _w = World::builder().build();
    let c = ObliterateCity::new();
    c.go_to_end_state();
    assert_eq!(c.s_state(), 4);
}

/// Behaviour: in vector mode the iterator hands out its packed clusters in order and is exhausted after the last one.
/// Why: isolated removal destroys the city in that shuffled order.
#[test]
fn cluster_iterator_vector_mode() {
    let mut it = vector_iterator(&[(0, 1), (2, 0), (1, 2)], 3);
    assert_eq!(next_cluster(&mut it), Some((0, 1)));
    assert_eq!(next_cluster(&mut it), Some((2, 0)));
    assert_eq!(it.valid, 1);
    assert_eq!(next_cluster(&mut it), Some((1, 2)));
    assert_eq!(it.valid, 2, "exhausted right after the last cluster");
    assert_eq!(next_cluster(&mut it), None);
}

/// Behaviour: an empty vector or an exhausted iterator yields nothing and marks it exhausted.
/// Why: the removal loop stops on the first `None`.
#[test]
fn cluster_iterator_exhaustion() {
    let mut empty = vector_iterator(&[], 1);
    assert_eq!(next_cluster(&mut empty), None);
    assert_eq!(empty.valid, 2);
    let mut done = vector_iterator(&[(1, 1)], 2);
    done.valid = 2;
    assert_eq!(next_cluster(&mut done), None);
    assert_eq!(done.counter_30, 0, "nothing is consumed");
}

/// Behaviour: in prime mode the iterator steps `(step + current) % N` and maps the position to the rectangle's column and row, visiting all N cells once.
/// Why: large grids use a coprime stride instead of a shuffled vector.
#[test]
fn cluster_iterator_prime_mode() {
    let mut it = RandomIterator { valid: 1, flags: 1, modulus: 6, step: 5, current: 0, ..Default::default() };
    it.rect.left = 1;
    it.rect.top = 2;
    it.rect.right = 3;
    let mut got = Vec::new();
    while let Some(c) = next_cluster(&mut it) {
        got.push(c);
    }
    assert_eq!(got, vec![(3, 3), (2, 3), (1, 3), (3, 2), (2, 2), (1, 2)]);
    assert_eq!(it.valid, 2);
    assert_eq!(next_cluster(&mut it), None);
}

/// Behaviour: the rectangle check asks for the occupants of its cells through the filter with argument 1, releases the list, and answers whether any were found.
/// Why: sparks are shown over clusters that still had something on them.
#[test]
fn cell_rect_occupied_query() {
    let r = rig(16);
    let rect = GridRect { x1: 1, y1: 2, x2: 3, y2: 4 };
    assert!(!r.city.is_cell_rect_occupied(&rect));
    r.occupants.found.set(2);
    assert!(r.city.is_cell_rect_occupied(&rect));
    assert_eq!(*r.occupants.queries.borrow(), vec![([1, 2], [3, 4], true, 1), ([1, 2], [3, 4], true, 1)]);
    assert_eq!(r.occupants.releases.get(), 2);
}

/// Behaviour: obliterating a rectangle demolishes its full region (privilege 0, flags 0x2000, no water, with the filter); the zoned form also places zone 0 with four trues and a false.
/// Why: the final pass also clears the zoning of the whole city.
#[test]
fn obliterate_rectangle_with_and_without_zone() {
    let r = rig(16);
    let rect = GridRect { x1: 0, y1: 0, x2: 15, y2: 15 };
    r.city.obliterate_cell_rect(&rect, false);
    assert!(r.zones.calls.borrow().is_empty());
    r.city.obliterate_cell_rect(&rect, true);
    let d = r.demolition.calls.borrow();
    assert_eq!(d.len(), 2);
    assert_eq!(d[0], (rect, 16, 16, 1, true, 0, 0x2000, false, true));
    assert_eq!(*r.zones.calls.borrow(), vec![(rect, 0, [true, true, true, true, false])]);
}

/// Behaviour: isolated removal takes as many clusters as the curve asks for, clips each to the city, and shows sparks on the first cluster and after every six quiet ones.
/// Why: the city is eaten cluster by cluster, with sparks spread over the quiet ones.
#[test]
fn isolated_removal_clips_and_counts_sparks() {
    let r = rig(10);
    set_tuning(4, 1_000_000, 100.0);
    want_clusters(9.0);
    let all: Vec<(u16, u16)> = (0..3).flat_map(|x| (0..3).map(move |y| (x, y))).collect();
    *r.city.ri.borrow_mut() = vector_iterator(&all, 3);
    r.city.do_isolated_removal();
    let expected: Vec<[i32; 4]> = all
        .iter()
        .map(|&(x, y)| {
            let (x1, y1) = (i32::from(x) * 4, i32::from(y) * 4);
            [x1, y1, (x1 + 3).min(9), (y1 + 3).min(9)]
        })
        .collect();
    assert_eq!(r.demolition.rects(), expected);
    assert_eq!((r.city.s_clusters_done(), r.city.s_clusters_removed()), (9, 9));
    assert_eq!(r.occupants.queries.borrow().len(), 7, "no query on the first and the eighth cluster");
    assert_eq!(r.city.s_clusters_since_sparks(), 1);
    assert_eq!(r.city.s_state(), 0, "still removing (the state is only changed by the tick dispatch or the smoke)");
    r.city.do_isolated_removal();
    assert_eq!(r.demolition.rects().len(), 9, "the curve asks for nothing more");
}

/// Behaviour: when every cluster still has occupants, sparks show over each of them.
/// Why: an occupied cluster always gets sparks.
#[test]
fn isolated_removal_sparks_over_occupied_clusters() {
    let r = rig(8);
    set_tuning(4, 1_000_000, 100.0);
    want_clusters(4.0);
    r.occupants.found.set(1);
    *r.city.ri.borrow_mut() = vector_iterator(&[(0, 0), (1, 0), (0, 1), (1, 1)], 2);
    r.city.do_isolated_removal();
    assert_eq!(r.city.s_clusters_since_sparks(), 0);
    assert_eq!(r.city.s_clusters_removed(), 4);
}

/// Behaviour: when the clusters run out before the curve's count, the smoke-screen state starts.
/// Why: nothing is left to remove one by one.
#[test]
fn isolated_removal_running_out_starts_the_smoke() {
    let r = rig(8);
    set_tuning(4, 1_000_000, 100.0);
    want_clusters(20.0);
    *r.city.ri.borrow_mut() = vector_iterator(&[(0, 0), (1, 1)], 2);
    r.city.set_s_smoke_elapsed_us(55);
    r.city.do_isolated_removal();
    assert_eq!(r.demolition.rects().len(), 2);
    assert_eq!((r.city.s_state(), r.city.s_smoke_elapsed_us()), (2, 0));
    assert!(r.city.finale_effect.borrow().is_none(), "no effects manager, no finale effect");
}

/// Behaviour: once the elapsed time reaches the curve's maximum, the smoke starts without removing any cluster.
/// Why: past that time the rest of the city goes at once.
#[test]
fn isolated_removal_past_the_maximum_time() {
    let r = rig(8);
    set_tuning(4, 1_000_000, 5.0);
    want_clusters(20.0);
    *r.city.ri.borrow_mut() = vector_iterator(&[(0, 0)], 1);
    r.city.set_s_elapsed_us(5_000_000);
    r.city.do_isolated_removal();
    assert!(r.demolition.rects().is_empty());
    assert_eq!(r.city.s_state(), 2);
}

/// Behaviour: the smoke accumulates until the formation time, then removes every filtered occupant, obliterates and unzones the whole city, enters state 3 and restarts the cleanup timer.
/// Why: the smoke screen hides the final mass removal.
#[test]
fn smoke_forming_waits_then_clears_the_city() {
    let r = rig(12);
    set_tuning(4, 1000, 100.0);
    r.city.set_s_state(2);
    r.city.set_s_final_cleanup_elapsed_us(77);
    r.city.do_smoke_screen_forming(400);
    r.city.do_smoke_screen_forming(599);
    assert_eq!((r.city.s_state(), r.city.s_smoke_elapsed_us()), (2, 999));
    assert!(r.occupants.removals.borrow().is_empty());
    r.city.do_smoke_screen_forming(1);
    assert_eq!((r.city.s_state(), r.city.s_final_cleanup_elapsed_us()), (3, 0));
    assert_eq!(*r.occupants.removals.borrow(), vec![(true, true, 0)]);
    let all = GridRect { x1: 0, y1: 0, x2: 11, y2: 11 };
    assert_eq!(r.demolition.rects(), vec![[0, 0, 11, 11]]);
    assert_eq!(*r.zones.calls.borrow(), vec![(all, 0, [true, true, true, true, false])]);
}

/// Behaviour: a negative formation time compares as a huge unsigned one, so the smoke never ends by time.
/// Why: the original compares the two without sign.
#[test]
fn smoke_threshold_is_unsigned() {
    let r = rig(4);
    set_tuning(4, -1, 100.0);
    r.city.set_s_state(2);
    r.city.do_smoke_screen_forming(u32::MAX - 1);
    assert_eq!(r.city.s_state(), 2);
}

/// Behaviour: the final cleanup waits for a live finale effect until just over 20 s, then stops it with transition 0, drops it and ends the sequence.
/// Why: the finale plays out before the game leaves the obliterate mode.
#[test]
fn final_cleanup_waits_for_the_effect() {
    let r = rig(4);
    let fx = Rc::new(Effect::default());
    *r.city.finale_effect.borrow_mut() = Some(fx.clone() as Rc<dyn VisualEffectInterface>);
    r.city.set_s_state(3);
    r.city.do_final_clean_up(10_000_000);
    r.city.do_final_clean_up(10_000_000);
    assert_eq!(r.city.s_state(), 3);
    assert!(r.city.finale_effect.borrow().is_some() && fx.stops.borrow().is_empty());
    assert!(sent_ids(&r.world).is_empty());
    r.city.do_final_clean_up(1);
    assert_eq!(*fx.stops.borrow(), vec![0]);
    assert!(r.city.finale_effect.borrow().is_none());
    assert_eq!(r.city.s_state(), 4);
    assert_eq!(sent_ids(&r.world), vec![MSG_OBLITERATE_END]);
}

/// Behaviour: without a finale effect the final cleanup ends the sequence at once; in the end state it does nothing more.
/// Why: there is nothing to wait for.
#[test]
fn final_cleanup_without_effect_ends_at_once() {
    let r = rig(4);
    r.city.set_s_state(3);
    r.city.do_final_clean_up(0);
    assert_eq!(r.city.s_state(), 4);
    r.city.do_final_clean_up(30_000_000);
    assert_eq!(sent_ids(&r.world), vec![MSG_OBLITERATE_END]);
}

/// Behaviour: the tick dispatches on the state: removal (1) moves on to the smoke (2), the smoke accumulates, and the cleanup (3) ends.
/// Why: the animation tick drives the whole sequence.
#[test]
fn ticks_dispatch_on_the_state() {
    let r = rig(4);
    set_tuning(4, 1_000_000, 0.0);
    r.city.set_s_state(1);
    r.city.do_animation_tick(10);
    assert_eq!(r.city.s_state(), 2);
    r.city.do_animation_tick(30);
    assert_eq!((r.city.s_state(), r.city.s_smoke_elapsed_us(), r.city.s_elapsed_us()), (2, 30, 40));
    r.city.set_s_state(3);
    r.city.do_animation_tick(1);
    assert_eq!(r.city.s_state(), 4);
}

/// Behaviour: the animation tick message feeds its data word 2 (low 32 bits) to the tick; other messages are accepted and ignored.
/// Why: the animation tick manager carries the elapsed microseconds in data 2.
#[test]
fn tick_message_feeds_the_elapsed_time() {
    let r = rig(4);
    let t: &dyn MessageTarget2Interface = &*r.city;
    assert!(t.do_message(&Msg::new().data(2, 7).message(MSG_ANIMATION_TICK)));
    assert!(t.do_message(&Msg::new().data(2, (1 << 32) | 5).message(MSG_ANIMATION_TICK)));
    assert!(t.do_message(&Msg::new().data(2, 1000).message(0x1234_5678)));
    assert_eq!(r.city.s_elapsed_us(), 12);
}

/// Behaviour: the finale-done message without a finale effect is ignored; with one it drops the effect (without stopping it) and ends the sequence.
/// Why: the effect finished by itself, so only the end remains.
#[test]
fn finale_done_message_ends_the_sequence() {
    let r = rig(4);
    let t: &dyn MessageTarget2Interface = &*r.city;
    r.city.set_s_state(3);
    assert!(t.do_message(&Msg::new().message(MSG_FINALE_DONE)));
    assert_eq!(r.city.s_state(), 3);
    let fx = Rc::new(Effect::default());
    *r.city.finale_effect.borrow_mut() = Some(fx.clone() as Rc<dyn VisualEffectInterface>);
    assert!(t.do_message(&Msg::new().message(MSG_FINALE_DONE)));
    assert!(r.city.finale_effect.borrow().is_none());
    assert!(fx.stops.borrow().is_empty());
    assert_eq!(r.city.s_state(), 4);
    assert_eq!(sent_ids(&r.world), vec![MSG_OBLITERATE_END]);
}

/// Behaviour: tuning sets the cluster window width and the smoke time (seconds to microseconds, truncated); an absent smoke property gives 0, an absent width keeps the current one.
/// Why: the original's smoke local starts at 0, while the width is read into the current value.
#[test]
fn tuning_applies_width_and_smoke_time() {
    set_tuning(8, 250_000, 0.0);
    let h = FakePropertyHolder::default();
    h.set(PROP_CLUSTER_WINDOW_WIDTH, FakeValue::Sint32(6));
    h.set(PROP_SMOKE_SCREEN_FORMATION_TIME, FakeValue::Float32(1.5));
    ObliterateCity::apply_tuning(&h);
    THREAD_STATE.with(|t| {
        assert_eq!(t.k_cluster_window_width.get(), 6);
        assert_eq!(t.k_smoke_screen_formation_time.get(), 1_500_000);
        assert_eq!(t.k_max_secs_before_total_blow_up.get(), 0.0, "no curve property, no maximum");
    });
    ObliterateCity::apply_tuning(&FakePropertyHolder::default());
    THREAD_STATE.with(|t| {
        assert_eq!(t.k_cluster_window_width.get(), 6);
        assert_eq!(t.k_smoke_screen_formation_time.get(), 0);
    });
}

/// Behaviour: static init does nothing once the statics are set up; static shutdown clears the flag.
/// Why: the tuning is read once per game run, and the app's shutdown callback resets it.
#[test]
fn static_init_runs_once() {
    INITED.with(|c| c.set(true));
    assert!(ObliterateCity::static_init(), "no app needed when already initialised");
    assert!(ObliterateCity::static_shutdown());
    assert!(!INITED.with(Cell::get));
    assert!(ObliterateCity::static_shutdown_cb(std::ptr::null_mut()));
    obliterate_city_static_init();
}

/// Behaviour: shutting down a tool that was never initialised does nothing and answers true; dropping it is safe.
/// Why: shutdown is guarded by the initialised flag.
#[test]
fn shutdown_without_init() {
    let r = rig(4);
    assert!(r.city.shutdown());
    assert!(r.city.filter.borrow().is_some(), "nothing was undone");
    assert!(sent_ids(&r.world).is_empty());
    drop(ObliterateCity::new());
}
