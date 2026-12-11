//! Lua `random_chance`: when it draws from the advisor system's random generator and what it pushes
//! (`LUAExtension_random_chance`).
use super::*;
use av_testkit::api::{FakeAdviceInterface, FakeAdvisorSystemInterface, FakeLuaInterface};
use framework::random::Random;
use std::cell::RefCell;

const SEED: u32 = 12345;

/// An advice, only as the context advice.
struct Advice;
impl Object for Advice {}
impl FakeAdviceInterface for Advice {}

/// The advisor system: a seeded generator and an optional context advice.
struct Sys {
    random: RefCell<Random>,
    context: bool,
}
impl Object for Sys {}
impl FakeAdvisorSystemInterface for Sys {
    fn get_random(&self) -> &RefCell<Random> {
        &self.random
    }
    fn get_context_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        self.context.then(|| Rc::new(Advice) as Rc<dyn AdviceInterface>)
    }
}

/// A Lua stack holding at most one argument, recording what is pushed.
struct Lua {
    arg: Option<f64>,
    is_number: bool,
    pushed: RefCell<Vec<Option<f64>>>,
}
impl Object for Lua {}
impl FakeLuaInterface for Lua {
    fn get_top(&self) -> i32 {
        i32::from(self.arg.is_some())
    }
    fn is_number(&self, index: i32) -> bool {
        assert_eq!(index, -1);
        self.is_number
    }
    fn to_number(&self, index: i32) -> f64 {
        assert_eq!(index, -1);
        self.arg.expect("ToNumber on an empty stack")
    }
    fn push_nil(&self) {
        self.pushed.borrow_mut().push(None);
    }
    fn push_number(&self, value: f64) {
        self.pushed.borrow_mut().push(Some(value));
    }
}

/// Calls `random_chance` with `arg` on the stack; returns what it pushed and how many draws it took from the generator.
fn chance(context: bool, arg: Option<f64>, is_number: bool) -> (Vec<Option<f64>>, u32) {
    let sys = Rc::new(Sys { random: RefCell::new(Random::new(SEED)), context });
    ctx().set_advisor_system(Some(sys.clone() as Rc<dyn AdvisorSystemInterface>));
    let lua = Lua { arg, is_number, pushed: RefCell::new(Vec::new()) };
    assert_eq!(lua_extension_random_chance(&lua), 1);
    ctx().set_advisor_system(None);
    let next = sys.random.borrow_mut().random_double_range_uniform(0.0, 100.0);
    let mut fresh = Random::new(SEED);
    let draws = (0..4).find(|_| fresh.random_double_range_uniform(0.0, 100.0) == next).expect("at most 3 draws");
    (lua.pushed.take(), draws)
}

/// The first roll a fresh generator gives.
fn first_roll() -> f64 {
    Random::new(SEED).random_double_range_uniform(0.0, 100.0)
}

/// Behaviour: without a context advice nothing is drawn and nil is pushed, whatever the argument.
/// Why: the original asks `GetContextAdvice` first and pushes nil when it is null, before looking at the stack.
#[test]
fn without_a_context_advice_nothing_is_drawn() {
    assert_eq!(chance(false, Some(100.0), true), (vec![None], 0));
}

/// Behaviour: with a context advice but an empty stack or a non-number argument, nothing is drawn and nil is pushed.
/// Why: the original draws only after `GetTop() > 0` and `IsNumber(-1)`.
#[test]
fn without_a_number_nothing_is_drawn() {
    assert_eq!(chance(true, None, false), (vec![None], 0));
    assert_eq!(chance(true, Some(50.0), false), (vec![None], 0));
}

/// Behaviour: with a context advice and a number, exactly one roll in [0, 100] is drawn; a chance above the roll
/// pushes 1, a chance below it pushes nil, and a chance equal to the roll rounded to single precision wins only when
/// that rounding went up.
/// Why: the original calls `RandomDoubleRangeUniform(0.0, 100.0)` once and pushes 1.0 when `(double)(float)chance >
/// roll`, nil otherwise.
#[test]
fn a_number_draws_one_roll_and_compares_it() {
    let roll = first_roll();
    assert_eq!(chance(true, Some(roll + 1.0), true), (vec![Some(1.0)], 1));
    assert_eq!(chance(true, Some(-1.0), true), (vec![None], 1));
    let exact = f64::from(roll.to_f32_lossy());
    let pushed = if exact > roll { Some(1.0) } else { None };
    assert_eq!(chance(true, Some(exact), true), (vec![pushed], 1));
}
