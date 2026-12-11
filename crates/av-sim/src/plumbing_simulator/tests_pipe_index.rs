//! The pipe list's index: which entry a removal takes, that the list keeps its order, and how much index
//! work bulldozing a whole pipe network costs.
use super::tests_support::*;
use super::*;
use framework::complexity::{assert_linear, grows_linearly};

thread_local! {
    /// Writes to the pipe index since the last reset.
    static WRITES: Cell<u64> = const { Cell::new(0) };
}

/// Records `n` writes to the pipe index.
pub(super) fn count(n: usize) {
    let n = u64::try_from(n).unwrap();
    WRITES.with(|c| c.set(c.get() + n));
}

fn writes_since(f: impl FnOnce()) -> u64 {
    WRITES.with(|c| c.set(0));
    f();
    WRITES.with(Cell::get)
}

fn addr(p: &Rc<dyn NetworkOccupantInterface>) -> *const () {
    Rc::as_ptr(p).cast()
}

fn listed(r: &Rig) -> Vec<Option<*const ()>> {
    r.s.pipes.borrow().iter().map(|p| p.as_ref().map(addr)).collect()
}

fn of(ps: &[&Rc<dyn NetworkOccupantInterface>]) -> Vec<Option<*const ()>> {
    ps.iter().map(|p| Some(addr(p))).collect()
}

/// `n` pipes spread over the rig's 32 x 32 cells.
fn pipes(n: usize) -> Vec<Rc<dyn NetworkOccupantInterface>> {
    (0..n)
        .map(|i| {
            let i = i32::try_from(i).unwrap();
            dyn_pipe(&pipe(i % 32, (i / 32) % 32, &[]))
        })
        .collect()
}

/// Behaviour: removing pipes from the middle keeps the others in the order they were laid and findable, and a
/// removed pipe laid again goes to the back. Why: the original erases a pipe from its list by position and
/// appends new pipes, and that order is the one the funding shuffle and the save see.
#[test]
fn removing_middle_pipes_keeps_order_and_lookup() {
    let r = rig();
    let ps = pipes(5);
    for p in &ps {
        r.s.do_pipe_changed(p, true);
    }
    r.s.do_pipe_changed(&ps[1], false);
    r.s.do_pipe_changed(&ps[3], false);
    assert_eq!(listed(&r), of(&[&ps[0], &ps[2], &ps[4]]));
    r.s.do_pipe_changed(&ps[3], true);
    assert_eq!(listed(&r), of(&[&ps[0], &ps[2], &ps[4], &ps[3]]));
    r.s.do_pipe_changed(&ps[0], false);
    assert_eq!(listed(&r), of(&[&ps[2], &ps[4], &ps[3]]));
    assert_eq!(PlumbingSimulatorInterface::get_num_pipes(&*r.s), 3);
    r.s.do_pipe_changed(&ps[4], false);
    r.s.do_pipe_changed(&ps[2], false);
    assert_eq!(listed(&r), of(&[&ps[3]]));
    r.s.do_pipe_changed(&ps[3], false);
    assert!(listed(&r).is_empty());
    assert_eq!(PlumbingSimulatorInterface::get_num_pipes(&*r.s), 0);
}

/// Behaviour: a pipe listed twice (a save can hold the same pipe twice, and null entries) is removed from its
/// first entry each time, and once no entry holds it a removal changes nothing. Why: the original searches the
/// list front to back for the pipe pointer and erases the first match.
#[test]
fn a_pipe_listed_twice_is_removed_from_its_first_entry() {
    let r = rig();
    let ps = pipes(3);
    let (a, b, c) = (&ps[0], &ps[1], &ps[2]);
    for p in [Some(b), None, Some(a), Some(c), Some(a)] {
        r.s.append_pipe(p.cloned());
    }
    r.s.set_num_pipes(5);
    r.s.do_pipe_changed(b, false);
    assert_eq!(listed(&r), [None, Some(addr(a)), Some(addr(c)), Some(addr(a))]);
    r.s.do_pipe_changed(a, false);
    assert_eq!(listed(&r), [None, Some(addr(c)), Some(addr(a))]);
    r.s.do_pipe_changed(a, false);
    assert_eq!(listed(&r), [None, Some(addr(c))]);
    r.s.do_pipe_changed(a, false);
    assert_eq!(listed(&r), [None, Some(addr(c))]);
    assert_eq!(PlumbingSimulatorInterface::get_num_pipes(&*r.s), 2);
    r.s.do_pipe_changed(a, true);
    assert_eq!(listed(&r), [None, Some(addr(c)), Some(addr(a))]);
}

/// Lays `n` pipes and bulldozes them oldest-first. Returns the index writes it took.
fn writes_to_bulldoze(n: usize) -> u64 {
    let r = rig();
    let ps = pipes(n);
    let writes = writes_since(|| {
        for p in &ps {
            r.s.do_pipe_changed(p, true);
        }
        for p in &ps {
            r.s.do_pipe_changed(p, false);
        }
    });
    assert!(listed(&r).is_empty());
    writes
}

/// Behaviour: laying a pipe network and bulldozing it oldest-first does index work proportional to the number
/// of pipes. Why: each entry carries a stamp, so a removal finds its position by a binary search and rewrites
/// no other pipe's index entry.
#[test]
fn bulldozing_every_pipe_scales_linearly() {
    let ratio = assert_linear("pipe index writes", 100, writes_to_bulldoze(100), 2000, writes_to_bulldoze(2000));
    assert!(ratio <= 20.0 * framework::complexity::SLACK, "ratio {ratio}");
}

/// Behaviour (negative control): re-indexing every remaining pipe after each removal is caught by the same
/// count. Why: a guardrail that cannot fail proves nothing; the old index rewrote every later pipe this way.
#[test]
fn bulldozing_guardrail_rejects_a_reindex_per_removal() {
    let writes = |n: usize| {
        let r = rig();
        let ps = pipes(n);
        for p in &ps {
            r.s.do_pipe_changed(p, true);
        }
        writes_since(|| {
            for p in &ps {
                r.s.do_pipe_changed(p, false);
                r.s.reindex_pipes();
            }
        })
    };
    let (small, large) = (writes(100), writes(2000));
    assert!(!grows_linearly(100, small, 2000, large), "{small} -> {large}");
}
