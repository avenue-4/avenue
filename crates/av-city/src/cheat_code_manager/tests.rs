use super::*;
use av_api::msg::{self, MessageId};

/// Checks the save-data size formula (`v5 + v7 + v6*4 + 21`) and that a round trip through `SetCheatCodeSaveData` reads back the state count field (4*n).
#[test]
fn save_data_layout() {
    let m = CheatCodeManager::new();
    m.add_cheat_code_history_record(1, 2, 3, 4);
    m.enabled_states.borrow_mut().insert(7);
    *m.password.borrow_mut() = Some(vec![9, 8, 7, 6, 5]);
    let mut n = 0;
    assert!(m.get_cheat_code_save_data(None, &mut n));
    assert_eq!(n, 8 + 20 + 16 + 4);
    let mut b = vec![0u8; n as usize];
    m.get_cheat_code_save_data(Some(&mut b), &mut n);
    assert_eq!(&b[0..12], &[48, 0, 0, 0, 8, 0, 0, 0, 5, 0, 0, 0]);
    assert_eq!(&b[12..20], &[9, 8, 7, 6, 5, 0, 0, 0]);
    assert_eq!(&b[40..44], &4u32.to_le_bytes());
    let m2 = CheatCodeManager::new();
    m2.set_cheat_code_save_data(&b);
    assert_eq!(*m2.history.borrow(), vec![[1, 2, 3, 4]]);
    assert_eq!(m2.enabled_states.borrow().iter().copied().collect::<Vec<_>>(), vec![7]);
    assert_eq!(m2.password.borrow().as_deref(), Some(&[9u8, 8, 7, 6, 5][..]));
}

struct Rec(RefCell<Vec<(u32, u64, String)>>);
impl MessageTarget for Rec {
    fn do_message(&self, msg: &mut av_win::message::Message) -> bool {
        let t = msg.text().unwrap().as_str().to_string();
        self.0.borrow_mut().push((msg.msg_type, msg.p1, t));
        true
    }
}
struct Rec2(RefCell<Vec<(u32, u64, String)>>);
impl framework::message2::MessageTarget2Interface for Rec2 {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        use framework::object::RoleLookup as _;
        let u = msg.get_void_object(2).unwrap();
        let t = u.role::<dyn framework::string::StringInterface>().unwrap().to_char();
        assert_eq!(msg.get_string().as_deref(), Some(t.as_str()));
        self.0.borrow_mut().push((msg.get_type(), msg.get_data(1), t));
        true
    }
}

/// Case-insensitive prefix match: returns 2 for the whole text, 1 for a longer text, and 0 otherwise or with cheats off. The first registered code wins.
#[test]
fn does_cheat_code_match_prefix() {
    let m = CheatCodeManager::new();
    m.register_cheat_code(0x11, "Weaknesspays");
    m.register_cheat_code(0x22, "moolah");
    let mut id = 7;
    assert_eq!(m.does_cheat_code_match("weaknessPAYS", &mut id), 2);
    assert_eq!(id, 0x11);
    assert_eq!(m.does_cheat_code_match("MOOLAH 100", &mut id), 1);
    assert_eq!(id, 0x22);
    assert_eq!(m.does_cheat_code_match("x moolah", &mut id), 0);
    assert_eq!(id, 0);
    assert_eq!(m.does_cheat_code_match("", &mut id), 0);
    m.cheat_codes_enabled.set(false);
    assert_eq!(m.does_cheat_code_match("moolah", &mut id), 0);
    // an empty registered code matches any text
    let m = CheatCodeManager::new();
    m.register_cheat_code(0x33, "");
    assert_eq!(m.does_cheat_code_match("abc", &mut id), 1);
    assert_eq!(id, 0x33);
}

/// Notifies the targets of the id and of 0, across both lists, with {0x230e27ac, id, text}. Nothing is sent with cheats off.
#[test]
fn send_cheat_notifications_to_matching_targets() {
    let m = CheatCodeManager::new();
    let a = Rc::new(Rec(RefCell::new(Vec::new())));
    let b = Rc::new(Rec(RefCell::new(Vec::new())));
    let c = Rc::new(Rec2(RefCell::new(Vec::new())));
    let (ta, tb): (Rc<dyn MessageTarget>, Rc<dyn MessageTarget>) = (a.clone(), b.clone());
    let tc: TargetRef = c.clone();
    m.add_notification(&ta, 5);
    m.add_notification(&tb, 6);
    m.add_notification2(&tc, 0);
    assert_eq!(m.send_cheat_notifications("hello", 5), 0);
    assert_eq!(*a.0.borrow(), vec![(MSG_CHEAT, 5, "hello".to_string())]);
    assert!(b.0.borrow().is_empty());
    assert_eq!(*c.0.borrow(), vec![(MSG_CHEAT, 5, "hello".to_string())]);
    m.cheat_codes_enabled.set(false);
    m.send_cheat_notifications("x", 5);
    assert_eq!(a.0.borrow().len(), 1);
}

/// A match notifies and records history. The enable/disable prefixes call `EnableCheatCodes` with the rest, which is always empty. Other input returns false.
#[test]
fn do_default_cheat_code_processing_paths() {
    let m = CheatCodeManager::new();
    m.register_cheat_code(0x44, "moolah");
    let a = Rc::new(Rec(RefCell::new(Vec::new())));
    let ta: Rc<dyn MessageTarget> = a.clone();
    m.add_notification(&ta, 0);
    let mut id = 9;
    assert!(m.do_default_cheat_code_processing("Moolah 5", &mut id));
    assert_eq!(id, 0x44);
    assert_eq!(a.0.borrow()[0], (MSG_CHEAT, 0x44, "Moolah 5".to_string()));
    let h = m.history.borrow()[0];
    assert_eq!((h[0], h[2], h[3]), (0x44, 0, 0));
    assert_eq!(h[1], framework::date::JulianDate::today().jday());

    assert!(!m.do_default_cheat_code_processing("nothing", &mut id));
    assert_eq!(id, 0);
    // "  Disable secret" -> EnableCheatCodes(false, ""): off, no password, 0x69d9a743 sent
    assert!(m.do_default_cheat_code_processing("  Disable secret ", &mut id));
    assert!(!m.get_cheat_codes_enabled());
    assert!(m.password.borrow().is_none());
    assert_eq!(a.0.borrow().last().unwrap(), &(MSG_CHEAT, u64::from(MSG_CHEATS_DISABLED), String::new()));
    // with cheats off the codes do not match; "enable" turns them back on (0x030e27b7 sent)
    assert!(m.do_default_cheat_code_processing("enable", &mut id));
    assert!(m.get_cheat_codes_enabled());
    assert_eq!(a.0.borrow().last().unwrap(), &(MSG_CHEAT, u64::from(MSG_CHEATS_ENABLED), String::new()));
    // both strings empty: false
    m.set_enable_disable_strings("", "");
    assert!(!m.do_default_cheat_code_processing("enable", &mut id));
}

/// Covers the password block on disable and its check on enable, the 64-byte limit, and the already-on/off answers.
#[test]
fn enable_cheat_codes_password_block() {
    let m = CheatCodeManager::new();
    assert!(!m.enable_cheat_codes(true, ""));
    assert!(!m.enable_cheat_codes(false, &"x".repeat(65)));
    assert!(m.enable_cheat_codes(false, "secret"));
    let b = m.password.borrow().clone().unwrap();
    assert_eq!(u32::from_le_bytes(b[..4].try_into().unwrap()) as usize, b.len());
    assert_eq!(&b[4..6], &[0x10, 0xfb]);
    assert_eq!(sizeref(&b[4..]), 6);
    assert!(!m.enable_cheat_codes(false, ""));
    assert!(!m.enable_cheat_codes(true, "secreX"));
    assert!(!m.enable_cheat_codes(true, "secrets"));
    assert!(!m.get_cheat_codes_enabled());
    assert!(m.enable_cheat_codes(true, "secret"));
    assert!(m.get_cheat_codes_enabled());
    assert!(m.password.borrow().is_none());
}

/// Disabling cheat codes sends `SendCheatNotifications("", 0x69d9a743)`, so targets subscribed to 0x69d9a743 receive it, not 0x69d9e7c3.
#[test]
fn enable_cheat_codes_sends_original_disabled_id() {
    let m = CheatCodeManager::new();
    let rec = Rc::new(Rec(RefCell::new(Vec::new())));
    let t: Rc<dyn MessageTarget> = rec.clone();
    m.add_notification(&t, <msg::CheatsDisabled as MessageId>::ID);
    assert!(m.enable_cheat_codes(false, ""));
    assert_eq!(*rec.0.borrow(), vec![(MSG_CHEAT, 0x69d9_a743, String::new())]);
    assert_eq!(MSG_CHEATS_DISABLED, 0x69d9_a743);
}

/// `SetCheatCodePassword`: the password is kept only when its first u32 is the length.
#[test]
fn set_cheat_code_password_checks_total() {
    let m = CheatCodeManager::new();
    m.cheat_codes_enabled.set(false);
    assert!(m.set_cheat_code_password(None));
    assert!(!m.set_cheat_code_password(Some(&[9, 0, 0, 0, 1])));
    assert!(m.password.borrow().is_none());
    assert!(!m.get_cheat_codes_enabled());
    assert!(m.set_cheat_code_password(Some(&[5, 0, 0, 0, 1])));
    assert!(m.get_cheat_codes_enabled());
    assert_eq!(m.password.borrow().as_deref(), Some(&[5u8, 0, 0, 0, 1][..]));
}

/// The helpers: sizeref's two headers, find, Trim and `MakeLower`.
#[test]
fn string_helpers() {
    assert_eq!(sizeref(&[0x10, 0xfb, 0, 1, 2]), 0x102);
    assert_eq!(sizeref(&[0x11, 0xfb, 9, 9, 9, 0, 0, 3]), 3);
    assert_eq!(find(b"abcabc", b"ca"), Some(2));
    assert_eq!(find(b"abc", b""), Some(0));
    assert_eq!(find(b"ab", b"abc"), None);
    let mut v = b" \t a b \t".to_vec();
    trim(&mut v);
    assert_eq!(v, b"a b");
    let mut v = b"\n a".to_vec();
    ltrim(&mut v);
    assert_eq!(v, b"\n a");
    assert_eq!(make_lower("AbC"), "abc");
}
