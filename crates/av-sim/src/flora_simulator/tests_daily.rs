//! The flora simulator's daily step and the list of burnt flora: how fast burnt flora is cleared away, and what happens when an occupant leaves the city.
use super::*;
use av_testkit::{FakeOccupant, FakeOccupantManager};

/// A simulator with `n` burnt flora occupants in its list, all in the fake occupant manager.
fn sim_with_burnt(n: usize) -> (Rc<FloraSimulator>, Rc<FakeOccupantManager>, Vec<Rc<dyn OccupantInterface>>) {
    let sim = FloraSimulator::new();
    let om = FakeOccupantManager::new().rc();
    let dynamic: Rc<dyn OccupantManagerInterface> = om.clone();
    *sim.occupant_manager.borrow_mut() = Some(dynamic);
    let mut occs = Vec::new();
    for i in 0..n {
        let o = FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, i32::try_from(i).unwrap(), 0).occupant();
        om.seed(o.clone());
        sim.burnt.borrow_mut().push(Some(o.clone()));
        occs.push(o);
    }
    (sim, om, occs)
}

fn same(a: &Rc<dyn OccupantInterface>, b: &Rc<dyn OccupantInterface>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

fn removed_count(om: &FakeOccupantManager) -> usize {
    om.removed.borrow().len()
}

/// Behaviour: a day that does not complete the day fraction only advances it, and no burnt flora is removed. Why: the original adds the days-per-day value to an accumulator and only counts a removal day once it reaches 1.
#[test]
fn daily_below_one_only_advances_the_fraction() {
    let (s, om, _occs) = sim_with_burnt(3);
    s.set_days_per_day(0.25);
    s.set_day_fraction(0.5);
    s.do_daily_simulation();
    assert_eq!(s.day_fraction(), 0.75);
    assert_eq!(s.burnt_to_remove(), 0.0);
    assert_eq!(removed_count(&om), 0);
    assert_eq!(s.burnt.borrow().len(), 3);
}

/// Behaviour: when the fraction reaches 1, it drops by 1 and the removal allowance grows by the removals per day; the whole part of the allowance is removed from the front of the burnt list. Why: the original clears a few burnt flora a day, the oldest first: 4 of 6 here.
#[test]
fn daily_removes_the_whole_allowance_from_the_front() {
    let (s, om, occs) = sim_with_burnt(6);
    s.set_days_per_day(0.5);
    s.set_day_fraction(0.5);
    s.set_removals_per_day(4.0);
    s.do_daily_simulation();
    assert_eq!(s.day_fraction(), 0.0);
    assert_eq!(s.burnt_to_remove(), 0.0);
    assert_eq!(s.burnt.borrow().len(), 2);
    let removed = om.removed.borrow();
    assert_eq!(removed.len(), 4);
    for (r, o) in removed.iter().zip(&occs) {
        assert!(same(r, o), "oldest first");
    }
}

/// Behaviour: with fewer burnt flora than the allowance, the list is emptied and the allowance is still reduced by the whole amount. Why: the original subtracts the whole part from the accumulator before it calls the removal loop, which stops when the list is empty.
#[test]
fn daily_with_a_short_list_empties_it() {
    let (s, om, _occs) = sim_with_burnt(2);
    s.set_days_per_day(1.0);
    s.set_removals_per_day(4.0);
    s.do_daily_simulation();
    assert!(s.burnt.borrow().is_empty());
    assert_eq!(removed_count(&om), 2);
    assert_eq!(s.burnt_to_remove(), 0.0);
}

/// Behaviour: a fractional removal rate carries its remainder to the next day: 2.5 a day removes 2, then 3. Why: the original keeps the fractional part of the allowance in its accumulator.
#[test]
fn daily_carries_the_fraction_of_the_allowance() {
    let (s, om, _occs) = sim_with_burnt(7);
    s.set_days_per_day(1.0);
    s.set_removals_per_day(2.5);
    s.do_daily_simulation();
    assert_eq!(removed_count(&om), 2);
    assert_eq!(s.burnt_to_remove(), 0.5);
    s.do_daily_simulation();
    assert_eq!(removed_count(&om), 5);
    assert_eq!(s.burnt_to_remove(), 0.0);
    assert_eq!(s.burnt.borrow().len(), 2);
}

/// Behaviour: an allowance of 1 or more left over from before is used even on a day that does not reach the fraction. Why: the original tests the allowance after the fraction step whichever branch it took.
#[test]
fn daily_uses_a_pending_allowance() {
    let (s, om, _occs) = sim_with_burnt(3);
    s.set_days_per_day(0.1);
    s.set_day_fraction(0.0);
    s.set_burnt_to_remove(1.5);
    s.do_daily_simulation();
    assert_eq!(removed_count(&om), 1);
    assert_eq!(s.burnt_to_remove(), 0.5);
}

/// Behaviour: with an empty burnt list a day removes nothing and does not touch the manager. Why: the removal loop stops at once on an empty list.
#[test]
fn daily_with_nothing_burnt_removes_nothing() {
    let (s, om, _occs) = sim_with_burnt(0);
    s.set_days_per_day(1.0);
    s.do_daily_simulation();
    assert_eq!(removed_count(&om), 0);
}

/// Behaviour: removing zero burnt flora does nothing, and asking for more than the list holds empties it. Why: the original loops while the count is not zero and the list is not empty.
#[test]
fn remove_burnt_flora_counts() {
    let (s, om, _occs) = sim_with_burnt(3);
    s.remove_burnt_flora(0);
    assert_eq!(removed_count(&om), 0);
    s.remove_burnt_flora(10);
    assert_eq!(removed_count(&om), 3);
    assert!(s.burnt.borrow().is_empty());
}

/// Behaviour: a flora occupant that leaves the city is dropped from the burnt list, and the others stay in order. Why: the original searches the list for the occupant and erases its entry, so a removed occupant is never removed twice.
#[test]
fn occupant_removed_leaves_the_burnt_list() {
    let (s, _om, occs) = sim_with_burnt(3);
    s.do_occupant_removed(Some(&occs[1]), OCCUPANT_TYPE_FLORA);
    let list = s.burnt.borrow();
    assert_eq!(list.len(), 2);
    assert!(same(list[0].as_ref().unwrap(), &occs[0]));
    assert!(same(list[1].as_ref().unwrap(), &occs[2]));
}

/// Behaviour: only flora occupants count: an occupant removal of another type leaves the list alone. Why: the original returns at once unless the occupant type is the flora type.
#[test]
fn occupant_removed_of_another_type_is_ignored() {
    let (s, _om, occs) = sim_with_burnt(2);
    s.do_occupant_removed(Some(&occs[0]), 0x2781_28a0);
    assert_eq!(s.burnt.borrow().len(), 2);
}

/// Behaviour: an occupant that is not in the burnt list changes nothing. Why: the original erases only on a match.
#[test]
fn occupant_removed_that_is_not_burnt_is_ignored() {
    let (s, _om, _occs) = sim_with_burnt(2);
    let other = FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 9, 9).occupant();
    s.do_occupant_removed(Some(&other), OCCUPANT_TYPE_FLORA);
    assert_eq!(s.burnt.borrow().len(), 2);
}

/// Behaviour: with flora disabled the monthly step does nothing, not even moving the cell iterator. Why: the original returns at once when its enabled flag is clear.
#[test]
fn monthly_does_nothing_when_flora_is_disabled() {
    let s = FloraSimulator::new();
    s.set_flora_enabled(0);
    s.set_cells_per_month(5);
    s.do_monthly_simulation();
    assert_eq!(s.st.borrow().iterator.counter_30, 0);
}

/// Behaviour: turning flora on when it is already on changes nothing; turning it on from off just sets the flag. Why: the original compares first, and only turning it off has to demolish the flora.
#[test]
fn enable_flora_on() {
    let s = FloraSimulator::new();
    s.enable_flora(true);
    assert_eq!(s.flora_enabled(), 1);
    s.set_flora_enabled(0);
    s.enable_flora(true);
    assert_eq!(s.flora_enabled(), 1);
}
