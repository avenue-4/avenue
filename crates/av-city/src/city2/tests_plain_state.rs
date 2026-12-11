//! The plain-data core of the city: `Send + Sync`, a byte-identical header round trip, and typed load errors.
use super::*;
use av_testkit::RamSegment;

fn assert_send_sync<T: Send + Sync>() {}

const KEY: (u32, u32, u32) = (0x1234_5678, 0x2, 0x3);

/// Serializable stand-in that runs only the state's header codec and keeps the read's result.
struct HeaderCodec {
    state: RefCell<City2State>,
    version: u16,
    result: RefCell<Option<Result<(), LoadError>>>,
}

impl HeaderCodec {
    fn new(state: City2State, version: u16) -> Rc<Self> {
        Rc::new(Self { state: RefCell::new(state), version, result: RefCell::new(None) })
    }
}

impl Object for HeaderCodec {
    framework::interfaces! { HeaderCodec {
        dyn Serializable,
        dyn Object,
    } }
}

impl Serializable for HeaderCodec {
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.state.borrow().write_header(ostream);
        !ostream.get_error()
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        let r = self.state.borrow_mut().read_header_checked(istream, self.version);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    fn get_gzclsid(&self) -> u32 {
        0
    }
}

fn named(text: &str) -> EngineString {
    let mut s = EngineString::new();
    s.copy_from(&EngineString::from(text));
    s
}

fn sample_state() -> City2State {
    let mut st = City2State::new(0xdead_beef, 1, 2);
    st.new_occupant_serial_number = 77;
    st.last_language = 3;
    st.birth_date = 12345;
    st.established = 1;
    st.difficulty_level = 2;
    st.city_name = named("Avenue");
    st.original_city_name = named("Old");
    st.mayor_name = named("Mayor");
    st.city_description = named("A city");
    st.save_disable_count = 4;
    st.size_x = 4096.0;
    st.size_z = 2048.0;
    st.cell_count_x = 256;
    st.cell_count_z = 128;
    st
}

fn written(codec: &HeaderCodec) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(codec, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).expect("record")
}

fn read_back(bytes: Vec<u8>, version: u16) -> (Rc<HeaderCodec>, Result<(), LoadError>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
    let codec = HeaderCodec::new(City2State::new(0, 0, 0), version);
    seg.read(&*codec, KEY.0, KEY.1, KEY.2);
    let r = codec.result.borrow_mut().take().expect("read ran");
    (codec, r)
}

/// Behaviour: the extracted city state is `Send + Sync`. Why: it holds only plain data, so a worker thread may own it.
#[test]
fn city_state_is_send_and_sync() {
    assert_send_sync::<City2State>();
}

/// Behaviour: write -> read -> write of the header gives identical bytes and identical fields. Why: the save format must stay exactly the original's.
#[test]
fn header_round_trip_is_byte_identical() {
    let first = HeaderCodec::new(sample_state(), 12);
    let a = written(&first);
    let (second, r) = read_back(a.clone(), 12);
    assert_eq!(r, Ok(()));
    let b = written(&second);
    assert_eq!(a, b);
    let st = second.state.borrow();
    assert_eq!((st.city_serial_number, st.new_occupant_serial_number, st.birth_date), (0xdead_beef, 77, 12345));
    assert_eq!((st.size_x, st.size_z, st.cell_count_x, st.cell_count_z), (4096.0, 2048.0, 256, 128));
    assert_eq!(st.save_disable_count, 4);
    assert_eq!(st.city_name.as_str(), "Avenue");
}

/// Behaviour: a header cut off after the first scalar fails with a stream error and no panic. Why: a truncated save must be refused, not half loaded.
#[test]
fn truncated_header_is_a_stream_error() {
    let a = written(&HeaderCodec::new(sample_state(), 12));
    let (_, r) = read_back(a[..6].to_vec(), 12);
    assert_eq!(r, Err(LoadError::StreamError));
    let (_, r) = read_back(Vec::new(), 12);
    assert_eq!(r, Err(LoadError::StreamError));
}

/// Behaviour: before version 10 there is no difficulty byte; it is 2 for an established city and 0 otherwise. Why: that is how the original derives it for old saves.
#[test]
fn old_versions_derive_difficulty_from_established() {
    // serial, new occupant serial, four locale ints, birth date, then the established byte.
    let difficulty_at = 4 + 4 + 16 + 4 + 1;
    for (established, expect) in [(1u8, 2), (0u8, 0)] {
        let mut st = sample_state();
        st.established = established;
        let mut bytes = written(&HeaderCodec::new(st, 12));
        bytes.remove(difficulty_at);
        let (c, r) = read_back(bytes, 9);
        assert_eq!(r, Ok(()));
        assert_eq!(c.state.borrow().difficulty_level, expect);
    }
}

/// Behaviour: the four-pixel average of equal pixels is that pixel without alpha, and a mixed set rounds per byte. Why: the thumbnail blit now averages through this safe function.
#[test]
fn four_pixel_average_matches_per_channel_rounding() {
    assert_eq!(average_4_pixels([0x12_3456; 4]), 0x12_3456);
    assert_eq!(average_4_pixels([0xff12_3456; 4]), 0x12_3456);
    let px: [u32; 4] = [0x10_2030, 0x11_2133, 0x13_2537, 0x12_223a];
    // Each channel is (sum of the top six bits + the low two bits of the sum, masked to 4 or 8 or 12) / 4. The `+ 2`
    // rounding is added to the whole word, so only the lowest channel gets it.
    let channel = |shift: u32, round: u32| {
        let hi: u32 = px.iter().map(|p| (p >> shift) & 0xfc).sum();
        let lo: u32 = px.iter().map(|p| (p >> shift) & 0x3).sum();
        (hi + ((lo + round) & 0xc)) >> 2
    };
    let expect = channel(16, 0) << 16 | channel(8, 0) << 8 | channel(0, 2);
    assert_eq!(average_4_pixels(px), expect);
}
