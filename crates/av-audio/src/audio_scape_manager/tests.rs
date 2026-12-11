use super::*;

#[test]
fn do_message_tests_the_pointer() {
    let m = AudioScapeManager::new();
    assert!(!m.do_message(None));
}
