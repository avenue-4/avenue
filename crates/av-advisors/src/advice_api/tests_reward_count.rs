//! Lua `reward_instance_count`: how many of a reward or landmark building the city has, as the
//! advice and reward triggers read it (`LUAExtension_reward_instance_count`).
use super::*;
use crate::advisor_city_planning::AdvisorCityPlanning;
use av_testkit::World;
use av_testkit::api::{FakeAdvisorSystemInterface, FakeCivicBuildingSimulatorInterface, FakeLuaInterface};
use std::cell::RefCell;

/// A reward building with a conditional state, built 3 times.
const REWARD: u32 = 0x1234_5678;
/// A landmark placed twice (no conditional state).
const LANDMARK: u32 = 0x0abc_0001;
/// A landmark placed once and demolished: its entry stays at 0.
const GONE: u32 = 0x0abc_0002;

/// The civic building simulator: only the reward building has a conditional state.
struct Civic;
impl Object for Civic {}
impl FakeCivicBuildingSimulatorInterface for Civic {
    fn get_conditional_building_status(&self, id: u32) -> Option<CivicBuildingSimulator_ConditionalBuildingStatus> {
        (id == REWARD).then(|| CivicBuildingSimulator_ConditionalBuildingStatus {
            category: 1,
            _pad1: 0,
            value_u16_2: 3,
            _pad2: 0,
            name: EngineString::default(),
        })
    }
}

/// The advisor system: advisor 23 is the city planning advisor when there is one.
struct Sys(Option<Rc<AdvisorCityPlanning>>);
impl Object for Sys {}
impl FakeAdvisorSystemInterface for Sys {
    fn get_advisor(&self, id: i32) -> Option<Rc<dyn AdvisorInterface>> {
        assert_eq!(id, 23, "the landmark map is asked of the city planning advisor");
        self.0.clone().map(|p| p as Rc<dyn AdvisorInterface>)
    }
}

/// One argument on the Lua stack: a number, a string or (None) nothing; records what is pushed.
struct Lua {
    number: Option<f64>,
    string: Option<&'static str>,
    pushed: RefCell<Vec<f64>>,
}
impl Object for Lua {}
impl FakeLuaInterface for Lua {
    fn get_top(&self) -> i32 {
        i32::from(self.number.is_some() || self.string.is_some())
    }
    fn type_(&self, index: i32) -> i32 {
        assert_eq!(index, -1);
        if self.string.is_some() { 4 } else { LUA_TNUMBER }
    }
    fn to_number(&self, index: i32) -> f64 {
        assert_eq!(index, -1);
        self.number.expect("ToNumber on a number")
    }
    fn to_string(&self, index: i32) -> Option<String> {
        assert_eq!(index, -1);
        self.string.map(str::to_owned)
    }
    fn push_number(&self, value: f64) {
        self.pushed.borrow_mut().push(value);
    }
}

/// Runs `reward_instance_count` on one argument, with or without the civic building simulator and
/// the city planning advisor (landmark 2 times, the demolished one 0 times).
fn count(number: Option<f64>, string: Option<&'static str>, civic: bool, planning: bool) -> Vec<f64> {
    let p = AdvisorCityPlanning::new();
    p.landmarks.borrow_mut().insert(LANDMARK.cast_signed(), 2);
    p.landmarks.borrow_mut().insert(GONE.cast_signed(), 0);
    let mut b = World::builder().advisor_system(Rc::new(Sys(planning.then_some(p))));
    if civic {
        b = b.civic_building_sim(Rc::new(Civic));
    }
    let _w = b.build();
    let lua = Lua { number, string, pushed: RefCell::new(Vec::new()) };
    assert_eq!(lua_extension_reward_instance_count(&lua), 1);
    lua.pushed.take()
}

/// Behaviour: a reward building with a conditional state reports the count kept in that state (3),
/// whether the GUID comes as a number or as a hex string.
/// Why: the original reads a number with `ToNumber` truncated to an integer, a string with
/// `AtoUint32HexA`, then pushes the 16-bit count of `GetConditionalBuildingStatus` when there is a
/// state, without asking the advisors.
#[test]
fn a_reward_building_reports_the_count_of_its_state() {
    assert_eq!(count(Some(f64::from(REWARD)), None, true, false), [3.0]);
    assert_eq!(count(None, Some("0x12345678"), true, false), [3.0]);
    assert_eq!(count(Some(f64::from(REWARD) + 0.9), None, true, false), [3.0]);
}

/// Behaviour: a landmark (no conditional state) reports how many the city planning advisor has
/// counted (2); a demolished landmark whose entry stays reports 0; an unknown building, or no city
/// planning advisor, reports 0.
/// Why: without a state the original asks the advisor system for advisor 23, and pushes
/// `GetLandmarkCount` when `HasLandmark` is true, else 0.
#[test]
fn a_landmark_reports_the_city_planning_count() {
    assert_eq!(count(Some(f64::from(LANDMARK)), None, true, true), [2.0]);
    assert_eq!(count(Some(f64::from(GONE)), None, true, true), [0.0]);
    assert_eq!(count(Some(99.0), None, true, true), [0.0]);
    assert_eq!(count(Some(f64::from(LANDMARK)), None, true, false), [0.0]);
}

/// Behaviour: with no civic building simulator, no argument or a GUID of 0, the count is 0.
/// Why: the original pushes 0 when `SL::spCivicBuildingSim` is null, when the stack is empty or
/// holds neither a number nor a string, and when the GUID is 0.
#[test]
fn no_simulator_or_no_guid_counts_zero() {
    assert_eq!(count(Some(f64::from(REWARD)), None, false, true), [0.0]);
    assert_eq!(count(None, None, true, true), [0.0]);
    assert_eq!(count(Some(0.0), None, true, true), [0.0]);
    assert_eq!(count(None, Some("zz"), true, true), [0.0]);
}
