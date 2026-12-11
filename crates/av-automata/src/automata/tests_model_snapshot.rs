//! Every model walk of an automaton (position, transform, opacity, zoom, the animation tick) runs over a snapshot
//! of its model list taken before the first model call, so a call that changes the list cannot disturb the walk.
//! Live play keeps a short list inline instead of allocating a `Vec` for each walk of each automaton on every
//! frame; a deterministic run copies into a `Vec` as before, so its sequence of game-thread allocations (bump
//! arena addresses that address-hashed sets read) stays the same.
use super::*;
use av_iface::*;

/// What one model received, in call order: the model id, the call, and its numbers.
type Log = Rc<RefCell<Vec<(u32, &'static str, [f32; 3])>>>;

/// A model instance that records every call in a log shared by all models of an automaton. When `grow` is set,
/// its first position call appends one more model to that automaton (a call that changes the list mid-walk).
struct LogModel {
    id: u32,
    log: Log,
    grow: RefCell<Option<Rc<dyn AutomatonClass>>>,
}
impl Object for LogModel {}
impl FakeModelInstanceInterface for LogModel {
    fn set_transform(&self, t: &Transform) {
        self.log.borrow_mut().push((self.id, "transform", [t.trans_scale[0], t.trans_scale[1], t.trans_scale[2]]));
    }
}
impl FakeModelInstanceAnimatedInterface for LogModel {
    fn set_position(&self, v: &Vector3) -> bool {
        self.log.borrow_mut().push((self.id, "position", [v.x, v.y, v.z]));
        if let Some(a) = self.grow.borrow_mut().take() {
            let extra = Rc::new(LogModel { id: 99, log: self.log.clone(), grow: RefCell::new(None) });
            a.automaton().models.borrow_mut().push(extra);
        }
        true
    }
    fn set_opacity(&self, on: bool, v: f32) -> i32 {
        self.log.borrow_mut().push((self.id, "opacity", [f32::from(u8::from(on)), v, 0.0]));
        0
    }
    fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> i32 {
        self.log.borrow_mut().push((self.id, "zoom", [zoom.to_f32_lossy(), rotation.to_f32_lossy(), 0.0]));
        0
    }
}

/// A vehicle automaton holding `n` logging models.
fn vehicle_with(n: u32, log: &Log) -> Rc<crate::automata_leaves::SC4VehicleCom> {
    let car = crate::automata_leaves::SC4VehicleCom::new();
    for id in 0..n {
        let m = Rc::new(LogModel { id, log: log.clone(), grow: RefCell::new(None) });
        car.automaton().models.borrow_mut().push(m as Rc<dyn ModelInstanceAnimatedInterface>);
    }
    car
}

/// Runs the model walks on a fresh automaton with `n` models and returns what the models received.
fn walk_log(n: u32) -> Vec<(u32, &'static str, [f32; 3])> {
    let log: Log = Rc::default();
    let car = vehicle_with(n, &log);
    let a = car.automaton();
    a.set_position(&*car, &[1.5, 2.0, 3.25]);
    a.set_transform(&Transform { trans_scale: [4.0, 5.0, 6.0, 1.0], ..identity_transform() });
    a.set_opacity(0.25, 0.0);
    a.set_opacity(1.0, 0.0);
    a.set_zoom_and_rotation(3, 2);
    log.take()
}

/// Behaviour: a short model list is copied inline in live play and into a `Vec` in a deterministic run; a long
/// one always into a `Vec`. Either way the copy holds the same models in the same order.
/// Why: the inline copy saves one heap allocation per model walk per automaton per frame; the deterministic run
/// must allocate exactly as before.
#[test]
fn short_lists_are_copied_inline_only_in_live_play() {
    for n in 0..=6usize {
        let list: Vec<Rc<u32>> = (0..n).map(|i| Rc::new(i.trunc::<u32>())).collect();
        for deterministic in [false, true] {
            let _mode = framework::clock::deterministic_on_this_thread(deterministic);
            let snap = ListSnapshot::of(&list);
            let inline = matches!(snap, ListSnapshot::Inline(_));
            assert_eq!(inline, !deterministic && n <= 4, "n {n}, deterministic {deterministic}");
            assert!(snap.iter().map(|r| **r).eq(0..n.trunc::<u32>()), "n {n}, deterministic {deterministic}");
            assert_eq!(snap.first().map(|r| **r), list.first().map(|r| **r));
            assert_eq!(snap.first().is_none(), list.is_empty());
        }
    }
}

/// Behaviour: the models receive the same calls with the same values, in the same order, in live play and in a
/// deterministic run, for lists shorter and longer than the inline copy.
/// Why: the inline copy is only a different storage for the same walk; it must not change what the models see.
#[test]
fn model_walks_are_identical_in_live_and_deterministic_runs() {
    for n in [0u32, 1, 2, 4, 5, 7] {
        let live = {
            let _mode = framework::clock::deterministic_on_this_thread(false);
            walk_log(n)
        };
        let deterministic = {
            let _mode = framework::clock::deterministic_on_this_thread(true);
            walk_log(n)
        };
        assert_eq!(live, deterministic, "{n} models");
        assert_eq!(
            live.len(),
            5 * n as usize,
            "{n} models: one position, one transform, two opacity and one zoom call each"
        );
    }
}

/// Behaviour: a model that adds a model to its automaton during a position walk does not make the walk visit the
/// new model, and the walk holds no borrow of the list while the models run.
/// Why: the original walks a copy of the list; the inline copy is still a copy.
#[test]
fn a_model_that_grows_the_list_mid_walk_does_not_change_the_walk() {
    for deterministic in [false, true] {
        let _mode = framework::clock::deterministic_on_this_thread(deterministic);
        let log: Log = Rc::default();
        let car = vehicle_with(2, &log);
        let first = car.automaton().models.borrow()[0].clone();
        let grower = Rc::new(LogModel {
            id: 7,
            log: log.clone(),
            grow: RefCell::new(Some(car.clone() as Rc<dyn AutomatonClass>)),
        });
        car.automaton().models.borrow_mut()[0] = grower;
        drop(first);
        car.automaton().set_position(&*car, &[1.0, 2.0, 3.0]);
        let ids: Vec<u32> = log.borrow().iter().map(|e| e.0).collect();
        assert_eq!(ids, [7, 1], "deterministic {deterministic}: the walk visits the two models it started with");
        assert_eq!(
            car.automaton().models.borrow().len(),
            3,
            "deterministic {deterministic}: the new model is in the list"
        );
    }
}
