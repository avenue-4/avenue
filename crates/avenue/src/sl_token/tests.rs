use super::*;
use crate::db_segment::ReadRecord;
use framework::object::IID_OBJECT;
use framework::object::RoleLookup as _;

fn key() -> PersistResourceKey {
    PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 }
}
fn write_rec() -> Rc<ReadRecord> {
    ReadRecord::detached(key(), Vec::new(), true)
}
fn read_rec(bytes: Vec<u8>) -> Rc<ReadRecord> {
    ReadRecord::detached(key(), bytes, false)
}
fn serial(r: Rc<ReadRecord>) -> Rc<dyn PersistDBSerialRecord> {
    r
}
fn d(id: u32, t: u16, c: u16) -> TokenDef {
    TokenDef { id, type_id: t, count: c }
}

/// A record written in binary and read back: every token type survives, in id order, ending
/// with the `TK_TKR_End` token; the bytes start with "TKB1".
#[test]
fn binary_roundtrip_all_types() {
    let w = write_rec();
    let r = SLTokenRecord::new();
    assert!(r.init_write_binary(w.clone()));
    assert!(!r.init_write_binary(w.clone()), "second Init refused");
    assert!(r.set_field_uint8(&d(10, 1, 2), &7, 1));
    assert!(r.set_field_uint16(&d(11, 2, 1), &0xbeef, 0));
    assert!(r.set_field_uint32(&d(12, 3, 1), &0xdead_beef, 0));
    assert!(r.set_field_sint32(&d(13, 4, 1), &-5, 0));
    assert!(r.set_field_float32(&d(14, 5, 1), &1.5, 0));
    assert!(r.set_field_sint64(&d(15, 6, 1), &-1_234_567_890_123, 0));
    assert!(r.set_field_string(&d(16, 7, 2), &EngineString::from_str("hello"), 0));
    assert!(r.set_field_res_key(&d(17, 8, 1), &key(), 0));
    assert!(r.set_field_float64(&d(18, 12, 1), &2.25, 0));
    assert!(r.set_token_string(&d(10, 1, 2), "Name"));
    assert!(!r.set_token_string(&d(99, 1, 2), "none"));
    assert!(!r.set_field_uint8(&d(10, 1, 2), &1, 2), "index past the count");
    assert!(!r.set_field_uint8(&d(20, 1, 0), &1, 0), "count 0");
    assert!(!r.set_field_uint8(&d(20, 99, 1), &1, 0), "unknown type");
    assert_eq!(r.get_cookie(), COOKIE_BINARY);
    r.shutdown();
    assert!(!r.is_initialized());
    let bytes = w.written_bytes().unwrap();
    assert_eq!(&bytes[..4], b"TKB1");
    // The end token: id 1, type 1, count 1, value 0.
    assert_eq!(&bytes[bytes.len() - 12..], &[1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0]);
    let rr = SLTokenRecord::new();
    assert!(rr.init_read(read_rec(bytes)));
    assert_eq!(rr.get_cookie(), COOKIE_BINARY);
    assert!(!rr.is_record_format_text());
    assert_eq!(rr.get_key(), Some(key()));
    let (mut a, mut b, mut c, mut e, mut f, mut g) = (0u8, 0u16, 0u32, 0i32, 0f32, 0i64);
    assert!(rr.get_field_uint8(&d(10, 1, 2), &mut a, 1) && a == 7);
    assert!(rr.get_field_uint8(&d(10, 1, 2), &mut a, 0) && a == 0);
    assert!(rr.get_field_uint16(&d(11, 2, 1), &mut b, 0) && b == 0xbeef);
    assert!(rr.get_field_uint32(&d(12, 3, 1), &mut c, 0) && c == 0xdead_beef);
    assert!(rr.get_field_sint32(&d(13, 4, 1), &mut e, 0) && e == -5);
    assert!(rr.get_field_float32(&d(14, 5, 1), &mut f, 0) && f == 1.5);
    assert!(rr.get_field_sint64(&d(15, 6, 1), &mut g, 0) && g == -1_234_567_890_123);
    let mut s = EngineString::new();
    assert!(rr.get_field_string(&d(16, 7, 2), &mut s, 0) && s.as_str() == "hello");
    assert!(rr.get_field_string(&d(16, 7, 2), &mut s, 1) && s.as_str().is_empty());
    let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    assert!(rr.get_field_res_key(&d(17, 8, 1), &mut k, 0) && k == key());
    let mut dd = 0f64;
    assert!(rr.get_field_float64(&d(18, 12, 1), &mut dd, 0) && dd == 2.25);
    assert!(rr.is_token_available(&d(12, 3, 1)));
    assert!(!rr.is_token_available(&d(12, 3, 2)), "another count");
    assert!(!rr.is_token_available(&d(12, 4, 1)), "another type");
    // Wrong-type accessors and a mismatching definition fail.
    assert!(!rr.get_field_uint16(&d(10, 1, 2), &mut b, 0));
    assert!(!rr.get_field_uint32(&d(12, 3, 2), &mut c, 0));
    assert!(!rr.get_field_uint32(&d(77, 3, 1), &mut c, 0));
    // Names are not stored in the binary format.
    assert_eq!(rr.token_name(&d(10, 1, 2)).as_deref(), Some(""));
}

/// The text format: `Name[ id, type, count ]= v, v, ` after "TKT1"; a text record reads back, the
/// signed 64-bit goes through "%I64d" (the port's sprintf).
#[test]
fn text_roundtrip_and_format() {
    let w = write_rec();
    let r = SLTokenRecord::new();
    assert!(r.init_write_text(w.clone()));
    assert!(r.set_field_uint32(&d(5, 3, 2), &10, 0));
    assert!(r.set_field_uint32(&d(5, 3, 2), &20, 1));
    assert!(r.set_token_string(&d(5, 3, 2), "Counts"));
    assert!(r.set_field_string(&d(6, 7, 1), &EngineString::from_str("a b"), 0));
    assert!(r.set_token_string(&d(6, 7, 1), "Label"));
    assert!(r.set_field_float32(&d(7, 5, 1), &0.5, 0));
    assert!(r.set_field_sint32(&d(8, 4, 1), &-3, 0));
    assert!(r.set_field_res_key(&d(9, 8, 1), &key(), 0));
    assert!(r.is_record_format_text());
    r.shutdown();
    let bytes = w.written_bytes().unwrap();
    let text = String::from_utf8_lossy(&bytes[4..]).into_owned();
    assert_eq!(&bytes[..4], b"TKT1");
    assert!(text.contains("\r\nCounts[ 5, 3, 2 ]= 10, 20, "), "{text:?}");
    assert!(text.contains("\r\nLabel[ 6, 7, 1 ]= a b, "), "{text:?}");
    assert!(text.contains("[ 7, 5, 1 ]= 0.500000, "), "{text:?}");
    assert!(text.contains("[ 8, 4, 1 ]= -3, "), "{text:?}");
    assert!(text.contains("[ 9, 8, 1 ]= 1, 2, 3, "), "{text:?}");
    assert!(text.ends_with("\r\nTK_TKR_End[ 1, 1, 1 ]= 0, "), "{text:?}");
    let rr = SLTokenRecord::new();
    assert!(rr.init_read(read_rec(bytes)));
    assert!(rr.is_record_format_text());
    let (mut a, mut b) = (0u32, 0u32);
    assert!(rr.get_field_uint32(&d(5, 3, 2), &mut a, 0) && rr.get_field_uint32(&d(5, 3, 2), &mut b, 1));
    assert_eq!((a, b), (10, 20));
    let mut s = EngineString::new();
    assert!(rr.get_field_string(&d(6, 7, 1), &mut s, 0));
    assert_eq!(s.as_str(), "a b");
    let mut f = 0f32;
    assert!(rr.get_field_float32(&d(7, 5, 1), &mut f, 0) && f == 0.5);
    let mut i = 0i32;
    assert!(rr.get_field_sint32(&d(8, 4, 1), &mut i, 0) && i == -3);
    let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    assert!(rr.get_field_res_key(&d(9, 8, 1), &mut k, 0) && k == key());
}

/// Text tokens: `;` comments to the end of the line, TAB/CR as blanks, LF dropped, the token
/// trimmed; a hand-written record reads.
#[test]
fn text_comments_and_blanks() {
    let src = b"TKT1; a comment\rX[ 4,\t3 , 1 ]=\n 42 ,TK_TKR_End[ 1, 1, 1 ]= 0, ".to_vec();
    let r = SLTokenRecord::new();
    assert!(r.init_read(read_rec(src)));
    let mut v = 0u32;
    assert!(r.get_field_uint32(&d(4, 3, 1), &mut v, 0));
    assert_eq!(v, 42);
    // TextIO::get_token directly.
    let rec = read_rec(b"TKT1  hello ; ignored\rworld,rest".to_vec());
    assert_eq!(SLTokenResourceFactory::read_cookie(&*rec), COOKIE_TEXT);
    let mut io = SLTokenIO::new(rec, true);
    assert_eq!(io.get_token(b',').as_deref(), Some("hello world"));
    assert_eq!(io.get_token(b',').as_deref(), None, "past the end of the record");
}

/// Records the reader refuses: unknown cookie, truncated tokens, a token twice (`CreateField` fails
/// for an identical field), a count of 0, an unknown type; an initialized record refuses a second
/// `InitRead` and Shutdown leaves it uninitialized.
#[test]
fn read_failures() {
    let bad_cookie = SLTokenRecord::new();
    assert!(!bad_cookie.init_read(read_rec(b"XXXX".to_vec())));
    assert!(!bad_cookie.is_initialized());
    assert_eq!(bad_cookie.get_cookie(), 0);
    let empty = SLTokenRecord::new();
    assert!(!empty.init_read(read_rec(Vec::new())), "no cookie");
    // The binary reader needs `size > consumed` (its off-by-one): a token cut short fails.
    let short = SLTokenRecord::new();
    let mut b = b"TKB1".to_vec();
    b.extend_from_slice(&[9, 0, 0, 0, 1, 0, 1, 0]);
    assert!(!short.init_read(read_rec(b)));
    // Two tokens of the same id with the same definition.
    let w = write_rec();
    let mut io = SLTokenIO::new(w.clone(), false);
    for _ in 0..2 {
        assert!(io.write_token_def("", &d(9, 3, 1)) && io.write_u32(5));
    }
    let mut bytes = b"TKB1".to_vec();
    bytes.extend(w.written_bytes().unwrap());
    bytes.extend_from_slice(&[0; 16]);
    let dup = SLTokenRecord::new();
    assert!(!dup.init_read(read_rec(bytes)));
    // Count 0 and unknown type.
    let r = SLTokenRecord::new();
    assert!(!r.create_field(&d(3, 3, 0)));
    assert!(!r.create_field(&d(3, 0, 1)));
    assert!(!r.create_field(&d(3, 13, 1)));
    assert!(r.create_field(&d(3, 3, 1)));
    assert!(!r.create_field(&d(3, 3, 1)), "identical field");
    assert!(r.create_field(&d(3, 3, 2)), "another definition replaces it");
    assert!(!r.create_field(&d(3, 99, 1)), "unknown type, after the old one went");
    assert!(!r.is_token_available(&d(3, 3, 2)));
}

/// The i8, i16 and u64 fields exist (and read/write their data) but answer no typed Get/Set (their
/// vtable slots are stubs); signed accessors work through the unsigned slots.
#[test]
fn same_type_slots_only() {
    let w = write_rec();
    let r = SLTokenRecord::new();
    r.init_write_binary(w.clone());
    assert!(r.create_field(&d(1000, 9, 1)));
    assert!(r.create_field(&d(1001, 10, 1)));
    assert!(r.create_field(&d(1002, 11, 1)));
    let (mut a, mut b, mut c) = (0i8, 0i16, 0u64);
    assert!(!r.get_field_sint8(&d(1000, 9, 1), &mut a, 0));
    assert!(!r.get_field_sint16(&d(1001, 10, 1), &mut b, 0));
    assert!(!r.get_field_uint64(&d(1002, 11, 1), &mut c, 0));
    assert!(!r.set_field_sint8(&d(1000, 9, 1), &1, 0));
    // Signed through the unsigned slot of a u8 / u16 field, unsigned 64 through the i64 one.
    assert!(r.set_field_sint8(&d(1003, 1, 1), &-2, 0));
    assert!(r.set_field_sint16(&d(1004, 2, 1), &-300, 0));
    assert!(r.set_field_uint64(&d(1005, 6, 1), &u64::MAX, 0));
    assert!(r.get_field_sint8(&d(1003, 1, 1), &mut a, 0) && a == -2);
    assert!(r.get_field_sint16(&d(1004, 2, 1), &mut b, 0) && b == -300);
    assert!(r.get_field_uint64(&d(1005, 6, 1), &mut c, 0) && c == u64::MAX);
    // The three odd fields still go through write and read as their types.
    r.shutdown();
    let mut bytes = w.written_bytes().unwrap();
    assert_eq!(&bytes[..4], b"TKB1");
    bytes.extend_from_slice(&[0; 4]);
    let rr = SLTokenRecord::new();
    assert!(rr.init_read(read_rec(bytes)));
    assert!(rr.is_token_available(&d(1002, 11, 1)));
}

/// The interface lookup of the record: Object and PersistTokenRecord; others none. (The
/// original's `AddRef` of each hit is the `Rc`'s: the fixture-only counts are not kept.)
#[test]
fn record_query_interface() {
    let r = SLTokenRecord::new();
    assert!(r.role::<SLTokenRecord>().is_some());
    assert!(r.clone().by_id(IID_OBJECT).is_some());
    assert!(r.clone().by_id(0x1234).is_none());
    assert_eq!(r.get_key(), None, "no serial record yet");
}

/// `ReadCookie`: the record's first u32, 0 when it cannot be read.
#[test]
fn read_cookie_values() {
    assert_eq!(SLTokenResourceFactory::read_cookie(&*read_rec(b"TKB1".to_vec())), COOKIE_BINARY);
    assert_eq!(SLTokenResourceFactory::read_cookie(&*read_rec(vec![1, 2])), 0);
}

/// A resource that keeps one u32 in token 21; the factory's SerialWrite/SerialRead go through the
/// record: binary or text by the resource's slot, cookie 0 reads nothing (true).
struct TestRes {
    text: bool,
    value: Cell<u32>,
}
impl Object for TestRes {
    framework::interfaces! { TestRes {
        dyn PersistTokenResource,
    } }
}
impl PersistTokenResource for TestRes {
    fn read_tokens(&self, rec: &Rc<SLTokenRecord>) -> bool {
        let mut v = 0;
        let ok = rec.get_field_uint32(&d(21, 3, 1), &mut v, 0);
        self.value.set(v);
        ok
    }
    fn write_tokens(&self, rec: &Rc<SLTokenRecord>) -> bool {
        rec.set_field_uint32(&d(21, 3, 1), &self.value.get(), 0)
    }
    fn is_text_format(&self) -> bool {
        self.text
    }
}

#[test]
fn factory_serial_read_and_write() {
    let f = SLTokenResourceFactory;
    for text in [false, true] {
        let res = Rc::new(TestRes { text, value: Cell::new(0xabcd) });
        let w = write_rec();
        assert!(f.serial_write(&res, &serial(w.clone())));
        let bytes = w.written_bytes().unwrap();
        assert_eq!(&bytes[..4], if text { b"TKT1" } else { b"TKB1" });
        let back = Rc::new(TestRes { text, value: Cell::new(0) });
        assert!(f.serial_read(&back, &serial(read_rec(bytes))));
        assert_eq!(back.value.get(), 0xabcd);
    }
    let res = Rc::new(TestRes { text: false, value: Cell::new(9) });
    assert!(f.serial_read(&res, &serial(read_rec(Vec::new()))), "cookie 0: nothing to read");
    assert_eq!(res.value.get(), 9);
    assert!(!f.serial_read(&res, &serial(read_rec(b"TKB1".to_vec()))), "no tokens: the resource's read fails");
    assert!(f.create_instance(0x1234, 0x5678).is_none(), "no framework: GZCOM() is null");
    // A resource without the token interface.
    struct Plain;
    impl Object for Plain {}
    let plain = Rc::new(Plain);
    assert!(!f.serial_read(&plain, &serial(read_rec(b"TKB1".to_vec()))));
    assert!(!f.serial_write(&plain, &serial(write_rec())));
}
