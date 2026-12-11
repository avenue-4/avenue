//! The plain-data state of the command-system support objects and the C-locale `tolower`.

use super::*;

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn support_state_is_send_and_sync_plain_data() {
    assert_send_sync::<SupportState>();
    assert_eq!(SupportState::default(), SupportState { initialized: false, user_input_count: 0 });
}

#[test]
fn ascii_tolower_only_maps_upper_case_ascii() {
    for c in -1..=1000 {
        let expect = if (65..=90).contains(&c) { c + 32 } else { c };
        assert_eq!(ascii_tolower(c), expect, "tolower({c})");
    }
    assert_eq!(ascii_tolower(i32::MIN), i32::MIN);
    assert_eq!(ascii_tolower(i32::MAX), i32::MAX);
}

#[test]
fn tool_support_init_flag_lives_in_the_state() {
    let sup = ToolCommandSystemSupport::new();
    assert!(!sup.is_initialized());
    sup.st.borrow_mut().initialized = true;
    assert!(sup.is_initialized());
    assert_eq!(*sup.st.borrow(), SupportState { initialized: true, user_input_count: 0 });
}
