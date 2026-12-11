//! The flat walk list visits exactly the controllers, in exactly the order, that a per-frame copy of
//! the table would, across adds, removals and changes made by the visited controllers themselves.
use super::*;

fn ctl() -> Rc<dyn AutomataControllerInterface> {
    AutomataAttractor::zeroed() as Rc<dyn AutomataControllerInterface>
}

fn id(c: &Rc<dyn AutomataControllerInterface>) -> usize {
    Rc::as_ptr(c).cast::<()>() as usize
}

fn add(m: &AutomataControllerManager, key: usize, c: &Rc<dyn AutomataControllerInterface>) {
    let mut t = m.controllers_mut();
    t.insert(key, OccupantControllers::default());
    t.get_mut(&key).expect("node").controllers.push(c.clone());
}

fn remove(m: &AutomataControllerManager, key: usize, c: &Rc<dyn AutomataControllerInterface>) {
    let mut t = m.controllers_mut();
    let node = t.get_mut(&key).expect("node");
    let i = node.controllers.iter().position(|x| Rc::ptr_eq(x, c)).expect("present");
    node.controllers.remove(i);
}

/// The walk the manager used before the flat list: a key snapshot, then a fresh copy per key.
fn reference_walk(m: &AutomataControllerManager, mut f: impl FnMut(usize, &Rc<dyn AutomataControllerInterface>)) {
    for k in m.controller_keys() {
        for c in m.controllers_of(k) {
            f(k, &c);
        }
    }
}

fn sequence(m: &AutomataControllerManager) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let mut flat = Vec::new();
    m.walk_controllers(|k, c| flat.push((k, id(c))));
    let mut reference = Vec::new();
    reference_walk(m, |k, c| reference.push((k, id(c))));
    (flat, reference)
}

#[test]
fn walk_matches_reference_across_adds_and_removals() {
    let m = AutomataControllerManager::new();
    let cs: Vec<_> = (0..6).map(|_| ctl()).collect();
    let (flat, reference) = sequence(&m);
    assert!(flat.is_empty() && reference.is_empty());
    add(&m, 10, &cs[0]);
    add(&m, 20, &cs[1]);
    add(&m, 10, &cs[2]);
    add(&m, 30, &cs[3]);
    let (flat, reference) = sequence(&m);
    assert_eq!(flat.len(), 4);
    assert_eq!(flat, reference);
    // A second walk without changes reuses the list and still agrees.
    let (flat, reference) = sequence(&m);
    assert_eq!(flat, reference);
    remove(&m, 10, &cs[0]);
    add(&m, 20, &cs[4]);
    let (flat, reference) = sequence(&m);
    assert_eq!(flat.len(), 4);
    assert_eq!(flat, reference);
    remove(&m, 20, &cs[1]);
    remove(&m, 20, &cs[4]);
    add(&m, 40, &cs[5]);
    let (flat, reference) = sequence(&m);
    assert_eq!(flat, reference);
}

#[test]
fn walk_matches_reference_when_visited_controllers_change_the_table() {
    let build = || {
        let m = AutomataControllerManager::new();
        let cs: Vec<_> = (0..6).map(|_| ctl()).collect();
        add(&m, 10, &cs[0]);
        add(&m, 10, &cs[1]);
        add(&m, 20, &cs[2]);
        add(&m, 30, &cs[3]);
        (m, cs)
    };
    // While visiting the first controller: the rest of its own node, a later node and a new
    // controller are all changed.
    let run =
        |walk: &dyn Fn(&AutomataControllerManager, &mut dyn FnMut(usize, &Rc<dyn AutomataControllerInterface>))| {
            let (m, cs) = build();
            let mut seen = Vec::new();
            let mut first = true;
            walk(&m, &mut |k, c| {
                seen.push((k, id(c)));
                if first {
                    first = false;
                    remove(&m, 10, &cs[1]);
                    remove(&m, 20, &cs[2]);
                    add(&m, 20, &cs[4]);
                    add(&m, 10, &cs[5]);
                }
            });
            let ids: Vec<usize> = cs.iter().map(id).collect();
            seen.into_iter().map(|(k, c)| (k, ids.iter().position(|x| *x == c).expect("known"))).collect::<Vec<_>>()
        };
    let flat = run(&|m, f| m.walk_controllers(|k, c| f(k, c)));
    let reference = run(&|m, f| reference_walk(m, |k, c| f(k, c)));
    assert_eq!(flat, reference);
    assert_eq!(flat, vec![(10, 0), (10, 1), (20, 4), (30, 3)]);
}

#[test]
fn nested_walks_do_not_disturb_the_outer_walk() {
    let m = AutomataControllerManager::new();
    let cs: Vec<_> = (0..3).map(|_| ctl()).collect();
    add(&m, 1, &cs[0]);
    add(&m, 2, &cs[1]);
    let mut outer = Vec::new();
    m.walk_controllers(|k, c| {
        outer.push((k, id(c)));
        if outer.len() == 1 {
            add(&m, 3, &cs[2]);
            let mut inner = 0;
            m.walk_controllers(|_, _| inner += 1);
            assert_eq!(inner, 3);
        }
    });
    assert_eq!(outer, vec![(1, id(&cs[0])), (2, id(&cs[1]))]);
}
