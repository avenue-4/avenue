use super::*;

#[test]
fn test_register_unregister() {
    let mut mgr = CheatCodeManager::new();
    assert!(mgr.register_cheat_code(1, "motherlode"));
    assert!(mgr.register_cheat_code(2, "kaching"));
    assert!(!mgr.register_cheat_code(3, "motherlode")); // duplicate string
    assert_eq!(mgr.registered_count(), 2);

    assert!(mgr.unregister_cheat_code(1));
    assert_eq!(mgr.registered_count(), 1);
    assert!(!mgr.unregister_cheat_code(99));
}

#[test]
fn test_cheat_match_exact() {
    let mut mgr = CheatCodeManager::new();
    mgr.register_cheat_code(42, "weaknesspays");

    assert_eq!(mgr.does_cheat_code_match("weaknesspays"), CheatMatchResult::ExactMatch(42));
}

#[test]
fn test_cheat_match_partial() {
    let mut mgr = CheatCodeManager::new();
    mgr.register_cheat_code(42, "weaknesspays");

    assert_eq!(mgr.does_cheat_code_match("weakness"), CheatMatchResult::PartialMatch(42));
}

#[test]
fn test_cheat_match_case_insensitive() {
    let mut mgr = CheatCodeManager::new();
    mgr.register_cheat_code(1, "motherlode");

    assert_eq!(mgr.does_cheat_code_match("MotherLode"), CheatMatchResult::ExactMatch(1));
}

#[test]
fn test_cheat_match_disabled() {
    let mut mgr = CheatCodeManager::new();
    mgr.register_cheat_code(1, "test");
    mgr.enable_cheat_codes(false);

    assert_eq!(mgr.does_cheat_code_match("test"), CheatMatchResult::NoMatch);
}

#[test]
fn test_cheat_state() {
    let mut mgr = CheatCodeManager::new();
    assert!(!mgr.get_cheat_state(1));

    mgr.set_cheat_state(1, true);
    assert!(mgr.get_cheat_state(1));

    mgr.set_cheat_state(1, false);
    assert!(!mgr.get_cheat_state(1));
}

#[test]
fn test_cheat_states_list() {
    let mut mgr = CheatCodeManager::new();
    mgr.set_cheat_state(10, true);
    mgr.set_cheat_state(20, true);
    mgr.set_cheat_state(30, true);

    let states = mgr.get_cheats_with_enabled_states();
    assert_eq!(states, vec![10, 20, 30]);

    mgr.clear_all_enabled_cheat_states();
    assert_eq!(mgr.get_cheats_with_enabled_states(), [] as [u32; 0]);
}

#[test]
fn test_history() {
    let mut mgr = CheatCodeManager::new();
    mgr.add_cheat_code_history_record(1, 100, 0, 0);
    mgr.add_cheat_code_history_record(2, 200, 0, 0);

    assert_eq!(mgr.history().len(), 2);

    mgr.clear_cheat_code_history();
    assert!(mgr.history().is_empty());
}

#[test]
fn test_history_disabled() {
    let mut mgr = CheatCodeManager::new();
    mgr.enable_cheat_code_history(false);
    mgr.add_cheat_code_history_record(1, 100, 0, 0);
    assert!(mgr.history().is_empty());
}

#[test]
fn test_enable_disable_toggle() {
    let mut mgr = CheatCodeManager::new();
    assert!(mgr.get_cheat_codes_enabled());

    assert!(mgr.enable_cheat_codes(false));
    assert!(!mgr.get_cheat_codes_enabled());

    assert!(!mgr.enable_cheat_codes(false)); // already disabled
    assert!(mgr.enable_cheat_codes(true));
    assert!(mgr.get_cheat_codes_enabled());
}

#[test]
fn test_list_cheat_strings() {
    let mut mgr = CheatCodeManager::new();
    mgr.register_cheat_code(1, "aaa");
    mgr.register_cheat_code(2, "bbb");

    let list = mgr.get_list_of_all_cheat_strings();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0], (1, "aaa"));
    assert_eq!(list[1], (2, "bbb"));
}

#[test]
fn test_constants() {
    assert_eq!(CHEAT_CODE_MANAGER_IID, 0xA1397F42);
    assert_eq!(CHEAT_SERVICE_ID, 0x69E29ACB);
    assert_eq!(CHEAT_NOTIFICATION_MSG, 0x2310B3AC);
}
