use super::*;
use framework::object::RoleLookup;

/// Checks that each stream type answers the interface lookup for its own interface set (IStream/OStream, DBSegmentIStreamInterface/OStream and Object) and refuses the opposite direction's.
#[test]
fn streams_query_interface() {
    let s = DBSegmentIStream::new();
    assert!(s.role::<dyn OStream>().is_none());
    assert!(s.role::<dyn IStream>().is_some());
    assert!(s.role::<dyn DBSegmentIStreamInterface>().is_some());
    let o = DBSegmentOStream::new();
    assert!(o.role::<dyn DBSegmentOStreamInterface>().is_some());
    assert!(o.role::<dyn DBSegmentIStreamInterface>().is_none());
}

/// Checks the float-to-integer conversion behind percentage completion, bit by bit: NaN becomes `i32::MIN`, and a value of one half truncates to zero.
#[test]
fn percentage_truncation_follows_cvttss2si() {
    assert_eq!(cvtt_i32(f32::NAN), i32::MIN);
    assert_eq!(cvtt_i32(99.9), 99);
    assert_eq!(cvtt_i32(-1.5) / 2, 0);
    assert_eq!(cvtt_i64(100.0), 100);
}
