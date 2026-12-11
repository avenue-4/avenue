use super::*;

/// The alpha system is the process's: these tests take turns.
static TURN: Mutex<()> = Mutex::new(());

#[test]
fn only_the_first_call_counts() {
    let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_alpha_system();
    assert!(!init_alpha_system(&BufferColorType::new(9, 32)));
    assert!(init_alpha_system(&BufferColorType::new(5, 16)));
    // The 32-bit first call left the shade tables empty.
    with_tables(|t| assert_eq!(t.word(DEFAULT_SHADOW as u64 + 2 * 0x1234), 0));
    reset_alpha_system();
    assert!(init_alpha_system(&BufferColorType::new(5, 16)));
    with_tables(|t| {
        assert_eq!(t.word(DEFAULT_SHADOW as u64 + 2 * 0xffff), 0x7bef);
        assert_eq!(t.byte(SHADE_5BIT as u64 + 31 * 32 + 15), 31);
        assert_eq!(t.byte(TABLES_SIZE as u64), 0);
    });
    reset_alpha_system();
}

#[test]
fn every_thread_sees_the_first_call() {
    let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    reset_alpha_system();
    assert!(!is_alpha_system_initialized());
    assert_eq!(tables().word(DEFAULT_SHADOW as u64 + 2 * 0xffff), 0);
    // The first call, on another thread, fills the 555 tables for all.
    let first = std::thread::spawn(|| init_alpha_system(&BufferColorType::new(4, 16))).join().unwrap();
    assert!(first);
    assert!(is_alpha_system_initialized());
    assert!(init_alpha_system(&BufferColorType::new(5, 16)));
    let seen = std::thread::spawn(|| tables().word(DEFAULT_SHADOW as u64 + 2 * 0x7fff)).join().unwrap();
    assert_eq!(seen, 0x3def);
    assert_eq!(tables().word(DEFAULT_SHADOW as u64 + 2 * 0x7fff), 0x3def);
    reset_alpha_system();
}
