use super::*;
use crate::object::RoleLookup;

/// interface answers for IID 1 and 0x089b7dc8 but not for any other IID; the `StringInterface` interface view is the same object.
#[test]
fn faces_follow_the_original() {
    let s = SharedString::new("abc");
    for iid in [1, 0x089b_7dc8] {
        assert!(s.clone().by_id(iid).is_some(), "{iid:x}");
    }
    let f = s.role::<dyn StringInterface>().expect("0x089b7dc8");
    assert_eq!(f.to_char(), "abc");
    assert!(s.clone().by_id(0x89b7db24).is_none());
    assert!(s.role::<dyn Object>().is_some());
}

/// The slots: `FromChar`, FromChar(n), Strlen, `IsEqual`, Copy, Resize, Append, Erase.
#[test]
fn slots_edit_the_text() {
    let a = SharedString::new("");
    a.from_char("Hello");
    assert_eq!((a.to_char().as_str(), a.strlen()), ("Hello", 5));
    a.from_char_n("World!", 3);
    assert_eq!(a.to_char(), "Wor");
    let b = SharedString::new("wor");
    assert!(!a.is_equal(&*b, true));
    assert!(a.is_equal(&*b, false));
    assert!(!a.is_equal(&*SharedString::new("wo"), false));
    a.append_char("ldXX", 2);
    a.append(&*SharedString::new("!"));
    assert_eq!(a.to_char(), "World!");
    a.erase(1, 2);
    assert_eq!(a.to_char(), "Wld!");
    a.erase(2, 99);
    assert_eq!(a.to_char(), "Wl");
    a.resize(4);
    assert_eq!(a.to_char(), "Wl\0\0");
    a.resize(1);
    assert_eq!(a.to_char(), "W");
    b.copy(&*a);
    assert_eq!(b.to_char(), "W");
}
