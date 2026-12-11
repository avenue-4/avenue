//! How the burnt flora list scales: clearing it oldest-first and hearing that flora left the city must cost a
//! fixed amount of list work per occupant, so a big fire in a big city does not turn each removal into a walk
//! of the whole list.
use super::*;
use av_testkit::{FakeOccupant, FakeOccupantManager};
use framework::complexity::{assert_linear, grows_linearly};

thread_local! {
    /// List entries visited or moved by the burnt list since the last reset.
    static STEPS: Cell<u64> = const { Cell::new(0) };
}

/// Records `n` list entries visited or moved.
pub(super) fn count(n: usize) {
    let n = u64::try_from(n).unwrap();
    STEPS.with(|c| c.set(c.get() + n));
}

fn steps_since(f: impl FnOnce()) -> u64 {
    STEPS.with(|c| c.set(0));
    f();
    STEPS.with(Cell::get)
}

fn flora(x: usize, z: i32) -> Rc<dyn OccupantInterface> {
    FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, i32::try_from(x).unwrap(), z).occupant()
}

fn sim_with_burnt(n: usize) -> (Rc<FloraSimulator>, Rc<FakeOccupantManager>, Vec<Rc<dyn OccupantInterface>>) {
    let sim = FloraSimulator::new();
    let om = FakeOccupantManager::new().rc();
    let dynamic: Rc<dyn OccupantManagerInterface> = om.clone();
    *sim.occupant_manager.borrow_mut() = Some(dynamic);
    let occs: Vec<_> = (0..n).map(|i| flora(i, 0)).collect();
    for o in &occs {
        om.seed(o.clone());
        sim.burnt.borrow_mut().push(Some(o.clone()));
    }
    (sim, om, occs)
}

fn addr(o: &Rc<dyn OccupantInterface>) -> *const () {
    Rc::as_ptr(o).cast()
}

fn listed(s: &FloraSimulator) -> Vec<Option<*const ()>> {
    let list = s.burnt.borrow();
    (0..list.len()).map(|i| list[i].as_ref().map(addr)).collect()
}

/// Clears `n` burnt flora the way a long fire clean-up does: each day takes the oldest one, the city then
/// reports it gone, and a healthy tree is bulldozed somewhere else. Returns the list work it took.
fn steps_to_clear(n: usize) -> u64 {
    let (s, om, occs) = sim_with_burnt(n);
    let healthy: Vec<_> = (0..n).map(|i| flora(i, 1)).collect();
    let steps = steps_since(|| {
        for (burnt, tree) in occs.iter().zip(&healthy) {
            s.remove_burnt_flora(1);
            s.do_occupant_removed(Some(burnt), OCCUPANT_TYPE_FLORA);
            s.do_occupant_removed(Some(tree), OCCUPANT_TYPE_FLORA);
        }
    });
    assert!(s.burnt.borrow().is_empty());
    assert_eq!(om.removed.borrow().len(), n);
    steps
}

/// Removes `n` burnt flora newest-first through the city's removal notice. Returns the list work it took.
fn steps_to_drop_newest_first(n: usize) -> u64 {
    let (s, _om, occs) = sim_with_burnt(n);
    let steps = steps_since(|| {
        for o in occs.iter().rev() {
            s.do_occupant_removed(Some(o), OCCUPANT_TYPE_FLORA);
        }
    });
    assert!(s.burnt.borrow().is_empty());
    steps
}

/// Behaviour: a removal notice drops the first entry holding that occupant, an empty entry is matched by an
/// absent occupant, and an occupant that is not listed changes nothing; the rest keeps its order.
/// Why: the original searches the list front to back for the occupant pointer and erases the first match only.
#[test]
fn a_removal_notice_drops_the_first_matching_entry_only() {
    let s = FloraSimulator::new();
    let a = flora(0, 0);
    let b = flora(1, 0);
    let stranger = flora(2, 0);
    s.burnt.borrow_mut().extend([Some(a.clone()), None, Some(a.clone()), Some(b.clone())]);
    s.do_occupant_removed(Some(&a), OCCUPANT_TYPE_FLORA);
    assert_eq!(listed(&s), [None, Some(addr(&a)), Some(addr(&b))]);
    s.do_occupant_removed(Some(&stranger), OCCUPANT_TYPE_FLORA);
    assert_eq!(listed(&s), [None, Some(addr(&a)), Some(addr(&b))]);
    s.do_occupant_removed(None, OCCUPANT_TYPE_FLORA);
    assert_eq!(listed(&s), [Some(addr(&a)), Some(addr(&b))]);
    s.do_occupant_removed(Some(&a), OCCUPANT_TYPE_FLORA);
    assert_eq!(listed(&s), [Some(addr(&b))]);
    s.do_occupant_removed(Some(&a), OCCUPANT_TYPE_FLORA);
    assert_eq!(listed(&s), [Some(addr(&b))]);
}

/// Behaviour: after the oldest entry is taken, a removal notice for the same occupant finds it gone, and a
/// later push lists it again at the back. Why: the daily clean-up pops the front of the list, and the city's
/// removal notice for that occupant must not drop anything else.
#[test]
fn a_popped_occupant_is_no_longer_listed() {
    let (s, _om, occs) = sim_with_burnt(3);
    s.remove_burnt_flora(1);
    s.do_occupant_removed(Some(&occs[0]), OCCUPANT_TYPE_FLORA);
    assert_eq!(listed(&s), [Some(addr(&occs[1])), Some(addr(&occs[2]))]);
    s.burnt.borrow_mut().push(Some(occs[0].clone()));
    s.do_occupant_removed(Some(&occs[0]), OCCUPANT_TYPE_FLORA);
    assert_eq!(listed(&s), [Some(addr(&occs[1])), Some(addr(&occs[2]))]);
}

/// Behaviour: clearing burnt flora oldest-first, with a removal notice for each and for a healthy tree, does
/// list work proportional to the number of flora. Why: the list is a queue with a per-occupant count, so the
/// pop and both notices cost a fixed amount instead of a walk of the whole list.
#[test]
fn clearing_burnt_flora_scales_linearly() {
    let ratio = assert_linear("burnt flora clean-up", 100, steps_to_clear(100), 2000, steps_to_clear(2000));
    assert!(ratio <= 20.0 * framework::complexity::SLACK, "ratio {ratio}");
}

/// Behaviour: dropping listed flora newest-first still searches the list for each one, and the guardrail sees
/// that growth. Why: the original keeps the list in burn order and erases by position, so a notice for a
/// listed occupant walks to it; this negative control proves the step count measures those walks.
#[test]
fn clearing_guardrail_rejects_a_walk_per_listed_removal() {
    let small = steps_to_drop_newest_first(100);
    let large = steps_to_drop_newest_first(2000);
    assert!(!grows_linearly(100, small, 2000, large), "{small} -> {large}");
}
