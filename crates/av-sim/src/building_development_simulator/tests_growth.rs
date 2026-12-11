//! //! What the building development simulator grows and plans to decline from the demand values, and how it hands the work to the tract
//! developer.
//! //! The developers, their demand values and the tract developer are scripted fakes; the date comes from a fake simulator.
//! //! Each test states the computation of the growth and decline routines (`Grow`, `PlanDecline`, `ExecuteDeclinePlan`) in its comment.
//! `PlanGrowth` and
//! //! `ExecuteGrowthPlan` are not tested: they run only when the `growth_plan_enabled` flag is set, and nothing ever sets it, so
//! //! the daily growth is always `Grow`.
//! //! The tests that draw from the simulator's random source (`sRandom`) seed it and hold [`RNG_LOCK`], so the expected picks are
//! //! the ones the generator gives for that seed.
use super::*;
use crate::tests_limit_timer_clock::LimitTimerClock;
use av_testkit::World;
use av_testkit::api::{
    FakeDemandInterface, FakeGrowthDeveloperInterface, FakeSimulatorInterface, FakeTractDeveloperInterface,
};
use framework::date::SharedDate;
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};

/// Serializes the tests that use the simulator's random source, which is one per process.
static RNG_LOCK: Mutex<()> = Mutex::new(());

/// A simulator whose date is a stored day number.
struct Clock(u32);
impl Object for Clock {}
impl FakeSimulatorInterface for Clock {
    fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
        Some(SharedDate::new_rc(self.0))
    }
}

/// A demand object answering a stored active demand value.
struct Demand(f32);
impl Object for Demand {}
impl FakeDemandInterface for Demand {
    fn query_active_demand_value(&self) -> f32 {
        self.0
    }
}

/// A growth developer with a stored demand, purpose, subtype, growth list and decline list.
struct Dev {
    demand: f32,
    purpose: i32,
    sub: i32,
    growth: Vec<(i32, i32)>,
    decline: Vec<(i32, i32)>,
}
impl Dev {
    fn new(demand: f32) -> Self {
        Self { demand, purpose: 1, sub: 1, growth: Vec::new(), decline: Vec::new() }
    }
    fn purpose(mut self, p: i32) -> Self {
        self.purpose = p;
        self
    }
    fn sub(mut self, s: i32) -> Self {
        self.sub = s;
        self
    }
    fn growth(mut self, l: &[(i32, i32)]) -> Self {
        self.growth = l.to_vec();
        self
    }
    fn decline(mut self, l: &[(i32, i32)]) -> Self {
        self.decline = l.to_vec();
        self
    }
}
impl Object for Dev {}
fn items(l: &[(i32, i32)]) -> Vec<GrowthDeveloper_GrowthItem> {
    l.iter().map(|&(x, z)| GrowthDeveloper_GrowthItem { x, z, flag: 1 }).collect()
}
impl FakeGrowthDeveloperInterface for Dev {
    fn get_purpose(&self) -> i32 {
        self.purpose
    }
    fn get_sub_type(&self) -> i32 {
        self.sub
    }
    fn growth_and_decline_lists_are_valid(&self) -> bool {
        true
    }
    fn get_growth_list(&self) -> Vec<GrowthDeveloper_GrowthItem> {
        items(&self.growth)
    }
    fn get_decline_list(&self) -> Vec<GrowthDeveloper_GrowthItem> {
        items(&self.decline)
    }
    fn get_source_demand(&self) -> Option<Rc<dyn DemandInterface>> {
        Some(Rc::new(Demand(self.demand)))
    }
}

/// The tract developer: records which (developer address, x, z) it was handed, answers a script.
#[derive(Default)]
struct Tract {
    grow_calls: RefCell<Vec<(usize, i32, i32)>>,
    decline_calls: RefCell<Vec<(usize, i32, i32)>>,
    /// Per grow call: result, the outcome list it reports, and the flag it sets.
    grow_script: RefCell<VecDeque<(i32, Vec<i32>, bool)>>,
    decline_script: RefCell<VecDeque<i32>>,
}
impl Object for Tract {}
impl FakeTractDeveloperInterface for Tract {
    fn grow(&self, p: &GrowthProfile, out: &mut Vec<TractDeveloper_Outcome>, grew: &mut bool) -> i32 {
        self.grow_calls.borrow_mut().push((rc_addr(p.developer.as_ref().unwrap()), p.value_8, p.density_type));
        let (r, o, f) = self.grow_script.borrow_mut().pop_front().expect("grow called more often than scripted");
        out.extend(o.into_iter().map(TractDeveloper_Outcome));
        *grew = f;
        r
    }
    fn decline(&self, p: &GrowthProfile) -> i32 {
        self.decline_calls.borrow_mut().push((rc_addr(p.developer.as_ref().unwrap()), p.value_8, p.density_type));
        self.decline_script.borrow_mut().pop_front().expect("decline called more often than scripted")
    }
}

struct Fixture {
    _rng: MutexGuard<'static, ()>,
    /// A fresh virtual clock and the initial limit-timer coefficient for the fixture's life: the
    /// clock stands still between reads outside a simulation step, so a growth pass is only cut
    /// short by its time budget inside a step.
    _clock: LimitTimerClock,
    _world: World,
    bds: Rc<BuildingDevelopmentSimulator>,
    devs: Vec<Rc<dyn GrowthDeveloperInterface>>,
    tract: Rc<Tract>,
}

/// A simulator with the given developers (keyed in order), today's day number and the weight bonus 10.
fn fixture(today: u32, devs: Vec<Dev>) -> Fixture {
    let rng = RNG_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let world = World::builder().simulator(Rc::new(Clock(today))).build();
    let bds = BuildingDevelopmentSimulator::new();
    bds.set_weight_bonus_1a8(10);
    let tract = Rc::new(Tract::default());
    *bds.tract_developer.borrow_mut() = Some(tract.clone());
    let devs: Vec<Rc<dyn GrowthDeveloperInterface>> = devs.into_iter().map(|d| Rc::new(d) as _).collect();
    for (i, d) in devs.iter().enumerate() {
        bds.developers.borrow_mut().insert(u32::try_from(i).unwrap(), Some(d.clone()));
    }
    GROWTH_MARKS.with(|m| m.borrow_mut().clear());
    Fixture { _rng: rng, _clock: LimitTimerClock::install(), _world: world, bds, devs, tract }
}

impl Fixture {
    /// Seeds the simulator's random source. A plain generator, so the seed is not replaced by a takeover reseed.
    fn seed(&self, seed: u32) {
        *lock() = Some(Random::new(seed));
    }
    /// The next value the random source gives for `max`: shows how many values the code under test drew.
    fn next_draw(&self, max: u32) -> u32 {
        with_s_random(|g| g.random_uint32_uniform(max))
    }
    /// The grow calls as (developer index, x, z), in call order.
    fn grow_calls(&self) -> Vec<(usize, i32, i32)> {
        self.tract.grow_calls.borrow().iter().map(|c| (self.dev_index(c.0), c.1, c.2)).collect()
    }
    fn marks(&self, sub: u32) -> Vec<(i32, i32)> {
        GROWTH_MARKS.with(|m| m.borrow().get(&sub).map(|s| s.iter().copied().collect()).unwrap_or_default())
    }
    /// The plans as (developer index, x, z, day), in list order.
    fn plans(&self, list: &RefCell<Vec<Plan>>) -> Vec<(usize, i32, i32, u32)> {
        list.borrow()
            .iter()
            .map(|p| {
                let a = rc_addr(p.developer.as_ref().unwrap());
                (self.devs.iter().position(|d| rc_addr(d) == a).unwrap(), p.x, p.z, p.day)
            })
            .collect()
    }
    fn dev_index(&self, addr: usize) -> usize {
        self.devs.iter().position(|d| rc_addr(d) == addr).unwrap()
    }
    fn push_plan(&self, list: &RefCell<Vec<Plan>>, dev: usize, x: i32, z: i32, day: u32) {
        list.borrow_mut().push(Plan { day, x, z, developer: Some(self.devs[dev].clone()), growth_flags: 1 });
    }
}

const THREE: [(i32, i32); 3] = [(1, 2), (3, 4), (5, 6)];

/// Behaviour: with demands 6.9 and 20.0 and the weight bonus 10, the developers weigh 16 and 30; seed 0x12345678 picks the second developer first, then the first one, and each grows the first item of its growth list.
/// Why: the original's `Grow` sums (int)demand + bonus over the developers with (int)demand >= 6 (46), draws RandomUint32Uniform(46) = 17 from this seed, and walks the developers subtracting each weight: 17 >= 16 skips the first, 1 < 30 picks the second. The picked subtype leaves the local copy, so the next pass draws RandomUint32Uniform(16) = 11 and picks the first. Two values are drawn; the next RandomUint32Uniform(1000) is 416.
#[test]
fn grow_picks_by_weighted_draw_and_removes_the_picked_developer() {
    let f = fixture(100, vec![Dev::new(6.9).sub(0).growth(&[(1, 2)]), Dev::new(20.0).sub(1).growth(&[(3, 4)])]);
    f.seed(0x1234_5678);
    f.tract.grow_script.borrow_mut().extend([(0, vec![], false), (1, vec![], false)]);
    f.bds.grow();
    assert_eq!(f.grow_calls(), vec![(1, 3, 4), (0, 1, 2)]);
    assert_eq!(f.next_draw(1000), 416);
}

/// Behaviour: with the same developers, seed 0x0badf00d picks the first developer first.
/// Why: RandomUint32Uniform(46) = 9 from this seed, and 9 < 16 picks the first developer; the second pass draws RandomUint32Uniform(30) = 27 for the one left. The next RandomUint32Uniform(1000) is 369.
#[test]
fn grow_picks_the_first_developer_when_the_draw_is_below_its_weight() {
    let f = fixture(100, vec![Dev::new(6.9).sub(0).growth(&[(1, 2)]), Dev::new(20.0).sub(1).growth(&[(3, 4)])]);
    f.seed(0x0bad_f00d);
    f.tract.grow_script.borrow_mut().extend([(0, vec![], false), (0, vec![], false)]);
    f.bds.grow();
    assert_eq!(f.grow_calls(), vec![(0, 1, 2), (1, 3, 4)]);
    assert_eq!(f.next_draw(1000), 369);
}

/// Behaviour: a positive Grow result records today as the subtype's last successful build; a zero result records nothing.
/// Why: the original stores the simulator's day in the last-build map under the picked subtype only when the tract developer's Grow returns > 0.
#[test]
fn grow_records_today_only_for_a_successful_build() {
    let f = fixture(321, vec![Dev::new(6.9).sub(0).growth(&[(1, 2)]), Dev::new(20.0).sub(1).growth(&[(3, 4)])]);
    f.seed(0x1234_5678);
    f.tract.grow_script.borrow_mut().extend([(0, vec![], false), (1, vec![], false)]);
    f.bds.grow();
    let days = f.bds.last_build_day_ref();
    assert_eq!(days.get(&BuildingDevelopmentSimulator_DeveloperType(0)), Some(&321));
    assert_eq!(days.get(&BuildingDevelopmentSimulator_DeveloperType(1)), None);
}

/// Behaviour: the first growth item not yet marked for the subtype is grown and then marked.
/// Why: the original walks the growth list with `IsTractUnmarked` for the current subtype and calls `MarkTract` on the item it hands to the tract developer.
#[test]
fn grow_takes_the_first_unmarked_item_and_marks_it() {
    let f = fixture(100, vec![Dev::new(20.0).sub(0).growth(&[(1, 2), (3, 4), (5, 6)])]);
    f.seed(0x1234_5678);
    f.bds.mark_tract(BuildingDevelopmentSimulator_DeveloperType(0), 1, 2);
    f.tract.grow_script.borrow_mut().push_back((0, vec![], false));
    f.bds.grow();
    assert_eq!(f.grow_calls(), vec![(0, 3, 4)]);
    assert_eq!(f.marks(0), vec![(1, 2), (3, 4)]);
}

/// Behaviour: when every item of the list is marked, the subtype's marks are cleared and the first item is grown and marked again.
/// Why: the original finds no unmarked item, clears the subtype's set in `mGrowthMarks`, restarts at the first item and marks it.
#[test]
fn grow_with_every_item_marked_clears_the_marks_and_takes_the_first() {
    let f = fixture(100, vec![Dev::new(20.0).sub(0).growth(&[(1, 2), (3, 4)])]);
    f.seed(0x1234_5678);
    for (x, z) in [(1, 2), (3, 4)] {
        f.bds.mark_tract(BuildingDevelopmentSimulator_DeveloperType(0), x, z);
    }
    f.tract.grow_script.borrow_mut().push_back((0, vec![], false));
    f.bds.grow();
    assert_eq!(f.grow_calls(), vec![(0, 1, 2)]);
    assert_eq!(f.marks(0), vec![(1, 2)]);
}

/// Behaviour: a developer whose demand truncates to 5 is never picked, so nothing grows; the pass repeats until the time budget runs out.
/// Why: the original adds only developers with (int)demand >= 6 to the weight; with a total of 0 the draw picks nobody and the loop runs until its 3 ms limit timer expires.
/// With a history step of 1 the timer reads the clock every 1024 passes, so 1023 passes pick nobody before the clock (moving inside the step) ends the loop.
#[test]
fn grow_never_picks_a_developer_below_six() {
    let f = fixture(100, vec![Dev::new(5.9).sub(0).growth(&[(1, 2)])]);
    f.seed(0x1234_5678);
    TIMER_HISTORY_GROW.interval.store(1, std::sync::atomic::Ordering::Relaxed);
    {
        let _step = framework::clock::begin_step();
        f.bds.grow();
    }
    TIMER_HISTORY_GROW.interval.store(1024, std::sync::atomic::Ordering::Relaxed);
    assert!(f.grow_calls().is_empty());
}

/// /// Behaviour: the daily simulation grows through `Grow`; the growth plan list is not used.
/// /// Why: the daily simulation calls `Grow` while `growth_plan_enabled` is false, and a new simulator leaves it false (only `ExecuteGrowthPlan` would read the
/// plans).
#[test]
fn daily_simulation_grows_through_grow() {
    let f = fixture(100, vec![Dev::new(20.0).sub(0).growth(&[(1, 2)])]);
    f.seed(0x1234_5678);
    assert_eq!(f.bds.flag_1c8(), 0);
    f.tract.grow_script.borrow_mut().push_back((0, vec![], false));
    f.bds.do_daily_simulation();
    assert_eq!(f.grow_calls(), vec![(0, 1, 2)]);
}

/// Behaviour: a developer whose demand truncates to -21 or lower gets a plan per decline item, in list order, due on today plus the sequence number, with the extra field 0.
/// Why: the original weights it by the bonus minus its demand, picks it while its decline iterator has items, appends plans numbered 0, 1, 2 and adds today to each.
#[test]
fn decline_plans_every_item_of_a_declining_developer() {
    let f = fixture(50, vec![Dev::new(-21.5).decline(&THREE)]);
    f.bds.plan_decline();
    // (int)-21.5 = -21 <= -21: eligible.
    assert_eq!(f.plans(&f.bds.decline_plans), vec![(0, 1, 2, 50), (0, 3, 4, 51), (0, 5, 6, 52)]);
    assert!(f.bds.decline_plans.borrow().iter().all(|p| p.growth_flags == 0));
}

/// Behaviour: demand -20.9 and above never plans a decline; -21.0 does.
/// Why: `(int)-20.9 = -20` and the original requires `<= -21`; zero and positive demands fail it too.
#[test]
fn decline_threshold_is_minus_twenty_one() {
    for (demand, planned) in
        [(-20.9f32, false), (-20.0, false), (-1.0, false), (0.0, false), (80.0, false), (-21.0, true), (-99.0, true)]
    {
        let f = fixture(5, vec![Dev::new(demand).decline(&[(1, 1)])]);
        f.bds.plan_decline();
        assert_eq!(f.bds.decline_plans.borrow().len(), usize::from(planned), "demand {demand}");
    }
}

/// Behaviour: a developer with purpose 5 never declines, however low its demand.
/// Why: the original skips developers whose purpose is 5 in both the weight sum and the pick.
#[test]
fn decline_skips_purpose_five() {
    let f = fixture(5, vec![Dev::new(-90.0).purpose(5).decline(&THREE)]);
    f.bds.plan_decline();
    assert!(f.bds.decline_plans.borrow().is_empty());
}

/// Behaviour: with several declining developers every decline item of each is planned, the others get none, and there is no duplicate-cell check. Seed 0x12345678 plans them in the order first, second, first, second.
/// Why: the original weighs the declining developers once (10 + 30 = 40 and 10 + 25 = 35, total 75) and draws RandomUint32Uniform(75) per pass: 29, 52, 31, 14 and 48 from this seed. A draw that lands on a developer whose list is used up (the fourth, 14) makes no plan, and the loop ends when no declining developer has items left. Plans are not compared by cell, so both developers get (1, 1). Five values are drawn; the next RandomUint32Uniform(1000) is 693.
#[test]
fn decline_plans_all_items_of_all_declining_developers() {
    let f = fixture(
        9,
        vec![
            Dev::new(-30.0).decline(&[(1, 1), (2, 2)]),
            Dev::new(-25.0).purpose(2).decline(&[(1, 1), (3, 3)]),
            Dev::new(-5.0).purpose(3).decline(&[(8, 8)]),
            Dev::new(-60.0).purpose(5).decline(&[(9, 9)]),
        ],
    );
    f.seed(0x1234_5678);
    f.bds.plan_decline();
    assert_eq!(f.plans(&f.bds.decline_plans), vec![(0, 1, 1, 9), (1, 1, 1, 10), (0, 2, 2, 11), (1, 3, 3, 12)]);
    assert_eq!(f.next_draw(1000), 693);
}

/// Behaviour: planning decline discards the old decline plans first, and a pass with no plan leaves the list empty.
/// Why: the original clears the decline plan list first.
#[test]
fn decline_clears_the_previous_plans() {
    let f = fixture(3, vec![Dev::new(0.0).decline(&THREE)]);
    f.push_plan(&f.bds.decline_plans, 0, 9, 9, 1);
    f.bds.plan_decline();
    assert!(f.bds.decline_plans.borrow().is_empty());
}

/// Behaviour: a decline plan whose demand has recovered above -20 is dropped without calling the tract developer; -20 itself still declines.
/// Why: the original drops the plan when `(int)demand > -20`; -19.9 truncates to -19 (dropped), -20.9 to -20 (kept).
#[test]
fn execute_decline_drops_plans_whose_demand_recovered() {
    let f = fixture(100, vec![Dev::new(-19.9), Dev::new(0.0), Dev::new(-20.9)]);
    f.push_plan(&f.bds.decline_plans, 0, 1, 1, 100);
    f.push_plan(&f.bds.decline_plans, 1, 2, 2, 100);
    f.push_plan(&f.bds.decline_plans, 2, 3, 3, 100);
    f.tract.decline_script.borrow_mut().push_back(0);
    f.bds.execute_decline_plan();
    let calls: Vec<usize> = f.tract.decline_calls.borrow().iter().map(|c| f.dev_index(c.0)).collect();
    assert_eq!(calls, vec![2]);
    assert!(f.bds.decline_plans.borrow().is_empty());
}

/// Behaviour: due decline plans go to the tract developer in list order; every handed plan is removed; a positive result stops the walk, a zero result continues; plans not yet due stay.
/// Why: the original deletes the node right after the Decline call and returns only when the result is > 0; it steps over nodes with today < day.
#[test]
fn execute_decline_hands_plans_in_order_and_stops_on_success() {
    let f = fixture(100, vec![Dev::new(-50.0), Dev::new(-50.0), Dev::new(-50.0), Dev::new(-50.0)]);
    f.push_plan(&f.bds.decline_plans, 0, 1, 1, 100);
    f.push_plan(&f.bds.decline_plans, 1, 2, 2, 101);
    f.push_plan(&f.bds.decline_plans, 2, 3, 3, 99);
    f.push_plan(&f.bds.decline_plans, 3, 4, 4, 100);
    f.tract.decline_script.borrow_mut().extend([0, 1]);
    f.bds.execute_decline_plan();
    let calls: Vec<(usize, i32, i32)> =
        f.tract.decline_calls.borrow().iter().map(|c| (f.dev_index(c.0), c.1, c.2)).collect();
    assert_eq!(calls, vec![(0, 1, 1), (2, 3, 3)]);
    assert_eq!(f.plans(&f.bds.decline_plans), vec![(1, 2, 2, 101), (3, 4, 4, 100)]);
}

/// Behaviour: before the simulator calibrates the limit timer (coefficient 1.0), the 3 ms growth
/// budget is 3 clock units, so with the clock moving on every read the first check (on the first
/// pass, the history step being 1024) finds the time up and nothing grows.
/// Why: `BuildingDevelopmentSimulator::Grow` builds its inline dynamic limit timer with a
/// deadline of `mach_absolute_time() + LimitTimer::sMillisecsToCyclesCoeff * 3.0f`, the
/// process-wide coefficient that starts at 1.0f and is only rewritten by the simulator's
/// calibration (B0606).
#[test]
fn grow_budget_uses_the_limit_timer_coefficient() {
    let f = fixture(100, vec![Dev::new(20.0).sub(0).growth(&[(1, 2)])]);
    f.seed(0x1234_5678);
    f.tract.grow_script.borrow_mut().push_back((0, vec![], false));
    TIMER_HISTORY_GROW.interval.store(1024, std::sync::atomic::Ordering::Relaxed);
    {
        let _step = framework::clock::begin_step();
        f.bds.grow();
    }
    assert!(f.grow_calls().is_empty());
}
