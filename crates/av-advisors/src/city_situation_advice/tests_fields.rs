//! Behaviour of the plain fields and flag checks of a city situation advice.
use super::*;

struct Occ(Vec<u32>);
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn is_occupant_group(&self, g: u32) -> bool {
        self.0.contains(&g)
    }
}

struct Auto(Rc<Occ>);
impl Object for Auto {}
impl FakeAutomatonInterface for Auto {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.0.clone())
    }
}

fn automaton(groups: &[u32]) -> Rc<dyn AutomatonInterface> {
    Rc::new(Auto(Rc::new(Occ(groups.to_vec()))))
}

/// Behaviour: a fresh situation advice starts with success condition 1, success distance 16 and everything else zero or empty, with no Lua table reference (-2).
/// Why: the original constructor sets those fields and zeroes the rest.
#[test]
fn defaults_match_the_constructor() {
    let s = CitySituationAdvice::new();
    assert_eq!(s.get_success_condition(), 1);
    assert_eq!(s.get_success_distance(), 16.0);
    assert_eq!(s.get_time_limit(), 0.0);
    assert_eq!(s.get_min_target_distance(), 0.0);
    assert_eq!(s.get_success_timeout(), 0.0);
    assert_eq!(s.get_delay_after_disabled(), 0.0);
    assert_eq!(s.get_situation_flags(), 0);
    assert_eq!(s.get_script_table_ref(), -2);
    assert!(s.get_automata_groups().is_empty());
    assert!(s.get_target_groups().is_empty());
    assert!(s.get_target_sequence().is_empty());
    assert!(!s.has_evade_list());
}

/// Behaviour: the situation flag check is true when any bit of the mask is set.
/// Why: the original returns (flags & mask) != 0.
#[test]
fn flag_check_is_any_bit() {
    let s = CitySituationAdvice::new();
    s.put_situation_flags(SITUATION_EVADE | SITUATION_MYSIM_MISSION);
    assert!(s.check_situation_flag(SITUATION_EVADE));
    assert!(s.check_situation_flag(SITUATION_MYSIM_MISSION));
    assert!(s.check_situation_flag(SITUATION_EVADE | SITUATION_CREATE_TARGET));
    assert!(!s.check_situation_flag(SITUATION_CREATE_TARGET));
    assert!(!s.check_situation_flag(0));
}

/// Behaviour: the situation flags come back as the stored word, and a high bit reads as a negative int.
/// Why: the original returns the word as a signed int.
#[test]
fn flags_word_is_signed() {
    let s = CitySituationAdvice::new();
    s.put_situation_flags(0x8000_0001);
    assert_eq!(s.get_situation_flags(), i32::MIN + 1);
}

/// Behaviour: the flag bit masks have the documented values.
/// Why: the scripts of the original combine them as plain powers of two.
#[test]
fn flag_masks_are_powers_of_two() {
    assert_eq!(
        [
            SITUATION_CREATE_TARGET,
            SITUATION_EVADE,
            SITUATION_TARGET_SEQUENCE,
            SITUATION_SERVICE_MISSION,
            SITUATION_USE_LOT_BOUNDARY,
            SITUATION_MYSIM_MISSION,
            SITUATION_TRAINING_MISSION,
            SITUATION_PURSUIT_MISSION,
            SITUATION_ALWAYS_CREATE_TARGET,
        ],
        [0x1, 0x2, 0x4, 0x8, 0x10, 0x20, 0x40, 0x80, 0x100]
    );
}

/// Behaviour: a target sequence exists exactly when bit 4 of the flags is set, whatever the list holds.
/// Why: the original answers from the flags word alone.
#[test]
fn target_sequence_follows_bit_four() {
    let s = CitySituationAdvice::new();
    assert!(!s.has_target_sequence());
    s.target_sequence.borrow_mut().extend([1, 2, 3]);
    assert!(!s.has_target_sequence());
    s.put_situation_flags(SITUATION_TARGET_SEQUENCE);
    assert!(s.has_target_sequence());
    assert_eq!(s.get_target_sequence(), vec![1, 2, 3]);
    s.put_situation_flags(!SITUATION_TARGET_SEQUENCE);
    assert!(!s.has_target_sequence());
}

/// Behaviour: the evade list is present exactly when it is not empty.
/// Why: the original compares the begin and end of the list.
#[test]
fn evade_list_presence() {
    let s = CitySituationAdvice::new();
    assert!(!s.has_evade_list());
    s.evade_list.borrow_mut().push(0x77);
    assert!(s.has_evade_list());
    assert_eq!(s.get_evade_list(), vec![0x77]);
}

/// Behaviour: list getters return copies; changing the copy leaves the advice alone, and order is kept.
/// Why: the original hands out the list objects of the advice and the lists keep insertion order.
#[test]
fn lists_keep_order_and_are_copies() {
    let s = CitySituationAdvice::new();
    s.automata_groups.borrow_mut().extend([9, 3, 5]);
    s.target_groups.borrow_mut().extend([2, 1]);
    let mut a = s.get_automata_groups();
    assert_eq!(a, vec![9, 3, 5]);
    a.clear();
    assert_eq!(s.get_automata_groups(), vec![9, 3, 5]);
    assert_eq!(s.get_target_groups(), vec![2, 1]);
}

/// Behaviour: an automaton is relevant when its occupant belongs to any automata group; with no groups or no automaton it is not.
/// Why: the original asks the automaton's occupant `IsOccupantGroup` for each group in order and returns at the first yes.
#[test]
fn automaton_relevance() {
    let s = CitySituationAdvice::new();
    assert!(!s.is_automaton_relevant(None));
    let a = automaton(&[4, 8]);
    assert!(!s.is_automaton_relevant(Some(&a)), "no groups");
    s.automata_groups.borrow_mut().extend([1, 8]);
    assert!(s.is_automaton_relevant(Some(&a)));
    assert!(!s.is_automaton_relevant(Some(&automaton(&[2]))));
    assert!(!s.is_automaton_relevant(None));
}

/// Behaviour: the coverage, reward and evil twin getters return their fields unchanged.
/// Why: each original getter is a plain field read.
#[test]
fn coverage_getters_are_plain_reads() {
    let s = CitySituationAdvice::new();
    s.put_coverage_type(2);
    s.put_coverage_zone(3);
    s.put_coverage_occupant_group(0x1234);
    s.put_coverage_network_type(0x55);
    s.put_coverage_cells_min(10);
    s.put_coverage_cells_max(40);
    s.put_coverage_success_count(7);
    s.put_evil_twin_guid(0xdead_beef);
    s.reward_guid.set(0x10);
    assert_eq!(
        (
            s.get_coverage_type(),
            s.get_coverage_zone(),
            s.get_coverage_occupant_group(),
            s.get_coverage_network_type(),
            s.get_coverage_cells_min(),
            s.get_coverage_cells_max(),
            s.get_coverage_success_count(),
            s.get_evil_twin_guid(),
            s.get_reward_guid(),
        ),
        (2, 3, 0x1234, 0x55, 10, 40, 7, 0xdead_beef_u32.cast_signed(), 0x10)
    );
}

/// Behaviour: an explicit max target distance above zero is returned as is.
/// Why: the original returns its field when it is greater than zero and only otherwise derives the distance from the city size.
#[test]
fn explicit_max_target_distance_wins() {
    let s = CitySituationAdvice::new();
    s.put_max_target_distance(300.0);
    assert_eq!(s.get_max_target_distance(), 300.0);
}

/// Behaviour: the class ID of the situation advice.
/// Why: saves and class lookups use the original's ID.
#[test]
fn class_id() {
    assert_eq!(CLSID_CITY_SITUATION_ADVICE, 0x8be3_753b);
}
