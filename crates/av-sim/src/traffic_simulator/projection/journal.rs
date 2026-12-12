//! The ordered journal of what changed in the traffic data a route projection reads.
//!
//! Every site that bumps [`TrafficSimulator::world_epoch`] also records one [`Mark`] here, classified by what it can
//! change: the topology of a region, the inputs of a region or of the whole city, the previous-connection policy, or
//! the whole city (a load). `world_epoch` stays the native reconcile counter; it is not a projection revision.
//!
//! The journal is off until a consumer attaches ([`Journal::attach`]): a vanilla run records nothing, allocates
//! nothing and changes no order. When on, it holds at most [`JOURNAL_CAP`] marks; past that it keeps one overflow
//! flag, and the next drain asks for one full rescan instead of growing.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use av_iface::{GridRect, LotInterface, OccupantInterface};

use super::super::TrafficSimulator;

/// The most marks a journal holds between two drains.
pub(crate) const JOURNAL_CAP: usize = 4096;

/// What one change can have touched, as the projection reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The cells, connections, network records, switch keys or tunnels of a rectangle of cells (`y` is `z`).
    Topology(GridRect<i32>),
    /// The same for the whole city.
    TopologyAll,
    /// An input of the given class, over a rectangle or (`None`) the whole city.
    Inputs(InputsClass, Option<GridRect<i32>>),
    /// The traffic of these tiles changed (a pass applied its writes).
    Traffic(Vec<u32>),
    /// The previous-connection policy changed.
    Policy,
    /// A city was loaded or initialised: a new city generation.
    CityReset,
}

/// The kind of input a [`Mark::Inputs`] changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputsClass {
    /// The tunables, strategies and monthly tables (speeds, curves).
    Tables,
    /// The transit switches' entry costs and strike state.
    Switches,
    /// Per-cell cost inputs (network capacities).
    Costs,
    /// The lots and their trip capacities. Projection v1 publishes no destination column.
    Destinations,
    /// The budget counters. Projection v1 publishes no budget column.
    Budget,
}

impl InputsClass {
    /// Whether projection schema 1 publishes a column this class can change.
    pub(crate) const fn projected(self) -> bool {
        matches!(self, InputsClass::Tables | InputsClass::Switches | InputsClass::Costs)
    }
}

/// What a drain hands the projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Marks {
    /// The marks since the last drain, in order.
    Some(Vec<Mark>),
    /// More than [`JOURNAL_CAP`] marks arrived: rescan everything once.
    Overflowed,
}

impl Default for Marks {
    fn default() -> Self {
        Marks::Some(Vec::new())
    }
}

impl Marks {
    /// Whether nothing changed.
    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, Marks::Some(marks) if marks.is_empty())
    }

    /// Appends a later drain to this one, keeping the order and the cap.
    pub(crate) fn append(&mut self, later: Marks) {
        match (&mut *self, later) {
            (Marks::Overflowed, _) => {}
            (_, Marks::Overflowed) => *self = Marks::Overflowed,
            (Marks::Some(marks), Marks::Some(more)) => {
                if marks.len() + more.len() > JOURNAL_CAP {
                    *self = Marks::Overflowed;
                } else {
                    marks.extend(more);
                }
            }
        }
    }
}

/// The source of city generations: opaque, process-wide, never reused.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_generation() -> u64 {
    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    assert_ne!(generation, u64::MAX, "the city generations are exhausted");
    generation
}

/// The bounded, ordered journal one simulator keeps on the main thread.
#[derive(Debug)]
pub(crate) struct Journal {
    attached: bool,
    generation: u64,
    marks: Vec<Mark>,
    overflowed: bool,
}

impl Default for Journal {
    fn default() -> Self {
        Self::new()
    }
}

impl Journal {
    /// A detached journal with a fresh city generation.
    pub(crate) fn new() -> Self {
        Self { attached: false, generation: next_generation(), marks: Vec::new(), overflowed: false }
    }

    /// Starts recording; a consumer calls it once it has taken its baseline.
    pub(crate) fn attach(&mut self) {
        self.attached = true;
    }

    /// Stops recording and drops what was held.
    pub(crate) fn detach(&mut self) {
        self.attached = false;
        self.marks = Vec::new();
        self.overflowed = false;
    }

    /// Whether a consumer is attached.
    pub(crate) fn attached(&self) -> bool {
        self.attached
    }

    /// The city generation: changes on every city reset and differs between simulators.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Records one mark. A city reset takes a new generation (attached or not) and replaces what was held.
    pub(crate) fn mark(&mut self, mark: Mark) {
        if mark == Mark::CityReset {
            self.generation = next_generation();
            self.marks.clear();
            self.overflowed = false;
        }
        if !self.attached || self.overflowed {
            return;
        }
        if self.marks.len() == JOURNAL_CAP {
            self.marks = Vec::new();
            self.overflowed = true;
        } else {
            self.marks.push(mark);
        }
    }

    /// Puts back marks drained earlier but never consumed, before the ones recorded since (detached: dropped).
    pub(crate) fn restore(&mut self, earlier: Marks) {
        if !self.attached || self.overflowed {
            return;
        }
        let mut marks = earlier;
        marks.append(Marks::Some(std::mem::take(&mut self.marks)));
        match marks {
            Marks::Some(marks) => self.marks = marks,
            Marks::Overflowed => self.overflowed = true,
        }
    }

    /// Takes what was recorded since the last drain.
    pub(crate) fn drain(&mut self) -> Marks {
        if std::mem::take(&mut self.overflowed) {
            Marks::Overflowed
        } else {
            Marks::Some(std::mem::take(&mut self.marks))
        }
    }
}

impl TrafficSimulator {
    /// Records the projection mark of a change beside its `world_epoch` bump. `mark` runs only while a consumer is
    /// attached, so a vanilla run never evaluates it; a city reset always takes a new generation.
    pub(crate) fn mark_projection(&self, mark: impl FnOnce() -> Mark) {
        if !self.projection_journal.borrow().attached() {
            return;
        }
        let mark = mark();
        self.projection_journal.borrow_mut().mark(mark);
    }

    /// The tunables, strategies or monthly tables changed.
    pub(crate) fn mark_tables(&self) {
        self.mark_projection(|| Mark::Inputs(InputsClass::Tables, None));
    }

    /// The transit switches' entry costs or strike state changed.
    pub(crate) fn mark_switches(&self) {
        self.mark_projection(|| Mark::Inputs(InputsClass::Switches, None));
    }

    /// A budget counter changed (not projected by schema 1).
    pub(crate) fn mark_budget(&self) {
        self.mark_projection(|| Mark::Inputs(InputsClass::Budget, None));
    }

    /// The per-cell cost inputs of a rectangle grown by `grow` changed.
    pub(crate) fn mark_costs(&self, x1: i32, z1: i32, x2: i32, z2: i32, grow: i32) {
        self.mark_projection(|| Mark::Inputs(InputsClass::Costs, Some(grown(x1, z1, x2, z2, grow))));
    }

    /// The topology of a rectangle grown by `grow` changed.
    pub(crate) fn mark_topology(&self, x1: i32, z1: i32, x2: i32, z2: i32, grow: i32) {
        self.mark_projection(|| Mark::Topology(grown(x1, z1, x2, z2, grow)));
    }

    /// The topology of the whole city changed.
    pub(crate) fn mark_topology_all(&self) {
        self.mark_projection(|| Mark::TopologyAll);
    }

    /// The previous-connection policy changed.
    pub(crate) fn mark_policy(&self) {
        self.mark_projection(|| Mark::Policy);
    }

    /// The topology of a lot's cells grown by `grow` changed (lot switches and the connections around them); no lot,
    /// no change.
    pub(crate) fn mark_lot(&self, lot: Option<&Rc<dyn LotInterface>>, grow: i32) {
        self.mark_projection(|| match lot {
            Some(lot) => {
                let mut r = GridRect::default();
                lot.get_bounding_rect(&mut r);
                Mark::Topology(grown(r.x1, r.y1, r.x2, r.y2, grow))
            }
            None => Mark::Inputs(InputsClass::Destinations, None),
        });
    }

    /// The topology of the cell an occupant stands on changed (a tunnel mouth).
    pub(crate) fn mark_occupant_cell(&self, occupant: &dyn OccupantInterface) {
        self.mark_projection(|| {
            let mut position = [0f32; 3];
            occupant.get_position(&mut position);
            let (x, z) = self.cell_of_position(&position);
            Mark::Topology(grown(x, z, x, z, 0))
        });
    }

    /// Takes a new city generation; the load and city-init sites call it beside their bump.
    pub(crate) fn reset_projection_city(&self) {
        self.projection_journal.borrow_mut().mark(Mark::CityReset);
    }

    /// Takes the marks recorded since the last drain (none while detached).
    pub(crate) fn drain_projection_marks(&self) -> Marks {
        self.projection_journal.borrow_mut().drain()
    }

    /// Hands back marks a dropped batch drained but never consumed.
    pub(crate) fn restore_projection_marks(&self, marks: Marks) {
        self.projection_journal.borrow_mut().restore(marks);
    }

    /// The current city generation of the projection.
    pub(crate) fn projection_city(&self) -> u64 {
        self.projection_journal.borrow().generation()
    }
}

/// A rectangle of cells grown by `by` on every side.
pub(crate) fn grown(x1: i32, z1: i32, x2: i32, z2: i32, by: i32) -> GridRect<i32> {
    GridRect {
        x1: x1.saturating_sub(by),
        y1: z1.saturating_sub(by),
        x2: x2.saturating_add(by),
        y2: z2.saturating_add(by),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(x: i32, z: i32) -> Mark {
        Mark::Topology(grown(x, z, x, z, 0))
    }

    /// Behaviour: a detached journal records nothing and drains empty; marks recorded after `attach` come back in
    /// order, once.
    /// Why: vanilla runs never attach, so they must do no projection work; a consumer must see every change once.
    #[test]
    fn a_detached_journal_records_nothing_and_an_attached_one_keeps_order() {
        let mut journal = Journal::new();
        journal.mark(cell(1, 1));
        assert_eq!(journal.drain(), Marks::Some(Vec::new()));
        journal.attach();
        journal.mark(cell(1, 1));
        journal.mark(Mark::Policy);
        assert_eq!(journal.drain(), Marks::Some(vec![cell(1, 1), Mark::Policy]));
        assert!(journal.drain().is_empty(), "a drain takes the marks");
        journal.detach();
        journal.mark(Mark::Policy);
        assert!(journal.drain().is_empty(), "detached again");
    }

    /// Behaviour: the 4,097th mark turns the journal into one overflow flag; the drain is `Overflowed` once, and the
    /// journal records again afterwards. Appending past the cap overflows too.
    /// Why: the journal is bounded; a consumer that fell behind rescans once instead of the journal growing.
    #[test]
    fn the_journal_is_bounded_and_overflows_once() {
        let mut journal = Journal::new();
        journal.attach();
        for i in 0..JOURNAL_CAP {
            journal.mark(cell(i as i32, 0));
        }
        let Marks::Some(full) = journal.drain() else { panic!("4,096 marks fit") };
        assert_eq!(full.len(), JOURNAL_CAP);
        for i in 0..=JOURNAL_CAP {
            journal.mark(cell(i as i32, 0));
        }
        assert_eq!(journal.drain(), Marks::Overflowed);
        journal.mark(Mark::Policy);
        assert_eq!(journal.drain(), Marks::Some(vec![Mark::Policy]));

        let mut marks = Marks::Some(vec![Mark::Policy; JOURNAL_CAP]);
        marks.append(Marks::Some(vec![Mark::Policy]));
        assert_eq!(marks, Marks::Overflowed);
        let mut marks = Marks::Some(vec![Mark::Policy]);
        marks.append(Marks::Some(vec![Mark::TopologyAll]));
        assert_eq!(marks, Marks::Some(vec![Mark::Policy, Mark::TopologyAll]));
    }

    /// Behaviour: marks handed back go before the ones recorded since, and an overflowed hand-back overflows.
    /// Why: a pass dropped before its projection ran must not lose the changes it drained.
    #[test]
    fn restored_marks_keep_their_place() {
        let sim = TrafficSimulator::new();
        sim.projection_journal.borrow_mut().attach();
        sim.mark_policy();
        let drained = sim.drain_projection_marks();
        sim.mark_topology_all();
        sim.restore_projection_marks(drained);
        assert_eq!(sim.drain_projection_marks(), Marks::Some(vec![Mark::Policy, Mark::TopologyAll]));
        sim.restore_projection_marks(Marks::Overflowed);
        assert_eq!(sim.drain_projection_marks(), Marks::Overflowed);
    }

    /// Behaviour: two simulators have different city generations, and a city reset gives the same simulator a new
    /// one, attached or not; the reset replaces the marks held before it.
    /// Why: results and caches of one city must never be taken for another's, even with equal revisions.
    #[test]
    fn a_city_reset_and_a_new_simulator_take_new_generations() {
        let a = TrafficSimulator::new();
        let b = TrafficSimulator::new();
        assert_ne!(a.projection_city(), b.projection_city());
        let before = a.projection_city();
        a.reset_projection_city();
        assert_ne!(a.projection_city(), before, "detached reset");
        a.projection_journal.borrow_mut().attach();
        a.mark_projection(|| Mark::Policy);
        let before = a.projection_city();
        a.reset_projection_city();
        assert_ne!(a.projection_city(), before);
        assert_eq!(a.drain_projection_marks(), Marks::Some(vec![Mark::CityReset]));
    }

    /// Behaviour: while detached, the lazy mark is never evaluated.
    /// Why: some marks ask a lot or an occupant for its cells; a vanilla run must not pay for that.
    #[test]
    fn a_detached_simulator_never_evaluates_a_mark() {
        let sim = TrafficSimulator::new();
        sim.mark_projection(|| panic!("evaluated while detached"));
        sim.projection_journal.borrow_mut().attach();
        let mut ran = false;
        sim.mark_projection(|| {
            ran = true;
            Mark::Policy
        });
        assert!(ran);
    }
}
